"""BackShot1's layout comparison (bs1-verify, bs1-layout): the restored
system's dump against the source's, by HoltTest1's judge.py.  No root, no
target: the scripts' own text, and bko-holt's corpus dumps with a real
machine's differences made in them."""

import copy
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot.
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
REPO = TESTS.parent.parent.parent
BS1 = REPO / "testvm" / "realworld" / "backshot1"
VERIFY = BS1 / "bs1-verify"
TOOL = BS1 / "bs1-layout"
JUDGE = REPO / "testvm" / "holttest1d" / "judge.py"
BASH = shutil.which("bash")


def one(pattern, text, what):
    m = re.findall(pattern, text, re.M)
    assert len(m) == 1, f"{what}: {len(m)} matches of {pattern}"
    return m[0]


class FitLine(unittest.TestCase):
    """bs1-verify reads from the attempt's plan.txt whether load fitted the
    layout, and with which PCT.  The plan's lines are made here from load's own
    format strings (holt/src/load), so a change of their words fails here."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.line = one(r"^fit=\$\(sed .*$", VERIFY.read_text(), "bs1-verify's fit")

    def fit(self, plan=None):
        if plan is not None:
            (self.t / "plan.txt").write_text(plan)
        r = subprocess.run([BASH, "-c", f'set -uo pipefail; ATTEMPT=$1\n{self.line}\nprintf "[%s]" "$fit"', "x", str(self.t)],
                           capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return r.stdout

    def report(self, by, disk="nvme0n1", target="/dev/vdb"):
        fit, plan = ((REPO / "holt/src/load" / n).read_text() for n in ("fit.rs", "plan.rs"))
        largest = one(r'fn shown\(.*\{\n\s+match self \{\n\s+By::Largest\(p\) => format!\("(.*)"\)', fit, "load's --fit-largest")
        line = one(r'"(\{\} -> \{\}: fitted with .*)"', fit, "load's fit report")
        lead = one(r'for l in p\.fit\.report\(\) \{\n\s+out \+= &format!\("(.*)\\n"\)', plan, "the plan's fit lines")
        for x in (disk, target, largest.replace("{p}", str(by)), "64 GiB", "48 GiB", "134217694", "100663262"):
            line = line.replace("{}", x, 1)
        return lead.replace("{l}", line) + "\n"

    def test_fitted(self):
        head = "# bko-holt load plan\n#   nvme0n1 (64 GiB) -> /dev/vdb\n#\n# Fit: this is not the source's geometry\n"
        rest = "#     nvme0n1p3 (LVM) shrinks by 16 GiB: 131072000 -> 97517568 sectors\n\n# ---- partition ----\n"
        self.assertEqual(self.fit(head + self.report(75) + rest), "[75]")
        # An option of load's own command line, with no fit made of it (a disk
        # of the source's size), and a bigger disk whose new end stays unused.
        self.assertEqual(self.fit(head.replace("Fit: this", "Not: this") + "# bko-holt load --fit-largest 75 x.json\n" + rest), "[]")

    def test_no_plan(self):
        self.assertEqual(self.fit(), "[]")

    def test_handed_to_the_file_comparison(self):
        """lvm_groups may call a group fitted only then (bs1-manifest --fitted)."""
        text = VERIFY.read_text()
        cmd = one(r'(?s)(^python3 "\$HERE/bs1-manifest" --compare .*?) 2>&1', text, "bs1-verify's file comparison")
        self.assertIn("${fit:+--fitted}", cmd)
        self.assertLess(text.index(self.line), text.index(cmd))


def pair(guest):
    """GUEST's corpus dump, twice: the source's and the restored system's."""
    d = json.loads((REPO / "holt/tests/corpus" / guest / "src.json").read_text())
    return d, copy.deepcopy(d)


def disk(d):
    return d["storage"]["disks"][0]


class Compare(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)

    def run_tool(self, src, dst, *opts, tool=TOOL):
        for n, d in (("layout.json", src), ("after.json", dst)):
            (self.t / n).write_text(d if isinstance(d, str) else json.dumps(d))
        return subprocess.run([sys.executable, "-B", str(tool), *opts, str(self.t / "layout.json"), str(self.t / "after.json")],
                              capture_output=True, text=True)

    def same(self, src, dst, *rules, opts=()):
        """No difference, with RULES, each by the start of its line, and no other."""
        r = self.run_tool(src, dst, *opts)
        got = [l for l in r.stdout.splitlines() if l.startswith("allowed: ")]
        self.assertEqual((r.returncode, r.stderr, len(got)), (0, "", len(rules)), r.stdout)
        for line, rule in zip(got, rules):
            self.assertTrue(line.startswith("allowed: " + rule), line)
        self.assertEqual(r.stdout.splitlines()[-1], "differences: 0")
        return r.stdout

    def differs(self, src, dst, *keys, opts=()):
        """A difference in each of KEYS (the start of judge.py's name for it), and in nothing else."""
        r = self.run_tool(src, dst, *opts)
        got = [l[len("DIFF "):] for l in r.stdout.splitlines() if l.startswith("DIFF ")]
        self.assertEqual((r.returncode, r.stderr), (1, ""), r.stdout)
        for k in keys:
            self.assertTrue(any(l.startswith(k) for l in got), f"no difference in {k}: {got}")
        self.assertEqual([l for l in got if not l.startswith(keys)], [])
        self.assertEqual(r.stdout.splitlines()[-1], f"differences: {len(got)}")
        return r.stdout


class Drives(Compare):
    """The machine's drives, and the names they get."""

    def test_two_boots_alike(self):
        for guest in ("solus49", "bs1-ubuntu2610-zfsenc", "ubuntu24-uefi", "deepin25", "freebsd15-geli"):
            with self.subTest(guest):
                self.same(*pair(guest))

    def test_what_no_rule_names(self):
        src, dst = pair("elementary8-luks")
        dst["storage"]["lvm"]["volume_groups"][0]["seqno"] += 1
        for x in dst["storage"]["fstab"]:
            x["options"] += ",nofail"
        self.differs(src, dst, "storage.lvm.volume_groups.0.seqno", "storage.fstab")

    def test_mounts_of_other_drives(self):
        src, dst = pair("solus49")
        usb = {"source": "/dev/sdb1", "fstype": "ext4", "device": None}
        for d, at in ((src, "/tmp/a"), (dst, "/mnt/bs1-backup")):
            d["storage"]["mounts"].append(dict(usb, target=at, devno="8:17", root="/", options="rw"))
            d["storage"]["backup_sources"].append(dict(usb, path=at, subvol=None, **{"from": at}))
        out = self.same(src, dst, "mounts of other drives: ")
        self.assertIn("/dev/sdb1 at /tmp/a (source); /dev/sdb1 at /mnt/bs1-backup (restored)", out)
        # The disk's own, one of them by a link.
        for own in (dst["storage"]["mounts"].pop(1), dict(usb, target="/x", source=disk(src)["partitions"][1]["links"][0])):
            with self.subTest(own["target"]):
                src, dst = pair("solus49")
                src["storage"]["mounts"] = [m for m in src["storage"]["mounts"] if m["target"] != own["target"]]
                dst["storage"]["mounts"] = [*src["storage"]["mounts"], own]
                self.differs(src, dst, "storage.mounts")

    def test_the_dumps_warning_of_other_drives(self):
        """vanilla-3.0-20261117-132713 (x13, 2026-12-31): since 2026-12-25 the
        dump says that such mounts aren't in the backup.  The words are load's
        own (report.rs); one that names any other mount stays a difference."""
        left = one(r'^const ON_LEFT_OUT: &str = "(.*)";', (REPO / "holt/src/report.rs").read_text(), "report.rs's words")

        def pair_with(warning):
            src, dst = pair("solus49")
            for at, dev in (("/run/media/m/Ubuntu-Server 26.10 amd64", "sda1"), ("/var/mnt/bs1-backup", "sdb1")):
                usb = {"source": f"/dev/{dev}", "fstype": "ext4", "device": None}
                dst["storage"]["mounts"].append(dict(usb, target=at, devno="8:17", root="/", options="rw"))
                dst["storage"]["backup_sources"].append(dict(usb, path=at, subvol=None, **{"from": at}))
            dst["warnings"] = [*dst["warnings"], warning]
            return src, dst
        for said in ('"/run/media/m/Ubuntu-Server 26.10 amd64", /var/mnt/bs1-backup are', "/var/mnt/bs1-backup is"):
            with self.subTest(said):
                out = self.same(*pair_with(said + left), "mounts of other drives: ")
                self.assertIn("; the dump's warning of them (restored)", out)
        for said in ("/srv, /var/mnt/bs1-backup are" + left, "/srv is" + left, "/var/mnt/bs1-backup is hidden"):
            with self.subTest(said):
                self.differs(*pair_with(said), "warnings.")

    def test_another_testbed(self):
        src, dst = pair("bs1-ubuntu2610-zfsenc")
        disk(dst).update(serial="OTHER", model="Micron MTFDHBA512TDV", wwid="eui.0", firmware_revision="1", transport="sata")
        for x in [disk(dst), *disk(dst)["partitions"]]:
            x["links"] = [l.replace("SAMSUNG_MZVL8512HFLU-00BLL_SERIAL1", "Micron_OTHER").replace("serial2", "eui.0") for l in x["links"]]
        # (load makes the pool on the kernel's name, where the installer took the source disk's id.)
        dst["storage"]["zfs"] = json.loads(json.dumps(dst["storage"]["zfs"]).replace("/dev/disk/by-id/nvme-serial2-part", "/dev/nvme0n1p"))
        dst["host"]["dmi"].update(product_version="ThinkPad X13 Gen 1", product_uuid="other")
        what = ("another name of a ZFS vdev's device: ", "another machine or disk than the source's: disk SAMSUNG")
        self.assertIn("machine Lenovo A100 -> ThinkPad X13 Gen 1", self.same(src, dst, *what))
        # One with a SATA disk.
        sata = json.loads(re.sub(r"\bnvme0n1p?(?=\d|\b)", "sdc", json.dumps(dst)))
        self.assertEqual(disk(sata)["partitions"][3]["name"], "sdc4")
        self.same(src, sata, what[0], "the kernel's names and numbers for devices: nvme0n1 is sdc now", what[1])
        disk(dst)["partitions"][1]["partlabel"] = "x"
        self.differs(src, dst, "storage.disks.0.partitions.1.partlabel")

    def test_the_same_disk_says_something_else(self):
        src, dst = pair("bs1-ubuntu2610-zfsenc")
        disk(dst)["model"] = "Micron"
        self.differs(src, dst, "storage.disks.0.model")

    def named(self, dst, now, but=""):
        """DST with its disk under the name NOW, and the devices' numbers another."""
        out = json.loads(re.sub(r"\bnvme0n1(?=p\d|\b)" + but, now, json.dumps(dst)))
        for x in [disk(out), *disk(out)["partitions"]]:
            x["devno"] = "8:" + x["devno"].split(":")[1]
        return out

    def test_the_disk_has_another_name(self):
        src, dst = pair("bs1-ubuntu2610-zfsenc")
        for now in ("nvme1n1", "nvme2n1"):
            with self.subTest(now):
                self.same(src, self.named(dst, now), f"the kernel's names and numbers for devices: nvme0n1 is {now} now")
        other = self.named(dst, "nvme1n1")
        boot = next(m for m in other["storage"]["mounts"] if m["target"] == "/boot")
        boot.update(source="/dev/nvme1n1p1", device="nvme1n1p1")
        self.differs(src, other, "storage.mounts.")

    def test_a_sata_disk(self):
        src, dst = pair("bs1-ubuntu2610-zfsenc")
        # The source had the stick as sda, mounted, and its own disk after the drives.
        self.assertIn("/dev/sda3", [m["source"] for m in src["storage"]["mounts"]])
        for k in ("mounts", "backup_sources"):
            dst["storage"][k] = [m for m in dst["storage"][k] if not str(m["source"]).startswith("/dev/sd")]
        a, b = (json.loads(re.sub(r"\bnvme0n1p?(?=\d|\b)", n, json.dumps(d))) for d, n in ((src, "sdc"), (dst, "sda")))
        self.assertEqual((disk(a)["partitions"][3]["name"], disk(b)["partitions"][3]["name"]), ("sdc4", "sda4"))
        self.same(a, b, "mounts of other drives: ", "the kernel's names and numbers for devices: sdc is sda now")

    def test_a_name_of_the_layouts_keeps_the_disks_old_one(self):
        """Debian's installer calls a LUKS volume nvme0n1p3_crypt."""
        src, dst = (json.loads(json.dumps(d).replace("label-1", "nvme0n1p3_crypt")) for d in pair("bs1-ubuntu2610-zfsenc"))
        what = "the kernel's names and numbers for devices: "
        self.same(src, self.named(dst, "nvme1n1", but=r"(?!p3_crypt)"), what)
        self.differs(src, self.named(dst, "nvme1n1"), "storage.dm_devices.1.dm.dm_name", "storage.")

    def by_hand(self, at):
        src, dst = pair("solus49")
        root = src["storage"]["mounts"][0]
        self.assertEqual((root["target"], root["device"]), ("/", "vda3"))
        src["storage"]["mounts"].append(dict(root, target=at))
        src["storage"]["backup_sources"].append(dict(src["storage"]["backup_sources"][0], path=at, **{"from": at}))
        next(p for p in disk(src)["partitions"] if p["name"] == "vda3")["mounted_at"].append(at)
        return src, dst

    def test_mounted_by_hand(self):
        for at in ("/mnt/debian", "/srv/btr", "/run/media/m/root"):
            with self.subTest(at):
                self.same(*self.by_hand(at), f"mounted by hand on the source, in no fstab: {at}")
        self.differs(*self.by_hand("/var/lib/x"), "storage.")

    def test_not_by_hand(self):
        src, dst = self.by_hand("/srv/btr")
        for d in (src, dst):
            d["storage"]["fstab"].append(dict(d["storage"]["fstab"][0], file="/srv/btr"))
        self.differs(src, dst, "storage.")

    def test_a_label_from_before_the_partition_table(self):
        src, dst = pair("solus49")
        disk(src)["links"].append("/dev/disk/by-label/zpcachyos")
        self.same(src, dst, "the label of what had the whole disk before: /dev/disk/by-label/zpcachyos")
        # On the restored disk, which was wiped first; and a partition's own.
        self.differs(dst, src, "storage.disks.0.links")
        disk(src)["links"].pop()
        p = disk(src)["partitions"][2]
        p["links"].append("/dev/disk/by-label/root")
        self.differs(src, dst, "storage.disks.0.partitions.2.links")

    def test_links_by_designator(self):
        src, dst = pair("solus49")
        n = 0
        for x in disk(src)["partitions"]:
            n += len(x["links"])
            x["links"] = [l for l in x["links"] if "/by-designator/" not in l]
            n -= len(x["links"])
        self.assertTrue(n)
        self.same(src, dst, "udev's by-designator links: only on the restored system")
        src, dst = pair("solus49")
        disk(src)["partitions"][2]["links"].append("/dev/disk/by-designator/home")
        self.differs(src, dst, "storage.disks.0.partitions.2.links")

    def test_a_vdev_under_another_name(self):
        src, dst = pair("bs1-ubuntu2610-zfsenc")
        text = json.dumps(dst["storage"]["zfs"])
        self.assertIn('"/dev/disk/by-id/nvme-serial2-part4"', text)
        uuid = disk(dst)["partitions"][3]["uuid"]
        for name in ("/dev/nvme0n1p4", f"/dev/disk/by-partuuid/{uuid}"):
            with self.subTest(name):
                dst["storage"]["zfs"] = json.loads(text.replace("/dev/disk/by-id/nvme-serial2-part4", name))
                self.same(src, dst, "another name of a ZFS vdev's device: /dev/disk/by-id/nvme-serial2-part4 (source)")
        dst["storage"]["zfs"] = json.loads(text.replace("/dev/disk/by-id/nvme-serial2-part4", "/dev/nvme0n1p3"))
        self.differs(src, dst, "storage.zfs.")


