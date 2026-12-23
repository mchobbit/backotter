"""stick-stacks S3's stacks-dumpdiff.py (docs/design/stick-stacks.md): the normalizer takes
out only the booted environment's fields, and what is left comes out as JSON paths, list
items by their key.  No farm, no guests: two small hand-made dumps."""

import copy
import importlib.util
import contextlib
import io
import json
import os
import tempfile
import unittest
from contextlib import redirect_stdout

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(os.path.dirname(os.path.dirname(HERE)), "realworld", "stacks-dumpdiff.py")
spec = importlib.util.spec_from_file_location("stacks_dumpdiff", TOOL)
dd = importlib.util.module_from_spec(spec)
spec.loader.exec_module(dd)


def running() -> dict:
    return {
        "generated": "2026-12-08T12:47:01Z",
        "host": {"hostname": "g1", "dmi": {"product_name": "Standard PC (i440FX + PIIX, 1996)"}},
        "os": {"id": "rocky", "kernel_release": "6.12.0-1", "kernel_version": "#1 SMP"},
        "firmware": {"mode": "uefi", "secure_boot": True, "setup_mode": False},
        "boot": {"cmdline": {"raw": "root=/dev/mapper/rl-root ro"},
                 "efi": {"boot_current": "0001", "boot_order": ["0006", "0001"]},
                 "kernels": {"installed": [{"version": "6.12.0-1", "running": True}]},
                 "loader": {"name": "grub", "via_shim": True,
                            "evidence": ["shim's MOK variables are set", "an ESP holds grubx64.efi"]}},
        "time": {"zone": "UTC", "measured_at": "2026-12-08T12:47:01Z"},
        "storage": {
            "disks": [{"name": "vda", "devno": "254:0", "read_only": False, "links": ["/dev/disk/by-diskseq/9"],
                       "holders": [], "partitions": [
                           {"name": "vda1", "devno": "254:1", "read_only": False, "holders": ["dm-0", "dm-1"],
                            "content": {"type": "ext4", "features": ["has_journal", "needs_recovery", "extent"],
                                        "last_mounted_on": "/boot"}}]}],
            "dm_devices": [
                {"name": "dm-0", "devno": "253:0", "read_only": False, "discard": True,
                 "dm": {"dm_name": "rl-root"}, "content": {"type": "xfs", "free_blocks": 10}},
                {"name": "dm-1", "devno": "253:1", "read_only": False, "dm": {"dm_name": "rl-swap"},
                 "content": {"type": "swap"}}],
            "loop_devices": [{"name": "loop0", "backing_file": "/var/lib/snapd/snaps/core.snap"}],
            "other_devices": [{"name": "sr0", "kind": "rom"}],
            "topology": {"loop0 (loop, 66.8 MiB)": {},
                         "vda (disk, 16 GiB, gpt)": {"vda1 (partition, 15 GiB) LVM2_member": {
                             "dm-0 (dm, 13 GiB, rl-root) xfs on /": {}}}},
            "mounts": [
                {"target": "/", "device": "dm-0", "fstype": "xfs", "options": "rw,relatime",
                 "super_options": "rw,seclabel,attr2,inode64", "size_bytes": 10 << 30,
                 "used_bytes": 2 << 30, "available_bytes": 8 << 30},
                {"target": "/boot", "device": "vda1", "fstype": "ext4", "options": "rw,relatime",
                 "super_options": "rw", "size_bytes": 1 << 30, "used_bytes": 100 << 20,
                 "available_bytes": 900 << 20}],
            "swaps": [{"file": "/dev/dm-1", "type": "partition"}],
            "fstab": [{"spec": "/dev/mapper/rl-root", "file": "/", "type": "xfs", "options": "defaults",
                       "resolves_to": "dm-0"}],
            "zfs": {"pools_from_labels": [{"name": "tank", "txg": 588}],
                    "tools": {"imported_pools": [{"name": "tank", "allocated": 2 << 30, "free": 8 << 30,
                                                  "vdevs": {"vdevs": {"tank": {"alloc_space": 2 << 30}}},
                                                  "properties": {"altroot": "-", "cachefile": "-", "readonly": "off"},
                                                  "local_properties": {}}],
                              "datasets": [{"name": "tank/data", "used": 5 << 30, "available": 9 << 30,
                                            "mountpoint": "/data",
                                            "properties": {"mountpoint": {"value": "/data", "source": "local"}}}]}},
        },
    }


