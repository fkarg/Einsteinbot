import unittest

from native_pairs import summarize
from native_scaling import interval


class PairedScores(unittest.TestCase):
    def test_equal_and_opposite_results_stay_paired_when_resampling(self):
        self.assertEqual(interval([[-9, 9], [-3, 3]]), [0, 0])

    def test_ties_count_in_median_and_have_their_own_column(self):
        median, _, mean, _, wins, ties, losses, low, high = summarize([-2, 0, 5])
        self.assertEqual(
            (median, mean, wins, ties, losses, low, high), (0, 1, 1, 1, 1, -2, 5)
        )
