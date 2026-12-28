"""Unit tests of the FreeBSD launcher, bko-rescue-gui-x, without X: a fake
Xorg, xsetroot, sysctl, vidcontrol and id on its PATH, and a fake skin
(a bko_rescue_gui package of a few lines, run by this Python).

    python3 -m unittest -v tests.test_launcher

Stdlib only, no Qt, so it runs on the Mac and on Linux too; on FreeBSD
(bsd-guest.sh's `launcher` step) it is the shell that matters there.
What only a real X server can show is in bsd-screen.py.
"""

import errno
import fcntl
import os
import re
import shlex
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tempfile
import termios
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
LAUNCHER = HERE.parent / "bko-rescue-gui-x"

# Every fake notes its call in $T/calls.
STUBS = {
    "id": 'echo "${FAKE_UID:-0}"',
    "sysctl": '[ "$*" = "-n machdep.bootmethod" ] && echo "${FAKE_BOOT-BIOS}"',
    # The console on the screen: 3, or what a test wrote to $T/active.
    "vidcontrol": '''
if [ "$1" = -i ]; then cat "$T/active" 2>/dev/null || echo 3; else echo "vidcontrol $*" >>"$T/calls"; fi''',
    "xrefresh": 'echo "xrefresh DISPLAY=$DISPLAY" >>"$T/calls"',
    "xsetroot": 'echo "xsetroot $* DISPLAY=$DISPLAY XAUTHORITY=$XAUTHORITY" >>"$T/calls"; exit "${FAKE_XSETROOT:-0}"',
    "Xorg": r'''
echo "Xorg $*" >>"$T/calls"
echo "$(ulimit -Sc) $(ulimit -Hc)" >"$T/x-core"
trap 'echo "Xorg TERM" >>"$T/calls"; [ "${FAKE_X:-}" = stubborn ] || exit 0' TERM
log=
# No shift: FreeBSD's ps would show the arguments without what it takes out.
last=
for a; do [ "$last" = -logfile ] && log=$a; last=$a; done
printf '\t(WW) warning, (EE) error, (NI) not implemented\n' >"$log"
case ${FAKE_X:-ok} in
    fail) printf '[1] (EE) \n[1] (EE) Unable to locate/open config directory: "/x"\n[1] (EE) no \033[31mscreens found\n' >>"$log"; echo "Fatal server error" >&2; exit 1 ;;
    quiet) echo "ld-elf.so.1: libfoo not found" >&2; exit 1 ;;
    mute) ;;
    *) echo 7 >&3 ;;
esac
n=0
while [ $n -lt 300 ]; do
    [ -e "$T/x-dies" ] && exit 0
    sleep 0.1; n=$((n + 1))
done
''',
}

# The fake skin: FAKE_SKIN is Python run by its main(), after the ready file.
SKIN = '''
import os, signal, subprocess, sys, time
def main():
    T = os.environ["T"]
    def note(s):
        with open(T + "/calls", "a") as f:
            f.write(s + "\\n")
    env = {k: os.environ.get(k) for k in ("DISPLAY", "XAUTHORITY", "QT_QPA_PLATFORM", "QT_QUICK_BACKEND",
                                          "QT_ENABLE_HIGHDPI_SCALING", "LANG", "DBUS_SESSION_BUS_ADDRESS")}
    mask = os.umask(0); os.umask(mask)
    note("skin %r" % sys.argv)
    note("skin env %r" % env)
    note("skin umask %o session %s int %s" % (mask, os.getsid(0) == os.getpid(),
         signal.getsignal(signal.SIGINT) == signal.SIG_DFL))
    if "NEVER" not in os.environ:
        open(sys.argv[sys.argv.index("--ready-file") + 1], "w").close()
    exec(os.environ.get("FAKE_SKIN", ""), globals(), locals())
    return 0
'''


