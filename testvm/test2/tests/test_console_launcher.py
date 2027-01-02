"""The rescue images' consoles as bko-rescue's launchers (docs/design/rescue-tui.md, RT13):
stick/layer/usr/lib/backotter/console (Linux, bash), stick/bsd/console (FreeBSD, NetBSD,
OpenBSD, DragonFly, illumos; POSIX sh, run here under each sh this machine has) and
stick/haiku/console (bash).  Each is sourced with BKO_CONSOLE_LIB=1 (its functions only) and
driven with stubs: the loop (three failures in a row bring the menu, however long each ran,
an end with 0 brings it and resets the count, the menu's Enter goes back, no bko-rescue keeps
it up), the dry run's flag (and its menu refusing items 5 and 6), the boot's run first, the
busy menu before each start, --menu, the console's size and font, TERM where getty gave none,
the shell's $ENV, the scan's folder per console, the first notes (the failed-units line too), the doubled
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

    def test_an_enter_typed_during_a_run_doesnt_answer_the_result_screen(self):
        # A whole line and half a one, typed on a terminal while the backup (Linux: the restore too)
        # runs: after a PASS that Enter would power the PC off.
        if self.SCRIPT not in (LINUX, BSD):
            return
        for screen in ("result_screen 0",) + (("restore_result_screen 0 any",) if self.SCRIPT == LINUX else ()):
            lib = self.lib()
            # Linux: no program is run, as after a restore the stick's may be unreadable.
            bare = "PATH=/nonexistent; " if self.SCRIPT == LINUX else ""
            stubs = "".join(f'{c}() {{ echo "END {c}"; }}\n' for c in ("shutdown", "systemctl", "hard_reboot", "hard_poweroff"))
            body = f'BKO_CONSOLE_LIB=1 . "{lib.script}"\n{stubs}echo WORKING; sleep 1; {bare}{screen}; echo BACK'
            ours, theirs = os.openpty()
            p = subprocess.Popen([self.SHELL, "-c", body], stdin=theirs, stdout=theirs, stderr=theirs, start_new_session=True)
            os.close(theirs)
            got = b""

            def upto(mark):
                nonlocal got
                end = time.monotonic() + 20
                while mark not in got and time.monotonic() < end:
                    if select.select([ours], [], [], 0.2)[0]:
                        try:
                            got += os.read(ours, 4096)
                        except OSError:   # Linux: the other end is closed.
                            return
            try:
                upto(b"WORKING")
                os.write(ours, b"\nr")
                upto(b"m: menu ")
                time.sleep(0.5)
                os.write(ours, b"m\n")
                upto(b"BACK\r\n")
                p.wait(20)
            finally:
                p.kill()
                p.wait()
                os.close(ours)
            self.assertIn(b"BACK", got, screen)
            self.assertNotIn(b"not found", got, screen)
            self.assertNotIn(b"END", got, screen)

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
        if self.SCRIPT in (LINUX, BSD):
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

        # ---- FreeBSD's backup to the stick (docs/design/freebsd-stick-backup.md, step 6) ----

        def fbsd(self, lib, os_="FreeBSD", asked="1", tty="ttyv0", console="ttyv0,ttyu0,/ttyv0,ttyu0,", held=False,
                 backup=0, release=0, boot="BIOS"):
            """Stubs of a FreeBSD console: what kenv, sysctl and the lock say, bko-stick-backup's
            and bko-holt's exit statuses."""
            b, h, lock = (os.path.join(lib.dir, n) for n in ("bko-stick-backup", "bko-holt", "stick.lock"))
            for path, code, name in ((b, backup, "backup"), (h, release, "holt")):
                with open(path, "w") as f:
                    f.write(f'#!/bin/sh\necho "{name} $*" >>"{lib.log}"\nexit {code}\n')
                os.chmod(path, 0o755)
            open(lock, "w").close()
            return (f'uname() {{ echo {os_}; }}\nkenv() {{ [ "$*" = "-q bko.stick-backup" ] && echo "{asked}"; }}\n'
                    f'sysctl() {{ case $2 in machdep.bootmethod) echo "{boot}" ;; *) echo "{console}" ;; esac; }}\n'
                    f'kldload() {{ echo "kldload $*" >>"$LOG"; }}\nclear() {{ echo clear >>"$LOG"; }}\n'
                    f'this_tty() {{ echo {tty}; }}\n'
                    f'lockf() {{ return {75 if held else 0}; }}\nshutdown() {{ echo "shutdown $*" >>"$LOG"; }}\n'
                    f'BACKUP="{b}"; HOLT="{h}"; STICK_LOCK="{lock}"\n')

        def real_busy(self):
            """The console's own stick_busy_elsewhere, which Lib's stubs replace."""
            with open(BSD) as f:
                return re.search(r"^stick_busy_elsewhere\(\) \{.*?^\}\n", f.read(), re.M | re.S)[0]

        def test_the_loaders_entry_backs_up_once_per_boot_and_enter_powers_off(self):
            lib = self.lib()
            pre = self.fbsd(lib)
            r, log = lib.run(pre + 'main', codes=(0,), stdin="\n")
            self.assertEqual([x for x in log if not x.startswith("stty")],
                             ["kldload -n zfs", "clear", "holt store release --all", "backup ", "shutdown -p now", "menu boot",
                              "run ", "menu left"],
                             r.stderr)
            self.assertIn("Enter: power off   r: reboot   m: menu", r.stdout)
            # getty starts the script again: no second run.
            r, log = lib.run(pre + 'main', codes=(0,), stdin="\n")
            self.assertEqual([x for x in log if not x.startswith("stty")], ["run ", "menu left"], r.stderr)

        def test_the_boots_backup_runs_on_the_primary_console_only(self):
            for kw, runs in (({}, True), ({"tty": "ttyu0"}, False), ({"asked": ""}, False), ({"asked": "0"}, False),
                             ({"tty": "ttyu0", "console": "ttyu0,/ttyv0,ttyu0,"}, True),
                             ({"console": ""}, True), ({"os_": "NetBSD"}, False), ({"os_": "SunOS"}, False)):
                lib = self.lib()
                r, _ = lib.run(self.fbsd(lib, **kw) + 'boot_run_here && echo HERE; boot_run_here && echo TWICE; :')
                self.assertEqual(r.stdout.split(), ["HERE"] if runs else [], (kw, r.stderr))

        def test_the_result_screens_keys(self):
            # PASS: Enter powers off.  PARTIAL (3), FAIL (1) or a kill: Enter is the menu.
            for code, keys, want in ((0, "\n", ["shutdown -p now"]), (0, "r\n", ["shutdown -r now"]), (0, "x\nm\n", []),
                                     (3, "\n", []), (1, "\n", []), (137, "\n", []), (3, "p\n", ["shutdown -p now"]),
                                     (1, "r\n", ["shutdown -r now"])):
                lib = self.lib()
                r, log = lib.run(self.fbsd(lib, backup=code) + 'run_backup; echo BACK', stdin=keys)
                self.assertEqual([x for x in log if x.startswith("shutdown")], want, (code, keys, r.stderr))
                self.assertIn("BACK", r.stdout, (code, keys))

        def test_what_is_typed_before_the_backup_starts_does_not_show(self):
            """A password typed too early: nothing shows until bko-stick-backup takes over, which is told that the echo
            is off for it only.  Where it doesn't start, the echo comes back too."""
            def order(log, *want):
                at = [log.index(x) for x in want]
                self.assertEqual(at, sorted(at), log)
                self.assertEqual([x for x in log if x.startswith("stty")][:2], ["stty -echo", "stty sane"], log)
            lib = self.lib()
            pre = self.fbsd(lib, backup=0)
            with open(os.path.join(lib.dir, "bko-stick-backup"), "w") as f:
                f.write(f'#!/bin/sh\necho "backup, echo off: $BKO_ECHO_OFF" >>"{lib.log}"\n')
            _, log = lib.run(pre + 'run_backup; echo "after: $BKO_ECHO_OFF" >>"$LOG"', stdin="m\n")
            order(log, "stty -echo", "kldload -n zfs", "holt store release --all", "backup, echo off: 1", "stty sane", "after: ")
            for kw, gone in (({}, True), ({"release": 1}, False)):
                lib = self.lib()
                pre = self.fbsd(lib, **kw)
                if gone:
                    os.unlink(os.path.join(lib.dir, "bko-stick-backup"))
                _, log = lib.run(pre + 'run_backup', stdin="\n")
                order(log, "stty -echo", "holt store release --all", "stty sane")

        def test_ctrl_backslash_ends_the_backup_and_not_the_menu(self):
            # Typed on the terminal, it goes to the script too.
            for sig in ("INT", "QUIT"):
                lib = self.lib()
                pre = self.fbsd(lib)
                with open(os.path.join(lib.dir, "bko-stick-backup"), "w") as f:
                    f.write(f"#!/bin/sh\nkill -{sig} $PPID\nexit 1\n")
                r, log = lib.run(pre + 'run_backup; echo BACK', stdin="\n")
                self.assertIn("BACK", r.stdout, (sig, r.stderr))
                self.assertIn("stty sane", log, sig)

        def test_the_note_on_the_loaders_question_is_for_bios_pcs(self):
            for boot, said in (("BIOS", True), ("UEFI", False), ("", False)):
                lib = self.lib()
                r, _ = lib.run(self.fbsd(lib, boot=boot) + "run_backup", stdin="\n")
                self.assertEqual("asked for a disk's passphrase" in r.stdout and "just press Enter there" in r.stdout, said, boot)
                self.assertIn("BackOtter: backing this PC up to this stick.\n\n", r.stdout)

        def test_no_backup_starts_while_a_restore_reads_the_stick(self):
            lib = self.lib()
            r, log = lib.run(self.fbsd(lib, release=1) + 'run_backup', stdin="\n")
            self.assertEqual([x for x in log if not x.startswith("stty")], ["kldload -n zfs", "clear", "holt store release --all"])
            self.assertIn("The backup wasn't started.  Nothing was written.", r.stdout)
            self.assertIn("Enter: menu   r: reboot   p: power off", r.stdout)

        def test_the_menus_items_5_and_6_are_freebsds_only(self):
            show = 'menu() { :; }\n'
            with open(BSD) as f:
                real = re.search(r"^menu\(\) \{.*?^\}\n", f.read(), re.M | re.S)[0]
            for kw, six in (({}, True), ({"os_": "NetBSD"}, False), ({"os_": "OpenBSD"}, False),
                            ({"os_": "DragonFly"}, False), ({"os_": "SunOS"}, False)):
                lib = self.lib()
                pre = self.fbsd(lib, **kw) + show + real + 'show_status() { :; }\nrun_backup() { echo BACKUP; }\n'
                r, _ = lib.run(pre + 'menu left; echo BACK', stdin="5\n6\n\n")
                for t in ("  5) Back up this PC to this stick\n  6) Restore this PC\n", "Choose [1-6]: ", "BACKUP"):
                    self.assertEqual(t in r.stdout, six, (kw, t, r.stdout, r.stderr))
                self.assertEqual("Choose [1-4]: " in r.stdout, not six, kw)
                self.assertIn("BACK\n", r.stdout)
            # A FreeBSD image from before, with no bko-stick-backup: as the others.
            lib = self.lib()
            pre = self.fbsd(lib) + show + real + 'show_status() { :; }\nBACKUP=/nonexistent\n'
            r, _ = lib.run(pre + 'menu left', stdin="\n")
            self.assertIn("Choose [1-4]: ", r.stdout)
            # Item 6 goes to bko-rescue: from its own shell, by "exit".
            lib = self.lib()
            pre = self.fbsd(lib) + show + real + 'show_status() { :; }\n'
            r, _ = lib.run(pre + 'menu nested; echo BACK', stdin="6\n")
            self.assertIn('Type "exit" to go back to bko-rescue', r.stdout)
            self.assertIn("BACK", r.stdout)

        def test_another_consoles_backup_keeps_bko_rescue_away(self):
            for kw, busy in (({"asked": ""}, False), ({"asked": "", "held": True}, True), ({"tty": "ttyu0"}, True),
                             ({}, False), ({"os_": "NetBSD", "held": True, "tty": "ttyu0"}, False)):
                lib = self.lib()
                r, _ = lib.run(self.fbsd(lib, **kw) + self.real_busy() + 'stick_busy_elsewhere && echo BUSY; :')
                self.assertEqual("BUSY" in r.stdout, busy, (kw, r.stderr))
            # The boot's, on the primary console: started, ended, and died before its end.
            lib = self.lib()
            pre = self.fbsd(lib, tty="ttyu0") + self.real_busy()
            state = 'mkdir -p "$RUN/boot-backup"; {}\nstick_busy_elsewhere && echo BUSY; backup_status'
            for do, busy, says in (('echo $$ >"$RUN/boot-backup/pid"', True, "The backup is running on ttyv0."),
                                   ('echo 999999999 >"$RUN/boot-backup/pid"', False, "stopped before its end"),
                                   (': >"$RUN/boot-backup/ended"', False, "has ended; its result is there")):
                r, _ = lib.run(pre + state.format(do))
                self.assertEqual("BUSY" in r.stdout, busy, (do, r.stderr))
                self.assertIn(says, r.stdout)
            # A look for backups holds the same lock, so neither is named alone.
            r, _ = lib.run(self.fbsd(lib, asked="", held=True) + 'backup_status')
            self.assertIn("A backup, or a look for backups, is running on another console: don't reboot\nor power off now.\n", r.stdout)
            # The loop shows the menu instead.
            r, log = lib.run(self.fbsd(lib, asked="") + 'stick_busy_elsewhere() { return 0; }\nlaunch')
            self.assertEqual(log, ["menu busy"], r.stderr)

        def menus(self, lib, keys, pre="", how="left", **kw):
            """The real menu of a FreeBSD console (KW: fbsd's) with KEYS; what it said and did."""
            with open(BSD) as f:
                src = f.read()
            real = "".join(re.search(rf"^{n}\(\) \{{.*?^\}}\n", src, re.M | re.S)[0] for n in ("menu", "stick_busy_elsewhere"))
            r, log = lib.run(self.fbsd(lib, **kw) + "menu() { :; }\n" + real + "show_status() { echo STATUS; }\n"
                             + 'reboot() { echo "reboot" >>"$LOG"; }\npoweroff() { echo "poweroff" >>"$LOG"; }\n'
                             + 'ps() { cat "$T/ps" 2>/dev/null; }\n' + pre + f"menu {how}; echo BACK", stdin=keys)
            return r.stdout, [x for x in log if x != "clear" and not x.startswith("stty")]

        def test_reboot_and_power_off_ask_while_a_backup_runs_elsewhere(self):
            say = "A backup is running on ttyv0.  Stopping it now leaves it unfinished.\n"
            boot = 'mkdir -p "$RUN/boot-backup"; echo $$ >"$RUN/boot-backup/pid"\n'
            for key, what, does in (("3", "reboot", "shutdown -r now"), ("4", "power off", "shutdown -p now")):
                ask = f"{say}y: {what} all the same   Enter: back to the menu "
                for typed, goes in (("y", True), ("", False), ("n", False), ("yes", False), ("Y", False), (key, False)):
                    lib = self.lib()
                    out, log = self.menus(lib, f"{key}\n{typed}\n\n", boot, tty="ttyu0")
                    self.assertIn(ask, out)
                    self.assertEqual(log, [does] if goes else [], (key, typed))
                    self.assertEqual("That isn't on the list.\nChoose [1-6]: " in out, not goes and typed != "", (key, typed, out))
                    self.assertTrue(out.endswith("BACK\n"), out)
                # Nothing runs: at once, and with no question.
                lib = self.lib()
                out, log = self.menus(lib, f"{key}\n\n", asked="")
                self.assertEqual((log, "all the same" in out), ([does], False))
                # The end of what is typed is no y.
                lib = self.lib()
                out, log = self.menus(lib, f"{key}\n", boot, tty="ttyu0")
                self.assertEqual(log, [])
            # The other sticks' systems go down as they did.
            for os_, does in (("SunOS", ["reboot", "poweroff"]), ("NetBSD", ["shutdown -r now", "shutdown -p now"])):
                lib = self.lib()
                out, log = self.menus(lib, "3\n4\n\n", os_=os_, held=True)
                self.assertEqual((log, "all the same" in out), (does, False))

        def test_the_question_says_what_runs_and_where(self):
            sh = "  500     1 ttyv0    /bin/sh /usr/local/lib/backotter/console\n"
            other = "    7     1 -        /usr/sbin/cron -s\n  900   899 ttyu0    grep bko-holt stick-backup\n"
            for ps, want in (
                    (sh + "  510   500 pts/0    /usr/local/bin/bko-holt stick-backup --try-anyway\n", "A backup is running on pts/0"),
                    (sh + "  510   500 ttyv0    /usr/local/bin/bko-rescue\n"
                          "  511   510 -        /usr/local/bin/bko-holt store scan --json --base /var/run/bko-store/ttyv0\n",
                     "A look for backups is running on ttyv0"),
                    ("  511     1 -        /usr/local/bin/bko-holt store scan --json\n", "A look for backups is running on another console"),
                    ("  511   512 -        /usr/local/bin/bko-holt store scan --json\n  512   511 -        loop\n",
                     "A look for backups is running on another console"),
                    ("", "A backup, or a look for backups, is running on another console")):
                lib = self.lib()
                with open(os.path.join(lib.dir, "ps"), "w") as f:
                    f.write(other + ps)
                out, log = self.menus(lib, "4\n\n\n", asked="", held=True)
                self.assertIn(f"\n{want}.  Stopping it now leaves it unfinished.\ny: power off all the same", out)
                self.assertEqual(log, [])

        def test_a_wrong_key_is_said(self):
            for kw, prompt in (({}, "Choose [1-6]: "), ({"os_": "NetBSD"}, "Choose [1-4]: ")):
                for keys, n in (("7\n\n", 1), ("x\n1x\n\n", 2), ("\n", 0), ("5\n6\n\n", 0 if not kw else 2)):
                    out, _ = self.menus(self.lib(), keys, "run_backup() { :; }\n", how="left" if keys != "5\n6\n\n" or kw else "nested", **kw)
                    self.assertEqual(out.count(f"\nThat isn't on the list.\n{prompt}"), n, (kw, keys, out))
            # Gone again with the next key.
            out, _ = self.menus(self.lib(), "x\n5\n\n", "run_backup() { :; }\n")
            self.assertTrue(out.endswith("Restore this PC\n  Enter: back to bko-rescue\n\nChoose [1-6]: BACK\n"), out)

        def test_the_shells_hint_names_what_the_menu_has(self):
            for os_, does in (("FreeBSD", "remote access, back up or restore with the stick, reboot, power off"),
                              ("NetBSD", "remote access, reboot, power off"), ("SunOS", "remote access, reboot, power off")):
                lib = self.lib()
                lib.run(self.fbsd(lib, os_=os_) + "shell_env")
                with open(os.path.join(lib.dir, "run", "shell-env")) as f:
                    self.assertIn(f"echo \"menu: BackOtter's menu ({does}).\"\n", f.read(), os_)

        def test_freebsds_disks_say_which_one_is_the_stick(self):
            """FreeBSD's disks with size, USB, model and "(this stick)", from odd facts too; a command that
            hangs costs DISKS_WAIT and its own facts, and no more; nothing but these commands is run."""
            lib = self.lib()
            facts = {
                "names": "cd0 da10 da1 da0 ada0 mmcsd0 nda0\n",
                "root": "/dev/ufs/BACKOTTER-1a\t/\tufs\tro\t1 1\ntmpfs\t/tmp\ttmpfs\trw\t0 0\n",
                "tree": "0 DISK cd0 0 2048 hd 0 sc 0\n0 DISK ada0 500107862016 512 hd 16 sc 63\n"
                        "1 PART ada0s1 100 512 i 1 o 1 ty freebsd xs MBR xt 165\n2 LABEL ufs/BACKOTTER-99 100 512 i 0 o 0\n"
                        "0 DISK da0 30752000000 512 hd 255 sc 63\n1 PART da0s2 3000000 512 i 2 o 1 ty freebsd xs MBR xt 165\n"
                        "2 LABEL ufs/BACKOTTER-1a 3000000 512 i 0 o 0\n0 DISK da1 0 512 hd 0 sc 0\n",
                "geom": "Geom name: ada0\nProviders:\n1. Name: ada0\n   Mediasize: 500107862016 (466G)\n"
                        "   descr: Samsung SSD 860 EVO\n   ident: S1\n\nGeom name: da0\nProviders:\n1. Name: da0\n"
                        "   Mediasize: 30752000000 (29G)\n   descr: SanDisk \033[2J(x) Ultra  \n\nGeom name: da1\n"
                        "   Mediasize: 0 (0B)\n   descr: Reader\n\nGeom name: nda0\n   Mediasize: 1024209543168 (954G)\n"
                        "   descr: (null)\n",
                "cam": "scbus0 on ahcich0 bus 0:\n<Samsung SSD 860 EVO 1>  at scbus0 target 0 lun 0 (pass0,ada0)\n"
                       "scbus4 on umass-sim0 bus 0:\n<SanDisk (x) 1.00>  at scbus4 target 0 lun 0 (da0,pass2)\n"
                       "<Reader>  at scbus4 target 0 lun 1 (pass3,da1)\nscbus-1 on xpt0 bus 0:\n"
                       "<>  at scbus-1 target -1 lun ffffffff (xpt0)\n"}
            for k, t in facts.items():
                with open(os.path.join(lib.dir, k), "w") as f:
                    f.write(t)

            def stubs(hangs="", os_="FreeBSD"):
                out = f'uname() {{ echo {os_}; }}\nDISKS_WAIT={5 if hangs else 50}\n'
                out += 'sysctl() { echo "sysctl $*" >>"$LOG"; case $2 in kern.disks) f=names ;; *) f=tree ;; esac; answer; }\n'
                out += f'answer() {{ case " {hangs} " in *" $f "*) exec sleep 30 ;; esac; cat "{lib.dir}/$f"; }}\n'
                for c, f in (("mount", "root"), ("geom", "geom"), ("camcontrol", "cam")):
                    out += f'{c}() {{ echo "{c} $*" >>"$LOG"; f={f}; answer; }}\n'
                return out
            names = ["ada0", "da0", "da1", "da10", "mmcsd0", "nda0"]
            r, log = lib.run(stubs() + "disks")
            self.assertEqual(r.stdout.splitlines(), [
                "ada0     466 GiB       Samsung SSD 860 EVO",
                "da0     28.6 GiB  USB  SanDisk ?[2J(x) Ultra  (this stick)",
                "da10",
                "da1    no medium  USB  Reader",
                "mmcsd0",
                "nda0     954 GiB"], r.stderr)
            self.assertEqual(log, ["sysctl -n kern.disks", "mount -p", "sysctl -n kern.geom.conftxt", "geom disk list",
                                   "camcontrol devlist -v"])
            self.assertEqual([f for f in os.listdir(os.path.join(lib.dir, "run")) if f.startswith("disks.")], [])
            for hangs, want in (("cam", "da0     28.6 GiB       SanDisk ?[2J(x) Ultra  (this stick)"), ("geom", "da0  (this stick)"),
                                ("tree", "da0"), ("root", "da0")):
                t0 = time.monotonic()
                r, _ = lib.run(stubs(hangs) + "disks")
                self.assertLess(time.monotonic() - t0, 10, hangs)
                self.assertIn(want, r.stdout.splitlines(), hangs)
                self.assertEqual(sorted(x.split()[0] for x in r.stdout.splitlines()), names, hangs)
            # Nothing at all: said, not "none found".
            r, _ = lib.run(stubs("names") + "ifconfig() { :; }\nhostname() { echo h; }\nshow_status")
            self.assertIn("Disks:\n  not known: the system does not answer\n", r.stdout)
            # The others' stay as they were: names.
            r, log = lib.run(stubs(os_="DragonFly") + "disks")
            self.assertEqual(r.stdout.split(), names)
            self.assertEqual(log, ["sysctl -n kern.disks"])

        def test_freebsds_menu_says_that_the_stick_stays_in(self):
            say = "Disks:\n  da0\n\nRunning from this stick: leave it plugged in.\n"
            for os_ in ("FreeBSD", "NetBSD", "OpenBSD", "DragonFly", "SunOS"):
                lib = self.lib()
                r, _ = lib.run(self.fbsd(lib, os_=os_) + "disks() { echo da0; }\nifconfig() { :; }\nhostname() { echo h; }\n"
                               "show_status")
                self.assertEqual(say in r.stdout, os_ == "FreeBSD", (os_, r.stdout, r.stderr))
                self.assertEqual("plugged in" in r.stdout, os_ == "FreeBSD", os_)

        def test_each_freebsd_console_has_its_own_folder_for_the_scan(self):
            lib = self.lib()
            for kw, want in (({}, "/var/run/bko-store/ttyv0"), ({"tty": "pts/3"}, "/var/run/bko-store/pts-3"),
                             ({"os_": "OpenBSD"}, "")):
                r, _ = lib.run(self.fbsd(lib, **kw) + 'unset BKO_STORE_BASE\nstore_base; echo "B=${BKO_STORE_BASE:-}"')
                self.assertEqual(r.stdout.strip(), f"B={want}", (kw, r.stderr))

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
