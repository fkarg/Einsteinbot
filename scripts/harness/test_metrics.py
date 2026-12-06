import sqlite3
import unittest

from metrics import budget_metrics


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
