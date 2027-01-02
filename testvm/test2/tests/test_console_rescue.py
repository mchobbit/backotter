"""console-rescue: an image whose console runs bko-rescue (docs/design/rescue-tui.md, RT13) must
have shown bko-rescue's own screen, not only the console's fallback menu, which the harnesses
drive as they do the old one.  stick/boot-test.py's console_rescue() on what the three real
consoles print over a bko-rescue that fails, ends with 0 or isn't there; its boot() on a fake
QEMU; testvm/holttest1d/img-boot.py (HoltTest's +img rescuer) and stick/key-login-test.py on
fake guests.  No host, no VM."""

import contextlib
import importlib.util
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
import test_console_launcher as L  # noqa: E402  (its consoles, shells and pty bridge)
import shtools  # noqa: E402
import test_ht1_cmp  # noqa: E402
from t2lib import img, rows_holt  # noqa: E402

WT = L.WT


def load(name, *path):
    spec = importlib.util.spec_from_file_location(name, os.path.join(WT, *path))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


BT = load("boot_test_console_rescue", "stick", "boot-test.py")
KL = load("key_login_test", "stick", "key-login-test.py")
IMG_BOOT = os.path.join(WT, "testvm", "holttest1d", "img-boot.py")

ITEMS = b"\r\n\r\n  1) Shell\r\n  2) Allow remote access (SSH)\r\n  3) Reboot\r\n  4) Power off\r\n"
PROMPT = b"\r\nChoose [1-4]: "
OLD = b"BackOtter rescue stick (placeholder console) on backotter" + ITEMS + PROMPT
NEW = b"BackOtter rescue stick: the menu, on backotter"
FAILED = (NEW + b"\r\n\r\nbko-rescue ended (status 101) 3 times in a row: this menu instead." + ITEMS
          + b"  Enter: start bko-rescue again\r\n" + PROMPT)
NESTED = NEW + ITEMS + b"  Enter: back to bko-rescue\r\n" + PROMPT
AFTER_RUN = NEW + ITEMS + b"  Enter: start bko-rescue\r\n" + PROMPT
# bko-rescue's first screen (its key line), and plain mode's first question.
KEYS = b"\x1b[24;1H\x1b[7m Arrows | Tab: next | Enter: OK | s: shell | L: lines | C: colour | P: plain\x1b[0m"
PLAIN = b"  1) lovelace\r\n  t) type a location   s) shell\r\nChoose [1, t, s]: "

# The consoles, each with the shells it runs under here.
CONSOLES = ([("linux", L.LINUX, L.BASH), ("haiku", L.HAIKU, L.BASH)] if L.BASH else []) + \
           [("bsd", L.BSD, sh) for sh in L.SHELLS]


