"""A gate layer one host of a class runs (gate/layers.json's one_per_class): the small hosts run
the same share of the loops, so at one key one of them runs it and its PASS stands for the
others, in the plan (plan.one_per_class_pass, gate.class_pass) and as a run starts the layer
(gate.passed_since: test_gate_adopt.py's, here over the class's hosts); a FAIL on any of them
keeps its force, and no host gets a row it didn't run.  No host needed: P2's world
(fixtures/p2/world.py), its hosts the farm table's."""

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

from t2lib import facts, gate, report, run  # noqa: E402
import world  # noqa: E402

SMALL = ("copland", "cage", "czerny")       # three of the farm table's small hosts
HOSTS = ("chopin", "cinqcent") + SMALL
LOOPS = [f"gate:loop:{n}@{h}" for n in ("linux", "sparse") for h in SMALL]


def linux(h):
    return f"gate:loop:linux@{h}"


class Layers(unittest.TestCase):
    def test_the_loops_are_one_per_class_on_the_small_hosts(self):
        layers = gate.load_layers()
        self.assertEqual({n: e["one_per_class"] for n, e in gate.layer_entries(layers) if "one_per_class" in e},
                         {"loop:linux": ["small"], "loop:sparse": ["small"]})
        # (a PASS of another host's is compared by its hard inputs alone: no gate cell has any other)
        self.assertEqual((layers["plumbing"], layers["soft"]), ([], []))

    def test_the_hosts_that_count_for_one_another(self):
        e = {"one_per_class": ["small"]}
        self.assertEqual(sorted(gate.class_hosts(e, "cage")), ["cage", "choubox", "copland", "czerny"])
        self.assertNotIn("bigfoot", gate.class_hosts(e, "cage"))    # small, but arm64
        self.assertEqual(gate.class_hosts(e, "chopin"), ())
        self.assertEqual(gate.class_hosts({}, "cage"), ())          # without the field every host runs its own
        self.assertEqual(gate.class_hosts(e, None), ())


