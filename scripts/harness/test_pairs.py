import unittest

from pairs import mixed_field


class MixedFieldTests(unittest.TestCase):
    def test_build_order_and_separate_cpu_masks(self):
        self.assertEqual(
            mixed_field([3, 5, 7, 9, 11, 13], "baseline"),
            [
                ("Gravitoast", "gravitoast", [3, 5]),
                ("Bohr", "baseline", [7, 9]),
                ("Curie", "anchor", [11, 13]),
            ],
        )

    def test_rejects_empty_or_uneven_blocks(self):
        for size in (0, 1, 2, 4, 5, 7):
            with self.subTest(size=size), self.assertRaises(ValueError):
                mixed_field(list(range(size)), "baseline")
