"""gate:selftest's row (script audit issue 21): the failing tests and steps by name, the skips and
the unusual ones by reason, the controller that ran it; and its key, which holds the controller's
platform, so that one controller's PASS or FAIL is no other's."""

import glob
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from types import SimpleNamespace
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

import world  # noqa: E402
from t2lib import gate, keys, ledger, mac_ledger_file  # noqa: E402
from t2lib import gate_judge_selftest as sj  # noqa: E402
import test_gate as tg  # noqa: E402 - its fakes
import test_selftest  # noqa: E402 - t2, loaded

t2 = test_selftest.t2
CELL = "gate:selftest"

FILES = {
    "test_bad.py": '''import os, unittest
class T(unittest.TestCase):
    def test_fails(self):
        self.assertEqual(1, 2)
    def test_errs(self):
        raise ValueError("boom")
    def test_subs(self):
        for n in range(3):
            with self.subTest(n=n):
                self.assertEqual(n, 1)
    @unittest.expectedFailure
    def test_works_again(self):
        pass
class U(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        raise OSError("no room")
    def test_never(self):
        pass
''',
    "test_dies.py": '''import os, unittest
class T(unittest.TestCase):
    def test_dies(self):
        os._exit(9)
''',
    "test_gone.py": "import no_such_module\n",
    "test_ok.py": '''import os, sys, unittest
class T(unittest.TestCase):
    def test_a_runs_children(self):
        self.assertNotIn("T2_SELFTEST_TESTS", os.environ)
        pid = os.fork()
        if pid == 0:
            sys.exit(0)         # (its exit writes no record of its own)
        os.waitpid(pid, 0)
    @unittest.skip("needs flock and bash 4")
    def test_b(self):
        pass
    @unittest.skip("no zstd")
    def test_c(self):
        pass
    def test_d(self):
        self.skipTest("no zstd")
''',
}


def setUpModule():
    tg.setUpModule()


def tearDownModule():
    tg.tearDownModule()


class Record(unittest.TestCase):
    """What t2's unit runner writes for T2_SELFTEST_TESTS, and what the row makes of it."""

    @classmethod
    def setUpClass(cls):
        d = tempfile.mkdtemp(prefix="t2-selftest-row-")
        cls.addClassCleanup(shutil.rmtree, d, True)
        for n, body in FILES.items():
            with open(os.path.join(d, n), "w", encoding="utf-8") as f:
                f.write(body)
        to = os.path.join(d, "tests.jsonl")
        cls.res = t2.unit_tests(sys.executable, dict(os.environ, T2_SELFTEST_TESTS=to), tests=d, jobs=2, serial=("test_ok.T.test_d",))
        with open(to, encoding="utf-8") as f:
            cls.text = f.read()
        cls.recs = sj.records(cls.text)

    def test_a_line_per_file_that_told_its_results(self):
        self.assertEqual([(n, rc) for n, rc, _, _ in self.res],
                         [("test_bad.py", 1), ("test_dies.py", 9), ("test_gone.py", 1), ("test_ok.py", 0), ("test_ok.py (alone: test_ok.T.test_d)", 0)])
        by = {(r["file"], r["mode"]): r for r in self.recs}
        self.assertEqual((len(self.recs), sorted(by)), (4, [("test_bad.py", "pool"), ("test_gone.py", "pool"), ("test_ok.py", "alone"), ("test_ok.py", "pool")]))
        self.assertEqual((by["test_ok.py", "pool"]["run"], by["test_ok.py", "pool"]["skipped"]), (3, {"needs flock and bash 4": 1, "no zstd": 1}))
        self.assertEqual(by["test_ok.py", "alone"]["skipped"], {"no zstd": 1})
        self.assertEqual(sj.cut_off(self.text, time.time()), "5 of 5 test files done; the steps after them weren't; died: test_dies.py (exit 9)")

    def test_the_failures_by_name(self):
        self.assertEqual(sorted(sj.failed_tests(self.recs)), [
            "ERROR: setUpClass (test_bad.U)", "ERROR: test_bad.T.test_errs", "ERROR: unittest.loader._FailedTest.test_gone",
            "FAIL: test_bad.T.test_fails", "FAIL: test_bad.T.test_subs (n=0) and 1 more of its subtests",
            "UNEXPECTED SUCCESS: test_bad.T.test_works_again"])

    def test_no_variable_no_record(self):
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "test_ok.py"), "w", encoding="utf-8") as f:
                f.write(FILES["test_ok.py"])
            env = {k: v for k, v in os.environ.items() if k != "T2_SELFTEST_TESTS"}
            self.assertEqual([r[1] for r in t2.unit_tests(sys.executable, env, tests=d)], [0])
            self.assertEqual(os.listdir(d), ["test_ok.py"])