class Planned(unittest.TestCase):
    """The plan.  Every small host passed both loops at an older key (self.old)."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-gateclass-")
        cls.w = w = world.World(cls.tmp)
        cls.base = w.head()
        cls.was, cls.now = (w.plan("GateTest2 rel4 plan", facts=cls.facts(k), hosts=HOSTS) for k in ("6.1", "6.2"))
        cls.old = [w.row(cls.was.cell(c), c.split("@")[1], age_h=72, plan_=cls.was) for c in LOOPS]

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def tearDown(self):
        if self.w.head() != self.base:
            self.w.reset(self.base)

    @classmethod
    def facts(cls, kernel="6.2", **room):
        """The hosts' facts; ROOM: {host: (DISK, MEM, WAITING)}."""
        out = cls.w.facts(kernel=kernel, hosts=HOSTS)
        for h, (d, m, n) in room.items():
            out[h]["preflight"]["ram"].update(room=[d, m], waiting=n)
        return out

    def row(self, cell, age_h, verdict="PASS", p=None, **kw):
        """A row of CELL's own host at plan P's key (now's), written AGE_H hours ago."""
        p = p or self.now
        return self.w.row(p.cell(cell), cell.split("@")[1], verdict, age_h=age_h, plan_=p, **kw)

    def plan(self, rows=(), text="GateTest2 rel4 plan", old=None, fx=None, **kw):
        return self.w.plan(text, (self.old if old is None else old) + list(rows), facts=fx or self.facts(), hosts=HOSTS, **kw)

    def states(self, p, layer="linux"):
        cells = {h: p.cell(f"gate:loop:{layer}@{h}") for h in SMALL}
        return {h: (c.status, c.rule) for h, c in cells.items()}

    def test_one_host_runs_it_for_the_others(self):
        p = self.plan()
        self.assertEqual(self.states(p), {"copland": ("due", "changed:host"), "cage": ("class-pending", "changed:host"),
                                          "czerny": ("class-pending", "changed:host")})
        self.assertEqual(p.cell(linux("copland")).reasons[-1], "for cage, czerny too")
        self.assertEqual({p.cell(linux(h)).rep for h in ("cage", "czerny")}, {linux("copland")})
        self.assertEqual(p.cell(linux("cage")).reasons[0], f"covered if {linux('copland')} passes")
        # the other loop goes to another host, and the big hosts run their own shares
        self.assertEqual([c.cell for c in p.due() if ":sparse@" in c.cell],
                         [f"gate:loop:sparse@{h}" for h in ("chopin", "cinqcent", "cage")])
        self.assertEqual([p.cell(linux(h)).status for h in ("chopin", "cinqcent")], ["due", "due"])
        self.assertIn(f"class-pending: {linux('cage')}, {linux('czerny')} (one small host runs it, covered if "
                      f"{linux('copland')} passes)\n", p.render())
        self.assertEqual(p.classes, [])     # no class row, no fan-out: the others' next plan reads its row

    def test_its_pass_stands_for_the_others(self):
        r = self.row(linux("cage"), 2)
        p = self.plan([r])
        self.assertEqual(self.states(p), {h: ("current", None) for h in SMALL})
        pc = p.cell(linux("czerny"))
        self.assertEqual(pc.reasons, [f"cage's PASS stands: {r['id']} ({r['t'][:10]})"])
        self.assertEqual((pc.last_pass["host"], pc.last_pass["id"]), ("cage", r["id"]))
        note = f"another host's PASS stands: gate:loop:linux cage's ({r['id']}) for copland, czerny"
        self.assertIn(note, p.notes)
        self.assertEqual(self.states(p, "sparse")["copland"][0], "due")     # one layer's PASS, not the other's
        # said with nothing due too, by the plan and by a run
        s = self.row("gate:loop:sparse@copland", 2)
        q = self.plan([r, s], universe=LOOPS)
        self.assertEqual(q.due(), [])
        self.assertIn(f"\nnote: {note}; gate:loop:sparse copland's ({s['id']}) for cage, czerny\n", q.render())
        out = []
        ctx = self.w.ctx(self.old + [r, s], self.facts(), HOSTS, universe=LOOPS)
        with mock.patch.object(run, "runner", lambda fam: types.SimpleNamespace(run=None)):
            self.assertEqual(run.lifecycle(self.w.word("GateTest2 rel4", ctx), ctx, mac_root=os.path.join(self.tmp, "mac"),
                                           out=out.append), 0)
        self.assertTrue(any(x.startswith(f"note: {note}") for x in out), out)

    def test_a_pass_that_does_not_count(self):
        """An uncommitted or invalid PASS, and a run that gave no result, stand for nothing."""
        for kw in (dict(committed=False, dirty={"testvm/hosts.json": "0" * 64}), dict(valid=False), dict(verdict="HARNESS")):
            p = self.plan([self.row(linux("cage"), 2, **kw)])
            self.assertEqual(sorted(s for s, _ in self.states(p).values()), ["class-pending", "class-pending", "due"], kw)

    def test_a_host_with_other_inputs_runs_it_itself(self):
        fx = self.facts()
        fx["czerny"]["versions"]["kernel"] = "6.3"
        self.assertEqual(self.states(self.plan(fx=fx)), {"copland": ("due", "changed:host"), "cage": ("class-pending", "changed:host"),
                                                         "czerny": ("due", "changed:host")})
        p = self.plan([self.row(linux("cage"), 2)], fx=fx)
        self.assertEqual(self.states(p), {"copland": ("current", None), "cage": ("current", None),
                                          "czerny": ("due", "changed:host")})

    def test_a_failure_is_not_hidden_by_an_older_pass(self):
        ok, bad = self.row(linux("copland"), 5), self.row(linux("cage"), 4, "FAIL")
        want = {"copland": ("current", None), "cage": ("due", "failed"), "czerny": ("class-pending", "changed:host")}
        p = self.plan([ok, bad])
        self.assertEqual(self.states(p), want)
        self.assertEqual(p.cell(linux("czerny")).rep, linux("cage"))
        self.assertEqual(self.states(self.plan([ok, dict(bad, verdict="FLAKY-FAIL")])), want)
        # nor by one written since, whose run began before the failure was known
        late = dict(self.row(linux("copland"), 3), start=bad["start"])
        self.assertEqual(self.states(self.plan([ok, bad, late])), want)
        # the rerun's PASS answers it, for all of them
        again = self.row(linux("cage"), 2)
        p = self.plan([ok, bad, again])
        self.assertEqual(self.states(p), {h: ("current", None) for h in SMALL})
        self.assertEqual(p.cell(linux("czerny")).last_pass["id"], again["id"])

    def test_the_host_that_failed_answers_it_itself(self):
        """Another host's PASS since stands for the third host, never for the one that failed."""
        rows = [self.row(linux("cage"), 4, "FAIL"), self.row(linux("copland"), 2)]
        self.assertEqual(self.states(self.plan(rows)), {"copland": ("current", None), "cage": ("due", "failed"),
                                                        "czerny": ("current", None)})
        # a failure at its last PASS's key too, though the inputs have changed since
        rows = [self.row(linux("cage"), 50, "FAIL", p=self.was), self.row(linux("copland"), 2)]
        self.assertEqual(self.states(self.plan(rows))["cage"], ("due", "failed"))

    def test_a_host_that_never_passed_runs_it_itself(self):
        """And nobody waits for it: a new host's first runs can fail for its own sake (clementi's
        first two runs of the loops gave HARNESS, 2026-12-05)."""
        old = [r for r in self.old if r["host"] != "czerny"]
        want = {"copland": ("due", "changed:host"), "cage": ("class-pending", "changed:host"), "czerny": ("due", "new")}
        p = self.plan(old=old)
        self.assertEqual(self.states(p), want)
        self.assertEqual(p.cell(linux("cage")).rep, linux("copland"))
        self.assertEqual(self.states(self.plan([self.row(linux("czerny"), 2, "HARNESS")], old=old)), want)
        self.assertEqual(self.states(self.plan([self.row(linux("czerny"), 2, "FAIL")], old=old)),
                         dict(want, czerny=("due", "failed")))
        p = self.plan([self.row(linux("cage"), 2)], old=old)
        self.assertEqual(self.states(p), {"copland": ("current", None), "cage": ("current", None), "czerny": ("due", "new")})

    def test_a_fresh_word_runs_every_host_it_names(self):
        rows = [self.row(linux("cage"), 2)]
        p = self.plan(rows, "GateTest2All rel4 plan")
        self.assertEqual(self.states(p), {h: ("due", "fresh:All") for h in SMALL})
        p = self.plan(rows, f"GateTest2 rel4 {linux('copland')[5:]} {linux('czerny')[5:]} plan")
        self.assertEqual({c.cell: (c.status, c.rule) for c in p.cells},
                         {linux(h): ("due", "fresh:names") for h in ("copland", "czerny")})

    def test_the_big_hosts_run_their_own_shares(self):
        rows = [self.w.row(self.now.cell(linux("chopin")), "chopin", age_h=2, plan_=self.now)]
        p = self.plan(rows)
        self.assertEqual((p.cell(linux("chopin")).status, p.cell(linux("cinqcent")).status), ("current", "due"))

    def test_a_file_no_spec_names_is_answered_once_too(self):
        """changed:unmapped, at an unchanged key: one host's PASS with the file answers for all."""
        passed = [self.row(linux(h), 5) for h in SMALL]
        self.w.edit("testvm/compare/newhelper.sh", "# no spec names it\n", commit=True)
        p = self.plan(passed)
        self.assertEqual(sorted(self.states(p).values()), [("class-pending", "changed:unmapped")] * 2 + [("due", "changed:unmapped")])
        p = self.plan(passed + [self.row(linux("cage"), 2)])        # (a row of the commit with the file)
        self.assertEqual(self.states(p), {h: ("current", None) for h in SMALL})

    def test_a_due_hosts_changes_are_those_since_its_class_last_passed(self):
        """Not those since its own PASS, which can be weeks and many changes old."""
        mid = self.w.plan("GateTest2 rel4 plan", facts=self.facts("6.15"), hosts=HOSTS)
        r = self.w.row(mid.cell(linux("cage")), "cage", age_h=30, plan_=mid)
        p = self.plan([r])
        pc = next(c for c in p.due() if c.cell in LOOPS and ":linux@" in c.cell)
        self.assertEqual(pc.reasons[0], "host:kernel 6.15->6.2")
        self.assertEqual(pc.last_pass["id"], r["id"])

    def test_the_least_loaded_host_runs_it(self):
        def who(rows=(), layer="linux", **room):
            p = self.plan(rows, fx=self.facts(**room))
            return next(h for h, (s, _) in self.states(p, layer).items() if s == "due")
        free, full = (9.0, 22.1, 0), (0.0, 1.5, 0)
        self.assertEqual(who(copland=full, cage=free, czerny=full), "cage")
        self.assertEqual(who(copland=(0.0, 1.5, 3), cage=(0.0, 1.5, 1), czerny=(0.0, 1.5, 2)), "cage")
        self.assertEqual(who(copland=(0.0, 1.5, 1), cage=(0.0, 1.5, 1), czerny=(0.0, 2.5, 1)), "czerny")
        # with room on each: the one that ran it longest ago, the other loop beside it on the next
        room = dict(copland=free, cage=free, czerny=free)
        self.assertEqual((who(**room), who(layer="sparse", **room)), ("copland", "cage"))
        room = dict(copland=free, cage=full, czerny=(0.0, 1.5, 1))      # (loop:linux takes copland's room)
        self.assertEqual((who(**room), who(layer="sparse", **room)), ("copland", "cage"))
        self.assertEqual(who([self.row(linux("copland"), 3, "HARNESS")], **room), "cage")   # its last try gave no result


