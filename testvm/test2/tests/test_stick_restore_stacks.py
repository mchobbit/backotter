"""bko-stick-restore on stacked backups (docs/design/stick-stacks.md, step S5):
bko-stick-stacks (heal, keys, tokens, needs-keys) on the corpus's dumps, and
bko-stick-restore's key questions (key_old, key_new, ask_keys), snap_text and
token_words, run alone against fakes.

cryptsetup is a fake (a key opens a "header" when its bytes are the ones in
HEADER.pass); nothing here can reach a disk.  Runs anywhere with bash (3.2
too) and python3; the degraded build's lines (an associative array, ${x^})
want bash 4.4 or newer, as the rescue image has, and skip without it."""

import copy
import hashlib
import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

# bko-stick-restore runs on the rescue image with GNU's paste, which reads stdin with no
# file operand (BSD's needs one), and GNU's tee (leave_out_offer's tee -p; BSD's has no
# -p).  On a Mac, Homebrew's gpaste and gtee first.
shtools.gnu_first("paste", "tee")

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
        # Marked as the healer's: load makes the missing ESP's boot entries
        # on it (commands.rs, lost_esp_target), and on no line it didn't set.
        self.assertIs(line.get("added_by_heal"), True)
        self.assertEqual([e for e in h["storage"]["fstab"] if e.get("added_by_heal")], [line])
        self.assertNotIn("added_by_heal", json.dumps(dg))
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
                           (f"mount -t vfat /dev/sdq1 {t}/boot\nchroot {t} bootctl install --no-variables\n", ""),
                           # The target quoted (review S3).
                           (f"mount -t vfat -o umask=0077 /dev/sdq1 '{t}/boot/efi'\n{grub}", ""),
                           (f"sh -c 'mount -t vfat /dev/sdq1 \"{t}/boot/efi\" && true'\n{grub}", "")):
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

    def esp_entries(self, d, plan="", part="vdb1", seen=None, files=None):
        """bko-stick-stacks esp-entries on D for PART restored onto sdq, with PLAN's text,
        SEEN (this machine's partition GUIDs and disk signatures) and FILES (the copy's
        after the boot stage): (exit, [entry lines' fields], at, none)."""
        (self.t / "l.json").write_text(json.dumps(d))
        (self.t / "plan.txt").write_text(plan)
        args = [self.t / "l.json", part, "sdq", self.t / "plan.txt", self.t]
        for name, x in (("seen.txt", seen), ("files.txt", files)):
            if x is None:
                args.append("-")
            else:
                (self.t / name).write_text("".join(f"{w}\n" for w in x))
                args.append(self.t / name)
        r = stacks("esp-entries", *args)
        self.assertEqual(r.stderr, "")
        lines = [ln.split("\t") for ln in r.stdout.splitlines()]
        at = [x[1] for x in lines if x[0] == "at"]
        none = [x[1] for x in lines if x[0] == "none"]
        return r.returncode, [x[1:] for x in lines if x[0] == "entry"], at[0] if at else None, none[0] if none else None

    UBUNTU_GRUB = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n"
    SHIM = "\\EFI\\ubuntu\\shimx64.efi"

    def missing(self):
        """ubuntu26-raid without vda, as the stick dumps it: its entry's partition isn't
        found (no device), vda1's shape as the copies' (vdb1, ...)."""
        d = self.without(self.stick_dump(), "vda")
        [e for e in d["boot"]["efi"]["entries"] if e.get("file")][0]["partition"]["device"] = None
        return d

    def ub(self, d):
        return [e for e in d["boot"]["efi"]["entries"] if e.get("file")][0]

    def test_esp_entries_the_missing_disks_own(self):
        # A1's boot entry (the user, 2026-12-16): the source's entry for the missing disk's
        # ESP (vda1, \EFI\ubuntu\shimx64.efi), made on the copy as the source had it.
        d = self.missing()
        self.assertEqual(self.esp_entries(d, self.UBUNTU_GRUB), (0, [["1", "Ubuntu", self.SHIM, "-"]], "0", None))
        # A label with a tab or a newline: one field, one line.
        d2 = copy.deepcopy(d)
        self.ub(d2)["description"] = "Ubu\tntu\nx"
        self.assertEqual(self.esp_entries(d2)[1], [["1", "Ubu ntu x", self.SHIM, "-"]])
        # Its optional data, the bytes as the source had them, from a file.
        ub = self.ub(d)
        ub["load_option_hex"] += "41004200"
        ub["optional_data_bytes"] = 4
        rc, lines, _, _ = self.esp_entries(d)
        self.assertEqual(lines[0][:3], ["1", "Ubuntu", self.SHIM])
        self.assertEqual(Path(lines[0][3]).read_bytes(), b"A\0B\0")
        # Two of them, other data: made last first, so that the first in BootOrder ends first.
        two = dict(copy.deepcopy(ub), number="000A", description="Ubuntu (2)", optional_data_bytes=0)
        d["boot"]["efi"]["entries"].append(two)
        d["boot"]["efi"]["boot_order"].insert(0, "000A")
        self.assertEqual([x[1] for x in self.esp_entries(d)[1]], ["Ubuntu", "Ubuntu (2)"])
        # The same loader and data from another HD node (an MBR's, another missing disk's):
        # one entry, not two alike (review S3).
        d = self.missing()
        dos = dict(copy.deepcopy(self.ub(d)), number="000C", description="Ubuntu disk2")
        dos["partition"].update(table="dos", uuid="bc0000aa")
        d["boot"]["efi"]["entries"].append(dos)
        d["boot"]["efi"]["boot_order"].append("000C")
        self.assertEqual(self.esp_entries(d)[1], [["1", "Ubuntu", self.SHIM, "-"]])

    def test_esp_entries_never_another_disks(self):
        # Review S1: only the missing disk's.  An AMI/Insyde firmware keeps "UEFI: SanDisk
        # Cruzer" HD(1,GPT,...)/\EFI\BOOT\BOOTX64.EFI first in BootOrder, and the copy holds
        # EFI/BOOT/BOOTX64.EFI: never made (firmware makes such entries itself).
        d = self.missing()
        usb = {"number": "000B", "description": "UEFI: SanDisk Cruzer", "file": "\\EFI\\BOOT\\BOOTX64.EFI",
               "partition": {"number": 1, "table": "gpt", "uuid": "5a5a5a5a-0000-4000-8000-000000000001",
                             "start_lba": 2048, "sectors": 2097152, "device": None},
               "optional_data_bytes": 0, "load_option_hex": ""}
        d["boot"]["efi"]["entries"].append(usb)
        d["boot"]["efi"]["boot_order"].insert(0, "000B")
        want = [["1", "Ubuntu", self.SHIM, "-"]]
        self.assertEqual(self.esp_entries(d)[1:3], (want, "0"))
        # Another disk's Ubuntu (a USB stick with one installed, the rescue stick's), first in
        # BootOrder: not when the dump found its partition (a device), nor when it is here
        # now (SEEN), nor of another shape than the copy's.
        usb.update(file=self.SHIM, description="Ubuntu on USB")
        self.assertEqual(self.esp_entries(d)[1], [["1", "Ubuntu on USB", self.SHIM, "-"]], "the shape alone can't tell")
        for change, seen in (({"device": "sdz1"}, None), ({}, ["5a5a5a5a-0000-4000-8000-000000000001", "bc000000"]),
                             ({}, ["5A5A5A5A-0000-4000-8000-000000000001"]),
                             ({"start_lba": 64}, None), ({"sectors": 65536}, None), ({"number": 2}, None),
                             ({"start_lba": None}, None)):
            with self.subTest(change=change, seen=seen):
                d2 = copy.deepcopy(d)
                d2["boot"]["efi"]["entries"][-1]["partition"].update(change)
                self.assertEqual(self.esp_entries(d2, seen=seen)[1], want)
        d = self.missing()
        # Nor one naming a partition (GPT) or a disk (MBR) of the layout, or here now.
        for change, seen in (({"uuid": "bc000000-0000-4000-8000-000000000007"}, None),
                             ({"table": "dos", "uuid": "bc0000ee"}, ["bc0000ee-01", "BC0000EE"]),
                             ({}, ["BC000000-0000-4000-8000-000000000002"])):
            with self.subTest(change=change, seen=seen):
                d2 = self.missing()
                self.ub(d2)["partition"].update(change)
                self.assertEqual(self.esp_entries(d2, seen=seen)[1], [["1", "ubuntu", self.SHIM, "-"]])
        # Not one load's plan makes on that partition with that loader ("load"); a Windows
        # entry load makes there hides nothing (review S3).
        mk = "efibootmgr --quiet --create --disk /dev/sdq --part 1 --label {} --loader '{}'\n"
        self.assertEqual(self.esp_entries(d, mk.format("x", "\\EFI\\UBUNTU\\shimx64.efi"))[1:], ([], None, "load"))
        rc, lines, at, none = self.esp_entries(d, mk.format("'Windows Boot Manager'", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"))
        self.assertEqual((lines, none), (want, None))
        self.assertEqual(self.esp_entries(d, mk.format("x", self.SHIM).replace("sdq", "sdr"))[1], want)

    def test_esp_entries_of_one_missing_esp(self):
        # Re-review: the entries of the first missing partition in BootOrder only (as load's
        # lost_esp_target): a stale entry of a disk removed long ago (same default shape, its
        # loader left in a directory of the copy) isn't made.
        d = self.missing()
        d = self.esp_files(d, vdb1=["EFI/ubuntu/shimx64.efi", "EFI/ubuntu/grubx64.efi", "EFI/old/grubx64.efi"])
        old = dict(copy.deepcopy(self.ub(d)), number="0023", description="old", file="\\EFI\\old\\grubx64.efi")
        old["partition"]["uuid"] = "0ddd0000-0000-4000-8000-000000000001"
        d["boot"]["efi"]["entries"].append(old)
        d["boot"]["efi"]["boot_order"].append("0023")
        self.assertEqual(self.esp_entries(d)[1], [["1", "Ubuntu", self.SHIM, "-"]])
        # Its own second entry (same PARTUUID, another loader) is made, the first one last.
        two = dict(copy.deepcopy(self.ub(d)), number="0024", description="Ubuntu GRUB", file="\\EFI\\ubuntu\\grubx64.efi")
        d["boot"]["efi"]["entries"].append(two)
        d["boot"]["efi"]["boot_order"].append("0024")
        self.assertEqual([x[1] for x in self.esp_entries(d)[1]], ["Ubuntu GRUB", "Ubuntu"])

    def test_esp_entries_windows_by_same_as(self):
        # A copy of Windows' loader under another name is Windows', with FILES too.
        d = self.missing()
        d = self.esp_files(d, vdb1=["EFI/ubuntu/shimx64.efi",
                                    {"path": "EFI/ms/boot.efi", "same_as": "EFI/Microsoft/Boot/bootmgfw.efi"}])
        ms = dict(copy.deepcopy(self.ub(d)), number="0022", description="Windows", file="\\EFI\\ms\\boot.efi")
        d["boot"]["efi"]["entries"].append(ms)
        d["boot"]["efi"]["boot_order"].insert(0, "0022")
        want = [["1", "Ubuntu", self.SHIM, "-"]]
        self.assertEqual(self.esp_entries(d)[1], want)
        self.assertEqual(self.esp_entries(d, files=["EFI/ubuntu/shimx64.efi", "EFI/ms/boot.efi"])[1], want)

    def test_esp_entries_where_in_bootorder(self):
        # Review S2a: where the source had them among those load makes, not always first.
        d = self.missing()
        win = {"number": "0010", "description": "Windows Boot Manager", "file": "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
               "partition": {"number": 1, "table": "gpt", "uuid": "bc000000-0000-4000-8000-000000000007",
                             "start_lba": 2048, "sectors": 2097152, "device": "vdb1"}}
        fed = dict(win, number="0011", description="Fedora", file="\\EFI\\fedora\\shimx64.efi",
                   partition=dict(win["partition"], device="vdc1"))
        d["boot"]["efi"]["entries"] += [win, fed]
        # BootOrder Windows, Ubuntu (missing), Fedora: load makes Fedora, then Windows (which
        # ends first); Ubuntu after Windows: 1.
        d["boot"]["efi"]["boot_order"] = ["0010", "0009", "0011"]
        plan = ("efibootmgr --quiet --create --disk /dev/sdr --part 1 --label Fedora --loader '\\EFI\\fedora\\shimx64.efi'\n"
                "efibootmgr --quiet --create --disk /dev/sdq --part 1 --label 'Windows Boot Manager' "
                "--loader '\\EFI\\Microsoft\\Boot\\bootmgfw.efi'\n")
        self.assertEqual(self.esp_entries(d, plan)[1:3], ([["1", "Ubuntu", self.SHIM, "-"]], "1"))
        d["boot"]["efi"]["boot_order"] = ["0009", "0010", "0011"]
        self.assertEqual(self.esp_entries(d, plan)[2], "0")
        d["boot"]["efi"]["boot_order"] = ["0010", "0011", "0009"]
        self.assertEqual(self.esp_entries(d, plan)[2], "2")
        # load puts this system's entry first (put_own_first's note): first.
        note = ("#   - EFI/microsoft's loader is the first ..., so this system's entry for \\EFI\\ubuntu\\shimx64.efi "
                "(\"Ubuntu\") is made first, the source's others after it in their order\n")
        self.assertEqual(self.esp_entries(d, note + plan)[2], "0")
        # The system's own loader (no entry of the source's): after load's.
        d["boot"]["efi"]["entries"] = [e for e in d["boot"]["efi"]["entries"] if e.get("number") != "0009"]
        self.assertEqual(self.esp_entries(d, plan)[1:3], ([["1", "ubuntu", self.SHIM, "-"]], "2"))
        self.assertEqual(self.esp_entries(d, note + plan)[2], "0")
        self.assertEqual(self.esp_entries(d)[2], "0")

    def test_esp_entries_without_the_sources(self):
        # No entry of the missing disk's (OVMF dropped it, as in Q41's drop0 boot A): the
        # system's loader on the copy, labelled by its directory as grub-install would.
        def dump(*files, **boot):
            d = self.without(self.stick_dump(), "vda")
            d["boot"]["efi"]["entries"] = [e for e in d["boot"]["efi"]["entries"] if not e.get("file")]
            d["boot"]["loader"].update(boot)
            return self.esp_files(d, vdb1=list(files)) if files else d
        one = lambda path, label="ubuntu": [["1", label, path, "-"]]
        self.assertEqual(self.esp_entries(dump(), self.UBUNTU_GRUB)[1:3], (one(self.SHIM), "0"))
        self.assertEqual(self.esp_entries(dump())[1], one(self.SHIM))
        # GRUB without shim: its own loader first.
        self.assertEqual(self.esp_entries(dump(via_shim=False))[1], one("\\EFI\\ubuntu\\grubx64.efi"))
        # A copy with no loader, filled by load's grub-install: what it put there, read
        # after the boot stage (FILES: shim too, as Debian's grub-install copies it), or
        # before it, GRUB's.
        cfg = dump("EFI/ubuntu/grub.cfg")
        self.assertEqual(self.esp_entries(cfg, self.UBUNTU_GRUB)[1], one("\\EFI\\ubuntu\\grubx64.efi"))
        self.assertEqual(self.esp_entries(cfg, self.UBUNTU_GRUB, files=["EFI/ubuntu/grub.cfg", "EFI/ubuntu/grubx64.efi",
                                                                         "EFI/ubuntu/shimx64.efi", "EFI/ubuntu/mmx64.efi"])[1],
                         one(self.SHIM))
        self.assertEqual(self.esp_entries(dump(), files=["EFI/ubuntu/grub.cfg"])[3],
                         "no boot loader of the system's was found on it, other than at the fallback path, EFI/BOOT")
        for plan in ("", self.UBUNTU_GRUB.replace("/boot/efi", "/boot/efi2"), self.UBUNTU_GRUB.replace("x86_64-efi", "i386-pc")):
            with self.subTest(plan=plan):
                self.assertEqual(self.esp_entries(cfg, plan)[1:], ([], None, "no boot loader of the system's was found "
                                                                   "on it, other than at the fallback path, EFI/BOOT"))
        # openSUSE's names, no architecture in them (review S2b); any shim*.efi before GRUB.
        suse = dump("EFI/opensuse/shim.efi", "EFI/opensuse/grub.efi", "EFI/opensuse/MokManager.efi",
                    "EFI/BOOT/bootx64.efi", "EFI/BOOT/fallback.efi")
        suse["os"]["id"] = "opensuse-tumbleweed"
        self.assertEqual(self.esp_entries(suse)[1], one("\\EFI\\opensuse\\shim.efi", "opensuse"))
        self.assertEqual(self.esp_entries(dump("EFI/ubuntu/grubx64.efi", "EFI/ubuntu/shim-signed.efi"))[1],
                         one("\\EFI\\ubuntu\\shim-signed.efi"))
        # arm64's names.
        a = dump("EFI/ubuntu/shimaa64.efi", "EFI/ubuntu/grubaa64.efi")
        a["os"]["architecture"] = "aarch64"
        self.assertEqual(self.esp_entries(a)[1], one("\\EFI\\ubuntu\\shimaa64.efi"))
        # None at the fallback path only, nor another system's alone.
        self.assertEqual(self.esp_entries(dump("EFI/BOOT/BOOTX64.EFI"))[1], [])
        self.assertEqual(self.esp_entries(dump("EFI/fedora/shimx64.efi"))[1], [])
        # A source that keeps no entry on purpose (review S3): Peppermint's grub-install
        # --removable, load's notes (ELILO, GNOME OS, --no-nvram); not A1's own note.
        rem = self.UBUNTU_GRUB.replace("--no-nvram", "--removable --no-nvram")
        self.assertEqual(self.esp_entries(dump(), rem)[1:], ([], None, "the system starts from the fallback path, "
                                                             "EFI/BOOT, with no boot entry of its own"))
        for note in ("ELILO: only at the fallback path (EFI/BOOT), so no boot entry is made: the firmware boots it",
                     "GNOME OS: with --no-nvram or --removable no UEFI entry is made: ...",
                     "--no-nvram: no boot entry is made. With the source's: ..."):
            with self.subTest(note=note):
                self.assertEqual(self.esp_entries(dump(), f"#   - {note}\n")[3],
                                 "load's plan makes no boot entry for this system, as the source had none")
        a1 = ("#   - no UEFI boot entry is made for /dev/sdq1, the ESP copy vdb1 that takes the place of the missing "
              "disk's: the source has none for it.\n")
        self.assertEqual(self.esp_entries(dump(), a1)[1], one(self.SHIM))
        # load makes one for the system's directory there: "load".
        self.assertEqual(self.esp_entries(dump(), "efibootmgr --quiet --create --disk /dev/sdq --part 1 --label ubuntu "
                                                  "--loader '\\EFI\\ubuntu\\grubx64.efi'\n")[3], "load")
        # Not a partition of the layout: exit 1.
        (self.t / "l.json").write_text(json.dumps(dump()))
        self.assertEqual(stacks("esp-entries", self.t / "l.json", "vda1", "sdq", self.t / "plan.txt", self.t, "-", "-")
                         .returncode, 1)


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

    def test_tokens_of_a_kept_header_the_dump_couldnt_read(self):
        # Its metadata isn't in the layout: its tokens come from its file,
        # from the copy a restore uses.
        def copy(at, seq, *kinds):
            h = bytearray(16384)
            h[:6] = b"SKUL\xba\xbe" if at else b"LUKS\xba\xbe"
            h[8:16], h[16:24] = (16384).to_bytes(8, "big"), seq.to_bytes(8, "big")
            j = json.dumps({"tokens": {str(i): {"type": k} for i, k in enumerate(kinds)}}).encode()
            h[4096:4096 + len(j)] = j
            h[448:480] = hashlib.sha256(h).digest()
            return bytes(h)

        def damaged(c):
            return c[:5000] + b"x" + c[5001:]

        layout = {"storage": {
            "luks_headers": [{"device": "vda3", "file": "h.img", "label": None}],
            "disks": [{"name": "vda", "partitions": [{"name": "vda3", "content": {
                "type": "crypto_LUKS", "json_error": "bad"}}]}],
            "dm_devices": [{"name": "dm-0", "slaves": ["vda3"], "dm": {"target": "crypt", "dm_name": "cryptroot"}}]}}
        (self.t / "p.json").write_text("{}")
        (self.t / "l.json").write_text(json.dumps(layout))
        tpm, fido = "systemd-tpm2", "systemd-fido2"
        for one, two, want in (
                (damaged(copy(0, 9, fido)), copy(1, 3, tpm, "systemd-recovery"), [tpm]),
                (copy(0, 3, fido), copy(1, 4, tpm), [tpm]),
                (copy(0, 4, tpm), copy(1, 3, fido), [tpm]),
                (damaged(copy(0, 3, tpm)), damaged(copy(1, 3, tpm)), [])):
            (self.t / "h.img").write_bytes(one + two)
            r = stacks("tokens", self.t / "p.json", self.t / "l.json", self.t)
            self.assertEqual((r.returncode, r.stdout.splitlines()),
                             (0, ["cryptroot\t%s\tyes" % k for k in want]), r.stderr)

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

    def test_tokens_not_of_a_disk_left_out(self):
        # vdb has no target in the plan: what is on it stays as it is, a
        # LUKS1 container's other keyslots and a kept header's enrolment (on
        # a partition, on an LV or an array there, and on an LV on a partition
        # of that array) alike.
        def luks2(kind):
            return {"type": "crypto_LUKS", "version": "2", "tokens": [{"type": kind}]}

        def disk(n):
            return {"name": n, "partitions": [
                {"name": n + "1", "content": {"type": "crypto_LUKS", "version": "1", "keyslots_active": 2}},
                {"name": n + "2", "content": luks2("systemd-tpm2")}]}

        layout = {"storage": {
            "luks_headers": [{"device": x, "file": x + ".img", "label": None}
                             for x in ("vda2", "vdb2", "dm-1", "md0", "dm-0", "dm-2")],
            "disks": [disk("vda"), disk("vdb")],
            "md_arrays": [{"name": "md0", "md": {"members": [{"device": "vdb3"}, {"device": "vdb2"}]},
                           "content": luks2("clevis"), "partitions": [{"name": "md0p1"}]}],
            # (The LV on the array comes before it.)
            "dm_devices": [{"name": "dm-1", "slaves": ["md0"], "dm": {"target": "linear"}, "content": luks2("clevis")},
                           {"name": "dm-0", "slaves": ["vda3"], "dm": {"target": "linear"},
                            "content": luks2("systemd-fido2")},
                           {"name": "dm-2", "slaves": ["md0p1"], "dm": {"target": "linear"},
                            "content": luks2("systemd-tpm2")}]}}
        plan = {"disks": [{"source": {"name": "vda"}, "target": {"node": "sda"}},
                          {"source": {"name": "vdb"}, "target": {"node": "sdb"}}]}

        def said():
            (self.t / "p.json").write_text(json.dumps(plan))
            (self.t / "l.json").write_text(json.dumps(layout))
            r = stacks("tokens", self.t / "p.json", self.t / "l.json")
            self.assertEqual(r.returncode, 0, r.stderr)
            return sorted(ln.split("\t")[0] for ln in r.stdout.splitlines())

        self.assertEqual(said(), ["dm-0", "dm-1", "dm-2", "md0", "vda1", "vda2", "vdb1", "vdb2"])
        plan["disks"][1]["target"] = None
        self.assertEqual(said(), ["dm-0", "vda1", "vda2"])
        # A volume group left out (--leave-out-vg): what is in it isn't made.
        # What it is on is: vda2's own container, and the rest of the disk.
        plan["disks"][1]["target"] = {"node": "sdb"}
        plan["notes"] = [{"code": "vg_left_out", "text": "x", "on": ["vda3"]}]
        self.assertEqual(said(), ["dm-1", "dm-2", "md0", "vda1", "vda2", "vdb1", "vdb2"])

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
            "token_words", "printable", "snap_text", "part_info", "snapshot_list"))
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
        r = self.run_bash('snap_text - "restore-refused"; snap_text - "partial:1,restore-asks"')
        self.assertEqual(r.stdout.splitlines(), [" (PARTIAL: a restore will refuse it as it is)",
                                                 " (PARTIAL: 1 path(s) not backed up whole, PARTIAL: a restore will need a decision)"])

    def test_what_a_stopped_backup_left_is_not_listed(self):
        snaps = [["/"], ["/", "/.bko-holt/raw/pve/x.img", "/run/bko-be", "/run/bko-esp"], ["/mnt/bko-src"], [], ["/run/bko-espx"],
                 ["/home", "/run/bko-esp"], ["/run/bko-esp"], ["/run/bko-be"], ["/run/bko-be", "/run/bko-esp"], ["/.bko-holt/raw/pve/x.img"]]
        (self.t / "snaps.json").write_text(json.dumps([{"group_key": {}, "snapshots": [
            {"id": str(n), "time": f"2026-12-0{9 - n}T01:00:00Z" if n < 9 else "2026-12-10T01:00:00Z", "tree": "t", "paths": p}
            for n, p in enumerate(snaps)]}]))
        r = self.run_bash(f"snapshot_list {self.t}/snaps.json")
        self.assertEqual(r.stderr, "")
        got = [(x.split("\t")[0], x.split("\t")[5]) for x in r.stdout.splitlines()]
        self.assertEqual(got, [("0", "/"), ("1", "/"), ("2", "/mnt/bko-src"), ("3", "-"), ("4", "/run/bko-espx"), ("5", "/home")])

    def test_snap_text_names_a_partition_left_empty(self):
        # bko-stick-backup --leave-empty's tag (audit 2026-12-23 review, c979130b).
        r = self.run_bash('snap_text 100 "left-empty:sda3,excluded:/srv"')
        self.assertEqual(r.stdout.strip(), "(100 B, left empty: sda3, left out: /srv)")

    def test_part_info_finds_each_partition_by_its_name(self):
        lay = {"storage": {"disks": [
            {"name": "sda", "logical_sector_size": 512, "partitions": [
                {"name": "sda1", "number": 1, "sectors": 2048},
                {"name": "sda3", "number": 3, "size_bytes": 1048576}]},
            {"name": "nvme0n1", "partitions": [{"name": "nvme0n1p2", "number": 2, "sectors": 4096}]}]}}
        (self.t / "layout.json").write_text(json.dumps(lay))
        r = self.run_bash(f'part_info {self.t}/layout.json sda3 nvme0n1p2 sdz9; echo "NONE=$(part_info {self.t}/layout.json)"')
        self.assertEqual(r.stdout.splitlines(), ["sda3\tsda\t3\t1048576", "nvme0n1p2\tnvme0n1\t2\t2097152",
                                                 "sdz9\t-\t-\t0", "NONE="], r.stderr)

    def test_the_confirm_screen_says_where_each_partition_left_empty_comes_back(self):
        text = SCRIPT.read_text()
        i = text.index("EMPTIED_WORDS=()\n")
        end = 'done < <(part_info "$LAYOUT" ${EMPTIED[@]+"${EMPTIED[@]}"})\n'
        block = text[i:text.index(end, i) + len(end)]
        lay = {"storage": {"disks": [
            {"name": "sda", "partitions": [{"name": "sda3", "number": 3, "size_bytes": 1048576}]},
            {"name": "sdb", "partitions": [{"name": "sdb1", "number": 1, "size_bytes": 512}]},
            {"name": "nvme0n1", "partitions": [{"name": "nvme0n1p2", "number": 2, "sectors": 4096}]}]}}
        (self.t / "layout.json").write_text(json.dumps(lay))
        r = self.run_bash(f"LAYOUT={self.t}/layout.json EMPTIED=(sda3 nvme0n1p2 sdz9 sdb1) SRCS=(sda nvme0n1) "
                          f"TARGETS=(vdb nvme2n1)\n{block}" + 'printf "%s\\n" "${EMPTIED_WORDS[@]}"')
        self.assertEqual(r.stdout.splitlines(), [
            "The backup left its partition sda3 (1048576 B) empty (bko-stick-backup --leave-empty): /dev/vdb3 is made again with nothing restored in it.",
            "The backup left its partition nvme0n1p2 (2097152 B) empty (bko-stick-backup --leave-empty): /dev/nvme2n1p2 is made again with nothing restored in it.",
            "The backup left its partition sdz9 empty (bko-stick-backup --leave-empty): its layout names no such partition; nothing is restored in it.",
            "The backup left its partition sdb1 (512 B) empty (bko-stick-backup --leave-empty): its disk sdb isn't restored.",
        ], r.stderr)
        # None left empty: no line, and no python run.
        r = self.run_bash(f"LAYOUT={self.t}/nothing.json EMPTIED=() SRCS=(sda) TARGETS=(vdb)\n{block}" + 'echo "N=${#EMPTIED_WORDS[@]}"')
        self.assertEqual(r.stdout.strip(), "N=0", r.stderr)
        # The notice before the disks are chosen, and the confirm screen's lines.
        self.assertIn('say "This backup left the partition $(printable "$p") empty (bko-stick-backup --leave-empty): '
                      'it comes back with nothing restored in it."', text)
        self.assertIn('for x in ${EMPTIED_WORDS[@]+"${EMPTIED_WORDS[@]}"}; do echo "$x"; done', text)
        self.assertLess(text.index("\naccept_empty_words\n"), i)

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


