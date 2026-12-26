"""BackShot1's btrfs subvolume check (GF3, docs/design/gentoo-finish.md):
bs1-common's btrfs_subvols records each btrfs filesystem's mounts and
subvolumes (btrfs subvolume list -a, nested ones too) in phase 1's baseline
and again at verify; bs1-verify's btrfs_subvols_compare compares them by
path and read-only flag, never by ID, and btrfs_subvols_check skips a
baseline without the record (every backup from before GF3).  The A100's
OpenRC-on-btrfs run had a nested /srv subvolume nothing checked.  No root,
no btrfs: fakes for findmnt, lsblk and btrfs."""

import os
import re
import shutil
import stat
import subprocess
import tempfile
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
BASH = shutil.which("bash")
PY3 = shutil.which("python3")


def functions(path, *names):
    """The named functions' text from a bash file (each from `NAME() {` to
    the first `}` alone on a line)."""
    text = Path(path).read_text()
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n} in {path}"
        out.append(m.group(0))
    return "\n".join(out)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


# findmnt -rno SOURCE,TARGET,FSROOT -t btrfs, as a Gentoo on btrfs shows it
# during phase 1: the tree's binds at /run/bs1-src, another disk's btrfs, a
# second btrfs of the disk at a path with a space.
FINDMNT = "\n".join([
    r"/dev/vda2[/@] / /@",
    r"/dev/vda2[/@home] /home /@home",
    r"/dev/vda2[/@] /run/bs1-src /@",
    r"/dev/vda2[/@home] /run/bs1-src/home /@home",
    r"/dev/sdb1 /mnt/bs1-backup /",
    r"/dev/sdc1 /media/other /",
    r"/dev/vda3 /srv/data\x20x /",
]) + "\n"
LIST_ROOT = """ID 256 gen 30 top level 5 path <FS_TREE>/@
ID 257 gen 28 top level 5 path <FS_TREE>/@home
ID 258 gen 25 top level 256 path @/srv
ID 259 gen 20 top level 256 path @/var/lib/machines
ID 261 gen 19 top level 256 path @/.snapshots
ID 262 gen 19 top level 261 path @/.snapshots/1/snapshot
ID 270 gen 19 top level 5 path <FS_TREE>/timeshift-btrfs/snapshots/2026-12-01_10-00-01/@
"""
RO_ROOT = """ID 262 gen 19 top level 261 path @/.snapshots/1/snapshot
ID 270 gen 19 top level 5 path <FS_TREE>/timeshift-btrfs/snapshots/2026-12-01_10-00-01/@
"""


