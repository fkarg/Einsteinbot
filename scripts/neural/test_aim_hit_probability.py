import unittest

import numpy as np

from aim_hit_probability import brier_parts, pick, smoothed


class SampledHitProbabilityTests(unittest.TestCase):
    def test_decomposition_is_exact_when_forecasts_are_constant_per_bin(self):
        p = np.array([0.05, 0.05, 0.05, 0.95, 0.95, 0.95, 0.55, 0.55])
        y = np.array([0, 0, 1, 1, 1, 0, 1, 0])
        parts = brier_parts(p, y)
        self.assertAlmostEqual(
            parts["brier"],
            parts["reliability"] - parts["resolution"] + parts["uncertainty"],
        )
        self.assertEqual([row["n"] for row in parts["table"] if row["n"]], [3, 2, 3])

    def test_live_score_trades_flight_time_against_log_probability(self):
        shots = [
            {"flight_ticks": 99, "miss_distance": 1.0, "score": 105.0},
            {"flight_ticks": 19, "miss_distance": 0.0, "score": 20.0},
        ]
        menu = {"candidates": shots}
        # 80 ticks shorter outweighs 55 ln(0.9 / 0.4) = 44.6 ticks...
        self.assertEqual(pick(menu, [0.9, 0.4], True), 1)
        # ...but not 55 ln(0.9 / 0.2) = 82.7; ranking by probability alone takes the first.
        self.assertEqual(pick(menu, [0.9, 0.2], True), 0)
        self.assertEqual(pick(menu, [0.9, 0.4], False), 0)

    def test_smoothing_keeps_estimates_inside_the_unit_interval(self):
        self.assertEqual(list(smoothed([0, 256], 256)), [0.5 / 257, 256.5 / 257])


if __name__ == "__main__":
    unittest.main()
