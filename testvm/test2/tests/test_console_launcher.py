"""The rescue images' consoles as bko-rescue's launchers (docs/design/rescue-tui.md, RT13):
stick/layer/usr/lib/backotter/console (Linux, bash), stick/bsd/console (FreeBSD, NetBSD,
OpenBSD, DragonFly, illumos; POSIX sh, run here under each sh this machine has) and
stick/haiku/console (bash).  Each is sourced with BKO_CONSOLE_LIB=1 (its functions only) and
driven with stubs: the loop (three failures in a row bring the menu, however long each ran,
an end with 0 brings it and resets the count, the menu's Enter goes back, no bko-rescue keeps
it up), the dry run's flag (and its menu refusing items 5 and 6), the boot's run first, the
busy menu before each start, --menu, the console's size and font, TERM where getty gave none,
the shell's $ENV, the scan's folder per console, the first notes (the failed-units line, the address), the doubled
font on a large screen.  The bash a person gets (stick/layer/usr/lib/backotter/bashrc: the "menu"
alias, TAB completion, its silence) in a real bash, and the BSD menu's Shell, which opens it,
with boot-test.py's way from there to the system's sh.  Last, where a bko-rescue is built (rescue/target, or BKO_RESCUE_BIN), the
real thing on a pty through stick/boot-test.py's Console: its first screen, the shell, the
menu from there, and back.  No host, no VM."""

