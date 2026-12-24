"""A gate layer that another run has passed since this run's plan was made isn't run again
(gate.locked, taken_from, passed_since): as it starts, with its lock held, its host's ledger is
read again and a PASS of the same test is taken, unless T2_GATE_ADOPT=0; a fresh word's cell
always runs, and a failure keeps its force, on whichever host it was.  The layers one host of a
class runs are test_gate_class.py's.  No host needed."""

import contextlib
import fcntl
import io
import json
import os
import shutil
import sys
import tempfile
import threading
import time
import types
import unittest
from unittest import mock

# The farm these tests model: the host table as it was on 2026-11-28 (testvm/test2/tests/
# farm/hosts.json), before t2lib reads it.  A BKO_HOSTS_JSON already set wins.
FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import gate, ledger  # noqa: E402
import world  # noqa: E402

TREE = {"commit": "a" * 40, "dirty": {}}
INP = {"harness": {"testvm/x": "sha256:" + "1" * 64}}
LOOP, HOLT, SELF = "gate:loop:linux@chopin", "gate:holt", "gate:selftest"
FORKS = ["gate:fork:restic", "gate:fork:rustic_core", "gate:fork:rustic"]
PLACED = dict({HOLT: "cage", SELF: "mac"}, **{c: "copland" for c in FORKS})      # where the plan put each
HOSTS = ("chopin", "cinqcent", "copland", "cage", "czerny", "choubox")          # where another run may have put it
T1, T2, T3, T4 = (f"2026-12-02T0{h}:00:00Z" for h in (5, 6, 7, 8))              # after the plan


def host_of(cell):
    return cell.partition("@")[2] or PLACED[cell]


def row(cell, t, verdict="PASS", start=None, **kw):
    """A row another run wrote at T for CELL on its host, of the test this run would do."""
    r = {"id": f"{host_of(cell)}-{t}", "cell": cell, "host": host_of(cell), "family": "gate", "kind": "run", "verdict": verdict,
         "valid": True, "inputs": INP, "commit": "a" * 40, "dirty": {}, "committed": True, "meta": {"set": "rel18"},
         "t": t, "start": start or t, "run": "t2s-other", "needs": {"n": "PASS"}}
    return dict(r, **kw)


class Adoptable(unittest.TestCase):
    def ok(self, r, tree=TREE, set_name="rel18", run="t2g-me"):
        return gate.adoptable(r, tree, set_name, run)

    def test_the_same_commit_files_and_set(self):
        self.assertTrue(self.ok(row(LOOP, T1)))
        same = {"testvm/x.sh": "h1"}        # a known dirty tree, alike on both sides
        self.assertTrue(self.ok(row(LOOP, T1, dirty=same), tree=dict(TREE, dirty=dict(same))))
        self.assertTrue(self.ok(row(LOOP, T1, meta={"set": "rel17"}), set_name=None))   # a layer that tests no set
        for kw in (dict(commit="b" * 40), dict(dirty={"x": "1"}), dict(meta={"set": "rel17"}), dict(meta={}), dict(run="t2g-me")):
            self.assertFalse(self.ok(row(LOOP, T1, **kw)), kw)

    def test_a_tree_that_isnt_known_is_like_no_other(self):
        for tree in (None, {}, {"commit": None, "dirty": {}}, {"commit": "a" * 40, "dirty": None}, {"commit": "a" * 40}):
            for dirty in ({}, None):
                self.assertFalse(self.ok(row(LOOP, T1, dirty=dirty), tree=tree), tree)
        self.assertFalse(self.ok(row(LOOP, T1, dirty=None)))
        self.assertFalse(self.ok(row(LOOP, T1, commit=None), tree={"commit": None, "dirty": {}}))


