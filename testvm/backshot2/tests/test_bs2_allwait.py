"""bs2 BackShot2All wait (bs2lib/allwait.py): when an All run's queues are finished.

bs2all-20261128-101037 said "the queues: done" while cinqcent, rebooted, had 619 queued
cases with no row and nothing running (its queue died with the reboot), and it skipped
chopin, which didn't answer one poll, while its 6 workers ran.  A host that doesn't
answer is busy (to a cap), and a host with nothing running but queued cases with no row
is never done: its queue restarted, or the wait ends saying so.  The probe runs here on
a fake run directory (no host is reached):

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import importlib.machinery
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
from bs2lib import allwait as AW  # noqa: E402

RUN = "bs2all-20261128-101037"
START = AW.run_start(RUN)


def st(alive=0, lines=0, taken=0, untaken=0, unrowed=0, stop=False, boot=0):
    return {"alive": alive, "lines": lines, "taken": taken, "untaken": untaken, "unrowed": unrowed,
            "stop": stop, "boot": boot, "unrowed_names": []}


class Clock:
    def __init__(self):
        self.t = 1000.0

    def now(self):
        return self.t

    def sleep(self, s):
        self.t += s


def run_wait(script, hosts=("chopin", "cinqcent"), restart_ok=True, **kw):
    """wait() over SCRIPT ({host: [state or None per poll]}, the last repeated): (exit, said, restarts)."""
    said, restarts, polls, c = [], [], {}, Clock()

    def ask(h):
        i = polls.get(h, 0)
        polls[h] = i + 1
        seq = script[h]
        return seq[min(i, len(seq) - 1)]

    def restart(h):
        restarts.append(h)
        return restart_ok

    rc = AW.wait(list(hosts), ask, restart, start=START, poll=300, now=c.now, sleep=c.sleep, say=said.append, **kw)
    return rc, said, restarts


class Decide(unittest.TestCase):
    def test_cinqcent_rebooted_never_done(self):
        # The run's cinqcent: 619 lines (562 tier 1 + 57 tier 2), no queue.taken, no rows,
        # no process of the run, booted after the run's start.
        kind, words = AW.decide(st(lines=619, untaken=619, boot=START + 3600), START)
        self.assertEqual(kind, "restart")
        self.assertIn("0 of 619", words)
        self.assertIn("rebooted", words)

    def test_live_is_busy(self):
        self.assertEqual(AW.decide(st(alive=6, lines=100, taken=40, untaken=60), START)[0], "busy")

    def test_all_rowed_is_done(self):
        self.assertEqual(AW.decide(st(lines=100, taken=100), START), ("done", ""))
        self.assertEqual(AW.decide(st(), START), ("done", ""))   # no queue here (a host that ran none)

    def test_killed_in_flight_is_unrun(self):
        kind, words = AW.decide(st(lines=100, taken=100, unrowed=3, boot=START + 60), START)
        self.assertEqual(kind, "unrun")
        self.assertIn("3 started but wrote no row", words)
        self.assertIn("rebooted", words)

    def test_stop_file_is_unrun_not_restarted(self):
        kind, words = AW.decide(st(lines=100, taken=40, untaken=60, stop=True), START)
        self.assertEqual(kind, "unrun")
        self.assertIn("60 never started", words)


class Wait(unittest.TestCase):
    def test_replay_bs2all_20261128_101037(self):
        # Chopin's 6 workers, one poll unanswered; cinqcent dead after its reboot.  The old
        # wait said "done" once the others finished; now cinqcent's queue is restarted and the
        # wait goes on until its cases have rows.
        script = {"chopin": [st(alive=6, lines=50, taken=20, untaken=30), None, st(alive=6, lines=50, taken=30, untaken=20),
                             st(lines=50, taken=50)],
                  "cinqcent": [st(lines=619, untaken=619, boot=START + 7200), st(alive=5, lines=619, taken=5, untaken=614),
                               st(lines=619, taken=619)]}
        rc, said, restarts = run_wait(script)
        self.assertEqual(rc, 0)
        self.assertEqual(restarts, ["cinqcent"])
        self.assertTrue(any("chopin: didn't answer" in s and "busy" in s for s in said), said)
        self.assertTrue(said[-1].endswith("the queues: done"), said)
        # Never "done" while chopin was unanswered or cinqcent's queue was down.
        done_at = next(i for i, s in enumerate(said) if s.endswith("done"))
        self.assertEqual(done_at, len(said) - 1)

    def test_unanswered_past_the_cap_stops(self):
        rc, said, _ = run_wait({"chopin": [None], "cinqcent": [st(lines=10, taken=10)]}, cap=900)
        self.assertEqual(rc, 3)
        self.assertIn("chopin: didn't answer (by name or ip), for 15 min", said[-1])
        self.assertFalse(any(s.endswith("done") for s in said))

    def test_queue_that_keeps_dying_stops(self):
        rc, said, restarts = run_wait({"chopin": [st(lines=10, taken=2, untaken=8)], "cinqcent": [st()]}, restarts_max=2)
        self.assertEqual(rc, 3)
        self.assertEqual(restarts, ["chopin", "chopin"])
        self.assertIn("chopin's queue died: 8 cases unrun", said[-1])

    def test_run_dir_gone_is_unknown_to_the_cap(self):
        # cinqcent rebooted with its /bkoscratch unmounted: its run directory isn't there.  Busy
        # (unknown) to the cap, then stop: never "done".
        gone = dict(st(boot=START + 60), dir=False)
        rc, said, restarts = run_wait({"chopin": [st(lines=10, taken=10)], "cinqcent": [gone]}, cap=900,
                                      need=("chopin", "cinqcent"))
        self.assertEqual(rc, 3)
        self.assertEqual(restarts, [])
        self.assertIn("cinqcent", said[-1])
        self.assertIn("run directory", said[-1])
        self.assertFalse(any(s.endswith("done") for s in said), said)
        # It comes back (mounted): done once its lines have rows.
        rc, said, _ = run_wait({"chopin": [st(lines=10, taken=10)],
                                "cinqcent": [gone, dict(st(lines=5, taken=5), dir=True)]}, need=("chopin", "cinqcent"))
        self.assertEqual(rc, 0)

    def test_killed_in_flight_ends_not_done(self):
        rc, said, restarts = run_wait({"chopin": [st(lines=10, taken=10, unrowed=2)], "cinqcent": [st()]})
        self.assertEqual(rc, AW.ENDED)
        self.assertEqual(restarts, [])
        self.assertIn("ended, not done: 2 queued cases unrun on chopin", said[-1])


class Probe(unittest.TestCase):
    """PROBE on a fake ROOT/runs/RUN (as on a host)."""

    def probe(self, files, run=RUN):
        with tempfile.TemporaryDirectory() as root:
            rd = os.path.join(root, "runs", run)
            os.makedirs(rd)
            for k, v in files.items():
                with open(os.path.join(rd, k), "w") as f:
                    f.write(v)
            r = subprocess.run([sys.executable, "-I", "-", root, run], input=AW.PROBE, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            return AW.state_of(r.stdout)

    def q(self, n, tier=1):
        return "".join(f"{tier} /bkoscratch/backshot2/runs/{RUN}/cases/c{i}.case\n" for i in range(n))

    def test_never_started(self):
        s = self.probe({"queue.txt": self.q(5) + self.q(2, 2).replace("/c", "/d")})
        self.assertEqual((s["alive"], s["lines"], s["taken"], s["untaken"], s["unrowed"]), (0, 7, 0, 7, 0))

    def test_taken_rowed_and_not(self):
        rows = "".join(json.dumps({"case": f"c{i}", "tier": 1, "verdict": "PASS"}) + "\n" for i in (0, 1))
        s = self.probe({"queue.txt": self.q(5), "queue.taken": "0 1 2\n", "queue.next": "3",
                        "tier1.jsonl": rows, "tier1-queue.jsonl": json.dumps({"case": "c2", "tier": 1}) + "\n"})
        self.assertEqual((s["taken"], s["untaken"], s["unrowed"]), (3, 2, 0))
        s = self.probe({"queue.txt": self.q(5), "queue.taken": "0 1 2 3 4\n", "tier1.jsonl": rows})
        self.assertEqual((s["taken"], s["untaken"], s["unrowed"]), (5, 0, 3))
        self.assertEqual(s["unrowed_names"], ["c2", "c3", "c4"])

    def test_older_queue_next_only(self):
        s = self.probe({"queue.txt": self.q(4), "queue.next": "2"})
        self.assertEqual((s["taken"], s["untaken"]), (2, 2))

    def test_run_dir_gone(self):
        # A host of the run whose ROOT/runs/RUN isn't there (its disk not mounted after a
        # reboot, say): no queue.txt to read, so lines 0, but never "done" for a host the
        # manifest names; a host not of the run (no dir needed) still is.
        with tempfile.TemporaryDirectory() as root:
            r = subprocess.run([sys.executable, "-I", "-", root, RUN], input=AW.PROBE, capture_output=True, text=True)
        s = AW.state_of(r.stdout)
        self.assertEqual((s["lines"], s["dir"]), (0, False))
        self.assertEqual(AW.decide(s, START, need_dir=True)[0], "gone")
        self.assertEqual(AW.decide(s, START), ("done", ""))
        self.assertTrue(self.probe({})["dir"])

    def test_stop_and_no_queue(self):
        self.assertTrue(self.probe({"queue.txt": self.q(1), "stop": ""})["stop"])
        s = self.probe({})
        self.assertEqual((s["lines"], s["alive"]), (0, 0))
        self.assertEqual(AW.decide(s, START), ("done", ""))


def load_bs2():
    loader = importlib.machinery.SourceFileLoader("bs2_allwait_cli", os.path.join(os.path.dirname(HERE), "bs2"))
    spec = importlib.util.spec_from_loader("bs2_allwait_cli", loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


class Bs2Wiring(unittest.TestCase):
    """bs2's side: the restart is launch()'s queue with the run's word; the wait asks the
    manifest's hosts; an unanswered host is None (busy), never idle."""

    def setUp(self):
        self.B = load_bs2()

    def test_restart_command(self):
        got = []
        with mock.patch.dict(os.environ, {"BS2_WORD": "BackShot2All"}), \
                mock.patch.object(self.B, "ssh", side_effect=lambda h, c, **k: got.append((h, c)) or mock.Mock(returncode=0)):
            self.assertTrue(self.B.queue_restart("cinqcent", RUN))
        h, c = got[0]
        self.assertEqual(h, "cinqcent")
        self.assertRegex(c, r"setsid -f bash -c '[^']*BS2_WORD=BackShot2All \S+/bs2-host queue " + RUN +
                         r" --slots \d'")
        self.assertIn(f"/logs/{RUN}-resume-cinqcent.log", c)

    def test_unanswered_is_none(self):
        r = mock.Mock(returncode=255, stdout="")
        with mock.patch.object(self.B.subprocess, "run", return_value=r) as run, mock.patch.object(self.B.time, "sleep"):
            self.assertIsNone(self.B.ask_state("chopin", RUN))
        # By name, then by chopin's ip (hosts.json), in each of two rounds.
        self.assertEqual(run.call_count, 4)
        self.assertTrue(any("HostKeyAlias=chopin.local" in a[0][0] for a in run.call_args_list))

    def test_wait_word(self):
        with mock.patch.object(self.B, "all_wait", return_value=0) as w, mock.patch.dict(os.environ), \
                mock.patch.object(sys, "argv", ["bs2", "BackShot2All", "wait", RUN, "--lo"]):   # (main() sets BS2_WORD)
            with self.assertRaises(SystemExit) as e:
                self.B.main()
        self.assertEqual(e.exception.code, 0)
        w.assert_called_once_with(RUN, True)