def lib(code, env=None):
    """Runs `code` with the launcher's functions."""
    return subprocess.run(["sh", "-c", ". %s; %s" % (shlex.quote(str(LAUNCHER)), code)],
                          env=dict(os.environ, BKO_GUI_X_LIB="1", **(env or {})),
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)


NOTE = lib("console_note").stdout.decode()    # what the console says while X runs


class Parts(unittest.TestCase):
    def test_driver_for(self):
        for method, driver in (("BIOS", "vesa"), ("UEFI", "scfb"), ("", ""), ("PVH", ""), ("bios", "")):
            r = lib("driver_for '%s'" % method)
            self.assertEqual((r.stdout.decode().strip(), r.returncode), (driver, 0 if driver else 1), method)

    def test_xorg_conf(self):
        for driver in ("vesa", "scfb"):
            conf = lib("xorg_conf " + driver).stdout.decode()
            self.assertEqual(re.findall(r'^ *Driver "(.*)"$', conf, re.M), [driver])
            for want in ('Option "AutoAddGPU" "false"', 'Option "DontZap" "true"',
                         'Option "DontVTSwitch" "false"', 'Disable "glx"', "DefaultDepth 24"):
                self.assertIn(want, conf)
            self.assertEqual(len(re.findall(r"^Section", conf, re.M)), len(re.findall(r"^EndSection$", conf, re.M)))

    def test_cookie(self):
        with tempfile.TemporaryDirectory() as d:
            for name in ("a", "b"):
                self.assertEqual(lib("umask 022; make_cookie %s/%s" % (shlex.quote(d), name)).returncode, 0)
            a, b = (Path(d, n).read_bytes() for n in "ab")
            self.assertEqual(stat.S_IMODE(os.stat(Path(d, "a")).st_mode), 0o600)
            head = b"\xff\xff" + b"\0\0" + b"\0\0" + b"\0\x12MIT-MAGIC-COOKIE-1" + b"\0\x10"
            self.assertEqual((a[:-16], b[:-16], len(a)), (head, head, len(head) + 16))
            self.assertNotEqual(a[-16:], b[-16:], "a fresh cookie each time")
            self.assertNotEqual(lib("make_cookie %s/no/dir" % shlex.quote(d)).returncode, 0)

    def test_printable(self):
        r = lib(r"printf 'a\033[31mb\tc\r\n\302\233d\n' | printable")
        self.assertEqual(r.stdout, b"a[31mb\tc\nd\n")

    def test_console_note_fits(self):
        self.assertTrue(all(len(line) < 80 for line in NOTE.split("\n")), NOTE)

    def test_python(self):
        self.assertEqual(lib("find_python", {"BKO_GUI_PYTHON": "/x/py"}).stdout, b"/x/py\n")


