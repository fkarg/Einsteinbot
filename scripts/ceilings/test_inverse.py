import unittest

import numpy as np
from inverse import complete, field, split, windows


class Gravity(unittest.TestCase):
    def test_newton_and_jacobian(self):
        points = np.array([[0.0, 0.0], [0.0, 100.0]])
        p = np.array([[100.0, 0.0, 20.0]])
        g, j = field(points, p)
        np.testing.assert_allclose(g[0], [0.08, 0], atol=1e-14)
        np.testing.assert_allclose(
            j[:2], [[-0.0016, 0, 0.012], [0, 0.0008, 0]], atol=1e-14
        )

    def test_untimed_ending_and_duplicate_launch(self):
        _x, y = windows(
            [np.array([[1.0, 0.0], [1.0, 0.0], [2.0, 1.0], [4.0, 2.0], [10.0, 6.0]])]
        )
        np.testing.assert_equal(y, [[1.0, 0.0]])

    def test_one_missing_source(self):
        d = np.linspace(300, 700, 40)
        pts = np.stack((d, np.zeros_like(d)), axis=-1)
        p = np.array([[500.0, 100.0, 25.0]])
        y, _ = field(pts, p)
        m = complete(np.repeat(pts[None, :, :], 3, axis=0), y, np.empty((0, 3)), 1)
        np.testing.assert_allclose(m, p, atol=0.2)

    def test_diffuse_far_field_retains_mass_without_certifying_collision(self):
        points = np.array([[100.0, 100.0], [101.0, 100.0], [102.0, 100.0]])
        source = np.array([[500.0, 100.0, 25.0]])
        y, _ = field(points, source)
        nodes = np.repeat(points[None, :, :], 3, axis=0)
        result = split(nodes, y, source, source[:, :2], points)
        self.assertEqual(result["core"], [])
        self.assertAlmostEqual(result["shell"][0]["radius"], -318.4)
        self.assertEqual(result["shell"][0]["mass"], 1562.5)
        self.assertEqual(result["guard"][0]["radius"], 25.0)
