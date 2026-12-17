import unittest

from complete import RULES, schedule


class TestCompleteness(unittest.TestCase):
    def test_decide_once_per_prefix_and_wait_for_publication(self):
        def row(ms, paths, available, low=False):
            return {
                "clock": ms,
                "k": paths,
                "n": available,
                "gate": "scale_below_threshold" if low else "magnitude_below_threshold",
            }

        uses, fits = schedule(
            [
                row(0, 96, 60),
                row(149, 100, 96),
                row(150, 100, 96, True),
                row(180, 130, 96, True),
                row(400, 150, 128),
            ],
            RULES["gate"],
            150,
        )
        self.assertEqual(uses, [False, False, True, True, False])
        self.assertEqual(fits, 1)
