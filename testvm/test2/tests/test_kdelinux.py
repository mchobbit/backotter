"""KDE Linux (docs/design/kde-linux.md K4): testvm/kdelinux/version.py, the version vm-chroot composes,
on fake btrfs top levels.  No VM, no root."""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parent.parent.parent
VERSION = TESTVM / "kdelinux" / "version.py"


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


if __name__ == "__main__":
    unittest.main()