class FinishGoesOn(unittest.TestCase):
    """bs2all finish after the wait: on to the corpus only when the wait said done (0) or
    ended with queued cases unrun (AW.ENDED); any other exit, a usage or setup error
    included (bs2's sys.exit(message) is 1: read_manifest()'s "--hosts: no such host
    copland" for bs2all-20261128-101037, whose manifest names a host since disabled),
    stops before the corpus, exit 3: the wait never ran, so the queues may still run."""

    def finish(self, wait_rc, leftovers_rc=1, lo_wait_rc=0):
        with tempfile.TemporaryDirectory() as d:
            bs = os.path.join(d, "backshot2")
            os.makedirs(bs)
            os.makedirs(os.path.join(d, "bin"))
            with open(os.path.join(os.path.dirname(HERE), "bs2all")) as f, open(os.path.join(bs, "bs2all"), "w") as g:
                g.write(f.read())
            with open(os.path.join(d, "hosts.json"), "w") as f:
                json.dump({"hosts": [{"ssh": "m@chopin.local", "enabled": True}]}, f)
            log = os.path.join(d, "calls")
            with open(os.path.join(bs, "bs2"), "w") as f:   # (bs2: logs its words; wait exits WAIT_RC; leftovers 1: no sleep 30)
                f.write(f'#!/bin/sh\necho "$*" >> {log}\n[ "$2 $4" = "wait --lo" ] && exit {lo_wait_rc}\n'
                        f'[ "$2" = wait ] && exit {wait_rc}\n[ "$2" = leftovers ] && exit {leftovers_rc}\nexit 0\n')
            with open(os.path.join(d, "bin", "ssh"), "w") as f:   # (started(): the manifest is there)
                f.write("#!/bin/sh\nexit 0\n")
            for x in ("backshot2/bs2all", "backshot2/bs2", "bin/ssh"):
                os.chmod(os.path.join(d, x), 0o755)
            os.makedirs(os.path.join(d, "bin2"))
            with open(os.path.join(d, "bin2", "sleep"), "w") as f:   # (finish's sleep 30 before the set's wait)
                f.write("#!/bin/sh\nexit 0\n")
            os.chmod(os.path.join(d, "bin2", "sleep"), 0o755)
            env = dict(os.environ, PATH=f"{d}/bin:{d}/bin2:{os.environ['PATH']}", HOME=d)
            r = subprocess.run(["bash", os.path.join(bs, "bs2all"), "finish", RUN], env=env, capture_output=True, text=True)
            calls = open(log).read().split("\n") if os.path.exists(log) else []
            return r.returncode, [c.split()[1] for c in calls if c.strip()], r.stderr

    def test_setup_error_stops(self):
        rc, calls, err = self.finish(1)
        self.assertEqual(rc, 3, err)
        self.assertEqual(calls, ["wait"])
        self.assertIn("aren't through", err)

    def test_done_and_ended_go_on(self):
        for code in (0, AW.ENDED):
            rc, calls, err = self.finish(code)
            self.assertEqual(rc, 0, err)
            self.assertEqual(calls[:3], ["wait", "corpus", "leftovers"], err)
            self.assertEqual(calls[-1], "report")

    def test_stopped_stops(self):
        self.assertEqual(self.finish(3)[:2], (3, ["wait"]))

    def test_leftovers_wait_says_died(self):
        # The leftovers set started (bs2 leftovers 0) and its wait said it died (AW.DIED):
        # finish says so, never "done", and goes on to the report.
        rc, calls, err = self.finish(0, leftovers_rc=0, lo_wait_rc=AW.DIED)
        self.assertEqual(rc, 0, err)
        self.assertEqual(calls, ["wait", "corpus", "leftovers", "wait", "report"])
        self.assertIn(f"the leftovers set died (its wait exited {AW.DIED};", err)


