"""The one rule for evidence (t2lib/evidence.py; README, "How a plan decides"; script audit issues 36 and 7): a cell that
ran nothing gets its PASS row only when a counted PASS stands for every input of it that changed, a cell that lacks such
a PASS is due where it can get it, and an open FAIL is answered where it was made.  A test for each case that broke it;
test_plan_worlds.py looks for others.  Over the synthetic world of tests/fixtures/p2/world.py; no host."""

import itertools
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

from t2lib import plan, run   # noqa: E402
import world                  # noqa: E402

HOLT, STIC, RUNS = "HoltTest2", "SticTest2 rel4", itertools.count()
B2 = ("stic:freebsd15", "stic:freebsd15-geli", "stic:ghostbsd26-zfs", "stic:hardenedbsd15-zfs")
EXTRA = "testvm/stictest1/freebsd15/extra.sh"       # the four's shared check file
LINUX = ("holt:omarchy", "holt:nixos2605", "holt:debian12", "holt:mint22")
B3 = ("stic:freebsd15-ufs", "stic:ghostbsd26", "stic:hardenedbsd15")     # (the first is a plumbing canary)
SPEC, LIMITS = "testvm/test2/stic/manifests.json", "testvm/test2/stic/limits.json"
UNCOMMITTED = {"committed": False, "dirty": {"testvm/vm-run": "sha256:" + "0" * 64}}


def setUpModule():
    global W, BASE, R_HOLT, R_STIC, TMP
    TMP = tempfile.mkdtemp(prefix="t2-plan-evidence-")
    W = world.World(TMP)
    BASE = W.head()
    R_HOLT = W.seed(W.plan(HOLT + " plan"))
    R_STIC = W.seed(W.plan(STIC + " plan"), age={B2[0]: 48})


def tearDownModule():
    shutil.rmtree(TMP, ignore_errors=True)


def st(p, cell):
    return p.cell(cell).status, p.cell(cell).rule


class Case(unittest.TestCase):
    def tearDown(self):
        W.reset(BASE)

    def go(self, text, rows, verdicts=None, on=None, classes=None, res=(), late=(), resumed=False, **kw):
        """A run of TEXT over ROWS: VERDICTS {due cell: verdict, or keywords of its row; None: it left none}, the others
        PASS; ON {cell: host}, else the plan's own, else the last one that may run it; LATE: the cells whose rows the pull
        after the run didn't get; RESUMED: cut off before the derived rows, with the run's own rows in the ledger.  -> (its
        plan, ROWS and its own rows, the derived ones, the notes)."""
        ctx = W.ctx(rows, **kw)
        ctx.classes.update(classes or {})
        wd = W.word(text, ctx)
        p, done = plan.make(wd, ctx), []
        for c in p.due():
            v = (verdicts or {}).get(c.cell, "PASS")
            if v is not None:
                h = (on or {}).get(c.cell) or (c.host if c.host != "any" else max(c.keys))
                done.append(W.row(c, h, plan_=p, extra={"try_ran": True}, **(v if isinstance(v, dict) else {"verdict": v})))
        out = {"cells": [{"cell": r["cell"], "verdict": r["verdict"], "rows": [r["id"]], "attempt": 1} for r in done] + list(res)}
        notes = []
        out, rows = out if p.due() else None, rows + [r for r in done if r["cell"] not in late]
        if resumed:
            p = run.adopt_inputs(run.plan_from_json(json.loads(json.dumps(p.to_json())), wd), W.plan(text, rows, **kw))
        made = run.derived_rows(p, f"t2x-20261109T0001-{next(RUNS):04x}", wd, ctx, out, rows, notes=notes)
        return p, rows, W.derived(made), notes

    def cells(self, rows):
        return sorted({r["cell"] for r in rows})


