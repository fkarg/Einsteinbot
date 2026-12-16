import unittest

from bounty_replay import choose, compare_menu


class BountyReplayTests(unittest.TestCase):
    def setUp(self):
        # The 31-tick detour is worth taking at full bounty (38 ticks),
        # but not at 0.6 (26 ticks). Both shots are affordable.
        self.hits = [
            dict(victim=2, velocity=9, angle_degrees=90, flight_ticks=61, miss_distance=0,
                 victim_bounty=1, score=22.876905, victim_doom=0),
            dict(victim=3, velocity=8, angle_degrees=30, flight_ticks=30, miss_distance=0,
                 victim_bounty=0, score=30, victim_doom=0),
        ]

    def test_disclosed_hits_only_score_the_selected_pair(self):
        labels = [dict(h, hit=i == 0) for i, h in enumerate(self.hits)]
        counts = compare_menu(self.hits, labels, 0.6)
        self.assertEqual((counts["base_hits"], counts["trial_hits"], counts["flight_delta"],
                          counts["speed_delta"], counts["changed"]), (True, False, -31, -1, True))
        for shot in labels:
            shot["hit"] = not shot["hit"]
        counts = compare_menu(self.hits, labels, 0.6)
        self.assertEqual((counts["base_hits"], counts["trial_hits"], counts["flight_delta"],
                          counts["speed_delta"], counts["changed"]), (False, True, -31, -1, True))

    def test_missing_label_does_not_make_another_candidate_win(self):
        self.assertIsNone(compare_menu(self.hits, [dict(self.hits[1], hit=True)], 0.6))

    def test_exclude_incompatible_scores_and_doomed_targets(self):
        self.hits[0]["victim_doom"] = 0.04
        self.assertEqual(choose(self.hits, 1), self.hits[1])
        self.hits[1]["score"] = 24
        self.assertIsNone(choose(self.hits, 0.6))

    def test_race_requires_both_timing_labels(self):
        labels = [dict(h, hit=True, wasted=i == 0) for i, h in enumerate(self.hits)]
        counts = compare_menu(self.hits, labels, 0.6)
        self.assertEqual((counts["race_checked"], counts["race_gained"], counts["race_lost"]), (1, 1, 0))
        labels[1]["wasted"] = None
        counts = compare_menu(self.hits, labels, 0.6)
        self.assertEqual((counts["race_checked"], counts["base_hits"]), (0, 1))

    def test_gate_uses_original_flight_before_switching(self):
        labels = [dict(h, hit=True) for h in self.hits]
        self.assertTrue(compare_menu(self.hits, labels, 0.6, 61)["changed"])
        self.assertFalse(compare_menu(self.hits, labels, 0.6, 62)["changed"])
