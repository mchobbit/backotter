"""stick/boot-test.py's Console on a serial port that stalls (the netbsd-uefi flake, 2026-11-27),
and testvm/holttest1d/img-boot.py's console (HoltTest's +img rescuer) on one.

NetBSD's com(4) on QEMU's 16550 now and then stops taking the port's interrupt: what the guest
prints, or what was typed to it, waits until another byte reaches the port.  A fake guest here
holds its answer until it gets one, as the stalled console did.
"""
import contextlib
import importlib.util
import io
import os
import signal
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
WT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))


def load_boot_test():
    spec = importlib.util.spec_from_file_location("boot_test_console", os.path.join(WT, "stick", "boot-test.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


# A guest whose console prints BEFORE, then nothing until a byte in WAKE arrives, then AFTER.
GUEST = r"""
import os, sys
before, wake, after = (a.encode().decode("unicode_escape").encode("latin-1") for a in sys.argv[1:4])
os.write(1, before)
while True:
    b = os.read(0, 1)
    if not b:
        sys.exit(0)
    if b in wake:
        os.write(1, after)
"""

# A guest whose console prints BEFORE, and answers each ^T with NetBSD's status line only; after
# the Nth ^T it prints AFTER on its own, DELAY s later: a check that was slow, not stalled.
SLOW_GUEST = r"""
import os, sys, time
before, after = (a.encode().decode("unicode_escape").encode("latin-1") for a in sys.argv[1:3])
n, delay = int(sys.argv[3]), float(sys.argv[4])
os.write(1, before)
seen = 0
while True:
    b = os.read(0, 1)
    if not b:
        sys.exit(0)
    if b == b"\x14":
        os.write(1, b"load: 0.00  cmd: sh 1139 [wait] 0.00u 0.00s 0% 1520k\r\n")
        seen += 1
        if seen == n:
            time.sleep(delay)
            os.write(1, after)
"""


class StalledConsole(unittest.TestCase):
    def setUp(self):
        self.bt = load_boot_test()
        self.bt.QUIET_S = 0.5
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def guest(self, before, wake, after):
        p = subprocess.Popen([sys.executable, "-c", GUEST, before, wake, after],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.addCleanup(lambda: (p.kill(), p.wait(), p.stdin.close(), p.stdout.close()))
        log = open(os.path.join(self.tmp.name, "log"), "wb")
        self.addCleanup(log.close)
        return p, log

    def test_a_check_whose_answer_waits_for_another_byte(self):
        # The check line typed, its answer stuck in the guest until ^T (NetBSD's status character).
        p, log = self.guest("check x 'true'\\r\\n", "\\x14", "load: 0.00  cmd: sh 1139 [ttyin]\\r\\nBKO-CHECK x ok \\r\\n")
        con = self.bt.Console(p, log, nudge=self.bt.NUDGE.get("netbsd"))
        self.assertEqual(con.expect(self.bt.re.compile(rb"BKO-CHECK x .*\n"), timeout=5), 0)
        self.assertEqual(len(con.notes), 1)
        self.assertIn("quiet", con.notes[0])
        self.assertTrue(con.notes[0].startswith("stall woken: "), con.notes[0])

    def test_a_prompt_with_a_syslog_line_after_it(self):
        # "backotter# " and then login's syslog line from ttyE1: the prompt is no longer the last
        # thing printed, and only a fresh one (Enter at an idle prompt) matches.
        p, log = self.guest("backotter# Nov 27 17:23:40 backotter login: root on tty ttyE1\\r\\r\\n", "\\r",
                            "\\r\\nbackotter# ")
        con = self.bt.Console(p, log, nudge=self.bt.NUDGE.get("netbsd"))
        self.assertEqual(con.expect(self.bt.PROMPT, timeout=5, nudge="\r"), 0)
        self.assertEqual(len(con.notes), 1)
        # Any idle shell answers Enter: the prompt had come, so nothing was held back.
        self.assertTrue(con.notes[0].startswith("slow, no stall: "), con.notes[0])

    def test_a_prompt_held_back_until_enter_is_a_stall(self):
        p, log = self.guest("1\\r\\n", "\\r", "backotter# \\r\\nbackotter# ")
        con = self.bt.Console(p, log, nudge=self.bt.NUDGE.get("netbsd"))
        self.assertEqual(con.expect(self.bt.PROMPT, timeout=5, nudge="\r"), 0)
        self.assertTrue(con.notes[0].startswith("stall woken: "), con.notes[0])

    def test_a_check_that_is_only_slow_is_no_stall(self):
        # ^T gets the status line at once; the answer comes on its own, later than WOKEN_S.
        self.bt.QUIET_S, self.bt.WOKEN_S = 1.5, 0.3
        p = subprocess.Popen([sys.executable, "-c", SLOW_GUEST, "check x 'true'\\r\\n", "BKO-CHECK x ok \\r\\n", "2", "0.8"],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.addCleanup(lambda: (p.kill(), p.wait(), p.stdin.close(), p.stdout.close()))
        log = open(os.path.join(self.tmp.name, "log"), "wb")
        self.addCleanup(log.close)
        con = self.bt.Console(p, log, nudge=self.bt.NUDGE.get("netbsd"))
        self.assertEqual(con.expect(self.bt.re.compile(rb"BKO-CHECK x .*\n"), timeout=10), 0)
        self.assertEqual(len(con.notes), 1, con.notes)
        self.assertTrue(con.notes[0].startswith("slow, no stall: "), con.notes[0])
        self.assertIn("nudged 2 time(s)", con.notes[0])

    def test_the_status_line_alone_is_not_an_answer(self):
        st = self.bt.STATUS_LINE
        for text in (b"load: 0.00  cmd: sh 1139 [ttyin] 0.00u 0.00s 0% 1520k\r\n",
                     b"^T\r\nload: 0.10  cmd: sleep 12 [nanosleep] 0.00u 0.00s 0% 1220k\r\n", b"load: 0.00  cmd: s"):
            self.assertEqual(st.sub(b"", text).strip(), b"", text)
        self.assertEqual(st.sub(b"", b"load: 0.00  cmd: sh 1 [ttyin]\r\nBKO-CHECK x ok \r\n").strip(), b"BKO-CHECK x ok")

    def test_a_console_that_stays_silent_is_named(self):
        p, log = self.guest("check x 'true'\\r\\n", "", "")
        con = self.bt.Console(p, log, nudge=self.bt.NUDGE.get("netbsd"))
        with self.assertRaises(TimeoutError) as cm:
            con.expect(self.bt.re.compile(rb"BKO-CHECK x .*\n"), timeout=2)
        self.assertIn("stayed silent through", str(cm.exception))
        self.assertEqual(con.notes, [str(cm.exception)])

    def test_the_boot_wait_is_not_nudged(self):
        # Before BackOtter's menu, a key would stop the boot loader's countdown.
        p, log = self.guest(">> NetBSD/x86 EFI Boot\r\n", "\x14\r", "Choose [1-4]: ")
        con = self.bt.Console(p, log, nudge=self.bt.NUDGE.get("netbsd"))
        with self.assertRaises(TimeoutError):
            con.expect(self.bt.MENU, timeout=1.5, nudge="")
        self.assertEqual(con.notes, [])

    def test_other_platforms_are_not_nudged(self):
        self.assertEqual(set(self.bt.NUDGE), {"netbsd"})
        p, log = self.guest("check x 'true'\\r\\n", "\\x14\\r", "BKO-CHECK x ok \\r\\n")
        con = self.bt.Console(p, log, nudge=self.bt.NUDGE.get("linux"))
        with self.assertRaises(TimeoutError):
            con.expect(self.bt.re.compile(rb"BKO-CHECK x .*\n"), timeout=1.5)
        self.assertEqual(con.notes, [])


def load_img_boot():
    spec = importlib.util.spec_from_file_location("img_boot_console", os.path.join(WT, "testvm", "holttest1d", "img-boot.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


# A NetBSD rescuer at its serial menu, for img-boot.py: silent a while before the menu (anything it
# gets then is written to SEEN as "early"), "Shell", a prompt hidden by a syslog line until Enter,
# then boot-test.py's way to the system's sh (TO_SH's line, its own prompt after it; argv 4, empty
# for none), the typed lines, and the sshd line's echo stuck until ^T, as the stalled console held it.
# Exits 0 once the echo is out, 3 when the wake never came (img-boot.py's status is the command's).
RESCUER = r"""
import os, select, sys, time
seen = open(sys.argv[1], "a")
def wait_for(want, secs):
    end, got = time.monotonic() + secs, b""
    while time.monotonic() < end:
        r, _, _ = select.select([0], [], [], 0.1)
        if r:
            b = os.read(0, 1)
            if not b:
                sys.exit(4)
            got += b
            if want in got:
                return got
    seen.write("never got %r\n" % want); seen.flush()
    sys.exit(3)
os.write(1, b">> NetBSD/x86 EFI Boot\r\n")
end = time.monotonic() + float(sys.argv[2])
while time.monotonic() < end:
    r, _, _ = select.select([0], [], [], 0.05)
    if r and os.read(0, 1):
        seen.write("early\n"); seen.flush()
os.write(1, b"BackOtter rescue stick (placeholder console) on backotter\r\n\r\nChoose [1-4]: ")
wait_for(b"1\n", 10)
if sys.argv[3] == "hidden":
    os.write(1, b"backotter# Nov 27 17:23:40 backotter login: root on tty ttyE1\r\r\n")
    wait_for(b"\r", 10)
os.write(1, b"\r\nbackotter# ")
if sys.argv[4]:
    wait_for(sys.argv[4].encode() + b"\n", 10)
    os.write(1, b"\r\nbackotter# ")
wait_for(b"echo BKO-IMG-SSHD-$?\n", 20)
wait_for(b"\x14", 20)
os.write(1, b"load: 0.00  cmd: sh 1139 [ttyin]\r\nBKO-IMG-SSHD-0\r\nbackotter# ")
seen.write("woken\n"); seen.flush()
time.sleep(0.3)
"""


class ImgBootOnAStalledConsole(unittest.TestCase):
    """img-boot.py (HoltTest's +img) gives a NetBSD rescuer boot-test.py's nudge: none before the
    menu, Enter for the prompt, ^T while it waits for sshd's BKO-IMG-SSHD echo; the notes on
    stderr (ht1's $log.vm-run)."""

    def setUp(self):
        self.bt = load_boot_test()
        self.bt.QUIET_S = 0.5
        self.m = load_img_boot()
        self.m.load_boot_test = lambda: self.bt
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        old = signal.getsignal(signal.SIGTERM)
        self.addCleanup(signal.signal, signal.SIGTERM, old)

    def run_main(self, plat, quiet_before_menu=1.6, prompt="hidden"):
        t = self.tmp.name
        key = os.path.join(t, "k.pub")
        with open(key, "w") as f:
            f.write("ssh-" + "ed25519 AAAA t2\n")
        seen = os.path.join(t, "seen")
        argv = ["img-boot.py", os.path.join(t, "console.log"), plat, key, "--",
                sys.executable, "-c", RESCUER, seen, str(quiet_before_menu), prompt,
                self.bt.TO_SH.get(plat, "")]
        out = io.StringIO()
        old = sys.argv
        sys.argv = argv
        try:
            with contextlib.redirect_stderr(out):
                rc = self.m.main()
        finally:
            sys.argv = old
        with open(seen) as f:
            return rc, f.read(), out.getvalue()

    def nudges(self, out):
        """The notes on OUT, but the one that this console (from before RT13) gets: console-rescue not
        checked (test_console_rescue.py)."""
        return [x for x in out.splitlines() if x.startswith("note: ") and not x.startswith("note: console-rescue ")]

    def test_the_sshd_echo_that_waits_for_another_byte_is_woken(self):
        rc, seen, out = self.run_main("netbsd")
        self.assertEqual(rc, 0, (seen, out))
        self.assertEqual(seen, "woken\n")      # nothing before the menu, then the ^T
        notes = self.nudges(out)
        self.assertEqual(len(notes), 2, out)    # the prompt's Enter and the echo's ^T
        self.assertIn("BKO-IMG-SSHD", notes[-1])
        self.assertNotIn("img-boot: ", out)

    def test_the_echo_alone_is_waited_for_and_woken(self):
        # The prompt comes by itself: only the wait for sshd's echo can send the ^T.
        rc, seen, out = self.run_main("netbsd", prompt="plain")
        self.assertEqual((rc, seen), (0, "woken\n"), out)
        self.assertEqual(len([x for x in out.splitlines() if x.startswith("note: stall woken: ")]), 1, out)

    def test_a_platform_without_a_nudge_is_not_nudged(self):
        rc, seen, out = self.run_main("linux", quiet_before_menu=0.2)
        self.assertEqual(rc, 3)
        self.assertEqual(seen, "never got b'\\r'\n")
        self.assertEqual(self.nudges(out), [], out)


if __name__ == "__main__":
    unittest.main()
