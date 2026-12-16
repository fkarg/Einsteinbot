import unittest

from discovery_stalls import screen


def decision(n, gap=40, pending=2, unmatched=16):
    return {"map_belief": {"paths_fitted": n, "unmatched_contacts": unmatched,
                           "planets": [{"x": x, "y": 0, "radius": 20} for x in (0, gap)]},
            "map_pending_paths": pending}


class DiscoveryStalls(unittest.TestCase):
    def test_selects_first_stalled_decision_in_each_epoch(self):
        rows = [decision(63), decision(95), decision(96, pending=3),
                decision(97, unmatched=15), decision(98, pending=None), decision(99), decision(100)]
        rows += [dict(decision(n), map_epoch=1) for n in (112, 143, 144)]
        self.assertEqual([r["sequence"] for r in screen(enumerate(rows))], [5, 9])

    def test_overlap_can_freeze_discovery_before_the_plateau_is_visible(self):
        # The 516307 snapshot exceeded the five-unit rejection boundary by only 0.000018.
        rows = [decision(17, gap=35.000018), decision(24, gap=34.999982), decision(99, gap=35)]
        results = list(screen(enumerate(rows)))
        self.assertEqual([r["sequence"] for r in results], [1, 2])
        self.assertAlmostEqual(results[0]["max_overlap"], 5.000018)
        self.assertTrue(results[1]["stalled"])
