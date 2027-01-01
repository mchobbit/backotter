"""testvm/bigfoot: what it refuses, and a start, stop and log of a stub t2 in a throwaway checkout with an
origin.  The farm claim is the real farm-claim's, on this machine; ssh is a stub; no host is asked."""
import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

OG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
TOOL = os.path.abspath(os.path.join(OG, "..", "bigfoot"))
T2 = """#!/usr/bin/env python3
import os, subprocess, sys, time
if "plan" in sys.argv or "nosuch" in sys.argv:
    sys.exit(print("argv", sys.argv[1:]))
child = subprocess.Popen(["sleep", "60"])
try:
    with open(os.environ["ALIVE"] + ".child", "w") as f:
        f.write(str(child.pid))
    print("argv", sys.argv[1:], flush=True)
    while os.path.exists(os.environ["ALIVE"]):
        time.sleep(0.02)
finally:    # (as SticTest2 ends its drive.py)
    child.terminate()
    child.wait()
"""
SSH = '#!/bin/sh\n[ -z "$SSH_DOWN" ] || exit 255\nfor a; do :; done\nexec sh -c "$a"\n'


def ps_start(pid):
    """start_time where there is no /proc."""
    out = subprocess.run(["ps", "-o", "stat=,lstart=", "-p", str(pid)], capture_output=True, text=True).stdout.split(None, 1)
    return out[1].strip() if out and out[0][0] != "Z" else None


