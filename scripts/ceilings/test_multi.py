import unittest

from multi_stats import choose


class Choice(unittest.TestCase):
    def test_require_same_victim_without_extra_energy_or_false_confirmation(self):
        # Predictions are [fresh, prior, extend, thin]. Truth is never an input.
        original = [5, 28, [1, None, 1, None]]
        choices = [
            original,
            [6, 12, [1, 1, 1, 1]],
            [5, 16, [2, 2, 2, 2]],
            [4, 17, [None, 1, 1, 1]],
            [5, 19, [1, 1, 2, 1]],
        ]
        self.assertEqual(choose(choices, (1,)), 4)
        self.assertEqual(choose(choices, (2,)), 0)

    def test_avoid_slower_replacement_or_tie(self):
        choices = [
            [5, 18, [1, None, 1, None]],
            [4, 19, [1, 1, 1, 1]],
            [4, 15, [1, 1, None, None]],
        ]
        self.assertEqual(choose(choices, (1, 2, 3)), 0)


class Skip(unittest.TestCase):
    def test_skip_only_with_disagreement_and_shortage(self):
        from multi_wait import skip

        original = [9, 12, [3, None, 2, 1]]
        self.assertTrue(skip(original, 9, "reserve"))
        self.assertFalse(skip(original, 19, "reserve"))
        self.assertFalse(skip([9, 12, [3, 3, 2, 1]], 9, "reserve"))

    def test_recharge_and_reset_exclude_adverse_late_hits(self):
        from multi_wait import score

        # A miss costs 15 on tick zero. The next 6-unit hit becomes
        # affordable on tick 15, with impact on the final tick of life.
        game = {"lives": {"1": [20], "2": [16]}, "own": 1, "launches": []}
        menu = [
            (0, [15, 2, [2, 2, 2, 2]], [None, 2], 0),
            (14, [6, 2, [2, 2, 2, 2]], [2, 2], 0),
            (15, [6, 2, [2, 2, 2, 2]], [2, 2], 0),
            (21, [20, 2, [2, 2, 2, 2]], [2, 2], 0),
        ]
        self.assertEqual(score(game, menu, "base", 0), (3, 41, 2))
        menu[2] = (15, [6, 2, [2, 2, 2, 2]], [2, 2], 1)
        self.assertEqual(score(game, menu, "base", 0), (3, 41, 1))
