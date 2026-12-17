import unittest

from proposal import compare


def outcome(hits):
    return {
        "hits": [[hit, True] for hit in hits],
        "field_explored_rmse": 1,
        "field_explored_rmse_flat": 4,
        "field_unexplored_rmse": 2,
        "field_unexplored_rmse_flat": 4,
        "field_whole_rmse": 3,
        "field_whole_rmse_flat": 4,
        "recall2": 18,
        "spurious": 0,
        "future": [None, 3, 5],
    }


class ProposalTest(unittest.TestCase):
    def setUp(self):
        no = outcome([False] * 4)
        hit = outcome([True] * 4)
        trial = {
            "fit_ms": 100,
            "raw": hit,
            "12": {"cpu_ms": 30, "adopt": True, "old": no, "new": hit},
        }
        self.row = {
            "n": 96,
            "lag": 5,
            "unmatched": 1,
            "delay": [34, 35, 134, 135],
            "published": no,
            "60": trial,
            "96": trial,
        }

    def test_audit_latency_includes_lag_and_charges_only_new_fits(self):
        fresh = compare(self.row, False, 12)
        cached = compare(self.row, True, 12)
        self.assertEqual(fresh["audit"]["delayed"], 1)
        self.assertEqual(cached["audit"]["delayed"], 3)
        self.assertEqual(fresh["raw"]["delayed"], 2)

    def test_rejection_uses_published_map_including_its_commands(self):
        self.row["published"] = outcome([True, False, True, False])
        self.row["96"]["12"]["adopt"] = False
        result = compare(self.row, False, 12)
        self.assertEqual(result["audit"], result["base"])
        self.assertEqual(result["audit"]["hits"], 2)
