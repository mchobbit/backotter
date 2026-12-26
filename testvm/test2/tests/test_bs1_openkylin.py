"""BackShot1 on openKylin (docs/design/openkylin.md, "bko-holt support"):
bs1-common's /backup arms.  openKylin's backup LV is fstab's noauto
/backup, which nothing mounts; bko-holt dump lists it with a read-only
mount hint (the user's decision, 2026-12-13).  kylin_backup_dev tells it
(openKylin's os-release, fstab's noauto /backup, its device);
kylin_backup_hinted mounts it as the layout's hint says (mount_hints) for
the room count and the tree, and stops when the layout has no hint;
check_coverage before the dump (no layout) takes it as the hint's.  No
root, no openKylin: each function runs from the script's own text with
fakes for the tools it calls (test_bs1_mageia.py's way)."""

import os
import re
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

BASH, Base, exe, function = M.BASH, M.Base, M.exe, M.function
COMMON = M.BS1 / "bs1-common"

OPENKYLIN = 'NAME="openKylin"\nID=openkylin\nVERSION_ID="3.0"\n'


@unittest.skipUnless(BASH, "needs bash")
class KylinBackup(Base):
    def setup_fakes(self, os_release=OPENKYLIN, options="noauto", mounted=(), source=None):
        """os-release's text; fstab's /backup OPTIONS (None: no line); the
        targets findmnt -rn finds mounted; the device findmnt -s -e names
        (default: a file standing for /dev/dm-3)."""
        (self.t / "os-release").write_text(os_release)
        dev = self.t / "dm-3"
        dev.write_text("")
        src = str(dev) if source is None else source
        lines = [f'echo "findmnt $*" >>{self.log}']
        if options is not None:
            lines.append(f'[ "$*" = "-s -rno OPTIONS /backup" ] && {{ echo {options}; exit 0; }}')
            lines.append(f'[ "$*" = "-s -e -rno SOURCE /backup" ] && {{ echo {src}; exit 0; }}')
        for m in mounted:
            lines.append(f'[ "$*" = "-rn {m}" ] && {{ echo "{m} x ext4 ro"; exit 0; }}')
        exe(self.bin / "findmnt", "#!/bin/sh\n" + "\n".join(lines) + "\nexit 1\n")
        return dev

    def lib(self, *names):
        moves = {"kylin_backup_dev": [("/etc/os-release", str(self.t / "os-release"))]}
        return (f'RO_MOUNTS="{self.t}/ro"\n'
                'die() { echo "DIE: $*" >&2; exit 1; }\nsay() { echo "SAY: $*"; }\n'
                + "".join(function(COMMON, n, moves.get(n, ())) for n in names))

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_dev_only_on_openkylins_noauto_backup(self):
        dev = self.setup_fakes()
        r = self.bash(self.lib("kylin_backup_dev") + "kylin_backup_dev")
        self.assertEqual((r.returncode, r.stdout), (0, f"{dev.resolve()}\n"), r.stderr)
        for kw in ({"os_release": "ID=debian\n"}, {"options": "defaults"}, {"options": None},
                   {"source": str(self.t / "nothing")}):
            self.setup_fakes(**kw)
            r = self.bash(self.lib("kylin_backup_dev") + "kylin_backup_dev && echo yes || echo no")
            self.assertEqual(r.stdout, "no\n", (kw, r.stderr))

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_custom_layouts_partition_by_uuid(self):
        # The custom layout (docs/design/openkylin-custom.md, 8.3): fstab's
        # /backup is UUID=..., a partition; only findmnt -s -e evaluates it
        # (to /dev/nvme0n1p4, a file here).
        (self.t / "os-release").write_text(OPENKYLIN)
        dev = self.t / "nvme0n1p4"
        dev.write_text("")
        exe(self.bin / "findmnt", f"""#!/bin/sh
case "$*" in
"-s -rno OPTIONS /backup") echo noauto ;;
"-s -rno SOURCE /backup") echo UUID=5e1f0c2a-6b1d-4f7e-9d0a-2b4c6e8f0a1c ;;
"-s -e -rno SOURCE /backup") echo {dev} ;;
*) exit 1 ;;
esac
""")
        r = self.bash(self.lib("kylin_backup_dev") + "kylin_backup_dev")
        self.assertEqual((r.returncode, r.stdout), (0, f"{dev.resolve()}\n"), r.stderr)

    def hinted(self, hint_mounts, **kw):
        self.setup_fakes(**kw)
        mounted = f'"{self.t}/ro/backup"' if hint_mounts else ""
        script = (self.lib("kylin_backup_dev", "kylin_backup_hinted")
                  + f'mount_hints() {{ echo "mount_hints $*" >>{self.log}; for m in {mounted}; do touch "{self.t}/hinted"; done; }}\n'
                  + 'kylin_backup_hinted /dev/nvme0n1 layout.json; echo done\n')
        # findmnt -rn RO_MOUNTS/backup: mounted once mount_hints has run.
        exe(self.bin / "findmnt-real", (self.bin / "findmnt").read_text())
        exe(self.bin / "findmnt", f'#!/bin/sh\n[ "$*" = "-rn {self.t}/ro/backup" ] && [ -e "{self.t}/hinted" ] && exit 0\n'
                                  f'exec "{self.bin}/findmnt-real" "$@"\n')
        return self.bash(script)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_hinted_mounts_by_the_layouts_hint(self):
        r = self.hinted(True)
        self.assertEqual((r.returncode, r.stdout), (0, "done\n"), r.stderr)
        self.assertIn("mount_hints /dev/nvme0n1 layout.json", self.logged())

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_a_layout_without_the_hint_stops(self):
        r = self.hinted(False)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("DIE: openKylin's /backup", r.stderr)
        self.assertIn("has no mount hint for it", r.stderr)

    def test_nothing_elsewhere_nor_when_mounted(self):
        for kw in ({"os_release": "ID=debian\n"}, {"mounted": ("/backup",)}):
            r = self.hinted(False, **kw)
            self.assertEqual((r.returncode, r.stdout), (0, "done\n"), (kw, r.stderr))
            self.assertFalse(any(ln.startswith("mount_hints") for ln in self.logged()), kw)


