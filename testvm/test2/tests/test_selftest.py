"""t2 self-test's unit tests, one process per file (2026-11-18): the summary line, the pool, its
order and how many run at once, each file's own TMPDIR, UNIT_SERIAL's tests alone after the pool,
no reruns."""

import importlib.machinery
import importlib.util
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

TESTS = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(TESTS)


def load_t2():
    loader = importlib.machinery.SourceFileLoader("t2_selftest_under_test", os.path.join(T2, "t2"))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


t2 = load_t2()
sys.path.insert(0, T2)
from t2lib import copies, gate  # noqa: E402
from t2lib import run as runmod  # noqa: E402

PASSING = '''import os, tempfile, unittest
class T(unittest.TestCase):
    def test_own_tmp(self):
        self.assertIn("t2-selftest-%s-", os.path.basename(tempfile.gettempdir()))
        self.assertEqual(os.environ["TMPDIR"], tempfile.gettempdir())
    @unittest.skip("x")
    def test_skipped(self):
        pass
'''

FAILING = '''import unittest
class T(unittest.TestCase):
    def test_fails(self):
        self.assertEqual(1, 2)
    def test_errs(self):
        raise ValueError("boom")
'''


class UnitSummary(unittest.TestCase):
    def test_one_line_as_one_run_prints_it(self):
        s = t2.unit_summary
        self.assertEqual(s(["....\nRan 4 tests in 0.1s\n\nOK\n", "Ran 2 tests\n\nOK (skipped=2)\n"]), "OK (skipped=2)")
        self.assertEqual(s(["Ran 3 tests\n\nFAILED (failures=1, skipped=1)\n", "Ran 1 test\n\nFAILED (errors=1)\n",
                            "Ran 1 test\n\nOK (skipped=3, expected failures=1)\n"]),
                         "FAILED (failures=1, errors=1, skipped=4, expected failures=1)")
        self.assertEqual(s(["Ran 1 test\n\nOK\n"]), "OK")
        self.assertEqual(s(["Traceback ...\nKilled\n"]), "FAILED (errors=1)")   # no result line: it died


