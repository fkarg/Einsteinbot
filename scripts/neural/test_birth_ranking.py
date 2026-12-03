import unittest

import numpy as np

from birth_ranking import evaluate, fit_ranker


class BirthRankingTests(unittest.TestCase):
    def test_learned_order_recovers_exact_teacher_choice_outside_default_shortlist(self):
        features = np.array([
            [0.0, 0.0, 9.0, 200.0, 0.0],
            [1.0, 0.0, 8.0, 200.0, 0.0],
            [2.0, 0.0, 7.0, 200.0, 0.0],
            [3.0, 0.0, 20.0, 200.0, 0.0],
        ])
        train = [(features, np.array([3.0, 1.0, -np.inf, 15.0]))]
        weights = fit_ranker(train)
        held_out = [(features, np.array([5.0, 2.0, -np.inf, 20.0]))]
        report = evaluate(held_out, weights)
        self.assertEqual(report["baseline_best_in_top3"], 0)
        self.assertEqual(report["learned_best_in_top3"], 1)
        self.assertEqual(report["baseline_top1_accepts"], 1)
        self.assertEqual(report["learned_top1_accepts"], 1)
        self.assertEqual(report["random_expected_top1_accepts"], 0.75)
        self.assertEqual(report["random_expected_top3_accepts"], 1.0)
        self.assertEqual(report["random_expected_best_in_top3"], 0.75)
