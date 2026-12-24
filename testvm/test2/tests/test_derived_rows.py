"""run.derived_rows' carried and class rows, PASSes of cells that ran nothing (script audit issues 7 and 36): each
wants its evidence, however the cell that owed it was kept from running (held, a failed identity check, left out,
lost to a host, stopped, in a run interrupted and resumed); over the synthetic world of tests/fixtures/p2/world.py.
No host."""

import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
# (the farm these tests model, not the live table: test_plan.py says why)
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import plan, run, words   # noqa: E402
import world                         # noqa: E402

HOLT, STIC, RUN = "HoltTest2", "SticTest2 rel4", "t2h-20261109T0001-abcd"
HARNESS_STOP = "stop-run: harness stop: 4 HARNESS verdicts in a row"
B2 = ("stic:freebsd15", "stic:freebsd15-geli", "stic:ghostbsd26-zfs", "stic:hardenedbsd15-zfs")


def st(p, cell):
    return p.cell(cell).status, p.cell(cell).rule


def setUpModule():
    global W, BASE, R_HOLT, R_STIC, TMP
    TMP = tempfile.mkdtemp(prefix="t2-derived-rows-")
    W = world.World(TMP)
    BASE = W.head()
    R_HOLT = W.seed(W.plan(HOLT + " plan"))
    R_STIC = W.seed(W.plan(STIC + " plan"), age={B2[0]: 48})


def tearDownModule():
    shutil.rmtree(TMP, ignore_errors=True)


class Case(unittest.TestCase):
    def tearDown(self):
        W.reset(BASE)

    def make(self, text, rows, **kw):
        """(plan, ctx, word) of a run of TEXT, not only its plan."""
        ctx = W.ctx(rows, **kw)
        wd = W.word(text, ctx)
        return plan.make(wd, ctx), ctx, wd

    def resumed(self, made, again):
        """MADE with its plan read back from the run dir and the inputs of AGAIN's, as t2 resume does."""
        saved = run.plan_from_json(json.loads(json.dumps(made[0].to_json())), made[2])
        return (run.adopt_inputs(saved, again[0]),) + made[1:]

    def end(self, made, cells=None, stops=(), lost=(), host=None, ran=None):
        """(its derived rows, its notes, the due cells' own rows) of a run whose due cells came to CELLS ({cell:
        verdict}), but the LOST ones; None: nothing was due, and no runner ran.  RAN: the plan the rows are made by."""
        p, ctx, wd = made
        done, res, notes = [], None, []
        if cells is not None:
            for c in (ran or p).due():
                if c.cell in cells and c.cell not in lost:
                    h = host if host in c.keys else min(c.keys)
                    done.append(W.row(c, h, verdict=cells[c.cell], plan_=p))
            res = {"cells": [{"cell": r["cell"], "verdict": r["verdict"], "rows": [r["id"]], "attempt": 1} for r in done]
                   + [{"cell": c, "verdict": None, "rows": [], "outcome": "lost"} for c in lost], "stops": list(stops)}
        out = run.derived_rows(p, RUN, wd, ctx, res, list(ctx.ledger) + done, notes=notes)
        return out, notes, done


def due(p, **but):
    return {c.cell: but.get(c.cell[5:], "PASS") for c in p.due()}


