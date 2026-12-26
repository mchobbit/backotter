"""The rescue images' remote-access waits (docs/design/rescuegrind1.md §15.6 findings 4 and 5,
RescueGrind1 L1 PASS1 NEW 1 and NEW 2): stick/bsd/remote-access (FreeBSD, NetBSD, OpenBSD,
DragonFly, illumos) and stick/haiku/remote-access say "Remote access is ON" only once sshd takes
connections on port 22 (sshd leaves the foreground before it binds the port: on one slow CPU a
login right after got "Connection refused").  Haiku's (§15.9, PASS2 p08 and p13): openssh's "sshd"
user is the image's (stick/haiku/build.sh, sshd_user: package_daemon's first-boot processing, which
adds it otherwise, had not 160 s into a boot without a graphics card); keys and sshd wait (30 s at
most) for that processing to end (its administrative/transaction-N directory gone), so that
sshd_keymaker.sh isn't writing the keys sshd reads; sshd logs to its own file (-E), not to syslog,
and what it said ends a failure's lines; an sshd that is gone fails at once.

The scripts' wait functions (and build.sh's sshd_user) run here, cut out of the scripts, with
fakes of ssh, id, ps and sleep first in PATH.  No host, no VM.  Run: python3 -B -m unittest discover -s testvm/test2/tests -p
test_remote_access_wait.py
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
STICK = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HERE))), "stick")
BSD = os.path.join(STICK, "bsd", "remote-access")
HAIKU = os.path.join(STICK, "haiku", "remote-access")
SH = shutil.which("sh")
BASH = shutil.which("bash")
sys.path.insert(0, HERE)
import shtools  # noqa: E402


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
# CLEAR_AT N: the Nth sleep removes $CLEAR (package_daemon finishing).
n=$(wc -l <"$FAKE_DIR/sleep.args")
if [ -n "$CLEAR_AT" ] && [ "$n" -ge "$CLEAR_AT" ]; then rm -rf "$CLEAR"; fi
"""
# Haiku's ps: an sshd line, until GONE_AT calls (0: never there).
FAKE_PS = """#!/bin/sh
n=$(cat "$FAKE_DIR/ps.n" 2>/dev/null || echo 0); n=$((n + 1)); echo $n >"$FAKE_DIR/ps.n"
echo "/boot/system/servers/registrar                     123    9    0    0"
if [ -z "$GONE_AT" ] || [ "$n" -lt "$GONE_AT" ]; then
    echo "/boot/system/bin/sshd -E /boot/system/var/run/backo  456    1    0    0"
fi
"""


class Fakes:
    def __init__(self):
        self.dir = tempfile.mkdtemp(prefix="bko-ra-")
        for name, text in (("ssh", FAKE_SSH), ("id", FAKE_ID), ("sleep", FAKE_SLEEP), ("ps", FAKE_PS)):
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
                 REFUSE="0", ANSWER="denied", MISSING="0", CLEAR_AT="", CLEAR="", GONE_AT="")
        e.update({k: str(v) for k, v in env.items()})
        return subprocess.run([shell, "-c", body], capture_output=True, text=True, env=e, timeout=30)

    def close(self):
        shutil.rmtree(self.dir, ignore_errors=True)


