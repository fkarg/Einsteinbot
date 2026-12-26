"""Unit tests for scripts/timeline tooling."""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE))

import relative as timeline_rel  # noqa: E402
import run as timeline_run  # noqa: E402
import score as timeline_score  # noqa: E402


class TestTimeline(unittest.TestCase):
    def test_manifest_commits_exist_and_ordered(self):
        manifest = json.loads((HERE / "milestones.json").read_text())
        self.assertEqual([m["index"] for m in manifest], list(range(1, len(manifest) + 1)))
        self.assertEqual(sum(1 for m in manifest if m["pilot"]), 3)
        for m in manifest:
            out = subprocess.check_output(
                ["git", "-C", str(REPO), "rev-parse", "--verify", f"{m['commit']}^{{commit}}"],
                text=True,
            ).strip()
            self.assertTrue(out.startswith(m["commit"]))

    def test_allocate_lanes_16_physical_cores(self):
        # 16 physical cores, each with 2 SMT threads (like Ryzen 9 9950X3D)
        cores = [[i, i + 16] for i in range(16)]
        alloc, shared = timeline_run.allocate_lanes(cores, lanes=3, cand_cores=3, anchor_cores=1, toast_cores=1)
        self.assertEqual(len(alloc), 3)
        self.assertEqual(shared, "15,31")
        seen = set()
        for lane in alloc:
            self.assertEqual(len(lane["Cand"].split(",")), 6)
            self.assertEqual(len(lane["Anchor"].split(",")), 2)
            self.assertEqual(len(lane["Gravitoast"].split(",")), 2)
            self.assertEqual(lane["Dummy"], shared)
            for key in ("Cand", "Anchor", "Gravitoast"):
                cpus = set(lane[key].split(","))
                self.assertTrue(seen.isdisjoint(cpus))
                seen.update(cpus)
        self.assertEqual(len(seen), 30)

    def test_allocate_lanes_soft_and_relative(self):
        cores = [[i, i + 16] for i in range(16)]
        soft_alloc, soft_shared = timeline_run.allocate_lanes(cores, lanes=3, yardstick="soft")
        self.assertEqual(len(soft_alloc), 3)
        for lane in soft_alloc:
            self.assertNotIn("Anchor", lane)
            self.assertEqual(len(lane["Cand"].split(",")), 6)
            self.assertEqual(len(lane["Gravitoast"].split(",")), 2)
            self.assertEqual(lane["DummyA"], soft_shared)
            self.assertEqual(lane["DummyB"], soft_shared)

        rel_alloc, rel_shared = timeline_rel.allocate_relative_lanes(cores, lanes=3, bot_cores=1)
        self.assertEqual(len(rel_alloc), 3)
        seen = set()
        for lane in rel_alloc:
            for key in ("OldA", "OldB", "NewA", "NewB"):
                cpus = set(lane[key].split(","))
                self.assertEqual(len(cpus), 2)
                self.assertTrue(seen.isdisjoint(cpus))
                seen.update(cpus)
            self.assertEqual(lane["Dummy1"], rel_shared)
        self.assertEqual(len(seen), 24)

        manifest = json.loads((HERE / "milestones.json").read_text())
        pairs = timeline_rel.consecutive_pairs(manifest)
        self.assertEqual(len(pairs), len(manifest) - 1)
        self.assertEqual(pairs[0], ("dcc3629", "abfa6e2"))
        self.assertEqual(pairs[-1], ("7eff922", "31f7473"))

    def test_relative_runs_pool_the_same_pair(self):
        with tempfile.TemporaryDirectory() as tmp:
            for run, pairs in (("run12", ("a:b", "b:c")), ("run13", ("a:b", "b:c"))):
                for index, pair in enumerate(pairs, 1):
                    old, new = pair.split(":")
                    folder = Path(tmp) / run / f"{index:02d}-{old}-vs-{new}"
                    folder.mkdir(parents=True)
                    (folder / "pair.json").write_text(json.dumps({"old": {"commit": old}, "new": {"commit": new}}))
            groups = timeline_rel.pool_pairs([Path(tmp) / "run12", Path(tmp) / "run13"])
        self.assertEqual([[d.parent.name for d in dirs] for dirs in groups], [["run12", "run13"]] * 2)
        self.assertEqual([dirs[1].name for dirs in groups], ["01-a-vs-b", "02-b-vs-c"])

    def test_split_seeds(self):
        self.assertEqual(timeline_run.split_seeds(84000, 6, 3), [(84000, 2), (84002, 2), (84004, 2)])
        self.assertEqual(timeline_run.split_seeds(84000, 4, 3), [(84000, 2), (84002, 1), (84003, 1)])

    def test_measure_wrapper_records_cpu_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "Cand.cpu.json"
            res = subprocess.run(
                [sys.executable, str(HERE / "measure.py"), "--out", str(out), "--",
                 sys.executable, "-c", "sum(i*i for i in range(200000))"],
                check=True,
            )
            self.assertEqual(res.returncode, 0)
            data = json.loads(out.read_text())
            self.assertEqual(data["returncode"], 0)
            self.assertGreaterEqual(data["total_s"], 0.0)
            self.assertGreater(data["wall_s"], 0.0)

    def test_score_block_metrics(self):
        with tempfile.TemporaryDirectory() as tmp:
            bdir = Path(tmp) / "main-b0000"
            bdir.mkdir()
            block = {
                "block": 0,
                "slot": 0,
                "seed": 84000,
                "entries": [
                    {"name": "Cand", "argv": []},
                    {"name": "Anchor", "argv": []},
                    {"name": "Gravitoast", "argv": []},
                    {"name": "Dummy", "argv": []},
                ],
                "result": {
                    "seed": 84000,
                    "seconds": 60,
                    "ticks": 3600,
                    "players": [
                        {"slot": 0, "points": 4, "deaths": 2},
                        {"slot": 1, "points": 2, "deaths": 1},
                        {"slot": 2, "points": 1, "deaths": 1},
                        {"slot": 3, "points": 0, "deaths": 2},
                    ],
                    "hits": [
                        {"step": 600, "killer": 0, "victim": 3, "points": 1},   # early dummy kill
                        {"step": 1800, "killer": 0, "victim": 1, "points": 2},  # late real bounty kill
                        {"step": 2400, "killer": 0, "victim": 3, "points": 1},  # late dummy kill
                        {"step": 900, "killer": 1, "victim": 0, "points": 1},
                        {"step": 1500, "killer": 1, "victim": 2, "points": 1},
                        {"step": 2000, "killer": 2, "victim": 0, "points": 1},
                    ],
                    "summary": {
                        "players": [
                            {"id": 0, "shots": 10, "hits": 3, "kills": 3, "deaths": 2, "points": 4, "self_hits": 0, "overwritten": 2, "energy_spent": 100.0},
                            {"id": 1, "shots": 5, "hits": 2, "kills": 2, "deaths": 1, "points": 2, "self_hits": 0, "overwritten": 0, "energy_spent": 50.0},
                            {"id": 2, "shots": 4, "hits": 1, "kills": 1, "deaths": 1, "points": 1, "self_hits": 0, "overwritten": 1, "energy_spent": 60.0},
                            {"id": 3, "shots": 2, "hits": 0, "kills": 0, "deaths": 2, "points": 0, "self_hits": 0, "overwritten": 0, "energy_spent": 10.0},
                        ]
                    },
                },
            }
            (bdir / "block.json").write_text(json.dumps(block))
            (bdir / "Cand.cpu.json").write_text(json.dumps({"user_s": 40.0, "sys_s": 2.5, "total_s": 42.5, "wall_s": 60.1, "returncode": 0}))
            scored = timeline_score.score_block(bdir)
            c = scored["bots"]["Cand"]
            self.assertAlmostEqual(c["kills_per_min"], 3.0)
            self.assertAlmostEqual(c["kills_0_20"], 3.0)     # 1 kill in 1/3 min
            self.assertAlmostEqual(c["kills_20_60"], 3.0)    # 2 kills in 2/3 min
            self.assertAlmostEqual(c["real_kills_per_min"], 1.0)
            self.assertAlmostEqual(c["dummy_kills_per_min"], 2.0)
            self.assertAlmostEqual(c["points_per_min"], 4.0)
            self.assertAlmostEqual(c["deaths_per_min"], 2.0)
            self.assertAlmostEqual(c["shots_per_min"], 10.0)
            self.assertAlmostEqual(c["kills_per_shot"], 0.3)
            self.assertAlmostEqual(c["energy_per_shot"], 10.0)
            self.assertAlmostEqual(c["kills_per_100e"], 3.0)
            self.assertAlmostEqual(c["lost_pct"], 20.0)
            self.assertAlmostEqual(c["cpu_s"], 42.5)


if __name__ == "__main__":
    unittest.main()