class Fake(unittest.TestCase):
    """A run t2g-me whose plan knew the rows KNOWN; THERE: {host: what its ledger has now}."""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-gateadopt-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.logs, self.reads, self.ran, self.there = [], [], [], {}
        self.known = [row(LOOP, "2026-12-01T00:00:00Z", inputs={"harness": {}})]
        for p in (mock.patch.object(gate, "rows_since", self.rows_since), mock.patch.object(gate, "LOCK_POLL_S", 0.05),
                  mock.patch.dict(os.environ)):
            p.start()
            self.addCleanup(p.stop)
        os.environ.pop(gate.ADOPT_ENV, None)

    def rows_since(self, env, host, cell, since):
        self.reads.append((host, cell, since))
        rows = self.there.get(host, [])
        return (None, None) if rows is None else ([r for r in rows if r["cell"] == cell and r["t"] >= since], dict(TREE))

    def env(self, rule="changed:harness", inp=INP, **kw):
        def plan_cell(c):
            return types.SimpleNamespace(cell=c, rule=rule, reasons=["testvm/x 0->1"], inp={host_of(c): inp} if inp else {})
        e = dict(mac_root=self.d, run="t2g-me", set_name="rel18", layers=gate.load_layers(), rows=self.known, log=self.logs.append,
                 copy={h: "~/copy" for h in ("chopin", "cage", "copland")}, plan_cell=plan_cell, host_for=host_of)
        return types.SimpleNamespace(**dict(e, **kw))

    def go(self, cell=LOOP, *rows, env=None, **kw):
        """locked()'s entry for CELL with ROWS written on its host since the plan."""
        self.there[host_of(cell)] = list(rows)
        self.ran, self.reads = [], []
        return gate.locked(env or self.env(**kw), cell, lambda: self.ran.append(cell) or {"outcome": "ran"})


