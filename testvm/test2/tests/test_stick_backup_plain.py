"""bko-stick-backup's and bko-realworld-1a's plain-partition source open
(bko-stick-lib: refuse_dirty, find_roots, mount_installed, refuse_unmounted,
unmounted_esps), run alone against fakes for dumpe2fs, xfs_logprint, lsblk,
findmnt, blockdev, mount and umount.  Nothing here can reach a disk.  Each
case is one the audit of 2026-12-23 found (F2, F3, F4, F10): every fix
refuses more, or keeps the source read-only; none changes a restore."""

import glob
import os
import stat
import subprocess
import sys
import textwrap
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_stick_backup_stacks as stacks  # noqa: E402  (skips as root)
from test_stick_backup_deepin import fake_blockdev, put as stacks_put  # noqa: E402

BASH, exe = stacks.BASH, stacks.exe


def a_block_device():
    """A block device of this machine, for mount_installed's `-b` test: every
    tool that would touch it is a fake.  Not a symlink to one (systemd's
    /dev/gpt-auto-root): the script goes by the device it leads to."""
    for p in sorted(glob.glob("/dev/*")):
        try:
            if stat.S_ISBLK(os.lstat(p).st_mode):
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
                                   f'it has no journal, and is in state "{state}"')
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


# findmnt -F T/src/etc/fstab -enPo SOURCE,TARGET,FSTYPE,OPTIONS and -nPo SOURCE,
# as util-linux writes them: T/fstab's "SOURCE TARGET FSTYPE OPTIONS [SPEC]"
# lines (fstab's \040 for a blank), SOURCE "-" for a tag no device here has
# (-e evaluates it to nothing), SPEC the line's own device (default SOURCE);
# -P's \xNN for ", \, $, ` and what isn't printable.
FAKE_FSTAB = r"""
import re, sys
t, mode = sys.argv[1], sys.argv[2]
def p(v):
    v = re.sub(r"\\([0-7]{3})", lambda m: chr(int(m.group(1), 8)), v)
    return "".join("\\x%02x" % ord(c) if c in '"\\$`' or not c.isprintable() else c for c in v)
for line in open(t + "/fstab"):
    f = line.split()
    if not f:
        continue
    src, spec = f[0], (f[4] if len(f) > 4 else f[0])
    if mode == "-nPo":
        print('SOURCE="%s"' % p(spec))
    else:
        print('SOURCE="%s" TARGET="%s" FSTYPE="%s" OPTIONS="%s"' % ("" if src == "-" else p(src), p(f[1]), p(f[2]), p(f[3])))
"""


class Fakes(stacks.LibBase):
    """lsblk, findmnt, mount, umount, blockdev and dumpe2fs as files say:
    T/fstype ("DEV FSTYPE"), T/parent ("DEV DISK"), T/fstab ("SOURCE TARGET
    FSTYPE OPTIONS [SPEC]", findmnt -F's lines: FAKE_FSTAB), T/mounts ("DEV
    DIR" for each mount); each mount's line, and whether DEV was read-only then
    (blockdev's flag), in T/calls."""

    def setUp(self):
        super().setUp()
        t = self.t
        for n in ("fstype", "parent", "fstab", "mounts", "calls", "blockdev.calls", "parts"):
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
-dno) [[ $2 == PARTTYPE ]] && awk -v d="$3" '$1 == d {{ print $3 }}' {t}/parts ;;
-lnpo) [[ "$2 $3" == "NAME,TYPE,FSTYPE /dev/vda" ]] && {{ echo "/dev/vda disk"; awk '{{ print $1, "part", ($2 == "-" ? "" : $2) }}' {t}/parts; }} ;;
*) exit 1 ;;
esac
""")
        exe(t / "bin" / "findmnt", f"""#!/bin/bash
case "$1 $2" in
"-rn -S") grep -q "^$3 " {t}/mounts ;;
"-rn -o") [[ "$3 $4" == "TARGET -S" ]] && awk -v d="$5" '$1 == d {{ print $2 }}' {t}/mounts ;;
"-F {t}/src/etc/fstab") case "$3 $4" in
    "-enPo SOURCE,TARGET,FSTYPE,OPTIONS" | "-nPo SOURCE") exec python3 {t}/fake-fstab.py {t} "$3" ;;
    *) exit 1 ;;
    esac ;;