class CutOff(unittest.TestCase):
    """A self-test that is stopped at its limit: its log and its row say which test files it waited for,
    and which had died."""

    # t2's own self-test over five test files, two at once, the biggest first: one is done, one dies, one leaves a
    # child that holds its output, one hangs and one waits for its turn.
    REAL = {
        "testvm/test2/t2": f"""import os, signal, sys, time
sys.path[:0] = [{HERE!r}]
import test_selftest
t2, record = test_selftest.t2, os.environ["T2_SELFTEST_TESTS"]
#LATE
t2.CHECKOUT, t2.UNIT_DIRS, t2.UNIT_SERIAL, t2.UNIT_FILES = os.getcwd(), (os.path.join(os.getcwd(), "tests"),), (), ()
os.environ["T2_SELFTEST_JOBS"] = "2"
sys.exit(t2.cmd_self_test([]))
""",
        "tests/test_0_done.py": "import unittest\nclass T(unittest.TestCase):\n    def test_a(self):\n        pass\n" + "#" * 5000,
        "tests/test_1_dies.py": """import os, time, unittest
class T(unittest.TestCase):
    def test_dies(self):
        while not os.path.exists("the second has begun"):
            time.sleep(0.02)
        os._exit(9)
""" + "#" * 4000,
        "tests/test_2_left.py": """import subprocess, unittest
class T(unittest.TestCase):
    def test_leaves_a_child(self):
        subprocess.Popen(["sleep", "600"])
        open("the second has begun", "w").close()
""" + "#" * 3000,
        "tests/test_3_hangs.py": """import time, unittest
class T(unittest.TestCase):
    def test_hangs(self):
        time.sleep(600)
""" + "#" * 2000,
        "tests/test_4_waits.py": "import unittest\nclass T(unittest.TestCase):\n    def test_a(self):\n        pass\n"}
    # A t2 that takes the limit's TERM as badly as it can, in #LATE's place: its own handler never comes to it (t2's
    # stop()), the TERM ends the files first, and t2 lives to tell of all five.
    LATE = """def term(*_):
    while open(record).read().count('"exit"') < 5:
        time.sleep(0.02)
    os._exit(1)
signal.signal(signal.SIGTERM, term)
own = signal.signal
signal.signal = lambda s, h: None if s == signal.SIGTERM else own(s, h)
"""

    def cut_off(self, t2_):
        """gate.run_selftest and HostIO.local with their real processes, T2_ for t2, but the limit comes when the
        record says that the files are where this test wants them, and the gate's clock is then put to it: nothing
        here is a matter of how busy the machine is.  (the row's fails, the log, {file: exit} of the record)"""
        top = tempfile.mkdtemp(prefix="t2-selftest-cut-")
        self.addCleanup(shutil.rmtree, top, True)
        for p, body in dict(self.REAL, **{"testvm/test2/t2": t2_}).items():
            world.write(top, p, body)
        clock, ahead, record = time.monotonic, [0], []
        asked = [clock()]

        def monotonic():
            asked.append(clock() + ahead[0])
            return asked[-1]

        def lines():
            with open(record[0], encoding="utf-8") as f:
                return f.read().splitlines()

        class Popen(subprocess.Popen):
            def communicate(self, input=None, timeout=None):
                if timeout != gate.SELFTEST_S:      # (after the TERM, local's minute till a KILL)
                    return super().communicate(input, 300)
                # how many files, the first's start, results and exit, the second's start and exit, the third's start
                # and results, the fourth's start
                while len(lines()) < 9 and self.poll() is None and clock() < asked[-1] + 300:
                    time.sleep(0.02)
                ahead[0] = asked[-1] + timeout - clock()
                raise subprocess.TimeoutExpired(self.args, timeout)

        class IO(gate.HostIO):
            def local(self, argv, cwd=None, env=None, timeout=None):
                if argv[-1] != "self-test":
                    return 0, "self-test: all ok\n"
                record.append(env["T2_SELFTEST_TESTS"])
                with mock.patch.object(subprocess, "Popen", Popen):
                    return super().local(argv, cwd=cwd, env=env, timeout=timeout)
        env, _ = tg.env_with(IO(), [CELL])
        env.checkout = top
        with mock.patch.object(gate, "time", mock.Mock(wraps=time, monotonic=monotonic)):
            o = gate.run_selftest(env, 1)
        want = (rf"timed out after {gate.SELFTEST_S} s; 2 of 5 test files done; waited for test_2_left\.py \(\d+ s; results in, not gone\), "
                r"test_3_hangs\.py \(\d+ s\); died: test_1_dies\.py \(exit 9\)")
        self.assertEqual(o.verdict, "FAIL")
        self.assertRegex(o.fails[0], rf"^t2-self-test: exit 124: {want} \| ")
        with open(os.path.join(o.logs[len("mac:"):], "t2-self-test.log"), encoding="utf-8") as f:
            log = f.read()
        self.assertRegex(log, rf"^exit 124\n{want}\n")
        # t2 has said of each file as it ended how it did
        self.assertRegex(log, r"(?m)^     ok .* test_0_done\.py$")
        self.assertRegex(log, r"(?m)^     FAIL .* test_1_dies\.py: exit 9$")
        return o.fails, log, {r["file"]: r["exit"] for r in map(json.loads, lines()) if "exit" in r}

    def test_the_real_thing(self):
        """t2 stops the unit tests itself at the TERM, and says which files still ran."""
        fails, log, exits = self.cut_off(self.REAL["testvm/test2/t2"])
        self.assertRegex(fails[0], r" \| self-test: FAILED$")
        self.assertEqual(fails[1:], ["test_1_dies.py: exit 9, no test named"])
        self.assertRegex(log, r"(?m)^FAIL unit tests: stopped after [\d.]+ s; still running: .*test_3_hangs\.py \(\d+ s\)")
        # what it stops itself, it writes no exit of: the TERM may end the child that holds test_2_left.py's output,
        # and the last file start in its place, a moment before t2 has it (the row is the same)
        self.assertIn(exits.pop("test_2_left.py", None), (None, 0))
        self.assertIn(exits.pop("test_4_waits.py", None), (None, 0))
        self.assertEqual(exits, {"test_0_done.py": 0, "test_1_dies.py": 9})

    def test_the_real_thing_told_late(self):
        """The row goes by the record as it stood at the limit, whatever t2 has told of since."""
        fails, _, exits = self.cut_off(self.REAL["testvm/test2/t2"].replace("#LATE\n", self.LATE))
        self.assertIn("test_1_dies.py: exit 9, no test named", fails[1:])
        # its results are in before its Python has shut down: the TERM may still find it (the row is the same)
        self.assertIn(exits.pop("test_2_left.py"), (0, -signal.SIGTERM))
        self.assertEqual(exits, {"test_0_done.py": 0, "test_1_dies.py": 9, "test_3_hangs.py": -signal.SIGTERM, "test_4_waits.py": 0})

    def test_every_state(self):
        for lines, want in (({}, sj.WAITS),
                            ({"started": 100}, sj.RUNS),
                            ({"started": 100, "results": True}, sj.LEFT),
                            ({"started": 100, "results": True, "exit": 0}, sj.ENDED),
                            ({"started": 100, "results": True, "exit": 1}, sj.ENDED),
                            ({"started": 100, "results": True, "exit": -11}, sj.DIED),      # (as Python shut down)
                            ({"started": 100, "exit": -15}, sj.DIED),
                            ({"started": 100, "exit": 1}, sj.DIED),
                            ({"started": 100, "exit": 0}, sj.DIED),
                            ({"exit": 1}, sj.DIED)):                                        # (before its runner began)
            with self.subTest(lines=lines):
                self.assertEqual(sj.state(**lines), want)

    @staticmethod
    def record(of, *files):
        """A record of OF files, and of FILES: (name, when it started, when its results came, its exit, when)."""
        out = [{"files": of, "at": 90}]
        for name, started, results, rc, gone in files:
            k = {"dir": "/t", "file": name.partition(" ")[0], "mode": "alone" if " " in name else "pool"}
            out += [dict(k, started=started, at=started)] if started else []
            out += [dict(k, run=1, failures=[], skipped={}, at=results)] if results else []
            out += [dict(k, exit=rc, at=gone)] if gone else []
        return out

    @staticmethod
    def said(recs, limit=200):
        return sj.cut_off("".join(json.dumps(r) + "\n" for r in recs) + '{"torn', limit)

    def test_the_words(self):
        """Every state, and mixtures of them, in a self-test that got its TERM at 200."""
        ok, ok2 = ("test_ok.py", 100, 110, 0, 110.1), ("test_ok2.py", 100, 111, 1, 111.1)
        dead, crash = ("test_dead.py", 100, None, -9, 120), ("test_crash.py", 101, 130, -11, 130.1)
        hangs, late, left = ("test_hangs.py", 100.1, None, None, None), ("test_late.py", 160, None, None, None), ("test_left.py", 120, 125, None, None)
        steps = "the steps after them weren't"
        for of, files, want in (
                (4, [], "0 of 4 test files done; none was running"),
                (4, [ok, ok2], "2 of 4 test files done; none was running"),
                (4, [ok, late, hangs], "1 of 4 test files done; waited for test_hangs.py (100 s), test_late.py (40 s)"),
                (3, [ok, ok2, ("test_ok.py alone", 170, None, None, None)], "2 of 3 test files done; waited for test_ok.py (alone) (30 s)"),
                (2, [ok, ok2], f"2 of 2 test files done; {steps}"),
                (2, [ok, left], "1 of 2 test files done; waited for test_left.py (80 s; results in, not gone)"),
                (4, [ok, late, left, hangs], "1 of 4 test files done; waited for test_hangs.py (100 s), test_left.py (80 s; results in, not gone), test_late.py (40 s)"),
                (3, [ok, dead, ok2], f"3 of 3 test files done; {steps}; died: test_dead.py (exit -9)"),
                (3, [ok, dead, crash], f"3 of 3 test files done; {steps}; died: test_dead.py (exit -9), test_crash.py (exit -11)"),
                (3, [dead, ok], "2 of 3 test files done; none was running; died: test_dead.py (exit -9)"),
                (4, [ok, dead, hangs], "2 of 4 test files done; waited for test_hangs.py (100 s); died: test_dead.py (exit -9)"),
                (3, [dead, left, hangs], "1 of 3 test files done; waited for test_hangs.py (100 s), test_left.py (80 s; results in, not gone); died: test_dead.py (exit -9)"),
                # a TERM long before the limit isn't the limit's; what the limit's does comes at it or later
                (2, [ok, ("test_dead.py", 100, None, -15, 150)], f"2 of 2 test files done; {steps}; died: test_dead.py (exit -15)"),
                (2, [ok, hangs[:3] + (-15, 200)], "1 of 2 test files done; waited for test_hangs.py (100 s)"),
                (3, [ok, hangs[:3] + (-15, 200.01), ("test_next.py", 200.02, 200.3, 0, 200.4)], "1 of 3 test files done; waited for test_hangs.py (100 s)"),
                (2, [ok, left[:3] + (0, 200.01)], "1 of 2 test files done; waited for test_left.py (80 s; results in, not gone)"),
                (2, [dead, ("test_catches.py", 150, 200.5, 1, 200.6)], "1 of 2 test files done; waited for test_catches.py (50 s); died: test_dead.py (exit -9)")):
            with self.subTest(files=files):
                self.assertEqual(self.said(self.record(of, *files)), want)
        self.assertEqual(self.said([]), "0 of ? test files done; none was running")

    def test_a_record_without_times(self):
        """An older t2's, whose every line counts; and records() has the results alone, of either."""
        recs = self.record(3, ("test_ok.py", 100, 110, 0, 110.1), ("test_dead.py", 100, None, -9, 120), ("test_hangs.py", 150, None, None, None))
        old = [{k: v for k, v in r.items() if k != "at"} for r in recs]
        for r in (recs, old):
            self.assertEqual(self.said(r), "2 of 3 test files done; waited for test_hangs.py (50 s); died: test_dead.py (exit -9)")
            self.assertEqual(sj.records("".join(json.dumps(x) + "\n" for x in r)), [r[2]])

    def test_the_row_has_room_for_both(self):
        """However many files run and died, a fail has the longest waited for and the first dead by name: with the
        longest names there are, too."""
        names = sorted({os.path.basename(p) for d in t2.UNIT_DIRS for p in glob.glob(os.path.join(d, "test_*.py"))}, key=lambda n: (-len(n), n))
        for n_run, n_dead in ((1, 1), (3, 1), (16, 1), (16, 12), (1, 12), (0, 12), (16, 0)):
            for left in (None, 5000):
                run, dead = names[1:1 + n_run], names[20:20 + n_dead]
                recs = self.record(len(names), *[(n, 1 + i, left, None, None) for i, n in enumerate(run)], *[(n, 1, None, -15, 99) for n in dead])
                res = {"t2-self-test": (124, f"timed out after {gate.SELFTEST_S} s; {self.said(recs, gate.SELFTEST_S)}\n")}
                o = sj.tell(gate.selftest_outcome(res), res, [], "Darwin")
                with self.subTest(run=n_run, dead=n_dead, left=left):
                    self.assertEqual(len(o.fails), 1)
                    self.assertLessEqual(len(o.fails[0]), 200)
                    said, _, died = o.fails[0].partition("; died: ")
                    self.assertRegex(said, r"waited for " + re.escape(run[0]) if run else "none was running")
                    self.assertTrue(died.startswith(dead[0]) if dead else not died, o.fails[0])
        self.assertRegex(self.said(self.record(300, *[(f"test_{n:02}.py", 100 + n, None, None, None) for n in range(16)], ("test_dead.py", 100, None, -9, 120))),
                         r"^1 of 300 test files done; waited for test_00\.py \(100 s\), test_01\.py \(99 s\).* and \d+ more; died: test_dead\.py \(exit -9\)$")

    def test_in_the_steps_after_the_unit_tests(self):
        """t2 has said by then that the unit tests are OK: the row doesn't read as if all went well."""
        said = "ok   unit tests (tests/test_*.py) (3.1 s, 2 at once): OK\n     longest: test_ok.py 2 s, test_ok2.py 1 s\n"

        class IO(tg.FakeIO):
            def local(self, argv, cwd=None, env=None, timeout=None):
                if argv[-1] != "self-test":
                    return 0, "self-test: all ok\n"
                now = time.time()
                recs = CutOff.record(2, ("test_ok.py", now - 9, now - 8, 0, now - 8), ("test_ok2.py", now - 7, now - 6, 0, now - 6))
                with open(env["T2_SELFTEST_TESTS"], "a", encoding="utf-8") as f:
                    f.write("".join(json.dumps(r) + "\n" for r in recs))
                return 124, f"timed out after {timeout} s\n{said}"
        with tempfile.TemporaryDirectory() as d:
            world.write(d, "testvm/test2/t2", "")
            res = gate.selftest_results(d, os.path.join(d, "out"), IO())
        want = f"timed out after {gate.SELFTEST_S} s; 2 of 2 test files done; the steps after them weren't"
        self.assertEqual(res["t2-self-test"], (124, f"{want}\n{said}"))
        self.assertEqual(sj.tell(gate.selftest_outcome(res), res, [], "Darwin").fails,
                         [f"t2-self-test: exit 124: {want} | longest: test_ok.py 2 s, test_ok2.py 1 s"])


