import unittest

import numpy as np

from aim_rank import evaluate, fit_logistic, probabilities


class HitConfidenceTests(unittest.TestCase):
    def test_learns_the_direction_of_hit_probability(self):
        x = np.array([[-3.0], [-2.0], [-1.0], [1.0], [2.0], [3.0]])
        weights = fit_logistic(x, np.array([1.0, 1.0, 1.0, 0.0, 0.0, 0.0]))
        low, middle, high = probabilities(np.array([[-2.0], [0.0], [2.0]]), weights)
        self.assertGreater(low, 0.8)
        self.assertAlmostEqual(middle, 0.5)
        self.assertLess(high, 0.2)

    def test_energy_penalty_can_select_the_slower_cheaper_shot(self):
        shots = [
            {"flight_ticks": 10, "miss_distance": 0.0, "velocity": 20, "hit": True},
            {"flight_ticks": 20, "miss_distance": 0.0, "velocity": 5, "hit": True},
        ]
        decision = {"paths_fitted": 10, "noise_scale": 0.0, "candidates": shots}
        layouts = {"layout": {"world": "game", "decisions": [decision]}}
        report = evaluate(
            layouts, np.zeros(5), np.ones(5), np.zeros(6), 0.5, energy_penalty=0.01,
        )["game"]
        self.assertEqual(report["learned_energy"], 5)
        self.assertEqual(report["learned_predicted_ticks"], 20)
        self.assertEqual(report["brier"], 0.25)
