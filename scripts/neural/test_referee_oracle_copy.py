from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest


class RefereeOracleCopyTests(unittest.TestCase):
    def test_round_starts_one_ms_before_capture_and_source_stays_intact(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            capture = root / "capture.sqlite3"
            oracle = root / "oracle.sqlite3"
            referee = root / "server.log"
            with sqlite3.connect(capture) as db:
                db.executescript("""
                    create table events (capture_id, sequence, timestamp_unix_ms,
                                         bot_name, direction, event_type, event_json);
                    insert into events values (2, 0, 1001, null, 'inbound', 'shot_fin', '{}');
                    create table diagnostics (capture_id, timestamp_unix_ms, kind);
                    insert into diagnostics values (2, 1020, 'target_decision');
                    insert into diagnostics values (2, 8000, 'target_decision');
                """)
            referee.write_text(
                "REFEREE\tround_start\tround=1\twall_ms=1000\n"
                "REFEREE\tplanet\tround=1\tx=20\ty=30\tradius=10\tmass=12\n"
                "REFEREE\tround_end\tround=1\twall_ms=7000\n"
            )
            subprocess.run(
                [sys.executable, Path(__file__).with_name("referee_oracle_copy.py"),
                 capture, referee, oracle], check=True, capture_output=True,
            )
            with sqlite3.connect(oracle) as db:
                self.assertEqual(db.execute(
                    "select sequence,event_type from events order by sequence"
                ).fetchall(), [(-1, "planets"), (0, "shot_fin")])
                self.assertEqual(db.execute(
                    "select timestamp_unix_ms from diagnostics"
                ).fetchall(), [(1020,)])
            with sqlite3.connect(capture) as db:
                self.assertEqual(db.execute("select event_type from events").fetchall(), [("shot_fin",)])
                self.assertEqual(db.execute("select count(*) from diagnostics").fetchone(), (2,))