class Started(unittest.TestCase):
    """gate.locked as a run starts CELL: the PASS its class has had since the plan was made."""

    INP = {"harness": {"testvm/x": "sha256:1"}}
    TREE = {"commit": "a" * 40, "dirty": {}}        # every host's copy of this run

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-gateclass-")
        self.logs, self.reads, self.ran = [], [], []
        self.there = {}         # {host: its ledger's rows, or None: it can't be read}
        self.known = [self.row("copland", "2026-12-01T00:00:00Z", id="copland-old", inputs={"harness": {}})]
        p = mock.patch.object(gate, "rows_since", self.rows_since)
        p.start()
        self.addCleanup(p.stop)

    def tearDown(self):
        shutil.rmtree(self.d)

    def row(self, host, t, verdict="PASS", start=None, **kw):
        r = {"id": f"{host}-{t}", "cell": linux(host), "host": host, "kind": "run", "verdict": verdict, "valid": True,
             "committed": True, "inputs": self.INP, "t": t, "start": start or t, "run": "t2s-other", "needs": {"n": "PASS"},
             "meta": {"set": "rel18"}}
        return dict(r, **dict(self.TREE, **kw))

    def rows_since(self, env, host, cell, since):
        self.reads.append((host, cell, since))
        rows = self.there.get(host, [])
        return (None, None) if rows is None else ([r for r in rows if r["t"] >= since], dict(self.TREE))

    def go(self, cell=linux("cage"), rule="changed:harness", fn=None):
        host = cell.split("@")[1]
        pc = types.SimpleNamespace(cell=cell, rule=rule, reasons=["testvm/x 0->1"], keys={host: "K"}, key="K", inp={host: self.INP})
        env = types.SimpleNamespace(mac_root=self.d, run="t2g-me", layers=gate.load_layers(), rows=self.known, log=self.logs.append,
                                    copy={h: "~/copy" for h in ("chopin", "copland", "cage")}, copy_id="aaaaaaa", plan_cell=lambda c: pc,
                                    host_for=lambda c: c.split("@")[1], set_name="rel18")
        return gate.locked(env, cell, fn or (lambda: self.ran.append(cell) or {"outcome": "ran"}))

    def test_another_hosts_pass_is_taken(self):
        self.there["copland"] = [self.row("copland", "2026-12-02T05:00:00Z")]
        e = self.go()
        self.assertEqual(self.ran, [])
        self.assertEqual((e["outcome"], e["verdict"], e["rows"], e["host"], e["adopted_from"], e["part"]),
                         ("adopted", "PASS", ["copland-2026-12-02T05:00:00Z"], "copland", "t2s-other", "slow"))
        self.assertEqual(e["reasons"], ["copland's PASS stands: copland-2026-12-02T05:00:00Z, run t2s-other's, since the plan",
                                        "testvm/x 0->1"])
        # it asked every host of the class, from a little before what the plan knew of each
        self.assertEqual(sorted(self.reads), [(h, linux(h), "2026-11-30T23:50:00Z" if h == "copland" else "")
                                              for h in ("cage", "choubox", "copland", "czerny")])

    def test_what_is_no_pass_since_the_plan(self):
        new = "2026-12-02T05:00:00Z"
        for there in ([], self.known, [self.row("copland", new, "FAIL")], [self.row("copland", new, "HARNESS")],
                      [self.row("copland", new, valid=False)], [self.row("copland", new, commit="b" * 40)], [self.row("copland", new, dirty={"testvm/x": "1"})],
                      [self.row("copland", new, inputs={"harness": {"testvm/x": "sha256:2"}})]):
            self.there["copland"] = there
            self.assertEqual(self.go(), {"outcome": "ran"}, there)

    def test_a_failure_there_keeps_its_force(self):
        ok, bad = self.row("copland", "2026-12-02T05:00:00Z"), self.row("cage", "2026-12-02T06:00:00Z", "FAIL")
        self.there = {"copland": [ok], "cage": [bad]}
        self.assertEqual(self.go(), {"outcome": "ran"})
        self.there = {"copland": [ok, dict(bad, cell=linux("copland"), host="copland")]}
        self.assertEqual(self.go(), {"outcome": "ran"})
        since = self.row("copland", "2026-12-02T08:00:00Z", start="2026-12-02T07:00:00Z")
        self.there["copland"].append(since)
        self.assertEqual(self.go()["rows"], [since["id"]])
        # but a host's own failure since the plan is its own to answer
        self.there = {"copland": [ok, since], "cage": [bad]}
        self.assertEqual(self.go(), {"outcome": "ran"})

    def test_a_failed_cell_takes_its_own_hosts_rerun_only(self):
        self.known.append(self.row("cage", "2026-12-01T09:00:00Z", "FAIL"))
        self.there = {"copland": [self.row("copland", "2026-12-02T05:00:00Z")]}
        self.assertEqual(self.go(rule="failed"), {"outcome": "ran"})
        self.there["cage"] = [self.row("cage", "2026-12-02T04:00:00Z")]
        self.assertEqual(self.go(rule="failed")["rows"], ["cage-2026-12-02T04:00:00Z"])

    def test_a_ledger_that_cant_be_read(self):
        self.there = {"copland": [self.row("copland", "2026-12-02T05:00:00Z")], "cage": None}
        self.assertEqual(self.go(), {"outcome": "ran"})
        self.assertIn("cage's ledger can't be read", " ".join(self.logs))

    def test_a_cell_no_other_hosts_pass_answers(self):
        """A fresh word's asks nobody; a host that never passed the layer, or passed it from an
        uncommitted copy, looks for one in its own ledger alone, as a big host with its own share does."""
        for h in ("copland", "chopin"):
            self.there[h] = [self.row(h, "2026-12-02T05:00:00Z")]
        for rule in ("fresh:names", "fresh:All", "canary:carried", None):
            self.assertEqual(self.go(rule=rule), {"outcome": "ran"}, rule)
        self.assertEqual(self.reads, [])
        for rule in ("new", "pass-uncommitted"):
            self.assertEqual(self.go(rule=rule), {"outcome": "ran"}, rule)
        self.assertEqual({r[0] for r in self.reads}, {"cage"})
        del self.there["chopin"]
        self.assertEqual(self.go(linux("chopin")), {"outcome": "ran"})
        self.assertEqual(self.reads[-1][0], "chopin")
        self.there["cage"] = [self.row("cage", "2026-12-02T05:00:00Z")]
        self.assertEqual(self.go(rule="new")["host"], "cage")

    def test_two_runs_at_one_key_on_two_hosts(self):
        """The second waits for the first, on whichever host of the class that is, and takes its PASS;
        a host's rerun of its own failure waits for no other's."""
        began, end, got = threading.Event(), threading.Event(), {}

        def first():
            began.set()
            end.wait(20)
            self.there["copland"] = [self.row("copland", "2026-12-02T05:00:00Z")]
            return {"outcome": "ran"}
        with mock.patch.object(gate, "LOCK_POLL_S", 0.05):
            th = threading.Thread(target=lambda: got.setdefault("copland", self.go(linux("copland"), fn=first)))
            th.start()
            self.assertTrue(began.wait(10))
            t0 = time.time()
            self.assertEqual(self.go(rule="failed"), {"outcome": "ran"})
            self.assertLess(time.time() - t0, 10)
            threading.Timer(0.3, end.set).start()
            got["cage"] = self.go()
            th.join(10)
        self.assertEqual((got["copland"]["outcome"], got["cage"]["outcome"], got["cage"]["host"]), ("ran", "adopted", "copland"))
        self.assertTrue(any("waiting for it" in x for x in self.logs))


