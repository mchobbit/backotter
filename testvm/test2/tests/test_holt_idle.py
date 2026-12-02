"""HoltTest2's idle rule (holt.Runner.idle_check, item 5 A2): a queue runner alive with an empty
todo while no runner has had a job for T2_HOLT_IDLE_S has hung, as copland's did on 2026-11-27
(d4aea22); lines left only for other hosts are no hang (a sound runner may wait on them).
Before the rule only QUEUE_TIMEOUT_S (16 h) ended such a wait.

holt.run against test_holt.py's fake hosts, one runner of which stays alive with an empty todo
until its queue's stop is there; and idle_check by itself over a todo, a todo.taken and the done
rows.  Each run is bounded by its polls (BOUND): a wait that would hang fails the test instead.

No host, no VM: python3 -m unittest discover testvm/test2/tests (Python 3.9+).
"""

import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_holt as th  # noqa: E402
from t2lib import holt  # noqa: E402

RUN = "t2h-20261108T0300-abcd"
STOP = f"{holt.QUEUE}/{RUN}/stop"
BOUND = 300          # polls of 60 s (5 h): far past the rule's 30 min, far short of the 16 h cap


def setUpModule():
    th.setUpModule()


def tearDownModule():
    th.tearDownModule()


class Hung(Exception):
    pass


class IdleRemote(th.FakeRemote):
    """test_holt's fake hosts, where the runner on each host of HANG stays alive with nothing to
    run (the copland hang) until its queue's stop is on its host."""

    def __init__(self, outcomes, hang=()):
        super().__init__(outcomes)
        self.hang = set(hang)

    def tick(self):
        super().tick()
        for (host, _pid), p in self.procs.items():
            if (p["kind"] == "queue" and not p["alive"] and host in self.hang
                    and f"{holt.QUEUE}/{p['qrun']}/stop" not in self.files[host]):
                p["alive"] = True


class IdleRun(unittest.TestCase):
    """holt.run with a runner that hangs idle (test_holt.U53HoltRun's plan, setUp and gate)."""
    PC = th.U52Todo.PC
    gate = th.U53HoltRun.gate

    def setUp(self):
        th.U53HoltRun.setUp(self)
        self.t = [0]
        self.polls = 0
        self._env = os.environ.pop("T2_HOLT_IDLE_S", None)
        self.addCleanup(self._restore)

    def _restore(self):
        os.environ.pop("T2_HOLT_IDLE_S", None)
        if self._env is not None:
            os.environ["T2_HOLT_IDLE_S"] = self._env

    def sleep(self, s):
        self.polls += 1
        if self.polls > BOUND:
            raise Hung(f"still waiting after {BOUND} polls ({BOUND} min)")
        self.t[0] += 60

    def go_idle(self, hang):
        self.remote = IdleRemote({}, hang=hang)
        return holt.run(self.ctx, self.plan, remote=self.remote, sleep=self.sleep, poll=0, gate=self.gate,
                        clock=lambda: self.t[0])

    def test_idle_runner_is_stopped_after_30_min(self):
        res = self.go_idle({"chopin"})
        r = self.remote
        touched = [(h, c[0]) for h, op, *c in r.calls if op == "touch"]
        self.assertEqual(touched, [("chopin", STOP)], "the stop on the idle runner's host alone")
        want = (f"queue {RUN}: runner on chopin idle with an empty todo for 30 min: queue-runner hang? "
                f"(no runner had a job; touched {STOP} on chopin; T2_HOLT_IDLE_S 1800)")
        self.assertIn(want, res["notes"])
        self.assertIn(want, self.rs.logged)
        self.assertEqual({c["verdict"] for c in res["cells"]}, {"PASS"})
        self.assertFalse(any("still running after" in s for s in res["stops"]), res["stops"])
        self.assertEqual(res["exit"], 1, "a problem fails the run")
        self.assertLess(self.polls, 40)
        st = holt.State(os.path.join(self.tmp, "holt.json"))
        self.assertEqual(list(st["queues"][RUN]["idle_stopped"]), ["chopin"])

    def test_both_runners_hang(self):
        res = self.go_idle({"chopin", "cinqcent"})
        touched = sorted(h for h, op, *c in self.remote.calls if op == "touch")
        self.assertEqual(touched, ["chopin", "cinqcent"])
        self.assertEqual(sum("queue-runner hang?" in n for n in res["notes"]), 2)

    def test_env_sets_the_limit(self):
        os.environ["T2_HOLT_IDLE_S"] = "600"
        res = self.go_idle({"cinqcent"})
        self.assertTrue(any("runner on cinqcent idle with an empty todo for 10 min" in n and "T2_HOLT_IDLE_S 600" in n
                            for n in res["notes"]), res["notes"])
        self.assertLess(self.polls, 20)

    def test_env_zero_turns_the_rule_off(self):
        os.environ["T2_HOLT_IDLE_S"] = "0"
        with self.assertRaises(Hung):
            self.go_idle({"chopin"})
        self.assertFalse([c for c in self.remote.calls if c[1] == "touch"])

    def test_no_hang_no_problem(self):
        res = self.go_idle(())
        self.assertFalse(any("queue-runner hang?" in n for n in res["notes"]), res["notes"])
        self.assertEqual(res["exit"], 0, res)


# --- idle_check by itself -------------------------------------------------------------------------

class FakeState(dict):
    def save(self):
        self.saved = getattr(self, "saved", 0) + 1


class FilesRemote:
    def __init__(self, files):
        self.files, self.touched = files, []

    def read(self, host, path):
        return self.files.get((host, path))

    def exists(self, host, path):
        return (host, path) in self.files

    def touch(self, host, path):
        self.touched.append((host, path))