class ListenWait:
    """wait_for_sshd SECONDS, the same in both scripts."""
    SCRIPT = None
    SHELL = None
    FUNCS = ("sshd_answers", "wait_for_sshd")
    PRE = ""

    def setUp(self):
        self.f = Fakes()
        self.addCleanup(self.f.close)

    def wait(self, seconds=30, **env):
        return self.f.run(self.SHELL, self.SCRIPT, self.FUNCS, f"{self.PRE}wait_for_sshd {seconds}", **env)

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
    FUNCS = ("sshd_answers", "sshd_running", "sshd_said", "wait_for_sshd")
    PRE = 'sshd_log="$FAKE_DIR/sshd.log"; '
    # (30 s for first-boot, 20 here: boot-test.py waits 120 s for a check's line)
    START, WAIT = '|| /boot/system/bin/sshd -E "$sshd_log"', 20

    def log(self, *lines):
        with open(os.path.join(self.f.dir, "sshd.log"), "w", encoding="utf-8") as f:
            f.write("".join(ln + "\n" for ln in lines))

    def test_an_sshd_that_is_gone_fails_at_once_with_what_it_said(self):
        self.log("Server listening on :: port 22.", "fatal: Cannot bind any address.")
        r = self.wait(REFUSE=99, GONE_AT=1)
        self.assertEqual(r.returncode, 1)
        self.assertEqual((self.f.count("ssh"), self.f.lines("sleep")), (1, []))
        self.assertEqual(r.stderr.splitlines(), [
            "remote-access: sshd exited without taking connections on port 22",
            "remote-access: sshd: Server listening on :: port 22.",
            "remote-access: sshd: fatal: Cannot bind any address."])

    def test_an_sshd_gone_later_stops_the_wait_then(self):
        r = self.wait(REFUSE=99, GONE_AT=3)
        self.assertEqual(r.returncode, 1)
        self.assertEqual((self.f.count("ssh"), len(self.f.lines("sleep"))), (3, 2))
        self.assertIn("sshd exited", r.stderr)

    def test_a_running_sshd_that_never_answers_ends_with_its_last_two_lines(self):
        # The check shows a failure's last three lines (checks.sh: tail -n 3 /tmp/ra.out).
        self.log("one", "error: setsockopt IPV6_V6ONLY: Operation not supported", "three")
        r = self.wait(3, REFUSE=99)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stderr.splitlines(), [
            "remote-access: sshd isn't taking connections on port 22 after 3 s, though it runs",
            "remote-access: sshd: error: setsockopt IPV6_V6ONLY: Operation not supported",
            "remote-access: sshd: three"])

    def test_no_log_yet_adds_nothing(self):
        r = self.wait(2, REFUSE=99)
        self.assertEqual(r.stderr.splitlines(),
                         ["remote-access: sshd isn't taking connections on port 22 after 2 s, though it runs"])

    def test_sshd_running_matches_sshd_and_not_sshd_session_or_ssh(self):
        text = read(HAIKU)
        pat = re.search(r"^    ps \| grep -q '([^']*)'$", function(text, "sshd_running"), re.M).group(1)
        for line, up in (("/boot/system/bin/sshd -E /boot/system/var/run/backo", True),
                         ("/boot/system/bin/sshd", True),
                         ("/boot/system/lib/sshd-session", False),
                         ("/boot/system/bin/ssh -F /dev/null", False)):
            r = subprocess.run(["grep", "-q", pat], input=line + "\n", text=True)
            self.assertEqual(r.returncode == 0, up, line)


