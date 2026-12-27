"""BackShot1's detached phase 1 (GF3, docs/design/gentoo-finish.md): bs1-backup
--detach (phase1_detach: setsid -f, in a systemd-run scope on systemd,
daemon(8) on FreeBSD; output, pid and exit status in /run/backotter),
backshot1 phase1 --detach (starts it, polls the exit file, prints the end
of the output with RUN=), cycle --phase1 (a new backup first), and
bs1-qemu.py's --detach and --ssh-drop.  The A100's phase 1s had to be
started by hand, since the controller ran them in the foreground over SSH.
No root: fakes for setsid, systemd-run, daemon, ssh and sleep."""

import importlib.machinery
import importlib.util
import io
import os
import re
import shutil
import stat
import subprocess
import tempfile
import time
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot: a
    # background reboot outlived test_bs1_to_stick's fakes and rebooted the
    # Thinkpad (2026-11-22).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
BASH = shutil.which("bash")


def functions(path, *names):
    """The named functions' text from a bash file (each from `NAME() {` to
    the first `}` alone on a line)."""
    text = Path(path).read_text()
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n} in {path}"
        out.append(m.group(0))
    return "\n".join(out)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def wait_for(path, timeout=15):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if path.exists() and path.read_text().strip():
            return path.read_text().strip()
        time.sleep(0.1)
    return None


