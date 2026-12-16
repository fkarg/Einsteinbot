import unittest

from birth_alternatives import compare


class BirthAlternatives(unittest.TestCase):
    def test_rejected_first_fit_compares_backup_to_parent_on_shared_future(self):
        def result(error, errors):
            return {"field_explored_rmse": error, "field_explored_rmse_flat": 4,
                    "errors": errors, "recall2": 1, "spurious": 0}
        menu = {"n": 12, "gap": .1, "parent": result(2, [1, None, 4, 9] * 2),
                "labels": [{"gain": -1, "ms": 5, "result": result(1, [1] * 8)},
                           None, {"gain": 4, "ms": 3, "result": result(3, [0, 40, 4, 2] * 2)}]}
        row = compare(menu)
        self.assertEqual((row["winner"], row["gain"], row["field_delta"]), (3, 4, .25))
        self.assertEqual(row["pred8"], -2)
        self.assertIsNone(row["pred32"])
        self.assertIsNone(row["pred64"])