class HaikuFirstBoot(unittest.TestCase):
    """wait_for_first_boot: package_daemon's first-boot transaction directory."""

    def setUp(self):
        self.f = Fakes()
        self.addCleanup(self.f.close)
        self.admin = os.path.join(self.f.dir, "administrative")
        self.booted = os.path.join(self.f.dir, "backotter-booted")
        with open(self.booted, "w", encoding="utf-8"):
            pass

    def wait(self, seconds=30, **env):
        pre = f'admin="{self.admin}"; booted="{self.booted}"; '
        return self.f.run(BASH, HAIKU, ("first_boot_busy", "wait_for_first_boot"),
                          f"{pre}wait_for_first_boot {seconds}", **env)

    def transaction(self, age=0):
        t = os.path.join(self.admin, "transaction-1")
        os.makedirs(t)
        # first_boot_busy dates it with stat -c %Y, Haiku's GNU coreutils'.
        if age and not shtools.gnu_bin(self.f.dir, "stat"):
            self.skipTest("first_boot_busy needs GNU stat (-c %Y) (on a Mac, Homebrew's coreutils)")
        if age:
            b = os.stat(self.booted).st_mtime
            os.utime(t, (b - age, b - age))
        return t

    def test_done_waits_not_at_all_and_says_nothing(self):
        os.makedirs(os.path.join(self.admin, "writable-files"))
        r = self.wait()
        self.assertEqual((r.returncode, r.stdout, r.stderr, self.f.lines("sleep")), (0, "", "", []))

    def test_a_transaction_is_waited_for_until_it_goes_with_one_line(self):
        t = self.transaction()
        r = self.wait(CLEAR_AT=3, CLEAR=t)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(self.f.lines("sleep")), 3)
        self.assertEqual(r.stdout.count("waiting for Haiku's first-boot setup"), 1)
        self.assertNotIn("still running", r.stdout)

    def test_no_administrative_directory_yet_is_waited_for(self):
        # package_daemon makes it when it asks for the processing: before that, it is to come.
        r = self.wait(CLEAR_AT=2, CLEAR=os.path.join(self.f.dir, "nothing"))
        self.assertEqual((r.returncode, len(self.f.lines("sleep"))), (0, 30))
        self.assertIn("still running after 30 s; going on", r.stdout)

    def test_a_transaction_that_stays_is_given_the_seconds_then_gone_on_from(self):
        self.transaction()
        r = self.wait(4)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len(self.f.lines("sleep")), 4)
        self.assertIn("first-boot setup is still running after 4 s; going on", r.stdout)

    def test_a_transaction_from_an_earlier_boot_is_not_waited_for(self):
        self.transaction(age=3600)
        r = self.wait()
        self.assertEqual((r.returncode, r.stdout, self.f.lines("sleep")), (0, "", []))

    def test_a_transaction_made_just_before_the_boot_jobs_stamp_is_this_boots(self):
        self.transaction(age=20)
        r = self.wait(2)
        self.assertEqual(len(self.f.lines("sleep")), 2)
        self.assertIn("still running", r.stdout)


class HaikuOrder(unittest.TestCase):
    """remote-access's steps, in its text."""

    def setUp(self):
        self.text = read(HAIKU)

    def at(self, s):
        return self.text.index(s)

    def test_first_boot_then_the_user_then_keys_then_sshd_then_its_wait(self):
        order = ["\nwait_for_first_boot 30\n", "\nid sshd >/dev/null 2>&1 || {", "\nssh-keygen -A",
                 "\nmkdir -p $run\n", '|| /boot/system/bin/sshd -E "$sshd_log" ||', "\nwait_for_sshd 20 || exit 1"]
        pos = [self.at(s) for s in order]
        self.assertEqual(pos, sorted(pos))
        line = self.text[pos[1]:self.text.index("\n", pos[1] + 1)]
        self.assertIn("exit 1", line)

    def test_no_wait_for_the_user_is_left(self):
        self.assertNotIn("wait_for_sshd_user", self.text)

    def test_the_budget_fits_boot_tests_120_s_a_check(self):
        waits = [int(n) for n in re.findall(r"^wait_for_(?:first_boot|sshd) (\d+)", self.text, re.M)]
        self.assertEqual(sorted(waits), [20, 30])
        self.assertLess(sum(waits) + 5 + 5, 120)  # + the probe's ConnectTimeout, + the check's login

    def test_the_log_is_in_the_run_dir_the_boot_job_deletes(self):
        self.assertIn("sshd_log=$run/sshd.log", self.text)
        self.assertIn("run=/boot/system/var/run/backotter\n", self.text)
        self.assertIn("rm -rf /boot/system/var/run/backotter", read(os.path.join(STICK, "haiku", "boot")))

    def test_trs_broken_pipe_is_not_one_of_a_failures_lines(self):
        line = next(ln for ln in self.text.splitlines() if ln.startswith("s=$(") and "tr -dc" in ln)
        self.assertIn("</dev/urandom 2>/dev/null |", line)


BUILD = os.path.join(STICK, "haiku", "build.sh")
GROUP = "root:x:0:\nusers:x:100:user\n"
PASSWD = "user:x:0:100:Yourself:/boot/home:/bin/bash\n"


