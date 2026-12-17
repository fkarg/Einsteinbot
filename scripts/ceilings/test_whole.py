import io
import unittest
from contextlib import redirect_stdout

from whole import report


class HandoffTest(unittest.TestCase):
    def test_only_the_reversible_rule_can_return_to_sparse(self):
        def row(n, low):
            hit = {"hit": True, "paid": True, "cmd": [5, 0]}
            wait = {"hit": False, "paid": False, "cmd": None}
            return {
                "k": n,
                "low": low,
                "ordinary": wait,
                "sparse": wait,
                "polish": hit,
                "both": hit,
                "logged": wait,
                "pending": 0,
                "unmatched": 0,
            }

        game = [row(95, True), row(96, True), row(97, False)]
        output = io.StringIO()
        with redirect_stdout(output):
            report([game, game], 5, 100)
        totals = {
            r.split()[0]: r.split()[1] for r in output.getvalue().splitlines()[2:]
        }
        self.assertEqual(totals["gate"], "4")
        self.assertEqual(totals["once"], "2")
        self.assertEqual(totals["polish"], "6")
