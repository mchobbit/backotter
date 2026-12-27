"""t2-detached.py: the pidfile holds the run's own pid (--run), and the waiters and `og2 stop` do their
work with the wrapper's pid too (the `&` form from a shell with job control, as in OtterGrind2's smoke 0)."""
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

OG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
TOOL = os.path.join(OG, "t2-detached.py")
OG2 = os.path.join(OG, "..", "og2", "og2")
# The run: it writes og2's lock as og2 dispatch does, and ends when $STOP is there or on TERM.
RUN = """import json, os, signal, sys, time
signal.signal(signal.SIGTERM, lambda *a: sys.exit(143))
st = {"pid": os.getpid(), "run": "r1", "sid": os.getsid(0), "argv": sys.argv[1:],
      "sig": [signal.getsignal(s) == signal.SIG_DFL or s == signal.SIGINT for s in (signal.SIGINT, signal.SIGHUP, signal.SIGQUIT)]}
p = os.path.join(os.environ["OG2_ROOT"], ".lock-dispatch.json")
open(p + ".new", "w").write(json.dumps(st))
os.rename(p + ".new", p)
print("up", flush=True)
while not os.path.exists(os.environ["STOP"]):
    time.sleep(0.02)
"""


def alive(pid):
    """A pid that runs: a zombie (an orphan nobody reaped yet) does not."""
    try:
        with open("/proc/%d/stat" % pid) as f:
            return f.read().rsplit(")", 1)[1].split()[0] != "Z"
    except FileNotFoundError:
        if os.path.isdir("/proc/self"):
            return False
    except ProcessLookupError:      # it ended between the open and the read
        return False
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


