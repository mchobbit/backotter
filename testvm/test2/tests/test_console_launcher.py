"""The rescue images' consoles as bko-rescue's launchers (docs/design/rescue-tui.md, RT13):
stick/layer/usr/lib/backotter/console (Linux, bash), stick/bsd/console (FreeBSD, NetBSD,
OpenBSD, DragonFly, illumos; POSIX sh, run here under each sh this machine has) and
stick/haiku/console (bash).  Each is sourced with BKO_CONSOLE_LIB=1 (its functions only) and
driven with stubs: the loop (three failures in a row bring the menu, however long each ran,
an end with 0 brings it and resets the count, the menu's Enter goes back, no bko-rescue keeps
it up), the dry run's flag (and its menu refusing items 5 and 6), the boot's run first, the
busy menu before each start, --menu, the console's size and font, TERM where getty gave none,
the shell's $ENV, the scan's folder per console, the first notes (the failed-units line, the address), the doubled
font on a large screen.  Last, where a bko-rescue is built (rescue/target, or BKO_RESCUE_BIN), the
real thing on a pty through stick/boot-test.py's Console: its first screen, the shell, the
menu from there, and back.  No host, no VM."""

import importlib.util
import os
import re
import select
import shutil
import subprocess
import sys
import tempfile
import termios
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
WT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
LINUX = os.path.join(WT, "stick", "layer", "usr", "lib", "backotter", "console")
BSD = os.path.join(WT, "stick", "bsd", "console")
HAIKU = os.path.join(WT, "stick", "haiku", "console")
RESCUE_DIR = os.path.join(WT, "testvm", "rescue")


def modern_bash():
    """A bash of 4.2 or later (printf's %(...)T), or None: macOS's /bin/bash is 3.2."""
    for b in (shutil.which("bash"), "/bin/bash", "/opt/homebrew/bin/bash", "/usr/local/bin/bash"):
        if not b or not os.path.exists(b):
            continue
        r = subprocess.run([b, "-c", 'echo "${BASH_VERSINFO[0]} ${BASH_VERSINFO[1]}"'], capture_output=True, text=True)
        try:
            major, minor = map(int, r.stdout.split())
        except ValueError:
            continue
        if (major, minor) >= (4, 2):
            return b
    return None


BASH = modern_bash()
# The POSIX shells to run stick/bsd/console under: the BSDs' sh is ash-like (dash here), OpenBSD's
# and illumos' ksh-like.
SHELLS = [s for s in (shutil.which("dash"), shutil.which("ksh"), shutil.which("mksh"), "/bin/sh") if s and os.path.exists(s)]


class Lib:
    """A console's functions with stubs, in a fresh shell per call, its log in a temp dir."""

    def __init__(self, test, script, shell):
        self.script, self.shell = script, shell
        self.dir = tempfile.mkdtemp(prefix="bko-console-test-")
        test.addCleanup(shutil.rmtree, self.dir, True)
        self.log = os.path.join(self.dir, "log")
        self.codes = os.path.join(self.dir, "codes")
        self.times = os.path.join(self.dir, "times")
        self.cmdline = os.path.join(self.dir, "cmdline")
        with open(self.cmdline, "w") as f:
            f.write("BOOT_IMAGE=/casper/vmlinuz quiet\n")
        self.rescue = os.path.join(self.dir, "bko-rescue")
        # The fake bko-rescue: its arguments logged, its exit status the next line of codes.
        with open(self.rescue, "w") as f:
            f.write("#!/bin/sh\n"
                    f'echo "run $*" >>"{self.log}"\n'
                    f'c=$(head -n 1 "{self.codes}" 2>/dev/null)\n'
                    f'sed -e 1d "{self.codes}" >"{self.codes}.n" 2>/dev/null && mv "{self.codes}.n" "{self.codes}"\n'
                    'exit "${c:-0}"\n')
        os.chmod(self.rescue, 0o755)

    def stubs(self):
        """Shell stubs: now (the next line of times), stty (size from $SIZE, else logged), menu
        (logged; the whole shell ends once no codes are left), console_setup, boot_run_here."""
        return (f'T={self.dir}; LOG={self.log}\n'
                f'now() {{ t=$(head -n 1 "{self.times}" 2>/dev/null); sed -e 1d "{self.times}" >"{self.times}.n" 2>/dev/null'
                f' && mv "{self.times}.n" "{self.times}"; echo "${{t:-0}}"; }}\n'
                'stty() { case $1 in size) echo "${SIZE:-24 80}" ;; -a) echo "${STTY_A:-}" ;;'
                ' *) echo "stty $*" >>"$LOG" ;; esac; }\n'
                f'menu() {{ echo "menu $*" >>"$LOG"; [ -s "{self.codes}" ] || exit 0; }}\n'
                # Linux's: not this machine's /proc/cmdline or /run (a case may say otherwise).
                'stick_busy_elsewhere() { return 1; }\n'
                'first_notes() { :; }\n'
                'clear() { :; }\n')

    def run(self, body, codes=(), times=(), env=None, stubs=True, stdin=""):
        with open(self.codes, "w") as f:
            f.write("".join(f"{c}\n" for c in codes))
        with open(self.times, "w") as f:
            f.write("".join(f"{t}\n" for t in times))
        if os.path.exists(self.log):
            os.remove(self.log)
        pre = (f'BKO_CONSOLE_LIB=1 . "{self.script}"\n'
               f'RESCUE="{self.rescue}"; CMDLINE="{self.cmdline}"; RUN="{self.dir}/run"; SHELL_ENV="{self.dir}/run/shell-env"\n'
               f'here="{os.path.dirname(self.script)}"; SELF="{self.script}"\n'
               # Haiku's PATH has no /usr/bin here, where head and sed are.
               'PATH=$PATH:/usr/bin:/bin\n')
        r = subprocess.run([self.shell, "-c", pre + (self.stubs() if stubs else "") + body], capture_output=True,
                           text=True, timeout=60, input=stdin, env=dict(os.environ, **(env or {})))
        log = []
        if os.path.exists(self.log):
            with open(self.log) as f:
                log = f.read().splitlines()
        return r, log


