"""bko-stick-backup's and bko-realworld-1a's plain-partition source open
(bko-stick-lib: refuse_dirty, find_roots, mount_installed, refuse_unmounted,
unmounted_esps), run alone against fakes for dumpe2fs, xfs_logprint, lsblk,
findmnt, blockdev, mount and umount.  Nothing here can reach a disk.  Each
case is one the audit of 2026-12-23 found (F2, F3, F4, F10): every fix
refuses more, or keeps the source read-only; none changes a restore."""

import sys
import textwrap
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_stick_backup_stacks as stacks  # noqa: E402  (skips as root)

BASH, exe = stacks.BASH, stacks.exe

CLEAN_EXT4 = textwrap.dedent("""\
    Filesystem volume name:   <none>
    Filesystem features:      has_journal ext_attr resize_inode dir_index filetype extent 64bit flex_bg sparse_super large_file huge_file dir_nlink extra_isize metadata_csum
    Filesystem state:         clean
    First orphan inode:       0
    """)


@unittest.skipUnless(BASH, "needs bash")
class Dirty(stacks.LibBase):
    """F4: refuse_dirty refuses what holt's source open refuses (d3), and an
    ext* dumpe2fs can't read, and an unclean ext2 or journal-less ext4."""

    def dirty(self, fs, out="", rc=0, logprint=""):
        (self.t / "dumpe2fs.out").write_text(out)
        (self.t / "logprint.out").write_text(logprint)
        exe(self.t / "bin" / "dumpe2fs", f'#!/bin/bash\n[[ $1 == -h ]] || exit 9\ncat {self.t}/dumpe2fs.out\nexit {rc}\n')
        exe(self.t / "bin" / "xfs_logprint", f'#!/bin/bash\n[[ $1 == -t ]] || exit 9\ncat {self.t}/logprint.out\n')
        r = self.run_bash(f'refuse_dirty /dev/vda2 {fs}; echo WENT ON')
        return r.stdout

    def assertRefused(self, out, *words):
        self.assertNotIn("WENT ON", out)
        self.assertIn("REASON=", out)
        for w in words:
            self.assertIn(w, out)

    def test_clean_ext4_goes_on(self):
        self.assertIn("WENT ON", self.dirty("ext4", CLEAN_EXT4))

    def test_ext4_journal_to_replay(self):
        out = self.dirty("ext4", CLEAN_EXT4.replace("has_journal", "has_journal needs_recovery"))
        self.assertRefused(out, "journal needs replaying")

    def test_failed_dumpe2fs_is_refused(self):
        # An incompat feature the stick's e2fsprogs doesn't know: dumpe2fs
        # exits without a features line; before, the check passed silently.
        self.assertRefused(self.dirty("ext4", "dumpe2fs: Filesystem has unsupported feature(s)\n", rc=1),
                           "dumpe2fs -h can't read its superblock (exit 1)")
        self.assertRefused(self.dirty("ext2", "", rc=0), "dumpe2fs -h can't read")
        self.assertRefused(self.dirty("ext4", CLEAN_EXT4, rc=1), "exit 1")

    def test_orphans_to_clean_up_are_refused(self):
        self.assertRefused(self.dirty("ext4", CLEAN_EXT4.replace("metadata_csum", "metadata_csum orphan_file orphan_present")),
                           "orphan_present")
        self.assertRefused(self.dirty("ext4", CLEAN_EXT4.replace("First orphan inode:       0", "First orphan inode:       131")),
                           "first orphan inode 131")
        # orphan_file alone (no pending list) is clean.
        self.assertIn("WENT ON", self.dirty("ext4", CLEAN_EXT4.replace("metadata_csum", "metadata_csum orphan_file")))

    def test_unclean_without_a_journal_is_refused(self):
        ext2 = CLEAN_EXT4.replace("has_journal ", "")
        self.assertIn("WENT ON", self.dirty("ext2", ext2))
        self.assertIn("WENT ON", self.dirty("ext4", ext2))
        for state in ("not clean", "clean with errors"):
            with self.subTest(state):
                self.assertRefused(self.dirty("ext2", ext2.replace("state:         clean", f"state:         {state}")),
                                   f'no journal) is in state "{state}"')
                self.assertRefused(self.dirty("ext4", ext2.replace("state:         clean", f"state:         {state}")),
                                   "not clean")
        # A journaled ext4's own state isn't what tells it (its journal does).
        self.assertIn("WENT ON", self.dirty("ext4", CLEAN_EXT4.replace("state:         clean", "state:         not clean")))

    def test_dirty_xfs_is_refused(self):
        head = "    data device: 0x10302\n    log device: 0x10302 daddr: 1048624 length: 4096\n\n"
        self.assertIn("WENT ON", self.dirty("xfs", logprint=head + "    log tail: 3 head: 3 state: <CLEAN>\n"))
        self.assertRefused(self.dirty("xfs", logprint=head + "    log tail: 3 head: 51 state: <DIRTY>\n"),
                           "XFS log needs replaying")
        self.assertRefused(self.dirty("xfs", logprint="xfs_logprint: unknown log format\n"), "gave no log state")

    def test_other_filesystems_are_not_looked_at(self):
        self.assertIn("WENT ON", self.dirty("vfat", rc=1))


if __name__ == "__main__":
    unittest.main()
