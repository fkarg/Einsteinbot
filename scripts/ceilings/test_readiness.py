import unittest

from readiness import prefer_sparse


class Readiness(unittest.TestCase):
    def test_require_lower_median_and_evidence_from_both_maps(self):
        for ordinary, sparse, expected in [
            ([4, 4, 4], [2, 1, 100], True),
            ([1], [1], False),
            ([], [1], False),
            ([1], [], False),
        ]:
            with self.subTest(ordinary=ordinary, sparse=sparse):
                row = {"ordinary": {"errors": ordinary}, "sparse": {"errors": sparse}}
                self.assertEqual(prefer_sparse(row), expected)