class RusticPanel(Case):
    """HoltTest2 past a new rustic-bko."""

    def new(self, **tags):
        """The hosts' facts, each with its rustic-bko's tag."""
        return {h: W.facts(rustic_tag=tags.get(h, "bko2"))[h] for h in world.HOSTS}

    def cells(self, rows):
        return sorted({r["cell"] if isinstance(r, dict) else r.cell for r in rows})

    def test_a_pass_that_doesnt_count_vouches_for_nothing(self):
        """Finding 1: omarchy passed from a copy with an uncommitted edit, at today's key."""
        kw = dict(universe=LINUX, facts=self.new())
        p, rows, out, notes = self.go(HOLT, R_HOLT, {"holt:omarchy": UNCOMMITTED}, **kw)
        self.assertEqual(st(p, "holt:mint22")[0], "carried")
        self.assertEqual((self.cells(out), len(notes)), ([], 1))
        self.assertIn("the panel didn't pass (holt:omarchy", notes[0])
        # and it is due until one that counts, however often it comes to nothing beside that PASS
        for v in (None, "HARNESS"):
            p, rows, out, _ = self.go(HOLT, rows, {"holt:omarchy": v}, res=[{"cell": "holt:omarchy", "verdict": v, "rows": []}], **kw)
            self.assertEqual((self.cells(p.due()), self.cells(out)), (["holt:omarchy"], []))
        self.assertEqual(self.cells(self.go(HOLT, rows, **kw)[2]), ["holt:debian12", "holt:mint22"])

    def test_a_platform_without_a_panel_runs_its_cells(self):
        """Finding 2: nothing vouches for its rustic-bko (linux-arm64 has none)."""
        holt = dict(W.ctx().classes["holt"])
        holt["rustic_panel"] = {k: v for k, v in holt["rustic_panel"].items() if k != "illumos"}
        cells = ("holt:omnios60", "holt:omnios60-mirror", "holt:oi2610")
        p, _, out, _ = self.go(HOLT, R_HOLT, dict.fromkeys(cells), classes={"holt": holt}, universe=cells, facts=self.new())
        self.assertEqual([st(p, c) for c in cells], [("due", "holt:rustic")] * 3)
        self.assertEqual(out, [])
        self.assertIn("illumos has no rustic panel (classes.json)", p.cell("holt:oi2610").reasons[0])

    def test_two_hosts_with_two_rustic_bkos(self):
        """Finding 4: the panel passed with one of them, and the cells carried by the other's wait for a PASS with that."""
        kw = dict(universe=LINUX, facts=self.new(chopin="bko2", cinqcent="bko3"))
        rows = [dict(r, host="cinqcent") for r in R_HOLT]       # (one key then: either could have run them)
        p = W.plan(HOLT + " plan", rows, **kw)
        rows += [W.row(p.cell(c), "chopin", plan_=p) for c in LINUX[:2]]
        for asked in (list(LINUX[:2]), []):
            p, rows, out, _ = self.go(HOLT, rows, **kw)
            self.assertEqual(([c.cell for c in p.due()], {h for c in p.due() for h in c.keys}),
                             (sorted(asked), {"cinqcent"} if asked else set()))
            self.assertEqual(self.cells(out), ["holt:debian12", "holt:mint22"])

    def test_a_panel_guest_that_one_host_can_run(self):
        """The Check's point 3: omarchy wants chopin's rescuer, and no other host's rustic-bko can ever pass with it."""
        f = W.facts(rustic_tag="bko2", uefi_rescuer=("chopin",))
        f["cinqcent"]["sets"]["bko-bin"] = W.binset("bko3", W.forks["c0"])
        seeds = [dict(r, host="cinqcent") if r["cell"] in LINUX[2:] else r for r in R_HOLT]
        rows = seeds
        for i in range(4):
            p, rows, out, _ = self.go(HOLT, rows, universe=LINUX, facts=f)
            if i == 0:
                self.assertEqual(st(p, "holt:mint22"), ("due", "holt:rustic"))
                self.assertIn("no host can run holt:omarchy with cinqcent's rustic-bko", p.cell("holt:mint22").reasons[0])
            rows += out
        p = W.plan(HOLT + " plan", rows, universe=LINUX, facts=f)
        self.assertEqual({c.status for c in p.cells}, {"current"})

    def test_a_fail_on_a_host_that_isnt_in_the_run(self):
        """omarchy FAILed with the new rustic-bko on cinqcent and passed with it on chopin, and now --hosts chopin: the rows
        wait, and omarchy, which no run on chopin can answer for, isn't due there for ever."""
        facts = {h: W.facts(rustic_tag="bko2", gens={"omarchy": n})[h] for n, h in enumerate(world.HOSTS, 2)}
        p = W.plan(HOLT + " plan", R_HOLT, universe=LINUX, facts=W.facts(gens={"omarchy": 4}))
        rows = R_HOLT + [W.row(p.cell("holt:omarchy"), "cinqcent", plan_=p)]        # (its image before the one that FAILed)
        p = W.plan(HOLT + " plan", rows, universe=LINUX, facts=facts)
        rows += [W.row(p.cell("holt:nixos2605"), "chopin", plan_=p)] + [
            W.row(p.cell("holt:omarchy"), h, verdict=v, plan_=p) for h, v in (("cinqcent", "FAIL"), ("chopin", "PASS"))]
        one = dict(universe=LINUX, facts={"chopin": facts["chopin"]}, hosts=("chopin",))
        p, _, out, notes = self.go(HOLT, rows, **one)
        self.assertEqual((self.cells(p.due()), self.cells(out)), ([], []))
        self.assertIn(f"holt:omarchy: FAIL {rows[-2]['id']} on cinqcent, which no run here answers", " ".join(notes))
        self.assertEqual(self.go(HOLT, rows, resumed=True, **one)[2], [])
        # and without that FAIL they are written, or when it was on a machine that is no farm host any more
        for bad in [], [dict(rows[-2], host="gone")]:
            self.assertEqual(self.cells(self.go(HOLT, rows[:-2] + bad + rows[-1:], **one)[2]), ["holt:debian12", "holt:mint22"])
        # the same with both hosts, when omarchy is held or cinqcent can't run it any more; but not once cinqcent's omarchy is
        # the one that passed on chopin
        for n, want in (3, []), (2, ["holt:debian12", "holt:mint22"]):
            both, poor = (dict(facts, cinqcent=W.facts(rustic_tag="bko2", gens={"omarchy": n}, uefi_rescuer=u)["cinqcent"])
                          for u in (world.HOSTS, ("chopin",)))
            for kw in {"facts": both, "holds": {"omarchy": "broken"}}, {"facts": both, "identity_bad": {"omarchy": "x"}}, {"facts": poor}:
                with self.subTest((n, sorted(kw))):
                    p, _, out, notes = self.go(HOLT, rows, universe=LINUX, **kw)
                    self.assertEqual((self.cells(p.due()), self.cells(out)), ([], want))
                    self.assertEqual(rows[-2]["id"] in " ".join(notes), not want)

    def test_an_answered_fail_on_a_host_that_isnt_in_the_run(self):
        """omarchy FAILed on cinqcent, by bko-holt's fault, and passed on chopin since: at the same key; once that was mended, or
        the file that was at fault isn't one of its checks any more; by an edit that is gone again, on hosts whose omarchy
        differs, both with a PASS from before it.  With --hosts chopin as with both."""
        same, new = self.new(), W.facts(rustic_tag="bko2", gens={"omarchy": 2})
        differ = dict(same, cinqcent=new["cinqcent"])
        seeds = [r for r in R_HOLT if r["cell"] in LINUX]

        def ran(rows, *verdicts, facts=same):
            p = W.plan(HOLT + " plan", rows, universe=LINUX, facts=facts)
            return [W.row(p.cell(c), h, verdict=v, plan_=p) for c, h, v in verdicts]
        om, nix = LINUX[:2]
        spec = "testvm/test2/holt/spec.json"
        for what in "the same key", "mended", "dropped", "gone again":
            with self.subTest(what):
                W.reset(BASE)
                rows, facts = list(seeds), same
                if what == "gone again":
                    facts = differ
                    rows += ran(rows, (om, "chopin", "PASS"), (om, "cinqcent", "PASS"), (nix, "chopin", "PASS"), facts=facts)
                if what == "dropped":
                    doc = json.loads(W.read(spec))
                    doc["kinds"]["linux"]["harness"].append(EXTRA)
                    W.edit(spec, json.dumps(doc), commit=True)
                elif what != "the same key":
                    W.edit("holt/src/load/exec.rs", "// broken\n", commit=True)
                rows += ran(rows, (om, "cinqcent", "FAIL"), facts=facts)
                if what == "the same key":
                    rows += ran(rows, (om, "chopin", "PASS"), (nix, "chopin", "PASS"))
                    facts = new
                W.reset(BASE)
                if what != "gone again":
                    rows += ran(rows, (om, "chopin", "PASS"), (nix, "chopin", "PASS"), facts=facts)
                for hosts in world.HOSTS, ("chopin",):
                    p, _, out, _ = self.go(HOLT, rows, universe=LINUX, facts={h: facts[h] for h in hosts}, hosts=hosts)
                    self.assertEqual((self.cells(p.due()), self.cells(out)), ([], ["holt:debian12", "holt:mint22"]), hosts)

    def test_a_fail_with_the_old_rustic_bko_on_a_host_that_isnt_in_the_run(self):
        """omarchy FAILed on cinqcent by a fault of rustic-bko bko2; bko3 mends it, every host has it, and the panel passed with it on
        chopin: a run on chopin alone writes the rows as one on both hosts does, though it can't know that cinqcent's is bko3."""
        def ran(facts, *verdicts):
            p = W.plan(HOLT + " plan", seeds, universe=LINUX, facts=facts)
            return [W.row(p.cell(c), h, verdict=v, plan_=p) for c, h, v in verdicts]
        seeds, passed = [r for r in R_HOLT if r["cell"] in LINUX], [(c, "chopin", "PASS") for c in LINUX[:2]]
        bad, new = (LINUX[0], "cinqcent", "FAIL"), self.new(chopin="bko3", cinqcent="bko3")
        rows = seeds + ran(self.new(), bad) + ran(new, *passed)
        for hosts in world.HOSTS, ("chopin",):
            p, _, out, notes = self.go(HOLT, rows, universe=LINUX, facts={h: new[h] for h in hosts}, hosts=hosts)
            self.assertEqual((self.cells(p.due()), self.cells(out), notes), ([], ["holt:debian12", "holt:mint22"], []), hosts)
        # while cinqcent is in the run and has bko2, omarchy is to run there and the rows wait; so they do when it is held
        mixed = self.new(chopin="bko3")
        rows = seeds + ran(mixed, bad, *passed)
        for kw, due in ({}, ["holt:omarchy"]), ({"holds": {"omarchy": "broken"}}, []):
            p, _, out, _ = self.go(HOLT, rows, {LINUX[0]: None}, universe=LINUX, facts=mixed, **kw)
            self.assertEqual((self.cells(p.due()), self.cells(out)), (due, []))

    def test_a_golden_plan_wants_a_gate_holt_that_counts(self):
        """Finding 6: gate:holt passed from an uncommitted copy; it may still say which plans changed."""
        W.edit("holt/src/load/commands.rs", "// changed\nfn c() {}\n", commit=True)
        W.edit("holt/tests/corpus/mint22/plan.txt", "# new plan\n", commit=True)
        gp = W.plan("GateTest2 plan")
        gate = [W.row(gp.cell("gate:holt"), "chopin", extra={"plan_diff": {}}, plan_=gp, **kw) for kw in (UNCOMMITTED, {})]
        cells = ("holt:debian12", "holt:mint22")
        for rows, want in ((gate[:1], []), (gate[1:], ["holt:debian12"])):
            p, _, out, notes = self.go(HOLT, R_HOLT + rows, universe=cells)
            self.assertEqual([st(p, c) for c in cells], [("carried", "carry:plan-diff"), ("due", "holt:plan-diff")])
            self.assertEqual((self.cells(out), sum("gate:holt" in n for n in notes)), (want, not want))
        # an older PASS says nothing of changed code, nor does an older FAIL, on a host that isn't in the run either
        doc = json.loads(W.read("testvm/test2/gate/layers.json"))
        del doc["entries"]["holt"]["pin"]           # (as the real one: any host runs it)
        W.edit("testvm/test2/gate/layers.json", json.dumps(doc), commit=True)
        gp = W.plan("GateTest2 plan")
        bad = W.row(gp.cell("gate:holt"), "cinqcent", verdict="FAIL", plan_=gp)
        W.edit("holt/src/load/commands.rs", "// changed\nfn d() {}\n", commit=True)
        gp = W.plan("GateTest2 plan")
        unc, ok, now = [W.row(gp.cell("gate:holt"), h, extra={"plan_diff": {}}, plan_=gp, **kw) for h, kw in (
            ("chopin", UNCOMMITTED), ("chopin", {}), ("cinqcent", {"verdict": "FAIL"}))]
        one = dict(universe=cells, hosts=("chopin",), facts={"chopin": W.facts()["chopin"]})
        for rows, want in ((gate[1:] + [unc], []), ([bad, ok], ["holt:debian12"]), ([ok, now], [])):
            p, _, out, _ = self.go(HOLT, R_HOLT + rows, **one)
            self.assertEqual((st(p, cells[0]), self.cells(out)), (("carried", "carry:plan-diff"), want))


