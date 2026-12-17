import unittest

import numpy as np
from gp import interpolate, predict


class Test(unittest.TestCase):
    def test_derivative_kernel_changes_sign_away_from_pull(self):
        points = np.array([[0.0, 0.0], [1, 0], [0, 1], [1, 1]])
        rows = np.array([[0.0, 0.0, 1.0, 0.0]])
        result = predict(rows, points, (1.0,), noise=0.0, potential=True)
        a = np.exp(-0.5)
        np.testing.assert_allclose(
            result, [[1.0, 0.0], [0.0, 0.0], [a, 0.0], [0.0, -(a**2)]], atol=1e-12
        )
        plain = predict(rows, points, (1.0,), noise=0.0, potential=False)
        np.testing.assert_allclose(plain, [[1.0, 0.0], [a, 0.0], [a, 0.0], [a**2, 0.0]])

    def test_bilinear_interpolation_uses_y_major_raster(self):
        p = np.array([[0.25, 0.5]])
        field = np.array([[[0.0, 1.0], [2.0, 2.0]], [[4.0, 3.0], [6.0, 4.0]]])
        np.testing.assert_allclose(interpolate(field, p), [[2.5, 2.25]])
