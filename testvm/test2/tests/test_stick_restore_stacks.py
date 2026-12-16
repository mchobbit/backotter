"""bko-stick-restore on stacked backups (docs/design/stick-stacks.md, step S5):
bko-stick-stacks (heal, keys, tokens, needs-keys) on the corpus's dumps, and
bko-stick-restore's key questions (key_old, key_new, ask_keys), snap_text and
token_words, run alone against fakes.

cryptsetup is a fake (a key opens a "header" when its bytes are the ones in
HEADER.pass); nothing here can reach a disk.  Runs anywhere with bash (3.2
too) and python3; the degraded build's lines (an associative array, ${x^})
want bash 4.4 or newer, as the rescue image has, and skip without it."""

import copy
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    raise unittest.SkipTest("bko-stick-restore's tests don't run as root")

TESTS = Path(__file__).resolve().parent
REPO = TESTS.parent.parent.parent
BIN = REPO / "stick" / "layer" / "usr" / "local" / "bin"
SCRIPT = BIN / "bko-stick-restore"
LIB = BIN / "bko-stick-lib"
STACKS = BIN / "bko-stick-stacks"
CORPUS = REPO / "holt" / "tests" / "corpus"
BASH = shutil.which("bash")
BASH44 = shtools.bash(4, 4)
OLD = "old horse 7"
NEW = "new battery staple"


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def function(text, name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}() in bko-stick-restore"
    return m.group(0)


def corpus(guest):
    return json.loads((CORPUS / guest / "src.json").read_text())


def drop_disk(d, disk):
    """D: as the stick dumps a source with DISK missing (S3): no disk, no member."""
    s = d["storage"]
    s["disks"] = [k for k in s["disks"] if k["name"] != disk]
    for m in s.get("md_arrays") or []:
        m["md"]["members"] = [x for x in m["md"]["members"] if not x["device"].startswith(disk)]
        if isinstance(m.get("slaves"), list):
            m["slaves"] = [x for x in m["slaves"] if not x.startswith(disk)]
    for p in ((s.get("zfs") or {}).get("tools") or {}).get("imported_pools") or []:
        def walk(v):
            if isinstance(v, dict):
                if v.get("vdev_type") == "disk" and str(v.get("path", "")).startswith("/dev/" + disk):
                    v["state"] = "UNAVAIL"
                for x in v.values():
                    walk(x)
        walk(p.get("vdevs"))
    # fstab's lines on DISK resolve to nothing: their device isn't there.
    for e in s.get("fstab") or []:
        if str(e.get("resolves_to") or "").startswith(disk):
            e["resolves_to"] = None
    return d


def stacks(*args):
    return subprocess.run(["python3", str(STACKS), *map(str, args)], capture_output=True, text=True, timeout=60)