FAKE_HOLT = r"""#!/bin/bash
# load --help: names --leave-out-disk unless $FAKE_T/old; load ... --json:
# $FAKE_T/plan.json, exit 4.
echo "$*" >>"$FAKE_T/calls"
if [ "$2" = "--help" ]; then
    [ -e "$FAKE_T/old" ] && echo "usage: bko-holt load LAYOUT [--json]" || echo "usage: bko-holt load LAYOUT [--json] [--leave-out-disk SRC]..."
    exit 0
fi
cat "$FAKE_T/plan.json"
exit 4
"""


class LeaveOut(unittest.TestCase):
    """leave_out_offer (audit 2026-12-14 A6): load's plan names a disk of the
    backup that holds none of it (disk_not_in_backup); it is left out only
    on y, Enter being no, and only the disk names the plan gives are taken."""

    PROBLEM = {"code": "disk_not_in_backup", "disks": ["sdk"], "system": ["vda"], "os": "Ubuntu Core",
               "text": "Ubuntu Core: the dump has sdk (...) too, which holds nothing of the backup's tree: ..."}

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-leave-out-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "work").mkdir(mode=0o700)
        exe(t / "bin" / "bko-holt", FAKE_HOLT)
        os.environ["FAKE_T"] = str(t)
        self.funcs = "".join(function(SCRIPT.read_text(), n) for n in ("src_words", "printable", "leave_out_offer", "leave_out_ask", "only_copy_offer", "answers_left_out", "left_out_words"))
        self.layout_name = re.search("(?m)^LAYOUT_NAME=.*$", SCRIPT.read_text())[0]

    def plan(self, *problems):
        (self.t / "plan.json").write_text(json.dumps({"format": "bko-holt-plan", "schema": 1, "problems": list(problems)}))

    def run_bash(self, stdin, then="leave_out_offer disk_not_in_backup"):
        t = self.t
        script = f"""set -uo pipefail
export LC_ALL=C
. {LIB}
BIN={t}/bin WORK={t}/work LOG={t}/work/run.log LAYOUT={t}/layout.json TGT=/mnt/bko-target STACKSPY={STACKS}
LEAVE_OUT=() LEFT_IMGS=() RESIZED=() ACCEPT=() LUKSDEF=() FIT=no
{self.layout_name}
DISKS=($'vda\\t64424509440\\tBKOS1D0\\tQEMU HARDDISK' $'sdk\\t4294967296\\t-\\t-' $'sdl\\t8589934592\\t-\\t-')
say() {{ printf '%s\\n' "$*" >>"$LOG"; }}
die() {{ echo "DIED: $*"; exit 1; }}
{self.funcs}
{then}
echo "LEFT=${{LEAVE_OUT[*]-}}"
for d in ${{LEAVE_OUT[@]+"${{LEAVE_OUT[@]}}"}}; do left_out_words "$d"; done
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def calls(self):
        return (self.t / "calls").read_text().splitlines() if (self.t / "calls").exists() else []

    def test_yes_leaves_it_out(self):
        self.plan({"code": "key_needed", "text": "x"}, self.PROBLEM)
        r = self.run_bash("y\n")
        self.assertIn("LEFT=sdk\n", r.stdout, r.stdout + r.stderr)
        self.assertIn("The backup of this Ubuntu Core holds only what is on the system's own partitions.  The backup's disk sdk (4.0 GiB, no serial) holds none of them", r.stdout)
        self.assertEqual(self.calls()[-1], f"load {self.t}/layout.json --target /mnt/bko-target --json", "a plan: nothing mapped, nothing written")
        self.assertIn("left out (--leave-out-disk): sdk", (self.t / "work" / "run.log").read_text())

    def test_a_problem_without_disks_hides_no_other(self):
        """load says a ZFS pool that no --leave-out-disk answers first, with no
        `disks` (--accept-empty is for it): the disk to leave out is asked
        about all the same.  Alone, it asks nothing."""
        pool = dict(self.PROBLEM, disks=[], system=[], images=[], text="Ubuntu Core: the ZFS pool tank on nas/share, ...")
        self.plan(pool, self.PROBLEM)
        r = self.run_bash("y\n")
        self.assertIn("LEFT=sdk\n", r.stdout, r.stdout + r.stderr)
        self.plan(pool)
        self.assertEqual(self.run_bash("").stdout, "LEFT=\n")

    # On a disk chosen: two LVs beside the raw volume nas/blob (2026-12-28).
    LVS = [{"code": "only_copy", "text": "x", "dev": d, "disks": ["sdk"]} for d in ("nas/vault", "nas/data")]
    COPY = dict(LVS[0], target="sdb", type="crypto_LUKS", os="KDE Linux", images=[{"name": "nas/blob", "disks": ["sdk"]}], lvs=LVS)
    CHOSEN = """SRCS=(vda sdk) TARGETS=(sda sdb) RESIZED=(sdk) OTHER=("sda A" "sdb B")
