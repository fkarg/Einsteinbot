import unittest

from discovery_panel import settled_metrics


class DiscoveryPanel(unittest.TestCase):
    def test_checkpoints_are_keyed_by_actual_path_count(self):
        rows = [{"paths": 8, "field_explored_rmse": 1, "field_explored_rmse_flat": 4},
                {"paths": 11, "field_explored_rmse": 3, "field_explored_rmse_flat": 0}]
        metrics = settled_metrics(rows)
        self.assertEqual(metrics["8"]["explored_ratio"], .25)
        self.assertIsNone(metrics["11"]["explored_ratio"])
        self.assertNotIn("12", metrics)


if __name__ == "__main__":
    unittest.main()
