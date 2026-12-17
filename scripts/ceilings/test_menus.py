import unittest

from menus import intercepts, restrict


class MenuTest(unittest.TestCase):
    def test_equal_cost_and_fastest_use_only_visible_predictions(self):
        choice = {"v": 9, "ticks": 50, "victim": 2}
        fast = {"v": 10, "ticks": 32, "victim": 2, "actual_victim": None}
        cheap = {"v": 8, "ticks": 40, "victim": 2, "actual_victim": 2}
        other = {"v": 9, "ticks": 15, "victim": 1}
        costly = {"v": 11, "ticks": 10, "victim": 2}
        row = {
            "energy": 10,
            "arms": {"fit": {"choice": choice, "menu": [fast, cheap, other, costly]}},
        }
        self.assertEqual(restrict(row, "equal")["arms"]["fit"]["menu"], [cheap, other])
        self.assertEqual(
            restrict(row, "fastsame")["arms"]["fit"], {"choice": fast, "menu": []}
        )

    def test_simultaneous_finishes_share_one_launch_opportunity(self):
        game = {"start": 0, "lives": {0: [], 1: [9], 2: [9]}, "own": 0, "rewards": []}
        rows = [
            {
                "clock": t,
                "own": 0,
                "arms": {
                    "fit": {
                        "us": us,
                        "menu": [],
                        "choice": {"actual_victim": v, "v": 6, "actual_ticks": 6},
                    }
                },
            }
            for t, us, v in [(0, 50000, 1), (17, 33333, 2)]
        ]
        self.assertEqual(intercepts(game, rows, "fit", True, True, 0), 1)
        rows[1]["arms"]["fit"]["us"] = 16667
        self.assertEqual(intercepts(game, rows, "fit", True, True, 0), 2)