only_copy_offer
echo "NOW ${SRCS[*]} on ${TARGETS[*]}, other ${OTHER[*]}, fit $FIT"
"""

    def test_an_only_copys_disk_may_be_left_out_once_the_disks_are_chosen(self):
        self.plan({"code": "key_needed", "text": "x"}, self.COPY, dict(self.LVS[0], dev="sdk2"))
        r = self.run_bash("y\n", self.CHOSEN)
        self.assertIn("NOW vda on sda, other sda A, fit no\nLEFT=sdk\n", r.stdout, r.stdout + r.stderr)
        self.assertIn("A disk chosen here holds, or may hold, what no backup has: nas/vault, nas/data, sdk2.  The restore would erase it.\n", r.stdout)
        self.assertIn("it has only the image of the volume nas/blob, and none of its files", r.stdout)
        self.assertIn("so not that image either, which stays in the backup", r.stdout)
        self.assertIn("Not left out, bko-holt refuses the restore, unless it is started again with --accept-empty for each of these, which erases them: nas/vault, nas/data, sdk2.\n", r.stdout)
        self.assertIn("so that image isn't written either (it stays in the backup)", r.stdout)
        self.assertEqual(self.calls()[-1], f"load {self.t}/layout.json --target /mnt/bko-target --json --map vda=/dev/sda --erase /dev/sda --map sdk=/dev/sdb --erase /dev/sdb")
        # Enter is no, and nothing changes.
        r = self.run_bash("\n", self.CHOSEN)
        self.assertIn("NOW vda sdk on sda sdb, other sda A sdb B, fit yes\nLEFT=\n", r.stdout, r.stdout + r.stderr)

    def test_an_only_copy_that_is_accepted_or_has_no_disks_asks_nothing(self):
        """What --accept-empty names load doesn't refuse; and an only copy that
        only that answers has no `disks`, as one from an older bko-holt."""
        self.plan({"code": "only_copy", "text": "x", "dev": "sdb2", "target": "sdb"}, self.PROBLEM)
        r = self.run_bash("", "ACCEPT=(nas/vault)\n" + self.CHOSEN)
        self.assertEqual(r.stdout, "NOW vda sdk on sda sdb, other sda A sdb B, fit yes\nLEFT=\n", r.stderr)
        self.assertTrue(self.calls()[-1].endswith(" --accept-empty nas/vault"), self.calls())

    def test_what_was_accepted_on_a_disk_left_out_goes(self):
        """load refuses an --accept-empty or --accept-luks-defaults that names
        something on a disk it leaves out.  One on another disk stays, and one
        the layout doesn't know, which load then names."""
        part = lambda n, *p: {"name": n, "partitions": [{"name": x} for x in p]}
        dm = lambda n, on, **k: {"name": n, "slaves": [on], "dm": k}
        (self.t / "layout.json").write_text(json.dumps({"storage": {
            "disks": [part("vda", "vda1", "vda2"), part("sdk", "sdk1", "sdk2", "sdk3")],
            "md_arrays": [{"name": "md0", "partitions": [{"name": "md0p1"}, {"name": "md0p2"}], "md": {"members": [{"device": "sdk2"}]}}],
            "dm_devices": [dm("dm-1", "sdk1", dm_name="nas-vault", target="lvm", vg="nas", lv="vault"), dm("dm-2", "dm-1", dm_name="mine", target="crypt"),
                           dm("dm-4", "md0p1", dm_name="onmd", target="crypt"), dm("dm-5", "md0p2", dm_name="arr-data", target="lvm", vg="arr", lv="data"),
                           dm("dm-3", "vda2", dm_name="sys-root", target="lvm", vg="sys", lv="root")],
            "lvm": {"volume_groups": [{"name": "nas", "physical_volumes": [{"device": "sdk1"}], "logical_volumes": [{"name": "vault"}, {"name": "idle"}]},
                                          {"name": "arr", "physical_volumes": [{"device": "md0p2"}], "logical_volumes": [{"name": "data"}, {"name": "shut"}]}]}}}))
        self.plan(self.COPY)
        given = 'ACCEPT=(nas/vault sys/root mine nas/idle md0p1 onmd dm-4 arr/data arr/shut sdk3 vda1 typo /dev/sdb /dev/sda) LUKSDEF=(nas/vault vda2)\n'
        show = 'echo "ACCEPT=${ACCEPT[*]-} LUKSDEF=${LUKSDEF[*]-}"\n'
        r = self.run_bash("y\n", given + self.CHOSEN + show)
        self.assertIn("ACCEPT=sys/root vda1 typo /dev/sda LUKSDEF=vda2\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(r.stderr, "")
        self.assertIn("--accept-empty nas/vault: not needed, as its disk is left out", (self.t / "work" / "run.log").read_text())
        # Not left out: as given.
        r = self.run_bash("\n", given + self.CHOSEN + show)
        self.assertIn("ACCEPT=nas/vault sys/root mine nas/idle md0p1 onmd dm-4 arr/data arr/shut sdk3 vda1 typo /dev/sdb /dev/sda LUKSDEF=nas/vault vda2\n", r.stdout, r.stdout + r.stderr)
        # Left out before the disks were chosen, with all that was accepted.
        self.plan()
        r = self.run_bash("", "LEAVE_OUT=(sdk) ACCEPT=(nas/vault) LUKSDEF=(sdk3)\n" + self.CHOSEN.replace("(vda sdk)", "(vda)").replace("(sda sdb)", "(sda)") + show)
        self.assertIn("ACCEPT= LUKSDEF=\n", r.stdout, r.stdout + r.stderr)

    def test_only_copies_on_two_disks_are_two_questions(self):
        other = {"code": "only_copy", "text": "x", "dev": "sdl2", "disks": ["sdl"], "os": "KDE Linux", "images": [{"name": "vm/a", "disks": ["sdl"]}]}
        self.plan(self.COPY, other, dict(other, dev="nas/both", disks=["sdl", "sdk"]))
        chosen = self.CHOSEN.replace("(vda sdk)", "(vda sdk sdl)").replace("(sda sdb)", "(sda sdb sdc)")
        r = self.run_bash("n\ny\nn\n", chosen)
        self.assertIn("NOW vda sdk on sda sdb, ", r.stdout, r.stdout + r.stderr)
        self.assertIn("LEFT=sdl\n", r.stdout)
        r = self.run_bash("y\ny\n", chosen)
        self.assertIn("LEFT=sdk sdl\n", r.stdout, "the third has nothing left to ask: " + r.stdout + r.stderr)

    def test_no_is_the_default(self):
        self.plan(self.PROBLEM)
        for answer in ("\n", "n\n", "no\n", "leave\n"):
            r = self.run_bash(answer)
            self.assertIn("LEFT=\n", r.stdout, answer)
            self.assertNotIn("DIED", r.stdout)

    def test_nothing_asked_without_the_problem(self):
        self.plan({"code": "not_mapped", "text": "x", "disk": "sdk"})
        r = self.run_bash("")
        self.assertEqual(r.stdout, "LEFT=\n", r.stdout + r.stderr)

    def test_nothing_asked_of_an_older_bko_holt(self):
        (self.t / "old").write_text("")
        self.plan(self.PROBLEM)
        r = self.run_bash("")
        self.assertEqual(r.stdout, "LEFT=\n", r.stdout + r.stderr)
        self.assertEqual(self.calls(), ["load --help"], "no plan run")

    def test_only_disk_names_are_taken(self):
        self.plan(dict(self.PROBLEM, disks=["sdk", "x; rm -rf /", "-o", "a//b", "sdl\n", "/dev/sdm", "mmcblk0"]))
        r = self.run_bash("y\n")
        self.assertIn("LEFT=sdk mmcblk0\n", r.stdout, r.stdout + r.stderr)

    def test_a_disk_with_an_image_says_that_it_stays_in_the_backup(self):
        """`images`: the backup has the image of a raw volume on the disk.  The
        question and the confirm screen say so, never that nothing on it is
        in the backup, and that the image isn't written either."""
        self.plan(dict(self.PROBLEM, images=[{"name": "nas/blob", "disks": ["sdk"]}]))
        r = self.run_bash("y\n")
        self.assertIn("LEFT=sdk\n", r.stdout, r.stdout + r.stderr)
        self.assertIn(
            "The backup of this Ubuntu Core holds what is on the system's own partitions.  Of the backup's disk sdk (4.0 GiB, no serial) it has only the image of the volume nas/blob, and none of its files, so restoring it would erase the disk it goes to and write nothing back but that image.\n"
            "Left out, it gets no disk here: nothing is erased or written for it, so not that image either, which stays in the backup, and the restored system comes back without its files.  Not left out, bko-holt refuses the restore.\n", r.stdout)
        self.assertIn("\nLeft out: the backup's disk sdk.  The backup has only the image of the volume nas/blob from it, and none of its files: no disk here is erased or written for it, so that image isn't written either (it stays in the backup), and the restored system comes back without its files.\n", r.stdout)
        for false in ("nothing on it is in the backup", "holds none of"):
            self.assertNotIn(false, r.stdout)
        # Not left out: the question is the same, and nothing is kept.
        r = self.run_bash("\n")
        self.assertIn("LEFT=\n", r.stdout)
        self.assertNotIn("Left out: ", r.stdout)

    def test_one_image_is_one_whatever_its_name(self):
        self.plan(dict(self.PROBLEM, images=[{"name": "vm/images", "disks": ["sdk"]}]))
        r = self.run_bash("y\n")
        self.assertIn("only the image of the volume vm/images, and none of its files", r.stdout, r.stdout + r.stderr)
        self.assertIn("so not that image either, which stays in the backup", r.stdout)
        self.assertIn("so that image isn't written either (it stays in the backup)", r.stdout)

    def test_two_disks_with_images_say_which_has_which(self):
        self.plan(dict(self.PROBLEM, disks=["sdk", "sdl"], images=[{"name": "nas/blob", "disks": ["sdk"]}, {"name": "nas/more", "disks": ["sdk"]}]))
        r = self.run_bash("y\n")
        self.assertIn("LEFT=sdk sdl\n", r.stdout, r.stdout + r.stderr)
        self.assertIn("Of the backup's disks sdk (4.0 GiB, no serial), sdl (8.0 GiB, no serial) it has only the images of the volumes nas/blob and nas/more, and none of their files, so restoring them would erase the disks they go to and write nothing back but those images.", r.stdout)
        self.assertIn("nothing is erased or written for them, so not those images either, which stay in the backup, and the restored system comes back without their files.", r.stdout)
        self.assertIn("the backup's disk sdk.  The backup has only the images of the volumes nas/blob and nas/more from it, and none of its files: no disk here is erased or written for it, so those images aren't written either (they stay in the backup)", r.stdout)
        # Nothing of the other one is in the backup.
        self.assertIn("the backup's disk sdl.  It holds none of the backup: ", r.stdout)

    def test_no_images_and_an_older_bko_holt_say_what_was_said(self):
        self.plan(self.PROBLEM)
        old = self.run_bash("y\n").stdout
        self.assertIn("holds none of them: nothing on it is in the backup", old)
        self.assertIn("Left out: the backup's disk sdk.  It holds none of the backup: ", old)
        self.plan(dict(self.PROBLEM, images=[]))
        self.assertEqual(self.run_bash("y\n").stdout, old)

    def test_an_image_without_its_name_or_disk_is_still_said(self):
        self.plan(dict(self.PROBLEM, images=[{"what": 1}]))
        r = self.run_bash("y\n")
        self.assertIn("LEFT=sdk\n", r.stdout, r.stdout + r.stderr)
        self.assertIn("it has only images of volumes, and none of its files", r.stdout)
        self.assertIn("The backup has only images of volumes from it", r.stdout)

    def test_a_disk_named_by_a_link(self):
        self.plan(dict(self.PROBLEM, disks=["disk/by-id/ata-DATA_1", "disk/by-path/pci-0000:00:04.0-ata-1.0"]))
        r = self.run_bash("y\n")
        self.assertIn("LEFT=disk/by-id/ata-DATA_1 disk/by-path/pci-0000:00:04.0-ata-1.0\n", r.stdout, r.stdout + r.stderr)


class LeaveOutVg(unittest.TestCase):
    """leave_out_vg_offer (the user, 2027-01-01): load's plan refuses a volume
    group that LVM can't make again, and has the ways to restore the rest
    (leave_out_vg).  Only those are offered, Enter being no, which stops with
    load's refusal; y puts --leave-out-vg on every load."""

    SAYS = "volume group arch was exported (vgexport) when the dump was made"
    GONE = ["volume group arch (UUID UUID-A, on sdb1) isn't made, so these are missing: its volume arch/media, what was mounted at /srv/media",
            "sdb1 is made and left blank"]
    WAY = {"vgs": ["arch"], "groups": [{"name": "arch", "uuid": "UUID-A", "on": ["sdb1"]}], "volumes": ["arch/media"],
           "mounts": ["/srv/media"], "missing": GONE}
    PROBLEM = {"code": "unsupported", "text": SAYS + ": import it on the source", "vg": "arch", "why": "exported", "says": SAYS,
               "leave_out_vg": [WAY], "needed": []}
    TWIN = dict(WAY, vgs=["UUID-B"], groups=[{"name": "arch", "uuid": "UUID-B", "on": ["sdc1", "sdd1"]}], mounts=[], missing=["sdc1 and sdd1 are made and left blank"])
    TWINS = dict(PROBLEM, why="same_name", says="the source has 2 volume groups named arch", leave_out_vg=[dict(WAY, vgs=["UUID-A"]), TWIN])
    NOTE = dict(WAY["groups"][0], code="vg_left_out", text="x", missing=GONE, volumes=["arch/media"], mounts=["/srv/media"])
    HOLT = """#!/bin/bash
# load --json: $FAKE_T/with.json once the line has $FAKE_T/way's words, else
# $FAKE_T/plan.json, exit 4.
echo "$*" >>"$FAKE_T/calls"
if [ "$2" = "--help" ]; then
    [ -e "$FAKE_T/old" ] && echo "usage: bko-holt load LAYOUT [--json]" || echo "usage: bko-holt load LAYOUT [--json] [--leave-out-vg NAME|UUID]..."
    exit 0
fi
case "$* " in *"$(cat "$FAKE_T/way") "*) cat "$FAKE_T/with.json"; exit 0 ;; esac
cat "$FAKE_T/plan.json"
exit 4
"""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-leave-out-vg-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "work").mkdir(mode=0o700)
        exe(t / "bin" / "bko-holt", self.HOLT)
        os.environ["FAKE_T"] = str(t)
        self.funcs = "".join(function(SCRIPT.read_text(), n) for n in ("leave_out_vg_offer", "left_out_vgs"))
        self.layout([{"name": "arch"}])
        self.plans([self.PROBLEM])

    def layout(self, vgs):
        (self.t / "layout.json").write_text(json.dumps({"storage": {"lvm": {"volume_groups": vgs}}}))

    def plans(self, problems, way="--leave-out-vg arch", problems_with=(), notes=(NOTE,)):
        doc = {"format": "bko-holt-plan", "schema": 1, "notes": []}
        (self.t / "plan.json").write_text(json.dumps(dict(doc, problems=list(problems))))
        (self.t / "with.json").write_text(json.dumps(dict(doc, problems=list(problems_with), notes=list(notes))))
        (self.t / "way").write_text(way)

    def run_bash(self, stdin="", given=""):
        t = self.t
        script = f"""set -uo pipefail
export LC_ALL=C
. {LIB}
BIN={t}/bin WORK={t}/work LOG={t}/work/run.log LAYOUT={t}/layout.json
ACCEPT=() LUKSDEF=() LEAVE_OUT_VG=() VG_WORDS=()
LOAD=("$BIN/bko-holt" load "$LAYOUT")
say() {{ printf '%s\\n' "$*" >>"$LOG"; }}
die() {{ echo "DIED: $*"; exit 1; }}
{self.funcs}
{given}
leave_out_vg_offer
echo "LEFT=${{LEAVE_OUT_VG[*]-}} LOAD=${{LOAD[*]:2}} ACCEPT=${{ACCEPT[*]-}} LUKSDEF=${{LUKSDEF[*]-}}"
left_out_vgs
for x in ${{VG_WORDS[@]+"${{VG_WORDS[@]}}"}}; do echo "WORDS=$x"; done
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def calls(self):
        return (self.t / "calls").read_text().splitlines() if (self.t / "calls").exists() else []

    def test_yes_leaves_it_out_of_every_load(self):
        r = self.run_bash("y\n")
        lay = f"{self.t}/layout.json"
        self.assertIn(f"LEFT=arch LOAD={lay} --leave-out-vg arch ACCEPT= LUKSDEF=\n", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"The restore can't go on with one of the backup's volume groups: {self.SAYS}.\n", r.stdout)
        self.assertIn("Everything else can be restored.  Without that group:\n" + "".join(f"  - {x}\n" for x in self.GONE), r.stdout)
        self.assertIn("put the group right there, and back up again", r.stdout)
        # What the confirm screen and the end say, from the plan with it.
        self.assertEqual([l for l in r.stdout.splitlines() if l.startswith("WORDS=")], ["WORDS=" + x for x in self.GONE])
        self.assertEqual(self.calls(), ["load --help", f"load {lay} --json", f"load {lay} --leave-out-vg arch --json", f"load {lay} --leave-out-vg arch --json"],
                         "plans: nothing is written")
        self.assertIn("left out (--leave-out-vg): arch", (self.t / "work" / "run.log").read_text())

    def test_no_is_the_default_and_stops_with_the_refusal(self):
        refusal = f"DIED: bko-holt load's plan refuses: {self.PROBLEM['text']}; nothing was changed\n"
        for answer in ("\n", "n\n", "ERASE\n", ""):
            r = self.run_bash(answer)
            self.assertEqual(r.returncode, 1, answer)
            self.assertTrue(r.stdout.endswith(refusal), (answer, r.stdout, r.stderr))
            self.assertNotIn("--leave-out-vg arch", "\n".join(self.calls()), answer)

    def test_of_two_with_one_name_the_person_picks(self):
        for stdin, uuid, missing in (("1\ny\n", "UUID-A", self.GONE[1]), ("2\ny\n", "UUID-B", self.TWIN["missing"][0])):
            self.plans([self.TWINS], "--leave-out-vg " + uuid)
            # A volume by its name may be the other group's: it stays.
            r = self.run_bash(stdin, "ACCEPT=(arch/media)")
            self.assertIn(f"LEFT={uuid} LOAD={self.t}/layout.json --leave-out-vg {uuid} ACCEPT=arch/media", r.stdout, r.stdout + r.stderr)
            self.assertIn("  1. the one on sdb1, UUID UUID-A, mounted at /srv/media\n  2. the one on sdc1, sdd1, UUID UUID-B, nothing of it was mounted\n", r.stdout)
            said = r.stdout.split("You chose ")[1].split("LEFT=")[0]
            self.assertIn(missing, said)
            self.assertEqual(said.count("made and left blank"), 1, "only the one picked: " + said)
        for stdin in ("\n", "3\n", "0\n", "x\n", "", "2\n", "2\n\n"):
            r = self.run_bash(stdin)
            self.assertEqual(r.returncode, 1, stdin)
            self.assertIn("DIED: bko-holt load's plan refuses: ", r.stdout, stdin)

    def test_two_that_go_together_are_one_way(self):
        both = dict(self.WAY, vgs=["UUID-A", "UUID-B"], groups=self.WAY["groups"] + self.TWIN["groups"])
        self.plans([dict(self.TWINS, leave_out_vg=[both])], "--leave-out-vg UUID-A --leave-out-vg UUID-B")
        r = self.run_bash("y\n")
        self.assertIn(f"LEFT=UUID-A UUID-B LOAD={self.t}/layout.json --leave-out-vg UUID-A --leave-out-vg UUID-B ", r.stdout, r.stdout + r.stderr)
        self.assertIn("Everything else can be restored.  Without those groups:\n", r.stdout)

    def test_one_that_the_system_needs_is_said_and_not_offered(self):
        needed = {"name": "arch", "uuid": "UUID-A", "on": ["sdb1"], "why": "the system's /usr is on it"}
        self.plans([dict(self.TWINS, leave_out_vg=[self.TWIN], needed=[needed])], "--leave-out-vg UUID-B")
        r = self.run_bash("y\n")
        self.assertIn("The one on sdb1 can't be left out: the system's /usr is on it.\n", r.stdout, r.stdout + r.stderr)
        self.assertIn("LEFT=UUID-B ", r.stdout)
        # Alone: nothing to offer, so nothing asked; the plan refuses it, in load's words.
        self.plans([dict(self.PROBLEM, leave_out_vg=[], needed=[needed])])
        r = self.run_bash("y\n")
        self.assertEqual(r.stdout, f"LEFT= LOAD={self.t}/layout.json ACCEPT= LUKSDEF=\n", r.stderr)

    def test_asks_only_what_this_bko_holt_answers(self):
        nothing = f"LEFT= LOAD={self.t}/layout.json ACCEPT= LUKSDEF=\n"
        # Another refusal, and one from before the field.
        self.plans([{"code": "unsupported", "text": "x", "what": "bcache"}, {k: v for k, v in self.PROBLEM.items() if k != "leave_out_vg"}])
        self.assertEqual(self.run_bash("y\n").stdout, nothing)
        # A word that isn't one for the option is no way.
        self.plans([dict(self.PROBLEM, leave_out_vg=[dict(self.WAY, vgs=["-x; rm"])])])
        self.assertEqual(self.run_bash("y\n").stdout, nothing)
        self.plans([self.PROBLEM])
        (self.t / "old").touch()
        self.assertEqual(self.run_bash("y\n").stdout, nothing)
        (self.t / "old").unlink()
        # No volume group in the backup: no plan run for it.
        self.layout([])
        (self.t / "calls").unlink()
        self.assertEqual((self.run_bash("y\n").stdout, self.calls()), (nothing, []))

    def test_each_group_is_a_question_of_its_own(self):
        other = dict(self.PROBLEM, vg="two", says="volume group two was exported", leave_out_vg=[dict(self.WAY, vgs=["two"])])
        self.plans([self.PROBLEM, other], problems_with=[other])
        r = self.run_bash("y\n\n")
        self.assertEqual(r.returncode, 1)
        self.assertIn("volume group two was exported", r.stdout)
        self.assertEqual(r.stdout.count("Without that group:"), 2, r.stdout)

    def test_what_was_accepted_in_the_group_goes(self):
        """load refuses an --accept-empty that names nothing it restores.  The
        device that the group is on stays: its only copy is asked about still."""
        r = self.run_bash("y\n", "ACCEPT=(arch/media sys/root sdb1) LUKSDEF=(arch/media sda3)")
        self.assertIn("ACCEPT=sys/root sdb1 LUKSDEF=sda3\n", r.stdout, r.stdout + r.stderr)

    def test_given_it_asks_nothing(self):
        r = self.run_bash("", "LEAVE_OUT_VG=(arch) LOAD+=(--leave-out-vg arch)")
        self.assertIn(f"LEFT=arch LOAD={self.t}/layout.json --leave-out-vg arch ", r.stdout, r.stdout + r.stderr)
        self.assertNotIn("The restore can't go on", r.stdout)
        self.assertIn("WORDS=" + self.GONE[0], r.stdout)

    def test_option_takes_only_a_name_or_a_uuid(self):
        for bad in ("-x", "x; rm", "/dev/vg0", "vg0/data", ""):
            r = subprocess.run([BASH, str(SCRIPT), "--leave-out-vg", bad], capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 1, bad)
            self.assertIn("[--leave-out-vg NAME|UUID]...", r.stderr, bad)
        for good in ("vg0", "debian-vg", "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff"):
            r = subprocess.run([BASH, str(SCRIPT), "--leave-out-vg", good, "--help"], capture_output=True, text=True, timeout=60)
            self.assertEqual((r.returncode, r.stderr), (0, ""), good)
        self.assertIn("--leave-out-vg NAME|UUID", r.stdout)


class AcceptEmpty(unittest.TestCase):
    """--accept-empty DEV (audit 2026-12-14 list A, entry 4): load's JSON
    plan without the flag says what each DEV holds (only_copy's and
    fs_unrecognised's dev, type, mount, target, by; zfs_stale_pool's dev,
    target, pool, guid, live_guid; lv_unread's lv); the
    words go on the confirm screen, LOAD gets the flag, and y is asked
    before ERASE, Enter being no."""

    ONLY_COPY = {"code": "only_copy", "dev": "sdb2", "target": "sdb", "type": "ext4", "mount": "/srv/archive",
                 "text": "sdb2: its ext4 is on /dev/sdb2 right now, as the dump found it, ... or give --accept-empty sdb2 ..."}
    UNRECOGNISED = {"code": "fs_unrecognised", "dev": "sda4", "mount": "/srv/old", "type": "reiserfs", "by": "fstab",
                    "text": "sda4: nothing bko-holt recognises is on it ... or give --accept-empty sda4 ..."}
    ROOT = {"code": "fs_unrecognised", "dev": "sda3", "mount": "/", "type": "reiserfs", "by": "fstab", "text": "sda3: ... no flag allows this"}
    UNREAD = {"code": "lv_unread", "lv": "vg0/scratch", "bytes": 8 << 30, "text": "thin LV vg0/scratch ..."}
    STALE = {"code": "zfs_stale_pool", "dev": "vdc1", "target": "vdd", "pool": "rpool", "guid": "9999999999999999999",
             "live_guid": "15105800815207446011", "text": "vdc1: the exported ZFS pool rpool (GUID 9999999999999999999) ... or give --accept-empty vdc1 ..."}

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-accept-empty-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "work").mkdir(mode=0o700)
        exe(t / "bin" / "bko-holt", FAKE_HOLT)
        os.environ["FAKE_T"] = str(t)
        self.funcs = "".join(function(SCRIPT.read_text(), n) for n in ("accept_empty_words", "accept_empty_screen", "accept_empty_confirm"))

    def plan(self, *problems):
        (self.t / "plan.json").write_text(json.dumps({"format": "bko-holt-plan", "schema": 1, "problems": list(problems)}))

    def run_bash(self, accept, stdin="", then="accept_empty_words"):
        t = self.t
        acc = " ".join(f"'{a}'" for a in accept)
        script = f"""set -uo pipefail
export LC_ALL=C
. {LIB}
BIN={t}/bin WORK={t}/work LOG={t}/work/run.log REASON=
ACCEPT=({acc}) ACC_WORDS=() ACC_HOW=()
LOAD=("$BIN/bko-holt" load {t}/layout.json --target /mnt/bko-target --map sdb=/dev/sdb --erase /dev/sdb)
say() {{ printf '%s\n' "$*" >>"$LOG"; }}
die() {{ echo "DIED: $*"; exit 1; }}
trap 'echo "EXIT REASON=$REASON"' EXIT
{self.funcs}
{then}
echo "LOAD=${{LOAD[*]}}"
for x in ${{ACC_WORDS[@]+"${{ACC_WORDS[@]}}"}}; do echo "WORDS=$x"; done
"""
        exe(t / "s.sh", script)
        return subprocess.run([BASH, str(t / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def calls(self):
        return (self.t / "calls").read_text().splitlines() if (self.t / "calls").exists() else []

    def words(self, r):
        return [l[6:] for l in r.stdout.splitlines() if l.startswith("WORDS=")]

    def test_an_only_copy_in_a_group_left_out(self):
        p = {"code": "only_copy", "dev": "sdb3", "target": "sdb", "type": "LVM2_member", "container": "LVM2_member", "vg": "arch",
             "volumes": ["arch/media", "arch/old"], "text": "x"}
        ends = "  The restore erases it and puts nothing of it back.  To keep it, answer no and copy off what it holds."
        for extra, where in (({}, "It is on /dev/sdb now, and that may be the only copy."),
                             ({"unread": "sdb can't be read"}, "It isn't known whether that is still on /dev/sdb: sdb can't be read.  This may be the only copy.")):
            self.plan(dict(p, **extra))
            r = self.run_bash(["sdb3"], then="accept_empty_words; accept_empty_screen")
            self.assertEqual(self.words(r), [f"sdb3 held the volume group arch, which is left out.  The backup has nothing of arch/media, arch/old.  {where}{ends}"], r.stdout + r.stderr)
            self.assertIn("Erased (--accept-empty): sdb3 held", r.stdout)

    def test_each_refusal_in_plain_words_and_the_flag_on_load(self):
        self.plan({"code": "key_needed", "text": "x"}, self.ONLY_COPY, self.UNRECOGNISED, self.UNREAD)
        r = self.run_bash(["sdb2", "sda4", "vg0/scratch"])
        load = f"{self.t}/bin/bko-holt load {self.t}/layout.json --target /mnt/bko-target --map sdb=/dev/sdb --erase /dev/sdb"
        # The plan asked without the flag; then LOAD has it, for each.
        self.assertEqual(self.calls(), [f"load {self.t}/layout.json --target /mnt/bko-target --map sdb=/dev/sdb --erase /dev/sdb --json"])
        self.assertIn(f"LOAD={load} --accept-empty sdb2 --accept-empty sda4 --accept-empty vg0/scratch\n", r.stdout, r.stdout + r.stderr)
        w = self.words(r)
        self.assertEqual(len(w), 3, r.stdout)
        self.assertEqual(w[0], "sdb2 (ext4, listed in fstab for /srv/archive) is on /dev/sdb now, and that is its only copy: it was mounted nowhere when the backup was made, so the backup has none of its files.  The restore erases it and makes it anew, EMPTY: its files are lost.")
        self.assertTrue(w[1].startswith("sda4 (reiserfs, mounted at /srv/old) holds something bko-holt doesn't recognise, so none of its files are in the backup.  It comes back EMPTY and is not mounted"), w[1])
        self.assertIn("The restored fstab still names it", w[1])
        self.assertEqual(w[2], "the LV vg0/scratch wasn't active when the backup's layout was made, so its content isn't in the backup.  It comes back EMPTY.")
        self.assertIn("--accept-empty: sdb2 (ext4", (self.t / "work" / "run.log").read_text())

    def test_a_pool_in_plain_words(self):
        """only_copy with datasets (the one rule, 2026-12-28): by the pool's device, its
        name, or that of a volume or dataset, which is also for those below it."""
        sets = [{"name": n, "kind": k, "bytes": None} for n, k in (("rpool/data/vm-1", "volume"), ("rpool/data/vm-2", "volume"), ("rpool/old", "filesystem"))]
        pool = {"code": "only_copy", "text": "x", "dev": "vda3", "target": "sdb", "type": "zfs", "mount": "", "why": "datasets", "way": None, "pool": "rpool", "guid": "7", "datasets": sets}
        self.plan(pool)
        r = self.run_bash(["vda3", "rpool", "rpool/data", "rpool/old", "rpool/dat"], then="accept_empty_words; accept_empty_screen")
        nor = "a backup has files, not volumes such as a virtual machine's disk, nor a dataset that was mounted nowhere"
        many = "The pool is on /dev/sdb now, and that is their only copy.  The restore makes them anew, EMPTY, and without snapshots: what they hold is lost.  To keep it, answer no and copy off what they hold."
        w = self.words(r)
        self.assertEqual(w[0], f"ZFS pool rpool has what the backup lacks ({nor}): rpool/data/vm-1, rpool/data/vm-2, rpool/old.  {many}", r.stdout + r.stderr)
        self.assertEqual(w[1], w[0])
        self.assertEqual(w[2], f"ZFS pool rpool has what the backup lacks ({nor}): rpool/data/vm-1, rpool/data/vm-2.  {many}")
        self.assertIn("): rpool/old.  The pool is on", w[3])
        self.assertIn("what it holds is lost.", w[3])
        self.assertTrue(w[4].startswith("rpool/dat comes back without the files"), w[4])
        self.assertIn("Comes back without the files the backup doesn't have (--accept-empty): ZFS pool rpool", r.stdout)
        self.plan({**pool, "way": "mount it", "datasets": sets[2:], "undated": True})
        w = self.words(self.run_bash(["vda3"]))
        self.assertIn("lacks (mounted nowhere when the backup was made): rpool/old.  The pool is on /dev/sdb now.  It can't be told whether that is the old one, or one that an earlier restore made: this may be its only copy.", w[0])
        self.assertTrue(w[0].endswith("answer no and mount it, then back up again, or copy off what it holds."), w[0])
        # One that another mount hid, with the way that load gives.
        self.plan({**pool, "way": "unmount what hides it", "datasets": [{**sets[2], "hidden": True}]})
        w = self.words(self.run_bash(["rpool"]))
        self.assertIn("lacks (mounted nowhere, or hidden by another mount, when the backup was made): rpool/old.", w[0])
        self.assertIn("answer no and unmount what hides it, then back up again,", w[0])
        self.plan({**pool, "unread": "sdb1 can't be read"})
        self.assertIn("It isn't known whether the pool is still on /dev/sdb: sdb1 can't be read.  This may be their only copy.", self.words(self.run_bash(["rpool"]))[0])
        # One of a pool that the stick didn't open, with a volume or without.
        self.plan({**pool, "beside": True, "way": "export the pool on the rescue stick (`zpool export rpool`)", "datasets": sets[2:]})
        w = self.words(self.run_bash(["rpool"]))
        self.assertIn("lacks (the rescue stick that made the backup hadn't opened this pool): rpool/old.", w[0])
        self.assertTrue(w[0].endswith("answer no and export the pool on the rescue stick (`zpool export rpool`), then back up again, or copy off what it holds."), w[0])
        self.plan({**pool, "beside": True})
        w = self.words(self.run_bash(["rpool"]))
        self.assertIn("lacks (a backup has files, not volumes such as a virtual machine's disk, and the rescue stick that made the backup hadn't opened this pool): ", w[0])
        # By any device of it, and however many it has: each is named, and what a yes
        # does comes last, where it is on the screen.
        many = [{"name": f"rpool/data/vm-{i}-disk-0", "kind": "volume", "bytes": None} for i in range(300)]
        self.plan({**pool, "names": ["vda3", "vdb3", "vault"], "datasets": many})
        w = self.words(self.run_bash(["vdb3", "vault"]))
        self.assertIn("): " + ", ".join(x["name"] for x in many) + ".  The pool is on", w[0])
        self.assertTrue(w[0].endswith("what they hold is lost.  To keep it, answer no and copy off what they hold."), w[0])
        self.assertEqual(w[1], w[0])

    def test_what_bko_holt_does_not_recognise_in_plain_words(self):
        """only_copy with unrecognised (BitLocker, ReiserFS; the user, 2026-12-28):
        nothing is made in its place, and nothing says to mount it."""
        p = {"code": "only_copy", "text": "x", "dev": "sda3", "target": "sdb", "type": "BitLocker", "mount": "", "why": "unmounted", "way": None, "unrecognised": True}
        held = "sda3 (BitLocker) held something that bko-holt doesn't recognise, and nothing had it mounted or open when the backup was made, so the backup has nothing of it.  "
        end = " its only copy.  The restore erases it and puts nothing of it back.  To keep it, answer no and copy off what it holds, or back it up another way."
        for more, where in (({}, "It is on /dev/sdb now, and that is"),
                            ({"undated": True}, "Something like that is on /dev/sdb now, and this may be"),
                            ({"unread": "sdb3 can't be read"}, "It isn't known whether that is still on /dev/sdb: sdb3 can't be read.  This may be")):
            self.plan({**p, **more})
            r = self.run_bash(["sda3"], "y\n", then="accept_empty_words; accept_empty_screen; accept_empty_confirm")
            self.assertEqual(self.words(r)[0], held + where + end, r.stdout + r.stderr)
            self.assertIn("Erased (--accept-empty): sda3 (BitLocker)", r.stdout)
            self.assertIn("--accept-empty: restoring with everything on sda3 erased\n", (self.t / "work" / "run.log").read_text())
        # Mounted, where a backup is of the system's own partitions only.
        self.plan({**p, "why": "own_tree"})
        w = self.words(self.run_bash(["sda3"]))[0]
        self.assertIn("doesn't recognise.  A backup of this system holds the system's own partitions only, and sda3 isn't one of them, so the backup has none of its files.  It is on", w)
        self.assertTrue(w.endswith(end), w)
        self.assertNotIn("anew", w)

    def test_a_type_that_backotter_does_not_restore_in_plain_words(self):
        """only_copy with left_empty (NTFS, exFAT; the user, 2026-12-28)."""
        self.plan({"code": "only_copy", "text": "x", "dev": "sda3", "target": "sdb", "type": "ntfs", "mount": "", "why": "unmounted", "way": None, "left_empty": True})
        r = self.run_bash(["sda3"], "y\n", then="accept_empty_words; accept_empty_screen; accept_empty_confirm")
        self.assertEqual(self.words(r), ["sda3 (ntfs) is a filesystem that BackOtter doesn't restore, and nothing had it mounted or open when the backup was made, so the backup has nothing of it.  It is on /dev/sdb now, and that is its only copy.  The restore erases it and puts nothing of it back.  To keep it, answer no and copy off what it holds, or back it up another way."], r.stdout + r.stderr)
        self.assertIn("Erased (--accept-empty): sda3 (ntfs)", r.stdout)

    def test_a_seed_device_in_plain_words(self):
        """only_copy with seed_of (QA 66), a btrfs's seed device: the backup
        has the files, as the btrfs built on it shows them."""
        self.plan({"code": "only_copy", "text": "x", "dev": "vdc", "type": "btrfs", "seed_of": "aa85a81f-bb6b-4fdb-84eb-b84cab324975"})
        r = self.run_bash(["vdc"])
        self.assertIn("--accept-empty vdc\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.words(r), [
            "vdc is a seed device: another btrfs is built on it, and the restore does not build that again.  All the files go to the drive that was added, which must have room for them, and vdc comes back EMPTY.  What was changed or deleted since is on vdc alone: on the old disk itself, the restore erases it.",
        ], r.stdout + r.stderr)

    def test_a_seed_device_is_asked_about_as_what_it_is(self):
        """The question for one whose files the backup has doesn't say that they
        are lost; with why, the backup hasn't them all either, and nothing says
        that they go to the added drive.  Enter stops."""
        seed = {"code": "only_copy", "text": "x", "dev": "vdc", "type": "btrfs", "seed_of": "aa85a81f-bb6b-4fdb-84eb-b84cab324975"}
        then = "accept_empty_words; accept_empty_screen; accept_empty_confirm"
        self.plan(seed)
        r = self.run_bash(["vdc"], "y\n", then=then)
        self.assertIn("LOAD=", r.stdout, r.stderr)
        self.assertIn("Comes back EMPTY (--accept-empty): vdc is a seed device", r.stdout)
        self.assertIn("answer: y\n--accept-empty: restoring with the seed device vdc EMPTY, its files on the drive that was added\n", (self.t / "work" / "run.log").read_text())
        r = self.run_bash(["vdc"], "\n", then=then)
        self.assertIn("EXIT REASON=not confirmed; nothing was changed", r.stdout)
        self.assertNotIn("LOAD=", r.stdout)
        for why, lacks, of in (
            ("hidden", "When the backup was made, something else was mounted over it and hid it, so the backup has none of its files", "their only copy"),
            ("hidden_part", "When the backup was made, something else was mounted over some of its files and hid them, so the backup has only part of them", "the only copy of those it doesn't have"),
            ("part", "When the backup was made, only part of it was mounted, so the backup has only part of its files", "the only copy of those it doesn't have"),
            ("own_tree", "A backup of this system holds the system's own partitions only, and vdc isn't one of them, so the backup has none of its files", "their only copy"),
            ("left_out", "The backup has none of its files, or not all of them", "the only copy of those it doesn't have"),
        ):
            self.plan({**seed, "why": why, "way": None})
            r = self.run_bash(["vdc"], "y\n", then=then)
            self.assertEqual(self.words(r), [
                f"vdc is a seed device: another btrfs is built on it, and the restore does not build that again: vdc comes back EMPTY.  {lacks}.  On the old disk itself, the restore erases vdc, and this may be {of}: copy off what it holds first.",
            ], r.stdout + r.stderr)
            self.assertIn("Comes back EMPTY (--accept-empty): vdc is a seed device", r.stdout)
            self.assertIn("--accept-empty: restoring with vdc EMPTY, the files on them lost\n", (self.t / "work" / "run.log").read_text())

    def test_a_seed_device_of_several(self):
        """seed_of names each btrfs built on it: one line and one yes for all,
        and with why, which may be of one only, no word that all their files
        are in the backup, or that none is."""
        seed = {"code": "only_copy", "text": "x", "dev": "vdc", "type": "btrfs", "seed_of": "aa85a81f-bb6b-4fdb-84eb-b84cab324975 5d1f3c62-0b7a-4a1e-9f0e-6c2d9b1a7e44"}
        then = "accept_empty_words; accept_empty_screen; accept_empty_confirm"
        for more, words, asked in (
            ({}, "vdc is a seed device: several btrfs are built on it, and the restore does not build those again.  All the files of each go to the drive that was added for it, which must have room for them, and vdc comes back EMPTY.  What was changed or deleted since is on vdc alone: on the old disk itself, the restore erases it.",
             "with the seed device vdc EMPTY, its files on the drives that were added"),
            ({"why": "hidden", "way": "unmount what hides it"}, "vdc is a seed device: several btrfs are built on it, and the restore does not build those again: vdc comes back EMPTY.  The backup has none of its files, or not all of them.  On the old disk itself, the restore erases vdc, and this may be the only copy of those it doesn't have: copy off what it holds first.",
             "with vdc EMPTY, the files on them lost"),
        ):
            self.plan({**seed, **more})
            r = self.run_bash(["vdc"], "y\n", then=then)
            self.assertEqual(self.words(r), [words], r.stdout + r.stderr)
            self.assertIn(f"Comes back EMPTY (--accept-empty): {words}\n", r.stdout)
            self.assertIn(f"answer: y\n--accept-empty: restoring {asked}\n", (self.t / "work" / "run.log").read_text())

    def test_an_old_pool_in_plain_words(self):
        """zfs_stale_pool (audit 2026-12-14 list A, entry 6; A14): its dev,
        target, pool and both GUIDs."""
        self.plan(self.STALE, dict(self.STALE, dev="vdb1", target=None, pool=None, guid=None, live_guid=None))
        r = self.run_bash(["vdc1", "vdb1"])
        self.assertIn("--accept-empty vdc1 --accept-empty vdb1\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.words(r), [
            "vdc1 on /dev/vdd holds an old ZFS pool named rpool (GUID 9999999999999999999).  It is not the rpool that the backup has (GUID 15105800815207446011): it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
            "vdb1 holds an old ZFS pool.  It is not the pool that the backup has: it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
        ], r.stdout + r.stderr)

    def test_an_old_pool_in_a_container_in_plain_words(self):
        """zfs_stale_pool for a pool on LUKS or md (review-today P-5): its
        container and where it is."""
        self.plan(dict(self.STALE, dev="dm-3", container="crypto_LUKS", container_at="vdd2"),
                  dict(self.STALE, dev="md9", target=None, pool=None, guid=None, live_guid=None, container="linux_raid_member"),
                  dict(self.STALE, dev="dm-7", target=None, pool=None, guid=None, live_guid=None, container="x", container_at=None))
        r = self.run_bash(["dm-3", "md9", "dm-7"])
        self.assertIn("--accept-empty dm-3 --accept-empty md9 --accept-empty dm-7\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.words(r), [
            "dm-3 (in a LUKS container on /dev/vdd2) on /dev/vdd holds an old ZFS pool named rpool (GUID 9999999999999999999).  It is not the rpool that the backup has (GUID 15105800815207446011): it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
            "md9 (in an md (software RAID) array) holds an old ZFS pool.  It is not the pool that the backup has: it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
            "dm-7 (in a container) holds an old ZFS pool.  It is not the pool that the backup has: it wasn't imported when the backup was made, so the backup has none of its data.  The restore erases it: its data is lost.",
        ], r.stdout + r.stderr)

    def test_what_may_be_there_in_plain_words(self):
        """only_copy's and zfs_stale_pool's unread, only_copy's undated
        (2026-12-22): why it isn't known, never that it is there."""
        why = "vdd can't be read at byte 0 (Input/output error (os error 5))"
        self.plan(dict(self.ONLY_COPY, unread=why), dict(self.ONLY_COPY, dev="sdb3", type="vfat", mount="", undated=True), dict(self.STALE, unread=why))
        r = self.run_bash(["sdb2", "sdb3", "vdc1"])
        self.assertIn("--accept-empty sdb2 --accept-empty sdb3 --accept-empty vdc1\n", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.words(r), [
            f"It isn't known whether sdb2 is still on /dev/sdb: {why}.  It was mounted nowhere when the backup was made, so the backup has nothing of it, and this may be the only copy.  The restore erases that disk: what was on it is lost.",
            "sdb3 (vfat) is on /dev/sdb now.  It can't be told whether that is the old one, with its files, or one that an earlier restore made, empty.  It was mounted nowhere when the backup was made, so the backup has none of its files, and this may be their only copy.  The restore erases it and makes it anew, EMPTY: its files are lost.",
            f"It isn't known whether the old ZFS pool rpool of vdc1 is still on /dev/vdd: {why}.  It was not imported when the backup was made, so the backup has nothing of it, and this may be the only copy.  The restore erases that disk: what was on it is lost.",
        ], r.stdout + r.stderr)

    def test_several_lvs_in_one_problem(self):
        """only_copy of several LVs (2026-12-25): each one's own is in
        `lvs`, with its words and its place among the empty or the others."""
        lv = dict(self.ONLY_COPY, mount="", undated=True, why="unmounted", way="mount it")
        a, b = dict(lv, dev="pve/vm-100-disk-0"), dict(lv, dev="pve/vm-101-disk-0")
        c = dict(lv, dev="pve/data", type="xfs", why="part", way="mount it whole")
        self.plan(dict(a, text="3 LVs ...", lvs=[a, b, c]))
        names = [x["dev"] for x in (a, b, c)]
        r = self.run_bash(names, "y\n", then="accept_empty_words; accept_empty_confirm")
        w = self.words(r)
        for name, words in zip(names, w, strict=True):
            self.assertTrue(words.startswith(f"{name} ("), words)
            self.assertIn("It can't be told whether that is the old one, with its files, or one that an earlier restore made", words)
        self.assertIn("It was mounted nowhere when the backup was made", w[1])
        self.assertIn("only part of it was mounted", w[2])
        self.assertTrue(w[2].endswith("  To keep them, answer no, mount it whole, then back up again, or copy off what it holds."), w[2])
        self.assertNotIn("To keep them", w[0] + w[1])
        self.assertIn("--accept-empty: restoring with pve/vm-100-disk-0 pve/vm-101-disk-0 EMPTY, the files on them lost, and without the files the backup doesn't have of pve/data, those files lost\n", (self.t / "work" / "run.log").read_text())

    def test_a_boot_area_in_plain_words(self):
        """boot_area_missing (2026-12-22): its dev, what, why, boots,
        loader and again; the question says boot files or code, not files
        lost, and names what comes back empty apart."""
        esp = {"code": "boot_area_missing", "dev": "vdb2", "what": "esp", "why": "unread", "boots": "unsure", "loader": False,
               "again": "before the first start by UEFI, put its boot loader (EFI/BOOT/BOOTX64.EFI) there", "text": "vdb2: ..."}
        self.plan(esp, dict(esp, dev="dk0", why="too_big", boots="yes", loader=True, again=None),
                  dict(esp, dev="vda", what="boot_areas", boots="no", again=None),
                  dict(esp, dev="vtbd0p1", what="boot_code", boots="yes", again=None), self.ONLY_COPY)
        r = self.run_bash(["vdb2", "dk0", "vda", "vtbd0p1"], "y\n", then="accept_empty_words; accept_empty_confirm")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.words(r), [
            "vdb2: its boot files (an EFI system partition mounted nowhere) aren't in the backup: it couldn't be read when the backup was made.  It comes back EMPTY.  The restored system MAY NOT START until its boot loader is put back.  After the restore, before the first start by UEFI, put its boot loader (EFI/BOOT/BOOTX64.EFI) there.",
            "dk0: its boot files (an EFI system partition mounted nowhere) aren't in the backup: it was too big to keep.  The restore makes it anew with this system's own boot loader: any other files it had are lost.",
            "vda: its boot code isn't in the backup: it couldn't be read when the backup was made.  The restore writes none there.  Nothing else starts this system: THE RESTORED DISK WILL NOT START.",
            "vtbd0p1: its boot code isn't in the backup: it couldn't be read when the backup was made.  The restore writes none there.  The old machine started without it.",
        ], r.stdout + r.stderr)
        self.assertIn("--accept-empty: restoring without the boot files or boot code of vdb2 dk0 vda vtbd0p1\n", (self.t / "work" / "run.log").read_text())
        r = self.run_bash(["sdb2", "vda"], "y\n", then="accept_empty_words; accept_empty_confirm")
        self.assertIn("--accept-empty: restoring with sdb2 EMPTY, the files on them lost, and without the boot files or boot code of vda\n", (self.t / "work" / "run.log").read_text())
        r = self.run_bash(["vda"], "\n", then="accept_empty_words; accept_empty_confirm")
        self.assertEqual(r.returncode, 1)

    def test_no_refusal_or_root_gives_plainer_words(self):
        self.plan(self.ROOT)
        r = self.run_bash(["sda3", "sdz9"])
        # (Which case it is isn't known: true of any.)
        self.assertEqual(self.words(r), ["sda3 comes back without the files the backup doesn't have, EMPTY if it has none (the plan below says how).",
                                         "sdz9 comes back without the files the backup doesn't have, EMPTY if it has none (the plan below says how)."], r.stdout + r.stderr)
        self.assertIn("--accept-empty sda3 --accept-empty sdz9\n", r.stdout)

    def test_nothing_without_the_option(self):
        self.plan(self.ONLY_COPY)
        r = self.run_bash([], then="accept_empty_words; accept_empty_confirm")
        self.assertEqual(self.calls(), [], "no plan run")
        self.assertNotIn("--accept-empty", r.stdout)
        self.assertEqual(self.words(r), [])

    def test_y_goes_on_enter_stops(self):
        self.plan(self.ONLY_COPY)
        r = self.run_bash(["sdb2"], "y\n", then="accept_empty_words; accept_empty_confirm")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("LOAD=", r.stdout)
        for answer in ("\n", "n\n", "no\n", "ERASE\n"):
            r = self.run_bash(["sdb2"], answer, then="accept_empty_words; accept_empty_confirm")
            self.assertEqual(r.returncode, 1, answer)
            self.assertNotIn("LOAD=", r.stdout, answer)
            self.assertIn("EXIT REASON=not confirmed; nothing was changed", r.stdout, answer)

    ON = "sdb2 (ext4, listed in fstab for /srv/archive) is on /dev/sdb now, and "
    EMPTY = "The restore erases it and makes it anew, EMPTY: its files are lost."
    LESS = "The restore erases it and makes it anew without them: they are lost."
    COPY = "  To keep them, answer no and copy off what it holds, or back it up another way"
    NOWHERE = "that is its only copy: it was mounted nowhere when the backup was made, so the backup has none of its files.  "

    def only_copy(self, **more):
        """The words for ONLY_COPY with MORE, and all that is on the screen up
        to the answer (y) and in the log."""
        self.plan(dict(self.ONLY_COPY, **more))
        r = self.run_bash(["sdb2"], "y\n", then="accept_empty_words; accept_empty_screen; accept_empty_confirm")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        [w] = self.words(r)
        log = (self.t / "work" / "run.log").read_text().splitlines()[-1]
        return w, r.stdout + r.stderr, log

    def test_only_copy_says_why_the_backup_has_not_its_files(self):
        """`why` and `way`: what is said is true of that case, and how to
        keep the files helps in it."""
        one = "mount one of the two elsewhere instead"
        hid = "that is its only copy: when the backup was made, something else was mounted over it and hid it, so the backup has none of its files.  "
        for why, way, says, back, keep in (
            ("unmounted", "mount it", self.NOWHERE, self.EMPTY, ""),
            ("unmounted", None, self.NOWHERE, self.EMPTY, ""),
            ("hidden", one, hid, self.LESS, f"  To keep them, answer no, {one}, then back up again, or copy off what it holds."),
            ("hidden", None, hid, self.LESS, self.COPY + "."),
            ("hidden_part", "unmount what hides it",
             "the backup has only part of its files: when it was made, something else was mounted over some of them and hid them.  This is the only copy of the files the backup doesn't have.  ",
             self.LESS, "  To keep them, answer no, unmount what hides it, then back up again, or copy off what it holds."),
            ("part", "mount it whole",
             "the backup has only part of its files: when it was made, only part of it was mounted.  This is the only copy of the files the backup doesn't have.  ",
             self.LESS, "  To keep them, answer no, mount it whole, then back up again, or copy off what it holds."),
            ("part", "mount its subvolume @old",
             "the backup has only part of its files: when it was made, only part of it was mounted.  This is the only copy of the files the backup doesn't have.  ",
             self.LESS, "  To keep them, answer no, mount its subvolume @old, then back up again, or copy off what it holds."),
            ("own_tree", None,
             "that is its only copy: a backup of this system holds the system's own partitions only, and sdb2 isn't one of them.  So the backup has none of its files, though it was mounted.  ",
             self.EMPTY, self.COPY + ": a new backup of this system wouldn't have them either."),
            # One this doesn't know, whatever its way is.
            ("something_new", "do this", "the backup has none of its files, or not all of them.  This is the only copy of the files the backup doesn't have.  ", self.LESS, self.COPY + "."),
            (None, None, "the backup has none of its files, or not all of them.  This is the only copy of the files the backup doesn't have.  ", self.LESS, self.COPY + "."),
        ):
            with self.subTest(why=why, way=way):
                w, screen, log = self.only_copy(why=why, way=way)
                self.assertEqual(w, self.ON + says + back + keep)
                self.assertEqual("mounted nowhere" in screen, why == "unmounted", screen)
                if back == self.EMPTY:
                    self.assertIn("\nComes back EMPTY (--accept-empty): sdb2 (ext4", "\n" + screen)
                    self.assertTrue(log.endswith("--accept-empty: restoring with sdb2 EMPTY, the files on them lost"), log)
                else:
                    self.assertNotIn("EMPTY", screen)
                    self.assertIn("\nComes back without the files the backup doesn't have (--accept-empty): sdb2 (ext4", "\n" + screen)
                    self.assertTrue(log.endswith("--accept-empty: restoring without the files the backup doesn't have of sdb2, those files lost"), log)

    def test_only_copy_of_an_md_array_names_its_partitions(self):
        """Those that were mounted nowhere; the backup may have the others."""
        md = {"code": "only_copy", "text": "x", "dev": "md0", "target": "sdb", "type": "", "mount": "", "container": "linux_raid_member"}
        for parts, more, says in (
            (["md0p2 (ext4)"], {"container_at": "sdb1"},
             "md0 is an md (software RAID) array.  Its partition md0p2 (ext4) was mounted nowhere when the backup was made, so the backup has none of the files on it.  "
             "md0 is on /dev/sdb now, and that is their only copy.  The restore makes md0 anew without partitions, and may erase what was on it.  "
             "To keep those files, answer no, mount it, then back up again, or copy off what it holds."),
            (["md0p2 (ext4)", "md0p3 (xfs)"], {"unread": "sdb1 can't be read"},
             "md0 is an md (software RAID) array.  Its partitions md0p2 (ext4), md0p3 (xfs) were mounted nowhere when the backup was made, so the backup has none of the files on them.  "
             "It isn't known whether md0 is still on /dev/sdb: sdb1 can't be read.  This may be their only copy.  The restore makes md0 anew without partitions, and may erase what was on them.  "
             "To keep those files, answer no, mount them, then back up again, or copy off what they hold."),
            # On a data disk of a system that is backed up as its own partitions.
            (["md0p2 (ext4)"], {"why": "unmounted", "way": None, "undated": True},
             "md0 is an md (software RAID) array.  Its partition md0p2 (ext4) isn't the system's own, and the backup holds only what is, so the backup has none of the files on it.  "
             "md0 is on /dev/sdb now.  It can't be told whether that is the old one, or one that an earlier restore made: this may be their only copy.  The restore makes md0 anew without partitions, and may erase what was on it.  "
             "To keep those files, answer no, copy off what it holds, or back it up another way: a new backup of this system wouldn't have it, mounted or not."),
            # One of them was mounted.
            (["md0p2 (ext4)", "md0p1 (ext4, mounted at /srv)"], {"why": "unmounted", "way": None, "container_at": "sdb1"},
             "md0 is an md (software RAID) array.  Its partitions md0p2 (ext4), md0p1 (ext4, mounted at /srv) aren't the system's own, and the backup holds only what is, so the backup has none of the files on them.  "
             "md0 is on /dev/sdb now, and that is their only copy.  The restore makes md0 anew without partitions, and may erase what was on them.  "
             "To keep those files, answer no, copy off what they hold, or back them up another way: a new backup of this system wouldn't have them, mounted or not."),
        ):
            self.plan(dict(md, partitions=parts, **more))
            r = self.run_bash(["md0"], "y\n", then="accept_empty_words; accept_empty_screen; accept_empty_confirm")
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertEqual(self.words(r), [says])
            self.assertIn("\nComes back without the files the backup doesn't have (--accept-empty): md0 is an md", "\n" + r.stdout)
            self.assertIn("--accept-empty md0\n", r.stdout)

    def test_only_copy_of_a_closed_container_on_an_lv(self):
        self.plan({"code": "only_copy", "text": "x", "dev": "nas/vault", "target": "sdb", "type": "crypto_LUKS", "mount": "",
                   "why": "unmounted", "way": "open it (cryptsetup open) and mount it", "undated": True})
        r = self.run_bash(["nas/vault"], "y\n", then="accept_empty_words; accept_empty_confirm")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        [w] = self.words(r)
        self.assertTrue(w.startswith("nas/vault (crypto_LUKS) is on /dev/sdb now.  It can't be told whether that is the old one"), w)
        self.assertIn("It was mounted nowhere when the backup was made, so the backup has none of its files", w)
        self.assertIn("--accept-empty nas/vault\n", r.stdout)

    def test_only_copy_of_lvs_beside_an_own_tree(self):
        """On KDE Linux and its like (2026-12-28), beside a virtual machine's
        volume: a LUKS container, an md member and an ext4, in one problem."""
        lv = {"code": "only_copy", "text": "x", "target": "sdb", "mount": "", "why": "unmounted", "way": None, "undated": True}
        lvs = [dict(lv, dev="nas/vault", type="crypto_LUKS"), dict(lv, dev="nas/member", type="linux_raid_member"),
               dict(lv, dev="nas/data", type="ext4")]
        self.plan(dict(lvs[0], lvs=lvs))
        names = [x["dev"] for x in lvs]
        r = self.run_bash(names, "y\n", then="accept_empty_words; accept_empty_screen; accept_empty_confirm")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for x, w in zip(lvs, self.words(r), strict=True):
            self.assertTrue(w.startswith(f"{x['dev']} ({x['type']}) is on /dev/sdb now."), w)
            self.assertIn("It was mounted nowhere when the backup was made, so the backup has none of its files", w)
            self.assertNotIn("then back up again", w)
        self.assertIn("--accept-empty nas/vault --accept-empty nas/member --accept-empty nas/data\n", r.stdout)

    def test_only_copy_of_an_older_bko_holt_says_what_was_said(self):
        w, screen, _ = self.only_copy()
        self.assertEqual(w, self.ON + self.NOWHERE + self.EMPTY)
        self.assertEqual(self.only_copy(why="unmounted", way="mount it")[0], w)

    def test_the_question_is_true_of_all_that_are_named(self):
        """One that comes back empty and one that may not: the heading of each
        is its own, and the question says of each what is lost."""
        self.plan(dict(self.ONLY_COPY, why="hidden", way="mount it elsewhere"), self.UNRECOGNISED)
        script = "accept_empty_words; accept_empty_screen; read() { [[ $1 == -r && $2 == -p ]] && echo \"ASKS=$3\"; printf -v \"$4\" %s y; }; accept_empty_confirm"
        for accept, asks in ((["sdb2", "sda4"], "Restore with sda4 EMPTY, the files on them lost, and without the files the backup doesn't have of sdb2, those files lost?"),
                             (["sda4"], "Restore with sda4 EMPTY, the files on them lost?")):
            r = self.run_bash(accept, then=script)
            self.assertIn(f"ASKS={asks}  y: yes   Enter: no \n", r.stdout, r.stdout + r.stderr)
            self.assertIn("\nComes back EMPTY (--accept-empty): sda4 (reiserfs", r.stdout)
            self.assertEqual("\nComes back without the files the backup doesn't have (--accept-empty): sdb2 (ext4" in r.stdout, "sdb2" in accept)

    def test_a_plan_that_cannot_be_read_claims_no_case(self):
        """Nor where nothing could be said at all (no python3)."""
        script = "accept_empty_words; accept_empty_screen; accept_empty_confirm"
        for then in (script, "python3() { return 1; }; " + script):
            (self.t / "plan.json").write_text("not JSON")
            r = self.run_bash(["sdb2"], "y\n", then=then)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertNotIn("Comes back EMPTY", r.stdout)
            log = (self.t / "work" / "run.log").read_text()
            self.assertIn("--accept-empty: restoring without the files the backup doesn't have of sdb2, those files lost", log)

    def test_option_takes_only_layout_names(self):
        for bad in ("-x", "x; rm -rf /", "/dev/sdb2", "a//c", "a/-b", "a/", "/", ""):
            r = subprocess.run([BASH, str(SCRIPT), "--accept-empty", bad], capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 1, bad)
            self.assertIn("usage: bko-stick-restore", r.stderr, bad)
            self.assertIn("[--accept-empty DEV]...", r.stderr)
        # A disk that dump --disk was given by a link, or an image.
        for good in ("sdb2", "vg0/data", "disk/by-id/ata-X_1-part1", "disk/by-path/pci-0000:00:04.0-ata-1.0p2", "/srv/redox.img2"):
            for opt in ("--accept-empty", "--accept-luks-defaults"):
                r = subprocess.run([BASH, str(SCRIPT), opt, good, "--help"], capture_output=True, text=True, timeout=60)
                self.assertEqual((r.returncode, r.stderr), (0, ""), good)
        r = subprocess.run([BASH, str(SCRIPT), "--help"], capture_output=True, text=True, timeout=60)
        self.assertIn("--accept-empty DEV", r.stdout)


