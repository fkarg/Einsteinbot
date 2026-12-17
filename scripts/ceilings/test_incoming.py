import unittest

from incoming import selectors


class Incoming(unittest.TestCase):
    def test_require_margin_to_change_maps_and_forget_old_votes(self):
        def row(pairs):
            return {
                "incoming": pairs,
                "pending": 0,
                "unmatched": 0,
                "ordinary": {"errors": []},
                "sparse": {"errors": []},
            }

        games = [
            row([(4, 1)]),
            row([(5, 1)]),
            row([(1, 2)] * 3),
            row([(1, 2)]),
            row([(3, 1)] * 4),
        ]
        self.assertEqual(
            [r["incoming"] for r in selectors(games)], [False, True, True, False, True]
        )
