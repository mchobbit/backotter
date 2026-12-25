"""bs1-verify's tree with what the backup had and nothing mounts now: a
filesystem mounted by hand at backup time, in no fstab (the A100's Debian
root at /mnt/debian, 2026-12-16), is restored, but no boot mounts it again,
so the compare showed its files missing.  bs1-common's unlisted_sources
(which of the backup layout's backup_sources the tree lacks, and how to find
each), mount_unlisted (found by PARTUUID or UUID, checked, mounted read-only
under RO_MOUNTS) and make_tree's TREE_BASELINE arm; bs1-verify sets it.
No root, no disk: each function runs from the script's own text with fakes
for the tools it calls (test_bs1_mageia.py's way)."""

import json
import shutil
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

BASH, Base, exe, function = M.BASH, M.Base, M.exe, M.function
COMMON, VERIFY = M.BS1 / "bs1-common", M.BS1 / "bs1-verify"

PARTUUID = "de0ad3c7-66a6-4c25-8bf5-cfe5491dcc88"
FSUUID = "7c963e60-a9e9-4688-9250-23110ccd5571"


def layout(extra=()):
    """The A100's backup layout (2026-12-15, trimmed): / and the ESP in
    fstab, Debian's root mounted by hand at /mnt/debian."""
    def part(n, uuid, fs, fsuuid):
        return {"name": f"nvme0n1p{n}", "number": n, "uuid": uuid, "content": {"type": fs, "uuid": fsuuid}}
    return {"storage": {
        "disks": [{"name": "nvme0n1", "kind": "disk", "partitions": [
            part(1, "6b6183ae-4ed0-496f-8d04-a490577922aa", "vfat", "2AFB-E884"),
            part(2, "c24fde86-6d0b-401f-a022-1b226cd74c77", "ext4", "3c89faac-7096-4062-8443-05b69de2511b"),
            part(3, PARTUUID, "ext4", FSUUID),
            part(4, "11111111-2222-3333-4444-555555555555", "crypto_LUKS", "aaaa"),
            part(5, "66666666-2222-3333-4444-555555555555", "LVM2_member", "pv")]}],
        "dm_devices": [
            {"name": "dm-0", "kind": "dm", "slaves": ["nvme0n1p4"], "content": {"type": "xfs", "uuid": "c0ffee00-0000-4000-8000-000000000001"},
             "dm": {"target": "crypt"}},
            {"name": "dm-1", "kind": "dm", "slaves": ["dm-0"], "content": {"type": "ext4", "uuid": "c0ffee00-0000-4000-8000-000000000002"},
             "dm": {"target": "linear"}},
            {"name": "dm-2", "kind": "dm", "slaves": ["nvme0n1p5"], "content": {"type": "ext4", "uuid": "c0ffee00-0000-4000-8000-000000000003"},
             "dm": {"target": "linear"}}],
        "backup_sources": [
            {"path": "/", "from": "/", "device": "nvme0n1p2", "fstype": "ext4", "source": "/dev/nvme0n1p2", "subvol": None},
            {"path": "/boot/efi", "from": "/boot/efi", "device": "nvme0n1p1", "fstype": "vfat", "source": "/dev/nvme0n1p1", "subvol": None},
            {"path": "/mnt/debian", "from": "/mnt/debian", "device": "nvme0n1p3", "fstype": "ext4", "source": "/dev/nvme0n1p3",
             "subvol": None},
            *extra]}}


class Common(Base):
    def setUp(self):
        super().setUp()
        # mount_unlisted (and the fake blkid) take readlink -f of each device,
        # and a Mac's TMPDIR is under /var, a link to /private/var: on_disk's
        # fake and blkid's table must name the resolved paths.
        self.t = self.t.resolve()
        self.bin, self.log = self.t / "bin", self.t / "log"
        self.ro = self.t / "run/bs1-ro"
        self.by_partuuid = self.t / "by-partuuid"
        self.by_partuuid.mkdir()
        self.sysbtrfs = self.t / "sysbtrfs"
        self.sysbtrfs.mkdir()
        self.dev = self.t / "dev"
        self.dev.mkdir()

    def write_layout(self, doc):
        p = self.t / "layout.json"
        p.write_text(json.dumps(doc))
        return p

    def lib(self, *names, pre=""):
        moves = {"mount_unlisted": (("/dev/disk/by-partuuid/", f"{self.by_partuuid}/"),
                                    ("/sys/fs/btrfs/", f"{self.sysbtrfs}/"))}
        text = "".join(function(COMMON, n, moves.get(n, ())) for n in names)
        return (f'RO_MOUNTS="{self.ro}"\nBIN="{self.bin}"\nLOG=/dev/null\n'
                'say() { echo "SAY: $*"; }\ndie() { echo "DIE: $*" >&2; exit 1; }\n'
                f'run() {{ echo "RUN: $*"; "$@"; }}\nmust() {{ run "$@" || die "this failed: $*"; }}\n{pre}\n{text}')