class Bigfoot(unittest.TestCase):
    def setUp(self):
        self.tmp = os.path.realpath(tempfile.mkdtemp(prefix="bigfoot-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.repo, self.alive = self.path("git", "backotter"), self.path("alive")
        for p, text in (("bin/ssh", SSH), ("git/backotter/testvm/test2/t2", T2), ("alive", ""),
                        ("git/backotter/testvm/stictest1/debian13/check.sh", "")):
            os.makedirs(os.path.dirname(self.path(p)), exist_ok=True)
            with open(self.path(p), "w") as f:
                f.write(text)
            os.chmod(self.path(p), 0o755)
        self.addCleanup(lambda: os.path.exists(self.alive) and os.unlink(self.alive))    # (the stub t2 ends)
        os.makedirs(os.path.join(self.repo, "testvm", "ottergrind"))
        for n in ("farm-claim", "t2-detached.py"):
            shutil.copy(os.path.join(OG, n), os.path.join(self.repo, "testvm", "ottergrind", n))
        env = {"HOME": self.tmp, "PATH": self.path("bin") + os.pathsep + os.environ["PATH"], "ALIVE": self.alive,
               "FARM_CLAIM_HOST": "local", "FARM_CLAIM_DIR": self.path("claim"), "FARM_CLAIM_ID": "test",
               "GIT_CONFIG_GLOBAL": os.devnull}
        env.update({"GIT_%s_%s" % (w, k): "t@t" for w in ("AUTHOR", "COMMITTER") for k in ("NAME", "EMAIL")})
        e = mock.patch.dict(os.environ, env)
        e.start()
        self.addCleanup(e.stop)
        self.git("init", "-q", "-b", "main")
        self.git("add", ".")
        self.git("commit", "-qm", "one")
        self.git("init", "-q", "--bare", self.path("origin"))
        self.git("remote", "add", "origin", self.path("origin"))
        self.git("push", "-q", "origin", "main", "main:fix/one")
        loader = importlib.machinery.SourceFileLoader("bigfoot_tool", TOOL)     # (it reads HOME)
        self.m = importlib.util.module_from_spec(importlib.util.spec_from_loader("bigfoot_tool", loader))
        loader.exec_module(self.m)
        self.m.SETTLE, self.proc_start = 0, self.m.start_time
        if not os.path.exists("/proc/self/stat"):
            self.m.start_time = ps_start

    def path(self, *p):
        return os.path.join(self.tmp, *p)

    def git(self, *a):
        return subprocess.run(["git", "-C", self.repo] + list(a), check=True, capture_output=True, text=True).stdout.strip()

    def until(self, what):
        end = time.time() + 60
        while not what():
            self.assertLess(time.time(), end, "timed out")
            time.sleep(0.02)

    def remote(self, *argv):
        """(exit status, all it said) of the half that runs on Bigfoot."""
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            rc = self.m.main(["--remote"] + list(argv))
        return rc, out.getvalue()

    def refused(self, why, *argv):
        rc, out = self.remote(*argv)
        self.assertEqual(rc, 2, out)
        self.assertIn(why, out)

    def test_words(self):
        for line in ("SticTest2All", "HoltTest2 All", "HoltTest2all", "SweepTest2", "BkoTest2 rel4",
                     "GuestTest2 update debian13", "ImgTest2 linux", "GateTest2X", "HoltTest2D M",
                     "HoltTest2 debian13 holt:d 2BSD"):
            self.refused("can't be started from here", "start", *line.split())
        for line in ("batch x", "resume t2h-1", "self-test", "pull"):
            for cmd in ("start", "plan"):
                self.refused("no Test2 word", cmd, *line.split())
        for line in ("SticTest2 stale", "SticTest2 debian13 stale", "GuestTest2 debian13 STALE", "HoltTest2D stale"):
            self.refused("'stale' adds every guest", "start", *line.split())
        for line in ("HoltTest2", "GuestTest2 --hosts chopin", "HoltTest2 +img", "HoltTest2 holt:+img",
                     "HoltTest2 holt:+bigger"):
            self.refused("without a guest's name", "start", *line.split())
        self.refused("no test host", "start", "HoltTest2", "debian13", "--hosts=chopin,bigfoot")
        self.refused("before the word", "start", "HoltTest2D", "--ref", "x")
        self.refused("names no guest", "start", "SticTest2", "rel4")
        self.assertEqual(self.m.runs(), [])
        for line in ("GateTest2 stale", "HoltTest2D", "HoltTest2BSD 2bsd holt:debian13+bigger", "HoltTest2 M +bigger",
                     "GuestTest2 debian13", "SticTest2 rel4 stic:debian13"):
            self.m.check("start", "main", line.split()[0], line.split()[1:])

    def test_resolve(self):
        head = self.git("rev-parse", "HEAD")
        for ref in ("main", "fix/one", head, head[:9]):
            self.assertEqual(self.m.resolve(ref), head)
        self.git("commit", "-qm", "not pushed", "--allow-empty")
        for ref in ("nosuch", "refs/heads/main", self.git("rev-parse", "HEAD")):
            with self.assertRaisesRegex(self.m.Refused, "Push it first"):
                self.m.resolve(ref)
        self.refused("must be a branch", "start", "--ref=-x", "HoltTest2D")

    def test_claim(self):
        claim = [os.path.join(self.repo, "testvm", "ottergrind", "farm-claim")]
        subprocess.run(claim + ["take", "--owner", "x", "--purpose", "night run", "--quiet"], check=True)
        self.refused("night run", "start", "HoltTest2D")
        with open(self.path("claim", "claim.json"), "w") as f:
            f.write("{")
        self.refused("broken", "start", "HoltTest2D")
        with mock.patch.dict(os.environ, {"FARM_CLAIM_HOST": "chopin", "SSH_DOWN": "1"}):
            self.refused("can't tell", "start", "HoltTest2D")
        self.assertEqual(self.m.runs(), [])

    def test_a_run(self):
        rc, out = self.remote("start", "--ref", "fix/one", "HoltTest2", "debian13", "--hosts", "chopin")
        self.assertEqual(rc, 0, out)
        name, = self.m.runs()
        self.until(lambda: "argv" in self.remote("log")[1])
        self.assertEqual(self.remote("log"), (0, "argv ['HoltTest2', '--harness-stop', '4', 'debian13', '--hosts', 'chopin']\n"))
        self.assertIn(name + "  running  argv", self.remote("status")[1])
        self.refused("still running", "start", "HoltTest2D")
        self.refused("still running", "plan", "HoltTest2D")
        rec = self.path("backotter-work", "gmkthree", "runs", name, "run.json")
        with open(rec) as f:
            r = json.load(f)
        with open(rec, "w") as f:
            json.dump(dict(r, start="another process's"), f)
        with mock.patch.object(os, "kill") as kill:
            self.refused("isn't running", "stop", name)
        kill.assert_not_called()
        with open(rec, "w") as f:
            json.dump(r, f)
        with open(self.alive + ".child") as f:
            child = int(f.read())
        self.assertIsNotNone(self.m.start_time(child))
        with mock.patch.object(os, "kill") as kill:
            self.assertEqual(self.remote("stop")[0], 0)
            self.refused("already told", "stop")
        kill.assert_called_once_with(r["pid"], signal.SIGINT)
        os.kill(*kill.call_args[0])     # (what `stop` sent)
        self.until(lambda: not self.m.running(name))
        self.assertIsNone(self.m.start_time(child), "t2's child outlived the stop")
        self.assertIn(name + "  finished", self.remote("status")[1])
        with open(self.path("backotter-work", "gmkthree", "wt", "new"), "w"):
            self.refused("uncommitted", "start", "HoltTest2D")

    def test_ends_at_once(self):
        self.m.SETTLE = 60
        rc, out = self.remote("start", "HoltTest2", "nosuch", "--harness-stop=2")
        self.assertEqual(rc, 1)
        self.assertIn("ended at once", out)
        self.assertIn("argv ['HoltTest2', 'nosuch', '--harness-stop=2']", out)

    def test_over_ssh(self):
        odd = """it's "$HOME" `x` \\ ; a*"""
        run = lambda *a: subprocess.run([sys.executable, TOOL] + list(a), capture_output=True, text=True)   # noqa: E731
        p = run("plan", "HoltTest2", odd, "")
        self.assertEqual((p.returncode, p.stdout), (0, "argv %r\n" % ["plan", "HoltTest2", odd, ""]), p.stderr)
        self.assertEqual(run("log").returncode, 2)
        with mock.patch.dict(os.environ, {"SSH_DOWN": "1"}):
            p = run("status")
        self.assertEqual(p.returncode, 255)
        self.assertIn("ssh to bigfoot failed", p.stderr)

    def test_start_time(self):
        self.m.PROC = self.path("proc")
        os.makedirs(self.path("proc", "7"))
        for state, want in (("S", "19"), ("Z", None)):
            with open(self.path("proc", "7", "stat"), "w") as f:
                f.write("7 (a) b) %s %s\n" % (state, " ".join(map(str, range(1, 40)))))
            self.assertEqual(self.proc_start(7), want)
        self.assertIsNone(self.proc_start(8))


if __name__ == "__main__":
    unittest.main()