class Detached(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="t2-detached-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.lock = self.path(".lock-dispatch.json")
        self.stop = self.path("stop")
        self.log = self.path("run.log")
        self.pids = self.path("c1.pids")
        self.env = dict(os.environ, OG2_ROOT=self.tmp, T2_MAC_ROOT=self.path("mac"), STOP=self.stop)
        self.og2 = self.path("og2")                  # its argv says .../og2 dispatch, as is_dispatch wants
        with open(self.og2, "w") as f:
            f.write(RUN)
        self.addCleanup(lambda: open(self.stop, "w").close() if os.path.isdir(self.tmp) else None)

    def path(self, n):
        return os.path.join(self.tmp, n)

    def until(self, what, s=30):
        end = time.time() + s
        while not what():
            self.assertLess(time.time(), end, "timed out")
            time.sleep(0.02)

    def run_pid(self):
        self.until(lambda: os.path.exists(self.lock))
        with open(self.lock) as f:
            return json.load(f)

    def wait_sh(self, line, s="1"):
        p = self.path("w.pids")
        with open(p, "w") as f:
            f.write(line + "\n")
        r = subprocess.run(["bash", os.path.join(OG, "t2-wait.sh"), p, s], capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout

    def start(self, *cmd, **kw):
        return subprocess.run([sys.executable, TOOL, "--run", self.pids, "og2", self.log] + list(cmd),
                              capture_output=True, text=True, timeout=60, env=self.env, **kw)

    def wrapped(self):
        """The `&` form from a shell with job control: the tool is a group leader and stays as the wrapper."""
        with open(self.log, "w") as f:
            p = subprocess.Popen([sys.executable, TOOL, sys.executable, self.og2, "dispatch", "1"], env=self.env,
                                 stdout=f, stderr=f, stdin=subprocess.DEVNULL, start_new_session=True)
        self.addCleanup(p.wait)
        self.addCleanup(lambda: open(self.stop, "w").close())
        run = self.run_pid()["pid"]
        self.assertNotEqual(run, p.pid)
        return p, run

    # ---- --run ----
    def test_run_writes_the_runs_own_pid(self):
        for leader in (False, True):                  # a plain shell's child; a job-control shell's
            for f in (self.lock, self.pids, self.stop):
                if os.path.exists(f):
                    os.remove(f)
            r = self.start(sys.executable, self.og2, "dispatch", "1", start_new_session=leader)
            self.assertEqual(r.returncode, 0, r.stderr)
            with open(self.pids) as f:                # there as soon as the call is back
                line = f.read()
            st = self.run_pid()
            self.assertEqual(line, "%d og2 %s\n" % (st["pid"], self.log))
            self.assertIn("pid %d" % st["pid"], r.stdout)
            self.assertEqual(st["sid"], st["pid"])    # its own session
            self.assertEqual(st["sig"], [True] * 3)
            self.assertEqual(self.wait_sh(line.strip())[0], 3)
            open(self.stop, "w").close()
            self.until(lambda: not alive(st["pid"]))
            with open(self.log) as f:
                self.assertEqual(f.read().split(), ["up"])

    def test_run_appends_and_starts_its_log_anew(self):
        open(self.stop, "w").close()
        with open(self.pids, "w") as f:
            f.write("1 gate /x\n")
        with open(self.log, "w") as f:
            f.write("old\n")
        self.assertEqual(self.start("true").returncode, 0)
        with open(self.pids) as f:
            self.assertRegex(f.read(), r"\A1 gate /x\n\d+ og2 %s\n\Z" % self.log)
        with open(self.log) as f:
            self.assertEqual(f.read(), "")

    def test_run_that_cannot_start_leaves_no_line(self):
        r = self.start("/nonexistent/t2")
        self.assertEqual(r.returncode, 127)
        self.assertIn("/nonexistent/t2", r.stderr)
        self.assertFalse(os.path.exists(self.pids) and os.path.getsize(self.pids))
        self.log = self.path("no/dir/log")
        self.assertNotEqual(self.start("true").returncode, 0)
        self.assertFalse(os.path.exists(self.pids) and os.path.getsize(self.pids))

    # ---- either pid: the wrapper lives exactly as long as the run ----
    def test_t2_wait_with_either_pid(self):
        p, run = self.wrapped()
        for pid in (p.pid, run):
            rc, out = self.wait_sh("%d og2 %s" % (pid, self.log))
            self.assertEqual(rc, 3, out)
            self.assertIn("og2 running", out)
        open(self.stop, "w").close()
        self.assertEqual(p.wait(timeout=30), 0)
        for pid in (p.pid, run):
            rc, out = self.wait_sh("%d og2 %s" % (pid, self.log))
            self.assertEqual(rc, 0, out)
            self.assertIn("og2 done", out)

    def test_run_after_with_either_pid(self):
        p, run = self.wrapped()
        # run-after polls once a minute; a sleep of its own on PATH makes that short
        b = self.path("bin")
        os.makedirs(b)
        with open(os.path.join(b, "sleep"), "w") as f:
            f.write("#!/bin/sh\nexec %s 0.05\n" % shutil.which("sleep"))
        os.chmod(os.path.join(b, "sleep"), 0o755)
        env = dict(self.env, PATH=b + os.pathsep + os.environ["PATH"])
        after = []
        for pid in (p.pid, run):
            a = subprocess.Popen(["bash", os.path.join(OG, "run-after.sh"), str(pid), "2999-01-01T00:00:00Z", "echo", "ran"],
                                 env=env, stdout=subprocess.PIPE, text=True)
            self.addCleanup(a.stdout.close)
            self.addCleanup(a.wait)
            self.addCleanup(a.kill)
            after.append(a)
        time.sleep(0.5)
        self.assertEqual([a.poll() for a in after], [None, None])
        open(self.stop, "w").close()
        p.wait(timeout=30)                             # reaped, as a shell reaps its job: a zombie takes kill -0
        for a in after:
            self.assertEqual(a.communicate(timeout=30)[0].splitlines()[-1], "ran")

    @unittest.skipUnless(os.path.isdir("/proc/self"), "og2 stop proves the pid from /proc")
    def test_og2_stop_under_a_wrapper(self):
        """og2 stop takes the pid from og2's lock, not from the pidfile: the run gets the TERM, the wrapper ends."""
        p, run = self.wrapped()
        r = subprocess.run([sys.executable, OG2, "stop"], capture_output=True, text=True, env=self.env, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("pid %d" % run, r.stdout)
        self.assertEqual(p.wait(timeout=30), 143)
        self.assertFalse(alive(run))

    def test_term_to_the_wrapper_reaches_the_run(self):
        p, run = self.wrapped()
        os.kill(p.pid, signal.SIGTERM)
        self.assertEqual(p.wait(timeout=30), 143)
        self.assertFalse(alive(run))


if __name__ == "__main__":
    unittest.main()