@unittest.skipUnless(BASH, "needs bash")
class Phase1Detach(unittest.TestCase):
    """bs1-backup's phase1_detach DIR SELF."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-p1d-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        # setsid -f: the command in the background, as its own.
        exe(self.bin / "setsid", '#!/bin/sh\n[ "$1" = -f ] && shift\n"$@" &\nexit 0\n')
        # systemd-run --scope OPTIONS... COMMAND: logs its words, runs COMMAND.
        exe(self.bin / "systemd-run", '#!/bin/sh\nprintf "%s\\n" "$*" >"$T/systemd-run.log"\n'
            'while [ $# -gt 0 ]; do case $1 in --*) shift ;; *) break ;; esac; done\nexec "$@"\n')
        # daemon -o FILE COMMAND: COMMAND in the background, its output appended to FILE.
        exe(self.bin / "daemon", '#!/bin/sh\nprintf "%s\\n" "$*" >"$T/daemon.log"\n[ "$1" = -o ] || exit 9\n'
            'o=$2; shift 2\n"$@" >>"$o" 2>&1 </dev/null &\nexit 0\n')
        # The detached phase 1: says its run, exits SELF_RC.
        exe(self.t / "self", '#!/bin/bash\necho "args: $#"\necho "UNLOCK=none"\necho "RUN=gentoo-2.18-20261213-101010"\nexit "${SELF_RC:-0}"\n')
        self.dir = self.t / "run/backotter"

    def detach(self, ostype="linux-gnu", systemd=True, exe1=None, **env):
        p1 = self.t / "proc1"
        p1.mkdir(exist_ok=True)
        (p1 / "comm").write_text("init\n" if exe1 or not systemd else "systemd\n")
        (p1 / "exe").unlink(missing_ok=True)
        (p1 / "exe").symlink_to(exe1 or "/usr/sbin/init")
        script = "\n".join([
            'is_puppy() { [[ -n ${FAKE_PUPPY:-} ]]; }',
            'is_easyos() { [[ -n ${FAKE_EASYOS:-} ]]; }',
            f'PID1="{self.t}/proc1"',
            functions(BS1 / "bs1-common", "pid1_name"),
            functions(BS1 / "bs1-backup", "phase1_detach"),
            f'OSTYPE={ostype}',
            f'phase1_detach "{self.dir}" "{self.t / "self"}"',
        ])
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                              env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}", "T": str(self.t), **env})

    def test_detached_with_its_output_and_exit_status(self):
        r = self.detach(SELF_RC="3")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"output in {self.dir}/phase1.out", r.stdout)
        self.assertEqual(wait_for(self.dir / "phase1.exit"), "3")
        out = (self.dir / "phase1.out").read_text()
        self.assertIn("RUN=gentoo-2.18-20261213-101010", out)
        self.assertIn("args: 0", out)    # phase 1 itself: no --detach again
        self.assertRegex((self.dir / "phase1.pid").read_text(), r"^\d+\n$")
        self.assertEqual(stat.S_IMODE(self.dir.stat().st_mode), 0o700)

    def test_systemd_puts_it_in_a_scope_of_its_own(self):
        r = self.detach()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(wait_for(self.dir / "phase1.exit"), "0")
        words = (self.t / "systemd-run.log").read_text()
        self.assertRegex(words, r"^--scope --quiet --unit=bs1-phase1-\d{14} ")
        self.assertIn(" setsid -f ", f" {words}")

    def test_pid_1_by_its_executable(self):
        """KaOS: PID 1 is init, a link to dinit, whose rcboot.sh makes
        /run/systemd/system, with systemd-run there."""
        for exe1, scope in (("/usr/bin/dinit", False), ("/usr/bin/dinit (deleted)", False), ("/usr/lib/systemd/systemd", True)):
            with self.subTest(exe1=exe1):
                (self.t / "systemd-run.log").unlink(missing_ok=True)
                r = self.detach(exe1=exe1)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(wait_for(self.dir / "phase1.exit"), "0")
                self.assertEqual((self.t / "systemd-run.log").exists(), scope)
        # The directory says nothing: nothing in BackShot1 asks for it.
        # (bs1-all is a directory, BackShot1All's own scripts.)
        for f in sorted(f for f in (*BS1.glob("bs1-*"), *(BS1 / "bs1-all").iterdir()) if f.is_file()):
            code = [ln for ln in f.read_text().splitlines() if not ln.lstrip().startswith("#")]
            # (/run/systemd/system-generators, gpt-auto's, is another directory.)
            self.assertFalse([ln for ln in code if re.search(r"/run/systemd/system(?![-\w])", ln)], f.name)

    def test_without_systemd_setsid_alone(self):
        r = self.detach(systemd=False)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(wait_for(self.dir / "phase1.exit"), "0")
        self.assertFalse((self.t / "systemd-run.log").exists())

    def test_freebsd_by_daemon(self):
        r = self.detach(ostype="freebsd14.3")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(wait_for(self.dir / "phase1.exit"), "0")
        self.assertTrue((self.t / "daemon.log").read_text().startswith(f"-o {self.dir}/phase1.out "))
        self.assertIn("RUN=gentoo-2.18-20261213-101010", (self.dir / "phase1.out").read_text())
        self.assertFalse((self.t / "systemd-run.log").exists())

    def test_a_second_is_refused_while_the_first_runs(self):
        self.dir.mkdir(parents=True)
        (self.dir / "phase1.pid").write_text(f"{os.getpid()}\n")
        (self.dir / "phase1.out").write_text("the first one's\n")
        r = self.detach()
        self.assertEqual(r.returncode, 2)
        self.assertIn(f"running already (pid {os.getpid()})", r.stderr)
        self.assertEqual((self.dir / "phase1.out").read_text(), "the first one's\n")
        self.assertFalse((self.t / "systemd-run.log").exists())

    def test_an_ended_one_is_replaced(self):
        self.dir.mkdir(parents=True)
        (self.dir / "phase1.pid").write_text(f"{os.getpid()}\n")
        (self.dir / "phase1.exit").write_text("1\n")
        (self.dir / "phase1.out").write_text("the last one's\n")
        r = self.detach()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(wait_for(self.dir / "phase1.exit"), "0")
        self.assertNotIn("the last one's", (self.dir / "phase1.out").read_text())

    def test_not_on_puppy(self):
        r = self.detach(FAKE_PUPPY="1")
        self.assertEqual(r.returncode, 2)
        self.assertIn("save layer", r.stderr)
        self.assertFalse(self.dir.exists())

    def test_not_on_easyos(self):
        # is_puppy is false on EasyOS (bs1-common), whose /run is in its
        # session, on the working partition phase 1 backs up.
        r = self.detach(FAKE_EASYOS="1")
        self.assertEqual(r.returncode, 2)
        self.assertIn("EasyOS", r.stderr)
        self.assertFalse(self.dir.exists())

    def test_backup_parses_detach_first(self):
        """--detach is handled before the traps and hold_awake, and alone."""
        text = (BS1 / "bs1-backup").read_text()
        at = text.index("if [[ ${1:-} == --detach ]]; then")
        self.assertLess(at, text.index("rawvol_unstage; rawpart_unstage; drop_tree || exit 1' EXIT"))
        self.assertLess(at, text.index("\nhold_awake "))
        self.assertIn('phase1_detach "$SYS_RUN/backotter" "$(readlink -f "$0")"', text)


# ssh's last word is the command; the fake answers as the machine would.
SSH = r"""#!/bin/bash
for a; do l=$a; done
printf '%s\n' "$l" >>"$T/ssh.log"
case $l in
*'bs1-backup" --detach'*) echo "started: output in /run/backotter/phase1.out" ;;
*phase1.exit*)
    n=$(cat "$T/polls" 2>/dev/null || echo 0); echo $((n + 1)) >"$T/polls"
    [ "$n" -lt "${POLLS_EMPTY:-1}" ] || cat "$T/exit" 2>/dev/null ;;
