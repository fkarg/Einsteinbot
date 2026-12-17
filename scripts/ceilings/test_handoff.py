import unittest

from handoff import choose


class Handoff(unittest.TestCase):
    def test_uses_only_arrivals_after_the_frozen_fit_and_before_dispatch(self):
        row = {"n": 30, "k": 33, "errors": [[1, 2]] * 3 + [[2, 1]] * 4}
        self.assertEqual(choose(row), "base")
        self.assertEqual(choose({**row, "k": 32}), "raw")
        self.assertEqual(choose({**row, "k": 37}), "raw")

    def test_missing_and_tied_predictions_preserve_fallback(self):
        row = {"n": 60, "k": 63, "errors": [[2, 1], [2, 1], [None, 1]]}
        self.assertEqual(choose(row), "base")
        row["errors"][-1] = [2, 1]
        self.assertEqual(choose(row), "raw")
        row.update(k=66, errors=[[2, 1], [1, 2]] * 3)
        self.assertEqual(choose(row), "base")

    def test_wait_for_new_checkpoint_before_switching(self):
        from handoff import delayed

        row = {"age_ms": 249, "raw": {"hit": True}, "paced": {"hit": False}}
        self.assertFalse(delayed(row, 250))
        row["age_ms"] = 250
        self.assertTrue(delayed(row, 250))
