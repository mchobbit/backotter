"""stacks-judge.py: the judge's own logic, no VM.

    python3 -m unittest discover -s testvm/realworld/tests
"""

from __future__ import annotations   # (opts: str | None, under the Mac's 3.9)

import argparse
import importlib.machinery
import importlib.util
import json
import os
import shutil
import subprocess
import tempfile
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stacks-judge.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stacks_judge_t", SCRIPT)
    spec = importlib.util.spec_from_loader("stacks_judge_t", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


sj = load()

# OLD's (0.2.6) refusal of ubuntu26-raid in 20261210b's judge (open-src-oldopen.json, cut).
UNCOVERED = {"ok": False, "refused": [{"code": "uncovered", "dev": None, "text": "the installed system doesn't "
                                       "mount /dev/nvme3n1p1 (vfat), ... (--allow-uncovered lists it instead)"}]}


class OldOpenUncoveredTest(unittest.TestCase):
    """F8 (2026-12-10): OLD's source open refused ubuntu26-raid on its ESP copies alone (S6's
    F1: its /run has contents), so boot O kept no dump of the source as OLD opened it and the
    "dump src oldopen newopen" check had nothing.  When every refusal is "uncovered", boot O
    opens again with --allow-uncovered (OLD lists the ESPs instead of refusing): the source's
    layout as OLD records it is the baseline for E1's map-back, the ESP copies (E2) have none."""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="sj-")
        self.addCleanup(shutil.rmtree, self.d, True)

    def only_uncovered(self, doc) -> int:
        p = os.path.join(self.d, "open.json")
        with open(p, "w") as f:
            f.write(doc if isinstance(doc, str) else json.dumps(doc))
        return subprocess.run(["python3", "-c", sj.ONLY_UNCOVERED_PY, p], capture_output=True).returncode

    def test_uncovered_only(self):
        self.assertEqual(self.only_uncovered(UNCOVERED), 0)

    def test_other_refusal_too(self):
        d = dict(UNCOVERED, refused=UNCOVERED["refused"] + [{"code": "unclean", "text": "x", "dev": None}])
        self.assertEqual(self.only_uncovered(d), 1)

    def test_no_refusal_or_not_json(self):
        self.assertEqual(self.only_uncovered({"ok": False, "refused": []}), 1)
        self.assertEqual(self.only_uncovered("not json"), 1)

    def test_oldopen_retries(self):
        s = sj.record_script("src-oldopen", fsmeta=False, uncovered_retry=True)
        self.assertIn("--allow-uncovered", s)
        self.assertIn("open-$L-refused.json", s)
        self.assertIn("&& [ 1 = 1 ] &&", s)
        self.assertIn(sj.ONLY_UNCOVERED_PY, s)
        for ph in ("LABEL", "FSMETA", "RETRY", "@ONLY_UNCOVERED@"):
            self.assertNotIn(ph, s)

    def test_new_records_never_retry(self):
        for label in ("src", "old", "new"):
            s = sj.record_script(label, fsmeta=True)
            self.assertIn("&& [ 0 = 1 ] &&", s)
            self.assertIn("if [ 1 = 1 ]", s)
            self.assertNotIn("FSMETA", s)


MD = "24b2aa25:e05b0ac0:53ee3191:3f7e6f2f"
WHY = "the installed system doesn't mount it: not backed up"
ESP = {1: "/run/bko-esp/1526518b-d4db-4872-83ec-7f72a6d4e1fa", 2: "/run/bko-esp/fc8525aa-5799-4aa9-adaa-5cec39aff187"}


def dump(new: bool) -> dict:
    """ubuntu26-raid's dump, cut to three disks, as OLD opened the source (--allow-uncovered,
    md on its members) or as NEW did (the ESP copies in the tree, md on snapshots)."""
    def esp(j, at):
        return {"device": f"nvme{j}n1p1", "mounted_at": at, "contents": {"files": [{"path": "EFI/BOOT/BOOTX64.EFI"}]}}

    def src(j, at):
        return {"device": f"nvme{j}n1p1", "path": at, "fstype": "vfat", "from": None}
    copies = sorted(ESP.items()) if new else []
    return {
        "boot": {"esps": [esp(0, "/boot/efi")] + [esp(j, at) for j, at in copies]},
        "storage": {
            "disks": [{"name": f"nvme{j}n1", "serial": f"BKOS1D{j}", "discard": True} for j in range(3)],
            "md_arrays": [{"name": "md0", "discard": not new, "read_only": True, "slaves": [f"nvme{j}n1p2" for j in range(3)],
                           "md": {"uuid": MD, "level": "raid10", "members": [
                               {"device": f"nvme{j}n1p2", "slot": str(j), "state": "in_sync"} for j in range(3)]}}],
            "dm_devices": [{"name": f"dm-{i + (3 if new else 0)}", "discard": not new, "slaves": ["md0"], "dm": {"dm_name": n}}
                           for i, n in enumerate(("vg-swap", "vg-root"))],
            "backup_sources": [src(0, "/boot/efi")] + [src(j, at) for j, at in copies]}}


