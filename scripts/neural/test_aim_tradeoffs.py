import unittest

import numpy as np

from aim_tradeoffs import compare


class ThreeWayTradeoffTests(unittest.TestCase):
    def test_energy_and_time_both_change_a_probability_based_choice(self):
        shots = [
            {"hit": False, "velocity": 20, "flight_ticks": 50},
            {"hit": True, "velocity": 5, "flight_ticks": 60},
            {"hit": True, "velocity": 9, "flight_ticks": 48},
        ]
        test = {"layout": {"world": "game", "decisions": [{"candidates": shots}]}}
        result = compare(test, lambda _: np.asarray([0.60, 0.56, 0.55]))
        grid = {(r["energy_penalty"], r["tick_penalty"]): r for r in result["grid"]}
        self.assertEqual(grid[(0.0, 0.0)]["energy"], 20)
        self.assertEqual(grid[(0.005, 0.0)]["energy"], 5)
        self.assertEqual(grid[(0.005, 0.005)]["energy"], 9)
