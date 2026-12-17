import unittest

from duel_score import compare_offers


class DuelOffers(unittest.TestCase):
    def test_wait_can_reverse_the_value_of_a_shorter_flight(self):
        def hit(speed, flight, wait):
            return {
                "velocity": speed,
                "flight_ticks": flight,
                "wait_ticks": wait,
                "miss_distance": 0,
                "victim_bounty": None,
                "victim_doom": 0,
                "predicted_hit": True,
            }

        original = hit(9, 30, 0)

        def record(wait):
            return {
                "choice": original,
                "firing": {"trigger": "start"},
                "decision": {"top_hits": [original, hit(11, 20, wait)]},
            }

        result = compare_offers([record(11), record(10), record(9), record(0)])
        self.assertEqual(result["shorter_flight"], 4)
        self.assertEqual(result["earlier_after_wait"], 2)
        self.assertEqual(result["earlier_affordable"], 1)
        self.assertEqual(result["available_ticks"], 11)
