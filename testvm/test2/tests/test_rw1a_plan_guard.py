"""bko-realworld-1a's check of load's plan for the disks it must leave alone
(the backup drive and the stick): plan_touches, run alone against plans
written here (rescue/stick audit F22).  Nothing here can reach a disk."""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_stick_backup_stacks as stacks  # noqa: E402  (skips as root)

RW1A = stacks.BIN / "bko-realworld-1a"


@unittest.skipUnless(stacks.BASH, "needs bash")
class PlanTouches(stacks.LibBase):

    def touches(self, disk, plan, only_disk="no"):
        p = self.t / "plan.txt"
        p.write_text(plan)
        fn = stacks.function(RW1A.read_text(), "plan_touches", "bko-realworld-1a")
        r = self.run_bash(fn + f'ONLY_DISK={only_disk}; plan_touches {disk} {p} && echo TOUCHES || echo CLEAR')
        self.assertIn(r.stdout.split("REASON=")[0].strip(), ("TOUCHES", "CLEAR"), r.stderr)
        return "TOUCHES" in r.stdout

    def test_without_only_disk_a_partition_counts(self):
        # F22: the guard without --only-disk missed /dev/sdb1 and /dev/nvme1n1p2.
        for disk, line in (("sdb", "mkfs.ext4 /dev/sdb1\n"), ("sdb", "wipefs -a /dev/sdb\n"),
                           ("sdb", "sgdisk -n 1 /dev/sdb12 x\n"), ("nvme1n1", "mkfs.xfs /dev/nvme1n1p2\n"),
                           ("nvme1n1", "/dev/nvme1n1\n"), ("mmcblk0", "dd of=/dev/mmcblk0p1,\n")):
            with self.subTest(disk=disk, line=line):
                self.assertTrue(self.touches(disk, line))

    def test_without_only_disk_other_disks_dont(self):
        for disk, line in (("sdb", "mkfs.ext4 /dev/sdba1\n"), ("sdb", "mkfs.ext4 /dev/sda1\n"),
                           ("nvme1n1", "mkfs.xfs /dev/nvme0n1p2\n"), ("sda", "/dev/sdab\n"),
                           ("nvme1n1", "/dev/nvme1n1q\n")):
            with self.subTest(disk=disk, line=line):
                self.assertFalse(self.touches(disk, line))

    def test_with_only_disk_its_comments_dont_count(self):
        plan = "# --only-disk leaves alone: /dev/sdb, /dev/sdb1\n#   vda -> /dev/vda\nmkfs.ext4 /dev/vda1\n"
        self.assertFalse(self.touches("sdb", plan, "yes"))
        self.assertTrue(self.touches("sdb", plan + "#   vdb -> /dev/sdb\n", "yes"))
        self.assertTrue(self.touches("sdb", plan + "mkfs.ext4 /dev/sdb2\n", "yes"))

    def test_the_plan_is_checked_with_it(self):
        text = RW1A.read_text()
        self.assertIn('! plan_touches "$d" "$LOGDIR/plan.txt" || die', text)
        self.assertNotIn('grep -qE "/dev/$d([^a-z0-9]|$)"', text)


if __name__ == "__main__":
    unittest.main()