class AcceptLuksDefaults(unittest.TestCase):
    """--accept-luks-defaults DEV (luks_unread, 2026-12-22): y is asked
    before ERASE, Enter being no, and only layout names are taken."""

    def run_bash(self, luks, stdin=""):
        with tempfile.TemporaryDirectory(prefix="bko-luks-defaults-") as d:
            names = " ".join(f"'{x}'" for x in luks)
            exe(Path(d) / "s.sh", f"""set -uo pipefail
REASON= LUKSDEF=({names})
say() {{ :; }}
die() {{ echo "DIED: $*"; exit 1; }}
trap 'echo "EXIT REASON=$REASON"' EXIT
{function(SCRIPT.read_text(), "luks_defaults_confirm")}
luks_defaults_confirm
echo GOES-ON
""")
            return subprocess.run([BASH, str(Path(d) / "s.sh")], input=stdin, capture_output=True, text=True, timeout=60)

    def test_y_goes_on_enter_stops(self):
        self.assertIn("GOES-ON", self.run_bash([]).stdout, "nothing asked without the option")
        self.assertIn("GOES-ON", self.run_bash(["sda3", "vg0/data"], "y\n").stdout)
        for answer in ("\n", "n\n", "ERASE\n"):
            r = self.run_bash(["sda3"], answer)
            self.assertEqual(r.returncode, 1, answer)
            self.assertNotIn("GOES-ON", r.stdout, answer)
            self.assertIn("EXIT REASON=not confirmed; nothing was changed", r.stdout, answer)

    def test_option_takes_only_layout_names(self):
        for bad in ("-x", "x; rm -rf /", "/dev/sda3", "a//c", ""):
            r = subprocess.run([BASH, str(SCRIPT), "--accept-luks-defaults", bad], capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 1, bad)
            self.assertIn("[--accept-luks-defaults DEV]...", r.stderr)
        r = subprocess.run([BASH, str(SCRIPT), "--help"], capture_output=True, text=True, timeout=60)
        self.assertIn("--accept-luks-defaults DEV", r.stdout)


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
        # A disk that holds none of the backup: asked before any disk is
        # chosen, and left out of every load (audit 2026-12-14 A6).
        offer = t.index("\nleave_out_offer disk_not_in_backup\n")
        self.assertLess(mapping, offer)
        self.assertLess(offer, t.index("for line in \"${DISKS[@]}\"; do\n    IFS=$'\\t' read -r name bytes serial model <<<\"$line\"\n    if [[ -n ${OPT_MAP[$name]+x} ]]; then\n        TAKEN"))
        self.assertIn('for d in ${LEAVE_OUT[@]+"${LEAVE_OUT[@]}"}; do LOAD+=(--leave-out-disk "$d"); done', t)
        # An only copy's disk: once the disks are chosen, before LOAD names them.
        chosen = t.index("\nonly_copy_offer\n")
        self.assertLess(t.index('SRCS+=("$name") TARGETS+=("$t")'), chosen)
        self.assertLess(chosen, t.index('\nLOAD=("$BIN/bko-holt" load "$LAYOUT"'))
        self.assertIn('confirm_word "Type DEGRADED to build it degraded', t)
        # --accept-empty: the plan's words once LOAD is whole but for the
        # keys asked, and y asked after the confirm screen, before ERASE.
        words = t.index("\naccept_empty_words\n")
        self.assertLess(t.index('for k in ${KEYS[@]+"${KEYS[@]}"}; do LOAD+=(--key-file "$k"); done'), words)
        self.assertLess(words, keys)
        ask = t.index("\naccept_empty_confirm\n")
        self.assertLess(t.index('    STEP=done RESULT=DRY REASON=\n    exit 0\nfi'), ask)
        self.assertLess(ask, erase)
        self.assertIn('echo "Comes back EMPTY (--accept-empty): $x"', t)
        self.assertIn('if [[ $x == "${ACCEPT[i]-}: its boot "* ]]; then\n            echo "Not restored (--accept-empty): $x"', t)
        # --leave-out-vg: what is given is on LOAD before the first plan it
        # runs; asked once the disks are chosen, before what its yes changes
        # and before the passphrases; what is missing, from the plan that runs.
        given = t.index('for d in ${LEAVE_OUT_VG[@]+"${LEAVE_OUT_VG[@]}"}; do LOAD+=(--leave-out-vg "$d"); done')
        vg = t.index("\nleave_out_vg_offer\n")
        self.assertLess(t.index('\nLOAD=("$BIN/bko-holt" load "$LAYOUT"'), given)
        self.assertLess(given, vg)
        self.assertLess(vg, t.index('do LOAD+=(--accept-luks-defaults "$d"); done'))
        self.assertLess(vg, t.index("\nvolumes_missing\n"))
        self.assertLess(plan, t.index("\nleft_out_vgs\n"))
        self.assertLess(t.index("\nleft_out_vgs\n"), t.index("THESE DISKS WILL BE ERASED"))
        # --accept-luks-defaults: on LOAD before the first plan it runs, and
        # y asked before ERASE too.
        self.assertLess(t.index('for d in ${LUKSDEF[@]+"${LUKSDEF[@]}"}; do LOAD+=(--accept-luks-defaults "$d"); done'), words)
        luks = t.index("\nluks_defaults_confirm\n")
        self.assertLess(ask, luks)
        self.assertLess(luks, erase)

    GRUB = "chroot /mnt/bko-target grub-install --efi-directory=/boot/efi\n"
    MOUNT = "sh -c 'mountpoint -q /mnt/bko-target/boot/efi || mount -t vfat /dev/nvme7n1p1 /mnt/bko-target/boot/efi'\n"

    def plan_check(self):
        """What the script does with the plan of the ESP it installs on, and of a degraded build."""
        t = self.t
        a = t.index("# Refused before anything is erased when load's boot stage would install a\n")
        b = t.index("if [[ $BUILT_DEGRADED == yes ]]; then\n    if [[ -n $NOLOADER ]]", a)
        return t[a:t.index("\nfi\n", b) + 4]

    def degraded(self, heal_txt, internal, typed="DEGRADED\n", plan=MOUNT + GRUB, layout=None, efivars=True,
                 make=None, stackspy=STACKS, files=None, nvram="0001,0002", seen="", order_fails=0):
        """bko-stick-restore's reading of heal's lines, run by bash: (exit, output).  LAYOUT:
        the degraded layout's dump, for its boot entry (esp-entries); EFIVARS: whether the
        stick can write UEFI variables; MAKE: efibootmgr's exit, to make that entry after
        the confirm screen (espentry_make, with fakes that log to self.calls), then the
        result screen's words; STACKSPY: bko-stick-stacks, or a stand-in.  FILES: the copy's
        files after the boot stage (espcopy_files; None: they can't be read).  NVRAM:
        BootOrder before (the fake efibootmgr keeps it, in self.calls's dir); SEEN:
        seen_ids' words; ORDER_FAILS: how many of the first reads of BootOrder fail."""
        if not BASH44:
            self.skipTest("needs bash 4.4 or newer, as the rescue image has (on a Mac, Homebrew's bash)")
        t = self.t
        case = t[t.index("case $hrc in\n"):]
        case = case[:case.index("\nesac\n") + 6]
        tmp = Path(tempfile.mkdtemp(prefix="bko-s5-deg-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        self.calls = tmp / "calls.txt"
        (tmp / "heal.txt").write_text(heal_txt)
        if layout is not None:
            (tmp / "layout-degraded.json").write_text(json.dumps(layout))
        (tmp / "bin").mkdir()
        (tmp / "order").write_text(nvram)
        (tmp / "next").write_text("16")
        (tmp / "fails").write_text(str(order_fails))
        exe(tmp / "bin" / "efibootmgr", f"""#!/bin/bash
if [ $# -eq 0 ]; then
    f=$(cat {tmp}/fails); [ "$f" -eq 0 ] || {{ echo $((f - 1)) >{tmp}/fails; echo "EFI variables are not supported" >&2; exit 2; }}
    echo "BootCurrent: 0001"; echo "BootOrder: $(cat {tmp}/order)"; exit 0
fi
printf "%s\\n" "efibootmgr $*" >>{self.calls}
case " $* " in
    *" --create "*) [ {make or 0} -eq 0 ] || exit {make or 0}
        n=$(cat {tmp}/next); echo $((n + 1)) >{tmp}/next; o=$(cat {tmp}/order)
        printf '%04X%s' "$n" "${{o:+,$o}}" >{tmp}/order ;;
    *" --bootorder "*) printf '%s' "${{@: -1}}" >{tmp}/order ;;
esac
""")
        exe(tmp / "bin" / "bko-holt", f'#!/bin/sh\nprintf "%s\\n" "bko-holt $*" >>{self.calls}\n')
        script = f"""set -uo pipefail
PATH={tmp}/bin:$PATH BIN={tmp}/bin
WORK={tmp} LAYOUT=dump hrc=0 SNAP_TAGS= HEALED=no BUILT_DEGRADED=no ESPCOPY=() ESPLEFT=() NOENTRY=no NOLOADER= BIOSBOOT=
ESPENTRY=() ENTRYTGT= ENTRYAT=0 ENTRYMADE=no ENTRYWHY= ENTRYNONE=
DEG_LINES=() INTERNAL=({internal}); declare -A NEWDISK=()
DISKS=() SRCS=() TARGETS=()
say() {{ echo "say: $*"; }}
run() {{ echo "run: $*"; "$@"; }}
die() {{ echo "DIE: $*"; exit 2; }}
hsize() {{ echo "$1 B"; }}
layout_info() {{ printf 'x\\n1\\n2\\n3\\n'; }}
confirm_word() {{ echo "ASK: $1"; read -r w; [[ $w == "$2" ]] || die "not confirmed"; }}
efivars_rw() {{ {"true" if efivars else "false"}; }}
{function(t, "src_words")}
{function(t, "printable")}
{function(t, "esp_gone")}
{function(t, "esp_words")}
{function(t, "espcopy_words")}
{function(t, "espentry_words")}
{function(t, "espentry_plan")}
{function(t, "espentry_make")}
{function(t, "espentry_read")}
{function(t, "bootorder")}
seen_ids() {{ printf '%s\n' {seen}; }}
espcopy_files() {{ {"return 1" if files is None else "printf '%s\\n' " + " ".join(shlex.quote(f) for f in files)}; }}
{case}
echo "LAYOUT=$LAYOUT"
DISKS=($'vdb\\t17\\tS1\\tQEMU' $'vdc\\t17\\t-\\t-') SRCS=(vdb vdc) TARGETS=(nvme7n1 nvme8n1)
TGT=/mnt/bko-target LOG=/dev/null STACKSPY={stackspy}
{self.plan_check()}
[[ $BUILT_DEGRADED == no ]] || esp_words
"""
        if make is not None:
            script += """echo "-- after"
[[ ${#ESPENTRY[@]} -eq 0 ]] || espentry_make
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
        # Whole, the plan's ESP is checked all the same (the user, 2026-12-16).
        rc, o = self.degraded(self.GROUP + no, "a b c d", plan=self.GRUB)
        self.assertEqual(rc, 2, o)
        self.assertIn("layout-healed.json", o)
        self.assertIn(self.WHOLE_NO_ESP, o)
        rc, o = self.degraded(self.GROUP + no, "a b c d")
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
        self.assertEqual(self.degraded(self.GROUP, "a b c d", plan=self.GRUB)[0], 2)
        self.assertEqual(self.degraded(self.GROUP, "a b c d")[0], 0)
        self.assertEqual(self.degraded(self.GROUP, "a b c", plan="chroot /mnt/bko-target grub-install --target=i386-pc /dev/x\n")[0], 0)

    WHOLE_NO_ESP = ("DIE: it can't be restored: load's plan installs the boot loader at /boot/efi, but mounts no EFI "
                    "partition there (its ESP may be on a disk that isn't restored, or not where fstab mounts one), so "
                    "its boot stage would fail with the disks erased; nothing was changed")

    def test_whole_restore_plan_check(self):
        # The user, 2026-12-16: a whole restore whose plan installs a boot loader on an ESP
        # it doesn't mount is refused before ERASE too, as a degraded one is.
        not_degraded = ""
        rc, o = self.degraded(not_degraded, "a b c", plan=self.GRUB)
        self.assertEqual(rc, 2, o)
        self.assertIn(self.WHOLE_NO_ESP, o)
        self.assertNotIn("ASK:", o)
        rc, o = self.degraded(not_degraded, "a b c", plan="chroot /mnt/bko-target bootctl install --no-variables\n")
        self.assertIn(self.WHOLE_NO_ESP, o)
        # Never a valid layout's: its ESP mounted (also in an sh -c line), BIOS GRUB, GRUB
        # on /boot on md, loaders that come back as files, an unmounted ESP nothing
        # installs on (D9), systemd-boot on /efi or /boot, mirrored ESPs, ZFSBootMenu.
        m = self.MOUNT.replace("/nvme7n1p1", "/md/esp")
        for plan in (self.MOUNT + self.GRUB, m + self.GRUB,
                     "sh -c 'mount -t vfat -o umask=0077 /dev/sdq1 /mnt/bko-target/boot/efi && chroot /mnt/bko-target "
                     "grub-install --efi-directory=/boot/efi'\n",
                     "chroot /mnt/bko-target grub-install --target=i386-pc /dev/sdq\nchroot /mnt/bko-target grub-install "
                     "--target=i386-pc /dev/sdr\n",
                     "chroot /mnt/bko-target grub2-mkconfig -o /boot/grub2/grub.cfg\n",
                     "mount -t vfat -o umask=0077 /dev/sdq1 /mnt/bko-target/efi\nchroot /mnt/bko-target bootctl install --no-variables\n",
                     "mount -t vfat /dev/sdq1 /mnt/bko-target/boot\nchroot /mnt/bko-target bootctl install --no-variables\n",
                     self.MOUNT + m.replace("/boot/efi", "/boot/efi2") + self.GRUB + self.GRUB.replace("/boot/efi", "/boot/efi2"),
                     "chroot /mnt/bko-target generate-zbm\n", ""):
            with self.subTest(plan=plan):
                rc, o = self.degraded(not_degraded, "a b c", plan=plan)
                self.assertEqual(rc, 0, o)
                self.assertNotIn("WARNING", o)
        # Every corpus plan.
        for p in sorted(CORPUS.glob("*/plan.txt")):
            rc, o = self.degraded(not_degraded, "a b c", plan=p.read_text())
            self.assertEqual(rc, 0, f"{p.parent.name}: {o}")
        # A check that can't be made doesn't refuse a whole restore (a degraded one, yes).
        rc, o = self.degraded(not_degraded, "a b c", plan=self.GRUB, stackspy="false")
        self.assertEqual(rc, 0, o)
        self.assertIn("say: WARNING: can't tell from the plan where the boot loader goes", o)
        rc, o = self.degraded(self.GROUP, "a b c", stackspy="false")
        self.assertEqual(rc, 2, o)
        self.assertIn("DIE: can't tell from the plan where the boot loader goes; nothing was changed", o)
        # Before the confirm screen.
        self.assertLess(self.t.index(self.WHOLE_NO_ESP[5:60]), self.t.index("THESE DISKS WILL BE ERASED"))

    def test_degraded_bios_system_is_refused(self):
        rc, o = self.degraded(self.GROUP + "biosboot\tits GRUB is grub-pc\n", "a b c")
        self.assertEqual(rc, 2, o)
        self.assertIn("the system starts by BIOS (its GRUB is grub-pc, and it has no EFI partition)", o)
        self.assertIn("Start the stick by BIOS", o)
        self.assertIn("make the backup again", o)
        self.assertNotIn("ASK:", o)

    def entry_layout(self, **files):
        """ubuntu26-raid's degraded layout without vda (its entry's partition not found by the
        dump), the ESP copies' FILES (vdb1=[...])."""
        d = Heal.esp_files(None, Heal.without(None, Heal.stick_dump(None), "vda"), **files)
        [e for e in d["boot"]["efi"]["entries"] if e.get("file")][0]["partition"]["device"] = None
        return d

    ESP = GROUP + "esp\tvdb1\tvdb\tBC00-0001\n"
    SHIM = "Ubuntu (\\EFI\\ubuntu\\shimx64.efi)"
    NONE = "No UEFI boot entry is made"
    AFTER = ["EFI/ubuntu/shimx64.efi", "EFI/ubuntu/grubx64.efi", "EFI/ubuntu/grub.cfg", "EFI/BOOT/BOOTX64.EFI"]
    UBUNTU_GRUB = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n"

    def calls_made(self):
        return self.calls.read_text().splitlines() if self.calls.exists() else []

    def test_degraded_boot_entry_for_the_esp_copy(self):
        # The user, 2026-12-16: the stand-in ESP gets the source's boot entry, made after
        # load's boot stage as load makes its own, first in the boot order as it was.
        rc, o = self.degraded(self.ESP, "a b c", layout=self.entry_layout(), make=0, files=self.AFTER)
        self.assertEqual(rc, 0, o)
        before, after = o.split("-- after\n")
        self.assertIn(f"A UEFI boot entry, {self.SHIM}, is made for it after the restore, on /dev/nvme7n1, first in the "
                      "firmware's boot order.", before)
        self.assertIn(f"A UEFI boot entry, {self.SHIM}, was made for it, on /dev/nvme7n1, first in the firmware's boot "
                      "order.", after)
        self.assertNotIn(self.NONE, o)
        self.assertEqual(o.count("WARNING"), 1, o)  # the RAID array's alone
        self.assertEqual(self.calls_made(), ["bko-holt efi-dedupe /dev/nvme7n1 1 \\EFI\\ubuntu\\shimx64.efi",
                                             "efibootmgr --quiet --create --disk /dev/nvme7n1 --part 1 --label Ubuntu "
                                             "--loader \\EFI\\ubuntu\\shimx64.efi"])
        self.assertEqual((self.calls.parent / "order").read_text(), "0010,0001,0002")
        # Two of them, one loader, other data: deduplicated once, before either is made;
        # the optional data from its file.
        lay = self.entry_layout()
        ub = [e for e in lay["boot"]["efi"]["entries"] if e.get("file")][0]
        lay["boot"]["efi"]["entries"].append(dict(ub, number="000A", description="Ubuntu 2", optional_data_bytes=2,
                                                  load_option_hex=ub["load_option_hex"] + "4100"))
        lay["boot"]["efi"]["boot_order"].append("000A")
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=0, files=self.AFTER)
        self.assertIn(f"UEFI boot entries {self.SHIM}; Ubuntu 2 (\\EFI\\ubuntu\\shimx64.efi) were made for it", o)
        calls = self.calls_made()
        self.assertEqual([c.split(" --label ")[-1] if "--create" in c else c for c in calls],
                         ["bko-holt efi-dedupe /dev/nvme7n1 1 \\EFI\\ubuntu\\shimx64.efi",
                          "Ubuntu 2 --loader \\EFI\\ubuntu\\shimx64.efi --append-binary-args "
                          + str(self.calls.parent / "esp-entry-data-000A"),
                          "Ubuntu --loader \\EFI\\ubuntu\\shimx64.efi"])
        self.assertEqual((self.calls.parent / "order").read_text(), "0011,0010,0001,0002")
        # The copy's files can't be read after the boot stage: the entry planned, a WARNING.
        rc, o = self.degraded(self.ESP, "a b c", layout=self.entry_layout(), make=0, files=None)
        self.assertIn("say: WARNING: the ESP copy's files couldn't be read after the boot stage", o)
        self.assertIn(f"A UEFI boot entry, {self.SHIM}, was made for it", o)

    def test_degraded_boot_entry_where_the_source_had_it(self):
        # Review S2a: Windows on a restored disk (vdc1, which load makes, 0005 here) first in
        # the source's BootOrder, Ubuntu (the missing disk's) after it: BootOrder set so.
        lay = self.entry_layout()
        win = {"number": "0010", "description": "Windows Boot Manager", "file": "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
               "partition": {"number": 1, "table": "gpt", "uuid": "bc000000-0000-4000-8000-00000000000a",
                             "start_lba": 2048, "sectors": 2097152, "device": "vdc1"}}
        lay["boot"]["efi"]["entries"].append(win)
        lay["boot"]["efi"]["boot_order"] = ["0010", "0009"]
        plan = (self.MOUNT + self.GRUB + "efibootmgr --quiet --create --disk /dev/nvme8n1 --part 1 --label "
                "'Windows Boot Manager' --loader '\\EFI\\Microsoft\\Boot\\bootmgfw.efi'\n")
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=0, files=self.AFTER, plan=plan, nvram="0005,0001")
        self.assertEqual(rc, 0, o)
        self.assertIn(f"A UEFI boot entry, {self.SHIM}, was made for it, on /dev/nvme7n1, in the firmware's boot order "
                      "after 1 other entry this restore makes, as in the source's.", o)
        self.assertEqual(self.calls_made()[-1], "efibootmgr --quiet --bootorder 0005,0010,0001")
        self.assertEqual((self.calls.parent / "order").read_text(), "0005,0010,0001")
        # Ubuntu first in the source's: left first, no --bootorder.
        lay["boot"]["efi"]["boot_order"] = ["0009", "0010"]
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=0, files=self.AFTER, plan=plan, nvram="0005,0001")
        self.assertIn("first in the firmware's boot order", o)
        self.assertFalse([c for c in self.calls_made() if "--bootorder" in c])
        self.assertEqual((self.calls.parent / "order").read_text(), "0010,0005,0001")

    def test_degraded_boot_entry_bootorder_unread(self):
        # Re-review: BootOrder unread before the entries are made (efibootmgr failed): it
        # isn't set, and the screens don't say "after N" (they are first, where efibootmgr
        # puts them); a WARNING says why.
        lay = self.entry_layout()
        win = {"number": "0010", "description": "Windows Boot Manager", "file": "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
               "partition": {"number": 1, "table": "gpt", "uuid": "bc000000-0000-4000-8000-00000000000a",
                             "start_lba": 2048, "sectors": 2097152, "device": "vdc1"}}
        lay["boot"]["efi"]["entries"].append(win)
        lay["boot"]["efi"]["boot_order"] = ["0010", "0009"]
        plan = (self.MOUNT + self.GRUB + "efibootmgr --quiet --create --disk /dev/nvme8n1 --part 1 --label "
                "'Windows Boot Manager' --loader '\\EFI\\Microsoft\\Boot\\bootmgfw.efi'\n")
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=0, files=self.AFTER, plan=plan, nvram="0005,0001",
                              order_fails=1)
        self.assertEqual(rc, 0, o)
        after = o.split("-- after\n")[1]
        self.assertIn("say: WARNING: BootOrder couldn't be read before the new entries were made (efibootmgr)", after)
        self.assertIn(f"A UEFI boot entry, {self.SHIM}, was made for it, on /dev/nvme7n1, first in the firmware's boot "
                      "order.", after)
        self.assertFalse([c for c in self.calls_made() if "--bootorder" in c])

    def test_degraded_boot_entry_chosen_again_fails(self):
        # esp-entries fails on the files after the boot stage (not the reading of them):
        # the WARNING says so; the entry planned is made.
        tmp = Path(tempfile.mkdtemp(prefix="bko-s5-spy-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        exe(tmp / "spy", f'#!/bin/bash\n[ "${{8:--}}" = - ] || exit 1\nexec {STACKS} "$@"\n')
        rc, o = self.degraded(self.ESP, "a b c", layout=self.entry_layout(), make=0, files=self.AFTER,
                              stackspy=tmp / "spy")
        self.assertEqual(rc, 0, o)
        self.assertIn("say: WARNING: the boot entry couldn't be chosen again from the ESP copy's files after the boot "
                      "stage (bko-stick-stacks esp-entries; see run.log): it is the one planned", o)
        self.assertNotIn("files couldn't be read", o)
        self.assertIn(f"A UEFI boot entry, {self.SHIM}, was made for it", o)

    def shell_fakes(self, tmp, **progs):
        """Fake programs in TMP/bin (name=bash body)."""
        (tmp / "bin").mkdir(exist_ok=True)
        for name, body in progs.items():
            exe(tmp / "bin" / name, "#!/bin/bash\n" + body)
        return tmp / "bin"

    def test_seen_ids_leave_the_targets_out(self):
        # Re-review: read before the erase, the target disks still have their old partitions
        # (maybe the source's own, a restore onto the disk the backup lacked): left out.
        if not BASH44:
            self.skipTest("needs bash 4.4 or newer")
        tmp = Path(tempfile.mkdtemp(prefix="bko-s5-seen-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        b = self.shell_fakes(tmp, lsblk="""case "$*" in
    "-dnro NAME") printf 'sda\\nnvme7n1\\nsdz\\n' ;;
    *" /dev/sda") printf ' aaaa0000\\naaaa0000-01 aaaa0000\\n' ;;
    *" /dev/nvme7n1") printf ' bc0000ff\\nbc000000-0000-4000-8000-000000000002 bc0000ff\\n' ;;
    *" /dev/sdz") printf ' 5a5a\\n5a5a-0001 5a5a\\n' ;;
    *) exit 1 ;;