import importlib.util
import os
import re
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
BASHRC = os.path.join(WT, "stick", "layer", "usr", "lib", "backotter", "bashrc")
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
                "Log in as backotter, at the address above.\n")
    ADDRESS = "  enp1s0           UP             192.0.2.7/24 "

    PROMPT = '\nEnter: start bko-rescue (or wait %d s; "menu" in its shell shows this again) '

    def notes(self, lib, note, note_s, ram=""):
        """first_notes with NOTE as /run/backotter/remote-access; ip finds ADDRESS once the
        file "up" is there, and logs each call; clear says so."""
        with open(os.path.join(lib.dir, "note"), "w") as f:
            f.write(note)
        return (f'ram_line() {{ printf "%s" "{ram}"; }}\nfailed_line() {{ :; }}\nhostname() {{ echo pc; }}\n'
                f'clear() {{ printf "<clear>"; }}\nNOTE_S={note_s}\n'
                f'ip() {{ echo ip >>"$LOG"; [ ! -e "$T/up" ] || echo "{self.ADDRESS[2:]}"; }}\n'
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
        own = "Remote access is ON.  Connect with:\n  ssh backotter@192.0.2.7\nPassword: x\n"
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

        def test_shell_is_bash_only_with_the_start_up_file(self):
            lib = self.lib()
            here = os.path.join(lib.dir, "lib")
            os.makedirs(here)
            fake = os.path.join(lib.dir, "bash")

            def shell(system="FreeBSD", bash="exit 0", rc=True):
                with open(fake, "w") as f:
                    f.write(f'#!/bin/sh\necho "bash $*" >>"{lib.log}"\n{bash}\n')
                os.chmod(fake, 0o755)
                if rc:
                    shutil.copy(BASHRC, os.path.join(here, "bashrc"))
                elif os.path.exists(os.path.join(here, "bashrc")):
                    os.remove(os.path.join(here, "bashrc"))
                r, log = lib.run(f'uname() {{ echo {system}; }}\nhere="{here}"; BASHES="{lib.dir}/none {fake}"\nmenu_shell',
                                 stdin="echo SH-$((6 * 7))\n", env={"HOME": lib.dir})
                return log, "SH-42" in r.stdout
            self.assertEqual(shell(), (["bash -c :", f"bash --rcfile {here}/bashrc -i"], False))
            # No start-up file (illumos, an older image), a bash that doesn't run, no bash: sh.
            self.assertEqual(shell(rc=False), ([], True))
            self.assertEqual(shell(system="DragonFly", rc=False), ([], True))
            self.assertEqual(shell(bash="exit 1"), (["bash -c :"], True))
            r, log = lib.run(f'here="{here}"; BASHES="{lib.dir}/none"\nmenu_shell', stdin="echo SH-$((6 * 7))\n",
                             env={"HOME": lib.dir})
            self.assertIn("SH-42", r.stdout)

        def test_path_has_netbsds_packages_last_and_only_there(self):
            base = "/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin"
            for system, want in (("NetBSD", base + ":/usr/pkg/sbin:/usr/pkg/bin"), ("SunOS", "/usr/xpg4/bin:" + base),
                                 ("FreeBSD", base), ("OpenBSD", base), ("DragonFly", base)):
                r = subprocess.run([shell, "-c", f'uname() {{ echo {system}; }}\nBKO_CONSOLE_LIB=1 . "{BSD}"\necho "$PATH"'],
                                   capture_output=True, text=True, timeout=30)
                self.assertEqual(r.stdout.strip(), want, (system, r.stderr))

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


def load_boot_test():
    spec = importlib.util.spec_from_file_location("boot_test", os.path.join(WT, "stick", "boot-test.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class BashrcDir(unittest.TestCase):
    """A copy of the start-up file whose places for the completion script are in the test's
    folder, where one that completes "bkotest" is, and the console's $ENV file."""

    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="bko-bashrc-test-")
        self.addCleanup(shutil.rmtree, self.dir, True)
        with open(BASHRC) as f:
            text = f.read()
        self.assertEqual(text.count("for bko_f in /usr/share /usr/local/share /usr/pkg/share;"), 1)
        self.rc = os.path.join(self.dir, "bashrc")
        with open(self.rc, "w") as f:
            f.write(text.replace("/usr/share /usr/local/share /usr/pkg/share", f'"{self.dir}/none" "{self.dir}"'))
        os.makedirs(os.path.join(self.dir, "bash-completion"))
        self.completion = os.path.join(self.dir, "bash-completion", "bash_completion")
        with open(self.completion, "w") as f:
            f.write('BASH_COMPLETION_VERSINFO=(2 16)\nbkoloads=$((${bkoloads:-0} + 1))\n'
                    'complete -W "alpha-only" bkotest\n')
        self.env_file = os.path.join(self.dir, "shell-env")
        with open(self.env_file, "w") as f:
            f.write("case $- in *i*)\nalias menu='/x/console --menu'\necho \"menu: BackOtter's menu (x).\"\n;; esac\n")


@unittest.skipUnless(BASH, "no bash 4.2 or later here")
class Bashrc(BashrcDir):
    """The start-up file in a real bash on a pty, its stderr apart."""

    def env(self, **more):
        """A small environment: HOME the test's folder, $ENV the console's file."""
        e = {"PATH": os.environ["PATH"], "HOME": self.dir, "TERM": "vt100", "ENV": self.env_file}
        e.update(more)
        return {k: v for k, v in e.items() if v is not None}

    def bash(self, *args, **env):
        """(what it printed, its stderr) of BASH ARGS, a pty its terminal."""
        err = os.path.join(self.dir, "err")
        pid, fd = os.forkpty()
        if pid == 0:
            try:
                os.dup2(os.open(err, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600), 2)
                os.execve(BASH, [BASH, *args], self.env(**env))
            finally:
                os._exit(127)
        out = b""
        while True:
            try:
                b = os.read(fd, 4096)
            except OSError:
                break
            if not b:
                break
            out += b
        os.close(fd)
        os.waitpid(pid, 0)
        with open(err) as f:
            return out.decode().replace("\r", ""), f.read()

    LOOK = 'alias menu; complete -p bkotest; echo "loads $bkoloads"'
    WANT = "menu: BackOtter's menu (x).\nalias menu='/x/console --menu'\ncomplete -W 'alpha-only' bkotest\nloads 1\n"

    def test_the_alias_its_line_once_and_completion(self):
        self.assertEqual(self.bash("--rcfile", self.rc, "-ic", self.LOOK), (self.WANT, ""))
        # Read again, by hand.
        self.assertEqual(self.bash("--rcfile", self.rc, "-ic", f'. "{self.rc}"; {self.LOOK}'), (self.WANT, ""))

    def test_linux_reads_the_users_own_first_and_no_loop(self):
        with open(os.path.join(self.dir, ".bashrc"), "w") as f:
            f.write(f'echo own\nalias ll="ls -l"\n. "{self.rc}"\n')
        out = self.bash("--rcfile", self.rc, "-ic", "alias ll; " + self.LOOK, OSTYPE="linux-gnu")
        self.assertEqual(out, (self.WANT.replace("alias menu", "alias ll='ls -l'\nalias menu").join(["own\n", ""]), ""))

    def test_the_bsds_bashrc_line(self):
        with open(os.path.join(self.dir, ".bashrc"), "w") as f:
            f.write(f'. "{self.rc}"\n')
        for system in ("freebsd15.1", "netbsd", "openbsd8.0", "dragonfly6.4", "linux-gnu"):
            for args in ((), ("--rcfile", self.rc)):
                self.assertEqual(self.bash(*args, "-ic", self.LOOK, OSTYPE=system), (self.WANT, ""), (system, args))

    def test_it_says_nothing_when_something_is_missing(self):
        for case in ({"ENV": None}, {"ENV": ""}, {"ENV": self.dir + "/gone/shell-env"}, {"HOME": "/nowhere"}, {"TERM": None}):
            out, err = self.bash("--rcfile", self.rc, "-ic", "echo up", **case)
            self.assertEqual((out.replace("menu: BackOtter's menu (x).\n", ""), err), ("up\n", ""), case)
        os.remove(self.completion)
        self.assertEqual(self.bash("--rcfile", self.rc, "-ic", "echo up", ENV=None), ("up\n", ""))

    def test_another_env_file_is_left_alone(self):
        # FreeBSD's root login shell: ENV=~/.shrc, with its sh's own "bind" lines.
        shrc = os.path.join(self.dir, ".shrc")
        with open(shrc, "w") as f:
            f.write("bind ^[[A ed-search-prev-history\n")
        self.assertEqual(self.bash("--rcfile", self.rc, "-ic", "echo up", ENV=shrc), ("up\n", ""))

    def test_a_script_gets_nothing(self):
        r = subprocess.run([BASH, "-c", f'. "{self.rc}"; alias menu || echo NO-ALIAS; complete -p bkotest || echo NO-COMPLETION'],
                           capture_output=True, text=True, timeout=30, env=self.env())
        self.assertEqual(r.stdout, "NO-ALIAS\nNO-COMPLETION\n")

    def test_no_bracketed_paste_on_dragonflys_screen_alone(self):
        for term, want in (("cons25", "off"), ("cons25l1", "off"), ("xterm", "on"), ("vt100", "on")):
            out, err = self.bash("--rcfile", self.rc, "-ic", "bind -v | grep enable-bracketed-paste", TERM=term, ENV=None)
            self.assertEqual((out, err), (f"set enable-bracketed-paste {want}\n", ""), term)

    def test_dragonflys_serial_line_gets_a_terminal_with_a_cursor(self):
        for term, want in (("dialup", "vt100"), ("cons25", "cons25"), ("vt220", "vt220"), ("dumb", "dumb")):
            # As a program that the shell starts sees it.
            out, err = self.bash("--rcfile", self.rc, "-ic", "env | grep ^TERM=", TERM=term, ENV=None)
            self.assertEqual((out, err), (f"TERM={want}\n", ""), term)

    def test_with_this_machines_bash_completion(self):
        if not os.path.exists("/usr/share/bash-completion/bash_completion"):
            self.skipTest("no bash-completion here")
        out, err = self.bash("--rcfile", BASHRC, "-ic", "complete -p -D; complete -p | wc -l", ENV=None)
        self.assertEqual(err, "")
        self.assertRegex(out, r"^complete .*-F _\S+")
        self.assertGreater(int(out.split()[-1]), 10)


@unittest.skipUnless(BASH, "no bash 4.2 or later here")
class BsdMenuShell(BashrcDir):
    """The BSD console's menu on a pty, driven by boot-test.py's Console: its Shell is bash,
    where TAB completes; to_sh goes from there to the system's sh, in which a long check line
    runs; exit is the menu again.  An image without the start-up file passes the same way."""

    def menu(self, bashrc, system):
        here = os.path.join(self.dir, "lib")
        os.makedirs(here)
        if bashrc:
            shutil.copy(self.rc, here)
        sh = next((s for s in SHELLS if os.path.basename(s) == "dash"), "/bin/sh")
        go = os.path.join(self.dir, "go")
        with open(go, "w") as f:
            f.write(f'#!{sh}\nuname() {{ echo {system}; }}\nBKO_CONSOLE_LIB=1 . "{BSD}"\n'
                    f'PATH={os.environ["PATH"]}; HOME={self.dir}; RUN={self.dir}/run; here={here}; BASHES={BASH}\n'
                    "TERM=vt100; export TERM\nshow_status() { :; }\nfix_size\nshell_env\nmenu\n")
        os.chmod(go, 0o755)
        proc = subprocess.Popen([sys.executable, "-c", BRIDGE, go], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        log = open(os.path.join(self.dir, "console.log"), "wb")

        def stop():
            proc.stdin.close()
            try:
                proc.wait(10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
            proc.stdout.close()
            log.close()
        self.addCleanup(stop)
        bt = load_boot_test()
        return bt, bt.Console(proc, log, bt.TYPING_RATE.get(system.lower()))

    def drive(self, bashrc, system):
        bt, con = self.menu(bashrc, system)
        con.expect(bt.OLD_MENU, timeout=30)
        con.send("1\n")
        con.expect(bt.PROMPT, timeout=30)
        # bko_bashrc, which the start-up file sets and doesn't export, tells our bash from the
        # system's sh.  BASH_VERSION doesn't: the Mac's /bin/sh is a bash too.
        con.send('echo BKO-$((6 * 7))-END "${bko_bashrc:+bash}"\n')
        con.expect(re.compile(rb"BKO-42-END " + (b"bash" if bashrc else b"") + rb"\r?\n"), timeout=30)
        con.expect(bt.PROMPT, timeout=30)
        if bashrc:
            # A real TAB: the one word there is, and the alias the line named.
            con.send("bkotest al\t")
            con.expect(re.compile(rb"alpha-only"), timeout=30)
            con.send("\x15alias menu\n")
            con.expect(re.compile(rb"alias menu='[^']*console --menu'"), timeout=30)
            con.expect(bt.PROMPT, timeout=30)
        bt.to_sh(con, system.lower())
        con.send("export TERM=dumb; stty -echo\n")
        con.expect(bt.PROMPT, timeout=30)
        con.send(f"echo BKO-$((6 * 7))-END \"${{bko_bashrc:-sh}}\" {'x' * 300}\n")
        con.expect(re.compile(rb"BKO-42-END sh x{300}\r?\n"), timeout=30)
        con.expect(bt.PROMPT, timeout=30)
        con.send("exit\n")
        con.expect(bt.OLD_MENU, timeout=30)

    def test_freebsd(self):
        self.drive(True, "FreeBSD")

    def test_dragonfly(self):
        self.drive(True, "DragonFly")

    def test_an_image_without_it(self):
        self.drive(False, "NetBSD")


class RealRescue(unittest.TestCase):
    """The Linux and BSD launchers with the real bko-rescue and the fake bko-holt
    (testvm/rescue/fake-bko-holt) on a pty: the first screen (a Machine list; a Type a
    location, its text field focused) as boot-test.py's MENU, its Console.to_menu to the
    shell and the menu, a shell from the menu and back, then Enter back to bko-rescue."""

    def setUp(self):
        self.bin = rescue_bin()
        if not self.bin or not BASH:
            self.skipTest("no bko-rescue built (rescue/target) or no bash 4.2 here")
        self.bt = load_boot_test()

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