class Tell(unittest.TestCase):
    """The row's fails, extra.selftest and note, from the record and the self-tests' output."""

    RECS = [{"file": "test_batch_e2e.py", "mode": "pool", "run": 12, "failures": ["test_batch_e2e.E2E.test_term"], "errors": [], "skipped": {}},
            {"file": "test_plan.py", "mode": "alone", "run": 2, "failures": ["test_plan.Performance.test_rows"], "skipped": {}},
            {"file": "test_img.py", "mode": "pool", "run": 90, "failures": [], "skipped": {"needs flock and bash 4": 21, "needs bash": 2, "OG2_CARGO=1: real cargo builds": 7}}]
    STEPS = """FAIL leakscan (a) over tests/fixtures (host names allowed) (0.1 s): leakscan.py: 4 finding(s) in 193 file(s), 1 host string(s)
     testvm/test2/tests/fixtures/x: 1: ip
ok   classes.json
self-test: FAILED
"""
    NOW = """FAIL unit tests (tests/test_*.py, testvm/og2/tests/test_*.py) (940.2 s): FAILED (failures=2, errors=1, skipped=30)
     test_batch_e2e.py: exit 1
     FAIL: test_term (test_batch_e2e.E2E.test_term)
     FAILED (failures=1)
     testvm/og2/tests/test_og2_dies.py: exit -9
     .....
     test_plan.py (alone: test_plan.Performance): exit 1
     FAIL: test_rows (test_plan.Performance.test_rows)
""" + STEPS
    # each file as it ends (origin/og2/20261223)
    THEN = """     the unit tests' files, 8 at once, each as it ends
     ok       1.2 s (CPU 0.9 s) test_img.py
     FAIL    63.4 s (CPU 9.1 s) test_batch_e2e.py: exit 1
       FAIL: test_term (test_batch_e2e.E2E.test_term)
     FAIL     4.4 s testvm/og2/tests/test_og2_dies.py: exit -9
       .....
     FAIL     6.0 s (CPU 5.9 s) test_plan.py (alone: test_plan.Performance): exit 1
FAIL unit tests (tests/test_*.py, testvm/og2/tests/test_*.py) (940.2 s): FAILED (failures=2, errors=1, skipped=30)
     test_batch_e2e.py: exit 1 (its output is above)
     testvm/og2/tests/test_og2_dies.py: exit -9 (its output is above)
     test_plan.py (alone: test_plan.Performance): exit 1 (its output is above)
""" + STEPS

    def tell(self, *results, recs=RECS, system="Darwin"):
        res = dict(zip(("t2-self-test", "drive-self-test"), results))
        return sj.tell(gate.selftest_outcome(res), res, recs, system)

    def test_the_failed_tests_files_and_steps(self):
        want = ["FAIL: test_batch_e2e.E2E.test_term", "FAIL: test_plan.Performance.test_rows",
                "testvm/og2/tests/test_og2_dies.py: exit -9, no test named",
                "leakscan (a) over tests/fixtures (host names allowed): leakscan.py: 4 finding(s) in 193 file(s), 1 host string(s)",
                "README.md estimates for 76 guests"]
        for text in (self.NOW, self.THEN):
            o = self.tell((1, text), (1, "ok   queue\nFAIL README.md estimates for 76 guests\nself-test: FAILED\n"))
            self.assertEqual((o.verdict, o.fails), ("FAIL", want))
        self.assertEqual(o.needs, {"t2-self-test": "FAIL", "drive-self-test": "FAIL"})

    def test_a_file_of_no_tests_dir_is_named(self):
        """t2's UNIT_FILES (judge-test.py), by its path."""
        fail = "     FAIL    12.0 s testvm/holttest1d/judge-test.py: exit 1\n"
        o = self.tell((1, self.THEN.replace("FAIL unit tests", fail + "FAIL unit tests", 1)), (0, "self-test: all ok\n"))
        self.assertIn("testvm/holttest1d/judge-test.py: exit 1, no test named", o.fails)

    def test_a_run_cut_off_says_so_and_what_had_failed(self):
        o = self.tell((124, "     FAIL    63.4 s test_batch_e2e.py: exit 1\n"), (0, "self-test: all ok\n"))
        self.assertEqual(len(o.fails), 3)
        self.assertRegex(o.fails[0], "^t2-self-test: exit 124: ")
        self.assertEqual(o.fails[1:], ["FAIL: test_batch_e2e.E2E.test_term", "FAIL: test_plan.Performance.test_rows"])
        # nothing named: the output's end, as before; and a self-test that isn't there
        o = self.tell((1, "Traceback\nImportError: x\n"), (None, "no drive.py"), recs=[])
        self.assertEqual(o.fails, ["t2-self-test: exit 1: Traceback | ImportError: x", "drive-self-test: not run: no drive.py"])

    def test_more_failures_than_a_row_holds(self):
        recs = [{"file": "test_x.py", "mode": "pool", "run": 30, "failures": [f"test_x.C.test_{n:02}" for n in range(30)], "skipped": {}}]
        o = self.tell((1, "     test_x.py: exit 1\n"), (0, ""), recs=recs)
        self.assertEqual((len(o.fails), o.fails[0], o.fails[-2:]),
                         (20, "FAIL: test_x.C.test_00", ["FAIL: test_x.C.test_18", "and 11 more: extra.selftest.fails"]))
        self.assertEqual((len(o.extra["selftest"]["fails"]), o.extra["selftest"]["fails"][-1]), (30, "FAIL: test_x.C.test_29"))

    def test_the_skips(self):
        """Counted; one that the platform doesn't explain is named, in the row's note too."""
        o = self.tell((0, "self-test: all ok\n"), (0, "self-test: all ok\n"))
        self.assertEqual(o.verdict, "PASS")
        self.assertEqual(o.extra["selftest"], {"tests": 104, "skipped": 30, "unusual": {"needs bash": 2}})
        self.assertEqual(o.note, "unusual skips: 2 tests: needs bash (2)")
        o = self.tell((0, ""), (0, ""), system="Linux")
        self.assertEqual(o.extra["selftest"]["unusual"], {"needs flock and bash 4": 21, "needs bash": 2})
        o = self.tell((0, ""), (0, ""), recs=self.RECS[:2])
        self.assertEqual((o.extra["selftest"], o.note), ({"tests": 14, "skipped": 0}, None))