esac
""")
        script = f'PATH={b}:$PATH LOG=/dev/null TARGETS=(nvme7n1 nvme8n1)\n{function(self.t, "seen_ids")}seen_ids\n'
        r = subprocess.run([BASH44, "-c", script], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(sorted(set(r.stdout.split())), ["5a5a", "5a5a-0001", "aaaa0000", "aaaa0000-01"])
        r = subprocess.run([BASH44, "-c", script.replace("TARGETS=(nvme7n1 nvme8n1)", "TARGETS=()")],
                           capture_output=True, text=True, timeout=30)
        self.assertIn("bc000000-0000-4000-8000-000000000002", r.stdout.split())

    def test_espcopy_files_by_its_number(self):
        # Re-review: the copy is ENTRYTGT's partition whose number ESPENTRY names; its vfat
        # UUID (blkid -p) is only checked.  Another partition with that UUID isn't it.
        if not BASH44:
            self.skipTest("needs bash 4.4 or newer")
        tmp = Path(tempfile.mkdtemp(prefix="bko-s5-copy-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        for name, n in (("nvme7n1p1", 1), ("nvme7n1p2", 2)):
            (tmp / "sys" / name).mkdir(parents=True)
            (tmp / "sys" / name / "partition").write_text(f"{n}\n")
        b = self.shell_fakes(
            tmp,
            lsblk='printf "/dev/nvme7n1 disk\\n/dev/nvme7n1p1 part\\n/dev/nvme7n1p2 part\\n"\n',
            # Both partitions carry the UUID (a lower-case one for p1).
            blkid='[ "$1" = -p ] || exit 9\ncase "${@: -1}" in *p1) echo bc00-0001 ;; *p2) echo BC00-0001 ;; esac\n',
            mount=f'echo "mount $*" >>{tmp}/calls\nd=${{@: -1}}\nmkdir -p "$d/EFI/ubuntu"\n'
                  ': >"$d/EFI/ubuntu/shimx64.efi"\n: >"$d/EFI/ubuntu/grub.cfg"\n',
            umount=f'echo "umount $*" >>{tmp}/calls\nrm -rf "$1"/*\n')

        def run(n, uuid="BC00-0001"):
            if (tmp / "calls").exists():
                (tmp / "calls").unlink()
            script = (f"PATH={b}:$PATH LOG=/dev/null WORK={tmp} SYSBLOCK={tmp}/sys ENTRYTGT=nvme7n1\n"
                      f"ESPCOPY=(vdb1 vdb {uuid}) ESPENTRY=($'{n}\\tUbuntu\\t\\\\EFI\\\\ubuntu\\\\shimx64.efi\\t-')\n"
                      f'{function(self.t, "espcopy_files")}espcopy_files\n')
            r = subprocess.run([BASH44, "-c", script], capture_output=True, text=True, timeout=30)
            calls = (tmp / "calls").read_text().splitlines() if (tmp / "calls").exists() else []
            return r.returncode, sorted(r.stdout.split()), calls, r.stderr
        mnt = f"{tmp}/esp-ro"
        self.assertEqual(run(2), (0, ["EFI/ubuntu/grub.cfg", "EFI/ubuntu/shimx64.efi"],
                                  [f"mount -t vfat -o ro,noatime /dev/nvme7n1p2 {mnt}", f"umount {mnt}"], ""))
        self.assertEqual(run(1)[2], [f"mount -t vfat -o ro,noatime /dev/nvme7n1p1 {mnt}", f"umount {mnt}"])
        self.assertEqual(run(3)[:3], (1, [], []))
        self.assertEqual(run(2, "BC00-0002")[:3], (1, [], []))

    def test_degraded_boot_entry_from_the_files_after(self):
        # Review S2b: no source entry and no loader in the backup's copy; load's
        # grub-install fills it.  Planned: its GRUB; made: shim, which Debian's
        # grub-install copied there too (read after the boot stage).
        lay = self.entry_layout(vdb1=["EFI/ubuntu/grub.cfg"])
        lay["boot"]["efi"]["entries"] = [e for e in lay["boot"]["efi"]["entries"] if not e.get("file")]
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=0, files=self.AFTER, plan=self.MOUNT + self.UBUNTU_GRUB)
        self.assertEqual(rc, 0, o)
        before, after = o.split("-- after\n")
        self.assertIn("A UEFI boot entry, ubuntu (\\EFI\\ubuntu\\grubx64.efi), is made for it after the restore", before)
        self.assertIn("A UEFI boot entry, ubuntu (\\EFI\\ubuntu\\shimx64.efi), was made for it", after)
        # Nothing of the system's there after all: none, and why.
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=0, files=["EFI/BOOT/BOOTX64.EFI"],
                              plan=self.MOUNT + self.UBUNTU_GRUB)
        after = o.split("-- after\n")[1]
        self.assertIn(self.NONE + " (no boot loader of the system's was found on it, other than at the fallback path, "
                      "EFI/BOOT)", after)
        self.assertFalse([c for c in self.calls_made() if "--create" in c])

    def test_degraded_boot_entry_cant_be_made(self):
        lay = self.entry_layout()
        # efibootmgr fails: a WARNING and the note; the restore stands.
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=1, files=self.AFTER)
        self.assertEqual(rc, 0, o)
        before, after = o.split("-- after\n")
        self.assertNotIn(self.NONE, before)
        self.assertIn(f"say: WARNING: the UEFI boot entry {self.SHIM} couldn't be made (efibootmgr)", after)
        self.assertIn(self.NONE + " (efibootmgr failed; see run.log): if this PC doesn't start the restored system by "
                      "itself, choose its disk in the firmware's boot menu.", after)
        # A stick that can't write UEFI variables (started by BIOS): the note, nothing run.
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, efivars=False, make=0)
        self.assertEqual(rc, 0, o)
        self.assertIn(self.NONE + " (this stick wasn't started by UEFI, or can't write UEFI variables)", o)
        self.assertNotIn("A UEFI boot entry", o)
        self.assertEqual(self.calls_made(), [])
        # No loader of the system's on the copy, none installed there; a layout that can't be read.
        rc, o = self.degraded(self.ESP, "a b c", layout=self.entry_layout(vdb1=["EFI/ubuntu/grub.cfg"]), make=0)
        self.assertIn(self.NONE + " (no boot loader of the system's was found on it, other than at the fallback path, "
                      "EFI/BOOT)", o)
        self.assertEqual(self.calls_made(), [])
        rc, o = self.degraded(self.ESP, "a b c", make=0)
        self.assertIn(self.NONE + " (its boot loader can't be told; see run.log)", o)
        self.assertEqual(self.calls_made(), [])

    def test_degraded_boot_entry_load_makes(self):
        # load's plan makes the system's entry on that partition (the source had one for the
        # copy): nothing more, nothing said.  Another loader there (Windows'), or one on
        # another partition or disk, isn't that one (review S3).
        lay = self.entry_layout()
        mk = "efibootmgr --quiet --create --disk /dev/{} --part {} --label x --loader '{}'\n"
        rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=0, files=self.AFTER,
                              plan=self.MOUNT + self.GRUB + mk.format("nvme7n1", 1, "\\EFI\\ubuntu\\shimx64.efi"))
        self.assertEqual(rc, 0, o)
        self.assertNotIn("UEFI boot entr", o)
        self.assertEqual(self.calls_made(), [])
        for disk, part, loader in (("nvme8n1", 1, "\\EFI\\ubuntu\\shimx64.efi"), ("nvme7n1", 2, "\\EFI\\ubuntu\\shimx64.efi"),
                                   ("nvme7n1", 1, "\\EFI\\Microsoft\\Boot\\bootmgfw.efi")):
            with self.subTest(disk=disk, part=part, loader=loader):
                rc, o = self.degraded(self.ESP, "a b c", layout=lay, make=0, files=self.AFTER,
                                      plan=self.MOUNT + self.GRUB + mk.format(disk, part, loader))
                self.assertIn(f"A UEFI boot entry, {self.SHIM}, was made", o)

    def test_degraded_no_boot_entry_is_said(self):
        # Without an ESP copy (fstab's ESP gone, GRUB on the other): any entry load makes.
        left = self.GROUP + self.LEFT.format("otheresp", "yes", "/boot/efi2")
        plan = (self.MOUNT + self.GRUB).replace("/boot/efi", "/boot/efi2")
        rc, o = self.degraded(left, "a b c", plan=plan, make=0)
        self.assertEqual(rc, 0, o)
        self.assertIn(self.NONE + ": if this PC", o)
        rc, o = self.degraded(left, "a b c", plan=plan + "efibootmgr --quiet --create --disk /dev/x\n", make=0)
        self.assertEqual(rc, 0, o)
        self.assertNotIn(self.NONE, o)
        self.assertEqual(self.calls_made(), [])
        # Degraded with fstab's ESP there, and whole: nothing of it.
        self.assertNotIn("UEFI boot entr", self.degraded(self.GROUP, "a b c")[1])
        rc, o = self.degraded(self.ESP, "a b c d", layout=self.entry_layout(), make=0)
        self.assertEqual(rc, 0, o)
        self.assertNotIn("UEFI boot entr", o)
        self.assertEqual(self.calls_made(), [])

    def test_efivars_rw(self):
        if not BASH44:
            self.skipTest("needs bash 4.4 or newer")
        tmp = Path(tempfile.mkdtemp(prefix="bko-s5-efivars-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        line = "efivarfs /sys/firmware/efi/efivars efivarfs {} 0 0\n"
        proc = "proc /proc proc rw,nosuid 0 0\n"
        for mounts, want in ((proc + line.format("rw,nosuid,nodev,noexec,relatime"), 0),
                             (proc + line.format("ro,nosuid,nodev,noexec,relatime"), 1), (proc, 1),
                             (line.format("ro,relatime") + line.format("rw,relatime"), 0),
                             (line.format("rw,relatime") + line.format("ro,relatime"), 1),
                             (line.format("rw").replace("efivarfs 0", "tmpfs 0").replace("efivarfs rw", "tmpfs rw"), 1)):
            with self.subTest(mounts=mounts):
                (tmp / "mounts").write_text(mounts)
                r = subprocess.run([BASH44, "-c", function(self.t, "efivars_rw") + f"efivars_rw {tmp}/mounts"],
                                   capture_output=True, text=True, timeout=30)
                self.assertEqual((r.returncode, r.stderr), (want, ""))

    def test_boot_entry_after_the_boot_stage(self):
        t = self.t
        made = t.index("[[ ${#ESPENTRY[@]} -eq 0 ]] || espentry_make")
        self.assertLess(t.index('load_through close "$WORK"'), made)
        self.assertLess(made, t.index('"${LOAD[@]}" --only status'))
        self.assertLess(t.index("        espentry_plan\n"), t.index("THESE DISKS WILL BE ERASED"))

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
        a = self.t.index("        PASS | PARTIAL)\n            say \"RESULT: $RESULT")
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



# rustic-bko ls --json --long: $FAKE_T/snap.json for the snapshot (--recursive),
# $FAKE_T/tree.json for the restored tree.  zfs get canmount: $FAKE_T/canmount.json.
FAKE_RUSTIC = r"""#!/usr/bin/env python3
import json, os, sys
T = os.environ["FAKE_T"]
print(open(os.path.join(T, "snap.json" if "--recursive" in sys.argv else "tree.json")).read())
"""
FAKE_ZFS = r"""#!/usr/bin/env python3
import json, os, sys
T = os.environ["FAKE_T"]
a = sys.argv[1:]
cm = json.load(open(os.path.join(T, "canmount.json")))
if a[:5] != ["get", "-H", "-o", "value", "canmount"] or a[5] not in cm:
    sys.exit(1)