BACKUP = M.BS1 / "bs1-backup"
VERIFY = M.BS1 / "bs1-verify"


def backup_block():
    """bs1-backup's openKylin step, from its `if` to its `fi`."""
    text = BACKUP.read_text()
    i = text.index("if is_ostree && kylin_backup_dev >/dev/null; then\n")
    j = text.index("\nfi\n", i) + 4
    return text[i:j]


@unittest.skipUnless(BASH, "needs bash")
class RoomCount(Base):
    """space_in_use's output is the number alone: mount_hints, must and say
    print to stdout, and bs1-backup reads it with need=$(space_in_use ...)
    and adds to it (the review of 578e65dc: BackShot1's phase 1 always
    stopped on openKylin)."""

    def test_number_alone_whatever_the_hints_print(self):
        (self.t / "m").mkdir()
        exe(self.bin / "df", '#!/bin/sh\nprintf "Filesystem 1024-blocks Used Available Capacity Mounted\\n/dev/dm-1 100 7 93 7%% %s\\n" "$2"\n')
        script = ('RO_MOUNTS=/run/bs1-ro\nis_ostree() { true; }\n'
                  'mount_hints() { echo "+ mount -o ro /dev/mapper/kylin--vg-backup /run/bs1-ro/backup"; }\n'
                  'kylin_backup_hinted() { mount_hints "$@"; echo "SAY: hinted"; }\n'
                  f'internal_mounts() {{ printf "/\\t{self.t}/m\\text4\\n"; }}\n'
                  + function(COMMON, "space_in_use")
                  + 'need=$(space_in_use nvme0n1 layout.json); echo "need=$need"; echo $((${need%% *} + 2 * 3))\n')
        r = self.bash(script)
        # "BYTES SKIPPED" (room_need reads both): nothing under RO_MOUNTS here.
        self.assertEqual((r.returncode, r.stdout), (0, "need=7168 0\n7174\n"), r.stderr)
        self.assertNotIn("kylin_backup_hinted", function(COMMON, "space_in_use"))


