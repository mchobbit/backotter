"""bko-stick-backup's and bko-realworld-1a's plain-partition source open
(bko-stick-lib: refuse_dirty, find_roots, mount_installed, refuse_unmounted,
unmounted_esps), run alone against fakes for dumpe2fs, xfs_logprint, lsblk,
findmnt, blockdev, mount and umount.  Nothing here can reach a disk.  Each
case is one the audit of 2026-12-23 found (F2, F3, F4, F10): every fix
refuses more, or keeps the source read-only; none changes a restore."""

import glob
import os
import stat
import sys
import textwrap
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_stick_backup_stacks as stacks  # noqa: E402  (skips as root)
from test_stick_backup_deepin import fake_blockdev  # noqa: E402

BASH, exe = stacks.BASH, stacks.exe


def a_block_device():
    """A block device of this machine, for mount_installed's `-b` test: every
    tool that would touch it is a fake."""
    for p in sorted(glob.glob("/dev/*")):
        try:
            if stat.S_ISBLK(os.stat(p).st_mode):
                return p
        except OSError:
            pass
    return None


BLK = a_block_device()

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


class Fakes(stacks.LibBase):
    """lsblk, findmnt, mount, umount, blockdev and dumpe2fs as files say:
    T/fstype ("DEV FSTYPE"), T/parent ("DEV DISK"), T/fstab ("SOURCE TARGET
    FSTYPE OPTIONS", findmnt -F's evaluated lines), T/mounts ("DEV DIR" for
    each mount); each mount's line, and whether DEV was read-only then
    (blockdev's flag), in T/calls."""

    def setUp(self):
        super().setUp()
        t = self.t
        for n in ("fstype", "parent", "fstab", "mounts", "calls", "blockdev.calls"):
            (t / n).write_text("")
        (t / "src").mkdir()
        (t / "dumpe2fs.out").write_text(CLEAN_EXT4)
        exe(t / "bin" / "blockdev", fake_blockdev(t))
        exe(t / "bin" / "dumpe2fs", f"#!/bin/bash\ncat {t}/dumpe2fs.out\n")
        exe(t / "bin" / "lsblk", f"""#!/bin/bash
case "$1" in
-no) case "$2" in
     FSTYPE) awk -v d="$3" '$1 == d {{ print $2 }}' {t}/fstype ;;
     PKNAME) awk -v d="$3" '$1 == d {{ print $2 }}' {t}/parent ;;
     *) exit 1 ;;
     esac ;;
*) exit 1 ;;
esac
""")
        exe(t / "bin" / "findmnt", f"""#!/bin/bash
case "$1 $2" in
"-rn -S") grep -q "^$3 " {t}/mounts ;;
"-F {t}/src/etc/fstab") cut -d' ' -f1-3 {t}/fstab ;;
"-R -nro") awk -v d="$4" '$2 == d || index($2, d "/") == 1 {{ print $1 }}' {t}/mounts ;;
*) exit 1 ;;
esac
""")
        exe(t / "bin" / "mount", f"""#!/bin/bash
dev=${{@: -2:1}} dir=${{@: -1}}
f={t}/ro/${{dev//\\//_}}
[[ -e $f ]] && ro=RO || ro=RW
echo "mount $* $ro" >>{t}/calls
echo "$dev $dir" >>{t}/mounts
""")
        exe(t / "bin" / "umount", f"""#!/bin/bash
[[ $1 == --recursive || $1 == -R ]] && {{ : >{t}/mounts; exit 0; }}
awk -v d="$1" '$2 != d' {t}/mounts >{t}/mounts.new; mv {t}/mounts.new {t}/mounts
""")

    def put(self, name, *lines):
        (self.t / name).write_text("".join(x + "\n" for x in lines))

    def ro(self):
        return sorted(f.name.replace("_", "/") for f in (self.t / "ro").iterdir())

    def calls(self):
        return (self.t / "calls").read_text().splitlines()