class UnitTests(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-selftest-test-")
        for name, body in (("test_a.py", PASSING % "test_a"), ("test_b.py", FAILING), ("test_c.py", PASSING % "test_c")):
            with open(os.path.join(self.d, name), "w") as f:
                f.write(body)
        with open(os.path.join(self.d, "helper.py"), "w") as f:   # not a test file: not run
            f.write("raise SystemExit(9)\n")

    def tearDown(self):
        shutil.rmtree(self.d, ignore_errors=True)

    def test_each_file_its_own_process_and_tmpdir(self):
        res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=2)
        self.assertEqual([(n, rc) for n, rc, _, _ in res], [("test_a.py", 0), ("test_b.py", 1), ("test_c.py", 0)])
        self.assertEqual(t2.unit_summary([t for _, _, t, _ in res]), "FAILED (failures=1, errors=1, skipped=2)")
        self.assertIn("ValueError: boom", res[1][2])
        left = [n for n in os.listdir(tempfile.gettempdir()) if n.startswith(("t2-selftest-test_a-", "t2-selftest-test_b-",
                                                                               "t2-selftest-test_c-"))]
        self.assertEqual(left, [])   # each file's TMPDIR is removed after it

    def test_the_longest_files_start_first(self):
        """UNIT_FIRST's in its order, then the others, the biggest first; one directory to share."""
        log = os.path.join(self.d, "log")
        for n in ("test_a", "test_b", "test_c", "test_d"):
            with open(os.path.join(self.d, n + ".py"), "w") as f:
                f.write("import os, unittest\nclass T(unittest.TestCase):\n    def test_t(self):\n"
                        "        share = os.environ['BS2_TEST_CASES']\n        self.assertTrue(os.path.isdir(share))\n"
                        f"        with open({log!r}, 'a') as f: f.write({n!r} + ' ' + share + '\\n')\n"
                        + ("# bigger\n" if n == "test_b" else ""))
        with mock.patch.object(t2, "UNIT_FIRST", ("test_gone.py", "test_d.py", "test_c.py")):
            res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=1)
        self.assertEqual([(n, rc) for n, rc, _, _ in res], [(f"test_{x}.py", 0) for x in "abcd"])
        with open(log) as f:
            ran = [l.split() for l in f]
        self.assertEqual([n for n, _ in ran], ["test_d", "test_c", "test_b", "test_a"])
        self.assertEqual(len({share for _, share in ran}), 1)
        self.assertFalse(os.path.exists(ran[0][1]))

    def test_the_real_first_list(self):
        """UNIT_FIRST names test files there are: another name is one renamed or gone."""
        have = {f for d in t2.UNIT_DIRS for f in os.listdir(d) if f.startswith("test_") and f.endswith(".py")}
        self.assertEqual([n for n in t2.UNIT_FIRST if n not in have], [])

    def test_a_failure_in_the_pool_is_not_run_again(self):
        """A FAIL that would pass on a second run is a FLAKY-FAIL (docs/design/test2.md): the
        pool's exit decides, nothing reruns."""
        flag = os.path.join(self.d, "busy")
        open(flag, "w").close()
        with open(os.path.join(self.d, "test_b.py"), "w") as f:   # fails the first time only
            f.write("import os, unittest\nclass T(unittest.TestCase):\n    def test_t(self):\n"
                    f"        p = {flag!r}\n        busy = os.path.exists(p)\n        if busy: os.remove(p)\n"
                    "        self.assertFalse(busy)\n")
        res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=3)
        self.assertEqual([(n, rc) for n, rc, _, _ in res], [("test_a.py", 0), ("test_b.py", 1), ("test_c.py", 0)])
        self.assertFalse(os.path.exists(flag))   # it ran once

    def test_serial_tests_run_alone_after_the_pool(self):
        """UNIT_SERIAL's entries (test_plan's wall-clock class) leave the pool and run after it,
        alone; a whole file listed runs only then."""
        log = os.path.join(self.d, "log")
        body = ("import os, time, unittest\n"
                "def mark(w):\n"
                f"    with open({log!r}, 'a') as f: f.write(w + '\\n')\n"
                "class Fast(unittest.TestCase):\n"
                "    def test_fast(self):\n        time.sleep(0.5); mark('%s.Fast')\n"
                "class Timed(unittest.TestCase):\n"
                "    def test_timed(self):\n        mark('%s.Timed')\n"
                "        self.assertIn('t2-selftest-%s-', os.path.basename(os.environ['TMPDIR']))\n")
        for n in ("test_d", "test_e"):
            with open(os.path.join(self.d, n + ".py"), "w") as f:
                f.write(body % (n, n, n))
        res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=4,
                            serial=("test_d.Timed", "test_e"))
        self.assertEqual([(n, rc) for n, rc, _, _ in res],
                         [("test_a.py", 0), ("test_b.py", 1), ("test_c.py", 0), ("test_d.py", 0),
                          ("test_d.py (alone: test_d.Timed)", 0), ("test_e.py (alone: test_e)", 0)])
        with open(log) as f:
            order = f.read().split()
        self.assertEqual(order[-3:], ["test_d.Timed", "test_e.Fast", "test_e.Timed"])   # after the pool, alone
        self.assertEqual(sorted(order[:-3]), ["test_d.Fast"])                         # the pool: Timed left out
        self.assertIn("Ran 1 test", res[4][2])
        self.assertEqual(t2.unit_summary([t for _, _, t, _ in res]), "FAILED (failures=1, errors=1, skipped=2)")

    def test_a_serial_entry_that_names_no_test_fails(self):
        res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=2,
                            serial=("test_c.Gone", "test_z.Perf"))
        self.assertEqual([(n, rc) for n, rc, _, _ in res][3:],
                         [("test_c.py (alone: test_c.Gone)", 1), ("test_z.py (alone: test_z.Perf)", 2)])
        self.assertIn("UNIT_SERIAL names no test: test_c.Gone", res[3][2])
        self.assertEqual(res[2][1], 0)   # test_c's own tests still ran in the pool

    def test_the_real_serial_list(self):
        """test_plan's 2 s plan timings (Performance), and they exist."""
        self.assertEqual(t2.UNIT_SERIAL, ("test_plan.Performance",))
        with open(os.path.join(TESTS, "test_plan.py")) as f:   # (the alone run fails too when it's gone)
            self.assertIn("\nclass Performance(", f.read())

    def test_more_dirs_share_one_pool(self):
        """TESTS may be several dirs (t2 self-test: test2's and backshot2's, UNIT_DIRS): one
        pool over all their files, the first dir's named bare, another's by its path; SERIAL
        names the first dir's tests."""
        e = tempfile.mkdtemp(prefix="t2-selftest-test-more-")
        self.addCleanup(shutil.rmtree, e, True)
        with open(os.path.join(e, "test_x.py"), "w") as f:
            f.write(PASSING % "test_x")
        with open(os.path.join(e, "test_a.py"), "w") as f:     # the same name as the first dir's: its own file
            f.write(FAILING)
        res = t2.unit_tests(sys.executable, dict(os.environ), tests=(self.d, e), jobs=3, serial=("test_c",))
        self.assertEqual([(n, rc) for n, rc, _, _ in res],
                         [("test_a.py", 0), ("test_b.py", 1), (os.path.join(e, "test_a.py"), 1),
                          (os.path.join(e, "test_x.py"), 0), ("test_c.py (alone: test_c)", 0)])
        self.assertEqual(t2.unit_summary([t for _, _, t, _ in res]), "FAILED (failures=2, errors=2, skipped=3)")

    def test_the_real_dirs(self):
        """t2 self-test runs test2's unit tests, backshot2's (BS2's own README runs them so too) and
        og2's (OtterGrind2 Phase 2, ottergrind2.md §6 decision 4)."""
        top = os.path.dirname(os.path.dirname(T2))
        self.assertEqual(t2.UNIT_DIRS, (TESTS, os.path.join(top, "testvm", "backshot2", "tests"),
                                        os.path.join(top, "testvm", "og2", "tests")))
        self.assertTrue(all(os.path.isdir(d) for d in t2.UNIT_DIRS))

    def test_jobs_from_the_environment(self):
        old = os.environ.get("T2_SELFTEST_JOBS")
        os.environ["T2_SELFTEST_JOBS"] = "junk"   # (not a number: the default)
        try:
            res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d)
        finally:
            if old is None:
                os.environ.pop("T2_SELFTEST_JOBS", None)
            else:
                os.environ["T2_SELFTEST_JOBS"] = old
        self.assertEqual(len(res), 3)

    def test_selftest_jobs(self):
        old = os.environ.get("T2_SELFTEST_JOBS")
        try:
            os.environ["T2_SELFTEST_JOBS"] = "junk"
            self.assertEqual(t2.selftest_jobs(), t2.spare_cpus())
            os.environ["T2_SELFTEST_JOBS"] = "0"
            self.assertEqual(t2.selftest_jobs(), 1)   # at least one
            self.assertEqual(t2.selftest_jobs(1), 1)
            self.assertEqual(t2.selftest_jobs(-3), 1)
        finally:
            if old is None:
                os.environ.pop("T2_SELFTEST_JOBS", None)
            else:
                os.environ["T2_SELFTEST_JOBS"] = old

    def test_spare_cpus(self):
        """The default: the CPUs less two, or what this process is held to when that is fewer."""
        root = os.path.join(self.d, "cgroup")
        job = os.path.join(root, "user.slice", "bko.slice", "run-1.scope")
        os.makedirs(job)
        at = os.path.join(self.d, "self")

        def spare(cpus, may=None, where="0::/user.slice/bko.slice/run-1.scope\n", quota=None):
            with open(at, "w") as f:
                f.write(where)
            for d, q in ((job, "max 100000"), (os.path.dirname(job), quota)):
                with open(os.path.join(d, "cpu.max"), "w") as f:
                    f.write((q or "max 100000") + "\n")
            with mock.patch.object(t2.os, "cpu_count", lambda: cpus), \
                    mock.patch.object(t2.os, "sched_getaffinity", lambda pid: set(range(may or cpus)), create=True):
                return t2.spare_cpus(at, root)
        self.assertEqual([spare(18), spare(3), spare(2), spare(1), spare(None, 1)], [16, 1, 1, 1, 1])
        self.assertEqual(spare(12, 8), 8)                            # held to eight of twelve: the rest are the others'
        self.assertEqual(spare(12, 8, quota="600000 100000"), 6)     # Bigfoot's bko.slice, the job's own scope unlimited
        self.assertEqual(spare(12, quota="50000 100000"), 1)
        self.assertEqual(spare(12, quota="600000 100000", where="0::/user.slice\n"), 10)       # not in that slice
        self.assertEqual(spare(12, quota="600000 100000", where="3:cpu:/a\n"), 10)             # no cgroup v2
        with mock.patch.object(t2.os, "cpu_count", lambda: 18):
            self.assertEqual(t2.spare_cpus(os.path.join(self.d, "none"), root),
                             min(16, len(os.sched_getaffinity(0))) if hasattr(os, "sched_getaffinity") else 16)

    def test_the_steps_run_side_by_side(self):
        src = open(os.path.join(T2, "t2")).read()
        body = src[src.index("def cmd_self_test("):]
        self.assertIn("with ThreadPoolExecutor(max(1, min(len(steps) or 1, selftest_jobs()))) as ex:", body)
        self.assertNotIn("    for name, cmd in steps:\n", body)

    def test_signals_at_their_defaults_whatever_t2_inherited(self):
        """A t2 started as `nohup t2 ... &` from a script inherits SIGHUP, SIGINT and SIGQUIT
        ignored, and an ignored signal stays ignored across exec, so a test's child script
        (bash cannot even trap one ignored on entry) never saw the signal its test sent, and
        the test timed out (test_bs1_mageia's and test_bs1_pclinuxos's Stopped.test_signals,
        test_img_round_run's hup, OG4 2026-12-04).  Each test file's process starts with them
        at their defaults, so its children do too."""
        import signal
        sigs = (signal.SIGHUP, signal.SIGINT, signal.SIGQUIT, signal.SIGTERM)
        with open(os.path.join(self.d, "test_d.py"), "w") as f:
            f.write("import signal, subprocess, unittest\nclass T(unittest.TestCase):\n"
                    "    def test_defaults(self):\n"
                    "        for s in (signal.SIGHUP, signal.SIGINT, signal.SIGQUIT, signal.SIGTERM):\n"
                    "            r = subprocess.run(['/bin/sh', '-c', 'kill -%d $$; echo survived' % s], capture_output=True, text=True)\n"
                    "            self.assertEqual((r.returncode, r.stdout), (-s, ''), s)\n")
        old = {s: signal.getsignal(s) for s in sigs}
        try:
            for s in sigs:
                signal.signal(s, signal.SIG_IGN)
            res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=2)
        finally:
            for s, h in old.items():
                signal.signal(s, h)
        self.assertEqual([(n, rc) for n, rc, _, _ in res if n == "test_d.py"], [("test_d.py", 0)],
                         "\n".join(t for n, _, t, _ in res if n == "test_d.py"))