class Check:
    """The parts of a Runner that idle_check uses."""

    def idle_check(self, *a):
        return holt.Runner.idle_check(self, *a)

    def __init__(self, todo, taken=None, elsewhere=None, held=None, killed=None):
        q = {"runners": {"chopin": {"pid": 1}, "cinqcent": {"pid": 2}}, "elsewhere": elsewhere or {}}
        if held:
            q["held"] = held
        if killed:
            q["killed"] = killed
        self.state = FakeState(queues={"Q": q})
        self.qhost, self.t, self._idle, self.problems, self.logged = "cinqcent", 0, {}, [], []
        files = {}
        if todo is not None:
            files[("cinqcent", f"{holt.QUEUE}/Q/todo")] = todo
        if taken is not None:
            files[("cinqcent", f"{holt.QUEUE}/Q/todo.taken")] = taken
        self.remote = FilesRemote(files)

    def clock(self):
        return self.t

    def log(self, text):
        self.logged.append(text)

    def polls(self, n, live=("chopin", "cinqcent"), done=(), step=60):
        for _ in range(n):
            self.idle_check("Q", list(live), {k: {} for k in done})
            self.t += step
        return sorted(h for h, _ in self.remote.touched)


class IdleCheck(unittest.TestCase):
    def setUp(self):
        self._env = os.environ.pop("T2_HOLT_IDLE_S", None)
        self.addCleanup(lambda: self._env is None or os.environ.__setitem__("T2_HOLT_IDLE_S", self._env))

    def test_empty_todo_no_job(self):
        c = Check("")
        self.assertEqual(c.polls(30), [])          # 29 min: not yet
        self.assertEqual(c.polls(1), ["chopin", "cinqcent"])
        self.assertEqual(c.polls(60), ["chopin", "cinqcent"], "once per host")
        self.assertEqual(len(c.problems), 2)

    def test_comments_are_no_lines(self):
        self.assertEqual(Check("# a comment\n\n").polls(31), ["chopin", "cinqcent"])

    def test_a_line_for_it_is_no_idle(self):
        c = Check("debian13\n")
        self.assertEqual(c.polls(100), [])

    def test_lines_left_for_other_hosts_are_no_idle(self):
        # chopin's ONLY_ELSEWHERE leaves redox and debian13=4 to cinqcent, whose runner waits (for a
        # slot another run holds, for space, for heat) with no job.  A sound chopin waits too while
        # any HoltTest run is on it (ht1-queue.sh's host_runs: another run's job, a held debug
        # run): no hang, no stop, no problem (review of A2: it was a false FAIL at 30 min).
        c = Check("redox+oneshot\ndebian13=4%2\n", elsewhere={"chopin": ["redox", "debian13"]})
        self.assertEqual(c.polls(100), [])
        self.assertEqual(c.problems, [])

    def test_a_job_anywhere_holds_every_clock(self):
        taken = "debian13 cinqcent\nredox chopin\n"
        c = Check("", taken=taken)
        self.assertEqual(c.polls(100, done=[("chopin", "redox")]), [], "cinqcent's debian13 has no done row")
        self.assertEqual(c.polls(30, done=[("chopin", "redox"), ("cinqcent", "debian13")]), [])
        self.assertEqual(c.polls(1, done=[("chopin", "redox"), ("cinqcent", "debian13")]), ["chopin", "cinqcent"])

    def test_a_job_resets_the_clock(self):
        c = Check("", taken="")
        c.polls(20)
        c.remote.files[("cinqcent", f"{holt.QUEUE}/Q/todo.taken")] = "arch=3 chopin\n"
        c.polls(1)
        c.remote.files[("cinqcent", f"{holt.QUEUE}/Q/todo.taken")] = "arch=3 chopin\n"
        self.assertEqual(c.polls(20, done=[("chopin", "arch")]), [])
        self.assertEqual(c.polls(11, done=[("chopin", "arch")]), ["chopin", "cinqcent"])

    def test_a_killed_line_is_no_job(self):
        c = Check("", taken="arch chopin\n", killed={"arch": {"host": "chopin"}})
        self.assertEqual(c.polls(31), ["chopin", "cinqcent"])

    def test_unread_todo_or_taken_decides_nothing(self):
        self.assertEqual(Check(None).polls(100), [])
        c = Check("")
        c.remote.exists = lambda h, p: None          # todo.taken: the host couldn't be asked
        self.assertEqual(c.polls(100), [])

    def test_a_hold_waits(self):
        c = Check("", held={"cinqcent": {"why": "swap"}})
        self.assertEqual(c.polls(100), [])

    def test_only_live_runners(self):
        self.assertEqual(Check("").polls(31, live=("cinqcent",)), ["cinqcent"])

    def test_limit(self):
        for v, want in (("", 1800), ("90", 90), ("0", 0), ("-5", 0), ("x", 1800), (" 120 ", 120)):
            self.assertEqual(holt.idle_limit({"T2_HOLT_IDLE_S": v}), want, v)
        self.assertEqual(holt.idle_limit({}), 1800)

    def test_jobs_under_way(self):
        taken = "debian13+oneshot=3%2 chopin\nredox cinqcent\n# c\n\narch chopin\n"
        self.assertEqual(holt.jobs_under_way(taken, {("chopin", "arch")}), {"chopin": 1, "cinqcent": 1})
        self.assertEqual(holt.jobs_under_way(taken, {("chopin", "debian13-oneshot"), ("chopin", "arch")},
                                             {"redox": {}}), {})
        self.assertEqual(holt.jobs_under_way(taken, {("cinqcent", "debian13-oneshot")}),
                         {"chopin": 2, "cinqcent": 1}, "another host's done row is not this job's")


if __name__ == "__main__":
    unittest.main()