class Panel(Case):
    """Cells carried past a new rustic-bko, on every platform, and what became of the panel's own."""

    def new(self, text=HOLT, more=(), **kw):
        return self.make(text, R_HOLT + list(more), facts=kw.pop("facts", None) or W.facts(rustic_tag="bko2"), **kw)

    def waiting(self, p, *panel):
        """The carried cells of P that wait for one of PANEL, and the others."""
        c = {c.cell: set(world.panel_of(c)) for c in p.by_status("carried")}
        w = {n for n, x in c.items() if x & {"holt:" + g for g in panel}}
        self.assertTrue(w and set(c) - w)
        return w, set(c) - w

    def withheld(self, made, panel, notes, out, more=0):
        w, others = self.waiting(made[0], *panel)
        self.assertEqual({r["cell"] for r in out}, others)
        self.assertEqual(sum(f"no rows for {len(w)} cells carried past a new rustic-bko" in n for n in notes), 1, notes)
        return w

    def test_a_panel_guest_that_cant_run_vouches_for_nothing(self):
        for g, opts in (("freebsd15", {"holds": {"freebsd15": "broken"}}), ("freebsd15", {"identity_bad": {"freebsd15": "x"}}),
                        ("omarchy", {"holds": {"omarchy": "broken"}})):
            with self.subTest(opts):
                made = self.new(**opts)
                self.assertEqual(made[0].cell("holt:" + g).status, "not-runnable")
                out, notes, _ = self.end(made, due(made[0]))
                self.withheld(made, [g], notes, out)
                self.assertIn(f"the panel didn't pass (holt:{g}: no PASS that counts with it, not-runnable)", notes[0])

    def test_nothing_due_with_its_guests_held(self):
        """The rest of the panel passed in an earlier run; now nothing is due, and no runner runs."""
        made = self.new()
        _, _, done = self.end(made, due(made[0]))
        done = [r for r in done if r["cell"] != "holt:freebsd15"]
        made = self.new(more=done, holds={"freebsd15": "broken"})
        self.assertEqual(made[0].due(), [])
        out, notes, _ = self.end(made)
        self.withheld(made, ["freebsd15"], notes, out)

    def test_imgtest2_doesnt_take_that_rustic_bko(self):
        """Not even beside new version lines of bko-holt's, whose rows it takes like the PASS they came from."""
        for f in ("holt/Cargo.toml", "holt/Cargo.lock"):
            W.edit(f, W.read(f).replace("0.2.4", "0.2.5"), commit=True)
        made = self.new(holds={"freebsd15": "broken"})
        self.assertEqual(st(made[0], "holt:freebsd14"), ("carried", "carry:rustic-panel"))
        out, _, done = self.end(made, due(made[0]))
        pl = plan.Planner(words.Word("img", "ImgTest2"), W.ctx(R_HOLT + done + out, facts=made[1].facts))

        def state(plat, cell):
            val = made[0].cell(cell).res["chopin"].inputs["bin"][plat + "/rustic-bko"]
            return pl.judge_binary(plat, "rustic-bko", val.partition(":")[2], {})["state"]
        self.assertEqual(state("freebsd", "holt:freebsd14"), "none")
        self.assertEqual(state("linux", "holt:debian12"), "real")

    def test_a_guest_that_passed_with_it_and_is_held_now(self):
        made = self.new()
        _, _, done = self.end(made, due(made[0]))
        made = self.new(more=done, holds={"freebsd15": "broken"})
        out, notes, _ = self.end(made)
        self.assertEqual(({r["cell"] for r in out}, notes), ({c.cell for c in made[0].by_status("carried")}, []))
        # its later FAIL takes that back
        p = self.new()[0]
        bad = W.row(p.cell("holt:freebsd15"), "chopin", verdict="FAIL", plan_=p)
        made = self.new(more=done + [bad], holds={"freebsd15": "broken"})
        out, notes, _ = self.end(made)
        self.withheld(made, ["freebsd15"], notes, out)

    def test_one_platforms_panel_holds_back_its_own_cells_alone(self):
        made = self.new()
        out, notes, _ = self.end(made, due(made[0], omnios60="FAIL"))
        self.withheld(made, ["omnios60"], notes, out)
        self.assertIn("the panel didn't pass (holt:omnios60: FAIL ", notes[0])
        # (no cell but the panel's own waits for haiku6)
        out, _, _ = self.end(made, due(made[0], haiku6="FAIL"))
        self.assertEqual({r["cell"] for r in out}, {c.cell for c in made[0].by_status("carried")})

    def test_left_out(self):
        """--universe, a composite's cut: the panel's guest isn't in the plan at all."""
        cells = [c.cell for c in self.new()[0].cells if c.cell != "holt:freebsd15"]
        made = self.new(universe=cells)
        self.assertIsNone(made[0].cell("holt:freebsd15"))
        out, notes, _ = self.end(made, due(made[0]))
        self.withheld(made, ["freebsd15"], notes, out)

    def test_hosts(self):
        """--hosts: a panel's cell runs on a host that has the rustic-bko of the cells it stands for."""
        fa = W.facts(rustic_tag="bko2")
        fa["cinqcent"]["sets"]["bko-bin"] = W.binset("bko3", W.forks["c0"])
        made = self.new(facts=fa)       # (the plan judged the change by chopin's)
        for g in ("omarchy", "freebsd15"):
            self.assertEqual((list(made[0].cell("holt:" + g).keys), made[0].cell("holt:" + g).host), (["chopin"], "chopin"))
        out, _, _ = self.end(made, due(made[0]), host="cinqcent")
        self.assertEqual({r["cell"] for r in out}, {c.cell for c in made[0].by_status("carried")})
        for r in out:
            self.assertEqual(r["key"], made[0].cell(r["cell"]).keys["chopin"])
        made = self.new(hosts=("chopin",))
        out, _, _ = self.end(made, due(made[0]))
        self.assertEqual({r["key"] for r in out}, {c.keys["chopin"] for c in made[0].by_status("carried")})

    def test_a_word_that_names_guests_carries_nothing(self):
        for text in (HOLT + " omarchy nixos2605 debian12", HOLT + " debian12"):
            with self.subTest(text):
                made = self.new(text)
                self.assertEqual(self.end(made, due(made[0]))[0], [])

    def test_lost_to_a_host(self):
        made = self.new()
        out, notes, _ = self.end(made, due(made[0]), lost=("holt:freebsd15",))
        self.withheld(made, ["freebsd15"], notes, out)

    def test_a_stop_and_the_next_run(self):
        made = self.new()
        ran = {c: v for c, v in due(made[0]).items() if c != "holt:freebsd15"}
        out, notes, done = self.end(made, ran, stops=[HARNESS_STOP])
        self.assertEqual((out, [n for n in notes if "carried" in n]), ([], [f"no carried rows: {HARNESS_STOP}"]))
        # a stop of the first wave alone (no new starts) ends no family: what has its evidence is written
        out, notes, _ = self.end(made, ran, stops=["stop-starts: the first wave failed"])
        self.withheld(made, ["freebsd15"], notes, out)
        # the next run has only the cell that didn't run due, and its PASS answers for the rest
        made = self.new(more=done)
        self.assertEqual([(c.cell, c.rule) for c in made[0].due()], [("holt:freebsd15", "holt:rustic")])
        out, notes, _ = self.end(made, due(made[0]))
        self.assertEqual(({r["cell"] for r in out}, notes), ({c.cell for c in made[0].by_status("carried")}, []))

    def test_interrupted_and_resumed(self):
        opts = {"holds": {"freebsd15": "broken"}}
        first = self.new(**opts)
        made = self.resumed(first, self.new(**opts))
        out, notes, _ = self.end(made, due(first[0]), ran=first[0])
        self.withheld(made, ["freebsd15"], notes, out)


