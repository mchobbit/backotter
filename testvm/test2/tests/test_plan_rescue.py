"""plan.py's +rescue cells and ImgTest2's rule for an image's bko-rescue (docs/design/rescue-tui.md
"The +rescue cells"; script audit issue 2): which changes make the cells due, which pairs they never
run, where they run, and what the plan says of an image whose bko-rescue has no PASS at its sha256;
over the synthetic world of tests/fixtures/p2/world.py.  No host."""

import copy
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import test_bko as B                  # noqa: E402  (its conductor's fakes)
import test_plan as T                 # noqa: E402  (its world, ImgCase and helpers; the farm table it models)
from t2lib import bko, img, plan, report, run, words  # noqa: E402
import world                          # noqa: E402

GUEST = {"linux": "debian13", "freebsd": "freebsd15", "netbsd": "netbsd11", "openbsd": "openbsd8",
         "dragonfly": "dragonfly6", "illumos": "omnios60", "haiku": "haiku6"}
CELLS = {f"holt:{g}+rescue" for g in GUEST.values()}
BSDS = CELLS - {"holt:debian13+rescue"}
NEW, OLD = "20261224", "20261217"       # an image's day: from classes.json's holt.rescue.images_from on, and before
OTHER = "code:" + "0" * 64              # another bko-holt than any image's


def rescue_due(p):
    return {c.cell: c.rule for c in p.due() if c.cell.endswith("+rescue")}


class RescueCells(T.WorldCase):
    def test_one_bios_guest_per_platform_in_holttest2(self):
        self.assertEqual({c.cell for c in self.p_holt.cells if c.cell.endswith("+rescue")}, CELLS)
        self.assertEqual(set(GUEST), set(world.PLATS))
        self.assertFalse(set(GUEST.values()) & world.UEFI)
        for plat, g in GUEST.items():       # what the row will say it tested, and booted
            for res in self.p_holt.cell(f"holt:{g}+rescue").res.values():
                self.assertEqual(sorted(res.inputs["bin"]), [f"{plat}/bko-holt", f"{plat}/bko-rescue"])
                self.assertEqual(res.inputs["bin"][f"{plat}/bko-rescue"], "sha256:" + world.H(f"i1 {plat} bko-rescue"))
                self.assertTrue(res.inputs["bin"][f"{plat}/bko-holt"].startswith("code:"))
                self.assertIn(world.H(f"pin i1 {plat}"), json.dumps(res.inputs["rescuer"]))

    def test_a_new_bko_rescue_makes_them_due_and_nothing_else(self):
        p = self.w.plan("HoltTest2 plan", self.r_holt, facts=self.w.facts(rescue="i2"))
        self.assertEqual({c.cell for c in p.due()}, CELLS)
        self.assertEqual(set(rescue_due(p).values()), {"changed:bin"})
        self.assertIn("bko-rescue", "; ".join(p.cell("holt:debian13+rescue").reasons))
        f = self.w.facts()                  # (one platform's: its cell alone)
        for h in f:
            f[h]["rescue_bin"]["sums"]["haiku"] = world.H("another")
        self.assertEqual({c.cell for c in self.w.plan("HoltTest2 plan", self.r_holt, facts=f).due()}, {"holt:haiku6+rescue"})

    def test_any_bko_holt_change_makes_them_due_once_rescue_bin_goes_with_it(self):
        """ImgTest2 wants a PASS of an image's own two (facts(): a rescue-bin refreshed from HEAD, to the same bko-rescue)."""
        for rel in ("holt/src/load/exec.rs", "holt/src/load/restore.rs", "holt/src/json.rs"):
            self.w.edit(rel, "// changed\n", commit=True)
            p = self.w.plan("HoltTest2 plan", self.r_holt)
            self.assertEqual(rescue_due(p), dict.fromkeys(CELLS, "holt:pair"), rel)
            self.assertIn(rel, p.cell("holt:omnios60+rescue").reasons[0])
            self.assertEqual(T.st(p, "holt:debian13"), ("due", "holt:code"))
            self.assertNotEqual(T.st(p, "holt:debian13+oneshot")[0], "due")
            self.w.reset(self.base)

    def test_a_bko_holt_change_that_cant_be_read_makes_them_due(self):
        self.w.edit("holt/src/load/exec.rs", "// runs the plan, changed\n", commit=True)
        rows = [dict(r, commit="1" * 40, meta={"holt": {"code": None, "commit": "1" * 40}}) for r in self.r_holt]
        p = self.w.plan("HoltTest2 plan", rows)
        self.assertEqual(rescue_due(p), dict.fromkeys(CELLS, "holt:pair"))
        self.assertIn("holt code diff unknown", p.cell("holt:haiku6+rescue").reasons[0])
        self.assertNotEqual(T.st(p, "holt:debian13+oneshot")[0], "due")
        # version lines alone still carry them
        self.w.reset(self.base)
        self.w.edit("holt/Cargo.toml", self.w.read("holt/Cargo.toml").replace("0.2.4", "0.2.5"), commit=True)
        p = self.w.plan("HoltTest2 plan", self.r_holt)
        self.assertEqual({T.st(p, c) for c in CELLS}, {("carried", "carry:version-only")})

    def test_the_driver_and_the_console_make_them_due_an_image_alone_does_not(self):
        self.w.edit("testvm/holttest1d/rescue-drive.py", "# changed\n")
        p = self.w.plan("HoltTest2 plan", self.r_holt)
        self.assertEqual({c.cell: c.rule for c in p.due()}, dict.fromkeys(CELLS, "holt:harness"))
        self.w.reset(self.base)
        self.w.edit("stick/bsd/console", "# changed\n")
        self.assertEqual({c.cell for c in self.w.plan("HoltTest2 plan", self.r_holt).due()}, BSDS)
        self.w.reset(self.base)
        p = self.w.plan("HoltTest2 plan", self.r_holt, facts=self.w.facts(images=self.w.images(tag="i2")))
        self.assertEqual(p.totals["due"], 0)
        self.assertEqual({T.st(p, c) for c in CELLS}, {("soft-stale", None)})

    def test_they_run_where_rescue_bin_and_the_image_are(self):
        f = self.w.facts()
        del f["chopin"]["rescue_bin"]["sums"]["netbsd"]
        # (the rebuild's own files are on neither: the image is this cell's rescuer)
        del f["chopin"]["rescuers"]["images"]["dragonfly6-newfsid.qcow2"]
        p = self.w.plan("HoltTest2 plan", facts=f)
        self.assertEqual(sorted(p.cell("holt:netbsd11+rescue").keys), ["cinqcent"])
        self.assertIn("only cinqcent have rescue-bin/netbsd/bko-rescue", "; ".join(p.cell("holt:netbsd11+rescue").reasons))
        for g in ("debian13", "dragonfly6"):
            self.assertEqual(sorted(p.cell(f"holt:{g}+rescue").keys), ["chopin", "cinqcent"])
        for h in f:                         # (a host's facts with none at all, as an old rescue-bin)
            f[h]["rescue_bin"] = None
        p = self.w.plan("HoltTest2 plan", facts=f)
        c = p.cell("holt:netbsd11+rescue")
        self.assertEqual(c.status, "not-runnable")
        self.assertIn("stick/img-refresh-rescue.sh COMMIT netbsd", "; ".join(c.reasons))
        self.assertEqual(p.cell("holt:netbsd11").status, "due")
        im = self.w.images()                # no image, a stale pin, a round's fan-out: as for a +img cell
        del im["netbsd"]
        im["haiku"]["pin"]["bins_stale"] = True
        p = self.w.plan("HoltTest2 plan", facts=self.w.facts(images=im))
        self.assertEqual(p.cell("holt:netbsd11+rescue").status, "not-runnable")
        self.assertIn("bins-stale", p.cell("holt:haiku6+rescue").reasons[0])
        f = self.w.facts()
        f["cinqcent"]["image_round"] = {"held": True, "round": "r9", "line": "r9 (img-round.sh from mac, since T, pid 7)"}
        p = self.w.plan("HoltTest2 plan", facts=f)
        self.assertEqual({p.cell(c).status for c in CELLS}, {"not-runnable"})
        self.assertIn("image round r9 holds images/.round.lock", "; ".join(p.cell("holt:debian13+rescue").reasons))
        self.assertEqual(p.cell("holt:debian13").status, "due")

    def test_a_pass_on_one_host_stands_for_the_others(self):
        """The hosts' pinned images can differ (each host mirrors its own): the PASS of one still answers."""
        f = self.w.facts()
        f["cinqcent"]["images"] = self.w.images(tag="i2")
        p = self.w.plan("HoltTest2 plan", facts=f)
        c = p.cell("holt:debian13+rescue")
        rows = [r for r in self.r_holt if not r["cell"].endswith("+rescue")] + [self.w.row(c, "chopin", plan_=p)]
        q = self.w.plan("HoltTest2 plan", rows, facts=f)
        self.assertNotEqual(q.cell("holt:debian13+rescue").status, "due")
        self.assertEqual(set(rescue_due(q)), CELLS - {"holt:debian13+rescue"})

    def test_another_runs_pins_keep_them(self):
        p = self.w.plan("HoltTest2 plan", running={"holt:nixos2605+img": "t2h-x", "+img": "t2h-x"}, running_skip=True)
        self.assertEqual({p.cell(c).status for c in CELLS}, {"not-runnable"})
        self.assertIn("it holds the +img pins", "; ".join(p.cell("holt:debian13+rescue").reasons))
        self.assertEqual(run.cell_units("holt:debian13+rescue"), ["holt:debian13+rescue", run.IMG_UNIT])

    def test_the_words(self):
        p = self.w.plan("HoltTest2 netbsd11+rescue haiku6+rescue plan", self.r_holt)
        self.assertEqual({c.cell: T.st(p, c.cell) for c in p.cells},
                         dict.fromkeys(["holt:netbsd11+rescue", "holt:haiku6+rescue"], ("due", "fresh:names")))
        self.assertEqual(rescue_due(self.w.plan("HoltTest2 +rescue plan", self.r_holt)), dict.fromkeys(CELLS, "fresh:variant:rescue"))
        self.assertEqual(set(rescue_due(self.w.plan("HoltTest2All plan", self.r_holt))), CELLS)
        # SweepTest2 has them (the repo's classes.json), unless holt.rescue.in_sweep says no
        cl = json.loads(self.w.read("testvm/test2/classes.json"))
        cl["holt"]["rescue"]["in_sweep"] = False
        for opts, want in (({}, CELLS), ({"classes": cl}, set())):
            ctx = self.w.ctx(**opts)
            w = self.w.word("HoltTest2All plan", ctx)
            w.sweep = True
            self.assertEqual({c.cell for c in plan.make(w, ctx).cells if c.cell.endswith("+rescue")}, want)


