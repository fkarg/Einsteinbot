import math
import unittest

from analyze import compare


class PairedEvidenceTests(unittest.TestCase):
    def test_equal_weight_per_seed_after_averaging_repeats(self):
        rows = [{"world": seed, "arm": arm, "kills_per_min": value}
                for seed, baseline, trial in [(101, [10, 14], [6]), (102, [20], [21, 23]), (103, [9], [13])]
                for arm, values in [("base", baseline), ("trial", trial)] for value in values]
        result = compare(rows, "kills_per_min", "base", "trial", 100)
        # Per-seed differences are -6, +2, +4.
        self.assertEqual(result["pairs"], 3)
        self.assertEqual(result["mean_diff"], 0)
        self.assertEqual(result["median_diff"], 2)
        self.assertEqual(result["variance_diff"], 28)
        self.assertAlmostEqual(result["sd_diff"], math.sqrt(28))
        self.assertAlmostEqual(result["se_mean_diff"], math.sqrt(28 / 3))
        self.assertEqual(result["min_diff"], -6)
        self.assertEqual(result["min_world"], 101)
        self.assertEqual(result["max_diff"], 4)
        self.assertEqual(result["max_world"], 103)

    def test_one_seed_cannot_estimate_variance_or_mean_uncertainty(self):
        rows = [{"world": 42, "arm": arm, "k": k} for arm, k in [("base", 10), ("trial", 7)]]
        result = compare(rows, "k", "base", "trial", 100)
        self.assertEqual(result["median_diff"], -3)
        for key in ("variance_diff", "se_mean_diff"):
            self.assertIsNone(result[key])