*'tail -n 30'*) cat "$T/tail" ;;
*' -s') cat >/dev/null; cat "$T/info" ;;
*) ;;
esac
exit 0
"""


@unittest.skipUnless(BASH, "needs bash")
class Controller(unittest.TestCase):
    """backshot1 phase1 --detach and cycle --phase1, with a fake ssh."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-p1c-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        for d in ("bin", "keys", "state"):
            (self.t / d).mkdir()
        for f in ("id_ed25519", "known_hosts"):
            (self.t / "keys" / f).write_text("x\n")
        exe(self.t / "bin/ssh", SSH)
        exe(self.t / "bin/sleep", "#!/bin/sh\nexit 0\n")
        self.conf = self.t / "c.conf"
        self.conf.write_text("SOURCE_HOST=a100\nINTERNAL_SERIAL=S7XMNF0Y787118\nBACKUP_LABEL=bs1test\n")
        (self.t / "exit").write_text("0\n")
        (self.t / "tail").write_text("12:00:00 PHASE 1 OK: /mnt/bs1-backup/backshot1/runs/gentoo-2.18-20261213-101010\n"
                                     "UNLOCK=none\nRUN=gentoo-2.18-20261213-101010\n")

    def backshot1(self, *args, **env):
        r = subprocess.run([BASH, str(BS1 / "backshot1"), *args], capture_output=True, text=True, timeout=60,
                           stdin=subprocess.DEVNULL,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "BS1_CONF": str(self.conf),
                                # (The testbed's claim: here, never on Chopin.)
                                "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(self.t / "claims"),
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t), **env})
        log = (self.t / "ssh.log").read_text().splitlines() if (self.t / "ssh.log").exists() else []
        return r, log

    def test_detach_polls_and_prints_run(self):
        r, log = self.backshot1("phase1", "--detach", POLLS_EMPTY="3")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("RUN=gentoo-2.18-20261213-101010", r.stdout.splitlines())
        starts = [l for l in log if 'bs1-backup" --detach' in l]
        self.assertEqual(len(starts), 1)
        self.assertEqual(len([l for l in log if "cat /run/backotter/phase1.exit" in l]), 4)
        self.assertTrue(any("tail -n 30 /run/backotter/phase1.out" in l for l in log))

    def test_detach_passes_on_the_exit_status(self):
        (self.t / "exit").write_text("1\n")
        (self.t / "tail").write_text("12:00:00 STOPPED during \"preflight\": this is x, not a100\n")
        r, _ = self.backshot1("phase1", "--detach")
        self.assertEqual(r.returncode, 1)
        self.assertIn("STOPPED during", r.stdout)

    def test_detach_passed_without_run_is_a_failure(self):
        (self.t / "tail").write_text("something else\n")
        r, _ = self.backshot1("phase1", "--detach")
        self.assertEqual(r.returncode, 1)
        self.assertIn("no RUN= line", r.stderr)

    def test_limit_checked_before_anything_starts(self):
        r, log = self.backshot1("phase1", "--detach", BS1_PHASE1_LIMIT="2h")
        self.assertEqual(r.returncode, 1)
        self.assertIn("BS1_PHASE1_LIMIT is minutes", r.stderr)
        self.assertEqual(log, [])

    def test_unknown_option(self):
        for args in (("phase1", "--detatch"), ("phase1", "--detach", "x")):
            r, log = self.backshot1(*args)
            self.assertEqual(r.returncode, 1, args)
            self.assertIn("usage: backshot1 phase1 [--detach]", r.stderr)
            self.assertEqual(log, [])

    def test_foreground_unchanged(self):
        r, log = self.backshot1("phase1")
        self.assertEqual(r.returncode, 0, r.stderr)
        # machine_check, then phase 1.
        self.assertEqual(len(log), 2)
        self.assertTrue(log[0].endswith("|| exit 96"), log[0])
        self.assertTrue(log[1].endswith('exec bash "$d/backshot1/bs1-backup"'), log[1])

    def test_cycle_phase1_backs_up_then_reads_that_run(self):
        """cycle --phase1: phase1 --detach first, and the new run is the one
        the cycle checks (here refused as attended, before any round)."""
        (self.t / "info").write_text("unlock attended\nfirmware uefi\n")
        r, log = self.backshot1("cycle", "--phase1", "2", "--erase-serial", "S7XMNF0Y787118")
        self.assertEqual(r.returncode, 1)
        self.assertIn("gentoo-2.18-20261213-101010 is attended", r.stderr)
        self.assertIn("RUN=gentoo-2.18-20261213-101010", r.stdout)
        self.assertTrue(any('bs1-backup" --detach' in l for l in log))
        self.assertFalse(any("bs1-list" in l for l in log))    # no resolve_run
        self.assertFalse(any("bs1-to-stick" in l for l in log))

    def test_cycle_phase1_failed_is_no_cycle(self):
        (self.t / "exit").write_text("1\n")
        (self.t / "tail").write_text("STOPPED\n")
        r, log = self.backshot1("cycle", "--phase1", "2", "--erase-serial", "S7XMNF0Y787118")
        self.assertEqual(r.returncode, 1)
        self.assertIn("phase 1 failed: no cycle", r.stderr)
        self.assertFalse(any(l.endswith(" -s") for l in log))