class Taken(Fake):
    def test_a_pass_since_the_plan_is_taken_with_no_wait(self):
        """A host's own loop, a fast layer where the plan placed it, and the Mac's self-test."""
        for cell in (LOOP, HOLT, SELF):
            e = self.go(cell, row(cell, T1), row(cell, T2, id="newest"))
            self.assertEqual(self.ran, [], cell)
            self.assertEqual((e["cell"], e["outcome"], e["verdict"], e["class"], e["valid"], e["rows"], e["host"], e["adopted_from"], e["rule"]),
                             (cell, "adopted", "PASS", "pass", True, ["newest"], host_of(cell), "t2s-other", "changed:harness"))
            self.assertEqual(e["reasons"], [f"{host_of(cell)}'s PASS stands: newest, run t2s-other's, since the plan", "testvm/x 0->1"])
            # where the plan may place it on any host, the others are asked too, after its own
            self.assertEqual(self.reads[0][:2], (host_of(cell), cell))
            self.assertEqual({r[:2] for r in self.reads[1:]}, {(h, HOLT) for h in HOSTS if h != "cage"} if cell == HOLT else set())
        self.assertIn("gate:loop:linux@chopin: chopin passed it at this key since the plan (newest, run t2s-other): not run again", self.logs)

    def test_its_line_says_what_the_run_that_got_it_said_first(self):
        """What was left unchecked, or waits for the user, is no less so for being taken."""
        stands = "{}'s PASS stands: {}, run t2s-other's, since the plan"
        for cell, note in ((LOOP, "no older restic-bko on chopin: snapshot identity SKIP"), (SELF, "unusual skips: 2 tests: needs bash (2)"),
                           (HOLT, "plan diff not yet accepted: 1 of 60 plans"), (HOLT, "unproven golden plans: a"),
                           (HOLT, "holt's tests: 81 ignored"), (LOOP, None)):
            r = row(cell, T1, note=note, extra={"say": "ignored 80 -> 81 since its last PASS"} if cell == HOLT else {})
            first = ["ignored 80 -> 81 since its last PASS"] * (cell == HOLT) + [note] * (note not in (None, "holt's tests: 81 ignored"))
            e = self.go(cell, r)
            self.assertEqual((e["reasons"], e["note"]), (first + [stands.format(host_of(cell), r["id"]), "testvm/x 0->1"], note))

    def test_it_asks_from_a_little_before_what_the_plan_knew(self):
        self.go(LOOP)
        self.assertEqual(self.reads, [("chopin", LOOP, "2026-11-30T23:50:00Z")])
        self.go(HOLT)       # (no row of cage's was known)
        self.assertEqual(self.reads, [("cage", HOLT, "")])

    def test_turned_off(self):
        for v, took in (("0", False), ("1", True), ("", True)):
            os.environ[gate.ADOPT_ENV] = v
            self.assertEqual(self.go(LOOP, row(LOOP, T1))["outcome"], "adopted" if took else "ran", repr(v))
            self.assertEqual(bool(self.reads), took)

    def test_a_fresh_words_cell_always_runs(self):
        """All, SweepTest2 and a layer named mean a run of their own; so does a run with no plan."""
        for rule in ("fresh:All", "fresh:Sweep", "fresh:names", "canary:carried", "stale", None):
            for cell in (LOOP, HOLT, SELF):
                self.assertEqual(self.go(cell, row(cell, T1), rule=rule), {"outcome": "ran"}, rule)
                self.assertEqual(self.reads, [])
        self.assertEqual(self.go(LOOP, row(LOOP, T1), env=self.env(plan_cell=lambda c: None)), {"outcome": "ran"})
        self.assertEqual(self.go(LOOP, row(LOOP, T1), inp=None), {"outcome": "ran"})

    def test_a_due_cell_of_any_other_rule_takes_it(self):
        for rule in ("changed:bin+harness", "changed:key", "changed:unmapped", "new", "pass-uncommitted"):
            self.assertEqual(self.go(HOLT, row(HOLT, T1), rule=rule)["outcome"], "adopted", rule)

    def test_what_is_not_a_pass_of_this_test(self):
        for kw in (dict(verdict="HARNESS"), dict(valid=False), dict(inputs={"harness": {"testvm/x": "sha256:" + "2" * 64}}), dict(kind="carried"),
                   dict(commit="b" * 40), dict(dirty={"testvm/x": "1"}), dict(dirty=None), dict(run="t2g-me"), dict(meta={"set": "rel17"})):
            self.assertEqual(self.go(LOOP, row(LOOP, T1, **kw)), {"outcome": "ran"}, kw)
        # the set's name says nothing of a layer that tests none
        self.assertEqual(self.go(HOLT, row(HOLT, T1, meta={"set": "rel17"}))["outcome"], "adopted")

    def test_a_pass_the_plan_knew_answers_nothing(self):
        self.known.append(row(LOOP, T1))
        self.assertEqual(self.go(LOOP, row(LOOP, T1), rule="changed:unmapped"), {"outcome": "ran"})

    def test_a_self_test_run_beside_the_composites_children(self):
        """Its attempt 1 has run (gate.early_selftest) and may have failed: that result is written,
        whatever another run got."""
        d = os.path.join(self.d, "runs", "t2g-me", "gate", "selftest")
        os.makedirs(d)
        self.assertEqual(self.go(SELF, row(SELF, T1))["outcome"], "adopted")
        with open(os.path.join(d, gate.EARLY), "w", encoding="utf-8") as f:
            f.write("{}")
        self.assertEqual(self.go(SELF, row(SELF, T1)), {"outcome": "ran"})
        self.assertEqual(self.go(HOLT, row(HOLT, T1))["outcome"], "adopted")

    def test_a_ledger_that_cant_be_read(self):
        env = self.env()
        self.there["chopin"] = None
        self.assertEqual(gate.locked(env, LOOP, lambda: {"outcome": "ran"}), {"outcome": "ran"})
        self.assertIn("gate:loop:linux@chopin: chopin's ledger can't be read: it runs here", self.logs)


