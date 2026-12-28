"""ht1.sh's ro-boot block: on an ostree guest whose fstab mounts /boot with ro (RakuOS 45, Kinoite 45 and
its overlays), the commands that write grubenv remount /boot rw first and ro again at their end,
whatever that end is; another guest's commands are untouched.  The block runs in bash, and the
command it makes in sh with stub findmnt, mount and sync: no VM, no root, no host."""

import re
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_ht1_cmp import HT1

BLOCK = re.search(r"^# t2-only: ro-boot\n.*?^# t2-only-end\n", HT1.read_text(), re.M | re.S).group(0)


class RoBoot(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-ro-boot-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)

    def run_cmd(self, options, guest="kinoite45", cmd="echo write; echo ostree-1", rw=0, ro=0):
        """(exit, stdout, what ran in order) of CMD as the block leaves it for GUEST, /boot's
        options being OPTIONS, and the remounts to rw and ro ending with RW and RO."""
        log = self.t / "log"
        log.write_text("")
        for name, body in (("findmnt", f"echo {options}"), ("sync", 'echo sync >>"$T/log"'),
                           ("mount", f'echo "mount $*" >>"$T/log"; case "$*" in *remount,rw*) exit {rw} ;; *) exit {ro} ;; esac')):
            p = self.t / name
            p.write_text(f"#!/bin/sh\n{body}\n")
            p.chmod(0o755)
        out = {}
        for var in ("OSTREE_OTHER", "OSTREE_UNSET"):
            made = subprocess.run(["bash", "-uc", f'OSTREE_OTHER=$C OSTREE_UNSET=$C\n{BLOCK}printf %s "${var}"'], check=True,
                                  capture_output=True, text=True, env={"PATH": "/usr/bin:/bin", "G": guest, "C": cmd}).stdout
            log.write_text("")
            p = subprocess.run(["sh", "-c", made], capture_output=True, text=True,
                               env={"PATH": f"{self.t}:/usr/bin:/bin", "T": str(self.t)})
            out[var] = (p.returncode, p.stdout, log.read_text().splitlines())
        self.assertEqual(out["OSTREE_OTHER"], out["OSTREE_UNSET"])
        return out["OSTREE_OTHER"]

    RW, RO = "mount -o remount,rw /boot", "mount -o remount,ro /boot"

    def test_ro_is_lifted_and_put_back(self):
        for guest in ("kinoite45", "kinoite45-bazzite", "kinoite45-aurora", "rakuos45", "rakuos45-luks"):
            self.assertEqual(self.run_cmd("ro,relatime,seclabel", guest), (0, "write\nostree-1\n", [self.RW, "sync", self.RO]))
        self.assertEqual(self.run_cmd("nosuid,ro")[2], [self.RW, "sync", self.RO])

    def test_a_failed_command_keeps_its_exit_and_ro_comes_back(self):
        self.assertEqual(self.run_cmd("ro,relatime", cmd="echo no; exit 7"), (7, "no\n", [self.RW, "sync", self.RO]))
        self.assertEqual(self.run_cmd("ro,relatime", cmd="false")[0], 1)

    def test_a_remount_that_fails_fails_the_command(self):
        self.assertEqual(self.run_cmd("ro,relatime", rw=32), (1, "", [self.RW]))
        self.assertEqual(self.run_cmd("ro,relatime", ro=32), (1, "write\nostree-1\n", [self.RW, "sync", self.RO]))

    def test_a_writable_boot_is_left_alone(self):
        # ("ro" is an option of its own: not errors=remount-ro's end.)
        for options in ("rw,relatime", "rw,errors=remount-ro"):
            self.assertEqual(self.run_cmd(options), (0, "write\nostree-1\n", []))

    def test_other_guests_are_left_alone(self):
        for guest in ("kinoite44", "openkylin", "fedora44"):
            self.assertEqual(self.run_cmd("ro,relatime", guest), (0, "write\nostree-1\n", []))


if __name__ == "__main__":
    unittest.main()
