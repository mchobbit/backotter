"""plan.py's +rescue cells (docs/design/rescue-tui.md "The +rescue cells"; script audit issue 2):
which changes make them due, and where they run; over the synthetic world of
tests/fixtures/p2/world.py.  No host."""

import json
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import test_plan as T                 # noqa: E402  (its world and helpers; the farm table it models)
from t2lib import plan, run           # noqa: E402
import world                          # noqa: E402

GUEST = {"linux": "debian13", "freebsd": "freebsd15", "netbsd": "netbsd11", "openbsd": "openbsd8",
         "dragonfly": "dragonfly6", "illumos": "omnios60", "haiku": "haiku6"}
CELLS = {f"holt:{g}+rescue" for g in GUEST.values()}
BSDS = CELLS - {"holt:debian13+rescue"}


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

    def test_a_bko_holt_change_makes_them_due_only_for_what_bko_rescue_reads(self):
        self.w.edit("holt/src/load/exec.rs", "// runs the plan, changed\n", commit=True)
        p = self.w.plan("HoltTest2 plan", self.r_holt)
        self.assertEqual(rescue_due(p), {})
        self.assertEqual({T.st(p, c) for c in CELLS}, {("soft-stale", None)})
        self.assertEqual(T.st(p, "holt:debian13"), ("due", "holt:code"))
        # a golden plan changed in partition, assemble or close: that guest's, as its other variants
        self.w.edit("holt/tests/corpus/debian13/plan.txt", self.w.plan_text("debian13", ["partition"]), commit=True)
        self.assertEqual(rescue_due(self.w.plan("HoltTest2 plan", self.r_holt)), {"holt:debian13+rescue": "holt:variants"})
        for rel in ("holt/src/json.rs", "holt/src/load/jsonout.rs"):
            self.w.reset(self.base)
            self.w.edit(rel, "// changed\n", commit=True)
            p = self.w.plan("HoltTest2 plan", self.r_holt)
            self.assertEqual(rescue_due(p), dict.fromkeys(CELLS, "holt:protocol"), rel)
            self.assertIn(rel, p.cell("holt:omnios60+rescue").reasons[0])
            self.assertNotEqual(T.st(p, "holt:debian13+oneshot")[0], "due")

    def test_a_bko_holt_change_that_cant_be_read_makes_them_due(self):
        self.w.edit("holt/src/load/exec.rs", "// runs the plan, changed\n", commit=True)
        rows = [dict(r, commit="1" * 40, meta={"holt": {"code": None, "commit": "1" * 40}}) for r in self.r_holt]
        p = self.w.plan("HoltTest2 plan", rows)
        self.assertEqual(rescue_due(p), dict.fromkeys(CELLS, "holt:protocol"))
        self.assertIn("isn't known", p.cell("holt:haiku6+rescue").reasons[0])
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
        # a SweepTest2 leaves them out until classes.json holt.rescue.in_sweep says otherwise
        ctx = self.w.ctx()
        w = self.w.word("HoltTest2All plan", ctx)
        w.sweep = True
        self.assertFalse([c.cell for c in plan.make(w, ctx).cells if c.cell.endswith("+rescue")])
        cl = json.loads(self.w.read("testvm/test2/classes.json"))
        cl["holt"]["rescue"]["in_sweep"] = True
        ctx = self.w.ctx(classes=cl)
        w = self.w.word("HoltTest2All plan", ctx)
        w.sweep = True
        self.assertEqual({c.cell for c in plan.make(w, ctx).cells if c.cell.endswith("+rescue")}, CELLS)


if __name__ == "__main__":
    unittest.main()
