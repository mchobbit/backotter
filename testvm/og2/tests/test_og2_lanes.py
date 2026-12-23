"""The grind lanes and their fit (ottergrind2.md §7.1), the net's state, placement."""

import json
import os
import unittest

import og2test
from og2lib import jobs as J, lanes as L


def U(cls, **kw):
    return J.unit(cls, f"t.{cls}", **kw)


def fill(table, host, live, units):
    """Place UNITS on HOST one after another; the ones that fit."""
    held = []
    for u in units:
        if L.fits(table, host, live, held, u)[0]:
            held.append(u)
    return held


class Fit(unittest.TestCase):
    """§7.1's "Fit" paragraph, line by line."""

    def setUp(self):
        self.t = L.Table()

    def test_every_lane_holds_its_slots_in_fuzz(self):
        for h in L.GRIND_HOSTS:
            for live in (True, False):
                s = self.t.lane(h, live)[0]
                got = fill(self.t, h, live, [U("fuzz") for _ in range(s + 2)])
                self.assertEqual(len(got), s, (h, live))

    def test_each_idle_lane_holds_one_vm_job_or_mutants_plus_fuzz(self):
        for h in L.GRIND_HOSTS:
            s = self.t.lane(h, False)[0]
            for big in ("faultguest", "guest", "rescuer", "mutants"):
                if not self.t.does(h, U(big)):
                    continue
                got = fill(self.t, h, False, [U(big)] + [U("fuzz") for _ in range(s)])
                self.assertEqual(got[0]["cls"], big, (h, big))
                self.assertEqual(sum(J.slots_of(u) for u in got), s, (h, big))

    def test_cinqcent_narrow_holds_one_vm_job(self):
        for vm in ("faultguest", "guest", "rescuer"):
            self.assertTrue(L.fits(self.t, "cinqcent", True, [], U(vm))[0], vm)
            ok, why = L.fits(self.t, "cinqcent", True, [U("rescuer")], U(vm))
            self.assertFalse(ok)

    def test_chopin_narrow_host_jobs_only_and_no_fault_guests(self):
        ok, why = L.fits(self.t, "chopin", True, [], U("guest"))
        self.assertFalse(ok)
        self.assertFalse(L.fits(self.t, "chopin", False, [], U("faultguest"))[0])   # chopin doesn't do S4
        self.assertFalse(L.fits(self.t, "copland", True, [], U("faultguest"))[0])   # narrow lane 0
        self.assertTrue(L.fits(self.t, "copland", False, [], U("faultguest"))[0])

    def test_host_jobs_bind_on_disk(self):
        got = fill(self.t, "copland", False, [U("prop") for _ in range(4)])
        self.assertEqual(len(got), 2)       # 3 GiB each against 8: D binds before slots

    def test_farm_slots(self):
        self.assertEqual(L.farm_slots(self.t, L.GRIND_HOSTS, True), 4)
        self.assertEqual(L.farm_slots(self.t, L.GRIND_HOSTS, False), 32)

    def test_placement_never_choubox_or_bigfoot(self):
        for h in ("choubox", "bigfoot"):
            for live in (True, False):
                for c in J.GRIND_CLASSES:
                    self.assertFalse(L.fits(self.t, h, live, [], U(c))[0], (h, c))
        host, why = L.place(self.t, ["choubox", "bigfoot"], {}, {}, U("fuzz"))
        self.assertIsNone(host)
        self.assertEqual(len(why), 2)

    def test_bb_props_not_on_chopin_and_san_only_big(self):
        bb = J.unit("prop", "bb.P8.ext4", tags=("bb", "root"))
        self.assertFalse(L.fits(self.t, "chopin", False, [], bb)[0])
        self.assertTrue(L.fits(self.t, "cinqcent", False, [], bb)[0])
        for h in ("copland", "cage", "czerny", "clementi"):
            self.assertFalse(L.fits(self.t, h, False, [], U("san"))[0], h)

    def test_place_prefers_room_then_pick_host_order(self):
        live = {"copland": [U("fuzz")]}
        h, _ = L.place(self.t, ["copland", "czerny"], {}, live, U("fuzz"))
        self.assertEqual(h, "czerny")
        h, _ = L.place(self.t, ["copland", "czerny"], {}, live, U("guest"), prefer=["copland", "czerny"])
        self.assertEqual(h, "copland")

    def test_lanes_json(self):
        p = os.path.join(og2test.HERE, "..", "..", "..", "nonexistent")
        with self.assertRaises(Exception):
            L.Table.load(p)


