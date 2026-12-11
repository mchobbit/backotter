"""The rescue images' remote-access waits (docs/design/rescuegrind1.md §15.6 findings 4 and 5,
RescueGrind1 L1 PASS1 NEW 1 and NEW 2): stick/bsd/remote-access (FreeBSD, NetBSD, OpenBSD,
DragonFly, illumos) and stick/haiku/remote-access say "Remote access is ON" only once sshd takes
connections on port 22 (sshd leaves the foreground before it binds the port: on one slow CPU a
login right after got "Connection refused"), and Haiku's starts sshd only once package_daemon's
first-boot processing has added openssh's "sshd" user ("Privilege separation user sshd does not
exist" otherwise).

The scripts' wait functions run here, cut out of the scripts, with fakes of ssh, id and sleep
first in PATH.  No host, no VM.  Run: python3 -B -m unittest discover -s testvm/test2/tests -p
test_remote_access_wait.py
"""

import os
import re
import shutil
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
STICK = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HERE))), "stick")
BSD = os.path.join(STICK, "bsd", "remote-access")
HAIKU = os.path.join(STICK, "haiku", "remote-access")
SH = shutil.which("sh")
BASH = shutil.which("bash")


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def function(text, name):
    """NAME's definition in TEXT: from "NAME() {" at a line's start to the next "}" line."""
    m = re.search(rf"^{name}\(\) \{{\n.*?^\}}\n", text, re.S | re.M)
    if not m:
        raise AssertionError(f"no {name}() in the script")
    return m.group(0)


# The fakes: each answers from a counter file, so "refused N times, then X".
FAKE_SSH = """#!/bin/sh
echo "$@" >>"$FAKE_DIR/ssh.args"
n=$(cat "$FAKE_DIR/ssh.n" 2>/dev/null || echo 0); n=$((n + 1)); echo $n >"$FAKE_DIR/ssh.n"
if [ "$n" -le "$REFUSE" ]; then
    echo "ssh: connect to host 127.0.0.1 port 22: Connection refused" >&2; exit 255
fi
case $ANSWER in
denied) echo "backotter@127.0.0.1: Permission denied (publickey,password,keyboard-interactive)." >&2; exit 255 ;;
closed) echo "Connection closed by 127.0.0.1 port 22" >&2; exit 255 ;;
ok) exit 0 ;;
esac
"""
FAKE_ID = """#!/bin/sh
echo "$@" >>"$FAKE_DIR/id.args"
n=$(cat "$FAKE_DIR/id.n" 2>/dev/null || echo 0); n=$((n + 1)); echo $n >"$FAKE_DIR/id.n"
if [ "$n" -le "$MISSING" ]; then echo "id: $1: no such user" >&2; exit 1; fi
echo "uid=1001($1) gid=1001($1)"
"""
FAKE_SLEEP = """#!/bin/sh
echo "$@" >>"$FAKE_DIR/sleep.args"
"""


class Fakes:
    def __init__(self):
        self.dir = tempfile.mkdtemp(prefix="bko-ra-")
        for name, text in (("ssh", FAKE_SSH), ("id", FAKE_ID), ("sleep", FAKE_SLEEP)):
            p = os.path.join(self.dir, name)
            with open(p, "w", encoding="utf-8") as f:
                f.write(text)
            os.chmod(p, 0o755)

    def count(self, name):
        p = os.path.join(self.dir, f"{name}.n")
        return int(read(p)) if os.path.exists(p) else 0

    def lines(self, name):
        p = os.path.join(self.dir, f"{name}.args")
        return read(p).splitlines() if os.path.exists(p) else []

    def run(self, shell, script, funcs, call, **env):
        body = "".join(function(read(script), f) for f in funcs) + f"user=backotter\n{call}\n"
        e = dict(os.environ, PATH=self.dir + os.pathsep + os.environ["PATH"], FAKE_DIR=self.dir,
                 REFUSE="0", ANSWER="denied", MISSING="0")
        e.update({k: str(v) for k, v in env.items()})
        return subprocess.run([shell, "-c", body], capture_output=True, text=True, env=e, timeout=30)

    def close(self):
        shutil.rmtree(self.dir, ignore_errors=True)


