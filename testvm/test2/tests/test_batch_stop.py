"""t2 batch's stop time and its rule for the checkout (BATCH.md, "Starting one", "A stop time"):
batch.clock_near, stop_times, resumed_stop, in_origin_main; run.RunGuards' clock; the driver end to
end with test_batch_e2e's stub t2.  No host is reached."""

import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_batch_e2e as E   # noqa: E402  (sets BKO_HOSTS_JSON before t2lib reads it)

from t2lib import batch as B          # noqa: E402
from t2lib import batchfile as bf     # noqa: E402
from t2lib import run as runmod       # noqa: E402


class Paris(unittest.TestCase):
    """Times in Bigfoot's own zone, whatever the machine's."""

    def setUp(self):
        self.old = os.environ.get("TZ")
        os.environ["TZ"] = "CET-1CEST,M3.5.0,M10.5.0/3"     # Europe/Paris' rule, with no zone file needed
        time.tzset()

    def tearDown(self):
        if self.old is None:
            del os.environ["TZ"]
        else:
            os.environ["TZ"] = self.old
        time.tzset()

    def t(self, text):
        return time.mktime(time.strptime(text, "%Y-%m-%d %H:%M"))

    def f(self, t):
        return time.strftime("%Y-%m-%d %H:%M", time.localtime(t))


class Clock(Paris):
    def test_past_midnight(self):
        s = B.stop_times("03:30", "04:30", self.t("2027-01-01 22:00"))
        self.assertEqual((self.f(s["starts_t"]), self.f(s["at_t"])), ("2027-01-02 03:30", "2027-01-02 04:30"))
        s = B.stop_times("03:30", "04:30", self.t("2027-01-02 01:00"))
        self.assertEqual((self.f(s["starts_t"]), self.f(s["at_t"])), ("2027-01-02 03:30", "2027-01-02 04:30"))

    def test_between_the_two_nothing_starts(self):
        now = self.t("2027-01-02 03:45")
        s = B.stop_times("03:30", "04:30", now)
        self.assertEqual((self.f(s["starts_t"]), self.f(s["at_t"])), ("2027-01-02 03:30", "2027-01-02 04:30"))
        self.assertLess(s["starts_t"], now)

    def test_starts_before_and_stop_after_midnight(self):
        s = B.stop_times("23:30", "00:30", self.t("2027-01-01 22:00"))
        self.assertEqual((self.f(s["starts_t"]), self.f(s["at_t"])), ("2027-01-01 23:30", "2027-01-02 00:30"))

    def test_summer_time(self):
        for night, hours in (("2027-03-27", 4.5), ("2027-10-30", 6.5), ("2027-06-01", 5.5)):
            now = self.t(f"{night} 22:00")
            s = B.stop_times("03:30", "04:30", now)
            self.assertEqual((s["starts_t"] - now) / 3600, hours, night)
            self.assertEqual(self.f(s["at_t"])[-5:], "04:30")
            self.assertEqual(s["at_t"] - s["starts_t"], 3600)

    def test_one_exact_moment(self):
        now = self.t("2027-10-31 01:45") + 3600                            # 02:45, the first of the two
        self.assertGreater(B.clock_near(B.time.strftime("%H:%M", B.time.localtime(now + 1800)), now) - now, 0)
        s = B.stop_times("now", f"@{int(now + 1800)}", now)
        self.assertEqual((s["starts_t"], s["at_t"]), (now, now + 1800))
        self.assertEqual(B.resumed_stop(s, None, None, now + 60), s)
        self.assertEqual(B.resumed_stop(s, None, None, now + 86400), {})    # not the next night's

    def test_bad_times_refused(self):
        for x in ("24:00", "3", "03:60", "soon", "", "@1", "@x"):
            with self.assertRaises(B.Usage):
                B.clock_near(x, 0)

    def test_a_resume_the_same_night_keeps_its_times(self):
        old = B.stop_times("03:30", "04:30", self.t("2027-01-01 22:00"))
        self.assertEqual(B.resumed_stop(old, None, None, self.t("2027-01-02 03:45")), old)

    def test_a_resume_after_the_stop_time_takes_the_next_night(self):
        old = B.stop_times("03:30", "04:30", self.t("2027-01-01 22:00"))
        new = B.resumed_stop(old, None, None, self.t("2027-01-02 10:00"))
        self.assertEqual((self.f(new["starts_t"]), self.f(new["at_t"])), ("2027-01-03 03:30", "2027-01-03 04:30"))

    def test_a_resume_that_starts_nothing(self):
        now = self.t("2027-01-02 22:00")
        new = B.resumed_stop({}, "now", "22:30", now)
        self.assertEqual((new["starts_t"], self.f(new["at_t"])), (now, "2027-01-02 22:30"))
        self.assertEqual(B.resumed_stop(None, None, None, now), {})