class Loaders(Compare):
    """The firmware and the boot loaders."""

    def test_variables_only_one_side_read(self):
        src, dst = pair("solus49")
        src["firmware"].update(efivars_readable=False, secure_boot=None, setup_mode=None)
        src["boot"]["efi"].update(boot_current=None, boot_order=[], timeout_seconds=None, entries=[], shim_variables=[],
                                  loader_interface=dict.fromkeys(src["boot"]["efi"]["loader_interface"]))
        src["boot"]["loader"].update(name="unknown", evidence=[])
        src["warnings"] = ["/sys/firmware/efi/efivars is empty or not mounted: no UEFI variables read"]
        self.same(src, dst, "the UEFI variables: none read on the source")
        self.same(dst, src, "the UEFI variables: none read on the restored system")
        # Read on both, and empty on one.
        src["firmware"].update(dst["firmware"])
        src["warnings"] = []
        r = self.run_tool(dst, src)
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("DIFF boot.efi.", r.stdout)

    def entry(self, d, name, file):
        old = next(e for e in d["boot"]["efi"]["entries"] if e.get("partition"))
        new = dict(copy.deepcopy(old), number="0007", description=name, file=file,
                   device_path=[old["device_path"][0].split("/File(")[0] + f"/File({file})"])
        d["boot"]["efi"]["entries"].append(new)
        d["boot"]["efi"]["boot_order"].append("0007")

    def test_the_firmwares_own_entry(self):
        for n in (0, 1):
            both = pair("solus49")
            self.entry(both[n], "UEFI OS", "\\EFI\\BOOT\\BOOTX64.EFI")
            self.same(*both, "the firmware's own entry \"UEFI OS\": only on the " + ("source", "restored system")[n])
        for name, file in (("UEFI OS", "\\EFI\\solus\\x64.efi"), ("Solus", "\\EFI\\BOOT\\BOOTX64.EFI")):
            with self.subTest(name=name, file=file):
                src, dst = pair("solus49")
                self.entry(src, name, file)
                self.differs(src, dst, "boot.efi.entries")

    def parked(self, d):
        """D's own entry once more, as the A100's firmware keeps it while its partition is gone."""
        old = next(e for e in d["boot"]["efi"]["entries"] if e.get("partition"))
        new = dict(copy.deepcopy(old), number="0010", hidden=True, load_option_hex="09" + old["load_option_hex"][2:] + "00",
                   device_path=["VenHw(99e275e7-75a0-4b37-a2e6-c5385e6c00cb)", *old["device_path"]])
        d["boot"]["efi"]["entries"].append(new)
        return old, new

    def test_an_entry_the_firmware_parked(self):
        src, dst = pair("solus49")
        old, _ = self.parked(dst)
        self.same(src, dst, f"an entry of the source's that the firmware had parked, beside the same one in use: {old['description']}, ")
        # Parked on both: the same, with no rule.
        self.parked(src)
        self.same(src, dst)

    def test_a_parked_entry_that_is_a_difference(self):
        def no_live(src, dst, old, new):
            dst["boot"]["efi"]["entries"].remove(old)

        def not_the_sources(src, dst, old, new):
            old["description"] = new["description"] = "Another"

        def another_path(src, dst, old, new):
            new["device_path"][1] = new["device_path"][1].replace("/File(", "/File(\\EFI\\other")

        def another_name(src, dst, old, new):
            new["description"] = "Another"

        def in_sight(src, dst, old, new):
            new["hidden"] = False

        def not_parked(src, dst, old, new):
            del new["device_path"][0]

        for change in (no_live, not_the_sources, another_path, another_name, in_sight, not_parked):
            with self.subTest(change.__name__):
                src, dst = pair("solus49")
                change(src, dst, *self.parked(dst))
                self.differs(src, dst, "boot.efi.entries")
        # Only the source has it.
        src, dst = pair("solus49")
        self.parked(src)
        self.differs(src, dst, "boot.efi.entries")

    def oneshot(self, d, **other):
        """The entry bs1-restore makes where none names a restored ESP; OTHER: what it has otherwise."""
        self.entry(d, "BKO restored", "\\EFI\\boot\\bootx64.efi")
        d["boot"]["efi"]["boot_order"].remove("0007")
        new = d["boot"]["efi"]["entries"][-1]
        new.update({"active": True, "hidden": False, "in_boot_order": None, "optional_data_bytes": 0, **other})

    def test_backshot1s_own_entry_for_the_first_boot(self):
        rule = "BackShot1's own entry for the first boot: BKO restored, \\EFI\\boot\\bootx64.efi"
        src, dst = pair("solus49")
        self.oneshot(dst)
        self.same(src, dst, rule)
        # The X13's Alpine: the source had no entry for its disk at all.
        for d in (src, dst):
            d["boot"]["efi"]["entries"] = [e for e in d["boot"]["efi"]["entries"]
                                           if not e.get("partition") or e["description"] == "BKO restored"]
        self.same(src, dst, rule)
        # The name is the one bs1-restore gives.
        self.assertIn('bs1-efi" oneshot "BKO restored"', (BS1 / "bs1-restore").read_text())

    def test_a_first_boot_entry_that_is_a_difference(self):
        for other in ({"description": "BKO rescue"}, {"file": "\\EFI\\alpine\\grubx64.efi"}, {"file": None}, {"active": False},
                      {"hidden": True}, {"in_boot_order": 0}, {"optional_data_bytes": 4}):
            with self.subTest(**other):
                src, dst = pair("solus49")
                self.oneshot(dst, **other)
                self.differs(src, dst, "boot.efi.entries")
        # Only the source has it.
        src, dst = pair("solus49")
        self.oneshot(src)
        self.differs(src, dst, "boot.efi.entries")
        # The source's own entry didn't come back: the one-shot doesn't hide that.
        src, dst = pair("solus49")
        self.oneshot(dst)
        dst["boot"]["efi"]["entries"] = [e for e in dst["boot"]["efi"]["entries"]
                                         if not e.get("partition") or e["description"] == "BKO restored"]
        self.differs(src, dst, "boot.efi.entries")

    STICK = (" Boot0007* UEFI: SanDisk, Partition 3 HD(3,GPT,0c0c0c0c-0000-4000-8000-0000000000aa,0x800,0x1000)/File(\\EFI\\BOOT\\BOOTX64.EFI)\n"
             "                    da0p3:/EFI/BOOT/BOOTX64.EFI (null)\n")
    OWN = (" Boot0008* FreeBSD HD(1,GPT,{},0x28,0x82000)/File(\\efi\\freebsd\\loader.efi)\n"
           "                    vtbd0p1:/efi/freebsd/loader.efi /boot/efi//efi/freebsd/loader.efi\n")

    def bsd(self, *texts):
        both = pair("freebsd15-geli")
        for d, t in zip(both, texts):
            head, tail = d["boot"]["efibootmgr"].split(" Boot0006*")
            d["boot"]["efibootmgr"] = head + t.replace("{}", disk(d)["partitions"][0]["uuid"].upper()) + " Boot0006*" + tail
        return both

    def test_freebsds_entries_of_other_disks(self):
        self.same(*self.bsd("", ""))
        self.same(*self.bsd(self.OWN + self.STICK, self.OWN), "other disks' boot entries: UEFI: SanDisk, Partition 3 (source)")
        self.same(*self.bsd(self.STICK, self.STICK))
        for texts in ((self.OWN, ""), ("", self.OWN), (self.OWN + self.STICK, self.STICK)):
            self.differs(*self.bsd(*texts), "boot.efibootmgr")

    def test_the_other_copy_of_the_loader(self):
        src, dst = pair("solus49")
        for d, f in ((src, "bootloaderx64.efi"), (dst, "BOOT")):
            d["boot"]["efi"]["loader_interface"]["loader_image_identifier"] = \
                "\\EFI\\BOOT\\BOOTX64.EFI" if f == "BOOT" else "\\EFI\\com.solus-project\\" + f
        self.same(src, dst, "the copy of the loader the firmware started: \\EFI\\BOOT\\BOOTX64.EFI, for ")
        self.same(dst, src, "the copy of the loader the firmware started: ")
        dst["boot"]["efi"]["loader_interface"]["loader_image_identifier"] = "\\EFI\\com.solus-project\\mmx64.efi"
        self.differs(src, dst, "boot.efi.loader_interface.loader_image_identifier")

    def test_a_loader_updated_since_the_source_started(self):
        src, dst = pair("solus49")
        src["boot"]["efi"]["loader_interface"]["loader_info"] = "systemd-boot 257.10"
        src["boot"]["loader"]["evidence"][0] = 'LoaderInfo says "systemd-boot 257.10"'
        dst["boot"]["efi"]["shim_variables"].append("ShimRetainProtocol")
        self.same(src, dst, "the loader's version: systemd-boot 257.10 -> systemd-boot 261.5")
        src["boot"]["efi"]["loader_interface"]["loader_info"] = "GRUB 2.12"
        r = self.run_tool(src, dst)
        self.assertIn('DIFF boot.efi.loader_interface.loader_info: "GRUB 2.12" -> "systemd-boot 261.5"', r.stdout)
        # Alone, the variable is a difference.
        src, dst = pair("solus49")
        dst["boot"]["efi"]["shim_variables"].append("ShimRetainProtocol")
        self.differs(src, dst, "boot.efi.shim_variables")

    def test_systemd_boots_variables_are_the_firmwares(self):
        """The machine has them of any system that ran there, under GRUB too, and load restores none:
        no difference on either side, whatever the source's day."""
        what = "systemd-boot's variables, the firmware's own: "
        for guest in ("solus49", "ubuntu24-uefi"):
            with self.subTest(guest):
                src, dst = pair(guest)
                src["generated"] = "2026-12-20T00:00:00Z"
                li = dst["boot"]["efi"]["loader_interface"]
                li.update(loader_system_token=True, loader_config_timeout="8")
                self.same(src, dst, what + "loader_system_token null -> true; loader_config_timeout null -> 8")
                self.same(dst, src, what + "loader_system_token true -> null; loader_config_timeout 8 -> null")
                self.same(dst, copy.deepcopy(dst))
                src["boot"]["efi"]["loader_interface"].update(loader_config_timeout="0", loader_entry_oneshot="x.conf")
                self.same(src, dst, what + "loader_system_token null -> true; loader_config_timeout 0 -> 8; "
                          "loader_entry_oneshot x.conf -> null")
                # What systemd-boot says of the boot itself isn't among them.
                li["loader_entry_default"] = "x.conf"
                self.differs(src, dst, "boot.efi.loader_interface.loader_entry_default")

    def test_systemd_boots_random_seed(self):
        src, dst = pair("solus49")
        files = src["boot"]["esps"][0]["contents"]["files"]
        self.assertEqual(files.pop()["path"], "loader/random-seed")
        self.same(src, dst, "systemd-boot's random seed: only on the restored system")
        self.assertEqual(files.pop()["path"], "loader/loader.conf")
        self.differs(src, dst, "boot.esps.0.contents.files")