class LoopCases:
    """The loop, the same on every console (SCRIPT under SHELL)."""
    SCRIPT = None
    SHELL = None

    def lib(self):
        return Lib(self, self.SCRIPT, self.SHELL)

    def test_three_failures_bring_the_menu_and_one_more_brings_it_back(self):
        r, log = self.lib().run("launch", codes=(1, 1, 2, 2, 0))
        self.assertEqual(log, ["run ", "stty sane", "run ", "stty sane", "run ", "stty sane", "menu failed 2",
                               "run ", "stty sane", "menu failed 2", "run ", "stty sane", "menu left"], r.stderr)

    def test_a_slow_failure_counts_and_an_end_with_0_resets_the_count(self):
        # However long each ran (the stub's clock is gone: a crash on a key press, long after
        # the start, counts as one that came at once).
        r, log = self.lib().run("launch", codes=(1, 1, 0, 1, 1, 1, 0))
        self.assertEqual(log, ["run ", "stty sane", "run ", "stty sane", "run ", "stty sane", "menu left",
                               "run ", "stty sane", "run ", "stty sane", "run ", "stty sane", "menu failed 1",
                               "run ", "stty sane", "menu left"], r.stderr)
        with open(self.SCRIPT) as f:
            self.assertNotIn("QUICK_S", f.read())

    def test_an_end_with_0_brings_the_menu_and_its_enter_bko_rescue_again(self):
        r, log = self.lib().run("launch", codes=(0, 0), times=(0, 50, 60, 70))
        self.assertEqual(log, ["run ", "stty sane", "menu left", "run ", "stty sane", "menu left"], r.stderr)

    def test_no_bko_rescue_keeps_the_menu_up(self):
        lib = self.lib()
        os.remove(lib.rescue)
        r, log = lib.run("launch")
        self.assertEqual(log, ["menu "], r.stderr)

    def test_dash_dash_menu_is_the_menu_alone(self):
        r, log = self.lib().run('console_setup() { echo setup >>"$LOG"; }\nmain --menu; echo "after $?" >>"$LOG"',
                                codes=(0,))
        self.assertEqual(log, ["menu nested"], r.stderr)
        self.assertEqual(r.returncode, 0)

    def test_getty_arguments_start_the_loop(self):
        r, log = self.lib().run('console_setup() { echo setup >>"$LOG"; }\nboot_run_here() { return 1; }\nmain -f root',
                                codes=(0,), times=(0, 50))
        self.assertEqual(log, ["setup", "run ", "stty sane", "menu left"], r.stderr)

    def test_the_menu_enter_returns_only_when_it_has_somewhere_to_go(self):
        # The real menu: Enter alone returns with a reason (bko-rescue to go back to), and
        # without one (no bko-rescue) only a read's end leaves it, by exit 0.
        lib = self.lib()
        body = 'show_status() { :; }\nclear() { :; }\nmenu WHY; echo returned\n'
        whys = (("nested", True), ("left", True), ("failed 3", True), ("", False))
        if self.SCRIPT == LINUX:
            whys += (("busy", True), ("boot", True))
        for why, returned in whys:
            r = subprocess.run([self.SHELL, "-c", f'BKO_CONSOLE_LIB=1 . "{lib.script}"\n' + body.replace("WHY", why)],
                               input="\n", capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, (why, r.stderr))
            self.assertEqual("returned" in r.stdout, returned, (why, r.stdout))
            if why.startswith("failed"):
                self.assertIn("bko-rescue ended (status 3) 3 times in a row: this menu instead.", r.stdout)
                self.assertIn("  Enter: start bko-rescue again", r.stdout)
            elif why == "busy":
                self.assertIn("  Enter: start bko-rescue, once that run has ended\n", r.stdout)
            elif why == "boot":
                self.assertIn("  Enter: start bko-rescue\n", r.stdout)
            elif why:
                self.assertIn("  Enter: back to bko-rescue", r.stdout)
            else:
                self.assertNotIn("Enter: ", r.stdout)
            self.assertIn("  1) Shell\n  2) Allow remote access (SSH)\n  3) Reboot\n  4) Power off\n", r.stdout)

    def test_a_0x0_line_becomes_80x24(self):
        lib = self.lib()
        for size, want in (("0 0", ["stty rows 24 columns 80"]), ("24 80", []), ("50 160", [])):
            r, log = lib.run("fix_size", env={"SIZE": size, "TERM": "xterm"})
            self.assertEqual(log, want, (size, r.stderr))

    def test_the_shell_gets_the_menu_alias_from_env(self):
        lib = self.lib()
        r, _ = lib.run('shell_env; echo "ENV=$ENV"; echo "BKO_MENU=$BKO_MENU"; cat "$ENV"')
        self.assertEqual(r.returncode, 0, r.stderr)
        env = re.search(r"^ENV=(.*)$", r.stdout, re.M)[1]
        menu = re.search(r"^BKO_MENU=(.*)$", r.stdout, re.M)[1]
        self.assertTrue(menu.endswith("console --menu"), menu)
        self.assertIn(f"alias menu='{menu}'", r.stdout)
        self.assertEqual(os.stat(os.path.dirname(env)).st_mode & 0o777, 0o700)
        # Every POSIX shell here reads it when interactive, as bko-rescue's /bin/sh -i does.
        for sh in SHELLS:
            r = subprocess.run([sh, "-i"], input="alias menu\nexit\n", capture_output=True, text=True, timeout=30,
                               env=dict(os.environ, ENV=env, PS1="$ "))
            self.assertIn(menu, r.stdout + r.stderr, sh)
            self.assertIn("menu: BackOtter's menu", r.stdout + r.stderr, sh)
            # A shell running a script gets nothing from it: NetBSD's sh reads $ENV then too,
            # and the console, run as "menu", would read its own "menu() {" as the alias.
            r = subprocess.run([sh, "-c", f'. "{env}"; alias menu || echo NO-ALIAS'], capture_output=True,
                               text=True, timeout=30)
            self.assertIn("NO-ALIAS", r.stdout, sh)
            self.assertNotIn("menu: BackOtter's menu", r.stdout + r.stderr, sh)
        # And with the alias defined, as a shell that reads $ENV anyway might leave it, the
        # console's own definitions still parse (unalias first, where aliases expand in scripts).
        for sh in SHELLS:
            r = subprocess.run([sh, "-c", f"alias menu='{menu}'\nBKO_CONSOLE_LIB=1 . \"{self.SCRIPT}\" && echo PARSED"],
                               capture_output=True, text=True, timeout=30)
            if self.SCRIPT == BSD:
                self.assertIn("PARSED", r.stdout, (sh, r.stderr))


