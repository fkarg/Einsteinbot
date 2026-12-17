import unittest

import numpy as np
from potential import regress


class Coarse(unittest.TestCase):
    def test_constant_direction_preserves_axis_at_training_point(self):
        record = {
            "nx": 9,
            "ny": 9,
            "cell": 15,
            "origin": [0.0, 0.0],
            "planets": [{"x": 0.0, "y": 0.0, "radius": 20.0}],
            "rows": [[60.0, 120.0, 0.5, -1.0]],
        }
        field = regress(record, True)
        self.assertEqual(field.shape, (9, 9, 2))
        np.testing.assert_array_equal(field[0, 0], [0.0, 0.0])
        np.testing.assert_allclose(field[8, 4], [0.5 / 1.01, -1.0 / 1.01])
        np.testing.assert_allclose(field[6, 4], (field[4, 4] + field[8, 4]) / 2.0)