class Failures(Fake):
    def test_a_failure_since_the_plan_keeps_its_force(self):
        for bad in ("FAIL", "FLAKY-FAIL"):
            self.assertEqual(self.go(LOOP, row(LOOP, T1, bad)), {"outcome": "ran"}, bad)
            self.assertEqual(self.go(LOOP, row(LOOP, T1), row(LOOP, T2, bad)), {"outcome": "ran"}, bad)
            # a PASS written after it, whose run began before it was known, hides it no more
            self.assertEqual(self.go(LOOP, row(LOOP, T2, bad), row(LOOP, T3, start=T1)), {"outcome": "ran"}, bad)
            self.assertEqual(self.go(LOOP, row(LOOP, T2, bad), row(LOOP, T4, start=T3))["outcome"], "adopted", bad)
        # from another commit's tree too, and at another key it says nothing of this test
        self.assertEqual(self.go(LOOP, row(LOOP, T1), row(LOOP, T2, "FAIL", commit="b" * 40)), {"outcome": "ran"})
        self.assertEqual(self.go(LOOP, row(LOOP, T1), row(LOOP, T2, "FAIL", inputs={"harness": {}}))["outcome"], "adopted")

    def test_a_failed_cell_takes_only_a_run_begun_after_its_failure(self):
        self.known.append(row(LOOP, T1, "FAIL"))
        self.assertEqual(self.go(LOOP, row(LOOP, T2, start="2026-12-02T04:00:00Z"), rule="failed"), {"outcome": "ran"})
        self.assertEqual(self.go(LOOP, row(LOOP, T3, start=T2), rule="failed")["outcome"], "adopted")

    def test_a_failure_on_another_host_keeps_its_force(self):
        """A layer without @HOST: another run's plan may have placed it on any host."""
        for bad in ("FAIL", "FLAKY-FAIL"):      # (from another commit's tree too)
            self.there = {"cinqcent": [row(HOLT, T2, bad, host="cinqcent", commit="b" * 40)]}
            self.assertEqual(self.go(HOLT, row(HOLT, T1)), {"outcome": "ran"}, bad)
            self.assertEqual(self.go(HOLT, row(HOLT, T4, start=T3))["outcome"], "adopted", bad)
        # at another key, or no result, it says nothing of this test
        for kw in (dict(inputs={"harness": {}}), dict(verdict="HARNESS"), dict(valid=False)):
            self.there = {"cinqcent": [row(HOLT, T2, **dict(dict(verdict="FAIL", host="cinqcent"), **kw))]}
            self.assertEqual(self.go(HOLT, row(HOLT, T1))["outcome"], "adopted", kw)

    def test_only_a_pass_of_its_own_host_is_taken(self):
        self.there = {"cinqcent": [row(HOLT, T1, host="cinqcent")]}
        self.assertEqual(self.go(HOLT), {"outcome": "ran"})
        self.assertEqual([r[0] for r in self.reads], ["cage"])      # with none, no other host is asked
        # and one there after a failure doesn't make its own host's, from before it, count
        self.there = {"cinqcent": [row(HOLT, T2, "FAIL", host="cinqcent"), row(HOLT, T4, start=T3, host="cinqcent")]}
        self.assertEqual(self.go(HOLT, row(HOLT, T1)), {"outcome": "ran"})

    def test_a_host_that_cant_be_asked_may_have_a_failure(self):
        self.there = {"czerny": None}
        self.assertEqual(self.go(HOLT, row(HOLT, T1)), {"outcome": "ran"})
        self.assertIn("gate:holt: czerny's ledger can't be read: it runs here", self.logs)
        self.assertEqual(self.go(LOOP, row(LOOP, T1))["outcome"], "adopted")    # (chopin's own share: no other host has it)

    def test_after_a_wait_for_the_other_run(self):
        """The run that had the lock passed it, or failed it."""
        for verdict, want in (("PASS", "adopted"), ("FAIL", "ran")):
            env, got = self.env(), {}
            fd = os.open(gate.LayerLock(env, LOOP).path, os.O_RDWR | os.O_CREAT, 0o644)
            fcntl.flock(fd, fcntl.LOCK_EX)
            th = threading.Thread(target=lambda: got.update(gate.locked(env, LOOP, lambda: {"outcome": "ran"})))
            th.start()
            time.sleep(0.3)
            self.assertEqual((got, self.reads), ({}, []))       # nothing is read before the lock is held
            self.there["chopin"] = [row(LOOP, T1, verdict)]
            fcntl.flock(fd, fcntl.LOCK_UN)
            th.join(20)
            os.close(fd)
            self.assertEqual(got["outcome"], want)
            self.assertTrue(any("waiting for it" in x for x in self.logs))
            self.reads.clear()
            self.logs.clear()