def opened(new: bool) -> dict:
    d = {"opened": [{"kind": "md", "dev": "/dev/md0", "uuid": MD.replace(":", "")}], "extra": [], "unmounted": [
        {"kind": "swap", "name": "/dev/mapper/vg-swap", "why": "swap: nothing to back up"}]}
    for j, at in ESP.items():
        if new:
            d["extra"].append({"kind": "esp_copy", "dev": f"/dev/nvme{j}n1p1", "target": at})
        else:
            d["unmounted"].append({"kind": "filesystem", "name": f"/dev/nvme{j}n1p1", "fstype": "vfat", "why": WHY})
    return d


class OldOpenExcusedTest(unittest.TestCase):
    """20261210b's ubuntu26-raid: "dump src oldopen newopen" had 78 DIFF lines, all from the
    three ESP copies --allow-uncovered left out of OLD's dump and from the discard E1's
    snapshots take from the md and the LVs on it.  Those are excused, nothing else is."""

    def setUp(self):
        self.x, self.y, self.o, self.n = dump(False), dump(True), opened(False), opened(True)

    def diffs(self, allow_uncovered=True) -> list:
        """What is left, as compare's check sees it: judge.py's DIFF lines and the md members'."""
        self.said = sj.excuse_uncovered_esps(self.x, self.y, self.o, self.n) if allow_uncovered else []
        self.said += sj.excuse_md_discard(self.x, self.y, self.o, self.n)
        d = tempfile.mkdtemp(prefix="sj-")
        self.addCleanup(shutil.rmtree, d, True)
        for k, v in (("x", self.x), ("y", self.y)):
            with open(os.path.join(d, k), "w") as f:
                json.dump(v, f)
        r = subprocess.run(["python3", sj.JUDGE, os.path.join(d, "x"), os.path.join(d, "y")], capture_output=True, text=True)
        self.assertIn(r.returncode, (0, 1), r.stderr)
        lines = [ln for ln in r.stdout.splitlines() if ln.startswith("DIFF")]
        self.assertEqual(bool(lines), r.returncode == 1, r.stdout)
        return lines + (["md members"] if sj.md_members(self.x) != sj.md_members(self.y) else [])

    def left(self, *want, **kw):
        got = self.diffs(**kw)
        self.assertTrue(got)
        for w in want:
            self.assertTrue(any(w in ln for ln in got), (w, got))
        for ln in got:
            self.assertTrue(any(w in ln for w in want), ln)

    def test_both_excused(self):
        self.assertEqual(self.diffs(), [])
        self.assertEqual(len(self.said), 4 + 3, self.said)

    def test_without_allow_uncovered_the_copies_count(self):
        self.left("boot.esps", "storage.backup_sources", allow_uncovered=False)

    def test_a_copy_old_did_not_list(self):
        self.o["unmounted"] = [u for u in self.o["unmounted"] if u["name"] != "/dev/nvme2n1p1"]
        self.left("boot.esps", "storage.backup_sources")

    def test_a_copy_left_out_for_another_reason(self):
        for u in self.o["unmounted"]:
            u["why"] = "couldn't be mounted"
        self.left("boot.esps", "storage.backup_sources")

    def test_a_copy_at_another_path(self):
        self.y["boot"]["esps"][1]["mounted_at"] = "/boot/efi2"
        self.left("boot.esps")

    def test_not_an_esp_copy(self):
        self.n["extra"][0]["kind"] = "zfs"
        self.left("boot.esps", "storage.backup_sources")

    def test_the_mounted_esp_still_counts(self):
        self.y["boot"]["esps"][0]["contents"]["files"][0]["path"] = "EFI/BOOT/other.efi"
        self.left("boot.esps.0.contents")

    def test_another_backup_source(self):
        self.y["storage"]["backup_sources"].append({"device": "dm-9", "path": "/srv", "fstype": "ext4", "from": None})
        self.left("storage.backup_sources")

    def test_changed_md_slot(self):
        m = self.y["storage"]["md_arrays"][0]["md"]["members"]
        m[0]["slot"], m[1]["slot"] = m[1]["slot"], m[0]["slot"]
        self.left("storage.md_arrays", "md members")

    def test_lost_md_member(self):
        self.y["storage"]["md_arrays"][0]["md"]["members"].pop()
        self.left("storage.md_arrays", "md members")

    def test_other_md_field(self):
        self.y["storage"]["md_arrays"][0]["md"]["level"] = "raid1"
        self.left("level")

    def test_discard_the_other_way(self):
        # dm_devices follow their md: not excused either.
        for s, v in ((self.x, False), (self.y, True)):
            for d in s["storage"]["md_arrays"] + s["storage"]["dm_devices"]:
                d["discard"] = v
        self.left("discard")
        self.assertFalse([e for e in self.said if "discard" in e])

    def test_discard_unknown(self):
        self.y["storage"]["md_arrays"][0]["discard"] = None
        self.left("discard")

    def test_discard_of_a_disk(self):
        self.y["storage"]["disks"][1]["discard"] = False
        self.left("storage.disks.1.discard")

    def test_discard_of_an_md_the_opener_did_not_assemble(self):
        for doc in ("o", "n"):
            with self.subTest(doc=doc):
                self.setUp()
                getattr(self, doc)["opened"] = []
                self.left("discard")

    def test_discard_of_a_dm_not_on_the_md_alone(self):
        for slaves in (["nvme0n1p3"], ["md0", "nvme0n1p3"], []):
            with self.subTest(slaves=slaves):
                self.setUp()
                for d in (self.x, self.y):
                    d["storage"]["dm_devices"][1]["slaves"] = slaves
                self.left("storage.dm_devices")

    def test_discard_of_a_dm_on_a_dm_on_the_md(self):
        for d, n in ((self.x, 0), (self.y, 3)):
            d["storage"]["dm_devices"][1]["slaves"] = [f"dm-{n}"]
        self.assertEqual([ln for ln in self.diffs() if "discard" in ln], [])

    def test_open_documents(self):
        # Named as the dumps are, by serial; none: nothing to excuse by.
        d = tempfile.mkdtemp(prefix="sj-")
        self.addCleanup(shutil.rmtree, d, True)
        with open(os.path.join(d, "open-src.json"), "w") as f:
            json.dump({"disks": [{"name": "nvme0n1", "serial": "BKOS1D3"}], "extra": [{"dev": "/dev/nvme0n1p1"}]}, f)
        self.assertEqual(sj.open_doc(d, "src")["extra"], [{"dev": "/dev/nvme3n1p1"}])
        self.assertEqual(sj.open_doc(d, "src-oldopen"), {})
        self.o = self.n = {}
        self.left("boot.esps", "storage.backup_sources", "discard")