print(cm[a[5]])
"""


@unittest.skipUnless(BASH, "needs bash")
class MetaCompare(unittest.TestCase):
    """meta_compare's mounts (audit 2026-12-23 F5): a ZFS dataset of the restored
    pool that load mounts over the tree (/home on Ubuntu ZFS-on-root, Proxmox,
    TrueNAS) is the restored system and is compared; only binds and an inactive
    boot environment under /run/bko-be are not."""

    TREE = "/mnt/bko-target"

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-metacmp-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "out").mkdir()
        exe(t / "bin" / "rustic-bko", FAKE_RUSTIC)
        exe(t / "bin" / "zfs", FAKE_ZFS)
        os.environ["FAKE_T"] = str(t)
        self.func = function(LIB.read_text(), "meta_compare") + function(LIB.read_text(), "lacking")
        self.canmount = {"rpool/ROOT/ubuntu_new": "noauto", "rpool/USERDATA/home": "on",
                         "rpool/ROOT/ubuntu_old": "noauto", "rpool/srv": "noauto"}

    @staticmethod
    def e(path, kind="dir", size=0, mode=0o40755):
        d = {"path": path, "type": kind, "mode": mode, "uid": 0, "gid": 0, "mtime": "2026-12-01T00:00:00Z"}
        if kind == "file":
            d["size"] = size
        return d

    def go(self, mounts, snap, tree, status=""):
        T = self.TREE
        (self.t / "mounts").write_text("".join(" ".join(m) + "\n" for m in mounts))
        (self.t / "snap.json").write_text(json.dumps([self.e(*x) for x in snap]))
        (self.t / "tree.json").write_text(json.dumps([self.e(T + "/" + x[0], *x[1:]) for x in tree]))
        (self.t / "canmount.json").write_text(json.dumps(self.canmount))
        exe(self.t / "bin" / "findmnt", f"#!/bin/sh\ncat {self.t}/mounts\n")
        script = f"""set -uo pipefail
