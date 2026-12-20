import unittest

import directory


class LeaseTests(unittest.TestCase):
    def setUp(self):
        directory._leases.clear()

    def ask(self, node, map_id, now=0.0, **extra):
        return directory.lease({"id": node * 16, "slot_for": map_id, **extra}, now)

    def test_same_map_shares_a_slot(self):
        self.assertEqual(self.ask("a", "253"), (200, {"slot": 1}))
        self.assertEqual(self.ask("b", "253"), (200, {"slot": 1}))
        self.assertEqual(self.ask("c", "local_abc"), (200, {"slot": 2}))

    def test_expired_lease_frees_its_slot(self):
        self.ask("a", "253")
        self.assertEqual(self.ask("b", "999", now=directory.LEASE_TTL + 1), (200, {"slot": 1}))

    def test_release_frees_the_slot(self):
        self.ask("a", "253")
        directory.lease({"id": "a" * 16, "slot_for": "253"}, 0.0, departing=True)
        self.assertEqual(self.ask("b", "999"), (200, {"slot": 1}))

    def test_avoid_skips_slots_older_hosts_use(self):
        self.assertEqual(self.ask("a", "253", avoid=[1, 2, "x"]), (200, {"slot": 3}))

    def test_renewal_after_restart_keeps_its_slot(self):
        self.assertEqual(self.ask("a", "253", slot=5), (200, {"slot": 5}))
        # a taken slot is not handed over
        self.assertEqual(self.ask("b", "999", slot=5), (200, {"slot": 1}))

    def test_full(self):
        for n in range(directory.SLOTS):
            self.ask("a", f"m{n}")
        self.assertEqual(self.ask("a", "one_more")[0], 503)

    def test_bad_input(self):
        self.assertEqual(self.ask("a", "../x")[0], 400)
        self.assertEqual(directory.lease({"id": "nope", "slot_for": "253"}, 0.0)[0], 400)


if __name__ == "__main__":
    unittest.main()