@unittest.skipUnless(BASH, "needs bash")
class Record(unittest.TestCase):
    """btrfs_subvols DISK (bs1-common)."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-subv-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        exe(self.bin / "findmnt", '#!/bin/sh\n[ -e "$T/findmnt" ] || exit 1\ncat "$T/findmnt"\n')
        # lsblk -snlo NAME SRC: the partition, then its disk.
        exe(self.bin / "lsblk", '#!/bin/sh\nn=${3#/dev/}\necho "$n"\necho "$n" | sed -E "s/p?[0-9]+$//"\n')
        # btrfs subvolume list -a [-r] TARGET: $T/list_TARGET or $T/ro_TARGET.
        exe(self.bin / "btrfs", '#!/bin/sh\nfor a; do l=$a; done\nk=$(printf %s "$l" | tr "/ " "__")\n'
            'echo "$*" >>"$T/btrfs.log"\nf=list; case " $* " in *" -r "*) f=ro ;; esac\n'
            '[ -e "$T/${f}$k" ] || exit 1\ncat "$T/${f}$k"\n')
        (self.t / "findmnt").write_text(FINDMNT)
        (self.t / "list_").write_text(LIST_ROOT)
        (self.t / "ro_").write_text(RO_ROOT)
        (self.t / "list_srv_data_x").write_text("")
        (self.t / "ro_srv_data_x").write_text("")

    def record(self, path=None, unlisted=""):
        script = functions(BS1 / "bs1-common", "on_disk", "unlisted_path", "btrfs_subvols") + "\nbtrfs_subvols vda\n"
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                              env={"PATH": path or f"{self.bin}:{os.environ['PATH']}", "T": str(self.t), "UNLISTED": unlisted})

    def test_mounts_and_subvolumes_of_the_disk(self):
        r = self.record()
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.splitlines()
        self.assertEqual([l for l in lines if l.startswith(("fs", "mount"))], [
            "fs\t/\t/dev/vda2", "mount\t/\t/\t/@", "mount\t/\t/home\t/@home",
            "fs\t/srv/data x\t/dev/vda3", "mount\t/srv/data x\t/srv/data x\t/",
        ])
        self.assertEqual(sorted(l for l in lines if l.startswith("subvol")), sorted([
            "subvol\t/\trw\t@", "subvol\t/\trw\t@home", "subvol\t/\trw\t@/srv", "subvol\t/\trw\t@/var/lib/machines",
            "subvol\t/\trw\t@/.snapshots", "subvol\t/\tro\t@/.snapshots/1/snapshot",
            "subvol\t/\tro\ttimeshift-btrfs/snapshots/2026-12-01_10-00-01/@",
        ]))
        # Listed by the system's own mount, never the tree's or another disk's.
        targets = {l.split()[-1] for l in (self.t / "btrfs.log").read_text().splitlines()}
        self.assertEqual(targets, {"/", "x"})

    def test_verify_mount_of_a_hand_mounted_subvolume(self):
        """bs1-verify's tree: the A100's /srv/btr (subvol=data, in no fstab,
        2026-12-20) mounted by mount_unlisted, bound from its top level at
        RO_MOUNTS/.btrfs/UUID: recorded as at /srv/btr, listed from where it
        is, the top level's own mount left out."""
        (self.t / "findmnt").write_text(FINDMNT + "\n".join([
            r"/dev/vda4 /run/bs1-ro/.btrfs/c0ffee /",
            r"/dev/vda4[/data] /run/bs1-ro/srv/btr /data",
            r"/dev/vda4[/data] /run/bs1-src/srv/btr /data",
        ]) + "\n")
        (self.t / "list_run_bs1-ro_srv_btr").write_text(
            "ID 256 gen 9 top level 5 path <FS_TREE>/data\nID 257 gen 9 top level 256 path data/nested\n"
            "ID 258 gen 9 top level 5 path <FS_TREE>/other\n")
        (self.t / "ro_run_bs1-ro_srv_btr").write_text("")
        r = self.record(unlisted="/srv/btr\t/run/bs1-ro/srv/btr\tbtrfs\tunlisted\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.splitlines()
        self.assertIn("fs\t/srv/btr\t/dev/vda4", lines)
        self.assertEqual([l for l in lines if "\t/srv/btr\t" in l and l.startswith("mount")], ["mount\t/srv/btr\t/srv/btr\t/data"])
        self.assertEqual(sorted(l for l in lines if l.startswith("subvol\t/srv/btr")),
                         ["subvol\t/srv/btr\trw\tdata", "subvol\t/srv/btr\trw\tdata/nested", "subvol\t/srv/btr\trw\tother"])
        self.assertFalse([l for l in lines if "bs1-" in l], lines)
        self.assertIn("/run/bs1-ro/srv/btr", (self.t / "btrfs.log").read_text())
        # Without UNLISTED (phase 1, or a mount verify didn't make): left out.
        r = self.record()
        self.assertFalse([l for l in r.stdout.splitlines() if "/srv/btr" in l or "bs1-" in l], r.stdout)

    def test_no_btrfs_nothing(self):
        (self.t / "findmnt").unlink()
        r = self.record()
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)

    def test_no_btrfs_tool_is_said(self):
        only = self.t / "only"
        only.mkdir()
        for tool in ("findmnt", "lsblk"):
            os.symlink(self.bin / tool, only / tool)
        for tool in ("sh", "sed", "cat", "sort", "cut", "paste", "awk"):
            if shutil.which(tool):
                os.symlink(shutil.which(tool), only / tool)
        r = self.record(path=str(only))
        self.assertEqual(r.returncode, 1)
        self.assertIn("btrfs isn't installed", r.stderr)

    def test_list_failure_is_said(self):
        (self.t / "ro_").unlink()
        r = self.record()
        self.assertEqual(r.returncode, 1)
        self.assertIn("btrfs subvolume list -a -r / failed", r.stderr)