class RescuePair(T.WorldCase):
    """A cell runs only a pair an image round would ship: stick/img_round.py's rescue_check of the
    commits rescue-bin and this checkout's bko-holt are from."""
    NOTE = "bko-rescue not tested with this bko-holt: "

    def holt(self, text="// changed\n", rel="holt/src/load/exec.rs", commit=True):
        self.w.edit(rel, text, commit=commit)
        return self.w.head()

    def cells(self, p):
        return {p.cell(c).status for c in CELLS}

    def why(self, p, cell="holt:haiku6+rescue"):
        return "; ".join(p.cell(cell).reasons)

    def test_a_rescue_bin_behind_holt_keeps_them_from_running_and_nothing_else(self):
        self.holt()
        head = self.w.head()
        for rows in ((), self.r_holt):          # (with no PASS yet, and with one of the pair before)
            p = self.w.plan("HoltTest2 plan", rows, facts=self.w.facts(rescue_commit=self.base))
            self.assertEqual(self.cells(p), {"not-runnable"})
            # (the build too: img-refresh-rescue.sh alone copies whatever build lies on the host)
            self.assertIn(f"refresh rescue-bin first (build bko-rescue from {head}, build-holt.sh with HOLT_CRATE=rescue, then "
                          f"stick/img-refresh-rescue.sh {head}: docs/design/rescue-tui.md", self.why(p))
            self.assertIn(f"its bko-rescue is {self.base[:9]}'s, this bko-holt {head[:9]}'s", self.why(p))
            # the others run as beside a rescue-bin that keeps up, and the run neither fails nor stops for these
            up = self.w.plan("HoltTest2 plan", rows)
            self.assertEqual({c.cell: T.st(p, c.cell) for c in p.cells if c.cell not in CELLS},
                             {c.cell: T.st(up, c.cell) for c in up.cells if c.cell not in CELLS})
            self.assertEqual((self.cells(up), up.cell("holt:debian13").status), ({"due"}, "due"))
            self.assertEqual(run.plan_exit(p, 0), 0)
            self.assertFalse([c.cell for c in p.cells if c.refused])
            # one note names them all, in the plan and the report
            note = [n for n in p.notes if n.startswith(self.NOTE)]
            self.assertEqual(len(note), 1, p.notes)
            for c in CELLS:
                self.assertIn(c, note[0])
            self.assertIn("note: " + note[0], p.render())
            self.assertIn("note: " + note[0], report.render_report(
                {"run": "t2h-x", "word": "HoltTest2", "family": "holt", "cells": []}, p, [], {}, now=1794182400))
            self.assertFalse([n for n in up.notes if n.startswith(self.NOTE)])

    def test_with_nothing_else_due_the_word_passes_and_says_it(self):
        self.holt()
        rows = self.w.seed(self.w.plan("HoltTest2 plan"))
        p = self.w.plan("HoltTest2 plan", [r for r in rows if r["cell"] not in CELLS], facts=self.w.facts(rescue_commit=self.base))
        self.assertEqual((p.totals["due"], run.plan_exit(p, 0)), (0, 0))
        self.assertIn("nothing due", p.render())
        self.assertIn("note: " + self.NOTE, p.render())
        ctx = self.w.ctx([r for r in rows if r["cell"] not in CELLS], facts=self.w.facts(rescue_commit=self.base))
        out = []
        with tempfile.TemporaryDirectory() as mac, mock.patch.dict(os.environ, {"T2_SSH": "false", "T2_MAC_ROOT": mac}):
            self.assertEqual(run.lifecycle(self.w.word("HoltTest2", ctx), ctx, mac_root=mac, out=out.append), 0)
        self.assertEqual(len([x for x in out if x.startswith("note: " + self.NOTE)]), 1, out)
        # named, they are refused, as any cell that can't run
        p = self.w.plan("HoltTest2 haiku6+rescue plan", facts=self.w.facts(rescue_commit=self.base))
        self.assertEqual(T.st(p, "holt:haiku6+rescue")[0], "not-runnable")
        self.assertIn("refresh rescue-bin first", p.render())

    def test_a_sweep_names_them_and_is_whole_without_them(self):
        """SweepTest2's conductor (test_bko's fakes: its children only record what they would run)."""
        self.holt()
        case, f = self, self.w.facts(rescue_commit=self.base)

        class Env(B.RealPlans):
            def make_ctx(self, word, log=None):
                return case.w.ctx(facts=f)
        said = []
        with tempfile.TemporaryDirectory() as d:
            env = Env(B.World(d), self.w)
            w = words.parse(["SweepTest2", "rel4"], plan.known_names(self.w.ctx()))
            w.universe = None
            ex = bko.conduct(w, B.HOSTS, self.w.repo, out=said.append, env=env)
            run_, = [n for n in os.listdir(os.path.join(env.w.mac, "runs")) if n.startswith("t2w-")]
            doc = run.read_json(os.path.join(env.w.mac, "runs", run_, "bko.json"))
            sw = run.read_json(os.path.join(env.w.mac, "runs", run_, "sweep.json"))
            with open(os.path.join(env.w.mac, "runs", run_, "report.txt")) as fh:
                text = fh.read()
        self.assertEqual((ex, doc["children"]["holt"]["exit"]), (1, 0), said)      # (1: the fakes write no rows)
        self.assertFalse(CELLS & set(doc["children"]["holt"]["due_cells"]))
        line, = [x for x in text.splitlines() if x.startswith("coverage: not runnable: ") and "refresh rescue-bin first" in x]
        for c in CELLS:
            self.assertIn(c, line)
        self.assertNotIn("+rescue", "; ".join(sw["missing"]))

    def test_the_refresh_makes_them_due(self):
        self.holt()
        p = self.w.plan("HoltTest2 plan", self.r_holt, facts=self.w.facts(rescue="i2"))
        self.assertEqual(rescue_due(p), dict.fromkeys(CELLS, "holt:pair"))
        f = self.w.facts(rescue_commit=self.base)               # on one host: there alone
        f["cinqcent"]["rescue_bin"] = self.w.facts(rescue="i2")["cinqcent"]["rescue_bin"]
        p = self.w.plan("HoltTest2 plan", self.r_holt, facts=f)
        self.assertEqual(rescue_due(p), dict.fromkeys(CELLS, "holt:pair"))
        self.assertEqual({h for c in CELLS for h in p.cell(c).keys}, {"cinqcent"})
        self.assertIn("only cinqcent have rescue-bin/haiku/bko-rescue, one that goes with this bko-holt", self.why(p))
        self.assertFalse([n for n in p.notes if n.startswith(self.NOTE)])

    def test_the_pairs_a_round_would_ship(self):
        self.holt("a test\n", "holt/tests/corpus/README")           # a commit since that isn't of bko-holt's code
        self.holt("# doc\n", "holt/README.md")
        self.assertEqual(self.cells(self.w.plan("HoltTest2 plan", facts=self.w.facts(rescue_commit=self.base))), {"due"})
        was = self.w.read("holt/src/load/exec.rs")
        self.holt()
        self.holt(was)                                              # a change that was taken back
        self.assertEqual(self.cells(self.w.plan("HoltTest2 plan", facts=self.w.facts(rescue_commit=self.base))), {"due"})
        newer = self.holt()                                         # a checkout older than rescue-bin
        self.w.reset(self.base)
        self.assertEqual(self.cells(self.w.plan("HoltTest2 plan", facts=self.w.facts(rescue_commit=newer))), {"due"})

    def test_the_pairs_none_would(self):
        other = self.holt("// another branch's\n")
        self.w.reset(self.base)
        self.holt()
        for rc, why in ((other, "is neither rescue-bin's"), ("1" * 40, "can't tell whether")):
            p = self.w.plan("HoltTest2 plan", facts=self.w.facts(rescue_commit=rc))
            self.assertEqual(self.cells(p), {"not-runnable"}, why)
            self.assertIn("no image round ships rescue-bin's bko-rescue with this bko-holt", self.why(p))
            self.assertIn(why, self.why(p))
        f = self.w.facts()                                          # a refresh cut short leaves no COMMIT
        for h in f:
            f[h]["rescue_bin"]["commits"]["haiku"] = None
        p = self.w.plan("HoltTest2 plan", facts=f)
        self.assertEqual((T.st(p, "holt:haiku6+rescue")[0], T.st(p, "holt:netbsd11+rescue")[0]), ("not-runnable", "due"))
        self.assertIn("rescue-bin has no COMMIT for its bko-rescue", self.why(p))
        self.holt("// not committed\n", commit=False)
        p = self.w.plan("HoltTest2 plan")
        self.assertEqual(self.cells(p), {"not-runnable"})
        self.assertIn("commit holt/ and refresh rescue-bin first", self.why(p))

    def test_a_runs_replan_keeps_the_pair_it_began_with(self):
        """Its bko-holt is the one it built, whatever another session commits to the checkout meanwhile."""
        ctx = self.w.ctx()
        word = self.w.word("HoltTest2", ctx)
        self.assertEqual(self.cells(plan.make(word, ctx)), {"due"})
        self.holt()
        self.assertEqual(self.cells(plan.make(word, ctx)), {"due"})

    def test_a_ready_set_names_no_commit(self):
        f = self.w.facts()
        for h in f:
            f[h]["holt_bins"]["/x/set"] = {"sums": {p_: world.H("ready " + p_) for p_ in world.PLATS}}
        p = self.w.plan("HoltTest2 plan", facts=f, holt_bin="/x/set")
        self.assertEqual((self.cells(p), T.st(p, "holt:debian13")[0]), ({"not-runnable"}, "due"))
        self.assertIn("holt-bin has no COMMIT for its bko-holt", self.why(p))


