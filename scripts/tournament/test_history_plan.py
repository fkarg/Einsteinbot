import unittest
from collections import Counter, defaultdict

from history_plan import fixture_schedule


class PilotScheduleTests(unittest.TestCase):
    def test_pilot_matches_and_mirrors_layouts(self):
        games = fixture_schedule(85000, 12, 300, 3)
        self.assertEqual(len(games), 104)
        self.assertEqual(len({game["id"] for game in games}), 104)
        blocks = defaultdict(dict)
        for game in games:
            key = game["seed"], game["format"], game["passive_count"]
            blocks[key][game["orientation"]] = game
            self.assertEqual(game["settings"]["roundtime"], "300")
            self.assertEqual(game["settings"]["sendplanets"], "0")
        for (seed, format_, passive_count), arms in blocks.items():
            first, mirror = arms[0]["seats"], arms[1]["seats"]
            active_count = 4 if format_ == "ffa4" else 2
            self.assertEqual(len(first), active_count + passive_count)
            self.assertEqual(mirror[:active_count], [
                first[index ^ 1] for index in range(active_count)
            ])
            self.assertEqual(first[active_count:], mirror[active_count:])
            if format_ == "duel":
                for count in (2, 3, 4):
                    self.assertEqual(
                        first[:2], blocks[seed, "ffa4", count][0]["seats"][:2]
                    )
        first_duels = [
            tuple(seat["entrant"] for seat in game["seats"][:2])
            for game in games
            if game["format"] == "duel" and game["passive_count"] == 2
            and game["orientation"] == 0
        ]
        self.assertEqual(Counter(first_duels), {
            ("current", "savo"): 3, ("current", "gravitoast"): 3,
            ("anchor", "savo"): 3, ("anchor", "gravitoast"): 3,
        })

    def test_smoke_uses_all_entrants_and_the_maximum_lobby(self):
        games = fixture_schedule(84000, 1, 75, 3, smoke=True)
        self.assertEqual(
            {(g["format"], g["passive_count"], g["orientation"]) for g in games},
            {("ffa4", 4, 0), ("ffa4", 4, 1), ("duel", 2, 0), ("duel", 2, 1)},
        )
        self.assertEqual(
            {seat["entrant"] for game in games for seat in game["seats"]},
            {"current", "anchor", "savo", "gravitoast", "passive"},
        )


if __name__ == "__main__":
    unittest.main()
