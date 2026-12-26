#!/usr/bin/env python3
"""Build historical Einsteinbot milestone binaries using a shared CARGO_TARGET_DIR.

    python3 scripts/timeline/build.py --bin-dir runs/timeline/bin --pilot
    python3 scripts/timeline/build.py --bin-dir runs/timeline/bin --all --anchor 31f7473

Uses a temporary git worktree so the main checkout is never modified. Sharing one
CARGO_TARGET_DIR across commits keeps incremental release rebuilds fast (~5-15 s each).
"""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
MANIFEST = HERE / "milestones.json"


def select_commits(manifest, args):
    commits = []
    if args.commits:
        commits.extend(args.commits)
    elif args.all:
        commits.extend(m["commit"] for m in manifest)
    elif args.pilot:
        commits.extend(m["commit"] for m in manifest if m.get("pilot"))
    else:
        raise SystemExit("specify one of --pilot, --all, or --commits")
    if args.anchor and args.anchor not in commits:
        commits.append(args.anchor)
    return commits


def build_commit(repo, commit, bin_dir, target_dir, worktree_root, force):
    out_bin = bin_dir / commit
    if out_bin.exists() and not force:
        print(f"[skip] {commit} already built at {out_bin}", flush=True)
        return
    wt = worktree_root / commit
    env = dict(os.environ, CARGO_TARGET_DIR=str(target_dir))
    subprocess.run(
        ["git", "-C", str(repo), "worktree", "add", "--detach", str(wt), commit],
        check=True,
    )
    try:
        print(f"[build] {commit} ...", flush=True)
        subprocess.run(
            ["cargo", "build", "--release", "--bin", "einsteinbot"],
            cwd=wt,
            env=env,
            check=True,
        )
        built = target_dir / "release" / "einsteinbot"
        shutil.copy2(built, out_bin)
        rev = subprocess.check_output(
            ["git", "-C", str(repo), "rev-parse", commit], text=True
        ).strip()
        (bin_dir / f"{commit}.rev").write_text(rev + "\n")
        print(f"[ok] {commit} -> {out_bin}", flush=True)
    finally:
        subprocess.run(
            ["git", "-C", str(repo), "worktree", "remove", "--force", str(wt)],
            check=False,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--target-dir", type=Path, default=None)
    parser.add_argument("--repo", type=Path, default=REPO)
    parser.add_argument("--manifest", type=Path, default=MANIFEST)
    parser.add_argument("--pilot", action="store_true")
    parser.add_argument("--all", action="store_true")
    parser.add_argument("--commits", nargs="+")
    parser.add_argument("--anchor", default="31f7473", help="also build anchor commit (empty to skip)")
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args()

    manifest = json.loads(args.manifest.read_text())
    commits = select_commits(manifest, args)
    bin_dir = args.bin_dir.resolve()
    bin_dir.mkdir(parents=True, exist_ok=True)
    target_dir = (args.target_dir or (bin_dir.parent / "target")).resolve()
    target_dir.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="ein-timeline-wt-") as tmp:
        wt_root = Path(tmp)
        for commit in commits:
            build_commit(args.repo, commit, bin_dir, target_dir, wt_root, args.force)


if __name__ == "__main__":
    main()
