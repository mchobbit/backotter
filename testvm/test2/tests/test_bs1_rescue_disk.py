"""bs1-restore on a rescue disk (docs/design/rescue-disk.md): mybig512 holds
the Linux image in partitions 1-3 and the backups in partition 4, so the live
medium's disk (the stick) and the backup drive are one disk.  bs1-restore
refused that, "can't tell the stick (sda) from the disks"; now stick_role lets
it through with a note for the log, and still refuses a stick that is the
internal disk or that has no disk.  No root, no disks: the function and its
call site run under bash with stubs for disk_of, say and die."""

import os
import re
import shutil
import subprocess
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot: a
    # background reboot outlived test_bs1_to_stick's fakes and rebooted the
    # Thinkpad (2026-11-22).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
RESTORE = BS1 / "bs1-restore"
BASH = shutil.which("bash")


def function(path, name):
    m = re.search(rf"^{re.escape(name)}\(\) {{\n.*?^}}\n", Path(path).read_text(), re.M | re.S)
    assert m, f"no function {name} in {path}"
    return m.group(0)


def call_site():
    """bs1-restore's lines from stick= to the note, as they stand."""
    m = re.search(r'^stick=\$\(disk_of "\$medium"\)\n.*?^\[\[ -z \$role \]\] \|\| say "\$role"\n',
                  RESTORE.read_text(), re.M | re.S)
    assert m, "no stick=/stick_role call site in bs1-restore"
    return m.group(0)


# Stubs: disk_of prints FAKE_STICK for any device; say and die as bs1-common's,
# but to stdout and without a log.
STUBS = """
disk_of() { printf '%s\\n' "$FAKE_STICK"; }
say() { echo "say: $*"; }
die() { echo "die: $*"; exit 1; }
"""


@unittest.skipUnless(BASH, "needs bash")
class StickRole(unittest.TestCase):
    def role(self, stick, disk="nvme0n1", drive="sda"):
        out = subprocess.run([BASH, "-c", function(RESTORE, "stick_role") + '\nstick_role "$@"', "-",
                              stick, disk, drive], capture_output=True, text=True, timeout=10)
        return out.returncode, out.stdout, out.stderr

    def test_own_disk(self):
        """The stick and the drive apart, as before: no note."""
        self.assertEqual(self.role("sdb"), (0, "", ""))

    def test_stick_is_the_drive(self):
        rc, out, err = self.role("sda")
        self.assertEqual((rc, err), (0, ""))
        self.assertIn("the stick is the backup drive, sda", out)
        self.assertIn("docs/design/rescue-disk.md", out)

    def test_stick_is_the_internal_disk(self):
        rc, out, _ = self.role("nvme0n1")
        self.assertEqual(rc, 1)
        self.assertIn("the stick (nvme0n1) is the internal disk", out)

    def test_internal_disk_wins_over_the_drive(self):
        """A drive that is the internal disk is backup_disk's to refuse; if
        both ever matched, the stick is still refused."""
        rc, out, _ = self.role("nvme0n1", drive="nvme0n1")
        self.assertEqual(rc, 1)
        self.assertIn("internal disk", out)

    def test_no_stick(self):
        rc, out, _ = self.role("")
        self.assertEqual(rc, 1)
        self.assertIn("can't tell which disk the stick is", out)


@unittest.skipUnless(BASH, "needs bash")
class CallSite(unittest.TestCase):
    """The lines bs1-restore runs, with the stubs: a refusal dies, the rescue
    disk's note is said, and the later summary line marks the shared disk."""

    def run_site(self, stick, disk="nvme0n1", drive="sda"):
        text = (STUBS + function(RESTORE, "stick_role") + "\nmedium=/dev/fake1\n" + call_site()
                + 'echo "stick=$stick"\n')
        out = subprocess.run([BASH, "-c", text], capture_output=True, text=True, timeout=10,
                             env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "FAKE_STICK": stick,
                                  "disk": disk, "drive": drive})
        return out.returncode, out.stdout

    def test_rescue_disk_accepted(self):
        rc, out = self.run_site("sda")
        self.assertEqual(rc, 0, out)
        self.assertIn("say: the stick is the backup drive, sda", out)
        self.assertTrue(out.endswith("stick=sda\n"), out)

    def test_two_disks_quiet(self):
        rc, out = self.run_site("sdb")
        self.assertEqual((rc, out), (0, "stick=sdb\n"))

    def test_internal_refused(self):
        rc, out = self.run_site("nvme0n1")
        self.assertEqual(rc, 1)
        self.assertIn("die: the stick (nvme0n1) is the internal disk", out)
        self.assertNotIn("stick=", out)

    def test_empty_refused(self):
        rc, out = self.run_site("")
        self.assertEqual(rc, 1)
        self.assertIn("die: can't tell which disk the stick is", out)

    def test_summary_line(self):
        """'internal: ...; backup drive: ...; stick: ...' says when the stick
        and the drive are one disk, and only then."""
        m = re.search(r'^say "internal: \$disk; backup drive: \$drive; stick: .*$', RESTORE.read_text(), re.M)
        self.assertTrue(m, "no summary line in bs1-restore")
        for stick, tail in (("sda", "stick: sda (the same disk)\n"), ("sdb", "stick: sdb\n")):
            out = subprocess.run([BASH, "-c", STUBS + m.group(0)], capture_output=True, text=True, timeout=10,
                                 env={"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "disk": "nvme0n1",
                                      "drive": "sda", "stick": stick})
            self.assertEqual(out.stdout, "say: internal: nvme0n1; backup drive: sda; " + tail)

    def test_old_refusal_gone(self):
        self.assertNotIn('$stick != "$drive" ]] || die', RESTORE.read_text())


if __name__ == "__main__":
    unittest.main()