class Forks(Fake):
    """The fork layers run together: the ones another run has passed are left out of fork-tests.sh."""

    def forks(self, **kw):
        self.calls = []

        def run_forks(env, names, attempt, commits):
            self.calls.append((attempt, list(names)))
            return {n: gate.Outcome({"suite": "PASS"}) for n in names}
        with mock.patch.object(gate, "run_forks", run_forks), \
                mock.patch.object(gate, "run_one", lambda env, c, fn: {"cell": c, "outcome": "ran", "verdict": fn(1).verdict}):
            return gate.run_fork_cells(self.env(**kw), FORKS, {})

    def test_those_passed_since_are_left_out(self):
        self.there["copland"] = [row(FORKS[0], T1), row(FORKS[2], T1, "FAIL")]
        got = self.forks()
        self.assertEqual({c: e["outcome"] for c, e in got.items()}, {FORKS[0]: "adopted", FORKS[1]: "ran", FORKS[2]: "ran"})
        self.assertEqual(self.calls, [(1, ["rustic_core", "rustic"])])
        self.there["cinqcent"] = [row(FORKS[0], T2, "FAIL", host="cinqcent")]
        self.assertEqual({e["outcome"] for e in self.forks().values()}, {"ran"})

    def test_none_left(self):
        self.there["copland"] = [row(c, T1) for c in FORKS]
        self.assertEqual([e["outcome"] for e in self.forks().values()], ["adopted"] * 3)
        self.assertEqual(self.calls, [])
        self.assertEqual([e["outcome"] for e in self.forks(rule="fresh:All").values()], ["ran"] * 3)
        self.assertEqual(self.calls, [(1, ["restic", "rustic_core", "rustic"])])


class Planned(unittest.TestCase):
    """With a real plan and complete rows: what a start takes, the next plan calls current."""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-gateadopt-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.w = w = world.World(self.d)
        was = w.plan("GateTest2 rel4 plan", facts=w.facts(kernel="6.1"))
        self.old = [w.row(was.cell(LOOP), "chopin", age_h=72, plan_=was)]

    def test_the_next_plan_agrees(self):
        w = self.w
        p = w.plan("GateTest2 rel4 plan", self.old, facts=w.facts(kernel="6.2"))
        self.assertEqual((p.cell(LOOP).status, p.cell(LOOP).rule), ("due", "changed:host"))
        env = types.SimpleNamespace(mac_root=self.d, run="t2g-me", set_name=p.set["name"], layers=gate.load_layers(), rows=self.old,
                                    log=lambda t: None, copy={"chopin": "~/copy"}, plan_cell=p.cell, host_for=lambda c: "chopin")
        new = [w.row(p.cell(LOOP), "chopin", age_h=2, plan_=p, dirty={}, meta={"set": p.set["name"]})]
        for rows, want, then in (([], "ran", "due"), (new, "adopted", "current")):
            with mock.patch.object(gate, "rows_since", lambda *a: (rows, {"commit": w.head(), "dirty": {}})):
                self.assertEqual(gate.locked(env, LOOP, lambda: {"outcome": "ran"})["outcome"], want)
            self.assertEqual(w.plan("GateTest2 rel4 plan", self.old + rows, facts=w.facts(kernel="6.2")).cell(LOOP).status, then)