class NetState(og2test.Og2Case):
    def lock(self, fam, pid, shared=False):
        d = os.path.join(self.mac, "runs")
        if shared:
            self.write(f".lock-{fam}.d/pid-{pid}-ab.json", {"pid": pid, "run": f"t2-{fam}"}, base=d)
        else:
            self.write(f".lock-{fam}.json", {"pid": pid, "run": f"t2-{fam}"}, base=d)

    def test_idle_without_locks(self):
        self.assertEqual(L.net_state(["chopin", "cage"], self.mac), {"chopin": False, "cage": False})

    def test_a_live_family_lock_narrows_every_lane(self):
        self.lock("holt", 4242)
        alive = lambda p: int(p) == 4242
        self.assertEqual(L.net_state(["chopin", "cage"], self.mac, alive=alive), {"chopin": True, "cage": True})
        self.assertEqual(L.live_family_locks(self.mac, alive=alive)[0]["family"], "holt")
        self.assertEqual(L.net_state(["chopin"], self.mac, alive=lambda p: False), {"chopin": False})

    def test_shared_lock_and_og2_own_ignored(self):
        self.lock("stic", 7, shared=True)
        self.lock("og2", 8)
        fams = [x["family"] for x in L.live_family_locks(self.mac, alive=lambda p: True)]
        self.assertEqual(fams, ["stic"])

    def test_beacon_and_probe_narrow_their_hosts(self):
        self.write("batches/.running", {"pid": 99, "hosts": ["cage"], "running": [{"hosts": ["czerny"]}]},
                   base=self.mac)
        st = L.net_state(["chopin", "cage", "czerny", "copland"], self.mac, probes={"copland": {"beacon": True}},
                         alive=lambda p: True)
        self.assertEqual(st, {"chopin": False, "cage": True, "czerny": True, "copland": True})

    def states(self, runs):
        return {r["pid"]: (r["family"], r["run"], r["state"]) for r in runs}

    def test_net_runs_started_waiting_and_none(self):
        alive = lambda p: True
        self.assertEqual(L.net_runs(self.mac, alive=alive), [])            # none live: nothing has started
        self.lock("gate", 5)
        self.lock("stic", 6, shared=True)
        self.assertEqual(self.states(L.net_runs(self.mac, alive=alive)),
                         {5: ("gate", "t2-gate", "waiting"), 6: ("stic", "t2-stic", "waiting")})
        self.write("runs/t2-gate/cells-chopin.json", "{}", base=self.mac)
        self.assertEqual(self.states(L.net_runs(self.mac, alive=alive)),
                         {5: ("gate", "t2-gate", "started"), 6: ("stic", "t2-stic", "waiting")})

    def test_net_runs_remembers_the_ones_that_went(self):
        self.lock("gate", 5)
        self.lock("holt", 6)
        self.write("runs/t2-gate/cells-cage.json", "{}", base=self.mac)
        seen = L.net_runs(self.mac, alive=lambda p: True)
        got = self.states(L.net_runs(self.mac, seen, alive=lambda p: False))
        self.assertEqual(got, {5: ("gate", "t2-gate", "started"), 6: ("holt", "t2-holt", "ended")})
        self.assertEqual(L.net_runs(self.mac, alive=lambda p: False), [])   # never seen live: not ours to name

    def test_net_runs_one_run_with_two_locks_from_pending_to_its_id(self):
        d = os.path.join(self.mac, "runs")
        self.write(".lock-holt.d/pid-7-ab.json", {"pid": 7, "run": "pending"}, base=d)
        self.write(".lock-holt-bin-64dc.json", {"pid": 7, "run": "pending"}, base=d)
        seen = L.net_runs(self.mac, alive=lambda p: True)
        self.assertEqual(self.states(seen), {7: ("holt", None, "waiting")})
        self.write(".lock-holt.d/pid-7-ab.json", {"pid": 7, "run": "t2h-1"}, base=d)
        seen = L.net_runs(self.mac, seen, alive=lambda p: True)
        self.assertEqual(self.states(seen), {7: ("holt", "t2h-1", "waiting")})
        self.write("runs/t2h-1/cells-cage.json", "{}", base=self.mac)       # its first job, and it is over
        self.assertEqual(self.states(L.net_runs(self.mac, seen, alive=lambda p: False)),
                         {7: ("holt", "t2h-1", "started")})

    def test_net_runs_a_composites_host_jobs_are_its_childrens(self):
        st = "20261215T0138-a338"
        for fam in ("gate", "holt"):
            self.write(f".lock-{fam}.json", {"pid": 9, "run": f"t2w-{st}"}, base=os.path.join(self.mac, "runs"))
        self.assertEqual([r["state"] for r in L.net_runs(self.mac, alive=lambda p: True)], ["waiting"])
        self.write("runs/t2h-20261215T0138-ffff/cells-cage.json", "{}", base=self.mac)       # another's
        self.assertEqual([r["state"] for r in L.net_runs(self.mac, alive=lambda p: True)], ["waiting"])
        self.write(f"runs/t2g-{st}/cells-cage.json", "{}", base=self.mac)
        self.assertEqual([r["state"] for r in L.net_runs(self.mac, alive=lambda p: True)], ["started"])

    def test_lanes_file(self):
        p = self.write("lanes.json", json.dumps({"copland": {"narrow": [0, 0, 0], "wide": [2, 4, 6],
                                                             "does": ["fuzz"]}}))
        t = L.Table.load(p)
        self.assertEqual(t.lane("copland", False), (2, 4, 6))
        self.assertFalse(t.does("copland", U("prop")))
        self.assertEqual(t.lane("chopin", False), (0, 0.0, 0.0))


if __name__ == "__main__":
    unittest.main()
