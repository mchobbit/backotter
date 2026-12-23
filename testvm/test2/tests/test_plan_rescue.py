"""plan.py's +rescue cells and ImgTest2's rule for an image's bko-rescue (docs/design/rescue-tui.md
"The +rescue cells"; script audit issue 2): which changes make the cells due, where they run, and
what the plan says of an image whose bko-rescue has no PASS at its sha256; over the synthetic world
of tests/fixtures/p2/world.py.  No host."""

import copy
import json
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import test_plan as T                 # noqa: E402  (its world, ImgCase and helpers; the farm table it models)
from t2lib import plan, run           # noqa: E402
import world                          # noqa: E402

GUEST = {"linux": "debian13", "freebsd": "freebsd15", "netbsd": "netbsd11", "openbsd": "openbsd8",
         "dragonfly": "dragonfly6", "illumos": "omnios60", "haiku": "haiku6"}
CELLS = {f"holt:{g}+rescue" for g in GUEST.values()}
BSDS = CELLS - {"holt:debian13+rescue"}
NEW, OLD = "20261224", "20261217"       # an image's day: from classes.json's holt.rescue.images_from on, and before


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
        for day in (OLD, NEW):
            im = self.images(day=day)
            bad = self.rescue_row("netbsd", im["netbsd"], verdict="FAIL", age_h=0.5)
            p, c = self.img(self.good(images=im) + [bad], im)
            self.assertEqual((c.status, c.binaries["bko-rescue"]["state"]), ("not-runnable", "none"), day)
            self.assertIn("holt:netbsd11+rescue's newest row at that digest is FAIL", "; ".join(c.reasons))
            self.assertNotIn("gap", c.binaries["bko-rescue"])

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
