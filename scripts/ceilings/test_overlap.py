import unittest

from overlap import proposals


class Mixed(unittest.TestCase):
    def test_midpoint_wraps_and_weight_favors_more_accurate(self):
        opts = proposals([8, 359.6], [8, 0.4], [3], [1], False)
        self.assertAlmostEqual(opts["mid"][1], 0)
        self.assertAlmostEqual(opts["weighted"][1], 0.2)
        self.assertEqual(opts["error"], [8, 0.4])

    def test_no_blend_of_unrelated_shots(self):
        for cmd in ([7, 1.0], [8, 2.1], None):
            opts = proposals([8, 1.0], cmd, [2], [3], True)
            self.assertEqual(opts["weighted"], [8, 1.0])
            self.assertEqual(opts["either"], cmd)
