import unittest

from aim_posterior import choose, mass, spearman


def shot(offset_mean, offset_sd, passed=100, velocity=10, hit=True):
    return {
        "velocity": velocity,
        "hit": hit,
        "hit_probability": {"spread": {"c": {
            "passed": passed, "offset_mean": offset_mean, "offset_sd": offset_sd,
        }}},
    }


class AimPosteriorTests(unittest.TestCase):
    def test_mass_prefers_centred_and_narrow_and_counts_blocked_samples(self):
        centred, _ = mass(shot(0.0, 2.0), "c", 100, 1.0)
        off, off_centred = mass(shot(3.0, 2.0), "c", 100, 1.0)
        wide, _ = mass(shot(0.0, 8.0), "c", 100, 1.0)
        half, _ = mass(shot(0.0, 2.0, passed=50), "c", 100, 1.0)
        self.assertGreater(centred, off)
        self.assertGreater(centred, wide)
        self.assertAlmostEqual(off_centred, centred)
        self.assertAlmostEqual(half, centred / 2)
        self.assertAlmostEqual(centred, 0.9545, places=3)  # +-2 sd

    def test_energy_penalty_trades_probability_for_velocity(self):
        menu = {"candidates": [shot(0, 1, velocity=40, hit=True), shot(0, 1, velocity=10, hit=False)]}
        self.assertEqual(choose([menu], [0.9, 0.6]), (1, 40))
        self.assertEqual(choose([menu], [0.9, 0.6], penalty=0.02), (0, 10))

    def test_spearman_is_rank_based(self):
        self.assertAlmostEqual(spearman([1, 2, 3, 4], [1, 4, 9, 100]), 1.0)
        self.assertIsNone(spearman([1, 1, 1], [1, 2, 3]))


if __name__ == "__main__":
    unittest.main()
