import unittest

from projectile_slots import audit


def shot(kind, angle, velocity=8):
    return {"type": kind, "player_id": 1, "angle": angle, "velocity": velocity}


def death():
    return [
        *(shot("shot_begin", n + 0.125, velocity=3) for n in range(10)),
        {"type": "player_position", "player_id": 1},
    ]


class ProjectileSlotsTest(unittest.TestCase):
    def test_completed_slots_still_advance_the_death_burst_cutoff(self):
        events = []
        for n in range(1, 17):
            events.append(shot("shot_begin", n))
            if n != 11:
                events.append(shot("shot_fin", n))
        events += [shot("shot_begin", 17), *death()]

        result = audit(events, 1)
        self.assertEqual(result["next_launch_exposures"], 1)
        self.assertEqual(result["last_launch_marginal_losses"], 1)
        self.assertEqual(result["deaths_over_six_active"], 0)
        self.assertEqual(result["debris_evictions"], 1)
        self.assertEqual(result["ordinary_evictions"], 0)
        self.assertEqual(result["remaining"], 1)

    def test_normal_overwrite_and_death_burst_have_separate_counters(self):
        result = audit(
            [*(shot("shot_begin", n) for n in range(1, 18)), *death()], 1
        )
        self.assertEqual(result["ordinary_evictions"], 1)
        self.assertEqual(result["debris_evictions"], 10)
        self.assertEqual(result["deaths_over_six_active"], 1)
        self.assertEqual(result["remaining"], 6)
        self.assertEqual(result["max_active"], 16)


    def test_a_second_death_can_erase_a_shot_that_survived_the_first(self):
        result = audit([shot("shot_begin", 1), *death(), *death()], 1)
        self.assertEqual(result["deaths"], 2)
        self.assertEqual(result["debris_evictions"], 1)
        self.assertEqual(result["prior_life_debris_evictions"], 1)
        self.assertEqual(result["next_launch_exposures"], 0)
        self.assertEqual(result["last_launch_marginal_losses"], 0)