class LinuxLoop(LoopCases, unittest.TestCase):
    SCRIPT = LINUX
    SHELL = BASH

    def setUp(self):
        if not BASH:
            self.skipTest("no bash 4.2 or later here")

    def test_bko_dry_run_on_the_command_line_runs_it_dry(self):
        lib = self.lib()
        with open(lib.cmdline, "w") as f:
            f.write("BOOT_IMAGE=/casper/vmlinuz bko.dry-run quiet\n")
        r, log = lib.run("launch", codes=(0,), times=(0, 50))
        self.assertEqual(log, ["run --dry-run", "stty sane", "menu left"], r.stderr)
        with open(lib.cmdline, "w") as f:
            f.write("BOOT_IMAGE=/casper/vmlinuz bko.dry-runs quiet\n")
        r, log = lib.run("launch", codes=(0,), times=(0, 50))
        self.assertEqual(log[0], "run ", r.stderr)

    def test_the_boots_run_comes_first(self):
        r, log = self.lib().run('console_setup() { echo setup >>"$LOG"; }\nboot_run_here() { return 0; }\n'
                                'boot_run_asked() { echo backup; }\nrun_backup() { echo "backup $*" >>"$LOG"; }\n'
                                'main -f root', codes=(0,), times=(0, 50))
        # Its result screen's "menu" is the menu, then bko-rescue.
        self.assertEqual(log, ["setup", "backup boot", "menu boot", "run ", "stty sane", "menu left"], r.stderr)
        r, log = self.lib().run('console_setup() { :; }\nboot_run_here() { return 0; }\n'
                                'boot_run_asked() { echo restore-any; }\nrun_restore() { echo "restore $*" >>"$LOG"; }\n'
                                'main', codes=(0,), times=(0, 50))
        self.assertEqual(log[:3], ["restore any boot", "menu boot", "run "], r.stderr)
        # No boot run asked: straight to bko-rescue.
        r, log = self.lib().run('console_setup() { :; }\nboot_run_here() { return 1; }\nmain', codes=(0,), times=(0, 50))
        self.assertEqual(log, ["run ", "stty sane", "menu left"], r.stderr)
        # No bko-rescue on the image: the menu, once, as before RT13.
        lib = self.lib()
        os.remove(lib.rescue)
        r, log = lib.run('console_setup() { :; }\nboot_run_here() { return 0; }\nboot_run_asked() { echo backup; }\n'
                         'run_backup() { echo "backup $*" >>"$LOG"; }\nmain')
        self.assertEqual(log, ["backup boot", "menu "], r.stderr)

    def test_a_run_on_another_console_keeps_the_menu_up_until_it_ends(self):
        # Asked before each start, not only the first: bko-rescue's look for backups mounts the
        # disks a restore there erases.  Busy twice (Enter each time), then not.
        r, log = self.lib().run('n=0\nstick_busy_elsewhere() { n=$((n + 1)); [ $n -le 2 ]; }\nlaunch', codes=(1, 0))
        self.assertEqual(log, ["menu busy", "menu busy", "run ", "stty sane", "run ", "stty sane", "menu left"],
                         r.stderr)
        r, log = self.lib().run('n=0\nstick_busy_elsewhere() { n=$((n + 1)); [ $n -eq 2 ]; }\nlaunch', codes=(1, 0))
        self.assertEqual(log, ["run ", "stty sane", "menu busy", "run ", "stty sane", "menu left"], r.stderr)

    def typed_early(self, screen, typed=b"\nr"):
        """SCREEN after a second in which TYPED came in, on a pty, then "m": what was shown."""
        lib = self.lib()
        # No program is run, as after a restore the stick's may be unreadable.
        stubs = "".join(f'{c}() {{ echo "END {c}"; }}\n' for c in ("systemctl", "hard_reboot", "hard_poweroff"))
        body = (f'BKO_CONSOLE_LIB=1 . "{lib.script}"\n{stubs}echo WORKING; sleep 1; PATH=/nonexistent; '
                f'{screen}; echo BACK')
        ours, theirs = os.openpty()
        p = subprocess.Popen([self.SHELL, "-c", body], stdin=theirs, stdout=theirs, stderr=theirs,
                             start_new_session=True)
        os.close(theirs)
        got = b""

        def upto(mark):
            nonlocal got
            end = time.monotonic() + 20
            while mark not in got and time.monotonic() < end:
                if select.select([ours], [], [], 0.2)[0]:
                    try:
                        got += os.read(ours, 4096)
                    except OSError:     # Linux: the other end is closed.
                        return
        try:
            upto(b"WORKING")
            os.write(ours, typed)
            upto(b"menu ")
            time.sleep(0.5)
            os.write(ours, b"m\n")
            upto(b"BACK\r\n")
            p.wait(20)
        finally:
            p.kill()
            p.wait()
            os.close(ours)
        return got.decode(errors="replace")

    def test_keys_typed_during_a_run_dont_answer_its_result_screen(self):
        # A whole line and half a one: after a PASS that Enter would power the PC off, or start
        # the restored system.
        for screen in ("result_screen 0", "restore_result_screen 0 any"):
            got = self.typed_early(screen)
            self.assertIn("BACK", got, screen)
            self.assertNotIn("not found", got, screen)
            self.assertNotIn("END", got, screen)

    def test_a_dry_runs_menu_refuses_5_and_6(self):
        lib = self.lib()
        body = ('show_status() { :; }\nclear() { :; }\nrun_backup() { echo backup >>"$LOG"; }\n'
                'run_restore() { echo "restore $*" >>"$LOG"; }\nLOG=%s\nmenu nested; echo returned\n' % lib.log)
        with open(lib.cmdline, "w") as f:
            f.write("BOOT_IMAGE=/casper/vmlinuz bko.dry-run quiet\n")
        r, log = lib.run(body, stubs=False, stdin="5\n\n6\n\n\n")
        self.assertEqual(log, [], r.stdout + r.stderr)
        self.assertIn("A dry run (bko.dry-run): 5 and 6 aren't started", r.stdout)
        # (read -p's prompt shows on a terminal only.)
        self.assertEqual(r.stdout.count("A dry run (bko.dry-run)"), 3, r.stdout)
        self.assertIn("returned", r.stdout)
        with open(lib.cmdline, "w") as f:
            f.write("BOOT_IMAGE=/casper/vmlinuz quiet\n")
        r, log = lib.run(body, stubs=False, stdin="5\n6\n\n")
        self.assertEqual(log, ["backup", "restore any"], r.stdout + r.stderr)
        self.assertNotIn("dry run", r.stdout)

    def menus(self, keys, pre="", how="left"):
        """The real menu with KEYS typed; what it said and did."""
        with open(LINUX) as f:
            real = re.search(r"^menu\(\) \{.*?^\}\n", f.read(), re.M | re.S)[0]
        lib = self.lib()
        r, log = lib.run(real + 'show_status() { echo STATUS; }\nboot_run_asked() { return 1; }\nthis_tty() { echo ttyS0; }\n'
                         'STICK_LOCK="$T/stick.lock"; BOOT_MARK="$T/boot-backup"\nps() { :; }\n'
                         'systemctl() { echo "systemctl $*" >>"$LOG"; }\nbash() { echo SHELL; }\n'
                         'run_backup() { echo backup >>"$LOG"; }\nrun_restore() { echo "restore $*" >>"$LOG"; }\n'
                         + pre + f"\nmenu {how}; echo BACK", stdin=keys)
        return r.stdout + r.stderr, log

    BOOT = 'boot_run_asked() { echo WHAT; }; primary_console() { echo tty1; }; mkdir "$BOOT_MARK"; echo $$ >"$BOOT_MARK/pid"'

    def test_reboot_and_power_off_ask_while_a_run_goes_on_elsewhere(self):
        for what in ("backup", "restore", "restore-any"):
            boot = self.BOOT.replace("WHAT", what)
            for key, words, does in (("3", "reboot", "systemctl reboot"), ("4", "power off", "systemctl poweroff")):
                for typed, goes in (("y", True), ("", False), ("n", False), ("yes", False), ("Y", False), (key, False)):
                    out, log = self.menus(f"{key}\n{typed}\n\n", boot)
                    self.assertIn(f"\nA {what[:7].rstrip('-')} is running on tty1.  Stopping it now leaves it unfinished.\n", out)
                    self.assertEqual(log, [does] if goes else [], (key, typed, out))
                    self.assertEqual(out.count("\nThat isn't on the list.\n"), int(not goes and typed != ""), (key, typed, out))
                    self.assertTrue(out.endswith("BACK\n"), out)
                # Nothing runs: at once, and with no question.
                out, log = self.menus(f"{key}\n\n")
                self.assertEqual((log, "unfinished" in out), ([does], False), out)
                # The end of what is typed is no y.
                self.assertEqual(self.menus(f"{key}\n", boot)[1], [])
        # (read -p shows its question only on a terminal.)
        with open(LINUX) as f:
            self.assertIn('read -r -p "y: $1 all the same   Enter: back to the menu " sure', f.read())

    def test_the_question_says_what_runs_and_where(self):
        held = 'stick_run_going() { return 0; }\necho "%s, pid 77, since 10:20:30 UTC" >"$STICK_LOCK.owner"\n'
        ttys = ('ps() { case "$*" in *"-p 77") echo "tty3     70" ;; *"-p 88") echo "?        77" ;; *"-p 9") echo "?   1" ;;'
                ' *"-p 1") echo "?   0" ;; *-e*) echo "$PS" ;; esac; }\n')
        load = "/usr/bin/bko-holt load /run/x/system.json --json --only restore"
        for pre, want in (
                (held % "bko-stick-backup", "A backup is running on tty3"),
                (held % "bko-stick-restore", "A restore is running on tty3"),
                (held % "bko-realworld-1a", "A backup or restore is running on tty3"),
                ("stick_run_going() { return 0; }\n", "A backup or restore is running on another console"),
                # bko-rescue's: in a unit named after its pid, or a child of it; and not its plan.
                (f'PS="  900 bko-rescue-load-77-2.service {load} --commit"\n', "A restore is running on tty3"),
                (f'PS="   88 getty@tty3.service {load} --commit --yes"\n', "A restore is running on tty3"),
                (f'PS="    9 - {load} --commit"\n', "A restore is running on another console"),
                (f'PS="   88 - {load}"\n', None),
                ('PS="   88 - grep bko-holt load --commit"\n', None)):
            out, log = self.menus("4\n\n\n", ttys + pre)
            if want:
                self.assertIn(f"\n{want}.  Stopping it now leaves it unfinished.\n", out)
            self.assertEqual(log, [] if want else ["systemctl poweroff"], (pre, out))

    def test_a_wrong_key_is_said(self):
        for keys, n in (("7\n\n", 1), ("x\n1x\n\n", 2), ("\n", 0), ("5\n6\n1\n\n", 0)):
            out, log = self.menus(keys)
            self.assertEqual(out.count("  Enter: back to bko-rescue\n\nThat isn't on the list.\n"), n, (keys, out))
        self.assertEqual(log, ["backup", "restore any"])
        # Gone again with the next key.
        out, _ = self.menus("x\n5\n\n")
        self.assertTrue(out.endswith("  Enter: back to bko-rescue\n\nBACK\n"), out)

    def test_remote_access_says_how_to_be_root(self):
        here = os.path.dirname(LINUX)
        with open(os.path.join(here, "remote-access")) as f:
            line = re.search(r"awk -v u=.*", f.read())[0]
        r = subprocess.run(["bash", "-c", f"user=backotter; echo '{self.IP}' | {line}"], capture_output=True, text=True)
        self.assertEqual(r.stdout, "  ssh backotter@192.0.2.7  (sudo gives root)\n", r.stderr)
        with open(os.path.join(here, "key-access")) as f:
            self.assertIn('echo "Log in as $user, at the address above; sudo gives root."', f.read())

    def test_a_boot_run_whose_console_died_keeps_no_other_console_waiting(self):
        # RT14 review: the boot's run on the primary console ends with "ended" in its mark; one
        # whose script died first (hung up, killed: boot_run_here never starts it again) is over
        # by its pid, and the other consoles start bko-rescue.  Not yet made: still to come.
        lib = self.lib()
        mark = os.path.join(lib.dir, "boot-backup")
        # The console's own stick_busy_elsewhere (sourced again, over the stubs').
        pre = (f'BKO_CONSOLE_LIB=1 . "$SELF"\nBOOT_MARK="{mark}"\nboot_run_asked() {{ echo backup; }}\n'
               'primary_console() { echo ttyS0; }\nthis_tty() { echo tty1; }\nstick_run_going() { return 1; }\n'
               'busy() { if stick_busy_elsewhere; then echo busy; else echo free; fi; }\n')
        r, _ = lib.run(pre + 'busy')
        self.assertEqual(r.stdout, "busy\n", r.stderr)
        # The primary console's script made the mark and is alive (this shell stands for it).
        r, _ = lib.run(pre + 'mkdir "$BOOT_MARK" && echo $$ >"$BOOT_MARK/pid"\nbusy')
        self.assertEqual(r.stdout, "busy\n", r.stderr)
        # It died before it wrote "ended".
        r, _ = lib.run(pre + 'sh -c "exit 0" & wait $!\necho $! >"$BOOT_MARK/pid"\nbusy\n'
                       'show_status 2>/dev/null | grep "started at boot"')
        self.assertEqual(r.stdout, "free\nThe backup started at boot on ttyS0 stopped before its end.\n",
                         r.stderr)
        # Ended: whatever its pid.
        r, _ = lib.run(pre + 'echo $$ >"$BOOT_MARK/pid"; : >"$BOOT_MARK/ended"\nbusy')
        self.assertEqual(r.stdout, "free\n", r.stderr)
        # boot_run_here (its mkdir under /run, not run here) leaves its script's pid there.
        with open(LINUX) as f:
            self.assertIn("printf '%s\\n' \"$$\" >\"$BOOT_MARK/pid.new\"", f.read())

    def test_each_console_has_its_own_folder_for_the_scans_mounts(self):
        lib = self.lib()
        for tty, want in (("tty1", "/run/bko-store/tty1"), ("ttyS0", "/run/bko-store/ttyS0"),
                          ("pts/3", "/run/bko-store/pts-3"), ("", "unset")):
            r, _ = lib.run(f'this_tty() {{ [ -n "{tty}" ] && echo "{tty}"; }}\nunset BKO_STORE_BASE\nstore_base\n'
                           'echo "base=${BKO_STORE_BASE:-unset}"')
            self.assertIn(f"base={want}\n", r.stdout, (tty, r.stderr))
        with open(LINUX) as f:
            self.assertIn("    store_base\n}", f.read(), "console_setup sets it")

    def test_the_first_notes_say_the_ram_line_and_remote_access_once(self):
        lib = self.lib()
        r, _ = lib.run('ram_line() { echo "Not enough RAM to copy the stick: running from it; leave it plugged in"; }\n'
                       'hostname() { echo pc; }\nNOTE_S=1\neval "$(sed -n "/^first_notes() {/,/^}/p" "$SELF")"\n'
                       'first_notes', stdin="\n")
        self.assertIn("BackOtter rescue stick, on pc", r.stdout, r.stderr)
        self.assertIn("leave it plugged in", r.stdout)
        r, _ = lib.run('ram_line() { :; }\nfailed_line() { :; }\neval "$(sed -n "/^first_notes() {/,/^}/p" "$SELF")"\n'
                       'first_notes; echo end', stdin="")
        self.assertEqual(r.stdout, "end\n", "nothing to say: nothing shown")
        # A failed unit alone is enough to show them (docs/design/plymouth.md, OQ12).
        r, _ = lib.run('ram_line() { :; }\nhostname() { echo pc; }\nNOTE_S=1\n'
                       'failed_line() { echo "Boot problems: 2 failed units (tty2: systemctl --failed)"; }\n'
                       'eval "$(sed -n "/^first_notes() {/,/^}/p" "$SELF")"\nfirst_notes', stdin="\n")
        self.assertIn("BackOtter rescue stick, on pc\n\nBoot problems: 2 failed units (tty2: systemctl --failed)\n",
                      r.stdout, r.stderr)
        r, log = lib.run('first_notes() { echo notes >>"$LOG"; }\nlaunch', codes=(1, 0))
        self.assertEqual(log, ["notes", "run ", "stty sane", "run ", "stty sane", "menu left"], r.stderr)

    KEY_NOTE = ("Remote access is ON, for the SSH keys on this stick:\n  256 SHA256:x me@pc (ED25519)\n"
                "Log in as backotter, at the address above; sudo gives root.\n")
    # What ip prints, and the FreeBSD stick's form of it.
    IP = "enp1s0           UP             192.0.2.7/24 metric 100 "
    ADDRESS = "  enp1s0: 192.0.2.7"

    PROMPT = '\nEnter: start bko-rescue (or wait %d s; "menu" in its shell shows this again) '

    def notes(self, lib, note, note_s, ram=""):
        """first_notes with NOTE as /run/backotter/remote-access; ip finds ADDRESS once the
        file "up" is there, and logs each call; clear says so."""
        with open(os.path.join(lib.dir, "note"), "w") as f:
            f.write(note)
        return (f'ram_line() {{ printf "%s" "{ram}"; }}\nfailed_line() {{ :; }}\nhostname() {{ echo pc; }}\n'
                f'clear() {{ printf "<clear>"; }}\nNOTE_S={note_s}\n'
                f'ip() {{ echo ip >>"$LOG"; [ ! -e "$T/up" ] || echo "{self.IP}"; }}\n'
                'eval "$(sed -n "/^first_notes() {/,/^}/p" "$SELF" | sed "s|/run/backotter/remote-access|$T/note|g")"\n'
                'first_notes; echo end')

    def notes_on_a_tty(self, lib, note_s, steps, hup=False):
        """The same on a pty: STEPS are (seconds after the first screen, function of the pty's
        fd).  The screen's text and the seconds from the first screen to the end."""
        body = ("trap '' HUP\n" if hup else "") + self.notes(lib, self.KEY_NOTE, note_s)
        with open(lib.log, "w"):
            pass

        def text():
            with open(os.path.join(lib.dir, "out"), encoding="utf-8") as f:
                return f.read()

        master, slave = os.openpty()
        # No echo: nothing here reads the master, and on macOS the last close of the slave waits
        # for what is unread there, for good once a process of the session has opened /dev/tty,
        # as its /bin/sh does (2026-12-28: bash never got through its exit).
        attrs = termios.tcgetattr(slave)
        attrs[3] &= ~(termios.ECHO | termios.ECHONL)
        termios.tcsetattr(slave, termios.TCSANOW, attrs)
        with open(os.path.join(lib.dir, "out"), "wb") as out:
            p = subprocess.Popen([BASH, "-c", f'BKO_CONSOLE_LIB=1 . "{LINUX}"\nSELF="{LINUX}"\n' + lib.stubs() + body],
                                 stdin=slave, stdout=out, stderr=out, start_new_session=True)
            os.close(slave)
            try:
                give_up = time.monotonic() + 30
                while "Enter: start bko-rescue" not in text():
                    self.assertLess(time.monotonic(), give_up, text())
                    time.sleep(0.01)
                began = time.monotonic()
                for at, step in steps:
                    time.sleep(max(0, began + at - time.monotonic()))
                    step(master)
                self.assertEqual(p.wait(timeout=30), 0)
                return text(), time.monotonic() - began
            finally:
                # The master first: closing it ends such a wait, and a kill does not.
                try:
                    os.close(master)
                except OSError:
                    pass    # a step closed it
                if p.poll() is None:
                    p.kill()
                    p.wait(timeout=30)

    def test_the_first_notes_show_the_address_above_the_remote_access_note(self):
        lib = self.lib()
        open(os.path.join(lib.dir, "up"), "w").close()
        r, log = lib.run(self.notes(lib, self.KEY_NOTE, 8), stdin="\n")
        self.assertEqual(r.stdout, "<clear>BackOtter rescue stick, on pc\n\nNetwork:\n" + self.ADDRESS + "\n\n"
                         + self.KEY_NOTE + self.PROMPT % 8 + "\nend\n", r.stderr)
        self.assertEqual(log, ["ip"])
        # The status screen's words are the same ones: one function.
        with open(LINUX) as f:
            src = f.read()
        self.assertEqual(src.count("ip -brief -4 address show"), 1)
        show = src[src.index("\nshow_status() {"):]
        self.assertIn("\n    network_part\n", show[:show.index("\n}\n")])

    def test_the_first_notes_without_an_address_to_name(self):
        lib = self.lib()
        # No remote-access note: no Network part, and no look for an address.
        r, log = lib.run(self.notes(lib, "", 8, ram="Low-RAM mode"), stdin="\n")
        self.assertEqual(r.stdout, "<clear>BackOtter rescue stick, on pc\n\nLow-RAM mode\n" + self.PROMPT % 8 + "\nend\n",
                         r.stderr)
        self.assertEqual(log, [])
        # remote-access's own note (menu item 2) has the address in its ssh lines: not twice.
        own = "Remote access is ON.  Connect with:\n  ssh backotter@192.0.2.7  (sudo gives root)\nPassword: x\n"
        open(os.path.join(lib.dir, "up"), "w").close()
        r, log = lib.run(self.notes(lib, own, 8), stdin="\n")
        self.assertEqual(r.stdout, "<clear>BackOtter rescue stick, on pc\n\n" + own + self.PROMPT % 8 + "\nend\n", r.stderr)
        self.assertEqual(log, [])

    def test_the_first_notes_are_drawn_again_once_an_address_comes(self):
        lib = self.lib()
        up = os.path.join(lib.dir, "up")
        text, took = self.notes_on_a_tty(lib, 4, [(1.5, lambda fd: open(up, "w").close())])
        head = "<clear>BackOtter rescue stick, on pc\n\nNetwork:\n"
        self.assertEqual(text, head + "  no IPv4 address yet\n\n" + self.KEY_NOTE + self.PROMPT % 4
                         + head + self.ADDRESS + "\n\n" + self.KEY_NOTE + self.PROMPT % 2 + "\nend\n")
        self.assertGreater(took, 3.5)
        self.assertLess(took, 6)        # 4 s in all, not 4 more

    def test_the_first_notes_with_no_address_are_drawn_once_for_the_whole_wait(self):
        text, took = self.notes_on_a_tty(self.lib(), 2, [])
        self.assertEqual((text.count("<clear>"), text.count("Enter: ")), (1, 1), text)
        self.assertGreater(took, 1.5)
        self.assertLess(took, 4)

    def test_enter_skips_the_first_notes_with_and_without_an_address(self):
        for up in (False, True):
            # At once; and after a tick, with something typed before it.
            for steps, least in (([(0.2, lambda fd: os.write(fd, b"\n"))], 0),
                                 ([(0.5, lambda fd: os.write(fd, b"x")), (1.4, lambda fd: os.write(fd, b"\n"))], 1.3)):
                with self.subTest(up=up, least=least):
                    lib = self.lib()
                    if up:
                        open(os.path.join(lib.dir, "up"), "w").close()
                    text, took = self.notes_on_a_tty(lib, 20, steps)
                    self.assertTrue(text.endswith("\nend\n"), text)
                    self.assertGreater(took, least)
                    self.assertLess(took, 10)
        # One read for the whole wait: bash loses an Enter that comes as a "read -t 1"'s time
        # runs out (2026-12-28: 5 of 160 sent near the ticks of a loop of them).
        with open(LINUX) as f:
            src = f.read()
        body = src[src.index("\nfirst_notes() {"):]
        self.assertEqual(re.findall(r"^ *read .*", body[:body.index("\n}\n")], re.M), ['    read -r -t "$NOTE_S" _'])

    def test_an_address_after_enter_draws_nothing_over_bko_rescue(self):
        lib = self.lib()
        up = os.path.join(lib.dir, "up")
        notes = self.notes
        self.notes = lambda *a: notes(*a) + "; sleep 2.5; echo rescue"      # bko-rescue, still up
        text, _ = self.notes_on_a_tty(lib, 20, [(0.2, lambda fd: os.write(fd, b"\n")),
                                                (0.5, lambda fd: open(up, "w").close())])
        self.assertTrue(text.endswith("\nend\nrescue\n"), text)
        self.assertNotIn(self.ADDRESS, text)

    def test_the_first_notes_end_at_once_with_no_terminal_to_read_from(self):
        lib = self.lib()
        began = time.monotonic()
        r, log = lib.run(self.notes(lib, self.KEY_NOTE, 20), stdin="")
        self.assertEqual(r.stdout.count("<clear>"), 1, r.stdout)
        self.assertEqual(log, ["ip"], "one look for an address: the first read ended it")
        self.assertTrue(r.stdout.endswith("\nend\n"), r.stdout)
        # Hung up, the signal ignored: read fails, and must not be taken for the time being up.
        lib = self.lib()
        text, _ = self.notes_on_a_tty(lib, 20, [(0.2, os.close)], hup=True)
        with open(lib.log) as f:
            self.assertEqual(f.read(), "ip\n")
        self.assertEqual(text.count("<clear>"), 1, text)
        self.assertTrue(text.endswith("\nend\n"), text)
        self.assertLess(time.monotonic() - began, 15)

    def test_enter_in_the_middle_of_a_redraw_leaves_nothing_to_write(self):
        # The job starts no program that writes to the terminal: one outlives the job's end, and
        # an external clear then wiped bko-rescue's first screen (2026-12-28: 26 of 1500).
        lib = self.lib()
        up = os.path.join(lib.dir, "up")
        slow = os.path.join(lib.dir, "bin", "clear")
        os.mkdir(os.path.dirname(slow))
        with open(slow, "w") as f:
            f.write('#!/bin/sh\nsleep 0.8\nprintf "<wipe>"\n')
        os.chmod(slow, 0o755)
        notes = self.notes
        self.notes = lambda *a: (notes(*a).replace('clear() { printf "<clear>"; }', "unset -f clear; PATH=$T/bin:$PATH; hash -r")
                                 + "; sleep 1.5; echo rescue")
        # The job looks at 1 s and draws; Enter at 1.4 s.
        text, _ = self.notes_on_a_tty(lib, 20, [(0.1, lambda fd: open(up, "w").close()),
                                                (1.4, lambda fd: os.write(fd, b"\n"))])
        self.assertEqual(text.partition("\nend\n")[2], "rescue\n", text)
        self.assertEqual(text.count("<wipe>BackOtter rescue stick, on pc\n"), 2, text)

    @unittest.skipUnless(shutil.which("clear"), "no clear here")
    def test_the_first_notes_clear_the_screen_as_clear_does(self):
        lib = self.lib()
        body = self.notes(lib, self.KEY_NOTE, 1).replace('clear() { printf "<clear>"; }', "unset -f clear")
        for term in ("linux", "vt220", None):
            env = {k: v for k, v in os.environ.items() if k != "TERM"} | ({"TERM": term} if term else {})
            want = subprocess.run(["clear"], env=env, capture_output=True, text=True).stdout
            self.assertEqual(bool(want), term is not None)
            r, _ = lib.run(("" if term else "unset TERM\n") + body, stdin="\n", env={"TERM": term or ""})
            self.assertTrue(r.stdout.startswith(want + "BackOtter rescue stick, on pc\n\nNetwork:"), (term, r.stdout))
            self.assertTrue(r.stdout.endswith("\nend\n"), r.stdout)

    def test_the_failed_units_line(self):
        lib = self.lib()
        # systemctl --failed --no-legend --plain: a line per failed unit; timeout runs it.
        stub = ('timeout() {{ shift; "$@"; }}\nsystemctl() {{ echo "$*" >>"$LOG"; printf "{units}"; }}\n'
                'failed_line; echo end')
        for units, want in (("", "end\n"),
                            ("pl7-a.service loaded failed failed /bin/false\\n",
                             "Boot problems: 1 failed unit (tty2: systemctl --failed)\nend\n"),
                            ("a.service loaded failed failed x\\nb.mount loaded failed failed y\\n",
                             "Boot problems: 2 failed units (tty2: systemctl --failed)\nend\n")):
            r, log = lib.run(stub.format(units=units))
            self.assertEqual(r.stdout, want, (units, r.stderr))
            self.assertEqual(log, ["--failed --no-legend --plain"], r.stderr)
        # No systemctl, or one that fails: nothing.
        r, _ = lib.run('command() { return 1; }\nfailed_line; echo end')
        self.assertEqual(r.stdout, "end\n", r.stderr)
        r, _ = lib.run('timeout() { return 124; }\nsystemctl() { :; }\nfailed_line; echo end')
        self.assertEqual(r.stdout, "end\n", r.stderr)
        # The menu's status screen says it too ("menu" in bko-rescue's shell shows the notes again).
        with open(LINUX) as f:
            src = f.read()
        show = src[src.index("\nshow_status() {"):]
        self.assertIn("failed=$(failed_line)", show[:show.index("\n}\n")])

    def test_after_a_restore_without_all_its_snapshots(self):
        """As after a whole one: the stick is taken out first, so the kernel's own reboot and
        power off, which read nothing from it.  (Never this machine's.)"""
        stubs = "".join('%s() { echo "%s $*" >>"$LOG"; }\n' % (f, f) for f in ("systemctl", "hard_reboot", "hard_poweroff"))
        for key, want in (("r", "hard_reboot "), ("p", "hard_poweroff ")):
            r, log = self.lib().run(stubs + "restore_result_screen 5 any", stdin=key + "\n")
            self.assertEqual(log, [want], r.stderr)
            self.assertIn("take the stick out", " ".join(r.stdout.split()))
            self.assertTrue(all(len(x) < 80 for x in r.stdout.splitlines()), r.stdout)

    def test_the_linux_menu_keeps_its_items_and_prompt(self):
        with open(LINUX) as f:
            src = f.read()
        for s in ("5) Back up this PC to this stick", "6) Restore this PC", 'read -r -p "Choose [1-6]: " choice || exit 0',
                  "1) bash --login ;;", "5) run_backup ;;", "6) run_restore any ;;"):
            self.assertIn(s, src)

    def test_the_font_leaves_80x24(self):
        lib = self.lib()
        # COLS ROWS WIDTH HEIGHT of the font in use -> the font (the first pick; a doubled one's
        # fallback is the next line, below).
        for args, want in (("240 67 8 16", "Uni2-Terminus32x16"),    # 1920x1080
                           ("170 48 8 16", "Uni2-Terminus32x16"),    # 1366x768: 85x24
                           ("128 48 8 16", "Uni2-Terminus24x12"),    # 1024x768
                           ("100 37 8 16", "Uni2-Terminus20x10"),    # 800x600
                           ("80 30 8 16", ""),                       # 640x480
                           ("80 25 8 16", ""),                       # VGA text
                           ("120 33 16 32", ""),                     # 32x16 already
                           ("160 50 8 12", "Uni2-Terminus24x12"),    # 1280x600 in 8x12
                           ("80 25 8 x", ""),
                           # HiDPI (docs/design/plymouth.md, OQ20): the 32x16 doubled, 64x32 cells,
                           # when it leaves 80x24.
                           ("480 135 8 16", "Uni2-Terminus32x16 -d"),  # 3840x2160: 120x33
                           ("240 67 16 32", "Uni2-Terminus32x16 -d"),  # the same in 32x16
                           ("320 100 8 16", "Uni2-Terminus32x16 -d"),  # 2560x1600: 80x25
                           ("320 90 8 16", "Uni2-Terminus32x16"),      # 2560x1440: 22 rows doubled
                           ("200 70 8 16", "Uni2-Terminus32x16"),      # 1600x1120: 50 columns doubled
                           ("120 33 32 64", ""),                       # doubled already
                           ("80 25 32 64", ""),
                           # Short of 80x24 already (a pick on a larger screen that came up
                           # smaller since): by the pixels alone, smaller fonts too.
                           ("60 16 32 64", "Uni2-Terminus32x16"),      # doubled at 1920x1080
                           ("40 11 32 64", "Uni2-Terminus28x14"),      # doubled at 1280x720
                           ("20 7 32 64", "Uni2-Terminus16"),          # doubled at 640x480
                           ("64 24 16 32", "Uni2-Terminus24x12"),      # 32x16 at 1024x768
                           ("40 15 16 32", "Uni2-Terminus16")):        # 32x16 at 640x480
            r, _ = lib.run(f"pick_font {args}")
            self.assertEqual(r.stdout.split("\n")[0], want, (args, r.stderr))
        # The doubled pick's fallback, for a kernel or setfont that refuses it: the plain pick.
        for args, want in (("480 135 8 16", ["Uni2-Terminus32x16 -d", "Uni2-Terminus32x16"]),
                           ("240 67 16 32", ["Uni2-Terminus32x16 -d"]),    # 32x16 in use: nothing else
                           ("240 67 8 16", ["Uni2-Terminus32x16"])):
            r, _ = lib.run(f"pick_font {args}")
            self.assertEqual(r.stdout.splitlines(), want, (args, r.stderr))

    def test_set_font_only_on_a_virtual_terminal(self):
        lib = self.lib()
        body = ('command() {{ return 0; }}\nshowconsolefont() {{ printf "Character count: 512\\nFont width     : 8\\n'
                'Font height    : 16\\n"; }}\nsetfont() {{ echo "setfont $*" >>"$LOG"; }}\nthis_tty() {{ echo {tty}; }}\n'
                'FONTS="{fonts}"\nset_font')
        fonts = os.path.join(lib.dir, "fonts")
        os.makedirs(fonts)
        open(os.path.join(fonts, "Uni2-Terminus32x16.psf.gz"), "w").close()
        r, log = lib.run(body.format(tty="tty1", fonts=fonts), env={"SIZE": "67 240"})
        self.assertEqual(log, [f"setfont {fonts}/Uni2-Terminus32x16.psf.gz"], r.stderr)
        r, log = lib.run(body.format(tty="ttyS0", fonts=fonts), env={"SIZE": "67 240"})
        self.assertEqual(log, [], r.stderr)
        r, log = lib.run(body.format(tty="tty1", fonts=fonts), env={"SIZE": "48 128"})   # 24x12: not there
        self.assertEqual(log, [], r.stderr)
        # kbd 2.6 and later (the Linux image's, found on it 2026-12-19): WIDTHxHEIGHTxCOUNT.
        new = body.replace('printf "Character count: 512\\nFont width     : 8\\n'
                           'Font height    : 16\\n"', 'echo 8x16x512')
        self.assertNotEqual(new, body)
        r, log = lib.run(new.format(tty="tty1", fonts=fonts), env={"SIZE": "50 160"})   # 1280x800
        self.assertEqual(log, [f"setfont {fonts}/Uni2-Terminus32x16.psf.gz"], r.stderr)
        # 3840x2160 (plymouth.md, OQ20): setfont -d; refused, the plain 32x16; neither there, nothing.
        r, log = lib.run(new.format(tty="tty1", fonts=fonts), env={"SIZE": "135 480"})
        self.assertEqual(log, [f"setfont -d {fonts}/Uni2-Terminus32x16.psf.gz"], r.stderr)
        refuse = new.replace('setfont() {{ echo "setfont $*" >>"$LOG"; }}',
                             'setfont() {{ echo "setfont $*" >>"$LOG"; [ "$1" != -d ]; }}')
        self.assertNotEqual(refuse, new)
        r, log = lib.run(refuse.format(tty="tty1", fonts=fonts), env={"SIZE": "135 480"})
        self.assertEqual(log, [f"setfont -d {fonts}/Uni2-Terminus32x16.psf.gz",
                               f"setfont {fonts}/Uni2-Terminus32x16.psf.gz"], r.stderr)
        # The doubled one in use, the screen since come up at 1920x1080 (60x16): the plain 32x16.
        doubled = new.replace("echo 8x16x512", "echo 32x64x512")
        self.assertNotEqual(doubled, new)
        r, log = lib.run(doubled.format(tty="tty1", fonts=fonts), env={"SIZE": "16 60"})
        self.assertEqual(log, [f"setfont {fonts}/Uni2-Terminus32x16.psf.gz"], r.stderr)
        # setfont's stdin is the launcher's (the console), not the pick list: kbd's getfd
        # tries fd 0 first.  Here the launcher's stdin is empty; the pick list's next line
        # would be "Uni2-Terminus32x16".
        stdin = new.replace('setfont() {{ echo "setfont $*" >>"$LOG"; }}',
                            'setfont() {{ local l=; read -r l; echo "setfont $* <$l>" >>"$LOG"; }}')
        self.assertNotEqual(stdin, new)
        r, log = lib.run(stdin.format(tty="tty1", fonts=fonts), env={"SIZE": "135 480"})
        self.assertEqual(log, [f"setfont -d {fonts}/Uni2-Terminus32x16.psf.gz <>"], r.stderr)
        os.remove(os.path.join(fonts, "Uni2-Terminus32x16.psf.gz"))
        r, log = lib.run(new.format(tty="tty1", fonts=fonts), env={"SIZE": "135 480"})
        self.assertEqual(log, [], r.stderr)