"-R -nro") awk -v d="$4" '$2 == d || index($2, d "/") == 1 {{ print $1 }}' {t}/mounts ;;
*) exit 1 ;;
esac
""")
        (t / "fake-fstab.py").write_text(FAKE_FSTAB)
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
    def test_a_mount_point_with_a_blank_is_mounted(self):
        (self.t / "src" / "mnt" / "my disk").mkdir(parents=True)
        r = self.mounted([f"{BLK} /mnt/my\\040disk vfat umask=0077"])
        self.assertIn("REASON=\n", r.stdout, r.stdout + r.stderr)
        self.assertTrue(self.calls()[-1].endswith(f"{BLK} {self.t}/src/mnt/my disk RO"), self.calls())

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

    def test_realworld_1a_frees_them_at_its_end(self):
        # bko-realworld-1a's finish() (a run that stops before the wipe) and
        # its last check (the restored system's layout) leave nothing
        # read-only once nothing mounts it.
        rw = (stacks.BIN / "bko-realworld-1a").read_text()
        fin = stacks.function(rw, "finish", "bko-realworld-1a")
        self.assertIn("release_src", fin)
        tail = rw[rw.index('chroot_dump "$LOGDIR/after.json"'):]
        self.assertRegex(tail, r'must umount --recursive "\$SRC"\nrelease_src\n')
        self.put("fstype", "/dev/vda2 ext4")
        self.put("parent", "/dev/vda2 vda")
        (self.t / "src" / "etc").mkdir()
        (self.t / "src" / "etc" / "fstab").write_text("# the fake findmnt reads T/fstab\n")
        fm = self.t / "bin" / "findmnt"
        fm.rename(self.t / "bin" / "findmnt.fake")
        exe(fm, f'#!/bin/bash\n[[ $1 == -rn && $# == 2 ]] && {{ grep -q " $2$" {self.t}/mounts; exit; }}\n'
            f'exec {self.t}/bin/findmnt.fake "$@"\n')
        r = self.run_bash('INTERNAL=(vda) OWN_MNT=yes LOGDIR= RESULT=FAIL WIPED=no STAMP=x BK=/nonexistent CFG=/nonexistent\n'
                          'mount_installed /dev/vda2\n'
                          'echo "RO=$(cat $RUN/ro-parts)"\nfinish', extra=fin)
        self.assertIn("RO=/dev/vda2\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.ro(), [], r.stdout + r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class MissingDevice(Fakes):
    """F3: an fstab line whose device isn't here stops mount_installed, but
    for noauto or nofail, and a loop file or a bind of a folder."""

    def mount(self, *fstab):
        self.put("fstype", "/dev/vda2 ext4")
        (self.t / "src" / "etc").mkdir(exist_ok=True)
        (self.t / "src" / "etc" / "fstab").write_text("# the fake findmnt reads T/fstab\n")
        (self.t / "src" / "home").mkdir(exist_ok=True)
        self.put("fstab", *fstab)
        return self.run_bash('INTERNAL=(vda)\nmount_installed /dev/vda2\necho WENT ON').stdout

    def test_a_device_not_here_stops_it(self):
        out = self.mount("/dev/mapper/home /home ext4 defaults")
        self.assertIn("REASON=fstab: /home's device /dev/mapper/home isn't here", out)
        self.assertNotIn("WENT ON", out)
        out = self.mount("/dev/disk/by-uuid/0000-gone /home ext4 rw,relatime")
        self.assertIn("REASON=fstab: /home's device /dev/disk/by-uuid/0000-gone isn't here", out)

    def test_noauto_nofail_loop_and_bind_go_on(self):
        for opts in ("defaults,nofail", "noauto,user", "loop,ro", "bind"):
            with self.subTest(opts):
                self.put("mounts")
                out = self.mount(f"/dev/mapper/home /home ext4 {opts}")
                self.assertIn("WENT ON", out)
                self.assertIn("fstab: not mounting /home", out)

    def test_a_tag_no_device_has_is_a_device_not_here(self):
        # Audit 2026-12-23 review (278e1742): findmnt -e leaves SOURCE empty for a
        # UUID=, LABEL=, PARTUUID= or PARTLABEL= no device here has; -r wrote it
        # as nothing, and read took the mount point for the device: a nofail USB
        # disk's line stopped every plain backup.
        out = self.mount("- /mnt/usbbackup ext4 defaults,nofail UUID=0a0b-usb")
        self.assertIn("WENT ON", out)
        self.assertIn("fstab: not mounting /mnt/usbbackup (UUID=0a0b-usb isn't here; the installed system doesn't "
                      "need it to boot: defaults,nofail)", out)
        self.put("mounts")
        out = self.mount("- /data xfs defaults LABEL=data")
        self.assertIn("REASON=fstab: /data's device LABEL=data isn't here", out)
        self.assertNotIn("WENT ON", out)

    def noted(self, *fstab):
        self.put("fstype", "/dev/vda2 ext4")
        (self.t / "src" / "etc").mkdir(exist_ok=True)
        (self.t / "src" / "etc" / "fstab").write_text("# the fake findmnt reads T/fstab\n")
        self.put("mounts")
        self.put("fstab", *fstab)
        r = self.run_bash('INTERNAL=(vda)\nmount_installed /dev/vda2 >/dev/null\necho WENT ON\naway_words; fstab_network $SRC/etc/fstab; printf "NEVER %s\\n" "${NEVER[@]}"')
        return r.stdout.split("WENT ON\n")[1].split("REASON=")[0].splitlines() if "WENT ON" in r.stdout else r.stdout

    def test_what_isnt_here_is_noted_for_the_confirm_screen(self):
        self.assertEqual(self.noted("- /mnt/My\\040disk ext4 defaults,nofail UUID=0a", "- /data auto nosuid,nodev,nofail LABEL=data",
                                    "nas:/srv /net nfs4 defaults", "//nas/x /smb cifs defaults", "me@nas:/y /ssh fuse.sshfs noauto",
                                    "/dev/sr0x /media/cdrom0 udf,iso9660 user,noauto"), [
            "this PC's fstab mounts LABEL=data at /data when it is there, and it isn't",
            "this PC's fstab mounts UUID=0a at /mnt/My disk when it is there, and it isn't",
            "on another computer (mounted at /net) (nas:/srv)", "on another computer (mounted at /smb) (//nas/x)",
            "on another computer (mounted at /ssh) (me@nas:/y)", "NEVER "])
        # An auto line that the system needs stops it, as any other.
        self.assertIn("REASON=fstab: /data's device LABEL=data isn't here", self.mount("- /data auto defaults LABEL=data"))
        tab = "ctmp PARTUUID=0a1b2c3d-03 /dev/urandom tmp\n"
        stacks_put(self.t / "src", {"etc/crypttab": tab})
        self.assertEqual(self.noted("/dev/mapper/ctmp /tmp ext4 defaults"),
                         ["NEVER what is in /tmp: this PC makes it anew, and empty, each time it starts"])

    def test_a_stale_swap_tag_goes_on(self):
        out = self.mount("- none swap sw UUID=0000-gone", "- none swap sw PARTLABEL=swap2")
        self.assertIn("WENT ON", out)
        self.assertIn("fstab: not mounting none (swap)", out)
        self.assertNotIn("can't find the device", out)

    def test_a_random_key_tmp_goes_on(self):
        # A /tmp the installed system keys afresh from /dev/urandom at each boot
        # is never opened on the stick, and holds nothing to back up (its
        # partition is refuse_unmounted's, random_key_dev).
        tab = "ctmp PARTUUID=0a1b2c3d-03 /dev/urandom tmp,cipher=aes-xts-plain64\nhome PARTUUID=0a1b2c3d-04 none luks\n"
        stacks_put(self.t / "src", {"etc/crypttab": tab})
        out = self.mount("/dev/mapper/ctmp /tmp ext4 defaults")
        self.assertIn("WENT ON", out)
        self.assertIn("fstab: not mounting /tmp (/dev/mapper/ctmp: a mapping made anew from a random key at each boot "
                      "(the installed system's crypttab): nothing to back up)", out)
        # A passphrase's (luks, not opened here) still stops it.
        self.put("mounts")
        out = self.mount("/dev/mapper/home /home ext4 defaults")
        self.assertIn("REASON=fstab: /home's device /dev/mapper/home isn't here", out)
        # OpenRC's dmcrypt (Gentoo, Alpine, Artix), by udev's name too.
        (self.t / "src" / "etc" / "crypttab").unlink()
        stacks_put(self.t / "src", {"etc/conf.d/dmcrypt": "target=crypt-tmp\nsource='/dev/vda5'\noptions='-c aes -d /dev/urandom'\n"})
        self.put("mounts")
        out = self.mount("/dev/disk/by-id/dm-name-crypt-tmp /tmp ext4 defaults")
        self.assertIn("WENT ON", out)
        self.assertIn("(its /etc/conf.d/dmcrypt): nothing to back up)", out)

    def test_an_fstab_findmnt_cant_write_so_stops_it(self):
        self.put("fstype", "/dev/vda2 ext4")
        (self.t / "src" / "etc").mkdir(exist_ok=True)
        (self.t / "src" / "etc" / "fstab").write_text("# the fake findmnt reads T/fstab\n")
        self.put("fstab", "/dev/vda3 /home ext4 defaults")
        (self.t / "fake-fstab.py").write_text('import sys\nprint(\'SOURCE="/dev/vda3" TARGET="/home"\')\n')
        out = self.run_bash('INTERNAL=(vda)\nmount_installed /dev/vda2\necho WENT ON').stdout
        self.assertIn(f"REASON=fstab: findmnt -F {self.t}/src/etc/fstab -P gave a line bko-stick-backup can't read", out)
        self.assertNotIn("WENT ON", out)


@unittest.skipUnless(BASH, "needs bash")
class FstabLines(Fakes):
    """fstab_lines: findmnt -P's fields, an empty one kept, each line's own
    device beside the one here, one mount point before those under it."""

    def lines(self, *fstab):
        (self.t / "src" / "etc").mkdir(exist_ok=True)
        (self.t / "src" / "etc" / "fstab").write_text("# the fake findmnt reads T/fstab\n")
        self.put("fstab", *fstab)
        r = self.run_bash('fstab_lines "$SRC/etc/fstab" | tr "\\037" "|"')
        return r.stdout.split("REASON=")[0].splitlines()

    def test_fields(self):
        self.assertEqual(self.lines("/dev/vda3 /boot/efi vfat umask=0077 PARTUUID=0a-01",
                                    "- /mnt/x ext4 defaults,nofail UUID=1",
                                    "/dev/vda2 /boot ext4 defaults UUID=2"), [
            "/boot|/dev/vda2|UUID=2|ext4|defaults",
            "/boot/efi|/dev/vda3|PARTUUID=0a-01|vfat|umask=0077",
            "/mnt/x||UUID=1|ext4|defaults,nofail"])
        self.assertEqual(self.lines(), [])

    def test_escapes_kept_for_printf(self):
        # A blank in a mount point (fstab's \040) is as it is in -P; a quote,
        # a backslash or a $ is \xNN, which mount_installed's printf %b undoes.
        out = self.lines('/dev/vda3 /srv/my\\040disk ext4 defaults', '/dev/vda4 /srv/a"$b ext4 x')
        self.assertEqual(out, ["/srv/a\\x22\\x24b|/dev/vda4|/dev/vda4|ext4|x", "/srv/my disk|/dev/vda3|/dev/vda3|ext4|defaults"])


@unittest.skipUnless(BASH, "needs bash")
class Unmounted(Fakes):
    """F2 and F3: refuse_unmounted counts only mounts in the tree at $SRC, and
    stops at a partition with no filesystem signature but a boot loader's,
    an extended container or a random key's."""

    def refuse(self, parts, mounts, crypttab=None, files=None, links=(), internal="vda", more=""):
        self.put("parts", *parts)
        self.put("mounts", *mounts)
        # dev_path's readlink -f: the /dev/disk/by-* links LINKS ("LINK DEV").
        self.put("links", *links)
        exe(self.t / "bin" / "readlink", f"""#!/bin/bash
[[ $1 == -f ]] || exec /usr/bin/readlink "$@"
m=$(awk -v d="$2" '$1 == d {{ print $2 }}' {self.t}/links)
echo "${{m:-$2}}"
""")
        if crypttab is not None:
            files = dict(files or {}, **{"etc/crypttab": crypttab})
        stacks_put(self.t / "src", files or {})
        return self.run_bash(f'INTERNAL=({internal})\n{more}refuse_unmounted "WHY"\necho WENT ON\n'
                             'echo "LEFT_EMPTY=${LEFT_EMPTY[*]:-}"').stdout

    def src(self, dev, at=""):
        return f"{dev} {self.t}/src{at}"

    def test_all_mounted_in_src_goes_on(self):
        out = self.refuse(["/dev/vda1 vfat c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "/dev/vda2 ext4 x", "/dev/vda3 swap x"],
                          [self.src("/dev/vda2"), self.src("/dev/vda1", "/boot/efi")])
        self.assertIn("WENT ON", out)

    def test_a_mount_outside_src_counts_as_none(self):
        out = self.refuse(["/dev/vda2 ext4 x", "/dev/vda5 ext4 x"],
                          [self.src("/dev/vda2"), "/dev/vda5 /run/bko-store/tty1/m0"])
        self.assertIn("REASON=/dev/vda5 (ext4) is mounted at /run/bko-store/tty1/m0, not by the installed system", out)
        self.assertIn("; WHY", out)
        self.assertNotIn("WENT ON", out)
        out = self.refuse(["/dev/vda2 ext4 x", "/dev/vda5 xfs x"], [self.src("/dev/vda2")])
        self.assertIn("REASON=/dev/vda5 (xfs) isn't mounted by the installed system, so it wouldn't be backed up; WHY", out)

    def test_a_partition_without_a_signature_stops_it(self):
        out = self.refuse(["/dev/vda1 ext4 0x83", "/dev/vda3 - 0x83"], [self.src("/dev/vda1")])
        self.assertIn("REASON=/dev/vda3 holds no filesystem", out)
        self.assertNotIn("WENT ON", out)
        out = self.refuse(["/dev/vda1 ext4 x", "/dev/vda3 - 0FC63DAF-8483-4772-8E79-3D69D8477DE4"], [self.src("/dev/vda1")])
        self.assertIn("REASON=/dev/vda3 holds no filesystem", out)

    def test_boot_loader_and_extended_partitions_go_on(self):
        for pt in ("21686148-6449-6E6F-744E-656564454649", "0x5", "0xf", "0x85", "0x41"):
            with self.subTest(pt):
                out = self.refuse(["/dev/vda1 - " + pt, "/dev/vda2 ext4 x"], [self.src("/dev/vda2")])
                self.assertIn("WENT ON", out)

    def test_a_random_keys_partition_goes_on(self):
        tab = "# <name> <device> <key> <options>\ncryptswap /dev/vda3 /dev/urandom swap,cipher=aes-xts-plain64\n"
        out = self.refuse(["/dev/vda2 ext4 x", "/dev/vda3 - 0x82"], [self.src("/dev/vda2")], tab)
        self.assertIn("WENT ON", out)
        self.assertIn("/dev/vda3: a random key's", out)
        # A passphrase's (plain dm-crypt /home) is still refused.
        tab = "home /dev/vda3 none plain,cipher=aes-xts-plain64\n"
        out = self.refuse(["/dev/vda2 ext4 x", "/dev/vda3 - 0x83"], [self.src("/dev/vda2")], tab)
        self.assertIn("REASON=/dev/vda3 holds no filesystem", out)

    SWAP = ["/dev/vda2 ext4 x", "/dev/vda3 - 0657fd6d-a4ab-43c4-84e5-0933c84b4f4f"]

    def test_a_kernel_name_counts_only_with_one_internal_disk(self):
        # Two internal disks may come up with each other's names: crypttab's
        # /dev/vda3 may be the other disk's partition here.
        tab = "cryptswap /dev/vda3 /dev/urandom swap\n"
        out = self.refuse(self.SWAP, [self.src("/dev/vda2")], tab, internal="vda vdb")
        self.assertIn("REASON=/dev/vda3 holds no filesystem", out)
        # By PARTUUID (or by-id, by-path) it is the same partition either way.
        tab = "cryptswap PARTUUID=0A1B2C3D-0000-4000-8000-000000000003 /dev/urandom swap\n"
        link = ["/dev/disk/by-partuuid/0a1b2c3d-0000-4000-8000-000000000003 /dev/vda3"]
        out = self.refuse(self.SWAP, [self.src("/dev/vda2")], tab, links=link, internal="vda vdb")
        self.assertIn("WENT ON", out)
        tab = "cryptswap /dev/disk/by-id/nvme-X-part3 /dev/urandom swap\n"
        out = self.refuse(self.SWAP, [self.src("/dev/vda2")], tab, links=["/dev/disk/by-id/nvme-X-part3 /dev/vda3"],
                          internal="vda vdb")
        self.assertIn("WENT ON", out)

    def test_nixos_random_encryption_goes_on(self):
        # swapDevices = [{ device = "/dev/disk/by-partuuid/..."; randomEncryption.enable = true; }]:
        # no crypttab; a generated mkswap unit runs cryptsetup plainOpen.
        uuid = "0a1b2c3d-0000-4000-8000-000000000003"
        unit = f"mkswap-dev-disk-by\\x2dpartuuid-{uuid}.service"
        script = ("#!/nix/store/b-bash/bin/bash\nset -e\n"
                  "cryptsetup plainOpen -c aes-xts-plain64 -d /dev/urandom \\\n"
                  f"  --sector-size=4096 /dev/disk/by-partuuid/{uuid} dev-disk-by\\x2dpartuuid-{uuid}\n"
                  f"mkswap /dev/mapper/dev-disk-by\\x2dpartuuid-{uuid}\n")
        files = {"etc/static": ("/nix/store/e-etc/etc",), "etc/systemd/system": ("/etc/static/systemd/system",),
                 f"nix/store/e-etc/etc/systemd/system/{unit}": ("/nix/store/u-units/" + unit,),
                 f"nix/store/u-units/{unit}": ("[Service]\nType=oneshot\n"
                                                 "ExecStart=/nix/store/s-unit-script-mkswap-start/bin/mkswap-start\n"),
                 "nix/store/s-unit-script-mkswap-start/bin/mkswap-start": script}
        link = [f"/dev/disk/by-partuuid/{uuid} /dev/vda3"]
        out = self.refuse(self.SWAP, [self.src("/dev/vda2")], files=files, links=link, internal="vda vdb")
        self.assertIn("WENT ON", out)
        self.assertIn(f"/dev/vda3: a random key's (its NixOS swap unit {unit})", out)
        # A passphrase's (no -d, or a key file) is still refused.
        out = self.refuse(self.SWAP, [self.src("/dev/vda2")], links=link, internal="vda vdb", files={
            "nix/store/s-unit-script-mkswap-start/bin/mkswap-start": script.replace("-d /dev/urandom", "-d /root/k")})
        self.assertIn("REASON=/dev/vda3 holds no filesystem", out)

    def test_openrc_dmcrypt_random_swap_goes_on(self):
        conf = "# /etc/conf.d/dmcrypt\nswap=crypt-swap\nsource='/dev/vda3'\n\ntarget=home\nsource=\"/dev/vda4\"\n"
        parts = self.SWAP + ["/dev/vda4 - 0x83"]
        out = self.refuse(parts, [self.src("/dev/vda2")], files={"etc/conf.d/dmcrypt": conf})
        self.assertIn("/dev/vda3: a random key's (its /etc/conf.d/dmcrypt)", out)
        self.assertIn("REASON=/dev/vda4 holds no filesystem", out)      # home: a passphrase's
        conf = "swap=crypt-swap\nsource='/dev/vda3'\noptions='-c aes-xts-plain64 -s 512'\n"   # (no -d: typed)
        out = self.refuse(self.SWAP, [self.src("/dev/vda2")], files={"etc/conf.d/dmcrypt": conf})
        self.assertIn("REASON=/dev/vda3 holds no filesystem", out)
        conf = "target=tmp\nsource='/dev/vda3'\noptions='-c aes -d /dev/urandom'\n"
        out = self.refuse(self.SWAP, [self.src("/dev/vda2")], files={"etc/conf.d/dmcrypt": conf})
        self.assertIn("WENT ON", out)

    def test_microsoft_reserved_and_rapid_start_go_on(self):
        for pt in ("E3C9E316-0B5C-4DB8-817D-F92DF00215AE", "D3BFE2DE-3DAF-11DF-BA40-E3A556D89593"):
            with self.subTest(pt):
                out = self.refuse(["/dev/vda1 - " + pt, "/dev/vda2 ext4 x"], [self.src("/dev/vda2")])
                self.assertIn("WENT ON", out)

    def test_a_type_that_holds_no_filesystem_is_said(self):
        out = self.refuse(["/dev/vda1 - 21686148-6449-6E6F-744E-656564454649", "/dev/vda2 ext4 x", "/dev/vda5 - 0x5"],
                          [self.src("/dev/vda2")])
        self.assertIn("WENT ON", out)
        self.assertIn("/dev/vda1: no filesystem, as its type (BIOS boot, 21686148-6449-6e6f-744e-656564454649) holds "
                      "none: nothing to back up", out)
        self.assertIn("/dev/vda5: no filesystem, as its type (an extended partition's container, 0x5) holds none", out)

    def test_refuse_nosig_alone_for_the_e6_path(self):
        # E6 (an ESP the installed system never mounts): bko-holt source open
        # passes over a partition with no signature in silence, so the run
        # checks those first, while the installed system is mounted; a
        # filesystem it doesn't mount is source open's to refuse.
        parts = ["/dev/vda1 vfat c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "/dev/vda2 ext4 x", "/dev/vda3 - 0x83",
                 "/dev/vda4 ext4 x"]
        self.put("parts", *parts)
        r = self.run_bash('INTERNAL=(vda)\nrefuse_nosig "WHY"\necho WENT ON')
        self.assertIn("REASON=/dev/vda3 holds no filesystem", r.stdout)
        self.assertIn("; WHY", r.stdout)
        self.assertNotIn("WENT ON", r.stdout)
        self.put("parts", *(parts[:2] + parts[3:]))
        r = self.run_bash('INTERNAL=(vda)\nLEAVE_EMPTY=()\nrefuse_nosig "WHY"\necho WENT ON')
        self.assertIn("WENT ON", r.stdout, r.stdout + r.stderr)
        text = stacks.SCRIPT.read_text()
        i = text.index("        if unmounted_esps; then\n")
        e6 = text[i:text.index("            open_stacked\n", i)]
        self.assertIn('refuse_nosig "$THIS backs up only what the installed system mounts"\n            release_src', e6)

    def test_the_hint_says_where_to_type_it(self):
        # Audit 2026-12-23 review: the console's backup (menu item 5, the boot
        # entry's run) takes no options; --leave-empty is typed in its Shell.
        text = stacks.SCRIPT.read_text()
        self.assertIn('LEAVE_EMPTY_HINT="If it holds nothing you need, type this in the stick\'s Shell (menu item 1), '
                      'and a restore then makes it again, empty: bko-stick-backup --leave-empty"', text)
        console = (stacks.BIN.parent.parent / "lib" / "backotter" / "console").read_text()
        self.assertIn('echo "  1) Shell"', console)
        self.assertIn("1) bash --login ;;", console)
        # Tagged left-empty:NAME, the kernel's name, beside excluded: and degraded:.
        self.assertIn('for p in ${LEFT_EMPTY[@]+"${LEFT_EMPTY[@]}"}; do\n    opts+=(--tag "left-empty:${p#/dev/}")\n'
                      '    SNAPOPTS+=(--tag "left-empty:${p#/dev/}")\ndone\n', text)

    def test_the_user_may_leave_one_empty(self):
        parts = ["/dev/vda2 ext4 x", "/dev/vda3 - 0x83", "/dev/vda4 - 0x83"]
        hint = 'LEAVE_EMPTY_HINT="if so, --leave-empty:"\n'
        out = self.refuse(parts, [self.src("/dev/vda2")], more=hint + "LEAVE_EMPTY=(/dev/vda3)\n")
        self.assertIn("/dev/vda3: NOT BACKED UP, as asked (--leave-empty)", out)
        self.assertIn("REASON=/dev/vda4 holds no filesystem", out)
        self.assertIn("; WHY.  if so, --leave-empty: /dev/vda4", out)
        out = self.refuse(parts, [self.src("/dev/vda2")], more="LEAVE_EMPTY=(/dev/vda3 /dev/vda4)\n")
        self.assertIn("WENT ON", out)
        self.assertIn("LEFT_EMPTY=/dev/vda3 /dev/vda4", out)
        # Never one with a filesystem the installed system doesn't mount.
        out = self.refuse(["/dev/vda2 ext4 x", "/dev/vda3 ext4 x"], [self.src("/dev/vda2")],
                          more="LEAVE_EMPTY=(/dev/vda3)\n")
        self.assertIn("REASON=/dev/vda3 (ext4) isn't mounted by the installed system", out)


@unittest.skipUnless(BASH, "needs bash")
class ChosenOut(stacks.LibBase):
    """PASS says "complete", so a backup that lacks anything ends PARTIAL, what was
    left out by choice named as a choice (until 2027-01 it was a PASS, after
    which Enter powers the PC off)."""

    def end(self, state):
        """How the script's last lines and finish() end with STATE."""
        text = stacks.SCRIPT.read_text()
        last = text[text.index("STEP=done RESULT=PASS REASON=\n"):]
        fns = "".join(stacks.function(text, n) for n in (
            "left_text", "vol_size", "gaps_words", "partial_words", "partial_list", "partial_rest", "lacks", "result_partial",
            "restore_whys", "excl_text", "stick_gone", "stick_full", "log_to_ram", "why_fail", "result_lines", "finish"))
        exe(self.t / "bin" / "lsblk", '#!/bin/bash\necho 4294967296\n')
        (self.t / "work" / "warnings.txt").write_text("")
        r = self.run_bash("""OWN_MNT=no S0_PENDING=no ON_STICK=yes HDR_DIR= STICK= PW= PW_OURS=no POWEROFF=yes EXCL=() DEGRADED=() LEFT_EMPTY=()
SNAP_ID=abc SNAP_CHECKED=yes PARTIAL=0 LEFT_OUT=0 NO_IGNORE=0 PARTIAL_UNNAMED=no LEFT=() GAPS=() ZVOLS=() BES=() UNLISTED=() RAW_DIRTY=no RESTORE= STACKED=no NAME=N STAMP=s MDIR= WROTE=yes
declare -A CAND=([/home]=2147483648)
sync() { :; }
systemctl() { echo "systemctl $*"; }
""" + f"{state}\ntrap finish EXIT\n{last}", extra=fns)
        return r.returncode, r.stdout, (self.t / "work" / "RESULT").read_text()

    def test_complete_is_a_pass(self):
        rc, out, result = self.end("")
        self.assertEqual((rc, result.splitlines()[0]), (0, "PASS"), out)
        self.assertIn("RESULT: PASS.  The backup is complete, and all of it was read back from the stick.\n", out)
        self.assertTrue(out.endswith("You can turn this PC off now, and then take the stick out.\nsystemctl poweroff\n"), out)

    def test_anything_left_out_is_partial_and_named(self):
        for state, line, said in (
                ("EXCL=(/home)", "  what is in /home (2.0 GiB): you left it out\n", "not backed up: /home (2.0 GiB)"),
                ("LEFT_EMPTY=(/dev/vda3)", "  what is in the partition /dev/vda3 (4.0 GiB): you left it out (--leave-empty), "
                 "and a restore gives it back empty\n", "left empty: /dev/vda3 (4.0 GiB)"),
                ("LEFT=($'v/a\\t4294967296')", "  the volume v/a (4.0 GiB): you left it out, and a restore gives it back EMPTY\n",
                 "volumes not backed up: v/a (4.0 GiB)"),
                ("GAPS=($'/data\\t/dev/sdb1, ext4')", "  what is in /data (/dev/sdb1, ext4): it isn't open here, and a restore gives it "
                 "back EMPTY\n", "/data (/dev/sdb1, ext4) was NOT backed up: not open here")):
            rc, out, result = self.end(state)
            self.assertEqual((rc, result.splitlines()[0]), (3, "PARTIAL"), (state, out))
            self.assertIn("RESULT: PARTIAL.  What is in the backup was read back from the stick, but it lacks:\n" + line, out)
            self.assertIn(said, result)
            self.assertNotIn("RESULT: PASS", out)
            self.assertNotIn("failing", out, "a choice is no damage")
            self.assertNotIn("systemctl", out)
            self.assertTrue(out.endswith("You can turn this PC off now, and then take the stick out.\n"), out)

    def test_each_thing_has_its_line(self):
        rc, out, _ = self.end("EXCL=(/home) LEFT_EMPTY=(/dev/vda3 /dev/vda4) LEFT=($'v/a\\t0')")
        self.assertEqual((rc, out.count("you left it out"), out.count("RESULT:")), (3, 4, 1), out)


@unittest.skipUnless(BASH, "needs bash")
class LeaveEmptyOption(unittest.TestCase):
    """bko-stick-backup --leave-empty takes a /dev path, and stops when one
    left nothing empty."""

    def test_needs_a_device(self):
        r = subprocess.run([BASH, str(stacks.SCRIPT), "--leave-empty", "sda3"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 2)
        self.assertIn("--leave-empty needs a partition, /dev/...", r.stderr)

    def test_one_that_left_nothing_empty_stops_it(self):
        t = stacks.SCRIPT.read_text()
        i = t.index("# A --leave-empty that left nothing empty")
        loop = t[t.index("for e in", i):t.index("\ndone\n", i) + 6]
        lib = stacks.LIB
        for left, want in (("", "REASON=--leave-empty /dev/vda9: not a partition"), ("/dev/vda9", "WENT ON")):
            with self.subTest(left=left):
                r = subprocess.run([BASH, "-c", f"set -u\n. {lib}\nLOG=/dev/null REASON=\n"
                                    "trap 'echo REASON=$REASON' EXIT\nsay() { :; }\n"
                                    f"LEAVE_EMPTY=(/dev/vda9) LEFT_EMPTY=({left})\n{loop}echo WENT ON\n"],
                                   capture_output=True, text=True, timeout=30)
                self.assertIn(want, r.stdout, r.stderr)


if __name__ == "__main__":
    unittest.main()