class ListenWait:
    """wait_for_sshd SECONDS, the same in both scripts."""
    SCRIPT = None
    SHELL = None

    def setUp(self):
        self.f = Fakes()
        self.addCleanup(self.f.close)

    def wait(self, seconds=30, **env):
        return self.f.run(self.SHELL, self.SCRIPT, ("sshd_answers", "wait_for_sshd"), f"wait_for_sshd {seconds}", **env)

    def test_refused_twice_then_an_answer_is_ready(self):
        r = self.wait(REFUSE=2)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.f.count("ssh"), 3)
        self.assertEqual(len(self.f.lines("sleep")), 2)

    def test_an_answer_at_once_waits_not_at_all(self):
        r = self.wait()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.f.count("ssh"), 1)
        self.assertEqual(self.f.lines("sleep"), [])

    def test_a_login_that_works_is_an_answer(self):
        self.assertEqual(self.wait(ANSWER="ok").returncode, 0)

    def test_anything_but_refused_is_an_answer(self):
        # sshd has bound the port: whatever it then says is sshd's, not the race.
        r = self.wait(ANSWER="closed")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.f.count("ssh"), 1)

    def test_always_refused_gives_up_after_the_seconds_with_a_line(self):
        r = self.wait(5, REFUSE=99)
        self.assertEqual(r.returncode, 1)
        self.assertEqual((self.f.count("ssh"), len(self.f.lines("sleep"))), (6, 5))
        self.assertIn("sshd isn't taking connections on port 22 after 5 s", r.stderr)

    def test_the_probe_reads_no_config_asks_nothing_and_goes_to_127_0_0_1(self):
        self.wait()
        args = self.f.lines("ssh")[0].split()
        self.assertEqual(args[args.index("-F") + 1], "/dev/null")  # (and so makes no ~/.ssh)
        for o in ("BatchMode=yes", "PubkeyAuthentication=no", "UserKnownHostsFile=/dev/null",
                  "StrictHostKeyChecking=no"):
            self.assertIn(o, args)
        self.assertIn("backotter@127.0.0.1", args)

    def test_the_note_comes_after_the_wait_and_the_wait_after_the_start(self):
        text = read(self.SCRIPT)
        start = text.index(self.START)
        wait = text.index(f"wait_for_sshd {self.WAIT}", start)
        self.assertLess(wait, text.index('echo "Remote access is ON.'))
        self.assertIn("|| exit 1", text[wait:text.index("\n", wait)])


class BsdListenWait(ListenWait, unittest.TestCase):
    SCRIPT, SHELL = BSD, SH
    START, WAIT = "ssh-keygen -A >/dev/null", 30


class HaikuListenWait(ListenWait, unittest.TestCase):
    SCRIPT, SHELL = HAIKU, BASH
    # (60 s for the user, 20 here: boot-test.py waits 120 s for a check's line)
    START, WAIT = "|| /boot/system/bin/sshd", 20


class HaikuSshdUser(unittest.TestCase):
    def setUp(self):
        self.f = Fakes()
        self.addCleanup(self.f.close)

    def wait(self, seconds=60, **env):
        return self.f.run(BASH, HAIKU, ("wait_for_sshd_user",), f"wait_for_sshd_user {seconds}", **env)

    def test_a_user_there_already_waits_not_at_all(self):
        r = self.wait()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.f.lines("id"), self.f.lines("sleep"), r.stdout), (["sshd"], [], ""))

    def test_a_user_that_comes_later_is_waited_for_with_one_line(self):
        r = self.wait(MISSING=3)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.f.count("id"), 4)
        self.assertEqual(len(self.f.lines("sleep")), 3)
        self.assertEqual(r.stdout.count("waiting for Haiku's first-boot setup"), 1)

    def test_no_user_gives_up_after_the_seconds_with_a_line(self):
        r = self.wait(4, MISSING=99)
        self.assertEqual(r.returncode, 1)
        self.assertEqual((self.f.count("id"), len(self.f.lines("sleep"))), (5, 4))
        self.assertIn("no sshd user after 4 s", r.stderr)

    def test_the_user_is_waited_for_before_the_keys_and_sshd(self):
        text = read(HAIKU)
        call = text.index("\nwait_for_sshd_user 60")
        self.assertIn("|| exit 1", text[call:text.index("\n", call + 1)])
        self.assertLess(call, text.index("\nssh-keygen -A"))
        self.assertLess(call, text.index("|| /boot/system/bin/sshd"))


if __name__ == "__main__":
    unittest.main()
