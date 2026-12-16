import json
import sqlite3
import unittest

from bounties import audit_round, client_history, forecasts, leaders, matched_kills


def kill(step, killer, victim, bounty):
    return dict(step=step, killer=killer, victim=victim, bounty=bounty)


class BountyTests(unittest.TestCase):
    def test_tied_leaders_and_zero_start(self):
        self.assertEqual(leaders({0: (0, 0), 1: (0, 0)}), set())
        self.assertEqual(leaders({0: (3, -1), 1: (3, -1), 2: (3, -2)}), {0, 1})

    def test_refresh_uses_time_remaining_and_death_clears_bonus(self):
        # 3600 ticks leaves 16 before the first refresh. The same leader
        # can die twice within one period but awards a bonus only once.
        result = audit_round(range(3), 3600, [
            kill(1, 0, 1, 0), kill(2, 0, 1, 0), kill(3, 0, 1, 0),
            kill(15, 2, 0, 0), kill(16, 2, 0, 1), kill(17, 1, 0, 0),
        ])
        self.assertEqual(result["kills"], 6)
        self.assertEqual(result["awards"], 1)
        self.assertEqual(result["wrong_periodic"], 0)
        self.assertEqual(result["false_positive"], 1)

    def test_self_kill_clears_bonus_without_award(self):
        result = audit_round(range(2), 128, [
            kill(1, 0, 1, 0), kill(64, 0, 0, 1), kill(65, 1, 0, 0),
        ])
        self.assertEqual(result["kills"], 2)
        self.assertEqual(result["awards"], 0)
        self.assertEqual(result["wrong_periodic"], 0)

    def test_forecast_uses_only_leaders_known_at_decision_and_refresh_before_impact(self):
        # At step 10, player 0 leads with no active bonus. Two shots straddle
        # the refresh. A later lead change must not leak into either forecast.
        result = forecasts(range(3), 3600, [
            (1, 0, 1), (11, 2, 1), (12, 2, 0), (16, 1, 0),
        ], [(10, 2, 0, 1, 0), (10, 6, 0, 1, 0)])
        self.assertEqual(result["matched"], 2)
        self.assertEqual(result["recorded_errors"], 2)
        self.assertEqual(result["frozen_errors"], 0)
        self.assertEqual(result["leader_errors"], 2)
        self.assertEqual(result["forecast_errors"], 1)

    def test_wire_clock_and_matching_require_an_unambiguous_award(self):
        db = sqlite3.connect(":memory:")
        self.addCleanup(db.close)
        db.executescript("""
            CREATE TABLE events(capture_id, sequence, timestamp_unix_ms, event_type, event_json);
            CREATE TABLE diagnostics(capture_id, sequence, timestamp_unix_ms, kind, data_json);
        """)
        events = [
            (0, "player_position", dict(player_id=0, x=0, y=0)),
            (0, "player_position", dict(player_id=1, x=50, y=0)),
            (283, "shot_fin", dict(player_id=0, velocity=5, angle=20, points=[dict(x=49, y=0)])),
            (283, "player_position", dict(player_id=1, x=100, y=50)),
        ]
        for seq, (ts, kind, event) in enumerate(events):
            db.execute("INSERT INTO events VALUES (1, ?, ?, ?, ?)",
                       (seq, ts, kind, json.dumps({"event": event})))
        roster, deaths, finishes = client_history(db, 1, 0)
        self.assertEqual(set(roster), {0, 1})
        self.assertEqual(deaths, [(16, 0, 1)])
        choice = dict(velocity=5, angle_degrees=20, predicted_hit=True, predicted_victim=1,
                      wait_ticks=2, flight_ticks=10, victim_bounty=0)
        decision = dict(choice=choice, bot_state=dict(clock_ms=0, own_id=0))
        fire = dict(angle_degrees=20, record=dict(velocity=5))
        db.execute("INSERT INTO diagnostics VALUES (1, 1, 0, 'target_decision', ?)", (json.dumps(decision),))
        db.execute("INSERT INTO diagnostics VALUES (1, 2, 100, 'shot_fired', ?)", (json.dumps(fire),))
        event = dict(kill(16, 0, 1, 1), wall_ms=282)
        # Ten samples include launch, so the estimate is 2 + 9 + 4 ticks.
        self.assertEqual(list(matched_kills(db, 1, 0, [event], finishes)), [(0, 15, 1, 0, 1)])
        self.assertEqual(list(matched_kills(db, 1, 0, [event, event], finishes)), [])

    def test_unknown_duration_considers_all_whole_second_refresh_offsets(self):
        # A first kill at step 1 makes player 0 leader, but the bonus can
        # refresh only on multiples of four. By step 16, four of 16 possible
        # phases have refreshed. By step 64 all have.
        result = forecasts(range(3), None, [(1, 0, 1), (64, 2, 0)], [
            (2, 14, 0, 0, 0), (2, 62, 0, 0, 1),
        ])
        self.assertEqual(result["matched"], 2)
        self.assertEqual(result["forecast_errors"], 0)
        self.assertAlmostEqual(result["squared_error_sum"], 0.25 ** 2)

    def test_even_phase_split_retains_recorded_prediction(self):
        result = forecasts(range(3), None, [(1, 0, 1), (32, 2, 0)], [
            (2, 30, 0, 1, 1),
        ])
        self.assertEqual(result["forecast_errors"], 0)
        self.assertAlmostEqual(result["squared_error_sum"], 0.5 ** 2)