class Guards(unittest.TestCase):
    def test_no_time_no_stop(self):
        with mock.patch.dict(os.environ):
            os.environ.pop(runmod.STOP_STARTS_ENV, None)
            g = runmod.RunGuards({})
        self.assertFalse(g.tripped())
        self.assertEqual(g.why(), [])

    def test_the_time_trips_every_runner_and_is_never_saved(self):
        with mock.patch.dict(os.environ, {runmod.STOP_STARTS_ENV: str(int(time.time()) + 1000)}):
            g = runmod.RunGuards({})
            eng = runmod.StopEngine("guest", {}, guards=g)
        self.assertTrue(eng.may_start())
        with mock.patch.object(runmod.time, "time", return_value=time.time() + 2000):
            self.assertTrue(g.tripped())
            self.assertFalse(eng.may_start())
            self.assertIn("nothing more starts", g.why()[0])
            self.assertEqual(eng.feed_host("chopin"), "stop-starts")
            self.assertEqual(g.to_json()["reasons"], [])     # (a composite's resume has its own time)
        self.assertFalse(g.tripped())

    def test_bad_value(self):
        for v in ("", "x", "0", "-5"):
            with mock.patch.dict(os.environ, {runmod.STOP_STARTS_ENV: v}):
                self.assertIsNone(runmod.stop_starts_at())


class Checkout(unittest.TestCase):
    """The checkout rule: main, or a commit that origin/main has; never an uncommitted file."""

    def git(self, *a, cwd=None):
        r = subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *a], cwd=cwd or self.wt,
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def setUp(self):
        d = tempfile.TemporaryDirectory(prefix="t2stop-")
        self.addCleanup(d.cleanup)
        self.root = os.path.join(d.name, "mac")
        self.wt = os.path.join(d.name, "wt")
        up = os.path.join(d.name, "up.git")
        os.makedirs(self.root)
        self.git("init", "-q", "--bare", "-b", "main", up, cwd=d.name)
        self.git("clone", "-q", up, self.wt, cwd=d.name)
        self.git("checkout", "-q", "-B", "main")
        for n in ("one", "two"):
            self.put(n)
        self.git("push", "-q", "origin", "main")

    def put(self, n):
        with open(os.path.join(self.wt, n), "w") as f:
            f.write(n)
        self.git("add", n)
        self.git("commit", "-q", "-m", n)

    def bad(self, **opts):
        b = bf.parse("cmd a -- true\n", "x.batch", None)
        with mock.patch.dict(os.environ, {"T2_BATCH_MIN_FREE_GB": "0"}):
            return B.preflight(b, [], {}, self.wt, self.root, opts)

    def test_main(self):
        self.assertEqual(self.bad(), [])

    def test_detached_at_a_commit_of_origin_main(self):
        self.git("checkout", "-q", "--detach", "HEAD~1")
        self.assertEqual(self.bad(), [])

    def test_another_branch_at_a_commit_of_origin_main(self):
        self.git("checkout", "-q", "-b", "og1/20270101")
        self.assertEqual(self.bad(), [])

    def test_a_commit_that_origin_main_lacks(self):
        self.git("checkout", "-q", "-b", "side")
        self.put("three")
        self.assertIn("isn't part of origin/main", " ".join(self.bad()))
        self.git("checkout", "-q", "--detach")
        self.assertIn("on no branch", " ".join(self.bad()))
        self.assertEqual(self.bad(**{"--dirty-ok": True}), [])

    def test_an_uncommitted_file(self):
        self.git("checkout", "-q", "--detach", "HEAD~1")
        open(os.path.join(self.wt, "new"), "w").close()
        self.assertIn("1 uncommitted change(s)", " ".join(self.bad()))