class LeftoversDied(unittest.TestCase):
    """bs2all-20261128-101037-lo: the set died on its first tier 0 step (bs2-host's
    makedirs in a root-owned /mnt/bko-ram/backshot2: PermissionError), 30 s after its
    start, and the wait said "the leftovers set: done" with no row of its 9 steps.  With
    STEPS (the manifest's), a set with nothing of it running is done only when every
    step has a row, a step didn't pass (the set stops there) or a tier 0 step didn't."""

    TRACE = ["    os.makedirs(w, exist_ok=True)",
             "PermissionError: [Errno 13] Permission denied: '/mnt/bko-ram/backshot2/t0-bs2all-20261128-101037-lo-t0-alpine324-uefi-165138'"]

    def test_replay_died_never_done(self):
        dead = dict(st(), lo_rows=[], lo_t0_bad=0, log_tail=self.TRACE)
        rc, said, restarts = run_wait({"cinqcent": [dict(dead, alive=1), dead]}, hosts=("cinqcent",), steps=9,
                                      what="the leftovers set")
        self.assertEqual(rc, AW.DIED)
        self.assertEqual(restarts, [])
        self.assertFalse(any(s.endswith("done") for s in said), said)
        self.assertTrue(any("0 of 9 steps" in s and "PermissionError" in s for s in said), said)
        self.assertIn("the leftovers set: died, not done", said[-1])

    def test_ends_done(self):
        for lo in ({"lo_rows": ["PASS"] * 9}, {"lo_rows": ["PASS", "FAIL"]}, {"lo_rows": ["PASS", "HARNESS"]},
                   {"lo_rows": [], "lo_t0_bad": 1}):
            rc, said, _ = run_wait({"cinqcent": [dict(st(), **lo)]}, hosts=("cinqcent",), steps=9, what="the leftovers set")
            self.assertEqual(rc, 0, (lo, said))
            self.assertTrue(said[-1].endswith("the leftovers set: done"), said)
        # Without STEPS (the queues' wait) nothing changes.
        self.assertEqual(run_wait({"cinqcent": [dict(st(), lo_rows=[])]}, hosts=("cinqcent",))[0], 0)

    def test_probe_reads_the_set(self):
        lo = RUN + "-lo"
        with tempfile.TemporaryDirectory() as root:
            for d in ("runs/" + lo, "runs/" + lo + "-t0", "logs"):
                os.makedirs(os.path.join(root, d))
            with open(os.path.join(root, "logs", lo + ".log"), "w") as f:
                f.write("1/9 L1-x: y\nTraceback (most recent call last):\n" + "\n".join(self.TRACE) + "\n\n")
            r = subprocess.run([sys.executable, "-I", "-", root, lo], input=AW.PROBE, capture_output=True, text=True)
            s = AW.state_of(r.stdout)
            self.assertEqual((s["lo_rows"], s["lo_t0_bad"]), ([], 0))
            self.assertEqual(s["log_tail"][-1][:15], "PermissionError")
            self.assertEqual(AW.decide_lo(s, 9)[0], "died")
            with open(os.path.join(root, "runs", lo, "leftovers.jsonl"), "w") as f:
                f.write("".join(json.dumps({"id": f"L{i}", "verdict": v}) + "\n" for i, v in ((1, "PASS"), (2, "FAIL"))))
            with open(os.path.join(root, "runs", lo + "-t0", "tier0.jsonl"), "w") as f:
                f.write(json.dumps({"case": "a", "verdict": "FAIL"}) + "\n" + json.dumps({"case": "a", "verdict": "PASS"}) + "\n"
                        + json.dumps({"case": "b", "verdict": "PASS"}) + "\n")
            r = subprocess.run([sys.executable, "-I", "-", root, lo], input=AW.PROBE, capture_output=True, text=True)
            s = AW.state_of(r.stdout)
            self.assertEqual((s["lo_rows"], s["lo_t0_bad"]), (["PASS", "FAIL"], 0))   # (a's last row passed)
            self.assertEqual(AW.decide_lo(s, 9), ("done", ""))
            # A queues' probe (not RUN-lo) doesn't read them.
            r = subprocess.run([sys.executable, "-I", "-", root, RUN], input=AW.PROBE, capture_output=True, text=True)
            self.assertNotIn("lo_rows", AW.state_of(r.stdout))

    def test_probe_rerun_keys_rows_by_step(self):
        """A set started again as the same RUN-lo (bs2 BackShot2All leftovers RUN twice)
        appends: a step's last row is its verdict, as the report reads them (allrun's lrows
        by id), so an earlier attempt's FAIL or rows can't make a set that died "done"."""
        lo = RUN + "-lo"
        with tempfile.TemporaryDirectory() as root:
            os.makedirs(os.path.join(root, "runs", lo))
            rows = [("L1", "FAIL")] + [(f"L{i}", "PASS") for i in (1, 2, 3)]
            with open(os.path.join(root, "runs", lo, "leftovers.jsonl"), "w") as f:
                f.write("".join(json.dumps({"id": i, "verdict": v}) + "\n" for i, v in rows))
            r = subprocess.run([sys.executable, "-I", "-", root, lo], input=AW.PROBE, capture_output=True, text=True)
            s = AW.state_of(r.stdout)
            self.assertEqual(s["lo_rows"], ["PASS", "PASS", "PASS"])
            self.assertEqual(AW.decide_lo(s, 9)[0], "died")
            # Two attempts' rows of the first 5 steps are still 5 of 9.
            with open(os.path.join(root, "runs", lo, "leftovers.jsonl"), "w") as f:
                f.write("".join(json.dumps({"id": f"L{i}", "verdict": "PASS"}) + "\n" for i in list(range(1, 6)) * 2))
            r = subprocess.run([sys.executable, "-I", "-", root, lo], input=AW.PROBE, capture_output=True, text=True)
            self.assertEqual(AW.decide_lo(AW.state_of(r.stdout), 9)[0], "died")


class RunStart(unittest.TestCase):
    def test_name(self):
        self.assertEqual(time.strftime("%Y%m%d-%H%M%S", time.localtime(AW.run_start(RUN))), "20261128-101037")
        self.assertIsNone(AW.run_start("bs2a-20261128-1010"))


if __name__ == "__main__":
    unittest.main()
