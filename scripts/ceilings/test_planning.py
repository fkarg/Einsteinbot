import unittest

from planning import choose, future_values, replay


class Planning(unittest.TestCase):
    def test_future_value_can_save_energy_until_the_second_opportunity(self):
        # Each step has equal probability of a cheap or costly opportunity.
        # With one unit, only the cheap one fits. A second draw helps only
        # if the first one was costly and we waited.
        transitions = [(0, [(1, 0.8)]), (0, [(2, 1)])]
        values = future_values(transitions, 2)
        self.assertAlmostEqual(values[1][1], 0.4)
        self.assertAlmostEqual(values[2][1], 0.6)
        self.assertAlmostEqual(values[2][2], 1.1)

    def test_respawn_ends_the_value_of_savings(self):
        values = future_values([None, (1, [(3, 0.6)])], 1)
        self.assertEqual(values[1][:3], [0, 0, 0.3])

    def test_trade_speed_for_savings_without_looking_at_outcomes(self):
        fast = {"v": 9, "ticks": 20}
        cheap = {"v": 5, "ticks": 40}
        options = [(fast, 0.9), (cheap, 0.7)]
        values = future_values([(0, [(5, 0.5)])], 1)
        self.assertEqual(choose(options, 10, values[0]), fast)
        self.assertEqual(choose(options, 10, values[1]), cheap)
        self.assertEqual(choose(options, 9, values[1]), fast)
        self.assertIsNone(choose(options, 4, values[1]))

    def test_cost_of_miss_persists_until_own_death(self):
        game = {"own": 0, "lives": {"0": [40], "1": [], "2": []}, "rewards": []}

        def slot(step, victim, outcome):
            hit = {
                "v": 15,
                "ticks": 3,
                "victim": victim,
                "actual_victim": outcome,
                "actual_ticks": 3,
            }
            return step, [(hit, 1)]

        rows = [slot(0, 1, None), slot(20, 1, 1), slot(41, 2, 2), slot(220, 2, 2)]
        # First miss precludes the second shot. Reset funds the third,
        # and a second hit on the same recorded life earns no more credit.
        self.assertEqual(replay(game, rows, future_values([], 0)[0]), (1, 3))

    def test_wait_gate_keeps_the_greedy_target_if_both_policies_fire(self):
        game = {"own": 0, "lives": {"0": [], "1": [], "2": []}, "rewards": []}
        costly = {
            "v": 20,
            "ticks": 3,
            "victim": 1,
            "actual_victim": 1,
            "actual_ticks": 3,
        }
        cheap = {
            "v": 5,
            "ticks": 4,
            "victim": 2,
            "actual_victim": None,
            "actual_ticks": 4,
        }
        options = [(costly, 0.9), (cheap, 0.7)]
        values = future_values([(0, [(10, 0.5)])], 1)
        self.assertEqual(replay(game, [(0, options)], values[1]), (0, 1))
        self.assertEqual(replay(game, [(0, options)], values[1], mode="gate"), (1, 1))
        self.assertEqual(
            replay(game, [(0, [(costly, 0.3)])], values[1], mode="gate"), (0, 0)
        )
        self.assertEqual(
            replay(game, [(0, [(costly, 0.3)])], values[1], mode="force"), (1, 1)
        )
