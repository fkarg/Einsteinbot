import json
import sqlite3
import unittest

from launch_conversion import conversion


class ConversionTests(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE diagnostics(capture_id, sequence, timestamp_unix_ms, kind, data_json);
            CREATE TABLE events(timestamp_unix_ms, direction, event_type);
        """)

    def log(self, sequence, kind, data, capture=1):
        self.db.execute("INSERT INTO diagnostics VALUES (?, ?, ?, ?, ?)",
                        (capture, sequence, sequence * 10, kind, json.dumps(data)))

    def test_waits_and_expired_choices_are_not_sends(self):
        choice = dict(choice=dict(predicted_hit=True), firing=dict(held_ms=5),
                      search_duration_ms=40, aim_queue_delay_ms=3)
        self.log(1, "target_decision", choice)
        self.log(2, "target_discarded", dict(decision_sequence=1))
        self.log(3, "target_decision", dict(choice=None, decision=dict(wait_reason="low_energy")))
        self.log(4, "target_discarded", dict(reason="cancelled"))
        self.log(1, "target_decision", choice, capture=2)
        self.db.execute("INSERT INTO events VALUES (10, 'outbound', 'set_angle')")
        self.db.execute("INSERT INTO events VALUES (10, 'outbound', 'set_velocity')")
        counts = conversion(self.db, [(10, 40)])
        self.assertEqual(counts["aims"], 4)
        self.assertEqual(counts["discarded"], 2)
        self.assertEqual(counts["wait_low_energy"], 1)
        self.assertEqual(counts["choices"], 1)
        self.assertEqual(counts["sent"], 1)
        self.assertEqual(counts["choice_aim_ms"], 43)
        self.assertIsNone(counts["request_to_fire_ms"])

    def test_launch_timing_uses_controller_records_in_play_only(self):
        for i, limited in enumerate([False, True, None, False], 1):
            self.log(i, "shot_fired", dict(record=dict(
                plan=None if limited is None else dict(energy_limited=limited),
                aim_request_to_fire_ms=None if limited is None else 100 * i,
                sent_to_fire_ms=None if limited is None else 5 * i,
            )))
        counts = conversion(self.db, [(10, 10), (20, 30)])
        self.assertEqual(counts["launched"], 3)
        self.assertEqual(counts["timed"], 2)
        self.assertEqual(counts["request_to_fire_ms"], 150)
        self.assertEqual(counts["sent_to_fire_ms"], 7.5)
        self.assertEqual(counts["energy_limited_request_to_fire_ms"], 200)
        self.assertEqual(counts["ready_request_to_fire_ms"], 100)

    def test_opening_clock_can_include_the_pregame_pause(self):
        for i, elapsed in enumerate([5300, 40, 5100, 80], 1):
            self.log(i, "shot_fired", dict(record=dict(
                plan=dict(energy_limited=False), aim_request_to_fire_ms=elapsed,
                sent_to_fire_ms=20,
            )))
        counts = conversion(self.db, [(10, 20), (30, 40)])
        self.assertEqual(counts["after_opening_request_to_fire_ms"], 60)