class ImgBinaries(Case):
    """Finding 3: what ImgTest2 takes a carried row of HoltTest2 for, per binary."""

    def state(self, rows, facts, name):
        ctx = W.ctx(rows, facts=facts)
        pl = plan.Planner(W.word("ImgTest2 plan", ctx), ctx)
        return pl.binary_state([("holt", f"linux/{name}", self.val[name])], lambda r: r["cell"] == "holt:mint22")[0]

    def test_each_link_answers_for_the_binary_that_is_judged(self):
        for f in ("holt/Cargo.toml", "holt/Cargo.lock"):
            W.edit(f, W.read(f).replace("0.2.4", "0.2.5"), commit=True)
        both = W.facts(rustic_tag="bko2")
        p, rows, out, _ = self.go(HOLT, R_HOLT, universe=LINUX, facts=both)
        row = next(r for r in out if r["cell"] == "holt:mint22")
        self.val = {n: row["inputs"]["bin"][f"linux/{n}"] for n in ("bko-holt", "rustic-bko")}
        self.assertEqual((self.state(rows + out, both, "bko-holt"), self.state(rows + out, both, "rustic-bko")),
                         ("carried", "carried-other"))
        # the row of before there was extra.evidence: its rule says nothing of two binaries at once
        old = dict(row, rule="carry:version-only", extra={})
        self.assertEqual([self.state(rows + [old], both, n) for n in self.val], ["carried-other"] * 2)
        # a later link that changed another binary only is passed through, and one whose end doesn't count isn't
        self.assertEqual([e["rule"] for e in row["extra"]["evidence"]], ["carry:version-only", "carry:rustic-panel"])
        for r in rows:
            if r["cell"] == "holt:mint22":
                bad = [dict(r, **UNCOMMITTED) if x is r else x for x in rows]
        self.assertEqual(self.state(bad + out, both, "bko-holt"), "carried-other")

    def test_a_link_that_changed_another_binary_is_passed_through(self):
        one = W.facts(rustic_tag="bko2")
        _, rows, out, _ = self.go(HOLT, R_HOLT, universe=LINUX, facts=one)
        for f in ("holt/Cargo.toml", "holt/Cargo.lock"):
            W.edit(f, W.read(f).replace("0.2.4", "0.2.5"), commit=True)
        _, rows, out, _ = self.go(HOLT, rows + out, universe=LINUX, facts=one)
        row = next(r for r in out if r["cell"] == "holt:mint22")
        self.assertEqual(row["rule"], "carry:version-only")
        self.val = {n: row["inputs"]["bin"][f"linux/{n}"] for n in ("bko-holt", "rustic-bko")}
        self.assertEqual([self.state(rows + out, one, n) for n in self.val], ["carried", "carried-other"])


    def test_an_images_own_two_ran_together_but_for_version_lines(self):
        """A bko-rescue whose every link kept it, but not the bko-holt beside it: that pair never ran.  A comment in holt/src
        moves lines (carry:same-code), which a PASS is carried past, but no image is let by for."""
        cell = "holt:netbsd11+rescue"
        for text, files, state in (("version-only", ("holt/Cargo.toml", "holt/Cargo.lock"), "carried"),
                                   ("same-code", ("holt/src/main.rs",), "none")):
            with self.subTest(text):
                W.reset(BASE)
                rows = W.seed(W.plan(HOLT + " plan", universe=(cell,)))
                for f in files:
                    W.edit(f, W.read(f).replace("0.2.4", "0.2.5") if state == "carried" else W.read(f) + "// c\n", commit=True)
                _, rows, out, _ = self.go(HOLT, rows, universe=(cell,))
                self.assertEqual([r["rule"] for r in out], ["carry:" + text])
                ctx, im = W.ctx(rows + out), W.images("i1")["netbsd"]
                got = plan.Planner(W.word("ImgTest2 plan", ctx), ctx).judge_binary("netbsd", "bko-rescue", im["bins"]["bko-rescue"], im)
                self.assertEqual(got["state"] in ("real", "carried") and not got.get("gap"), state == "carried", got)
                # an image from before one was asked for says what its two lack, and that row makes it no worse
                im["test"]["name"] = "backotter-live-netbsd-dev.20261220.0-amd64.img"
                if state != "carried":
                    for rs in (rows + out, rows):
                        ctx = W.ctx(rs)
                        got = plan.Planner(W.word("ImgTest2 plan", ctx), ctx).judge_binary("netbsd", "bko-rescue", im["bins"]["bko-rescue"], im)
                        self.assertEqual((got["state"], got.get("gap")), ("real", "not tested with its image's own bko-holt"))


