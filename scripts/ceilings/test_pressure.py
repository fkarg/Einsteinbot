import unittest

from pressure import score


class Pressure(unittest.TestCase):
    def test_return_at_boundary_and_fallback_while_waiting(self):
        ordinary = {"hit": False, "fired": False, "fitted": 12}
        sparse = {"hit": True, "fired": True, "fitted": 8}
        rows = [
            {"n": 5, "ordinary": {**ordinary, "fitted": 3}, "sparse": None},
            {"n": 59, "ordinary": ordinary, "sparse": sparse},
            {"n": 60, "ordinary": ordinary, "sparse": sparse},
        ]
        self.assertEqual(score(rows, 60), 1)
        self.assertEqual(score(rows, 96), 2)
        self.assertEqual(score(rows, 0), 0)

    def test_return_when_within_one_path_after_30(self):
        from pressure import adaptive

        sparse = {"hit": True, "fitted": 16}

        def decision(n, lag):
            return {
                "n": n,
                "ordinary": {"hit": False, "fitted": n - lag},
                "sparse": sparse,
            }

        self.assertTrue(adaptive(decision(29, 0)))
        self.assertFalse(adaptive(decision(30, 1)))
        self.assertTrue(adaptive(decision(30, 2)))
        self.assertFalse(adaptive(decision(96, 2)))