class Boots(Compare):
    """What one boot is, and not the layout."""

    def older(self):
        """Solus, started from its older entry."""
        src, dst = pair("solus49")
        b = src["boot"]
        old = b["systemd_boot"]["entries"][0]
        b["efi"]["loader_interface"]["loader_entry_selected"] = old["file"].lower()
        b["cmdline"] = {"raw": old["options"], "words": old["options"].split(), "storage": b["cmdline"]["storage"]}
        b["kernels"]["installed"][0]["running"], b["kernels"]["installed"][1]["running"] = True, False
        src["os"].update(kernel_release="6.18.21-333.current", kernel_version="#1 SMP 2026-09-10")
        return src, dst

    def test_the_source_ran_its_older_entry(self):
        src, dst = self.older()
        self.same(src, dst, "the source ran an older entry than its default: solus-current-6.18.21-333.conf ran, "
                            "solus-current-7.3.4-373.conf is the default")
        # The restored system runs it, and the source ran its default.
        self.differs(dst, src, "boot.efi.loader_interface.loader_entry_selected", "boot.cmdline", "os.kernel_", "boot.kernels.")

    def test_and_with_grub(self):
        src, dst = pair("ubuntu24-uefi")
        for d in (src, dst):
            g = d["boot"]["grub"]["grub_cfg"]
            g["default_linux"] = g["default_linux"].replace("/boot/", "(hd0,gpt2)/boot/") + " $vt_handoff"
        line = dst["boot"]["grub"]["grub_cfg"]["default_linux"]
        run = {src["os"]["kernel_release"], "6.8.0-139-generic"}
        self.assertEqual(run, {"6.8.0-149-generic", "6.8.0-139-generic"})

        def ran(d, line):
            d["boot"]["cmdline"].update(raw=line + "\n", words=line.split()[:-1] + [line.split()[-1] + "\n"])
        ran(dst, "BOOT_IMAGE=" + line.replace("$vt_handoff", "vt.handoff=7").replace("hd0", "hd1"))
        ran(src, "BOOT_IMAGE=/boot/vmlinuz-6.8.0-139-generic root=UUID=x ro")
        src["os"]["kernel_release"] = "6.8.0-139-generic"
        for k in src["boot"]["kernels"]["installed"]:
            k["running"] = k["version"] == "6.8.0-139-generic"
        self.same(src, dst, "the source ran an older entry than its default: ")
        # Not grub.cfg's default line either.
        ran(dst, "BOOT_IMAGE=" + line.replace("$vt_handoff", "quiet"))
        self.differs(src, dst, "boot.cmdline", "os.kernel_release", "boot.kernels.")

    def grub(self, *lines):
        both = pair("ubuntu24-uefi")
        for d, l in zip(both, lines):
            d["boot"]["cmdline"] = {"raw": l + "\n", "words": l.split()[:-1] + [l.split()[-1] + "\n"], "storage": {"BOOT_IMAGE": l.split()[0].split("=", 1)[1]}}
        return both

    def test_grubs_words_for_one_boot(self):
        what = "GRUB's words for one boot: "
        a = "BOOT_IMAGE=(hd0,gpt2)/vmlinuz root=/dev/x ro"
        src, dst = self.grub(a, a.replace("hd0", "hd1"))
        src["boot"]["grub"]["grubenv"], dst["boot"]["grub"]["grubenv"] = {"boot_success": "1", "saved_entry": "0"}, {"boot_success": "0", "saved_entry": "0"}
        self.same(src, dst, what + 'BOOT_IMAGE\'s hd0 -> hd1; boot_success 1 -> 0')
        self.same(*self.grub(a, a + " vt.handoff=7"), what + "vt.handoff=7 only on the restored system")
        self.same(*self.grub(a + " vt.handoff=7", a), what + "vt.handoff=7 only on the source")
        for b in (a.replace("gpt2", "gpt3"), a + " single", a.replace(" ro", ""), a.replace("(hd0,gpt2)", "")):
            with self.subTest(b):
                self.differs(*self.grub(a, b), "boot.cmdline")
        src["boot"]["grub"]["grubenv"]["saved_entry"] = "1"
        self.differs(src, dst, "boot.grub.grubenv.saved_entry")

    def test_an_older_dumps_last_word(self):
        """Before 2026-12-20 the last word kept /proc/cmdline's newline, and a bare
        one (`ro`) wasn't picked into storage (ubuntu-24.04-20261116-133442)."""
        line = "BOOT_IMAGE=/boot/vmlinuz-6.8.0-149-generic root=UUID=x ro"

        def ran(line, old=False):
            w = line.split()
            storage = {k: v for k, _, v in (x.partition("=") for x in (w[:-1] if old else w)) if k in ("BOOT_IMAGE", "root", "ro", "rw")}
            return {"raw": line, "words": w[:-1] + [w[-1] + "\n"] if old else w, "storage": storage}

        def both(old, new):
            src, dst = pair("ubuntu24-uefi")
            src["boot"]["cmdline"], dst["boot"]["cmdline"] = old, new
            return src, dst
        self.assertNotIn("ro", ran(line, old=True)["storage"])
        self.assertIn("filled in from the other dump: source boot.cmdline.storage.ro", self.same(*both(ran(line, old=True), ran(line))))
        self.same(*both(ran(line, old=True), ran(line + " vt.handoff=7")), "GRUB's words for one boot: vt.handoff=7 only on the restored system")
        # Another word is a difference, and so is a field missing with no newline to explain it.
        self.differs(*both(ran(line, old=True), ran(line[:-2] + "rw")), "boot.cmdline.")
        self.differs(*both(ran(line, old=True), ran(line[:-3])), "boot.cmdline.")
        new = ran(line)
        del new["storage"]["ro"]
        self.differs(*both(new, ran(line)), "boot.cmdline.storage.ro")
        self.differs(*both(ran(line, old=True), new | {"storage": {**new["storage"], "ro": "x"}}), "boot.cmdline.storage.ro")

    def test_a_swaps_priority(self):
        for p, q, same in ((-2, -1, True), (100, -1, False), (-2, 5, False), (10, 20, False)):
            src, dst = pair("ubuntu24-uefi")
            for d, n in ((src, p), (dst, q)):
                d["storage"]["swaps"] = [{"file": "/dev/vda2", "type": "partition", "size_bytes": 1048576, "priority": n, "device": "vda2"}]
            with self.subTest(p=p, q=q):
                if same:
                    self.same(src, dst, f"a swap's priority, the kernel's own: /dev/vda2 {p} -> {q}")
                else:
                    self.differs(src, dst, "storage.swaps.0.priority")

    def new_swap(self, d):
        x = next(x for x in d["storage"]["dm_devices"] if x["dm"]["dm_name"] == "label-1")
        old, x["content"]["uuid"] = x["content"]["uuid"], "0c0c0c0c-0000-4000-8000-0000000000bb"
        x["links"] = [l.replace(old, x["content"]["uuid"]) for l in x["links"]]

    def test_a_swap_with_a_random_key(self):
        src, dst = pair("bs1-ubuntu2610-zfsenc")
        self.new_swap(dst)
        self.same(src, dst, "a swap with a new random key at each boot: label-1 ")
        for d in (src, dst):
            d["storage"]["crypttab"][0]["key_file"] = "/etc/swap.key"
        self.differs(src, dst, "storage.dm_devices.1.")

    def test_puppys_own(self):
        src, dst = pair("solus49")
        dst["host"]["machine_id"] = "0" * 32
        self.differs(src, dst, "host.machine_id")
        for d, n in ((src, 1700), (dst, 1771)):
            d["boot"]["puppy"] = {"save": {"upper_entries": n, "path": "/x"}}
        self.same(src, dst, "Puppy's own at each boot: machine_id ")
        dst["boot"]["puppy"]["save"]["path"] = "/y"
        self.differs(src, dst, "boot.puppy.save.path")


