import unittest

import numpy as np
import torch

from targeting import AimNet, bearing_order, relative_ticks, score_order


class TargetingTests(unittest.TestCase):
    def test_labels_wrap_around_direct_bearing_and_keep_first_victim(self):
        impacts = np.zeros((9, 360, 2), dtype=np.int16)
        impacts[0, 0] = (2, 20)  # -180 degrees, one degree past the direct bearing
        impacts[0, 359] = (3, 10)  # +179 degrees hit a blocker
        ticks = relative_ticks(impacts, victim=2, bearing=179)
        self.assertEqual(ticks[0, 181], 20)
        self.assertEqual(ticks[0, 180], 0)
        self.assertEqual(np.count_nonzero(ticks), 1)

    def test_exact_lattice_score_counts_first_hit_and_no_solution(self):
        order = bearing_order()
        ticks = torch.zeros(2, 9 * 360, dtype=torch.int16)
        ticks[0, order[7]] = 25
        result = score_order(ticks, order.unsqueeze(0).repeat(2, 1))
        self.assertEqual(result["hits"], {"1": 0, "8": 1, "32": 1})
        self.assertEqual(result["first_hit_ticks_median"], 25)
        self.assertEqual(result["first_hit_energy_median"], order[7].item() // 360 + 2)

    def test_model_outputs_one_logit_per_legal_launch_on_the_lattice(self):
        model = AimNet()
        field = torch.zeros(2, 6, 18, 32)
        positions = torch.zeros(2, 4)
        self.assertEqual(model(field, positions).shape, (2, 9 * 360))


if __name__ == "__main__":
    unittest.main()
