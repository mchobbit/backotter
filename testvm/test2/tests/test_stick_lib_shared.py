"""What bko-stick-lib gives to more than one of the stick's programs (docs/design/mondo-guided.md,
D9): the lock's refusal, os_of and what it calls (test_stick_restore_deepin.py runs them),
from_ram, stick_here, and hard_reboot and hard_poweroff, which the console takes out of the
file by itself.  Fakes only: hard_reboot and hard_poweroff are read here and never run, since
they would restart this machine."""

import os
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_stick_backup_stacks as stacks  # noqa: E402

BASH, LIB, exe, function = stacks.BASH, stacks.LIB, stacks.exe, stacks.function
LAYER = LIB.parents[3]
CONSOLE = LAYER / "usr/lib/backotter/console"
SHARED = ("os_release_name", "pretty_name", "deepin_name", "os_of", "from_ram", "stick_here", "hard_reboot", "hard_poweroff")
HARD = ("hard_reboot", "hard_poweroff")


@unittest.skipUnless(BASH, "needs bash")
class Lib(stacks.LibBase):

    def test_there_is_one_copy_of_each(self):
        for n in SHARED:
            where = [p.name for p in (LAYER / "usr/local/bin").iterdir()
                     if re.search(rf"^{n}\(\) ", p.read_text(errors="replace"), re.M)]
            self.assertEqual(where, ["bko-stick-lib"], n)

    def test_a_second_tool_is_refused_and_told_which_ones_there_are(self):
        r = self.run_bash('stick_lock bko-stick-mondo; (stick_lock bko-stick-restore 7); echo "RC=$?"')
        self.assertIn("RC=7\n", r.stdout)
        self.assertIn("bko-stick-restore: another run of bko-stick-backup, bko-stick-restore, bko-stick-mondo or "
                      "bko-realworld-1a is going (bko-stick-mondo, pid ", r.stderr)
        # It ended, so the next one isn't refused.
        r = self.run_bash('stick_lock bko-stick-backup; echo "RC=$?"')
        self.assertIn("RC=0\n", r.stdout, r.stderr)

    def test_from_ram(self):
        for fs, want in (("tmpfs", 0), ("iso9660", 1), ("", 1)):
            exe(self.t / "bin/findmnt", f'#!/bin/bash\n[[ "$*" == "-nro FSTYPE /cdrom" ]] && echo "{fs}"\n')
            self.assertIn(f"RC={want}\n", self.run_bash('from_ram; echo "RC=$?"').stdout, fs)

    def test_stick_here(self):
        exe(self.t / "bin/lsblk", '#!/bin/bash\ncase "$*" in "-no PKNAME /dev/sdb1") echo sdb ;; esac\n')
        for medium, want in (("echo /dev/sdb1", 0), ("echo /dev/sr0", 1), ("return 2", 1)):
            r = self.run_bash(f'live_medium() {{ {medium}; }}\nstick_here; echo "RC=$?"')
            self.assertIn(f"RC={want}\n", r.stdout, medium)


@unittest.skipUnless(BASH, "needs bash")
class Console(stacks.LibBase):
    """The console, in a layer of its own with the lib that a test gives it."""

    def console(self, lib, snippet):
        top = self.t / "layer"
        for d in ("usr/lib/backotter", "usr/local/bin"):
            (top / d).mkdir(parents=True, exist_ok=True)
        shutil.copy(CONSOLE, top / "usr/lib/backotter/console")
        at = top / "usr/local/bin/bko-stick-lib"
        at.unlink(missing_ok=True)
        if lib is not None:
            at.write_text(lib)
        env = {k: v for k, v in os.environ.items() if k != "RUSTIC_STRICT_EXIT"}
        return subprocess.run([BASH, "-c", f'BKO_CONSOLE_LIB=1 . "{top}/usr/lib/backotter/console"\n{snippet}'],
                              capture_output=True, text=True, timeout=60, env=env, stdin=subprocess.DEVNULL)

    def test_it_has_the_libs_two(self):
        r = self.console(LIB.read_text(), "declare -f " + " ".join(HARD))
        want = subprocess.run([BASH, "-c", "".join(function(LIB.read_text(), n, "bko-stick-lib") for n in HARD)
                               + "declare -f " + " ".join(HARD)], capture_output=True, text=True).stdout
        self.assertEqual((r.stdout, r.stderr), (want, ""))
        self.assertIn("echo b > /proc/sysrq-trigger", r.stdout)
        self.assertIn("echo o > /proc/sysrq-trigger", r.stdout)

    def test_it_has_nothing_else_of_the_lib(self):
        r = self.console(LIB.read_text(), 'declare -F say run die os_of; echo "[${LIB-}${SOURCE_STATE-}]"\n'
                         'env | grep RUSTIC; type menu cmdline_has')
        self.assertTrue(r.stdout.startswith("[]\n"), r.stdout[:200])
        self.assertNotIn("RUSTIC", r.stdout)
        # Its own menu, and its own reading of the command line.
        self.assertIn("Restore this PC", r.stdout)
        self.assertIn('"$CMDLINE"', r.stdout)

    def test_without_the_lib_systemctl(self):
        """No lib, one from before it had them, and one that ends the shell: the console starts."""
        old = LIB.read_text()
        for n in HARD:
            old = old.replace(function(old, n, "bko-stick-lib"), "")
        for lib in (None, old, "exit 3\n", "if\n"):
            r = self.console(lib, "declare -f " + " ".join(HARD) + "; echo UP")
            self.assertNotIn("sysrq", r.stdout)
            self.assertIn("systemctl reboot", r.stdout)
            self.assertIn("systemctl poweroff", r.stdout)
            self.assertTrue(r.stdout.endswith("UP\n"), r.stdout + r.stderr)
            self.assertEqual(r.stderr, "")


if __name__ == "__main__":
    unittest.main()
