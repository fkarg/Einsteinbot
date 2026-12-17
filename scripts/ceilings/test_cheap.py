import unittest

from cheap import choose, replay


class CheaperShot(unittest.TestCase):
    def test_arrival_includes_search_and_wait(self):
        original = {"victim": 4, "v": 10, "wait": 15, "ticks": 20}
        early = {"victim": 4, "v": 9, "wait": 0, "ticks": 30}
        late = {"victim": 4, "v": 6, "wait": 0, "ticks": 31}
        wrong = {"victim": 2, "v": 4, "wait": 0, "ticks": 15}
        self.assertEqual(choose(original, [late, wrong, early], 5, 0), early)
        self.assertEqual(choose(original, [late, wrong, early], 6, 0), original)

    def test_savings_advance_only_waits_before_respawn(self):
        first = {
            "victim": 2,
            "v": 10,
            "wait": 0,
            "ticks": 5,
            "actual_victim": 2,
            "actual_ticks": 5,
        }
        alt = dict(first, v=9)
        next_shot = dict(first, victim=3, wait=30, actual_victim=3)
        rows = [
            (0, 10, 5, 0, {2: 0}, first, [alt]),
            (0, 50, 5, 20, {3: 0}, next_shot, []),
            (1, 150, 5, 20, {3: 1}, next_shot, []),
        ]
        game = {"lives": {"2": [20], "3": [39, 139]}, "wins": []}
        result = replay(game, rows, 0)
        self.assertEqual(result["changed"], 1)
        self.assertEqual(result["saved"], 1)
        self.assertEqual(result["reusable"], 1)
        self.assertEqual(result["later_ticks"], 15)
        self.assertEqual(result["gain"], 1)

    def test_only_screened_candidates_preserve_the_geometric_victim(self):
        c = {
            "victim": 2,
            "v": 10,
            "wait": 0,
            "ticks": 5,
            "actual_victim": 2,
            "actual_ticks": 5,
        }
        alt = dict(c, v=8, miss=1.0, p=0.9, ticks=11, actual_ticks=11)
        miss = dict(alt, v=7, miss=1.1, actual_victim=None)
        uncertain = dict(alt, v=6, p=0.89, actual_victim=None)
        rows = [(0, 10, 5, 0, {2: 0}, c, [uncertain, miss, alt])]
        game = {"lives": {"2": [14]}, "wins": [[2, 0]]}
        strict = replay(game, rows, 6, screen=True)
        self.assertEqual(strict["saved"], 2)
        self.assertEqual(strict["gain"], -1)
        self.assertEqual(replay(game, rows, 6, grace=6, screen=True)["gain"], 0)
        self.assertEqual(replay(game, rows, 6, grace=6)["gain"], -1)