class Row(unittest.TestCase):
    """run_selftest's ledger row, and its line in the log and the report."""

    def test_the_real_tests_reasons(self):
        """As the Mac's run of 23 December had them: what a Mac hasn't is expected, not what it could have."""
        odd = lambda system, *why: list(sj.unusual_skips([{"skipped": dict.fromkeys(why, 1)}], system))
        self.assertEqual(odd("Darwin", "no realpath -m (GNU coreutils) here", "no whiteout can be made here", "haiku refreshes now",
                             "FreeBSD has no /run fallback", "needs sgdisk, dosfstools, mtools and e2fsprogs (the farm hosts)"), [])
        could = ["first_boot_busy needs GNU stat (-c %Y) (on a Mac, Homebrew's coreutils)", "no bko-rescue built (rescue/target)"]
        self.assertEqual(odd("Darwin", *could), could)
        self.assertEqual(odd("Linux", "no flock here", "FreeBSD has no /run fallback", "an aarch64 machine would build"), ["no flock here"])

    def test_it_names_the_tests_the_skips_and_the_controller(self):
        class IO(tg.FakeIO):
            def local(self, argv, cwd=None, env=None, timeout=None):
                if argv[-1] != "self-test":
                    return 0, "self-test: all ok\n"
                with open(env["T2_SELFTEST_TESTS"], "a", encoding="utf-8") as f:
                    f.write("".join(json.dumps(r) + "\n" for r in Tell.RECS) + '{"torn')
                return 1, Tell.NOW
        env, _ = tg.env_with(IO(), [CELL])
        lines = []
        with mock.patch.object(env, "log", lines.append), mock.patch("platform.system", return_value="Darwin"):
            env.plan_cell(CELL).key = gate.measure(env, "mac", CELL, gate.measure_opts(env, CELL))["key"]
            entry = gate.run_one(env, CELL, lambda a: gate.run_selftest(env, a))
            here = sj.controller()
        rows = [r for r in ledger.read(mac_ledger_file()).rows if r["id"] in entry["rows"]]
        self.assertEqual([r["verdict"] for r in rows], ["FAIL", "FAIL"])
        for r in rows:
            self.assertEqual(r["fails"][:2], ["FAIL: test_batch_e2e.E2E.test_term", "FAIL: test_plan.Performance.test_rows"])
            self.assertEqual(r["extra"]["selftest"], {"tests": 104, "skipped": 30, "unusual": {"needs bash": 2}})
            self.assertEqual(r["host"], "mac")
            self.assertEqual(r["meta"]["controller"], here)
            self.assertEqual(r["inputs"]["host"], {"controller": "ver:" + here["platform"]})
        self.assertTrue(any("attempt 1 FAIL: FAIL: test_batch_e2e.E2E.test_term" in x for x in lines), lines)
        self.assertEqual(entry["reasons"][0], "unusual skips: 2 tests: needs bash (2)")

    def test_a_run_beside_the_children_keeps_its_record(self):
        """early_selftest's results are taken by the gate child: from the same directory."""
        class IO(tg.FakeIO):
            def local(self, argv, cwd=None, env=None, timeout=None):
                if argv[-1] == "self-test":
                    with open(env["T2_SELFTEST_TESTS"], "a", encoding="utf-8") as f:
                        f.write(json.dumps(Tell.RECS[0]) + "\n")
                    return 1, "     test_batch_e2e.py: exit 1\n"
                return 0, "ok"
        with tempfile.TemporaryDirectory() as d:
            for _ in range(2):      # (a directory used before: its old record goes)
                res = gate.selftest_results(tg.REPO, d, IO())
            with open(os.path.join(d, gate.TESTS), encoding="utf-8") as f:
                self.assertEqual(sj.records(f.read()), Tell.RECS[:1])
            self.assertEqual(sorted(os.listdir(d)), [gate.TESTS])
            self.assertEqual(res["t2-self-test"][0], 1)