class GoldenPlans(Case):
    """Cells carried by golden plans that a new bko-holt left as they were: gate:holt says so, by its PASS."""

    def changed(self):
        W.edit("holt/src/load/commands.rs", "// changed\nfn c() {}\n", commit=True)

    def bless(self):
        W.edit("holt/tests/corpus/mint22/plan.txt", "# new plan\n", commit=True)

    def gate(self, verdict, diff=None):
        gp = W.plan("GateTest2 plan")
        return W.row(gp.cell("gate:holt"), "chopin", verdict=verdict, extra={"plan_diff": diff or {}}, plan_=gp)

    def carried(self, rows, **kw):
        """(this run's plan, its carried:plan-diff cells, the cells it writes rows for, its notes)"""
        made = self.make(HOLT, R_HOLT + rows, **kw)
        c = {x.cell for x in made[0].by_status("carried") if x.rule == "carry:plan-diff"}
        self.assertTrue(c)
        out, notes, _ = self.end(made, due(made[0]) if made[0].due() else None)
        return made[0], c, {r["cell"] for r in out}, notes

    def held(self, rows):
        return {c.cell[5:].split("+")[0]: "broken" for c in W.plan(HOLT + " plan", R_HOLT + rows).due()}

    def test_a_blessed_change_waits_for_the_gate(self):
        self.changed()
        self.bless()
        p, c, got, notes = self.carried([])
        self.assertEqual(got & c, set())
        self.assertIn(f"no rows for {len(c)} cells carried by their golden plans: gate:holt hasn't passed at this bko-holt "
                      "(t2 GateTest2 holt): gate:holt: no PASS that counts with it", notes)
        p, c, got, notes = self.carried([self.gate("PASS")])
        self.assertEqual((got & c, notes), (c, []))

    def test_nothing_due(self):
        """What the change needs is held, so nothing is due, no runner runs, and nor does its gate."""
        self.changed()
        self.bless()
        p, c, got, _ = self.carried([], holds=self.held([]))
        self.assertEqual((p.due(), got & c), ([], set()))

    def test_a_gate_that_failed(self):
        """Its plan_diff names the plans that differ; that it failed says that the rest isn't sure either."""
        self.changed()
        rows = [self.gate("FAIL")]
        p, c, got, _ = self.carried(rows, holds=self.held(rows))
        self.assertEqual((p.due(), got & c), ([], set()))

    def test_a_resumed_run_waits_too(self):
        self.changed()
        self.bless()
        first = self.make(HOLT, R_HOLT)
        made = self.resumed(first, self.make(HOLT, R_HOLT))
        c = {x.cell for x in made[0].by_status("carried") if x.rule == "carry:plan-diff"}
        out, _, _ = self.end(made, due(first[0]), ran=first[0])
        self.assertEqual((bool(c), {r["cell"] for r in out} & c), (True, set()))


