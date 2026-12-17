import unittest

from ensemble import score


class JointPrediction(unittest.TestCase):
    def test_shared_failure_is_not_an_independent_rescue(self):
        row = {
            "hit": [False, True],
            "logged": 2,
            "times": [15, 23],
            "v": [9, 8],
            "worlds": [[True, True], [False, False]],
        }
        got = score(row, "worlds")
        self.assertEqual(got["both"], 0)
        self.assertEqual(got["independent"], 0.25)
        self.assertEqual(got["gain"], 0)
        self.assertEqual(got["actual"], 1)

    def test_complementary_alternative_is_preferred_over_redundant_hit(self):
        row = {
            "hit": [False, False, True],
            "logged": 3,
            "times": [10, 11, 12],
            "v": [8, 8, 7],
            "worlds": [[True, True, False], [False, False, True]],
        }
        got = score(row, "worlds")
        self.assertEqual(got["backup_joint"], 1)
        self.assertEqual(got["backup_marginal"], 0)
        self.assertEqual(got["actual"], 0)

    def test_deadline_counts_launch_tick_and_honors_energy_wait(self):
        from ensemble import intercept

        game = {"start": 0, "own": 0, "lives": {"0": [4], "1": [5]}}
        row = {"clock": 0, "wait": 3, "search": 15, "arrivals": [[1, 3], [1, 4]]}
        self.assertEqual(intercept(game, row, 0, 0), (1, 0))
        self.assertIsNone(intercept(game, row, 1, 0))
        self.assertIsNone(intercept(game, row, 0, 90))
