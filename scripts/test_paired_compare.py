import random
import unittest

from paired_compare import compare, interaction, noise, cells, paired, value, wilcoxon_p


def run(arm, rep, world, sustained, recall=10):
    return {"arm": arm, "rep": rep, "world_arg": world,
            "r": {"paths": 32, "period_ms": 85, "recall2": recall,
                  "opening_quality": {"sustained_field_threshold_ms": sustained}}}


def panel(shift, layouts=20, repeats=2, seed=3):
    """Layout effects spread widely, repeat noise sd 3, and `shift` added to arm b."""
    rng = random.Random(seed)
    rows = []
    for layout in range(layouts):
        level = rng.uniform(300, 1000)
        for rep in range(repeats):
            rows.append(run("a", rep, f"synth:{layout}", level + rng.gauss(0, 3)))
            rows.append(run("b", rep, f"synth:{layout}", level + shift + rng.gauss(0, 3)))
    return rows


class PairedCompareTests(unittest.TestCase):
    def test_reads_nested_and_flat_rows_and_censors_unreached_times(self):
        self.assertEqual(value(run("a", 1, "w", 700.0), "sustained_field_threshold_ms"), 700.0)
        self.assertEqual(value(run("a", 1, "w", None), "sustained_field_threshold_ms"), 2720.0)
        recorded = run("a", 1, "w", None)
        recorded["r"].update(period_ms=None, recorded_ms=2318)
        self.assertEqual(value(recorded, "sustained_field_threshold_ms"), 2318)
        flat = {"arm": "a", "rep": "1", "world": "capture:186:0", "recall2": 9,
                "polish": {"completed": 27}}
        self.assertEqual(value(flat, "recall2"), 9)
        self.assertEqual(value(flat, "polish.completed"), 27)
        self.assertIsNone(value(flat, "sustained_field_threshold_ms"))

    def test_pairing_removes_the_layout_spread(self):
        res = compare(panel(-20), "sustained_field_threshold_ms", "a", "b", boot=500)
        self.assertEqual(res["layouts"], 20)
        lo, hi = res["mean_ci"]
        self.assertTrue(lo < -20 < hi and hi < 0)
        self.assertEqual((res["better"], res["worse"]), (20, 0))
        self.assertLess(res["wilcoxon_p"], 0.001)
        self.assertAlmostEqual(res["within_sd"], 3, delta=1)

    def test_no_effect_is_not_significant(self):
        res = compare(panel(0), "sustained_field_threshold_ms", "a", "b", boot=500)
        lo, hi = res["mean_ci"]
        self.assertTrue(lo < 0 < hi)
        self.assertGreater(res["sign_flip_p"], 0.05)

    def test_recall_is_higher_better(self):
        rows = [run(arm, 0, f"w{i}", 500, recall=10 + (arm == "b")) for i in range(5) for arm in "ab"]
        res = compare(rows, "recall2", "a", "b", boot=100)
        self.assertEqual((res["better"], res["worse"]), (5, 0))

    def test_checkpoint_counts_reward_more_matches_and_fresher_maps(self):
        rows = [run(arm, 0, f"w{i}", 500) for i in range(5) for arm in "ab"]
        for row in rows:
            n = 10 + (row["arm"] == "b")
            row["r"]["at"] = {"160": {"recall15": n, "paths_fitted": n}}
        for field in ("recall15", "paths_fitted"):
            res = compare(rows, "at.160." + field, "a", "b", boot=100)
            self.assertEqual((res["better"], res["worse"]), (5, 0))

    def test_a_jumping_cell_is_flagged_and_kept_out_of_the_repeat_sd(self):
        rows = panel(0, layouts=8)
        rows += [run("a", 2, "synth:0", 2000.0)]
        res = compare(rows, "sustained_field_threshold_ms", "a", "b", boot=100)
        self.assertEqual([(w, a) for w, a, _ in res["jumpy_cells"]], [("synth:0", "a")])
        self.assertLess(res["within_sd"], 6)

    def test_interaction_separates_layout_dependent_effects_from_repeat_noise(self):
        rng = random.Random(5)
        rows = []
        for layout in range(200):
            effect = rng.gauss(0, 40)
            for rep in range(2):
                rows.append(run("a", rep, f"w{layout}", 500 + rng.gauss(0, 10)))
                rows.append(run("b", rep, f"w{layout}", 500 + effect + rng.gauss(0, 10)))
        by_world = cells(rows, "sustained_field_threshold_ms")
        within, _ = noise(by_world, ["a", "b"])
        between = interaction(paired(by_world, "a", "b"), within)
        self.assertAlmostEqual(within ** 0.5, 10, delta=1.5)
        self.assertAlmostEqual(between ** 0.5, 40, delta=8)

    def test_wilcoxon(self):
        self.assertEqual(wilcoxon_p([0, 0]), 1.0)
        self.assertLess(wilcoxon_p([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]), 0.01)
        self.assertGreater(wilcoxon_p([1, -2, 3, -4, 5, -6]), 0.5)

    def test_power_grows_with_layouts(self):
        res = compare(panel(0, layouts=30), "sustained_field_threshold_ms", "a", "b", boot=100,
                      effects=[3])
        sim = res["power"][0]["simulated"]
        self.assertLessEqual(sim[12], sim[80])
        self.assertGreater(sim[80], 0.8)
        self.assertGreater(res["power"][0]["layouts_needed"][1], res["power"][0]["layouts_needed"][4])


if __name__ == "__main__":
    unittest.main()