def offline_from(r: dict) -> dict:
    """What the stick makes of the same disks: every field of the environment changed."""
    o = copy.deepcopy(r)
    o["generated"] = "2026-12-08T12:48:00Z"
    o["host"]["dmi"] = {"product_name": "Standard PC (Q35 + ICH9, 2009)"}
    o["os"].update(kernel_release="7.3.0-11-generic", kernel_version="#12-Ubuntu")
    o["firmware"].update(secure_boot=None, setup_mode=None)
    o["boot"]["cmdline"] = {"raw": "BOOT_IMAGE=/casper/vmlinuz hostname=backotter"}
    o["boot"]["efi"] = {"boot_current": "0001", "boot_order": ["0001"]}
    o["boot"]["kernels"]["installed"][0]["running"] = False
    o["boot"]["loader"]["evidence"] = ["an ESP holds grubx64.efi", "shim (EFI/rocky/shimx64.efi) is beside it"]
    o["time"].update(zone="Etc/UTC", measured_at="2026-12-08T12:48:00Z")
    s = o["storage"]
    s["disks"][0].update(devno="253:0", read_only=True, links=["/dev/disk/by-diskseq/3", "/dev/disk/by-id/x"])
    p = s["disks"][0]["partitions"][0]
    p.update(devno="253:1", read_only=True, holders=["dm-1", "dm-0"])
    p["content"].update(features=["has_journal", "extent"], last_mounted_on="/target/boot")
    # The stick made the swap mapping first: the numbers swap.
    root, swap = s["dm_devices"]
    root.update(name="dm-1", devno="252:1", read_only=True, discard=False)
    swap.update(name="dm-0", devno="252:0", read_only=True)
    s["dm_devices"] = [swap, root]
    s["loop_devices"] = [{"name": "loop0", "backing_file": "/cdrom/casper/x.squashfs"},
                         {"name": "loop1", "backing_file": "/cdrom/casper/y.squashfs"}]
    s["other_devices"] = [{"name": "sr0", "kind": "rom"}, {"name": "zram0", "kind": "zram"}]
    s["topology"] = {"loop0 (loop, 779 MiB)": {},
                     "vda (disk, 16 GiB, gpt)": {"vda1 (partition, 15 GiB) LVM2_member": {
                         "dm-1 (dm, 13 GiB, rl-root) xfs on /": {}}}}
    s["mounts"] = [
        {"target": "/boot", "device": "vda1", "fstype": "ext4", "options": "ro,relatime",
         "super_options": "ro,norecovery", "size_bytes": 1 << 30, "used_bytes": 90 << 20,
         "available_bytes": 910 << 20},
        {"target": "/", "device": "dm-1", "fstype": "xfs", "options": "ro,relatime",
         "super_options": "ro,inode64,norecovery", "size_bytes": 10 << 30,
         "used_bytes": 1 << 30, "available_bytes": 9 << 30}]
    s["swaps"] = [{"file": "/dev/zram0", "type": "partition", "device": "zram0"}]
    s["fstab"][0]["resolves_to"] = "dm-1"
    s["zfs"]["pools_from_labels"][0]["txg"] = 489
    pool = s["zfs"]["tools"]["imported_pools"][0]
    pool["properties"].update(altroot="/mnt/bko-src", cachefile="none", readonly="on")
    pool.update(allocated=(2 << 30) - (12 << 20), free=(8 << 30) + (12 << 20))
    pool["vdevs"]["vdevs"]["tank"].pop("alloc_space")
    pool["local_properties"].update(altroot="/mnt/bko-src", cachefile="none")
    s["zfs"]["tools"]["datasets"][0].update(used=(5 << 30) - (1 << 20), available=10 << 30)
    return o


