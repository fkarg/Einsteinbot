"""Fit and evaluate the first fixed-roster NewtonWars shot proposer."""

import argparse
import hashlib
import json
import time
from dataclasses import dataclass
from pathlib import Path

import numpy as np
import torch
from torch import nn
from torch.nn import functional as F


HEIGHT, WIDTH = 18, 32
SPEED_MIN, SPEED_MAX = 2, 10
SPEEDS = SPEED_MAX - SPEED_MIN + 1
ANGLES = 360
CHECKS = (1, 8, 32)


class AimNet(nn.Module):
    """Rank each integer speed and heading relative to the direct bearing."""

    def __init__(self):
        super().__init__()
        self.encoder = nn.Sequential(
            nn.Conv2d(6, 16, 3, stride=2, padding=1),
            nn.ReLU(),
            nn.Conv2d(16, 24, 3, stride=2, padding=1),
            nn.ReLU(),
            nn.Conv2d(24, 32, 3, stride=2, padding=1),
            nn.ReLU(),
            nn.Flatten(),
        )
        spatial_size = 32 * ((HEIGHT + 7) // 8) * ((WIDTH + 7) // 8)
        self.head = nn.Sequential(
            nn.Linear(spatial_size + 4, 96),
            nn.ReLU(),
            nn.Linear(96, SPEEDS * ANGLES),
        )

    def forward(self, board, positions):
        return self.head(torch.cat((self.encoder(board), positions), dim=1))


@dataclass
class Examples:
    board: torch.Tensor
    positions: torch.Tensor
    ticks: torch.Tensor
    identities: list[tuple[int, int, int, int]]
    shard_hashes: dict[str, str]

    @property
    def layouts(self):
        return sorted({seed for seed, _, _, _ in self.identities})


def relative_ticks(impacts, victim, bearing):
    """Zero means the checked shot failed to hit this target first."""
    ticks = np.where(impacts[:, :, 0] == victim, impacts[:, :, 1], 0)
    return np.roll(ticks, -bearing, axis=1)


def load_split(directory):
    boards, positions, ticks, identities = [], [], [], []
    seen = set()
    hashes = {}
    for path in sorted(directory.glob("*.json")):
        payload = path.read_bytes()
        layout = json.loads(payload)
        if (
            layout["schema"] != 1
            or layout["field_mode"] != "oracle"
            or layout["field_shape"] != [3, HEIGHT, WIDTH]
            or layout["speeds"] != [SPEED_MIN, SPEED_MAX]
            or layout["angles"] != [-180, 179]
            or layout["max_flight_ticks"] != 179
        ):
            raise ValueError(f"{path}: incompatible aim-data schema")
        seed = layout["seed"]
        if seed in seen:
            raise ValueError(f"{path}: duplicate layout seed {seed}")
        seen.add(seed)
        hashes[str(seed)] = hashlib.sha256(payload).hexdigest()
        field = np.asarray(layout["field"], dtype=np.float32).reshape(3, HEIGHT, WIDTH)
        for index, case in enumerate(layout["cases"]):
            impacts = np.asarray(
                [entry if entry is not None else (0, 0) for entry in case["impacts"]],
                dtype=np.int16,
            ).reshape(SPEEDS, ANGLES, 2)
            shooter = next(player for player in case["players"] if player["id"] == case["shooter"])
            for target in case["players"]:
                if target["id"] == shooter["id"]:
                    continue
                board = np.zeros((6, HEIGHT, WIDTH), dtype=np.float32)
                board[:3] = field
                for player in case["players"]:
                    row, col = player["cell"]
                    channel = 3 if player == shooter else 4 if player == target else 5
                    board[channel, row, col] = 1.0
                boards.append(board)
                positions.append(shooter["normalized_position"] + target["normalized_position"])
                bearing = target["bearing_degrees"]
                ticks.append(relative_ticks(impacts, target["id"], bearing).flatten())
                identities.append((seed, index, target["id"], bearing))
    if not identities:
        raise ValueError(f"{directory}: no targeting examples")
    return Examples(
        torch.from_numpy(np.stack(boards)),
        torch.tensor(positions, dtype=torch.float32),
        torch.from_numpy(np.stack(ticks)),
        identities,
        hashes,
    )


def bearing_order():
    """Try headings close to the direct bearing, fastest shots first within a heading."""
    angles = sorted(range(ANGLES), key=lambda angle: abs(angle - ANGLES // 2))
    return torch.tensor(
        [speed * ANGLES + angle for angle in angles for speed in reversed(range(SPEEDS))]
    )


def hybrid_order(baseline, learned):
    rows = []
    for ranked in learned.tolist():
        interleaved = dict.fromkeys(
            action for pair in zip(baseline, ranked) for action in pair
        )
        rows.append(list(interleaved)[: CHECKS[-1]])
    return torch.tensor(rows)


def score_order(ticks, order):
    checked = ticks.gather(1, order[:, : CHECKS[-1]])
    hits = checked > 0
    solved = hits.any(dim=1)
    first = hits.to(torch.int64).argmax(dim=1, keepdim=True)
    first_ticks = checked.gather(1, first).flatten()[solved]
    first_speeds = order.gather(1, first).flatten()[solved] // ANGLES + SPEED_MIN
    return {
        "hits": {str(n): int(hits[:, :n].any(dim=1).sum()) for n in CHECKS},
        "first_hit_ticks_median": float(np.median(first_ticks.numpy())) if solved.any() else None,
        "first_hit_energy_median": float(np.median(first_speeds.numpy())) if solved.any() else None,
    }


@torch.inference_mode()
def top_proposals(model, examples, device, batch_size):
    model.eval()
    rows = []
    for start in range(0, len(examples.ticks), batch_size):
        batch = slice(start, start + batch_size)
        scores = model(examples.board[batch].to(device), examples.positions[batch].to(device))
        rows.append(scores.topk(CHECKS[-1], dim=1).indices.cpu())
    return torch.cat(rows)


def train(args, train_set, validation):
    device = torch.device(args.device)
    dtype = {"fp32": None, "bf16": torch.bfloat16, "fp16": torch.float16}[args.precision]
    if dtype is not None and device.type != "cuda":
        raise ValueError("mixed precision training requires CUDA")
    torch.manual_seed(args.seed)
    model = AimNet().to(device)
    optimizer = torch.optim.AdamW(model.parameters(), lr=1e-3)
    scaler = torch.amp.GradScaler("cuda", enabled=dtype == torch.float16)
    positive = int((train_set.ticks > 0).sum())
    if not positive:
        raise ValueError("training split has no verified hits")
    weight = torch.tensor(min(500.0, train_set.ticks.numel() / positive - 1), device=device)
    best_hits = -1
    history = []
    for epoch in range(args.epochs):
        model.train()
        losses = []
        for batch in torch.randperm(len(train_set.ticks)).split(args.batch_size):
            board = train_set.board[batch].to(device)
            positions = train_set.positions[batch].to(device)
            labels = (train_set.ticks[batch] > 0).to(device, dtype=torch.float32)
            optimizer.zero_grad(set_to_none=True)
            with torch.autocast(device.type, dtype=dtype, enabled=dtype is not None):
                logits = model(board, positions)
            loss = F.binary_cross_entropy_with_logits(logits.float(), labels, pos_weight=weight)
            scaler.scale(loss).backward()
            scaler.step(optimizer)
            scaler.update()
            losses.append(loss.detach())
        ranked = top_proposals(model, validation, device, args.batch_size)
        hit_count = score_order(validation.ticks, ranked)["hits"][str(CHECKS[-1])]
        history.append(
            {
                "epoch": epoch + 1,
                "loss": float(torch.stack(losses).mean()),
                "validation_hits_at_32": hit_count,
            }
        )
        if hit_count > best_hits:
            best_hits = hit_count
            best_epoch = epoch + 1
            best_weights = {name: value.detach().cpu().clone() for name, value in model.state_dict().items()}
    model.load_state_dict(best_weights)
    return model, history, best_epoch


def evaluate(model, split, device, batch_size):
    learned = top_proposals(model, split, device, batch_size)
    bearing = bearing_order()[: CHECKS[-1]]
    orders = {
        "bearing": bearing.expand_as(learned),
        "learned": learned,
        "hybrid": hybrid_order(bearing.tolist(), learned),
    }
    return {
        "targets": len(split.ticks),
        "lattice_solvable": int((split.ticks > 0).any(dim=1).sum()),
        "layouts": split.layouts,
        **{name: score_order(split.ticks, order) for name, order in orders.items()},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path, help="directory with train, validation and test JSON shards")
    parser.add_argument("checkpoint", type=Path)
    parser.add_argument("--device", choices=("cpu", "mps", "cuda"), default="cpu")
    parser.add_argument("--precision", choices=("fp32", "bf16", "fp16"), default="fp32")
    parser.add_argument("--epochs", type=int, default=25)
    parser.add_argument("--batch-size", type=int, default=32)
    parser.add_argument("--threads", type=int, default=2)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument(
        "--evaluate-test", action="store_true", help="score a frozen checkpoint on reserved layouts"
    )
    args = parser.parse_args()
    if min(args.epochs, args.batch_size, args.threads) < 1:
        parser.error("epochs, batch size, and threads must be positive")
    torch.set_num_threads(args.threads)
    device = torch.device(args.device)
    if args.evaluate_test:
        checkpoint = torch.load(args.checkpoint, map_location="cpu", weights_only=True)
        if checkpoint["schema"] != 1:
            parser.error("incompatible targeting checkpoint")
        test = load_split(args.data / "test")
        known = set(checkpoint["layout_splits"]["train"] + checkpoint["layout_splits"]["validation"])
        if known.intersection(test.layouts):
            parser.error("test layout overlaps the checkpoint's training or validation layouts")
        model = AimNet().to(device)
        model.load_state_dict(checkpoint["weights"])
        print(json.dumps({
            "device": args.device,
            "test_shard_hashes": test.shard_hashes,
            "test": evaluate(model, test, device, args.batch_size),
        }, indent=2))
        return

    splits = {name: load_split(args.data / name) for name in ("train", "validation")}
    if set(splits["train"].layouts).intersection(splits["validation"].layouts):
        parser.error("a layout seed appears in both training and validation")
    started = time.perf_counter()
    model, history, best_epoch = train(args, splits["train"], splits["validation"])
    torch.save(
        {
            "schema": 1,
            "weights": {name: value.cpu() for name, value in model.state_dict().items()},
            "layout_splits": {name: split.layouts for name, split in splits.items()},
            "shard_hashes": {name: split.shard_hashes for name, split in splits.items()},
            "training": {
                "seed": args.seed,
                "device": args.device,
                "precision": args.precision,
                "epochs": args.epochs,
                "batch_size": args.batch_size,
                "threads": args.threads,
                "torch": str(torch.__version__),
                "trainer_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
            },
            "best_epoch": best_epoch,
        },
        args.checkpoint,
    )
    validation = evaluate(model, splits["validation"], device, args.batch_size)
    print(json.dumps({
        "device": args.device,
        "precision": args.precision,
        "train_targets": len(splits["train"].ticks),
        "best_epoch": best_epoch,
        "fit_and_evaluation_seconds": time.perf_counter() - started,
        "history": history,
        "validation": validation,
    }, indent=2))


if __name__ == "__main__":
    main()