class _Root:
    """bs1-qemu.py's Ssh, for phase1_detached: answers from a script of states."""

    def __init__(self, exit_after=2, backing_after=1, start_rc=0):
        self.base = ["ssh", "root@guest"]
        self.calls = []
        self.polls = 0
        self.exit_after = exit_after
        self.backing_after = backing_after
        self.start_rc = start_rc
        self.killed = False

    def run(self, command, timeout=3600):
        self.calls.append(command)
        if command.endswith("bs1-backup --detach"):
            return self.start_rc, "started\n"
        if command.startswith("cat /run/backotter/ssh.pid"):
            return 0, "4242\n"
        if command.startswith("grep -c '==== backing up'"):
            return 0, "1\n" if self.polls >= self.backing_after else "0\n"
        if command.startswith("kill -KILL"):
            self.killed = True
            return 0, ""
        if command == "cat /run/backotter/phase1.exit":
            self.polls += 1
            return (0, "0\n") if self.polls > self.exit_after else (1, "cat: no such file\n")
        if command.startswith("tail -n 40"):
            return 0, "UNLOCK=none\nRUN=gentoo-2.18-20261213-101010\n"
        return 0, ""

    def show(self, command, timeout=3600):
        return self.run(command, timeout)


class _Holder:
    """The connection that stays open, until the guest's sshd is killed."""

    def __init__(self, root):
        self.root = root
        self.returncode = None

    def poll(self):
        if self.root.killed:
            self.returncode = 255
        return self.returncode

    def wait(self, timeout=None):
        return self.poll()

    def kill(self):
        self.returncode = -9

    def communicate(self):
        return "", ""