@unittest.skipUnless((CORPUS / "ubuntu26-raid" / "src.json").exists(), "needs the holt corpus")
class Heal(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bko-s5-heal-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def heal(self, d, doc=None):
        (self.t / "in.json").write_text(json.dumps(d))
        docp = "-"
        if doc is not None:
            docp = self.t / "doc.json"
            docp.write_text(json.dumps(doc))
        r = stacks("heal", self.t / "in.json", docp, self.t / "h.json", self.t / "d.json")
        lines = [ln.split("\t") for ln in r.stdout.splitlines()]
        h = json.loads((self.t / "h.json").read_text()) if r.returncode == 0 else None
        dg = json.loads((self.t / "d.json").read_text()) if r.returncode == 0 else None
        return r, lines, h, dg

    def test_raid10_missing_member_gets_a_disk(self):
        src = corpus("ubuntu26-raid")
        r, lines, h, dg = self.heal(drop_disk(src, "vdb"))
        self.assertEqual(r.returncode, 0, r.stderr)
        groups = [x for x in lines if x[0] == "group"]
        self.assertEqual(groups, [["group", "md", "md0", "3", "4", "yes", "yes",
                                   "the RAID array md0 (raid10) was degraded when the backup was made: 3 of its 4 disks"]])
        disks = [x for x in lines if x[0] == "disk"]
        self.assertEqual([x[1:4] for x in disks], [["vdb", "17179869184", "vda"]])
        self.assertIn("md md0's member 1", disks[0][4])
        new = [k for k in h["storage"]["disks"] if k["name"] == "vdb"][0]
        tmpl = [k for k in h["storage"]["disks"] if k["name"] == "vda"][0]
        self.assertIsNone(new["serial"])
        self.assertNotEqual(new["partition_table"]["disk_guid"], tmpl["partition_table"]["disk_guid"])
        self.assertEqual([p["name"] for p in new["partitions"]], ["vdb1", "vdb2"])
        for a, b in zip(new["partitions"], tmpl["partitions"]):
            self.assertNotEqual(a["uuid"], b["uuid"], "new partition GUIDs")
            self.assertEqual((a["start_lba"], a["sectors"], a["type"]), (b["start_lba"], b["sectors"], b["type"]))
        esp = new["partitions"][0]["content"]
        self.assertEqual(esp["type"], "vfat")
        self.assertNotEqual(esp["uuid"], tmpl["partitions"][0]["content"]["uuid"], "a new vfat serial")
        self.assertRegex(esp["uuid"], r"^[0-9A-F]{4}-[0-9A-F]{4}$")
        member = new["partitions"][1]["content"]
        self.assertEqual((member["type"], member["device_number"]), ("linux_raid_member", 1))
        md = h["storage"]["md_arrays"][0]["md"]
        self.assertEqual(sorted((m["slot"], m["device"]) for m in md["members"]),
                         [("0", "vda2"), ("1", "vdb2"), ("2", "vdc2"), ("3", "vdd2")])
        self.assertEqual(md["degraded"], 0)
        # Degraded: as the dump has it (load leaves the slot missing).
        self.assertEqual(dg, drop_disk(corpus("ubuntu26-raid"), "vdb"))

    def test_dropped_first_disk_gets_fstabs_esp_uuid(self):
        # vda (fstab's /boot/efi, BC00-0001) missing: the added disk's ESP takes
        # that UUID, so the restored system mounts /boot/efi; the others keep theirs.
        src = corpus("ubuntu26-raid")
        esp_uuid = [e for e in src["storage"]["fstab"] if e["file"] == "/boot/efi"][0]["spec"].rsplit("/", 1)[1]
        r, lines, h, dg = self.heal(drop_disk(src, "vda"))
        self.assertEqual(r.returncode, 0, r.stderr)
        added = [x[1] for x in lines if x[0] == "disk"]
        self.assertEqual(len(added), 1)
        new = [k for k in h["storage"]["disks"] if k["name"] == added[0]][0]
        self.assertEqual(new["partitions"][0]["content"]["uuid"], esp_uuid)
        self.assertTrue(any(x[0] == "note" and f"vfat UUID {esp_uuid} that fstab names for /boot/efi" in x[1]
                            for x in lines), lines)
        self.assertNotIn("_bko_fstab", json.dumps(h))
        # And fstab's line resolves to it: load mounts /boot/efi there for
        # the restore, so the boot stage's grub-install finds an ESP (Q41
        # drop0: "/boot/efi doesn't look like an EFI partition").
        line = [e for e in h["storage"]["fstab"] if e["file"] == "/boot/efi"][0]
        self.assertEqual(line["resolves_to"], new["partitions"][0]["name"])
        # This corpus dump is a running system's: no ESP copy is in its
        # backup (/run/bko-esp), so the degraded layout has none to give the
        # UUID to.  It stays as the dump has it, and lostesp says so.
        self.assertEqual(dg, drop_disk(corpus("ubuntu26-raid"), "vda"))
        self.assertEqual([x for x in lines if x[0].endswith("esp")], [["lostesp", "/boot/efi", f"/dev/disk/by-uuid/{esp_uuid}", "yes", self.NOCOPY]])
        # Only once, and not when the fstab's ESP is there (vdb dropped).
        r, lines, h, _ = self.heal(drop_disk(corpus("ubuntu26-raid"), "vdb"))
        new = [k for k in h["storage"]["disks"] if k["name"] == "vdb"][0]
        self.assertNotEqual(new["partitions"][0]["content"]["uuid"], esp_uuid)

    NOCOPY = "the backup has no copy of it from another disk"

    def stick_dump(self):
        """ubuntu26-raid as the stick dumps it: the ESP copies fstab doesn't
        mount are in the backup's tree (D9)."""
        d = corpus("ubuntu26-raid")
        d["storage"]["backup_sources"] = [{"path": "/", "fstype": "ext4", "device": "dm-0"},
                                          {"path": "/boot/efi", "fstype": "vfat", "device": "vda1"}]
        files = d["boot"]["esps"][0]["contents"]["files"]
        for k in ("vdb", "vdc", "vdd"):
            at = f"/run/bko-esp/{k}-part1"
            d["storage"]["backup_sources"].append({"path": at, "fstype": "vfat", "device": k + "1"})
            d["boot"]["esps"].append({"device": k + "1", "mounted_at": at, "contents": {"files": copy.deepcopy(files)}})
        return d

    def esp_files(self, d, **files):
        """D's ESPs (vdb1=[PATH, ...]) hold just these files."""
        for dev, paths in files.items():
            e = [e for e in d["boot"]["esps"] if e["device"] == dev][0]
            e["contents"] = {"files": [x if isinstance(x, dict) else {"path": x} for x in paths]}
        return d

    def without(self, d, *disks):
        for k in disks:
            drop_disk(d, k)
        s = d["storage"]
        s["backup_sources"] = [b for b in s["backup_sources"] if b["device"][:3] not in disks]
        d["boot"]["esps"] = [e for e in d["boot"]["esps"] if e["device"][:3] not in disks]
        return d

    def test_degraded_first_esp_copy_takes_fstabs_uuid(self):
        # A1 (the user, 2026-12-14): built DEGRADED without the disk fstab's
        # /boot/efi was on, the first ESP copy the backup has takes its UUID.
        # Only that: fstab's line still resolves to nothing, so load mounts
        # the copy there in the boot stage, after the comparison.
        was = self.without(self.stick_dump(), "vda")
        r, lines, h, dg = self.heal(self.without(self.stick_dump(), "vda"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([x for x in lines if x[0].endswith("esp")], [["esp", "vdb1", "vdb", "BC00-0001"]])
        want = copy.deepcopy(was)
        vdb = [k for k in want["storage"]["disks"] if k["name"] == "vdb"][0]
        self.assertEqual(vdb["partitions"][0]["content"]["uuid"], "BC00-0002")
        vdb["partitions"][0]["content"]["uuid"] = "BC00-0001"
        self.assertEqual(dg, want)
        self.assertIsNone([e for e in dg["storage"]["fstab"] if e["file"] == "/boot/efi"][0]["resolves_to"])
        # The healed layout: the copies keep theirs, the added disk has it.
        uuids = {k["name"]: k["partitions"][0]["content"]["uuid"] for k in h["storage"]["disks"]}
        self.assertEqual([uuids[k] for k in ("vdb", "vdc", "vdd")], ["BC00-0002", "BC00-0003", "BC00-0004"])
        self.assertEqual([k for k, u in uuids.items() if u == "BC00-0001"], [x[1] for x in lines if x[0] == "disk"])

    def test_degraded_esp_only_when_fstabs_is_missing(self):
        # Another disk missing: fstab's ESP is there, nothing to do.
        r, lines, _, dg = self.heal(self.without(self.stick_dump(), "vdc"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse([x for x in lines if x[0].endswith("esp")], lines)
        self.assertEqual(dg, self.without(self.stick_dump(), "vdc"))
        # BIOS: nothing boots from an ESP.
        d = self.without(self.stick_dump(), "vda")
        d["boot"]["loader"]["firmware"] = "bios"
        d["firmware"]["mode"] = "bios"
        want = copy.deepcopy(d)
        r, lines, _, dg = self.heal(d)
        self.assertFalse([x for x in lines if x[0].endswith("esp")], lines)
        self.assertEqual(dg, want)
        # No /boot/efi in fstab.
        d = self.without(self.stick_dump(), "vda")
        d["storage"]["fstab"] = [e for e in d["storage"]["fstab"] if e["file"] != "/boot/efi"]
        want = copy.deepcopy(d)
        r, lines, _, dg = self.heal(d)
        self.assertFalse([x for x in lines if x[0].endswith("esp")], lines)
        self.assertEqual(dg, want)
        # Nothing missing: no layout at all.
        r, lines, _, _ = self.heal(self.stick_dump())
        self.assertEqual((r.returncode, lines), (3, []))

    def test_degraded_no_esp_to_take_it(self):
        # No copy in the backup; or a line with no UUID a copy could take.
        d = self.without(self.stick_dump(), "vda")
        d["storage"]["backup_sources"] = [b for b in d["storage"]["backup_sources"] if "/bko-esp/" not in b["path"]]
        want = copy.deepcopy(d)
        r, lines, _, dg = self.heal(d)
        self.assertEqual([x for x in lines if x[0].endswith("esp")],
                         [["lostesp", "/boot/efi", "/dev/disk/by-uuid/BC00-0001", "yes", self.NOCOPY]])
        self.assertEqual(dg, want)
        d = self.without(self.stick_dump(), "vda")
        [e for e in d["storage"]["fstab"] if e["file"] == "/boot/efi"][0]["spec"] = "PARTUUID=abc"
        want = copy.deepcopy(d)
        r, lines, _, dg = self.heal(d)
        self.assertEqual([x for x in lines if x[0].endswith("esp")],
                         [["noesp", "/boot/efi", "PARTUUID=abc", "yes", "its copies on the other disks can't take its place, because "
                           "fstab doesn't name it by its filesystem's UUID"]])
        self.assertEqual(dg, want)

    def efi_line(self, d):
        return [e for e in d["storage"]["fstab"] if e["file"] == "/boot/efi"][0]

    def test_degraded_another_esp_is_mounted(self):
        # debian13-stack without vda: fstab mounts vdb1 at /boot/efi2, where load's boot
        # stage installs GRUB.  No UUID moves; the layout is the dump's.
        def dump():
            d = drop_disk(corpus("debian13-stack"), "vda")
            d["boot"]["esps"] = [e for e in d["boot"]["esps"] if e["device"] != "vda1"]
            return d
        r, lines, _, dg = self.heal(dump())
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([x for x in lines if x[0].endswith("esp")],
                         [["otheresp", "/boot/efi", "UUID=BC00-0001", "yes", "/boot/efi2"]])
        self.assertEqual(dg, dump())
        # With nofail, no boot waits for it.
        d = dump()
        self.efi_line(d)["options"] = "umask=0077,nofail"
        _, lines, _, _ = self.heal(d)
        self.assertIn(["otheresp", "/boot/efi", "UUID=BC00-0001", "no", "/boot/efi2"], lines)

        # A slash at the end of the path, in fstab: the same.
        d = dump()
        [e for e in d["storage"]["fstab"] if e["file"] == "/boot/efi2"][0]["file"] = "/boot/efi2/"
        self.efi_line(d)["file"] = "/boot/efi/"
        _, lines, _, _ = self.heal(d)
        self.assertIn(["otheresp", "/boot/efi", "UUID=BC00-0001", "yes", "/boot/efi2"], lines)
        # That ESP another system's, on a disk with no member: it isn't this one's to start from.
        d = dump()
        d["storage"]["disks"].append({"name": "vdx", "partitions": [
            {"name": "vdx1", "content": {"type": "vfat", "uuid": "BC00-0009"}}]})
        line = [e for e in d["storage"]["fstab"] if e["file"] == "/boot/efi2"][0]
        line.update(resolves_to="vdx1", spec="UUID=BC00-0009")
        d["boot"]["esps"] = [{"device": "vdx1", "mounted_at": "/boot/efi2",
                              "contents": {"files": [{"path": "EFI/fedora/shimx64.efi"}]}}]
        _, lines, _, _ = self.heal(d)
        self.assertIn(["lostesp", "/boot/efi", "UUID=BC00-0001", "yes", self.NOCOPY], lines)

    def test_degraded_a_copy_before_another_mounted_esp(self):
        # vdb's ESP at /boot/efi2, vdc's and vdd's copies unmounted: a copy takes the UUID.
        def dump():
            d = self.without(self.stick_dump(), "vda")
            s = d["storage"]
            s["fstab"].append({"spec": "UUID=BC00-0002", "file": "/boot/efi2", "type": "vfat", "options": "nofail",
                               "resolves_to": "vdb1"})
            for b in s["backup_sources"]:
                if b["device"] == "vdb1":
                    b["path"] = "/boot/efi2"
            d["boot"]["esps"] = [{"device": "vdb1", "mounted_at": "/boot/efi2"}]
            return d
        _, lines, _, dg = self.heal(dump())
        self.assertEqual([x for x in lines if x[0].endswith("esp")], [["esp", "vdc1", "vdc", "BC00-0001"]])
        self.assertIn("BC00-0002", json.dumps(dg["storage"]["disks"]), "vdb's keeps its own")
        # A line with no UUID for a copy to take: GRUB goes on /boot/efi2.
        d = dump()
        self.efi_line(d)["spec"] = "LABEL=EFI"
        _, lines, _, _ = self.heal(d)
        self.assertIn(["otheresp", "/boot/efi", "LABEL=EFI", "yes", "/boot/efi2"], lines)

    def test_degraded_esp_at_other_paths(self):
        for at in ("/efi", "/boot", "/boot/EFI"):
            with self.subTest(at=at):
                # No ESP left, whatever the loader; with copies, only fstab's /boot/efi has one take its place.
                d = self.without(self.stick_dump(), "vda")
                self.efi_line(d)["file"] = at
                _, lines, _, dg = self.heal(copy.deepcopy(d))
                self.assertEqual([x[:2] for x in lines if x[0].endswith("esp")], [["noesp", at]])
                self.assertEqual(dg, d)
                d["storage"]["backup_sources"] = []
                _, lines, _, _ = self.heal(d)
                self.assertIn(["lostesp", at, "/dev/disk/by-uuid/BC00-0001", "yes", self.NOCOPY], lines)
        # No line for one (gpt-auto): an ESP is left, or none.
        d = self.without(self.stick_dump(), "vda")
        d["storage"]["fstab"] = [e for e in d["storage"]["fstab"] if e["file"] != "/boot/efi"]
        self.assertFalse([x for x in self.heal(copy.deepcopy(d))[1] if x[0].endswith("esp")])
        for k in d["storage"]["disks"]:
            k["partitions"] = k["partitions"][1:]
        self.assertIn(["lostesp", "-", "-", "no", "the backup has no EFI partition from another disk"], self.heal(d)[1])

    ESPWORDS = ("esp", "otheresp", "noesp", "lostesp", "noloader", "biosboot")

    def said(self, d):
        return [x for x in self.heal(d)[1] if x[0] in self.ESPWORDS]

    MS = ["EFI/Microsoft/Boot/bootmgfw.efi", {"path": "EFI/Boot/bootx64.efi", "same_as": "EFI/Microsoft/Boot/bootmgfw.efi"}]
    NONE = ["noloader", "the backup's EFI partition vdb1 holds no boot loader of this system's"]
    TAKEN = ["esp", "vdb1", "vdb", "BC00-0001"]

    def test_degraded_the_copy_holds_no_loader(self):
        # The copies of a RAID without vda, by what they hold: one without this system's loader
        # only does when load's plan installs one (noloader).
        for osid, files, want in (
                ("fedora", [], [self.TAKEN, self.NONE]),
                ("fedora", ["EFI/fedora/grub.cfg"], [self.TAKEN, self.NONE]),
                ("fedora", self.MS, [self.TAKEN, self.NONE]),
                ("fedora", ["EFI/Microsoft/Boot/bootmgfw.efi", "EFI/Boot/bootx64.efi"], [self.TAKEN, self.NONE]),
                ("fedora", self.MS + ["EFI/fedora/shimx64.efi"], [self.TAKEN]),
                ("fedora", ["EFI/fedora/shimx64.efi"], [self.TAKEN]),
                ("fedora", ["EFI/BOOT/BOOTX64.EFI"], [self.TAKEN]),
                ("nobara", ["EFI/fedora/shimx64.efi", "EFI/BOOT/BOOTX64.EFI"], [self.TAKEN]),
                ("ubuntu", [], [self.TAKEN, self.NONE])):
            with self.subTest(osid=osid, files=files):
                d = self.without(self.stick_dump(), "vda")
                d["os"]["id"] = osid
                d["boot"]["efi"]["entries"] = []
                self.esp_files(d, vdb1=files, vdc1=files, vdd1=files)
                self.assertEqual(self.said(d), want)
        # Not in boot.esps at all: nothing says it holds one.
        d = self.without(self.stick_dump(), "vda")
        d["boot"]["esps"] = []
        self.assertEqual(self.said(d), [self.TAKEN, self.NONE])
        # A loader whose directory says no system: ZFSBootMenu's.
        d = self.esp_files(self.without(self.stick_dump(), "vda"), vdb1=["EFI/ZBM/VMLINUZ.EFI"], vdc1=[], vdd1=[])
        d["boot"]["efi"]["entries"] = []
        d["boot"]["loader"]["name"] = "zfsbootmenu"
        d["storage"]["backup_sources"] = [b for b in d["storage"]["backup_sources"] if b["device"][:3] not in ("vdc", "vdd")]
        self.assertEqual(self.said(copy.deepcopy(d)), [self.TAKEN])
        d["boot"]["loader"]["name"] = "grub"
        self.assertEqual(self.said(d), [self.TAKEN, self.NONE])
        # Of copies alike, the one that holds a loader.
        d = self.esp_files(self.without(self.stick_dump(), "vda"), vdb1=[], vdc1=["EFI/BOOT/BOOTX64.EFI"])
        d["storage"]["backup_sources"] = [b for b in d["storage"]["backup_sources"] if b["device"] != "vdd1"]
        self.assertEqual(self.said(d), [["esp", "vdc1", "vdc", "BC00-0001"]])
        # A LABEL= line, whose place none can take: with no loader on any, the system's is lost.
        d = self.esp_files(self.without(self.stick_dump(), "vda"), vdb1=[], vdc1=[], vdd1=self.MS)
        self.efi_line(d)["spec"] = "LABEL=EFI"
        self.assertEqual(self.said(d), [["lostesp", "/boot/efi", "LABEL=EFI", "yes",
                                         "the backup's EFI partitions vdb1, vdc1, vdd1 hold no boot loader of this system's"]])

    def test_degraded_the_other_esp_holds_no_loader(self):
        other = ["otheresp", "/boot/efi", "UUID=BC00-0001", "yes", "/boot/efi2"]
        for files, want in ((["EFI/debian/shimx64.efi"], [other]), (["EFI/BOOT/BOOTX64.EFI"], [other]),
                            ([], [other, self.NONE]), (self.MS, [other, self.NONE])):
            with self.subTest(files=files):
                d = drop_disk(corpus("debian13-stack"), "vda")
                d["boot"]["esps"] = [e for e in d["boot"]["esps"] if e["device"] != "vda1"]
                self.assertEqual(self.said(self.esp_files(d, vdb1=files)), want)
        # A copy that takes the UUID and holds none does when the other ESP has one.
        d = self.without(self.stick_dump(), "vda")
        d["storage"]["fstab"].append({"spec": "UUID=BC00-0002", "file": "/boot/efi2", "type": "vfat", "options": "nofail",
                                      "resolves_to": "vdb1"})
        d["storage"]["backup_sources"] = [b for b in d["storage"]["backup_sources"] if b["device"] != "vdb1"]
        d["boot"]["esps"][0]["mounted_at"] = "/boot/efi2"
        self.esp_files(d, vdc1=[], vdd1=[])
        self.assertEqual(self.said(copy.deepcopy(d)), [["esp", "vdc1", "vdc", "BC00-0001"]])
        self.esp_files(d, vdb1=[])
        self.assertEqual([x[0] for x in self.said(d)], ["esp", "noloader"])

    def test_degraded_no_line_names_an_esp(self):
        def dump(**files):
            d = self.esp_files(self.without(self.stick_dump(), "vda"), **files)
            d["storage"]["fstab"] = [e for e in d["storage"]["fstab"] if e["file"] != "/boot/efi"]
            return d
        self.assertEqual(self.said(dump()), [])
        self.assertEqual(self.said(dump(vdb1=[], vdc1=self.MS)), [], "vdd1 has one")
        self.assertEqual(self.said(dump(vdb1=[], vdc1=self.MS, vdd1=[])), [
            ["noloader", "the backup's EFI partitions vdb1, vdc1, vdd1 hold no boot loader of this system's"]])
        # vfat that the dump read as no ESP isn't one.
        d = dump()
        d["boot"]["esps"] = []
        self.assertEqual(self.said(d), [["lostesp", "-", "-", "no", "the backup has no EFI partition from another disk"]])
        # The ESP of another disk: this system's only if / is there, or its loader is.
        d = dump()
        for k in [k for k in d["storage"]["disks"] if k["name"] == "vdb"]:
            x = json.loads(json.dumps(k).replace("vdb", "vdx"))
            x["partitions"] = x["partitions"][:1] + [{"name": "vdx2", "content": {"type": "ext4"}}]
            d["storage"]["disks"].append(x)
        d["boot"]["esps"] = [{"device": "vdx1", "mounted_at": "/run/bko-esp/x",
                              "contents": {"files": [{"path": "EFI/arch/x.efi"}, {"path": "EFI/BOOT/BOOTX64.EFI"}]}}]
        self.assertEqual(self.said(copy.deepcopy(d)), [["lostesp", "-", "-", "no",
                                                        "the other EFI partitions in the backup (vdx1) don't look like this system's"]])
        own = self.esp_files(copy.deepcopy(d), vdx1=["EFI/ubuntu/shimx64.efi"])
        self.assertEqual(self.said(own), [])
        # / on it, and the degraded array only data: nothing is missing.
        for e in d["storage"]["fstab"]:
            if e["file"] in ("/", "/boot"):
                e["resolves_to"] = "vdx2"
        d["storage"]["backup_sources"] = [{"path": "/", "fstype": "ext4", "device": "vdx2"}]
        self.assertEqual(self.said(d), [])

    def test_degraded_proxmox_keeps_its_esp(self):
        d = drop_disk(corpus("proxmox9-mirror"), "vda")
        d["boot"]["esps"] = [e for e in d["boot"]["esps"] if e["device"] != "vda2"]
        self.assertEqual(self.said(copy.deepcopy(d)), [])
        # An empty one: proxmox-boot-tool init fills it (esp-installs).
        self.assertEqual([x[0] for x in self.said(self.esp_files(d, vdb2=[]))], ["noloader"])

    def read_as_uefi(self, d):
        """D, a BIOS system's dump without the disk GRUB was on, as bko-holt dump makes it on a
        stick started by UEFI (efi.rs machine_is_uefi, boot.rs detect_loader_on): both of its
        firmware words come from the stick, and no BIOS package is the loader's."""
        d["boot"]["loader"] = {"name": "grub" if "grub-pc" in d["boot"]["packages"] else "unknown", "firmware": "uefi",
                               "via_shim": False, "package": None, "evidence": []}
        d["firmware"] = {"mode": "uefi", "secure_boot": False}
        d["boot"]["esps"] = []
        for k in d["storage"]["disks"]:
            k["boot_code"] = {"kind": "none"}
        return d

    def test_degraded_bios_system_read_as_uefi(self):
        d = drop_disk(corpus("ubuntu26-zfsmirror"), "vda")
        self.assertEqual(self.said(copy.deepcopy(d)), [], "as a BIOS stick dumps it")
        self.assertEqual(self.said(self.read_as_uefi(d)), [["biosboot", "its GRUB is grub-pc"]])
        d = self.read_as_uefi(drop_disk(corpus("rocky10-raid5"), "vda"))
        self.assertEqual(self.said(copy.deepcopy(d)), [["biosboot", "its GRUB is grub2-pc"]])
        # Only a BIOS boot partition says it.
        d["boot"]["packages"] = {"grub2-pc": "1", "grub2-efi-x64": "1"}
        lost = ["lostesp", "-", "-", "no", "the backup has no EFI partition from another disk"]
        self.assertEqual(self.said(copy.deepcopy(d)), [lost])
        part = d["storage"]["disks"][0]["partitions"][0]
        part["type"] = "21686148-6449-6e6f-744e-656564454649"
        self.assertEqual(self.said(copy.deepcopy(d)), [["biosboot", f"{part['name']} is a BIOS boot partition"]])
        # With an EFI partition, or an fstab line for one, it isn't BIOS for certain.
        e = copy.deepcopy(d)
        e["storage"]["disks"][0]["partitions"][1]["type"] = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"
        self.assertEqual(self.said(e), [lost])
        d["storage"]["fstab"].append({"spec": "UUID=BC00-0001", "file": "/boot/efi", "type": "vfat", "options": "", "resolves_to": None})
        self.assertEqual([x[0] for x in self.said(d)], ["lostesp"])

    def test_esp_installs(self):
        # load's own plans: who has a loader installed on the ESP, and whose comes back as files.
        for want, guests in (("yes", "ubuntu26-raid ubuntu26-uefi debian13-stack endeavouros chimera-uefi proxmox9-mirror "
                                     "truenas25 mageia10"),
                             ("no", "fedora44-raid fedora44-uefi leap16 cachyos-zfs omarchy pikaos4 void-zbm gnomeos51 solus49 "
                                    "ubuntu26-zfsmirror rocky10-raid5")):
            for g in guests.split():
                r = stacks("esp-installs", CORPUS / g / "plan.txt")
                self.assertEqual((r.returncode, r.stdout), (0, want + "\n"), g + r.stderr)
        self.assertEqual(stacks("esp-installs", self.t / "none").returncode, 1)

    def mint(self):
        """The RAID's dump as Mint's: the ESP copies' loader is in EFI/ubuntu."""
        d = self.without(self.stick_dump(), "vda")
        d["os"]["id"] = "linuxmint"
        d["boot"]["esps"] = [{"device": f"{k}1", "mounted_at": f"/run/bko-esp/{k}1",
                              "contents": {"files": [{"path": "EFI/ubuntu/shimx64.efi"}]}} for k in ("vdb", "vdc", "vdd")]
        for e in d["boot"]["efi"]["entries"]:
            if (e.get("partition") or {}).get("device"):
                e["partition"]["device"] = None
        return d

    def test_degraded_members_over_luks_and_lvm(self):
        # The array on LVs in LUKS volumes: its members' disks are found all the same.
        d = self.mint()
        d["boot"]["efi"]["entries"] = []
        s = d["storage"]
        for i, k in enumerate(("vdb", "vdc", "vdd")):
            s["dm_devices"] += [{"name": f"dm-{20 + i}", "slaves": [f"dm-{30 + i}"], "dm": {"dm_name": f"vg-{k}"}},
                                {"name": f"dm-{30 + i}", "slaves": [f"{k}2"], "dm": {"dm_name": f"{k}2_crypt"}}]
            for m in s["md_arrays"][0]["md"]["members"]:
                if m["device"] == f"{k}2":
                    m["device"] = f"dm-{20 + i}"
        _, lines, _, _ = self.heal(d)
        self.assertIn(["esp", "vdb1", "vdb", "BC00-0001"], lines)

        # dm devices the dump doesn't describe: the array's slaves lead to the disks.
        d = self.mint()
        for i, m in enumerate(d["storage"]["md_arrays"][0]["md"]["members"]):
            m["device"] = f"dm-9{i}"
        for e in d["boot"]["efi"]["entries"]:
            if e.get("file"):
                e["partition"]["device"] = "vda1"       # the missing disk's, by name
        _, lines, _, _ = self.heal(d)
        self.assertIn(["esp", "vdb1", "vdb", "BC00-0001"], lines)

    def test_degraded_pool_over_luks(self):
        d = drop_disk(corpus("ubuntu26-zfsmirror"), "vdb")
        d["boot"]["loader"]["firmware"] = "uefi"
        s = d["storage"]
        s["md_arrays"] = []
        s.setdefault("dm_devices", []).append({"name": "dm-9", "slaves": ["vda3"], "dm": {"dm_name": "zcrypt"}})
        s["fstab"] = [{"spec": "UUID=BC00-0001", "file": "/boot/efi", "type": "vfat", "options": "", "resolves_to": None}]
        p = [k for k in s["disks"] if k["name"] == "vda"][0]["partitions"][0]
        p["content"] = {"type": "vfat", "uuid": "BC00-0002"}
        s["backup_sources"] = [{"path": "/run/bko-esp/x", "fstype": "vfat", "device": p["name"]}]
        mirror = s["zfs"]["tools"]["imported_pools"][0]["vdevs"]["vdevs"]["rpool"]["vdevs"]["mirror-0"]["vdevs"]
        [v for v in mirror.values() if v["path"] == "/dev/vda3"][0]["path"] = "/dev/mapper/zcrypt"
        _, lines, _, _ = self.heal(d)
        self.assertIn(["esp", p["name"], "vda", "BC00-0001"], lines)

    def test_degraded_the_boot_entries_name_the_loader(self):
        # The only copy on a disk with no member (the array's disks have none): Mint's is
        # known by the missing disk's boot entry, EFI/ubuntu.
        def dump():
            d = self.mint()
            s = d["storage"]
            s["md_arrays"][0]["md"]["members"] = [m for m in s["md_arrays"][0]["md"]["members"] if m["device"] != "vdd2"]
            s["md_arrays"][0]["slaves"].remove("vdd2")
            s["backup_sources"] = [b for b in s["backup_sources"] if b["device"] == "vdd1"]
            return d
        _, lines, _, _ = self.heal(dump())
        self.assertIn(["esp", "vdd1", "vdd", "BC00-0001"], lines)
        # An entry that names it on that other disk is another system's; so may be one of two.
        entry = [e for e in dump()["boot"]["efi"]["entries"] if e.get("file")][0]
        for more in (dict(entry, partition={"device": "vdd1"}), dict(entry, file="\\EFI\\fedora\\shimx64.efi")):
            d = dump()
            d["boot"]["efi"]["entries"].append(more)
            _, lines, _, _ = self.heal(d)
            self.assertEqual([x[0] for x in lines if x[0].endswith("esp")], ["lostesp"])

    def test_degraded_type_auto_and_two_lines(self):
        d = self.without(self.stick_dump(), "vda")
        self.efi_line(d)["type"] = "auto"
        _, lines, _, _ = self.heal(d)
        self.assertIn(["esp", "vdb1", "vdb", "BC00-0001"], lines)
        # Two lines for /boot/efi: nothing when either resolves.
        for resolves, want in (("vdc1", []), (None, [["esp", "vdb1", "vdb", "BC00-0001"]])):
            d = self.without(self.stick_dump(), "vda")
            d["storage"]["fstab"].append(dict(self.efi_line(d), spec="UUID=BC00-0009", resolves_to=resolves))
            was = copy.deepcopy(d)
            _, lines, _, dg = self.heal(d)
            self.assertEqual([x for x in lines if x[0].endswith("esp")], want)
            self.assertEqual(dg == was, not want)

    def test_degraded_which_copy(self):
        def stray(d, **esp):
            # Another system's disk, first in the layout, its ESP in the backup too.
            k = copy.deepcopy([x for x in d["storage"]["disks"] if x["name"] == "vdb"][0])
            text = json.dumps(k).replace("vdb", "vda").replace("BC00-0002", "BC00-0007")
            k = json.loads(text)
            k["partitions"] = k["partitions"][:1]
            d["storage"]["disks"].insert(0, k)
            d["storage"]["backup_sources"].append({"path": "/run/bko-esp/x", "fstype": "vfat", "device": "vda1"})
            d["boot"]["esps"] = [{"device": dev, "mounted_at": f"/run/bko-esp/{dev}",
                                  "contents": {"files": [{"path": p}]}} for dev, p in esp.items()]
            return d
        base = lambda: self.without(self.stick_dump(), "vda")
        # Never the stray one: the first on a disk of the array.
        _, lines, _, _ = self.heal(stray(base(), vda1="EFI/fedora/shimx64.efi"))
        self.assertIn(["esp", "vdb1", "vdb", "BC00-0001"], lines)
        # The array's disk with the system's loader before one without.
        _, lines, _, _ = self.heal(stray(base(), vdb1="EFI/BOOT/BOOTX64.EFI", vdc1="EFI/ubuntu/shimx64.efi"))
        self.assertIn(["esp", "vdc1", "vdc", "BC00-0001"], lines)
        # Another system's alone on a member's disk, after one with nothing to tell.
        _, lines, _, _ = self.heal(stray(base(), vdb1="EFI/fedora/shimx64.efi", vdc1="EFI/BOOT/BOOTX64.EFI"))
        self.assertIn(["esp", "vdc1", "vdc", "BC00-0001"], lines)
        # The stray one alone: nothing to take it, and the layout as it was.
        d = stray(base(), vda1="EFI/fedora/shimx64.efi")
        d["storage"]["backup_sources"] = [b for b in d["storage"]["backup_sources"] if b["device"] in ("dm-0", "vda1")]
        was = copy.deepcopy(d)
        _, lines, _, dg = self.heal(d)
        self.assertIn(["lostesp", "/boot/efi", "/dev/disk/by-uuid/BC00-0001", "yes",
                       "the other EFI partitions in the backup (vda1) don't look like this system's"], lines)
        self.assertEqual(dg, was)

    def test_esp_unmounted(self):
        t = "/mnt/bko-target"
        grub = f"chroot {t} grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram\n"
        m = f"mount -t vfat -o umask=0077 /dev/sdq1 {t}/boot/efi"
        for plan, want in ((grub, "/boot/efi\n"), (f"{m}\n{grub}", ""), (f"{m}2\n{grub}", "/boot/efi\n"),
                           (f"# {m}\n{grub}", "/boot/efi\n"), (f"sh -c 'mountpoint -q {t}/boot/efi || {m}'\n{grub}", ""),
                           (f"{m}2\n" + grub.replace("/boot/efi", "/boot/efi2"), ""),
                           (f"chroot {t} grub2-mkconfig -o /boot/grub2/grub.cfg\n", ""),
                           (f"chroot {t} bootctl install --no-variables\n", "/boot/efi\n"),
                           (f"mount -t ext4 -o rw /dev/sdq2 {t}/boot\nchroot {t} bootctl install --no-variables\n", "/boot/efi\n"),
                           (f"mount -t ext4 -o rw /dev/sdq2 {t}/boot\nmount -t auto /dev/sdq1 {t}/efi/\n"
                            f"chroot {t} bootctl install --no-variables\n", ""),
                           (m.replace("vfat", "ext4") + "\n" + grub, "/boot/efi\n"),
                           (f"mount -t vfat /dev/sdq1 {t}/boot\nchroot {t} bootctl install --no-variables\n", "")):
            with self.subTest(plan=plan):
                (self.t / "plan.txt").write_text(plan)
                r = stacks("esp-unmounted", self.t / "plan.txt", t)
                self.assertEqual((r.returncode, r.stdout), (0, want), r.stderr)
        # Every corpus plan that installs a boot loader mounts its ESP.
        for p in sorted(CORPUS.glob("*/plan.txt")):
            r = stacks("esp-unmounted", p, t)
            self.assertEqual((r.returncode, r.stdout), (0, ""), p.parent.name)

    def test_zfs_mirror_and_md_share_the_added_disk(self):
        r, lines, h, dg = self.heal(drop_disk(corpus("ubuntu26-zfsmirror"), "vdb"))
        self.assertEqual(r.returncode, 0, r.stderr)
        kinds = sorted((x[1], x[2], x[3], x[4], x[5], x[6]) for x in lines if x[0] == "group")
        self.assertEqual(kinds, [("md", "md0", "1", "2", "yes", "yes"), ("zfs", "rpool", "1", "2", "yes", "yes")])
        disks = [x for x in lines if x[0] == "disk"]
        self.assertEqual(len(disks), 1, "one disk for the pool's leaf and the array's member")
        self.assertEqual(disks[0][1], "vdb", "named after the missing leaf's path")
        new = [k for k in h["storage"]["disks"] if k["name"] == "vdb"][0]
        types = [(p["name"], (p.get("content") or {}).get("type")) for p in new["partitions"]]
        self.assertEqual(types, [("vdb1", "linux_raid_member"), ("vdb2", "swap"), ("vdb3", "zfs_member")])
        mirror = h["storage"]["zfs"]["tools"]["imported_pools"][0]["vdevs"]["vdevs"]["rpool"]["vdevs"]["mirror-0"]["vdevs"]
        self.assertEqual(sorted(v["path"] for v in mirror.values()), ["/dev/vda3", "/dev/vdb3"])
        self.assertTrue(all(v["state"] == "ONLINE" for v in mirror.values()))
        # Degraded: a mirror of one can't be made: its leaf alone.
        root = dg["storage"]["zfs"]["tools"]["imported_pools"][0]["vdevs"]["vdevs"]["rpool"]["vdevs"]
        self.assertEqual(list(root), ["/dev/vda3"])
        self.assertEqual(root["/dev/vda3"]["vdev_type"], "disk")

    def test_zfsmirror_drop1_on_nvme_keeps_a_bios_grub_boot_set(self):
        # Q41 ubuntu26-zfsmirror drop1 as the stick dumps it: the guest's vda
        # is nvme0n1 there, debconf still says "/dev/vda, /dev/vdb".  The
        # added disk is named after the missing leaf (/dev/vdb3) and keeps
        # the template's MBR boot code (GRUB 2), so bko-holt load's boot
        # stage, finding /dev/vda stale, puts GRUB on both disks.
        d = drop_disk(corpus("ubuntu26-zfsmirror"), "vdb")
        debconf = d["boot"]["grub"]["debconf"]["grub-pc/install_devices"]
        self.assertEqual(debconf, "/dev/vda, /dev/vdb")
        text = json.dumps(d)
        text = re.sub(r"\bvda(\d)", r"nvme0n1p\1", text)
        text = re.sub(r"\bvda\b", "nvme0n1", text)
        d = json.loads(text)
        d["boot"]["grub"]["debconf"]["grub-pc/install_devices"] = debconf
        r, lines, h, _ = self.heal(d)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([x[1] for x in lines if x[0] == "disk"], ["vdb"])
        kinds = {k["name"]: (k.get("boot_code") or {}).get("kind") for k in h["storage"]["disks"]}
        self.assertEqual((kinds["nvme0n1"], kinds["vdb"]), ("grub2", "grub2"))
        self.assertEqual(h["boot"]["grub"]["debconf"]["grub-pc/install_devices"], "/dev/vda, /dev/vdb")
        names = {k["name"] for k in h["storage"]["disks"]}
        self.assertNotIn("vda", names, "debconf's /dev/vda names nothing of the healed layout (stale)")

    def test_source_doc_words(self):
        doc = {"degraded": [{"kind": "zfs", "name": "rpool", "health": "DEGRADED", "vdevs": []}]}
        r, lines, _, _ = self.heal(drop_disk(corpus("ubuntu26-zfsmirror"), "vdb"), doc)
        self.assertIn("the ZFS pool rpool was DEGRADED when the backup was made: 1 of its 2 disks",
                      [x[7] for x in lines if x[0] == "group"])

    def test_healthy_layout_is_left_alone(self):
        r, lines, h, _ = self.heal(corpus("ubuntu26-raid"))
        self.assertEqual((r.returncode, lines), (3, []))
        self.assertFalse((self.t / "h.json").exists())

    def test_nvme_names(self):
        d = drop_disk(corpus("ubuntu26-raid"), "vdb")
        text = json.dumps(d)
        for old, new in (("vda", "nvme0n1"), ("vdc", "nvme1n1"), ("vdd", "nvme2n1")):
            text = re.sub(rf"\b{old}(\d)", rf"{new}p\1", text)
            text = re.sub(rf"\b{old}\b", new, text)
        r, lines, h, _ = self.heal(json.loads(text))
        self.assertEqual(r.returncode, 0, r.stderr)
        disk = [x for x in lines if x[0] == "disk"][0]
        self.assertEqual(disk[1], "nvme3n1")
        new = [k for k in h["storage"]["disks"] if k["name"] == "nvme3n1"][0]
        self.assertEqual([p["name"] for p in new["partitions"]], ["nvme3n1p1", "nvme3n1p2"])

    def test_raidz_cant_be_built_degraded(self):
        d = drop_disk(corpus("ubuntu26-zfsmirror"), "vdb")
        m = d["storage"]["zfs"]["tools"]["imported_pools"][0]["vdevs"]["vdevs"]["rpool"]["vdevs"]
        m["raidz1-0"] = dict(m.pop("mirror-0"), vdev_type="raidz", name="raidz1-0")
        r, lines, _, _ = self.heal(d)
        z = [x for x in lines if x[0] == "group" and x[1] == "zfs"][0]
        self.assertEqual((z[5], z[6]), ("yes", "no"))

    def test_every_corpus_layout_is_whole(self):
        """No healthy dump reads as degraded (FreeBSD's GELI leaves, ada0p3.eli, name no
        device of the dump, but are ONLINE)."""
        for src in sorted(CORPUS.glob("*/src.json")):
            r = stacks("heal", src, "-", self.t / "h.json", self.t / "d.json")
            self.assertEqual((r.returncode, r.stdout), (3, ""), f"{src.parent.name}: {r.stderr[-300:]}")

    def test_unreadable_layout(self):
        (self.t / "in.json").write_text("{")
        r = stacks("heal", self.t / "in.json", "-", self.t / "h.json", self.t / "d.json")
        self.assertEqual(r.returncode, 1)


class KeysTokens(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bko-s5-keys-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def test_keys_lines(self):
        plan = {"keys": [
            {"group": "cryptroot", "kind": "luks_kept_header", "names": ["cryptroot", "vda3"], "devices": ["vda3"],
             "holds": ["/", "/home"], "unlock": "old_passphrase", "given": False, "min_bytes": 1, "max_bytes": 512},
            {"group": "rpool", "kind": "zfs", "names": ["rpool"], "devices": ["vdb3"], "holds": [],
             "unlock": "passphrase", "given": True, "min_bytes": 8, "max_bytes": 512}]}
        layout = {"storage": {"luks_headers": [{"device": "vda3", "file": "luks2-header-u1.img"}]}}
        (self.t / "p.json").write_text(json.dumps(plan))
        (self.t / "l.json").write_text(json.dumps(layout))
        r = stacks("keys", self.t / "p.json", self.t / "l.json", "/run/x/hdrs")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([ln.split("\t") for ln in r.stdout.splitlines()], [
            ["cryptroot", "luks_kept_header", "old_passphrase", "no", "1", "512", "cryptroot vda3", "vda3", "/,/home",
             "/run/x/hdrs/luks2-header-u1.img"],
            ["rpool", "zfs", "passphrase", "yes", "8", "512", "rpool", "vdb3", "-", "-"]])

    def test_tokens(self):
        plan = {"tokens": [{"container": "cryptsrv", "kind": "systemd-fido2"}]}
        layout = {"storage": {
            "luks_headers": [{"device": "vda3", "file": "h.img", "label": None}],
            "disks": [{"name": "vda", "partitions": [{"name": "vda3", "content": {
                "type": "crypto_LUKS", "tokens": [{"type": "systemd-tpm2"}, {"type": "systemd-recovery"}]}}]}],
            "dm_devices": [{"name": "dm-0", "slaves": ["vda3"], "dm": {"target": "crypt", "dm_name": "cryptroot"}}]}}
        (self.t / "p.json").write_text(json.dumps(plan))
        (self.t / "l.json").write_text(json.dumps(layout))
        r = stacks("tokens", self.t / "p.json", self.t / "l.json")
        self.assertEqual(r.stdout.splitlines(), ["cryptsrv\tsystemd-fido2\tno", "cryptroot\tsystemd-tpm2\tyes"],
                         "a kept header's recovery key still works: not listed")

    def test_luks1_other_keyslots(self):
        # LUKS1 is made anew with one passphrase: its other keyslots are listed.
        layout = {"storage": {"disks": [{"name": "vda", "partitions": [
            {"name": "vda2", "content": {"type": "crypto_LUKS", "version": "1", "keyslots_active": 3}},
            {"name": "vda3", "content": {"type": "crypto_LUKS", "version": "1", "keyslots_active": 1}}]}],
            "dm_devices": [{"name": "dm-0", "slaves": ["vda2"], "dm": {"target": "crypt", "dm_name": "cryptold"}}]}}
        (self.t / "p.json").write_text(json.dumps({}))
        (self.t / "l.json").write_text(json.dumps(layout))
        r = stacks("tokens", self.t / "p.json", self.t / "l.json")
        self.assertEqual(r.stdout.splitlines(), ["cryptold\tluks1-keyslots:2\tno"])

    @unittest.skipUnless((CORPUS / "ubuntu26-luks" / "src.json").exists(), "needs the holt corpus")
    def test_needs_keys(self):
        for guest, want in (("ubuntu26-luks", 0), ("ubuntu26-raid", 1), ("void-zbm-enc", 0), ("rocky10-lvm", 1)):
            r = stacks("needs-keys", CORPUS / guest / "src.json")
            self.assertEqual(r.returncode, want, guest)


FAKE_CRYPTSETUP = r"""#!/bin/bash
# open --test-passphrase --key-file FILE HEADER: 0 when FILE's bytes are HEADER.pass's, else 2.
echo "$*" >>"$FAKE_T/calls"
[ "$1 $2 $3" = "open --test-passphrase --key-file" ] || exit 1
cmp -s "$4" "$5.pass" && exit 0
exit 2
"""


@unittest.skipUnless(BASH, "needs bash")
class Ask(unittest.TestCase):
    """bko-stick-restore's key questions, its functions alone with bko-stick-lib's
    keyboard_note, a say that logs, and a die that exits."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-s5-ask-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "work").mkdir(mode=0o700)
        exe(t / "bin" / "cryptsetup", FAKE_CRYPTSETUP)
        os.environ["FAKE_T"] = str(t)
        text = SCRIPT.read_text()
        self.funcs = "".join(function(text, n) for n in (
            "key_test", "new_keyfile", "key_note", "key_bytes", "key_old", "key_given", "key_new", "ask_keys",
            "token_words", "snap_text"))
        for h in ("h1", "h2"):
            (t / f"{h}.img").write_text("header")
            (t / f"{h}.img.pass").write_text(OLD)

    def run_bash(self, snippet, stdin=""):
        t = self.t
        script = f"""set -uo pipefail
export LC_ALL=C PATH={t}/bin:$PATH
. {LIB}
WORK={t}/work LOG={t}/work/run.log STACKSPY={STACKS} NK=0 NOTED=no HDRS={t}
TYPED=() PPF=() KEYS=() KEYSAID=() LOAD=(bko-holt load)
say() {{ printf '%s\\n' "$*" >>"$LOG"; }}
die() {{ echo "DIED: $*"; exit 1; }}
hsize() {{ echo "$1 B"; }}
{self.funcs}
{snippet}
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def secrets_absent(self, r):
        calls = (self.t / "calls").read_text() if (self.t / "calls").exists() else ""
        log = (self.t / "work" / "run.log").read_text() if (self.t / "work" / "run.log").exists() else ""
        for text in (calls, log, r.stdout, r.stderr):
            for s in (OLD, NEW, "wrong one"):
                self.assertNotIn(s, text)

    def keyfiles(self):
        d = self.t / "work" / "keys"
        return {p.name: (p.read_text(), oct(p.stat().st_mode & 0o777)) for p in sorted(d.iterdir())} if d.exists() else {}

    def test_old_wrong_then_right_then_reused(self):
        r = self.run_bash(f'key_old cryptroot cryptroot {self.t}/h1.img; echo "K1=$KEYFILE"; '
                          f'key_old other other {self.t}/h2.img; echo "K2=$KEYFILE"', f"wrong one\n{OLD}\n")
        self.assertIn(f"K1={self.t}/work/keys/key-2", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"K2={self.t}/work/keys/key-2", r.stdout, "the second header opens with the one typed: no question")
        self.assertEqual(self.keyfiles(), {"key-2": (OLD, "0o600")}, "the wrong one's file removed; no final newline")
        self.assertIn("that passphrase doesn't open cryptroot's kept LUKS2 header (try 1 of 3)",
                      (self.t / "work" / "run.log").read_text())
        self.secrets_absent(r)

    def test_old_three_wrong(self):
        r = self.run_bash(f'key_old cryptroot cryptroot {self.t}/h1.img', "a\nb\nc\n" + OLD + "\n")
        self.assertIn("DIED: three passphrases were typed for cryptroot, and none opens its kept LUKS2 header", r.stdout)

    def test_old_passphrase_file_first(self):
        (self.t / "pp").write_text(OLD)
        r = self.run_bash(f'PPF=({self.t}/pp); key_old cryptroot cryptroot {self.t}/h1.img; echo "K=$KEYFILE"')
        self.assertIn(f"K={self.t}/pp", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.keyfiles(), {})

    def test_old_cryptsetup_cant_tell(self):
        exe(self.t / "bin" / "cryptsetup", "#!/bin/sh\nexit 4\n")
        r = self.run_bash(f'key_old cryptroot cryptroot {self.t}/h1.img', OLD + "\n")
        self.assertIn("DIED: can't check a passphrase against the kept LUKS2 header h1.img (cryptsetup exit 4)", r.stdout)

    def test_new_twice_mismatch_then_match_then_enter(self):
        r = self.run_bash('key_new root_crypt root_crypt luks 1 512; echo "K1=$KEYFILE"; '
                          'key_new rpool rpool zfs 8 512; echo "K2=$KEYFILE"', f"{NEW}\nother\n{NEW}\n{NEW}\n\n")
        self.assertIn(f"K1={self.t}/work/keys/key-1", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"K2={self.t}/work/keys/key-1", r.stdout, "Enter: the one typed last")
        self.assertEqual(self.keyfiles(), {"key-1": (NEW, "0o600")})
        self.assertIn("aren't the same (try 1 of 3)", (self.t / "work" / "run.log").read_text())
        self.secrets_absent(r)

    def test_new_too_short_for_zfs(self):
        r = self.run_bash('key_new rpool rpool zfs 8 512; echo "K=$KEYFILE"', "short\nlonger one\nlonger one\n")
        self.assertIn(f"K={self.t}/work/keys/key-1", r.stdout, r.stdout + r.stderr)
        self.assertIn("rpool's passphrase must be 8 to 512 characters (try 1 of 3)", (self.t / "work" / "run.log").read_text())

    def test_new_no_answer(self):
        r = self.run_bash('key_new rpool rpool zfs 8 512', "")
        self.assertIn("DIED: no passphrase was given for rpool; nothing was changed", r.stdout)

    def plan(self, keys):
        (self.t / "plan.json").write_text(json.dumps({"keys": keys}))
        (self.t / "layout.json").write_text(json.dumps({"storage": {"luks_headers": [
            {"device": "vda3", "file": "h1.img"}]}}))

    def test_ask_keys(self):
        self.plan([
            {"group": "cryptroot", "kind": "luks_kept_header", "names": ["cryptroot", "vda3"], "devices": ["vda3"],
             "holds": ["/"], "unlock": "old_passphrase", "given": False, "min_bytes": 1, "max_bytes": 512},
            {"group": "cryptswap", "kind": "luks", "names": ["cryptswap"], "devices": ["vdb1"], "holds": [],
             "unlock": "temporary", "given": False, "min_bytes": 1, "max_bytes": 512},
            {"group": "old1", "kind": "luks", "names": ["old1"], "devices": ["vdc1"], "holds": ["/srv"],
             "unlock": "passphrase", "given": False, "min_bytes": 1, "max_bytes": 512},
            {"group": "rpool", "kind": "zfs", "names": ["rpool"], "devices": ["vdd1"], "holds": [],
             "unlock": "passphrase", "given": True, "min_bytes": 8, "max_bytes": 512}])
        r = self.run_bash(f'LAYOUT={self.t}/layout.json; ask_keys {self.t}/plan.json; printf "%s\\n" "${{LOAD[@]}}"; '
                          'printf "SAID %s\\n" "${KEYSAID[@]}"', f"{OLD}\n\n")
        k = f"{self.t}/work/keys/key-1"
        # Each key file of ours is wiped by load's boot stage (--wipe-secret,
        # holt-json.md's open question 25).
        self.assertIn(f"--key-file\ncryptroot={k}\n--key-file\nvda3={k}\n--wipe-secret\n{k}\n"
                      f"--key-file\nold1={k}\n--wipe-secret\n{k}\n", r.stdout, r.stdout + r.stderr)
        self.assertNotIn("cryptswap=", r.stdout)
        self.assertNotIn("rpool=", r.stdout, "given: load has it already")
        self.assertIn("SAID cryptroot (it holds /): its kept LUKS2 header, opened with the passphrase it had (checked).", r.stdout)
        self.assertIn("SAID rpool: the key given with --key-file.", r.stdout)
        self.secrets_absent(r)

    def given_kept(self, keys_line):
        self.plan([{"group": "cryptroot", "kind": "luks_kept_header", "names": ["cryptroot", "vda3"],
                    "devices": ["vda3"], "holds": ["/"], "unlock": "old_passphrase", "given": True,
                    "min_bytes": 1, "max_bytes": 512}])
        return self.run_bash(f'{keys_line}; LAYOUT={self.t}/layout.json; ask_keys {self.t}/plan.json && echo ASKED; '
                             'printf "SAID %s\\n" "${KEYSAID[@]}"')

    def test_given_key_checked_against_the_kept_header(self):
        (self.t / "right").write_text(OLD)
        (self.t / "wrong").write_text("wrong one")
        r = self.given_kept(f"KEYS=(cryptroot={self.t}/right)")
        self.assertIn("ASKED", r.stdout, r.stdout + r.stderr)
        self.assertIn("SAID cryptroot (it holds /): its kept LUKS2 header, opened with the key given with --key-file (checked).",
                      r.stdout)
        self.assertIn(f"--key-file {self.t}/right {self.t}/h1.img", (self.t / "calls").read_text())
        r = self.given_kept(f"KEYS=(vda3={self.t}/wrong)")
        self.assertIn("DIED: cryptroot (it holds /): the key given with --key-file vda3=... doesn't open its kept "
                      "LUKS2 header", r.stdout)
        self.assertNotIn("ASKED", r.stdout)
        r = self.given_kept(f"KEYS=(other={self.t}/right)")
        self.assertIn("DIED: cryptroot (it holds /): bko-holt load says its key is given, but no --key-file names it",
                      r.stdout)
        self.secrets_absent(r)

    def test_ask_keys_fails_closed(self):
        for unlock, words in (("key_file_elsewhere", "DIED: k (it holds /data): the installed system opens it with a key file"),
                              ("something_new", "DIED: k (it holds /data): bko-holt load asks for a key in a way this script doesn't know")):
            self.plan([{"group": "k", "kind": "luks", "names": ["k"], "devices": ["vda1"], "holds": ["/data"],
                        "unlock": unlock, "given": False, "min_bytes": 1, "max_bytes": 512}])
            r = self.run_bash(f'LAYOUT={self.t}/layout.json; ask_keys {self.t}/plan.json')
            self.assertIn(words, r.stdout)

    def test_snap_text_marks(self):
        r = self.run_bash('snap_text 100 "bko-unchecked,degraded:md0,partial:3,excluded:/home"')
        self.assertEqual(r.stdout.strip(), "(100 B, degraded source: md0, PARTIAL: 3 path(s) not backed up whole, left out: /home)")

    def test_token_words_luks1(self):
        r = self.run_bash('token_words cryptold luks1-keyslots:2 no')
        self.assertEqual(r.stdout.strip(), "cryptold: made anew (LUKS1 keeps no header), with only the passphrase "
                         "given for it: its 2 other keyslot(s) (another passphrase, a key file, a clevis binding) are "
                         "gone: add them again on the restored system (cryptsetup luksAddKey, clevis luks bind).")

    def test_token_words(self):
        r = self.run_bash('token_words cryptroot systemd-tpm2 yes; token_words cryptsrv systemd-fido2 no')
        lines = r.stdout.splitlines()
        self.assertIn("cryptroot: its systemd-tpm2 enrolment came back with its kept header", lines[0])
        self.assertIn("--wipe-slot=tpm2", lines[0])
        self.assertIn("cryptsrv: made anew, so its systemd-fido2 enrolment is gone: enrol it again on the restored "
                      "system (systemd-cryptenroll --fido2-device=auto).", lines[1])


@unittest.skipUnless((CORPUS / "ubuntu26-zfsmirror" / "src.json").exists(), "needs the holt corpus")
class Layout(unittest.TestCase):
    """layout_info and matches: the backup's disks are the ones load maps, never a ZFS
    volume (Ubuntu's keystore zd0) or a RAM disk (holt's rawpart::unmapped_kind); the
    20261210 farm run's Q40/Q41 ubuntu26-zfsmirror matched no backup by serial and
    stopped with "no answer" over zd0 (no serial)."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-s5-layout-"))
        self.addCleanup(shutil.rmtree, t, True)
        text = SCRIPT.read_text()
        self.funcs = "".join(function(text, n) for n in ("layout_info", "matches"))

    def layout(self, d):
        p = self.t / "layout.json"
        p.write_text(json.dumps(d))
        return p

    def run_bash(self, snippet):
        script = f"""set -uo pipefail
export LC_ALL=C
INTERNAL=()
serial_disk() {{ case $1 in BKOS1D0) echo nvme0n1 ;; BKOS1D1) echo nvme1n1 ;; *) return 1 ;; esac; }}
{self.funcs}
{snippet}
"""
        exe(self.t / "s.sh", script)
        return subprocess.run([BASH, str(self.t / "s.sh")], capture_output=True, text=True, timeout=60)

    def zfsmirror(self):
        d = corpus("ubuntu26-zfsmirror")
        for k, ser in zip(d["storage"]["disks"], ("BKOS1D0", "BKOS1D1")):
            k["serial"] = ser
        return d

    def test_zvol_is_not_a_disk(self):
        r = self.run_bash(f'layout_info {self.layout(self.zfsmirror())} | tail -n +2 | cut -f1')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split(), ["vda", "vdb"])

    def test_zvol_keeps_the_match(self):
        r = self.run_bash(f'matches {self.layout(self.zfsmirror())} && echo MATCH')
        self.assertEqual(r.stdout.strip(), "MATCH", r.stderr)

    def test_ram_disk_is_not_a_disk(self):
        d = self.zfsmirror()
        d["storage"]["disks"].append({"name": "zram0", "kind": "ram", "size_bytes": 1 << 30,
                                      "links": [], "content": {"type": "swap", "version": "1"}})
        r = self.run_bash(f'layout_info {self.layout(d)} | tail -n +2 | cut -f1')
        self.assertEqual(r.stdout.split(), ["vda", "vdb"], r.stderr)

    def test_a_disk_with_no_serial_still_counts(self):
        d = self.zfsmirror()
        d["storage"]["disks"][1]["serial"] = None
        r = self.run_bash(f'matches {self.layout(d)} && echo MATCH || echo NO')
        self.assertEqual(r.stdout.strip(), "NO", r.stderr)


class Script(unittest.TestCase):
    """What bko-stick-restore does with a stacked backup, read off its text."""

    def setUp(self):
        self.t = SCRIPT.read_text()

    def test_order(self):
        t = self.t
        heal = t.index('"$STACKSPY" heal "$LAYOUT"')
        headers = t.index('run "$BIN/bko-holt" luks-headers "$LAYOUT" "$HDRS"')
        mapping = t.index('step "the disks to restore onto"')
        keys = t.index('ask_keys "$WORK/plan-keys.json"')
        plan = t.index('step "planning the restore"')
        erase = t.index('confirm_word "Everything on the disks above will be erased.')
        self.assertLess(heal, headers)
        self.assertLess(headers, mapping)
        self.assertLess(mapping, keys)
        self.assertLess(keys, plan)
        self.assertLess(plan, erase)
        self.assertIn('LOAD+=(--luks-header-dir "$HDRS")', t)
        self.assertIn('confirm_word "Type DEGRADED to build it degraded', t)

    GRUB = "chroot /mnt/bko-target grub-install --efi-directory=/boot/efi\n"
    MOUNT = "sh -c 'mountpoint -q /mnt/bko-target/boot/efi || mount -t vfat /dev/nvme7n1p1 /mnt/bko-target/boot/efi'\n"

    def plan_check(self):
        """What the script does with the plan of a degraded build."""
        t = self.t
        a = t.index("if [[ $BUILT_DEGRADED == yes ]]; then\n    x=$(")
        return t[a:t.index("\nfi\n", a) + 4]

    def degraded(self, heal_txt, internal, typed="DEGRADED\n", plan=MOUNT + GRUB):
        """bko-stick-restore's reading of heal's lines, run by bash: (exit, output)."""
        if not BASH44:
            self.skipTest("needs bash 4.4 or newer, as the rescue image has (on a Mac, Homebrew's bash)")
        t = self.t
        case = t[t.index("case $hrc in\n"):]
        case = case[:case.index("\nesac\n") + 6]
        tmp = Path(tempfile.mkdtemp(prefix="bko-s5-deg-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        (tmp / "heal.txt").write_text(heal_txt)
        script = f"""set -uo pipefail
WORK={tmp} LAYOUT=dump hrc=0 SNAP_TAGS= HEALED=no BUILT_DEGRADED=no ESPCOPY=() ESPLEFT=() NOENTRY=no NOLOADER= BIOSBOOT=
DEG_LINES=() INTERNAL=({internal}); declare -A NEWDISK=()
DISKS=() SRCS=() TARGETS=()
say() {{ echo "say: $*"; }}
die() {{ echo "DIE: $*"; exit 2; }}
hsize() {{ echo "$1 B"; }}
layout_info() {{ printf 'x\\n1\\n2\\n3\\n'; }}
confirm_word() {{ echo "ASK: $1"; read -r w; [[ $w == "$2" ]] || die "not confirmed"; }}
{function(t, "src_words")}
{function(t, "esp_gone")}
{function(t, "esp_words")}
{function(t, "espcopy_words")}
{case}
echo "LAYOUT=$LAYOUT"
DISKS=($'vdb\\t17\\tS1\\tQEMU' $'vdc\\t17\\t-\\t-') SRCS=(vdb vdc) TARGETS=(nvme7n1 nvme8n1)
TGT=/mnt/bko-target LOG=/dev/null STACKSPY={STACKS}
{self.plan_check()}
[[ $BUILT_DEGRADED == no ]] || esp_words
"""
        (tmp / "plan.txt").write_text(plan)
        r = subprocess.run([BASH44, "-c", script], input=typed, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout

    GROUP = "group\tmd\tmd0\t3\t4\tyes\tyes\tthe RAID array md0 was degraded\ndisk\tvda\t17\tvdb\tmd md0's member 0\n"

    def test_degraded_esp_is_said(self):
        rc, o = self.degraded(self.GROUP + "esp\tvdb1\tvdb\tBC00-0001\n", "a b c")
        self.assertEqual(rc, 0, o)
        self.assertIn("layout-degraded.json", o)
        self.assertIn("the copy of it on the backup's disk vdb (17 B, QEMU, serial S1), restored onto /dev/nvme7n1, "
                      "takes its place, with its UUID BC00-0001", o)
        self.assertIn("Don't connect the old missing disk to this PC again unless it is erased first", o)
        # Enough disks: whole, and nothing said of the copy.
        rc, o = self.degraded(self.GROUP + "esp\tvdb1\tvdb\tBC00-0001\n", "a b c d")
        self.assertEqual(rc, 0, o)
        self.assertIn("layout-healed.json", o)
        self.assertNotIn("BC00-0001", o)
        # Degraded with fstab's ESP there.
        rc, o = self.degraded(self.GROUP, "a b c")
        self.assertIn("layout-degraded.json", o)
        self.assertNotIn("EFI partition", o)

    LEFT = "{}\t/boot/efi\tUUID=BC00-0001\t{}\t{}\n"

    def test_degraded_without_an_esp_is_refused(self):
        # No ESP of the system's left: whatever the boot stage would do, before the question.
        no = self.LEFT.format("lostesp", "yes", "the backup has no copy of it from another disk")
        shim = "chroot /mnt/bko-target grub2-mkconfig -o /x\n"
        for plan in (self.GRUB, shim, self.MOUNT + self.GRUB):
            rc, o = self.degraded(self.GROUP + no, "a b c", plan=plan)
            self.assertEqual(rc, 2, o)
            self.assertIn("DIE: it can't be built degraded: the EFI partition the system mounts at /boot/efi "
                          "(UUID=BC00-0001) was on a missing disk, and the backup has no copy of it from another disk; "
                          "nothing was changed", o)
            self.assertNotIn("ASK:", o)
        rc, o = self.degraded(self.GROUP + "lostesp\t-\t-\tno\tthe backup has no EFI partition from another disk\n", "a b c", plan=shim)
        self.assertEqual(rc, 2, o)
        self.assertIn("the EFI partition the system starts from was on a missing disk, and the backup has no EFI", o)
        # Copies that can't take its place: where the boot stage would fail.
        rc, o = self.degraded(self.GROUP + self.LEFT.format("noesp", "yes", "its copies can't"), "a b c", plan=self.GRUB)
        self.assertEqual(rc, 2, o)
        self.assertIn("was on a missing disk, and its copies can't; nothing was changed", o)
        # An ESP copy that the plan doesn't mount, for whatever reason.
        rc, o = self.degraded(self.GROUP + "esp\tvdb1\tvdb\tBC00-0001\n", "a b c", plan=self.GRUB)
        self.assertEqual(rc, 2, o)
        self.assertIn("at /boot/efi (UUID BC00-0001) was on a missing disk, and the plan mounts no EFI partition at /boot/efi", o)
        # Whole, it doesn't matter.
        rc, o = self.degraded(self.GROUP + no, "a b c d", plan=self.GRUB)
        self.assertEqual(rc, 0, o)
        self.assertIn("layout-healed.json", o)
        # Before the disks are erased; the confirm screen has the note.
        t = self.t
        self.assertLess(t.rindex("it can't be built degraded: "), t.index("THESE DISKS WILL BE ERASED"))
        self.assertLess(t.index("|| esp_words\n"), t.index("THESE DISKS WILL BE ERASED"))

    def test_degraded_the_boot_stage_would_complete(self):
        # Fedora's GRUB through shim, with copies that can't take the place of a LABEL= line's:
        # nothing is installed on an ESP, so nothing would fail.
        no = self.LEFT.format("noesp", "no", "its copies can't take its place")
        rc, o = self.degraded(self.GROUP + no, "a b c", plan="chroot /mnt/bko-target grub2-mkconfig -o /x\n")
        self.assertEqual(rc, 0, o)
        self.assertIn("(UUID=BC00-0001) was on a missing disk, and isn't made again: its copies can't", o)
        self.assertIn("may not start from these disks", o)
        self.assertNotIn("emergency mode", o)
        # debian13-stack: GRUB on the other ESP, the line without nofail.
        plan = (self.MOUNT + self.GRUB).replace("/boot/efi", "/boot/efi2")
        rc, o = self.degraded(self.GROUP + self.LEFT.format("otheresp", "yes", "/boot/efi2"), "a b c", plan=plan)
        self.assertEqual(rc, 0, o)
        self.assertIn("isn't made again: the boot loader is on the other one, /boot/efi2.", o)
        self.assertIn("Its first boot may stop there (emergency mode)", o)
        self.assertNotIn("Don't connect the old missing disk", o)

    def test_degraded_an_esp_with_no_loader(self):
        # What load's own plans do with it: Fedora's installs none behind shim, Ubuntu's grub-install fills it.
        plans = {g: (CORPUS / g / "plan.txt").read_text() for g in ("fedora44-raid", "ubuntu26-raid")}
        why = "noloader\tthe backup's EFI partition vdb1 holds no boot loader of this system's\n"
        esp = self.GROUP + "esp\tvdb1\tvdb\tBC00-0001\n"
        for before in (esp, self.GROUP, self.GROUP + self.LEFT.format("otheresp", "yes", "/boot/efi2")):
            with self.subTest(before=before):
                rc, o = self.degraded(before + why, "a b c", plan=plans["fedora44-raid"])
                self.assertEqual(rc, 2, o)
                self.assertIn("DIE: it can't be built degraded: the backup's EFI partition vdb1 holds no boot loader of this "
                              "system's, and this system's is only restored, not installed anew; nothing was changed", o)
                rc, o = self.degraded(before + why, "a b c", plan=plans["ubuntu26-raid"])
                self.assertEqual(rc, 0, o)
                self.assertEqual(self.degraded(before, "a b c", plan=plans["fedora44-raid"])[0], 0)
        # Whole, it doesn't matter.
        self.assertEqual(self.degraded(esp + why, "a b c d", plan=plans["fedora44-raid"])[0], 0)

    def test_degraded_plan_check_without_an_esp_line(self):
        # heal said nothing of an ESP: the plan is checked all the same.
        rc, o = self.degraded(self.GROUP, "a b c", plan=self.GRUB)
        self.assertEqual(rc, 2, o)
        self.assertIn("DIE: it can't be built degraded: the plan mounts no EFI partition at /boot/efi for the boot loader; "
                      "nothing was changed", o)
        self.assertEqual(self.degraded(self.GROUP, "a b c d", plan=self.GRUB)[0], 0)
        self.assertEqual(self.degraded(self.GROUP, "a b c", plan="chroot /mnt/bko-target grub-install --target=i386-pc /dev/x\n")[0], 0)

    def test_degraded_bios_system_is_refused(self):
        rc, o = self.degraded(self.GROUP + "biosboot\tits GRUB is grub-pc\n", "a b c")
        self.assertEqual(rc, 2, o)
        self.assertIn("the system starts by BIOS (its GRUB is grub-pc, and it has no EFI partition)", o)
        self.assertIn("Start the stick by BIOS", o)
        self.assertIn("make the backup again", o)
        self.assertNotIn("ASK:", o)

    def test_degraded_no_boot_entry_is_said(self):
        said = "No UEFI boot entry is made"
        esp = self.GROUP + "esp\tvdb1\tvdb\tBC00-0001\n"
        rc, o = self.degraded(esp, "a b c")
        self.assertIn(said, o)
        rc, o = self.degraded(esp, "a b c", plan=self.MOUNT + self.GRUB + "efibootmgr --quiet --create --disk /dev/x\n")
        self.assertEqual(rc, 0, o)
        self.assertNotIn(said, o)
        self.assertNotIn(said, self.degraded(self.GROUP, "a b c")[1])

    def test_mkinitfs_words(self):
        tmp = Path(tempfile.mkdtemp(prefix="bko-s5-mki-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        added = "/etc/mkinitfs/mkinitfs.conf's features had no nvme, which the disk restored onto needs: added"
        cant = ("the disk restored onto needs the mkinitfs feature mmc, which /etc/mkinitfs/mkinitfs.conf doesn't name, "
                "and that file isn't there: left as it is; the restored system may not find its root")
        script = f"WORK={tmp}\n{function(self.t, 'mkinitfs_words')}\nmkinitfs_words"
        run = lambda: subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        self.assertEqual((run().stdout, run().stderr), ("", ""))
        # Its own lines, once each; not the command's text, nor another's warning.
        src = (REPO / "holt" / "src" / "load" / "mkinitfs.rs").read_text()
        (tmp / "run.log").write_text(
            "chroot /mnt/bko-target sh -c '" + "".join(re.findall(r'^    "(.*)",$', src, re.M)).replace('\\"', '"') + "'\n"
            f"  bko-holt: warning: {added}\nbko-holt: warning: {cant}\nbko-holt: warning: {added}\n"
            "bko-holt: warning: /x: something else\n")
        self.assertEqual(run().stdout, f"{added}\n{cant}\n")
        a = self.t.index("        PASS)\n            say \"RESULT: PASS\"")
        self.assertIn("< <(mkinitfs_words)", self.t[a:self.t.index(";;", a)])

    def test_keys_in_ram(self):
        t = self.t
        self.assertIn('for k in ${KEYS[@]+"${KEYS[@]}"} ${PPF[@]+"${PPF[@]}"}; do', t)
        self.assertIn("--key-file and --passphrase-file must be in RAM (tmpfs), never on a disk", t)
        self.assertLess(t.index("--key-file and --passphrase-file must be in RAM"), t.index('step "finding the stick"'))

    def test_password_typed_is_wiped_by_the_boot_stage(self):
        # holt-json.md's open question 25: the password typed here goes with
        # load's own keys, before anything runs from the restored system; a
        # given --password-file stays.
        t = self.t
        at = t.index('LOAD+=(--repo "$REPO" --password-file "$PW"')
        self.assertLess(at, t.index('[[ $PW_OURS != yes ]] || LOAD+=(--wipe-secret "$PW")'))
        f = function(t, "ask_keys")
        self.assertIn('[[ $KEYFILE != "$WORK/keys/"* ]] || LOAD+=(--wipe-secret "$KEYFILE")', f)

    def test_key_material_gone_at_the_end(self):
        fin = function(self.t, "finish")
        self.assertIn('rm -rf "$WORK/keys" "$WORK/luks-headers"', fin)
        self.assertLess(fin.index('rm -rf "$WORK/keys"'), fin.index("exit 0"))

    def test_passphrases_never_logged(self):
        for name in ("key_old", "key_new"):
            f = function(self.t, name)
            self.assertIn("read -r -s -p", f)
            self.assertIn("printf '%s' \"$pp\" >\"$KEYFILE\"", f)
            self.assertNotRegex(f, r"say [^\n]*\$pp")
            self.assertNotRegex(f, r"echo [^\n]*\$pp")


if __name__ == "__main__":
    unittest.main()
