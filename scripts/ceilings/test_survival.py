import unittest

from survival import bounds, choose, fit, follow, restrict_by_outcome, rival_ray


class Survival(unittest.TestCase):
    def test_censoring_contributes_only_exposure(self):
        rate = fit([((), (15, True)), ((), (16, False)), ((), (16, True))])
        # Include the smoothing prior (half an event over 15 ticks).
        self.assertAlmostEqual(rate((), 0), 1.5 / 60)
        self.assertAlmostEqual(rate((), 1), 1.5 / 17)

    def test_from_snapshot_life_not_rounded_clock(self):
        game = {"lives": {"1": [10, 20]}, "wins": [[1, 1]]}
        state = {"players": {"score": {"1": [0, 1]}}}
        self.assertEqual(follow(game, state, 1, 10), (10, False))
        game["wins"].clear()
        self.assertEqual(follow(game, state, 1, 10), (10, True))

    def test_common_censor_time_cannot_reverse_order(self):
        # Both hypothetical intercepts are later than our recorded kill.
        life = {1: (5, False), 2: (3, False)}
        self.assertEqual(bounds(life, (1, 10), (1, 8)), (0, 1))
        self.assertEqual(bounds(life, (1, 10), (2, 8)), (-1, 1))
        self.assertEqual(bounds(life, (1, 10), (1, 10)), (0, 0))
        self.assertEqual(bounds(life, (1, 10), (1, 5)), (0, 1))

    def test_y_axis_and_expired_threat(self):
        shot = {
            "launch": {"x": 0, "y": 500},
            "angle_degrees": 90,
            "velocity": 10,
            "begun_ms": 0,
        }
        self.assertTrue(rival_ray(shot, (0, 0), 0))
        self.assertFalse(rival_ray(shot, (0, 1000), 0))
        self.assertFalse(rival_ray(shot, (0, 0), 1000))

    def test_switch_uses_only_visible_ticks_and_price(self):
        slow = {"victim": 1, "ticks": 40, "v": 6, "actual_victim": 1}
        fast = {"victim": 1, "ticks": 20, "v": 9, "actual_victim": None}
        risk = {1: lambda t: 1 - t / 100}
        self.assertEqual(choose(slow, [fast], risk, 3, 9, "cost"), fast)
        self.assertEqual(choose(slow, [fast], risk, 3, 8, "cost"), slow)
        risk[1] = lambda t: 1 - t / 200
        self.assertEqual(choose(slow, [fast], risk, 3, 9, "cost"), slow)

    def test_delaying_success_is_allowed_only_if_savings_cover_risk(self):
        base = {"victim": 1, "ticks": 40, "v": 15}
        cheap = {"victim": 1, "ticks": 45, "v": 10}
        risky = {"victim": 1, "ticks": 95, "v": 9}
        other = {"victim": 2, "ticks": 10, "v": 3}
        risk = {1: lambda t: 1 - t / 100}
        self.assertEqual(
            choose(base, [cheap, risky, other], risk, 1, 16, "save"), cheap
        )

    def test_do_not_call_a_recovered_miss_a_saving(self):
        row = {
            "energy": 10,
            "arms": {
                "fit": {
                    "choice": {"v": 9, "actual_victim": 1, "actual_ticks": 9},
                    "menu": [{"v": 7, "actual_victim": 1, "actual_ticks": 3}],
                    "us": 1,
                }
            },
        }
        life = {1: (5, True)}
        self.assertEqual(
            restrict_by_outcome(row, life, 100, 0, "save")["arms"]["fit"]["menu"], []
        )
        self.assertEqual(
            restrict_by_outcome(row, life, 100, 0, "miss")["arms"]["fit"]["menu"],
            row["arms"]["fit"]["menu"],
        )

    def test_wait_does_not_grant_an_extra_shot(self):
        row = {"arms": {"fit": {"choice": None, "menu": [{"v": 9}]}}}
        self.assertEqual(
            restrict_by_outcome(row, {}, 100, 0, "all")["arms"]["fit"]["menu"], []
        )

    def test_charging_can_reverse_arrival_order(self):
        base = {"victim": 1, "ticks": 40, "v": 6}
        expensive = {"victim": 1, "ticks": 20, "v": 9}
        cheap = {"victim": 1, "ticks": 50, "v": 5}
        risk = {1: lambda t: 1 - t / 100}
        self.assertEqual(
            choose(base, [expensive, cheap], risk, 3, 9, "fast", balance=5), cheap
        )

    def test_live_wait_takes_precedence_over_reconstruction(self):
        from survival import launch

        self.assertEqual(launch({"v": 10, "wait": 7}, 3, 2), 7)
        self.assertEqual(launch({"v": 10, "wait": 2}, 3, 2), 3)
