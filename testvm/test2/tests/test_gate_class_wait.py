"""A layer one host of a class runs, started by two runs at one key (gate.locked): a run waits for
the other's only when it could take its PASS (one tree and set: gate.adoptable), and then takes it from
whichever host of the class ran it, one that isn't its own too (gate.passed_since, rows_since); and
what the class's hosts say of a loop that only its own host's PASS answers.
The hosts are a fake's: their copies by path, their ledgers.  No host needed."""

import os
import shutil
import sys
import tempfile
import threading
import time
import types
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))   # (test_gate_class.py says why)
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import gate, ledger  # noqa: E402

INP = {"harness": {"testvm/x": "sha256:1"}}
T1, T2, T3, T4 = (f"2026-12-02T0{h}:00:00Z" for h in (5, 6, 7, 8))
A, B = "a" * 40, "b" * 40


def linux(h):
    return f"gate:loop:linux@{h}"


class Farm(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-gatewait-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.copies, self.ledgers, self.down, self.asked, self.logs = {}, {}, set(), [], []
        for p in (mock.patch.object(gate, "LOCK_POLL_S", 0.05), mock.patch.dict(os.environ)):
            p.start()
            self.addCleanup(p.stop)
        os.environ.pop(gate.ADOPT_ENV, None)

    def script(self, host, script, data, timeout=None):
        """ROWS_SCRIPT's answer on HOST, which has a copy of the tree or not (test_gate_adopt.Read runs it)."""
        self.asked.append(host)
        if host in self.down:
            raise RuntimeError(f"{host}: script exit 255: No route to host")
        q = data["rows_of"]
        return {"tree": self.copies.get((host, data["copy"])),
                "lines": [ledger.encode(dict(r, c=ledger.row_c(r))).decode() for r in self.ledgers.get(host, [])
                          if r["cell"] == q["cell"] and r["t"] >= q["since"]]}

    def env(self, run, hosts, commit=A, set_name="rel18", rule="changed:harness"):
        """RUN on HOSTS, whose private copies of COMMIT it has made."""
        path = f"/home/m/copy/{commit[:7]}"
        for h in hosts:
            self.copies[h, path] = {"commit": commit, "dirty": {}}

        def plan_cell(c):
            return types.SimpleNamespace(cell=c, rule=rule, reasons=[], inp={c.split("@")[1]: INP})
        return types.SimpleNamespace(
            run=run, mac_root=self.d, rows=[], set_name=set_name, copy={h: path for h in hosts}, copy_id=commit[:7], commit=commit,
            layers=gate.load_layers(), log=self.logs.append, plan_cell=plan_cell, host_for=lambda c: c.split("@")[1],
            io=types.SimpleNamespace(script=self.script), host_root="/x/test2", copy_root="/home/m/copy")

    def write(self, env, host, t, verdict="PASS", **kw):
        r = {"v": 1, "id": f"{host}-{t}", "cell": linux(host), "host": host, "kind": "run", "verdict": verdict, "valid": True, "inputs": INP,
             "commit": env.commit, "committed": True, "dirty": {}, "t": t, "start": t, "run": env.run, "needs": {},
             "meta": {"set": env.set_name}}
        self.ledgers.setdefault(host, []).append(dict(r, **kw))

    def start(self, env, host):
        return gate.locked(env, linux(host), lambda: {"outcome": "ran", "host": host})

    def beside(self, first, host, second, verdict="PASS"):
        """SECOND's loop on cage, started while FIRST's runs on HOST (with VERDICT): (its entry, whether it waited)."""
        began, end, got = threading.Event(), threading.Event(), {}

        def run_it():
            began.set()
            end.wait(30)
            self.write(first, host, T1, verdict)
            return {"outcome": "ran"}
        a = threading.Thread(target=gate.locked, args=(first, linux(host), run_it))
        b = threading.Thread(target=lambda: got.update(self.start(second, "cage")))
        a.start()
        try:
            self.assertTrue(began.wait(30))
            b.start()
            t0 = time.time()
            while b.is_alive() and time.time() - t0 < 30 and not any("waiting for it" in x for x in self.logs):
                time.sleep(0.02)
            waited = b.is_alive()
        finally:
            end.set()
            a.join(30)
            b.join(30)
        return got, waited


class Waits(Farm):
    def test_for_a_pass_it_can_take_on_a_host_of_its_own_or_not(self):
        for host in ("copland", "czerny"):
            with self.subTest(host):
                self.ledgers.clear()
                self.logs.clear()
                got, waited = self.beside(self.env("t2g-1", ["chopin", "copland", "cage", "czerny"]), host,
                                          self.env("t2g-2", ["chopin", "copland", "cage"]))
                self.assertEqual((waited, got["outcome"], got["host"], got["adopted_from"]), (True, "adopted", host, "t2g-1"))
                self.assertEqual(got["reasons"], [f"{host}'s PASS stands: {host}-{T1}, run t2g-1's, since the plan"])

    def test_not_for_one_it_could_not_take(self):
        """Another commit's, whose files differ where no key looks, and another set's of the same binaries."""
        mine = self.env("t2g-2", ["chopin", "copland", "cage"])
        for other in (self.env("t2g-1", ["copland"], commit=B), self.env("t2g-1", ["copland"], set_name="rel17")):
            got, waited = self.beside(other, "copland", mine)
            self.assertEqual((got, waited), ({"outcome": "ran", "host": "cage"}, False))
        self.assertEqual(self.start(mine, "cage"), {"outcome": "ran", "host": "cage"})      # nor taken once it is there

    def test_the_layers_that_test_no_set(self):
        env = self.env("t2g-1", ["cage"])
        self.assertEqual((gate.tested_set(env, "loop:linux"), gate.tested_set(env, "holt")), ("rel18", None))

    def test_a_failure_it_waited_for_runs_it_here(self):
        got, waited = self.beside(self.env("t2g-1", ["czerny"]), "czerny", self.env("t2g-2", ["cage"]), "FAIL")
        self.assertEqual((waited, got["outcome"]), (True, "ran"))


class HostsOutside(Farm):
    """What a run that names some of the small hosts sees of the others as it starts the layer."""

    def test_a_pass_there_since_the_plan_and_a_failure(self):
        other, mine = self.env("t2g-1", ["czerny"]), self.env("t2g-2", ["cage"])
        self.write(other, "czerny", T1)
        self.assertEqual(self.start(mine, "cage")["host"], "czerny")
        self.write(other, "czerny", T2, "FAIL")
        self.assertEqual(self.start(mine, "cage")["outcome"], "ran")
        self.write(other, "czerny", T3)
        self.assertEqual(self.start(mine, "cage")["rows"], [f"czerny-{T3}"])

    def test_one_with_no_copy_of_this_tree(self):
        """No run of this tree has run there, so its PASS is none to take; a failure there is one all the same."""
        other, mine, third = self.env("t2g-1", ["copland"]), self.env("t2g-2", ["cage"]), self.env("t2g-3", ["czerny"], commit=B)
        self.write(other, "copland", T1)
        self.write(third, "czerny", T2)
        self.assertEqual(self.start(mine, "cage")["rows"], [f"copland-{T1}"])
        self.assertEqual(sorted(self.asked), ["cage", "choubox", "copland", "czerny"])
        self.write(third, "czerny", T3, "FAIL")
        self.assertEqual(self.start(mine, "cage"), {"outcome": "ran", "host": "cage"})
        self.write(other, "copland", T4)
        self.assertEqual(self.start(mine, "cage")["rows"], [f"copland-{T4}"])

    def test_one_that_cant_be_asked_may_have_failed(self):
        """One of the run's own hosts or not: it runs."""
        self.write(self.env("t2g-1", ["copland"]), "copland", T1)
        for hosts in (["cage"], ["cage", "czerny"]):
            env = self.env("t2g-2", hosts)
            self.assertEqual(self.start(env, "cage")["host"], "copland")
            self.down.add("czerny")
            self.assertEqual(self.start(env, "cage"), {"outcome": "ran", "host": "cage"})
            self.assertIn("czerny's ledger can't be read", self.logs[-1])
            self.down.clear()


class OwnHostOnly(Farm):
    """A loop that is due for a reason of its own host's (gate.OWN_ONLY): only that host's PASS answers it, but a
    failure on any host of the class counts."""

    def each_rule(self, test):
        """TEST(another run on cage, this one on cage with its loop due by the rule, one of another commit on czerny)."""
        for rule in gate.OWN_ONLY:
            with self.subTest(rule):
                self.ledgers, self.down, self.asked = {}, set(), []
                test(self.env("t2g-1", ["cage"]), self.env("t2g-2", ["cage"], rule=rule), self.env("t2g-3", ["czerny"], commit=B))

    def test_a_failure_on_another_host_keeps_its_force(self):
        def test(other, mine, third):
            self.write(other, "cage", T1)
            self.assertEqual(self.start(mine, "cage")["rows"], [f"cage-{T1}"])
            self.assertEqual(sorted(self.asked), ["cage", "choubox", "copland", "czerny"])
            for kw in (dict(inputs={"harness": {}}), dict(verdict="HARNESS"), dict(valid=False)):     # these say nothing of this test
                self.ledgers["czerny"] = []
                self.write(third, "czerny", T2, **dict(dict(verdict="FAIL"), **kw))
                self.assertEqual(self.start(mine, "cage")["outcome"], "adopted", kw)
            for bad in ("FAIL", "FLAKY-FAIL"):
                self.ledgers["czerny"] = []
                self.write(third, "czerny", T2, bad)
                self.assertEqual(self.start(mine, "cage"), {"outcome": "ran", "host": "cage"}, bad)
            self.write(other, "cage", T3)
            self.assertEqual(self.start(mine, "cage")["rows"], [f"cage-{T3}"])
        self.each_rule(test)

    def test_one_the_plan_knew_too(self):
        """It may be older than the rows the hosts are asked for now, and the PASS of a run begun before it."""
        def test(other, mine, third):
            self.write(third, "czerny", T1, "FAIL")
            bad, = self.ledgers["czerny"]
            mine.rows = [bad, dict(bad, id="newer", cell="gate:holt", verdict="PASS", t=T3)]
            self.write(other, "cage", T4, start="2026-12-02T04:00:00Z")
            self.assertEqual(self.start(mine, "cage"), {"outcome": "ran", "host": "cage"})
            self.write(other, "cage", T4, start=T2, id="since")
            self.assertEqual(self.start(mine, "cage")["rows"], ["since"])
        self.each_rule(test)

    def test_another_hosts_pass_is_none_to_take(self):
        def test(_, mine, __):
            self.write(self.env("t2g-1", ["czerny"]), "czerny", T1)
            self.assertEqual(self.start(mine, "cage"), {"outcome": "ran", "host": "cage"})
            self.assertEqual(self.asked, ["cage"])      # with none to take, no other host is asked
        self.each_rule(test)

    def test_a_host_that_cant_be_asked_may_have_failed(self):
        def test(other, mine, _):
            self.write(other, "cage", T1)
            self.down.add("copland")
            self.assertEqual(self.start(mine, "cage"), {"outcome": "ran", "host": "cage"})
            self.assertIn("copland's ledger can't be read", self.logs[-1])
        self.each_rule(test)


if __name__ == "__main__":
    unittest.main()