class Told(unittest.TestCase):
    def test_the_report_counts_no_row_of_another_run(self):
        rr = {"run": "t2g-me", "word": "GateTest2", "family": "gate", "hosts": ["cage", "copland"],
              "cells": [{"cell": linux("cage"), "outcome": "adopted", "verdict": "PASS", "rule": "changed:harness",
                         "reasons": ["copland's PASS stands: copland-1"], "rows": ["copland-1"], "host": "copland", "gb": None},
                        {"cell": linux("chopin"), "outcome": "ran", "verdict": "PASS", "rows": ["chopin-1"], "host": "chopin"}]}
        text = report.render_report(rr, None)
        self.assertIn("rows: 1 written (chopin 1)\n", text)
        self.assertRegex(text, r"adopted +gate:loop:linux@cage +PASS +changed:harness +copland's PASS stands: copland-1 .* copland  copland-1\n")

    def test_room_in_old_facts_is_not_known(self):
        self.assertEqual(facts.room({"preflight": {"ram": {"room": [9.0, 22.1], "waiting": 2}}}), ((9.0, 22.1), 2))
        for old in (None, {}, {"preflight": None}, {"preflight": {"ram": {"ceiling": [9.0, 13.1]}}},
                    {"preflight": {"ram": {"room": ["x", 1], "waiting": 0}}}, {"preflight": {"ram": {"room": [1, 2]}}}):
            self.assertIsNone(facts.room(old), old)


if __name__ == "__main__":
    unittest.main()