@unittest.skipUnless(BASH, "needs bash")
class ReadOnly(Fakes):
    """F10: a partition is read-only at block level whenever find_roots or
    mount_installed mounts it, and writable again once unmounted."""

    def test_find_roots_probes_read_only_and_leaves_them_writable(self):
        exe(self.t / "bin" / "lsblk", '#!/bin/bash\n[[ "$*" == "-lnpo NAME,TYPE,FSTYPE /dev/vda" ]] || exit 1\n'
            'printf "/dev/vda disk\\n/dev/vda1 part vfat\\n/dev/vda2 part ext4\\n/dev/vda3 part xfs\\n"\n')
        r = self.run_bash("INTERNAL=(vda)\nfind_roots\necho \"ROOTS=${ROOTS[*]:-}\"")
        self.assertIn("ROOTS=", r.stdout, r.stderr)
        self.assertEqual([c.split()[-1] for c in self.calls()], ["RO", "RO"], self.calls())
        self.assertEqual(self.ro(), [])
        blk = (self.t / "blockdev.calls").read_text()
        for d in ("/dev/vda2", "/dev/vda3"):
            self.assertIn(f"--setro {d}\n", blk)
            self.assertIn(f"--setrw {d}\n", blk)
        self.assertNotIn("/dev/vda1", blk)

    def mounted(self, fstab=(), more=""):
        self.put("fstype", "/dev/vda2 ext4", *(f"{BLK} vfat",) * bool(BLK))
        self.put("parent", "/dev/vda2 vda", *(f"{BLK} vda",) * bool(BLK))
        (self.t / "src" / "etc").mkdir()
        (self.t / "src" / "etc" / "fstab").write_text("# the fake findmnt reads T/fstab\n")
        self.put("fstab", *fstab)
        return self.run_bash('INTERNAL=(vda)\nmount_installed /dev/vda2\necho "RO=$(cat $RUN/ro-parts)"\n' + more)

    @unittest.skipUnless(BLK, "needs a block device's path (only fakes touch it)")
    def test_mount_installed_sets_each_device_read_only_first(self):
        (self.t / "src" / "boot").mkdir()
        r = self.mounted([f"{BLK} /boot vfat umask=0077"],
                         'umount --recursive "$SRC"\nrelease_src\necho "AFTER=$(cat $RUN/ro-parts)"')
        self.assertIn("REASON=\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual([c.split()[-1] for c in self.calls()], ["RO", "RO"], self.calls())
        self.assertIn(f"RO=/dev/vda2\n{BLK}\n", r.stdout)
        self.assertIn("AFTER=\n", r.stdout)
        self.assertEqual(self.ro(), [])

    def test_still_mounted_stays_read_only(self):
        r = self.mounted(more='release_src\necho "AFTER=$(cat $RUN/ro-parts)"')
        self.assertIn("AFTER=/dev/vda2\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.ro(), ["/dev/vda2"])

    def test_no_read_only_no_mount(self):
        # blockdev --setro that doesn't take: refused before any mount.
        exe(self.t / "bin" / "blockdev", '#!/bin/bash\n[[ $1 == --getro ]] && echo 0\nexit 0\n')
        r = self.mounted()
        self.assertIn("REASON=can't set /dev/vda2 read-only (blockdev --setro)", r.stdout, r.stderr)
        self.assertEqual(self.calls(), [])

    def test_read_only_already_stays_so(self):
        (self.t / "ro").mkdir(exist_ok=True)
        (self.t / "ro" / "_dev_vda2").write_text("")
        r = self.mounted(more='umount --recursive "$SRC"\nrelease_src')
        self.assertIn("REASON=\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.ro(), ["/dev/vda2"])
        self.assertNotIn("--setrw", (self.t / "blockdev.calls").read_text())

    def test_mounted_elsewhere_left_as_it_is(self):
        self.put("mounts", "/dev/vda2 /run/elsewhere")
        r = self.mounted()
        self.assertIn("REASON=\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.ro(), [])
        self.assertNotIn("--setro", (self.t / "blockdev.calls").read_text())

    def test_a_later_run_frees_what_an_earlier_one_left(self):
        (self.t / "ro").mkdir(exist_ok=True)
        (self.t / "ro" / "_dev_vda5").write_text("")
        (self.t / "run" / "ro-parts").write_text("/dev/vda5\n")
        r = self.run_bash("release_src")
        self.assertEqual(self.ro(), [], r.stdout + r.stderr)


if __name__ == "__main__":
    unittest.main()