class HaikuImageSshdUser(unittest.TestCase):
    """build.sh's sshd_user, on a plain directory as the image's settings/etc."""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="bko-su-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.etc = os.path.join(self.d, "etc")
        self.pkgs = os.path.join(self.d, "packages")
        os.makedirs(self.etc)
        os.makedirs(self.pkgs)
        self.put("etc/group", GROUP)
        self.put("etc/passwd", PASSWD)
        self.put("packages/openssh-10.6p2-2-x86_64.hpkg", "pkg")
        self.put("packages/openssl3-3.5.9-1-x86_64.hpkg", "pkg")

    def put(self, rel, text):
        with open(os.path.join(self.d, rel), "w", encoding="utf-8") as f:
            f.write(text)

    def get(self, rel):
        return read(os.path.join(self.d, rel))

    def run_it(self):
        body = ('die() { echo "build.sh: $*" >&2; exit 1; }\n' + function(read(BUILD), "sshd_user")
                + f'sshd_user "{self.etc}" "{self.pkgs}"\n')
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + body], capture_output=True, text=True, timeout=30)

    def test_the_user_and_group_as_package_daemon_adds_them(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.get("etc/group"), GROUP + "sshd:x:101:\n")
        self.assertEqual(self.get("etc/passwd"), PASSWD
                         + "sshd:x:1000:101:sshd user:/packages/openssh-10.6p2-2/.self/data/openssh/empty:/bin/true\n")
        self.assertEqual(self.get("etc/shadow"), "sshd:!:0::::::0\n")
        self.assertEqual(os.stat(os.path.join(self.etc, "shadow")).st_mode & 0o777, 0o600)
        self.assertIn("sshd user: sshd:x:1000:101:", r.stdout)

    def test_ids_in_use_are_skipped(self):
        self.put("etc/group", GROUP + "x:x:101:\n")
        self.put("etc/passwd", PASSWD + "y:x:1000:100::/:/bin/true\n")
        self.assertEqual(self.run_it().returncode, 0)
        self.assertTrue(self.get("etc/group").endswith("sshd:x:102:\n"))
        self.assertTrue(self.get("etc/passwd").endswith("sshd:x:1001:102:sshd user:"
                                                        "/packages/openssh-10.6p2-2/.self/data/openssh/empty:/bin/true\n"))

    def test_twice_changes_nothing_more(self):
        self.run_it()
        before = [self.get(f"etc/{n}") for n in ("group", "passwd", "shadow")]
        self.assertEqual(self.run_it().returncode, 0)
        self.assertEqual([self.get(f"etc/{n}") for n in ("group", "passwd", "shadow")], before)

    def test_an_existing_shadow_is_appended_to(self):
        self.put("etc/shadow", "user::0::::::0\n")
        self.run_it()
        self.assertEqual(self.get("etc/shadow"), "user::0::::::0\nsshd:!:0::::::0\n")

    def test_no_openssh_package_or_two_is_refused(self):
        os.remove(os.path.join(self.pkgs, "openssh-10.6p2-2-x86_64.hpkg"))
        r = self.run_it()
        self.assertEqual(r.returncode, 1)
        self.assertIn("expected one openssh package", r.stderr)
        self.put("packages/openssh-10.6p2-2-x86_64.hpkg", "pkg")
        self.put("packages/openssh-10.4p1-1-x86_64.hpkg", "pkg")
        self.assertEqual(self.run_it().returncode, 1)
        self.assertEqual(self.get("etc/passwd"), PASSWD)

    def test_configure_adds_it_to_the_images_settings(self):
        text = read(BUILD)
        conf = text[text.index("\nconfigure() {"):text.index("\n}\n", text.index("\nconfigure() {"))]
        self.assertIn("\n    sshd_user system/settings/etc system/packages\n", conf)

    def test_sshd_off_at_boot_checks_the_user(self):
        checks = read(os.path.join(STICK, "haiku", "checks.sh"))
        part = checks[checks.index("\nsshd-off)"):checks.index("\nboot-reset)")]
        self.assertIn('id sshd >/dev/null 2>&1 || { echo "no sshd user"; exit 1; }', part)


if __name__ == "__main__":
    unittest.main()
