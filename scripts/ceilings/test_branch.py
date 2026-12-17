"""Small command-stream tests for the isolated NewtonWars branch replay."""

import os
import subprocess
import unittest

from branch import replace_action, trace


class BranchTest(unittest.TestCase):
    def test_followup_inherits_original_speed(self):
        actions = ["ACTION 5 A 0 17 0", "ACTION 6 A 1 32 0", "ACTION 7 A 0 45 0"]
        self.assertEqual(
            replace_action(actions, 0, 9.0, 14, 12),
            [
                "ACTION 5 V 0 14 0",
                "ACTION 5 A 0 12 0",
                "ACTION 6 A 1 32 0",
                "ACTION 7 V 0 9.0 0",
                "ACTION 7 A 0 45 0",
            ],
        )
        self.assertEqual(replace_action(actions, 0, 9.0, None, None), actions[1:])

    def test_changed_missile_state_is_detected(self):
        a = trace(["FRAME 0 22", "FRAME 1 02"], 2)
        b = trace(["FRAME 0 22", "FRAME 1 24"], 2)
        self.assertNotEqual(a, b)

    @unittest.skipUnless(os.getenv("BRANCH"), "requires isolated server checkout")
    def test_real_recharge_at_recorded_steps(self):
        commands = "ACTION 0 J 0 0 0\nACTION 60 V 0 10 0\nACTION 60 A 0 0 0\nACTION 61 V 0 10.96 0\nACTION 61 A 0 17 0\n"
        out = subprocess.check_output(
            [
                os.environ["BRANCH"],
                "seed",
                "517132",
                "rate",
                "4",
                "startpause",
                "1",
                "roundtime",
                "1",
            ],
            input=commands,
            text=True,
        )
        frames, launches, kills = trace(out.splitlines(), 120)
        self.assertEqual(len(frames), 120)
        self.assertEqual(launches, [(60, 0, 10, 0), (75, 0, 10.96, 17)])
        self.assertEqual(kills, [])


if __name__ == "__main__":
    unittest.main()
