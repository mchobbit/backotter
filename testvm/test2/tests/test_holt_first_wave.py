"""HoltTest2's first wave (script audit issue 36): when a change of bko-holt makes many cells due, the
canaries and the cells that failed last start first, and a FAIL of one stops what hasn't started.
Planner.first_wave over tests/fixtures/p2/world.py, the StopEngine's rule, and the runner over
test_holt.py's fake hosts.  No host."""

import copy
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
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import holt, ledger, plan, run, words   # noqa: E402
import test_holt as T               # noqa: E402  (its fake hosts)
import world                        # noqa: E402

EXEC = "holt/src/load/exec.rs"
CANARIES = {f"holt:{g}": "a canary" for g in ("debian13", "ubuntu26-uefi", "freebsd15", "redox")}


class Planned(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-first-wave-")
        cls.w = world.World(cls.tmp)
        cls.p0 = cls.w.plan("HoltTest2 plan")
        cls.rows = cls.w.seed(cls.p0)
        cls.head = cls.w.head()

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def setUp(self):
        self.w.edit(EXEC, "fn run() { a() }\n", commit=True)
        self.addCleanup(self.w.reset, self.head)

    def fail(self, name, n, verdict="FAIL", cell=None, **kw):
        """NAME's own FAIL N hours before now, of a run of its own."""
        r = self.w.row(cell or self.p0.cell("holt:" + name), "chopin", verdict=verdict, age_h=n, **kw)
        r = dict(r, run=f"t2h-{n}")
        r.pop("c")
        return ledger.complete(r)

    def first(self, *fails, text="HoltTest2 plan", **kw):
        p = self.w.plan(text, self.rows + list(fails), **kw)
        return p.first, [n for n in p.notes if n.startswith("first wave")]

    def test_the_canaries_and_the_cells_that_failed_last(self):
        f = self.fail("arch", 1)
        got, notes = self.first(f)
        self.assertEqual(got, dict(CANARIES, **{"holt:arch": f"it failed last, too: {f['id']}"}))
        self.assertEqual(len(notes), 1)
        self.assertIn("cells are due by holt:code): arch, debian13, freebsd15, redox, ubuntu26-uefi start first, "
                      "and a FAIL of one stops the rest", notes[0])

    def test_what_says_nothing_new_goes_first_and_stops_nothing(self):
        now = self.w.plan("HoltTest2 plan", self.rows).cell("holt:arch")
        here = self.fail("arch", 1, cell=now)                                       # at today's key
        flaky = self.fail("mint22", 1, "FLAKY-FAIL")                                # its rerun passed
        thrice = [self.fail("rocky10", n) for n in (1, 2, 3)]                       # nobody mends it
        twice = [self.fail("fedora44", n) for n in (1, 2)] + [self.fail("fedora44", 2)]     # (and a rerun)
        got, notes = self.first(here, flaky, *thrice, *twice)
        self.assertEqual({c: why for c, why in got.items() if c not in CANARIES},
                         {"holt:arch": None, "holt:mint22": None, "holt:rocky10": None,
                          "holt:fedora44": f"it failed last, too: {twice[0]['id']}"})
        self.assertIn("; arch, mint22, rocky10 failed before: first too, but they stop nothing", notes[0])

    def test_which_fails_count(self):
        """Those of its own runs since the last that passed, by the rule that plans a cell `failed`: a
        run by hand may have had any settings, a known flake, a HARNESS and an uncommitted tree's run
        say nothing of the cell, nor does a carried PASS of what failed before it."""
        f, before = self.fail("arch", 4), [self.fail("arch", n) for n in (30, 31, 32)]
        hand = [self.fail("arch", n, rule="test1") for n in (1, 2, 3)]
        flakes = [self.fail("arch", n, extra={"flake": {"pattern": "x"}}) for n in (1, 2, 3)]
        said = {"holt:arch": f"it failed last, too: {f['id']}"}
        for more in (before, hand, flakes, [self.fail("arch", 1, "HARNESS")], [self.fail("arch", 1, committed=False)],
                     [self.fail("arch", 1, "PASS", kind="carried", via=self.rows[0]["id"])],
                     [self.fail("arch", 5, "PASS", rule="test1")] + [self.fail("arch", n) for n in (6, 7, 8)]):
            self.assertEqual(self.first(f, *more)[0], dict(CANARIES, **said))
        self.assertEqual(self.first(*hand)[0], CANARIES)

    def test_one_that_never_passed(self):
        f = self.fail("arch", 1)
        p = self.w.plan("HoltTest2 plan", [r for r in self.rows if r["cell"] != "holt:arch"] + [f])
        self.assertEqual((p.cell("holt:arch").rule, p.first["holt:arch"]), ("holt:new", f"it failed last, too: {f['id']}"))

    def test_a_rescue_cells_stops_nothing(self):
        """Its FAIL may be bko-rescue's own, which no change of bko-holt mends."""
        got, _ = self.first(self.fail("debian13+rescue", 1))
        self.assertEqual(got, dict(CANARIES, **{"holt:debian13+rescue": None}))

    def test_a_canary_that_failed_last_or_isnt_due(self):
        done = self.fail("freebsd15", 1, "PASS", cell=self.w.plan("HoltTest2 plan", self.rows).cell("holt:freebsd15"))
        got, _ = self.first(self.fail("debian13", 1, "FLAKY-FAIL"), done)
        self.assertEqual(got, dict({c: w for c, w in CANARIES.items() if c != "holt:freebsd15"}, **{"holt:debian13": None}))
        # (one that another run has)
        self.assertEqual(self.first(self.fail("arch", 1), running={"holt:arch": "t2h-x"}, running_skip=True)[0], CANARIES)

    def test_only_where_the_code_makes_many_due(self):
        self.assertEqual(self.first(text="HoltTest2 debian13 arch freebsd15 plan"), ({}, []))
        self.assertEqual(self.first(text="HoltTest2All plan"), ({}, []))
        classes = json.loads(self.w.read("testvm/test2/classes.json"))
        n = sum(c.rule == "holt:code" for c in self.w.plan("HoltTest2 plan", self.rows).due())
        for wave, some in ((None, False), ({"cells": n + 1, "fails": 2}, False), ({"cells": n, "fails": 2}, True)):
            cl = copy.deepcopy(classes)
            cl["holt"]["first_wave"] = wave
            self.assertEqual(bool(self.first(classes=cl)[0]), some, wave)
        self.w.reset(self.head)
        self.assertEqual(self.first(self.fail("arch", 1)), ({}, []))

    def test_plan_json_keeps_it(self):
        f = self.fail("arch", 1, "FLAKY-FAIL")
        p = self.w.plan("HoltTest2 plan", self.rows + [f])
        self.assertIsNone(p.first["holt:arch"])
        self.assertEqual(run.plan_from_json(json.loads(json.dumps(p.to_json())), p.word).first, p.first)
        self.assertNotIn("first", self.w.plan("HoltTest2 debian13 plan", self.rows).to_json())

    def test_classes_json_says_two_numbers(self):
        def errs(wave):
            cl = json.loads(self.w.read("testvm/test2/classes.json"))
            cl["holt"]["first_wave"] = wave or cl["holt"]["first_wave"]
            return [e for e in plan.check_classes(self.w.ctx(classes=cl)) if "first_wave" in e]
        self.assertEqual(errs(None), [])
        for bad in ({"cells": 20}, {"cells": 0, "fails": 2}, {"cells": 20, "fails": True}, {"cells": 20, "fails": 2, "x": 1}):
            self.assertEqual(len(errs(bad)), 1, bad)


class Stop(unittest.TestCase):
    def feed(self, verdict="FAIL", first="a canary", **kw):
        s = run.StopEngine("holt")
        res = {"cell": "holt:debian13", "family": "holt", "verdict": verdict, "class": "fail", "needs": {},
               "os": "linux", "host": "chopin", "first": first}
        return s.feed(dict(res, **kw)), s

    def test_a_fail_of_the_first_wave_starts_nothing_new(self):
        got, s = self.feed()
        self.assertEqual((got, s.stop_starts, s.stop_family, s.stop_run), ("stop-starts", True, False, False))
        self.assertEqual(s.stops, ["stop-starts: first wave: holt:debian13 FAIL (a canary): the cells not started stay due"])
        self.assertNotIn("; ", s.stops[0])      # (bko.report_stops parts a report's stops there)
        self.assertEqual(s.feed({"cell": "holt:redox", "verdict": "FAIL", "class": "fail", "first": "a canary"}), "ok")

    def test_what_isnt_one(self):
        for kw in ({"verdict": "PASS", "class": "pass"}, {"first": None}, {"class": "known-flake", "flake": True},
                   {"verdict": "HARNESS", "class": "harness"}, {"verdict": "LOST", "class": "lost", "host_lost": "gone"}):
            got, s = self.feed(**kw)
            self.assertEqual((got, s.stops), ("ok", []), kw)


class Remote(T.FakeRemote):
    """Its queue runners read the stop file, as ht1-queue.sh does."""

    def tick(self):
        for (host, _), p in self.procs.items():
            if p["kind"] == "queue" and f"{holt.QUEUE}/{p['qrun']}/stop" in self.files[host]:
                p["alive"] = False
        super().tick()


class Runner(T.U53HoltRun):
    """The runner's flow, its cells holt:code ones and mint22 one that failed last."""
    WAVE = {"holt:debian13": "a canary", "holt:mint22": "it failed last, too: X", "holt:freebsd15": None}

    def setUp(self):
        super().setUp()
        self.plan.first = dict(self.WAVE)
        self.rs.stops = run.StopEngine("holt")

    def test_first_and_nothing_after_its_fail(self):
        res = self.go({"mint22": (1, "FAIL")}, Remote({"mint22": (1, "FAIL")}))
        q = f"{holt.QUEUE}/{self.rs.run}"
        todo = self.remote.written[("cinqcent", q + "/todo")].split()
        # (redox: the plumbing canary; each part in --order's order, the fake's own)
        self.assertEqual(todo, ["redox", "mint22", "freebsd15", "debian13", "openbsd8", "debian13+oneshot"])
        for h in ("chopin", "cinqcent"):
            self.assertIn(q + "/stop", self.remote.files[h])
        by = {c["cell"]: c for c in res["cells"]}
        self.assertEqual((by["holt:mint22"]["verdict"], by["holt:mint22"]["attempts"]), ("FAIL", 1))
        left = [c for c, x in by.items() if x["outcome"] == "skipped"]
        self.assertIn("holt:debian13+oneshot", left)
        self.assertEqual(by["holt:debian13+oneshot"]["reasons"][-1], "a stop rule stopped the run first")
        self.assertIn("stop-starts: first wave: holt:mint22 FAIL (it failed last, too: X): the cells not started stay due",
                      res["stops"])
        self.assertTrue(any("no rerun of holt:mint22: stop-starts" in n for n in res["notes"]), res["notes"])
        self.assertEqual(res["exit"], 1)

    def test_a_fail_of_the_others_and_of_one_that_only_goes_first(self):
        out = {"openbsd8": (1, "FAIL"), "freebsd15": (1, "FAIL"), "openbsd8@r2": (1, "FAIL"), "freebsd15@r2": (0, "FLAKY-FAIL")}
        res = self.go(out, Remote(out))
        self.assertEqual(res["stops"], [])
        self.assertEqual({c["cell"]: c["attempts"] for c in res["cells"] if c["attempts"] == 2},
                         {"holt:openbsd8": 2, "holt:freebsd15": 2})

    def test_a_resume_before_the_todo_is_written_keeps_it(self):
        class Cut(Remote):
            cut = True

            def write(r, host, path, text):
                if path.endswith("/todo") and r.cut:
                    r.cut = False
                    raise KeyboardInterrupt("before the todo")
                super().write(host, path, text)
        rem = Cut({"debian13": (1, "FAIL")})
        self.assertRaises(KeyboardInterrupt, self.go, {}, rem)
        st = T.jload(os.path.join(self.rs.mac_dir, "holt.json"))
        self.assertEqual((bool(st["gated"]), st["queues"]), (True, {}))
        # `t2 resume` has the plan from plan.json
        saved = plan.Plan(words.Word("holt", "HoltTest2"), "holt")
        saved.first = self.plan.first
        self.plan.first = run.plan_from_json(json.loads(json.dumps(saved.to_json())), saved.word).first
        res = holt.resume(self.ctx, self.plan, remote=rem, sleep=lambda s: None, poll=0, gate=self.gate)
        self.assertEqual(rem.written[("cinqcent", f"{holt.QUEUE}/{self.rs.run}/todo")].split(),
                         ["redox", "mint22", "freebsd15", "debian13", "openbsd8", "debian13+oneshot"])
        self.assertIn("stop-starts: first wave: holt:debian13 FAIL (a canary): the cells not started stay due", res["stops"])
        self.assertEqual(sorted(c["cell"] for c in res["cells"] if c["outcome"] == "skipped"),
                         ["holt:debian13+oneshot", "holt:openbsd8"])

    def test_the_wave_is_the_todos_not_a_later_plans(self):
        """A resume, or the re-plan a one-time rescuer copy makes, plans again: with rows landed."""
        class Later(Remote):
            def write(r, host, path, text):
                super().write(host, path, text)
                if path.endswith("/todo"):
                    self.plan.first = {}
        res = self.go({}, Later({"debian13": (1, "FAIL")}))
        self.assertTrue(any(s.startswith("stop-starts: first wave: holt:debian13 FAIL (a canary)") for s in res["stops"]), res)


# (U53HoltRun's own tests ran in test_holt.py)
for _n in [n for n in dir(T.U53HoltRun) if n.startswith("test_") and n not in vars(Runner)]:
    setattr(Runner, _n, None)


if __name__ == "__main__":
    unittest.main()