class HaikuLoop(LoopCases, unittest.TestCase):
    SCRIPT = HAIKU
    SHELL = BASH

    def setUp(self):
        if not BASH:
            self.skipTest("no bash 4.2 or later here")

    def test_a_0x0_line_becomes_80x24(self):
        lib = self.lib()
        for size, term, want in (("0 0", "xterm-256color", ["stty rows 24 columns 80"]),
                                 ("25 80", "xterm-256color", []),
                                 ("25 80", "vt100", ["stty rows 24 columns 80"]),
                                 ("24 80", "vt100", [])):
            r, log = lib.run("fix_size", env={"SIZE": size, "TERM": term})
            self.assertEqual(log, want, (size, term, r.stderr))


def bsd_case(shell):
    class BsdLoop(LoopCases, unittest.TestCase):
        SCRIPT = BSD
        SHELL = shell

        def test_term_where_getty_gave_none(self):
            lib = self.lib()
            for tty, want in (("ttyE0", "wsvt25"), ("tty00", "vt100"), ("term/a", "vt100")):
                r, _ = lib.run(f'this_tty() {{ echo {tty}; }}\nfix_size() {{ :; }}\nset_font() {{ :; }}\n'
                               'shell_env() { :; }\nunset TERM\nconsole_setup\necho "TERM=$TERM"')
                self.assertIn(f"TERM={want}", r.stdout, (tty, r.stderr))
            r, _ = lib.run('this_tty() { echo ttyE0; }\nfix_size() { :; }\nset_font() { :; }\nshell_env() { :; }\n'
                           'TERM=vt220\nconsole_setup\necho "TERM=$TERM"')
            self.assertIn("TERM=vt220", r.stdout)

        def test_the_size_from_stty_a_where_stty_has_no_size(self):
            lib = self.lib()
            stub = 'stty() {{ case $1 in size) return 1 ;; -a) printf "%s\\n" "{a}" ;; *) echo "stty $*" >>"$LOG" ;; esac; }}\n'
            for a, want in (("speed 9600 baud; rows = 0; columns = 0; ypixels = 0; xpixels = 0;", "0 0"),   # illumos
                            ("speed 115200 baud; 24 rows; 80 columns;", "24 80"),                           # a BSD
                            ("speed 9600 baud;", "")):
                r, log = lib.run(stub.format(a=a) + 'stty_size; fix_size')
                self.assertEqual(r.stdout.strip(), want, (a, r.stderr))
                self.assertEqual(log, ["stty rows 24 columns 80"] if want == "0 0" else [], a)

        def test_the_vt_font_leaves_80x24(self):
            lib = self.lib()
            for args, want in (("240 67", "terminus-b32"), ("170 48", "terminus-b32"), ("128 48", "spleen-12x24"),
                               ("100 37", ""), ("80 25", "")):
                r, _ = lib.run(f"pick_font {args}")
                self.assertEqual(r.stdout.strip(), want, (args, r.stderr))

        def test_set_font_only_where_the_loader_picked_none(self):
            lib = self.lib()
            fonts = os.path.join(lib.dir, "vt")
            os.makedirs(fonts)
            open(os.path.join(fonts, "terminus-b32.fnt"), "w").close()
            body = ('uname() {{ echo {os}; }}\nthis_tty() {{ echo {tty}; }}\nsysctl() {{ echo vt; }}\n'
                    'kenv() {{ [ -z "{kenv}" ] || echo "{kenv}"; }}\nvidcontrol() {{ echo "vidcontrol $*" >>"$LOG"; }}\n'
                    f'VT_FONTS="{fonts}"\nset_font')
            for os_, tty, kenv, want in (("FreeBSD", "ttyv0", "", [f"vidcontrol -f {fonts}/terminus-b32.fnt"]),
                                         ("FreeBSD", "ttyv0", "16x32", []),
                                         ("FreeBSD", "ttyu0", "", []),
                                         ("NetBSD", "ttyE0", "", [])):
                r, log = lib.run(body.format(os=os_, tty=tty, kenv=kenv), env={"SIZE": "67 240"})
                self.assertEqual(log, want, (os_, tty, kenv, r.stderr))

    BsdLoop.__name__ = BsdLoop.__qualname__ = "BsdLoop_" + re.sub(r"\W", "_", os.path.basename(shell))
    return BsdLoop