class Classes(Case):
    """SticTest2's classes: one guest's PASS for the others' change."""

    def seeds(self):
        return [r for r in R_STIC if r["cell"] in B2]

    def go(self, rows, verdicts=None, **kw):
        return super().go(STIC, rows, verdicts, universe=kw.pop("universe", B2), **kw)

    def shared(self, text):
        W.edit(EXTRA, text, commit=True)

    def test_a_mate_failed_with_the_change_among_others(self):
        """Finding 5: with A freebsd15 stands for the class and fails, then another shared file changes too: A may still
        break a guest of the class, whoever passes with both."""
        self.shared("# A\n")
        _, rows, out, _ = self.go(self.seeds(), {B2[0]: "FAIL"})
        self.assertEqual(out, [])
        W.edit("testvm/compare/fsmeta.py", W.read("testvm/compare/fsmeta.py") + "# B\n", commit=True)
        p, more, out, _ = self.go(rows, {B2[0]: "FAIL"})
        self.assertEqual([st(p, c) for c in B2], [("due", "failed")] + [("due", "fanout:B2")] * 3)
        self.assertEqual(out, [])
        # what failed has changed again: one may stand for the others, and freebsd15 runs for its own FAIL
        self.shared("# not A\n")
        p, _, out, _ = self.go(rows)
        self.assertEqual([st(p, c)[0] for c in B2], ["due", "due", "class-pending", "class-pending"])
        self.assertEqual(self.cells(out), sorted(B2[2:]))

    def test_a_mates_fail_that_isnt_committed_or_is_by_hand(self):
        """It is open at its key (rule 2), so it speaks against the change as any other."""
        self.shared("# A\n")
        p = W.plan(STIC + " plan", self.seeds(), universe=B2)
        for kw in (UNCOMMITTED, {"rule": "test1"}):
            with self.subTest(str(kw)[:15]):
                bad = W.row(p.cell(B2[2]), "chopin", verdict="FAIL", plan_=p, **kw)
                q, _, out, _ = self.go(self.seeds() + [bad], {B2[2]: None})
                self.assertEqual([st(q, c) for c in B2[1:]], [("due", "fanout:B2"), ("due", "failed"), ("due", "fanout:B2")])
                self.assertEqual(out, [])
                # and that guest is held, or has another identity: the FAIL says what it said, and the guest isn't due; also
                # when it is cinqcent now that has the image which FAILed on chopin
                g = B2[2][5:]
                moved = dict(W.facts(), chopin=W.facts(gens={g: 2})["chopin"])
                for held in {"holds": {g: "broken"}}, {"identity_bad": {g: "x"}}, {"holds": {g: "broken"}, "facts": moved}:
                    q, _, out, _ = self.go(self.seeds() + [bad], **held)
                    self.assertEqual([st(q, c)[1] for c in B2 if c != B2[2]], ["fanout:B2"] * 3)
                    self.assertEqual((st(q, B2[2])[0], out), ("not-runnable", []))

    def test_a_mates_answered_fail_on_a_host_that_isnt_in_the_run(self):
        """freebsd15 FAILed on cinqcent with the shared edit, by a fault of its own check, and passed once that was mended."""
        own = "testvm/stictest1/freebsd15/check.sh"
        self.shared("# A\n")
        p = W.plan(STIC + " plan", self.seeds(), universe=B2)
        rows = self.seeds() + [W.row(p.cell(B2[0]), "cinqcent", verdict="FAIL", plan_=p)]
        both, one = {}, dict(hosts=("chopin",), facts={"chopin": W.facts()["chopin"]})
        for kw in one, both:
            self.assertEqual([st(W.plan(STIC + " plan", rows, universe=B2, **kw), c)[1] for c in B2], ["failed"] + ["fanout:B2"] * 3)
        W.edit(own, W.read(own) + "# mended\n", commit=True)
        rows.append(W.row(W.plan(STIC + " plan", rows, universe=B2).cell(B2[0]), "chopin", plan_=p))       # (by itself)
        for kw in one, both:
            p, _, out, _ = self.go(rows, **kw)
            self.assertEqual(([c.cell for c in p.due()], self.cells(out)), ([], sorted(B2[1:])))
            self.assertEqual([(c.cell, c.rule) for c in W.plan(STIC + " plan", rows + out, universe=B2, **one).due()], [])

    def test_a_mates_fail_with_another_round_on_a_host_that_isnt_in_the_run(self):
        """freebsd15 FAILed on cinqcent by a fault of the last round's, and passed on chopin with the one that mends it."""
        rows = self.seeds()
        for c, host, verdict in ("c2", "cinqcent", "FAIL"), ("c3", "chopin", "PASS"):
            facts = W.facts(round_commits=W.forks[c], round_tag="r" + c)
            p = W.plan(STIC + " plan", rows, universe=B2, facts=facts)
            rows.append(W.row(p.cell(B2[0]), host, verdict=verdict, plan_=p))
        for hosts in world.HOSTS, ("chopin",):
            p, _, out, _ = self.go(rows, facts={h: facts[h] for h in hosts}, hosts=hosts)
            self.assertEqual((self.cells([vars(c) for c in p.due()]), self.cells(out)), ([], sorted(B2[1:])), hosts)

    def test_an_older_result_on_a_host_that_isnt_in_the_run_hides_no_fail(self):
        """freebsd15's newest result on cinqcent is of the round before, and it FAILed on chopin with the new one: (a) after a PASS
        of each, by a FAIL that stands at its key alone; (b) after a FAIL there, and geli passed.  Its image is updated since, and
        a run on chopin alone brings no verdict of it, or it is held: no class row is written over that FAIL."""
        new, g = dict(round_commits=W.forks["c2"], round_tag="rel6"), B2[0][5:]
        was, now = (W.plan(STIC + " plan", self.seeds(), universe=B2, facts=f) for f in (W.facts(), W.facts(**new)))

        def ran(p, cell, verdict="PASS", host="chopin", **kw):
            return W.row(p.cell(cell), host, verdict=verdict, plan_=p, **kw)
        there = [dict(r, host="cinqcent") for r in self.seeds()]
        cases = {f"(a) {n}": there + [ran(now, B2[0]), ran(now, B2[0], "FAIL", **kw)] for n, kw in (
            ("uncommitted", UNCOMMITTED), ("by hand", {"rule": "test1"}), ("a known flake", {"extra": {"flake": True}}))}
        cases["(b)"] = self.seeds() + [ran(was, B2[0], "FAIL", "cinqcent"), ran(now, B2[0], "FAIL"), ran(now, B2[1])]
        facts = W.facts(gens={g: 2}, **new)
        for name, rows in cases.items():
            for hosts, kw in (world.HOSTS, {}), (("chopin",), {}), (("chopin",), {"holds": {g: "broken"}}):
                with self.subTest((name, hosts, sorted(kw))):
                    p, _, out, _ = self.go(rows, {B2[0]: None}, facts={h: facts[h] for h in hosts}, hosts=hosts, **kw)
                    self.assertEqual(([st(p, c) for c in B2[2:]], self.cells(out)), ([("due", "fanout:B2")] * 2, []))

    def test_a_mates_fail_whose_row_isnt_here_yet(self):
        """geli runs for its own update and FAILs; its host answers no pull after the run, whose result says so."""
        self.shared("# A\n")
        for resumed in (False, True):
            p, rows, out, notes = self.go(self.seeds(), {B2[1]: "FAIL"}, late=B2[1:2], resumed=resumed, facts=W.facts(gens={"freebsd15-geli": 2}))
            self.assertEqual(({r["verdict"] for r in rows}, out), ({"PASS"}, []))
            self.assertIn(f"no class:B2 rows for 2 cells: {B2[1]}: FAIL in this run", notes)

    def test_a_guests_own_limits_are_its_own_input(self):
        """geli passed with the shared edit and never had freebsd15's new limits: they are judged by a run of freebsd15's."""
        self.shared("# A\n")
        W.edit(LIMITS, json.dumps({B2[0][5:]: {"fsmeta": "tight"}}), commit=True)
        p, rows, out, _ = self.go(self.seeds(), {B2[0]: None})
        self.assertEqual((st(p, B2[0])[0], self.cells(out)), ("due", list(B2[2:])))
        p, _, out, _ = self.go(rows + out)
        self.assertEqual((self.cells([vars(c) for c in p.due()]), out), ([B2[0]], []))

    def test_a_resumed_run_takes_what_stands_from_one_plan(self):
        """freebsd15 runs for its own FAIL and geli for the class; cut off after freebsd15's PASS and resumed.  Planned
        again, the class stands on freebsd15's PASS, while the saved plan still says geli."""
        self.shared("# A\n")
        _, rows, _, _ = self.go(self.seeds(), {B2[0]: "FAIL", B2[1]: None})
        self.shared("# B\n")
        p, rows, out, _ = self.go(rows, {B2[1]: None}, resumed=True)
        self.assertEqual([c.rep for c in p.by_status("class-pending")], [B2[1]] * 2)
        self.assertEqual([(r["cell"], r["via"], r["rule"], r["reasons"]) for r in out],
                         [(c, rows[-1]["id"], "class:B2", [f"{B2[0]} passed for B2"]) for c in B2[2:]])

    def test_a_resumed_cell_that_stands_otherwise_now_gets_no_row(self):
        """adopt_inputs: with another status or other keys than the saved plan's, nothing of the new plan's is taken."""
        self.shared("# A\n")
        ctx = W.ctx(self.seeds(), universe=B2)
        wd = W.word(STIC, ctx)
        p = plan.make(wd, ctx)
        cell = p.by_status("class-pending")[0].cell
        bad = W.row(p.cell(cell), "chopin", verdict="FAIL", plan_=p)
        ok = W.row(p.cell(p.cell(cell).rep), "chopin", plan_=p)
        for rows, facts, taken in ([ok], W.facts(), True), ([ok, bad], W.facts(), False), ([], W.facts(gens={cell[5:]: 2}), False), \
                ([], W.facts(round_commits=W.forks["c2"], round_tag="rel6"), False):
            fresh = W.plan(STIC, self.seeds() + rows, universe=B2, facts=facts)
            pc = run.adopt_inputs(run.plan_from_json(json.loads(json.dumps(p.to_json())), wd), fresh).cell(cell)
            self.assertEqual((bool(pc.vouchers), bool(pc.res)), (taken, taken), (fresh.cell(cell).status, dict(fresh.cell(cell).keys)))
        # and with what stands comes the PASS that it stands on: here one that another machine's rows brought since
        old = next(r for r in self.seeds() if r["cell"] == cell)
        fresh = W.plan(STIC, self.seeds() + [ok, dict(old, id="mac-20261108T000000Z-ffffffff", t=ok["t"])], universe=B2)
        pc = run.adopt_inputs(run.plan_from_json(json.loads(json.dumps(p.to_json())), wd), fresh).cell(cell)
        self.assertEqual(pc.last_pass["id"], "mac-20261108T000000Z-ffffffff")

    def test_a_mate_fails_in_the_run_whose_representative_passes(self):
        """Finding 5's second case: geli runs for an update of its own guest too, and fails with the shared change."""
        self.shared("# A\n")
        kw = dict(facts=W.facts(gens={"freebsd15-geli": 2}))
        p, rows, out, notes = self.go(self.seeds(), {B2[1]: "FAIL"}, **kw)
        self.assertEqual([st(p, c)[0] for c in B2], ["due", "due", "class-pending", "class-pending"])
        self.assertEqual(out, [])
        self.assertIn(f"no class:B2 rows for 2 cells: {B2[1]}: FAIL {next(r['id'] for r in rows if r['verdict'] == 'FAIL')}", notes)
        p = self.go(rows, **kw)[0]
        self.assertEqual({st(p, c) for c in B2[2:]}, {("due", "fanout:B2")})

    def test_a_pass_from_before_a_revert(self):
        """The Check's point 1: s0 passed with the first rustic-bko and s1 with the second; nobody ran s0 with that one."""
        rows = self.seeds()
        facts = W.facts(round_commits=W.forks["c2"], round_tag="rel6")
        self.shared("# s1\n")
        p, rows, out, _ = self.go(rows, facts=facts)
        rows = rows + out
        for c in B2[1:]:        # (each with a PASS of its own)
            r = next(r for r in rows if r["cell"] == B2[0] and r["key"] == p.cell(B2[0]).key)
            rows.append(W.row(p.cell(c), "chopin", plan_=p, needs=r["needs"]))
        W.reset(BASE)
        for kw in ({"holds": {"freebsd15": "broken"}}, {"identity_bad": {"freebsd15": "x"}}, {}):
            with self.subTest(kw):
                p, _, out, _ = self.go(rows, dict.fromkeys(B2), facts=facts, **kw)
                self.assertEqual((sum(c.status == "due" for c in p.cells), out), (1, []))

    def test_an_input_that_a_mate_never_had_or_always_had(self):
        """The Check's point 2: freebsd15's check drops (or gains) a file of its own beside the shared edit."""
        spec = "testvm/test2/stic/manifests.json"
        doc = json.loads(W.read(spec))
        own = "testvm/holttest1d/ht1-lib.sh"
        with_it = json.loads(json.dumps(doc))
        with_it["entries"]["freebsd15"]["harness"].append(own)
        for was, now in ((with_it, doc), (doc, with_it)):
            with self.subTest("dropped" if was is with_it else "gained"):
                W.reset(BASE)
                W.edit(spec, json.dumps(was), commit=True)
                rows = W.seed(W.plan(STIC + " plan", universe=B2))
                W.edit(spec, json.dumps(now), commit=True)
                self.shared("# A\n")
                p, rows, out, _ = self.go(rows, {B2[0]: None})
                self.assertEqual(p.cell(B2[0]).status, "due")
                self.assertNotIn(B2[0], self.cells(out))
                p = W.plan(STIC + " plan", rows + out, universe=B2)
                self.assertEqual(self.cells([{"cell": c.cell} for c in p.due()]), [B2[0]])

    def test_a_mates_pass_stands_whenever_the_run_ended(self):
        """A run that stopped before it wrote its class rows: the next plan runs no second representative, and writes them."""
        self.shared("# A\n")
        _, rows, out, _ = self.go(self.seeds())
        self.assertEqual(self.cells(out), sorted(B2[1:]))
        p, _, again, _ = self.go(rows)
        self.assertEqual((p.due(), self.cells(again)), ([], sorted(B2[1:])))
        self.assertEqual({(r["via"], r["rule"]) for r in again}, {(rows[-1]["id"], "class:B2")})
        self.assertEqual(again[0]["extra"]["evidence"],
                         [{"rule": "class:B2", "inputs": ["harness:" + EXTRA], "rows": {B2[0]: rows[-1]["id"]}}])

    def test_the_rows_fall_when_the_representative_fails_later(self):
        """The Check's point 6: also after an update of its own guest, at another key, and with no other due set for want of
        the rows."""
        self.shared("# A\n")
        _, rows, out, _ = self.go(self.seeds())
        for gens in ({}, {"freebsd15": 2}):
            facts = W.facts(gens=gens)
            p = W.plan(STIC + " plan", rows + out, universe=B2, facts=facts)
            bad = W.row(p.cell(B2[0]), "chopin", verdict="FAIL", plan_=p)
            for more in (out, []):
                p = W.plan(STIC + " plan", rows + more + [bad], universe=B2, facts=facts)
                self.assertEqual([st(p, c) for c in B2], [("due", "failed")] + [("due", "fanout:B2")] * 3, (gens, bool(more)))

    def test_the_rows_under_newer_ones_fall_too(self):
        """A class row that a carried one, or a class row for another change, was written on: with those rows and for want of them."""
        self.shared("# A\n")
        _, rows, out, _ = self.go(self.seeds())
        doc = json.loads(W.read("testvm/test2/stic/manifests.json"))
        for c in B2[1:]:
            doc["entries"][c[5:]]["harness"].append("testvm/holttest1d/ht1-lib.sh")
        for kind, facts in (("carried", W.facts(round_commits=W.forks["c1"], round_tag="rel5")), ("class", W.facts())):
            with self.subTest(kind):
                if kind == "class":
                    W.edit("testvm/test2/stic/manifests.json", json.dumps(doc), commit=True)
                p, more, newer, _ = self.go(rows + out, facts=facts)
                self.assertEqual({r["kind"] for r in newer}, {kind})
                bad = W.row(p.cell(B2[0]), "chopin", verdict="FAIL", plan_=p)
                on = {r["cell"] for r in newer} - {B2[0]}
                for rs in (newer, []):
                    p = W.plan(STIC + " plan", more + rs + [bad], universe=B2, facts=facts)
                    self.assertEqual({c.cell: c.rule for c in p.due()}, {B2[0]: "failed", **dict.fromkeys(on, "fanout:B2")}, len(rs))

    def test_the_evidence_names_every_input(self):
        """The Check's point 9: a class row whose guest's fingerprint is new too says what stood for that."""
        fps = {g[5:]: W.fp(1) for g in B2}
        rows = [r for r in W.seed(W.plan(STIC + " plan", universe=B2, facts=W.facts(fps=fps)), age={B2[0]: 48})]
        moved = {g[5:]: W.fp(1, stic="s2", stic_was=("s1",)) for g in B2}
        self.shared("# A\n")
        p, rows, out, _ = self.go(rows, facts=W.facts(fps=moved))
        by = {r["id"]: r for r in rows}
        self.assertTrue(out)
        for r in out:
            old = next(x for x in rows if x["cell"] == r["cell"])
            changed = {f"{g}:{n}" for g in plan.HARD for n in set(old["inputs"].get(g) or {}) | set(r["inputs"].get(g) or {})
                       if (old["inputs"].get(g) or {}).get(n) != (r["inputs"].get(g) or {}).get(n)}
            self.assertEqual({i for e in r["extra"]["evidence"] for i in e["inputs"]}, changed)
            self.assertIn(r["via"], by)