class Classes(Case):
    """Class B2's four FreeBSD guests after a change that they share."""

    def make(self, rows=(), **kw):
        return super().make(kw.pop("text", STIC), R_STIC + list(rows), **kw)

    def setUp(self):
        W.edit("testvm/stictest1/freebsd15/extra.sh", "# shared, changed\n", commit=True)

    def classed(self, made, cells, **kw):
        out, notes, done = self.end(made, cells, **kw)
        return {r["cell"] for r in out if r["kind"] == "class"}, notes, done

    def test_its_representative_passes(self):
        made = self.make()
        self.assertEqual([st(made[0], c) for c in B2], [("due", "class:B2")] + [("class-pending", "class:B2")] * 3)
        self.assertEqual(self.classed(made, due(made[0]))[0], set(B2[1:]))

    def test_one_that_cant_run_represents_nobody(self):
        for opts in ({"holds": {"freebsd15": "broken"}}, {"identity_bad": {"freebsd15": "x"}}):
            with self.subTest(opts):
                made = self.make(**opts)
                self.assertEqual([st(made[0], c)[0] for c in B2], ["not-runnable", "due", "class-pending", "class-pending"])
                self.assertEqual(self.classed(made, due(made[0]))[0], set(B2[2:]))

    def test_nor_is_one_represented(self):
        made = self.make(holds={"ghostbsd26-zfs": "broken"})
        self.assertEqual(self.classed(made, due(made[0]))[0], {B2[1], B2[3]})

    def test_lost_stopped_or_failed(self):
        made = self.make()
        cells = {c: v for c, v in due(made[0]).items() if c != B2[0]}
        self.assertEqual(self.classed(made, due(made[0]), lost=(B2[0],))[0], set())
        self.assertEqual(self.classed(made, cells, stops=[HARNESS_STOP])[0], set())
        for v in ("FAIL", "FLAKY-FAIL", "HARNESS"):
            self.assertEqual(self.classed(made, dict(cells, **{B2[0]: v}))[0], set(), v)
        # one that passed before the stop stands for its class all the same
        self.assertEqual(self.classed(made, {B2[0]: "PASS"}, stops=[HARNESS_STOP])[0], set(B2[1:]))

    def test_a_word_that_names_guests(self):
        made = self.make(text=STIC + " freebsd15 debian12")
        self.assertEqual(self.classed(made, due(made[0]))[0], set())

    def test_interrupted_and_resumed(self):
        first = self.make()
        self.assertEqual(self.classed(self.resumed(first, self.make()), due(first[0]), ran=first[0])[0], set(B2[1:]))
        # one that isn't class-pending in the fresh plan (its guest was updated meanwhile) gets no row
        fa = W.facts(gens={"ghostbsd26-zfs": 2})
        made = self.resumed(first, self.make(facts=fa))
        self.assertEqual(self.classed(made, due(first[0]), ran=first[0])[0], {B2[1], B2[3]})

    def test_a_representative_that_failed_isnt_replaced(self):
        """Its run stopped before the fan-out: the next one runs them all, as that one would have."""
        made = self.make()
        _, _, done = self.classed(made, {B2[0]: "FAIL"}, stops=[HARNESS_STOP])
        made = self.make(done)
        self.assertEqual([st(made[0], c) for c in B2], [("due", "failed")] + [("due", "fanout:B2")] * 3)
        self.assertEqual(made[0].cell(B2[1]).reasons[-1], f"{B2[0]} FAILed with this change: {done[0]['id']}")
        self.assertEqual(self.classed(made, due(made[0], freebsd15="FAIL"))[0], set())
        # with the change that failed changed again, one stands for the others; the one that failed runs itself
        W.edit("testvm/stictest1/freebsd15/extra.sh", "# shared, and repaired\n", commit=True)
        made = self.make(done)
        self.assertEqual([st(made[0], c) for c in B2],
                         [("due", "failed"), ("due", "class:B2"), ("class-pending", "class:B2"), ("class-pending", "class:B2")])
        # with that one's own PASS since, nothing is held against the change, and that PASS stands for the others
        W.edit("testvm/stictest1/freebsd15/extra.sh", "# shared, changed\n", commit=True)
        p = self.make(done)[0]
        good = W.row(p.cell(B2[0]), "chopin", plan_=p)
        made = self.make(done + [good])
        self.assertEqual([st(made[0], c) for c in B2], [("current", None)] + [("class-pending", "class:B2")] * 3)
        self.assertEqual(self.classed(made, None)[0], set(B2[1:]))


if __name__ == "__main__":
    unittest.main()