@unittest.skipUnless(BASH, "needs bash")
class Coverage(Base):
    """check_coverage run, its openKylin arm included: before the dump (no
    layout) the noauto /backup's device, unmounted, is said and passed
    over; with a layout, or another unmounted device, it stops."""

    def setup(self, os_release=OPENKYLIN):
        (self.t / "os-release").write_text(os_release)
        for n in ("dm-1", "dm-2", "dm-3"):
            (self.t / n).write_text("")
        root, data, kb = (str(self.t / n) for n in ("dm-1", "dm-2", "dm-3"))
        exe(self.bin / "findmnt", f"""#!/bin/sh
case "$*" in
"-rno SOURCE") printf '%s\\n' {root} {data} ;;
"-rno MAJ:MIN") printf '253:1\\n253:2\\n' ;;
"-rno TARGET,SOURCE") printf '/ %s\\n/data %s\\n' {root} {data} ;;
"-s -rno OPTIONS /backup") echo noauto ;;
"-s -e -rno SOURCE /backup") echo {kb} ;;
*) exit 1 ;;
esac
""")
        self.lsblk = self.bin / "lsblk"
        self.devices([(root, "253:1", "ext4"), (data, "253:2", "ext4"), (kb, "253:3", "ext4")])
        (self.t / "layout.json").write_text('{"storage": {"backup_sources": []}}')
        return kb

    def devices(self, rows):
        lines = "".join(f"{n} {n} {d} {f}\\n" for n, d, f in rows)
        exe(self.lsblk, f'#!/bin/sh\nprintf "{lines}"\n')

    def run_cov(self, *args, real_fs="ext4"):
        lib = (f'RO_MOUNTS="{self.t}/ro"\nREAL_FS=\'{real_fs}\'\nPROXMOX_ESPS="{self.t}/none"\nTRUENAS_VERSION="{self.t}/none"\n'
               'die() { echo "DIE: $*" >&2; exit 1; }\nsay() { echo "SAY: $*"; }\n'
               + function(COMMON, "is_truenas") + function(COMMON, "truenas_esp")
               + function(COMMON, "kylin_backup_dev", [("/etc/os-release", str(self.t / "os-release"))])
               + function(COMMON, "check_coverage"))
        return self.bash(lib + "check_coverage " + " ".join(args) + "; echo passed\n")

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_no_layout_passes_over_kylins_backup(self):
        kb = self.setup()
        r = self.run_cov("nvme0n1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"SAY: {kb} (ext4) isn't mounted: it is openKylin's noauto /backup", r.stdout)
        self.assertTrue(r.stdout.endswith("passed\n"), r.stdout)

    def test_with_a_layout_it_stops(self):
        kb = self.setup()
        r = self.run_cov("nvme0n1", str(self.t / "layout.json"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"DIE: {kb} (ext4) isn't mounted, so it wouldn't be backed up", r.stderr)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_elsewhere_or_another_device_it_stops(self):
        kb = self.setup(os_release="ID=debian\n")
        r = self.run_cov("nvme0n1")
        self.assertIn(f"DIE: {kb} (ext4) isn't mounted", r.stderr)
        kb = self.setup()
        other = str(self.t / "dm-4")
        Path(other).write_text("")
        self.devices([(kb, "253:3", "ext4"), (other, "253:4", "ext4")])
        r = self.run_cov("nvme0n1")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("SAY: ", r.stdout)
        self.assertIn(f"DIE: {other} (ext4) isn't mounted", r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class CustomCoverage(Base):
    """The custom layout (docs/design/openkylin-custom.md, 8.1 and 8.3): seven
    partitions, no LVM.  p1 the ESP, p2 /boot, p3 the XFS physical root (/
    its deployment's bind, findmnt's SOURCE with [/ostree/...]), p4 the
    noauto KYLIN-BACKUP (fstab's UUID=), p5 the btrfs /data, p6 the ext4
    /srv mounted at /var/srv, p7 swap.  Before the dump only p4 is said
    and passed over; p6 counts as mounted; swap isn't a file system."""

    devices, run_cov = Coverage.devices, Coverage.run_cov

    PARTS = (("p1", "259:1", "vfat"), ("p2", "259:2", "ext4"), ("p3", "259:3", "xfs"), ("p4", "259:4", "ext4"),
             ("p5", "259:5", "btrfs"), ("p6", "259:6", "ext4"), ("p7", "259:7", "swap"))

    def setup_custom(self, srv_mounted=True):
        (self.t / "os-release").write_text(OPENKYLIN)
        dev = {n: str(self.t / f"nvme0n1{n}") for n, _, _ in self.PARTS}
        for d in dev.values():
            Path(d).write_text("")
        mounts = [("/boot/efi", "p1"), ("/boot", "p2"), ("/sysroot", "p3"), ("/", "p3"), ("/data", "p5"),
                  ("/home", "p5"), ("/root", "p5")] + ([("/var/srv", "p6")] if srv_mounted else [])
        # A bind's SOURCE carries its root in brackets: the deployment's
        # directory for /, data's home and root for /home and /root.
        brk = {"/": "[/ostree/deploy/openkylin/deploy/c.1]", "/home": "[/home]", "/root": "[/root]"}
        majmin = {p: m for p, m, _ in self.PARTS}
        sources = " ".join(f"'{dev[p]}{brk.get(t, '')}'" for t, p in mounts)
        devnos = " ".join(majmin[p] for _, p in mounts)
        pairs = " ".join(f"'{t} {dev[p]}{brk.get(t, '')}'" for t, p in mounts)
        exe(self.bin / "findmnt", f"""#!/bin/sh
case "$*" in
"-rno SOURCE") printf '%s\\n' {sources} ;;
"-rno MAJ:MIN") printf '%s\\n' {devnos} ;;
"-rno TARGET,SOURCE") printf '%s\\n' {pairs} ;;
"-s -rno OPTIONS /backup") echo noauto ;;
"-s -e -rno SOURCE /backup") echo {dev["p4"]} ;;
*) exit 1 ;;
esac
""")
        self.lsblk = self.bin / "lsblk"
        self.devices([(dev[n], m, f) for n, m, f in self.PARTS])
        (self.t / "layout.json").write_text('{"storage": {"backup_sources": []}}')
        return dev

    def real_fs(self):
        return re.search(r"^REAL_FS='([^']*)'$", COMMON.read_text(), re.M).group(1)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_custom_layout_before_the_dump(self):
        dev = self.setup_custom()
        r = self.run_cov("nvme0n1", real_fs=self.real_fs())
        self.assertEqual(r.returncode, 0, r.stderr)
        said = [ln for ln in r.stdout.splitlines() if ln.startswith("SAY: ")]
        self.assertEqual(len(said), 1, r.stdout)
        self.assertIn(f"SAY: {dev['p4']} (ext4) isn't mounted: it is openKylin's noauto /backup", said[0])
        self.assertTrue(r.stdout.endswith("passed\n"), r.stdout)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_srv_unmounted_stops(self):
        # Without the bootstrap's /srv line (the installer's own result,
        # design R2) p6 isn't mounted: the run stops.
        dev = self.setup_custom(srv_mounted=False)
        r = self.run_cov("nvme0n1", real_fs=self.real_fs())
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"DIE: {dev['p6']} (ext4) isn't mounted, so it wouldn't be backed up", r.stderr)

    def test_with_a_layout_backup_stops(self):
        dev = self.setup_custom()
        r = self.run_cov("nvme0n1", str(self.t / "layout.json"), real_fs=self.real_fs())
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"DIE: {dev['p4']} (ext4) isn't mounted, so it wouldn't be backed up", r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class BackupStep(Base):
    """bs1-backup's openKylin step, run: the hint mounted (its output
    printed, not counted), the mounts under RO_MOUNTS listed, then
    check_coverage on the disk; nothing on another system."""

    def run_step(self, kylin=True):
        script = (f'RUN="{self.t}"\nLOG="{self.t}/run.log"\ndisk=nvme0n1\nRO_MOUNTS=/run/bs1-ro\n'
                  'is_ostree() { true; }\n'
                  + ('kylin_backup_dev() { echo /dev/dm-3; }\n' if kylin else 'kylin_backup_dev() { false; }\n')
                  + 'step() { echo "== $*"; }\n'
                  f'kylin_backup_hinted() {{ echo "hinted $*" >>{self.log}; echo "+ bko-holt ro-mount"; }}\n'
                  f'check_coverage() {{ echo "coverage $*" >>{self.log}; }}\n'
                  + backup_block() + "echo end\n")
        exe(self.bin / "findmnt", '#!/bin/sh\necho "/run/bs1-ro/backup /dev/mapper/kylin--vg-backup ext4 ro"\n')
        return self.bash(script)

    def test_hint_then_coverage(self):
        r = self.run_step()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.logged(), [f"hinted nvme0n1 {self.t}/layout.json", "coverage nvme0n1"])
        self.assertIn("== openKylin's /backup, read-only\n+ bko-holt ro-mount\n/run/bs1-ro/backup", r.stdout)

    def test_nothing_elsewhere(self):
        r = self.run_step(kylin=False)
        self.assertEqual((r.returncode, r.stdout), (0, "end\n"), r.stderr)
        self.assertEqual(self.logged(), [])


@unittest.skipUnless(BASH, "needs bash")
class MountPoints(Base):
    """ostree_mount_points: each boot.ostree.mount_points_absent path made in
    the physical root (its parent's times put back), named in TREE_MADE and
    recorded in $RUN/tree-made.tsv; drop_tree takes them away, times put
    back again, and their record lines out; one that stays fails drop_tree
    and stays recorded, for the next run's tree_made_leftovers.  Nothing
    where the directory is there, nor for a layout without the list."""

    def layout(self, absent, phys=None):
        import json
        p = self.t / "layout.json"
        p.write_text(json.dumps({"storage": {"physical_root": phys or str(self.t / "sysroot")},
                                 "boot": {"ostree": {"mount_points_absent": absent}}}))
        return p

    # This run's directory as bs1-backup names it (distro_name-STAMP).
    THIS = "openkylin-3.0-20261213-120000"
    OLD = "openkylin-3.0-20261212-090000"

    def lib(self, pre=""):
        # drop_tree with nothing mounted at TREE or under RO_MOUNTS, no
        # Puppy or EasyOS.  RUN this run's directory under RUNS; the
        # distro openkylin-3.0.
        (self.t / "runs" / self.THIS).mkdir(parents=True, exist_ok=True)
        rx = re.search(r"^TREE_MADE_ID_RE=.*\n", COMMON.read_text(), re.M).group(0)
        return (f'TREE="{self.t}/tree"\nRO_MOUNTS="{self.t}/ro"\nPUPPY_SCRATCH=x\n'
                f'RUNS="{self.t}/runs"\nRUN="{self.t}/runs/{self.THIS}"\nTREE_MADE_FILE=tree-made.tsv\n' + rx
                + 'die() { echo "DIE: $*" >&2; exit 1; }\nsay() { echo "SAY: $*"; }\ndistro_name() { echo openkylin-3.0; }\n'
                'findmnt() { [ "$*" = "-rno TARGET" ]; }\nis_puppy() { false; }\nis_easyos() { false; }\nsync() { :; }\n'
                + "".join(function(COMMON, n) for n in ("tree_made_id", "ostree_mount_points", "rmdir_times_kept", "tree_made_forget",
                                                         "tree_made_leftovers", "drop_tree"))
                + "TREE_MADE=''\n" + pre)

    def record(self):
        f = self.t / "runs" / self.THIS / "tree-made.tsv"
        return f.read_text().splitlines() if f.exists() else None

    def times(self, root):
        st = os.stat(root)
        return (int(st.st_atime), int(st.st_mtime))

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_made_then_dropped_times_kept(self):
        root = self.t / "sysroot"
        (root / "backup").mkdir(parents=True)
        os.utime(root, (1_000_000_000, 1_100_000_000))
        lay = self.layout(["/backup", "/data"])
        r = self.bash(self.lib() + f'ostree_mount_points {lay}\necho "made=$TREE_MADE"\n'
                      f'[ -d {root}/data ] && echo there\nstat -c "%X %Y" {root}\ncat {self.t}/runs/{self.THIS}/tree-made.tsv\n'
                      f'drop_tree\necho "made=$TREE_MADE"\n[ -e {root}/data ] || echo gone\nstat -c "%X %Y" {root}\n'
                      f'[ -e {self.t}/runs/{self.THIS}/tree-made.tsv ] || echo unrecorded\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = [x for x in r.stdout.splitlines() if not x.startswith("SAY: ")]
        self.assertEqual(lines[:3], [f"made={root}/data", "there", "1000000000 1100000000"], r.stdout)
        d, ident = lines[3].split("\t")
        self.assertEqual(d, f"{root}/data")
        # Inode and birth time, no device number (a dm minor changes at
        # a reboot) and no ctime (any write changes it).
        self.assertRegex(ident, r"^\d+:\d+\.\d{9}$")
        self.assertEqual(lines[4:], ["made=", "gone", "1000000000 1100000000", "unrecorded"], r.stdout)
        self.assertIn(f"SAY: made {root}/data for the tree", r.stdout)
        self.assertNotIn("FAILED", r.stdout)
        self.assertTrue((root / "backup").is_dir())

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_custom_layout_only_data_made(self):
        # The custom layout's physical root (XFS): the installer made srv
        # and backup there, not data.  Only /data is made; the others are
        # left as they are, and drop_tree takes away only /data.
        root = self.t / "sysroot"
        for n in ("backup", "srv"):
            (root / n).mkdir(parents=True)
        (root / "srv" / "keep").write_text("")
        os.utime(root, (1_000_000_000, 1_100_000_000))
        lay = self.layout(["/backup", "/data", "/srv"])
        r = self.bash(self.lib() + f'ostree_mount_points {lay}\necho "made=$TREE_MADE"\n'
                      f'drop_tree\necho "made=$TREE_MADE"\nstat -c "%X %Y" {root}\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = [x for x in r.stdout.splitlines() if not x.startswith("SAY: ")]
        self.assertEqual(lines, [f"made={root}/data", "made=", "1000000000 1100000000"], r.stdout)
        self.assertEqual(sorted(x.name for x in root.iterdir()), ["backup", "srv"])
        self.assertTrue((root / "srv" / "keep").exists())

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_one_that_wont_go_stays_named_and_recorded(self):
        root = self.t / "sysroot"
        root.mkdir()
        r = self.bash(self.lib() + f'ostree_mount_points {self.layout(["/data"])}\ntouch {root}/data/x\n'
                      'drop_tree 2>/dev/null && echo dropped || echo "drop_tree: $?"\necho "made=$TREE_MADE"\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith(f"drop_tree: 1\nmade={root}/data\n"), r.stdout)
        self.assertIn(f"SAY: FAILED: the tree's mount points {root}/data are left in the physical root "
                      f"(recorded in {self.t}/runs/{self.THIS}/tree-made.tsv", r.stdout)
        self.assertEqual([x.split("\t")[0] for x in self.record()], [f"{root}/data"])

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_times_not_put_back_fail(self):
        # touch -c -r (putting the parent's times back) failing: making
        # stops (the directory named, so the exit's drop_tree takes it
        # away); taking away fails drop_tree, the directory gone.
        root = self.t / "sysroot"
        root.mkdir()
        lay = self.layout(["/data"])
        bad = 'touch() { if [ "$1" = -c ]; then return 1; fi; command touch "$@"; }\n'
        r = self.bash(self.lib(bad) + f"ostree_mount_points {lay}\n")
        self.assertIn(f"DIE: can't put {root}'s times back after making {root}/data", r.stderr)
        self.assertEqual([x.split("\t")[0] for x in self.record()], [f"{root}/data"])
        (root / "data").rmdir()
        (self.t / "runs" / self.THIS / "tree-made.tsv").unlink()
        r = self.bash(self.lib() + f'ostree_mount_points {lay}\n{bad}'
                      'drop_tree && echo dropped || echo "drop_tree: $?"\necho "made=$TREE_MADE"\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith("drop_tree: 1\nmade=\n"), r.stdout)
        self.assertIn(f"SAY: FAILED: times not put back or not recorded: {root} (after removing {root}/data)", r.stdout)
        self.assertFalse((root / "data").exists())

    def test_nothing_without_the_list(self):
        (self.t / "sysroot").mkdir()
        for lay in (self.layout([]), self.t / "plain.json"):
            if lay.name == "plain.json":
                lay.write_text('{"storage": {}, "boot": {}}')
            r = self.bash(self.lib() + f'ostree_mount_points {lay}\necho "made=$TREE_MADE"\n')
            self.assertEqual((r.returncode, r.stdout), (0, "made=\n"), r.stderr)
        self.assertEqual(sorted(x.name for x in (self.t / "sysroot").iterdir()), [])
        self.assertIsNone(self.record())

    def test_refused_paths_and_a_file_in_the_way(self):
        root = self.t / "sysroot"
        root.mkdir()
        for bad in (["/"], ["data"], ["/a/../b"], ["/a b"]):
            r = self.bash(self.lib() + f"ostree_mount_points {self.layout(bad)}\n")
            self.assertIn("DIE: can't read boot.ostree.mount_points_absent", r.stderr, bad)
        (root / "data").write_text("")
        r = self.bash(self.lib() + f"ostree_mount_points {self.layout(['/data'])}\n")
        self.assertIn("is there and isn't a directory", r.stderr)

    def ident(self, p):
        return subprocess.run(["stat", "-c", "%i:%.9W", str(p)], capture_output=True, text=True,
                              check=True).stdout.strip()

    def leftovers(self, pre=""):
        return self.bash(self.lib() + pre + 'if tree_made_leftovers; then echo rc=0; else echo "rc=$?"; fi\n')

    def failed(self, d, f, why):
        """The FAILED line for D: WHY, the record file F named, its line
        to delete by hand."""
        return (f"SAY: FAILED: {d}, {why}; left as it is, still recorded: check {d} (and remove it if a run "
                f"made it), then delete its line from {f} by hand\n")

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_the_next_run_removes_a_leftover(self):
        # An earlier run's record (this distro's): its empty leftover
        # removed, the root's times kept; one gone only unrecorded.  Any
        # other still there is left, stays recorded, and is said, FAILED,
        # naming the record file: one not empty, one that isn't the
        # directory made (another inode: what load left, say), one that
        # isn't a directory.  Status 1: bs1-backup stops (a source still
        # carrying the harness's directory isn't backed up).
        root = self.t / "sysroot"
        root.mkdir()
        old = self.t / "runs" / self.OLD
        old.mkdir(parents=True)
        f = old / "tree-made.tsv"
        made = {}
        for n in ("data", "full", "other", "file"):
            (root / n).mkdir()
            made[n] = self.ident(root / n)
        # Written into after the record: still the directory made.
        (root / "full" / "x").write_text("")
        (root / "full" / "y").write_text("")
        (root / "full" / "y").unlink()
        (root / "other").rmdir()
        (root / "other").mkdir()
        made["other"] = "1:2.000000000" if self.ident(root / "other") != "1:2.000000000" else "1:3.000000000"
        (root / "file").rmdir()
        (root / "file").write_text("")
        names = ("data", "full", "other", "file")
        f.write_text("".join(f"{root}/{n}\t{made[n]}\n" for n in names) + f"{root}/gone\t1:1.000000000\n")
        os.utime(root, (1_000_000_000, 1_100_000_000))
        r = self.leftovers()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith("rc=1\n"), r.stdout)
        self.assertFalse((root / "data").exists())
        self.assertTrue((root / "full").is_dir() and (root / "other").is_dir() and (root / "file").is_file())
        self.assertEqual(self.times(root), (1_000_000_000, 1_100_000_000))
        self.assertIn(f"SAY: removed {root}/data, left by {self.OLD}'s tree (boot.ostree.mount_points_absent), "
                      "its parent's times kept", r.stdout)
        self.assertIn(self.failed(f"{root}/full", f, f"which {self.OLD}'s tree made, isn't empty"), r.stdout)
        self.assertIn(self.failed(f"{root}/other", f, f"which {self.OLD}'s tree made (inode:birth {made['other']}), "
                                  f"is another directory now ({self.ident(root / 'other')})"), r.stdout)
        self.assertIn(self.failed(f"{root}/file", f, f"which {self.OLD}'s tree made, is there but isn't a directory"),
                      r.stdout)
        self.assertNotIn("gone", r.stdout)
        self.assertEqual(f.read_text(), "".join(f"{root}/{n}\t{made[n]}\n" for n in ("full", "other", "file")))
        # Emptied, the next run takes it away and the record with it; the
        # strangers gone, their lines go too, and nothing fails.
        (root / "full" / "x").unlink()
        (root / "other").rmdir()
        (root / "file").unlink()
        os.utime(root, (1_000_000_000, 1_100_000_000))
        r = self.leftovers()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith("rc=0\n"), r.stdout)
        self.assertFalse((root / "full").exists())
        self.assertFalse(f.exists())
        self.assertEqual(self.times(root), (1_000_000_000, 1_100_000_000))
        # Nothing recorded anywhere: nothing said.
        r = self.bash(self.lib() + "tree_made_leftovers\n")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_kept_alone_fails(self):
        # One kept, whatever else: not empty, or mounted on (as made, empty).
        # Each alone is status 1, never a pass that lets the dump list it.
        root = self.t / "sysroot"
        root.mkdir()
        old = self.t / "runs" / self.OLD
        old.mkdir(parents=True)
        f = old / "tree-made.tsv"
        (root / "data").mkdir()
        rec = f"{root}/data\t{self.ident(root / 'data')}\n"
        (root / "data" / "x").write_text("")
        f.write_text(rec)
        r = self.leftovers()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.endswith("rc=1\n"), r.stdout)
        self.assertIn(self.failed(f"{root}/data", f, f"which {self.OLD}'s tree made, isn't empty"), r.stdout)
        self.assertEqual(f.read_text(), rec)
        (root / "data" / "x").unlink()
        r = self.leftovers(f'mountpoint() {{ [ "$2" = {root}/data ]; }}\n')
        self.assertTrue(r.stdout.endswith("rc=1\n"), r.stdout)
        self.assertIn(self.failed(f"{root}/data", f, f"which {self.OLD}'s tree made, is mounted on"), r.stdout)
        self.assertTrue((root / "data").is_dir())
        self.assertEqual(f.read_text(), rec)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_old_form_and_no_birth_time(self):
        # 10d2176c's records (%d:%i:%Z) tell nothing: gone, the line is
        # dropped and said; there, it stays and fails.  No birth time
        # (ino:0, an ext4 of 128-byte inodes): never removed, it fails.
        root = self.t / "sysroot"
        root.mkdir()
        old = self.t / "runs" / self.OLD
        old.mkdir(parents=True)
        f = old / "tree-made.tsv"
        (root / "data").mkdir()
        st = os.stat(root / "data")
        oldid = f"{st.st_dev}:{st.st_ino}:{int(st.st_ctime)}"
        f.write_text(f"{root}/data\t{oldid}\n{root}/gone\t2049:12:1765000000\n")
        r = self.leftovers()
        self.assertTrue(r.stdout.endswith("rc=1\n"), r.stdout)
        self.assertIn(f"SAY: {root}/gone, recorded by {self.OLD}'s tree in an old form (2049:12:1765000000, "
                      f"not inode:birth), is gone: its line dropped from {f}\n", r.stdout)
        self.assertIn(self.failed(f"{root}/data", f, f"recorded by {self.OLD}'s tree in an old form ({oldid}, "
                                  "not inode:birth), is there: nothing tells it's the directory made"), r.stdout)
        self.assertTrue((root / "data").is_dir())
        self.assertEqual(f.read_text(), f"{root}/data\t{oldid}\n")
        # The file system keeps no birth time: the id matches, and still
        # nothing is removed.
        nob = f"{st.st_ino}:0.000000000"
        f.write_text(f"{root}/data\t{nob}\n")
        r = self.leftovers('tree_made_id() { echo "$(stat -c %i "$1"):0.000000000"; }\n')
        self.assertTrue(r.stdout.endswith("rc=1\n"), r.stdout)
        self.assertIn(self.failed(f"{root}/data", f, f"which {self.OLD}'s tree made, has no birth time on record "
                                  f"({nob}): a directory made again there may have its inode, so it isn't removed"),
                      r.stdout)
        self.assertTrue((root / "data").is_dir())
        self.assertEqual(f.read_text(), f"{root}/data\t{nob}\n")

    def test_only_this_distros_runs(self):
        # Another OS's record (debian-13), one whose name only starts like
        # this one's, and one not named as bs1-backup names runs: never
        # read, never changed, whatever is at their paths.
        root = self.t / "sysroot"
        root.mkdir()
        (root / "data").mkdir()
        rec = f"{root}/data\t1:2.000000000\n"
        others = ("debian-13-20261213-120000", "openkylin-3.0.1-20261213-120000", "openkylin-3.0", "old")
        for n in others:
            (self.t / "runs" / n).mkdir(parents=True)
            (self.t / "runs" / n / "tree-made.tsv").write_text(rec)
        r = self.leftovers()
        self.assertEqual((r.returncode, r.stdout), (0, "rc=0\n"), r.stderr)
        for n in others:
            self.assertEqual((self.t / "runs" / n / "tree-made.tsv").read_text(), rec)
        # This distro's run with the same record: it fails.
        (self.t / "runs" / self.OLD).mkdir()
        (self.t / "runs" / self.OLD / "tree-made.tsv").write_text(rec)
        r = self.leftovers()
        self.assertTrue(r.stdout.endswith("rc=1\n"), r.stdout)
        self.assertEqual(r.stdout.count("FAILED"), 1, r.stdout)
        self.assertIn(f"/runs/{self.OLD}/tree-made.tsv by hand", r.stdout)


@unittest.skipUnless(BASH, "needs bash")
class AbsentSame(Base):
    """ostree_absent_same: the backup's layout and the restored system's
    own dump lack the same mount points (bs1-verify stops if not)."""

    def run_same(self, before, after):
        import json
        files = []
        for n, v in (("b.json", before), ("a.json", after)):
            p = self.t / n
            o = {} if v is None else {"mount_points_absent": v}
            p.write_text(json.dumps({"boot": {"ostree": o}}))
            files.append(p)
        return self.bash(function(COMMON, "ostree_absent_same") + f"ostree_absent_same {files[0]} {files[1]}\n")

    def test_same_and_not(self):
        r = self.run_same(["/data"], ["/data"])
        self.assertEqual((r.returncode, r.stdout), (0, "/data\n"), r.stderr)
        r = self.run_same(None, [])
        self.assertEqual((r.returncode, r.stdout), (0, "none\n"), r.stderr)
        r = self.run_same(["/data"], [])
        self.assertEqual((r.returncode, r.stdout), (1, "the source's lacks /data, the restored one none\n"))
        r = self.run_same(["/backup", "/data"], ["/data"])
        self.assertEqual(r.returncode, 1)
        r = self.run_same(["/data"], "x")
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't a list of paths", r.stdout)


class CallSites(unittest.TestCase):
    """Where bs1-common and bs1-backup call them, as written."""

    def test_call_sites(self):
        t = COMMON.read_text()
        tree = function(COMMON, "make_tree")
        hinted = 'if is_ostree; then kylin_backup_hinted "$@"; fi\n'
        self.assertLess(tree.index('then mount_hints "$@"; fi'), tree.index(hinted))
        self.assertLess(tree.index(hinted), tree.index('list=$(internal_mounts "$@")'))
        made = 'if is_ostree; then ostree_mount_points "$2"; fi\n'
        self.assertLess(tree.index('list=$(internal_mounts "$@")'), tree.index(made))
        self.assertLess(tree.index(made), tree.index('must mount --bind "$from" "$dst"'))
        drop = function(COMMON, "drop_tree")
        self.assertLess(drop.index('umount --recursive "$TREE"'), drop.index("for m in ${TREE_MADE:-}; do"))
        # A mount point left fails the run at its exit; the next run's
        # leftovers go before its dump; bs1-verify compares the physical
        # roots' lists after its dump and counts drop_tree before RESULT.
        b = BACKUP.read_text()
        self.assertIn("rawvol_unstage; rawpart_unstage; drop_tree || exit 1' EXIT", b)
        self.assertIn("""trap 'rm -rf "$hdr"; drop_tree || exit 1' EXIT""", b)
        # One recorded that is still there stops the run.
        left = "if is_ostree && ! tree_made_leftovers; then\n    die "
        self.assertLess(b.index(left), b.index('"$BIN/bko-holt" dump --only-disk "$disk" $(dump_flags "$hdr") >"$RUN/layout.json"'))
        self.assertGreater(b.index(left), b.index('step "the layout"'))
        v = VERIFY.read_text()
        self.assertIn("trap 'drop_tree || exit 1' EXIT", v)
        dump = v.index("""check "bko-holt dump works" sh -c""")
        left = "if is_ostree && ! tree_made_leftovers; then\n"
        self.assertLess(v.index(left), dump)
        stop = v[v.index(left):dump]
        # No verdict on the restore there: no RESULT, no FAIL counted.
        self.assertIn("    die ", stop)
        self.assertNotIn("RESULT", stop.split("    die ")[0])
        self.assertNotIn("fails=", stop)
        same = v.index('why=$(ostree_absent_same "$RUN/layout.json" "$ATTEMPT/after.json")')
        self.assertLess(dump, same)
        self.assertLess(same, v.index('make_tree "$disk" "$tree_layout"'))
        self.assertIn('die "the restored physical root\'s mount points aren\'t the source\'s: $why"', v)
        # Counted once, after the tree's checks; not in the --boot branch,
        # which makes no tree.
        counted = 'check "the tree\'s mount points are gone from the physical root again" drop_tree'
        self.assertEqual(v.count(counted), 1)
        self.assertLess(v.index('make_tree "$disk" "$tree_layout"'), v.index(counted))
        self.assertLess(v.index(counted), v.rindex('if [[ $fails -eq 0 ]]; then r=PASS'))
        boot = v[v.rindex("if [[ $BOOT_CHECK == yes ]]; then\n", 0, v.index('step "this boot\'s deployment, against the baseline"')):]
        boot = boot[:boot.index("\n    exit\nfi\n")]
        self.assertNotIn("drop_tree", boot)
        self.assertIn('\n    rm -f "$LOG.check"\n    if [[ $fails -eq 0 ]]; then r=PASS; else r="FAIL: $fails checks"; fi\n', boot)
        # Never inside a command substitution: their output would be read
        # as a value, their die end only the subshell.
        for line in t.splitlines() + BACKUP.read_text().splitlines():
            if "kylin_backup_hinted " in line and not line.lstrip().startswith("#"):
                self.assertNotIn("$(", line.split("kylin_backup_hinted")[0], line)
        self.assertNotIn("kylin_backup_hinted", function(COMMON, "space_in_use"))
        b = BACKUP.read_text()
        self.assertLess(b.index('why=$(ostree_preflight "$RUN/layout.json")'), b.index(backup_block()))
        # The room count (room_need, which calls space_in_use) after the hint.
        self.assertLess(b.index(backup_block()), b.index('room=$(room_need "$disk" "$RUN/layout.json")'))
        self.assertLess(b.index('room=$(room_need "$disk" "$RUN/layout.json")'), b.index('make_tree "$disk" "$RUN/layout.json"'))
        self.assertIn('used=$(space_in_use "$1" "$2")', function(COMMON, "room_need"))
        cov = function(COMMON, "check_coverage")
        self.assertIn("local mounted devnos name kname devno fs uuid target src kb\n", cov)
        self.assertIn("kylin_backup_dev() {", t)

    def test_verify_guards(self):
        """bs1-verify on openKylin (docs/design/openkylin-custom.md, 8.2):
        rpm-ostree, composefs, rpm-ostree status, bootupctl and
        bootupd-state only elsewhere; its own root check there; the rest
        for both."""
        v = VERIFY.read_text()
        self.assertIn("    if ! is_openkylin; then check \"rpm-ostree's deployments are the baseline's: none staged or new\" "
                      "rpm_ostree_same; fi\n", v)
        self.assertEqual(v.count("rpm_ostree_same"), 2)    # defined, and that call
        i = v.index("if is_ostree; then\n    step \"the deployments, against the baseline's\"")
        block = v[i:v.index("\nfi\n", i) + 4]
        self.assertIn("    if is_openkylin; then\n"
                      "        check \"/ is the booted deployment on the physical root, of the baseline's type\" okylin_root\n"
                      "    else\n"
                      "        check \"/ is a composefs overlay\" test \"$(findmnt -no FSTYPE,SOURCE /)\" == \"overlay composefs\"\n"
                      "    fi\n", block)
        self.assertIn("    if ! is_openkylin; then\n"
                      "        check \"rpm-ostree status works\" rpm-ostree status\n"
                      "        check \"bootupctl status says At latest version\" at_latest\n"
                      "        check \"bootupd-state.json is the baseline's\" same bootupd-state\n"
                      "    fi\n", block)
        # Kept for both: in the block itself, not in a guard.
        for kept in ("same booted", "same selinux", "same status", "same deployment", "same entry", "same loader",
                     "same cmdline", 'diff "$B/links.txt" "$O/links.txt"', "same lsattr", "space_within",
                     "ostree fsck >", "no_boot_counter"):
            lines = [ln for ln in block.splitlines() if ln.startswith("    check ") and kept in ln]
            self.assertEqual(len(lines), 1, kept)
        self.assertEqual(block.count("is_openkylin"), 2)
        # The baseline's rootfs (bs1-ostree record, openKylin only) against
        # the restored / .
        root = block[block.index("    okylin_root() {"):]
        root = root[:root.index("\n    }\n")]
        self.assertIn("sed -n 's/^rootfs //p' \"$B/deployments.txt\"", root)
        self.assertIn('[[ $want != " /"* && $want != "- /"* && $(findmnt -rno FSTYPE,FSROOT /) == "$want" ]]', root)


@unittest.skipUnless(BASH, "needs bash")
class IsOpenKylin(Base):
    def test_only_openkylins_ostree(self):
        rel = self.t / "os-release"
        fn = function(COMMON, "is_openkylin", [("/etc/os-release", str(rel))])
        for text, ostree, want in ((OPENKYLIN, True, "yes"), (OPENKYLIN, False, "no"), ('ID="openkylin"\n', True, "yes"),
                                   ("ID=fedora\n", True, "no"), (None, True, "no")):
            if text is None:
                rel.unlink()
            else:
                rel.write_text(text)
            r = self.bash(f"is_ostree() {{ {'true' if ostree else 'false'}; }}\n" + fn
                          + "if is_openkylin; then echo yes; else echo no; fi\n")
            self.assertEqual((r.returncode, r.stdout), (0, want + "\n"), (text, ostree, r.stderr))


@unittest.skipUnless(BASH, "needs bash")
class UnlockCheckGenerator(Base):
    """bs1-backup's unlock_check on openKylin's ostree (the A100's
    2026-12-21 preflight): bs1-adopt records family D with the generator
    initramfs-tools (bs1-luks's lk_generator, af8b550b), and bko-holt dump
    calls it prebuilt.  That pairing passes only through openkylin_ith
    (openKylin, and update-initramfs ostree-aware); everything else keeps the
    exact comparison."""

    def check(self, family="D", gen="initramfs-tools", dumped="prebuilt", kylin=True, ostree_ith=True):
        rec = self.t / "luks-unlock"
        rec.write_text(f"family={family} generator={gen} label=bs1-a100 path=/backshot1/keys/disk-passphrase "
                       f"fstype=ext4 wait=30 volumes='nvme0n1p3_crypt:x:{family}'\n")
        (self.t / "layout.json").write_text(
            '{"boot": {"initramfs": {"generator": "%s"}}}\n' % dumped if dumped else '{"boot": {}}\n')
        exe(self.bin / "update-initramfs",
            "#!/bin/sh\n" + ('# writes /boot/ostree/$osname-$csum/initramfs-$k.img\n' if ostree_ith else "") + "exit 0\n")
        script = (f'HERE="{self.t}"\nLUKS_REC="{rec}"\ndisk=/dev/nvme0n1\n'
                  'luks_devices() { :; }\n'
                  f'is_openkylin() {{ {"true" if kylin else "false"}; }}\n'
                  'unlock_mode() { echo "unlock_mode $*"; }\n'
                  + function(COMMON, "luks_rec")
                  + function(BACKUP, "openkylin_ith")
                  + function(BACKUP, "unlock_check")
                  + f'unlock_check "{self.t}/layout.json" || echo "refused"\n')
        return self.bash(script)

    def test_openkylins_pairing_passes(self):
        r = self.check()
        self.assertEqual((r.returncode, r.stdout), (0, f"unlock_mode /dev/nvme0n1 {self.t}/layout.json\n"), r.stderr)

    def test_same_generator_passes(self):
        for gen in ("initramfs-tools", "dracut"):
            r = self.check(gen=gen, dumped=gen, kylin=False, ostree_ith=False)
            self.assertEqual((r.returncode, r.stdout), (0, f"unlock_mode /dev/nvme0n1 {self.t}/layout.json\n"), (gen, r.stderr))

    def test_strict_everywhere_else(self):
        for kw in ({"kylin": False},                          # not openKylin
                   {"ostree_ith": False},                     # stock initramfs-tools
                   {"family": "S"},                           # not family D
                   {"gen": "dracut"},                         # not initramfs-tools
                   {"dumped": "dracut"},                      # the dump says neither
                   {"dumped": None},                          # the dump says none
                   {"gen": "prebuilt", "dumped": "initramfs-tools"}):   # the other way round
            r = self.check(**kw)
            self.assertEqual(r.returncode, 0, (kw, r.stderr))
            self.assertIn("was written for", r.stdout, kw)
            self.assertTrue(r.stdout.endswith("bs1-adopt again\nrefused\n"), (kw, r.stdout))
            self.assertNotIn("unlock_mode", r.stdout, kw)


if __name__ == "__main__":
    unittest.main()