class Canary(Case):
    """No key has the plumbing and the host versions: a derived row says the ones that the run it stands on had."""

    def test_a_canary_runs_itself_however_its_class_stands(self):
        """freebsd15-ufs is a canary, and ghostbsd26 passed for its class before the plumbing (a host's kernel) changed."""
        doc = json.loads(W.read(SPEC))
        for c in B3:
            doc["entries"][c[5:]]["harness"].append(EXTRA)
        for what, kw in (("plumbing", {}), ("host", {"kernel": "6.13.9"})):
            with self.subTest(what):
                W.reset(BASE)
                W.edit(SPEC, json.dumps(doc), commit=True)
                seeds = W.seed(W.plan(STIC + " plan", universe=B3), age={B3[1]: 48})
                W.edit(EXTRA, "# A\n", commit=True)
                p, rows, _, _ = self.go(STIC, seeds, universe=B3)
                self.assertEqual([c.cell for c in p.due()], [B3[1]])
                if what == "plumbing":
                    W.edit("testvm/vm-run", "# new\n", commit=True)
                p, _, out, _ = self.go(STIC, rows, {B3[1]: None}, universe=B3, facts=W.facts(**kw))
                self.assertEqual([st(p, c) for c in B3[::2]], [("due", "canary:" + what), ("class-pending", "class:B3")])
                self.assertEqual([r["cell"] for r in out], [B3[2]])
                for g in ("plumbing", "soft"):
                    had, has = ({n: x for n, x in r["inputs"][g].items() if ":" not in n or g == "plumbing"} for r in (rows[-1], out[0]))
                    self.assertEqual(has, had)
                self.assertEqual(out[0]["extra"]["ran_on"], rows[-1]["host"])

    def test_a_canary_runs_for_its_class(self):
        """The shared file and the plumbing change together: freebsd15-ufs, the canary, runs, and not the stalest beside it.
        Held, it stands for nobody and is left out of canary-verified; free again, it is due."""
        doc = json.loads(W.read(SPEC))
        for c in B3:
            doc["entries"][c[5:]]["harness"].append(EXTRA)
        for what, kw in (("plumbing", {}), ("host", {"kernel": "6.13.9"})):
            W.reset(BASE)
            W.edit(SPEC, json.dumps(doc), commit=True)
            seeds = W.seed(W.plan(STIC + " plan", universe=B3), age={B3[1]: 48})
            W.edit(EXTRA, "# A\n", commit=True)
            p = W.plan(STIC + " plan", seeds, universe=B3)
            self.assertEqual([c.cell for c in p.due()], [B3[1]])        # (the stalest, with the plumbing as it was)
            if what == "plumbing":
                W.edit("testvm/vm-run", "# new\n", commit=True)
            with self.subTest(what):
                p, rows, out, _ = self.go(STIC, seeds, universe=B3, facts=W.facts(**kw))
                self.assertEqual([st(p, c) for c in B3], [("due", "class:B3")] + [("class-pending", "class:B3")] * 2)
                self.assertEqual({r["via"] for r in out}, {rows[-1]["id"]})
                self.assertEqual({c.status for c in W.plan(STIC + " plan", rows + out, universe=B3, facts=W.facts(**kw)).cells}, {"current"})
            with self.subTest(what + ", held"):
                p, rows, out, _ = self.go(STIC, seeds, universe=B3, facts=W.facts(**kw), holds={B3[0][5:]: "broken"})
                self.assertEqual([st(p, c)[0] for c in B3], ["not-runnable", "due", "class-pending"])
                # (a mate has passed by now: it stands for the others, and the canary runs itself all the same)
                p, _, out, _ = self.go(STIC, rows + out, universe=B3, facts=W.facts(**kw))
                self.assertEqual([st(p, c) for c in B3], [("due", "canary:" + what)] + [("current", None)] * 2)
        # nor does a mate stand for it that passed with the change before the plumbing's, though it has the latter from a run
        # since, while the change was gone
        W.edit("testvm/vm-run", W.read("testvm/vm-run") + "# 2\n", commit=True)
        rows += out
        for text, cell in (("# B\n", B3[1]), ("# A\n", B3[0]), ("# B\n", None)):
            W.edit(EXTRA, text, commit=True)
            if cell == B3[0]:
                W.edit("testvm/vm-run", W.read("testvm/vm-run") + "# 3\n", commit=True)
            p = W.plan(STIC + " plan", rows, universe=B3, facts=W.facts(**kw))
            rows += [W.row(p.cell(cell), "chopin", plan_=p)] if cell else []
        self.assertEqual([st(p, c)[1] for c in B3], ["canary:plumbing", None, "class:B3"])

    def test_a_canary_carried_from_another_hosts_run(self):
        """holt:freebsd15 passed on cinqcent, whose kernel is another, and is carried to every host's key: the kernel that
        counts for it is the one it ran with, on the host where it did (extra.ran_on)."""
        cell = "holt:freebsd15"
        facts = dict(W.facts(), cinqcent=W.facts(kernel="6.13.9")["cinqcent"])
        p = W.plan(HOLT + " plan", universe=(cell,), facts=facts)
        rows = [W.row(p.cell(cell), "cinqcent", plan_=p)]
        for f in ("holt/Cargo.toml", "holt/Cargo.lock"):
            W.edit(f, W.read(f).replace("0.2.4", "0.2.5"), commit=True)
        p, _, out, _ = self.go(HOLT, rows, universe=(cell,), facts=facts)
        self.assertEqual([(r["rule"], r["extra"]["ran_on"]) for r in out], [("carry:version-only", "cinqcent")])
        self.assertEqual(st(W.plan(HOLT + " plan", rows + out, universe=(cell,), facts=facts), cell), ("current", None))

    def test_a_guests_new_image_with_its_old_fingerprint_is_still_to_run(self):
        """A generation that isn't in the key either: neither the mate's run nor the cell's last one had it."""
        cell, fps = B2[2], {g[5:]: W.fp(1) for g in B2}
        rows = W.seed(W.plan(STIC + " plan", universe=B2, facts=W.facts(fps=fps)), age={B2[0]: 48})
        new = W.facts(gens={cell[5:]: 2}, fps=dict(fps, **{cell[5:]: W.fp(2)}))
        W.edit(EXTRA, "# A\n", commit=True)
        _, rows, out, _ = self.go(STIC, rows, universe=B2, facts=new)
        old, row = (next(r for r in rs if r["cell"] == cell) for rs in (rows, out))
        k = cell[5:] + ":generation"
        self.assertEqual((row["inputs"]["soft"][k], row["rule"]), (old["inputs"]["soft"][k], "class:B2"))
        self.assertEqual(st(W.plan(STIC + " plan", rows + out, universe=B2, facts=new), cell)[0], "soft-stale")