class Older(Compare):
    """A backup made before bko-holt's dump had a field, restored since.  The
    corpus dumps are from 2026-11-08 to 2026-11-14 where no day is given."""

    LACKS = "fields the source's older bko-holt didn't record: "

    def restored(self, guest, generated=None):
        """GUEST's old dump, and one of the restored system with today's sections."""
        src, dst = pair(guest)
        self.assertEqual([k for k in ("keyboard", "time") if k in src], [])
        src["generated"] = generated or src["generated"]
        now, _ = pair("deepin25")
        dst.update({k: now[k] for k in ("generated", "keyboard", "time")})
        dst["storage"]["sys_tz_minuteswest"] = -60
        return src, dst

    def test_a_restore_since_2026_12_07(self):
        for guest, more in (("solus49", ""), ("debian13", "btrfs.top_level null; ")):
            with self.subTest(guest):
                src, dst = self.restored(guest)
                for b in dst["storage"]["btrfs"]:
                    b["top_level"] = None
                self.same(src, dst, self.LACKS + f"storage.sys_tz_minuteswest -60; {more}keyboard; time")
                # The other way round each is a loss.
                self.differs(dst, src, "keyboard.", "time.", "storage.sys_tz_minuteswest", *["storage.btrfs."] * bool(more))

    def test_a_real_difference_beside_them(self):
        src, dst = self.restored("solus49")
        disk(dst)["partitions"][2]["partlabel"] = "x"
        self.assertIn("\ndifferences: 1\n", self.differs(src, dst, "storage.disks.0.partitions.2.partlabel"))

    def test_a_section_both_have(self):
        src, dst = pair("deepin25")
        dst["time"]["zone"] = "UTC"
        dst["keyboard"]["xkb"]["layout"] = "de"
        self.differs(src, dst, "time.zone", "keyboard.xkb.layout")
        src, dst = pair("deepin25")
        del dst["keyboard"]
        self.differs(src, dst, "keyboard.")

    def test_keyboards_prompts(self):
        src, dst = pair("deepin25")
        self.assertTrue(src["keyboard"].pop("prompts"))
        src["generated"] = "2026-12-07T20:00:00Z"
        self.same(src, dst, self.LACKS + "keyboard.prompts")
        self.differs(dst, src, "keyboard.prompts")

    def test_gentoos(self):
        src, dst = self.restored("gentoo-systemd")
        dst["boot"]["gentoo"] = {"chost": "x86_64-pc-linux-gnu", "bls": True}
        dst["storage"]["dmcrypt"] = [{"target": "swap", "source": "/dev/vda3"}]
        self.same(src, dst, self.LACKS + "storage.sys_tz_minuteswest -60; keyboard; time; boot.gentoo; storage.dmcrypt")
        # A dump of today's bko-holt has boot.gentoo on every Gentoo, and
        # storage.dmcrypt only where /etc/conf.d/dmcrypt says something.
        for d in (src, dst):
            d.update(generated="2026-12-20T00:00:00Z", keyboard=dst["keyboard"], time=dst["time"])
            d["storage"]["sys_tz_minuteswest"] = -60
            d["boot"]["gentoo"] = {"chost": "x86_64-pc-linux-gnu", "bls": True}
        self.differs(src, dst, "storage.dmcrypt.")
        del src["boot"]["gentoo"]["bls"]
        del dst["storage"]["dmcrypt"]
        self.differs(src, dst, "boot.gentoo.bls")

    def test_the_day_is_the_bko_holts(self):
        """A run's bko-holt may be days older than its dump: a field that every
        newer one writes tells (guix-20261126-052113, of one from before 2026-11-24)."""
        src, dst = self.restored("debian13", "2026-12-05T00:00:00Z")
        dst["boot"]["initramfs"]["update_initramfs"] = True         # (written since 2026-12-02, where it is so)
        self.same(src, dst, self.LACKS + "storage.sys_tz_minuteswest -60; initramfs.update_initramfs true; keyboard; time")
        src["storage"]["sys_tz_minuteswest"] = -60
        self.differs(src, dst, "boot.initramfs.update_initramfs")
        # And one that is there: what earlier ones wrote isn't missing for its age.
        del src["storage"]["sys_tz_minuteswest"]
        src.update(keyboard=dst["keyboard"], time=dst["time"])
        self.differs(src, dst, "storage.sys_tz_minuteswest", "boot.initramfs.update_initramfs")

    def test_a_reformat_tells_no_age(self):
        """btrfs where the source had none has a top_level, and the source's dump isn't old for that."""
        src, dst = pair("solus49")
        self.assertEqual(src["storage"]["btrfs"], [])
        src["generated"] = "2026-12-20T00:00:00Z"
        dst["storage"]["btrfs"] = [{"uuid": "0c0c0c0c-0000-4000-8000-0000000000cc", "top_level": None}]
        dst["storage"]["dmcrypt"] = [{"target": "swap"}]
        self.differs(src, dst, "storage.btrfs.", "storage.dmcrypt.")

    def test_vanillas_command(self):
        """The mount's command, and its note, which names it since."""
        src, dst = self.restored("vanilla3")
        got = [x for x in dst["storage"]["backup_sources"] if x.get("mount")]
        for x in got:
            x["mount"]["command"] = ["bko-holt", "ro-mount", x["mount"]["device"], x["path"]]
            x["note"] = "not mounted on the running system: a backup runs `mount.command`"
        self.assertEqual(len(got), 2)
        self.same(src, dst, self.LACKS + "storage.sys_tz_minuteswest -60; keyboard; time; mount.command")
        got[0]["mount"]["options"] = "rw"
        self.differs(src, dst, "storage.backup_sources.3.mount.options")

    def test_a_key_file_with_a_link(self):
        """Which luksFormat made a header (judge.py's own rule), and where the
        link on a crypttab key file's path leads: a dump of 2026-12-23 has
        neither, and is told by the first."""
        src, dst = self.restored("debian13-hostile", "2026-12-23T20:00:00Z")
        src.update(keyboard=dst["keyboard"], time=dst["time"])
        src["storage"]["sys_tz_minuteswest"] = -60
        for d in (src, dst):
            for b in d["storage"]["btrfs"]:
                b.setdefault("top_level", None)
        link = {"key_file_resolved": "/root/disk.key", "key_file_regular": True}
        dst["storage"]["crypttab"][0].update(link)
        said = self.LACKS + "crypttab.key_file_resolved /root/disk.key; crypttab.key_file_regular true"
        self.same(src, dst, said)
        header = [next(p["content"] for p in disk(d)["partitions"] if p["name"] == "vda2") for d in (src, dst)]
        self.assertEqual([c["type"] for c in header], ["crypto_LUKS"] * 2)
        header[1]["format_id"] = "b" * 16
        # Dumped days later by the same old bko-holt; then by one of today's.
        src["generated"] = "2026-12-30T00:00:00Z"
        self.assertIn("format_id", self.same(src, dst, self.LACKS))
        header[0]["format_id"] = "a" * 16
        self.differs(src, dst, "storage.crypttab.0.key_file_resolved", "storage.crypttab.0.key_file_regular")

    def test_the_size_of_an_orphan_file(self):
        """A dump of 2026-12-23 hasn't the size of an ext4's orphan file; one
        with it is held to it."""
        src, dst = self.restored("solus49", "2026-12-23T20:00:00Z")
        src.update(keyboard=dst["keyboard"], time=dst["time"])
        src["storage"]["sys_tz_minuteswest"] = -60
        root = [next(p["content"] for p in disk(d)["partitions"] if "orphan_file" in ((p.get("content") or {}).get("features") or [])) for d in (src, dst)]
        root[1]["orphan_file_blocks"] = 512
        said = "content.orphan_file_blocks 512"
        self.same(src, dst, self.LACKS + said)
        # Dumped days later by the same old bko-holt; then by one of today's.
        src["generated"] = "2026-12-30T00:00:00Z"
        self.same(src, dst, self.LACKS + said)
        root[0]["orphan_file_blocks"] = 2
        self.differs(src, dst, "storage.disks.0.partitions.2.content.orphan_file_blocks")

    def test_what_vanilla_lacked(self):
        """vanilla-3.0-20261117-132713 and kaos-20261213-162117 (x13, 2026-12-31): the hidden mounts
        looked for, which package database it is, /etc/lsb-release's name."""
        new = {"storage": ("covered_by_recorded", True), "boot": ("package_db", "dpkg"), "os": ("distrib_id", "Vanilla")}
        src, dst = self.restored("vanilla3")
        for k, (f, v) in new.items():
            dst[k][f] = v
        out = self.same(src, dst, self.LACKS)
        for said in ("storage.covered_by_recorded true", "boot.package_db dpkg", "os.distrib_id Vanilla"):
            self.assertIn(said, out)
        # The other way round each is a loss; and what both have is compared.
        self.differs(dst, src, *(f"{k}.{f}" for k, (f, _) in new.items()), "keyboard.", "time.", "storage.sys_tz_minuteswest")
        src = copy.deepcopy(dst)
        dst["boot"]["package_db"], dst["os"]["distrib_id"] = "rpm", "Other"
        self.differs(src, dst, "boot.package_db", "os.distrib_id")
        # A source that has the older two is from after them: only the last may be new.
        del src["os"]["distrib_id"]
        dst["boot"]["package_db"] = "dpkg"
        src["generated"] = "2026-12-28T00:00:00Z"
        self.same(src, dst, self.LACKS + "os.distrib_id Other")
        src["generated"] = "2026-12-30T00:00:00Z"
        self.differs(src, dst, "os.distrib_id")

    def key_file_pair(self, slots=(6, 5)):
        """A LUKS2 container with a passphrase's slot and the key file's (1), by
        their kdf_time, as an old bko-holt dumped it and as load restored it:
        slot 1 at slot 0's cost (nitrux-7.0.0-20261215-205248, x13, 2027-01-01)."""
        src, dst = self.restored("debian13-hostile", "2026-12-15T20:52:49Z")
        src.update(keyboard=dst["keyboard"], time=dst["time"])
        src["storage"]["sys_tz_minuteswest"] = -60
        made = []
        for d, times in ((src, slots), (dst, (slots[0], slots[0]))):
            for b in d["storage"]["btrfs"]:
                b.setdefault("top_level", None)
            c = next(p["content"] for p in disk(d)["partitions"] if p["name"] == "vda2")
            uuid = c["uuid"]
            c.clear()
            c.update(type="crypto_LUKS", version="2", uuid=uuid, tokens=[], keyslots=[
                {"id": str(i), "kdf": "argon2id", "kdf_hash": None, "kdf_time": t, "kdf_memory": 1048576, "kdf_cpus": 4, "kdf_iterations": None}
                for i, t in enumerate(times)])
            made.append(c)
        made[1].update(format_id="a" * 16, crypttab_key_file={"key_file": "/keyfile1.bin", "slot": 1})
        return src, dst, *made

    COST = "the cost of a key file's LUKS key slot, "
    SLOT = "storage.disks.0.partitions.1.content.keyslots."

    def test_a_key_files_slot_at_anothers_cost(self):
        src, dst, a, b = self.key_file_pair()
        out = self.same(src, dst, self.COST, self.LACKS)
        self.assertIn(": /dev/vda2 slot 1 kdf_time 5 -> 6\n", out)
        # The slot that asks for the least memory is the one load takes, a token's never.
        a["keyslots"].append(dict(a["keyslots"][0], id="2", kdf_memory=65536, kdf_time=9))
        b["keyslots"].append(dict(a["keyslots"][2]))
        self.differs(src, dst, self.SLOT + "1.kdf_time")
        b["keyslots"][1].update(kdf_memory=65536, kdf_time=9)
        self.assertIn("kdf_time 5 -> 9, kdf_memory 1048576 -> 65536", self.same(src, dst, self.COST, self.LACKS))
        for c in (a, b):
            c["tokens"] = [{"id": "0", "type": "systemd-tpm2", "keyslots": ["2"]}]
        self.differs(src, dst, self.SLOT + "1.kdf_")

    def test_a_key_slots_cost_is_else_a_difference(self):
        def third(src, dst, a, b):
            b["keyslots"][1]["kdf_time"] = 4                        # no slot's of the source: a benchmark's
        def passphrase(src, dst, a, b):
            b["keyslots"][1]["kdf_time"] = 5
            b["keyslots"][0]["kdf_time"] = 5                        # not the key file's slot
        def other_slot(src, dst, a, b):
            b["crypttab_key_file"]["slot"] = 0
        def other_file(src, dst, a, b):
            b["crypttab_key_file"]["key_file"] = "/other.bin"
        def opens_nothing(src, dst, a, b):
            del b["crypttab_key_file"]
        def pinned(src, dst, a, b):
            for d in (src, dst):
                d["storage"]["crypttab"][0]["options"] = ["luks", "key-slot=1"]
        def newer(src, dst, a, b):
            a["format_id"] = "b" * 16
            src["generated"] = "2026-12-30T00:00:00Z"
        for change in (third, passphrase, other_slot, other_file, opens_nothing, pinned, newer):
            with self.subTest(change.__name__):
                src, dst, a, b = self.key_file_pair()
                change(src, dst, a, b)
                out = self.run_tool(src, dst).stdout
                self.assertNotIn("allowed: " + self.COST, out)
                slot = 0 if change is passphrase else 1
                self.assertIn(f"DIFF {self.SLOT}{slot}.kdf_time: ", out)
        # Its record there, the source's bko-holt told load the slot.
        src, dst, a, b = self.key_file_pair()
        a["crypttab_key_file"] = dict(b["crypttab_key_file"])
        self.differs(src, dst, self.SLOT + "1.kdf_time")

    def test_initramfs_tools_conf_d(self):
        """MODULES from initramfs.conf alone, until 2026-12-25 (the same run)."""
        src, dst = self.restored("debian13-hostile", "2026-12-15T20:52:49Z")
        src["storage"]["sys_tz_minuteswest"] = -60
        rule = "initramfs-tools' settings, of which the source's older bko-holt read initramfs.conf alone: modules most -> dep"
        dst["boot"]["initramfs"]["modules"] = "dep"
        self.same(src, dst, rule, self.LACKS)
        dst["boot"]["initramfs"]["generator"] = "dracut"
        self.differs(src, dst, "boot.initramfs.generator")
        dst["boot"]["initramfs"].update(generator="initramfs-tools", modules=None)
        self.differs(src, dst, "boot.initramfs.modules")
        # A source of a bko-holt that read conf.d too.
        src, dst = pair("debian13-hostile")
        src["generated"] = "2026-12-30T00:00:00Z"
        dst["boot"]["initramfs"]["modules"] = "dep"
        self.differs(src, dst, "boot.initramfs.modules")

    def test_initramfs_tools_keymap(self):
        """KEYMAP without the packages' conf-hooks.d, until 2026-12-23 (lib-deepin-x13, 2027-01-01)."""
        rule = "the start-up prompt's keymap, for which the source's older bko-holt didn't read conf-hooks.d: why "
        name = " (luks_crypt0)"
        hook = "conf-hooks.d/cryptsetup KEYMAP=y"
        none = hook + ", but console-setup isn't installed" + name

        def two(why, **more):
            src, dst = pair("deepin25")
            self.assertEqual(src["keyboard"]["boot_prompt"]["why"], "initramfs.conf KEYMAP=n" + name)
            dst["keyboard"]["boot_prompt"].update(why=why, **more)
            return src, dst

        self.same(*two(none), rule)
        self.assertIn("; us_fallback true -> false\n", self.same(*two(hook + name, us_fallback=False), rule))
        why, us, layout = (f"keyboard.boot_prompt.{k}" for k in ("why", "us_fallback", "xkb.layout"))
        self.differs(*two(none, us_fallback=False), us)
        self.differs(*two(hook + name, us_fallback=False, xkb={"layout": "de", "variant": None}), layout)
        for other in (none.replace("crypt0", "crypt1"), "initramfs.conf KEYMAP=y" + name, none.replace("=y", "=n"), "conf.d/x KEYMAP=y" + name):
            with self.subTest(other):
                self.differs(*two(other), why)
        self.differs(*two(none, builder="dracut"), why, "keyboard.boot_prompt.builder")
        src, dst = two(none)
        self.differs(dst, src, why)                     # the hook's file lost
        src["generated"] = "2026-12-30T00:00:00Z"       # a bko-holt that read it
        self.differs(src, dst, why)

    def test_what_a_disk_holds_itself(self):
        """A FAT on the disk itself, an MBR with nothing but its code: a dump of
        2026-12-23 has neither's field, and is told by tool.features."""
        src, dst = self.restored("debian13-hostile", "2026-12-23T20:00:00Z")
        src.update(keyboard=dst["keyboard"], time=dst["time"])
        src["storage"]["sys_tz_minuteswest"] = -60
        for d in (src, dst):
            for b in d["storage"]["btrfs"]:
                b.setdefault("top_level", None)
        dst["tool"]["features"] = ["whole_disk_content"]
        disk(dst)["partition_table"]["whole_disk"] = True
        disk(dst)["boot_code"]["code_b64"] = "AA=="
        said = "tool.features; partition_table.whole_disk true; boot_code.code_b64 AA=="
        self.same(src, dst, self.LACKS + said)
        # Dumped days later by the same old bko-holt; then by one of today's.
        src["generated"] = "2026-12-30T00:00:00Z"
        self.same(src, dst, self.LACKS + said)
        src["tool"]["features"] = ["whole_disk_content"]
        self.differs(src, dst, "storage.disks.0.partition_table.whole_disk", "storage.disks.0.boot_code.code_b64")

    def test_a_ufs_whose_settings_the_source_lacks(self):
        """tunefs -p's: {} or nothing in a dump of before 2026-12-27, of a plain UFS
        and of one on GELI.  ACLs that are on now are said; what the source's dump
        has is compared."""
        rule = "a UFS's settings, which the source's older bko-holt didn't record: "
        off = {"-a": "disabled", "-N": "disabled", "-l": "disabled", "-n": "enabled", "-L": ""}
        nfs4 = {**off, "-N": "enabled"}
        for guest, inside, said in (("hardenedbsd15", False, ["/dev/vtbd0p3"]),
                                    ("freebsd15-geli-ufs", True, ["/dev/vtbd0p3.eli", "/dev/vtbd0p4.eli"])):
            with self.subTest(guest=guest):
                def ufs(d, inside=inside):
                    found = [p["geli"] if inside else p for p in disk(d)["partitions"] if "tunefs" in (p.get("geli") or p)]
                    self.assertEqual(len(found), len(said))
                    return found
                src, dst = pair(guest)
                self.assertEqual([x["tunefs"] for x in ufs(src)], [{}] * len(said))
                a, b = ufs(src), ufs(dst)
                for x in b:
                    x["tunefs"] = dict(off)
                self.assertNotIn("NOTE", self.same(src, dst, rule + "; ".join(said)))
                b[0]["tunefs"] = dict(nfs4)
                note = " (NOTE: ACLs are on, tunefs -N: check that the source had them)"
                self.same(src, dst, rule + "; ".join([said[0] + note, *said[1:]]))
                for x in a:
                    del x["tunefs"]
                self.same(src, dst, rule + said[0] + note)
                # The source's known: a difference, and one the restored system lacks.
                for x in a:
                    x["tunefs"] = dict(off)
                self.differs(src, dst, "storage.disks.0.partitions.2." + ("geli." if inside else "") + "tunefs.-N")
                self.assertEqual(self.run_tool(dst, pair(guest)[0]).returncode, 1)
                # Not a UFS on the source: nothing of the new one's is hidden.
                for x in a:
                    del x["tunefs"]
                    x["content"]["type"] = "ext2fs"
                self.assertIn("tunefs", self.run_tool(src, dst).stdout.partition("DIFF ")[2])

    def test_every_section_is_named(self):
        """A section the dump gains goes into ADDED with its day, or a restore of
        every older backup shows it as a difference in each of its fields."""
        old, _ = pair("solus49")
        added = [re.compile(x) for x in re.findall(r'(?m)^    \("2026-\d\d-\d\d", (?:True|False), r"(.*)"\),', TOOL.read_text())]
        self.assertGreater(len(added), 15)
        report = (REPO / "holt/src/report.rs").read_text()
        for name, at, had in (("out", "", {*old, "luks_headers"}), ("storage", "storage.", {*old["storage"], "luks_headers", "qubes"})):
            text = one(rf"(?s)\n    let {name} = Obj::new\(\)\n(        \.set.*?;)\n", report, f"report.rs's {name}")
            keys = re.findall(r'(?m)^        \.set(?:_some)?\(\s*"(\w+)"', text)
            self.assertGreaterEqual(len(keys), 12)
            self.assertEqual([k for k in keys if k not in had and not any(x.fullmatch(at + k) for x in added)], [],
                             "bs1-layout's ADDED has no entry for it")