def rec(*lines):
    return "".join("\t".join(l) + "\n" for l in lines)


BASE = rec(("fs", "/", "/dev/vda2"), ("mount", "/", "/", "/@"), ("mount", "/", "/home", "/@home"),
           ("subvol", "/", "rw", "@"), ("subvol", "/", "rw", "@home"), ("subvol", "/", "rw", "@/srv"),
           ("subvol", "/", "ro", "@/srv/golden"), ("subvol", "/", "rw", "@/.snapshots"),
           ("subvol", "/", "ro", "@/.snapshots/1/snapshot"),
           ("subvol", "/", "ro", "timeshift-btrfs/snapshots/2026-12-01_10-00-01/@"),
           ("subvol", "/", "rw", "@unmounted"))


@unittest.skipUnless(BASH and PY3, "needs bash and python3")
class Compare(unittest.TestCase):
    """btrfs_subvols_compare BEFORE AFTER [REFORMAT] (bs1-verify)."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-subc-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def compare(self, before, after, reformat=None):
        (self.t / "before").write_text(before)
        (self.t / "after").write_text(after)
        args = f'"{self.t}/before" "{self.t}/after"'
        if reformat is not None:
            (self.t / "reformat").write_text(reformat)
            args += f' "{self.t}/reformat"'
        script = functions(BS1 / "bs1-verify", "btrfs_subvols_compare") + f"\nbtrfs_subvols_compare {args}\n"
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)

    def test_the_same(self):
        r = self.compare(BASE, BASE)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("btrfs at /: the baseline's 5 subvolumes, the same (3 left out", r.stdout)

    def test_ids_device_and_order_dont_count(self):
        after = BASE.replace("/dev/vda2", "/dev/nvme0n1p2")
        after = "".join(reversed(after.splitlines(keepends=True)))
        self.assertEqual(self.compare(BASE, after).returncode, 0)

    def test_missing_nested_subvolume_fails(self):
        """The deliberately missing subvolume: /srv restored as a directory."""
        r = self.compare(BASE, BASE.replace("subvol\t/\trw\t@/srv\n", ""))
        self.assertEqual(r.returncode, 1)
        self.assertIn("  missing: @/srv (rw)", r.stdout)

    def test_read_only_flag_fails(self):
        r = self.compare(BASE, BASE.replace("subvol\t/\tro\t@/srv/golden", "subvol\t/\trw\t@/srv/golden"))
        self.assertEqual(r.returncode, 1)
        self.assertIn("  @/srv/golden: ro before, rw now", r.stdout)

    def test_new_subvolume_fails(self):
        r = self.compare(BASE, BASE + rec(("subvol", "/", "rw", "@/var/lib/portables")))
        self.assertEqual(r.returncode, 1)
        self.assertIn("  new: @/var/lib/portables (rw)", r.stdout)

    def test_snapshotters_and_unreached_left_out(self):
        """Snapper's snapshots may come and go; Timeshift's, at the top level
        outside every mount, and an unmounted top-level subvolume aren't in
        the backup."""
        after = BASE
        for p in ("@/.snapshots/1/snapshot", "timeshift-btrfs/snapshots/2026-12-01_10-00-01/@", "@unmounted"):
            after = re.sub(rf"(?m)^subvol\t/\tr[ow]\t{re.escape(p)}\n", "", after)
        after += rec(("subvol", "/", "ro", "@/.snapshots/2/snapshot"))
        r = self.compare(BASE, after)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_whatever_is_mounted_at_snapshots_is_a_snapshotters(self):
        """AnduinOS: @snapshots at /.snapshots, its snapshots under it."""
        before = rec(("fs", "/", "/dev/vda4"), ("mount", "/", "/", "/@root"), ("mount", "/", "/.snapshots", "/@snapshots"),
                     ("subvol", "/", "rw", "@root"), ("subvol", "/", "rw", "@snapshots"),
                     ("subvol", "/", "ro", "@snapshots/anduinos-btrfs-snapshots-manager/deployments/1/root"))
        after = before.replace("deployments/1/root", "deployments/2/root")
        r = self.compare(before, after)
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn("the baseline's 2 subvolumes, the same (1 left out", r.stdout)
        r = self.compare(before, before.replace("subvol\t/\trw\t@snapshots\n", ""))
        self.assertEqual(r.returncode, 1)
        self.assertIn("missing: @snapshots (rw)", r.stdout)

    def test_top_level_mounted_reaches_all(self):
        before = rec(("fs", "/", "/dev/vda2"), ("mount", "/", "/", "/"), ("subvol", "/", "rw", "home"), ("subvol", "/", "rw", "var/lib/machines"))
        r = self.compare(before, before.replace("var/lib/machines", "var/lib/portables"))
        self.assertEqual(r.returncode, 1)
        self.assertIn("missing: var/lib/machines", r.stdout)

    def test_filesystem_not_mounted_now_fails(self):
        after = BASE.replace("\t/\t/\t/@\n", "\t/\t/mnt\t/@\n").replace("\t/\t/home\t", "\t/\t/srv\t")
        r = self.compare(BASE, after)
        self.assertEqual(r.returncode, 1)
        self.assertIn("btrfs at /: nothing is mounted there now", r.stdout)

    def test_found_by_any_mount(self):
        """The restored system's first mount of it may sort elsewhere."""
        before = rec(("fs", "/home", "/dev/vda3"), ("mount", "/home", "/home", "/@home"), ("subvol", "/home", "rw", "@home"))
        after = rec(("fs", "/.x", "/dev/vda3"), ("mount", "/.x", "/.x", "/@x"), ("mount", "/.x", "/home", "/@home"),
                    ("subvol", "/.x", "rw", "@home"), ("subvol", "/.x", "rw", "@x"))
        r = self.compare(before, after)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_hand_mounted_subvolume_through_verify_mount(self):
        """The A100's /srv/btr: data and data/nested compared, other (outside
        the backup's mounts) left out; before verify mounted it, nothing."""
        before = rec(("fs", "/srv/btr", "/dev/nvme0n1p5"), ("mount", "/srv/btr", "/srv/btr", "/data"),
                     ("subvol", "/srv/btr", "rw", "data"), ("subvol", "/srv/btr", "rw", "data/nested"), ("subvol", "/srv/btr", "rw", "other"))
        r = self.compare(before, before.replace("/dev/nvme0n1p5", "/dev/mapper/bko-holt-ro-1"))
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn("btrfs at /srv/btr: the baseline's 2 subvolumes, the same (1 left out", r.stdout)
        r = self.compare(before, before.replace("subvol\t/srv/btr\trw\tdata/nested\n", ""))
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("missing: data/nested (rw)", r.stdout)

    def test_reformatted_not_compared(self):
        r = self.compare(BASE, "", reformat="/home=xfs\n")
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn("reformatted by the restore", r.stdout)

    def test_no_reformat_file(self):
        (self.t / "before").write_text(BASE)
        (self.t / "after").write_text(BASE)
        script = functions(BS1 / "bs1-verify", "btrfs_subvols_compare") + f'\nbtrfs_subvols_compare "{self.t}/before" "{self.t}/after" "{self.t}/none"\n'
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)


