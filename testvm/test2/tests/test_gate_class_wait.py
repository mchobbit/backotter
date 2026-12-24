"""A layer one host of a class runs, started by two runs at one key (gate.locked): a run waits for
the other's only when it could take its PASS (one tree and set: gate.adoptable), and then takes it from
whichever host of the class ran it, one that isn't its own too (gate.passed_since, rows_since).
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

from t2lib import gate  # noqa: E402

INP = {"harness": {"testvm/x": "sha256:1"}}
T1, T2, T3 = (f"2026-12-02T0{h}:00:00Z" for h in (5, 6, 7))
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
        """HOST_SCRIPT on HOST: from a copy there, or it fails as python does."""
        self.asked.append(host)
        tree = self.copies.get((host, data["test2"]))
        if tree is None or host in self.down:
            raise RuntimeError(f"{host}: script exit 1: No module named 't2lib'")
        q = data["rows_of"]
        return {"tree": tree, "rows_of": [r for r in self.ledgers.get(host, []) if r["cell"] == q["cell"] and r["t"] >= q["since"]]}

    def env(self, run, hosts, commit=A, set_name="rel18", rule="changed:harness"):
        """RUN on HOSTS, whose private copies of COMMIT it has made."""
        path = f"/home/m/copy/{commit[:7]}"
        for h in hosts:
            self.copies[h, path + "/testvm/test2"] = {"commit": commit, "dirty": {}}

        def plan_cell(c):
            return types.SimpleNamespace(cell=c, rule=rule, reasons=[], inp={c.split("@")[1]: INP})
        return types.SimpleNamespace(
            run=run, mac_root=self.d, rows=[], set_name=set_name, copy={h: path for h in hosts}, copy_id=commit[:7], commit=commit,
            layers=gate.load_layers(), log=self.logs.append, plan_cell=plan_cell, host_for=lambda c: c.split("@")[1],
            io=types.SimpleNamespace(script=self.script), host_root="/x/test2", copy_root="/home/m/copy")

    def write(self, env, host, t, verdict="PASS", **kw):
        r = {"id": f"{host}-{t}", "cell": linux(host), "host": host, "kind": "run", "verdict": verdict, "valid": True, "inputs": INP,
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

    def test_one_with_no_copy_of_this_tree_or_down_changes_nothing(self):
        """No run of this tree has run there; one that is off is asked too, and not waited for."""
        other, mine = self.env("t2g-1", ["copland"]), self.env("t2g-2", ["cage"])
        self.write(other, "copland", T1)
        self.write(self.env("t2g-3", ["czerny"], commit=B), "czerny", T1)
        self.down.add("choubox")
        self.assertEqual(self.start(mine, "cage")["host"], "copland")
        self.assertEqual(sorted(self.asked), ["cage", "choubox", "copland", "czerny"])
        # but one of its own hosts that can't be read may have failed: it runs
        both = self.env("t2g-2", ["cage", "czerny"])
        self.assertEqual(self.start(both, "cage")["host"], "copland")
        self.down.add("czerny")
        self.assertEqual(self.start(both, "cage"), {"outcome": "ran", "host": "cage"})
        self.assertIn("czerny's ledger can't be read", self.logs[-1])


if __name__ == "__main__":
    unittest.main()