class AliasDirTimesTest(unittest.TestCase):
    """leap16's mount points in /.snapshots/1/snapshot (2026-12-14): their times must be the
    source's, though judge.py excuses them and both restores may be wrong alike."""

    def setUp(self):
        self.dirs = sj.ALIAS_DIRS["leap16"]
        self.src = {p: {"type": "dir", "atime": 5, "mtime": 7} for p in (*self.dirs, "home", ".snapshots/1/snapshot/usr")}
        self.new = {p: dict(e) for p, e in self.src.items()}

    def times(self):
        return sj.alias_dir_times(self.dirs, self.src, self.new)

    def test_all_the_same(self):
        self.new["home"]["atime"] = 6               # not one of them
        self.new[self.dirs[0]]["selinux"] = "x"     # not a time
        ok, what = self.times()
        self.assertTrue(ok, what)
        self.assertIn("10 mount points", what)

    def test_a_wrong_time(self):
        for k in ("atime", "mtime"):
            self.setUp()
            self.new[self.dirs[1]][k] = 6
            ok, what = self.times()
            self.assertFalse(ok)
            self.assertIn(f"1 difference(s) of atime or mtime: {k} .snapshots/1/snapshot/home", what)

    def test_every_one_with_its_atime_in_both_records(self):
        # One left out, or recorded without its atime, is no pass: nothing was tested.
        for rec, who in (("src", "the source's"), ("new", "the restore's")):
            for change, say in ((lambda r: r.pop(self.dirs[3]), "no directory in"),
                                (lambda r: r[self.dirs[3]].pop("atime"), "no atime in"),
                                (lambda r: r[self.dirs[3]].update(type="file"), "no directory in")):
                self.setUp()
                change(getattr(self, rec))
                ok, what = self.times()
                self.assertFalse(ok)
                self.assertIn(f"{self.dirs[3]}: {say} {who} record", what)
        self.assertFalse(sj.alias_dir_times(self.dirs, {}, {})[0])

    def test_only_leap16(self):
        self.assertEqual(list(sj.ALIAS_DIRS), ["leap16"])