for _sh in SHELLS:
    globals()["BsdLoop_" + re.sub(r"\W", "_", os.path.basename(_sh))] = bsd_case(_sh)
del _sh


class Syntax(unittest.TestCase):
    def test_every_console_parses(self):
        if BASH:
            for s in (LINUX, HAIKU):
                r = subprocess.run([BASH, "-n", s], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, (s, r.stderr))
        for sh in SHELLS:
            r = subprocess.run([sh, "-n", BSD], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, (sh, r.stderr))

    def test_no_assignment_reads_one_beside_it(self):
        # FreeBSD's sh expands every word of "a=X b=${a}" before it assigns any, so b
        # gets the old a (found on the image 2026-12-19: pick_font's "fw=${f#*x}
        # fw=${fw%%:*}" divided by zero, and the screen kept its 8x16 font).  None of
        # the shells here does that, so it is checked by reading.
        assign = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)=((?:\$\{[^}]*\}|\$\([^)]*\)|\"[^\"]*\"|'[^']*'|[^\s;'\"$])*)")
        for path in (BSD, os.path.join(WT, "stick", "illumos", "on-tty")):
            with open(path) as f:
                for n, line in enumerate(f, 1):
                    words = line.strip().split(";")[0].split()
                    if len(words) < 2 or not all(assign.fullmatch(w) for w in words):
                        continue
                    for i, w in enumerate(words):
                        for earlier in words[:i]:
                            name = earlier.split("=", 1)[0]
                            self.assertNotRegex(w.split("=", 1)[1], r"\$\{?" + name + r"\b",
                                                f"{path}:{n}: {line.strip()}")

    def test_the_haiku_bridge_sets_80x24(self):
        with open(os.path.join(WT, "stick", "haiku", "on-serial.py")) as f:
            src = f.read()
        self.assertIn("ROWS, COLS = 24, 80", src)
        self.assertIn("set_size(0)", src)