class ZfsBootMenu(Compare):
    """void-20261119-133257 (a100, 2027-01-01): an old run of an encrypted ZFS
    root with two boot environments, whose passphrase was typed this time."""

    MARK = "BackShot1's own mark of how ZFSBootMenu unlocked: "
    EMPTY = "a boot environment that the backup has no files of: "
    QUOTAS = "the dump's warning of quotas it couldn't read"

    def setUp(self):
        super().setUp()
        self.manifest("etc", "run", "run/bko-be.txt")

    def manifest(self, *paths):
        (self.t / "baseline").mkdir(exist_ok=True)
        (self.t / "baseline/manifest.tsv").write_text("".join(f"{p}\t0o40755\t0\t0\t5\t1\t-\t-\n" for p in paths))

    def other(self, d):
        """The boot environment that isn't booted."""
        x, = [b for b in d["boot"]["zfsbootmenu"]["bes"] if not b["mounted"]]
        return x

    def test_the_mark(self):
        def marked(*marks):
            both = pair("void-zbm-enc")
            for d, m in zip(both, marks):
                c = d["boot"]["cmdline"]
                c["raw"] += f" bs1.zbm={m}"
                c["words"] = [*(w.strip() for w in c["words"]), f"bs1.zbm={m}\n"]
            return both
        out = self.same(*marked("zroot:drive", "zroot:typed"), self.MARK)
        self.assertIn("bs1.zbm=zroot:drive (source); bs1.zbm=zroot:typed (restored)", out)
        self.same(*marked("zroot:typed", "zroot:typed"))
        self.differs(*marked("zroot:drive", "tank:typed"), "boot.cmdline.")
        src, dst = marked("zroot:drive", "zroot:typed")
        for k, v in (("raw", dst["boot"]["cmdline"]["raw"] + " x"), ("words", [*dst["boot"]["cmdline"]["words"], "x"])):
            dst["boot"]["cmdline"][k] = v
        self.differs(src, dst, "boot.cmdline.")

    def emptied(self):
        src, dst = pair("void-zbm-enc")
        self.assertTrue(self.other(src)["kernels"])
        self.other(dst).update(kernels=[], initramfs=[])
        return src, dst

    def test_a_boot_environment_not_in_the_backup(self):
        src, dst = self.emptied()
        name = self.other(src)["name"]
        self.assertIn(f"zroot/ROOT/{name} (empty on the restored system)", self.same(src, dst, self.EMPTY))

    def test_one_that_is_in_the_backup(self):
        """A loss, whatever else: a file of it in the manifest, no manifest or a
        cut one, one of its kernels there, the booted one's gone."""
        kernels = "boot.zfsbootmenu.bes."
        src, dst = self.emptied()
        self.manifest("etc", "run/bko-be/" + self.other(src)["name"] + "/etc")
        self.differs(src, dst, kernels)
        self.manifest()
        self.differs(src, dst, kernels)
        (self.t / "baseline/manifest.tsv").unlink()
        self.differs(src, dst, kernels)
        self.manifest("etc")
        self.other(dst)["initramfs"] = self.other(src)["initramfs"]
        self.differs(src, dst, kernels)
        src, dst = self.emptied()
        self.other(dst)["read"] = False
        self.differs(src, dst, kernels)
        src, dst = pair("void-zbm-enc")
        for b in dst["boot"]["zfsbootmenu"]["bes"]:
            if b["mounted"]:
                b.update(kernels=[], initramfs=[])
        self.differs(src, dst, kernels)

    def warned(self, names, day="2026-11-19"):
        """The restored system's dump with the warning, in the words of holt's own."""
        code = (REPO / "holt/src/report/zfs_rules.rs").read_text()
        said = re.sub(r"\\\n\s*", "", one(r'(?s)"(ZFS: the dump couldn\'t check these for \{what\}, as \{reason\}: \{\}\. .*?)"', code, "the warning"))
        why = one(r'^const FAILED: &str = "(.*)";', code, "its reason")
        src, dst = pair("void-zbm-enc")
        src["generated"] = f"{day}T13:32:58Z"
        said = said.replace("{what}", "quotas for users, groups and projects").replace("{reason}", why).replace("{}", names)
        dst["warnings"] = [*dst["warnings"], said]
        return src, dst

    def test_quotas_nobody_could_read(self):
        src, _ = pair("void-zbm-enc")
        sets = src["storage"]["zfs"]["tools"]["datasets"]
        off, on = ([x["name"] for x in sets if x["mounted"] == m] for m in ("no", "yes"))
        self.assertIn(f"{', '.join(off)} (NOTE: ", self.same(*self.warned(", ".join(off)), self.QUOTAS))
        self.differs(*self.warned(", ".join([*off, on[0]])), "warnings.")       # one that is mounted
        self.differs(*self.warned(", ".join(off) + " and 2 more"), "warnings.")
        self.differs(*self.warned(", ".join(off), day="2026-12-29"), "warnings.")   # the source's would have said it


