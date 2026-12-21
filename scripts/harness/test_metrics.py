import sqlite3
import unittest

from metrics import budget_metrics, replay_shot_ring


class BudgetMetricsTests(unittest.TestCase):
    def test_counts_wire_bytes_and_distinguishes_hit_deferrals(self):
        with sqlite3.connect(":memory:") as db:
            db.executescript("""
                CREATE TABLE events(timestamp_unix_ms, direction, event_type, event_json);
                CREATE TABLE diagnostics(timestamp_unix_ms, kind, data_json);
                INSERT INTO events VALUES
                    (1, 'outbound', 'set_angle', '{"event":{"angle":20.0}}'),
                    (2, 'outbound', 'set_velocity', '{"event":{"velocity":12.0}}'),
                    (2, 'outbound', 'set_angle', '{"event":{"angle":-14.125}}'),
                    (3, 'outbound', 'request_energy', '{}'),
                    (4, 'outbound', 'set_angle', '{"event":{"angle":3.0}}');
                INSERT INTO diagnostics VALUES
                    (1, 'byte_budget_deferred', '{"priority":"Hit"}'),
                    (3, 'byte_budget_deferred', '{"priority":"Hit"}'),
                    (3, 'byte_budget_deferred', '{"priority":"Routine"}');
            """)
            commands, deferrals = budget_metrics(db)
        self.assertEqual(
            commands,
            [(1, "set_angle", 3), (2, "set_velocity", 5), (2, "set_angle", 8),
             (3, "request_energy", 2), (4, "set_angle", 2)],
        )
        self.assertEqual(deferrals, [1, 3])


class ShotRingEvictionTests(unittest.TestCase):
    def test_tracks_debris_evictions_completed_flights_and_round_resets(self):
        # 7 deliberate launches in round 1: launch 1 finishes before death, launch 2 is overwritten
        # by the 10-debris death burst (7 + 10 - 16 = slot 1, wait: slot 1 already finished, so
        # add an 8th launch to push slot 2 into the eviction window).
        events = []
        for i in range(1, 9):
            events.append((i * 100, "shot_begin", float(i), 10.0, None))
        # Shot 1 finishes cleanly before the death burst arrives.
        events.append((900, "shot_fin", 1.0, 10.0, 48))
        # Own death fires 10 fractional-angle velocity-3 debris shots (slots 9..18 -> overwrites
        # slots 1 and 2; slot 1 already finished, so only slot 2 is evicted by debris).
        for j in range(10):
            events.append((1000, "shot_begin", j + 0.25, 3.0, None))
        # Shot 3 finishes after surviving the death burst.
        events.append((1500, "shot_fin", 3.0, 10.0, 72))
        # Round 2 resets the 16-slot ring: 17 deliberate launches overwrite launch 1 ordinarily.
        for i in range(1, 18):
            events.append((10_000 + i * 100, "shot_begin", float(i), 12.0, None))

        begins, fins, evictions = replay_shot_ring(
            events,
            slot_count=16,
            round_for=lambda ts: 1 if ts < 5000 else 2,
        )
        self.assertEqual(len(begins), 25)
        self.assertEqual(fins, [(100, 48), (300, 72)])
        self.assertEqual(evictions, [(200, True), (10_100, False)])