def rescue_bin():
    b = os.environ.get("BKO_RESCUE_BIN")
    if b:
        return b
    for kind in ("debug", "release"):
        p = os.path.join(WT, "rescue", "target", kind, "bko-rescue")
        if os.path.exists(p):
            return p
    return None


BRIDGE = r"""
import os, pty, select, sys
pid, fd = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], sys.argv[1:])
while True:
    r, _, _ = select.select([0, fd], [], [])
    if 0 in r:
        d = os.read(0, 4096)
        if not d:
            break
        os.write(fd, d)
    if fd in r:
        try:
            d = os.read(fd, 4096)
        except OSError:
            break
        if not d:
            break
        os.write(1, d)
os.kill(pid, 9)
os.waitpid(pid, 0)
"""


class RealRescue(unittest.TestCase):
    """The Linux and BSD launchers with the real bko-rescue and the fake bko-holt
    (testvm/rescue/fake-bko-holt) on a pty: the first screen (a Machine list; a Type a
    location, its text field focused) as boot-test.py's MENU, its Console.to_menu to the
    shell and the menu, a shell from the menu and back, then Enter back to bko-rescue."""

    def setUp(self):
        self.bin = rescue_bin()
        if not self.bin or not BASH:
            self.skipTest("no bko-rescue built (rescue/target) or no bash 4.2 here")
        spec = importlib.util.spec_from_file_location("boot_test", os.path.join(WT, "stick", "boot-test.py"))
        self.bt = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.bt)

    def run_console(self, script, shell, scenario):
        t = tempfile.mkdtemp(prefix="bko-console-real-")
        self.addCleanup(shutil.rmtree, t, True)
        holt_run = os.path.join(t, "holt-run")
        os.makedirs(holt_run, mode=0o700)
        rescue = os.path.join(t, "bko-rescue")
        with open(rescue, "w") as f:
            f.write("#!/bin/sh\n"
                    f"export FAKE_BKO_HOLT_SCENARIO={RESCUE_DIR}/scenarios/{scenario}\n"
                    f"export FAKE_BKO_RUSTIC_SCENARIO={RESCUE_DIR}/rustic/lovelace\n"
                    f"export FAKE_BKO_HOLT_LOG={t}/fake.log FAKE_BKO_HOLT_RUN_DIR={holt_run}\n"
                    f"export BKO_RESCUE_RUN_DIR={t}/run BKO_RESCUE_ASSUME_REACHABLE=1\n"
                    f"export PATH={RESCUE_DIR}/fake-ssh:$PATH\n"
                    f'echo "run $*" >>{t}/runs\n'
                    f"exec {self.bin} --holt {RESCUE_DIR}/fake-bko-holt \"$@\"\n")
        os.chmod(rescue, 0o755)
        with open(os.path.join(t, "cmdline"), "w") as f:
            f.write("quiet\n")
        go = os.path.join(t, "go")
        with open(go, "w") as f:
            f.write(f"#!{shell}\nTERM=vt220; export TERM\n"
                    f'BKO_CONSOLE_LIB=1 . "{script}"\n'
                    f'RESCUE={rescue}; CMDLINE={t}/cmdline; SHELL_ENV={t}/run-b/shell-env; RUN={t}/run-b\n'
                    f'SELF="{script}"; here="{os.path.dirname(script)}"\n'
                    "set_font() { :; }\nmain\n")
        os.chmod(go, 0o755)
        proc = subprocess.Popen([sys.executable, "-c", BRIDGE, go], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

        def stop():
            # The bridge's stdin closed: it kills its pty's child, whose session then hangs up.
            proc.stdin.close()
            try:
                proc.wait(10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
            proc.stdout.close()
        self.addCleanup(stop)
        log = open(os.path.join(t, "console.log"), "wb")
        self.addCleanup(log.close)
        return self.bt.Console(proc, log), t, log

    def check(self, script, shell, scenario, old_menu):
        con, t, log = self.run_console(script, shell, scenario)
        bt = self.bt
        try:
            self.assertEqual(con.expect(bt.MENU, timeout=60, nudge=""), 0)
            self.assertEqual(con.rescue_screens, 1)
            con.send("1\n")    # the menu's Shell
            con.expect(bt.PROMPT, timeout=30)
            con.send("echo BKO-$((6 * 7))-DONE; exit\n")
            con.expect(bt.DONE, timeout=30)
            con.expect(old_menu, timeout=30)
            con.send("\n")     # Enter: back to bko-rescue, on the same screen
            con.expect(re.compile(bt.RESCUE_FIRST), timeout=60, nudge="")
        except (TimeoutError, EOFError) as e:
            log.flush()
            with open(log.name, "rb") as f:
                self.fail(f"{e}: {bt.ESCAPES.sub(b'', f.read())[-1500:]!r}")
        with open(os.path.join(t, "runs")) as f:
            self.assertEqual(f.read(), "run \n")   # one bko-rescue: the shell and menu were its children

    def test_linux_machine_list(self):
        self.check(LINUX, BASH, "app-three", re.compile(rb"Choose \[1-6\]: "))

    def test_linux_type_a_location(self):
        self.check(LINUX, BASH, "stick-empty", re.compile(rb"Choose \[1-6\]: "))

    def test_bsd_type_a_location(self):
        sh = next((s for s in SHELLS if os.path.basename(s) == "dash"), "/bin/sh")
        self.check(BSD, sh, "stick-missing", re.compile(rb"Choose \[1-4\]: "))


if __name__ == "__main__":
    unittest.main()
