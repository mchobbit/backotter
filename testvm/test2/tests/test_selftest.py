"""t2 self-test's unit tests, one process per file (2026-11-18): the summary line, the pool, its
order and how many run at once, each file's own TMPDIR, UNIT_SERIAL's tests alone after the pool,
no reruns."""

import glob
import importlib.machinery
import importlib.util
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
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
        told = []
        res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=2,
                            serial=("test_c.Gone", "test_z.Perf"), ended=lambda *r: told.append(r))
        self.assertEqual([(n, rc) for n, rc, _, _ in res][3:],
                         [("test_c.py (alone: test_c.Gone)", 1), ("test_z.py (alone: test_z.Perf)", 2)])
        self.assertIn("UNIT_SERIAL names no test: test_c.Gone", res[3][2])
        self.assertEqual(res[2][1], 0)   # test_c's own tests still ran in the pool
        # The file that isn't there is told as the others are, with why (cmd_self_test says it
        # then, and its "exit 2 (its output is above)" holds).
        self.assertEqual(res[4][2], f"UNIT_SERIAL names test_z.py, which {self.d} lacks\n")
        self.assertEqual(sorted(told), sorted(res))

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
        """t2 self-test runs test2's unit tests, backshot2's (BS2's own README runs them so too),
        og2's (OtterGrind2 Phase 2, ottergrind2.md §6 decision 4), and those of every other
        testvm dir that has some (not rescue-gui/'s: no part of testvm/, nor of an image)."""
        top = os.path.dirname(os.path.dirname(T2))
        self.assertEqual(t2.UNIT_DIRS[0], TESTS)
        have = sorted({os.path.dirname(p) for p in glob.glob(os.path.join(top, "testvm", "*", "tests", "test_*.py"))})
        self.assertEqual(sorted(t2.UNIT_DIRS), have)
        self.assertEqual(t2.UNIT_FILES, (os.path.join(top, "testvm", "holttest1d", "judge-test.py"),))
        self.assertTrue(os.path.isfile(t2.UNIT_FILES[0]))

    def test_a_file_no_import_can_name(self):
        """FILES (UNIT_FILES: judge-test.py) run in the same pool, by path, all their tests."""
        e = tempfile.mkdtemp(prefix="t2-selftest-test-file-")
        self.addCleanup(shutil.rmtree, e, True)
        good, bad = os.path.join(e, "x-test.py"), os.path.join(e, "y-test.py")
        for p, body in ((good, PASSING % "x-test"), (bad, FAILING)):
            with open(p, "w") as f:
                f.write(body)
        res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=3, files=(good, bad))
        self.assertEqual([(n, rc) for n, rc, _, _ in res],
                         [("test_a.py", 0), ("test_b.py", 1), ("test_c.py", 0), (good, 0), (bad, 1)])
        self.assertRegex(res[3][2], r"Ran [1-9]")
        self.assertIn("ValueError: boom", res[4][2])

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
        """T2_SELFTEST_JOBS, else spare_cpus(); at least one, never more than the CPUs."""
        with mock.patch.dict(os.environ):
            os.environ.pop("T2_SELFTEST_JOBS", None)
            self.assertEqual(t2.selftest_jobs(), t2.spare_cpus())
            for said, want in (("junk", t2.spare_cpus()), ("3", min(3, os.cpu_count())), ("9999", os.cpu_count()),
                               ("0", 1), ("-3", 1)):
                os.environ["T2_SELFTEST_JOBS"] = said
                self.assertEqual(t2.selftest_jobs(), want, said)
            self.assertEqual([t2.selftest_jobs(n) for n in (1, -3, 9999)], [1, 1, os.cpu_count()])   # what a caller asks for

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
        self.assertIn("with ThreadPoolExecutor(max(1, min(jobs, len(steps)))) as ex:", body)
        self.assertNotIn("    for name, cmd in steps:\n", body)

    def test_each_file_is_told_as_it_ends(self):
        """ENDED gets each file's result as it ends, in the order they end; UNIT_FIRST's start first."""
        with open(os.path.join(self.d, "test_d.py"), "w") as f:   # the longest name on the list, a tiny file
            f.write("import unittest\nclass T(unittest.TestCase):\n    def test_t(self):\n        pass\n")
        told = []
        with mock.patch.object(t2, "UNIT_FIRST", ("test_d.py", "test_gone.py")):
            res = t2.unit_tests(sys.executable, dict(os.environ), tests=self.d, jobs=1, serial=("test_a",),
                                ended=lambda *r: told.append(r))
        self.assertEqual((told[0][0], told[-1][0]), ("test_d.py", "test_a.py (alone: test_a)"))
        self.assertEqual(sorted(told), sorted(res))
        self.assertTrue(all("\nCPU " in r[2] for r in told), told)

    def test_a_term_says_what_still_ran(self):
        """`t2 self-test` over this test's own files, one of them hanging, sent a TERM."""
        flag = os.path.join(self.d, "hangs")
        with open(os.path.join(self.d, "test_slow.py"), "w") as f:
            f.write("import subprocess, unittest\nclass T(unittest.TestCase):\n    def test_t(self):\n"
                    f"        open({flag!r}, 'w').close()\n        subprocess.run(['sleep', '120'])\n")
        code = ("import sys\nsys.path.insert(0, %r)\nfrom test_selftest import t2\n"
                "t2.UNIT_DIRS, t2.UNIT_SERIAL, t2.UNIT_FILES = (%r,), ('test_a',), ()\n"
                "sys.exit(t2.cmd_self_test([]))\n" % (TESTS, self.d))
        env = dict(os.environ, T2_SELFTEST_JOBS="2", TMPDIR=self.d)
        log = flag + ".log"

        def said():
            with open(log) as f:
                return f.read()
        with open(log, "w") as f:
            p = subprocess.Popen([sys.executable, "-B", "-c", code], env=env, stdout=f, stderr=subprocess.STDOUT,
                                 start_new_session=True)

        def end():     # (the hanging test's sleep, which a TERM to t2 alone leaves)
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except OSError:
                pass
        self.addCleanup(end)
        while not (os.path.exists(flag) and "test_b.py" in said() and "test_c.py" in said()):
            self.assertIsNone(p.poll(), said())
            time.sleep(0.05)
        p.terminate()
        p.wait(60)
        text = said()
        self.assertEqual(p.returncode, 143)
        self.assertRegex(text, r"(?m)^     FAIL +[\d.]+ s \(CPU [\d.]+ s\) test_b\.py: exit 1$")
        self.assertIn("ValueError: boom", text)     # a failure's output, said before the stop
        self.assertRegex(text, r"(?m)^     ok   +[\d.]+ s \(CPU [\d.]+ s\) test_c\.py$")
        self.assertRegex(text, r"(?m)^FAIL unit tests: stopped after [\d.]+ s; still running: test_slow\.py \(\d+ s\)$")
        self.assertNotIn("test_a.py", text)         # nothing more started
        self.assertEqual([n for n in os.listdir(self.d) if n.startswith("t2-selftest-")], [])

    def hanging(self, n):
        """A dir of N test files of its own, each marking that it started (started-I), then
        hanging."""
        d = tempfile.mkdtemp(prefix="t2-selftest-test-hang-")
        self.addCleanup(shutil.rmtree, d, True)
        for i in range(n):
            with open(os.path.join(d, f"test_h{i}.py"), "w") as f:
                f.write("import os, subprocess, unittest\nclass T(unittest.TestCase):\n    def test_t(self):\n"
                        f"        open(os.path.join({d!r}, 'started-{i}'), 'w').close()\n"
                        "        subprocess.run(['sleep', '120'])\n")
        return d

    @staticmethod
    def started(d):
        return sorted(n for n in os.listdir(d) if n.startswith("started-"))

    def self_test(self, d, jobs, call, started, serial=()):
        """t2's CALL (code: cmd_self_test's or dispatch's) over D's test files alone, JOBS at once,
        SERIAL its UNIT_SERIAL, in a process group of its own, once STARTED of them have: its
        Popen, and what it has said so far.  Its SIGINT is Python's (a Ctrl-C is a
        KeyboardInterrupt), whatever this test inherited (a SIGINT ignored under `nohup ... &`)."""
        code = ("import signal, sys\nsignal.signal(signal.SIGINT, signal.default_int_handler)\n"
                "sys.path.insert(0, %r)\nfrom test_selftest import t2\n"
                "t2.UNIT_DIRS, t2.UNIT_SERIAL, t2.UNIT_FILES = (%r,), %r, ()\n"
                "sys.exit(t2.%s)\n" % (TESTS, d, tuple(serial), call))
        log = os.path.join(d, "said.log")
        with open(log, "w") as f:
            p = subprocess.Popen([sys.executable, "-B", "-c", code], env=dict(os.environ, T2_SELFTEST_JOBS=str(jobs), TMPDIR=d),
                                 stdout=f, stderr=subprocess.STDOUT, start_new_session=True)

        def end():     # (whatever is left of the group)
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except OSError:
                pass
        self.addCleanup(end)

        def said():
            with open(log) as f:
                return f.read()
        while len(self.started(d)) < started:
            self.assertIsNone(p.poll(), said())
            time.sleep(0.05)
        return p, said

    def test_a_ctrl_c_stops_it(self):
        """A Ctrl-C (a SIGINT to the terminal's process group) while the pool runs: the files
        still queued never start, and t2 ends at once, 130 (b31ae1ca8's pool waited for them
        all, where ex.map had cancelled them)."""
        d = self.hanging(4)
        p, said = self.self_test(d, 2, "dispatch(['self-test'])", 2)
        os.killpg(p.pid, signal.SIGINT)
        p.wait(30)
        self.assertEqual(p.returncode, 130, said())
        self.assertIn("interrupted", said())
        self.assertEqual(len(self.started(d)), 2, said())
        self.assertEqual([n for n in os.listdir(d) if n.startswith("t2-selftest-")], [])

    def test_a_ctrl_c_ends_a_file_run_alone(self):
        """A SIGINT to t2 alone (kill -INT PID) while a UNIT_SERIAL entry runs alone, on its main
        thread: the file ends with t2 (as subprocess.run's did before b31ae1ca8), not left
        running on its own."""
        d = tempfile.mkdtemp(prefix="t2-selftest-test-alone-")
        self.addCleanup(shutil.rmtree, d, True)
        with open(os.path.join(d, "test_s.py"), "w") as f:
            f.write("import os, subprocess, unittest\n"
                    "class Q(unittest.TestCase):\n    def test_q(self):\n        pass\n"
                    "class T(unittest.TestCase):\n    def test_t(self):\n"
                    f"        n = os.path.join({d!r}, 'started-0')\n"
                    "        with open(n + '.new', 'w') as f:\n            f.write(str(os.getpid()))\n"
                    "        os.rename(n + '.new', n)\n"
                    "        subprocess.run(['sleep', '120'])\n")
        p, said = self.self_test(d, 1, "dispatch(['self-test'])", 1, serial=("test_s.T",))
        with open(os.path.join(d, "started-0")) as f:
            pid = int(f.read())
        os.kill(p.pid, signal.SIGINT)
        p.wait(30)
        self.assertEqual(p.returncode, 130, said())
        for _ in range(200):     # (once t2 is gone, its killed child is reaped)
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                break
            time.sleep(0.05)
        else:
            self.fail(f"the file run alone (pid {pid}) outlived t2:\n{said()}")

    def test_an_error_in_a_files_run_stops_the_pool(self):
        """An error in t2's own part of a file's run (here ENDED's, as a print to a closed stdout
        raises): nothing more starts, and the error goes on up."""
        d = tempfile.mkdtemp(prefix="t2-selftest-test-err-")
        self.addCleanup(shutil.rmtree, d, True)
        for i in range(4):
            with open(os.path.join(d, f"test_w{i}.py"), "w") as f:
                f.write("import os, time, unittest\nclass T(unittest.TestCase):\n    def test_t(self):\n"
                        f"        open(os.path.join({d!r}, 'started-{i}'), 'w').close()\n        time.sleep(3)\n")

        def ended(*r):
            raise BrokenPipeError("stdout")
        with self.assertRaises(BrokenPipeError):
            t2.unit_tests(sys.executable, dict(os.environ), tests=d, jobs=1, ended=ended)
        # The first, and at most the one its worker took up next (stopped by a TERM).
        self.assertLessEqual(len(self.started(d)), 2, self.started(d))

    def test_a_term_to_its_group_says_what_still_ran(self):
        """The gate's limit TERMs t2's whole process group (hostjob.HostIO.local), so the files
        die as t2 gets its own TERM: the row still names every file that was running, and none
        is told as a FAIL of its own (exit -15)."""
        n = min(6, os.cpu_count() or 1)
        d = self.hanging(n)
        p, said = self.self_test(d, n, "cmd_self_test([])", n)
        os.killpg(p.pid, signal.SIGTERM)
        p.wait(60)
        text = said()
        self.assertEqual(p.returncode, 143, text)
        m = re.search(r"(?m)^FAIL unit tests: stopped after [\d.]+ s; still running: (.*)$", text)
        self.assertIsNotNone(m, text)
        self.assertEqual(sorted(re.findall(r"(test_h\d\.py) \(\d+ s\)", m.group(1))),
                         [f"test_h{i}.py" for i in range(n)], text)
        self.assertNotIn("exit -15", text)

    def test_the_gates_limit_keeps_the_output(self):
        """hostjob.HostIO.local, which runs it for gate:selftest: past its limit rc 124 and all it
        had said, what it says on the TERM too; the row's reason names what still ran."""
        still = "FAIL unit tests: stopped after 2700.0 s; still running: test_slow.py (2600 s)"
        rc, text = gate.HostIO().local(
            ["/bin/sh", "-c", f"trap 'echo \"{still}\"; echo self-test: FAILED; exit 143' TERM\n"
             "head -c 5000 /dev/zero | tr '\\0' x; echo; echo said; echo oops >&2; sleep 60 & wait"], timeout=3)
        self.assertEqual((rc, text.splitlines()), (124, ["timed out after 3 s", "x" * 5000, "said", still,
                                                         "self-test: FAILED", "oops"]))
        o = gate.selftest_outcome({"t2-self-test": (rc, text), "drive-self-test": (0, "ok")})
        self.assertEqual((o.verdict, o.needs), ("FAIL", {"t2-self-test": "FAIL", "drive-self-test": "PASS"}))
        self.assertIn("exit 124: " + still, str(vars(o)))

    def test_signals_at_their_defaults_whatever_t2_inherited(self):
        """A t2 started as `nohup t2 ... &` from a script inherits SIGHUP, SIGINT and SIGQUIT
        ignored, and an ignored signal stays ignored across exec, so a test's child script
        (bash cannot even trap one ignored on entry) never saw the signal its test sent, and
        the test timed out (test_bs1_mageia's and test_bs1_pclinuxos's Stopped.test_signals,
        test_img_round_run's hup, OG4 2026-12-04).  Each test file's process starts with them
        at their defaults, so its children do too."""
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