class NoBtrfsProgram(Compare):
    """kali-2026.3-20261121-132446 (a100, 2027-01-02): a btrfs at /srv, and no
    btrfs program.  The dump says since 2026-12-22 that the default subvolume
    couldn't be read either."""

    RULE = "the dump's warning of a btrfs's default subvolume it couldn't read"

    def warned(self, day="2026-11-21", why="isn't installed"):
        """Both dumps without what the program tells, and the warnings in holt's own words."""
        code = (REPO / "holt/src/report/btrfs.rs").read_text()
        unlisted = one(r'"(btrfs \{uuid\}: `btrfs subvolume list \{at\}` .*? listed)"', code, "the list's warning")
        default = one(r'sys\.warn\(format!\("(btrfs \{uuid\}: `btrfs subvolume get-default \{at\}` \{why\}: .*?)"\)\)', code, "the default's warning")
        src, dst = pair("solus49")
        src["generated"] = f"{day}T13:24:47Z"
        uuid, at = "26b86508-bef4-489d-b848-fff5adf48f0f", "/srv"
        unlisted, default = (x.replace("{uuid}", uuid).replace("{at}", at).replace("{why}", why) for x in (unlisted, default))
        for d in (src, dst):
            d["storage"]["btrfs"] = [{"uuid": uuid, "mounted": True, "subvolumes": None, "default_subvolume": None}]
            d["warnings"] = [*d["warnings"], unlisted]
        dst["warnings"].insert(-1, default)     # (holt says it first)
        return src, dst

    def test_the_older_dump_did_not_say_it(self):
        out = self.same(*self.warned(), self.RULE)
        self.assertIn("26b86508-bef4-489d-b848-fff5adf48f0f at /srv (NOTE: ", out)

    def test_what_stays_a_difference(self):
        self.differs(*self.warned(day="2026-12-22"), "warnings.")       # the source's would have said it
        self.differs(*self.warned(why="failed"), "warnings.")           # the program is there
        src, dst = self.warned()
        src["warnings"].pop()                                           # the source's subvolumes were listed
        self.differs(src, dst, "warnings.")
        src, dst = self.warned()
        src["storage"]["btrfs"][0]["default_subvolume"] = {"id": 5}     # its default is known
        self.differs(src, dst, "warnings.", "storage.btrfs.")
        src, dst = self.warned()
        dst["warnings"][-2] = dst["warnings"][-2].replace("/srv", "/home")     # at another place
        self.differs(src, dst, "warnings.")
        src, dst = self.warned()
        dst["warnings"].append("something else")
        self.differs(src, dst, "warnings.")