class BootONvramTest(unittest.TestCase):
    """Boot O boots on the NVRAM store boot A boots on (20261216og1a void-zbm-enc: on the
    shared fresh vars.fd, src-oldopen's dump had no ZFSBootMenu entries, src's had)."""

    @classmethod
    def setUpClass(cls):
        loader = importlib.machinery.SourceFileLoader("sbq_t", sj.SBQ)
        spec = importlib.util.spec_from_loader("sbq_t", loader)
        cls.sbq = importlib.util.module_from_spec(spec)
        loader.exec_module(cls.sbq)

    def setUp(self):
        self.d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.d)
        self.gdir = os.path.join(self.d, "g")
        os.mkdir(self.gdir)
        made = self.made = []

        class VM:
            def __init__(self, a, name, disks, uefi=True, vars_file=None, **kw):
                made.append({"name": name, "disks": disks, "vars_file": vars_file})
        s = self.sbq
        self.q = types.SimpleNamespace(VM=VM, overlay=lambda path, base: path, usb=s.usb, bkos=s.bkos,
                                       bkos_boot=s.bkos_boot, boot_a_vars=s.boot_a_vars)

    def boot_o(self, opts: str | None):
        if opts is not None:
            with open(os.path.join(self.gdir, "vm-run-options"), "w") as f:
                f.write(opts)
            with open(os.path.join(self.gdir, "uefi-vars.fd"), "wb") as f:
                f.write(b"the guest's own store")
        tag = os.path.join(self.d, "j-g")
        return sj.boot_o_vm(self.q, argparse.Namespace(vars="fresh.fd"), "g", self.gdir, tag,
                            ["d0.qcow2", "d1.qcow2"], "stick.qcow2")

    def test_own_store(self):
        vm, ov, own = self.boot_o("--uefi --no-secure-boot --guest-vars uefi-vars.fd")
        self.assertEqual(own, os.path.join(self.d, "j-g-o-vars.fd"))
        self.assertEqual(open(own, "rb").read(), b"the guest's own store")
        m = self.made[0]
        self.assertEqual(m["vars_file"], own)
        devs = [x[-1] for x in m["disks"]]
        self.assertIn("bootindex=1", devs[0])            # the stick first, as in boot A
        self.assertTrue(devs[1].endswith("serial=BKOS1D0,bootindex=2"), devs[1])
        self.assertTrue(devs[2].endswith("serial=BKOS1D1,bootindex=3"), devs[2])
        self.assertEqual(sorted(ov), [0, 1])

    def test_no_own_store(self):
        for opts in (None, "--uefi --disk g-b.qcow2", "--uefi --guest-vars uefi-vars.fd"):  # Secure Boot on: none
            self.setUp()
            vm, ov, own = self.boot_o(opts)
            self.assertIsNone(own, opts)
            m = self.made[0]
            self.assertIsNone(m["vars_file"])            # VM's default, ns.vars
            self.assertFalse(any("bootindex" in x[-1] for x in m["disks"][1:]), opts)


