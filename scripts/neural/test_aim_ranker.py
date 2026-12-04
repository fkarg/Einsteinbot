import unittest

from aim_ranker import choose, shortlist


def shot(velocity, ticks, *, doom=0.0, score=None):
    return {"velocity": velocity, "flight_ticks": ticks - 1, "wait_ticks": 0, "victim_doom": doom,
            "victim_bounty": None, "score": ticks if score is None else score}


class RerankPolicyTests(unittest.TestCase):
    def test_reserved_slots_take_the_best_shots_of_unrepresented_ranges(self):
        shots = [shot(5, 20), shot(6, 22), shot(7, 25), shot(30, 100), shot(31, 105)]
        self.assertEqual(shortlist(shots, 3, 0), [0, 1, 2])
        self.assertEqual(shortlist(shots, 3, 1), [0, 1, 3])

    def test_the_model_orders_the_shortlist_and_skips_doomed_victims(self):
        decision = {"candidates": [shot(5, 20), shot(6, 30, doom=0.5), shot(7, 40), shot(8, 50)]}
        policy = {"k": 3, "reserved": 0, "time_weight": 1.0, "floor": 0.01}
        # The heuristic takes the first undoomed shot; the model prefers the likelier long one.
        self.assertEqual(choose(decision, None, policy), 0)
        self.assertEqual(choose(decision, [0.2, 0.99, 0.99, 0.99], policy), 2)
        # Outside the shortlist only the heuristic order counts.
        self.assertEqual(choose(decision, [0.01, 0.99, 0.01, 0.99], policy), 0)


if __name__ == "__main__":
    unittest.main()