@unittest.skipUnless(BASH and PY3, "needs bash and python3")
class Check(unittest.TestCase):
    """bs1-verify's btrfs_subvols_check and btrfs_subvols_same."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-subk-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.run_dir = self.t / "runs/gentoo-x"
        (self.run_dir / "baseline").mkdir(parents=True)
        self.attempt = self.run_dir / "restores/20261213-120000"
        self.attempt.mkdir(parents=True)
        (self.t / "now").write_text(BASE)

    def check(self, freebsd="", now_rc=0):
        script = "\n".join([
            'say() { printf "%s\\n" "$*" | tee -a "$LOG"; }',
            # bs1-verify's check, its words alone.
            'check() { local what=$1; shift; if "$@" >>"$LOG" 2>&1; then say "  ok    $what"; else say "  FAIL  $what"; fails=$((fails + 1)); fi; }',
            f'btrfs_subvols() {{ [[ $1 == vda ]] || return 9; cat "{self.t}/now"; return {now_rc}; }}',
            functions(BS1 / "bs1-verify", "btrfs_subvols_compare", "btrfs_subvols_same", "btrfs_subvols_check"),
            f'FREEBSD={freebsd} RUN="{self.run_dir}" ATTEMPT="{self.attempt}" LOG="{self.t}/verify.log" disk=vda fails=0',
            "btrfs_subvols_check",
            'echo "fails=$fails"',
        ])
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)

    def test_baseline_without_the_record_is_skipped(self):
        """Every backup on mybig512 predates GF3: said, not failed."""
        r = self.check()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("  skip  the btrfs subvolumes: the baseline has no btrfs-subvolumes.txt", r.stdout)
        self.assertIn("fails=0", r.stdout)
        self.assertFalse((self.attempt / "btrfs-subvolumes-after.txt").exists())

    def test_baseline_without_btrfs_says_nothing(self):
        (self.run_dir / "baseline/btrfs-subvolumes.txt").write_text("")
        r = self.check()
        self.assertEqual(r.stdout, "fails=0\n")

    def test_freebsd_nothing(self):
        r = self.check(freebsd="1")
        self.assertEqual(r.stdout, "fails=0\n")

    def test_the_same_passes(self):
        (self.run_dir / "baseline/btrfs-subvolumes.txt").write_text(BASE)
        r = self.check()
        self.assertIn("  ok    the btrfs subvolumes are the baseline's", r.stdout)
        self.assertIn("fails=0", r.stdout)
        self.assertEqual((self.attempt / "btrfs-subvolumes-after.txt").read_text(), BASE)
        self.assertIn("the same", (self.attempt / "btrfs-subvolumes-compare.txt").read_text())

    def test_missing_subvolume_fails_verify(self):
        (self.run_dir / "baseline/btrfs-subvolumes.txt").write_text(BASE)
        (self.t / "now").write_text(BASE.replace("subvol\t/\trw\t@/srv\n", ""))
        r = self.check()
        self.assertIn("  FAIL  the btrfs subvolumes are the baseline's", r.stdout)
        self.assertIn("        missing: @/srv (rw)", r.stdout)    # shown, not only in the file
        self.assertIn("fails=1", r.stdout)
        self.assertIn("missing: @/srv (rw)", (self.t / "verify.log").read_text())

    def test_record_failing_now_fails(self):
        (self.run_dir / "baseline/btrfs-subvolumes.txt").write_text(BASE)
        r = self.check(now_rc=1)
        self.assertIn("  FAIL  the btrfs subvolumes", r.stdout)
        self.assertIn("fails=1", r.stdout)

    def test_called_outside_the_ostree_branch(self):
        """Once, on every system, right after the files' tree is made: a
        btrfs subvolume the backup had that nothing mounts now is mounted
        for the tree (mount_unlisted) and seen there."""
        text = (BS1 / "bs1-verify").read_text()
        self.assertEqual(text.count("\nbtrfs_subvols_check\n"), 1)
        call = text.index("\nbtrfs_subvols_check\n")
        self.assertEqual(text.rindex('\nmake_tree "$disk" "$tree_layout"\n', 0, call + 1) + len('\nmake_tree "$disk" "$tree_layout"'), call)
        self.assertGreater(call, text.index('step "the checks"'))
        self.assertLess(text.rfind("\nif is_ostree; then\n", 0, call), text.rfind("\nfi\n", 0, call))

    def test_backup_records_it_in_the_baseline(self):
        text = (BS1 / "bs1-backup").read_text()
        self.assertIn('why=$(btrfs_subvols "$disk" 2>&1 >"$B/btrfs-subvolumes.txt")', text)
        self.assertLess(text.index('btrfs_subvols "$disk"'), text.index('must python3 "$HERE/bs1-manifest" "$TREE" "$B/manifest.tsv"'))


if __name__ == "__main__":
    unittest.main()
