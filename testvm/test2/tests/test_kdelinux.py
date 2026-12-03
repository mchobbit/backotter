"""KDE Linux (docs/design/kde-linux.md K4, K5): testvm/kdelinux/version.py, the version vm-chroot composes,
on fake btrfs top levels; the kdelinux-luks builder's arguments and prompt.  No VM, no root."""

import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parent.parent.parent
VERSION = TESTVM / "kdelinux" / "version.py"
# The builder's associative arrays need bash 4 (macOS's is 3.2).
BASH = next((b for b in ("/opt/homebrew/bin/bash", "/usr/bin/bash", "/usr/local/bin/bash") if Path(b).exists()), None)


class Version(unittest.TestCase):
    def top(self, images=(), ukis=(), layers=()):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        top = Path(d.name)
        esp = top / "@system/boot/EFI/Linux"
        esp.mkdir(parents=True)
        for v in images:
            (top / f"kde-linux_{v}.erofs").touch()
        for u in ukis:
            (esp / f"kde-linux_{u}.efi").touch()
        for v in layers:
            for x in ("data", "work"):
                (top / f"etc.mstack.v/etc_{v}.mstack/rw" / x).mkdir(parents=True)
        return top

    def run_version(self, top):
        r = subprocess.run([sys.executable, "-I", str(VERSION), str(top)], capture_output=True, text=True)
        return r.returncode, r.stdout.strip(), r.stderr

    def test_newest_whole_version(self):
        self.assertEqual(self.run_version(self.top(("1", "2"), ("1", "2"), ("1", "2")))[:2], (0, "2"))
        # compared as numbers, the counter no part of them
        self.assertEqual(self.run_version(self.top(("9", "10"), ("9", "10+2-0"), ("9", "10")))[:2], (0, "10"))

    def test_an_update_not_booted_yet_is_passed_by(self):
        rc, out, err = self.run_version(self.top(("2", "3"), ("2", "3+2-0"), ("1", "2")))
        self.assertEqual((rc, out), (0, "2"))
        self.assertIn("3 has no /etc layer yet", err)

    def test_leftovers_count_for_nothing(self):
        """A removed version's /etc layer and .extra.d, and a download cut off."""
        top = self.top(("2",), ("2",), ("1", "2", "3"))
        (top / "@system/boot/EFI/Linux/kde-linux_3.efi.extra.d").mkdir()
        (top / ".sysupdate.partial.kde-linux_4.erofs").touch()
        (top / ".sysupdate.pending.kde-linux_4.erofs.caibx").touch()
        self.assertEqual(self.run_version(top)[:2], (0, "2"))

    def test_spent_tries(self):
        self.assertEqual(self.run_version(self.top(("1", "2"), ("1", "2+0-2"), ("1", "2")))[:2], (0, "1"))

    def test_none(self):
        for top in (self.top(), self.top(("1",), (), ("1",)), self.top((), ("1",), ("1",)), self.top(("1",), ("1",), ())):
            rc, out, err = self.run_version(top)
            self.assertEqual((rc, out), (1, ""))
            self.assertIn("no version has an image file, a UKI and an /etc layer", err)


class Luks(unittest.TestCase):
    MAKE = TESTVM / "make-kdelinux.sh"

    def test_the_builders_run_as_programs(self):
        # rebuild-one.sh execs it (K5 found it without the mode bit).
        self.assertTrue(os.access(self.MAKE, os.X_OK))

    @unittest.skipIf(BASH is None, "no bash 4")
    def test_builder_refuses_another_flavor(self):
        r = subprocess.run([BASH, str(self.MAKE), "kdelinux-tpm", "/nonexistent/w"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("FLAVOR is kdelinux or kdelinux-luks", r.stderr)

    def test_rebuild_one(self):
        for guest, own in (("kdelinux", ["own kdelinux"]), ("kdelinux-luks", ["own kdelinux-luks", "own kdelinux"])):
            r = subprocess.run(["bash", str(TESTVM / "rebuild-one.sh"), "--inputs", guest], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]), (0, own), r.stderr)

    def test_the_prompt_is_one_every_typer_answers(self):
        # As KDE Linux's systemd 262.1 writes it, the escapes stripped as each does.
        raw = b"type=boot\x1b\\\x1b[0;1;39mPlease enter passphrase for disk KDELinux (root): (press TAB for no echo) \x1b[0m"
        text = re.sub(rb"\x1b\[[0-9;?]*[A-Za-z]", b"", raw)
        for f in ("console-boot.py", "vm-update", "compare/compare.py"):
            pat = re.search(r'^PROMPT = re\.compile\(rb"(.*)"\)', (TESTVM / f).read_text(), re.M)[1]
            self.assertRegex(text, pat.encode(), f)


if __name__ == "__main__":
    unittest.main()