class Launch(unittest.TestCase):
    """main(), from its arguments to its exit code."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="gui-x-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        for name, body in STUBS.items():
            p = self.t / "bin" / name
            p.write_text("#!/bin/sh\n" + body + "\n")
            p.chmod(0o755)
        (self.t / "here" / "bko_rescue_gui").mkdir(parents=True)
        (self.t / "here" / "bko_rescue_gui" / "__init__.py").write_text("")
        (self.t / "here" / "bko_rescue_gui" / "main.py").write_text(SKIN)
        self.dir = self.t / "run" / "gui"
        self.calls_file = self.t / "calls"

    def start(self, *args, secs="", **env):
        # The launcher's name as $0, which another_runs looks for in ps:
        # `shift` takes $1 out of the argv that FreeBSD's ps shows.
        code = ('. "$1"; shift; PATH=$T/bin:$PATH; DIR=$T/run/gui; CONSOLE=/dev/null; X_TTY=${FAKE_TTY:-/dev/null}; here=$T/here; '
                "X_SECS=5 FRAME_SECS=10 RESCUE_SECS=5 KILL_SECS=2 ORPHAN_SECS=1; %s; main \"$@\"" % (secs or ":"))
        e = {"PATH": os.environ["PATH"], "T": str(self.t), "BKO_GUI_X_LIB": "1", "BKO_GUI_PYTHON": sys.executable}
        e.update({k: str(v) for k, v in env.items()})
        p = subprocess.Popen(["sh", "-c", "umask 022; " + code, "bko-rescue-gui-x", str(LAUNCHER)] + list(args), env=e,
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.addCleanup(lambda: (p.poll() is None and p.kill(), p.stdout.close(), p.stderr.close(), p.wait()))
        return p

    def run_it(self, *args, **kw):
        p = self.start(*args, **kw)
        out, err = p.communicate(timeout=60)
        self.out, self.err = out.decode(), err.decode()
        if args[:1] != ("--help",):
            self.assertIn(self.out, ("", NOTE))
        return p.returncode

    def calls(self):
        return self.calls_file.read_text().splitlines() if self.calls_file.exists() else []

    def until(self, cond, what, secs=20):
        end = time.monotonic() + secs
        while not cond():
            self.assertLess(time.monotonic(), end, "timed out: %s; calls %r" % (what, self.calls()))
            time.sleep(0.05)

    def check_clean(self):
        """No X, back on the console, no cookie and no pid file."""
        self.assertIn("Xorg TERM", self.calls())
        self.assertEqual(self.calls()[-1], "vidcontrol -s 3")
        self.assertEqual(sorted(n for n in os.listdir(self.dir) if n == "cookie" or n.endswith(".pid")), [])

    # -- the skin's ends

    def test_exit_codes(self):
        for skin, code in (("sys.exit(20)", 20), ("sys.exit(21)", 21), ("", 0)):
            with self.subTest(skin):
                self.calls_file.unlink(missing_ok=True)
                self.assertEqual(self.run_it(FAKE_SKIN=skin), code)
                self.assertEqual(self.err, "")
                self.check_clean()

    def test_skin_fails(self):
        for skin, status in (("print('the \\033[1mreason', file=sys.stderr); sys.exit(1)", 1), ("sys.exit(2)", 2),
                             ("os.kill(os.getpid(), 9)", 137), ("os.kill(os.getpid(), 11)", 139)):
            with self.subTest(skin):
                self.calls_file.unlink(missing_ok=True)
                self.assertEqual(self.run_it(FAKE_SKIN=skin), 1)
                self.assertIn("the skin ended with status %d\n" % status, self.err)
                self.assertIn("the logs are in %s" % self.dir, self.err)
                self.assertEqual("  the [1mreason\n" in self.err, status == 1)
                self.check_clean()

    def test_skin_ends_before_a_frame(self):
        self.assertEqual(self.run_it(NEVER=1, FAKE_SKIN="sys.exit(1)"), 1)
        self.assertIn("the skin ended with status 1", self.err)
        self.check_clean()

    def test_no_frame(self):
        self.assertEqual(self.run_it(NEVER=1, secs="FRAME_SECS=1", FAKE_SKIN="time.sleep(30)"), 1)
        self.assertIn("the skin drew nothing within 1 s", self.err)
        self.check_clean()

    # -- what they are started with

    def test_started_with(self):
        self.assertEqual(self.run_it("--debug", "--rescue", "/x y", "--", "--dry-run", "a b"), 0)
        self.assertEqual(self.out, NOTE)
        calls = self.calls()
        d = self.dir
        self.assertEqual((self.t / "x-core").read_text(), "0 0\n", "typed secrets pass through Xorg: no core file")
        self.assertEqual(calls[0], (
            "Xorg -displayfd 3 -config {0}/xorg.conf -configdir {0}/xorg.conf.d -logfile {0}/Xorg.log "
            "-auth {0}/cookie -nolisten tcp -noreset -s 0 -dpms -dpi 96 vt9").format(d))
        self.assertIn("xsetroot -solid #1F2937 -cursor_name left_ptr DISPLAY=:7 XAUTHORITY=%s/cookie" % d, calls)
        self.assertIn("skin %r" % ["bko-rescue-gui", "--ready-file", "%s/ready" % d, "--debug", "--rescue", "/x y",
                                   "--", "--dry-run", "a b"], calls)
        self.assertIn("skin env %r" % {
            "DISPLAY": ":7", "XAUTHORITY": "%s/cookie" % d, "QT_QPA_PLATFORM": "xcb", "QT_QUICK_BACKEND": "software",
            "QT_ENABLE_HIGHDPI_SCALING": "0", "LANG": "C.UTF-8", "DBUS_SESSION_BUS_ADDRESS": "disabled:"}, calls)
        # bko-rescue restores files: it must not inherit the launcher's mask.
        self.assertIn("skin umask 22 session True int True", calls)
        self.assertEqual(os.listdir(d / "xorg.conf.d"), [])
        for p, mode in ((d, 0o700), (d.parent, 0o700)):
            self.assertEqual(stat.S_IMODE(os.stat(p).st_mode), mode, p)

    def test_driver(self):
        for args, boot, driver in (((), "BIOS", "vesa"), ((), "UEFI", "scfb"), (("--driver", "scfb"), "BIOS", "scfb"),
                                   (("--driver", "vesa"), "", "vesa")):
            with self.subTest(boot=boot, args=args):
                self.assertEqual(self.run_it(*args, FAKE_BOOT=boot), 0)
                self.assertIn('Driver "%s"' % driver, (self.dir / "xorg.conf").read_text())

    def test_no_xsetroot_no_matter(self):
        self.assertEqual(self.run_it(FAKE_XSETROOT=1), 0)

    def test_keys_behind_x_are_thrown_away(self):
        """A fifo for X's terminal: what comes there is read, and the
        reader ends with the launcher."""
        tty = self.t / "tty"
        os.mkfifo(tty)
        p = self.start(FAKE_TTY=tty, FAKE_SKIN="time.sleep(30)")
        self.until(lambda: any(c.startswith("skin umask") for c in self.calls()), "the skin")
        fd = os.open(tty, os.O_RDWR)
        os.write(fd, b"hunter2")
        self.until(lambda: struct.unpack("i", fcntl.ioctl(fd, termios.FIONREAD, b"\0" * 4))[0] == 0, "a reader")
        p.terminate()
        self.assertEqual(p.wait(20), 143)
        os.close(fd)
        with self.assertRaises(OSError) as e:
            os.close(os.open(tty, os.O_WRONLY | os.O_NONBLOCK))
        self.assertEqual(e.exception.errno, errno.ENXIO, "no reader left")

    def test_repaints_after_a_console_switch(self):
        """Twice each time X's terminal is back on the screen, not before, and
        not at once: the kernel would paint over it."""
        p = self.start(FAKE_SKIN="time.sleep(30)")
        self.until(lambda: any(c.startswith("skin umask") for c in self.calls()), "the skin")
        active = self.t / "active"

        def switch(vt):
            active.with_suffix(".new").write_text("%d\n" % vt)
            active.with_suffix(".new").rename(active)

        def drawn():
            return self.calls().count("xrefresh DISPLAY=:7")
        for vt, n in ((9, 0), (1, 0), (9, 2), (1, 2)):
            switch(vt)
            time.sleep(2.5)
            self.assertEqual(drawn(), n, vt)
        # As fast as a hand can do it: away for half a second.
        switch(9)
        time.sleep(2.5)
        switch(1)
        time.sleep(0.5)
        switch(9)
        back = time.monotonic()
        self.until(lambda: drawn() == 5, "a redraw after a short look away", 3)
        self.assertGreater(time.monotonic() - back, 0.15)
        self.until(lambda: drawn() == 6, "the second one", 5)
        p.terminate()
        self.assertEqual(p.wait(20), 143)

    # -- refusals, before anything is started

    def test_refusals(self):
        for args, env, code, words in (
                (("--driver", "nv"), {}, 2, "--driver: vesa or scfb"), (("--driver",), {}, 2, "usage:"),
                ((), {"FAKE_BOOT": "PVH"}, 1, 'machdep.bootmethod is "PVH"'),
                ((), {"FAKE_BOOT": ""}, 1, 'machdep.bootmethod is ""'), ((), {"FAKE_UID": 1001}, 1, "root")):
            with self.subTest(args=args, env=env):
                self.assertEqual(self.run_it(*args, **env), code)
                self.assertIn(words, self.err)
                self.assertEqual((self.calls(), self.out), ([], ""))

    def test_help(self):
        self.assertEqual(self.run_it("--help"), 0)

    def test_no_xorg(self):
        (self.t / "bin" / "Xorg").unlink()
        if shutil.which("Xorg", path="/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin"):
            self.skipTest("this system has a real Xorg")
        self.assertEqual(self.run_it(), 1)
        self.assertIn("no Xorg", self.err)

    def test_already_running(self):
        p = self.start(FAKE_SKIN="time.sleep(30)")
        self.until(lambda: any(c.startswith("skin umask") for c in self.calls()), "the first skin")
        self.assertEqual(self.run_it(), 1)
        self.assertIn("already running (pid %d)" % p.pid, self.err)
        self.assertTrue((self.dir / "cookie").exists(), "the first one's files left alone")
        p.terminate()
        self.assertEqual(p.wait(20), 143)

    def test_stale_pid_file(self):
        self.dir.mkdir(parents=True)
        for name in ("launcher", "xorg", "skin"):
            (self.dir / (name + ".pid")).write_text("%d\n" % os.getpid())   # alive, but another program
        self.assertEqual(self.run_it(), 0)

    def test_launcher_was_killed(self):
        """Its Xorg, skin and bko-rescue live on: a new start says so and
        touches nothing, until the last of them has ended."""
        p = self.start(FAKE_SKIN="subprocess.Popen(['sh', '-c', 'while [ ! -e $T/rescue-ends ]; do sleep 0.1; done']); "
                                 "time.sleep(60)")
        self.addCleanup(lambda: [(self.t / n).touch() for n in ("x-dies", "rescue-ends")])
        self.until(lambda: any(c.startswith("skin umask") for c in self.calls()), "the first skin")
        xorg, skin = (int((self.dir / (n + ".pid")).read_text()) for n in ("xorg", "skin"))
        p.kill()
        p.wait(20)
        files, calls = sorted(os.listdir(self.dir)), self.calls()

        def refused(words):
            self.assertEqual((self.run_it(), self.out), (1, ""))
            self.assertIn("still running are: %s\n" % words, self.err)
            self.assertEqual((sorted(os.listdir(self.dir)), self.calls()), (files, calls))
        refused("Xorg (pid %d), the skin (pid %d)" % (xorg, skin))
        os.kill(xorg, signal.SIGKILL)
        os.kill(skin, signal.SIGKILL)
        time.sleep(0.5)
        rescue = subprocess.run(["pgrep", "-g", str(skin)], stdout=subprocess.PIPE).stdout.decode().split()
        self.assertTrue(rescue)
        self.assertEqual(self.run_it(), 1)
        self.assertIn("still running are: bko-rescue (pid %s" % rescue[0], self.err)
        (self.t / "rescue-ends").touch()
        time.sleep(1)
        self.assertEqual(self.run_it(), 0)

    # -- X's ends

    def test_x_fails(self):
        self.assertEqual(self.run_it(FAKE_X="fail"), 1)
        self.assertIn("Xorg (vesa) didn't start\n  [1] (EE) no [31mscreens found\n", self.err)
        self.assertNotIn("(WW)", self.err)
        self.assertFalse(any(c.startswith("skin") for c in self.calls()))
        self.assertEqual(self.calls()[-1], "vidcontrol -s 3")
        self.assertEqual(self.run_it(FAKE_X="quiet"), 1)
        self.assertIn("libfoo not found", self.err, "with nothing in the log, what it printed")

    def test_x_mute(self):
        self.assertEqual(self.run_it(FAKE_X="mute", secs="X_SECS=1"), 1)
        self.assertIn("gave no display within 1 s", self.err)
        self.check_clean()

    def test_x_dies_and_the_skin_with_it(self):
        self.assertEqual(self.run_it(FAKE_SKIN="open(T + '/x-dies', 'w').close(); time.sleep(0.5); sys.exit(1)"), 1)
        self.assertIn("Xorg ended with status 0 while the skin was running", self.err)
        self.assertEqual(self.calls()[-1], "vidcontrol -s 3")

    def test_x_dies_and_the_skin_stays(self):
        self.assertEqual(self.run_it(FAKE_SKIN="open(T + '/x-dies', 'w').close(); time.sleep(30)"), 1)
        self.assertIn("Xorg ended with status 0 while the skin was running", self.err)

    def test_killed_x_leaves_no_picture(self):
        """Only vesa needs it, and only before the switch to the console."""
        for boot, runs in (("BIOS", 2), ("UEFI", 1)):
            with self.subTest(boot):
                self.calls_file.unlink(missing_ok=True)
                self.assertEqual(self.run_it(
                    FAKE_BOOT=boot, FAKE_SKIN="os.kill(int(open(T + '/run/gui/xorg.pid').read()), 9); sys.exit(1)"), 1)
                self.assertIn("Xorg ended with status 137 while the skin was running", self.err)
                calls = [c.split()[0] + c.split()[1] for c in self.calls() if c.startswith(("Xorg", "vidcontrol"))]
                self.assertEqual(calls, ["Xorg-displayfd"] * runs + ["XorgTERM"] * (runs - 1) +
                                 ["vidcontrol-s"])

    def test_stubborn_x_is_killed(self):
        start = time.monotonic()
        self.assertEqual(self.run_it(FAKE_X="stubborn", secs="KILL_SECS=1"), 0)
        self.assertLess(time.monotonic() - start, 15)
        self.check_clean()

    # -- signals, and bko-rescue's own end

    def test_signals(self):
        for sig in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM):
            with self.subTest(sig=sig):
                self.calls_file.unlink(missing_ok=True)
                p = self.start(FAKE_SKIN="time.sleep(30)")
                self.until(lambda: any(c.startswith("skin umask") for c in self.calls()), "the skin")
                skin = int((self.dir / "skin.pid").read_text())
                p.send_signal(sig)
                self.assertEqual(p.wait(20), 128 + sig)
                self.assertRaises(ProcessLookupError, os.kill, skin, 0)
                self.check_clean()

    ORPHAN = ("subprocess.Popen(['sh', '-c', 'trap \"\" TERM; sleep %s; echo rescue ended >>$T/calls']); "
              "os.kill(os.getpid(), 9)")

    def test_waits_for_bko_rescue(self):
        self.assertEqual(self.run_it(FAKE_SKIN=self.ORPHAN % 2), 1)
        calls = self.calls()
        self.assertLess(calls.index("rescue ended"), calls.index("Xorg TERM"), "bko-rescue ends first")
        self.assertNotIn("still running", self.err)

    def test_leaves_bko_rescue_alone(self):
        self.assertEqual(self.run_it(FAKE_SKIN=self.ORPHAN % 4, secs="RESCUE_SECS=1"), 1)
        self.assertRegex(self.err, r"still running after 1 s, and left alone: \d+")
        self.assertNotIn("rescue ended", self.calls())
        self.until(lambda: "rescue ended" in self.calls(), "the orphan to end by itself")


if __name__ == "__main__":
    unittest.main()