class Stop(E.Base):
    """The stop time comes when the test says so (clock_on), not after some seconds: a loaded machine may need
    more than any fixed time to get as far as the test is about."""

    def setUp(self):
        super().setUp()
        self.env.update(T2_BATCH_STOP_WAIT="40", T2_BATCH_AWAY_S="1000000")     # (a clock put on is no sleep of the Mac)
        self.later = os.path.join(self.tmp, "later")
        self.clock_t2 = os.path.join(self.tmp, "clock-t2.py")
        with open(self.clock_t2, "w") as f:
            f.write("import os, runpy, sys, time\nreal = time.time\n"
                    f"time.time = lambda: real() + (7200 if os.path.exists({self.later!r}) else 0)\n"
                    f"sys.argv[0], sys.path[0] = {E.T2!r}, {E.T2_DIR!r}\nrunpy.run_path({E.T2!r}, run_name='__main__')\n")

    def resume_on_clock(self, bdir):
        """A resume whose driver's clock is two hours on once clock_on() was called."""
        with mock.patch.object(E, "T2", self.clock_t2):
            return self.start("resume", os.path.basename(bdir))

    def clock_on(self):
        open(self.later, "w").close()

    def retime(self, bdir, starts=None, at=None):
        """The batch's stop times as epoch times, seconds away (the command line's are whole minutes)."""
        p = os.path.join(bdir, "batch.json")
        with open(p) as f:
            doc = json.load(f)
        now = time.time()
        doc["stop"] = {"starts": "03:30" if starts is not None else None, "at": "04:30" if at is not None else None,
                       "starts_t": now + starts if starts is not None else None, "at_t": now + at if at is not None else None}
        with open(p, "w") as f:
            json.dump(doc, f)

    def begun(self, text):
        """A batch of TEXT, its driver stopped before anything of it ended."""
        p = self.start(self.file(text), "--dirty-ok")
        self.wait_for(lambda: self.state()["001-cmd-a"]["status"] == "running", what="the first start")
        p.terminate()
        self.assertEqual(p.wait(60), 130)
        return self.bdir()

    def log(self):
        return E.rd(os.path.join(self.bdir(), "batch.log"))

    def test_no_entry_starts_after_it_and_what_runs_ends(self):
        go = os.path.join(self.tmp, "go")
        bd = self.begun(f"cmd a rerun=yes -- {self.till(go)}\ncmd b after=001-cmd-a -- true\n")
        self.retime(bd, starts=3600)
        p = self.resume_on_clock(bd)
        self.wait_for(lambda: self.state()["001-cmd-a"]["status"] == "running", what="the second start")
        self.assertNotIn("no entry starts any more", self.log())
        self.clock_on()
        self.wait_for(lambda: "no entry starts any more" in self.log(), what="the stop time")
        self.assertEqual(self.state()["001-cmd-a"]["status"], "running")
        open(go, "w").close()
        self.assertEqual(p.wait(60), 1)
        st = self.state()
        self.assertEqual((st["001-cmd-a"]["status"], st["002-cmd-b"]["status"]), ("PASS", "SKIPPED"))
        self.assertIn("came before it started", st["002-cmd-b"]["note"])
        self.assertTrue(os.path.exists(os.path.join(bd, "report.txt")))

    def test_stop_at_signals_its_t2_child_once_and_a_resume_starts_nothing(self):
        self.set_conf({"HoltTest2": {"sleep": 60}})
        f = self.file("t2 HoltTest2 arch est=1m\ncmd z after=001-t2-holttest2-arch -- true\n")
        p = self.start(f, "--dirty-ok")
        self.wait_for(lambda: self.state()["001-t2-holttest2-arch"].get("run"), what="the run")
        p.terminate()
        self.assertEqual(p.wait(60), 130)
        bd = self.bdir()
        self.set_conf({"resume": {"sleep": 120}})
        self.retime(bd, at=3600)
        p = self.resume_on_clock(bd)
        self.wait_for(lambda: any(c.startswith("RESUME") for c in self.calls()), what="the run's resume")
        self.clock_on()
        self.assertEqual(p.wait(60), 130)
        self.assertIn("the stop time 04:30: no more starts; signalling the children once", self.log())
        sent = E.rd(os.path.join(bd, "entries", "001-t2-holttest2-arch", "entry.log"))
        self.assertEqual(sent.count("SIGINT sent (the batch stops: the stop time 04:30)"), 1, sent)
        self.assertFalse([c for c in self.calls() if c.startswith("END")])
        self.assertEqual(self.state()["002-cmd-z"]["status"], "pending")
        # (the stub's resume has no SIGINT handling: Python's own exit, an interrupt)
        self.set_conf({"resume": {"sleep": 0.2}})
        r = self.t2("resume", os.path.basename(bd), "--stop-starts", "now")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        st = self.state()
        self.assertEqual((st["001-t2-holttest2-arch"]["status"], st["002-cmd-z"]["status"]), ("PASS", "SKIPPED"))

    def test_the_child_gets_the_time(self):
        out, two_hours_on = os.path.join(self.tmp, "env"), time.time() + 7200
        r = self.t2(self.file(f"cmd a -- sh -c 'echo $T2_STOP_STARTS_AT > {out}'\n"), "--dirty-ok",
                    "--stop-starts", time.strftime("%H:%M", time.localtime(two_hours_on)))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertAlmostEqual(float(E.rd(out)), two_hours_on, delta=61)       # (the whole minute)

    def test_refused(self):
        r = self.t2(self.file("cmd a -- true\n"), "--dirty-ok", "--stop-starts", "now")
        self.assertEqual((r.returncode, "has passed" in r.stderr), (2, True))
        r = self.t2(self.file("bs2 BackShot2Alpine 10\n"), "--dirty-ok", "--stop-at", "04:30")
        self.assertEqual((r.returncode, "a stop time holds for t2 and cmd entries only" in r.stderr), (2, True))
        r = self.t2(self.file("cmd a -- true\n"), "--dirty-ok", "--stop-at", "4.30")
        self.assertEqual((r.returncode, "HH:MM" in r.stderr), (2, True))

    def test_why_an_entry_was_refused(self):
        self.assertEqual(B.refusal("plan\nt2: one\nt2: preflight refuses: cage: no /mnt/bko-ram\n"),
                         "preflight refuses: cage: no /mnt/bko-ram")
        self.assertEqual((B.refusal("so\n"), B.refusal("")), ("so", None))

    def test_who_drives(self):
        import tempfile
        with tempfile.TemporaryDirectory() as d:
            lk = B.DriverLock(d)
            self.assertIsNone(lk.held())
            lk.acquire("B1")
            self.assertEqual(B.DriverLock(d).held()["batch"], "B1")
            lk.release()
            self.assertIsNone(lk.held())

    def test_plan_says_it(self):
        r = self.t2(self.file("cmd a -- true\n"), "plan", "--stop-starts", "03:30", "--stop-at", "04:30")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(r.stdout, r"stop time: nothing starts after \w+ 03:30, stops at \w+ 04:30")


if __name__ == "__main__":
    unittest.main()