class Normalizer(unittest.TestCase):
    def test_environment_only_differences_vanish(self):
        r = running()
        out = dd.compare(r, offline_from(r))
        self.assertEqual(out["differences"], [])
        applied = {n["rule"] for n in out["normalized"] if n["applied"]}
        for rule in ("run_time", "kernel", "cmdline", "nvram", "loader_evidence", "firmware_live", "rig_machine",
                     "runtime_devices", "swaps", "read_only", "mount_state", "fs_live", "udev_links",
                     "kernel_names", "devno", "dm_discard", "zfs_live", "zfs_alloc", "zone_alias"):
            self.assertIn(rule, applied)

    def test_every_rule_has_a_reason(self):
        for name, fn, reason in dd.RULES:
            self.assertTrue(callable(fn))
            self.assertGreater(len(reason), 30, name)

    def test_installed_system_differences_stay(self):
        r = running()
        o = offline_from(r)
        o["host"]["hostname"] = "backotter"
        o["firmware"]["mode"] = "bios"
        o["boot"]["loader"]["via_shim"] = False
        o["storage"]["fstab"][0]["options"] = "ro"
        o["storage"]["mounts"][0]["super_options"] = "ro,norecovery,fmask=0022"
        o["storage"]["dm_devices"][1]["content"]["free_blocks"] = 11
        o["storage"]["zfs"]["tools"]["datasets"][0]["mountpoint"] = "/mnt/bko-src/data"
        o["storage"]["zfs"]["tools"]["imported_pools"][0]["allocated"] = 0
        paths = {d["path"]: (d["running"], d["offline"]) for d in dd.compare(r, o)["differences"]}
        self.assertEqual(paths["host.hostname"], ("g1", "backotter"))
        self.assertEqual(paths["firmware.mode"], ("uefi", "bios"))
        self.assertEqual(paths["boot.loader.via_shim"], (True, False))
        self.assertEqual(paths["storage.fstab[file=/].options"], ("defaults", "ro"))
        self.assertEqual(paths["storage.mounts[target=/boot].super_options"], ("", "fmask=0022"))
        # Matched by the dm name, whatever its number.
        self.assertEqual(paths["storage.dm_devices[name=dm[rl-root]].content.free_blocks"], (10, 11))
        # The altroot in a mountpoint, a read-only import's allocated 0: kept.
        self.assertEqual(paths["storage.zfs.tools.datasets[name=tank/data].mountpoint"],
                         ("/data", "/mnt/bko-src/data"))
        self.assertEqual(paths["storage.zfs.tools.imported_pools[name=tank].allocated"], (2 << 30, 0))
        self.assertEqual(len(paths), 8, paths)

    def test_used_bytes_beyond_the_slack_stay(self):
        r = running()
        o = offline_from(r)
        o["storage"]["mounts"][0]["used_bytes"] = 600 << 20     # /boot, ext4: 500 MiB more
        paths = [d["path"] for d in dd.compare(r, o)["differences"]]
        self.assertEqual(paths, ["storage.mounts[target=/boot].used_bytes"])

    def test_no_normalize_shows_all(self):
        r = running()
        self.assertGreater(len(dd.compare(r, offline_from(r), use_rules=False)["differences"]), 20)

    def test_inputs_are_not_changed(self):
        r = running()
        o = offline_from(r)
        r0, o0 = copy.deepcopy(r), copy.deepcopy(o)
        dd.compare(r, o)
        self.assertEqual((r, o), (r0, o0))


class Diff(unittest.TestCase):
    def test_absent_and_keyed_lists(self):
        a = {"x": [{"name": "a", "v": 1}, {"name": "b", "v": 2}], "y": 1}
        b = {"x": [{"name": "b", "v": 3}, {"name": "c", "v": 4}], "z": 2}
        got = {d["path"]: (d["running"], d["offline"]) for d in dd.diff(a, b)}
        self.assertEqual(got["x[name=a]"], ({"name": "a", "v": 1}, dd.ABSENT))
        self.assertEqual(got["x[name=b].v"], (2, 3))
        self.assertEqual(got["x[name=c]"], (dd.ABSENT, {"name": "c", "v": 4}))
        self.assertEqual(got["y"], (1, dd.ABSENT))
        self.assertEqual(got["z"], (dd.ABSENT, 2))

    def test_order_of_keyed_lists(self):
        a = {"x": [{"name": "a"}, {"name": "b"}]}
        b = {"x": [{"name": "b"}, {"name": "a"}]}
        self.assertEqual([d["path"] for d in dd.diff(a, b)], ["x[order]"])

    def test_unkeyed_lists_by_index(self):
        self.assertEqual([d["path"] for d in dd.diff({"x": [{"v": 1}]}, {"x": [{"v": 2}, {"v": 3}]})],
                         ["x[0].v", "x[1]"])


class Cli(unittest.TestCase):
    def run_main(self, *args):
        buf = io.StringIO()
        with redirect_stdout(buf), contextlib.redirect_stderr(io.StringIO()):
            rc = dd.main(list(args))
        return rc, buf.getvalue()

    def test_exit_codes_and_json(self):
        r = running()
        with tempfile.TemporaryDirectory() as t:
            pr, po, pb = (os.path.join(t, n) for n in ("r.json", "o.json", "b.json"))
            o = offline_from(r)
            o["host"]["hostname"] = "backotter"
            for path, doc in ((pr, r), (po, offline_from(r)), (pb, o)):
                with open(path, "w") as f:
                    json.dump(doc, f)
            rc, out = self.run_main(pr, po)
            self.assertEqual(rc, 0)
            self.assertIn("# 0 difference(s)", out)
            rc, out = self.run_main(pr, pb, "--json")
            self.assertEqual(rc, 1)
            doc = json.loads(out)
            self.assertEqual(doc["differences"], [{"path": "host.hostname", "running": "g1",
                                                   "offline": "backotter"}])
            self.assertTrue(all("reason" in n for n in doc["normalized"]))
            self.assertEqual(self.run_main(pr)[0], 2)
            self.assertEqual(self.run_main(pr, os.path.join(t, "missing.json"))[0], 2)
            rc, out = self.run_main("--rules")
            self.assertEqual(rc, 0)
            self.assertIn("nvram:", out)


if __name__ == "__main__":
    unittest.main()