class Rest(Compare):
    """What load makes again, the dump's own words, and the options."""

    def test_grub_made_again_with_more(self):
        src, dst = pair("ubuntu24-uefi")
        g = dst["boot"]["grub"]
        g["grub_cfg"]["modules"].append("luks2")
        g["grub_cfg"]["search_uuids"].append(disk(dst)["partitions"][0]["content"]["uuid"])
        g["installed_platforms"].append("i386-pc")
        self.same(src, dst, "GRUB's files made again by load, with more: modules luks2; search_uuids ")
        g["grub_cfg"]["search_uuids"][-1] = "0c0c0c0c-0000-4000-8000-0000000000cc"
        self.differs(src, dst, "boot.grub.grub_cfg.search_uuids")
        src, dst = pair("ubuntu24-uefi")
        dst["boot"]["grub"]["grub_cfg"]["modules"].remove("ext2")
        self.differs(src, dst, "boot.grub.grub_cfg.modules")

    KERNEL, ROOT = "/boot/vmlinuz-6.8.0-149-generic", "root=UUID=0d0d0d0d-0000-4000-8000-00000000000d"

    def vitruvian(self, words="ro rw quiet splash loglevel=3", resume=True):
        """VitruvianOS's installer's menu, and update-grub's after the restore,
        with WORDS in it (made from its two real pairs of dumps)."""
        both = src, dst = pair("ubuntu24-uefi")
        part = disk(src)["partitions"][-1]
        part["content"] = disk(dst)["partitions"][-1]["content"] = {"type": "swap", "uuid": "5a5a5a5a-0000-4000-8000-00000000005a"}
        lines = (f"($root){self.KERNEL} {self.ROOT} rw quiet splash" + " resume=UUID=5a5a5a5a-0000-4000-8000-00000000005a" * resume,
                 f"{self.KERNEL} {self.ROOT} {words}")
        for d, line, title, run in zip(both, lines, ("Vitruvian", "Vitruvian GNU/Linux, with Linux 6.8.0-149-generic"), ("(hd1,gpt3)", "")):
            g = d["boot"]["grub"]
            g["default_grub"] = {"GRUB_DISTRIBUTOR": "Vitruvian", "GRUB_CMDLINE_LINUX": "rw", "GRUB_CMDLINE_LINUX_DEFAULT": "quiet splash loglevel=3"}
            g["grub_cfg"].update(entries=[title, "Vitruvian (Safe Mode)"], default_linux=line,
                                 default_initrd="($root)" * (d is src) + "/boot/initrd.img-6.8.0-149-generic")
            ran = ["BOOT_IMAGE=" + run + line.split()[0].replace("($root)", ""), *line.split()[1:]]
            d["boot"]["cmdline"] = {"raw": " ".join(ran) + "\n", "words": ran[:-1] + [ran[-1] + "\n"], "storage": {"BOOT_IMAGE": ran[0]}}
        src["boot"]["grub"]["grub_cfg"]["modules"], dst["boot"]["grub"]["grub_cfg"]["modules"] = ["part_msdos", "ext2"], ["ext2", "bli"]
        src["boot"]["efi"]["loader_interface"] = dict.fromkeys(dst["boot"]["efi"]["loader_interface"])
        dst["boot"]["efi"]["loader_interface"] = dict(src["boot"]["efi"]["loader_interface"], loader_info="GRUB 2.12-9+deb13u4",
                                                      loader_device_partuuid=next(p["uuid"] for p in disk(dst)["partitions"] if p["type"].startswith("c12a7328-")))
        return both

    def test_vitruvians_menu(self):
        what = "VitruvianOS's own GRUB menu made Debian's by load: "
        self.same(*self.vitruvian(), what)
        self.same(*self.vitruvian(resume=False), what)

    def test_vitruvians_menu_is_what_its_settings_say(self):
        """Another word than /etc/default/grub's, or another system."""
        fields = "boot.cmdline.", "boot.grub.grub_cfg.", "boot.efi.loader_interface.loader_"
        for words in ("ro rw quiet splash", "ro rw quiet splash loglevel=3 single", "rw quiet splash loglevel=3"):
            with self.subTest(words):
                self.differs(*self.vitruvian(words), *fields)
        src, dst = self.vitruvian()
        for d in (src, dst):
            d["boot"]["grub"]["default_grub"]["GRUB_DISTRIBUTOR"] = "Debian"
        self.differs(src, dst, *fields)
        # A word of the installer's that is lost, and is no resume= of the swap.
        for lost in ("resume=UUID=0c0c0c0c-0000-4000-8000-0000000000cc", "cryptdevice=/dev/sda3:root"):
            with self.subTest(lost):
                src, dst = self.vitruvian(resume=False)
                g, c = src["boot"]["grub"]["grub_cfg"], src["boot"]["cmdline"]
                g["default_linux"] += " " + lost
                c.update(raw=c["raw"].strip() + f" {lost}\n", words=[w.strip() for w in c["words"]] + [lost])
                self.differs(src, dst, *fields)
        # Beside the rule: an entry of the menu, the running kernel, and the loader's ESP.
        src, dst = self.vitruvian()
        dst["boot"]["grub"]["grub_cfg"]["entries"].pop()
        self.differs(src, dst, *fields)
        src, dst = self.vitruvian()
        dst["boot"]["cmdline"]["words"].insert(3, "single")
        self.differs(src, dst, *fields)
        src, dst = self.vitruvian()
        dst["boot"]["efi"]["loader_interface"]["loader_device_partuuid"] = "0c0c0c0c-0000-4000-8000-0000000000cc"
        self.differs(src, dst, "boot.efi.loader_interface.loader_")

    def test_deepins_header(self):
        src, dst = pair("deepin25")
        src["warnings"] = ["deepin: a kept LUKS2 header is a file of its own: keep it with this dump"]
        dst["warnings"] = ["deepin: the LUKS2 header of nvme0n1p3 isn't kept: load would make a new container"]
        self.same(src, dst, "the dump's warning about the LUKS2 header: only phase 1's dump kept it")
        dst["warnings"].append("cryptsetup failed")
        self.differs(src, dst, "warnings")

    def opts(self, more, *opts):
        src, dst = pair("solus49")
        disk(dst)["size_bytes"] += more
        r = self.run_tool(src, dst, *opts)
        return one(r"^judge\.py (.*):$", r.stdout, "judge.py's options")

    def test_the_options(self):
        """judge.py gets the run's own, and the two disks' sizes."""
        gib = 1 << 30
        self.assertEqual(self.opts(0), "--nvram-kept")
        self.assertEqual(self.opts(gib), f"--nvram-kept --grow {gib}")
        self.assertEqual(self.opts(-gib, "--fit-pct", "90"), f"--nvram-kept --fit {-gib} --fit-pct 90")
        self.assertEqual(self.opts(gib, "--reformat", "/=xfs", "--reformat", "/home=ext4", "--fit-pct", "75"),
                         f"--nvram-kept --reformat /=xfs --reformat /home=ext4 --fit {gib} --fit-pct 75")

    def test_a_zvol_is_no_disk(self):
        """Ubuntu's keystore, zd0: the machine still has one disk, and a bigger one is said."""
        gib = 1 << 30
        for link in (True, False):
            src, dst = pair("bs1-ubuntu2610-zfsenc")
            z = src["storage"]["disks"][1]
            self.assertEqual((z["name"], z["kind"]), ("zd0", "disk"))
            self.assertIn("/dev/zvol/rpool/keystore", z["links"])
            disk(dst)["size_bytes"] += 256 * gib
            disk(dst)["partition_table"]["last_usable_lba"] += 256 * gib // 512
            for d in (src, dst):
                if link:
                    d["storage"]["disks"][1]["name"] = "zvol0"
                else:
                    d["storage"]["disks"][1]["links"] = []
            with self.subTest(link=link):
                self.assertIn(f"judge.py --nvram-kept --grow {256 * gib}:\n", self.same(src, dst))

    def test_the_storage_first(self):
        """judge.py goes from boot to time; bs1-verify shows the first 40 lines."""
        src, dst = pair("deepin25")
        dst["boot"]["packages"]["x"] = "1"
        dst["host"]["hostname"] = "x"
        dst["time"]["zone"] = "UTC"
        disk(dst)["partitions"][2]["partlabel"] = "x"
        dst["storage"]["fstab"][0]["options"] = "x"
        out = self.differs(src, dst, "boot.", "host.", "time.", "storage.")
        got = [l.split()[1].partition(".")[0] for l in out.splitlines() if l.startswith("DIFF ")]
        self.assertEqual(got, sorted(got, key=lambda x: x != "storage"))
        self.assertEqual({*got}, {"storage", "boot", "host", "time"})
        self.assertRegex(out.splitlines()[-2], r"^\d+ differences, \d+ ignored, of \d+ fields$")

    def test_a_reformatted_filesystem(self):
        src, dst = pair("solus49")
        dst["storage"]["mounts"][0]["fstype"] = "xfs"
        self.assertEqual(self.run_tool(src, dst).returncode, 1)
        r = self.run_tool(src, dst, "--reformat", "/=xfs")
        self.assertNotIn("DIFF storage.mounts", r.stdout)

    def refused(self, r, why):
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn(why, r.stderr)
        self.assertNotRegex(r.stdout, r"(?m)^differences: ")

    def test_what_cant_be_compared(self):
        """Exit 2, never a difference's 1."""
        src, dst = pair("solus49")
        self.refused(self.run_tool(src, ""), "bs1-layout: JSONDecodeError: ")
        self.refused(self.run_tool(src, "[]"), "bs1-layout: ")
        self.refused(self.run_tool(src, dst, "--fit-pct", "all"), "bs1-layout: judge.py gave no count (exit 1)\nTraceback")
        self.refused(subprocess.run([sys.executable, "-B", str(TOOL), "x"], capture_output=True, text=True), "bs1-layout [--reformat")
        self.refused(subprocess.run([sys.executable, "-B", str(TOOL), "/no/x", "/no/y"], capture_output=True, text=True), "bs1-layout: FileNotFoundError: ")
        d = self.t / "drive"
        d.mkdir()
        shutil.copy(TOOL, d)
        self.refused(self.run_tool(src, dst, tool=d / "bs1-layout"), "judge.py isn't beside this script")
        for text, rc in (("print('3 differences, 0 ignored, of 9 fields')", 0),
                         ("print('0 differences, 0 ignored, of 9 fields'); raise SystemExit(1)", 1)):
            (d / "judge.py").write_text(text)
            self.refused(self.run_tool(src, dst, tool=d / "bs1-layout"), f"judge.py gave no count (exit {rc})")

    def test_judge_beside_it_on_the_drive(self):
        d = self.t / "drive"
        d.mkdir()
        shutil.copy(TOOL, d)
        shutil.copy(JUDGE, d)
        self.assertEqual(self.run_tool(*pair("solus49"), tool=d / "bs1-layout").returncode, 0)
        self.assertEqual(sorted(p.name for p in d.iterdir()), ["bs1-layout", "judge.py"])


class OnTheDrive(Compare):
    """The drive has one directory, not the repository's: what judge.py finds
    by its place there must be beside it."""

    def setUp(self):
        super().setUp()
        self.d = self.t / "drive"
        self.d.mkdir()
        for p in (TOOL, JUDGE, BS1 / "bs1-manifest", REPO / "testvm" / "ostree_paths.py"):
            shutil.copy(p, self.d)
        self.tool = self.d / "bs1-layout"

    def alike(self, src, dst):
        """What the drive's gives, and it is what the repository's does."""
        r = self.run_tool(src, dst, tool=self.tool)
        self.assertEqual(r.stderr, "")
        here = self.run_tool(src, dst)
        self.assertEqual((r.returncode, r.stdout), (here.returncode, here.stdout))
        return r.stdout

    def test_steamos(self):
        """judge.py takes its overlay marks from bs1-manifest."""
        src, dst = pair("steamos3")
        self.assertRegex(self.alike(src, dst), r"slot A: \d+ /etc origins paired .*\n0 differences, .*\ndifferences: 0\n")
        slot = next(x for x in dst["boot"]["steamos"]["slots"] if x["slot"] == "B")
        gone = slot["etc_origins"].pop()["path"]
        self.assertIn(f"DIFF steamos: slot B: /etc's copied-up {gone} was paired with its lower file on the source, and isn't restored",
                      self.alike(src, dst))
        self.assertEqual(sorted(p.name for p in self.d.iterdir()), ["bs1-layout", "bs1-manifest", "judge.py", "ostree_paths.py"])

    def test_every_dump(self):
        def run(f):
            r = subprocess.run([sys.executable, "-B", str(self.tool), str(f), str(f)], capture_output=True, text=True)
            return f.parent.name, r.returncode in (0, 1), r.stderr
        dumps = sorted((REPO / "holt/tests/corpus").glob("*/src.json"))
        self.assertGreater(len(dumps), 100)
        with ThreadPoolExecutor(4) as ex:
            self.assertEqual([r for r in ex.map(run, dumps) if r[1:] != (True, "")], [])

    def test_judge_looks_for_nothing_else(self):
        """Another file that judge.py finds by its own place: does bs1-layout (WHOLE) give it the drive's?"""
        self.assertEqual(re.findall(r".*__file__.*", JUDGE.read_text()), [
            '    p = os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "realworld", "backshot1", "bs1-manifest")'])


