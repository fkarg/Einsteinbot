import unittest

from races import available, contact


class RaceAudit(unittest.TestCase):
    def test_crossing_between_points_uses_first_tick_within_radius_four(self):
        points = [{"x": x, "y": 2} for x in (0, 15, 30, 45)]
        self.assertEqual(contact(points, 22, 6), 2)
        self.assertIsNone(contact(points, 22, 6.01))

    def test_affordability_respects_reward_and_recharge(self):
        shot = {"sequence": 210, "aim_ms": 400}
        game = {"launches": [[210, 1000, 15, 1]], "bal": [], "rewards": []}
        self.assertEqual(available(shot, game), 250)
        game["rewards"] = [[202, 54, 6], [213, 61, 7]]
        self.assertEqual(available(shot, game), 100)