class TwoControllers(unittest.TestCase):
    """The key has the controller's platform: rows of both in one ledger (merge-controller-state)
    each answer for their own, whichever is newer, and the cell isn't due again on either."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-selftest-row-")
        cls.addClassCleanup(shutil.rmtree, cls.tmp, True)
        cls.w = world.World(cls.tmp)
        p = os.path.join("testvm", "test2", "gate", "layers.json")
        with open(os.path.join(cls.w.repo, p), encoding="utf-8") as f:
            spec = json.load(f)
        with open(os.path.join(tg.REPO, p), encoding="utf-8") as f:
            real = json.load(f)["layers"]["selftest"]
        spec[next(k for k in ("entries", "layers") if k in spec)]["selftest"]["host"] = real["host"]
        cls.w.edit(p, json.dumps(spec), commit=True)

    def on(self, system, rows=()):
        with mock.patch.object(keys, "platform", SimpleNamespace(system=lambda: system, machine=lambda: "arm64")):
            return self.w.plan("GateTest2 plan", rows).cell(CELL)

    def test_each_answers_for_its_own(self):
        mac, linux = self.on("Darwin"), self.on("Linux")
        self.assertNotEqual(mac.key, linux.key)
        theirs = self.w.row(linux, "mac", age_h=3)
        there = self.on("Darwin", [theirs])
        self.assertEqual((there.status, there.rule), ("due", "changed:host"))
        self.assertRegex(" ".join(there.reasons), "controller")
        ours, again = self.w.row(mac, "mac", age_h=2), self.w.row(linux, "mac", age_h=1)
        for rows in ([theirs, ours], [theirs, ours, again], [theirs, ours, self.w.row(linux, "mac", "FAIL", age_h=1)]):
            self.assertEqual(self.on("Darwin", rows).status, "current")
        self.assertEqual(self.on("Linux", rows).status, "due")          # its own FAIL
        self.assertEqual(self.on("Linux", [theirs, ours, again]).status, "current")


if __name__ == "__main__":
    unittest.main()