class OwnHost(Case):
    """Finding 7: the hosts' inputs differ, and a PASS at one's key answers nothing at the other's."""

    FACTS = property(lambda self: {h: W.facts(gens={"debian12": n})[h] for n, h in enumerate(world.HOSTS, 2)})

    def test_a_fail_is_answered_on_its_host(self):
        for text, cell, seeds in ((HOLT, "holt:debian12", R_HOLT), (STIC, "stic:debian12", R_STIC), ("GuestTest2", "guest:debian12", [])):
            for bad, other in (world.HOSTS, world.HOSTS[::-1]):
                with self.subTest((cell, bad)):
                    p = W.plan(text + " plan", seeds, universe=(cell,), facts=self.FACTS)
                    self.assertEqual(len(set(p.cell(cell).keys.values())), 2)
                    rows = seeds + [W.row(p.cell(cell), other, plan_=p, extra={"try_ran": True}), W.row(p.cell(cell), bad, verdict="FAIL", plan_=p)]
                    p, rows, _, _ = self.go(text, rows, universe=(cell,), facts=self.FACTS)
                    self.assertEqual((st(p, cell), p.cell(cell).host), (("due", "failed"), bad))
                    self.assertIn(f"on {bad}: the inputs differ between hosts", p.cell(cell).reasons)
                    # (SticTest2's runner takes the host from the plan's own_host, every other one from the keys)
                    self.assertEqual(sorted(p.cell(cell).keys), sorted(world.HOSTS) if text == STIC else [bad])
                    self.assertEqual(W.plan(text + " plan", rows, universe=(cell,), facts=self.FACTS).due(), [])

    def test_one_key_pins_nothing(self):
        p = W.plan(HOLT + " plan", R_HOLT, universe=("holt:debian12",))
        bad = W.row(p.cell("holt:debian12"), "chopin", verdict="FAIL", plan_=p)
        pc = W.plan(HOLT + " plan", R_HOLT + [bad], universe=("holt:debian12",)).cell("holt:debian12")
        self.assertEqual((pc.status, pc.host, sorted(pc.keys)), ("due", "any", sorted(world.HOSTS)))

    def test_a_resumed_run_has_it_on_every_hosts_cells_json(self):
        """The Check's point 5: drive.py reads one cells.json for all hosts, and a guest that isn't in it leaves no row that counts."""
        cell = "stic:debian12"
        p = W.plan(STIC + " plan", R_STIC, universe=(cell,), facts=self.FACTS)
        rows = R_STIC + [W.row(p.cell(cell), h, verdict=v, plan_=p) for h, v in zip(world.HOSTS, ("FAIL", "PASS"))]
        p = W.plan(STIC, rows, universe=(cell,), facts=self.FACTS)
        saved = run.plan_from_json(json.loads(json.dumps(p.to_json())), p.word)
        for q in (p, saved):
            self.assertEqual((sorted(q.cell(cell).keys), q.cell(cell).own_host), (sorted(world.HOSTS), "chopin"))

    def test_the_child_of_an_owed_panel_runs_where_the_image_is(self):
        """The Check's point 4: img.py's cell_hosts.  The other host's image has passed, and answers nothing."""
        cell = "holt:netbsd11+img"
        facts = {h: W.facts(images=W.images(f"i{n}"))[h] for n, h in enumerate(world.HOSTS, 1)}
        p = W.plan(HOLT + " plan", universe=(cell,), facts=facts)
        self.assertEqual(len(set(p.cell(cell).keys.values())), 2)
        for owes, other in (world.HOSTS, world.HOSTS[::-1]):
            rows = [W.row(p.cell(cell), other, plan_=p)]
            for only, want in ((None, []), ([owes], [owes]), ([], [])):
                q = W.plan(HOLT + " plan", rows, universe=(cell,), facts=facts, **({} if only is None else {"cell_hosts": {cell: only}}))
                self.assertEqual([h for c in q.due() for h in c.keys], want, (owes, only))


if __name__ == "__main__":
    unittest.main()