export PATH={self.t}/bin:$PATH LOG={self.t}/log BIN={self.t}/bin
{self.func}
meta_compare repo pw snap:/ {T} {self.t}/out "" "{status}"
echo "RC=$?"
"""
        exe(self.t / "s.sh", script)
        r = subprocess.run([BASH, str(self.t / "s.sh")], capture_output=True, text=True, timeout=60)
        return r, (self.t / "out" / "compare-unexpected.txt").read_text(), (self.t / "out" / "compare-expected.txt").read_text()

    def ubuntu(self):
        T = self.TREE
        mounts = [(T, "zfs", "rpool/ROOT/ubuntu_new"), (T + "/home", "zfs", "rpool/USERDATA/home"),
                  (T + "/dev", "devtmpfs", "udev"), (T + "/run/bko-be/ubuntu_old", "zfs", "rpool/ROOT/ubuntu_old")]
        snap = [("dev",), ("etc",), ("home",), ("home/u",), ("home/u/notes", "file", 5, 0o100644),
                ("run",), ("srv",)]
        tree = [("dev",), ("dev/null", "char"), ("etc",), ("home",), ("home/u",), ("home/u/notes", "file", 6, 0o100600),
                ("run",), ("run/bko-be",), ("run/bko-be/ubuntu_old",), ("run/bko-be/ubuntu_old/etc",), ("srv",)]
        return mounts, snap, tree

    def test_a_dataset_of_the_restored_pool_is_compared(self):
        r, unexpected, expected = self.go(*self.ubuntu())
        self.assertIn("RC=1", r.stdout, r.stdout + r.stderr)
        self.assertIn("home/u/notes: size 5, restored 6; mode 644, restored 600", unexpected, r.stdout)
        self.assertNotIn("home: mounted over", expected)
        self.assertNotIn("home/u/notes", expected)

    def test_binds_and_an_inactive_boot_environment_are_not(self):
        r, unexpected, expected = self.go(*self.ubuntu())
        self.assertIn("dev: mounted over (devtmpfs), not the restored system", expected)
        self.assertIn("run/bko-be/ubuntu_old: mounted over (zfs), not the restored system", expected)
        self.assertIn("run/bko-be: a mount point bko-holt load made for a boot environment", expected)
        self.assertNotIn("run/bko-be", unexpected)
        self.assertNotIn("dev/null", unexpected + expected)
        self.assertEqual(unexpected.splitlines(), ["home/u/notes: size 5, restored 6; mode 644, restored 600"])

    def test_missing_snapshots_are_no_difference(self):
        """A btrfs snapshot that load couldn't restore, and the file it took
        away beside it: load names them, and the comparison is about the rest."""
        mounts = [(self.TREE, "btrfs", "/dev/vda2[/@]")]
        snap = [("etc",), (".snapshots",), (".snapshots/7",), (".snapshots/7/info.xml", "file", 5, 0o100600),
                (".snapshots/7/snapshot",), (".snapshots/7/snapshot/etc",), (".snapshots/70",), ("srv",), ("srv/www", "dir", 0, 0o40700), ("srv/www/a",)]
        tree = [("etc",), (".snapshots",), (".snapshots/7",), ("srv",), ("srv/www",), ("top/.bko-holt-unfinished-7",)]
        doc = self.t / "lacking.json"
        doc.write_text(json.dumps({"snapshots_missing": [
            {"path": "/x", "at": "/.snapshots/7/snapshot", "gone": ["/.snapshots/7/info.xml"], "kept_at": "/top/.bko-holt-unfinished-7", "text": "one"},
            {"path": "/y", "at": "/srv/www", "gone": [], "text": "two"}, {"path": "/z", "at": None, "gone": [], "text": "three"}]}))
        r, unexpected, _ = self.go(mounts, snap, tree, doc)
        self.assertEqual(unexpected.splitlines(), [".snapshots/70: in the backup, not restored (dir)"], r.stdout)
        self.assertIn("RC=1", r.stdout)
        # No status, or one without them (no file): all of it counts.
        for status in ("", self.t / "none.json"):
            _, unexpected, _ = self.go(mounts, snap, tree, status)
            self.assertEqual(len(unexpected.splitlines()), 7, unexpected)

    def test_a_whole_restore_passes(self):
        mounts, snap, tree = self.ubuntu()
        tree = [x if x[0] != "home/u/notes" else ("home/u/notes", "file", 5, 0o100644) for x in tree]
        r, unexpected, _ = self.go(mounts, snap, tree)
        self.assertIn("RC=0", r.stdout, r.stdout + r.stderr)
        self.assertEqual(unexpected, "")

    def test_noauto_outside_the_be_dir_or_unknown_is_compared(self):
        # A canmount=noauto dataset the source had mounted (load mounts it at
        # its own place) is the system's; so is one whose canmount zfs can't tell.
        T = self.TREE
        mounts, snap, tree = self.ubuntu()
        mounts += [(T + "/srv", "zfs", "rpool/srv"), (T + "/run/bko-be/ghost", "zfs", "rpool/ROOT/ghost")]
        tree += [("srv/x", "file", 1, 0o100644), ("run/bko-be/ghost",)]
        r, unexpected, expected = self.go(mounts, snap, tree)
        self.assertIn("srv/x: restored, not in the backup (file)", unexpected, r.stdout)
        self.assertIn("run/bko-be/ghost: restored, not in the backup (dir)", unexpected)
        self.assertNotIn("srv: mounted over", expected)


if __name__ == "__main__":
    unittest.main()