class QemuDetach(unittest.TestCase):
    """bs1-qemu.py's phase1_detached."""

    @classmethod
    def setUpClass(cls):
        loader = importlib.machinery.SourceFileLoader("bs1_qemu_detach_under_test", str(BS1 / "bs1-qemu.py"))
        spec = importlib.util.spec_from_loader(loader.name, loader)
        cls.Q = importlib.util.module_from_spec(spec)
        loader.exec_module(cls.Q)

    def setUp(self):
        self.Q.fails.clear()
        p = mock.patch.object(self.Q.time, "sleep", lambda s: None)
        p.start()
        self.addCleanup(p.stop)

    def call(self, root, drop, popen=None):
        with mock.patch.object(self.Q.subprocess, "Popen", popen or (lambda *a, **k: _Holder(root))), redirect_stdout(io.StringIO()) as o:
            rc, out = self.Q.phase1_detached(root, drop)
        return rc, out, o.getvalue()

    def test_polled_to_its_exit(self):
        root = _Root()
        rc, out, _ = self.call(root, False)
        self.assertEqual(rc, 0)
        self.assertIn("RUN=gentoo-2.18-20261213-101010", out)
        self.assertEqual(root.polls, 3)
        self.assertEqual(self.Q.fails, [])
        self.assertFalse(root.killed)

    def test_ssh_drop_while_backing_up(self):
        root = _Root(exit_after=4, backing_after=2)
        seen = []

        def popen(cmd, **k):
            seen.append(cmd[-1])
            return _Holder(root)
        rc, out, said = self.call(root, True, popen)
        self.assertEqual(rc, 0, said)
        self.assertTrue(root.killed)
        self.assertIn("kill -KILL $(cat /run/backotter/ssh.pid)", root.calls)
        self.assertRegex(seen[0], r"bs1-backup --detach && echo \$PPID >/run/backotter/ssh.pid && exec sleep \d+$")
        self.assertEqual(self.Q.fails, [], said)
        self.assertIn("is dropped while it backs up", said)

    def test_ssh_drop_too_late_fails(self):
        root = _Root(exit_after=0, backing_after=10 ** 6)
        root.run = (lambda orig: lambda c, t=3600: (0, "0\nended\n") if c.startswith("grep -c") else orig(c, t))(root.run)
        _, _, said = self.call(root, True)
        self.assertIn("the SSH drop came while phase 1 ran (it ended first)", self.Q.fails, said)

    def test_failed_start_is_not_polled(self):
        root = _Root(start_rc=2)
        rc, _, _ = self.call(root, False)
        self.assertEqual(rc, 2)
        self.assertEqual(root.polls, 0)
        self.assertIn("the detached phase 1 starts", self.Q.fails)

    def test_ssh_drop_needs_detach(self):
        r = subprocess.run(["python3", "-B", str(BS1 / "bs1-qemu.py"), "i", "g", "t", "w", "--ssh-drop"],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 2)
        self.assertIn("--ssh-drop needs --detach", r.stderr)


if __name__ == "__main__":
    unittest.main()