class LongValues(Compare):
    """judge.py cuts each value at 200 characters and doesn't mark it: two that
    differ only after that were printed alike."""

    def sides(self, src, dst, key):
        """The two values and the rest of the only DIFF line, which is KEY's."""
        out = self.differs(src, dst, key + ": ")
        return re.fullmatch(r'DIFF \S+: (.*) -> (.*?)( \(cut: .*\))?', one(r"^DIFF .*$", out, "the difference")).groups()

    def test_a_kernel_command_lines_last_word(self):
        for guest in ("deepin25", "guix15-luks", "mageia10", "nixos2605", "pearos2611", "truenas25"):
            with self.subTest(guest):
                src, dst = pair(guest)
                g = dst["boot"]["grub"]["grub_cfg"]
                old = g["default_linux"]
                self.assertGreater(len(old), 200)
                g["default_linux"] += " bko.extra=1"
                self.assertEqual(self.sides(src, dst, "boot.grub.grub_cfg.default_linux"),
                                 (json.dumps(old), json.dumps(old + " bko.extra=1"), None))

    def test_what_judge_compares_under_another_name(self):
        """judge.py sorts the mounts, and drops and sorts boot entries: neither side's line in the dump has the number it says."""
        src, dst = pair("solus49")
        long = "rw,lowerdir=" + "/l" * 120
        for d, at, last in ((src, 0, "a"), (dst, len(dst["storage"]["mounts"]), "b")):
            d["storage"]["mounts"].insert(at, {"source": "overlay", "target": "/~", "fstype": "overlay", "options": long + last})
        n = len(src["storage"]["mounts"]) - 1
        self.assertEqual(self.sides(src, dst, f"storage.mounts.{n}.options"), (f'"{long}a"', f'"{long}b"', None))

    def test_a_very_long_one(self):
        """An ESP's image is 700 KB: only what is around the first difference, and that it was cut."""
        src, dst = pair("solus49")
        head, tail = "h" * 5000, "t" * 90000
        for d, own in ((src, "OLD"), (dst, "NEWER")):
            d["storage"]["fstab"][0]["options"] = head + own + tail
        a, b, cut = self.sides(src, dst, "storage.fstab.0.options")
        self.assertEqual(a, "..." + "h" * 60 + "OLD" + "t" * 197 + "...")
        self.assertEqual(b, "..." + "h" * 60 + "NEWER" + "t" * 195 + "...")
        self.assertEqual(cut, " (cut: from character 4942 of 95005 and 95007)")
        # At its very start, at its end, and one the other dump hasn't got.
        src["storage"]["fstab"][0]["options"] = "x" + tail
        dst["storage"]["fstab"][0]["options"] = "y" + tail
        self.assertEqual(self.sides(src, dst, "storage.fstab.0.options")[:2], tuple(f'"{c}' + "t" * 258 + "..." for c in "xy"))
        src["storage"]["fstab"][0]["options"] = tail
        dst["storage"]["fstab"][0]["options"] = tail + ",ro"
        self.assertEqual(self.sides(src, dst, "storage.fstab.0.options")[:2], ("..." + "t" * 60 + '"', "..." + "t" * 60 + ',ro"'))
        del src["storage"]["fstab"][0]["options"]
        self.assertEqual(self.sides(src, dst, "storage.fstab.0.options")[:2], ('"<absent>"', '"' + "t" * 259 + "..."))

    def test_words_that_look_like_the_lines_own(self):
        src, dst = pair("solus49")
        text = 'a: "b" -> "c" (cut: d), ' + "e" * 600
        src["storage"]["fstab"][0]["options"], dst["storage"]["fstab"][0]["options"] = text + "1", text + "2"
        line = one(r"^DIFF .*$", self.differs(src, dst, "storage.fstab.0.options"), "the difference")
        self.assertEqual(line, 'DIFF storage.fstab.0.options: ...{0}1" -> ...{0}2" (cut: from character 570 of 631 and 631)'.format("e" * 60))


class Step(Compare):
    """bs1-verify's step: a check like its others, which doesn't stop it; with
    LAYOUT=note, one that can't fail a run."""

    def step(self, here, src=None, dst=None, switch="check", reformat=None, plan=None):
        """The step run with HERE's tools: its output, its count of failed checks."""
        v = VERIFY.read_text()
        self.assertEqual(v.count("\nLAYOUT=check\n"), 1, "it isn't a check")
        a = self.t / "attempt"
        a.mkdir(exist_ok=True)
        for f, d in ((self.t / "layout.json", src), (a / "after.json", dst)):
            f.write_text(d if isinstance(d, str) else json.dumps(d))
        for n, text in (("reformat", reformat), ("plan.txt", plan)):
            if text is not None:
                (a / n).write_text(text)
        opts = v[v.index("\nreformatted= layout_args=()\n"):v.index('[[ -z $fit ]] || layout_args+=(--fit-pct "$fit")\n')]
        body = v[v.index('TMPDIR=$ATTEMPT python3 "$HERE/bs1-layout"'):v.index('\nstep "the files, against the manifest')]
        script = "\n".join((
            "set -uo pipefail", f"LAYOUT={switch}", f"HERE={here} RUN={self.t} ATTEMPT={a} LOG={a}/verify.log fails=0",
            one(r"^say\(\) .*$", (BS1 / "bs1-common").read_text(), "say"), re.search(r"(?ms)^check\(\) .*?^\}$", v)[0],
            "na=0", one(r"^not_applicable\(\) .*$", v, "not_applicable"),
            "fstype_at() { sed -n \"s,^$1=,,p\" $ATTEMPT/reformat; }", opts, '[[ -z $fit ]] || layout_args+=(--fit-pct "$fit")', body,
            'echo "fails: $fails"; echo "last: $layout_out"'))
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, stdin=subprocess.DEVNULL)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stderr, "")
        out = re.sub(r"(?m)^\d\d:\d\d:\d\d ", "", r.stdout)
        return out, int(one(r"^fails: (\d+)$", out, "the count"))

    def drive(self, layout=TOOL.read_text(), judge=JUDGE.read_text()):
        """A drive's backshot1/ with bs1-layout and judge.py, or other text in their place (None: not there)."""
        d = Path(tempfile.mkdtemp(dir=self.t))
        for n, text in (("bs1-layout", layout), ("judge.py", judge)):
            if text is not None:
                (d / n).write_text(text)
        return d

    WHAT = "the layout comparison with the source's dump: "

    def test_no_difference(self):
        out, fails = self.step(self.drive(), *pair("solus49"), switch="note")
        self.assertIn(f"\n  note  {self.WHAT}no differences\n", "\n" + out)
        self.assertEqual(fails, 0)
        out, fails = self.step(self.drive(), *pair("solus49"))
        self.assertEqual((out.splitlines()[0], fails), (f"  ok    {self.WHAT}no differences", 0))

    def test_what_the_backup_lacks_is_not_checked(self):
        """A boot environment that came back empty, as the backup has none of it: n/a, in the RESULT's count."""
        src, dst = pair("void-zbm-enc")
        for b in dst["boot"]["zfsbootmenu"]["bes"]:
            if not b["mounted"]:
                b.update(kernels=[], initramfs=[])
        (self.t / "baseline").mkdir()
        (self.t / "baseline/manifest.tsv").write_text("etc\t-\n")
        out, fails = self.step(self.drive(), src, dst)
        self.assertRegex(out, r"(?m)^  n/a   the files of every boot environment: the backup has none of zroot/ROOT/\S+ \(empty")
        self.assertIn(f"  ok    {self.WHAT}no differences", out)
        self.assertEqual(fails, 0)

    def changed(self):
        src, dst = pair("solus49")
        disk(src)["links"].append("/dev/disk/by-label/old")
        disk(dst)["partitions"][2]["partlabel"] = "FAIL"
        return src, dst

    def test_a_difference(self):
        out, fails = self.step(self.drive(), *self.changed(), switch="note")
        self.assertEqual(out.splitlines()[:3], [
            "        allowed: the label of what had the whole disk before: /dev/disk/by-label/old",
            '        DIFF storage.disks.0.partitions.2.partlabel: "" -> "FAIL"',
            f"  note  {self.WHAT}1 differences (layout-compare.txt); a note, which stops nothing"])
        self.assertEqual(fails, 0)
        self.assertNotRegex(out, r"(?m)^\s*FAIL\b")      # (bs1-d7 counts such lines)
        self.assertIn("\ndifferences: 1\n", (self.t / "attempt/layout-compare.txt").read_text())
        out, fails = self.step(self.drive(), *self.changed())
        self.assertEqual((out.splitlines()[2], fails), (f"  FAIL  {self.WHAT}1 differences (layout-compare.txt)", 1))

    def test_the_storage_is_shown(self):
        """However much of the boot differs, the 40 lines have it."""
        src, dst = self.changed()
        for n in range(50):
            dst["boot"]["packages"][f"p{n}"] = "1"
        out, _ = self.step(self.drive(), src, dst)
        lines = out.splitlines()
        self.assertIn('        DIFF storage.disks.0.partitions.2.partlabel: "" -> "FAIL"', lines)
        self.assertEqual(lines[40], f"  FAIL  {self.WHAT}51 differences (layout-compare.txt)")

    def test_a_long_line_is_whole(self):
        """What differs may be at the end of one, and the words of a rule are said nowhere else."""
        src, dst = pair("solus49")
        for d, last in ((src, "quiet"), (dst, "splash")):
            d["storage"]["fstab"][0]["options"] = "x-of=" + "a" * 230 + "," + last
        old = [f"/dev/disk/by-label/{c * 60}" for c in "abcdef"]
        disk(src)["links"] += old
        out, _ = self.step(self.drive(), src, dst)
        self.assertEqual(out.splitlines()[:2], [
            "        allowed: the label of what had the whole disk before: " + "; ".join(old),
            '        DIFF storage.fstab.0.options: "x-of={0},quiet" -> "x-of={0},splash"'.format("a" * 230)])

    def test_what_cant_be_made(self):
        both = pair("solus49")
        for name, drive, args, why in (
                ("no after.json", self.drive(), (both[0], ""), "JSONDecodeError: "),
                ("no judge.py", self.drive(judge=None), both, "FileNotFoundError: judge.py isn't beside this script"),
                ("no bs1-layout", self.drive(layout=None), both, "bs1-layout"),
                ("judge.py ends early", self.drive(judge="raise KeyError('storage')"), both, "KeyError: 'storage'"),
                ("bs1-layout ends early", self.drive(layout="raise KeyError('storage')"), both, "KeyError: 'storage'"),
                ("a count and no end", self.drive(layout="print('differences: 0'); raise SystemExit(1)"), both, "")):
            with self.subTest(name):
                out, fails = self.step(drive, *args, switch="note")
                self.assertIn(f"\n  note  {self.WHAT}couldn't be made (layout-compare.err); a note, which stops nothing\n", "\n" + out)
                self.assertIn(why, out)
                self.assertEqual(fails, 0)
                out, fails = self.step(drive, *args)
                self.assertIn(f"\n  FAIL  {self.WHAT}couldn't be made (layout-compare.err)\n", "\n" + out)
                self.assertEqual(fails, 1)

    def test_the_runs_own_options(self):
        """What bs1-restore was given; and nothing is written to the restored system."""
        echo = "import os, sys; print('allowed:', os.environ['TMPDIR'], *sys.argv[1:]); print('differences: 0')"
        files = f"{self.t}/layout.json {self.t}/attempt/after.json"
        for reformat, plan, opts in ((None, None, ""), ("/=xfs\n/home=ext4\n", None, "--reformat /=xfs --reformat /home=ext4 "),
                                     (None, "#   nvme0n1 -> /dev/vdb: fitted with --fit-largest 75%: 64 GiB\n",
                                      f"--plan {self.t}/attempt/plan.txt --fit-pct 75 ")):
            with self.subTest(opts):
                out, _ = self.step(self.drive(layout=echo), {}, {}, reformat=reformat, plan=plan)
                self.assertIn(f"        allowed: {self.t}/attempt {opts}{files}\n", out)
                for n in ("reformat", "plan.txt"):
                    (self.t / "attempt" / n).unlink(missing_ok=True)

    def test_said_again_before_the_result(self):
        self.assertIn('\nsay "$layout_out"\nif [[ $fails -eq 0 ]]; then r=PASS; ', VERIFY.read_text())

    def test_staged(self):
        """With every way onto the drive (its hashes: test_bs1_drive_check.py)."""
        t = (BS1 / "backshot1").read_text()
        self.assertIn('\n    cp "$here/bs1-layout" "$t/"', t)
        self.assertIn('\n    scp -q "${OPTS[@]}" "$here/bs1-layout" "root@$HOST:$d/backshot1/"', t)
        self.assertIn('\n    names.append(os.path.join(HERE, "bs1-layout"))\n', (BS1 / "bs1-qemu.py").read_text())


if __name__ == "__main__":
    unittest.main()
