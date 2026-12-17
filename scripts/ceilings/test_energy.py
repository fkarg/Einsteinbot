import unittest

from energy import schedule, slots_for


class Schedule(unittest.TestCase):
    def test_cheaper_alternative_preserves_a_second_intercept(self):
        # (launch slot, own life, energy supply since reset, opponent life -> costs).
        slots = [(0, 0, 20, {1: 15, 2: 10}), (1, 0, 20, {2: 10})]
        self.assertEqual(schedule(slots), 1)
        self.assertEqual(schedule(slots, unlimited=True), 2)
        slots[0][3][1] = 10
        self.assertEqual(schedule(slots), 2)

    def test_my_reset_restores_budget_but_does_not_restore_enemy(self):
        slots = [(0, 0, 20, {1: 20}), (1, 1, 20, {1: 20})]
        self.assertEqual(schedule(slots), 1)
        slots[1][3][2] = 20
        self.assertEqual(schedule(slots), 2)

    def test_can_save_for_two_future_kills(self):
        slots = [(0, 0, 20, {1: 19}), (1, 0, 20, {2: 10}), (2, 0, 20, {3: 10})]
        self.assertEqual(schedule(slots), 2)
        self.assertEqual(schedule(slots, greedy=True), 1)

    def test_income_arrives_after_fire_and_lives_end_on_the_death_tick(self):
        game = {
            "start": 0,
            "own": 0,
            "lives": {0: [10], 1: [7], 2: [5]},
            "bal": [(1, 10, 5)],
            "rewards": [(0, 3, 2)],
        }
        hit = {"v": 22, "actual_victim": 1, "actual_ticks": 4}
        row = {"clock": 0, "own": 0, "arms": {"fit": {"menu": [hit], "choice": None}}}
        slots = slots_for(game, [row], "fit", 3)
        self.assertEqual(slots, [(3, 0, 20.2, {(1, 0): 22})])
        self.assertEqual(schedule(slots), 0)
        self.assertEqual(
            slots_for(game, [row], "fit", 4), [(4, 0, 22 + 4 / 15, {(1, 0): 22})]
        )
        self.assertEqual(slots_for(game, [row], "fit", 5), [(5, 0, 22 + 5 / 15, {})])
        self.assertEqual(slots_for(game, [row], "fit", 11), [])