class OldNewF4Test(unittest.TestCase):
    """F4 (load puts back the atimes under T/dev and T/run): OLD against NEW, a symlink atime
    under dev/ is intended only where NEW has the source's (20261216og1a ubuntu26-raid)."""

    DEV = ("dev/fd", "dev/stderr", "dev/stdin", "dev/stdout")

    def sort(self, g, on, sn=(), so=()):
        return sj.sort_old_new(g, on, set(sn), set(so), [])

    def test_new_as_the_source(self):
        on = {"atime (symlinks)": [*self.DEV, "run/shm"]}
        by, whys = self.sort("ubuntu26-raid", on, so=[("atime (symlinks)", p) for p in on["atime (symlinks)"]])
        self.assertEqual(by["intended"], on)
        self.assertEqual(by["unexpected"], {})
        # run/shm stays E2's, as before.
        self.assertEqual(whys, {sj.F4[1]: 4, "E2: the root's own /run": 1})

    def test_every_guest(self):
        for g in sj.INTENDED:
            by, _ = self.sort(g, {"atime (symlinks)": ["dev/fd"], "atime (dirs)": ["run/user"]})
            self.assertEqual(by["unexpected"], {}, g)
        by, _ = self.sort("leap16", {"atime (symlinks)": [".snapshots/1/snapshot/dev/fd"]})
        self.assertEqual(by["unexpected"], {})

    def test_new_differs_from_the_source(self):
        # OLD as the source, NEW not: unexpected.  Both off the source: not intended either
        # (and fsjudge src new fails NEW there).
        by, whys = self.sort("ubuntu26-raid", {"atime (symlinks)": ["dev/fd"]}, sn=[("atime (symlinks)", "dev/fd")])
        self.assertEqual(by["unexpected"], {"atime (symlinks)": ["dev/fd"]})
        self.assertEqual(whys, {})
        by, _ = self.sort("ubuntu26-raid", {"atime (symlinks)": ["dev/fd"]}, sn=[("atime (symlinks)", "dev/fd")],
                          so=[("atime (symlinks)", "dev/fd")])
        self.assertEqual(by["intended"], {})
        self.assertEqual(by["both differ from the source"], {"atime (symlinks)": ["dev/fd"]})

    def test_atimes_only(self):
        for kind in ("mtime", "mtime (symlinks)", "mode", "owner", "content", "missing", "extra"):
            by, _ = self.sort("rocky10-raid5", {kind: ["dev/fd"]})
            self.assertEqual(by["unexpected"], {kind: ["dev/fd"]}, kind)

    def test_not_dev_or_run_themselves_or_elsewhere(self):
        by, _ = self.sort("rocky10-raid5", {"atime (dirs)": ["dev", "run", "var/dev/x", "devices/x"]})
        self.assertEqual(by["unexpected"], {"atime (dirs)": ["dev", "run", "var/dev/x", "devices/x"]})


def layout(fat: dict, hostid: int, be_files: bool) -> dict:
    """A normalized dump: a vfat ESP (FAT's geometry), a ZFS partition and pool label with
    HOSTID, a ZFSBootMenu active BE and an inactive one (its kernels, initramfs if BE_FILES)."""
    return {"storage": {"disks": [{"partitions": [
                {"content": dict({"type": "vfat", "version": "FAT32"}, **fat)},
                {"content": {"type": "zfs_member", "hostid": hostid}},
                {"content": {"type": "ext4", "size_bytes": 1 << 30}}]}],
            "zfs": {"pools_from_labels": [{"name": "zroot", "hostid": hostid}]}},
            "boot": {"zfsbootmenu": {"bes": [
                {"name": "void", "bootfs": True, "kernels": ["vmlinuz-7"], "initramfs": ["initramfs-7.img"]},
                {"name": "void-6.18", "bootfs": False, "kernels": ["vmlinuz-6"] if be_files else [],
                 "initramfs": ["initramfs-6.img"] if be_files else []}]}}}


OLD_FAT = {"clusters": 130812, "heads": 64, "sectors_per_track": 32, "size_bytes": 536870912, "total_sectors": 1048576}
SRC_FAT = {"clusters": 130811, "heads": 255, "sectors_per_track": 63, "size_bytes": 536868864, "total_sectors": 1048572}
P0, P1 = "storage.disks.0.partitions.0.content", "storage.disks.0.partitions.1.content"
# 20261216og1c's void-zbm-enc "dump old new" (OLD 4a669920, NEW 92e60dbd), shortened.
OLD_NEW = [f"DIFF {P0}.{k}: {OLD_FAT[k]} -> {SRC_FAT[k]}" for k in OLD_FAT] + [
    'DIFF boot.zfsbootmenu.bes.1.initramfs.0: "<absent>" -> "initramfs-6.img"',
    'DIFF boot.zfsbootmenu.bes.1.kernels.0: "<absent>" -> "vmlinuz-6"',
    f"DIFF {P1}.hostid: 1462966676 -> 12235020",
    "DIFF storage.zfs.pools_from_labels.0.hostid: 1462966676 -> 12235020"]