class RescueBehind(T.WorldCase):
    """rescue/ has moved on since rescue-bin's bko-rescue, holt/ hasn't: a round may ship the two, and the plan says
    which bko-rescue its +rescue cells test; none runs where that can only say again what is known."""
    NOTE, MAIN, DRIVER = "bko-rescue not tested as rescue/ has it now ", "rescue/src/main.rs", "testvm/holttest1d/rescue-drive.py"

    def change(self, *rels, text="fn main() { new() }\n"):
        """One commit that changes RELS."""
        for rel in rels:
            self.w.edit(rel, text, commit=rel == rels[-1])
        return self.w.head()

    def plan(self, rows, word="HoltTest2 plan", **kw):
        kw.setdefault("facts", self.w.facts(rescue_commit=self.base))
        return self.w.plan(word, rows, **kw)

    def notes(self, p):
        return [n for n in p.notes if n.startswith(self.NOTE)]

    def ran(self, verdict, cell="holt:haiku6+rescue", p=None, **kw):
        """A run of CELL as plan P (by default the one before the change) has it."""
        p = p or self.p_holt
        return self.w.row(p.cell(cell), "chopin", verdict=verdict, plan_=p, **kw)

    def test_the_cells_and_a_note_say_which_one_they_test(self):
        head = self.change(self.MAIN)
        what = f"rescue-bin's bko-rescue is {self.base[:9]}'s, and rescue/ has changed since (1 commit: {self.MAIN})"
        for rows, st in (((), ("due", "holt:new")), (self.r_holt, ("current", None))):
            p = self.plan(rows)
            self.assertEqual({T.st(p, c) for c in CELLS}, {st})
            for c in CELLS:
                self.assertIn(what + ": refresh rescue-bin to test that", p.cell(c).reasons)
            n = self.notes(p)
            self.assertEqual(len(n), 1, p.notes)
            self.assertIn(what, n[0])
            self.assertIn("holt:haiku6+rescue on the older one", n[0])
            self.assertIn(f"build bko-rescue from {head}, build-holt.sh with HOLT_CRATE=rescue, then stick/img-refresh-rescue.sh {head}", n[0])
            self.assertIn("note: " + n[0], p.render())
            self.assertFalse([c.cell for c in p.cells if c.cell not in CELLS and any("rescue-bin" in r for r in c.reasons)])
        # refreshed, on every host or on one: that one is tested, and nothing is said
        f = self.w.facts(rescue="i2")
        self.assertEqual((self.notes(self.plan(self.r_holt, facts=f)), rescue_due(self.plan(self.r_holt, facts=f))),
                         ([], dict.fromkeys(CELLS, "changed:bin")))
        f["chopin"]["rescue_bin"] = self.w.facts(rescue_commit=self.base)["chopin"]["rescue_bin"]
        self.assertEqual(self.notes(self.plan((), facts=f)), [])

    def test_what_is_no_change_of_the_program_says_nothing(self):
        self.w.edit("rescue/Cargo.toml", '[package]\nname = "bko-rescue"\nversion = "0.1.0"\n')
        base = self.change(self.MAIN, text="fn main() { a() }\n#[cfg(test)]\nmod tests;\n")
        for rel, text in (("rescue/README.md", "x"), ("rescue/tests/t.rs", "x"), ("rescue/abi/abi.c", "x"), ("rescue/.gitignore", "x"),
                          ("rescue/src/tests.rs", "mod pipe;\n"), ("rescue/src/tests/pipe.rs", "fn t() {}\n"),    # (files of tests alone)
                          (self.MAIN, "// what it does\nfn main() { a() }\n#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod more { fn t() {} }\n"),
                          ("rescue/Cargo.toml", '[package]\nname = "bko-rescue"\nversion = "0.1.1"\n')):
            self.change(rel, text=text)
            self.assertEqual(self.notes(self.plan((), facts=self.w.facts(rescue_commit=base))), [], rel)
        self.change("rescue/src/tests.rs", text="mod pipe;\nfn u() {}\n")
        bad = self.ran("FAIL")      # (a commit of tests alone keeps no failed cell from running, either)
        self.assertEqual(T.st(self.plan([bad], facts=self.w.facts(rescue_commit=base)), bad["cell"]), ("due", "failed"))
        self.change(self.MAIN, text="fn main() { a(); b() }\n#[cfg(test)]\nmod tests;\n")
        n = self.notes(self.plan((), facts=self.w.facts(rescue_commit=base)))
        self.assertEqual(len(n), 1)
        self.assertIn(self.MAIN, n[0])
        self.assertNotIn("rescue/src/tests", n[0])
        # a test file that the program takes in is no test file
        self.change(self.MAIN, text="fn main() { a() }\nmod tests;\n")
        self.assertIn("rescue/src/tests.rs", self.notes(self.plan((), facts=self.w.facts(rescue_commit=base)))[0])
        # a rescue-bin newer than the checkout isn't behind it
        newer = self.w.head()
        self.w.reset(base)
        self.assertEqual(self.notes(self.plan((), facts=self.w.facts(rescue_commit=newer))), [])

    def test_a_bko_rescue_that_failed_isnt_run_again_once_rescue_has_moved_on(self):
        """The fix is in rescue/: rescue-bin's would FAIL again at the same key until it is refreshed."""
        cell, bad = "holt:haiku6+rescue", self.ran("FAIL")
        rows = [r for r in self.r_holt if r["cell"] != "holt:haiku6+rescue"] + [bad]
        self.assertEqual(T.st(self.plan(rows), cell), ("due", "failed"))          # nobody has changed it: as any cell
        self.change(self.MAIN)
        p = self.plan(rows)
        self.assertEqual((T.st(p, cell)[0], p.totals["due"], run.plan_exit(p, 0)), ("not-runnable", 0, 0))
        why = "; ".join(p.cell(cell).reasons)
        self.assertIn("refresh rescue-bin first (build bko-rescue from ", why)
        failed = f"its newest run of these two binaries, with all else as it is now, is a FAIL ({bad['id']})"
        self.assertIn(failed, why)
        self.assertIn(f"{cell} not run ({failed})", self.notes(p)[0])
        self.assertIn("holt:debian13+rescue", self.notes(p)[0])
        self.assertEqual(self.plan(rows, "HoltTest2 haiku6+rescue plan").cell(cell).status, "not-runnable")
        # the refresh runs it, on the host that has it
        f = self.w.facts(rescue_commit=self.base)
        f["cinqcent"]["rescue_bin"] = self.w.facts(rescue="i2")["cinqcent"]["rescue_bin"]
        p = self.plan(rows, facts=f)
        self.assertEqual((T.st(p, cell)[0], sorted(p.cell(cell).keys)), ("due", ["cinqcent"]))

    def test_a_fail_whose_harness_judge_guest_or_image_changed_since_runs(self):
        """What failed may have been theirs: that FAIL refuses the image too, and only another run can answer it."""
        cell, bad = "holt:haiku6+rescue", self.ran("FAIL")
        rows = [r for r in self.r_holt if r["cell"] != cell]
        head = self.change(self.MAIN)
        new = {"gens": {"haiku6": 2}}, {"images": self.w.images(tag="i2")}
        for what in ("testvm/holttest1d/ht1-bsd.sh", "testvm/holttest1d/judge.py", "testvm/holttest1d/img-boot.py") + new:
            if isinstance(what, str):
                self.w.edit(what, "# fixed\n")
            f = self.w.facts(rescue_commit=self.base, **(what if isinstance(what, dict) else {}))
            p = self.plan(rows + [bad], facts=f)
            with self.subTest(what=what if isinstance(what, str) else next(iter(what))):
                self.assertEqual(T.st(p, cell), ("due", "holt:new"))
                self.assertIn("rescue/ has changed since", "; ".join(p.cell(cell).reasons))         # (on the older one, as said)
                self.assertIn(f"{cell}", self.notes(p)[0].split(" on the older one")[0])
                # and once: that run's own FAIL is of things as they are; its PASS answers both
                again = self.ran("FAIL", p=p, age_h=-1)
                p = self.plan(rows + [bad, again], facts=f)
                self.assertEqual(T.st(p, cell)[0], "not-runnable")
                self.assertIn(f"is a FAIL ({again['id']})", "; ".join(p.cell(cell).reasons))
                self.assertEqual(T.st(self.plan(rows + [bad, dict(again, verdict="PASS")], facts=f), cell), ("current", None))
            self.w.reset(head)
        # two hosts whose images differ: each may say so once, whichever ran last
        f = self.w.facts(rescue_commit=self.base)
        f["cinqcent"]["images"] = self.w.images(tag="i2")
        p = self.plan(rows + [bad], facts=f)
        self.assertEqual((T.st(p, cell)[0], sorted(p.cell(cell).keys)), ("due", ["cinqcent"]))
        there = self.w.row(p.cell(cell), "cinqcent", verdict="FAIL", plan_=p, age_h=-1)
        self.assertEqual(T.st(self.plan(rows + [bad, there], facts=f), cell)[0], "not-runnable")

    def test_a_fail_stands_for_the_hosts_whose_one_time_rescuer_is_another(self):
        """ht1-bsd.sh makes openbsd8-newduid, omnios60-reguid and dragonfly6-newfsid once on each host, each with an ID of
        its own: no two hosts have the same, and that is nothing a run on the next host could answer."""
        self.change(self.MAIN)
        f = self.w.facts(rescue_commit=self.base)

        def made(host, tag):
            for n in ("openbsd8-newduid", "omnios60-reguid", "dragonfly6-newfsid"):
                f[host]["rescuers"]["images"][n + ".qcow2"] = {"sha256": world.H(f"{tag} {n}")}
        made("cinqcent", "its own")
        for g in ("openbsd8", "omnios60", "dragonfly6"):
            cell, bad = f"holt:{g}+rescue", self.ran("FAIL", f"holt:{g}+rescue")
            p = self.plan([bad], facts=f)
            self.assertEqual(T.st(p, cell)[0], "not-runnable", g)
            self.assertIn(f"is a FAIL ({bad['id']})", "; ".join(p.cell(cell).reasons))
            # (and where the host that ran it doesn't answer, or another's is made anew)
            self.assertEqual(T.st(self.plan([bad], facts={"cinqcent": f["cinqcent"]}), cell)[0], "not-runnable", g)
        made("cinqcent", "made anew")
        self.assertEqual(T.st(self.plan([bad], facts=f), cell)[0], "not-runnable")
        # the disk that failed, made anew since, may have been what failed
        made("chopin", "made anew")
        self.assertEqual(T.st(self.plan([bad], facts=f), cell), ("due", "holt:new"))

    def test_a_fail_that_another_run_could_answer_runs(self):
        cell = "holt:haiku6+rescue"
        self.change(self.MAIN)
        other = self.ran("FAIL")
        other["inputs"]["bin"]["haiku/bko-holt"] = OTHER            # (the fix was bko-holt's)
        for rows in ([other], [self.ran("FLAKY-FAIL")], [self.ran("FAIL", age_h=2), self.ran("PASS", age_h=1)],
                     [self.ran("FAIL", rule="test1")], [self.ran("FAIL", valid=False)]):
            p = self.plan(rows)
            self.assertNotEqual(p.cell(cell).status, "not-runnable", rows)

    def test_a_launcher_or_driver_that_changed_with_rescue_isnt_run_with_the_old_one(self):
        """07e6c50f5 changed rescue/src and the launchers together: the old bko-rescue knows nothing of the new ones."""
        self.change(self.MAIN, "stick/bsd/console")
        p = self.plan(self.r_holt)
        self.assertEqual({T.st(p, c)[0] for c in BSDS}, {"not-runnable"})
        self.assertEqual(T.st(p, "holt:debian13+rescue")[0], "current")         # (its launcher is another)
        self.assertIn("stick/bsd/console changed since too, and a run would pair it with the old bko-rescue",
                      "; ".join(p.cell("holt:netbsd11+rescue").reasons))
        self.assertEqual(len(self.notes(p)), 1)
        self.assertIn("holt:debian13+rescue on the older one", self.notes(p)[0])
        self.w.edit(self.DRIVER, "# changed, not committed\n")
        p = self.plan(self.r_holt)
        self.assertEqual({T.st(p, c)[0] for c in CELLS}, {"not-runnable"})
        self.assertIn(f"stick/bsd/console, {self.DRIVER} changed since too, and a run would pair them", self.notes(p)[0])
        # what ran with them as they are, and passed, goes on as any cell
        now = self.w.plan("HoltTest2 plan")
        after = self.r_holt + [self.ran("PASS", c, now) for c in CELLS]
        self.assertEqual({T.st(self.plan(after), c) for c in CELLS}, {("current", None)})
        self.w.edit("testvm/holttest1d/ht1.sh", "# changed\n")
        self.assertEqual(rescue_due(self.plan(after)), dict.fromkeys(CELLS, "holt:harness"))
        self.assertEqual({T.st(self.plan(self.r_holt), c)[0] for c in CELLS}, {"not-runnable"})