class Read(unittest.TestCase):
    """rows_since: what a host's ledger, and the Mac's, say now."""

    def test_the_macs_own_ledger(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"T2_MAC_ROOT": d}):
            os.environ.pop("T2_LEDGER", None)
            env = types.SimpleNamespace(mac_fields=lambda: dict(TREE, committed=True, copy="aaaa"))
            f = os.path.join(d, "ledger", "mac.jsonl")
            self.assertEqual(gate.rows_since(env, "mac", SELF, ""), ([], TREE))       # (no ledger yet)
            rows = [ledger.complete({"origin": f"o:{i}", "family": "gate", "cell": c, "kind": "run", "run": "t2g-20261202T0500-aaaa",
                                     "word": "GateTest2", "rule": "changed:harness", "attempt": 1, "inputs": INP, "valid": True,
                                     "verdict": "PASS", "class": "pass", "commit": "a" * 40, "committed": True, "dirty": {},
                                     "copy": "aaaa", "start": T1, "t": t}, host="mac") for i, (c, t) in
                    enumerate(((SELF, T1), (SELF, T3), (HOLT, T3)))]
            ledger.append(f, rows)
            got, tree = gate.rows_since(env, "mac", SELF, T2)
            self.assertEqual(([(r["cell"], r["t"]) for r in got], tree), ([(SELF, T3)], TREE))
            env.mac_fields = mock.Mock(side_effect=OSError("no git"))
            self.assertEqual(gate.rows_since(env, "mac", SELF, ""), (None, None))

    def script(self, host, script, data, timeout=None):
        """ROWS_SCRIPT, run here as HOST: its files are under self.d/HOST."""
        self.asked.append(host)
        data = json.loads(json.dumps(data).replace("~/", f"{self.d}/{host}/"))
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out), mock.patch("socket.gethostname", lambda: host + ".local"):
                exec(compile(script, "ROWS_SCRIPT", "exec"), {"_T2_DATA": json.dumps(data)})
        except Exception as e:
            raise RuntimeError(f"{host}: script exit 1: {e}")      # (what HostIO.script says of it)
        return json.loads(out.getvalue())

    def test_a_hosts_with_a_copy_of_the_tree_or_none(self):
        self.asked = []
        with tempfile.TemporaryDirectory() as self.d:
            env = types.SimpleNamespace(io=types.SimpleNamespace(script=self.script), copy={"cage": "~/copy/X"}, host_root="~/test2",
                                        copy_root="~/copy")
            for h, copy in (("cage", "X"), ("chopin", "X"), ("czerny", "another")):
                os.makedirs(os.path.join(self.d, h, "copy", copy))
                os.makedirs(os.path.join(self.d, h, "test2", "ledger"))
                with open(os.path.join(self.d, h, "copy", copy, "T2-COPY.json"), "w", encoding="utf-8") as f:
                    json.dump(dict(TREE, id=copy), f)
                with open(os.path.join(self.d, h, "test2", "ledger", h + ".jsonl"), "wb") as f:
                    for c, t in ((HOLT, T1), (HOLT, T3), (SELF, T3)):
                        r = row(c, t, v=1, host=h, reasons=[HOLT])
                        f.write(ledger.encode(dict(r, c=ledger.row_c(r))))
                    f.write(b'{torn "cell":"gate:holt"\n{"cell":"gate:holt","id":"x","t":"2027","v":1,"c":"bad"}\n')
            for h, tree in (("cage", TREE), ("chopin", TREE), ("czerny", None)):
                got, t = gate.rows_since(env, h, HOLT, T2)
                self.assertEqual(([(r["host"], r["cell"], r["t"]) for r in got], t), ([(h, HOLT, T3)], tree))
            # a host with no ledger yet has no rows; one whose ledger the plan had rows of can't be read
            self.assertEqual(gate.rows_since(env, "copland", HOLT, ""), ([], None))
            self.assertEqual(gate.rows_since(env, "copland", HOLT, T2), (None, None))
        self.assertEqual(self.asked, ["cage", "chopin", "czerny", "copland", "copland"])
        env.io.script = mock.Mock(side_effect=RuntimeError("ssh: no route"))
        self.assertEqual(gate.rows_since(env, "chopin", LOOP, T1), (None, None))

    def test_all_at_once(self):
        """Each host's thread is let go once every one has begun."""
        env = types.SimpleNamespace(rows=[row(HOLT, T1, host="cage")])
        all_in = threading.Barrier(3, timeout=20)

        def rows_since(env, host, cell, since):
            all_in.wait()
            return [(host, cell, since)], None
        with mock.patch.object(gate, "rows_since", rows_since):
            got = gate.rows_now(env, {"cage": HOLT, "czerny": HOLT, "chopin": HOLT})
        self.assertEqual(got, {"cage": ([("cage", HOLT, "2026-12-02T04:50:00Z")], None), "czerny": ([("czerny", HOLT, "")], None),
                               "chopin": ([("chopin", HOLT, "")], None)})


if __name__ == "__main__":
    unittest.main()