class Judge(unittest.TestCase):
    """console_rescue() on a serial line's text."""

    def menu(self, script, shell, why):
        """What the real console SCRIPT's `menu WHY` puts on a serial line, up to its prompt."""
        r = subprocess.run([shell, "-c", f'BKO_CONSOLE_LIB=1 . "{script}"\nclear() {{ :; }}\nmenu {why}'],
                           input="\n", capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.replace("\n", "\r\n").encode() + b"Choose [1-4]: "

    def test_each_consoles_fallback_menu_is_a_fail_with_its_reason(self):
        self.assertTrue(CONSOLES)
        for name, script, shell in CONSOLES:
            for why, words in (("failed 3", "bko-rescue ended (status 3) 3 times in a row"),
                               ("left", "bko-rescue ended with 0"), ("", "no bko-rescue to run")):
                text = self.menu(script, shell, why)
                for own_run in (False, True):   # (only a run that came first excuses it)
                    up, said = BT.console_rescue(text, own_run=own_run)
                    self.assertIs(up, False, (name, shell, why, said))
                    self.assertIn(words, said, (name, shell, why))

    def test_linuxs_menu_after_a_run_is_left_out_only_where_the_boot_starts_one(self):
        if not L.BASH:
            self.skipTest("no bash 4.2 or later here")
        for why in ("boot", "busy"):
            text = self.menu(L.LINUX, L.BASH, why)
            up, said = BT.console_rescue(text)
            self.assertIs(up, False, said)     # (a console that wrongly thinks a run goes on)
            self.assertIn("a backup or restore came first", said)
            up, said = BT.console_rescue(text, own_run=True)
            self.assertIsNone(up, said)
            self.assertIn("own backup or restore", said)

    def test_bko_rescues_own_screen_is_ok_whatever_else_the_line_had(self):
        for text in (KEYS, PLAIN, KEYS + NESTED, OLD + KEYS, b"login: root (automatic login)\r\n" + KEYS + NESTED,
                     KEYS + NESTED + FAILED):
            self.assertIs(BT.console_rescue(text)[0], True, text)

    def test_the_console_before_rt13_is_left_out(self):
        # (NetBSD: login's syslog line may come between the status line and the menu.)
        syslog = OLD.replace(PROMPT, b"\r\nDec 20 10:00:00 backotter login: ROOT LOGIN (root) ON console\r\n" + PROMPT)
        for text in (OLD, syslog):
            up, said = BT.console_rescue(text)
            self.assertIsNone(up, said)
            self.assertIn("before RT13", said)
        # Restarted into the console since, whose bko-rescue never comes: that one's to show it.
        self.assertIs(BT.console_rescue(OLD + FAILED)[0], False)

    def test_no_console_on_the_line_is_a_fail_not_a_pass(self):
        for text in (b"", b"ubuntu-server login: ", b"login: root (automatic login)\r\n# ", b"Choose [1-4]: "):
            up, said = BT.console_rescue(text)
            self.assertIs(up, False, text)
            self.assertIn("can't tell", said)


class RealLaunchers(unittest.TestCase):
    """The real consoles on a pty over a bko-rescue that never comes up: boot-test.py's Console
    takes the fallback for the menu (as it must: the checks are typed there), and the check says so."""

    def fallback(self, script, shell, rescue):
        """SCRIPT on a pty until its menu, RESCUE its bko-rescue's sh lines (None: none there);
        console_rescue() of what the serial line had."""
        t = tempfile.mkdtemp(prefix="bko-console-rescue-")
        self.addCleanup(shutil.rmtree, t, True)
        exe, go = os.path.join(t, "bko-rescue"), os.path.join(t, "go")
        if rescue is not None:
            with open(exe, "w") as f:
                f.write("#!/bin/sh\n" + rescue.replace("@T@", t) + "\n")
            os.chmod(exe, 0o755)
        with open(os.path.join(t, "cmdline"), "w") as f:
            f.write("quiet\n")
        with open(go, "w") as f:
            f.write(f"#!{shell}\nTERM=vt220; export TERM\n"
                    f'BKO_CONSOLE_LIB=1 . "{script}"\n'
                    f"RESCUE={exe}; CMDLINE={t}/cmdline; SHELL_ENV={t}/run/shell-env; RUN={t}/run\n"
                    f'SELF="{script}"; here="{os.path.dirname(script)}"\n'
                    "PATH=$PATH:/usr/bin:/bin\nset_font() { :; }\nmain\n")
        os.chmod(go, 0o755)
        proc = subprocess.Popen([sys.executable, "-c", L.BRIDGE, go], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        path = os.path.join(t, "console.log")
        try:
            with open(path, "wb") as log:
                con = BT.Console(proc, log)
                self.assertEqual(con.expect(BT.MENU, timeout=60, nudge=""), 0)
                self.assertEqual(con.rescue_screens, 0)
        finally:
            proc.stdin.close()   # (the bridge kills its pty's child, whose session then hangs up)
            try:
                proc.wait(10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
            proc.stdout.close()
        return BT.console_rescue(BT.log_contents(path))

    def test_a_bko_rescue_that_fails_ends_or_is_missing(self):
        for name, script, shell in CONSOLES:
            for rescue, words in (("exit 7", "bko-rescue ended (status 7) 3 times in a row"),
                                  ("exit 0", "bko-rescue ended with 0"), (None, "no bko-rescue to run")):
                up, said = self.fallback(script, shell, rescue)
                self.assertIs(up, False, (name, shell, rescue, said))
                self.assertIn(words, said, (name, shell, rescue))

    def test_the_real_bko_rescue_that_cant_start(self):
        exe = L.rescue_bin()
        if not exe or not CONSOLES:
            self.skipTest("no bko-rescue built (rescue/target)")
        # Its run folder can't be made: it says so and exits 1, with no screen.
        name, script, shell = CONSOLES[0]
        up, said = self.fallback(script, shell, f": >@T@/file; BKO_RESCUE_RUN_DIR=@T@/file/run exec {exe}")
        self.assertIs(up, False, said)
        self.assertIn("bko-rescue ended (status 1) 3 times in a row", said)


# A guest on a serial line, for boot() and img-boot.py: one boot for each KIND FILE pair, FILE's
# bytes on the line (a NUL: half a second goes by) and then what a rescue image does with what is
# typed there ("rescue": FILE ends at bko-rescue's screen, whose shell leads to the menu; "restore":
# at the boot's own restore, whose m leads to it; "silent": nothing answers).  Ends at the
# power-off, or once a boot had nothing typed for QUIET s; what was typed at each menu goes to SEEN,
# a line a boot.  From -m on, the command line is QEMU's (boot() changes it).
GUEST = r"""
import os, select, sys, time
seen, quiet, boots = open(sys.argv[1], "a"), float(sys.argv[2]), sys.argv[3:sys.argv.index("-m")]
def out(b):
    for i, part in enumerate(b.split(b"\0")):
        time.sleep(0.5 if i else 0)
        os.write(1, part)
def line(wait=30.0):
    b = b""
    while not b.endswith(b"\n"):
        if not select.select([0], [], [], wait)[0]:
            return None
        c = os.read(0, 1)
        if not c:
            sys.exit(4)
        b += c
    return b
def say(what):
    seen.write(what + "\n"); seen.flush()
NESTED = open(boots[-1], "rb").read()
for kind, path in zip(boots[:-1:2], boots[1:-1:2]):
    out(open(path, "rb").read())
    if kind == "silent":
        time.sleep(quiet)
        continue
    if kind == "restore":
        if line() != b"m\n":
            say("not m"); sys.exit(3)
        out(NESTED.replace(b"back to", b"start"))
    if kind == "rescue":
        if os.read(0, 1) != b"s":
            say("not s"); sys.exit(3)
        out(b"\r\n# ")
        if line() != b"exec $BKO_MENU\n":
            say("not the menu"); sys.exit(3)
        out(NESTED)
    got = line(quiet)
    if got is None:
        say("nothing typed")
        continue
    if got != b"1\n":
        say("not 1: %r" % got); sys.exit(3)
    out(b"\r\n# ")
    while True:
        l = line()
        if l is None:
            say("stuck"); sys.exit(3)
        if l.startswith((b"test -z \"$BASH_VERSION\" || exec ", b"export TERM=")):   # (boot-test.py's TO_SH first)
            out(b"\r\n# ")
        elif l.startswith(b"check "):
            out(b"BKO-CHECK " + l.split()[1] + b" ok fine\r\n")
        elif b"-DONE" in l:
            out(b"BKO-42-DONE\r\n")
        elif b"echo BKO-IMG-SSHD-" in l:
            say("sshd")
            out(b"BKO-IMG-SSHD-0\r\n# ")
            time.sleep(0.3)
            break
        elif b"shutdown" in l or b"poweroff" in l:
            say("off"); sys.exit(0)
"""


class Guests(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="bko-cr-")
        self.addCleanup(shutil.rmtree, self.t, True)

    def guest(self, *boots, quiet=1.5):
        """GUEST's command line: BOOTS are (kind, bytes); its last file is the menu a shell leads to."""
        argv = [sys.executable, "-c", GUEST, os.path.join(self.t, "seen"), str(quiet)]
        for i, (kind, text) in enumerate(boots + (("", NESTED),)):
            path = os.path.join(self.t, f"boot{i}")
            with open(path, "wb") as f:
                f.write(text)
            argv += [kind, path] if kind else [path]
        return argv + ["-m", "4096"]

    def seen(self):
        try:
            with open(os.path.join(self.t, "seen")) as f:
                return f.read().splitlines()
        except FileNotFoundError:
            return []


class Boot(Guests):
    """boot-test.py's boot() of a fake image: its exit and what it prints."""

    def boot(self, kind, text, platform="openbsd", **kw):
        cmd = self.guest((kind, text), quiet=10)
        fake = {"check_script": lambda *a, **k: "check tools 'true'\n", "qemu_command": lambda *a, **k: cmd}
        if platform == "linux":
            # (Not this test's: the image's own menu, and GRUB on the serial line.)
            ok = lambda name: lambda *a: (name, True, "")
            fake.update(menu_cfg=lambda *a: b"", menu_shape_checks=lambda *a: [], default_patches=lambda *a: [],
                        grub_serial_check=ok("grub-serial"), serial_stream_check=ok("serial-stream"))
        out = io.StringIO()
        with contextlib.ExitStack() as st:
            for n, f in fake.items():
                st.enter_context(mock.patch.object(BT, n, f))
            st.enter_context(contextlib.redirect_stdout(out))
            ok = BT.boot("x.img", platform, "uefi", "usb", os.path.join(self.t, "log"), 30, "u", **kw)
        return ok, out.getvalue()

    def lines(self, out):
        return [x for x in out.splitlines() if "console-rescue" in x]

    def test_the_fallback_menu_alone_fails_the_mode(self):
        for text, why in ((FAILED, "bko-rescue ended (status 101) 3 times in a row"),
                          (NESTED, "bko-rescue ended with 0"), (NEW + ITEMS + PROMPT, "no bko-rescue to run"),
                          (AFTER_RUN, "a backup or restore came first")):
            ok, out = self.boot("menu", text)
            self.assertFalse(ok, out)
            self.assertRegex(out, r"(?m)^  FAIL console-rescue +bko-rescue never showed its own screen")
            self.assertIn(why, out)
            self.assertIn("  ok   tools", out)   # the checks were typed there all the same
            # What ImgTest2 makes of it: a need of its own, with no change there.
            needs, fails = img.boot_needs(("uefi",), {"boot-uefi.out": out, "boot-uefi.rc": "1\n"})
            self.assertEqual(needs, {"boot:uefi:tools": "PASS", "boot:uefi:console-rescue": "FAIL"})
            self.assertIn(why, fails[0])

    def test_bko_rescues_own_screen_passes(self):
        ok, out = self.boot("rescue", KEYS)
        self.assertTrue(ok, out)
        self.assertEqual(self.lines(out), ["  ok   console-rescue       bko-rescue's own first screen came up"])

    def test_an_image_from_before_rt13_is_left_out_and_said(self):
        # The second as NetBSD's: a "login: " line taken first, with the status line before it.
        for text in (OLD, OLD.replace(PROMPT, b"\r\nbackotter login: ROOT LOGIN (root) ON console\r\n" + PROMPT)):
            ok, out = self.boot("menu", text)
            self.assertTrue(ok, out)
            self.assertEqual(self.lines(out), ["  note: console-rescue not checked: the console is from before RT13 "
                                               "(its old menu, no bko-rescue)"])
            self.assertEqual(img.boot_needs(("uefi",), {"boot-uefi.out": out, "boot-uefi.rc": "0\n"}),
                             ({"boot:uefi:tools": "PASS"}, []))

    def test_no_console_to_tell_by_fails_the_mode(self):
        ok, out = self.boot("menu", b"no status line\r\nChoose [1-4]: ")
        self.assertFalse(ok, out)
        self.assertRegex(out, r"(?m)^  FAIL console-rescue +can't tell: ")

    def test_a_modes_second_boot_has_the_check_under_its_own_name(self):
        # (bios-boot-env's and uefi-restore-ram-otherdisk's: one name twice in a mode's output is
        # one need to ImgTest2, the last.)
        for job, name in (("env-ignored", "boot-env-ignored-console-rescue"), ("setup", "setup-console-rescue")):
            ok, out = self.boot("rescue", KEYS, platform="linux", job=job)
            self.assertTrue(ok, out)
            self.assertRegex(out, rf"(?m)^  ok   {name} ")
            ok, bad = self.boot("menu", FAILED, platform="linux", job=job)
            self.assertFalse(ok, bad)
            self.assertRegex(bad, rf"(?m)^  FAIL {name} ")
        first = self.boot("menu", FAILED)[1]
        needs, _ = img.boot_needs(("m",), {"boot-m.out": first + out, "boot-m.rc": "1\n"})
        self.assertEqual((needs["boot:m:console-rescue"], needs["boot:m:setup-console-rescue"]), ("FAIL", "PASS"))

    def test_default_restores_own_restore_is_left_out_and_said(self):
        text = (b"login: root (automatic login)\r\nNo backups found on this stick or any other disk.\r\n"
                b"Enter: look again   m: menu ")
        _, out = self.boot("restore", text, platform="linux", auto_mib=4096, default="bko-restore-ram")
        self.assertIn("  ok   auto-restore-ran", out)
        self.assertEqual(self.lines(out), ["  note: console-rescue not checked: this boot's own backup or restore "
                                           "came before bko-rescue"])
        # Its restore never ran, and bko-rescue never came: no excuse.
        _, out = self.boot("menu", b"login: root (automatic login)\r\n\0" + FAILED, platform="linux", auto_mib=4096,
                           default="bko-restore-ram")
        self.assertIn("  FAIL auto-restore-ran", out)
        self.assertRegex(out, r"(?m)^  FAIL console-rescue ")

    def test_a_boot_that_stops_later_still_says_it(self):
        real = BT.Console.expect
        short = lambda s, *p, timeout, nudge=None: real(s, *p, timeout=min(timeout, 1), nudge=nudge)
        with mock.patch.object(BT.Console, "expect", short):
            ok, out = self.boot("silent", FAILED)
        self.assertFalse(ok, out)
        self.assertRegex(out, r"(?m)^  note: console-rescue FAIL: bko-rescue never showed its own screen")


class ImgBoot(Guests):
    """img-boot.py, HoltTest's +img rescuer: sshd is started at the menu of an image that showed
    bko-rescue (or has none to show), and at no other, so that the cell's rescuer never answers."""

    ANSWERED = 60

    def run_img_boot(self, *boots, relay=None, quiet=1.5):
        """(what was typed, stderr); RELAY is IMG_BOOT_RELAY's path (HT_VARIANT=rescue).  QUIET is
        GUEST's: ANSWERED where something is to be typed, however long a busy host takes over it."""
        key = os.path.join(self.t, "k.pub")
        with open(key, "w") as f:
            f.write("ssh-" + "ed25519 AAAA t2\n")
        env = dict(os.environ)
        env.pop("IMG_BOOT_RELAY", None)
        if relay:
            env["IMG_BOOT_RELAY"] = str(relay)
        r = subprocess.run([sys.executable, "-B", IMG_BOOT, os.path.join(self.t, "log"), "linux", key, "--"]
                           + self.guest(*boots, quiet=quiet), env=env, capture_output=True, text=True, timeout=120)
        return self.seen(), r.stderr

    def test_no_sshd_at_the_fallback_menu(self):
        for relay in (None, shtools.sock_dir(self) / "r"):   # (TMPDIR's is too long a socket path on a Mac)
            seen, err = self.run_img_boot(("menu", FAILED), relay=relay)
            self.assertEqual(seen[-1:], ["nothing typed"], err)
            self.assertIn("img-boot: console-rescue FAIL: bko-rescue never showed its own screen, and the console put "
                          "its fallback menu up: bko-rescue ended (status 101) 3 times in a row; no sshd started\n", err)

    def test_nor_where_it_cant_tell(self):
        seen, err = self.run_img_boot(("menu", b"Choose [1-4]: "))
        self.assertEqual(seen, ["nothing typed"], err)
        self.assertIn("img-boot: console-rescue FAIL: can't tell: ", err)

    def test_a_relay_that_cant_be_made_is_said(self):
        """In the line that ht1.sh stops waiting at (img_dead), not only as a thread's traceback."""
        path = os.path.join(self.t, "r" * 110)
        seen, err = self.run_img_boot(("menu", OLD), relay=path)
        self.assertEqual(seen, ["nothing typed"], err)
        self.assertRegex(err, rf"\Aimg-boot: console-rescue FAIL: no socket for rescue-drive\.py at {re.escape(path)}: .+; no sshd started\n\Z")

    def test_an_image_from_before_rt13_gets_its_sshd(self):
        seen, err = self.run_img_boot(("menu", OLD), quiet=self.ANSWERED)
        self.assertEqual(seen, ["sshd"], err)
        self.assertIn("note: console-rescue not checked: the console is from before RT13", err)
        self.assertNotIn("img-boot: ", err)

    def test_bko_rescues_first_screen_gets_it_too(self):
        for relay in (None, shtools.sock_dir(self) / "r"):
            seen, err = self.run_img_boot(("rescue", KEYS), relay=relay, quiet=self.ANSWERED)
            self.assertEqual(seen[-1:], ["sshd"], err)
            self.assertNotIn("console-rescue", err)

    def test_a_rescuer_that_restarts(self):
        # HT_VARIANT=rescue on an older image: its old console, then a restart into the run's own.
        # Once shown is enough: a later boot's menu is answered as before.
        seen, err = self.run_img_boot(("menu", OLD), ("rescue", KEYS), ("menu", FAILED), quiet=self.ANSWERED)
        self.assertEqual(seen, ["sshd"] * 3, err)
        self.assertNotIn("FAIL", err)


class Ht1(unittest.TestCase):
    """ht1.sh's phase_rebuild over a rescuer that never answers SSH: once img-boot.py has said
    console-rescue FAIL, it waits no more and says that line; its own lines, in bash."""

    HT1 = Path(WT, "testvm", "holttest1d", "ht1.sh")
    WHY = "img-boot: console-rescue FAIL: only the console's fallback menu came up; no sshd started"

    def rebuild(self, *said):
        """(report, seconds waited): SAID[i] is img-boot.py's I'th line, one a second."""
        text = self.HT1.read_text()
        at = text.index('    vm_wait "$rkey"', text.index("\nphase_rebuild() {"))
        lines = text[at:text.index("\n    fi\n", at) + 1]
        with tempfile.TemporaryDirectory() as d:
            for x in ("logs", "said"):
                os.mkdir(os.path.join(d, x))
            for i, x in enumerate(said, 1):
                Path(d, "said", str(i)).write_text(x + "\n")
            script = (f"R={d} rkey=k n=0\n" + r"""set -uo pipefail
                sshk() { return 255; }
                sleep() { n=$((n + 1)); SECONDS=$((SECONDS + 1)); cat "$R/said/$n" >> "$R/logs/rescuer-serial.log.vm-run" 2>/dev/null; }
                bad() { echo "FAIL $*"; }; vm_down() { echo down; }; ht_qemus() { sleep 0; echo 999999999; }
                """ + test_ht1_cmp.function(self.HT1, "vm_wait") + "".join(re.findall(r"(?m)^img_dead\(\) .*\n", text))
                      + "up() {\n" + lines + "echo up; }\nup; echo \"waited $n\"\n")
            r = subprocess.run([L.BASH or "bash", "-c", script], capture_output=True, text=True, timeout=300)
            self.assertEqual(r.stderr, "")
            *report, waited = r.stdout.splitlines()
            return report, int(waited.split()[1])

    def test_says_why_and_waits_no_more(self):
        report, waited = self.rebuild("note: a nudge", self.WHY)
        self.assertEqual(report, [f"FAIL rescuer boots: {self.WHY}", "down"])
        self.assertLess(waited, 10)
        self.assertEqual(rows_holt.need_of(report[0][5:]), "rescuer")

    def test_another_silent_rescuer_gets_the_whole_wait(self):
        report, waited = self.rebuild("note: console-rescue not checked: from before RT13")
        self.assertEqual(report, ["FAIL rescuer boots", "down"])
        self.assertGreater(waited, 250)
        self.assertEqual(rows_holt.need_of("rescuer boots"), "rescuer")
        self.assertEqual(rows_holt.need_of("rescuer boots for the mtree comparison"), "verify-mount")


class KeyLogin(Guests):
    """key-login-test.py, which types nothing: the serial log's console-rescue, in both its cases."""

    def setUp(self):
        super().setUp()
        self.img = os.path.join(self.t, "x.img")
        open(self.img, "wb").close()

    def run_case(self, case, text, late=0.0):
        """with_keys or no_keys over a QEMU whose serial log gets TEXT, LATE s after its start."""
        log = os.path.join(self.t, "log")

        def qemu(*a):
            return subprocess.Popen([sys.executable, "-c", "import sys, time\ntime.sleep(float(sys.argv[1]))\n"
                                     "open(sys.argv[2], 'ab').write(open(sys.argv[3], 'rb').read())\ntime.sleep(60)",
                                     str(late), log, os.path.join(self.t, "text")])
        with open(os.path.join(self.t, "text"), "wb") as f:
            f.write(text)
        with contextlib.suppress(FileNotFoundError):
            os.remove(log)
        real_run = subprocess.run

        def run(argv, **kw):
            done = lambda out="", err="", rc=0: subprocess.CompletedProcess(argv, rc, out, err)
            if argv[0] == "ssh-keygen":
                with open(argv[argv.index("-f") + 1] + ".pub", "w") as f:
                    f.write("ssh-ed25519 AAAAhost c\n")
                return done()
            if argv[0].endswith("add-ssh-key.sh"):
                return done()
            if argv[0] == "ssh-keyscan":
                return done("127.0.0.1 ssh-ed25519 AAAAhost\n")
            if argv[0] != "ssh":
                return real_run(argv, **kw)
            if argv[-2].startswith("root@"):
                return done(err="root@127.0.0.1: Permission denied (publickey).", rc=255)
            for part, answer in (("id -un", "backotter\n"), ("mdo id -u", "0\n"), ("echo placed", "placed\n"),
                                 ("ls /etc/ssh", "/etc/ssh/ssh_host_ed25519_key\nssh-ed25519 AAAAhost c\n"),
                                 ("remote-access", "Remote access is ON\n")):
                if part in argv[-1]:
                    return done(answer)
            raise subprocess.TimeoutExpired(argv, 1)   # (the shutdown: the guest goes, no answer)
        clock = mock.Mock(monotonic=time.monotonic, sleep=lambda s: time.sleep(0.05))
        out = io.StringIO()
        tmp = tempfile.mkdtemp(dir=self.t)
        with mock.patch.object(KL, "qemu", qemu), mock.patch.object(KL, "banner", lambda port: b""), \
                mock.patch.object(KL, "time", clock), mock.patch.object(subprocess, "run", run), \
                mock.patch.object(subprocess.Popen, "wait", lambda p, timeout=None: p.kill()), \
                contextlib.redirect_stdout(out):
            ok = getattr(KL, case)(self.img, "freebsd", "uefi", 2297, log, 20, tmp)
        return ok, [x for x in out.getvalue().splitlines() if "console-rescue" in x], out.getvalue()

    def test_both_cases(self):
        for case in ("with_keys", "no_keys"):
            ok, said, out = self.run_case(case, KEYS, late=0.5)   # (after the first SSH login)
            self.assertTrue(ok, out)
            self.assertEqual(said, ["  ok   console-rescue bko-rescue's own first screen came up"], out)
            ok, said, out = self.run_case(case, FAILED)
            self.assertFalse(ok, out)
            self.assertRegex(said[0], r"^  FAIL console-rescue bko-rescue never showed .*\(status 101\) 3 times in a row$")
            ok, said, out = self.run_case(case, OLD)
            self.assertTrue(ok, out)
            self.assertRegex(said[0], r"^  note: console-rescue not checked: the console is from before RT13")

    def test_no_console_by_the_end_of_the_wait_is_a_fail(self):
        proc = mock.Mock(poll=lambda: None)
        name, ok, said = KL.console_rescue(proc, os.path.join(self.t, "none"), 0)
        self.assertEqual((name, ok), ("console-rescue", False))
        self.assertIn("can't tell", said)


if __name__ == "__main__":
    unittest.main()