@unittest.skipUnless(BASH, "needs bash")
class Sources(Common):
    def sources(self, doc, have="/\n/boot/efi\n"):
        p = self.write_layout(doc)
        r = self.bash(self.lib("unlisted_sources") + f'printf "{have}" | unlisted_sources "{p}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def test_the_a100s_hand_mount(self):
        self.assertEqual(self.sources(layout()), [f"/mnt/debian\text4\t-\t{PARTUUID}\t{FSUUID}\tno"])

    def test_nothing_when_the_tree_has_them_all(self):
        self.assertEqual(self.sources(layout(), have="/\n/boot/efi\n/mnt/debian\n"), [])

    def test_root_raw_hints_and_zfs(self):
        extra = [{"path": "/data", "from": "/data", "device": None, "fstype": "zfs", "source": "tank/data"},
                 {"path": "/.bko-holt/rawpart/x.img", "from": "/.bko-holt/rawpart/x.img", "fstype": "raw", "source": "/dev/vda3"},
                 {"path": "/boot/init", "from": None, "fstype": "ext4", "source": "/dev/vg/init", "mount": {"device": "/dev/vg/init"}},
                 {"path": "/home", "from": "/var/home", "fstype": "btrfs", "source": "/dev/vda3"}]
        self.assertEqual(self.sources(layout(extra), have="/boot/efi\n/mnt/debian\n"),
                         ["SKIP\t/data\ta ZFS dataset (tank/data), which this does not mount"])

    def test_encrypted_and_lvm(self):
        extra = [{"path": "/srv", "from": "/srv", "device": "dm-1", "fstype": "ext4", "source": "/dev/mapper/vg-srv"},
                 {"path": "/opt", "from": "/opt", "device": "dm-2", "fstype": "ext4", "source": "/dev/mapper/vg-opt"},
                 {"path": "/vol", "from": "/vol", "device": "dm-0", "fstype": "xfs", "source": "/dev/mapper/luks"},
                 {"path": "/@data", "from": "/@data", "device": "nvme0n1p2", "fstype": "btrfs", "source": "/dev/nvme0n1p2",
                  "subvol": "/@data"}]
        self.assertEqual(self.sources(layout(extra), have="/\n/boot/efi\n/mnt/debian\n"), [
            "/srv\text4\t-\t-\tc0ffee00-0000-4000-8000-000000000002\tyes",
            "/opt\text4\t-\t-\tc0ffee00-0000-4000-8000-000000000003\tno",
            "/vol\txfs\t-\t-\tc0ffee00-0000-4000-8000-000000000001\tyes",
            "/@data\tbtrfs\t/@data\tc24fde86-6d0b-401f-a022-1b226cd74c77\t3c89faac-7096-4062-8443-05b69de2511b\tno"])


@unittest.skipUnless(BASH, "needs bash")
class Mount(Common):
    """mount_unlisted with fakes: blkid answers from BLKID (device -> TYPE
    UUID), findmnt says nothing is mounted, mount and bko-holt log."""

    def fakes(self, blkid, mount_rc=0):
        table = "\n".join(f"{d} {t} {u}" for d, (t, u) in blkid.items())
        (self.t / "blkid.tab").write_text(table + "\n")
        exe(self.bin / "blkid", f"""#!/bin/bash
echo "blkid $*" >>{self.log}
tab={self.t}/blkid.tab
if [[ $1 == -o && $2 == device && $3 == -t ]]; then
    want=${{4#UUID=}}; awk -v u="$want" '$3 == u {{ print $1 }}' "$tab"; exit 0
fi
dev=${{@: -1}}; dev=$(readlink -f "$dev")
case "$*" in
*TYPE*) awk -v d="$dev" '$1 == d {{ print $2 }}' "$tab" ;;
*UUID*) awk -v d="$dev" '$1 == d {{ print $3 }}' "$tab" ;;
esac
""")
        exe(self.bin / "findmnt", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "mount", f"#!/bin/sh\necho \"mount $*\" >>{self.log}\nexit {mount_rc}\n")
        exe(self.bin / "bko-holt", f"#!/bin/sh\necho \"bko-holt $*\" >>{self.log}\nexit {mount_rc}\n")

    def node(self, name):
        d = self.dev / name
        d.write_text("")
        return str(d)

    def mount(self, doc, have="/\n/boot/efi"):
        p = self.write_layout(doc)
        pre = f'on_disk() {{ [[ $1 == {self.dev}/nvme0n1* ]]; }}'
        r = self.bash(self.lib("unlisted_sources", "by_uuid", "btrfs_top", "btrfs_sub_bind", "mount_unlisted", pre=pre)
                      + f'mount_unlisted nvme0n1 "{p}" "$(printf "{have}")"\nprintf "%s" "$UNLISTED"\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r

    @staticmethod
    def marked(out):
        """The tree lines mount_unlisted put in UNLISTED (PATH<tab>MP<tab>FS<tab>unlisted),
        not the word anywhere: the temp dir in a note's path may hold it
        (t2 self-test names it after this module)."""
        return [x for x in out.splitlines() if x.endswith("\tunlisted") and x.count("\t") == 3]

    def test_by_partuuid_with_ro_mount(self):
        p3 = self.node("nvme0n1p3")
        (self.by_partuuid / PARTUUID).symlink_to(p3)
        self.fakes({p3: ("ext4", FSUUID)})
        r = self.mount(layout())
        mp = f"{self.ro}/mnt/debian"
        self.assertIn(f"bko-holt ro-mount -t ext4 {self.by_partuuid}/{PARTUUID} {mp}", self.logged())
        self.assertTrue(Path(mp).is_dir())
        self.assertTrue(r.stdout.endswith(f"/mnt/debian\t{mp}\text4\tunlisted\n"), r.stdout)
        self.assertIn("isn't mounted now", r.stdout)

    def test_by_uuid_when_no_partuuid_link(self):
        p3 = self.node("nvme0n1p3")
        other = self.node("sdb1")
        self.fakes({other: ("ext4", FSUUID), p3: ("ext4", FSUUID)})
        r = self.mount(layout())
        # Only the one on the internal disk: a copy elsewhere is passed over.
        self.assertIn(f"bko-holt ro-mount -t ext4 {p3} {self.ro}/mnt/debian", self.logged())
        self.assertEqual(len(self.marked(r.stdout)), 1, r.stdout)

    def test_two_with_that_uuid_on_the_disk(self):
        a, b = self.node("nvme0n1p3"), self.node("nvme0n1p6")
        self.fakes({a: ("ext4", FSUUID), b: ("ext4", FSUUID)})
        r = self.mount(layout())
        self.assertEqual(self.marked(r.stdout), [], r.stdout)
        self.assertIn(f"no device has its PARTUUID {PARTUUID} or UUID {FSUUID}", r.stdout)
        self.assertFalse([x for x in self.logged() if x.startswith(("mount", "bko-holt"))])

    def test_encrypted_volume_not_open(self):
        self.fakes({})
        extra = [{"path": "/srv", "from": "/srv", "device": "dm-1", "fstype": "ext4", "source": "/dev/mapper/vg-srv"}]
        doc = layout(extra)
        doc["storage"]["backup_sources"].pop(2)
        r = self.mount(doc)
        self.assertIn("/srv (ext4) was in the backup and isn't mounted now; not mounted for the tree: it is on an encrypted volume", r.stdout)
        self.assertEqual(self.marked(r.stdout), [], r.stdout)

    def test_another_filesystem_or_none(self):
        p3 = self.node("nvme0n1p3")
        (self.by_partuuid / PARTUUID).symlink_to(p3)
        for got, want in ((("xfs", FSUUID), "holds xfs, not ext4"), (("", ""), "has no filesystem"),
                          (("ext4", "0000"), f"filesystem isn't UUID {FSUUID}")):
            self.fakes({p3: got})
            r = self.mount(layout())
            self.assertIn(want, r.stdout)
            self.assertEqual(self.marked(r.stdout), [], r.stdout)
        self.assertFalse([x for x in self.logged() if x.startswith(("mount", "bko-holt"))])

    def test_vfat_plain_ro_mount(self):
        p6 = self.node("nvme0n1p6")
        self.fakes({p6: ("vfat", "ABCD-1234")})
        extra = [{"path": "/boot/efi2", "from": "/boot/efi2", "device": "nvme0n1p6", "fstype": "vfat", "source": "/dev/nvme0n1p6"}]
        doc = layout(extra)
        doc["storage"]["disks"][0]["partitions"].append({"name": "nvme0n1p6", "number": 6, "content": {"type": "vfat", "uuid": "ABCD-1234"}})
        r = self.mount(doc, have="/\n/boot/efi\n/mnt/debian")
        self.assertIn(f"mount -t vfat -o ro,nodev,nosuid,noexec {p6} {self.ro}/boot/efi2", self.logged())
        self.assertIn("/boot/efi2\t", r.stdout)

    FSU = "3c89faac-7096-4062-8443-05b69de2511b"

    def btrfs_doc(self, *subvols):
        """The A100's /srv/btr (2026-12-20): btrfs subvolumes mounted by hand,
        in no fstab, each SUBVOLS' (PATH, SUBVOL)."""
        extra = [{"path": path, "from": path, "device": "nvme0n1p2", "fstype": "btrfs", "source": "/dev/nvme0n1p2", "subvol": sv}
                 for path, sv in subvols]
        doc = layout(extra)
        doc["storage"]["disks"][0]["partitions"][1]["content"]["type"] = "btrfs"
        doc["storage"]["disks"][0]["partitions"][1]["uuid"] = None
        return doc

    def test_btrfs_subvolume_in_the_kernel(self):
        p2 = self.node("nvme0n1p2")
        self.fakes({p2: ("btrfs", self.FSU)})
        # In the kernel (/sys/fs/btrfs/UUID): a second mount, by subvol=.
        (self.sysbtrfs / self.FSU).mkdir()
        r = self.mount(self.btrfs_doc(("/data", "/@data")), have="/\n/boot/efi\n/mnt/debian")
        self.assertIn(f"mount -t btrfs -o ro,nodev,nosuid,noexec,subvol=/@data {p2} {self.ro}/data", self.logged())
        self.assertFalse([x for x in self.logged() if x.startswith(("bko-holt", "mount --bind"))])
        self.assertIn("/data\t", r.stdout)

    def test_btrfs_subvolume_nothing_mounts(self):
        """Not in the kernel: its top level by bko-holt ro-mount (no log
        replayed into the device) under RO_MOUNTS/.btrfs, once, and each
        subvolume bound from there, read-only."""
        p2 = self.node("nvme0n1p2")
        self.fakes({p2: ("btrfs", self.FSU)})
        top = self.ro / ".btrfs" / self.FSU
        (top / "data/nested").mkdir(parents=True)
        (top / "other").mkdir()
        # findmnt: the top level is mounted once bko-holt has mounted it.
        exe(self.bin / "findmnt", f'#!/bin/sh\nfor a; do l=$a; done\n[ -e {self.t}/top-up ] && [ "$l" = "{top}" ] && exit 0\nexit 1\n')
        exe(self.bin / "bko-holt", f"#!/bin/sh\necho \"bko-holt $*\" >>{self.log}\ntouch {self.t}/top-up\n")
        r = self.mount(self.btrfs_doc(("/srv/btr", "/data"), ("/srv/nest", "/data/nested")), have="/\n/boot/efi\n/mnt/debian")
        log = self.logged()
        self.assertEqual([x for x in log if x.startswith(("bko-holt", "mount"))], [
            f"bko-holt ro-mount -t btrfs {p2} {top}",
            f"mount --bind {top}/data {self.ro}/srv/btr",
            f"mount -o remount,bind,ro {self.ro}/srv/btr",
            f"mount --bind {top}/data/nested {self.ro}/srv/nest",
            f"mount -o remount,bind,ro {self.ro}/srv/nest"])
        self.assertNotIn("subvol=", "\n".join(log))
        self.assertEqual(self.marked(r.stdout), [f"/srv/btr\t{self.ro}/srv/btr\tbtrfs\tunlisted",
                                                 f"/srv/nest\t{self.ro}/srv/nest\tbtrfs\tunlisted"], r.stdout)
        self.assertNotIn("bko-holt ro-mount reads the top level only", r.stdout)

    def test_btrfs_top_ours_already_then_no_subvol_mount(self):
        """In the kernel only by btrfs_sub_bind's own top level (an earlier
        subvolume of it, maybe a snapshot bko-holt replayed the log into):
        bound from there, never a second mount of the device."""
        p2 = self.node("nvme0n1p2")
        self.fakes({p2: ("btrfs", self.FSU)})
        (self.sysbtrfs / self.FSU).mkdir()
        top = self.ro / ".btrfs" / self.FSU
        (top / "data").mkdir(parents=True)
        exe(self.bin / "findmnt", f'#!/bin/sh\nfor a; do l=$a; done\n[ "$l" = "{top}" ] && exit 0\nexit 1\n')
        r = self.mount(self.btrfs_doc(("/srv/btr", "/data")), have="/\n/boot/efi\n/mnt/debian")
        self.assertEqual([x for x in self.logged() if x.startswith(("bko-holt", "mount"))], [
            f"mount --bind {top}/data {self.ro}/srv/btr", f"mount -o remount,bind,ro {self.ro}/srv/btr"])
        self.assertEqual(len(self.marked(r.stdout)), 1, r.stdout)

    def test_btrfs_default_subvolume_at_top(self):
        """A filesystem with a default subvolume (set-default /@): ro-mount
        shows that at TOP (FSROOT /@), so /@/data is bound from TOP/data,
        and /other, which /@ doesn't hold, is left out, never TOP/other."""
        p2 = self.node("nvme0n1p2")
        self.fakes({p2: ("btrfs", self.FSU)})
        (self.sysbtrfs / self.FSU).mkdir()
        top = self.ro / ".btrfs" / self.FSU
        (top / "data").mkdir(parents=True)
        (top / "other").mkdir()
        exe(self.bin / "findmnt", f'#!/bin/sh\nfor a; do l=$a; done\n[ "$l" = "{top}" ] || exit 1\n'
                                  f'case " $* " in (*" FSROOT "*) echo /@ ;; esac\nexit 0\n')
        r = self.mount(self.btrfs_doc(("/srv/btr", "/@/data"), ("/srv/other", "/other")),
                       have="/\n/boot/efi\n/mnt/debian")
        self.assertEqual([x for x in self.logged() if x.startswith(("bko-holt", "mount"))], [
            f"mount --bind {top}/data {self.ro}/srv/btr", f"mount -o remount,bind,ro {self.ro}/srv/btr"])
        self.assertIn("is its default subvolume /@, which doesn't hold /other", r.stdout)
        self.assertEqual(self.marked(r.stdout), [f"/srv/btr\t{self.ro}/srv/btr\tbtrfs\tunlisted"], r.stdout)

    def test_btrfs_subvolume_not_there_or_top_fails(self):
        p2 = self.node("nvme0n1p2")
        self.fakes({p2: ("btrfs", self.FSU)})
        top = self.ro / ".btrfs" / self.FSU
        r = self.mount(self.btrfs_doc(("/srv/btr", "/data")), have="/\n/boot/efi\n/mnt/debian")
        self.assertIn(f"the btrfs at {top} has no subvolume data", r.stdout)
        self.assertIn("/srv/btr: the read-only mount of", r.stdout)
        self.assertEqual(self.marked(r.stdout), [], r.stdout)
        self.assertFalse([x for x in self.logged() if x.startswith("mount --bind")])
        self.fakes({p2: ("btrfs", self.FSU)}, mount_rc=1)
        (top / "data").mkdir(parents=True)
        r = self.mount(self.btrfs_doc(("/srv/btr", "/data")), have="/\n/boot/efi\n/mnt/debian")
        self.assertEqual(self.marked(r.stdout), [], r.stdout)
        self.assertFalse([x for x in self.logged() if x.startswith("mount --bind")])

    def test_failed_mount_is_left_out(self):
        p3 = self.node("nvme0n1p3")
        (self.by_partuuid / PARTUUID).symlink_to(p3)
        self.fakes({p3: ("ext4", FSUUID)}, mount_rc=1)
        r = self.mount(layout())
        self.assertIn("the read-only mount of", r.stdout)
        self.assertEqual(self.marked(r.stdout), [], r.stdout)

    def test_zfs_said(self):
        self.fakes({})
        extra = [{"path": "/data", "from": "/data", "device": None, "fstype": "zfs", "source": "tank/data"}]
        r = self.mount(layout(extra), have="/\n/boot/efi\n/mnt/debian")
        self.assertIn("/data was in the backup and isn't mounted now: not mounted for the tree (a ZFS dataset (tank/data)", r.stdout)

    def test_no_layout(self):
        self.fakes({})
        r = self.bash(self.lib("unlisted_sources", "by_uuid", "mount_unlisted") + 'mount_unlisted nvme0n1 /nonexistent "/"\nprintf "%s" "$UNLISTED"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("no backup layout", r.stdout)


@unittest.skipUnless(BASH, "needs bash")
class Tree(Common):
    """make_tree's TREE_BASELINE arm, mount_unlisted stubbed."""

    def run_tree(self, baseline, layout_system="return 1", mkdirs=("mnt/debian",)):
        tree = self.t / "run/bs1-src"
        for d in mkdirs:
            (tree / d).mkdir(parents=True)
        exe(self.bin / "findmnt", f"""#!/bin/bash
last=${{@: -1}}
[[ $last == {tree} ]] && [[ -e {self.t}/bound ]] && exit 0
exit 1
""")
        exe(self.bin / "mount", f"#!/bin/sh\necho \"mount $*\" >>{self.log}\ntouch {self.t}/bound\n")
        pre = (f'TREE="{tree}"\nTREE_BASELINE="{baseline}"\nis_ostree() {{ {layout_system}; }}\n'
               'is_abroot() { return 1; }\nis_steamos() { return 1; }\nis_sysupdate() { return 1; }\nis_puppy() { return 1; }\nis_easyos() { return 1; }\n'
               'internal_mounts() { printf "/\\t/\\text4\\n/boot/efi\\t/boot/efi\\tvfat\\n"; }\n'
               # openKylin's steps on ostree (bs1-common), not this test's.
               'kylin_backup_hinted() { :; }\nostree_mount_points() { :; }\n'
               f'mount_unlisted() {{ echo "unlisted $1 $2 [$3]" >>{self.log}; '
               f"UNLISTED=$'/mnt/debian\\t{self.ro}/mnt/debian\\text4\\tunlisted\\n/mnt/gone\\t{self.ro}/mnt/gone\\text4\\tunlisted\\n'; }}")
        r = self.bash(self.lib("make_tree", pre=pre) + "make_tree nvme0n1 layout.json")
        return tree, r

    def test_unlisted_bound_in_order(self):
        tree, r = self.run_tree("base.json")
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.logged()
        self.assertEqual(log[:2], ["unlisted nvme0n1 base.json [/\t/\text4", "/boot/efi\t/boot/efi\tvfat]"])
        binds = [x for x in log if x.startswith("mount --bind")]
        self.assertEqual(binds, [f"mount --bind / {tree}", f"mount --bind /boot/efi {tree}/boot/efi",
                                 f"mount --bind {self.ro}/mnt/debian {tree}/mnt/debian"])
        self.assertIn(f"mount -o remount,bind,ro {tree}/mnt/debian", log)
        # No directory in the tree for it: said and left out, not a stop.
        self.assertIn("/mnt/gone: the tree has no directory there to mount it on; left out", r.stdout)

    def test_off_without_baseline_and_on_layout_systems(self):
        for baseline, system in (("", "return 1"), ("base.json", "return 0")):
            if self.log.exists():
                self.log.unlink()
            _, r = self.run_tree(baseline, system, mkdirs=())
            self.assertEqual(r.returncode, 0, r.stderr)
            log = self.logged()
            self.assertFalse([x for x in log if x.startswith("unlisted")], (baseline, system))
            self.assertFalse([x for x in log if "bs1-ro" in x], (baseline, system))
            # The run's tree dir is made afresh each time.
            shutil.rmtree(self.t / "run", True)
            (self.t / "bound").unlink(missing_ok=True)


class Verify(unittest.TestCase):
    def test_verify_sets_the_baseline_before_the_tree(self):
        text = VERIFY.read_text()
        i = text.index("TREE_BASELINE=$RUN/layout.json\n")
        self.assertLess(i, text.index('make_tree "$disk" "$tree_layout"'))
        self.assertEqual(text.count("make_tree "), 1)


if __name__ == "__main__":
    unittest.main()