class DumpOldNewF5F6Test(unittest.TestCase):
    """F5 and F6 (the user, 2026-12-16): "dump old new" differs on the vfat ESP's geometry
    and size, the pools' hostid and the inactive BE's kernels and initramfs; intended where
    NEW has the source's value ("dump src new" has no DIFF there), anything else a FAIL."""

    def setUp(self):
        self.old = layout(OLD_FAT, 1462966676, False)
        self.new = layout(SRC_FAT, 12235020, True)

    def sort(self, lines, src_new=()):
        return sj.sort_dump_old_new(list(lines), list(src_new) if src_new is not None else None, self.old, self.new)

    def test_all_intended(self):
        meant, rest = self.sort(OLD_NEW)
        self.assertEqual(rest, [])
        whys = [w for _, w in meant]
        self.assertEqual(sum(w.startswith("F5") for w in whys), 5)
        self.assertEqual(sum(w.startswith("F6") for w in whys), 4)

    def test_pre_existing_elsewhere_does_not_matter(self):
        src_new = ['DIFF storage.zfs.pools_from_labels.0.top_level_vdevs.0.path: "/dev/vda2" -> "/dev/nvme0n1p2"',
                   'DIFF storage.disks.0.partitions.1.content.pool_state: "active" -> "exported"']
        self.assertEqual(self.sort(OLD_NEW, src_new)[1], [])

    def test_new_not_as_the_source(self):
        for ln in OLD_NEW:
            p = sj.diff_path(ln)
            meant, rest = self.sort([ln], [f"DIFF {p}: 1 -> 2"])
            self.assertEqual((meant, rest), ([], [ln]), ln)
        # A DIFF above the path (the whole content) or below it counts as well.
        self.assertEqual(self.sort([OLD_NEW[0]], [f"DIFF {P0}: {{}} -> {{}}"])[1], [OLD_NEW[0]])
        ln = OLD_NEW[5]
        self.assertEqual(self.sort([ln], ["DIFF boot.zfsbootmenu.bes.1.initramfs.0.x: 1 -> 2"])[1], [ln])

    def test_no_src_new_dump(self):
        self.assertEqual(self.sort(OLD_NEW, None), ([], OLD_NEW))

    def test_geometry_of_a_filesystem_not_vfat(self):
        ln = "DIFF storage.disks.0.partitions.2.content.size_bytes: 1073741824 -> 1073741823"
        self.assertEqual(self.sort([ln])[1], [ln])

    def test_other_vfat_fields(self):
        for k in ("uuid", "fat_bits", "sectors_per_cluster", "label", "hidden_sectors"):
            ln = f"DIFF {P0}.{k}: 1 -> 2"
            self.assertEqual(self.sort([ln])[1], [ln], k)

    def test_be_files_other_ways(self):
        for ln in ('DIFF boot.zfsbootmenu.bes.1.kernels.0: "vmlinuz-6" -> "<absent>"',
                   'DIFF boot.zfsbootmenu.bes.1.kernels.0: "vmlinuz-5" -> "vmlinuz-6"',
                   'DIFF boot.zfsbootmenu.bes.0.kernels.0: "<absent>" -> "vmlinuz-7"',
                   'DIFF boot.zfsbootmenu.bes.1.commandline: "<absent>" -> "x"'):
            self.assertEqual(self.sort([ln])[1], [ln], ln)

    def test_other_hostid_or_zfs_fields(self):
        for ln in (f"DIFF {P1}.guid: 1 -> 2", "DIFF storage.zfs.pools_from_labels.0.name: \"a\" -> \"b\"",
                   "DIFF host.hostid: 1 -> 2"):
            self.assertEqual(self.sort([ln])[1], [ln], ln)

    def test_dump_at(self):
        self.assertEqual(sj.dump_at(self.new, f"{P0}.type"), "vfat")
        self.assertEqual(sj.dump_at(self.new, "boot.zfsbootmenu.bes.1.kernels.0"), "vmlinuz-6")
        self.assertIsNone(sj.dump_at(self.new, "storage.disks.3"))
        self.assertIsNone(sj.dump_at(self.new, "storage.disks.x"))