class RescueBinary(T.ImgCase):
    """An image's bko-rescue needs a PASS of its platform's +rescue cell at its sha256."""

    def images(self, day=None, **kw):
        im = self.w.images(**kw)
        for p, x in im.items() if day else ():
            x["test"]["name"] = f"backotter-live-{p}-dev.{day}.2dd7d12-amd64.img"
        return im

    def img(self, rows, im=None, text="ImgTest2 netbsd plan", **kw):
        p = self.plan_img(rows, text=text, facts=self.w.facts(images=im or self.images(), **kw))
        return p, p.cell("img:netbsd")

    def rest(self, im=None):
        """PASSes for the image's other three binaries."""
        return self.good(images=im, skip=("bko-rescue",))

    def test_a_pass_at_the_digest_lets_the_image_run(self):
        p, c = self.img(self.good())
        self.assertEqual((c.status, c.binaries["bko-rescue"]["state"]), ("due", "real"))
        self.assertNotIn("gap", c.binaries["bko-rescue"])
        self.assertFalse([n for n in p.notes if "bko-rescue" in n], p.notes)

    def test_no_pass_at_the_digest_refuses_a_new_image(self):
        for im in (self.images(), self.images(day=NEW)):    # (a name that gives no day: a new one)
            p, c = self.img(self.rest(), im)
            self.assertEqual((c.status, c.refused, c.binaries["bko-rescue"]["state"]), ("not-runnable", True, "none"))
            why = "; ".join(c.reasons)
            self.assertIn(f"netbsd/bko-rescue {im['netbsd']['bins']['bko-rescue'][:12]}: no PASS at its digest", why)
            self.assertIn("run t2 HoltTest2 netbsd11+rescue", why)
            self.assertEqual(c.binaries["bko-rescue"]["canary"], "holt:netbsd11+rescue")
            self.assertEqual(run.plan_exit(p, 0), 2)
        # a PASS of another bko-rescue is none
        other = self.rescue_row("netbsd", self.w.images(tag="i2")["netbsd"])
        self.assertEqual(self.img(self.rest() + [other])[1].status, "not-runnable")

    def test_an_image_from_before_the_rule_runs_and_every_plan_says_so(self):
        im = self.images(day=OLD)
        hexd = im["netbsd"]["bins"]["bko-rescue"][:12]
        want = f"bko-rescue untested at its digest: img:netbsd's {hexd} (no holt:netbsd11+rescue PASS at it"
        p, c = self.img(self.rest(im), im)
        b = c.binaries["bko-rescue"]
        self.assertEqual((c.status, b["state"], b["gap"]), ("due", "untested", plan.RESCUE_GAP))
        self.assertEqual(len([n for n in p.notes if n.startswith(want)]), 1, p.notes)     # (once, not per host)
        self.assertIn("run t2 HoltTest2 netbsd11+rescue", next(n for n in p.notes if n.startswith(want)))
        self.assertIn(want, p.render())
        # and one that has passed ImgTest2 says it still
        row = self.w.row(c, sorted(c.res)[0], needs={"boot:bios:x": "PASS"}, extra={"panel": {"result": "none"}}, plan_=p)
        p, c = self.img(self.rest(im) + [row], im, text="ImgTest2 plan")
        self.assertEqual(c.status, "current")
        self.assertIn(want, p.render())

    def test_the_newest_fail_at_the_digest_refuses_any_image(self):
        """The image's own two's, or another bko-holt's where its own have no PASS."""
        for day in (OLD, NEW):
            im = self.images(day=day)
            for holt, rows in ((None, self.good(images=im)), (OTHER, self.rest(im))):
                bad = self.rescue_row("netbsd", im["netbsd"], holt=holt, verdict="FAIL", age_h=0.5)
                p, c = self.img(rows + [bad], im)
                self.assertEqual((c.status, c.binaries["bko-rescue"]["state"]), ("not-runnable", "none"), (day, holt))
                self.assertIn("holt:netbsd11+rescue's newest row at that digest is FAIL", "; ".join(c.reasons))
                self.assertNotIn("gap", c.binaries["bko-rescue"])

    def test_another_bko_holts_later_fail_doesnt_refuse_an_image_whose_own_two_passed(self):
        for day in (OLD, NEW):
            im = self.images(day=day)
            bad = self.rescue_row("netbsd", im["netbsd"], holt=OTHER, verdict="FAIL", age_h=0.5)
            p, c = self.img(self.good(images=im) + [bad], im)
            b = c.binaries["bko-rescue"]
            self.assertEqual((c.status, b["state"], b["gap"]), ("due", "real", "failed since with another bko-holt than its image's"), day)
            want = f"bko-rescue failed since with another bko-holt than its image's: img:netbsd's {b['digest'][:12]} (holt:netbsd11+rescue's newest"
            self.assertIn(want, p.render())
            self.assertIn(bad["id"], p.render())
            self.assertEqual(img.rescue_gap(c, "chopin"), "bko-rescue failed since with another bko-holt than its image's")
            # before the PASS of the two, or answered by a later one of any, it says nothing
            for rows in ([dict(bad, t="2026-11-01T00:00:00Z")], [bad, self.rescue_row("netbsd", im["netbsd"], holt=OTHER, age_h=0.2)]):
                self.assertIsNone(img.rescue_gap(self.img(self.good(images=im) + rows, im)[1], "chopin"))

    def test_a_new_image_needs_a_pass_of_its_own_two(self):
        """A PASS with another bko-holt says nothing of the events the image's own writes."""
        for im in (self.images(), self.images(day=NEW)):
            ok = self.rescue_row("netbsd", im["netbsd"], holt=OTHER)
            p, c = self.img(self.rest(im) + [ok], im)
            self.assertEqual((c.status, c.refused, c.binaries["bko-rescue"]["state"]), ("not-runnable", True, "none"))
            self.assertIn(f"no PASS with its image's own bko-holt (its PASS, {ok['id']}, is with another); run t2 HoltTest2 netbsd11+rescue",
                          "; ".join(c.reasons))
            own = self.rescue_row("netbsd", im["netbsd"], age_h=5)
            self.assertEqual(self.img(self.rest(im) + [ok, own], im)[1].binaries["bko-rescue"]["state"], "real")
            # its own code, but another build of it than the image's (img-speed.md I12)
            own["meta"] = {"holt": {"sha256": {"netbsd": "0" * 64}}}
            self.assertEqual(self.img(self.rest(im) + [ok, own], im)[1].binaries["bko-rescue"]["state"], "none")

    def test_each_hosts_image_is_judged(self):
        """Two hosts with images of one bko-rescue and two bko-holts, whichever host is asked first."""
        old = self.images(day=OLD)
        self.w.edit("holt/src/load/exec.rs", "// changed\n", commit=True)
        new = self.images(day=NEW)
        new["netbsd"]["bins"]["bko-holt"] = world.H("H2")
        good = {id(im): self.rest(im) + [self.rescue_row("netbsd", im["netbsd"], age_h=2)] for im in (old, new)}
        bad = self.rescue_row("netbsd", new["netbsd"], verdict="FAIL", age_h=1)
        after = self.rescue_row("netbsd", new["netbsd"], holt=OTHER, age_h=0.5)     # (another bko-holt's fixed it)
        for first, second in ((old, new), (new, old)):
            f = self.w.facts(images=first)
            f["cinqcent"]["images"] = second
            where = "cinqcent" if second is new else "chopin"
            c = self.plan_img(good[id(old)] + good[id(new)] + [bad, after], facts=f).cell("img:netbsd")
            self.assertEqual((c.status, c.binaries["bko-rescue"]["state"]), ("not-runnable", "none"), where)
            self.assertIn(f"netbsd/bko-rescue {bad['inputs']['bin']['netbsd/bko-rescue'][7:19]} on {where}: no PASS at its digest",
                          "; ".join(c.reasons))
            self.assertEqual(len([r for r in c.reasons if "bko-rescue" in r]), 1, c.reasons)
            # both let by, the old one with a gap: its host's row says it, the other's doesn't
            p = self.plan_img(self.rest(old) + good[id(new)], facts=f)
            c = p.cell("img:netbsd")
            self.assertEqual((c.status, c.binaries["bko-rescue"]["gap"]), ("due", "not tested with its image's own bko-holt"))
            has = {h: img.rescue_gap(c, h) for h in ("chopin", "cinqcent")}
            self.assertIsNone(has.pop(where))
            self.assertEqual(list(has.values()), ["bko-rescue not tested with its image's own bko-holt"])
            self.assertIn(f" on {next(iter(has))} (its PASS, ", next(n for n in p.notes if n.startswith("bko-rescue ")))

    def test_a_pass_with_another_bko_holt_is_said_to_be_one(self):
        """The cell takes the checkout's bko-holt: it says nothing of the pair on an older image."""
        old = self.w.head()
        im = self.images(day=OLD, commit=old)
        self.w.edit("holt/src/load/exec.rs", "// runs the plan, changed\n", commit=True)
        mine = "code:" + self.holt_code()
        ok = self.rescue_row("netbsd", im["netbsd"], holt=mine)
        p, c = self.img(self.rest(im) + [ok], im)
        b = c.binaries["bko-rescue"]
        self.assertEqual((c.status, b["state"], b["gap"]), ("due", "real", "not tested with its image's own bko-holt"))
        self.assertIn("bko-rescue not tested with its image's own bko-holt: img:netbsd's", p.render())
        self.assertIn("HT_VARIANT=rescue ht1.sh netbsd11 by hand", b["command"])    # (this checkout's isn't the image's)
        # the image's own two failing refuse it, whichever run is the newer
        for age in (0.5, 3.0):
            bad = self.rescue_row("netbsd", im["netbsd"], verdict="FAIL", age_h=age)
            c = self.img(self.rest(im) + [bad, ok], im)[1]
            self.assertEqual((c.status, c.binaries["bko-rescue"]["state"]), ("not-runnable", "none"), age)
            if age > 1:
                self.assertIn("with the image's own bko-holt", c.binaries["bko-rescue"]["why"])
        # and passing, close the gap; so does a run that names the bko-holt by its sha256
        for holt in (None, "sha256:" + im["netbsd"]["bins"]["bko-holt"]):
            own = self.rescue_row("netbsd", im["netbsd"], holt=holt, age_h=0.4)
            c = self.img(self.rest(im) + [bad, ok, own], im)[1]
            self.assertEqual((c.status, c.binaries["bko-rescue"].get("gap")), ("due", None))

    def holt_code(self):
        return T.keys.holt_code(T.keys.GitSource(self.w.repo, self.w.head(), scope=("holt",)))

    def test_the_command_names_a_run_that_can_test_it(self):
        im = self.images()
        hexd = im["netbsd"]["bins"]["bko-rescue"]
        f = self.w.facts(images=im)
        f["chopin"]["rescue_bin"]["sums"]["netbsd"] = "0" * 64      # refreshed there since the image
        c = self.plan_img(self.rest(), facts=f).cell("img:netbsd")
        self.assertEqual(c.binaries["bko-rescue"]["command"], "t2 HoltTest2 netbsd11+rescue --hosts cinqcent")
        c = self.img(self.rest(), im, rescue="i2")[1]               # and everywhere: no cell can
        cmd = c.binaries["bko-rescue"]["command"]
        self.assertIn("HT_VARIANT=rescue ht1.sh netbsd11 by hand", cmd)
        self.assertIn("stick/img-lanes.sh netbsd", cmd)
        self.assertIn(hexd[:12], "; ".join(c.reasons))
        base = self.w.head()                                        # and where no round would ship the cell's two
        im = self.images(day=OLD)
        self.w.edit("holt/src/load/exec.rs", "// changed\n", commit=True)
        p, c = self.img(self.rest(im), im, rescue_commit=base)
        self.assertEqual(c.status, "due")
        self.assertIn(f"run {self.HAND}, or {self.fresh()}{self.holt_bin()}{self.LANES}", next(n for n in p.notes if n.startswith("bko-rescue untested")))

    CELL, LANES = "t2 HoltTest2 netbsd11+rescue", "stick/img-lanes.sh netbsd to rebuild the image"
    HAND = "HT_VARIANT=rescue ht1.sh netbsd11 by hand, on the pinned image's own (testvm/holttest1d/README.md)"

    def fresh(self):
        return f"{self.CELL} once rescue-bin is refreshed ({plan.rescue_refresh(self.w.head(), ' netbsd')}), then "

    def holt_bin(self):
        return f"stick/img-refresh-holt.sh {self.w.head()} {self.holt_code()} netbsd and "

    def test_the_way_out_for_an_image_whose_own_two_have_no_run(self):
        """A rebuild takes rescue-bin's bko-rescue: the image's again until that is refreshed, and then one that wants a PASS."""
        im, base = self.images(day=NEW), self.w.head()
        hexd = self.w.images(tag="i2")["netbsd"]["bins"]["bko-rescue"]

        def command(*rows, **kw):
            c = self.img(self.rest() + list(rows), im, **kw)[1]
            self.assertEqual((c.status, c.binaries["bko-rescue"]["canary"]), ("not-runnable", "holt:netbsd11+rescue"))
            return c.binaries["bko-rescue"]["command"]

        def ran(holt, **kw):            # rescue-bin's, once refreshed, with bko-holt HOLT
            return self.rescue_row("netbsd", dict(im["netbsd"], bins=dict(im["netbsd"]["bins"], **{"bko-rescue": hexd})), holt=holt, **kw)
        # holt/ as the image has it: rescue-bin refreshed, its cell not run yet, passed, failed
        here = "code:" + self.holt_code()
        self.assertEqual(command(rescue="i2"), f"{self.HAND}, or {self.CELL}, then {self.LANES}")
        self.assertEqual(command(ran(here), rescue="i2"), f"{self.HAND}, or {self.LANES}")
        for row in (ran(here, verdict="FAIL"), ran(OTHER)):
            self.assertEqual(command(row, rescue="i2"), f"{self.HAND}, or {self.CELL}, then {self.LANES}")
        # holt/ has moved on, and rescue-bin hasn't: no round ships the two
        self.w.edit("holt/src/load/exec.rs", "// changed\n", commit=True)
        self.assertEqual(command(rescue_commit=base), f"{self.HAND}, or {self.fresh()}{self.holt_bin()}{self.LANES}")
        self.assertEqual(command(rescue="i2"), f"{self.HAND}, or {self.CELL}, then {self.holt_bin()}{self.LANES}")
        self.assertEqual(command(ran("code:" + self.holt_code()), rescue="i2"), f"{self.HAND}, or {self.holt_bin()}{self.LANES}")

    def test_no_run_by_hand_where_the_launcher_moved_on_with_rescue(self):
        """By hand the image's bko-rescue gets this checkout's launcher too, the pairing that the cell is refused for."""
        im, base = self.images(day=NEW), self.w.head()

        def command(*rows, im=im, **kw):
            return self.img(self.rest() + list(rows), im, **kw)[1].binaries["bko-rescue"]["command"]
        self.w.edit("stick/bsd/console", "# changed\n", commit=True)
        self.assertEqual(command(rescue="i2"), f"{self.HAND}, or {self.CELL}, then {self.LANES}")       # (rescue/ goes with it as it is)
        self.w.edit("rescue/src/main.rs", "fn main() { new() }\n", commit=True)
        self.assertEqual(command(rescue_commit=base), self.fresh() + self.LANES)
        self.assertEqual(command(rescue="i2"), f"{self.CELL}, then {self.LANES}")                       # (refreshed, the image not yet)
        # one that another bko-holt's run has passed with the launcher as it is goes with it; one of no known commit may
        ok = self.rescue_row("netbsd", im["netbsd"], holt=OTHER)
        ok["inputs"]["harness"]["stick/bsd/console"] = "sha256:" + plan.carry.sha256_bytes(b"# changed\n")
        self.assertTrue(command(ok, rescue="i2").startswith(self.HAND))
        no = copy.deepcopy(im)
        no["netbsd"]["rescue_commit"] = None
        self.assertTrue(command(im=no, rescue="i2").startswith(self.HAND))

    def test_the_way_out_of_a_fail_of_the_images_own_two(self):
        """rescue-bin has the image's bko-rescue still, and rescue/ has moved on.  The cell doesn't run it, by hand it would
        FAIL again, and a rebuild takes the same one, until rescue-bin is refreshed."""
        im, base = self.images(), self.w.head()
        rows = self.rest() + [self.rescue_row("netbsd", im["netbsd"], verdict="FAIL", age_h=0.5)]
        cell, lanes = "t2 HoltTest2 netbsd11+rescue", "stick/img-lanes.sh netbsd to rebuild the image"

        def command(**kw):
            c = self.img(rows, im, **kw)[1]
            self.assertEqual((c.status, c.binaries["bko-rescue"]["canary"]), ("not-runnable", "holt:netbsd11+rescue"))
            self.assertIn("; run " + c.binaries["bko-rescue"]["command"], "; ".join(c.reasons))
            return c.binaries["bko-rescue"]["command"]
        self.assertEqual(command(), cell)
        self.w.edit("rescue/src/main.rs", "fn main() { new() }\n", commit=True)
        head = self.w.head()
        fresh = f"{cell} once rescue-bin is refreshed ({plan.rescue_refresh(head, ' netbsd')}), then "
        self.assertEqual(command(rescue_commit=base), fresh + lanes)
        self.assertEqual(command(rescue="i2"), f"{cell}, then {lanes}")         # refreshed already
        self.w.edit("testvm/holttest1d/judge.py", "# fixed\n")                 # what failed may have been its
        self.assertEqual(command(rescue_commit=base), cell)
        self.w.reset(head)
        # holt/ has moved on too: the cell tests the checkout's bko-holt, so the rebuild must take that one
        self.w.edit("holt/src/load/exec.rs", "// changed\n", commit=True)
        head = self.w.head()
        self.assertEqual(command(rescue_commit=base), f"{cell} once rescue-bin is refreshed ({plan.rescue_refresh(head, ' netbsd')}), then "
                         f"stick/img-refresh-holt.sh {head} {self.holt_code()} netbsd and {lanes}")
        # where only another bko-holt's run failed, the image's own two may still pass
        rows[-1] = self.rescue_row("netbsd", im["netbsd"], holt=OTHER, verdict="FAIL", age_h=0.5)
        cmd = command(rescue_commit=base)
        self.assertTrue(cmd.startswith("HT_VARIANT=rescue ht1.sh netbsd11 by hand, "), cmd)
        self.assertIn(f"), or {cell} once rescue-bin is refreshed (", cmd)

    def test_a_platform_with_no_cell_is_never_a_silent_pass(self):
        cl = json.loads(self.w.read("testvm/test2/classes.json"))
        cl["holt"]["variants"]["rescue"].remove("netbsd11")
        p = self.plan_img(self.rest(), classes=cl)
        c = p.cell("img:netbsd")
        b = c.binaries["bko-rescue"]
        self.assertEqual((c.status, b["state"], b["gap"], b.get("command")), ("due", "untested", plan.RESCUE_GAP, None))
        self.assertIn("bko-rescue untested at its digest: img:netbsd's", p.render())
        self.assertIn("netbsd has no +rescue cell", p.render())

    def test_an_image_whose_sums_name_none_is_refused(self):
        im = self.images(day=OLD)
        del im["netbsd"]["bins"]["bko-rescue"]
        c = self.img(self.rest(im), im)[1]
        self.assertEqual(c.status, "not-runnable")
        self.assertIn("netbsd/bko-rescue: no PASS at its digest (not in images/netbsd/bko-bin.sha256: rebuild the image)",
                      "; ".join(c.reasons))

    def test_only_a_rescue_cells_row_speaks_for_it_and_it_speaks_for_nothing_else(self):
        im = self.w.images()["netbsd"]
        val = "sha256:" + im["bins"]["bko-rescue"]
        plain = self.bin_row("holt:netbsd11", "netbsd/bko-rescue", val)     # (a row that only names it)
        gate = self.w.row(self.p_gate.cell("gate:bin:version"), "chopin", plan_=self.p_gate,
                          inputs=dict(copy.deepcopy(self.p_gate.cell("gate:bin:version").res["chopin"].inputs),
                                      bin={"rescue/netbsd/bko-rescue": val, "netbsd/bko-rescue": val}))
        self.assertEqual(self.img(self.rest() + [plain, gate])[1].binaries["bko-rescue"]["state"], "none")
        # the +rescue PASS alone vouches for the image's bko-rescue, not for its bko-holt
        rows = [r for r in self.good() if r["cell"] != "holt:netbsd11"]
        c = self.img(rows)[1]
        self.assertEqual((c.binaries["bko-rescue"]["state"], c.binaries["bko-holt"]["state"]), ("real", "none"))
        self.assertEqual(c.status, "not-runnable")


if __name__ == "__main__":
    unittest.main()