class LocalIO:
    """gate's Mac commands, scripted: local() answers by the command's last word."""

    def __init__(self, answers):
        self.answers, self.calls = answers, []

    def local(self, argv, cwd=None, env=None, timeout=None):
        self.calls.append((argv[-1], cwd))
        return self.answers[argv[-1]]


class EarlySelftest(unittest.TestCase):
    """gate:selftest's attempt 1 beside a composite's children (bko.py), taken by the gate child."""

    def setUp(self):
        self.mac = tempfile.mkdtemp(prefix="t2-early-")
        self.run = "t2g-20261118T2000-abcd"
        self.tree = os.path.join(self.mac, "trees", self.run)
        os.makedirs(os.path.join(self.tree, "testvm", "test2"))
        open(os.path.join(self.tree, "testvm", "test2", "t2"), "w").close()
        self.saved = (copies.make_tree, copies.tree_info_ok)
        self.made = []

        def make_tree(checkout, dest, pv=None, log=None):
            self.made.append(dest)
            return {"path": dest, "id": "6fff54b", "digest": "d" * 64}
        copies.make_tree = make_tree
        copies.tree_info_ok = lambda info: os.path.isdir(info.get("path") or "")

    def tearDown(self):
        copies.make_tree, copies.tree_info_ok = self.saved
        shutil.rmtree(self.mac, ignore_errors=True)

    def env(self, io, digest="d" * 64, path=None):
        logs = []
        e = argparse_ns(mac_root=self.mac, run=self.run, attempt_run=lambda a: self.run if a == 1 else f"{self.run}-r{a}",
                        mac_tree={"path": path or self.tree, "digest": digest}, checkout=path or self.tree, io=io,
                        log=logs.append)
        return e, logs

    def test_early_then_the_gate_child_takes_it(self):
        io = LocalIO({"self-test": (0, "self-test: all ok"), "--self-test": (1, "a\nFAIL: queue")})
        said = []
        doc = gate.early_selftest("/checkout", self.run, self.mac, log=said.append, io=io)
        self.assertEqual(self.made, [self.tree])                         # the gate child's own tree, made now
        rec = runmod.read_json(os.path.join(runmod.run_dir(self.run, self.mac), "mac-tree.json"))
        self.assertEqual(rec["path"], self.tree)                         # run.make_mac_tree adopts it
        self.assertTrue(all(cwd == self.tree for _, cwd in io.calls))    # run from that tree
        self.assertEqual(doc["res"]["t2-self-test"], [0, "self-test: all ok"])
        again = LocalIO({})                                              # the gate child runs nothing itself
        e, logs = self.env(again)
        o = gate.run_selftest(e, 1)
        self.assertEqual(again.calls, [])
        self.assertEqual((o.verdict, o.needs), ("FAIL", {"t2-self-test": "PASS", "drive-self-test": "FAIL"}))
        self.assertEqual((o.start, o.wall_s), (doc["start"], doc["wall_s"]))
        self.assertTrue(any("attempt 1 ran beside the children" in x for x in logs), logs)
        both = LocalIO({"self-test": (0, "ok"), "--self-test": (0, "ok")})
        e2, _ = self.env(both)
        self.assertEqual(gate.run_selftest(e2, 2).verdict, "PASS")       # attempt 2 always runs
        self.assertEqual(len(both.calls), 2)

    def test_another_tree_runs_it_again(self):
        io = LocalIO({"self-test": (1, "x"), "--self-test": (1, "y")})
        gate.early_selftest("/checkout", self.run, self.mac, log=lambda m: None, io=io)
        fresh = LocalIO({"self-test": (0, "ok"), "--self-test": (0, "ok")})
        e, logs = self.env(fresh, digest="e" * 64)                       # the checkout changed: another tree
        self.assertEqual(gate.run_selftest(e, 1).verdict, "PASS")
        self.assertEqual(len(fresh.calls), 2)
        self.assertTrue(any("of another tree" in x for x in logs), logs)

    def test_a_stopped_run_keeps_nothing(self):
        io = LocalIO({"self-test": (130, "KeyboardInterrupt"), "--self-test": (0, "ok")})
        self.assertIsNone(gate.early_selftest("/checkout", self.run, self.mac, log=lambda m: None,
                                              cancelled=lambda: True, io=io))
        self.assertFalse(os.path.exists(os.path.join(runmod.run_dir(self.run, self.mac), "gate", "selftest", gate.EARLY)))

    def test_a_resume_keeps_the_tree_it_made(self):
        io = LocalIO({"self-test": (0, "ok"), "--self-test": (0, "ok")})
        gate.early_selftest("/checkout", self.run, self.mac, log=lambda m: None, io=io)
        gate.early_selftest("/checkout", self.run, self.mac, log=lambda m: None, io=io)
        self.assertEqual(self.made, [self.tree])                         # still there, unchanged: not made again


def argparse_ns(**kw):
    import argparse
    return argparse.Namespace(**kw)


if __name__ == "__main__":
    unittest.main()