class OldBackupExtraTest(unittest.TestCase):
    """--backup-by-each: OLD's backup (GUEST-oldbk) isn't held to the D9 kinds only NEW's
    bko-holt mounts (F6's zfs_be); NEW's is, and so are STACKS's other kinds."""
    STACKS = (("void-zbm-enc", ("zfs_be",)), ("ubuntu26-raid", ("esp_copy",)), ("fedora44", ()),
              ("x", ("esp_copy", "zfs_be")))

    def test_new_keeps_every_kind(self):
        for g, want in self.STACKS:
            self.assertEqual(sj.want_extra(self.STACKS, g, "new"), want)

    def test_old_without_zfs_be(self):
        self.assertEqual(sj.want_extra(self.STACKS, "void-zbm-enc", "old"), ())
        self.assertEqual(sj.want_extra(self.STACKS, "x", "old"), ("esp_copy",))
        self.assertEqual(sj.want_extra(self.STACKS, "ubuntu26-raid", "old"), ("esp_copy",))
        self.assertEqual(sj.want_extra(self.STACKS, "unknown", "old"), ())

    def test_stick_backup_qemu_still_expects_zfs_be(self):
        sbq = sj.load("sbq_t", sj.SBQ)
        self.assertEqual(dict(sbq.STACKS)["void-zbm-enc"], ("zfs_be",))
        self.assertEqual(sj.want_extra(sbq.STACKS, "void-zbm-enc", "new"), ("zfs_be",))


class BootEnvTest(unittest.TestCase):
    """Every judge stick boots GRUB's serial-console BackOtter menu by itself: boot.env on
    its config partition (20261217f6: a release image waited at "Restore this PC")."""
    STICK = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HERE))), "stick")

    def test_the_block_is_boot_tests(self):
        bt = sj.load("boot_test_sj", os.path.join(self.STICK, "boot-test.py"))
        self.assertEqual(sj.grub_env_block(sj.BOOT_ENV), bt.grub_env_block(sj.BOOT_ENV))
        b = sj.grub_env_block(sj.BOOT_ENV)
        self.assertEqual(len(b), 1024)
        self.assertTrue(b.startswith(b"# GRUB Environment Block\nbko_default=advanced>more>bko-rescue-serial\n"
                                     b"bko_timeout=1\n#"))

    def test_the_entry_is_the_serial_rescue_one_on_every_menu(self):
        # Today's menu takes the old path as an alias of its serial rescue entry, which
        # boot-test.py's boot-env job checks (ImgTest2's uefi-boot-env, bios-boot-env).
        bt = sj.load("boot_test_sj", os.path.join(self.STICK, "boot-test.py"))
        self.assertEqual(bt.BOOT_ENV_ALIASES[sj.BOOT_ENV["bko_default"]], "other>bko-rescue-serial")
        self.assertIn("other>bko-rescue-serial", bt.HARMLESS)
        with open(os.path.join(self.STICK, "make-img.sh")) as f:
            src = f.read()
        self.assertIn("'^advanced>more>(bko-rescue-serial|", src)
        self.assertTrue(sj.BOOT_ENV["bko_timeout"].isdigit())

    @unittest.skipUnless(all(shutil.which(t) or os.path.exists(f"/sbin/{t}") for t in ("sfdisk", "mformat", "mmd",
                                                                                        "mcopy", "mtype")),
                         "sfdisk and mtools")
    def test_put_boot_env(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        raw = os.path.join(d, "stick.raw")
        with open(raw, "wb") as f:
            f.truncate(40 << 20)
        sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
        subprocess.run([sfdisk, "-q", raw], input="label: gpt\n2048,4096\n6144,4096\n10240,32768\n", text=True,
                       check=True, capture_output=True)
        env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
        part = f"{raw}@@{10240 * 512}"
        subprocess.run(["mformat", "-i", part, "-T", "32768", "-v", "BACKOTTER", "::"], check=True,
                       capture_output=True, env=env)
        subprocess.run(["mmd", "-i", part, "::/backotter"], check=True, capture_output=True, env=env)
        sj.put_boot_env(raw)
        sj.put_boot_env(raw)            # again: overwritten, not refused
        got = subprocess.run(["mtype", "-i", part, "::/backotter/boot.env"], check=True, capture_output=True,
                             env=env).stdout
        self.assertEqual(got, sj.grub_env_block(sj.BOOT_ENV))
        self.assertEqual(sorted(os.listdir(d)), ["stick.raw"])


if __name__ == "__main__":
    unittest.main()
