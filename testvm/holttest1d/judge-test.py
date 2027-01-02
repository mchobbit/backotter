#!/usr/bin/env python3
"""judge.py --fit's self-test: hand-made dumps, no host and no VM.

    python3 -I testvm/holttest1d/judge-test.py        (or -m unittest discover)

Each case makes a source dump of one guest's disk, the restored dump a fit
would leave, and runs judge.py the way ht1.sh does.  A fit may change the
numbers that follow from the new size and nothing else, so every case has its
twin: the wrong partition fitted, the wrong amount, a changed UUID or an LV
that didn't give up its extents must all come back a DIFF.
"""

import copy
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
JUDGE = os.path.join(HERE, "judge.py")
BASH44 = subprocess.run(["bash", "-c", "((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404))"]).returncode == 0
GIB = 1 << 30
MIB = 1 << 20


def ext4(size, uuid="11111111-1111-4111-8111-111111111111"):
    """An ext4 superblock as the dump records it, filling SIZE bytes."""
    return {"type": "ext4", "usage": "filesystem", "uuid": uuid, "label": None, "version": "1.0",
            "block_size": 4096, "blocks": size // 4096, "size_bytes": size, "free_blocks": size // 8192,
            "inodes": size // 16384, "inodes_per_group": 8192, "free_inodes": 1000, "inode_size": 256, "reserved_blocks": size // 81920,
            "reserved_gdt_blocks": 127, "state": "clean"}


def xfs(size, uuid="22222222-2222-4222-8222-222222222222"):
    return {"type": "xfs", "usage": "filesystem", "uuid": uuid, "label": None, "version": "5",
            "block_size": 4096, "blocks": size // 4096, "size_bytes": size, "sector_size": 512,
            "inode_size": 512, "ag_count": 4, "ag_blocks": size // 4096 // 4, "log_internal": True,
            "log_blocks": 16384, "free_blocks": size // 8192}


def btrfs(size, uuid="33333333-3333-4333-8333-333333333333"):
    return {"type": "btrfs", "usage": "filesystem", "uuid": uuid, "label": None, "total_bytes": size,
            "bytes_used": size // 4, "num_devices": 1, "sector_size": 4096, "node_size": 16384,
            "device": {"devid": 1, "uuid": "44444444-4444-4444-8444-444444444444", "total_bytes": size,
                       "bytes_used": size // 4}}


def swap(size):
    return {"type": "swap", "usage": "other", "uuid": "55555555-5555-4555-8555-555555555555",
            "label": None, "version": "1", "page_size": 4096, "last_page": size // 4096 - 1,
            "size_bytes": size}


def part(name, number, start, sectors, content, gpt=False, **extra):
    p = {"name": name, "number": number, "start_lba": start, "sectors": sectors,
         "start_bytes": start * 512, "size_bytes": sectors * 512, "uuid": f"aaaaaaaa-{number:04d}",
         "content": content, "mounted_at": []}
    if gpt:
        p["end_lba"] = start + sectors - 1
        p["type"] = "0fc63daf-8483-4772-8e79-3d69d8477de4"
    else:
        p["type"] = "0x83"
        p["logical"] = False
        p["extended"] = False
    p.update(extra)
    return p


def disk(name, size, parts, gpt=False):
    d = {"name": name, "path": f"/dev/{name}", "kind": "disk", "size_bytes": size,
         "size": f"{size // GIB} GiB", "logical_sector_size": 512, "physical_sector_size": 512,
         "partitions": parts, "content": None, "mounted_at": []}
    if gpt:
        last = size // 512 - 1
        d["partition_table"] = {"type": "gpt", "sector_size": 512, "disk_guid": "66666666-6666-4666-8666-666666666666",
                                "first_usable_lba": 34, "last_usable_lba": last - 33, "backup_lba": last,
                                "entry_count": 128, "entry_size": 128,
                                "protective_mbr": {"present": True, "hybrid": False,
                                                   "entries": [{"number": 1, "start_lba": 1, "sectors": last,
                                                                "sectors_bytes": None, "size_bytes": last * 512,
                                                                "type": "0xee"}]}}
    else:
        d["partition_table"] = {"type": "dos", "sector_size": 512, "disk_signature": "c0ffee01"}
    return d


def dump(disks, **storage):
    """A dump with just what judge.py reads: the OS family, and the storage."""
    d = {"generated": "2026-11-09T00:00:00Z", "tool": {"version": "0.2.5"},
         "os": {"family": "linux", "pretty_name": "Test Linux"},
         "storage": {"disks": disks}, "warnings": []}
    d["storage"].update(storage)
    return d


def mbr_guest():
    """/boot, swap, then / filling the disk: the layout of most of the guests."""
    root = 27260928
    return dump([disk("vda", 16 * GIB, [
        part("vda1", 1, 2048, 2097152, ext4(1 * GIB, "77777777-7777-4777-8777-777777777777")),
        part("vda2", 2, 2099200, 4194304, swap(2 * GIB)),
        part("vda3", 3, 6293504, root, ext4(root * 512)),
    ])])


def gpt_guest():
    """An ESP, / and swap at the end of the disk: / is fitted and swap moves."""
    root = 27260928
    return dump([disk("vda", 16 * GIB, [
        part("vda1", 1, 2048, 2097152, ext4(1 * GIB, "88888888-8888-4888-8888-888888888888"), gpt=True),
        part("vda2", 2, 2099200, root, xfs(root * 512), gpt=True),
        part("vda3", 3, 29360128, 4192256, swap(4192256 * 512), gpt=True),
    ], gpt=True)])


def lvm_guest():
    """A PV holding one VG with swap and root, every extent allocated."""
    pv = 31451136
    extent = 4 * MIB
    root_lv, swap_lv = 3429 * extent, 410 * extent
    pvc = {"type": "LVM2_member", "usage": "raid", "uuid": "pvuuid-0001", "label": None,
           "version": "LVM2 001", "device_size": pv * 512, "data_area_offset": 1 * MIB,
           "vg_name": "vg0", "vg_uuid": "vguuid-0001"}
    lvm = {"volume_groups": [{
        "name": "vg0", "id": "vguuid-0001", "seqno": 3, "format": "lvm2",
        "extent_size_bytes": extent, "max_lv": 0, "max_pv": 0,
        "physical_volumes": [{"name": "pv0", "id": "pvuuid-0001", "device_hint": "/dev/vda3",
                              "dev_size_bytes": pv * 512, "pe_start_bytes": 1 * MIB,
                              "pe_count": 3839, "device": "vda3"}],
        "logical_volumes": [
            {"name": "swap", "id": "lvswap", "size_bytes": swap_lv, "active_device": "dm-1",
             "segments": [{"start_extent": 0, "extent_count": 410, "type": "striped",
                           "stripe_count": 1, "stripes": ["pv0", 3429]}]},
            {"name": "root", "id": "lvroot", "size_bytes": root_lv, "active_device": "dm-0",
             "segments": [{"start_extent": 0, "extent_count": 3429, "type": "striped",
                           "stripe_count": 1, "stripes": ["pv0", 0]}]}],
    }]}
    dms = [
        {"name": "dm-0", "path": "/dev/dm-0", "kind": "dm", "size_bytes": root_lv,
         "size": "13.4 GiB", "logical_sector_size": 512, "partition_table": None, "partitions": [],
         "content": xfs(root_lv, "99999999-9999-4999-8999-999999999999"), "mounted_at": ["/"],
         "dm": {"dm_name": "vg0-root", "target": "lvm", "vg": "vg0", "lv": "root"}},
        {"name": "dm-1", "path": "/dev/dm-1", "kind": "dm", "size_bytes": swap_lv,
         "size": "1.6 GiB", "logical_sector_size": 512, "partition_table": None, "partitions": [],
         "content": swap(swap_lv), "mounted_at": [],
         "dm": {"dm_name": "vg0-swap", "target": "lvm", "vg": "vg0", "lv": "swap"}},
    ]
    return dump([disk("vda", 16 * GIB, [
        part("vda1", 1, 2048, 2048, None, gpt=True),
        part("vda2", 2, 4096, 2097152, xfs(1 * GIB, "aaaaaaa1-0000-4000-8000-000000000001"), gpt=True),
        part("vda3", 3, 2101248, pv, pvc, gpt=True),
    ], gpt=True)], lvm=lvm, dm_devices=dms)


def luks_guest():
    """LUKS on a plain partition with btrfs inside it (Omarchy's layout)."""
    enc = 29356032
    inside = enc * 512 - 16 * MIB
    luks = {"type": "crypto_LUKS", "usage": "crypto", "uuid": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "label": None, "version": "2", "header_size": 16384,
            "segments": [{"id": "0", "type": "crypt", "offset": "16777216", "size": "dynamic",
                          "encryption": "aes-xts-plain64", "sector_size": 512}],
            "keyslots_size": "16744448", "json_size": "12288"}
    dms = [{"name": "dm-0", "path": "/dev/dm-0", "kind": "dm", "size_bytes": inside, "size": "14 GiB",
            "logical_sector_size": 512, "partition_table": None, "partitions": [],
            "content": btrfs(inside), "mounted_at": ["/"],
            "dm": {"dm_name": "root", "target": "crypt", "crypt_type": "LUKS2",
                   "luks_uuid": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"}}]
    return dump([disk("vda", 16 * GIB, [
        part("vda1", 1, 2048, 4194304, ext4(2 * GIB, "ccccccc1-0000-4000-8000-000000000001"), gpt=True),
        part("vda2", 2, 4196352, enc, luks, gpt=True),
    ], gpt=True)], dm_devices=dms)


def shrink_disk(d, i, delta):
    """Disk I of dump D as a target DELTA bytes bigger (negative: smaller):
    its size and, for GPT, the fields that sit at its end."""
    x = d["storage"]["disks"][i]
    x["size_bytes"] += delta
    x["size"] = f"{x['size_bytes'] // GIB} GiB"
    t = x["partition_table"]
    if t["type"] == "gpt":
        t["last_usable_lba"] += delta // 512
        t["backup_lba"] += delta // 512
        e = t["protective_mbr"]["entries"][0]
        e["sectors"] += delta // 512
        e["size_bytes"] += delta
    return x


def fit_part(x, j, amount):
    """Partition J of disk X fitted by AMOUNT bytes, and those after it moved."""
    p = x["partitions"][j]
    start = p["start_lba"]
    p["sectors"] += amount // 512
    p["size_bytes"] += amount
    if "end_lba" in p:
        p["end_lba"] += amount // 512
    for q in x["partitions"]:
        if q["start_lba"] > start:
            q["start_lba"] += amount // 512
            q["start_bytes"] += amount
            if "end_lba" in q:
                q["end_lba"] += amount // 512
    return p


def refit_fs(content, amount):
    """A filesystem remade at a size AMOUNT bytes from the one it had."""
    if content["type"] == "btrfs":
        content["total_bytes"] += amount
        content["device"]["total_bytes"] += amount
        return content
    content["size_bytes"] += amount
    if "blocks" in content:
        content["blocks"] += amount // content["block_size"]
    if content["type"] == "xfs":
        content["ag_blocks"] = content["blocks"] // content["ag_count"]
    if content["type"].startswith("ext"):
        content["inodes"] += amount // 16384
        content["inodes_per_group"] += 688  # load keeps the count (-N), over fewer groups
        content["reserved_blocks"] += amount // 81920
    return content


def run_plan(src, *args):
    """`judge.py --fit-plan ARGS` on the dump SRC: its exit code and stdout."""
    with tempfile.TemporaryDirectory() as tmp:
        p = os.path.join(tmp, "layout.json")
        with open(p, "w") as f:
            json.dump(src, f)
        r = subprocess.run([sys.executable, "-I", JUDGE, "--fit-plan", *args, p],
                           capture_output=True, text=True)
    return r.returncode, r.stdout


def zvol(name, size):
    """A disk with no partition table (a zvol, a guest's /dev/ram0)."""
    return {"name": name, "path": f"/dev/{name}", "kind": "disk", "size_bytes": size,
            "size": f"{size // GIB} GiB", "logical_sector_size": 512, "partition_table": None,
            "partitions": [], "content": None, "mounted_at": []}


class Fit(unittest.TestCase):
    """judge.py --fit over the layouts the smaller and fitbigger variants run."""

    def judge(self, src, dst, *args):
        with tempfile.TemporaryDirectory() as tmp:
            s, t = os.path.join(tmp, "src.json"), os.path.join(tmp, "dst.json")
            for path, d in ((s, src), (t, dst)):
                with open(path, "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, *args, s, t], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def good(self, src, dst, *args):
        rc, out = self.judge(src, dst, *args)
        self.assertEqual(rc, 0, out)
        return out

    def bad(self, src, dst, *args):
        rc, out = self.judge(src, dst, *args)
        self.assertEqual(rc, 1, out)
        return out

    # A plain filesystem on the last partition: the usual guest, 1 GiB smaller.

    def test_mbr_shrink(self):
        src = mbr_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(x, 2, -GIB)["content"], -GIB)
        out = self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("fitted as --fit asks: vda by -1073741824 bytes, vda3 by -1073741824", out)

    def test_mbr_shrink_wrong_partition(self):
        """Swap shrunk instead of /: a DIFF, and / not fitted at all is another."""
        src = mbr_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        x["partitions"][1]["sectors"] -= GIB // 512
        x["partitions"][1]["size_bytes"] -= GIB
        x["partitions"][1]["content"]["size_bytes"] -= GIB
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF storage.disks.0.partitions.1.sectors", out)
        self.assertIn("DIFF fit:storage.disks.0.partitions.2.sectors", out)

    def test_mbr_shrink_wrong_amount(self):
        """A megabyte too far: the amount judge.py works out is the only one."""
        src = mbr_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(x, 2, -GIB - MIB)["content"], -GIB - MIB)
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF fit:storage.disks.0.partitions.2.sectors", out)
        self.assertIn("DIFF storage.disks.0.partitions.2.sectors: 27260928 -> ", out)

    def test_mbr_shrink_changed_uuid(self):
        src = mbr_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        c = refit_fs(fit_part(x, 2, -GIB)["content"], -GIB)
        c["uuid"] = "deadbeef-dead-4ead-8ead-deadbeefdead"
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF storage.disks.0.partitions.2.content.uuid", out)

    def test_mbr_shrink_nothing_fitted(self):
        """The target came back smaller with the source's partitions: not a fit."""
        src = mbr_guest()
        dst = copy.deepcopy(src)
        shrink_disk(dst, 0, -GIB)
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF fit:storage.disks.0.partitions.2.sectors: 27260928 should have been "
                      "fitted to 25163776, and is 27260928", out)

    def test_mbr_shrink_same_disk(self):
        """A target of the source's size, so nothing was fitted onto it."""
        src = mbr_guest()
        out = self.bad(src, copy.deepcopy(src), "--fit", str(-GIB))
        self.assertIn("DIFF fit:storage.disks.0.size_bytes: 17179869184 should have been "
                      "fitted to 16106127360, and is 17179869184", out)

    def test_mbr_other_partition_touched(self):
        """/boot keeps its size: only the largest partition is resized."""
        src = mbr_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(x, 2, -GIB)["content"], -GIB)
        x["partitions"][0]["sectors"] -= 2048
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF storage.disks.0.partitions.0.sectors", out)

    def test_mbr_grow(self):
        """1 GiB bigger: the largest partition takes the room, 10% being more."""
        src = mbr_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, GIB)
        refit_fs(fit_part(x, 2, GIB)["content"], GIB)
        self.good(src, dst, "--fit", str(GIB), "--fit-pct", "10")

    def test_mbr_grow_over_pct(self):
        """With PCT 5 the partition may take only 665 MiB of the 1 GiB."""
        src = mbr_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, GIB)
        refit_fs(fit_part(x, 2, GIB)["content"], GIB)
        out = self.bad(src, dst, "--fit", str(GIB), "--fit-pct", "5")
        self.assertIn("DIFF storage.disks.0.partitions.2.sectors", out)
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, GIB)
        refit_fs(fit_part(x, 2, 665 * MIB)["content"], 665 * MIB)
        self.good(src, dst, "--fit", str(GIB), "--fit-pct", "5")

    # GPT, with a partition after the one that is fitted.

    def test_gpt_shrink_moves_swap(self):
        src = gpt_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(x, 1, -GIB)["content"], -GIB)
        out = self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("vda2 by -1073741824", out)

    def test_gpt_shrink_swap_stayed(self):
        """Swap has to come down with /: its start is a DIFF where it didn't."""
        src = gpt_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        p = x["partitions"][1]
        p["sectors"] -= GIB // 512
        p["size_bytes"] -= GIB
        p["end_lba"] -= GIB // 512
        refit_fs(p["content"], -GIB)
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF fit:storage.disks.0.partitions.2.start_lba", out)

    def test_gpt_shrink_swap_resized(self):
        """A partition that moves keeps its size."""
        src = gpt_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(x, 1, -GIB)["content"], -GIB)
        sw = x["partitions"][2]
        sw["sectors"] -= 2048
        sw["end_lba"] -= 2048
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF storage.disks.0.partitions.2.sectors", out)

    def test_gpt_table_stayed(self):
        """GPT's backup header has to move to the target's end."""
        src = gpt_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        x["partition_table"]["backup_lba"] += GIB // 512
        refit_fs(fit_part(x, 1, -GIB)["content"], -GIB)
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF fit:storage.disks.0.partition_table.backup_lba", out)

    # Ubuntu Core: boot.snapcore.partitions[] repeat the disk's partitions'
    # start and size, in snapd's role order (save before data), and follow
    # the fit (bs2all-20261128-101037 uc24 J3-snapcore).

    @staticmethod
    def snapcore(d):
        """Gpt_guest's dump D with Ubuntu Core's mirror of vda3 (save) and vda2 (data)."""
        x = d["storage"]["disks"][0]
        d["boot"] = {"snapcore": {"disk": "vda", "partitions": [
            {"role": role, "device": p["name"], "disk": "vda", "number": p["number"],
             "start_bytes": p["start_bytes"], "size_bytes": p["size_bytes"]}
            for role, p in (("save", x["partitions"][2]), ("data", x["partitions"][1]))]}}
        return d

    def snapcore_fit(self):
        src = self.snapcore(gpt_guest())
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(x, 1, -GIB)["content"], -GIB)
        return src, dst

    def test_snapcore_mirror_follows_fit(self):
        src, dst = self.snapcore_fit()
        m = dst["boot"]["snapcore"]["partitions"]
        m[0]["start_bytes"] -= GIB
        m[1]["size_bytes"] -= GIB
        out = self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("vda2 by -1073741824", out)

    def test_snapcore_mirror_not_fitted(self):
        """The mirror left at the source's numbers, or moved the wrong way: DIFFs."""
        src, dst = self.snapcore_fit()
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF fit:boot.snapcore.partitions.0.start_bytes", out)
        self.assertIn("DIFF fit:boot.snapcore.partitions.1.size_bytes", out)
        m = dst["boot"]["snapcore"]["partitions"]
        m[0]["start_bytes"] -= GIB
        m[1]["size_bytes"] -= GIB
        m[1]["start_bytes"] -= GIB
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF boot.snapcore.partitions.1.start_bytes", out)

    # LVM: the PV's extents, and the LV a shrink takes them from.

    def test_lvm_shrink(self):
        src = lvm_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        p = fit_part(x, 2, -GIB)
        p["content"]["device_size"] -= GIB
        vg = dst["storage"]["lvm"]["volume_groups"][0]
        vg["physical_volumes"][0]["dev_size_bytes"] -= GIB
        vg["physical_volumes"][0]["pe_count"] -= 256
        root = vg["logical_volumes"][1]
        root["size_bytes"] -= GIB
        root["segments"][0]["extent_count"] -= 256
        vg["logical_volumes"][0]["segments"][0]["stripes"][1] -= 256   # compaction
        refit_fs(dst["storage"]["dm_devices"][0]["content"], -GIB)
        dst["storage"]["dm_devices"][0]["size_bytes"] -= GIB
        out = self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("vda3 by -1073741824", out)

    def test_lvm_shrink_wrong_lv(self):
        """Swap is never the LV a fit shrinks."""
        src = lvm_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        p = fit_part(x, 2, -GIB)
        p["content"]["device_size"] -= GIB
        vg = dst["storage"]["lvm"]["volume_groups"][0]
        vg["physical_volumes"][0]["dev_size_bytes"] -= GIB
        vg["physical_volumes"][0]["pe_count"] -= 256
        sw = vg["logical_volumes"][0]
        sw["size_bytes"] -= GIB
        sw["segments"][0]["extent_count"] -= 256
        dst["storage"]["dm_devices"][1]["size_bytes"] -= GIB
        dst["storage"]["dm_devices"][1]["content"]["size_bytes"] -= GIB
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.0.size_bytes", out)

    def test_lvm_shrink_pe_count_kept(self):
        """The PV can't hold as many extents as it did."""
        src = lvm_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        p = fit_part(x, 2, -GIB)
        p["content"]["device_size"] -= GIB
        vg = dst["storage"]["lvm"]["volume_groups"][0]
        vg["physical_volumes"][0]["dev_size_bytes"] -= GIB
        root = vg["logical_volumes"][1]
        root["size_bytes"] -= GIB
        root["segments"][0]["extent_count"] -= 256
        dst["storage"]["dm_devices"][0]["size_bytes"] -= GIB
        refit_fs(dst["storage"]["dm_devices"][0]["content"], -GIB)
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF fit:storage.lvm.volume_groups.0.physical_volumes.0.pe_count", out)

    def test_lvm_grow_keeps_lvs(self):
        """A bigger PV: the extents it gains stay free, and no LV changes."""
        src = lvm_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, GIB)
        p = fit_part(x, 2, GIB)
        p["content"]["device_size"] += GIB
        vg = dst["storage"]["lvm"]["volume_groups"][0]
        vg["physical_volumes"][0]["dev_size_bytes"] += GIB
        vg["physical_volumes"][0]["pe_count"] += 256
        self.good(src, dst, "--fit", str(GIB), "--fit-pct", "10")

    # --fit-lv (load's --fit SRC=fill-lv, holt-json.md's open question 37):
    # the PV's new extents to /'s LV, its dm device and filesystem with it.

    def fill_lv_dst(self, src):
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, GIB)
        p = fit_part(x, 2, GIB)
        p["content"]["device_size"] += GIB
        vg = dst["storage"]["lvm"]["volume_groups"][0]
        vg["physical_volumes"][0]["dev_size_bytes"] += GIB
        vg["physical_volumes"][0]["pe_count"] += 256
        return dst, vg

    def test_fill_lv_grows_root(self):
        """Root's LV ends below the PV's old end (swap is after it): a
        segment is added for the 256 new extents."""
        src = lvm_guest()
        dst, vg = self.fill_lv_dst(src)
        root = vg["logical_volumes"][1]
        root["size_bytes"] += GIB
        root["segments"].append({"start_extent": 3429, "extent_count": 256, "type": "striped",
                                 "stripe_count": 1, "stripes": ["pv0", 3839]})
        dst["storage"]["dm_devices"][0]["size_bytes"] += GIB
        refit_fs(dst["storage"]["dm_devices"][0]["content"], GIB)
        self.good(src, dst, "--fit", str(GIB), "--fit-lv")
        # The same restore judged as fill's: root wasn't to change.
        self.bad(src, dst, "--fit", str(GIB))

    def test_fill_lv_lengthens_the_last_segment(self):
        """Root's LV ends at the PV's old end: its segment is lengthened."""
        src = lvm_guest()
        vg = src["storage"]["lvm"]["volume_groups"][0]
        vg["logical_volumes"][0]["segments"][0]["stripes"][1] = 0
        vg["logical_volumes"][1]["segments"][0]["stripes"][1] = 410
        dst, vg = self.fill_lv_dst(src)
        root = vg["logical_volumes"][1]
        root["size_bytes"] += GIB
        root["segments"][0]["extent_count"] += 256
        dst["storage"]["dm_devices"][0]["size_bytes"] += GIB
        refit_fs(dst["storage"]["dm_devices"][0]["content"], GIB)
        self.good(src, dst, "--fit", str(GIB), "--fit-lv")

    def test_fill_lv_lvs_kept_is_a_diff(self):
        """fill's restore (the new extents left free) judged as fill-lv's."""
        src = lvm_guest()
        dst, _ = self.fill_lv_dst(src)
        out = self.bad(src, dst, "--fit", str(GIB), "--fit-lv")
        self.assertIn("DIFF fit:storage.lvm.volume_groups.0.logical_volumes.1.size_bytes", out)
        self.assertIn("DIFF fit:storage.dm_devices.0.size_bytes", out)

    def test_fill_lv_plan_refusals(self):
        """A filesystem that didn't fill its LV, and swap the only LV: what
        load refuses is a problem; --fit-lv goes without --fit-pct."""
        src = lvm_guest()
        src["storage"]["dm_devices"][0]["content"] = xfs(3000 * 4 * MIB, "99999999-9999-4999-8999-999999999999")
        rc, out = run_plan(src, str(GIB), "--fit-lv")
        self.assertEqual(rc, 1, out)
        self.assertIn("problem: disk vda: volume group vg0: the xfs on LV root didn't fill it at the backup", out)
        src = lvm_guest()
        src["storage"]["dm_devices"][0]["mounted_at"] = []
        src["storage"]["dm_devices"][0]["content"] = swap(3429 * 4 * MIB)
        rc, out = run_plan(src, str(GIB), "--fit-lv")
        self.assertEqual(rc, 1, out)
        self.assertIn("no LV for --fit SRC=fill-lv to grow", out)
        rc, out = run_plan(lvm_guest(), str(GIB), "--fit-lv")
        self.assertEqual(rc, 0, out)
        rc, out = self.judge(src, copy.deepcopy(src), "--fit", str(GIB), "--fit-pct", "10", "--fit-lv")
        self.assertIn("for --fit or --fit-plan without --fit-pct", out)

    # LVM with free extents scattered over the PV (BackShot2's lv_split and
    # lv_resize): load drops the highest free extents first (or all of them,
    # and the rest from the largest LV's logical end), moves every extent
    # above a dropped one down, and LVM merges what that makes adjacent.

    @staticmethod
    def scattered(root, swap_at):
        """lvm_guest with root's and swap's segments [(extents, first PE)]."""
        src = lvm_guest()
        vg = src["storage"]["lvm"]["volume_groups"][0]
        for lv, segs in zip(vg["logical_volumes"], (swap_at, root)):
            le = 0
            lv["segments"] = []
            for n, pe in segs:
                lv["segments"].append({"start_extent": le, "extent_count": n, "type": "striped",
                                       "stripe_count": 1, "stripes": ["pv0", pe]})
                le += n
            lv["size_bytes"] = le * 4 * MIB
        dm_root, dm_swap = src["storage"]["dm_devices"]
        dm_root["size_bytes"] = vg["logical_volumes"][1]["size_bytes"]
        dm_root["content"] = xfs(dm_root["size_bytes"], dm_root["content"]["uuid"])
        dm_swap["size_bytes"] = vg["logical_volumes"][0]["size_bytes"]
        dm_swap["content"] = swap(dm_swap["size_bytes"])
        return src

    @staticmethod
    def fitted(src, amount, extents):
        """SRC's restored dump with the partition, PV and VG fitted by
        AMOUNT bytes (EXTENTS of them), and no LV touched yet."""
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, amount)
        p = fit_part(x, 2, amount)
        p["content"]["device_size"] += amount
        vg = dst["storage"]["lvm"]["volume_groups"][0]
        vg["physical_volumes"][0]["dev_size_bytes"] += amount
        vg["physical_volumes"][0]["pe_count"] += extents
        return dst, vg

    def test_lvm_scattered_free_covers_the_shrink(self):
        """Free [0,100), [1100,1300), [3710,3839): 256 extents go, 129 from the
        top run and 127 from the top of [1100,1300); what's above moves down."""
        src = self.scattered(root=[(1000, 100), (2000, 1300)], swap_at=[(410, 3300)])
        dst, vg = self.fitted(src, -GIB, -256)
        vg["logical_volumes"][1]["segments"][1]["stripes"][1] = 1173
        vg["logical_volumes"][0]["segments"][0]["stripes"][1] = 3173
        self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        # A move by the wrong amount, or none, is a DIFF.
        vg["logical_volumes"][0]["segments"][0]["stripes"][1] = 3300 - 256
        out = self.bad(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("DIFF fit:storage.lvm.volume_groups.0.logical_volumes.0.segments.0.stripes.1", out)
        vg["logical_volumes"][0]["segments"][0]["stripes"][1] = 3173
        vg["logical_volumes"][1]["segments"][1]["stripes"][1] = 1300
        out = self.bad(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("DIFF fit:storage.lvm.volume_groups.0.logical_volumes.1.segments.1.stripes.1", out)

    def test_lvm_scattered_free_and_a_shrink_merge(self):
        """512 extents to go, 429 free: every free one and 83 from root's
        logical end.  Root's two segments end up adjacent, so they're one."""
        src = self.scattered(root=[(1000, 100), (2000, 1300)], swap_at=[(410, 3300)])
        dst, vg = self.fitted(src, -2 * GIB, -512)
        root = vg["logical_volumes"][1]
        root["segments"] = [{"start_extent": 0, "extent_count": 2917, "type": "striped",
                             "stripe_count": 1, "stripes": ["pv0", 0]}]
        root["size_bytes"] -= 83 * 4 * MIB
        vg["logical_volumes"][0]["segments"][0]["stripes"][1] = 2917
        dm = dst["storage"]["dm_devices"][0]
        dm["size_bytes"] -= 83 * 4 * MIB
        refit_fs(dm["content"], -83 * 4 * MIB)
        self.good(src, dst, "--fit", str(-2 * GIB), "--fit-pct", "20")
        # Left as two segments (LVM merges them), it's a DIFF.
        root["segments"] = [{"start_extent": 0, "extent_count": 1000, "type": "striped",
                             "stripe_count": 1, "stripes": ["pv0", 0]},
                            {"start_extent": 1000, "extent_count": 1917, "type": "striped",
                             "stripe_count": 1, "stripes": ["pv0", 1000]}]
        out = self.bad(src, dst, "--fit", str(-2 * GIB), "--fit-pct", "20")
        self.assertIn("DIFF fit:storage.lvm.volume_groups.0.logical_volumes.1.segments.0.extent_count", out)
        self.assertIn("DIFF fit:storage.lvm.volume_groups.0.logical_volumes.1.segments.1.extent_count", out)

    def test_lvm_dropped_gap_merges_segments(self):
        """Swap in two pieces with 200 free extents between them: a fit that
        drops every free extent makes them adjacent, and LVM makes them one
        (alpine324-lvm-2293ff504ed4970e); no LV shrinks."""
        src = self.scattered(root=[(3000, 0)], swap_at=[(200, 3000), (210, 3400)])
        dst, vg = self.fitted(src, -1716 * MIB, -429)
        sw = vg["logical_volumes"][0]
        sw["segments"] = [{"start_extent": 0, "extent_count": 410, "type": "striped",
                           "stripe_count": 1, "stripes": ["pv0", 3000]}]
        self.good(src, dst, "--fit", str(-1716 * MIB), "--fit-pct", "20")
        # Unmerged, but moved: a DIFF (the second segment should be gone).
        sw["segments"] = [{"start_extent": 0, "extent_count": 200, "type": "striped",
                           "stripe_count": 1, "stripes": ["pv0", 3000]},
                          {"start_extent": 200, "extent_count": 210, "type": "striped",
                           "stripe_count": 1, "stripes": ["pv0", 3200]}]
        out = self.bad(src, dst, "--fit", str(-1716 * MIB), "--fit-pct", "20")
        self.assertIn("DIFF fit:storage.lvm.volume_groups.0.logical_volumes.0.segments.1.start_extent", out)

    # A FAT after the fitted partition: its hidden sectors follow its start
    # only where they recorded it (holt/src/load/fit.rs); 0 stays 0.

    def fat_after(self, hidden):
        src = gpt_guest()
        x = src["storage"]["disks"][0]
        p = x["partitions"][2]
        p["content"] = {"type": "vfat", "usage": "filesystem", "uuid": "ABCD-0001", "label": None,
                        "version": "FAT32", "hidden_sectors": p["start_lba"] if hidden is None else hidden,
                        "total_sectors": p["sectors"]}
        dst = copy.deepcopy(src)
        y = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(y, 1, -GIB)["content"], -GIB)
        return src, dst, y["partitions"][2]

    def test_moved_fat_hidden_sectors(self):
        src, dst, q = self.fat_after(None)
        q["content"]["hidden_sectors"] = q["start_lba"]
        self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        # Left at the old start: a DIFF.
        q["content"]["hidden_sectors"] = src["storage"]["disks"][0]["partitions"][2]["start_lba"]
        out = self.bad(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("DIFF fit:storage.disks.0.partitions.2.content.hidden_sectors", out)

    def test_moved_fat_hidden_sectors_zero_stays(self):
        src, dst, q = self.fat_after(0)
        self.assertEqual(q["content"]["hidden_sectors"], 0)
        self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        q["content"]["hidden_sectors"] = q["start_lba"]
        self.bad(src, dst, "--fit", str(-GIB), "--fit-pct", "10")

    def test_moved_fat_other_hidden_sectors_refused(self):
        src, dst, _ = self.fat_after(63)
        out = self.bad(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("records sector 63 as its first, which load refuses", out)

    # LUKS on a plain partition: what is inside follows, the header does not.

    def test_luks_shrink(self):
        src = luks_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        fit_part(x, 1, -GIB)
        dm = dst["storage"]["dm_devices"][0]
        dm["size_bytes"] -= GIB
        refit_fs(dm["content"], -GIB)
        out = self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("vda2 by -1073741824", out)

    def test_luks_payload_moved(self):
        """The payload offset stays where it was, whatever the fit."""
        src = luks_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        fit_part(x, 1, -GIB)
        x["partitions"][1]["content"]["segments"][0]["offset"] = "33554432"
        dm = dst["storage"]["dm_devices"][0]
        dm["size_bytes"] -= GIB
        refit_fs(dm["content"], -GIB)
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF storage.disks.0.partitions.1.content.segments.0.offset", out)

    def test_luks_inside_stayed(self):
        """The btrfs inside has to be remade at the partition's new size."""
        src = luks_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        fit_part(x, 1, -GIB)
        out = self.bad(src, dst, "--fit", str(-GIB))
        self.assertIn("DIFF fit:storage.dm_devices.0.size_bytes", out)

    # An ext whose fitted size leaves a last block group too small for its
    # own inode table and 50 blocks: mke2fs leaves it out, as load's fit does
    # (holt/src/load/fit.rs ext_resized).  BackShot2Alpine
    # bs2a-20261120-1136's two alpine324-uefi cases, numbers as dumped.

    @staticmethod
    def alpine_ext4(blocks, isz, rsv):
        """Alpine's / as mke2fs made it: 1 KiB blocks, groups of 8192."""
        return {"type": "ext4", "usage": "filesystem", "uuid": "92805489-bd8f-4f2e-996d-e4ce073aecbd",
                "label": None, "version": "1.0", "block_size": 1024, "blocks": blocks,
                "size_bytes": blocks * 1024, "free_blocks": 12000000, "first_data_block": 1,
                "blocks_per_group": 8192, "inodes_per_group": 8192, "inode_size": isz,
                "inodes": -(-(blocks - 1) // 8192) * 8192, "free_inodes": 1000000,
                "descriptor_size": 64, "reserved_gdt_blocks": rsv, "reserved_blocks": blocks // 20,
                "features": ["has_journal", "ext_attr", "resize_inode", "dir_index", "orphan_file", "filetype",
                             "extent", "64bit", "flex_bg", "metadata_csum_seed", "sparse_super", "large_file",
                             "huge_file", "dir_nlink", "extra_isize", "metadata_csum"],
                "state": "clean"}

    def alpine_case(self, parts, big, delta, pct, made, stub):
        """The restored dump with MADE blocks passes; one whose ext kept the
        STUB blocks mke2fs leaves out (filling its partition) is a DIFF."""
        src = dump([disk("vda", 16 * GIB, parts, gpt=True)])
        outs = []
        for blocks in (made, made + stub):
            dst = copy.deepcopy(src)
            x = shrink_disk(dst, 0, delta)
            p = x["partitions"][big]
            # The partition loses what the plan says (the ext filled it).
            fit_part(x, big, (made + stub - p["content"]["blocks"]) * 1024)
            c = p["content"]
            c["blocks"], c["size_bytes"] = blocks, blocks * 1024
            c["inodes"] = (blocks - 1) // 8192 * 8192
            outs.append(self.judge(src, dst, "--expect", "--fit", str(delta), "--fit-pct", str(pct)))
        (rc, out), (rc2, out2) = outs
        self.assertEqual(rc, 0, out)
        self.assertEqual(rc2, 1, out2)
        self.assertIn(f"partitions.{big}.content.blocks: {src['storage']['disks'][0]['partitions'][big]['content']['blocks']}"
                      f" should have been fitted to {made}, and is {made + stub}", out2)

    def test_ext_last_group_left_out_chopin(self):
        """alpine324-uefi-a9d584a20b5fdbcd: 14153372 blocks, 851443712 bytes
        less; the partition's 13321884 leave a group of 1691, under its 2048
        inode-table blocks, 2 bitmaps and 50, so mke2fs made 13320193."""
        parts = [part("vda1", 1, 4197547, 1048576, None, gpt=True),
                 part("vda2", 2, 5186, 4192361, swap(4192361 * 512), gpt=True),
                 part("vda3", 3, 5246835, 28306744, self.alpine_ext4(14153372, 256, 126), gpt=True)]
        self.alpine_case(parts, 2, -851443712, 6, 13320193, 1691)

    def test_ext_last_group_left_out_cinqcent(self):
        """alpine324-uefi-2fba4823f0a5008b: 14152684 blocks, the target 600576
        bytes less, so 1 MiB off the partition; its 14151660 leave a group of
        4075, under its 4096 inode-table blocks (512-byte inodes), so mke2fs
        made 14147585."""
        parts = [part("vda2", 2, 2048, 4194304, swap(4194304 * 512), gpt=True),
                 part("vda3", 3, 5249024, 28305368, self.alpine_ext4(14152684, 512, 256), gpt=True),
                 part("vda8", 8, 4196352, 1048576, None, gpt=True)]
        self.alpine_case(parts, 1, -600576, 11, 14147585, 4075)

    # An XFS of whole allocation groups that a fit grows by less than the
    # least group mkfs.xfs makes (XFS_AG_MIN_BYTES, 16 MiB): load leaves the
    # stub out and keeps the groups it had (holt/src/load/fit.rs, its "xfs"
    # arm).  BackShot2All bs2all-20261128-101037's pikaos4-519d7c2c29b8fe54,
    # numbers as dumped: four groups of 2001088 blocks filling vda3, the
    # target 216576 bytes bigger, so 1 MiB onto vda3.

    @staticmethod
    def pikaos_guest():
        x = xfs(8004352 * 4096)
        x["ag_blocks"] = 2001088
        return dump([disk("vda", 32 * GIB, [
            part("vda2", 2, 2068, 2047998, swap(2047998 * 512), gpt=True),
            part("vda3", 3, 2050066, 64034816, x, gpt=True),
            part("vda1", 1, 66084882, 1021952, None, gpt=True)], gpt=True)])

    def pikaos_case(self, delta, grow, blocks):
        """The target DELTA bytes bigger, vda3 GROW bytes, its XFS remade on
        BLOCKS blocks: judge.py's rc and output."""
        src = self.pikaos_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, delta)
        c = fit_part(x, 1, grow)["content"]
        c["blocks"], c["size_bytes"] = blocks, blocks * 4096
        c["ag_count"] = -(-blocks // 2001088)
        return self.judge(src, dst, "--expect", "--fit", str(delta), "--fit-pct", "1")

    def test_xfs_stub_group_left_out(self):
        """1 MiB onto four whole groups would be a fifth of 256 blocks: the
        XFS keeps its 8004352; one that took the stub is a DIFF."""
        rc, out = self.pikaos_case(216576, MIB, 8004352)
        self.assertEqual(rc, 0, out)
        rc, out = self.pikaos_case(216576, MIB, 8004352 + 256)
        self.assertEqual(rc, 1, out)
        self.assertIn("partitions.1.content.blocks: 8004352 should have been fitted to 8004352, "
                      "and is 8004608", out)

    def test_xfs_group_enough_kept(self):
        """65 MiB onto them is a fifth group of 16640 blocks, over the least:
        the XFS fills vda3; one that kept four groups is a DIFF."""
        rc, out = self.pikaos_case(64 * MIB + 216576, 65 * MIB, 8004352 + 16640)
        self.assertEqual(rc, 0, out)
        rc, out = self.pikaos_case(64 * MIB + 216576, 65 * MIB, 8004352)
        self.assertEqual(rc, 1, out)
        self.assertIn("partitions.1.content.blocks: 8004352 should have been fitted to 8020992, "
                      "and is 8004352", out)

    # What load refuses: judge.py says so rather than judging it.

    def test_tie_refused(self):
        src = mbr_guest()
        src["storage"]["disks"][0]["partitions"][1]["sectors"] = 27260928
        src["storage"]["disks"][0]["partitions"][1]["size_bytes"] = 27260928 * 512
        out = self.bad(src, copy.deepcopy(src), "--fit", str(-GIB))
        self.assertIn("tie for largest", out)

    def test_unsupported_stack_refused(self):
        src = mbr_guest()
        src["storage"]["disks"][0]["partitions"][2]["content"] = {
            "type": "zfs_member", "usage": "filesystem", "uuid": "eeeeeeee-0001", "label": "rpool"}
        out = self.bad(src, copy.deepcopy(src), "--fit", str(-GIB))
        self.assertIn("holds zfs_member, which load refuses to fit", out)

    def test_shrink_over_pct_refused(self):
        """1 GiB off a 13 GiB partition is more than 1%: load refuses it."""
        src = mbr_guest()
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(x, 2, -GIB)["content"], -GIB)
        out = self.bad(src, dst, "--fit", str(-GIB), "--fit-pct", "1")
        self.assertIn("more than 1% of vda3", out)

    # A target only the source's slack was lost from: nothing is fitted.

    def test_slack_absorbs_the_loss(self):
        src = gpt_guest()
        # / 2 GiB shorter, so the last partition ends 2 GiB before the end.
        x = src["storage"]["disks"][0]
        x["partitions"][1]["sectors"] -= 4194304
        x["partitions"][1]["size_bytes"] -= 2 * GIB
        x["partitions"][1]["end_lba"] -= 4194304
        x["partitions"][1]["content"] = xfs(x["partitions"][1]["size_bytes"])
        for q in x["partitions"][2:]:
            q["start_lba"] -= 4194304
            q["start_bytes"] -= 2 * GIB
            q["end_lba"] -= 4194304
        dst = copy.deepcopy(src)
        shrink_disk(dst, 0, -GIB)
        self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")

    def test_table_less_disk(self):
        """A disk with no partition table: there is nothing to fit on it, so
        its new size is allowed either way (a target's changes, a guest's
        /dev/ram0, which is no target, keeps the size it had)."""
        src = mbr_guest()
        src["storage"]["disks"].append(
            {"name": "vdb", "path": "/dev/vdb", "kind": "disk", "size_bytes": 4 * GIB, "size": "4 GiB",
             "logical_sector_size": 512, "partition_table": None, "partitions": [], "content": None,
             "mounted_at": []})
        for second in (0, -GIB):
            dst = copy.deepcopy(src)
            x = shrink_disk(dst, 0, -GIB)
            refit_fs(fit_part(x, 2, -GIB)["content"], -GIB)
            if second:
                dst["storage"]["disks"][1]["size_bytes"] += second
                dst["storage"]["disks"][1]["size"] = "3 GiB"
            self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")

    # --fit-plan: what the drivers check their own run against.

    def plan(self, src, *args):
        return run_plan(src, *args)

    def test_fit_plan(self):
        rc, out = self.plan(mbr_guest(), str(-GIB), "--fit-pct", "10")
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.strip(), "vda vda3 -1073741824 13957595136 ext4")
        rc, out = self.plan(mbr_guest(), str(-GIB), "--fit-pct", "1")
        self.assertEqual(rc, 1, out)
        self.assertIn("problem: disk vda: 1073741824 is more than 1% of vda3", out)

    def test_fit_plan_names_the_stack(self):
        """A stack load won't fit: the line still names it, for the refuse
        variant to check the refusal against."""
        src = mbr_guest()
        src["storage"]["disks"][0]["partitions"][2]["content"] = {
            "type": "linux_raid_member", "usage": "raid", "uuid": "ffffffff-0001"}
        rc, out = self.plan(src, str(-GIB), "--fit-pct", "10")
        self.assertEqual(rc, 1, out)
        self.assertIn("vda vda3 -1073741824 13957595136 linux_raid_member", out)
        self.assertIn("problem: disk vda: vda3 holds linux_raid_member", out)

    # --grow still judges what it did, and the two modes aren't mixed.

    def test_grow_mode_untouched(self):
        src = mbr_guest()
        dst = copy.deepcopy(src)
        shrink_disk(dst, 0, GIB)
        self.good(src, dst, "--grow", str(GIB))

    def test_grow_and_fit_refused(self):
        src = mbr_guest()
        rc, out = self.judge(src, copy.deepcopy(src), "--grow", str(GIB), "--fit", str(GIB))
        self.assertEqual(rc, 1, out)
        self.assertIn("two modes", out)


class Rig(unittest.TestCase):
    """What ht1.sh makes of a --fit-plan: the stacks it checks the refuse and
    nearfull variants' refusal against.  The pattern is grepped for in
    load's output, so anything in it that matches text of any kind would
    pass a refusal given for quite another reason."""

    def holds(self, plan):
        """ht1.sh's own `holds` pipeline, taken from the script itself, over
        the plan text PLAN."""
        with open(os.path.join(HERE, "ht1.sh")) as f:
            m = re.search(r"^\s*holds=\$\((awk .*?) <<<", f.read(), re.M)
        self.assertTrue(m, "ht1.sh has no holds=$(awk ...) line to take")
        r = subprocess.run(["bash", "-c", f"{m.group(1)} | sort -u | paste -sd'|' -"],
                           input=plan, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def unrelated(self, want):
        """Whether the pattern WANT matches a refusal of another kind, as the
        grep in ht1.sh's fit_checks would."""
        r = subprocess.run(["grep", "-qiE", f"({want})"], input="bko-holt load: vda -> /dev/vdb: the target is read-only\n",
                           capture_output=True, text=True)
        return r.returncode == 0

    def test_a_partitionless_disk_names_no_stack(self):
        """A zvol beside the disks has no partition to fit, so the plan line
        for it holds a "-", which is no stack to check a refusal against."""
        src = mbr_guest()
        src["storage"]["disks"][0]["partitions"][2]["content"] = {
            "type": "zfs_member", "usage": "filesystem", "uuid": "eeeeeeee-0001", "label": "rpool"}
        src["storage"]["disks"].append(zvol("zd0", 4 * GIB))
        rc, out = run_plan(src, str(-GIB), "--fit-pct", "10")
        self.assertEqual(rc, 1, out)
        self.assertIn("zd0 - 0 0 -", out)
        holds = self.holds(out)
        self.assertEqual(holds, "zfs_member")
        self.assertFalse(self.unrelated(holds))

    def test_a_short_line_names_no_stack(self):
        """ht1.sh reads judge.py's stderr as part of the plan, and a line
        with no fifth field would leave an empty branch in the alternation,
        which matches every text there is."""
        holds = self.holds("vda vda3 -1073741824 13957595136 ext4\njudge.py: no such file\n")
        self.assertEqual(holds, "ext4")
        self.assertFalse(self.unrelated(holds))


FSMETA = os.path.join(os.path.dirname(HERE), "compare", "fsmeta.py")


def meta(kind, **kw):
    """One path's fsmeta.py record, as `fsmeta.py record` writes it."""
    e = {"type": kind, "mode": 0o777 if kind == "symlink" else 0o644, "uid": 0, "gid": 0,
         "mtime": 1, "xattrs": {"security.selinux": "73797374656d5f753a6f626a6563745f723a7573725f743a733000"}}
    if kind == "file":
        e.update(size=3, sha256="ab", holes=False)
    if kind == "symlink":
        e["target"] = "usr/bin"
    e.update(kw)
    return e


def label(context):
    """An xattrs record with the SELinux label CONTEXT, as fsmeta.py keeps it."""
    return {"security.selinux": context.encode().hex() + "00"}


# A GRUB source's /boot/grub with grub-install's EFI image, the restored one's
# bytes being what grub-install puts on the ESP; and judge.py's words for it.
CORE = "boot/grub/x86_64-efi/core.efi"
GRUB_EFI = {"boot/grub/x86_64-efi": meta("dir"), CORE: meta("file")}
ESP_GRUB = "grub-install writes the source's own loaders on the ESP, and load renews their fallback copy)"


def geli_guest(where="content"):
    """freebsd15-geli's layout (docs/design/geli.md): an ESP, swap, and zroot's
    member inside a GELI provider on p3, the geli record WHERE the dump may
    put it ("content": in the partition's content; "partition": on the
    partition; "flat": the content itself)."""
    p3 = 28823552
    zm = {"type": "zfs_member", "usage": "filesystem", "uuid": "1000000000000000001", "label": "zroot",
          "version": "5000", "pool_name": "zroot", "pool_guid": "1000000000000000001",
          "vdev_guid": "1000000000000000002", "top_guid": "1000000000000000002", "txg": 388, "hostname": "host1"}
    rec = {"version": 7, "flags": ["BOOT", "GELIBOOT", "AUTORESIZE"], "ealgo": "AES-XTS", "keylen": 256,
           "aalgo": None, "provsize": p3 * 512, "sectorsize": 4096, "keys": [0], "iterations": 3031038,
           "provider": "vtbd0p3.eli", "attached": True, "content": [zm], "keyed_by": "passphrase", "keyfiles": []}
    extra = {}
    if where == "content":
        content = {"type": "geli", "usage": "crypto", "geli": rec}
    elif where == "partition":
        content, extra = {"type": "geli", "usage": "crypto"}, {"geli": rec}
    else:
        content = dict(rec, type="geli", usage="crypto")
    d = dump([disk("vtbd0", 16 * GIB, [
        part("vtbd0p1", 1, 40, 532480, {"type": "vfat"}, gpt=True),
        part("vtbd0p2", 2, 532520, 4194304, swap(4194304 * 512), gpt=True),
        part("vtbd0p3", 3, 4726824, p3, content, gpt=True, **extra),
    ], gpt=True)])
    d["os"] = {"family": "freebsd", "pretty_name": "FreeBSD 15.1-RELEASE-p6"}
    return d


def geli_rec(d, where="content"):
    p = d["storage"]["disks"][0]["partitions"][2]
    return {"content": lambda: p["content"]["geli"], "partition": lambda: p["geli"], "flat": lambda: p["content"]}[where]()


class Geli(unittest.TestCase):
    """judge.py over GELI's record: every field compared, the probe inside it
    judged as a partition's content, provsize allowed to follow its partition."""

    def judge(self, src, dst):
        with tempfile.TemporaryDirectory() as tmp:
            s, t = os.path.join(tmp, "src.json"), os.path.join(tmp, "dst.json")
            for path, d in ((s, src), (t, dst)):
                with open(path, "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, s, t], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_inner_probe_as_a_partitions(self):
        for where in ("content", "partition", "flat"):
            src = geli_guest(where)
            dst = copy.deepcopy(src)
            zm = geli_rec(dst, where)["content"][0]
            zm.update(hostname="localhost", txg=12)
            rc, out = self.judge(src, dst)
            self.assertEqual(rc, 0, f"{where}: {out}")
            self.assertIn("a ZFS label names the host", out)

    def test_geli_fields_compared(self):
        for field, value in (("iterations", 0), ("flags", ["BOOT"]), ("ealgo", "AES-CBC"), ("keys", [0, 1]), ("sectorsize", 512)):
            for where in ("content", "partition", "flat"):
                src = geli_guest(where)
                dst = copy.deepcopy(src)
                geli_rec(dst, where)[field] = value
                rc, out = self.judge(src, dst)
                self.assertEqual(rc, 1, f"{where} {field}: {out}")
                self.assertIn(f".{field}", out)

    def test_key_file_and_slot_fields_compared(self):
        """freebsd15-geli-ufs (docs/design/geli2.md): a provider a key file
        alone opens, with authentication and a second key slot.  keyed_by,
        the key files' paths, the slots in use and the authentication
        algorithm are plain values judge.py compares, so a restored provider
        that lost one of them is a difference.  Only the path is in the dump:
        the key file's bytes never are, and the restored provider opening
        with it at boot is what ht1-bsd.sh checks instead."""
        for field, value in (("keyed_by", "passphrase"), ("keyfiles", ["/etc/geli/other.key"]),
                             ("keyfiles", []), ("keys", [0]), ("aalgo", None)):
            for where in ("content", "partition", "flat"):
                src = geli_guest(where)
                geli_rec(src, where).update(keyed_by="keyfile", keyfiles=["/etc/geli/p4.key"],
                                            keys=[0, 1], aalgo="HMAC/SHA256")
                dst = copy.deepcopy(src)
                geli_rec(dst, where)[field] = value
                rc, out = self.judge(src, dst)
                self.assertEqual(rc, 1, f"{where} {field}={value}: {out}")
                self.assertIn(f".{field}", out)

    def test_a_key_file_provider_agrees_with_itself(self):
        """And the same record on both sides is no difference at all: nothing
        of such a provider's is ignored, remade or excused."""
        for where in ("content", "partition", "flat"):
            src = geli_guest(where)
            geli_rec(src, where).update(keyed_by="keyfile", keyfiles=["/etc/geli/p4.key"],
                                        keys=[0, 1], aalgo="HMAC/SHA256")
            rc, out = self.judge(src, copy.deepcopy(src))
            self.assertEqual(rc, 0, f"{where}: {out}")
            self.assertNotIn("DIFF", out)

    def test_inner_pool_compared(self):
        src = geli_guest()
        dst = copy.deepcopy(src)
        geli_rec(dst)["content"][0]["pool_name"] = "zroot2"
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.disks.0.partitions.2.content.geli.content.0.pool_name", out)

    def test_provsize_follows_its_partition(self):
        src = geli_guest()
        dst = copy.deepcopy(src)
        p = dst["storage"]["disks"][0]["partitions"][2]
        p["sectors"] += 2048
        p["size_bytes"] += 2048 * 512
        p["end_lba"] += 2048
        geli_rec(dst)["provsize"] = p["size_bytes"]
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)   # the partition's own size is a DIFF ...
        self.assertIn("DIFF storage.disks.0.partitions.2.size_bytes", out)
        self.assertNotIn("DIFF storage.disks.0.partitions.2.content.geli.provsize", out)   # ... its provider's, not
        self.assertIn("a GELI provider's provsize", out)

    def test_provsize_alone_is_a_difference(self):
        src = geli_guest()
        dst = copy.deepcopy(src)
        geli_rec(dst)["provsize"] -= 4096
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.disks.0.partitions.2.content.geli.provsize", out)


class PoolFigures(unittest.TestCase):
    """RT10m: an imported pool's allocated and free may differ between the
    source's dump and the restored machine's; its size may not; nor may a
    property, or a mount's device, which sits beside the mount's figures
    (used_bytes and available_bytes, IGNORED by name since before RT10m)."""

    def judge(self, src, dst):
        with tempfile.TemporaryDirectory() as tmp:
            s, t = os.path.join(tmp, "src.json"), os.path.join(tmp, "dst.json")
            for path, d in ((s, src), (t, dst)):
                with open(path, "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, s, t], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def dump(self):
        return {"format": "bko-holt", "schema": 1, "storage": {
            "mounts": [{"target": "/", "fstype": "ufs", "device": "vtbd0p3", "size_bytes": 100,
                        "used_bytes": 40, "available_bytes": 50}],
            "zfs": {"tools": {"imported_pools": [{"name": "rpool", "size": 1000, "allocated": 300, "free": 700,
                                                  "properties": {"size": "1000", "ashift": "12"}}]}}}}

    def test_figures_that_vary(self):
        src, dst = self.dump(), self.dump()
        dst["storage"]["zfs"]["tools"]["imported_pools"][0].update(allocated=310, free=690)
        dst["storage"]["mounts"][0].update(used_bytes=45, available_bytes=45, size_bytes=101)
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("a pool's space in use changes as the machine runs", out)

    def test_a_pools_own_snapshots(self):
        # A pool's own dataset has usedbysnapshots where its snapshots hold anything:
        # none do on the restored system, as they aren't restored.
        src, dst = self.dump(), self.dump()
        for d in (src, dst):
            d["storage"]["zfs"]["tools"]["datasets"] = [{"name": "rpool", "used": 9, "quota": "none"}]
        src["storage"]["zfs"]["tools"]["datasets"][0]["usedbysnapshots"] = 5
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)
        dst["storage"]["zfs"]["tools"]["datasets"][0]["quota"] = "5"
        self.assertEqual(self.judge(src, dst)[0], 1)

    def test_size_compared(self):
        src, dst = self.dump(), self.dump()
        dst["storage"]["zfs"]["tools"]["imported_pools"][0]["size"] = 2000
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("imported_pools.0.size", out)

    def test_source_from_before_rt10m(self):
        # A source dumped by an older bko-holt has no figures; the restored
        # machine's newer one has them.  Its properties.size still counts.
        src, dst = self.dump(), self.dump()
        for k in ("size", "allocated", "free"):
            del src["storage"]["zfs"]["tools"]["imported_pools"][0][k]
        for k in ("size_bytes", "used_bytes", "available_bytes"):
            del src["storage"]["mounts"][0][k]
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("a field bko-holt began recording after the source's dump was made", out)
        dst["storage"]["zfs"]["tools"]["imported_pools"][0]["properties"]["size"] = "2000"
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("imported_pools.0.properties.size", out)


    def test_the_builds_features(self):
        # tool.features (2026-12-23) says what the bko-holt that made the dump
        # does, as tool.version says which it is: a source dumped by an older
        # one has none, or fewer.  What else tool has is compared.
        def dumped(**tool):
            return dict(self.dump(), tool=dict({"name": "bko-holt", "version": "0.2.6"}, **tool))
        dst = dumped(features=["whole_disk_content", "another"])
        for src in (dumped(), dumped(features=[]), dumped(features=["whole_disk_content"])):
            for a, b in ((src, dst), (dst, src)):
                rc, out = self.judge(a, b)
                self.assertEqual(rc, 0, out)
                self.assertIn("the bko-holt build", out)
        rc, out = self.judge(dumped(), dict(dst, tool=dict(dst["tool"], name="x")))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF tool.name", out)

    def test_fat_geometry_from_before_the_review_of_f5(self):
        # A FAT's heads and sectors per track (2026-12-16): absent from an
        # older source's dump, nothing to compare; compared where it has them.
        def esp(d, **geo):
            d["storage"]["disks"] = [{"dev": "vda", "partitions": [{"dev": "vda1", "content": dict(
                {"type": "vfat", "total_sectors": 1562589}, **geo)}]}]
            return d
        src, dst = esp(self.dump()), esp(self.dump(), heads=255, sectors_per_track=63)
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("a field bko-holt began recording after the source's dump was made", out)
        src = esp(self.dump(), heads=16, sectors_per_track=63)
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("storage.disks.0.partitions.0.content.heads", out)

    def test_the_slot_of_crypttabs_key_file_from_before_its_record(self):
        # 2026-12-25: a source's dump without the record, nothing to compare;
        # one the restored system lacks, or has in another slot, counts.
        def luks(d, *slot):
            c = {"type": "crypto_LUKS"}
            for n in slot:
                c["crypttab_key_file"] = {"key_file": "/k", "slot": n}
            d["storage"]["disks"] = [{"dev": "vda", "partitions": [{"dev": "vda1", "content": c}]}]
            return d
        rc, out = self.judge(luks(self.dump()), luks(self.dump(), 1))
        self.assertEqual(rc, 0, out)
        self.assertIn("a field bko-holt began recording after the source's dump was made", out)
        for dst in (luks(self.dump()), luks(self.dump(), 2)):
            rc, out = self.judge(luks(self.dump(), 1), dst)
            self.assertEqual(rc, 1, out)
            self.assertIn("content.crypttab_key_file.slot", out)

    def test_an_esp_images_format_goes_with_its_bytes(self):
        # 2026-12-18: an imaged ESP's esp_image_format (checksum, bytes
        # stored, clusters in use) describes the same bytes as esp_image,
        # which AlpineBSD's loader rewrites: ignored with them.  Its FAT's
        # content fields are still compared.
        def esp(d, b64, crc, alloc, label="EFI"):
            d["storage"]["disks"] = [{"dev": "vda", "partitions": [{
                "dev": "vda1", "content": {"type": "vfat", "label": label},
                "esp_image": [{"offset": 0, "b64": b64}],
                "esp_image_format": {"version": 2, "kind": "fat", "stored_bytes": 512,
                                     "crc32": crc, "allocated_clusters": alloc}}]}]
            return d
        src = esp(self.dump(), "AAEC", 1, 3)
        rc, out = self.judge(src, esp(self.dump(), "AwQF", 2, 4))
        self.assertEqual(rc, 0, out)
        self.assertIn("its image's format", out)
        rc, out = self.judge(src, esp(self.dump(), "AwQF", 2, 4, label="OTHER"))
        self.assertEqual(rc, 1, out)
        self.assertIn("storage.disks.0.partitions.0.content.label", out)


class ZfsLeftOut(unittest.TestCase):
    """2026-12-28 (freebsd14, HoltTest1): a ZFS file system that the source's
    dump names as not in the backup comes back empty: its objects may fall to
    two, and the warning naming it may go.  Nothing else of either may."""

    judge = PoolFigures.judge
    BE = ("ZFS boot environments that weren't the running one when the dump was made, so the backup has none of their files: %s; "
          "they are made empty, so none of them can be started (to have one, start it, and dump and back up that too)")
    DATA = ("ZFS datasets that weren't mounted when the dump was made, so the backup has none of their files: %s; "
            "they are made empty (mount them, or load their keys and mount them, and dump and back up again to have them)")
    FULL = {"z/ROOT/14.5-p3 old": 21939, "z/ROOT/b": 19304, "z/data": 500, "z/ROOT": 2}

    def dump(self, *warnings, **objects):
        """The pool's unmounted file systems, each with OBJECTS (None: not
        counted), beside a mounted one, and the WARNINGS."""
        sets = [{"name": "z/ROOT/default", "type": "filesystem", "mounted": "yes", "referenced": 900000}]
        sets += [{"name": n, "type": "filesystem", "mounted": "no", "referenced": 98304 if c == 2 else 800000, **({} if c is None else {"objects": c})}
                 for n, c in dict(self.FULL, **objects.get("of", {})).items()]
        return {"format": "bko-holt", "schema": 1, "warnings": list(warnings), "storage": {"zfs": {"tools": {"datasets": sets}}}}

    def source(self):
        self.bes, self.data = self.BE % "z/ROOT/14.5-p3 old (776 MiB), z/ROOT/b (551 MiB)", self.DATA % "z/data (1.5 MiB)"
        return self.dump("another", self.data, self.bes, "a last one")

    EMPTY = {"z/ROOT/14.5-p3 old": 2, "z/ROOT/b": 2, "z/data": 2}

    def passes(self, src, dst):
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)
        return out

    def fails(self, src, dst, *what):
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        for w in what:
            self.assertIn("DIFF " + w, out)
        return out

    def test_named_ones_come_back_empty(self):
        out = self.passes(self.source(), self.dump("another", "a last one", of=self.EMPTY))
        self.assertIn("z/ROOT/14.5-p3 old 21939 -> 2, z/ROOT/b 19304 -> 2, z/data 500 -> 2", out)
        self.assertEqual(out.count("a warning the restored dump has no more"), 2)
        self.assertIn("0 differences", out)

    def test_one_no_warning_names(self):
        for left in ("bes", "data"):
            src = self.source()
            src["warnings"].remove(getattr(self, left))
            self.fails(src, self.dump("another", "a last one", of=self.EMPTY), "storage.zfs.tools.datasets.")
        out = self.fails(self.dump(), self.dump(of=self.EMPTY))
        self.assertIn("3 differences", out)
        # One whose name only begins like a named one's.
        src = self.dump(self.BE % "z/ROOT/b (551 MiB)", of={"z/ROOT/b2": 700})
        self.fails(src, self.dump(of={"z/ROOT/b": 2, "z/ROOT/b2": 2}), "storage.zfs.tools.datasets.5.objects: 700 -> 2")

    def test_another_warning_missing(self):
        out = self.fails(self.source(), self.dump("another", of=self.EMPTY), "warnings.1")
        self.assertIn("1 differences", out)
        self.fails(self.source(), self.dump("a last one", of=self.EMPTY), "warnings.0")
        # Of the two, words added before or after them, or no list of names.
        for w in ("x " + self.BE % "z/ROOT/b (1 MiB)", self.BE % "", self.BE % "z/ROOT/b", "ZFS boot environments: z/ROOT/b (1 MiB); they are made empty"):
            self.fails(self.dump(w), self.dump(of={"z/ROOT/b": 2}), "warnings.0", "storage.zfs.tools.datasets.2.objects")
        # And one that only the restored dump has.
        self.fails(self.source(), self.dump("another", "a last one", "new", of=self.EMPTY), "warnings.2")

    def test_the_warning_missing_with_files_still_counted(self):
        for n in (3, 19000, 19304, 19305):
            self.fails(self.source(), self.dump("another", "a last one", of=dict(self.EMPTY, **{"z/ROOT/b": n})), "warnings.")
        # A named dataset gone, or mounted.
        dst = self.dump("another", "a last one", of=self.EMPTY)
        dst["storage"]["zfs"]["tools"]["datasets"][2]["mounted"] = "yes"
        self.fails(self.source(), dst, "warnings.", "storage.zfs.tools.datasets.2.mounted")
        src = self.dump(self.BE % "z/ROOT/gone (1 MiB)")
        self.fails(src, self.dump(), "warnings.0")

    def test_a_small_change_counts_too(self):
        # (Only an unmounted file system has objects, and nothing writes there.)
        for n in (499, 501, 3):
            self.fails(self.dump(), self.dump(of={"z/data": n}), "storage.zfs.tools.datasets.3.objects: 500")
        self.fails(self.source(), dict(self.source(), storage=self.dump(of={"z/data": 499})["storage"]), "storage.zfs.tools.datasets.3.objects")
        self.fails(self.dump(), self.dump(of={"z/ROOT": 1}), "storage.zfs.tools.datasets.4.objects: 2 -> 1")

    def test_more_than_the_warning_names(self):
        many = {f"z/ROOT/m{i:02}": 100 + i for i in range(13)}
        said = self.BE % (", ".join(f"{n} (1 MiB)" for n in list(many)[:10]) + " and %d more")
        gone = dict.fromkeys(many, 2)
        base = {"z/ROOT/14.5-p3 old": 2, "z/ROOT/b": 2, "z/data": 2}
        dst = self.dump(of={**base, **gone})
        self.assertIn("z/ROOT/m12 112 -> 2", self.passes(self.dump(said % 3, of={**base, **many}), dst))
        # One more with files than it says, or one fewer: not what it tells of.
        self.fails(self.dump(said % 2, of={**base, **many}), dst, "warnings.0", "storage.zfs.tools.datasets.17.objects: 112 -> 2")
        self.fails(self.dump(said % 4, of={**base, **many}), dst, "warnings.0")
        # An unnamed one that kept some.
        self.fails(self.dump(said % 3, of={**base, **many}), self.dump(of={**base, **gone, "z/ROOT/m12": 50}), "warnings.0", "storage.zfs.tools.datasets.17.objects: 112 -> 50")

    def test_one_whose_files_arent_counted(self):
        # Its key isn't loaded: as big as the pool's emptiest is empty.
        src, dst = (self.dump(*w, of={"z/data": None}) for w in ((self.DATA % "z/data (1 MiB)",), ()))
        self.fails(src, dst, "warnings.0")
        dst["storage"]["zfs"]["tools"]["datasets"][3]["referenced"] = 98304
        self.passes(src, dst)

    def test_a_source_from_before_the_count(self):
        # Nothing to compare there; the other way about it counts.
        src, dst = self.dump(of=dict.fromkeys(self.FULL)), self.dump(of=self.EMPTY)
        self.assertIn("a field bko-holt began recording after the source's dump was made", self.passes(src, dst))
        self.fails(dst, src, "storage.zfs.tools.datasets.1.objects: 2")

    def test_the_words_are_bko_holts(self):
        with open(os.path.join(HERE, "../../holt/src/report/zfs.rs"), encoding="utf-8") as f:
            text = f.read()
        for w in (self.BE, self.DATA):
            self.assertIn('"' + w.replace("%s", "{}") + '"', text)


class BtrfsLeftOut(unittest.TestCase):
    """2026-12-31 (leap16, tumbleweed): a btrfs subvolume that the source's
    dump names as not in the backup comes back with no files, so the warning
    naming it goes.  No other warning may."""

    judge, good, bad = Fit.judge, Fit.good, Fit.bad
    UUID = "dddddddd-dddd-4ddd-8ddd-dddddddddddd"
    ONE = ("btrfs %s: its subvolume %s was mounted nowhere: no backup of files has what is in it, and a restore makes it empty; "
           "if there are files in it, mount it, then dump and back up again, or back it up another way")
    MANY = ("btrfs %s: its subvolumes %s were mounted nowhere: no backup of files has what is in them, and a restore makes them empty; "
            "if there are files in them, mount them, then dump and back up again, or back them up another way")

    def source(self, warning=None, **subvolumes):
        """btrfs_root_guest with SUBVOLUMES that no mount shows (whether each has files)."""
        d = btrfs_root_guest()
        fs = d["storage"]["btrfs"][0]
        for i, (name, files) in enumerate(subvolumes.items()):
            fs["subvolumes"].append({"id": 300 + i, "path": f"<FS_TREE>/{name}", "parent_uuid": None, "readonly": False, "properties": None,
                                     "space": {"live": False, "seen": False, "full_bytes": 0, "has_files": files}})
        d["warnings"] = ["another", warning or self.ONE % (self.UUID, "top")]
        return d

    def restored(self, src, *warnings, files=False):
        d = copy.deepcopy(src)
        for s in d["storage"]["btrfs"][0]["subvolumes"]:
            if "space" in s:
                s["space"]["has_files"] = files
        d["warnings"] = ["another", *warnings]
        return d

    def test_a_named_one_comes_back_empty(self):
        src = self.source(top=True)
        self.assertIn("having no files now: btrfs", self.good(src, self.restored(src)))
        src = self.source(self.MANY % (self.UUID, "top, two"), top=True, two=True)
        self.assertIn("having no files now: btrfs", self.good(src, self.restored(src)))

    def test_the_same_warning_on_both_sides(self):
        src = self.source(top=True)
        self.assertNotIn("has no more", self.good(src, copy.deepcopy(src)))

    def test_one_that_still_has_files(self):
        src = self.source(top=True)
        for files in (True, None):
            self.assertIn("DIFF warnings", self.bad(src, self.restored(src, files=files)))

    def test_one_the_restored_dump_lacks(self):
        src = self.source(top=True)
        dst = self.restored(src)
        dst["storage"]["btrfs"][0]["subvolumes"].pop()
        self.assertIn("DIFF warnings", self.bad(src, dst))

    def test_one_the_source_doesnt_bear_out(self):
        for src in (self.source(top=False), self.source(self.ONE % (self.UUID, "other"), top=True), self.source(self.ONE % ("another-uuid", "top"), top=True)):
            self.assertIn("DIFF warnings", self.bad(src, self.restored(src)))

    def test_other_warnings_count(self):
        src = self.source(top=True)
        dst = self.restored(src)
        dst["warnings"] = []
        self.assertIn('DIFF warnings.0: "another"', self.bad(src, dst))
        self.assertIn("DIFF warnings", self.bad(src, self.restored(src, "a new one")))
        src = self.source(self.MANY % (self.UUID, "top, two, three, four, five and 1 more"), top=True, two=True, three=True, four=True, five=True, six=True)
        self.assertIn("DIFF warnings", self.bad(src, self.restored(src)))

    def test_reformatted(self):
        src = self.source(top=True)
        dst = reformatted(src)
        dst["warnings"] = ["another"]
        self.assertIn("being ext4 now (--reformat)", self.good(src, dst, "--reformat", "/=ext4"))
        self.assertIn("DIFF warnings", self.bad(src, dst))


class Fs(unittest.TestCase):
    """judge.py fs over an ostree repository's links (kinoite44, B6)."""

    def judge(self, before, after):
        with tempfile.TemporaryDirectory() as tmp:
            s, t = os.path.join(tmp, "src-meta.json"), os.path.join(tmp, "dst-meta.json")
            for path, d in ((s, before), (t, after)):
                with open(path, "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "fs", FSMETA, s, t], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    LINKED = ["ostree/deploy/default/deploy/c.0/bin", "ostree/deploy/default/deploy/c.1/bin",
              "ostree/repo/objects/ab/cd.file"]

    def test_hardlinked_symlinks_come_back_separate(self):
        before = {p: meta("symlink", links=self.LINKED) for p in self.LINKED}
        after = {p: meta("symlink") for p in self.LINKED}
        rc, out = self.judge(before, after)
        self.assertEqual(rc, 0, out)
        self.assertIn("hardlinked symlink restored as separate symlinks: the archivers relink regular files only): 3", out)

    def test_regular_files_must_stay_linked(self):
        before = {p: meta("file", links=self.LINKED) for p in self.LINKED}
        after = {p: meta("file") for p in self.LINKED}
        rc, out = self.judge(before, after)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF hard links: 3", out)

    def test_symlinks_linked_otherwise_are_a_difference(self):
        """Separate symlinks are what the archivers make; symlinks linked
        into another group than the source's aren't."""
        before = {p: meta("symlink", links=self.LINKED) for p in self.LINKED}
        after = {p: meta("symlink", links=self.LINKED[:2]) for p in self.LINKED[:2]}
        after[self.LINKED[2]] = meta("symlink")
        rc, out = self.judge(before, after)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF hard links: 2", out)

    def test_a_symlinks_target_still_counts(self):
        before = {p: meta("symlink", links=self.LINKED) for p in self.LINKED}
        after = {p: meta("symlink") for p in self.LINKED}
        after[self.LINKED[0]]["target"] = "usr/sbin"
        rc, out = self.judge(before, after)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF symlink target: 1", out)


class FsAllocation(unittest.TestCase):
    """fsmeta.py's "allocation lost": a fully allocated file (a swap file)
    restored sparse, not a source whose holes st_blocks hides behind its
    extent-tree blocks (mx25's usr/lib/locale/locale-archive) restored with
    them."""

    def differences(self, b, a):
        import importlib.util
        spec = importlib.util.spec_from_file_location("fsmeta", FSMETA)
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
        return m.differences({"f": b}, {"f": a})

    SIZE = 74216944

    def test_source_with_holes_restored_sparse(self):
        b = meta("file", size=self.SIZE, blocks=145040, holes=True, hole_blocks=72)
        a = meta("file", size=self.SIZE, blocks=145040 - 280 * 8, holes=True, hole_blocks=280)
        self.assertEqual(self.differences(b, a), {})

    def test_fully_allocated_source_restored_sparse(self):
        b = meta("file", size=self.SIZE, blocks=145040, holes=False)
        a = meta("file", size=self.SIZE, blocks=1000, holes=False)
        self.assertEqual(self.differences(b, a), {"allocation lost": ["f"]})
        a = meta("file", size=self.SIZE, blocks=1000, holes=True, hole_blocks=10)
        self.assertEqual(self.differences(b, a), {"holes gained": ["f"], "allocation lost": ["f"]})

    def test_not_on_zfs(self):
        b = meta("file", size=self.SIZE, blocks=145040, holes=False)
        a = meta("file", size=self.SIZE, blocks=1000, holes=False, zfs=True)
        self.assertEqual(self.differences(b, a), {})



def _have_zstd():
    try:
        return subprocess.run(["zstd", "--version"], capture_output=True).returncode == 0
    except OSError:
        return False


@unittest.skipUnless(_have_zstd(), "the zstd command (the hosts have it)")
class Records(unittest.TestCase):
    """fsmeta.py's records written compressed (BackShot2 RAM cut A, 2026-11-30): .zst,
    .gz or plain by the name written; read back in any form by the magic, whatever the
    name, by fsmeta.py compare and judge.py alike; a judge's output the same for each."""

    REC = {".": meta("dir"), "etc/x": meta("file"), "usr/bin": meta("symlink"),
           "caf\udce9": meta("file", sha256="cd")}           # (a non-UTF-8 name, as os.walk gives it)
    AFTER = {".": meta("dir"), "etc/x": meta("file", mode=0o600), "usr/bin": meta("symlink"),
             "caf\udce9": meta("file", sha256="cd"), "etc/new": meta("file")}

    def fsmeta(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location("fsmeta", FSMETA)
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
        return m

    def write_all(self, tmp, d, stem):
        fm = self.fsmeta()
        out = {}
        for ext in ("", ".zst", ".gz"):
            out[ext] = os.path.join(tmp, f"{stem}.json{ext}")
            fm.write_record(d, out[ext])
        return out

    def test_written_by_name_read_by_magic(self):
        fm = self.fsmeta()
        with tempfile.TemporaryDirectory() as tmp:
            p = self.write_all(tmp, self.REC, "src-meta")
            with open(p[""], "rb") as f:
                plain = f.read()
            self.assertEqual(plain, json.dumps(self.REC).encode())       # as before: json.dump's bytes
            with open(p[".zst"], "rb") as f:
                self.assertEqual(f.read(4), fm.ZSTD_MAGIC)
            with open(p[".gz"], "rb") as f:
                self.assertEqual(f.read(2), fm.GZIP_MAGIC)
            # The .zst decompresses to the very bytes of the plain record.
            self.assertEqual(subprocess.run(["zstd", "-dcq", p[".zst"]], capture_output=True, check=True).stdout, plain)
            # A name that lies (zstd as .json, plain as .zst) is read by its magic.
            os.rename(p[".zst"], os.path.join(tmp, "z.json"))
            os.rename(p[""], os.path.join(tmp, "plain.zst"))
            for q in (os.path.join(tmp, "z.json"), os.path.join(tmp, "plain.zst"), p[".gz"]):
                self.assertEqual(fm.load_record(q), self.REC, q)
                r = subprocess.run([sys.executable, "-I", "-c", "import json, sys; sys.path.insert(0, sys.argv[1]); import judge; "
                                    "print(json.dumps(judge.load_json(sys.argv[2])))", HERE, q], capture_output=True, text=True)
                self.assertEqual((r.returncode, json.loads(r.stdout)), (0, self.REC), r.stderr)

    def test_judges_say_the_same_whatever_the_form(self):
        with tempfile.TemporaryDirectory() as tmp:
            s, t = self.write_all(tmp, self.REC, "src-meta"), self.write_all(tmp, self.AFTER, "dst-meta")
            outs = set()
            for se in s:
                for te in t:
                    j = subprocess.run([sys.executable, "-I", JUDGE, "fs", FSMETA, s[se], t[te]], capture_output=True, text=True)
                    c = subprocess.run([sys.executable, "-I", FSMETA, "compare", s[se], t[te]], capture_output=True, text=True)
                    outs.add((j.returncode, j.stdout, c.returncode, c.stdout))
            self.assertEqual(len(outs), 1, outs)
            jrc, jout, crc, cout = outs.pop()
            self.assertEqual((jrc, crc), (1, 1), jout + cout)
            self.assertIn("DIFF ", jout)
            self.assertIn("extra", cout)

    def test_a_failed_write_leaves_nothing(self):
        fm = self.fsmeta()
        with tempfile.TemporaryDirectory() as tmp:
            out = os.path.join(tmp, "no-such-dir", "src-meta.json.zst")
            with self.assertRaises(OSError):
                fm.write_record(self.REC, out)
            self.assertFalse(os.path.exists(out))
            # A record that can't be encoded: the half-written .zst is removed.
            out = os.path.join(tmp, "src-meta.json.zst")
            with self.assertRaises(TypeError):
                fm.write_record({"x": object()}, out)
            self.assertFalse(os.path.exists(out))

    @unittest.skipUnless(os.path.exists("/proc/self/mounts"), "fsmeta.py records on Linux")
    def test_record_cli_writes_zst(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = os.path.join(tmp, "root")
            os.makedirs(os.path.join(root, "etc"))
            with open(os.path.join(root, "etc", "x"), "w") as f:
                f.write("abc")
            outs = {}
            for ext in ("", ".zst"):
                outs[ext] = os.path.join(tmp, f"src-meta.json{ext}")
                r = subprocess.run([sys.executable, "-I", FSMETA, "record", root, outs[ext]], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertRegex(r.stderr, r"^fsmeta\.py record: 3 paths, walk [0-9.]+ s, write [0-9.]+ s, [0-9]+ bytes in ")
            fm = self.fsmeta()
            a, b = fm.load_record(outs[""]), fm.load_record(outs[".zst"])
            for d in (a, b):        # (the walk's atimes: read by the first record, perhaps)
                for e in d.values():
                    e.pop("atime", None)
            self.assertEqual(a, b)
            self.assertEqual(sorted(b), [".", "etc", "etc/x"])


class FsBkoHoltDirs(unittest.TestCase):
    """The backup tool's staging under /.bko-holt (oq12 review): a source
    backed up with the LUKS2 headers' mount point has its bare directories,
    which load leaves out of the restore; a header itself is never excused."""

    judge = Fs.judge

    def test_the_headers_directory_may_be_missing(self):
        before = {"etc": meta("dir"), ".bko-holt": meta("dir", mode=0o700), ".bko-holt/luks-headers": meta("dir", mode=0o700)}
        after = {"etc": meta("dir")}
        rc, out = self.judge(before, after)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)

    def test_a_header_is_still_a_difference(self):
        before = {"etc": meta("dir")}
        after = {"etc": meta("dir"), ".bko-holt": meta("dir"), ".bko-holt/luks-headers": meta("dir"),
                 ".bko-holt/luks-headers/luks2-header-a.img": meta("file")}
        rc, out = self.judge(before, after)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF extra: 1: .bko-holt/luks-headers/luks2-header-a.img", out)


class FsEspAtBoot(unittest.TestCase):
    """judge.py fs over what bootctl install does to an ESP mounted as /boot
    (chimera-uefi, C3): a new random seed, systemd-boot's loaders put back
    and /etc/kernel/entry-token written again."""

    SRC = {"boot": meta("dir"), "boot/EFI": meta("dir"), "boot/EFI/BOOT": meta("dir"),
           "boot/EFI/BOOT/BOOTX64.EFI": meta("file"), "boot/EFI/systemd": meta("dir"),
           "boot/EFI/systemd/systemd-bootx64.efi": meta("file"), "boot/EFI/chimera": meta("dir"),
           "boot/EFI/chimera/x": meta("file"), "boot/loader": meta("dir"),
           "boot/loader/random-seed": meta("file"), "boot/loader/loader.conf": meta("file"),
           "etc/kernel": meta("dir"), "etc/kernel/entry-token": meta("file"),
           "etc/kernel/cmdline": meta("file"),
           "usr/lib/systemd/boot/efi/systemd-bootx64.efi": meta("file", sha256="cd")}

    judge = Fs.judge

    def judge_changed(self, changes):
        a = copy.deepcopy(self.SRC)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(self.SRC, a)

    def test_bootctl_install_is_the_boot_stages(self):
        """chim3's three DIFF lines, now the boot stage's."""
        rc, out = self.judge_changed({
            "boot/loader/random-seed": {"sha256": "cd", "mtime": 2},
            "etc/kernel/entry-token": {"mtime": 2},
            "boot/EFI/BOOT": {"mtime": 2}, "boot/EFI/systemd": {"mtime": 2}, "etc/kernel": {"mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("bootctl install puts systemd-boot on the ESP again and makes EFI/Linux and loader/keys): 2: boot/EFI/BOOT, boot/EFI/systemd", out)
        self.assertIn("bootctl install writes a new random seed on the ESP): 2: boot/loader/random-seed, boot/loader/random-seed", out)
        self.assertIn("1: etc/kernel/entry-token", out)
        self.assertIn("bootctl install replaces etc/kernel/entry-token): 1: etc/kernel", out)

    def test_the_loaders_themselves_may_be_rewritten(self):
        rc, out = self.judge_changed({"boot/EFI/BOOT/BOOTX64.EFI": {"sha256": "cd", "mtime": 2},
                                      "boot/EFI/systemd/systemd-bootx64.efi": {"sha256": "cd", "mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)

    def test_another_loaders_directory_still_counts(self):
        rc, out = self.judge_changed({"boot/EFI/chimera": {"mtime": 2}, "boot/EFI/chimera/x": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: boot/EFI/chimera/x", out)
        self.assertIn("DIFF mtime (dirs): 1: boot/EFI/chimera", out)

    def test_the_rest_of_loader_and_etc_kernel_still_count(self):
        rc, out = self.judge_changed({"boot/loader/loader.conf": {"sha256": "cd"},
                                      "etc/kernel/cmdline": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 2: boot/loader/loader.conf, etc/kernel/cmdline", out)

    def test_a_loader_entry_keeps_its_bytes(self):
        """gen-systemd-boot writes Chimera's entries again (chimera-uefi: times alone move); other bytes,
        or one the source lacks, are excused only beside Fedora's /boot/grub2/grub.cfg."""
        entries = {"boot/loader/entries": meta("dir"), "boot/loader/entries/chimera-6.18.66-0-generic.conf": meta("file")}
        new = "boot/loader/entries/chimera-6.18.66-0-generic-recovery.conf"
        for grub in ({}, {"boot/grub/grub.cfg": meta("file")}, {"boot/grub2": meta("dir"), "boot/grub2/grub.cfg": meta("file")}):
            src = {**self.SRC, **entries, **grub}
            a = copy.deepcopy(src)
            for p in ("boot/loader", *entries):
                a[p].update(mtime=2, atime=2)
            rc, out = self.judge(src, a)
            self.assertEqual((rc, "DIFF" in out), (0, False), out)
            a["boot/loader/entries/chimera-6.18.66-0-generic.conf"]["sha256"] = "cd"
            a[new] = meta("file")
            rc, out = self.judge(src, a)
            if "boot/grub2" in grub:
                self.assertEqual((rc, "DIFF" in out), (0, False), out)
            else:
                self.assertEqual(rc, 1, out)
                self.assertIn("DIFF content: 1: boot/loader/entries/chimera-6.18.66-0-generic.conf", out)
                self.assertIn(f"DIFF extra: 1: {new}", out)

    def test_a_missing_loader_still_counts(self):
        a = copy.deepcopy(self.SRC)
        del a["boot/EFI/BOOT/BOOTX64.EFI"], a["etc/kernel/entry-token"]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 2: boot/EFI/BOOT/BOOTX64.EFI, etc/kernel/entry-token", out)

    def test_a_grub_boots_lower_case_efi_is_not_an_esp_at_boot(self):
        """boot/EFI's rules don't reach a GRUB system's other /boot files,
        nor its boot/efi/EFI/fedora, where load installs no loader."""
        src = {"boot/efi/EFI/fedora": meta("dir"), "boot/efi/EFI/fedora/x": meta("file"),
               "boot/vmlinuz-6.1": meta("file"), "boot/config-6.1": meta("file")}
        a = copy.deepcopy(src)
        for p in a:
            a[p].update(sha256="cd", mtime=2)
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 3: boot/config-6.1, boot/efi/EFI/fedora/x, boot/vmlinuz-6.1", out)
        self.assertNotIn("bootctl", out)


class FsLimine(unittest.TestCase):
    """judge.py fs over what load's boot stage does on CachyOS with Limine
    (czrt2, cachyos-zfs): mkinitcpio -P rebuilds the initramfs and
    limine-mkinitcpio-hook copies it into /boot/MACHINE-ID/KERNEL/."""

    M = "e464d0233015401f967ec0aedf7f3cda"
    SRC = {"boot": meta("dir"), f"boot/{M}": meta("dir"), f"boot/{M}/linux-cachyos": meta("dir"),
           f"boot/{M}/linux-cachyos/initramfs": meta("file"), f"boot/{M}/linux-cachyos/vmlinuz": meta("file"),
           f"boot/{M}/linux-cachyos-lts": meta("dir"), f"boot/{M}/linux-cachyos-lts/initramfs": meta("file"),
           "boot/limine.conf": meta("file"), "boot/notamachineid": meta("dir"),
           "boot/notamachineid/initramfs": meta("file")}

    judge = Fs.judge

    def changed(self, changes):
        a = copy.deepcopy(self.SRC)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(self.SRC, a)

    def test_the_hooks_copies_are_the_boot_stages(self):
        rc, out = self.changed({
            f"boot/{self.M}/linux-cachyos/initramfs": {"sha256": "cd", "mtime": 2},
            f"boot/{self.M}/linux-cachyos-lts/initramfs": {"sha256": "cd", "mtime": 2},
            f"boot/{self.M}/linux-cachyos": {"mtime": 2}, f"boot/{self.M}/linux-cachyos-lts": {"mtime": 2},
            "boot/limine.conf": {"sha256": "cd", "mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"(CachyOS's Limine)): 4: boot/{self.M}/linux-cachyos-lts/initramfs", out)

    def test_the_kernel_and_other_dirs_still_count(self):
        rc, out = self.changed({
            f"boot/{self.M}/linux-cachyos/vmlinuz": {"sha256": "cd"},
            "boot/notamachineid/initramfs": {"sha256": "cd"}, f"boot/{self.M}": {"mode": 0o700}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 2: boot/{self.M}/linux-cachyos/vmlinuz, boot/notamachineid/initramfs", out)
        self.assertIn(f"DIFF mode: 1: boot/{self.M}", out)

    def test_a_missing_initramfs_still_counts(self):
        a = copy.deepcopy(self.SRC)
        del a[f"boot/{self.M}/linux-cachyos/initramfs"]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: boot/{self.M}/linux-cachyos/initramfs", out)


class FsPacmanKeyring(unittest.TestCase):
    """judge.py fs over a keyring of pacman's whose trust database came due
    (cachyos-zfs, t2h-20261231T1208-8ccf): limine-mkinitcpio-hook's pacman in
    load's boot stage has gpg write trustdb.gpg and pubring.gpg again."""

    G = "etc/pacman.d/gnupg"
    SRC = {"usr/bin/limine-mkinitcpio": meta("file"), G: meta("dir"),
           f"{G}/pubring.gpg": meta("file", sha256="a1", mtime=20), f"{G}/pubring.gpg~": meta("file", sha256="a0", mtime=10),
           f"{G}/trustdb.gpg": meta("file", sha256="b1", mtime=21, size=13440), f"{G}/gpg.conf": meta("file")}
    CHECKED = {G: {"mtime": 91}, f"{G}/pubring.gpg": {"mtime": 90}, f"{G}/pubring.gpg~": {"sha256": "a1", "mtime": 20},
               f"{G}/trustdb.gpg": {"sha256": "b2", "mtime": 91}}

    judge = Fs.judge

    def changed(self, changes, src=None):
        src = src or self.SRC
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def but(self, name, **kw):
        """CHECKED, with the file NAME of the keyring changed by KW too."""
        p = f"{self.G}/{name}"
        return self.changed({**self.CHECKED, p: {**self.CHECKED.get(p, {}), **kw}})

    def test_gpgs_own_check_is_the_boot_stages(self):
        rc, out = self.changed(self.CHECKED)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("boot stage (gpg checks pacman's trust database again once its date has passed, as limine-mkinitcpio-hook runs pacman): 6: ", out)

    def test_the_trust_database_alone(self):
        rc, out = self.changed({p: kw for p, kw in self.CHECKED.items() if "pubring" not in p})
        self.assertEqual(rc, 0, out)

    def test_other_bytes_still_count(self):
        for name, kw in (("pubring.gpg", {"sha256": "ff"}), ("pubring.gpg~", {"sha256": "ff"}), ("pubring.gpg~", {"mtime": 5}),
                         ("trustdb.gpg", {"size": 13400}), ("trustdb.gpg", {"size": 13441}), ("trustdb.gpg", {"mtime": 3}),
                         ("trustdb.gpg", {"sha256": "b1"})):
            with self.subTest(name=name, **kw):
                rc, out = self.but(name, **kw)
                self.assertEqual(rc, 1, out)
                self.assertRegex(out, rf"DIFF (content|mtime): .*{self.G}/{re.escape(name)}")

    def test_modes_owners_and_the_other_files_still_count(self):
        rc, out = self.but("trustdb.gpg", mode=0o600)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF mode: 1: {self.G}/trustdb.gpg", out)
        rc, out = self.but("pubring.gpg", uid=1000)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF owner: 1: {self.G}/pubring.gpg", out)
        rc, out = self.but("gpg.conf", sha256="ff")
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.G}/gpg.conf", out)

    def test_only_where_the_boot_stage_runs_pacman(self):
        rc, out = self.changed(self.CHECKED, {p: e for p, e in self.SRC.items() if not p.startswith("usr/")})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 2: {self.G}/pubring.gpg~, {self.G}/trustdb.gpg", out)


class FsObarun(unittest.TestCase):
    """judge.py fs over what load's boot stage does on Obarun (HoltTest1
    obarun1): the ESP is /boot; grub-install --bootloader-id=obarun writes
    EFI/obarun/grubx64.efi again (obarun1: the same bytes, a new mtime),
    load renews EFI/BOOT/BOOTX64.EFI, mkinitcpio -P rebuilds
    initramfs-linux.img and grub-mkconfig rewrites /boot/grub."""

    SRC = {"boot": meta("dir"), "boot/EFI": meta("dir"), "boot/EFI/obarun": meta("dir"),
           "boot/EFI/obarun/grubx64.efi": meta("file"), "boot/EFI/BOOT": meta("dir"),
           "boot/EFI/BOOT/BOOTX64.EFI": meta("file"), "boot/vmlinuz-linux": meta("file"),
           "boot/amd-ucode.img": meta("file"), "boot/initramfs-linux.img": meta("file"),
           "boot/grub": meta("dir"), "boot/grub/grub.cfg": meta("file"), **GRUB_EFI,
           "boot/syslinux": meta("dir"), "boot/syslinux/splash.png": meta("file")}

    judge = Fs.judge

    def change(self, changes):
        a = copy.deepcopy(self.SRC)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(self.SRC, a)

    def test_the_boot_stage(self):
        rc, out = self.change({"boot/EFI/obarun/grubx64.efi": {"mtime": 2}, "boot/EFI/obarun": {"mtime": 2},
                               "boot/EFI/BOOT/BOOTX64.EFI": {"sha256": "cd", "mtime": 2}, CORE: {"sha256": "cd"},
                               "boot/initramfs-linux.img": {"sha256": "cd", "mtime": 2}, "boot/grub/grub.cfg": {"sha256": "cd"}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"{ESP_GRUB}: 4: boot/EFI/BOOT/BOOTX64.EFI, boot/EFI/obarun/grubx64.efi, boot/EFI/BOOT/BOOTX64.EFI, boot/EFI/obarun\n", out)

    def test_the_rest_of_boot_still_counts(self):
        """The kernel, the microcode, syslinux's splash and another
        distribution's EFI directory aren't the boot stage's."""
        src = dict(self.SRC, **{"boot/EFI/arch": meta("dir"), "boot/EFI/arch/grubx64.efi": meta("file", sha256="a1")})
        a = copy.deepcopy(src)
        for p in ("boot/vmlinuz-linux", "boot/amd-ucode.img", "boot/syslinux/splash.png", "boot/EFI/arch/grubx64.efi", CORE):
            a[p].update({"sha256": "cd"})
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 4: boot/EFI/arch/grubx64.efi, boot/amd-ucode.img, boot/syslinux/splash.png, boot/vmlinuz-linux", out)

    def test_a_missing_loader_still_counts(self):
        a = copy.deepcopy(self.SRC)
        del a["boot/EFI/obarun/grubx64.efi"]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 1: boot/EFI/obarun/grubx64.efi", out)


class FsGentoo(unittest.TestCase):
    """judge.py fs over what load's boot stage does on Gentoo (G5):
    grub-install writes EFI/gentoo/grubx64.efi in an ESP at /efi (gentoo)
    or at /boot (gentoo-systemd), dracut rebuilds /boot/initramfs-K.img and
    grub-mkconfig rewrites /boot/grub."""

    K = "6.18.63-gentoo-dist-bin"
    SRC = {"boot": meta("dir"), f"boot/initramfs-{K}.img": meta("file"), f"boot/vmlinuz-{K}": meta("file"),
           f"boot/config-{K}": meta("file"), "boot/grub": meta("dir"), "boot/grub/grub.cfg": meta("file"),
           "efi": meta("dir"), "efi/EFI": meta("dir"), "efi/EFI/gentoo": meta("dir"),
           "efi/EFI/gentoo/grubx64.efi": meta("file"), "efi/EFI/BOOT": meta("dir"),
           "efi/EFI/BOOT/BOOTX64.EFI": meta("file"), "efi/NvVars": meta("file"), **GRUB_EFI,
           "etc/kernel": meta("dir"), "etc/kernel/install.conf": meta("file")}
    ESP_AT_BOOT = {"boot": meta("dir"), "boot/EFI": meta("dir"), "boot/EFI/gentoo": meta("dir"),
                   "boot/EFI/gentoo/grubx64.efi": meta("file"), "boot/EFI/BOOT": meta("dir"),
                   "boot/EFI/BOOT/BOOTX64.EFI": meta("file"), f"boot/kernel-{K}": meta("file"),
                   f"boot/initramfs-{K}.img": meta("file"), "boot/grub": meta("dir"),
                   "boot/grub/grub.cfg": meta("file"), **GRUB_EFI}

    judge = Fs.judge

    def changed(self, src, changes):
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def test_the_boot_stage_at_efi(self):
        rc, out = self.changed(self.SRC, {
            "efi/EFI/gentoo/grubx64.efi": {"sha256": "cd", "mtime": 2}, "efi/EFI/gentoo": {"mtime": 2}, CORE: {"sha256": "cd"},
            f"boot/initramfs-{self.K}.img": {"sha256": "cd", "mtime": 2}, "boot/grub/grub.cfg": {"sha256": "cd"},
            "boot": {"mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"{ESP_GRUB}: 3: efi/EFI/gentoo, efi/EFI/gentoo/grubx64.efi, efi/EFI/gentoo/grubx64.efi\n", out)

    def test_the_boot_stage_with_the_esp_at_boot(self):
        rc, out = self.changed(self.ESP_AT_BOOT, {
            "boot/EFI/gentoo/grubx64.efi": {"sha256": "cd", "mtime": 2}, "boot/EFI/gentoo": {"mtime": 2}, CORE: {"sha256": "cd"},
            f"boot/initramfs-{self.K}.img": {"sha256": "cd"}, "boot/grub/grub.cfg": {"sha256": "cd"}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"{ESP_GRUB}: 3: boot/EFI/gentoo, boot/EFI/gentoo/grubx64.efi, boot/EFI/gentoo/grubx64.efi\n", out)

    def test_the_rest_of_the_esp_and_boot_still_count(self):
        """The kernel, its config, NvVars and install.conf aren't the boot
        stage's."""
        rc, out = self.changed(self.SRC, {
            f"boot/vmlinuz-{self.K}": {"sha256": "cd"}, f"boot/config-{self.K}": {"sha256": "cd"},
            "efi/NvVars": {"sha256": "cd"}, "etc/kernel/install.conf": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 4: boot/config-{self.K}, boot/vmlinuz-{self.K}, efi/NvVars, etc/kernel/install.conf", out)
        rc, out = self.changed(self.ESP_AT_BOOT, {f"boot/kernel-{self.K}": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: boot/kernel-{self.K}", out)

    def test_other_modes_still_count(self):
        """No mode is excused: load puts back the mode and owner the
        initramfs had before its dracut (GF1, which took away g5-1's rule
        for Gentoo's 0600 image); its kernel's mode, and another
        distribution's initramfs, count too."""
        src = dict(self.SRC, **{"boot/initramfs-linux.img": meta("file"), "boot/initramfs-6.17.1-300.fc44.x86_64.img": meta("file")})
        rc, out = self.changed(src, {f"boot/initramfs-{self.K}.img": {"sha256": "cd", "mode": 0o600},
                                     f"boot/vmlinuz-{self.K}": {"mode": 0o600}, "boot/initramfs-linux.img": {"mode": 0o600},
                                     "boot/initramfs-6.17.1-300.fc44.x86_64.img": {"mode": 0o600}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF mode: 4: boot/initramfs-6.17.1-300.fc44.x86_64.img, boot/initramfs-{self.K}.img, boot/initramfs-linux.img, boot/vmlinuz-{self.K}", out)
        self.assertNotIn("0600 where installkernel", out)

    def test_a_missing_loader_still_counts(self):
        a = copy.deepcopy(self.SRC)
        del a["efi/EFI/gentoo/grubx64.efi"]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 1: efi/EFI/gentoo/grubx64.efi", out)

    def test_other_distributions_loaders_get_no_gentoo_rule(self):
        src = {"efi/EFI/gentoo-old": meta("dir"), "efi/EFI/gentoo-old/x": meta("file"),
               "boot/EFI/gentoox": meta("dir")}
        a = copy.deepcopy(src)
        for p in a:
            a[p].update(sha256="cd", mtime=2)
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: efi/EFI/gentoo-old/x", out)
        self.assertNotIn(ESP_GRUB, out)


class FsEndeavourOsGrub(unittest.TestCase):
    """judge.py fs over what load's boot stage does on EndeavourOS with GRUB
    (endeavouros-grub): grub-install writes EFI/endeavouros/grubx64.efi in an
    ESP at /efi, and load renews GRUB's fallback copy, which Calamares named
    EFI/boot/bootx64.efi in lower case (t2h-20261121T0051-bba3: its mtime was
    a DIFF)."""

    SRC = {"efi": meta("dir"), "efi/EFI": meta("dir"), "efi/EFI/endeavouros": meta("dir"),
           "efi/EFI/endeavouros/grubx64.efi": meta("file"), "efi/EFI/boot": meta("dir"),
           "efi/EFI/boot/bootx64.efi": meta("file"), "efi/EFI/boot/other.efi": meta("file"),
           "boot": meta("dir"), "boot/grub": meta("dir"), "boot/grub/grub.cfg": meta("file"), **GRUB_EFI}

    judge = Fs.judge

    def changed(self, changes):
        a = copy.deepcopy(self.SRC)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(self.SRC, a)

    def test_the_renewed_fallback_copy(self):
        rc, out = self.changed({"efi/EFI/endeavouros/grubx64.efi": {"sha256": "cd", "mtime": 2},
                                "efi/EFI/boot/bootx64.efi": {"mtime": 2}, "boot/grub/grub.cfg": {"sha256": "cd"}, CORE: {"sha256": "cd"}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"{ESP_GRUB}: 3: efi/EFI/endeavouros/grubx64.efi, efi/EFI/boot/bootx64.efi, efi/EFI/endeavouros/grubx64.efi", out)
        rc, out = self.changed({"efi/EFI/boot/bootx64.efi": {"sha256": "cd", "mtime": 2}, CORE: {"sha256": "cd"}})
        self.assertEqual(rc, 0, out)

    def test_the_rest_of_the_fallback_directory_counts(self):
        rc, out = self.changed({"efi/EFI/boot/other.efi": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: efi/EFI/boot/other.efi", out)
        src = {"efi/EFI/boot/bootx64.efi.bak": meta("file"), "efi/EFI/bootx/bootx64.efi": meta("file")}
        a = copy.deepcopy(src)
        for p in a:
            a[p].update(sha256="cd")
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 2: efi/EFI/boot/bootx64.efi.bak, efi/EFI/bootx/bootx64.efi", out)


class FsGaruda(unittest.TestCase):
    """judge.py fs over what load's boot stage does on Garuda (ga4-2):
    dracut-rebuild dd-copies the kernel to /boot again, the same bytes in a
    new file, and rebuilds both images."""

    SRC = {"boot": meta("dir"), "boot/vmlinuz-linux-garuda": meta("file", atime=1),
           "boot/initramfs-linux-garuda.img": meta("file"), "boot/initramfs-linux-garuda-fallback.img": meta("file")}

    judge = Fs.judge
    changed = FsLimine.changed

    def test_the_kernels_new_times_are_the_boot_stages(self):
        rc, out = self.changed({
            "boot/vmlinuz-linux-garuda": {"mtime": 2, "atime": 2},
            "boot/initramfs-linux-garuda.img": {"sha256": "cd", "mtime": 2},
            "boot/initramfs-linux-garuda-fallback.img": {"sha256": "cd", "mtime": 2}, "boot": {"mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("copies each kernel to /boot again with dd before building its images): 2: boot/vmlinuz-linux-garuda, boot/vmlinuz-linux-garuda", out)

    def test_the_kernels_content_mode_and_owner_still_count(self):
        rc, out = self.changed({"boot/vmlinuz-linux-garuda": {"sha256": "cd", "mtime": 2, "mode": 0o600, "uid": 1}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: boot/vmlinuz-linux-garuda", out)
        self.assertIn("DIFF mode: 1: boot/vmlinuz-linux-garuda", out)
        self.assertIn("DIFF owner: 1: boot/vmlinuz-linux-garuda", out)


class SwapOnZram(unittest.TestCase):
    """pikaos4 (p6-3): zram-tools sizes its swap from MemTotal, which moved
    4 KiB with the rebuilt booster.img's size; a partition's swap still counts."""

    judge = Geli.judge

    def swaps(self, device, size):
        return dump([disk("vda", 16 * GIB, [part("vda1", 1, 2048, 2097152, ext4(1 * GIB), gpt=True)], gpt=True)],
                    swaps=[{"file": f"/dev/{device}", "type": "partition", "size_bytes": size, "used_bytes": 0, "priority": 100, "device": device}])

    def test_a_zram_swaps_size_may_move(self):
        rc, out = self.judge(self.swaps("zram0", 2044968960), self.swaps("zram0", 2044964864))
        self.assertEqual(rc, 0, out)
        self.assertIn("a swap on zram is made anew at each boot", out)

    def test_a_partitions_swap_size_still_counts(self):
        rc, out = self.judge(self.swaps("vda2", 2044968960), self.swaps("vda2", 2044964864))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.swaps.0.size_bytes", out)


class SeenAtOrder(unittest.TestCase):
    """t2h-20261226T2343-1eb3-r2 uc24: snapd mounts its snaps in no fixed order,
    and the dump writes storage.only_seen_at and storage.mounted_over in the
    mount table's.  The order is free; the entries and their number aren't."""

    judge = Geli.judge
    LISTS = ("only_seen_at", "mounted_over")

    @staticmethod
    def guest(k):
        snaps = ("core/17292", "core20/3015", "pc/196")
        return dump([disk("vda", 16 * GIB, [part("vda1", 1, 2048, 2097152, ext4(1 * GIB), gpt=True)], gpt=True)],
                    **{k: [{"target": f"/writable/system-data/snap/{s}", "fstype": "squashfs", "seen_at": [f"/snap/{s}", f"/mnt/{s}"]} for s in snaps]
                       + [{"target": "/snap", "fstype": "ext4", "seen_at": []}]})

    def changed(self, change):
        """CHANGE(storage, list's name) on either side, for both lists: a DIFF each time."""
        for k in self.LISTS:
            a, b = self.guest(k), self.guest(k)
            change(b["storage"], k)
            for src, dst in ((a, b), (b, a)):
                with self.subTest(k=k, source_changed=src is b):
                    rc, out = self.judge(copy.deepcopy(src), copy.deepcopy(dst))
                    self.assertEqual(rc, 1, out)
                    self.assertIn(f"DIFF storage.{k}.", out)

    def test_another_order_is_no_difference(self):
        for k in self.LISTS:
            with self.subTest(k=k):
                a, b = self.guest(k), self.guest(k)
                b["storage"][k].reverse()
                for e in b["storage"][k]:
                    e["seen_at"].reverse()
                rc, out = self.judge(a, b)
                self.assertEqual(rc, 0, out)
                self.assertNotIn("DIFF", out)

    def test_a_missing_entry_is_a_difference(self):
        for i in range(4):
            self.changed(lambda st, k: st[k].pop(i))

    def test_a_changed_entry_is_a_difference(self):
        self.changed(lambda st, k: st[k][1].update(target="/elsewhere"))
        self.changed(lambda st, k: st[k][1].update(fstype="tmpfs"))
        self.changed(lambda st, k: st[k][1].update(seen_at=["/snap/core20/3015", "/elsewhere"]))
        self.changed(lambda st, k: st[k][1]["seen_at"].pop())

    def test_a_duplicate_is_a_difference(self):
        self.changed(lambda st, k: st[k].append(copy.deepcopy(st[k][0])))

    def test_which_entry_is_there_twice_is_compared(self):
        for k in self.LISTS:
            with self.subTest(k=k):
                a, b = self.guest(k), self.guest(k)
                a["storage"][k].append(copy.deepcopy(a["storage"][k][0]))
                b["storage"][k].append(copy.deepcopy(b["storage"][k][1]))
                rc, out = self.judge(a, b)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"DIFF storage.{k}.", out)

    def test_a_list_on_one_side_only_is_a_difference(self):
        self.changed(lambda st, k: st.pop(k))


class FloppyOneBoot(unittest.TestCase):
    """t2h-20261214T1638-d6b1 pclinuxos-bios+reformat-ext4 (chopin): the
    source boot's floppy module lost the FDC's ports to parport_pc's Super-I/O
    probe ("floppy0: Floppy io-port 0x03f2 in use"), the restored boot's got
    them: fd0 in the restored dump only, sr0 moved to index 1. An empty
    floppy on one side is left out; anything else about it still counts."""

    judge = Geli.judge

    @staticmethod
    def fd0(**extra):
        f = {"name": "fd0", "path": "/dev/fd0", "kind": "floppy", "devno": "2:0", "size_bytes": 4096, "size": "4 KiB",
             "logical_sector_size": 512, "physical_sector_size": 512, "read_only": False, "discard": False,
             "links": [], "holders": [], "slaves": [], "partition_table": None, "partitions": [], "content": None,
             "mounted_at": []}
        f.update(extra)
        return f

    @staticmethod
    def sr0(seq):
        return {"name": "sr0", "path": "/dev/sr0", "kind": "rom", "devno": "11:0", "size_bytes": 1073741312,
                "size": "1024 MiB", "read_only": True, "links": ["/dev/cdrom", f"/dev/disk/by-diskseq/{seq}",
                                                                 "/dev/disk/by-id/ata-QEMU_DVD-ROM_QM00003"],
                "holders": [], "partitions": [], "content": None, "mounted_at": []}

    def guest(self, *others):
        return dump([disk("vda", 16 * GIB, [part("vda1", 1, 2048, 2097152, ext4(1 * GIB))])], other_devices=list(others))

    def test_a_floppy_on_one_boot_only_is_left_out(self):
        for src, dst, side in ((self.guest(self.sr0(36)), self.guest(self.fd0(), self.sr0(37)), "the restored system"),
                               (self.guest(self.fd0(), self.sr0(36)), self.guest(self.sr0(37)), "the source")):
            rc, out = self.judge(src, dst)
            self.assertEqual(rc, 0, out)
            self.assertIn(f"left out: fd0 on {side} only", out)
            self.assertNotIn("DIFF", out)

    def test_a_floppy_in_both_is_compared(self):
        rc, out = self.judge(self.guest(self.fd0(), self.sr0(36)), self.guest(self.fd0(read_only=True), self.sr0(37)))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.other_devices.0.read_only: false -> true", out)
        self.assertNotIn("left out", out)

    def test_a_floppy_holding_anything_still_counts(self):
        for extra in ({"content": ext4(1440 * 1024)}, {"mounted_at": ["/mnt/floppy"]}, {"holders": ["dm-0"]}):
            rc, out = self.judge(self.guest(self.sr0(36)), self.guest(self.fd0(**extra), self.sr0(37)))
            self.assertEqual(rc, 1, (extra, out))
            self.assertIn("DIFF storage.other_devices.0.name: \"sr0\" -> \"fd0\"", out)
            self.assertNotIn("left out", out)

    def test_another_device_on_one_side_still_counts(self):
        rc, out = self.judge(self.guest(self.sr0(36)), self.guest(self.fd0(kind="rom", name="sr1", path="/dev/sr1"), self.sr0(37)))
        self.assertEqual(rc, 1, out)
        self.assertNotIn("left out", out)


class SwapFileExtents(unittest.TestCase):
    """BackShot2All bs2all-20261128-101037 tier 1 (ubuntu24-uefi dd79a276):
    /swap.img came back in 46 extents for the source's 2, and /proc/swaps
    counted 46 pages fewer (2097148k -> 2096964k). The file is restored, not
    its layout on disk; a swap file that lost its size still counts."""

    judge = Geli.judge

    def swapfile(self, size, file="/swap.img"):
        return dump([disk("vda", 16 * GIB, [part("vda1", 1, 2048, 2097152, ext4(1 * GIB), gpt=True)], gpt=True)],
                    swaps=[{"file": file, "type": "file", "size_bytes": size, "used_bytes": 0, "priority": -2, "device": None}])

    def test_a_swap_files_usable_pages_may_fall_by_its_extents(self):
        rc, out = self.judge(self.swapfile(2147479552), self.swapfile(2147291136))
        self.assertEqual(rc, 0, out)
        self.assertIn("a swap file's usable pages", out)

    def test_a_shorter_swap_file_still_counts(self):
        rc, out = self.judge(self.swapfile(2147479552), self.swapfile(2147479552 - 64 * 1024 * 1024))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.swaps.0.size_bytes", out)

    def test_a_bigger_swap_file_still_counts(self):
        rc, out = self.judge(self.swapfile(2147291136), self.swapfile(2147479552))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.swaps.0.size_bytes", out)

    def test_a_partitions_small_fall_still_counts(self):
        src, dst = self.swapfile(2147479552), self.swapfile(2147291136)
        for d in (src, dst):
            d["storage"]["swaps"][0].update(file="/dev/vda2", type="partition", device="vda2")
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.swaps.0.size_bytes", out)


class GnomeOsSwapFile(unittest.TestCase):
    """HoltTest1 gn7a gnomeos51 (Cinqcent): GNOME OS 51.1-66 remakes
    /swap/default-swap at every boot, sized from the boot's RAM, and swaps on
    it through /dev/loop0; the restored boot's dump saw 32768 bytes more than
    the source's last boot.  Only that swap's size_bytes, in a GNOME OS dump."""

    judge = Geli.judge
    SRC, DST = 33255370752, 33255337984

    def gnomeos(self, size, swap_files=True, file="/swap/default-swap", priority=-1):
        d = dump([disk("vda", 64 * GIB, [part("vda1", 1, 2048, 2097152, ext4(1 * GIB), gpt=True)], gpt=True)],
                 swaps=[{"file": "/dev/loop0", "type": "partition", "size_bytes": size, "used_bytes": 0, "priority": priority, "device": "loop0"}])
        gn = {"layout": "gnomeos", "booted_version": GN_V2}
        if swap_files:
            gn["swap_files"] = [{"device": "loop0", "file": file, "size_bytes": size}]
        d["boot"] = dict(d.get("boot") or {}, sysupdate={"booted_version": GN_V2, "gnomeos": gn})
        return d

    def test_gnome_os_swap_files_size_is_each_boots(self):
        rc, out = self.judge(self.gnomeos(self.SRC), self.gnomeos(self.DST))
        self.assertEqual(rc, 0, out)
        self.assertIn("GNOME OS remakes its swap file at every boot", out)
        self.assertIn("2: boot.sysupdate.gnomeos.swap_files.0.size_bytes, storage.swaps.0.size_bytes", out)
        self.assertIn("0 differences, 2 ignored", out)

    def test_not_gnome_os_still_counts(self):
        src, dst = self.gnomeos(self.SRC), self.gnomeos(self.DST)
        for d in (src, dst):
            del d["boot"]["sysupdate"]
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.swaps.0.size_bytes", out)
        rc, out = self.judge(self.gnomeos(self.SRC, swap_files=False), self.gnomeos(self.DST, swap_files=False))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.swaps.0.size_bytes", out)

    def test_the_rest_of_the_swap_still_counts(self):
        # Another backing file: neither size excused, the file a DIFF.
        rc, out = self.judge(self.gnomeos(self.SRC), self.gnomeos(self.DST, file="/swap/other"))
        self.assertEqual(rc, 1, out)
        for k in ("boot.sysupdate.gnomeos.swap_files.0.file", "boot.sysupdate.gnomeos.swap_files.0.size_bytes", "storage.swaps.0.size_bytes"):
            self.assertIn(f"DIFF {k}", out)
        rc, out = self.judge(self.gnomeos(self.SRC), self.gnomeos(self.DST, priority=5))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.swaps.0.priority", out)
        self.assertIn("1 differences, 2 ignored", out)
        # A partition's swap beside it: its size still counts.
        src, dst = self.gnomeos(self.SRC), self.gnomeos(self.DST)
        for d, n in ((src, 2147479552), (dst, 2147291136)):
            d["storage"]["swaps"].append({"file": "/dev/vda2", "type": "partition", "size_bytes": n, "used_bytes": 0, "priority": -2, "device": "vda2"})
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.swaps.1.size_bytes", out)
        self.assertIn("1 differences, 2 ignored", out)


class QemuMachineVersion(unittest.TestCase):
    """HoltTest2 ubuntu24-luks, ubuntu24-uefi, truenas25 on cinqcent
    (2026-11-14): the farm's QEMU went 10.0 to 11.1 between the source's dump
    and the restored boot, and -machine q35 (or pc) moved with it; any other
    product_version change still counts."""

    judge = Geli.judge

    def machine(self, version):
        d = dump([disk("vda", 16 * GIB, [part("vda1", 1, 2048, 2097152, ext4(1 * GIB), gpt=True)], gpt=True)])
        d["host"] = {"dmi": {"sys_vendor": "QEMU", "product_name": "Standard PC (Q35 + ICH9, 2009)", "product_version": version}}
        return d

    def test_q35_version_may_move(self):
        rc, out = self.judge(self.machine("pc-q35-10.0"), self.machine("pc-q35-11.1"))
        self.assertEqual(rc, 0, out)
        self.assertIn("QEMU's machine version", out)
        self.assertIn("host.dmi.product_version", out)

    def test_i440fx_version_may_move(self):
        rc, out = self.judge(self.machine("pc-i440fx-10.0"), self.machine("pc-i440fx-11.1"))
        self.assertEqual(rc, 0, out)
        self.assertIn("QEMU's machine version", out)

    def test_other_product_versions_still_count(self):
        for va, vb in (("ThinkPad X13 Gen 1", "ThinkPad A100"), ("pc-q35-11.1", "1.0"), ("1.0", "pc-q35-11.1"),
                       ("pc-q35-10.0", "pc-i440fx-11.1"), ("pc-q35-10.0", "pc-q35-11.1-extra"), ("pc-q35-10.0", None)):
            with self.subTest(va=va, vb=vb):
                rc, out = self.judge(self.machine(va), self.machine(vb))
                self.assertEqual(rc, 1, out)
                self.assertIn("DIFF host.dmi.product_version", out)
                self.assertNotIn("QEMU's machine version", out)


class FsRefind(unittest.TestCase):
    """judge.py fs over what load's boot stage does on PikaOS (P6): booster
    rebuilds /boot/booster.img-K, and rEFInd is kept, not reinstalled: its
    ESP files and refind_linux.conf must be the source's."""

    K = "7.1.8-pikaos"
    SRC = {"boot": meta("dir"), f"boot/booster.img-{K}": meta("file"), f"boot/booster.img-{K}.dpkg-bak": meta("file"),
           f"boot/vmlinuz-{K}": meta("file"), "boot/refind_linux.conf": meta("file"),
           "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"), "boot/efi/EFI/refind": meta("dir"),
           "boot/efi/EFI/refind/refind_x64.efi": meta("file"), "boot/efi/EFI/refind/refind.conf": meta("file"),
           "boot/efi/EFI/refind/drivers_x64": meta("dir"), "boot/efi/EFI/refind/drivers_x64/ext4_x64.efi": meta("file"),
           "boot/efi/EFI/BOOT": meta("dir"), "boot/efi/EFI/BOOT/bootx64.efi": meta("file"),
           "boot/efi/EFI/BOOT/refind.conf": meta("file"), "boot/efi/EFI/other": meta("dir"),
           "boot/efi/EFI/other/x.efi": meta("file")}
    # pikaos4-luks's "BOOTX64 mode": rEFInd in the fallback path only.
    FALLBACK = {p: m for p, m in SRC.items() if not p.startswith("boot/efi/EFI/refind")}

    judge = Fs.judge

    def changed(self, src, changes):
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def test_booster_is_the_boot_stages(self):
        rc, out = self.changed(self.SRC, {f"boot/booster.img-{self.K}": {"sha256": "cd", "mtime": 2}, "boot": {"mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"booster build rebuilds each kernel's booster.img (PikaOS)): 2: boot/booster.img-{self.K}", out)
        self.assertIn("rEFInd kept: 9 paths", out)

    def test_booster_backups_and_the_kernel_still_count(self):
        rc, out = self.changed(self.SRC, {f"boot/booster.img-{self.K}.dpkg-bak": {"sha256": "cd"}, f"boot/vmlinuz-{self.K}": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 2: boot/booster.img-{self.K}.dpkg-bak, boot/vmlinuz-{self.K}", out)

    def test_refind_must_be_kept(self):
        """Every file and directory of EFI/refind and EFI/BOOT, and
        refind_linux.conf: no ESP rule excuses them on a rEFInd source."""
        for src in (self.SRC, self.FALLBACK):
            kept = [p for p in src if p.startswith(("boot/efi/EFI/refind", "boot/efi/EFI/BOOT")) or p == "boot/refind_linux.conf"]
            rc, out = self.changed(src, {p: {"sha256": "cd", "mtime": 2} for p in kept})
            files = [p for p in kept if src[p]["type"] == "file"]
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF content: {len(files)}:", out)
            self.assertIn(f"DIFF mtime (dirs): {len(kept) - len(files)}:", out)
            self.assertIn(f"rEFInd kept: {len(kept)} paths", out)
            self.assertIn(" 0 from the boot stage", out)

    def test_refind_extra_or_missing_files_count(self):
        a = copy.deepcopy(self.SRC)
        del a["boot/efi/EFI/BOOT/refind.conf"]
        a["boot/efi/EFI/refind/refind.conf-sample"] = meta("file")
        a["boot/efi/EFI/BOOT/grubx64.efi"] = meta("file")
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 1: boot/efi/EFI/BOOT/refind.conf", out)
        self.assertIn("DIFF extra: 2:", out)

    def test_other_loaders_on_a_refind_esp_count(self):
        """Load installs no loader there: no rule for the ESP, even with GRUB's own on it."""
        src = {**self.SRC, **GRUB_EFI, "boot/efi/EFI/other/grubx64.efi": meta("file")}
        for p in ("boot/efi/EFI/other/x.efi", "boot/efi/EFI/other/grubx64.efi"):
            rc, out = self.changed(src, {p: {"sha256": "cd"}, CORE: {"sha256": "cd"}})
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF content: 1: {p}", out)

    def test_other_systems_esp_rules_are_unchanged(self):
        """No rEFInd: EFI/BOOT is grub-install's to rewrite."""
        src = {"boot/efi/EFI": meta("dir"), "boot/efi/EFI/BOOT": meta("dir"), "boot/efi/EFI/BOOT/BOOTX64.EFI": meta("file"),
               "boot/efi/EFI/debian": meta("dir"), "boot/efi/EFI/debian/grubx64.efi": meta("file"), **GRUB_EFI}
        a = copy.deepcopy(src)
        for p in a:
            a[p].update(sha256="cd", mtime=2)
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("rEFInd", out)


class FsAnduinos(unittest.TestCase):
    """judge.py fs over what load's boot stage does on AnduinOS 2.0.5 (A5):
    update-grub and the i386-pc grub-install rewrite /boot/grub, dracut
    rebuilds /boot/initrd.img-K (0600 on the source and after), and the ESP
    is kept: shim, MokManager and the MOK-signed GRUB in EFI/AnduinOS and
    EFI/BOOT must be the source's bytes."""

    K = "7.0.0-38-generic"
    LOADERS = ["boot/efi/EFI/AnduinOS/shimx64.efi", "boot/efi/EFI/AnduinOS/grubx64.efi", "boot/efi/EFI/AnduinOS/mmx64.efi",
               "boot/efi/EFI/BOOT/BOOTX64.EFI", "boot/efi/EFI/BOOT/grubx64.efi", "boot/efi/EFI/BOOT/mmx64.efi"]
    SRC = {"boot": meta("dir"), f"boot/initrd.img-{K}": meta("file", mode=0o600), f"boot/vmlinuz-{K}": meta("file", mode=0o600),
           f"boot/System.map-{K}": meta("file", mode=0o600), f"boot/config-{K}": meta("file"),
           "boot/grub": meta("dir"), "boot/grub/grub.cfg": meta("file"), "boot/grub/grubenv": meta("file"),
           "boot/grub/i386-pc": meta("dir"), "boot/grub/i386-pc/core.img": meta("file"),
           "boot/grub/x86_64-efi": meta("dir"), "boot/grub/x86_64-efi/normal.mod": meta("file"),
           "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"), "boot/efi/EFI/AnduinOS": meta("dir"),
           "boot/efi/EFI/AnduinOS/grub.cfg": meta("file"), "boot/efi/EFI/AnduinOS/BOOTX64.CSV": meta("file"),
           "boot/efi/EFI/BOOT": meta("dir"), "boot/efi/EFI/BOOT/grub.cfg": meta("file"),
           **{p: meta("file", mode=0o755) for p in LOADERS}}
    # A disk where the installer didn't write the fallback path.
    NO_FALLBACK = {p: m for p, m in SRC.items() if not p.startswith("boot/efi/EFI/BOOT")}

    judge = Fs.judge

    def changed(self, src, changes):
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def test_the_boot_stage_and_the_kept_loaders(self):
        rc, out = self.changed(self.SRC, {
            f"boot/initrd.img-{self.K}": {"sha256": "cd", "mtime": 2}, "boot": {"mtime": 2},
            "boot/grub/grub.cfg": {"sha256": "cd", "mtime": 2}, "boot/grub/i386-pc/core.img": {"sha256": "cd"},
            "boot/grub/i386-pc": {"mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"2: boot/initrd.img-{self.K}, boot/initrd.img-{self.K}", out)
        self.assertIn("AnduinOS's MOK-signed loaders kept: 6 paths held to the source's bytes: AnduinOS/grubx64.efi, AnduinOS/mmx64.efi, AnduinOS/shimx64.efi, BOOT/BOOTX64.EFI, BOOT/grubx64.efi, BOOT/mmx64.efi", out)

    def test_the_mok_signed_loaders_must_be_the_sources(self):
        """grub-install --target=x86_64-efi (an unsigned GRUB), or shim from
        another package, on any of the six: no ESP rule excuses it here."""
        for p in self.LOADERS:
            rc, out = self.changed(self.SRC, {p: {"sha256": "cd", "mtime": 2}})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF content: 1: {p}", out)
            self.assertIn(f"DIFF mtime: 1: {p}", out)
            self.assertIn(" 0 from the boot stage", out)

    def test_a_missing_or_extra_loader_counts(self):
        a = copy.deepcopy(self.SRC)
        del a["boot/efi/EFI/BOOT/mmx64.efi"]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 1: boot/efi/EFI/BOOT/mmx64.efi", out)
        a = copy.deepcopy(self.NO_FALLBACK)
        a["boot/efi/EFI/BOOT/BOOTX64.EFI"] = meta("file")
        rc, out = self.judge(self.NO_FALLBACK, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF extra: 1: boot/efi/EFI/BOOT/BOOTX64.EFI", out)

    def test_the_esp_dirs_and_stub_are_the_sources_too(self):
        """EFI/AnduinOS's grub.cfg stub, BOOTX64.CSV and the directories:
        load writes none of them, but for the stub's prefix with --reformat."""
        rc, out = self.changed(self.SRC, {"boot/efi/EFI/AnduinOS/grub.cfg": {"sha256": "cd"}, "boot/efi/EFI/AnduinOS": {"mtime": 2},
                                          "boot/efi/EFI/BOOT/grub.cfg": {"mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: boot/efi/EFI/AnduinOS/grub.cfg", out)
        self.assertIn("DIFF mtime: 1: boot/efi/EFI/BOOT/grub.cfg", out)
        self.assertIn("DIFF mtime (dirs): 1: boot/efi/EFI/AnduinOS", out)

    def test_the_fallback_copies_are_held_where_the_source_has_them(self):
        rc, out = self.changed(self.NO_FALLBACK, {f"boot/initrd.img-{self.K}": {"sha256": "cd"}})
        self.assertEqual(rc, 0, out)
        self.assertIn("AnduinOS's MOK-signed loaders kept: 3 paths", out)

    def test_efi_anduinos_loaders_must_be_in_the_sources_record(self):
        """shim there but not GRUB or MokManager: the check would have
        nothing to hold them to."""
        src = {p: m for p, m in self.SRC.items() if p not in ("boot/efi/EFI/AnduinOS/grubx64.efi", "boot/efi/EFI/AnduinOS/mmx64.efi")}
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF not in the source's record (AnduinOS's MOK-signed loaders): 2: boot/efi/EFI/AnduinOS/grubx64.efi, boot/efi/EFI/AnduinOS/mmx64.efi", out)

    def test_dracuts_initrd_mode_and_the_kernels_still_count(self):
        """The rebuilt initrd stays 0600 as on the source: a mode change of
        it, the kernel or System.map is the restore's."""
        rc, out = self.changed(self.SRC, {f"boot/initrd.img-{self.K}": {"mode": 0o644}, f"boot/vmlinuz-{self.K}": {"mode": 0o644},
                                          f"boot/System.map-{self.K}": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF mode: 2: boot/initrd.img-{self.K}, boot/vmlinuz-{self.K}", out)
        self.assertIn(f"DIFF content: 1: boot/System.map-{self.K}", out)

    def test_dracuts_console_setup_temp_file(self):
        """a5-1: the source's dracut left console-setup's tmpkbd.XXXXXX;
        the boot stage's dracut remade the directory without it.  Other
        files there still have to come back."""
        d = "var/lib/dracut/console-setup-dir/etc/console-setup"
        src = dict(self.SRC, **{d: meta("dir"), f"{d}/tmpkbd.Ggc8Lu": meta("file"), f"{d}/cached_UTF-8_del.kmap": meta("file")})
        a = copy.deepcopy(src)
        del a[f"{d}/tmpkbd.Ggc8Lu"]
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"leaves its temporary tmpkbd.XXXXXX behind, and its run in the boot stage remakes the directory): 1: {d}/tmpkbd.Ggc8Lu", out)
        del a[f"{d}/cached_UTF-8_del.kmap"]
        a[f"{d}/tmpkbd.Q1w2E3"] = meta("file")
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {d}/cached_UTF-8_del.kmap", out)
        self.assertNotIn("DIFF extra", out)

    def test_other_systems_esp_rules_are_unchanged(self):
        """No AnduinOS shim on the source (Ubuntu's EFI/ubuntu, or a lower-case
        anduinos directory): grub-install may rewrite EFI/BOOT as before."""
        for d in ("ubuntu", "anduinos"):
            src = {"boot/efi/EFI": meta("dir"), "boot/efi/EFI/BOOT": meta("dir"), "boot/efi/EFI/BOOT/BOOTX64.EFI": meta("file"),
                   f"boot/efi/EFI/{d}": meta("dir"), f"boot/efi/EFI/{d}/shimx64.efi": meta("file"), f"boot/efi/EFI/{d}/grubx64.efi": meta("file"), **GRUB_EFI,
                   "usr/lib/shim/shimx64.efi.signed": meta("file", sha256="cd")}
            a = copy.deepcopy(src)
            for p in a:
                if p.startswith("boot/"):
                    a[p].update(sha256="cd", mtime=2)
            rc, out = self.judge(src, a)
            self.assertEqual(rc, 0, f"{d}: {out}")
            self.assertNotIn("AnduinOS", out)


class FsOpensuseShim(unittest.TestCase):
    """judge.py fs over what load's boot stage does on openSUSE Leap 16 (L5,
    docs/design/leap16.md): dracut rebuilds /boot/initrd-K, grub2-mkconfig
    remakes /boot/grub2/grub.cfg, setfiles relabels /boot, and the ESP is
    kept: every file of EFI/opensuse and EFI/boot must be the source's;
    EFI/opensuse/grub.cfg, the stub that finds /boot/grub2, changes only
    with --reformat."""

    STUB = "boot/efi/EFI/opensuse/grub.cfg"

    K = "6.12.0-160100.9-default"
    LOADERS = ["boot/efi/EFI/opensuse/shim.efi", "boot/efi/EFI/opensuse/grub.efi", "boot/efi/EFI/opensuse/grubx64.efi",
               "boot/efi/EFI/opensuse/MokManager.efi", "boot/efi/EFI/opensuse/grub.cfg", "boot/efi/EFI/opensuse/boot.csv",
               "boot/efi/EFI/boot/bootx64.efi", "boot/efi/EFI/boot/fallback.efi", "boot/efi/EFI/boot/MokManager.efi"]
    SRC = {"boot": meta("dir"), f"boot/initrd-{K}": meta("file", mode=0o600), f"boot/vmlinuz-{K}": meta("file"),
           f"boot/System.map-{K}": meta("file"), "boot/grub2": meta("dir"), "boot/grub2/grub.cfg": meta("file", mode=0o600),
           "boot/grub2/grubenv": meta("file"), "boot/grub2/x86_64-efi": meta("dir"), "boot/grub2/x86_64-efi/normal.mod": meta("file"),
           "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"), "boot/efi/EFI/opensuse": meta("dir"), "boot/efi/EFI/boot": meta("dir"),
           "var/lib/dracut": meta("dir"),
           **{p: meta("file", xattrs={}) for p in LOADERS}}

    judge = Fs.judge

    def changed(self, src, changes):
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def test_the_boot_stage_and_the_kept_esp(self):
        rc, out = self.changed(self.SRC, {
            f"boot/initrd-{self.K}": {"sha256": "cd", "mtime": 2}, "boot": {"mtime": 2},
            "boot/grub2/grub.cfg": {"sha256": "cd", "mtime": 2}, "boot/grub2": {"mtime": 2},
            "boot/grub2/grubenv": {"xattrs": label("system_u:object_r:boot_t:s0")}, "var/lib/dracut": {"mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("openSUSE's shim and signed GRUB kept: 8 paths of EFI/opensuse and EFI/boot held to the source's bytes: "
                      "boot/MokManager.efi, boot/bootx64.efi, boot/fallback.efi, opensuse/MokManager.efi", out)

    def test_every_esp_file_must_be_the_sources(self):
        """grub2-install or shim-install (an unsigned or another GRUB, a
        new MokManager or fallback) on any of them: no ESP rule excuses it
        here."""
        for p in self.LOADERS:
            if p == self.STUB:
                continue
            rc, out = self.changed(self.SRC, {p: {"sha256": "cd", "mtime": 2}})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF content: 1: {p}", out)
            self.assertIn(" 0 from the boot stage", out)

    def test_the_stub_is_the_sources_too(self):
        """Load's grub2-mkconfig doesn't write it (every kept Leap 16 run has
        the source's); a stub gone is a difference."""
        rc, out = self.changed(self.SRC, {self.STUB: {"sha256": "cd", "mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.STUB}", out)
        a = copy.deepcopy(self.SRC)
        del a[self.STUB]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {self.STUB}", out)

    def test_a_missing_or_extra_esp_file_counts(self):
        a = copy.deepcopy(self.SRC)
        del a["boot/efi/EFI/boot/fallback.efi"]
        a["boot/efi/EFI/opensuse/shimx64.efi"] = meta("file", xattrs={})
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 1: boot/efi/EFI/boot/fallback.efi", out)
        self.assertIn("DIFF extra: 1: boot/efi/EFI/opensuse/shimx64.efi", out)

    def test_the_signed_loaders_must_be_in_the_sources_record(self):
        src = {p: m for p, m in self.SRC.items() if p not in ("boot/efi/EFI/opensuse/MokManager.efi", "boot/efi/EFI/boot/bootx64.efi")}
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF not in the source's record (openSUSE's shim and signed GRUB): 2: "
                      "boot/efi/EFI/opensuse/MokManager.efi, boot/efi/EFI/boot/bootx64.efi", out)

    def test_the_esp_dirs_are_the_sources_too(self):
        rc, out = self.changed(self.SRC, {"boot/efi/EFI/opensuse": {"mtime": 2}, "boot/efi/EFI": {"mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF mtime (dirs): 2: boot/efi/EFI, boot/efi/EFI/opensuse", out)

    SLOT = ".snapshots/7/snapshot"
    WRITTEN = {f"boot/initrd-{K}": {"sha256": "cd", "mtime": 2}, "boot/grub2/grub.cfg": {"sha256": "cd", "mtime": 2},
               "boot/grub2": {"mtime": 2}}

    def with_slot(self, snapshot=None):
        """SRC with the booted root met again at SLOT (its own walk of
        /.snapshots: the default subvolume is snapper's slot 7), each path
        there the live one's record; SNAPSHOT: a read-only snapshot's
        copies too, of an older root (its grubenv not the live one's)."""
        src = copy.deepcopy(self.SRC)
        for slot in (self.SLOT,) + ((snapshot,) if snapshot else ()):
            src.update({f"{slot}/{p}": copy.deepcopy(m) for p, m in self.SRC.items() if p.startswith("boot/") and not p.startswith("boot/efi/")})
        if snapshot:
            src[f"{snapshot}/boot/grub2/grubenv"]["sha256"] = "00"
        return src

    def test_the_booted_root_again_in_its_snapper_slot(self):
        """Leap 16's / is .snapshots/7/snapshot, and the walk meets its
        /boot again there (no mount point: /boot is in the root
        subvolume): what the boot stage wrote shows under the slot too,
        excused as its live path is (t2h-20261118T2037-e7d1, cage)."""
        src = self.with_slot()
        rc, out = self.changed(src, {**self.WRITTEN, **{f"{self.SLOT}/{p}": kw for p, kw in self.WRITTEN.items()}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"boot stage (the booted root again at {self.SLOT}, its snapper slot (the same subvolume as /): the boot stage "
                      f"rebuilds every initramfs (Alpine's have no .img; openSUSE's are initrd-VERSION)): 2: {self.SLOT}/boot/initrd-{self.K}", out)
        self.assertIn(f"its snapper slot (the same subvolume as /): grub-install and update-grub rewrite /boot/grub (Fedora's /boot/grub2)): 3: "
                      f"{self.SLOT}/boot/grub2", out)

    def test_a_label_gained_counts_in_the_slot_too(self):
        for live in ("boot/grub2/grub.cfg", "etc/kernel/entry-token"):
            src = self.with_slot()
            both = (live, f"{self.SLOT}/{live}")
            for p in both:
                src[p] = meta("file", xattrs={})
            rc, out = self.changed(src, {p: {"xattrs": label("system_u:object_r:boot_t:s0")} for p in both})
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF selinux: 2: {both[1]}, {live}", out)
            # A label that changed is excused at both, as before.
            for p in both:
                src[p] = meta("file", xattrs=label("unconfined_u:object_r:boot_t:s0"))
            rc, out = self.changed(src, {p: {"xattrs": label("system_u:object_r:boot_t:s0")} for p in both})
            self.assertEqual(rc, 0, out)

    def test_a_snapshot_of_the_root_is_held_to_the_sources(self):
        """A read-only snapshot is another subvolume: the boot stage writes
        nothing there, so a changed initrd or grub.cfg in one is the
        restore's fault, even one with the live tree's new bytes, and so is
        a slot path that isn't the live one's file in the restored record
        (or one that changed where the live path didn't)."""
        snap = ".snapshots/6/snapshot"
        src = self.with_slot(snap)
        changes = {**self.WRITTEN, **{f"{self.SLOT}/{p}": kw for p, kw in self.WRITTEN.items()}}
        rc, out = self.changed(src, {**changes, f"{snap}/boot/initrd-{self.K}": {"sha256": "cd", "mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {snap}/boot/initrd-{self.K}", out)
        # (Then the slot is no alias of the root, and nothing in it is excused.)
        rc, out = self.changed(src, {**changes, f"{self.SLOT}/boot/grub2/grub.cfg": {"sha256": "ef", "mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 2: {self.SLOT}/boot/grub2/grub.cfg, {self.SLOT}/boot/initrd-{self.K}", out)
        rc, out = self.changed(src, {f"{self.SLOT}/boot/grub2/grub.cfg": {"sha256": "cd", "mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.SLOT}/boot/grub2/grub.cfg", out)

    def test_the_kernel_still_counts(self):
        rc, out = self.changed(self.SRC, {f"boot/vmlinuz-{self.K}": {"sha256": "cd"}, f"boot/initrd-{self.K}": {"mode": 0o644}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: boot/vmlinuz-{self.K}", out)
        self.assertIn(f"DIFF mode: 1: boot/initrd-{self.K}", out)

    def test_other_systems_get_none_of_it(self):
        """No openSUSE shim at EFI/opensuse (Fedora's EFI/fedora, whose ESP
        load keeps too, or MicroOS's transactional source, with TU_STAGE)."""
        src = {"boot/efi/EFI": meta("dir"), "boot/efi/EFI/BOOT": meta("dir"), "boot/efi/EFI/BOOT/BOOTX64.EFI": meta("file"),
               "boot/efi/EFI/fedora": meta("dir"), "boot/efi/EFI/fedora/shimx64.efi": meta("file"),
               "boot/efi/EFI/fedora/grubx64.efi": meta("file")}
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("openSUSE", out)
        tu = dict(self.SRC, **{"usr": meta("dir"), "usr/sbin": meta("dir"), "usr/sbin/tukit": meta("file")})
        rc, out = self.judge(tu, copy.deepcopy(tu))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("openSUSE", out)


class FsMageia(unittest.TestCase):
    """judge.py fs over what load's boot stage does on Mageia 10 (F6,
    docs/design/mageia.md): grub2-install writes EFI/mageia/grubx64.efi in
    the ESP at /boot/EFI and all of /boot/grub2 but grubenv, dracut
    /boot/initrd-K.img, grub2-mkconfig grub.cfg; a fallback loader that was
    a copy of GRUB is renewed with it.  The rest is the source's."""

    K = "6.18.58-desktop-1.mga10"
    ESP = "boot/EFI/EFI"
    GRUB = f"{ESP}/mageia/grubx64.efi"
    BOOTX = f"{ESP}/BOOT/BOOTX64.EFI"
    ENV = "boot/grub2/grubenv"
    SRC = {"etc": meta("dir"), "etc/mageia-release": meta("file"), "etc/dracut.conf.d/51-mageia-resume.conf": meta("file"),
           "boot": meta("dir"), f"boot/vmlinuz-{K}": meta("file"), f"boot/initrd-{K}.img": meta("file", mode=0o600),
           "boot/vmlinuz": meta("symlink", target=f"vmlinuz-{K}"), "boot/initrd.img": meta("symlink", target=f"initrd-{K}.img"),
           "boot/vmlinuz-desktop": meta("symlink", target=f"vmlinuz-{K}"), "boot/efi": meta("symlink", target="EFI"),
           "boot/grub2": meta("dir"), "boot/grub2/grub.cfg": meta("file"), ENV: meta("file", size=1024), "boot/grub2/install.sh": meta("file"),
           "boot/grub2/x86_64-efi": meta("dir"), "boot/grub2/x86_64-efi/normal.mod": meta("file"), "boot/grub2/fonts": meta("dir"),
           "boot/grub2/fonts/unicode.pf2": meta("file"),
           "usr/lib/grub/x86_64-efi/normal.mod": meta("file", sha256="cd"), "usr/share/grub/unicode.pf2": meta("file", sha256="cd"),
           "boot/EFI": meta("dir"), ESP: meta("dir"), f"{ESP}/mageia": meta("dir"), GRUB: meta("file", sha256="g1", size=163840),
           f"{ESP}/BOOT": meta("dir"), "var/log": meta("dir")}
    COPY = {**SRC, BOOTX: meta("file", sha256="g1", size=163840)}
    NEW = {"sha256": "g2", "size": 163841, "mtime": 2}

    judge = Fs.judge
    changed = FsOpensuseShim.changed

    def spec(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location("judge_under_test", JUDGE)
        judge = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(judge)
        return judge

    def test_the_boot_stage_passes(self):
        a = copy.deepcopy(self.SRC)
        for p in (f"boot/initrd-{self.K}.img", "boot/grub2/grub.cfg", "boot/grub2/x86_64-efi/normal.mod", "boot/grub2/fonts/unicode.pf2"):
            a[p].update(sha256="cd", mtime=2)
        a[self.GRUB].update(self.NEW)
        for p in ("boot", "boot/grub2", "boot/grub2/x86_64-efi", self.ESP, f"{self.ESP}/mageia", "var/log"):
            a[p]["mtime"] = 2
        a["boot/grub2/x86_64-efi/core.efi"] = meta("file")
        a["var/log/bko-holt"] = meta("dir")
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"boot stage (grub2-install writes GRUB in the ESP at /boot/EFI (Mageia)): 2: {self.GRUB}, {self.GRUB}", out)
        self.assertIn(f"boot stage (grub2-install writes EFI/mageia in the ESP at /boot/EFI (Mageia)): 2: {self.ESP}, {self.ESP}/mageia", out)
        self.assertIn("Mageia kept: 2 paths of the ESP at /boot/EFI and boot/grub2/grubenv held to the source's bytes; 0 fallback copies", out)

    def test_grubs_mode_still_counts_and_it_must_come_back(self):
        rc, out = self.changed(self.SRC, {self.GRUB: {**self.NEW, "mode": 0o600}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF mode: 1: {self.GRUB}", out)
        a = copy.deepcopy(self.SRC)
        del a[self.GRUB]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {self.GRUB}", out)

    def test_grubenv_is_held_by_its_bytes(self):
        rc, out = self.changed(self.SRC, {self.ENV: {"sha256": "cd", "mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.ENV}", out)
        self.assertNotIn("DIFF mtime", out)
        rc, out = self.changed(self.SRC, {self.ENV: {"mtime": 2}})
        self.assertEqual(rc, 0, out)
        a = copy.deepcopy(self.SRC)
        del a[self.ENV]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {self.ENV}", out)
        rc, out = self.judge(a, self.SRC)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF extra: 1: {self.ENV}", out)

    def test_grubenv_of_others_counts_too(self):
        src = {p: m for p, m in self.SRC.items() if p.startswith("boot/grub2")}
        rc, out = self.changed(src, {self.ENV: {"sha256": "cd", "mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.ENV}", out)
        self.assertNotIn("DIFF mtime", out)
        self.assertNotIn("Mageia", out)

    def test_the_fallback_copy_is_renewed_with_grub(self):
        rc, out = self.changed(self.COPY, {self.GRUB: self.NEW, self.BOOTX: self.NEW})
        self.assertEqual(rc, 0, out)
        self.assertIn(f"after grub2-install in the ESP at /boot/EFI (Mageia)): 2: {self.BOOTX}, {self.BOOTX}", out)
        self.assertIn("1 fallback copies of GRUB with the restored grubx64.efi's", out)

    def test_the_fallback_copy_by_any_case(self):
        low = f"{self.ESP}/boot/bootx64.efi"
        src = {**self.SRC, low: meta("file", sha256="g1", size=163840)}
        rc, out = self.changed(src, {self.GRUB: self.NEW, low: self.NEW})
        self.assertEqual(rc, 0, out)

    def test_a_fallback_copy_that_isnt_the_restored_grub(self):
        """Other bytes, and the old GRUB left there (its prefix names the old partition)."""
        for new in ({"sha256": "zz", "mtime": 2}, {}):
            rc, out = self.changed(self.COPY, {self.GRUB: self.NEW, self.BOOTX: new})
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF not the restored grubx64.efi's bytes (Mageia's fallback loader, a copy of it on the source): 1: {self.BOOTX}", out)
        a = copy.deepcopy(self.COPY)
        del a[self.BOOTX]
        rc, out = self.judge(self.COPY, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {self.BOOTX}", out)

    def test_a_fallback_that_wasnt_a_copy_is_the_sources(self):
        """Another system's loader there: not even GRUB's own bytes may replace it."""
        src = {**self.SRC, self.BOOTX: meta("file", sha256="other", size=9)}
        rc, out = self.changed(src, {self.GRUB: self.NEW})
        self.assertEqual(rc, 0, out)
        rc, out = self.changed(src, {self.GRUB: self.NEW, self.BOOTX: self.NEW})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.BOOTX}", out)

    def test_the_rest_of_the_esp_is_the_sources(self):
        extra = (f"{self.ESP}/mageia/grub.cfg", f"{self.ESP}/Microsoft/Boot/bootmgfw.efi", "boot/EFI/startup.nsh")
        src = {**self.SRC, **{p: meta("file") for p in extra}}
        for p in extra:
            rc, out = self.changed(src, {p: {"sha256": "cd", "mtime": 2}})
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF content: 1: {p}", out)
            self.assertIn(" 0 from the boot stage", out)
        for p in extra + (self.BOOTX,):
            rc, out = self.judge(self.SRC, {**copy.deepcopy(self.SRC), p: meta("file")})
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF extra: 1: {p}", out)
        rc, out = self.changed(self.SRC, {f"{self.ESP}/BOOT": {"mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF mtime (dirs): 1: {self.ESP}/BOOT", out)

    def test_the_links_and_the_resume_drop_in_count(self):
        for p in ("boot/vmlinuz", "boot/initrd.img", "boot/vmlinuz-desktop", "boot/efi"):
            rc, out = self.changed(self.SRC, {p: {"target": "elsewhere"}})
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF symlink target: 1: {p}", out)
        rc, out = self.changed(self.SRC, {"etc/dracut.conf.d/51-mageia-resume.conf": {"sha256": "cd"}, f"boot/vmlinuz-{self.K}": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 2: boot/vmlinuz-{self.K}, etc/dracut.conf.d/51-mageia-resume.conf", out)

    def test_grub_must_be_in_the_sources_record(self):
        """The ESP mounted but empty of GRUB, or not in the record at all; a BIOS Mageia has none."""
        bare = {p: m for p, m in self.SRC.items() if not p.startswith("boot/EFI")}
        for src in ({p: m for p, m in self.SRC.items() if p != self.GRUB}, bare):
            rc, out = self.judge(src, copy.deepcopy(src))
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF not in the source's record (Mageia's GRUB on the ESP): 1: {self.GRUB}", out)
        bios = {**bare, "boot/grub2/i386-pc": meta("dir")}
        rc, out = self.judge(bios, copy.deepcopy(bios))
        self.assertEqual(rc, 0, out)

    def test_the_stage_rules_are_mageias_own(self):
        """None of them is in BOOT_STAGE, and no BOOT_STAGE rule reaches the ESP at /boot/EFI."""
        j = self.spec()
        for p in (self.ESP, f"{self.ESP}/mageia", self.GRUB, self.BOOTX):
            for r, kinds, _ in j.BOOT_STAGE:
                self.assertFalse(re.search(r, p) and kinds - {"selinux"}, f"{r} matches {p}")
        for esp in (FsSolus.ESP,):
            for p in esp:
                for r, _, _ in j.MAGEIA_STAGE:
                    self.assertIsNone(re.search(r, p), f"{r} matches {p}")

    def test_other_esps_at_boot_keep_their_rules(self):
        rc, out = self.changed(FsEspAtBoot.SRC, {"boot/EFI/BOOT/BOOTX64.EFI": {"sha256": "cd", "mtime": 2}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("Mageia", out)
        src = {"boot/EFI/EFI": meta("dir"), "boot/EFI/EFI/other": meta("dir"), "boot/EFI/EFI/other/grubx64.efi": meta("file")}
        rc, out = self.changed(src, {"boot/EFI/EFI/other/grubx64.efi": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertNotIn("Mageia", out)


SOLUS_V =("current.7.3.4-373", "lts.6.18.63-322")
SOLUS_CBM = "boot/EFI/com.solus-project"


class FsSolus(unittest.TestCase):
    """judge.py fs over a Solus 4.9 restore (S5, docs/design/solus.md): the
    ESP is /boot itself (out of fstab), and load's boot stage makes only the
    NVRAM entry, so every file of it must be the source's bytes: shim
    (bootloaderx64.efi and EFI/BOOT/BOOTX64.EFI), systemd-boot (grubx64.efi),
    MokManager, the kernels and initrds, loader/ and solus-enroll-me.cer.
    Neither Chimera's boot/EFI rules nor Fedora's boot/loader one excuse
    them."""

    V, CBM = SOLUS_V, SOLUS_CBM
    SRC = {"boot": meta("dir"), "boot/EFI": meta("dir"), SOLUS_CBM: meta("dir"),
           **{f"{SOLUS_CBM}/{f}": meta("file") for f in ("bootloaderx64.efi", "grubx64.efi", "mmx64.efi", "BOOTX64.CSV")},
           **{f"{SOLUS_CBM}/{k}-com.solus-project.{v}": meta("file") for k in ("kernel", "initrd") for v in SOLUS_V},
           "boot/EFI/BOOT": meta("dir"), "boot/EFI/BOOT/BOOTX64.EFI": meta("file"), "boot/EFI/BOOT/fbx64.efi": meta("file"),
           "boot/loader": meta("dir"), "boot/loader/loader.conf": meta("file"), "boot/loader/entries": meta("dir"),
           **{f"boot/loader/entries/Solus-{v.replace('.', '-', 1)}.conf": meta("file") for v in SOLUS_V},
           "boot/solus-enroll-me.cer": meta("file"),
           "usr/lib64/kernel": meta("dir"), **{f"usr/lib64/kernel/com.solus-project.{v}": meta("file") for v in SOLUS_V},
           "var/log": meta("dir")}
    ESP = sorted(p for p in SRC if p.startswith("boot/"))

    judge = Fs.judge

    def changed(self, src, changes):
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def test_an_untouched_esp_passes_and_is_held(self):
        a = copy.deepcopy(self.SRC)
        a["var/log/bko-holt"] = meta("dir")
        a["var/log/bko-holt/load.log"] = meta("file")
        a["var/log"]["mtime"] = 2
        a["boot"]["mtime"] = 2
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"Solus's ESP at /boot kept: {len(self.ESP)} paths of EFI/com.solus-project, EFI/BOOT, loader/ and solus-enroll-me.cer held to the source's bytes", out)

    def test_every_esp_file_must_be_the_sources(self):
        """bootctl install, clr-boot-manager update, a rebuilt initrd or an
        unsigned loader on any of them: no boot-stage rule excuses it."""
        for p in self.ESP:
            if self.SRC[p]["type"] != "file":
                continue
            rc, out = self.changed(self.SRC, {p: {"sha256": "cd", "mtime": 2}})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF content: 1: {p}", out)
            self.assertIn(f"DIFF mtime: 1: {p}", out)
            self.assertIn(" 0 from the boot stage", out)

    def test_the_esp_at_boot_rules_of_others_dont_excuse_it(self):
        """What Chimera's bootctl rules (boot/EFI/BOOT, boot/EFI/systemd,
        boot/loader/random-seed) and Fedora's BLS rule (boot/loader/entries)
        would pass is a DIFF on a Solus ESP."""
        src = dict(self.SRC, **{"boot/loader/random-seed": meta("file")})
        a = copy.deepcopy(src)
        a["boot/EFI/BOOT"]["mtime"] = 2
        a["boot/loader/entries"]["mtime"] = 2
        a["boot/loader/random-seed"].update(sha256="cd")
        a["boot/EFI/systemd"] = meta("dir")
        a["boot/EFI/systemd/systemd-bootx64.efi"] = meta("file")
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF mtime (dirs): 2: boot/EFI/BOOT, boot/loader/entries", out)
        self.assertIn("DIFF content: 1: boot/loader/random-seed", out)
        self.assertIn("DIFF extra: 2: boot/EFI/systemd, boot/EFI/systemd/systemd-bootx64.efi", out)
        self.assertIn(" 0 from the boot stage", out)

    def test_the_esp_rules_of_others_dont_match_boot_EFI(self):
        """The rules for an ESP at /boot/efi or /efi are lower-case efi/:
        none of them reaches a path of an ESP at /boot."""
        import importlib.util
        spec = importlib.util.spec_from_file_location("judge_under_test", JUDGE)
        judge = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(judge)
        lower = [r for r, _, _ in judge.BOOT_STAGE if re.match(r"\^(\(boot/\)\?|boot/)efi", r)]
        for esp in ("efi", "boot/efi"):
            src = {**GRUB_EFI, f"{esp}/EFI/void/grubx64.efi": meta("file"), f"{esp}/EFI/systemd/systemd-bootx64.efi": meta("file")}
            lower += [r for r, _, _ in judge.esp_stage(src)]
        self.assertEqual(len(lower), 14, lower)
        for p in self.ESP:
            for r in lower:
                self.assertIsNone(re.search(r, p), f"{r} matches {p}")
        for p in self.ESP:
            self.assertTrue(p == "boot" or re.search(judge.SOLUS_KEPT, p), p)

    def test_a_missing_esp_file_counts(self):
        a = copy.deepcopy(self.SRC)
        del a["boot/EFI/BOOT/fbx64.efi"], a[f"{self.CBM}/initrd-com.solus-project.{self.V[1]}"]
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 2: boot/EFI/BOOT/fbx64.efi, {self.CBM}/initrd-com.solus-project.{self.V[1]}", out)

    def test_the_source_must_have_its_loaders_and_an_entry(self):
        src = {p: m for p, m in self.SRC.items() if p != f"{self.CBM}/grubx64.efi" and not p.startswith("boot/loader/entries/")}
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF not in the source's record (Solus's ESP at /boot): 2: {self.CBM}/grubx64.efi, boot/loader/entries/Solus-*.conf", out)

    def test_a_source_whose_esp_wasnt_mounted(self):
        """vm-mount put no ESP at /boot (or the backup's tree lacks it): a
        Solus kernel in /usr/lib64/kernel still marks the source, and every
        ESP file it should have is missing from its record."""
        src = {p: m for p, m in self.SRC.items() if not p.startswith("boot/")}
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF not in the source's record (Solus's ESP at /boot): 9: boot/EFI/com.solus-project/bootloaderx64.efi", out)

    def test_the_kernels_in_usr_still_count(self):
        rc, out = self.changed(self.SRC, {f"usr/lib64/kernel/com.solus-project.{self.V[0]}": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: usr/lib64/kernel/com.solus-project.{self.V[0]}", out)

    def test_other_esps_at_boot_keep_their_rules(self):
        """No Solus shim nor kernel (Chimera's ESP at /boot): bootctl install
        may still rewrite EFI/BOOT and the random seed."""
        rc, out = self.changed(FsEspAtBoot.SRC, {"boot/EFI/BOOT/BOOTX64.EFI": {"sha256": "cd", "mtime": 2}, "boot/loader/random-seed": {"sha256": "cd"}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("Solus", out)


KDE_V1, KDE_V2 = "202601010254", "202601020254"
ESP_ = "@system/boot"


class FsKdeLinux(unittest.TestCase):
    """judge.py fs --kdelinux over a KDE Linux restore (K7, docs/design/
    kde-linux.md): the records are of the btrfs top level (@system, the
    ESP at @system/boot, etc.mstack.v, the images), judged by the paths a
    system root has.  Every loader, UKI, addon, image, /etc layer and
    @system/etc must be the source's bytes; a UKI's counter rename and a
    boot's own churn are allowed."""

    @staticmethod
    def tree():
        t = {"@system": meta("dir"), ESP_: meta("dir"), f"{ESP_}/EFI": meta("dir"), f"{ESP_}/EFI/BOOT": meta("dir"),
             f"{ESP_}/EFI/BOOT/BOOTX64.EFI": meta("file"), f"{ESP_}/EFI/systemd": meta("dir"),
             f"{ESP_}/EFI/systemd/systemd-bootx64.efi": meta("file"), f"{ESP_}/EFI/Linux": meta("dir"),
             f"{ESP_}/loader": meta("dir"), f"{ESP_}/loader/loader.conf": meta("file"), f"{ESP_}/loader/random-seed": meta("file"),
             f"{ESP_}/loader/addons": meta("dir"), f"{ESP_}/loader/addons/bko-console.addon.efi": meta("file"),
             f"{ESP_}/EFI/Linux/kde-linux_{KDE_V1}.efi": meta("file"),
             f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+3.efi": meta("file"),
             f"{ESP_}/EFI/Linux/kde-linux_{KDE_V1}.efi.extra.d": meta("dir"),
             f"{ESP_}/EFI/Linux/kde-linux_{KDE_V1}.efi.extra.d/bko.addon.efi": meta("file"),
             "@system/etc": meta("dir"), "@system/etc/machine-id": meta("file", mode=0o444),
             "@system/.etc.1767225600": meta("dir"), "@system/.etc.1767225600/hostname": meta("file"),
             "@system/usr": meta("dir"), "@system/var": meta("dir"), "@system/var/log": meta("dir"),
             "@system/var/lib": meta("dir"), "@system/var/lib/systemd": meta("dir"), "@system/var/lib/systemd/random-seed": meta("file"),
             "@system/home": meta("dir"), "@system/home/tester": meta("dir"), "@system/home/tester/f": meta("file"),
             "etc.mstack.v": meta("dir"), f"etc.mstack.v/origin-for_{KDE_V2}.os-release": meta("file"),
             f"kde-linux_{KDE_V1}.erofs": meta("file"), f"kde-linux_{KDE_V2}.erofs": meta("file"), f"kde-linux_{KDE_V2}.erofs.caibx": meta("file")}
        for v in (KDE_V1, KDE_V2):
            m = f"etc.mstack.v/etc_{v}.mstack"
            t.update({m: meta("dir"), f"{m}/layer@0": meta("symlink", target="/sysusr/usr/share/factory/etc"), f"{m}/rw": meta("dir"),
                      f"{m}/rw/work": meta("dir"), f"{m}/rw/data": meta("dir"), f"{m}/rw/data/hostname": meta("file"),
                      f"{m}/rw/data/ssh": meta("dir"), f"{m}/rw/data/ssh/ssh_host_key": meta("file", mode=0o600)})
        return t

    def judge(self, before, after, version=KDE_V2, extra=()):
        with tempfile.TemporaryDirectory() as tmp:
            s, t = os.path.join(tmp, "src-meta.json"), os.path.join(tmp, "dst-meta.json")
            for path, d in ((s, before), (t, after)):
                with open(path, "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "fs", FSMETA, s, t, "--kdelinux", version, *extra], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def changed(self, changes, src=None, **kw):
        src = src or self.tree()
        a = copy.deepcopy(src)
        for p, c in changes.items():
            a[p].update(c)
        return self.judge(src, a, **kw)

    @staticmethod
    def judge_mod():
        import importlib.util
        spec = importlib.util.spec_from_file_location("judge_under_test", JUDGE)
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
        return m

    def test_the_mapping(self):
        k = self.judge_mod().kdelinux_path
        m = f"etc.mstack.v/etc_{KDE_V2}.mstack"
        for p, want in [(f"{m}/rw/data", "etc"), (f"{m}/rw/data/ssh/ssh_host_key", "etc/ssh/ssh_host_key"),
                        (f"etc.mstack.v/etc_{KDE_V1}.mstack/rw/data/hostname", f"etc.mstack.v/etc_{KDE_V1}.mstack/rw/data/hostname"),
                        (f"{m}/rw/work", f"{m}/rw/work"), (f"{m}/layer@0", f"{m}/layer@0"),
                        (f"etc.mstack.v/origin-for_{KDE_V2}.os-release", f"etc.mstack.v/origin-for_{KDE_V2}.os-release"),
                        ("@system/boot", "boot"), ("@system/boot/EFI/BOOT/BOOTX64.EFI", "boot/EFI/BOOT/BOOTX64.EFI"),
                        ("@system/boot/loader/loader.conf", "boot/loader/loader.conf"),
                        ("@system/usr", "usr"), ("@system/var/log/journal/ab/system.journal", "var/log/journal/ab/system.journal"),
                        ("@system/home/tester/.snapshots/1/snapshot/f", "home/tester/.snapshots/1/snapshot/f"),
                        ("@system/etc", "@system/etc"), ("@system/etc/machine-id", "@system/etc/machine-id"),
                        ("@system/.etc.1767225600", "@system/.etc.1767225600"), ("@system/.etc.1767225600/x", "@system/.etc.1767225600/x"),
                        ("@system/etcetera", "etcetera"), ("@system", "@system"), (".", "."),
                        (f"kde-linux_{KDE_V2}.erofs", f"kde-linux_{KDE_V2}.erofs"), (f"kde-linux_{KDE_V2}.erofs.caibx", f"kde-linux_{KDE_V2}.erofs.caibx"),
                        (f"@system/boot/EFI/Linux/kde-linux_{KDE_V2}+3.efi", f"boot/EFI/Linux/kde-linux_{KDE_V2}.efi"),
                        (f"@system/boot/EFI/Linux/kde-linux_{KDE_V2}+2-0.efi", f"boot/EFI/Linux/kde-linux_{KDE_V2}.efi"),
                        (f"@system/boot/EFI/Linux/kde-linux_{KDE_V2}.efi", f"boot/EFI/Linux/kde-linux_{KDE_V2}.efi"),
                        (f"@system/boot/EFI/Linux/kde-linux_{KDE_V2}+1-2.efi.extra.d/a.addon.efi", f"boot/EFI/Linux/kde-linux_{KDE_V2}.efi.extra.d/a.addon.efi"),
                        ("@system/boot/loader/addons/x+1.addon.efi", "boot/loader/addons/x+1.addon.efi")]:
            self.assertEqual(k(p, KDE_V2), want, p)
        self.assertEqual(k(f"@system/boot/EFI/Linux/kde-linux_{KDE_V2}+3.efi", KDE_V2, strip=False), f"boot/EFI/Linux/kde-linux_{KDE_V2}+3.efi")
        # The other version's layer is the booted one when V1 boots.
        self.assertEqual(k(f"etc.mstack.v/etc_{KDE_V1}.mstack/rw/data/hostname", KDE_V1), "etc/hostname")

    def test_the_record_keeps_colliding_counters_and_maps_links(self):
        j = self.judge_mod()
        rec = {f"@system/boot/EFI/Linux/kde-linux_{KDE_V2}.efi.extra.d": meta("dir"),
               f"@system/boot/EFI/Linux/kde-linux_{KDE_V2}+2-0.efi.extra.d": meta("dir"),
               f"@system/boot/EFI/Linux/kde-linux_{KDE_V1}+3.efi": meta("file", links=["@system/home/a", f"@system/boot/EFI/Linux/kde-linux_{KDE_V1}+3.efi"]),
               "@system/home/a": meta("file", links=["@system/home/a", f"@system/boot/EFI/Linux/kde-linux_{KDE_V1}+3.efi"])}
        out = j.kdelinux_record(rec, KDE_V2)
        self.assertEqual(sorted(out), sorted([f"boot/EFI/Linux/kde-linux_{KDE_V2}.efi.extra.d", f"boot/EFI/Linux/kde-linux_{KDE_V2}+2-0.efi.extra.d",
                                              f"boot/EFI/Linux/kde-linux_{KDE_V1}.efi", "home/a"]))
        self.assertEqual(out["home/a"]["links"], [f"boot/EFI/Linux/kde-linux_{KDE_V1}.efi", "home/a"])
        self.assertEqual(rec["@system/home/a"]["links"][0], "@system/home/a")   # (the input isn't changed)

    def test_an_untouched_tree_passes_and_is_held(self):
        rc, out = self.judge(self.tree(), self.tree())
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertRegex(out, r"kdelinux kept: \d+ paths")
        held = int(re.search(r"kdelinux kept: (\d+) paths", out)[1])
        j = self.judge_mod()
        want = sum(1 for p in j.kdelinux_record(self.tree(), KDE_V2) if re.search(j.KDELINUX_KEPT, p))
        self.assertEqual(held, want)
        self.assertGreater(held, 20)
        self.assertIn("0 differences", out)

    def test_newest_is_the_version_with_an_image_and_a_layer(self):
        rc, out = self.judge(self.tree(), self.tree(), version="newest")
        self.assertEqual(rc, 0, out)
        self.assertIn(f"the booted {KDE_V2} as etc/", out)

    def test_each_kept_class_holds_to_a_changed_byte(self):
        m1, m2 = (f"etc.mstack.v/etc_{v}.mstack/rw/data" for v in (KDE_V1, KDE_V2))
        for p, shown in [(f"{ESP_}/EFI/BOOT/BOOTX64.EFI", "boot/EFI/BOOT/BOOTX64.EFI"),
                         (f"{ESP_}/EFI/systemd/systemd-bootx64.efi", "boot/EFI/systemd/systemd-bootx64.efi"),
                         (f"{ESP_}/loader/loader.conf", "boot/loader/loader.conf"),
                         (f"{ESP_}/loader/addons/bko-console.addon.efi", "boot/loader/addons/bko-console.addon.efi"),
                         (f"{ESP_}/EFI/Linux/kde-linux_{KDE_V1}.efi", f"boot/EFI/Linux/kde-linux_{KDE_V1}.efi"),
                         (f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+3.efi", f"boot/EFI/Linux/kde-linux_{KDE_V2}.efi"),
                         (f"{ESP_}/EFI/Linux/kde-linux_{KDE_V1}.efi.extra.d/bko.addon.efi", f"boot/EFI/Linux/kde-linux_{KDE_V1}.efi.extra.d/bko.addon.efi"),
                         (f"kde-linux_{KDE_V1}.erofs", f"kde-linux_{KDE_V1}.erofs"),
                         (f"kde-linux_{KDE_V2}.erofs", f"kde-linux_{KDE_V2}.erofs"),
                         (f"kde-linux_{KDE_V2}.erofs.caibx", f"kde-linux_{KDE_V2}.erofs.caibx"),
                         (f"{m1}/hostname", f"{m1}/hostname"), (f"{m1}/ssh/ssh_host_key", f"{m1}/ssh/ssh_host_key"),
                         (f"{m2}/hostname", "etc/hostname"), (f"{m2}/ssh/ssh_host_key", "etc/ssh/ssh_host_key"),
                         (f"etc.mstack.v/origin-for_{KDE_V2}.os-release", f"etc.mstack.v/origin-for_{KDE_V2}.os-release"),
                         ("@system/etc/machine-id", "@system/etc/machine-id"),
                         ("@system/.etc.1767225600/hostname", "@system/.etc.1767225600/hostname")]:
            for c, kind in (({"sha256": "cd"}, "content"), ({"mtime": 2}, "mtime"), ({"mode": 0o640}, "mode")):
                rc, out = self.changed({p: c})
                self.assertEqual(rc, 1, f"{p} {c}: {out}")
                self.assertIn(f"DIFF {kind}: 1: {shown}", out)
                self.assertIn(" 0 from the boot stage", out)

    def test_the_marker_and_data_dirs_still_count(self):
        rc, out = self.changed({"@system/etc": {"mtime": 2}, f"etc.mstack.v/etc_{KDE_V2}.mstack/rw/data": {"mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF mtime (dirs): 2: @system/etc, etc", out)

    def test_a_uki_counter_rename_passes(self):
        """+3 to +2-1, +2-1 to +1-2, and the counter gone at a blessed boot:
        the names change, the bytes don't."""
        for new in ("+2-1", "+1-2", "+0-3", ""):
            a = self.tree()
            old = f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+3.efi"
            a[f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}{new}.efi"] = a.pop(old)
            a[f"{ESP_}/EFI/Linux"] = dict(a[f"{ESP_}/EFI/Linux"], mtime=2)
            rc, out = self.judge(self.tree(), a)
            self.assertEqual(rc, 0, f"{new}: {out}")
            self.assertIn("0 differences, 1 from the boot stage", out)
        # An addon directory renamed with its UKI, and the other way.
        a = self.tree()
        for p in [p for p in a if p.startswith(f"{ESP_}/EFI/Linux/kde-linux_{KDE_V1}.efi")]:
            a[p.replace(f"{KDE_V1}.efi", f"{KDE_V1}+2-0.efi")] = a.pop(p)
        rc, out = self.judge(self.tree(), a)
        self.assertEqual(rc, 0, out)

    def test_a_uki_byte_flip_fails_with_or_without_the_rename(self):
        src = self.tree()
        a = copy.deepcopy(src)
        a[f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+2-1.efi"] = dict(a.pop(f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+3.efi"), sha256="cd")
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: boot/EFI/Linux/kde-linux_{KDE_V2}.efi", out)
        self.assertIn(" 0 from the boot stage", out)

    def test_a_uki_or_addon_lost_or_added_fails(self):
        a = self.tree()
        del a[f"{ESP_}/EFI/Linux/kde-linux_{KDE_V1}.efi"], a[f"{ESP_}/EFI/Linux/kde-linux_{KDE_V1}.efi.extra.d/bko.addon.efi"]
        a[f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+3.efi.extra.d"] = meta("dir")
        rc, out = self.judge(self.tree(), a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 2: boot/EFI/Linux/kde-linux_{KDE_V1}.efi, boot/EFI/Linux/kde-linux_{KDE_V1}.efi.extra.d/bko.addon.efi", out)
        self.assertIn(f"DIFF extra: 1: boot/EFI/Linux/kde-linux_{KDE_V2}.efi.extra.d", out)

    def test_what_a_boot_churns_is_allowed(self):
        a = self.tree()
        a[f"{ESP_}/loader/random-seed"].update(sha256="cd", mtime=2)
        a[f"{ESP_}/loader"]["mtime"] = 2
        a["@system/var/lib/systemd/random-seed"].update(sha256="cd", mtime=2)
        a["@system/var/lib/systemd"]["mtime"] = 2
        a["@system/var/log"]["mtime"] = 2
        for p, k in (("@system/var/log/bko-holt", "dir"), ("@system/var/log/bko-holt/load.log", "file"),
                     ("@system/var/log/journal", "dir"), ("@system/var/log/journal/abc", "dir"), ("@system/var/log/journal/abc/system.journal", "file")):
            a[p] = meta(k)
        rc, out = self.judge(self.tree(), a)
        self.assertEqual(rc, 0, out)
        self.assertIn("boot stage (", out)
        # ... and only that: the same churn elsewhere is not.
        a["@system/home/tester/f"]["sha256"] = "cd"
        rc, out = self.judge(self.tree(), a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: home/tester/f", out)

    def test_the_source_must_have_its_loaders_booted_uki_image_and_marker(self):
        src = self.tree()
        for p in (f"{ESP_}/EFI/BOOT/BOOTX64.EFI", f"{ESP_}/loader/loader.conf", "@system/etc/machine-id", f"kde-linux_{KDE_V2}.erofs",
                  f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+3.efi"):
            del src[p]
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF not in the source's record (KDE Linux's loaders, booted version and marker): 5: boot/EFI/BOOT/BOOTX64.EFI", out)

    def test_not_a_kde_linux_tree_or_version_is_refused(self):
        rc, out = self.judge({"etc": meta("dir")}, {"etc": meta("dir")})
        self.assertEqual(rc, 1)
        self.assertIn("--kdelinux is for a KDE Linux btrfs top level", out)
        rc, out = self.judge(self.tree(), self.tree(), version="199901010000")
        self.assertEqual(rc, 1)
        self.assertIn("has no etc.mstack.v/etc_199901010000.mstack/rw/data", out)

    def test_the_booted_version_decides_which_layer_is_etc(self):
        """With V1 booted its layer is etc/ (and judged so); V2's is held under its own name."""
        rc, out = self.changed({f"etc.mstack.v/etc_{KDE_V1}.mstack/rw/data/hostname": {"sha256": "cd"}}, version=KDE_V1)
        self.assertIn("DIFF content: 1: etc/hostname", out)
        rc, out = self.changed({f"etc.mstack.v/etc_{KDE_V2}.mstack/rw/data/hostname": {"sha256": "cd"}}, version=KDE_V1)
        self.assertIn(f"DIFF content: 1: etc.mstack.v/etc_{KDE_V2}.mstack/rw/data/hostname", out)

    def test_other_guests_are_judged_as_before(self):
        """Without --kdelinux the same paths are judged as they are: no mapping,
        no counter rename, no KDE Linux line, and an Omarchy-style EFI/Linux
        rewrite or a Chimera ESP rule still excuses what it did."""
        src = self.tree()
        a = copy.deepcopy(src)
        a[f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+2-1.efi"] = a.pop(f"{ESP_}/EFI/Linux/kde-linux_{KDE_V2}+3.efi")
        rc, out = Fs.judge(self, src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {ESP_}/EFI/Linux/kde-linux_{KDE_V2}+3.efi", out)
        self.assertNotIn("kdelinux", out)
        # A system root with the ESP at /boot, as Omarchy's: its excuse for EFI/Linux holds.
        src = {"boot": meta("dir"), "boot/EFI": meta("dir"), "boot/EFI/Linux": meta("dir"), "boot/EFI/Linux/omarchy.efi": meta("file"),
               "boot/EFI/systemd/systemd-bootx64.efi": meta("file"), "boot/loader": meta("dir"), "boot/loader/random-seed": meta("file")}
        a = copy.deepcopy(src)
        a["boot/EFI/Linux/omarchy.efi"].update(sha256="cd", mtime=2)
        a["boot/loader/random-seed"].update(sha256="cd")
        rc, out = Fs.judge(self, src, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("kdelinux", out)


class KdeLinuxBoot(unittest.TestCase):
    """ht1.sh's two-version boot of a KDE Linux source and its restored disk
    (K7, docs/design/kde-linux.md "Tests"): judge.py's kdelinux-* forms pick
    the versions to boot by set-oneshot after the default, make the command,
    and hold each boot (IMAGE_VERSION, /usr's image file, /etc/bko-version,
    /proc/cmdline, the versions) to the source's boot of that version; and
    ht1.sh's KDELINUX_STATE, run over a fake system, prints what they read."""

    CMDLINE = "rw splash plymouth.ignore-serial-consoles console=ttyS0,115200n8 plymouth.enable=0"

    @classmethod
    def state(cls, v=KDE_V2, versions=(KDE_V1, KDE_V2), **kw):
        s = {"image_version": v, "usr": f"erofs /sysroot/system/kde-linux_{v}.erofs", "bko-version": f"bko {v}",
             "cmdline": cls.CMDLINE, "versions": " ".join(versions)}
        s.update(kw)
        return "".join(f"{k} {x}\n" for k, x in s.items() if x is not None)

    def run_judge(self, *args, files=None):
        with tempfile.TemporaryDirectory() as tmp:
            subst = {}
            for name, text in (files or {}).items():
                subst[name] = os.path.join(tmp, name)
                with open(subst[name], "w") as f:
                    f.write(text)
            argv = []
            for a in args:
                for name, path in subst.items():
                    a = a.replace("@" + name, path)
                argv.append(a)
            r = subprocess.run([sys.executable, "-I", JUDGE, *argv], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_others_newest_first_without_the_booted(self):
        rc, out = self.run_judge("kdelinux-others", "@s", files={"s": self.state()})
        self.assertEqual((rc, out), (0, f"{KDE_V1}\n"))
        # V1 booted: V2 is the other.  Three versions: newest first, the booted left out.
        rc, out = self.run_judge("kdelinux-others", "@s", files={"s": self.state(KDE_V1)})
        self.assertEqual((rc, out), (0, f"{KDE_V2}\n"))
        v3 = "202601030254"
        rc, out = self.run_judge("kdelinux-others", "@s", files={"s": self.state(KDE_V1, versions=(KDE_V1, KDE_V2, v3))})
        self.assertEqual((rc, out), (0, f"{v3}\n{KDE_V2}\n"))
        # One version (kdelinux-luks): nothing to boot by set-oneshot.
        rc, out = self.run_judge("kdelinux-others", "@s", files={"s": self.state(versions=(KDE_V2,))})
        self.assertEqual((rc, out), (0, ""))

    def test_others_refused(self):
        for st, why in ((self.state("none"), "no IMAGE_VERSION"), (self.state(image_version=None), "no IMAGE_VERSION"),
                        (self.state(versions=(KDE_V1,)), f"the booted {KDE_V2} isn't among"),
                        (self.state(versions=()), f"the booted {KDE_V2} isn't among"),
                        (self.state(versions=(KDE_V1, KDE_V2, "1;reboot")), "versions that aren't")):
            rc, out = self.run_judge("kdelinux-others", "@s", files={"s": st})
            self.assertEqual(rc, 1, out)
            self.assertIn(why, out)

    def test_oneshot(self):
        rc, out = self.run_judge("kdelinux-oneshot", KDE_V1)
        self.assertEqual((rc, out), (0, f"bootctl set-oneshot kde-linux_{KDE_V1}.efi\n"))
        for bad in ("", "V1", f"{KDE_V1}; reboot", f"{KDE_V1}+3", "../x"):
            rc, out = self.run_judge("kdelinux-oneshot", bad)
            self.assertEqual(rc, 1, (bad, out))
            self.assertIn("not a KDE Linux version", out)
        j = FsKdeLinux.judge_mod()
        self.assertEqual(j.kdelinux_oneshot(KDE_V2), f"bootctl set-oneshot kde-linux_{KDE_V2}.efi")

    def test_boot_the_same(self):
        for v in (KDE_V2, KDE_V1):
            rc, out = self.run_judge("kdelinux-boot", "@s", "@d", v, files={"s": self.state(v), "d": self.state(v)})
            self.assertEqual(rc, 0, out)
            self.assertIn(f"0 differences; {v}", out)

    def test_boot_differs(self):
        cases = [({"image_version": KDE_V1}, "image_version"),
                 ({"usr": f"erofs /sysroot/system/kde-linux_{KDE_V1}.erofs"}, "usr"),
                 ({"usr": "ext4 /dev/loop0"}, "usr"),
                 ({"bko-version": f"bko {KDE_V1}"}, "bko-version"),
                 ({"cmdline": self.CMDLINE + " root=UUID=x"}, "cmdline"),
                 ({"versions": KDE_V2}, "versions"),
                 ({"bko-version": None}, "bko-version: missing on the restored boot")]
        for change, want in cases:
            rc, out = self.run_judge("kdelinux-boot", "@s", "@d", KDE_V2, files={"s": self.state(), "d": self.state(**change)})
            self.assertEqual(rc, 1, (change, out))
            self.assertRegex(out, r"(?m)^DIFF " + re.escape(want), change)

    def test_boot_wrong_baseline(self):
        """The source's state must be that version's boot: a set-oneshot that
        booted the default again is caught, even when the restored disk did the same."""
        s = self.state(KDE_V2)
        rc, out = self.run_judge("kdelinux-boot", "@s", "@d", KDE_V1, files={"s": s, "d": s})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF the source's boot of {KDE_V1} says IMAGE_VERSION {KDE_V2}", out)
        self.assertIn(f"not kde-linux_{KDE_V1}.erofs", out)

    def test_baseline(self):
        files = {"a": self.state(KDE_V2), "b": self.state(KDE_V1)}
        rc, out = self.run_judge("kdelinux-baseline", f"{KDE_V2}=@a", f"{KDE_V1}=@b", files=files)
        self.assertEqual(rc, 0, out)
        self.assertIn("0 problems; 2 boots", out)
        rc, out = self.run_judge("kdelinux-baseline", f"{KDE_V2}=@a", files=files)
        self.assertEqual(rc, 0, out)
        # V1's boot with V2's /etc layer; another version list; V1 booted the default.
        for b, want in ((self.state(KDE_V1, **{"bko-version": f"bko {KDE_V2}"}), "both have /etc/bko-version"),
                        (self.state(KDE_V1, versions=(KDE_V1,)), "the boots list different versions"),
                        (self.state(KDE_V2), f"the source's boot of {KDE_V1} says IMAGE_VERSION {KDE_V2}")):
            rc, out = self.run_judge("kdelinux-baseline", f"{KDE_V2}=@a", f"{KDE_V1}=@b", files={"a": files["a"], "b": b})
            self.assertEqual(rc, 1, out)
            self.assertIn(want, out)

    def test_state_snippet(self):
        """ht1.sh's KDELINUX_STATE over a fake system (its paths moved into a
        directory): the keys judge.py reads, the versions with an image and a
        UKI (counted or not; an image alone, a sysupdate leftover and an addon
        directory are no version), /usr's erofs source, a two-line bko-version."""
        with open(os.path.join(HERE, "ht1.sh")) as f:
            m = re.search(r"^KDELINUX_STATE='(.*?)'$", f.read(), re.S | re.M)
        self.assertIsNotNone(m, "ht1.sh has no KDELINUX_STATE")
        v3 = "202601030254"
        with tempfile.TemporaryDirectory() as t:
            for d in ("system", "boot/EFI/Linux/kde-linux_%s.efi.extra.d" % KDE_V1, "etc"):
                os.makedirs(os.path.join(t, d))
            for p in (f"system/kde-linux_{KDE_V1}.erofs", f"system/kde-linux_{KDE_V2}.erofs", f"system/kde-linux_{v3}.erofs",
                      f"system/.sysupdate.partial.kde-linux_{v3}.erofs", f"boot/EFI/Linux/kde-linux_{KDE_V1}.efi",
                      f"boot/EFI/Linux/kde-linux_{KDE_V2}+2-1.efi"):
                open(os.path.join(t, p), "w").close()
            with open(os.path.join(t, "etc/os-release"), "w") as f:
                f.write(f'NAME="KDE Linux"\nIMAGE_VERSION={KDE_V2}\n')
            with open(os.path.join(t, "etc/bko-version"), "w") as f:
                f.write(f"{KDE_V2}\nbuilt\n")
            with open(os.path.join(t, "cmdline"), "w") as f:
                f.write(self.CMDLINE + "\n")
            with open(os.path.join(t, "mountinfo"), "w") as f:
                f.write("40 1 0:35 /@system / rw,relatime shared:1 - btrfs /dev/vda2 rw\n"
                        f"44 40 0:37 /usr /usr ro,relatime shared:3 - erofs /sysroot/system/kde-linux_{KDE_V2}.erofs ro,user_xattr\n")
            script = m[1]
            for a, b in (("/system/", f"{t}/system/"), ("/boot/", f"{t}/boot/"), ("/etc/", f"{t}/etc/"),
                         ("/proc/self/mountinfo", f"{t}/mountinfo"), ("/proc/cmdline", f"{t}/cmdline")):
                script = script.replace(a, b)
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(r.stdout.splitlines(), [f"image_version {KDE_V2}", f"usr erofs /sysroot/system/kde-linux_{KDE_V2}.erofs",
                                                     f"bko-version {KDE_V2} built", f"cmdline {self.CMDLINE}",
                                                     f"versions {KDE_V1} {KDE_V2}"])
            st = FsKdeLinux.judge_mod().kdelinux_state(r.stdout)
            self.assertEqual(FsKdeLinux.judge_mod().kdelinux_others(st), [KDE_V1])
            # Nothing on /usr: "none", which no source's boot passes.
            with open(os.path.join(t, "mountinfo"), "w") as f:
                f.write("40 1 0:35 /@system / rw,relatime shared:1 - btrfs /dev/vda2 rw\n")
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
            self.assertIn("usr none", r.stdout.splitlines())

    # ht1.sh's KDE Linux functions, taken out of it, with a fake guest: sshk
    # answers KDELINUX_STATE with the state of the version booted, takes a
    # set-oneshot command, and vm_reboot boots that version (or, with
    # IGNORE_ONESHOT, the default again); vm_down and vm_up boot the default.
    FAKE = r'''
set -uo pipefail
R=$1 HERE=$2 gkey=key ckey="" fails=0 src=(src.qcow2) fw=() extra_src=() VFW=()
mkdir -p "$R/logs"
say() { echo "$*" >> "$R/report.txt"; }; ok() { say "PASS $*"; }; bad() { say "FAIL $*"; fails=$((fails + 1)); }
KDELINUX_STATE=STATE
sshk() { shift; echo "ssh $*" >> "$R/calls"
    case $1 in
        STATE) cat "$R/state-$(cat "$R/booted")" ;;
        "bootctl set-oneshot "*) v=${1#bootctl set-oneshot kde-linux_}; echo "${v%.efi}" > "$R/next" ;;
    esac; }
vm_reboot() { echo reboot >> "$R/calls"; [[ -n ${IGNORE_ONESHOT:-} || ! -f $R/next ]] || mv "$R/next" "$R/booted"; }
vm_down() { echo down >> "$R/calls"; }
vm_up() { echo up >> "$R/calls"; cp "$R/default" "$R/booted"; rm -f "$R/next"; }
vm_wait() { :; }
gvars() { VFW=(); }
bootstate() { echo running; }
eval "$(sed -n '/^bootstate_known() {/,/^}$/p; /^kdelinux_oneshot() {/,/^}$/p; /^kdelinux_source() {/,/^}$/p; /^kdelinux_judge_boot() {/,/^}$/p; /^kdelinux_verify() {/,/^}$/p' "$HERE/ht1.sh")"
"$3"; echo "rc $? fails $fails" >> "$R/report.txt"
'''

    def fake(self, fn, states, default=KDE_V2, source=None, **env):
        """FN (kdelinux_source or kdelinux_verify) over the fake guest whose
        boots show STATES (version -> state); SOURCE: the logs a source phase
        left.  The report's lines and the calls made."""
        with tempfile.TemporaryDirectory() as t:
            r = os.path.join(t, "r")
            os.makedirs(os.path.join(r, "logs"))
            for v, s in states.items():
                with open(os.path.join(r, f"state-{v}"), "w") as f:
                    f.write(s)
            for name in ("default", "booted"):
                with open(os.path.join(r, name), "w") as f:
                    f.write(default + "\n")
            for name, text in (source or {}).items():
                with open(os.path.join(r, "logs", name), "w") as f:
                    f.write(text)
            p = subprocess.run(["bash", "-c", self.FAKE, "fake", r, HERE, fn], capture_output=True, text=True,
                               env=dict(os.environ, **env))
            self.assertEqual(p.stderr, "")
            def rd(n):
                if not os.path.exists(os.path.join(r, n)):
                    return []
                with open(os.path.join(r, n)) as f:
                    return f.read().splitlines()
            return rd("report.txt"), rd("calls"), {n: rd(os.path.join("logs", n)) for n in os.listdir(os.path.join(r, "logs"))}

    @unittest.skipUnless(BASH44, "ht1.sh's mapfile, and an empty array under set -u, need bash 4.4 (the Mac has 3.2)")
    def test_source_boots_each_version(self):
        states = {KDE_V2: self.state(KDE_V2), KDE_V1: self.state(KDE_V1)}
        rep, calls, logs = self.fake("kdelinux_source", states)
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertRegex(rep[0], rf"^PASS kdelinux: the source booted its default {KDE_V2}, {KDE_V1} by bootctl set-oneshot and {KDE_V2} again")
        self.assertEqual(calls, ["ssh STATE", f"ssh bootctl set-oneshot kde-linux_{KDE_V1}.efi", "reboot", "ssh STATE", "down", "up", "ssh STATE"])
        self.assertEqual(logs["source-kdelinux-versions.txt"], [KDE_V2, KDE_V1])
        self.assertEqual(logs[f"source-kdelinux-{KDE_V1}.txt"], self.state(KDE_V1).splitlines())
        self.assertEqual(logs[f"source-kdelinux-{KDE_V2}.txt"], self.state(KDE_V2).splitlines())
        # One version (kdelinux-luks): no oneshot, no second QEMU.
        rep, calls, logs = self.fake("kdelinux_source", {KDE_V2: self.state(versions=(KDE_V2,))})
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertEqual(calls, ["ssh STATE"])
        self.assertEqual(logs["source-kdelinux-versions.txt"], [KDE_V2])

    def test_source_oneshot_ignored_fails(self):
        states = {KDE_V2: self.state(KDE_V2), KDE_V1: self.state(KDE_V1)}
        rep, calls, logs = self.fake("kdelinux_source", states, IGNORE_ONESHOT="1")
        self.assertEqual(rep[-1], "rc 1 fails 1", rep)
        self.assertRegex(rep[0], rf"^FAIL kdelinux: the source's boots: DIFF the source's boot of {KDE_V1} says IMAGE_VERSION {KDE_V2}")
        self.assertNotIn("source-kdelinux-versions.txt", logs)

    @unittest.skipUnless(BASH44, "ht1.sh's mapfile, and an empty array under set -u, need bash 4.4 (the Mac has 3.2)")
    def test_restored_boots_each_version(self):
        src = {f"source-kdelinux-{KDE_V2}.txt": self.state(KDE_V2), f"source-kdelinux-{KDE_V1}.txt": self.state(KDE_V1),
               "source-kdelinux-versions.txt": f"{KDE_V2}\n{KDE_V1}\n", f"source-kdelinux-{KDE_V1}-bootstate.txt": "running\n"}
        states = {KDE_V2: self.state(KDE_V2), KDE_V1: self.state(KDE_V1)}
        rep, calls, logs = self.fake("kdelinux_verify", states, source=src)
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertEqual(calls, ["ssh STATE", f"ssh bootctl set-oneshot kde-linux_{KDE_V1}.efi", "reboot", "ssh STATE"])
        self.assertRegex(rep[0], rf"^PASS kdelinux: the restored default boot of {KDE_V2} is the source's")
        self.assertRegex(rep[1], rf"^PASS kdelinux: the restored set-oneshot boot of {KDE_V1} is the source's")
        self.assertRegex(rep[2], rf"^PASS kdelinux: {KDE_V1}'s boot state as the source's")
        # The restored V1 boot with V2's /etc layer, or the oneshot not taken.
        bad = dict(states, **{KDE_V1: self.state(KDE_V1, **{"bko-version": f"bko {KDE_V2}"})})
        rep, _, _ = self.fake("kdelinux_verify", bad, source=src)
        self.assertRegex(rep[1], rf"^FAIL kdelinux: the restored set-oneshot boot of {KDE_V1} isn't the source's: DIFF bko-version")
        rep, _, _ = self.fake("kdelinux_verify", states, source=src, IGNORE_ONESHOT="1")
        self.assertRegex(rep[1], rf"^FAIL kdelinux: the restored set-oneshot boot of {KDE_V1} isn't the source's: DIFF image_version")


GN_V1, GN_V2 = "51.1", "51.1-66"
GN_IMGS = [f".bko-holt/rawpart/bc000000-0000-4000-8000-00000000000{i}.img" for i in (3, 5, 7, 8)]


def gnomeos_hash(v):
    import hashlib
    return hashlib.sha256(v.encode()).hexdigest()


class FsGnomeOs(unittest.TestCase):
    """judge.py fs over a GNOME OS restore (GN7, docs/design/gnome-os.md):
    the root's btrfs top level with the ESP at boot/ and /usr not mounted.
    The whole ESP must be the source's bytes (no boot stage rule excuses
    it), the staged raw images and /.bko-holt may be missing, a UKI's boot
    counter rename is allowed, and nothing else may differ."""

    @staticmethod
    def tree():
        t = {"boot": meta("dir"), "boot/EFI": meta("dir"), "boot/EFI/BOOT": meta("dir"), "boot/EFI/BOOT/BOOTX64.EFI": meta("file"),
             "boot/EFI/org.gnome.os": meta("dir"), "boot/EFI/org.gnome.os/shimx64.efi": meta("file"),
             "boot/EFI/org.gnome.os/mmx64.efi": meta("file"), "boot/EFI/systemd": meta("dir"),
             "boot/EFI/systemd/systemd-bootx64.efi": meta("file"), "boot/EFI/Linux": meta("dir"),
             f"boot/EFI/Linux/gnomeos_{GN_V1}.efi": meta("file"), f"boot/EFI/Linux/gnomeos_{GN_V2}.efi": meta("file", sha256="cd"),
             "boot/loader": meta("dir"), "boot/loader/loader.conf": meta("file"), "boot/loader/random-seed": meta("file"),
             "boot/loader/entries.srel": meta("file"), "boot/loader/keys": meta("dir"), "boot/loader/keys/auto": meta("dir"),
             "boot/loader/keys/auto/db.auth": meta("file"), "boot/loader/credentials": meta("dir"),
             "boot/loader/credentials/pcrlock.x.cred": meta("file"),
             "etc": meta("dir"), "etc/machine-id": meta("file", mode=0o444), "etc/hostname": meta("file"),
             "usr": meta("dir"), "var": meta("dir"), "var/log": meta("dir"), "home": meta("dir"), "home/u": meta("dir"),
             "home/u/f": meta("file"), "swap": meta("dir"), "swap/default-swap": meta("file", mode=0o600),
             ".bko-holt": meta("dir"), ".bko-holt/rawpart": meta("dir", mode=0o700)}
        for p in GN_IMGS:
            t[p] = meta("file", mode=0o600)
        return t

    @classmethod
    def restored(cls, src=None):
        a = copy.deepcopy(src or cls.tree())
        for p in [p for p in a if p == ".bko-holt" or p.startswith(".bko-holt/")]:
            del a[p]
        a.update({"var/log/bko-holt": meta("dir"), "var/log/bko-holt/load.log": meta("file")})
        a["var/log"] = dict(a["var/log"], mtime=5)
        return a

    def judge(self, before, after, extra=("--gnomeos",)):
        with tempfile.TemporaryDirectory() as tmp:
            s, t = os.path.join(tmp, "src-meta.json"), os.path.join(tmp, "dst-meta.json")
            for path, d in ((s, before), (t, after)):
                with open(path, "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "fs", FSMETA, s, t, *extra], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_a_restore_passes(self):
        for extra in (("--gnomeos",), ()):
            rc, out = self.judge(self.tree(), self.restored(), extra)
            self.assertEqual(rc, 0, out)
            self.assertIn("GNOME OS kept: 21 paths of the ESP at boot/", out)
            self.assertIn("4 staged raw images left out by load", out)

    def test_the_esp_is_held_to_the_source(self):
        """random-seed, a credential, the keys, a UKI, loader.conf: each is the
        source's bytes and times (generic boot stage rules excuse none)."""
        for p, change in (("boot/loader/random-seed", {"sha256": "ff"}), ("boot/loader/credentials/pcrlock.x.cred", {"sha256": "ff"}),
                          ("boot/loader/keys/auto/db.auth", {"sha256": "ff"}), (f"boot/EFI/Linux/gnomeos_{GN_V1}.efi", {"sha256": "ff"}),
                          ("boot/loader/loader.conf", {"mtime": 9}), ("boot/EFI/BOOT/BOOTX64.EFI", {"sha256": "ff"}),
                          ("boot/EFI/systemd/systemd-bootx64.efi", {"sha256": "ff"}), ("boot/loader/entries.srel", {"mtime": 9}),
                          ("boot/EFI/Linux", {"mtime": 9})):
            a = self.restored()
            a[p] = dict(a[p], **change)
            rc, out = self.judge(self.tree(), a)
            self.assertEqual(rc, 1, (p, out))
            self.assertIn(p, out)
        a = self.restored()
        del a["boot/loader/credentials/pcrlock.x.cred"]
        rc, out = self.judge(self.tree(), a)
        self.assertEqual(rc, 1, out)

    def test_nothing_else_extra_or_missing(self):
        for change in ({"boot/EFI/Linux/gnomeos_52.efi": meta("file")}, {".bko-holt/x": meta("file")},
                       {".bko-holt/rawpart/other.img": meta("file")}, {"home/u/new": meta("file")}):
            a = self.restored()
            a.update(change)
            rc, out = self.judge(self.tree(), a)
            self.assertEqual(rc, 1, (change, out))
        for gone in ("etc/hostname", "home/u/f", "swap/default-swap"):
            a = self.restored()
            del a[gone]
            rc, out = self.judge(self.tree(), a)
            self.assertEqual(rc, 1, (gone, out))
            self.assertIn(gone, out)

    def test_the_counter_rename(self):
        """A UKI that lost its boot counter (systemd-bless-boot) or gained one
        is the same file: its bytes are still judged, and only then may the
        UKIs' directory's times move."""
        src = self.tree()
        src[f"boot/EFI/Linux/gnomeos_{GN_V2}+3-0.efi"] = src.pop(f"boot/EFI/Linux/gnomeos_{GN_V2}.efi")
        a = self.restored(self.tree())
        a["boot/EFI/Linux"] = dict(a["boot/EFI/Linux"], mtime=9)
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"UKIs renamed by their boot counters: boot/EFI/Linux/gnomeos_{GN_V2}+3-0.efi\n", out)
        a[f"boot/EFI/Linux/gnomeos_{GN_V2}.efi"] = dict(a[f"boot/EFI/Linux/gnomeos_{GN_V2}.efi"], sha256="ff")
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"boot/EFI/Linux/gnomeos_{GN_V2}.efi", out)

    def test_the_source_must_have_what_is_judged(self):
        src = self.tree()
        for p in GN_IMGS:
            del src[p]
        rc, out = self.judge(src, self.restored(src))
        self.assertEqual(rc, 1, out)
        self.assertIn(".bko-holt/rawpart/*.img", out)
        src = self.tree()
        del src["boot/EFI/systemd/systemd-bootx64.efi"]
        rc, out = self.judge(src, self.restored(src))
        self.assertEqual(rc, 1, out)
        self.assertIn("boot/EFI/systemd/systemd-bootx64.efi", out)

    def test_gnomeos_wants_a_gnome_os_tree(self):
        src = {p: e for p, e in self.tree().items() if "org.gnome.os" not in p and "gnomeos_" not in p}
        rc, out = self.judge(src, src)
        self.assertNotEqual(rc, 0, out)
        self.assertIn("--gnomeos is for a GNOME OS tree", out)
        rc, out = self.judge(src, src, ())
        self.assertNotIn("GNOME OS kept", out)

    def test_renamed_record(self):
        j = FsKdeLinux.judge_mod()
        self.assertEqual(j.gnomeos_path(f"boot/EFI/Linux/gnomeos_{GN_V2}+2-1.efi"), f"boot/EFI/Linux/gnomeos_{GN_V2}.efi")
        self.assertEqual(j.gnomeos_path(f"boot/EFI/Linux/gnomeos_{GN_V1}+3.efi.extra.d/a.addon.efi"),
                         f"boot/EFI/Linux/gnomeos_{GN_V1}.efi.extra.d/a.addon.efi")
        self.assertEqual(j.gnomeos_path("boot/loader/addons/x+1.addon.efi"), "boot/loader/addons/x+1.addon.efi")
        self.assertEqual(j.gnomeos_path(f"home/gnomeos_{GN_V1}+3.efi"), f"home/gnomeos_{GN_V1}+3.efi")
        rec = {f"boot/EFI/Linux/gnomeos_{GN_V1}.efi": meta("file"), f"boot/EFI/Linux/gnomeos_{GN_V1}+3.efi": meta("file"),
               f"boot/EFI/Linux/gnomeos_{GN_V2}+3.efi": meta("file", links=["home/a", f"boot/EFI/Linux/gnomeos_{GN_V2}+3.efi"]),
               "home/a": meta("file", links=["home/a", f"boot/EFI/Linux/gnomeos_{GN_V2}+3.efi"])}
        out = j.renamed_record(rec, j.gnomeos_path)
        self.assertEqual(sorted(out), sorted([f"boot/EFI/Linux/gnomeos_{GN_V1}.efi", f"boot/EFI/Linux/gnomeos_{GN_V1}+3.efi",
                                              f"boot/EFI/Linux/gnomeos_{GN_V2}.efi", "home/a"]))
        self.assertEqual(out["home/a"]["links"], [f"boot/EFI/Linux/gnomeos_{GN_V2}.efi", "home/a"])


class GnomeOsBoot(unittest.TestCase):
    """ht1.sh's boots of a GNOME OS source and its restored disk (GN7 cells
    a and b): judge.py's gnomeos-* forms pick the versions, make the
    set-oneshot command (from `bootctl list`'s entry IDs when it has them),
    and hold each boot (IMAGE_VERSION, /usr's slot and usrhash=, the entry,
    the UKIs, /proc/cmdline) to the source's boot of that version; ht1.sh's
    GNOMEOS_STATE, run over a fake system, prints what they read."""

    CMDLINE = "rw console=ttyS0,115200n8 quiet"

    @staticmethod
    def uu(v):
        h = gnomeos_hash(v)
        f = lambda x: f"{x[:8]}-{x[8:12]}-{x[12:16]}-{x[16:20]}-{x[20:32]}"
        return f(h[:32]), f(h[32:])

    @classmethod
    def state(cls, v=GN_V2, ukis=(f"gnomeos_{GN_V2}.efi", f"gnomeos_{GN_V1}.efi"), **kw):
        a, b = cls.uu(v)
        s = {"image_version": v, "usr": f"gnomeos_usr_{v}={a} gnomeos_usr_v_{v}={b}", "usrhash": gnomeos_hash(v),
             "entry": f"gnomeos_{v}.efi", "ukis": " ".join(ukis), "cmdline": f"{cls.CMDLINE} usrhash={gnomeos_hash(v)}"}
        s.update(kw)
        return "".join(f"{k} {x}\n" for k, x in s.items() if x is not None)

    run_judge = KdeLinuxBoot.run_judge

    def test_others(self):
        rc, out = self.run_judge("gnomeos-others", "@s", files={"s": self.state()})
        self.assertEqual((rc, out), (0, f"{GN_V1}\n"))
        rc, out = self.run_judge("gnomeos-others", "@s", files={"s": self.state(GN_V1)})
        self.assertEqual((rc, out), (0, f"{GN_V2}\n"))
        # Newest first (51.2 > 51.1-66 > 51.1), counters dropped, the booted left out.
        rc, out = self.run_judge("gnomeos-others", "@s", files={"s": self.state(GN_V1, ukis=(f"gnomeos_{GN_V1}.efi", f"gnomeos_{GN_V2}+3-0.efi", "gnomeos_51.2.efi"))})
        self.assertEqual((rc, out), (0, f"51.2\n{GN_V2}\n"))
        rc, out = self.run_judge("gnomeos-others", "@s", files={"s": self.state(ukis=(f"gnomeos_{GN_V2}.efi",))})
        self.assertEqual((rc, out), (0, ""))
        for st, why in ((self.state("none"), "no IMAGE_VERSION"), (self.state(image_version=None), "no IMAGE_VERSION"),
                        (self.state(ukis=(f"gnomeos_{GN_V1}.efi",)), f"the booted {GN_V2} has no UKI"),
                        (self.state(ukis=(f"gnomeos_{GN_V2}.efi", "gnomeos_1;reboot.efi")), "a UKI that isn't")):
            rc, out = self.run_judge("gnomeos-others", "@s", files={"s": st})
            self.assertEqual(rc, 1, out)
            self.assertIn(why, out)

    def test_oneshot(self):
        rc, out = self.run_judge("gnomeos-oneshot", GN_V1)
        self.assertEqual((rc, out), (0, f"bootctl set-oneshot gnomeos_{GN_V1}.efi\n"))
        for bad in ("", f"{GN_V1}; reboot", "../x", "$(x)"):
            rc, out = self.run_judge("gnomeos-oneshot", bad)
            self.assertEqual(rc, 1, (bad, out))
            self.assertIn("not a GNOME OS version", out)
        # bootctl list's IDs: the first profile's, a counter kept as listed.
        ents = [{"id": f"gnomeos_{GN_V2}.efi"}, {"id": f"gnomeos_{GN_V2}.efi@1"}, {"id": f"gnomeos_{GN_V1}+2-1.efi@1"},
                {"id": f"gnomeos_{GN_V1}+2-1.efi"}, {"id": "auto-reboot-to-firmware-setup"}]
        rc, out = self.run_judge("gnomeos-oneshot", GN_V1, "@l", files={"l": json.dumps(ents)})
        self.assertEqual((rc, out), (0, f"bootctl set-oneshot gnomeos_{GN_V1}+2-1.efi\n"))
        rc, out = self.run_judge("gnomeos-oneshot", GN_V1, "@l", files={"l": json.dumps([{"id": f"gnomeos_{GN_V1}.efi@0"}, {"id": f"gnomeos_{GN_V1}.efi@1"}])})
        self.assertEqual((rc, out), (0, f"bootctl set-oneshot gnomeos_{GN_V1}.efi@0\n"))
        for ents, why in (([{"id": f"gnomeos_{GN_V2}.efi"}], "no entry of"), ([{"id": f"gnomeos_{GN_V1}.efi;x"}], "no entry of"),
                          ({"id": "x"}, "not bootctl list"), ("[", "judge.py gnomeos-oneshot")):
            rc, out = self.run_judge("gnomeos-oneshot", GN_V1, "@l", files={"l": ents if isinstance(ents, str) else json.dumps(ents)})
            self.assertEqual(rc, 1, (ents, out))
            self.assertIn(why, out)

    def test_boot(self):
        for v in (GN_V2, GN_V1):
            rc, out = self.run_judge("gnomeos-boot", "@s", "@d", v, files={"s": self.state(v), "d": self.state(v)})
            self.assertEqual(rc, 0, out)
            self.assertIn(f"0 differences; {v}", out)
        a, b = self.uu(GN_V1)
        cases = [({"image_version": GN_V1}, "image_version"), ({"usr": f"gnomeos_usr_{GN_V1}={a} gnomeos_usr_v_{GN_V1}={b}"}, "usr"),
                 ({"usrhash": gnomeos_hash(GN_V1)}, "usrhash"), ({"entry": f"gnomeos_{GN_V1}.efi"}, "entry"),
                 ({"ukis": f"gnomeos_{GN_V2}.efi"}, "ukis"), ({"cmdline": self.CMDLINE}, "cmdline"),
                 ({"usr": None}, "usr: missing on the restored boot")]
        for change, want in cases:
            rc, out = self.run_judge("gnomeos-boot", "@s", "@d", GN_V2, files={"s": self.state(), "d": self.state(**change)})
            self.assertEqual(rc, 1, (change, out))
            self.assertRegex(out, r"(?m)^DIFF " + re.escape(want), change)

    def test_boot_wrong_baseline(self):
        s = self.state(GN_V2)
        rc, out = self.run_judge("gnomeos-boot", "@s", "@d", GN_V1, files={"s": s, "d": s})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF the source's boot of {GN_V1} says IMAGE_VERSION {GN_V2}", out)
        self.assertIn(f"not gnomeos_{GN_V1}.efi", out)
        # /usr on the slot whose PARTUUIDs aren't its usrhash='s halves; no usrhash=.
        a, b = self.uu(GN_V1)
        for st, why in ((self.state(usr=f"gnomeos_usr_{GN_V2}={b} gnomeos_usr_v_{GN_V2}={a}"), "(its usrhash= halves)"),
                        (self.state(usrhash=""), "has no usrhash= on its command line"),
                        (self.state(usr=f"gnomeos_usr_{GN_V2}={self.uu(GN_V2)[0]}"), "(its usrhash= halves)")):
            rc, out = self.run_judge("gnomeos-boot", "@s", "@d", GN_V2, files={"s": st, "d": st})
            self.assertEqual(rc, 1, out)
            self.assertIn(why, out)
        # The entry of a later profile or with a counter is still that version's UKI.
        st = self.state(entry=f"gnomeos_{GN_V2}+2-1.efi@1")
        rc, out = self.run_judge("gnomeos-boot", "@s", "@d", GN_V2, files={"s": st, "d": st})
        self.assertEqual(rc, 0, out)

    def test_baseline(self):
        files = {"a": self.state(GN_V2), "b": self.state(GN_V1)}
        rc, out = self.run_judge("gnomeos-baseline", f"{GN_V2}=@a", f"{GN_V1}=@b", files=files)
        self.assertEqual(rc, 0, out)
        self.assertIn("0 problems; 2 boots", out)
        for b, want in ((self.state(GN_V1, ukis=(f"gnomeos_{GN_V1}.efi",)), "the boots list different UKIs"),
                        (self.state(GN_V2), f"the source's boot of {GN_V1} says IMAGE_VERSION {GN_V2}")):
            rc, out = self.run_judge("gnomeos-baseline", f"{GN_V2}=@a", f"{GN_V1}=@b", files={"a": files["a"], "b": b})
            self.assertEqual(rc, 1, out)
            self.assertIn(want, out)
        # Two versions with one usrhash=: the same slot twice.
        same = self.state(GN_V1, usrhash=gnomeos_hash(GN_V2))
        rc, out = self.run_judge("gnomeos-baseline", f"{GN_V2}=@a", f"{GN_V1}=@b", files={"a": files["a"], "b": same})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"both booted usrhash={gnomeos_hash(GN_V2)}", out)

    def test_state_snippet(self):
        """ht1.sh's GNOMEOS_STATE over a fake system: /usr's dm device's
        slaves by GPT name and PARTUUID, usrhash= off the command line,
        LoaderEntrySelected (UTF-16), the UKIs without counters."""
        with open(os.path.join(HERE, "ht1.sh")) as f:
            m = re.search(r"^GNOMEOS_STATE='(.*?)'$", f.read(), re.S | re.M)
        self.assertIsNotNone(m, "ht1.sh has no GNOMEOS_STATE")
        a, b = self.uu(GN_V2)
        with tempfile.TemporaryDirectory() as t:
            for d in ("usr/lib", "sys/class/block/dm-0/slaves/vda4", "sys/class/block/dm-0/slaves/vda5", "sys/firmware/efi/efivars",
                      "boot/EFI/Linux", "bin", "dev"):
                os.makedirs(os.path.join(t, d))
            for p in (f"boot/EFI/Linux/gnomeos_{GN_V1}.efi", f"boot/EFI/Linux/gnomeos_{GN_V2}+3-0.efi", "boot/EFI/Linux/other.efi", "dev/dm-0"):
                open(os.path.join(t, p), "w").close()
            with open(os.path.join(t, "usr/lib/os-release"), "w") as f:
                f.write(f'ID=org.gnome.os\nIMAGE_VERSION="{GN_V2}"\n')
            with open(os.path.join(t, "cmdline"), "w") as f:
                f.write(f"{self.CMDLINE} usrhash={gnomeos_hash(GN_V2)}\n")
            with open(os.path.join(t, "sys/firmware/efi/efivars/LoaderEntrySelected-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f"), "wb") as f:
                f.write(b"\x06\x00\x00\x00" + f"gnomeos_{GN_V2}.efi".encode("utf-16-le") + b"\x00\x00")
            for name, body in (("findmnt", f'echo "{t}/dev/dm-0"'),
                               ("lsblk", f'case $3 in */vda4) echo "gnomeos_usr_v_{GN_V2}  {b}" ;; */vda5) echo "gnomeos_usr_{GN_V2} {a}" ;; esac')):
                with open(os.path.join(t, "bin", name), "w") as f:
                    f.write("#!/bin/sh\n" + body + "\n")
                os.chmod(os.path.join(t, "bin", name), 0o755)
            script = m[1]
            for x, y in (("/usr/lib/os-release", f"{t}/usr/lib/os-release"), ("/sys/", f"{t}/sys/"), ("/boot/", f"{t}/boot/"),
                         ("/proc/cmdline", f"{t}/cmdline")):
                script = script.replace(x, y)
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True,
                               env=dict(os.environ, PATH=f"{t}/bin:" + os.environ["PATH"]))
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(r.stdout, self.state(), r.stderr)
            st = FsKdeLinux.judge_mod().gnomeos_state(r.stdout)
            self.assertEqual(FsKdeLinux.judge_mod().gnomeos_others(st), [GN_V1])

    # ht1.sh's GNOME OS functions, taken out of it, with a fake guest: sshk
    # answers GNOMEOS_STATE with the state of the version booted, bootctl
    # list (NOLIST: fails), a set-oneshot command, the Secure Boot state,
    # the TPM record and the journal; vm_reboot boots the one-shot version
    # (or, with IGNORE_ONESHOT, the default again); vm_down and vm_up the default.
    FAKE = r'''
set -uo pipefail
R=$1 HERE=$2 gkey=key ckey="" fails=0 src=(src.qcow2) fw=() extra_src=() VFW=() GTPM=${GTPM:-}
mkdir -p "$R/logs" "$R/tmp"
say() { echo "$*" >> "$R/report.txt"; }; ok() { say "PASS $*"; }; bad() { say "FAIL $*"; fails=$((fails + 1)); }
GNOMEOS_STATE=STATE GNOMEOS_SB=SB GNOMEOS_TPM=TPM
sshk() { shift; echo "ssh $*" >> "$R/calls"
    case $1 in
        STATE) cat "$R/state-$(cat "$R/booted")" ;;
        SB) if [[ ${SB:-0} == absent ]]; then printf 'SecureBoot \nSetupMode \n'; else printf 'SecureBoot %s\nSetupMode 0\n' "${SB:-0}"; fi ;;
        TPM) cat "$R/tpm-raw" ;;
        "bootctl list --json=short") [[ -z ${NOLIST:-} ]] || return 1; echo '[{"id": "gnomeos_51.1-66.efi"}, {"id": "gnomeos_51.1.efi"}, {"id": "gnomeos_51.1.efi@1"}]' ;;
        "bootctl set-oneshot "*) v=${1#bootctl set-oneshot gnomeos_}; echo "${v%.efi}" > "$R/next" ;;
        journalctl*) echo "${JOURNAL:-}" ;;
    esac; }
vm_reboot() { echo reboot >> "$R/calls"; [[ -n ${IGNORE_ONESHOT:-} || ! -f $R/next ]] || mv "$R/next" "$R/booted"; }
vm_down() { echo down >> "$R/calls"; }
vm_up() { echo up >> "$R/calls"; cp "$R/default" "$R/booted"; rm -f "$R/next"; }
vm_wait() { :; }
gvars() { VFW=(); }
bootstate() { echo running; }
eval "$(sed -n '/^bootstate_known() {/,/^}$/p; /^GNOMEOS_PROMPT=/p; /^gnomeos_is() {/p; /^gnomeos_sb_words() {/,/^}$/p; /^gnomeos_oneshot() {/,/^}$/p; /^gnomeos_tpm() {/,/^}$/p; /^gnomeos_source() {/,/^}$/p; /^gnomeos_judge_boot() {/,/^}$/p; /^gnomeos_cell_c() {/,/^}$/p; /^gnomeos_load_check() {/,/^}$/p; /^gnomeos_verify() {/,/^}$/p' "$HERE/ht1.sh")"
"$3"; echo "rc $? fails $fails" >> "$R/report.txt"
'''

    def fake(self, fn, states, default=GN_V2, source=None, **env):
        """FN over the fake guest whose boots show STATES (version -> state);
        SOURCE: the logs and files under R a run left.  The report's lines,
        the calls made and the logs."""
        with tempfile.TemporaryDirectory() as t:
            r = os.path.join(t, "r")
            os.makedirs(os.path.join(r, "logs"))
            for v, s in states.items():
                with open(os.path.join(r, f"state-{v}"), "w") as f:
                    f.write(s)
            for name in ("default", "booted"):
                with open(os.path.join(r, name), "w") as f:
                    f.write(default + "\n")
            for name, text in (source or {}).items():
                with open(os.path.join(r, name if name == "tpm-raw" else os.path.join("logs", name)), "w") as f:
                    f.write(text)
            p = subprocess.run(["bash", "-c", self.FAKE, "fake", r, HERE, fn], capture_output=True, text=True,
                               env=dict(os.environ, **env))
            self.assertEqual(p.stderr, "")
            def rd(n):
                if not os.path.exists(os.path.join(r, n)):
                    return []
                with open(os.path.join(r, n)) as f:
                    return f.read().splitlines()
            return rd("report.txt"), rd("calls"), {n: rd(os.path.join("logs", n)) for n in os.listdir(os.path.join(r, "logs"))}

    @unittest.skipUnless(BASH44, "ht1.sh's mapfile, and an empty array under set -u, need bash 4.4 (the Mac has 3.2)")
    def test_source_boots_each_version(self):
        states = {GN_V2: self.state(GN_V2), GN_V1: self.state(GN_V1)}
        rep, calls, logs = self.fake("gnomeos_source", states)
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertRegex(rep[0], rf"^PASS gnomeos: the source booted its default {GN_V2}, {GN_V1} by bootctl set-oneshot and {GN_V2} again.*\(SecureBoot 0 SetupMode 0\)$")
        self.assertEqual(calls, ["ssh STATE", "ssh bootctl list --json=short", f"ssh bootctl set-oneshot gnomeos_{GN_V1}.efi", "reboot", "ssh STATE",
                                 "down", "up", "ssh STATE", "ssh SB", "ssh mkdir -p /.bko-holt/rawpart"])
        self.assertEqual(logs["source-gnomeos-versions.txt"], [GN_V2, GN_V1])
        self.assertEqual(logs[f"source-gnomeos-{GN_V1}.txt"], self.state(GN_V1).splitlines())
        rep, _, _ = self.fake("gnomeos_source", states, SB="absent")
        self.assertRegex(rep[0], r"UKI \(SecureBoot absent SetupMode absent: Secure Boot off \(no SecureBoot variable\)\)$")
        # Without bootctl list: the file name.
        rep, calls, _ = self.fake("gnomeos_source", states, NOLIST="1")
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertIn(f"ssh bootctl set-oneshot gnomeos_{GN_V1}.efi", calls)

    def test_source_oneshot_ignored_fails(self):
        states = {GN_V2: self.state(GN_V2), GN_V1: self.state(GN_V1)}
        rep, calls, logs = self.fake("gnomeos_source", states, IGNORE_ONESHOT="1")
        self.assertEqual(rep[-1], "rc 1 fails 1", rep)
        self.assertRegex(rep[0], rf"^FAIL gnomeos: the source's boots: DIFF the source's boot of {GN_V1} says IMAGE_VERSION {GN_V2}")
        self.assertNotIn("source-gnomeos-versions.txt", logs)
        self.assertNotIn("ssh mkdir -p /.bko-holt/rawpart", calls)

    @unittest.skipUnless(BASH44, "ht1.sh's mapfile, and an empty array under set -u, need bash 4.4 (the Mac has 3.2)")
    def test_restored_boots_each_version(self):
        src = {f"source-gnomeos-{GN_V2}.txt": self.state(GN_V2), f"source-gnomeos-{GN_V1}.txt": self.state(GN_V1),
               "source-gnomeos-versions.txt": f"{GN_V2}\n{GN_V1}\n", f"source-gnomeos-{GN_V1}-bootstate.txt": "running\n"}
        states = {GN_V2: self.state(GN_V2), GN_V1: self.state(GN_V1)}
        rep, calls, logs = self.fake("gnomeos_verify", states, source=src)
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertRegex(rep[0], rf"^PASS gnomeos: the restored default boot of {GN_V2} is the source's")
        self.assertRegex(rep[1], rf"^PASS gnomeos: the restored set-oneshot boot of {GN_V1} is the source's")
        self.assertRegex(rep[2], rf"^PASS gnomeos: {GN_V1}'s boot state as the source's")
        rep, _, _ = self.fake("gnomeos_verify", states, source=src, IGNORE_ONESHOT="1")
        self.assertRegex(rep[1], rf"^FAIL gnomeos: the restored set-oneshot boot of {GN_V1} isn't the source's: DIFF image_version")

    TPM_RAW = ("== luks\n" + json.dumps({"tokens": {"0": {"type": "systemd-recovery", "keyslots": ["0"]},
                                                     "1": {"type": "systemd-tpm2", "keyslots": ["1"], "tpm2-blob": "c2VjcmV0",
                                                           "tpm2-pcrs": [7], "tpm2_pubkey_pcrs": [11], "tpm2_pcrlock": True,
                                                           "tpm2-pcr-bank": "sha256", "tpm2_srk": "x"}}}) +
               "\n== enroll\nSLOT TYPE\n   0 recovery\n   1 tpm2\n== pcrlock-json\n" +
               json.dumps({"pcrBank": "sha256", "pcrValues": [{"pcr": 0, "values": ["a"]}, {"pcr": 4, "values": ["b"]}, {"pcr": 5, "values": []}],
                           "nvIndex": 25165824, "pinSealed": "secretblob"}) +
               "\n\n== credentials\n" + "ab" * 32 + "  /boot/loader/credentials/pcrlock.ff.cred\n== predict\n(systemd-pcrlock predict --json=short: exit 1)\n")

    def test_tpm_record_and_policy(self):
        j = FsKdeLinux.judge_mod()
        rec = j.gnomeos_tpm_record(self.TPM_RAW)
        self.assertEqual(rec[0], "tokens systemd-recovery systemd-tpm2")
        self.assertEqual(rec[1], 'tpm2-token {"keyslots": ["1"], "tpm2-pcr-bank": "sha256", "tpm2-pcrs": [7], "tpm2_pcrlock": true, "tpm2_pubkey_pcrs": [11], "type": "systemd-tpm2"}')
        self.assertEqual(rec[2], "pcrlock-json-pcrs [0, 4, 5]")
        self.assertRegex(rec[3], r"^pcrlock-json-sha256 [0-9a-f]{64}$")
        self.assertEqual(rec[4], "credential pcrlock.ff.cred " + "ab" * 32)
        self.assertTrue(rec[5].startswith("predict-pcrs not read"), rec)
        self.assertNotIn("c2VjcmV0", "\n".join(rec))
        self.assertNotIn("secretblob", "\n".join(rec))
        self.assertEqual(j.gnomeos_policy("\n".join(rec)),
                         "PCR 5 is in the policy: the token binds PCRs 7, a signed policy over 11, pcrlock true with pcrlock.json's PCRs 0 4 5; "
                         "systemd-pcrlock predict: not read")
        rec2 = j.gnomeos_tpm_record(self.TPM_RAW.replace('{"pcr": 5, "values": []}', '{"pcr": 7, "values": []}'))
        self.assertIn("PCR 5 is not in the policy", j.gnomeos_policy("\n".join(rec2)))
        # Without cryptsetup: the types from systemd-cryptenroll's list.
        raw = re.sub(r"== luks\n.*?\n== enroll", "== luks\nsh: cryptsetup: not found\n== enroll", self.TPM_RAW, flags=re.S)
        rec3 = j.gnomeos_tpm_record(raw)
        self.assertEqual(rec3[0], "tokens systemd-recovery systemd-tpm2")
        self.assertEqual(j.gnomeos_policy("\n".join(rec3)), "no systemd-tpm2 token recorded")
        self.assertEqual(j.gnomeos_tpm_record("")[0], "tokens unread (no LUKS2 JSON from cryptsetup luksDump --dump-json-metadata, nor systemd-cryptenroll's list)")

    @staticmethod
    def tpm_raw_gn7a():
        """GNOMEOS_TPM's output on gn7a's restored gnomeos51-tpm, its secrets
        and hashes swapped for dummies: luksDump's JSON as cryptsetup prints
        it (json-c's indent of 2, no space after the colon) with no final
        newline, so "== enroll" followed it on its line; a pcrlock-only
        token (tpm2-pcrs [], pcrlock.json's PCR 3, a signed policy over 11);
        systemd-pcrlock predict's PCRs 3 and 13."""
        def slot(salt, offset):
            return {"type": "luks2", "key_size": 64, "af": {"type": "luks1", "stripes": 4000, "hash": "sha512"},
                    "area": {"type": "raw", "offset": offset, "size": "258048", "encryption": "aes-xts-plain64", "key_size": 64},
                    "kdf": {"type": "pbkdf2", "hash": "sha512", "iterations": 1000, "salt": salt}}
        luks = {"keyslots": {"2": slot("dummy-salt-2", "548864"), "0": slot("dummy-salt-0", "32768")},
                "tokens": {"1": {"type": "systemd-recovery", "keyslots": ["2"]},
                           "2": {"type": "systemd-tpm2", "keyslots": ["0"], "tpm2-blob": ["dummy-blob-1", "dummy-blob-2"],
                                 "tpm2-pcrs": [], "tpm2-pcr-bank": "sha256", "tpm2-primary-alg": "ecc",
                                 "tpm2-policy-hash": ["dummy-policy-hash-1", "dummy-policy-hash-2"], "tpm2_pcrlock": True,
                                 "tpm2_pubkey_pcrs": [11], "tpm2_pubkey": "dummy-pubkey", "tpm2_srk": "dummy-srk",
                                 "tpm2_pcrlock_nv": "dummy-nv"}},
                "segments": {"0": {"type": "crypt", "offset": "16777216", "size": "dynamic", "iv_tweak": "0",
                                   "encryption": "aes-xts-plain64", "sector_size": 512}},
                "digests": {"0": {"type": "pbkdf2", "keyslots": ["2", "0"], "segments": ["0"], "hash": "sha256",
                                  "iterations": 375027, "salt": "dummy-digest-salt", "digest": "dummy-digest"}},
                "config": {"json_size": "12288", "keyslots_size": "16744448"}}
        lock = {"pcrBank": "sha256", "pcrValues": [{"pcr": 3, "values": ["11" * 32, "22" * 32]}], "nvIndex": 25379136,
                "nvHandle": "dummy-nv-handle", "nvPublic": "dummy-nv-public", "srkHandle": "dummy-srk-handle",
                "pinPublic": "dummy-pin-public", "pinPrivate": "dummy-pin-private"}
        pred = {bank: [{"pcr": 3, "values": ["33", "44"]}, {"pcr": 13, "values": ["55"]}] for bank in ("sha1", "sha256", "sha384", "sha512")}
        return ("== luks\n" + json.dumps(luks, indent=2, separators=(",", ":")) + "== enroll\nSLOT TYPE\n   0 tpm2\n   2 recovery\n"
                "== pcrlock-json\n" + json.dumps(lock, separators=(",", ":")) + "\n\n== credentials\n" + "cd" * 32 +
                "  /boot/loader/credentials/pcrlock.00000000000000000000000000000000.cred\n== predict\n" +
                json.dumps(pred, separators=(",", ":")) + "\n")

    def test_tpm_record_gn7a(self):
        """gn7a's record: "}== enroll" lost both sections ("tokens unread");
        the header is read after other text on its line now, and ht1.sh ends
        luksDump's output with a newline.  PCR 5 is judged on the policy
        (pcrlock.json's PCRs, the token's, the signed policy's), never on
        systemd-pcrlock predict's list."""
        j = FsKdeLinux.judge_mod()
        raw = self.tpm_raw_gn7a()
        self.assertIn("\n}== enroll\n", raw)
        rec = j.gnomeos_tpm_record(raw)
        self.assertEqual(rec[0], "tokens systemd-recovery systemd-tpm2")
        self.assertEqual(rec[1], 'tpm2-token {"keyslots": ["0"], "tpm2-pcr-bank": "sha256", "tpm2-pcrs": [], '
                                 '"tpm2-policy-hash": ["dummy-policy-hash-1", "dummy-policy-hash-2"], "tpm2-primary-alg": "ecc", '
                                 '"tpm2_pcrlock": true, "tpm2_pubkey_pcrs": [11], "type": "systemd-tpm2"}')
        self.assertEqual(rec[2], "pcrlock-json-pcrs [3]")
        self.assertRegex(rec[3], r"^pcrlock-json-sha256 [0-9a-f]{64}$")
        self.assertEqual(rec[4], "credential pcrlock.00000000000000000000000000000000.cred " + "cd" * 32)
        self.assertEqual(rec[5], "predict-pcrs [3, 13]")
        self.assertEqual(len(rec), 6, rec)
        for secret in ("dummy-blob", "dummy-srk", "dummy-pubkey", "dummy-nv", "dummy-pin", "dummy-salt", "dummy-digest"):
            self.assertNotIn(secret, "\n".join(rec))
        self.assertEqual(j.gnomeos_policy("\n".join(rec)),
                         "PCR 5 is not in the policy: the token binds PCRs none, a signed policy over 11, pcrlock true with pcrlock.json's PCRs 3; "
                         "systemd-pcrlock predict: 3 13")
        # With ht1.sh's echo after luksDump: the same record.
        self.assertEqual(j.gnomeos_tpm_record(raw.replace("}== enroll\n", "}\n== enroll\n")), rec)
        with open(os.path.join(HERE, "ht1.sh")) as f:
            self.assertRegex(f.read(), r'(?m)^echo "== luks"; cryptsetup luksDump --dump-json-metadata "\$r" 2>&1; echo$')
        # PCR 5 in predict's list alone isn't in the policy.
        rec2 = j.gnomeos_tpm_record(raw.replace('{"pcr":13,', '{"pcr":5,'))
        self.assertEqual(rec2[5], "predict-pcrs [3, 5]")
        self.assertTrue(j.gnomeos_policy("\n".join(rec2)).startswith("PCR 5 is not in the policy"))
        # Through the command line, as gnomeos_tpm runs it.
        with tempfile.TemporaryDirectory() as t:
            p, q = os.path.join(t, "raw.txt"), os.path.join(t, "rec.txt")
            with open(p, "w") as f:
                f.write(raw)
            r = subprocess.run([sys.executable, "-I", JUDGE, "gnomeos-tpm", p], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stdout), (0, "\n".join(rec) + "\n"), r.stderr)
            with open(q, "w") as f:
                f.write(r.stdout)
            r = subprocess.run([sys.executable, "-I", JUDGE, "gnomeos-policy", q], capture_output=True, text=True)
            self.assertTrue(r.stdout.startswith("PCR 5 is not in the policy"), r.stdout + r.stderr)

    def test_cell_c(self):
        src = {"source-gnomeos-sb.txt": "SecureBoot 1\nSetupMode 0\n", "restored-serial.log": "boot\nlogin:\n", "tpm-raw": self.TPM_RAW,
               "source-tpm-policy.txt": "tokens systemd-recovery systemd-tpm2\n"}
        rep, calls, logs = self.fake("gnomeos_cell_c", {}, source=src, GTPM="tpm", SB="1", JOURNAL="Unlocked with TPM2 token")
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertRegex(rep[0], r"^PASS gnomeos: the restored disk's Secure Boot state is the source's \(SecureBoot 1 SetupMode 0\)")
        self.assertRegex(rep[1], r"^PASS cell c: the restored disk unlocked unattended .*\(Unlocked with TPM2 token\)$")
        self.assertRegex(rep[2], r"^note: gnomeos: restored's TPM policy: PCR 5 is in the policy")
        self.assertEqual(rep[3], "PASS cell c: the kept LUKS2 header's tokens are the source's: systemd-recovery systemd-tpm2")
        bad = dict(src, **{"restored-serial.log": "\x1b[0m\xf0\x9f\x94\x90 Please enter recovery key for disk root: (press TAB for no echo)\n",
                           "source-tpm-policy.txt": "tokens systemd-tpm2\n"})
        rep, _, _ = self.fake("gnomeos_cell_c", {}, source=bad, GTPM="tpm", SB="0")
        self.assertEqual(rep[-1], "rc 0 fails 3", rep)
        self.assertRegex(rep[0], r"^FAIL gnomeos: the restored disk's Secure Boot state")
        self.assertRegex(rep[1], r"^FAIL cell c: the recovery key was asked for \(1 prompts")
        self.assertRegex(rep[3], r"^FAIL cell c: the LUKS2 header's tokens: systemd-recovery systemd-tpm2 \(the source's: systemd-tpm2\)")
        # gnomeos51 (no GTPM): the Secure Boot state alone.
        rep, calls, _ = self.fake("gnomeos_cell_c", {}, source=src, SB="1")
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertEqual(calls, ["ssh SB"])
        # gnomeos51's OVMF without Secure Boot: no SecureBoot nor SetupMode
        # variable, said so; the records are still compared as they are.
        nosb = dict(src, **{"source-gnomeos-sb.txt": "SecureBoot \nSetupMode \n"})
        rep, _, _ = self.fake("gnomeos_cell_c", {}, source=nosb, SB="absent")
        self.assertEqual(rep, ["PASS gnomeos: the restored disk's Secure Boot state is the source's (SecureBoot absent SetupMode absent: "
                               "Secure Boot off (no SecureBoot variable))", "rc 0 fails 0"])
        rep, _, _ = self.fake("gnomeos_cell_c", {}, source=nosb, SB="0")
        self.assertEqual(rep, ["FAIL gnomeos: the restored disk's Secure Boot state: SecureBoot 0 SetupMode 0, the source's SecureBoot absent "
                               "SetupMode absent: Secure Boot off (no SecureBoot variable)", "rc 0 fails 1"])

    # gnomeos_cell_d over a fake guest: vm_up's console asks for the
    # recovery key (NOPROMPT: doesn't), the Secure Boot state is SB/SM, the
    # re-seal's commands exit FAILCMD's status when they match it, the TPM
    # record after the re-seal has CRED_AFTER, and the reboot's console
    # asks again with REPROMPT.
    FAKE_D = r'''
set -uo pipefail
R=$1 HERE=$2 gkey=key ckey=/k gpass=$R/recovery-key fails=0 dst=(dst.qcow2) fw=(--uefi --memory 8192) extra_dst=() GTPM=tpm
mkdir -p "$R/logs" "$R/tmp"; printf 'aaaa-bbbb\n' > "$gpass"; echo v > "$R/logs/source-gnomeos-versions.txt"
say() { echo "$*" >> "$R/report.txt"; }; ok() { say "PASS $*"; }; bad() { say "FAIL $*"; fails=$((fails + 1)); }
GNOMEOS_SB=SB GNOMEOS_TPM=TPM
cp() { if [[ $1 == /usr/share/OVMF/OVMF_VARS_4M.fd ]]; then echo setup > "$2"; else command cp "$@"; fi; }
sshk() { shift; echo "ssh $*" >> "$R/calls"
    case $1 in
        SB) printf 'SecureBoot %s\nSetupMode %s\n' "${SB:-1}" "${SM:-0}" ;;
        TPM) if [[ -f $R/resealed ]]; then printf '== credentials\n%s  /boot/loader/credentials/%s\n' "$(printf 'cd%.0s' {1..32})" "${CRED_AFTER:-pcrlock.x.cred}"; else printf '== credentials\n%s  /boot/loader/credentials/pcrlock.x.cred\n' "$(printf 'ab%.0s' {1..32})"; fi ;;
        "umask 077; cat > /run/bko-ht1-rk") cat > "$R/key-sent" ;;
        *systemd-cryptenroll*) touch "$R/resealed"; [[ ${FAILCMD:-} != cryptenroll ]] || return 3 ;;
        *make-policy*) [[ ${FAILCMD:-} != make-policy ]] || return 1 ;;
        *remove-policy*) [[ ${FAILCMD:-} != remove-policy ]] || { echo "no policy"; return 1; } ;;
        journalctl*) echo "TPM2 token unlocked" ;;
    esac; }
vm_up() { echo "up $*" >> "$R/calls"; [[ -n ${NOPROMPT:-} ]] || printf 'Please enter recovery key for disk root: \n' >> "$2"; printf 'login:\n' >> "$2"; }
vm_wait() { :; }
vm_reboot() { echo reboot >> "$R/calls"; [[ -z ${REPROMPT:-} ]] || printf 'Please enter recovery key for disk root: \n' >> "$R/logs/restored-d-serial.log"; }
vm_down() { echo down >> "$R/calls"; }
eval "$(sed -n '/^bootstate_known() {/,/^}$/p; /^GNOMEOS_PROMPT=/p; /^gnomeos_is() {/p; /^gnomeos_tpm() {/,/^}$/p; /^gnomeos_cell_d() {/,/^}$/p' "$HERE/ht1.sh")"
gnomeos_cell_d; echo "rc $? fails $fails" >> "$R/report.txt"
'''

    def fake_d(self, **env):
        with tempfile.TemporaryDirectory() as t:
            r = os.path.join(t, "r")
            os.makedirs(r)
            p = subprocess.run(["bash", "-c", self.FAKE_D, "fake", r, HERE], capture_output=True, text=True, env=dict(os.environ, **env))
            self.assertEqual(p.stderr, "")
            def rd(n):
                if not os.path.exists(os.path.join(r, n)):
                    return []
                with open(os.path.join(r, n)) as f:
                    return f.read().splitlines()
            return rd("report.txt"), rd("calls"), rd("key-sent"), os.path.exists(os.path.join(r, "restored.tpm"))

    @unittest.skipUnless(sys.platform.startswith("linux"), "the cell's shell runs GNU stat -c (Linux)")
    def test_cell_d(self):
        rep, calls, key, tpm = self.fake_d()
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        fails = [x for x in rep if x.startswith("FAIL")]
        self.assertEqual(fails, [])
        self.assertTrue(tpm)
        self.assertRegex(calls[0], r"^up dst.qcow2 .*/restored-d-serial.log --snapshot --uefi --memory 8192 --tpm .*/restored.tpm --uefi-vars .*/restored-setup-vars.fd$")
        self.assertEqual(key, ["aaaa-bbbb"])   # (no newline: read back as one line, and the file had none)
        self.assertIn("ssh ls /boot/loader >/dev/null 2>&1; /usr/lib/systemd/systemd-pcrlock make-policy --location=770 --pcr=0+1+2+3+4+5+7+11+14+15", calls)
        self.assertIn("ssh ls /boot/loader >/dev/null 2>&1; systemd-cryptenroll --wipe-slot=tpm2 --tpm2-device=auto --unlock-key-file=/run/bko-ht1-rk /dev/disk/by-partlabel/root", calls)
        self.assertLess(calls.index("ssh rm -f /run/bko-ht1-rk"), calls.index("reboot"))
        self.assertEqual(calls[-1], "down")
        self.assertTrue(any(x.startswith("PASS cell d: on a new TPM the recovery key was asked for") for x in rep), rep)
        self.assertTrue(any(x.startswith("PASS cell d: Secure Boot on, out of setup mode") for x in rep), rep)
        self.assertTrue(any(x.startswith("PASS cell d: after the re-seal the restored disk boots unattended") for x in rep), rep)
        self.assertFalse(any("pcrlock credential is as before" in x for x in rep), rep)   # (its SHA-256 changed)
        for env, want in (({"NOPROMPT": "1"}, "FAIL cell d: no recovery key prompt on a new TPM"),
                          ({"SB": "0", "SM": "1"}, "FAIL cell d: SecureBoot 0, SetupMode 1, not 1 and 0"),
                          ({"REPROMPT": "1"}, "FAIL cell d: the boot after the re-seal asked for the recovery key again (1 prompts"),
                          ({"CRED_AFTER": "other.cred"}, "FAIL cell d: no pcrlock credential on the ESP's loader/credentials after the re-seal"),
                          ({"FAILCMD": "cryptenroll"}, "FAIL cell d: the re-seal: systemd-cryptenroll"),
                          ({"FAILCMD": "make-policy"}, "FAIL cell d: the re-seal: /usr/lib/systemd/systemd-pcrlock make-policy")):
            rep, calls, _, _ = self.fake_d(**env)
            self.assertTrue(any(x.startswith(want) for x in rep), (env, rep))
            self.assertIn("ssh rm -f /run/bko-ht1-rk", calls)
            self.assertEqual(calls[-1], "down", (env, calls))
        rep, calls, _, _ = self.fake_d(FAILCMD="remove-policy")
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertTrue(any(x.startswith("note: cell d: /usr/lib/systemd/systemd-pcrlock remove-policy: exit 1") for x in rep), rep)
        rep, calls, _, _ = self.fake_d(HT_GNOMEOS_D_NOSB="1", SB="0", SM="1")
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertIn("--no-secure-boot --tpm", calls[0])
        self.assertTrue(any(x.startswith("PASS cell d: Secure Boot off (HT_GNOMEOS_D_NOSB=1; SetupMode 1)") for x in rep), rep)

    def test_load_check(self):
        for log, want in (("x\ngnomeos: 2 UKIs, each usrhash= a restored slot's root hash (slots A, B); the booted version 51.1-66's UKI is there\n",
                           "PASS load's gnomeos-check passed: 2 UKIs"),
                          ("gnomeos: 2 UKIs, each usrhash= ...\ngnomeos: 1 mismatches between the dump, the restored GPT and the restored ESP\n",
                           "FAIL load's gnomeos-check: gnomeos: 1 mismatches"),
                          ("nothing\n", "FAIL load's log has no gnomeos-check result")):
            rep, _, _ = self.fake("gnomeos_load_check", {}, source={"rebuild-load.log": log})
            self.assertTrue(rep[0].startswith(want), rep)


class RawParts(unittest.TestCase):
    """judge.py rawparts (GN3, GN7): the restored dump's raw GPT partitions
    held to the source's, by PARTUUID: each one's SHA-256, size, image and
    GPT entry; an empty slot its GPT entry only.  And ht1.sh's RAWPARTS_PY,
    the list rawpart_stage holds bko-holt rawpart-stage's lines to."""

    SRC = os.path.join(os.path.dirname(os.path.dirname(HERE)), "holt", "tests", "corpus", "gnomeos51-tpm", "src.json")

    def dump(self):
        with open(self.SRC) as f:
            return json.load(f)

    def run_judge(self, src, dst):
        with tempfile.TemporaryDirectory() as tmp:
            s, d = os.path.join(tmp, "s.json"), os.path.join(tmp, "d.json")
            for p, x in ((s, src), (d, dst)):
                with open(p, "w") as f:
                    json.dump(x, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "rawparts", s, d], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    @staticmethod
    def part(d, label):
        return next(p for disk in d["storage"]["disks"] for p in disk["partitions"] if p.get("partlabel") == label)

    def test_same(self):
        rc, out = self.run_judge(self.dump(), self.dump())
        self.assertEqual(rc, 0, out)
        self.assertIn("0 differences; 4 raw partitions byte for byte the source's (SHA-256 and size)", out)
        self.assertIn("0 empty slots", out)

    def test_differs(self):
        cases = [(lambda d: self.part(d, f"gnomeos_usr_{GN_V1}")["raw_partition"].update(sha256="0" * 64), "raw_partition.sha256"),
                 (lambda d: self.part(d, f"gnomeos_usr_v_{GN_V2}")["raw_partition"].update(size_bytes=1), "raw_partition.size_bytes"),
                 (lambda d: self.part(d, f"gnomeos_usr_{GN_V2}").update(partlabel="gnomeos_usr_x"), "its GPT name"),
                 (lambda d: self.part(d, f"gnomeos_usr_{GN_V2}").update(uuid="bc000000-0000-4000-8000-0000000000ff"), "no raw partition of that PARTUUID"),
                 (lambda d: self.part(d, f"gnomeos_usr_{GN_V2}").pop("raw_partition"), "no raw partition of that PARTUUID"),
                 (lambda d: self.part(d, f"gnomeos_usr_{GN_V2}").update(type="0fc63daf-8483-4772-8e79-3d69d8477de4"), "its type")]
        for change, want in cases:
            d = self.dump()
            change(d)
            rc, out = self.run_judge(self.dump(), d)
            self.assertEqual(rc, 1, (want, out))
            self.assertRegex(out, r"(?m)^DIFF .*" + re.escape(want), want)

    def test_empty_slot(self):
        s = self.dump()
        for label in (f"gnomeos_usr_{GN_V1}", f"gnomeos_usr_v_{GN_V1}"):
            self.part(s, label)["raw_partition"].update(empty=True, image=None, sha256=None)
        rc, out = self.run_judge(s, copy.deepcopy(s))
        self.assertEqual(rc, 0, out)
        self.assertIn("2 raw partitions byte for byte", out)
        self.assertIn(f"2 empty slots, their GPT entries only: gnomeos_usr_v_{GN_V1}, gnomeos_usr_{GN_V1}", out)
        d = copy.deepcopy(s)
        self.part(d, f"gnomeos_usr_{GN_V1}")["raw_partition"].update(empty=False, sha256="0" * 64)
        rc, out = self.run_judge(s, d)
        self.assertEqual(rc, 1, out)
        bad = copy.deepcopy(s)
        self.part(bad, f"gnomeos_usr_{GN_V1}")["raw_partition"].update(sha256="0" * 64)
        rc, out = self.run_judge(bad, bad)
        self.assertEqual(rc, 1, out)
        self.assertIn("an empty slot with an image or a SHA-256", out)

    def test_no_raw_partition(self):
        s = self.dump()
        for disk in s["storage"]["disks"]:
            for p in disk["partitions"]:
                p.pop("raw_partition", None)
        rc, out = self.run_judge(s, s)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF the source's dump has no raw partition", out)

    def test_rawparts_py(self):
        with open(os.path.join(HERE, "ht1.sh")) as f:
            m = re.search(r"^RAWPARTS_PY='(.*?)'$", f.read(), re.S | re.M)
        self.assertIsNotNone(m)
        s = self.dump()
        self.part(s, f"gnomeos_usr_{GN_V1}")["raw_partition"].update(empty=True, image=None, sha256=None)
        with tempfile.TemporaryDirectory() as tmp:
            p = os.path.join(tmp, "s.json")
            with open(p, "w") as f:
                json.dump(s, f)
            r = subprocess.run([sys.executable, "-I", "-c", m[1], p], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = sorted(r.stdout.splitlines())
        self.assertEqual(len(lines), 3, lines)
        self.assertIn("bc000000-0000-4000-8000-000000000003 288358400 4469d4bdeab5fee23a2dcf01c761f94ee6c098947edca7c2794e798b7ef8beb4", lines)

    def test_gnomeos_env(self):
        """ht1.sh's gnomeos_env: the ESP's FAT time option from the dump, as
        load works it out; nothing for a dump that isn't GNOME OS."""
        fake = r'''
set -uo pipefail
R=$1 fails=0
say() { echo "$*" >> "$R/report.txt"; }; bad() { say "FAIL $*"; fails=$((fails + 1)); }
eval "$(sed -n '/^gnomeos_env() {/,/^}$/p' "$2/ht1.sh")"
gnomeos_env; echo "rc $? fails $fails usr ${VM_MOUNT_GNOMEOS_USR:-unset} opts ${VM_MOUNT_GNOMEOS_ESP_OPTS-unset}" >> "$R/report.txt"
'''
        def run(d):
            with tempfile.TemporaryDirectory() as r:
                os.makedirs(os.path.join(r, "dumps"))
                os.makedirs(os.path.join(r, "logs"))
                if d is not None:
                    with open(os.path.join(r, "dumps", "src.json"), "w") as f:
                        json.dump(d, f)
                p = subprocess.run(["bash", "-c", fake, "fake", r, HERE], capture_output=True, text=True)
                self.assertEqual(p.stderr, "")
                with open(os.path.join(r, "report.txt")) as f:
                    return f.read().splitlines()
        rep = run(self.dump())
        self.assertEqual(rep[-1], "rc 0 fails 0 usr no opts tz=UTC", rep)
        self.assertIn("the ESP with -o tz=UTC", rep[0])
        d = self.dump()
        d["storage"]["sys_tz_minuteswest"] = -60
        self.assertEqual(run(d)[-1], "rc 0 fails 0 usr no opts time_offset=60")
        m = next(m for m in d["storage"]["mounts"] if m["target"] == "/boot")
        m["super_options"] += ",tz=UTC"
        self.assertEqual(run(d)[-1], "rc 0 fails 0 usr no opts tz=UTC")
        del d["storage"]["sys_tz_minuteswest"]
        m["super_options"] = "rw"
        self.assertEqual(run(d)[-1], "rc 0 fails 0 usr no opts ")
        d["storage"]["mounts"] = [x for x in d["storage"]["mounts"] if x["target"] != "/boot"]
        rep = run(d)
        self.assertEqual(rep[-1], "rc 1 fails 1 usr unset opts unset")
        self.assertIn("(dumps/src.json): no vfat mount at /boot in the dump", rep[0])
        other = self.dump()
        for disk in other["storage"]["disks"]:
            for p in disk["partitions"]:
                p["partlabel"] = "x"
        self.assertEqual(run(other), ["rc 0 fails 0 usr unset opts unset"])
        self.assertEqual(run(None), ["rc 0 fails 0 usr unset opts unset"])


SLACK_K = "5.15.193"
SLACK_ESP = "boot/efi/EFI"


class FsSlackware(unittest.TestCase):
    """judge.py fs over the Slackware 15.0 restores (S6, docs/design/slackware.md).
    slackware15: load runs lilo -C on lilo.conf.bko-holt (root= by name) and
    removes it, so /etc/lilo.conf stays the source's, the copy is gone, and
    only lilo's map and an MBR backup under the rescue system's device number
    may differ.  slackware15-uefi: ELILO is kept (EFI/Slackware and EFI/BOOT
    held to the source's bytes), mkinitrd remakes /boot/initrd.gz and its
    tree, and each ESP initrd.gz that was its copy must be the new one."""

    judge = Fs.judge
    LILO = {"etc": meta("dir"), "etc/slackware-version": meta("file"), "etc/lilo.conf": meta("file"),
            "boot": meta("dir"), "boot/map": meta("file"), "boot/boot.fe00": meta("file"),
            f"boot/vmlinuz-huge-{SLACK_K}": meta("file"), "boot/vmlinuz": meta("symlink", target=f"vmlinuz-huge-{SLACK_K}"),
            "var/log": meta("dir")}
    ESP = SLACK_ESP
    UEFI = {"etc": meta("dir"), "etc/slackware-version": meta("file"),
            "boot": meta("dir"), f"boot/vmlinuz-generic-{SLACK_K}": meta("file", sha256="k1", size=9),
            "boot/initrd.gz": meta("file", sha256="i1", size=7), "boot/initrd-tree": meta("dir"),
            "boot/initrd-tree/init": meta("file"), "boot/initrd-tree/rootdev": meta("file"),
            "boot/efi": meta("dir"), SLACK_ESP: meta("dir"),
            **{f"{SLACK_ESP}/{d}": meta("dir") for d in ("Slackware", "BOOT")},
            **{f"{SLACK_ESP}/{d}/{f}": meta("file") for d, f in (("Slackware", "elilo.efi"), ("BOOT", "BOOTX64.EFI"))},
            **{f"{SLACK_ESP}/{d}/elilo.conf": meta("file", sha256="c1") for d in ("Slackware", "BOOT")},
            **{f"{SLACK_ESP}/{d}/vmlinuz": meta("file", sha256="k1", size=9) for d in ("Slackware", "BOOT")},
            **{f"{SLACK_ESP}/{d}/initrd.gz": meta("file", sha256="i1", size=7) for d in ("Slackware", "BOOT")},
            "var/log": meta("dir")}
    INITRDS = [f"{SLACK_ESP}/BOOT/initrd.gz", f"{SLACK_ESP}/Slackware/initrd.gz"]

    def remade(self, src=None):
        """What load leaves on slackware15-uefi: /boot/initrd.gz and its tree
        remade, and copied over both ESP initrd.gz (cp, touch -r)."""
        a = copy.deepcopy(src or self.UEFI)
        new = {"sha256": "i2", "size": 8, "mtime": 5}
        a["boot/initrd.gz"].update(new)
        a["boot/initrd-tree/rootdev"].update(sha256="cd", mtime=5)
        del a["boot/initrd-tree/init"]
        a["boot/initrd-tree"]["mtime"] = 5
        a["boot"]["mtime"] = 5
        for p in self.INITRDS:
            a[p].update(new)
        a["var/log/bko-holt"] = meta("dir")
        a["var/log/bko-holt/load.log"] = meta("file")
        a["var/log"]["mtime"] = 5
        return a

    def lilo_ran(self):
        a = copy.deepcopy(self.LILO)
        a["boot/map"].update(sha256="cd", mtime=5)
        a["boot/boot.fd00"] = meta("file")
        a["boot"]["mtime"] = 5
        a["etc"]["mtime"] = 5
        return a

    def test_lilo_run_passes(self):
        rc, out = self.judge(self.LILO, self.lilo_ran())
        self.assertEqual(rc, 0, out)
        self.assertIn("boot stage (lilo writes its map: the restored kernels' sectors): 2: boot/map, boot/map", out)   # (content, mtime)
        self.assertIn("boot stage (lilo backs up the MBR it replaces as /boot/boot.MMmm, named by the disk's device number in the rescue system): 1: boot/boot.fd00", out)
        self.assertIn("boot stage (load writes etc/lilo.conf.bko-holt for lilo -C, then removes it): 1: etc", out)
        self.assertIn("LILO: etc/lilo.conf held to the source's bytes, no etc/lilo.conf.bko-holt left behind", out)

    def test_lilo_copy_left_behind(self):
        a = self.lilo_ran()
        a["etc/lilo.conf.bko-holt"] = meta("file")
        rc, out = self.judge(self.LILO, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF left behind by load (lilo's copy of lilo.conf): 1: etc/lilo.conf.bko-holt", out)
        self.assertNotIn("DIFF extra", out)

    def test_lilo_conf_and_kernel_held(self):
        a = self.lilo_ran()
        a["etc/lilo.conf"].update(sha256="cd")
        a[f"boot/vmlinuz-huge-{SLACK_K}"].update(sha256="cd")
        a["boot/boot.fe00"].update(sha256="cd")
        rc, out = self.judge(self.LILO, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 3: boot/boot.fe00, boot/vmlinuz-huge-{SLACK_K}, etc/lilo.conf", out)

    def test_etc_mtime_without_lilo_counts(self):
        src = {p: m for p, m in self.LILO.items() if p != "boot/map"}
        a = copy.deepcopy(src)
        a["etc"]["mtime"] = 5
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF mtime (dirs): 1: etc", out)
        self.assertNotIn("LILO:", out)

    def test_elilo_remade_initrd_passes(self):
        rc, out = self.judge(self.UEFI, self.remade())
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("boot stage (load runs the source's mkinitrd command again: /boot/initrd.gz): 2: boot/initrd.gz, boot/initrd.gz", out)
        self.assertIn("boot stage (mkinitrd remakes its tree, /boot/initrd-tree (its -c clears it first; its library links too)): 4: boot/initrd-tree/init, boot/initrd-tree, boot/initrd-tree/rootdev, boot/initrd-tree/rootdev", out)
        self.assertIn(f"boot stage (load copies the remade /boot/initrd.gz over the ESP's (as eliloconfig does)): 4: {self.INITRDS[0]}", out)
        self.assertIn("ELILO kept: 9 paths of EFI/Slackware and EFI/BOOT held to the source's bytes; 2 ESP initrd.gz", out)

    def test_mkinitrd_tree_symlinks_remade_pass(self):
        """mkinitrd -c remakes the tree's library links (lib64/libc.so.6 and
        the like) with new times: the tree's rule covers them, and nothing
        outside the tree."""
        src = copy.deepcopy(self.UEFI)
        src["boot/initrd-tree/lib64"] = meta("dir")
        src["boot/initrd-tree/lib64/libc.so.6"] = meta("symlink", target="libc-2.33.so")
        src["etc/localtime"] = meta("symlink", target="/usr/share/zoneinfo/UTC")
        a = self.remade(src)
        a["boot/initrd-tree/lib64/libc.so.6"]["mtime"] = 5
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        a["etc/localtime"]["mtime"] = 5
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF mtime (symlinks): 1: etc/localtime", out)

    def test_elilo_files_held(self):
        """grub-install's ESP rule must not excuse ELILO, its elilo.conf or
        the ESP's kernel; nor an EFI/BOOT the boot stage made up."""
        for p in (f"{self.ESP}/Slackware/elilo.efi", f"{self.ESP}/BOOT/BOOTX64.EFI", f"{self.ESP}/BOOT/elilo.conf",
                  f"{self.ESP}/Slackware/elilo.conf", f"{self.ESP}/Slackware/vmlinuz", f"{self.ESP}/BOOT/vmlinuz"):
            a = self.remade()
            a[p].update(sha256="cd", mtime=6)
            rc, out = self.judge(self.UEFI, a)
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF content: 1: {p}", out)
            self.assertIn(f"DIFF mtime: 1: {p}", out)
        a = self.remade()
        a[f"{self.ESP}/BOOT/grubx64.efi"] = meta("file")
        rc, out = self.judge(self.UEFI, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF extra: 1: {self.ESP}/BOOT/grubx64.efi", out)

    def test_esp_initrd_must_be_the_remade_one(self):
        a = self.remade()
        a[self.INITRDS[1]].update(sha256="i3")
        rc, out = self.judge(self.UEFI, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF not the restored boot/initrd.gz's bytes (ELILO's initrd on the ESP, a copy of it on the source): 1: {self.INITRDS[1]}", out)

    def test_esp_initrd_left_as_restored_counts(self):
        """Load didn't copy the remade initrd: the ESP's is the source's, no
        longer /boot/initrd.gz's."""
        a = self.remade()
        for p in self.INITRDS:
            a[p] = copy.deepcopy(self.UEFI[p])
        rc, out = self.judge(self.UEFI, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF not the restored boot/initrd.gz's bytes (ELILO's initrd on the ESP, a copy of it on the source): 2: {', '.join(self.INITRDS)}", out)

    def test_esp_initrd_that_was_no_copy_is_held(self):
        src = copy.deepcopy(self.UEFI)
        src[self.INITRDS[0]].update(sha256="old")
        a = self.remade(src)
        a[self.INITRDS[0]] = copy.deepcopy(src[self.INITRDS[0]])
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 0, out)
        self.assertIn("1 ESP initrd.gz (copies of /boot/initrd.gz on the source)", out)
        a[self.INITRDS[0]].update(sha256="i2", size=8, mtime=5)
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.INITRDS[0]}", out)

    def test_esp_initrd_missing_counts(self):
        a = self.remade()
        del a[self.INITRDS[0]]
        rc, out = self.judge(self.UEFI, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {self.INITRDS[0]}", out)

    def test_the_source_must_have_elilos_files(self):
        src = {p: m for p, m in self.UEFI.items() if p not in (f"{self.ESP}/Slackware/vmlinuz", f"{self.ESP}/BOOT/BOOTX64.EFI")}
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF not in the source's record (ELILO's files on the ESP): 2: {self.ESP}/Slackware/vmlinuz, {self.ESP}/BOOT/BOOTX64.EFI", out)

    def test_other_esps_keep_grub_installs_rule(self):
        """No ELILO on the ESP (a GRUB machine's EFI/BOOT): grub-install's
        rule still excuses it, and mkinitrd's rules need Slackware."""
        src = {"boot": meta("dir"), "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"), "boot/efi/EFI/BOOT": meta("dir"),
               "boot/efi/EFI/void/grubx64.efi": meta("file"), **GRUB_EFI,
               "boot/efi/EFI/BOOT/BOOTX64.EFI": meta("file"), "boot/initrd.gz": meta("file")}
        a = copy.deepcopy(src)
        a["boot/efi/EFI/BOOT/BOOTX64.EFI"].update(sha256="cd")
        a[CORE].update(sha256="cd")
        a["boot/initrd.gz"].update(sha256="cd")
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: boot/initrd.gz", out)
        self.assertNotIn("ELILO", out)
        self.assertIn(ESP_GRUB, out)


VANILLA_K = "7.3.3+deb14-amd64"



PCLOS_K = "6.18.66-pclos1"
PCLOS_ESP = "boot/EFI/EFI"


class FsPclinuxos(unittest.TestCase):
    """judge.py fs over PCLinuxOS restores (docs/design/pclinuxos.md,
    HoltTest1).  UEFI: GRUB 2 without shim, the ESP at /boot/EFI, its
    grubx64.efi written again and the fallback's copy of it renewed, the rest
    of the ESP the source's.  BIOS: i386-pc and core.img, install.sh.  Both:
    mkinitrd's /boot/initrd-K.img, grub.cfg, load's log; grubenv held."""

    judge = Fs.judge
    BOTH = {"etc": meta("dir"), "etc/pclinuxos-release": meta("file"), "etc/issue": meta("file"), "var/lib/random-seed": meta("file"),
            "boot": meta("dir"), f"boot/vmlinuz-{PCLOS_K}": meta("file", sha256="k1"), f"boot/initrd-{PCLOS_K}.img": meta("file", sha256="i1"),
            "boot/initrd.img": meta("symlink", target=f"initrd-{PCLOS_K}.img"),
            "boot/grub2": meta("dir"), "boot/grub2/grub.cfg": meta("file", sha256="c1"), "boot/grub2/grubenv": meta("file", sha256="e1"),
            "boot/grub2/install.sh": meta("file", sha256="s1"), "boot/EFI": meta("dir"), PCLOS_ESP: meta("dir"), "var/log": meta("dir")}
    UEFI = {**BOTH, f"{PCLOS_ESP}/pclinuxos": meta("dir"), f"{PCLOS_ESP}/pclinuxos/grubx64.efi": meta("file", sha256="g1", size=9),
            f"{PCLOS_ESP}/BOOT": meta("dir"), f"{PCLOS_ESP}/BOOT/BOOTX64.EFI": meta("file", sha256="g1", size=9),
            "boot/EFI/System Volume Information": meta("dir")}
    BIOS = {**BOTH, "boot/grub2/i386-pc": meta("dir"), "boot/grub2/i386-pc/core.img": meta("file", sha256="m1"),
            "boot/grub2/i386-pc/normal.mod": meta("file"), "usr/lib/grub/i386-pc/normal.mod": meta("file", sha256="new")}
    FALLBACK = f"{PCLOS_ESP}/BOOT/BOOTX64.EFI"
    GRUB = f"{PCLOS_ESP}/pclinuxos/grubx64.efi"

    def restored(self, src):
        """What load's boot stage leaves."""
        a = copy.deepcopy(src)
        for p in (f"boot/initrd-{PCLOS_K}.img", "boot/grub2/grub.cfg", "boot/grub2/install.sh", "boot/grub2/i386-pc/core.img", "boot/grub2/i386-pc/normal.mod"):
            if p in a and (p != "boot/grub2/install.sh" or "boot/grub2/i386-pc" in a):   # (which names the disk on BIOS only)
                a[p].update(sha256="new", mtime=5)
        for p in ("boot", "boot/grub2", "boot/grub2/i386-pc", "tmp", "var/log", PCLOS_ESP, f"{PCLOS_ESP}/pclinuxos"):
            if p in a:
                a[p]["mtime"] = 5
        for p in (self.GRUB, self.FALLBACK):
            if p in a:
                a[p].update(sha256="g2", size=10, mtime=5)
        a["var/log/bko-holt"] = meta("dir")
        a["var/log/bko-holt/load.log"] = meta("file")
        return a

    def test_uefi_passes(self):
        rc, out = self.judge(self.UEFI, self.restored(self.UEFI))
        self.assertEqual(rc, 0, out)
        self.assertIn("PCLinuxOS: the ESP at /boot/EFI held to the source's but EFI/pclinuxos/grubx64.efi and 1 renewed fallback copies of it; boot/grub2/grubenv held", out)
        self.assertIn(f"grub2-install writes GRUB in the ESP at /boot/EFI (PCLinuxOS)): 2: {self.GRUB}", out)
        self.assertIn(f"load renews GRUB's fallback copy, EFI/BOOT/BOOTX64.EFI, after grub2-install in the ESP at /boot/EFI (PCLinuxOS)): 2: {self.FALLBACK}", out)

    def test_bios_passes(self):
        rc, out = self.judge(self.BIOS, self.restored(self.BIOS))
        self.assertEqual(rc, 0, out)
        self.assertIn("0 renewed fallback copies", out)
        self.assertNotIn("not in the source's record", out)

    def test_fallback_not_renewed(self):
        a = self.restored(self.UEFI)
        a[self.FALLBACK] = copy.deepcopy(self.UEFI[self.FALLBACK])
        rc, out = self.judge(self.UEFI, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF not the restored grubx64.efi's bytes (PCLinuxOS's fallback loader, a copy of it on the source): 1: {self.FALLBACK}", out)

    def test_fallback_that_was_no_copy_is_held(self):
        src = copy.deepcopy(self.UEFI)
        src[self.FALLBACK].update(sha256="other")
        a = self.restored(src)
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.FALLBACK}", out)
        a[self.FALLBACK] = copy.deepcopy(src[self.FALLBACK])
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 0, out)

    def test_a_missing_fallback_counts(self):
        a = self.restored(self.UEFI)
        del a[self.FALLBACK]
        rc, out = self.judge(self.UEFI, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {self.FALLBACK}", out)

    def test_the_rest_of_the_esp_is_held(self):
        a = self.restored(self.UEFI)
        a[f"{PCLOS_ESP}/pclinuxos/grub.cfg"] = meta("file")
        a["boot/EFI/System Volume Information"]["mode"] = 0o700
        rc, out = self.judge(self.UEFI, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF extra: 1: {PCLOS_ESP}/pclinuxos/grub.cfg", out)
        self.assertIn("DIFF mode: 1: boot/EFI/System Volume Information", out)

    def test_grubenv_is_held(self):
        for src in (self.UEFI, self.BIOS):
            a = self.restored(src)
            a["boot/grub2/grubenv"].update(mtime=5)
            rc, out = self.judge(src, a)
            self.assertEqual(rc, 0, out)
            a["boot/grub2/grubenv"].update(sha256="e2")
            rc, out = self.judge(src, a)
            self.assertEqual(rc, 1, out)
            self.assertIn("DIFF not the source's bytes (PCLinuxOS's grubenv, its saved_entry): 1: boot/grub2/grubenv", out)

    def test_rc_sysinits_files_and_the_kernel_count(self):
        """No excuse for what rc.sysinit rewrites: the records are of disks at rest."""
        a = self.restored(self.BIOS)
        for p in ("etc/issue", "var/lib/random-seed", f"boot/vmlinuz-{PCLOS_K}"):
            a[p].update(sha256="cd")
        rc, out = self.judge(self.BIOS, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 3: boot/vmlinuz-{PCLOS_K}, etc/issue, var/lib/random-seed", out)

    def test_the_source_must_have_grub(self):
        src = {p: m for p, m in self.UEFI.items() if p != self.GRUB}
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF not in the source's record (PCLinuxOS's GRUB on the ESP): 1: {self.GRUB}", out)

    def test_another_system_gets_none_of_it(self):
        src = {p: m for p, m in self.UEFI.items() if p != "etc/pclinuxos-release"}
        rc, out = self.judge(src, self.restored(src))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 2: {self.FALLBACK}, {self.GRUB}", out)
        self.assertNotIn("PCLinuxOS", out)


class FsAbroot(unittest.TestCase):
    """judge.py fs over a Vanilla OS 3 restore (V7): load's boot stage
    regenerates nothing, so the master grub.cfg and grub.cfg.future, both
    roots' abroot.cfg, kernels and initramfs in the init LV, and the ESP's
    EFI/vanilla and EFI/BOOT must be the source's; var/log/bko-holt is
    load's."""

    K = VANILLA_K
    BOOT = ["boot/grub/grub.cfg", "boot/grub/grub.cfg.future",
            *[f"boot/init/{r}/{f}" for r in ("vos-a", "vos-b") for f in ("abroot.cfg", f"vmlinuz-{VANILLA_K}", f"initrd.img-{VANILLA_K}", f"config-{VANILLA_K}", f"System.map-{VANILLA_K}")],
            *[f"boot/efi/EFI/vanilla/{f}" for f in ("shimx64.efi", "grubx64.efi", "mmx64.efi", "fbx64.efi", "BOOTX64.CSV", "grub.cfg")],
            *[f"boot/efi/EFI/BOOT/{f}" for f in ("BOOTX64.EFI", "grubx64.efi", "mmx64.efi", "grub.cfg")]]
    SRC = {"boot": meta("dir"), "boot/grub": meta("dir"), "boot/grub/grubenv": meta("file"), "boot/init": meta("dir"),
           "boot/init/vos-a": meta("dir"), "boot/init/vos-b": meta("dir"), "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"),
           "boot/efi/EFI/vanilla": meta("dir"), "boot/efi/EFI/BOOT": meta("dir"), "var": meta("dir"), "var/log": meta("dir"),
           **{p: meta("file") for p in BOOT}}

    judge = Fs.judge

    def changed(self, src, changes):
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def test_the_boot_stages_log_only(self):
        a = copy.deepcopy(self.SRC)
        a["var/log/bko-holt"] = meta("dir")
        a["var/log/bko-holt/load.log"] = meta("file")
        a["var/log"]["mtime"] = 2
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("load's own log, copied in by the boot stage", out)
        self.assertIn(f"ABRoot kept: {len(self.BOOT) + 2} paths", out)

    def test_every_boot_file_must_be_the_sources(self):
        """A grub-install, update-grub, update-initramfs or a rewritten
        abroot.cfg on any of them: no ESP or /boot rule excuses it."""
        for p in self.BOOT:
            rc, out = self.changed(self.SRC, {p: {"sha256": "cd", "mtime": 2}})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF content: 1: {p}", out)
            self.assertIn(" 0 from the boot stage", out)
        rc, out = self.changed(self.SRC, {"boot/efi/EFI/vanilla": {"mtime": 2}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF mtime (dirs): 1: boot/efi/EFI/vanilla", out)

    def test_a_missing_or_extra_file_counts(self):
        a = copy.deepcopy(self.SRC)
        del a["boot/grub/grub.cfg.future"]
        a["boot/efi/EFI/BOOT/fbx64.efi"] = meta("file")
        a[f"boot/init/vos-a/initrd.img-{self.K}.bak"] = meta("file")
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 1: boot/grub/grub.cfg.future", out)
        self.assertIn("DIFF extra: 2:", out)

    def test_the_boot_files_must_be_in_the_sources_record(self):
        src = {p: m for p, m in self.SRC.items() if p not in ("boot/grub/grub.cfg", f"boot/init/vos-b/vmlinuz-{self.K}")}
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF not in the source's record (ABRoot's boot files): 2: boot/grub/grub.cfg, boot/init/vos-b/vmlinuz-*", out)

    def test_grubenv_and_other_systems_keep_their_rules(self):
        """grubenv's bytes count as everywhere (GRUB writes it at a boot, and
        both records are of disks at rest); without an abroot.cfg in
        boot/init/ the ESP is grub-install's to rewrite."""
        rc, out = self.changed(self.SRC, {"boot/grub/grubenv": {"sha256": "cd"}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: boot/grub/grubenv", out)
        src = {**{p: m for p, m in self.SRC.items() if not p.startswith("boot/init/")}, **GRUB_EFI}
        rc, out = self.changed(src, {"boot/efi/EFI/vanilla/grubx64.efi": {"sha256": "cd"}, CORE: {"sha256": "cd"}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("ABRoot", out)
        self.assertIn(ESP_GRUB, out)


class CmdlineNewline(unittest.TestCase):
    """bko-holt before 6b752c0d kept /proc/cmdline's trailing newline on the
    last word, its picked storage value and boot.ostree.karg: an older
    source dump against a fresh restored one is the same boot.  Its twins,
    a real change, still count."""

    judge = Geli.judge
    DEP = "/ostree/deploy/default/deploy/abc.0"
    KARG = "/ostree/boot.1/default/abc/0"

    def guest(self, words, storage, ostree=None):
        d = dump([disk("vda", 16 * GIB, [part("vda1", 1, 2048, 2097152, ext4(1 * GIB), gpt=True)], gpt=True)])
        d["boot"] = {"cmdline": {"raw": " ".join(words).strip(), "words": list(words), "storage": dict(storage)}}
        if ostree is not None:
            d["boot"]["ostree"] = ostree
        return d

    def ostree(self, karg, booted):
        return {"booted": True, "karg": karg, "stateroot": "default" if booted else None,
                "booted_deployment": self.DEP if booted else None,
                "deployments": [{"stateroot": "default", "path": self.DEP, "booted": booted}]}

    def test_last_words_value(self):
        st = {"root": "UUID=x", "resume_offset": "1625636"}
        old = self.guest(["root=UUID=x", "rw", "resume_offset=1625636\n"], dict(st, resume_offset="1625636\n"))
        new = self.guest(["root=UUID=x", "rw", "resume_offset=1625636"], st)
        rc, out = self.judge(old, new)
        self.assertEqual(rc, 0, out)
        self.assertIn("/proc/cmdline's trailing newline (older bko-holt's dump) dropped from the source boot.cmdline", out)
        rc, out = self.judge(old, self.guest(["root=UUID=x", "rw", "resume_offset=99"], dict(st, resume_offset="99")))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF boot.cmdline.storage.resume_offset", out)

    def test_bare_last_word_picked_now(self):
        old = self.guest(["root=UUID=x", "ro\n"], {"root": "UUID=x"})
        rc, out = self.judge(old, self.guest(["root=UUID=x", "ro"], {"root": "UUID=x", "ro": ""}))
        self.assertEqual(rc, 0, out)
        self.assertIn("filled in from the other dump: source boot.cmdline.storage.ro", out)
        # The restored boot's own word is rw: both its word and its storage count.
        rc, out = self.judge(old, self.guest(["root=UUID=x", "rw"], {"root": "UUID=x", "rw": ""}))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF boot.cmdline.words.1", out)
        self.assertIn("DIFF boot.cmdline.storage.rw", out)
        # ro picked into storage with no ro among the words: not filled in.
        rc, out = self.judge(old, self.guest(["root=UUID=x", "ro"], {"root": "UUID=x", "ro": "", "rw": ""}))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF boot.cmdline.storage.rw", out)

    def test_ostree_karg_unresolved(self):
        words, st = ["root=UUID=x", "rw", f"ostree={self.KARG}"], {"root": "UUID=x", "rw": ""}
        old = self.guest(words[:-1] + [words[-1] + "\n"], st, self.ostree(self.KARG + "\n", False))
        rc, out = self.judge(old, self.guest(words, st, self.ostree(self.KARG, True)))
        self.assertEqual(rc, 0, out)
        self.assertIn("source boot.ostree's booted deployment", out)
        # Another deployment booted: its karg differs, and nothing is filled in.
        other = self.ostree("/ostree/boot.1/default/def/0", True)
        rc, out = self.judge(old, self.guest(words[:-1] + ["ostree=/ostree/boot.1/default/def/0"], st, other))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF boot.ostree.karg", out)
        self.assertIn("DIFF boot.ostree.booted_deployment", out)


def btrfs_root_guest():
    """/boot, swap, and a btrfs root with @ on / and @home on /home (Fedora's
    layout), booted with rootflags=subvol=@: the source of a --reformat."""
    root = 27260928
    fs = btrfs(root * 512, "dddddddd-dddd-4ddd-8ddd-dddddddddddd")
    fs["label"] = "fedora"
    d = dump([disk("vda", 16 * GIB, [
        part("vda1", 1, 2048, 2097152, ext4(1 * GIB, "77777777-7777-4777-8777-777777777777"), mounted_at=["/boot"]),
        part("vda2", 2, 2099200, 4194304, swap(2 * GIB)),
        part("vda3", 3, 6293504, root, fs, mounted_at=["/", "/home"]),
    ])])
    u = "UUID=dddddddd-dddd-4ddd-8ddd-dddddddddddd"
    d["storage"]["fstab"] = [
        {"spec": u, "file": "/", "type": "btrfs", "options": "subvol=@,compress=zstd:1,noatime", "freq": 0, "passno": 0, "resolves_to": "vda3"},
        {"spec": "UUID=77777777-7777-4777-8777-777777777777", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 1, "passno": 2, "resolves_to": "vda1"},
        {"spec": u, "file": "/home", "type": "btrfs", "options": "subvol=@home,compress=zstd:1", "freq": 0, "passno": 0, "resolves_to": "vda3"},
        {"spec": "UUID=55555555-5555-4555-8555-555555555555", "file": "none", "type": "swap", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda2"},
    ]
    d["storage"]["mounts"] = [
        {"target": "/", "source": "/dev/vda3", "fstype": "btrfs", "device": "vda3", "root": "/@", "options": "rw,noatime",
         "super_options": "rw,compress=zstd:1,space_cache=v2,subvolid=256,subvol=/@"},
        {"target": "/boot", "source": "/dev/vda1", "fstype": "ext4", "device": "vda1", "root": "/", "options": "rw,relatime", "super_options": "rw"},
        {"target": "/home", "source": "/dev/vda3", "fstype": "btrfs", "device": "vda3", "root": "/@home", "options": "rw,relatime",
         "super_options": "rw,compress=zstd:1,space_cache=v2,subvolid=257,subvol=/@home"},
    ]
    d["storage"]["backup_sources"] = [
        {"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/@"},
        {"path": "/boot", "from": "/boot", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": None},
        {"path": "/home", "from": "/home", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/@home"},
    ]
    d["storage"]["btrfs"] = [{"uuid": "dddddddd-dddd-4ddd-8ddd-dddddddddddd", "label": "fedora", "devices": ["vda3"],
                              "mounted_subvolumes": [{"target": "/", "subvol": "/@"}, {"target": "/home", "subvol": "/@home"}],
                              "subvolumes": [{"id": 256, "path": "<FS_TREE>/@", "parent_uuid": None, "readonly": False},
                                             {"id": 257, "path": "<FS_TREE>/@home", "parent_uuid": None, "readonly": False}]}]
    line = f"root={u} ro rootflags=subvol=@ console=ttyS0"
    d["boot"] = {"cmdline": {"raw": f"BOOT_IMAGE=/vmlinuz-7 {line}", "words": ["BOOT_IMAGE=/vmlinuz-7", *line.split()[:-1], "console=ttyS0\n"],
                             "storage": {"BOOT_IMAGE": "/vmlinuz-7", "root": u, "rootflags": "subvol=@"}},
                 "kernel_cmdline_file": line,
                 "grub": {"grub_cfg": {"entries": ["Fedora Linux"], "default_linux": f"/vmlinuz-7 {line}", "default_initrd": "/initramfs-7.img"}},
                 "systemd_boot": {"entries": [{"file": "x-7.conf", "options": line}]}}
    return d


def reformatted(src, to="ext4"):
    """SRC's btrfs root as load --reformat /=TO leaves it, booted."""
    d = copy.deepcopy(src)
    st = d["storage"]
    p = st["disks"][0]["partitions"][2]
    size = p["size_bytes"]
    p["content"] = dict({"ext4": ext4, "xfs": xfs, "btrfs": btrfs}[to](size, "dddddddd-dddd-4ddd-8ddd-dddddddddddd"), label="fedora")
    p["mounted_at"] = ["/"]
    st["fstab"] = [e for e in st["fstab"] if e["file"] != "/home"]
    st["fstab"][0].update(type=to, options="noatime", passno=1 if to == "ext4" else 0)
    st["mounts"] = [m for m in st["mounts"] if m["target"] != "/home"]
    # A new btrfs: load mounts its top level, subvol=/ (no subvolumes).
    st["mounts"][0].update(fstype=to, root="/", super_options="rw,space_cache=v2,subvolid=5,subvol=/" if to == "btrfs" else "rw")
    st["backup_sources"] = [b for b in st["backup_sources"] if b["path"] != "/home"]
    st["backup_sources"][0].update(fstype=to, subvol="/" if to == "btrfs" else None)
    st["btrfs"] = [] if to != "btrfs" else [{"uuid": "dddddddd-dddd-4ddd-8ddd-dddddddddddd", "label": "fedora", "devices": ["vda3"],
                                             "mounted_subvolumes": [{"target": "/", "subvol": "/"}], "subvolumes": []}]
    u = "UUID=dddddddd-dddd-4ddd-8ddd-dddddddddddd"
    line = f"root={u} ro console=ttyS0"
    b = d["boot"]
    b["cmdline"] = {"raw": f"BOOT_IMAGE=/vmlinuz-7 {line}", "words": ["BOOT_IMAGE=/vmlinuz-7", *line.split()[:-1], "console=ttyS0\n"],
                    "storage": {"BOOT_IMAGE": "/vmlinuz-7", "root": u}}
    b["kernel_cmdline_file"] = line
    b["grub"]["grub_cfg"]["default_linux"] = f"/vmlinuz-7 {line}"
    b["systemd_boot"]["entries"][0]["options"] = line
    return d


class Reformat(unittest.TestCase):
    """judge.py --reformat MOUNT=TYPE over a btrfs root made ext4 or XFS
    (docs/design/reformat.md), and its twins: what load wouldn't have done."""

    judge = Fit.judge

    def good(self, src, dst, *args):
        rc, out = self.judge(src, dst, *args)
        self.assertEqual(rc, 0, out)
        return out

    def bad(self, src, dst, *args):
        rc, out = self.judge(src, dst, *args)
        self.assertEqual(rc, 1, out)
        return out

    def test_onto_ext4(self):
        src = btrfs_root_guest()
        out = self.good(src, reformatted(src), "--reformat", "/=ext4")
        self.assertIn("folded into /: /home", out)

    def test_onto_xfs(self):
        src = btrfs_root_guest()
        self.good(src, reformatted(src, "xfs"), "--reformat", "/=xfs")

    def test_onto_btrfs(self):
        """A new btrfs's / (no subvolumes, its top level mounted): its
        backup source's subvol is "/", as the dump of any plain btrfs root
        says (subvol=/ in its mount's options), the source's null or /@."""
        src = btrfs_root_guest()
        self.good(src, reformatted(src, "btrfs"), "--reformat", "/=btrfs")
        dst = reformatted(src, "btrfs")
        dst["storage"]["backup_sources"][0]["subvol"] = None
        self.assertIn("DIFF storage.backup_sources.0.subvol", self.bad(src, dst, "--reformat", "/=btrfs"))
        dst = reformatted(src, "btrfs")
        dst["storage"]["backup_sources"][0]["subvol"] = "/@"
        self.assertIn("DIFF storage.backup_sources.0.subvol", self.bad(src, dst, "--reformat", "/=btrfs"))
        # Off btrfs a backup source has no subvol.
        dst = reformatted(src)
        dst["storage"]["backup_sources"][0]["subvol"] = "/"
        self.assertIn("DIFF storage.backup_sources.0.subvol", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_without_the_flag_it_differs(self):
        src = btrfs_root_guest()
        self.bad(src, reformatted(src))

    def test_slackware_mkinitrd_command(self):
        """Slackware's mkinitrd (8ff49dc): the initrd remade with -f and -m's
        root module the new type's, the rest of the command as it was."""
        def mk(line):
            return {"generator": "mkinitrd", "evidence": ["/boot/initrd.gz exists", f'/boot/initrd-tree/command_line says "{line}"'],
                    "mkinitrd": {"command_line": line, "kernels": ["5.15.19"], "output": "/boot/initrd.gz"}}
        old = "/sbin/mkinitrd -c -k 5.15.19 -f btrfs -r /dev/vda3 -m virtio_blk:btrfs -u -o /boot/initrd.gz"
        new = "/sbin/mkinitrd -c -k 5.15.19 -f ext4 -r /dev/vda3 -m virtio_blk:ext4 -u -o /boot/initrd.gz"
        src = btrfs_root_guest()
        src.setdefault("boot", {})["initramfs"] = mk(old)
        dst = reformatted(src)
        dst["boot"]["initramfs"] = mk(new)
        self.assertIn("mkinitrd's command line with -f ext4", self.good(src, dst, "--reformat", "/=ext4"))
        dst["boot"]["initramfs"] = mk(old)
        self.assertIn("DIFF boot.initramfs.mkinitrd.command_line", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_wrong_type(self):
        src = btrfs_root_guest()
        out = self.bad(src, reformatted(src, "xfs"), "--reformat", "/=ext4")
        self.assertIn("DIFF reformat: --reformat /=ext4: vda3's filesystem dddddddd-dddd-4ddd-8ddd-dddddddddddd is xfs, not ext4", out)

    def test_new_uuid(self):
        src = btrfs_root_guest()
        dst = reformatted(src)
        dst["storage"]["disks"][0]["partitions"][2]["content"]["uuid"] = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee"
        self.assertIn("no filesystem with the source's UUID", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_label_lost(self):
        src = btrfs_root_guest()
        dst = reformatted(src)
        dst["storage"]["disks"][0]["partitions"][2]["content"]["label"] = None
        self.assertIn("DIFF storage.disks.0.partitions.2.content.label", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_fstab_options_kept_the_subvolume(self):
        src = btrfs_root_guest()
        dst = reformatted(src)
        dst["storage"]["fstab"][0]["options"] = "subvol=@,noatime"
        self.assertIn("DIFF storage.fstab.0.options", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_fstab_wrong_pass(self):
        src = btrfs_root_guest()
        dst = reformatted(src)
        dst["storage"]["fstab"][0]["passno"] = 0
        self.assertIn("DIFF storage.fstab.0.passno", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_home_not_folded(self):
        src = btrfs_root_guest()
        dst = reformatted(src)
        dst["storage"]["fstab"].insert(2, copy.deepcopy(src["storage"]["fstab"][2]))
        self.bad(src, dst, "--reformat", "/=ext4")

    def test_rootflags_left_on_a_loader_entry(self):
        src = btrfs_root_guest()
        dst = reformatted(src)
        dst["boot"]["systemd_boot"]["entries"][0]["options"] = src["boot"]["systemd_boot"]["entries"][0]["options"]
        self.assertIn("DIFF boot.systemd_boot.entries.0.options", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_another_filesystem_still_compared(self):
        src = btrfs_root_guest()
        dst = reformatted(src)
        dst["storage"]["disks"][0]["partitions"][0]["content"]["inode_size"] = 128
        self.assertIn("DIFF storage.disks.0.partitions.0.content.inode_size", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_mount_not_in_fstab(self):
        src = btrfs_root_guest()
        self.assertIn("doesn't mount /srv", self.bad(src, reformatted(src), "--reformat", "/=ext4", "--reformat", "/srv=xfs"))

    def test_bad_argument(self):
        src = btrfs_root_guest()
        rc, out = self.judge(src, reformatted(src), "--reformat", "/=vfat")
        self.assertEqual(rc, 1, out)
        self.assertIn("--reformat MOUNT=TYPE", out)

    def test_grub_snapshot_entries(self):
        """openSUSE's snapper entries come first on btrfs, and with no kernel."""
        src = btrfs_root_guest()
        dst = reformatted(src)
        g = src["boot"]["grub"]["grub_cfg"]
        g["entries"].insert(0, "Help on bootable snapshot #$snapshot_num")
        g["default_linux"] = g["default_initrd"] = None
        self.assertIn("GRUB's btrfs snapshot entries left out", self.good(src, dst, "--reformat", "/=ext4"))
        dst["boot"]["grub"]["grub_cfg"]["entries"].append("Advanced options")
        self.bad(src, dst, "--reformat", "/=ext4")

    def test_grub_module_of_the_new_type(self):
        """void-musl /=xfs (rel11rf, 2026-11-21): grub-mkconfig's insmod btrfs (the
        root's, for its font, beside an ext4 /boot) becomes insmod xfs."""
        src = btrfs_root_guest()
        src["boot"]["grub"]["grub_cfg"]["modules"] = ["part_msdos", "btrfs", "gfxterm", "ext2"]
        dst = reformatted(src, "xfs")
        dst["boot"]["grub"]["grub_cfg"]["modules"] = ["part_msdos", "xfs", "gfxterm", "ext2"]
        self.assertIn("grub.cfg loads xfs where it loaded btrfs", self.good(src, dst, "--reformat", "/=xfs"))
        self.assertIn("DIFF boot.grub.grub_cfg.modules.1", self.bad(src, dst))
        # Onto ext4 the module is ext2, listed once (the first insmod's place).
        dst = reformatted(src)
        dst["boot"]["grub"]["grub_cfg"]["modules"] = ["part_msdos", "ext2", "gfxterm"]
        self.good(src, dst, "--reformat", "/=ext4")
        # A module that stayed btrfs is still a difference.
        dst["boot"]["grub"]["grub_cfg"]["modules"] = ["part_msdos", "btrfs", "gfxterm", "ext2"]
        self.bad(src, dst, "--reformat", "/=ext4")

    def test_grubenv_env_block_taken_out(self):
        """leap16 /=ext4 (rel11rf, 2026-11-21): rewrite.rs takes env_block= out of a
        grubenv on the reformatted btrfs (XH1-01); one on another filesystem keeps it."""
        src = btrfs_root_guest()
        st = src["storage"]
        st["fstab"] = [e for e in st["fstab"] if e["file"] != "/boot"]
        src["boot"]["grub"].update(dir="/boot/grub2", grubenv={"env_block": "512+1"})
        dst = reformatted(src)
        dst["boot"]["grub"]["grubenv"] = {}
        self.assertIn("grubenv's env_block=512+1 taken out", self.good(src, dst, "--reformat", "/=ext4"))
        dst["boot"]["grub"]["grubenv"] = {"env_block": "512+1"}
        self.assertIn("DIFF boot.grub.grubenv.env_block", self.bad(src, dst, "--reformat", "/=ext4"))
        # GRUB's directory on the ext4 /boot: nothing of it changes.
        src = btrfs_root_guest()
        src["boot"]["grub"].update(dir="/boot/grub2", grubenv={"env_block": "512+1"})
        dst = reformatted(src)
        dst["boot"]["grub"]["grubenv"] = {}
        self.assertIn("DIFF boot.grub.grubenv.env_block", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_grub_kernel_paths_lose_the_subvolume(self):
        """biglinux /=ext4 (bugbrf, 2026-11-21): /boot on the btrfs root's @, so GRUB
        named the kernel /@/boot/vmlinuz-7; on ext4 it's /boot/vmlinuz-7.  With an
        ext4 /boot of its own (the fixture's) nothing changes."""
        def sub_paths(d, pre):
            b = d["boot"]
            b["cmdline"]["raw"] = b["cmdline"]["raw"].replace("BOOT_IMAGE=/vmlinuz-7", f"BOOT_IMAGE={pre}/boot/vmlinuz-7")
            b["cmdline"]["words"][0] = f"BOOT_IMAGE={pre}/boot/vmlinuz-7"
            b["cmdline"]["storage"]["BOOT_IMAGE"] = f"{pre}/boot/vmlinuz-7"
            g = b["grub"]["grub_cfg"]
            g["default_linux"] = g["default_linux"].replace("/vmlinuz-7", f"{pre}/boot/vmlinuz-7", 1)
            g["default_initrd"] = f"{pre}/boot/initramfs-7.img"
        src = btrfs_root_guest()
        src["storage"]["fstab"] = [e for e in src["storage"]["fstab"] if e["file"] != "/boot"]
        sub_paths(src, "/@")
        dst = reformatted(src)
        sub_paths(dst, "")
        self.assertIn("GRUB names the kernels without the subvolume's /@ now", self.good(src, dst, "--reformat", "/=ext4"))
        # A loader still naming the subvolume's path is a difference.
        sub_paths(dst, "/@")
        self.assertIn("DIFF boot.grub.grub_cfg.default_initrd", self.bad(src, dst, "--reformat", "/=ext4"))
        # The kernels on the ext4 /boot: GRUB's paths are compared as they are.
        src = btrfs_root_guest()
        sub_paths(src, "/@")
        dst = reformatted(src)
        sub_paths(dst, "")
        self.assertIn("DIFF boot.grub.grub_cfg.default_initrd", self.bad(src, dst, "--reformat", "/=ext4"))

    def test_grub_module_kept_while_another_btrfs_needs_it(self):
        """Another btrfs is still mounted: its insmod btrfs stays, compared as it is."""
        src = btrfs_root_guest()
        src["storage"]["fstab"].append({"spec": "UUID=99999999-9999-4999-8999-999999999999", "file": "/srv", "type": "btrfs",
                                        "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vdb1"})
        src["boot"]["grub"]["grub_cfg"]["modules"] = ["part_gpt", "btrfs", "ext2"]
        dst = reformatted(src, "xfs")
        self.good(src, dst, "--reformat", "/=xfs")
        dst["boot"]["grub"]["grub_cfg"]["modules"] = ["part_gpt", "xfs", "ext2"]
        self.assertIn("DIFF boot.grub.grub_cfg.modules.1", self.bad(src, dst, "--reformat", "/=xfs"))

    def test_grub_module_of_a_filesystem_grub_does_not_read(self):
        """rocky10 /boot=ext4 (bs2rf2, 2026-11-26): its / is XFS as /boot was
        (here an XFS /srv), but grub.cfg reads only /boot (its one search
        --fs-uuid): insmod xfs becomes insmod ext2.  Another XFS grub.cfg
        does read (its UUID in search_uuids) keeps the old module, as does
        any without search_uuids."""
        boot, srv = "77777777-7777-4777-8777-777777777777", "99999999-9999-4999-8999-999999999999"
        src = btrfs_root_guest()
        st = src["storage"]
        st["disks"][0]["partitions"][0]["content"] = xfs(1 * GIB, boot)
        st["disks"].append(disk("vdb", 8 * GIB, [part("vdb1", 1, 2048, 16775168, xfs(8 * GIB - 2048 * 512, srv), mounted_at=["/srv"])]))
        st["fstab"][1].update(type="xfs", passno=0)
        st["fstab"].append({"spec": f"UUID={srv}", "file": "/srv", "type": "xfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vdb1"})
        st["mounts"][1].update(fstype="xfs")
        st["backup_sources"][1].update(fstype="xfs")
        src["boot"]["grub"]["grub_cfg"].update(modules=["part_msdos", "xfs", "blscfg"], search_uuids=[boot])

        def restored(mods):
            d = copy.deepcopy(src)
            t = d["storage"]
            t["disks"][0]["partitions"][0]["content"] = ext4(1 * GIB, boot)
            t["fstab"][1].update(type="ext4", passno=2)
            t["mounts"][1].update(fstype="ext4")
            t["backup_sources"][1].update(fstype="ext4")
            d["boot"]["grub"]["grub_cfg"]["modules"] = mods
            return d
        out = self.good(src, restored(["part_msdos", "ext2", "blscfg"]), "--reformat", "/boot=ext4")
        self.assertIn("grub.cfg loads ext2 where it loaded xfs", out)
        self.assertIn("DIFF boot.grub.grub_cfg.modules.1", self.bad(src, restored(["part_msdos", "xfs", "blscfg"]), "--reformat", "/boot=ext4"))
        # grub.cfg reads the XFS /srv too: its insmod xfs stays.
        src["boot"]["grub"]["grub_cfg"]["search_uuids"] = [boot, srv]
        self.good(src, restored(["part_msdos", "xfs", "blscfg"]), "--reformat", "/boot=ext4")
        self.assertIn("DIFF boot.grub.grub_cfg.modules.1", self.bad(src, restored(["part_msdos", "ext2", "blscfg"]), "--reformat", "/boot=ext4"))
        # No search_uuids: every other XFS counts.
        del src["boot"]["grub"]["grub_cfg"]["search_uuids"]
        self.good(src, restored(["part_msdos", "xfs", "blscfg"]), "--reformat", "/boot=ext4")

    def test_grub_savedefault_writes_grubenv_off_btrfs(self):
        """manjaro /=ext4 (bs2all-20261128-101037 J4): GRUB_SAVEDEFAULT=true,
        but GRUB can't write a grubenv on btrfs, so the source had no
        saved_entry; on ext4 the restored boot's savedefault writes the
        default entry's id, gnulinux-simple-<the root's UUID>."""
        u = "dddddddd-dddd-4ddd-8ddd-dddddddddddd"

        def guest(boot=False, **default_grub):
            src = btrfs_root_guest()
            if not boot:
                src["storage"]["fstab"] = [e for e in src["storage"]["fstab"] if e["file"] != "/boot"]
            src["boot"]["grub"].update(dir="/boot/grub", grubenv={}, default_grub=dict(GRUB_DEFAULT="saved", **default_grub))
            return src

        def restored(src, entry=f"gnulinux-simple-{u}"):
            dst = reformatted(src)
            dst["boot"]["grub"]["grubenv"] = {"saved_entry": entry}
            return dst
        src = guest(GRUB_SAVEDEFAULT="true")
        self.assertIn("savedefault writes", self.good(src, restored(src), "--reformat", "/=ext4"))
        self.assertIn("DIFF boot.grub.grubenv.saved_entry", self.bad(src, restored(src, "gnulinux-simple-other"), "--reformat", "/=ext4"))
        # Without GRUB_SAVEDEFAULT nothing writes it.
        src = guest()
        self.assertIn("DIFF boot.grub.grubenv.saved_entry", self.bad(src, restored(src), "--reformat", "/=ext4"))
        # GRUB's directory on the ext4 /boot: it could write there before.
        src = guest(boot=True, GRUB_SAVEDEFAULT="true")
        self.assertIn("DIFF boot.grub.grubenv.saved_entry", self.bad(src, restored(src), "--reformat", "/=ext4"))
        # A saved_entry the source had is compared as it was.
        src = guest(GRUB_SAVEDEFAULT="true")
        src["boot"]["grub"]["grubenv"] = {"saved_entry": "1>2"}
        self.assertIn("DIFF boot.grub.grubenv.saved_entry", self.bad(src, restored(src), "--reformat", "/=ext4"))

    def test_grub_probes_the_root_once_it_can_read_it(self):
        """chimera /=ext4 (bs2all-20261128-101037 J4): GRUB 2.12 can't read an
        XFS with the exchange or parent feature, so grub-mkconfig named the
        root root=PARTUUID= and had no search or insmod for it; on ext4 it
        writes root=UUID=<the kept UUID>, searches the root and loads its
        modules there (the same set, in another order)."""
        u, boot = "dddddddd-dddd-4ddd-8ddd-dddddddddddd", "77777777-7777-4777-8777-777777777777"
        root = 27260928

        def guest(features):
            fs = xfs(root * 512, u)
            fs["features"] = ["crc", "finobt", "ftype", "bigtime", "nrext64", *features]
            d = dump([disk("vda", 16 * GIB, [
                part("vda1", 1, 2048, 2097152, ext4(1 * GIB, boot), mounted_at=["/boot"]),
                part("vda3", 3, 6293504, root, fs, mounted_at=["/"]),
            ])])
            d["storage"]["fstab"] = [
                {"spec": f"UUID={u}", "file": "/", "type": "xfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda3"},
                {"spec": f"UUID={boot}", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},
            ]
            d["boot"] = {"grub": {"dir": "/boot/grub", "grubenv": {}, "default_grub": {"GRUB_DEFAULT": "0"},
                                  "grub_cfg": {"entries": ["Chimera Linux"], "search_uuids": [boot],
                                               "modules": ["gfxterm", "gzio", "part_msdos", "ext2", "bli"],
                                               "default_initrd": "/initrd.img-6"}}}
            set_root(d, "PARTUUID=aaaaaaaa-0003")
            return d

        def set_root(d, r):
            line = f"root={r} ro console=ttyS0"
            d["boot"]["cmdline"] = {"raw": f"BOOT_IMAGE=/vmlinuz-6 {line}", "words": ["BOOT_IMAGE=/vmlinuz-6", *line.split()],
                                    "storage": {"BOOT_IMAGE": "/vmlinuz-6", "root": r, "ro": ""}}
            d["boot"]["grub"]["grub_cfg"]["default_linux"] = f"/vmlinuz-6 {line}"

        def restored(src, r=f"UUID={u}", search=(u, boot), mods=("part_msdos", "ext2", "gfxterm", "gzio", "bli")):
            d = copy.deepcopy(src)
            d["storage"]["disks"][0]["partitions"][1]["content"] = ext4(root * 512, u)
            d["storage"]["fstab"][0].update(type="ext4", passno=1)
            set_root(d, r)
            d["boot"]["grub"]["grub_cfg"].update(search_uuids=list(search), modules=list(mods))
            return d
        src = guest(["exchange", "parent"])
        out = self.good(src, restored(src), "--reformat", "/=ext4")
        self.assertIn("GRUB 2.12 can't read", out)
        # What grub-mkconfig would not have written is still a difference.
        self.assertIn("DIFF boot.cmdline.storage.root", self.bad(src, restored(src, r="PARTUUID=aaaaaaaa-0003"), "--reformat", "/=ext4"))
        self.assertIn("DIFF boot.grub.grub_cfg.search_uuids", self.bad(src, restored(src, search=(u, boot, "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee")), "--reformat", "/=ext4"))
        self.assertIn("DIFF boot.grub.grub_cfg.modules", self.bad(src, restored(src, mods=("part_msdos", "ext2", "gfxterm", "bli")), "--reformat", "/=ext4"))
        self.assertIn("DIFF boot.grub.grub_cfg.modules", self.bad(src, restored(src, mods=("part_msdos", "ext2", "gfxterm", "gzio", "xfs", "bli")), "--reformat", "/=ext4"))
        # An XFS GRUB reads: its root= is compared as it is.
        src = guest([])
        self.assertIn("DIFF boot.cmdline.storage.root", self.bad(src, restored(src), "--reformat", "/=ext4"))


class ReformatLabel(unittest.TestCase):
    """judge.py --reformat MOUNT=TYPE and a label longer than TYPE takes: the
    one load writes (reformat.rs new_label: whole characters, ext4's 16 bytes,
    XFS's 12), its by-label links, and what named it by the old one."""

    judge, good, bad = Fit.judge, Fit.good, Fit.bad
    UUID = "dddddddd-dddd-4ddd-8ddd-dddddddddddd"
    PART = "storage.disks.0.partitions.2"

    @staticmethod
    def labelled(d, label, link=None):
        """D with LABEL on vda3, udev's links with it as LINK."""
        p = d["storage"]["disks"][0]["partitions"][2]
        p["content"]["label"] = label
        p["links"] = [f"/dev/disk/by-label/{link or label}", "/dev/disk/by-partlabel/fedora_fedora44-uefi",
                      f"/dev/disk/by-path/pci-0000:00:03.0-part/by-label/{link or label}", f"/dev/disk/by-uuid/{ReformatLabel.UUID}"]
        return d

    def pair(self, old, new, to="ext4", oldlink=None, newlink=None):
        src = self.labelled(btrfs_root_guest(), old, oldlink)
        return src, self.labelled(reformatted(src, to), new, newlink)

    @staticmethod
    def named(d, spec):
        """D with vda3 named SPEC in fstab and as the kernel's root=."""
        for e in d["storage"]["fstab"]:
            if e["resolves_to"] == "vda3":
                e["spec"] = spec
        d["boot"] = json.loads(json.dumps(d["boot"]).replace(f"UUID={ReformatLabel.UUID}", json.dumps(spec)[1:-1]))
        return d

    def test_what_load_writes(self):
        for to, old, new in (("ext4", "fedora_fedora44-", "fedora_fedora44-"),       # 16 bytes stay
                             ("ext4", "fedora_fedora44-u", "fedora_fedora44-"),      # 17
                             ("ext4", "fedora_fedora44-uefi", "fedora_fedora44-"),   # 20
                             ("ext4", "abcdefghijklmn\u00e9", "abcdefghijklmn\u00e9"),            # 14 + 2: fits
                             ("ext4", "abcdefghijklmno\u00e9", "abcdefghijklmno"),               # 15 + 2: the \u00e9 goes whole
                             ("ext4", "abcdefghijklmn\u20acxy", "abcdefghijklmn"),               # 14 + 3: nor what follows it
                             ("ext4", "\U0001f9a6" * 5, "\U0001f9a6" * 4),
                             ("xfs", "fedora_fedor", "fedora_fedor"),                # 12 stay
                             ("xfs", "fedora_fedora", "fedora_fedor"),
                             ("xfs", "abcdefghijk\u00e9", "abcdefghijk"),
                             ("btrfs", "fedora_fedora44-uefi", "fedora_fedora44-uefi")):
            with self.subTest(to=to, old=old):
                out = self.good(*self.pair(old, new, to), "--reformat", f"/={to}")
                self.assertEqual("'s limit" in out, old != new, out)

    def test_escaped_link(self):
        """udev's names of the links; a space the cut leaves at the end isn't in the dump."""
        self.good(*self.pair("my long btrfs label", "my long btrfs la", oldlink=r"my\x20long\x20btrfs\x20label", newlink=r"my\x20long\x20btrfs\x20la"),
                  "--reformat", "/=ext4")
        self.good(*self.pair("a label of fedor label", "a label of fedor", oldlink=r"a\x20label\x20of\x20fedor\x20label", newlink=r"a\x20label\x20of\x20fedor"),
                  "--reformat", "/=ext4")
        self.good(*self.pair("abcdefghijklmno pq", "abcdefghijklmno", oldlink=r"abcdefghijklmno\x20pq"), "--reformat", "/=ext4")

    def test_a_wrong_label(self):
        old = "fedora_fedora44-uefi"
        for to, label, new in (("ext4", old, old), ("ext4", old, "fedora_fedora44"), ("ext4", old, "fedora_fedor"),
                               ("ext4", old, "fedora_fedora44_"), ("ext4", old, None),
                               ("ext4", "abcdefghijklmno\u00e9", "abcdefghijklmno\ufffd"),
                               ("ext4", "fedora_fedora44-", "fedora_fedor"), ("ext4", "fedora", "fedor"),
                               ("xfs", old, "fedora_fedora44-"), ("xfs", old, old), ("btrfs", old, "fedora_fedora44-")):
            with self.subTest(to=to, label=label, new=new):
                self.assertIn(f"DIFF {self.PART}.content.label", self.bad(*self.pair(label, new, to), "--reformat", f"/={to}"))

    def test_only_with_the_flag(self):
        src = self.labelled(btrfs_root_guest(), "fedora_fedora44-uefi")
        dst = self.labelled(copy.deepcopy(src), "fedora_fedora44-")
        self.assertIn(f"DIFF {self.PART}.content.label", self.bad(src, dst))
        # Nor by another filesystem's --reformat.
        dst["storage"]["disks"][0]["partitions"][0]["content"] = xfs(1 * GIB, "77777777-7777-4777-8777-777777777777")
        dst["storage"]["fstab"][1].update(type="xfs", passno=0)
        dst["storage"]["mounts"][1]["fstype"] = dst["storage"]["backup_sources"][1]["fstype"] = "xfs"
        out = self.bad(src, dst, "--reformat", "/boot=xfs")
        self.assertIn(f"DIFF {self.PART}.content.label", out)
        self.assertIn("3 differences", out)

    def test_a_link_left(self):
        src, dst = self.pair("fedora_fedora44-uefi", "fedora_fedora44-")
        dst["storage"]["disks"][0]["partitions"][2]["links"][0] = "/dev/disk/by-label/fedora_fedora44-uefi"
        out = self.bad(src, dst, "--reformat", "/=ext4")
        self.assertIn(f"DIFF {self.PART}.links.0", out)
        self.assertIn("1 differences", out)

    def test_named_by_the_label(self):
        """fstab's LABEL= or by-label link and root=: the UUID where the label is cut, else as they were."""
        old = "fedora_fedora44-uefi"
        for to, new in (("ext4", "fedora_fedora44-"), ("xfs", "fedora_fedor")):
            for spec in (f"LABEL={old}", f'LABEL="{old}"', f"/dev/disk/by-label/{old}"):
                with self.subTest(to=to, spec=spec):
                    src, dst = self.pair(old, new, to)
                    self.named(src, spec)
                    self.assertIn("root=UUID=", self.good(src, dst, "--reformat", f"/={to}"))
                    for wrong in (spec, f"LABEL={new}"):
                        out = self.bad(src, self.named(copy.deepcopy(dst), wrong), "--reformat", f"/={to}")
                        for f in ("storage.fstab.0.spec", "boot.cmdline.raw", "boot.cmdline.storage.root", "boot.cmdline.words.1",
                                  "boot.kernel_cmdline_file", "boot.grub.grub_cfg.default_linux", "boot.systemd_boot.entries.0.options"):
                            self.assertIn(f"DIFF {f}", out)
        # A label that fits, and the partition's name, stay.
        for label, spec in (("fedora", "LABEL=fedora"), (old, f"PARTLABEL={old}")):
            with self.subTest(spec=spec):
                src, dst = self.pair(label, label[:16])
                self.good(self.named(src, spec), self.named(dst, spec), "--reformat", "/=ext4")
                self.assertIn("DIFF storage.fstab.0.spec", self.bad(src, self.named(dst, f"UUID={self.UUID}"), "--reformat", "/=ext4"))

    def test_one_of_two_with_the_label(self):
        """fstab's note that another filesystem has the label too goes with the label."""
        old = "fedora_fedora44-uefi"
        src, dst = self.pair(old, "fedora_fedora44-")
        src["storage"]["fstab"][0].update(spec=f"LABEL={old}", ambiguous={"devices": ["vda3", "vdb1"], "picked_by": "mounted", "link": f"/dev/disk/by-label/{old}"})
        self.good(src, dst, "--reformat", "/=ext4")


DEB_ID = "boot/efi/EFI/debian"


class FsBootStage(unittest.TestCase):
    """judge.py fs's allowances for load's boot stage (script audit issue 12):
    only the files grub-install, update-grub and bootctl install write on
    that system, with the bytes of the packages they copy, are excused."""

    LABEL, NONE = label("system_u:object_r:boot_t:s0"), label("system_u:object_r:unlabeled_t:s0")
    # A Debian-like UEFI source through shim, its packages' files in /usr
    # newer ("cd"; each loader's its own) than their copies in /boot/grub and
    # on the ESP.
    SRC = {"boot": meta("dir"), "boot/vmlinuz-6.1": meta("file"), "boot/grub": meta("dir"), "boot/grub/fonts": meta("dir"),
           "boot/grub/fonts/unicode.pf2": meta("file"), "boot/grub/locale": meta("dir"), "boot/grub/locale/de.mo": meta("file"),
           "boot/grub/themes": meta("dir"), "boot/grub/themes/mine": meta("dir"), "boot/grub/themes/mine/theme.txt": meta("file"),
           "boot/grub/grub.cfg": meta("file"), "boot/grub/grubenv": meta("file"), "boot/grub/user.cfg": meta("file", mode=0o600),
           "boot/grub/custom.cfg": meta("file"), **GRUB_EFI, "boot/grub/x86_64-efi/normal.mod": meta("file"), "boot/grub/x86_64-efi/old.mod": meta("file"),
           "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"), DEB_ID: meta("dir"), "boot/efi/EFI/BOOT": meta("dir"), "boot/efi/EFI/Microsoft": meta("dir"),
           **{f"{DEB_ID}/{f}": meta("file", sha256=f"old {f}") for f in ("shimx64.efi", "grubx64.efi", "mmx64.efi", "BOOTX64.CSV", "grub.cfg")},
           "boot/efi/EFI/BOOT/BOOTX64.EFI": meta("file", sha256="old shimx64.efi"), "boot/efi/EFI/Microsoft/bootmgfw.efi": meta("file"),
           **{p: meta("file", sha256="cd") for p in ("usr/lib/grub/x86_64-efi/normal.mod", "usr/lib/grub/x86_64-efi/new.mod", "usr/share/grub/unicode.pf2",
                                                     "usr/share/locale/de/LC_MESSAGES/grub.mo")},
           **{f"usr/lib/{p}": meta("file", sha256=h) for p, h in {
               "shim/shimx64.efi.signed": "shim", "shim/shimx64.efi": "shim, unsigned", "shim/mmx64.efi.signed": "mm", "shim/mmx64.efi": "mm, unsigned",
               "shim/fbx64.efi.signed": "fb", "shim/BOOTX64.CSV": "csv", "grub/x86_64-efi-signed/grubx64.efi.signed": "grub",
               "grub/x86_64-efi-signed/gcdx64.efi.signed": "gcd", "grub/x86_64-efi/monolithic/grubx64.efi": "grub, unsigned"}.items()}}
    FB = "boot/efi/EFI/BOOT/BOOTX64.EFI"
    # What load's grub-install then leaves of the loaders, and its core.efi.
    LOADERS = {f"{DEB_ID}/shimx64.efi": "shim", f"{DEB_ID}/grubx64.efi": "grub", f"{DEB_ID}/mmx64.efi": "mm", f"{DEB_ID}/BOOTX64.CSV": "csv", FB: "shim"}
    CORED = {CORE: {"sha256": "core", "mtime": 2}}

    def judge(self, before, changes, *args, add=(), gone=()):
        """The judgment of BEFORE's restore with CHANGES ({path: fields}),
        the files ADD ({path: record}) and without GONE."""
        after = copy.deepcopy(before)
        for p, kw in changes.items():
            after[p].update(kw)
        after.update(add)
        for p in gone:
            del after[p]
        return FsReformat.judge(self, before, after, *args)

    def excused(self, *args, **kw):
        rc, out = self.judge(*args, **kw)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        return out

    def counts(self, want, *args, **kw):
        rc, out = self.judge(*args, **kw)
        self.assertEqual(rc, 1, out)
        for w in [want] if isinstance(want, str) else want:
            self.assertIn(f"DIFF {w}", out)

    def test_what_the_tools_write_is_excused(self):
        new = {"sha256": "cd", "mtime": 2}
        out = self.excused(self.SRC, {
            **{p: new for p in ("boot/grub/grub.cfg", "boot/grub/fonts/unicode.pf2", "boot/grub/locale/de.mo", "boot/grub/x86_64-efi/normal.mod", f"{DEB_ID}/grub.cfg")},
            **{p: {"sha256": h, "mtime": 2} for p, h in self.LOADERS.items()}, **self.CORED,
            **{p: {"mtime": 2} for p in ("boot/grub", "boot/grub/fonts", "boot/grub/locale", "boot/grub/x86_64-efi", "boot/grub/grubenv",
                                         "boot/efi/EFI", DEB_ID, "boot/efi/EFI/BOOT")}},
            add={"boot/grub/x86_64-efi/new.mod": meta("file", sha256="cd"), "boot/efi/EFI/BOOT/mmx64.efi": meta("file", sha256="mm"),
                 "boot/efi/EFI/BOOT/fbx64.efi": meta("file", sha256="fb"), "boot/efi/EFI/BOOT/grubx64.efi": meta("file", sha256="grub")},
            gone=["boot/grub/x86_64-efi/old.mod"])
        self.assertIn("rewrite /boot/grub", out)
        self.assertIn(ESP_GRUB, out)

    def test_what_they_dont_write_in_boot_grub_counts(self):
        """The password file, custom.cfg, another theme, grubenv's bytes."""
        for p in ("boot/grub/user.cfg", "boot/grub/custom.cfg", "boot/grub/themes/mine/theme.txt"):
            self.counts(f"missing: 1: {p}", self.SRC, {}, gone=[p])
            self.counts([f"content: 1: {p}", f"mtime: 1: {p}"], self.SRC, {p: {"sha256": "cd", "mtime": 2}})
        self.counts("content: 1: boot/grub/grubenv", self.SRC, {"boot/grub/grubenv": {"sha256": "cd"}})
        self.counts("extra: 1: boot/grub/x", self.SRC, {}, add={"boot/grub/x": meta("file")})
        for p in ("boot/grub/grub.cfg", "boot/grub/grubenv", CORE, "boot/grub/fonts/unicode.pf2"):
            self.counts(f"missing: 1: {p}", self.SRC, {}, gone=[p])

    def test_a_module_must_be_its_packages(self):
        for p in ("boot/grub/x86_64-efi/normal.mod", "boot/grub/locale/de.mo", "boot/grub/fonts/unicode.pf2"):
            self.counts(f"content: 1: {p}", self.SRC, {p: {"sha256": "ff"}})
        self.counts("missing: 1: boot/grub/x86_64-efi/normal.mod", self.SRC, {}, gone=["boot/grub/x86_64-efi/normal.mod"])
        self.counts("missing: 1: boot/grub/locale/de.mo", self.SRC, {}, gone=["boot/grub/locale/de.mo"])
        self.counts("extra: 1: boot/grub/x86_64-efi/x.mod", self.SRC, {}, add={"boot/grub/x86_64-efi/x.mod": meta("file")})
        # No GRUB package in the restored tree says nothing of a lost module.
        bare = {p: e for p, e in self.SRC.items() if not p.startswith("usr/lib/grub/")}
        self.counts("missing: 1: boot/grub/x86_64-efi/old.mod", bare, {}, gone=["boot/grub/x86_64-efi/old.mod"])

    def test_mode_and_owner_of_what_they_write_count(self):
        for p in ("boot/grub/grub.cfg", f"{DEB_ID}/shimx64.efi", "boot/grub/x86_64-efi/normal.mod"):
            self.counts([f"mode: 1: {p}", f"owner: 1: {p}"], self.SRC, {p: {"sha256": "cd", "mode": 0o666, "uid": 1000}})
        for kw in ({"mode": 0o666}, {"uid": 1000}):
            self.counts("extra: 1: boot/grub/x86_64-efi/new.mod", self.SRC, {}, add={"boot/grub/x86_64-efi/new.mod": meta("file", sha256="cd", **kw)})

    def test_the_esps_loaders_must_be_the_packages(self):
        """An altered shim, GRUB or fallback, and what is no loader of this system's."""
        for p in (f"{DEB_ID}/shimx64.efi", f"{DEB_ID}/grubx64.efi", f"{DEB_ID}/BOOTX64.CSV", "boot/efi/EFI/BOOT/BOOTX64.EFI", "boot/efi/EFI/Microsoft/bootmgfw.efi"):
            self.counts(f"content: 1: {p}", self.SRC, {p: {"sha256": "ff"}})
        self.counts("mtime: 1: boot/efi/EFI/Microsoft/bootmgfw.efi", self.SRC, {"boot/efi/EFI/Microsoft/bootmgfw.efi": {"mtime": 2}})
        self.counts("extra: 1: boot/efi/EFI/other", self.SRC, {}, add={"boot/efi/EFI/other": meta("dir")})
        self.counts(f"missing: 1: {DEB_ID}/shimx64.efi", self.SRC, {}, gone=[f"{DEB_ID}/shimx64.efi"])

    def test_each_loader_has_the_bytes_its_name_says(self):
        """Another packaged EFI binary's under its name counts: GRUB's
        unsigned core.efi for the signed grubx64.efi above all, which boots
        without Secure Boot only."""
        every = {"shim", "shim, unsigned", "mm", "mm, unsigned", "fb", "csv", "grub", "grub, unsigned", "gcd", "core"}
        for h in sorted(every):
            wrong = sorted(p for p, right in self.LOADERS.items() if h != right)
            with self.subTest(h=h):
                self.counts(f"content: {len(wrong)}: {', '.join(wrong)}", self.SRC, {**self.CORED, **{p: {"sha256": h, "mtime": 2} for p in self.LOADERS}})
        for f, right in (("fbx64.efi", "fb"), ("mmx64.efi", "mm"), ("grubx64.efi", "grub")):
            p = f"boot/efi/EFI/BOOT/{f}"
            for h in ("core", "shim"):
                self.counts(f"extra: 1: {p}", self.SRC, self.CORED, add={p: meta("file", sha256=h)})
            self.excused(self.SRC, self.CORED, add={p: meta("file", sha256=right)})
        new = {p: e for p, e in self.SRC.items() if p != self.FB}
        self.counts(f"extra: 1: {self.FB}", new, self.CORED, add={self.FB: meta("file", sha256="grub")})
        self.excused(new, self.CORED, add={self.FB: meta("file", sha256="shim")})

    def test_ubuntus_names(self):
        """Its shim is one of update-alternatives' files, its MokManager has no other name."""
        src = {**self.SRC, "usr/lib/shim/shimx64.efi.signed": meta("symlink", target="/etc/alternatives/shimx64.efi.signed"),
               "usr/lib/shim/shimx64.efi.signed.latest": meta("file", sha256="shim"), "usr/lib/shim/shimx64.efi.signed.previous": meta("file", sha256="old")}
        del src["usr/lib/shim/mmx64.efi.signed"]
        new = {**self.CORED, **{p: {"sha256": h, "mtime": 2} for p, h in self.LOADERS.items()}, f"{DEB_ID}/mmx64.efi": {"sha256": "mm, unsigned"}}
        self.excused(src, new)
        self.counts(f"content: 1: {DEB_ID}/shimx64.efi", src, {**new, f"{DEB_ID}/shimx64.efi": {"sha256": "shim, unsigned"}})
        # Its grub-install writes the CSV itself, with GRUB_DISTRIBUTOR's
        # present name: not its package's bytes.
        def csv(name, shim="shimx64.efi"):
            text = f"{shim},{name},,This is the boot entry for {name}\n".encode("utf-16-le")
            return {"sha256": hashlib.sha256(text).hexdigest(), "size": len(text), "mtime": 2}
        self.assertEqual((csv("Ubuntu")["sha256"][:10], csv("elementary OS 8")["sha256"][:10]), ("01c3fe5a77", "50eb27762f"))   # (the guests' own)
        p = f"{DEB_ID}/BOOTX64.CSV"
        for name in ("Ubuntu", "elementary OS 8.1", "KDE neon User Edition", "\u00dcbuntu", "U"):
            self.excused(src, {**new, p: csv(name)})
            self.counts(f"content: 1: {p}", self.SRC, {**self.CORED, p: csv(name)})   # (Debian's is its package's)
        # Not such a text: another architecture's shim in it, no name, cut
        # short, a loader's bytes.  Its mode counts as ever.
        for bad in (csv("Ubuntu", "shimaa64.efi"), csv(""), {**csv("Ubuntu"), "size": 57}, {"sha256": "mm, unsigned"}, {"sha256": "ff", "size": 0},
                    {"sha256": "ff", "size": 856064}):
            self.counts(f"content: 1: {p}", src, {**new, p: bad})
        self.counts(f"mode: 1: {p}", src, {**new, p: {**csv("Ubuntu"), "mode": 0o666}})
        self.excused({q: e for q, e in src.items() if q != p}, {q: kw for q, kw in new.items() if q != p}, add={p: meta("file", **csv("Ubuntu"))})
        arm = {q.replace("x64", "aa64").replace("X64", "AA64").replace("x86_64", "arm64"): e for q, e in src.items()}
        self.excused(arm, {f"{DEB_ID}/BOOTAA64.CSV": csv("Ubuntu", "shimaa64.efi")})
        self.counts(f"content: 1: {DEB_ID}/BOOTAA64.CSV", arm, {f"{DEB_ID}/BOOTAA64.CSV": csv("Ubuntu")})

    def test_grub_at_the_fallback_path_beside_a_shim(self):
        """Linux Lite's and Sparky's installer copies the signed GRUB there,
        and load renews the copy; a shim there on the source stays one."""
        src = {**self.SRC, self.FB: meta("file", sha256="old"), f"{DEB_ID}/grubx64.efi": meta("file", sha256="old")}
        new = {**self.CORED, f"{DEB_ID}/grubx64.efi": {"sha256": "grub", "mtime": 2}}
        self.excused(src, {**new, self.FB: {"sha256": "grub", "mtime": 2}})
        self.counts(f"content: 1: {self.FB}", src, {**new, self.FB: {"sha256": "core", "mtime": 2}})
        self.counts(f"content: 1: {self.FB}", {**src, self.FB: self.SRC[self.FB]}, {**new, self.FB: {"sha256": "grub", "mtime": 2}})

    def test_grub_with_no_signed_package(self):
        """Kali: shim's packages, and no signed GRUB, so grub-install writes
        core.efi, beside an old shim and at the fallback path too."""
        src = {p: e for p, e in self.SRC.items() if "x86_64-efi-signed" not in p}
        self.excused(src, {**self.CORED, f"{DEB_ID}/grubx64.efi": {"sha256": "core"}, self.FB: {"sha256": "core"}})
        for h in ("grub, unsigned", "shim"):
            self.counts(f"content: 1: {DEB_ID}/grubx64.efi", src, {**self.CORED, f"{DEB_ID}/grubx64.efi": {"sha256": h}})
        # A signed GRUB and no signed shim: the signed GRUB at both.
        src = {p: e for p, e in self.SRC.items() if p != "usr/lib/shim/shimx64.efi.signed"}
        self.excused(src, {**self.CORED, f"{DEB_ID}/grubx64.efi": {"sha256": "grub"}, self.FB: {"sha256": "grub"}})
        self.counts(f"content: 1: {self.FB}", src, {**self.CORED, self.FB: {"sha256": "core"}})

    def test_an_esp_no_tool_writes_is_the_sources(self):
        """/boot/grub2 through shim (Fedora: load keeps the ESP); a second ESP; a BIOS source's."""
        fedora = {**{p: e for p, e in self.SRC.items() if not p.startswith("boot/grub")}, "boot/grub2": meta("dir"), "boot/grub2/grub.cfg": meta("file")}
        bios = {p: e for p, e in self.SRC.items() if not p.startswith("boot/grub/x86_64-efi")}
        both = {**self.SRC, "boot/efi2/EFI/debian/shimx64.efi": meta("file")}
        for src, p in ((fedora, f"{DEB_ID}/shimx64.efi"), (bios, f"{DEB_ID}/shimx64.efi"), (both, "boot/efi2/EFI/debian/shimx64.efi")):
            self.counts([f"content: 1: {p}", f"mtime: 1: {p}"], src, {p: {"sha256": "cd", "mtime": 2}})

    def test_labels_in_boot(self):
        """setfiles gives the policy's label: never none, or unlabeled_t."""
        stale = label("system_u:object_r:modules_object_t:s0")
        src = {p: dict(e, xattrs=self.LABEL) if p.startswith("boot") and not p.startswith("boot/efi/") else e for p, e in self.SRC.items()}
        src["boot/vmlinuz-6.1"] = meta("file", xattrs=stale)
        self.excused(src, {"boot/vmlinuz-6.1": {"xattrs": self.LABEL}})
        for p in ("boot/vmlinuz-6.1", "boot/grub/grub.cfg"):
            for bad in ({}, self.NONE, label("system_u:object_r:tmp_t:s0")):
                self.counts(f"selinux: 1: {p}", src, {p: {"xattrs": bad}})
        self.excused(src, {}, add={"boot/grub/x86_64-efi/new.mod": meta("file", sha256="cd", xattrs=self.LABEL)})
        for bad in ({}, self.NONE):
            self.counts("extra: 1: boot/grub/x86_64-efi/new.mod", src, {}, add={"boot/grub/x86_64-efi/new.mod": meta("file", sha256="cd", xattrs=bad)})

    def test_a_path_in_etc_kernel_without_a_label_stays_so(self):
        """The entry token that bootctl writes again, whose rule excuses a
        label that changed; and what no rule is for."""
        paths = ("etc/kernel", "etc/kernel/entry-token", "etc/kernel/cmdline")
        src = {**self.SRC, **{p: meta("file" if "l/" in p else "dir", xattrs={}) for p in paths}}
        for p in paths:
            self.counts(f"selinux: 1: {p}", src, {p: {"xattrs": self.LABEL}})
        token = paths[1]
        self.counts(f"selinux: 1: {token}", src, {token: {"xattrs": self.LABEL, "sha256": "cd", "mtime": 2}})
        self.excused(src, {token: {"sha256": "cd", "mtime": 2}})
        src[token] = meta("file")
        self.excused(src, {token: {"xattrs": self.LABEL}})

    def test_a_path_in_boot_without_a_label_stays_so(self):
        """Qubes OS's dom0 (HoltTest1 qf7a): only /boot itself has a label.
        One gained is a DIFF whatever rule is for the path (relabelling,
        grub, the initramfs; --new-uuids' and --reformat's files), of any
        type, also where the stage made the file again.  What is made anew
        may have one, and one that changed is excused as before."""
        paths = ("boot/vmlinuz-6.1", "boot/initramfs-6.1.img", "boot/initrd.img-6.1", "boot/grub", "boot/grub/fonts", "boot/grub/fonts/unicode.pf2",
                 "boot/grub/grub.cfg", "boot/grub/grubenv", "boot/grub/x86_64-efi/normal.mod", "boot/loader/entries/a.conf", "boot/lost+found")
        src = {**self.SRC, **{p: meta("file") for p in paths if p not in self.SRC and not p.startswith("boot/lo")},
               "boot/loader": meta("dir"), "boot/loader/entries": meta("dir"), "boot/loader/entries/a.conf": meta("file"),
               "boot/lost+found": meta("dir")}
        src = {p: dict(e, xattrs={}) if p.startswith("boot") else e for p, e in src.items()}
        src["boot"]["xattrs"] = label("system_u:object_r:etc_t:s0")
        self.excused(src, {"boot": {"xattrs": self.LABEL}})
        for p in paths:
            for gained in (self.LABEL, self.NONE, label("system_u:object_r:system_map_t:s0")):
                self.counts(f"selinux: 1: {p}", src, {p: {"xattrs": gained}})
        self.counts("selinux: 1: boot/grub/grub.cfg", src, {"boot/grub/grub.cfg": {"xattrs": self.LABEL, "sha256": "cd", "mtime": 2}})
        self.excused(src, {"boot/grub/grub.cfg": {"sha256": "cd", "mtime": 2}},
                     add={"boot/grub/x86_64-efi/new.mod": meta("file", sha256="cd", xattrs=self.LABEL)})
        for bad in ("boot/grub/grubenv", f"{DEB_ID}/grub.cfg"):
            self.counts(f"selinux: 1: {bad}", src, {bad: {"xattrs": self.LABEL}}, "--new-uuids")

    def test_grub_btrfs_cfg_needs_its_script(self):
        cfg, script = "boot/grub/grub-btrfs.cfg", "etc/grub.d/41_snapshots-btrfs"
        src = {**self.SRC, cfg: meta("file")}
        self.counts(f"missing: 1: {cfg}", src, {}, gone=[cfg])
        src[script] = meta("file")
        self.excused(src, {}, gone=[cfg])
        self.excused(src, {cfg: {"sha256": "cd", "mtime": 2}})
        # Garuda: its snapshots came back, and the menu of them didn't.
        src[".snapshots/1/snapshot"] = meta("dir")
        self.excused(src, {}, gone=[cfg])
        src[".snapshots/1/snapshot/etc"] = meta("dir")
        self.counts(f"missing: 1: {cfg}", src, {}, gone=[cfg])
        # Nor another menu, be it empty, nor one that the source hadn't.
        for new in ({"sha256": "cd", "mtime": 2}, {"sha256": "cd", "size": 0, "mtime": 2}):
            self.counts([f"content: 1: {cfg}", f"mtime: 1: {cfg}"], src, {cfg: new})
        self.counts(f"mtime: 1: {cfg}", src, {cfg: {"mtime": 2}})
        self.excused(src, {cfg: {"atime": 2}})
        self.counts(f"extra: 1: {cfg}", {p: e for p, e in src.items() if p != cfg}, {}, add={cfg: meta("file")})

    def test_grub_btrfs_cfg_by_loads_plan(self):
        """Snapshots made before boot are listed again; for later ones the menu stays."""
        cfg, new = "boot/grub/grub-btrfs.cfg", {"sha256": "cd", "mtime": 2}
        src = {**self.SRC, cfg: meta("file"), "etc/grub.d/41_snapshots-btrfs": meta("file")}
        back = {**src, ".snapshots/1/snapshot/etc": meta("dir")}
        head = "# bko-holt load plan for garuda\n# ---- boot ----\n"
        with tempfile.TemporaryDirectory() as tmp:
            early, late, none = (os.path.join(tmp, n) for n in ("early", "late", "none"))
            for p, text in ((early, head), (late, head + "# ---- snapshots ----\n"), (none, "ssh: no answer\n")):
                with open(p, "w") as f:
                    f.write(text)
            for s in (src, back):
                self.excused(s, {cfg: new}, "--plan", early)
                self.counts([f"content: 1: {cfg}", f"mtime: 1: {cfg}"], s, {cfg: new}, "--plan", late)
                self.counts(f"missing: 1: {cfg}", s, {}, "--plan", late, gone=[cfg])
            self.excused(src, {}, "--plan", early, gone=[cfg])
            self.counts(f"missing: 1: {cfg}", back, {}, "--plan", early, gone=[cfg])
            out = self.excused(src, {cfg: new}, "--plan", none)
            self.assertIn(f"no plan to compare the menu of snapshots with: {none}: not load's plan", out)
            self.counts(f"content: 1: {cfg}", back, {cfg: new}, "--plan", none)

    def test_another_systems_grub_on_the_esp(self):
        """Two bootloader-ids: the one whose GRUB is this system's package's is this system's."""
        src = {**self.SRC, f"{DEB_ID}/grubx64.efi": meta("file", sha256="grub"), "boot/efi/EFI/mint/grubx64.efi": meta("file", sha256="aa")}
        self.excused(src, {f"{DEB_ID}/grubx64.efi": {"mtime": 2}})
        self.counts(["content: 1: boot/efi/EFI/mint/grubx64.efi", "mtime: 1: boot/efi/EFI/mint/grubx64.efi"],
                    src, {"boot/efi/EFI/mint/grubx64.efi": {"sha256": "grub", "mtime": 2}})

    def test_grub_at_the_removable_path_only(self):
        """Peppermint: shim, GRUB and MokManager are in EFI/BOOT alone."""
        src = {re.sub("EFI/debian(/shimx64.efi)?", lambda m: "EFI/BOOT/BOOTX64.EFI" if m.group(1) else "EFI/BOOT", p): e for p, e in self.SRC.items()}
        self.excused(src, {f"boot/efi/EFI/BOOT/{f}": {"mtime": 2} for f in ("BOOTX64.EFI", "grubx64.efi", "mmx64.efi", "BOOTX64.CSV", "grub.cfg")})
        self.counts("content: 1: boot/efi/EFI/BOOT/BOOTX64.EFI", src, {"boot/efi/EFI/BOOT/BOOTX64.EFI": {"sha256": "ff"}})

    def test_arm64s_names(self):
        src = {p.replace("x64", "aa64").replace("X64", "AA64").replace("x86_64", "arm64"): e for p, e in self.SRC.items()}
        self.excused(src, {**{p.replace("x64", "aa64").replace("X64", "AA64"): {"sha256": h, "mtime": 2} for p, h in self.LOADERS.items()},
                           "boot/grub/arm64-efi/normal.mod": {"sha256": "cd"}})
        for p, h in ((f"{DEB_ID}/shimaa64.efi", "ff"), (f"{DEB_ID}/grubaa64.efi", "core"), ("boot/efi/EFI/BOOT/BOOTAA64.EFI", "grub")):
            self.counts(f"content: 1: {p}", src, {"boot/grub/arm64-efi/core.efi": {"sha256": "core"}, p: {"sha256": h}})

    def test_opensuses_and_the_stores_packages(self):
        """openSUSE's GRUB files are in usr/share/grub2, NixOS's in the store."""
        for grub, pkg in (("grub2", "usr/share/grub2/i386-pc"), ("grub", "nix/store/h-grub-2.12/lib/grub/i386-pc")):
            src = {f"boot/{grub}": meta("dir"), f"boot/{grub}/i386-pc": meta("dir"), f"boot/{grub}/i386-pc/normal.mod": meta("file"),
                   f"{pkg}/normal.mod": meta("file", sha256="cd")}
            self.excused(src, {f"boot/{grub}/i386-pc/normal.mod": {"sha256": "cd", "mtime": 2}})
            self.counts(f"content: 1: boot/{grub}/i386-pc/normal.mod", src, {f"boot/{grub}/i386-pc/normal.mod": {"sha256": "ff"}})

    def test_bootctls_files(self):
        src = {p: e for p, e in FsEspAtBoot.SRC.items()}
        sd = "boot/EFI/systemd/systemd-bootx64.efi"
        self.excused(src, {sd: {"sha256": "cd", "mtime": 2}, "boot/loader/random-seed": {"sha256": "ff"}}, add={"boot/loader/keys": meta("dir")})
        self.counts(f"content: 1: {sd}", src, {sd: {"sha256": "ff"}})
        # The signed one alone, where the package has it; GRUB's and shim's are no copy of it.
        pkg, fb = "usr/lib/systemd/boot/efi/systemd-bootx64.efi.signed", "boot/EFI/BOOT/BOOTX64.EFI"
        two = {**src, pkg: meta("file", sha256="signed"), "usr/lib/shim/shimx64.efi.signed": meta("file", sha256="shim"), CORE: meta("file", sha256="core")}
        self.excused(two, {sd: {"sha256": "signed"}, fb: {"sha256": "signed"}})
        for h in ("cd", "shim", "core"):
            self.counts(f"content: 2: {fb}, {sd}", two, {sd: {"sha256": h}, fb: {"sha256": h}})
        # Through shim load installs none.
        self.counts(f"content: 1: {sd}", {**src, "boot/EFI/systemd/shim.efi": meta("file")}, {sd: {"sha256": "cd"}})

    def test_pops_kernels_on_the_esp(self):
        esp = "boot/efi/EFI/Pop_OS-1"
        src = {"boot/vmlinuz-6.1": meta("file", sha256="k"), "boot/initrd.img-6.1": meta("file", sha256="i"), esp: meta("dir"),
               f"{esp}/vmlinuz.efi": meta("file"), f"{esp}/initrd.img": meta("file"), f"{esp}/cmdline": meta("file")}
        self.excused(src, {f"{esp}/vmlinuz.efi": {"sha256": "k"}, f"{esp}/initrd.img": {"sha256": "i"}, f"{esp}/cmdline": {"mtime": 2}})
        self.counts(f"content: 1: {esp}/vmlinuz.efi", src, {f"{esp}/vmlinuz.efi": {"sha256": "x"}})

    def test_reformat_changes_grubenv_and_the_stub(self):
        """load names the new filesystem in them (rewrite.rs)."""
        fedora = {"boot/grub2/grubenv": meta("file"), "boot/efi/EFI/fedora/grub.cfg": meta("file"), "boot/efi/EFI/fedora/shimx64.efi": meta("file")}
        two = {"boot/grub2/grubenv": {"sha256": "cd"}, "boot/efi/EFI/fedora/grub.cfg": {"sha256": "cd", "mtime": 2}}
        self.excused(fedora, two, "--reformat", "/=ext4")
        self.counts("content: 2: boot/efi/EFI/fedora/grub.cfg, boot/grub2/grubenv", fedora, two)
        self.counts("content: 1: boot/efi/EFI/fedora/shimx64.efi", fedora, {"boot/efi/EFI/fedora/shimx64.efi": {"sha256": "cd"}}, "--reformat", "/=ext4")

    def test_a_store_systems_loader(self):
        """Guix's GRUB on the ESP is the source's, but in a BackShot2 case
        (--drifted), where load sets the partition number in its prefix and
        may copy it to the fallback path."""
        g, fb = "boot/efi/EFI/Guix/grubx64.efi", "boot/efi/EFI/BOOT/BOOTX64.EFI"
        src = {"gnu/store": meta("dir"), "boot/grub/x86_64-efi": meta("dir"), "boot/efi/EFI": meta("dir"), "boot/efi/EFI/Guix": meta("dir"), g: meta("file")}
        copied = {"boot/efi/EFI/BOOT": meta("dir"), fb: meta("file", sha256="cd")}
        self.counts([f"content: 1: {g}", "extra: 2: boot/efi/EFI/BOOT"], src, {g: {"sha256": "cd"}}, add=copied)
        self.excused(src, {g: {"sha256": "cd"}, "boot/efi/EFI": {"mtime": 2}}, "--drifted", add=copied)
        self.counts(f"content: 1: {g}", src, {g: {"sha256": "cd", "size": 9}}, "--drifted")
        self.counts(f"extra: 1: {fb}", src, {g: {"sha256": "cd"}}, "--drifted", add={**copied, fb: meta("file", sha256="ff")})


class FsReformat(unittest.TestCase):
    """judge.py fs --reformat: the restored files after a btrfs root became ext4 or XFS."""

    judge_plain = Fs.judge

    def judge(self, before, after, *args):
        with tempfile.TemporaryDirectory() as tmp:
            s, t = os.path.join(tmp, "src-meta.json"), os.path.join(tmp, "dst-meta.json")
            for path, d in ((s, before), (t, after)):
                with open(path, "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "fs", FSMETA, s, t, *args], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def base(self):
        return {"etc": meta("dir"), "etc/fstab": meta("file"), "etc/passwd": meta("file"),
                "var": meta("dir", flags=0x00800000), "var/log": meta("dir", flags=0x00800000 | 0x10),
                ".snapshots": meta("dir"), ".snapshots/1": meta("dir"), ".snapshots/1/snapshot": meta("dir"),
                ".snapshots/1/snapshot/usr/bin/perl": meta("file", links=[".snapshots/1/snapshot/usr/bin/perl", "usr/bin/perl", "usr/bin/perl5"]),
                "usr/bin/perl": meta("file", links=[".snapshots/1/snapshot/usr/bin/perl", "usr/bin/perl", "usr/bin/perl5"]),
                "usr/bin/perl5": meta("file", links=[".snapshots/1/snapshot/usr/bin/perl", "usr/bin/perl", "usr/bin/perl5"]),
                "var/lib/k": meta("dir", xattrs={"system.posix_acl_default": "02"})}

    def restored(self, to):
        before = self.base()
        after = copy.deepcopy(before)
        for p in [p for p in after if p.startswith(".snapshots/1/snapshot")]:
            del after[p]
        after["etc/fstab"].update(sha256="cd", mtime=2)
        after["var"]["flags"] = 0x1000 if to == "ext4" else 0
        after["var/log"]["flags"] = 0x10
        for p in ("usr/bin/perl", "usr/bin/perl5"):
            after[p]["links"] = ["usr/bin/perl", "usr/bin/perl5"]
        if to == "ext4":
            after["lost+found"] = meta("dir")
        else:
            after["var/lib/k"]["xattrs"]["trusted.SGI_ACL_DEFAULT"] = "03"
        return before, after

    def test_onto_ext4(self):
        before, after = self.restored("ext4")
        rc, out = self.judge(before, after, "--reformat", "/=ext4")
        self.assertEqual(rc, 0, out)
        self.assertIn("mke2fs's lost+found", out)
        self.assertEqual(self.judge(before, after)[0], 1)

    def test_onto_xfs(self):
        before, after = self.restored("xfs")
        rc, out = self.judge(before, after, "--reformat", "/=xfs")
        self.assertEqual(rc, 0, out)
        self.assertIn("trusted.SGI_ACL_*", out)

    def test_lost_found_only_onto_ext4(self):
        before, after = self.restored("xfs")
        after["lost+found"] = meta("dir")
        self.assertIn("DIFF extra: 1: lost+found", self.judge(before, after, "--reformat", "/=xfs")[1])

    def test_sgi_acl_only_onto_xfs_and_beside_an_acl(self):
        before, after = self.restored("ext4")
        after["var/lib/k"]["xattrs"]["trusted.SGI_ACL_DEFAULT"] = "03"
        self.assertIn("DIFF trusted-xattr", self.judge(before, after, "--reformat", "/=ext4")[1])
        before, after = self.restored("xfs")
        after["etc"]["xattrs"]["trusted.SGI_ACL_FILE"] = "03"
        self.assertIn("DIFF trusted-xattr: 1: etc", self.judge(before, after, "--reformat", "/=xfs")[1])

    def test_other_flags_still_count(self):
        before, after = self.restored("ext4")
        after["var/log"]["flags"] = 0
        self.assertIn("DIFF inode flags: 1: var/log", self.judge(before, after, "--reformat", "/=ext4")[1])

    def test_other_files_still_count(self):
        before, after = self.restored("ext4")
        after["etc/passwd"]["sha256"] = "ef"
        del after["etc"]
        out = self.judge(before, after, "--reformat", "/=ext4")[1]
        self.assertIn("DIFF content: 1: etc/passwd", out)
        self.assertIn("DIFF missing: 1: etc", out)

    def test_links_broken_otherwise_still_count(self):
        before, after = self.restored("ext4")
        after["usr/bin/perl"]["links"] = after["usr/bin/perl5"]["links"] = None
        self.assertIn("DIFF hard links: 2", self.judge(before, after, "--reformat", "/=ext4")[1])

    def test_a_mount_elsewhere(self):
        """--reformat /home=ext4: lost+found is /home's, not /'s."""
        before, after = self.restored("ext4")
        out = self.judge(before, after, "--reformat", "/home=ext4")[1]
        self.assertIn("DIFF extra: 1: lost+found", out)
        self.assertIn("DIFF inode flags", out)

    def test_anduinos_snapshot_manager_left_out(self):
        """anduinos2 /=ext4 (rel11rf, 2026-11-21): load leaves out the snapshot
        manager's read-only snapshots, a deployment's root and a personal
        snapshot's home, their directories kept; anything else under them counts."""
        before, after = self.restored("ext4")
        m = ".snapshots/anduinos-btrfs-snapshots-manager"
        dep, per = f"{m}/deployments/e707f13a/root", f"{m}/personal/snapshots/275f6e22/home"
        for p in (m, f"{m}/deployments", f"{m}/deployments/e707f13a", dep, f"{m}/personal", f"{m}/personal/snapshots", f"{m}/personal/snapshots/275f6e22", per):
            before[p] = meta("dir")
            after[p] = meta("dir")
        for p in (f"{dep}/bin", f"{dep}/etc/passwd", f"{per}/m/.bashrc"):
            before[p] = meta("file")
        rc, out = self.judge(before, after, "--reformat", "/=ext4")
        self.assertEqual(rc, 0, out)
        self.assertIn("AnduinOS's snapshot manager's", out)
        before[f"{m}/deployments/e707f13a/state.json"] = meta("file")
        self.assertIn(f"DIFF missing: 1: {m}/deployments/e707f13a/state.json", self.judge(before, after, "--reformat", "/=ext4")[1])

    def test_swap_file_nocow_onto_btrfs(self):
        """ubuntu24-luks /=btrfs (bs2all-20261128-101037 B1-swapbtrfs): load's
        rewrite makes /swap.img again with chattr +C, the swap file of the
        source's dump (--swap-files-of); C gained on anything else, or with
        another flag, or without the dump, onto another type, still counts."""
        before = {"etc": meta("dir"), "swap.img": meta("file", flags=0), "srv/big": meta("file", flags=0)}
        after = copy.deepcopy(before)
        for p in after:
            after[p]["btrfs"] = True
        after["swap.img"]["flags"] = 0x00800000
        with tempfile.TemporaryDirectory() as tmp:
            dump = os.path.join(tmp, "src.json")
            with open(dump, "w") as f:
                json.dump({"storage": {"swaps": [{"file": "/swap.img", "type": "file"}],
                                       "fstab": [{"spec": "/dev/mapper/sw", "file": "none", "type": "swap", "resolves_to": "dm-1"}]}}, f)
            sw = ("--swap-files-of", dump)
            rc, out = self.judge(before, after, "--reformat", "/=btrfs", *sw)
            self.assertEqual(rc, 0, out)
            self.assertIn("a swap file made again without copy-on-write", out)
            self.assertIn("DIFF inode flags: 1: swap.img", self.judge(before, after, "--reformat", "/=btrfs")[1])
            self.assertIn("DIFF inode flags: 1: swap.img", self.judge(before, after, "--reformat", "/=xfs", *sw)[1])
            self.assertIn("DIFF inode flags: 1: swap.img", self.judge(before, after, *sw)[1])
            other = copy.deepcopy(after)
            other["srv/big"]["flags"] = 0x00800000
            self.assertIn("DIFF inode flags: 1: srv/big", self.judge(before, other, "--reformat", "/=btrfs", *sw)[1])
            more = copy.deepcopy(after)
            more["swap.img"]["flags"] = 0x00800000 | 0x10
            self.assertIn("DIFF inode flags: 1: swap.img", self.judge(before, more, "--reformat", "/=btrfs", *sw)[1])
            # Made again, but its bytes not the source's: still a difference.
            lost = copy.deepcopy(after)
            lost["swap.img"]["sha256"] = "ef"
            self.assertIn("DIFF content: 1: swap.img", self.judge(before, lost, "--reformat", "/=btrfs", *sw)[1])
            # From btrfs (C kept by the restore) there's nothing to excuse.
            src = copy.deepcopy(before)
            src["swap.img"]["btrfs"] = True
            self.assertIn("DIFF inode flags: 1: swap.img", self.judge(src, after, "--reformat", "/=btrfs", *sw)[1])


class TimeshiftLeftOut(unittest.TestCase):
    """biglinux (bl4-1): Timeshift's snapshots under the top level's
    timeshift-btrfs/snapshots/ aren't in the backup, and load doesn't make
    them; they, and their qgroups, come off the source's dump.  Anything else
    missing still counts."""

    judge = Geli.judge
    TS = ["timeshift-btrfs/snapshots/2026-11-14_04-34-40/@", "timeshift-btrfs/snapshots/2026-11-14_04-57-19/@"]

    def biglinux(self, paths, mounted=("@", "@home"), qgroups=None):
        subs = [{"id": 256 + i, "gen": 10, "parent": 5, "top_level": 5, "uuid": f"u{i}",
                 "parent_uuid": "u0" if "timeshift" in p else None, "path": f"<FS_TREE>/{p}", "readonly": False, "properties": None}
                for i, p in enumerate(paths)]
        fs = {"uuid": "ac84b05f-63a3-4f7d-bafa-1c337613895c", "devices": ["vda2"], "mounted": True,
              "mounted_subvolumes": [{"target": "/" + m.lstrip("@"), "subvol": "/" + m} for m in mounted],
              "subvolumes": subs, "default_subvolume": {"id": 5}, "quota_enabled": qgroups is not None, "qgroups": qgroups}
        return dump([disk("vda", 24 * GIB, [part("vda2", 2, 616448, 49711104, btrfs(49711104 * 512), gpt=True)], gpt=True)], btrfs=[fs])

    def test_timeshifts_snapshots_are_left_out(self):
        rc, out = self.judge(self.biglinux(["@", "@home", "@swapfile", *self.TS]), self.biglinux(["@", "@home", "@swapfile"]))
        self.assertEqual(rc, 0, out)
        self.assertIn(f"left out (Timeshift's snapshots aren't in the backup, and load doesn't make them): 2: {', '.join(self.TS)}", out)

    def test_their_qgroups_go_with_them(self):
        q = lambda *ids: [{"qgroupid": f"0/{i}", "referenced": 1, "exclusive": 1} for i in ids]
        rc, out = self.judge(self.biglinux(["@", "@home", *self.TS], qgroups=q(256, 257, 258, 259)), self.biglinux(["@", "@home"], qgroups=q(256, 257)))
        self.assertEqual(rc, 0, out)
        rc, out = self.judge(self.biglinux(["@", "@home", *self.TS], qgroups=q(256, 257, 258, 259)), self.biglinux(["@", "@home"], qgroups=q(256)))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.btrfs.0.qgroups.1.qgroupid", out)

    def test_one_made_after_all_is_a_difference(self):
        rc, out = self.judge(self.biglinux(["@", "@home", *self.TS]), self.biglinux(["@", "@home", *self.TS]))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.btrfs.0.subvolumes.2.path", out)

    def test_other_subvolumes_still_count(self):
        """An unmounted subvolume that isn't Timeshift's, one a mount reaches
        under timeshift-btrfs, and a Timeshift path below the top level."""
        for gone in ("@snapshots", "timeshift-btrfs/snapshots/X/@", "@/timeshift-btrfs/snapshots/X/@", "timeshift-btrfs/X/@"):
            mounted = ("@", "@home", gone) if gone == "timeshift-btrfs/snapshots/X/@" else ("@", "@home")
            rc, out = self.judge(self.biglinux(["@", "@home", gone], mounted), self.biglinux(["@", "@home"], mounted))
            self.assertEqual(rc, 1, f"{gone}: {out}")
            self.assertIn("DIFF storage.btrfs.0.subvolumes.2.path", out)
            self.assertNotIn("left out", out)


class TopRow(unittest.TestCase):
    """biglinux with the row that says the backup has the btrfs's top level
    (docs/design/unreached-subvolumes.md): in the dump that load was given
    (--row), or in the source's own.  What the row covers must come back."""

    biglinux, TS = TimeshiftLeftOut.biglinux, TimeshiftLeftOut.TS
    UUID = "ac84b05f-63a3-4f7d-bafa-1c337613895c"

    def row(self, src, exclude=("/@", "/@home"), **other):
        d = copy.deepcopy(src)
        d["storage"]["backup_sources"] = [{"path": "/", "from": "/", "device": "vda2", "fstype": "btrfs", "subvol": "/@"},
                                          dict({"path": f"/.bko-holt/btrfs/{self.UUID}", "from": None, "device": "vda2", "fstype": "btrfs",
                                                "subvol": "/", "exclude": list(exclude)}, **other)]
        return d

    def judge(self, src, dst, row=None):
        with tempfile.NamedTemporaryFile("w", suffix=".json") as f:
            json.dump(row, f)
            f.flush()
            return Fit.judge(self, src, dst, *(["--row", f.name] if row else []))

    def test_a_missing_timeshift_snapshot_is_a_difference(self):
        src, less = self.biglinux(["@", "@home", *self.TS]), self.biglinux(["@", "@home", self.TS[0]])
        rc, out = self.judge(src, less, self.row(src))
        self.assertEqual(rc, 1, out)
        self.assertIn(f'DIFF storage.btrfs.0.subvolumes.3.path: "{self.TS[1]}" -> "<absent>"', out)
        self.assertNotIn("left out", out)
        self.assertEqual(self.judge(src, src, self.row(src))[0], 0)

    def test_the_sources_own_row(self):
        src, less = self.biglinux(["@", "@home", *self.TS]), self.biglinux(["@", "@home"])
        rc, out = self.judge(self.row(src), self.row(less))
        self.assertEqual(rc, 1, out)
        self.assertNotIn("left out", out)

    def test_one_that_the_row_leaves_out_is_excused(self):
        src, less = self.biglinux(["@", "@home", *self.TS]), self.biglinux(["@", "@home", self.TS[0]])
        for x in (self.TS[1], self.TS[1].rpartition("/")[0]):
            rc, out = self.judge(src, less, self.row(src, ["/@", "/@home", "/" + x]))
            self.assertEqual(rc, 0, out)
            self.assertIn(f"load doesn't make them): 1: {self.TS[1]}", out)

    def test_what_is_no_row(self):
        src, less = self.biglinux(["@", "@home", *self.TS]), self.biglinux(["@", "@home"])
        for other in ({"from": "/mnt"}, {"fstype": "xfs"}, {"path": "/.bko-holt/btrfs/11111111-1111-4111-8111-111111111111"}):
            self.assertEqual(self.judge(src, less, self.row(src, **other))[0], 0, other)

    def files(self, d, **has):
        d = copy.deepcopy(d)
        for v in d["storage"]["btrfs"][0]["subvolumes"]:
            name = v["path"].removeprefix("<FS_TREE>/")
            if name in has:
                v["space"] = {"has_files": has[name]}
        return d

    def test_a_subvolume_that_came_back_empty(self):
        plain = self.biglinux(["@", "@home", "data", "database"])
        full, empty = self.files(plain, data=True, database=True), self.files(plain, data=False, database=True)
        why = "DIFF emptied: data: it had files on the source, the backup has them, and it is empty here"
        rc, out = self.judge(full, empty, self.row(full))
        self.assertEqual((rc, out.count("DIFF")), (1, 1), out)
        self.assertIn(why, out)
        for name, src, dst, row in (
                ("no row", full, empty, None),
                ("the row leaves it out", full, empty, self.row(full, ["/@", "/@home", "/data"])),
                ("empty on the source", empty, empty, self.row(full)),
                ("the restored dump doesn't say", full, self.files(plain), self.row(full)),
                ("all there", full, full, self.row(full))):
            rc, out = self.judge(src, dst, row)
            self.assertEqual(rc, 0, f"{name}: {out}")
        # (A name that only begins with an excluded one isn't excluded.)
        self.assertIn(why.replace("data:", "database:"), self.judge(full, self.files(plain, data=True, database=False), self.row(full, ["/@", "/data"]))[1])

    def parents(self, d, **of):
        d = copy.deepcopy(d)
        for v in d["storage"]["btrfs"][0]["subvolumes"]:
            name = v["path"].removeprefix("<FS_TREE>/")
            if name in of:
                v["parent_uuid"] = of[name]
        return d

    def test_a_snapshot_that_comes_back_with_the_rest_has_no_parent(self):
        """Rule R2: load makes one as a snapshot only if it has files, nothing is nested in it and a mounted live one is related to it."""
        ts = self.TS[0]
        nested = self.biglinux(["@", "@home", ts, ts + "/var/lib/machines"])
        nested = self.parents(nested, **{ts + "/var/lib/machines": None})
        alone = self.parents(self.biglinux(["@", "@home", "vol", "snap"]), snap="u2")
        empty = self.files(self.biglinux(["@", "@home", ts]), **{ts: False})
        for name, src, gone in (("nested", nested, ts), ("its origin isn't mounted", alone, "snap"), ("empty", empty, ts)):
            rc, out = self.judge(src, self.parents(src, **{gone: None}), self.row(src))
            self.assertEqual(rc, 0, f"{name}: {out}")
            self.assertIn(f"restored in full, so with no parent (rule R2 of docs/design/unreached-subvolumes.md): {gone}\n", out)
            self.assertEqual(self.judge(src, self.parents(src, **{gone: None}))[0], 1, f"{name}, with no row")
        plain = self.biglinux(["@", "@home", ts])
        self.assertIn("parent_uuid: true -> false", self.judge(plain, self.parents(plain, **{ts: None}), self.row(plain))[1])

    def test_an_old_root_made_as_a_snapshot(self):
        """It has no parent on the source, and gets one here, and the ID that load's plan says."""
        src = self.parents(self.biglinux(["@", "@home", "@old", "later", "other"]), **{"@": "u2"})
        dst = self.parents(src, **{"@old": "u0", "@": "u2"})
        rc, out = self.judge(src, dst, self.row(src))
        self.assertEqual(rc, 0, out)
        self.assertIn("with no parent on the source, made as snapshots of a relative here: @old\n", out)
        self.assertIn("parent_uuid: false -> true", self.judge(src, self.parents(src, other="u0"), self.row(src))[1])
        vs = dst["storage"]["btrfs"][0]["subvolumes"]
        vs[2]["id"] = 262
        with tempfile.NamedTemporaryFile("w", suffix=".txt") as plan, tempfile.NamedTemporaryFile("w", suffix=".json") as row:
            plan.write(f"# bko-holt load plan for x\n#   - btrfs {self.UUID}: @old: ID 258 on the source, 261 here (a subvolume made after it on the source is made first here)\n")
            json.dump(self.row(src), row)
            plan.flush()
            row.flush()
            args = ["--row", row.name, "--plan", plan.name]
            self.assertIn("subvolumes.2.id: 261 -> 262", Fit.judge(self, src, dst, *args)[1])
            vs[2]["id"] = 261
            rc, out = Fit.judge(self, src, dst, *args)
            self.assertEqual(rc, 0, out)
            self.assertIn("@old 258 -> 261", out)

    def test_a_live_root_made_from_a_snapshot(self):
        """After `timeshift --restore` @ is a copy of a date, which load makes after it: @ has no parent here, the date has."""
        ts = self.TS[0]
        src = self.parents(self.biglinux(["@", "@home", ts, "@old"]), **{"@": "u2", ts: "u3"})
        dst = self.parents(src, **{"@": None, ts: "u0", "@old": "u0"})
        rc, out = self.judge(src, dst, self.row(src))
        self.assertEqual(rc, 0, out)
        self.assertIn("made before it here, so with no parent: @\n", out)
        for name, a, b, row in (("no row", src, dst, None), ("the row leaves the date out", src, dst, self.row(src, ["/@", "/@home", "/" + ts, "/@old"])),
                                ("it is a copy of a live one", self.parents(src, **{"@": "u1"}), dst, self.row(src)),
                                ("the other way round", self.parents(src, **{"@": None}), self.parents(dst, **{"@": "u2"}), self.row(src))):
            self.assertRegex(self.judge(a, b, row)[1], r"DIFF storage\.btrfs\.0\.subvolumes\.0\.parent_uuid", name)


class TopSnaps(unittest.TestCase):
    """judge.py snaps: what ht1.sh's SNAPS said with HT_TOP_ROW."""

    MIB = 1 << 20
    TS = TimeshiftLeftOut.TS
    row, biglinux, UUID, parents = TopRow.row, TopRow.biglinux, TopRow.UUID, TopRow.parents

    def said(self, **sizes):
        """In MiB: (total, excl, shared[, ro])."""
        out = []
        for name, (total, excl, shared, *ro) in sizes.items():
            size = f"total={total * self.MIB} excl={excl * self.MIB} shared={shared * self.MIB}"
            out.append(f"{name} {size}" if name in ("ALL", "BOOT") else f"SNAP {name} ro={ro[0] if ro else 'false'} {size} bootx=0")
        return "\n".join(out) + "\nend\n"

    def judge(self, src, dst, layout=None):
        with tempfile.TemporaryDirectory() as tmp:
            f = [os.path.join(tmp, str(i)) for i in range(3)]
            for path, text in zip(f, (json.dumps(layout or self.row(self.biglinux(["@", "@home", *self.TS]))), src, dst)):
                with open(path, "w") as o:
                    o.write(text)
            r = subprocess.run([sys.executable, "-I", JUDGE, "snaps", *f], capture_output=True, text=True)
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout

    def sizes(self, **other):
        a, b = self.TS
        return dict({"@": (200, 3, 197), "@home": (10, 10, 0), a: (200, 2, 198), b: (200, 2, 198), "ALL": (610, 17, 200), "BOOT": (50, 0, 50)}, **other)

    def test_all_shared(self):
        src = self.said(**self.sizes())
        rc, out = self.judge(src, src)
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines()[-1], "ok beside the live subvolumes the btrfs holds 7.0 MiB (source 7.0 MiB, and up to 114.0 MiB more is right)")

    def test_snapshots_that_share_only_with_each_other(self):
        """Nothing is any one's alone, and the live system's extents are there twice."""
        a, b = self.TS
        rc, out = self.judge(self.said(**self.sizes()), self.said(**self.sizes(**{"@": (200, 200, 0), a: (200, 0, 200), b: (200, 0, 200), "ALL": (610, 210, 200)})))
        self.assertEqual((rc, out.count("FAIL")), (1, 1), out)
        self.assertIn("FAIL beside the live subvolumes the btrfs holds 200.0 MiB (source 7.0 MiB", out)

    def test_growth_of_the_live_system_is_no_fault(self):
        rc, out = self.judge(self.said(**self.sizes()), self.said(**self.sizes(**{"@home": (900, 900, 0), "ALL": (1500, 907, 200)})))
        self.assertEqual(rc, 0, out)

    def test_one_in_full_missing_or_writable(self):
        a = self.TS[0]
        ro = self.said(**self.sizes(**{a: (200, 2, 198, "true")}))
        self.assertIn(f"FAIL {a} ro=false excl 190.0 MiB (source 2.0 MiB) of 200.0 MiB", self.judge(self.said(**self.sizes()), self.said(**self.sizes(**{a: (200, 190, 10)})))[1])
        self.assertIn(f"FAIL {a} not read-only", self.judge(ro, self.said(**self.sizes()))[1])
        less = self.sizes()
        del less[a]
        self.assertIn(f"FAIL {a}: no sizes from the restored system", self.judge(self.said(**self.sizes()), self.said(**less))[1])

    def test_no_whole_btrfs(self):
        less = self.sizes()
        del less["ALL"], less["@home"]
        rc, out = self.judge(self.said(**self.sizes()), self.said(**less))
        self.assertEqual(rc, 1, out)
        self.assertIn("isn't checked: /ALL (restored), @home (restored)", out)

    def test_one_that_comes_back_with_the_rest_is_in_full(self):
        a, sub = self.TS[0], self.TS[0] + "/var/lib/machines"
        layout = self.row(self.parents(self.biglinux(["@", "@home", *self.TS, sub]), **{sub: None}))
        full = self.sizes(**{a: (200, 200, 0), sub: (0, 0, 0), "ALL": (610, 215, 200)})
        rc, out = self.judge(self.said(**self.sizes(**{sub: (0, 0, 0)})), self.said(**full), layout)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"ok {a} restored in full, 200.0 MiB", out)

    def test_an_odd_name(self):
        layout = self.row(self.biglinux(["@", "@home", "a b ro=x"]))
        rc, out = self.judge(*[self.said(**self.sizes(**{"a b ro=x": (1, 1, 0)}))] * 2, layout)
        self.assertEqual(rc, 0, out)
        self.assertIn("ok a b ro=x restored in full", out)


class SharedSnapshotIds(unittest.TestCase):
    """kdelinux (K7): @system/.etc.EPOCH, a read-write snapshot of
    @system/etc (ID 262 on the source), is a shared snapshot, made after the
    main restore, so after etc.mstack.v/'s subvolumes (263..267) that format
    makes: it gets 268 (load's plan note).  Its ID and its qgroup's are
    compared as 268; anything else about the IDs still counts.  Since load
    makes the live ones first, only its plan says which ID each gets."""

    judge = Geli.judge
    # (path, source ID, ID here, a snapshot's origin's path)
    SUBS = [("@system", 256, 256, None), ("@system/etc", 257, 257, None), ("@system/srv", 258, 258, None),
            ("@system/.etc.1795820164", 262, 268, "@system/etc"),
            ("etc.mstack.v/etc_202611240254.mstack", 263, 263, None), ("@system/home/tester", 264, 264, None),
            ("etc.mstack.v/etc_202611270255.mstack", 267, 267, "etc.mstack.v/etc_202611240254.mstack")]

    def kde(self, restored, subs=SUBS, qgroups=True, change=None):
        ids = {p: (b if restored else a) for p, a, b, _ in subs}
        vs = [{"id": ids[p], "gen": 10, "parent": 5 if "/" not in p else 256, "top_level": 5 if "/" not in p else 256,
               "uuid": f"u{ids[p]}{'r' if restored else ''}", "parent_uuid": f"u{ids[o]}{'r' if restored else ''}" if o else None,
               "path": p, "readonly": False, "properties": {"ro": "false"}} for p, _, _, o in sorted(subs, key=lambda s: ids[s[0]])]
        qs = [{"qgroupid": f"0/{v['id']}", "referenced": 1, "exclusive": 1, "parents": [], "path": v["path"]} for v in vs]
        if change:
            change(vs, qs)
        fs = {"uuid": "2925f3bf-e7f3-40b4-8b04-66046ae6a4c5", "devices": ["vda2"], "mounted": True,
              "mounted_subvolumes": [{"target": "/", "subvol": "/@system"}], "subvolumes": vs,
              "default_subvolume": {"id": 5}, "quota_enabled": qgroups, "qgroups": qs if qgroups else None}
        return dump([disk("vda", 24 * GIB, [part("vda2", 2, 616448, 49711104, btrfs(49711104 * 512), gpt=True)], gpt=True)], btrfs=[fs])

    def test_a_shared_snapshot_made_after_format_takes_the_next_id(self):
        rc, out = self.judge(self.kde(False), self.kde(True))
        self.assertEqual(rc, 0, out)
        self.assertIn("compared with their IDs here", out)
        self.assertIn("@system/.etc.1795820164 262 -> 268", out)
        self.assertNotIn("DIFF", out)

    def test_without_qgroups_too(self):
        rc, out = self.judge(self.kde(False, qgroups=False), self.kde(True, qgroups=False))
        self.assertEqual(rc, 0, out)

    def test_its_qgroup_must_follow(self):
        def q(vs, qs):
            next(g for g in qs if g["path"] == "@system/.etc.1795820164")["qgroupid"] = "0/269"
        rc, out = self.judge(self.kde(False), self.kde(True, change=q))
        self.assertEqual(rc, 1, out)
        self.assertIn("qgroupid", out)

    def test_a_subvolume_in_it_follows_it(self):
        """One nested in it (made before it and moved there, keeping its
        ID): its parent is the snapshot's ID here, and nothing else."""
        subs = self.SUBS + [("@system/.etc.1795820164/x", 259, 259, None)]

        def nest(to):
            def f(vs, qs):
                v = next(v for v in vs if v["path"] == "@system/.etc.1795820164/x")
                v["parent"] = v["top_level"] = to
            return f
        rc, out = self.judge(self.kde(False, subs, change=nest(262)), self.kde(True, subs, change=nest(268)))
        self.assertEqual(rc, 0, out)
        rc, out = self.judge(self.kde(False, subs, change=nest(262)), self.kde(True, subs, change=nest(256)))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.btrfs.0.subvolumes.2.parent: 268 -> 256", out)

    # Two more, which were made before it on the source.
    MORE = [("@system/.etc.1795820165", 261, "@system/etc"), ("@system/.etc.1795820166", 260, "@system/etc")]

    def more(self, *here):
        return self.SUBS + [(p, a, b, o) for (p, a, o), b in zip(self.MORE, here)]

    AFTER = "a subvolume made after it on the source is made first here"
    GAP = "too many IDs before it are no subvolume's here"
    UUID = "2925f3bf-e7f3-40b4-8b04-66046ae6a4c5"

    def planned(self, src, dst, *moves, why=AFTER, uuid=UUID, head="# bko-holt load plan for /mnt/share/layout.json\n"):
        """judge.py --plan, the plan announcing MOVES ("PATH: ID A on the source, B here")."""
        with tempfile.TemporaryDirectory() as tmp:
            s, t, p = (os.path.join(tmp, n) for n in ("src.json", "dst.json", "plan.txt"))
            for path, d in ((s, src), (t, dst)):
                with open(path, "w") as f:
                    json.dump(d, f)
            with open(p, "w") as f:
                f.write(f"{head}#\n# Notes:\n" + "".join(f"#   - btrfs {uuid}: {m} ({why})\n" for m in moves) + "\n# ---- partition ----\n")
            r = subprocess.run([sys.executable, "-I", JUDGE, "--plan", p, s, t], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def differs(self, subs, *moves, **kw):
        rc, out = self.planned(self.kde(False, subs), self.kde(True, subs), *moves, **kw)
        self.assertEqual(rc, 1, out)
        self.assertRegex(out, r"(?m)^DIFF storage\.btrfs\.0\.subvolumes\.\d+\.id")
        return out

    # cmp1's and cmp2's kdelinux: the live /etc is made first and gets the ID of a snapper
    # snapshot, which is made last; the newest /etc layer, a snapshot too, keeps its own above it.
    SNAPPER = "@system/home/tester/.snapshots/1/snapshot"
    LIVE = [(p, a, 266 if a == 262 else b, o) for p, a, b, o in SUBS] + [(SNAPPER, 266, 268, "@system/home/tester")]
    ETC = "@system/.etc.1795820164: ID 262 on the source, 266 here"
    SLOT = SNAPPER + ": ID 266 on the source, 268 here"

    def test_live_first_as_the_plan_says(self):
        rc, out = self.planned(self.kde(False, self.LIVE), self.kde(True, self.LIVE), self.ETC, self.SLOT)
        self.assertEqual(rc, 0, out)
        self.assertIn("(each as load's plan announced it): @system/.etc.1795820164 262 -> 266\n", out)

    def test_a_move_the_plan_has_not(self):
        """None announced; another ID; another source ID; another filesystem's."""
        self.differs(self.LIVE)
        self.differs(self.LIVE, self.SLOT)
        self.assertIn(".id: 269 -> 266", self.differs(self.LIVE, self.ETC.replace("266", "269"), self.SLOT))
        self.assertNotIn("as load's plan announced", self.differs(self.LIVE, self.ETC.replace("262", "263"), self.SLOT))
        self.differs(self.LIVE, self.ETC, uuid="2925f3bf-0000-40b4-8b04-66046ae6a4c5")

    def test_an_announced_move_that_did_not_happen(self):
        kept = [(p, a, a, o) for p, a, b, o in self.LIVE]
        self.assertIn(".id: 266 -> 262", self.differs(kept, self.ETC))

    def test_a_move_load_had_no_reason_for(self):
        """The plan announces it, and it happened; but no later one was made
        before it, or it is no snapshot, here or on the source."""
        last = [s for s in self.SUBS if s[1] <= 262]
        self.differs(last, self.ETC.replace("266", "268"))
        above = [s for s in self.SUBS if s[1] < 262] + [("@system/.etc.1795820164", 262, 263, "@system/etc"), ("@system/home/tester", 264, 264, None)]
        self.differs(above, self.ETC.replace("266", "263"))
        plain = [(p, a, b, None if a == 262 else o) for p, a, b, o in self.LIVE]
        self.differs(plain, self.ETC, self.SLOT)
        for src, dst in ((plain, self.LIVE), (self.LIVE, plain)):
            rc, out = self.planned(self.kde(False, src), self.kde(True, dst), self.ETC, self.SLOT)
            self.assertEqual(rc, 1, out)
            self.assertNotIn("as load's plan announced", out)

    def test_a_snapper_snapshot_made_before_it(self):
        """The later one may be snapper's."""
        subs = [s for s in self.SUBS if s[1] < 262] + [("@system/.etc.1795820164", 262, 263, "@system/etc"), (self.SNAPPER, 264, 262, "@system")]
        rc, out = self.planned(self.kde(False, subs), self.kde(True, subs), *self.notes(subs))
        self.assertEqual(rc, 0, out)

    def snapper(self, subs, *moves, want=1, **kw):
        rc, out = self.planned(self.kde(False, subs), self.kde(True, subs), *moves, **kw)
        self.assertEqual(rc, want, out)
        self.assertEqual("DIFF snapper-ids: " in out, bool(want), out)
        self.assertNotIn("DIFF storage.", out)
        return out

    def test_a_snapper_snapshots_id_is_the_plans(self):
        """The one announced: not the source's, and no other."""
        says = "the IDs that load's plan says: 1\n"
        self.assertIn(says, self.snapper(self.LIVE, self.ETC, self.SLOT, want=0))
        for here in (768, 266):
            subs = [(p, a, here if p == self.SNAPPER else 265 if a == 262 else b, o) for p, a, b, o in self.LIVE]
            out = self.snapper(subs, self.ETC.replace("266", "265"), self.SLOT)
            self.assertIn(f"DIFF snapper-ids: btrfs {self.UUID}: {self.SNAPPER}: ID {here}, not 268 (as load's plan announced)", out)
            self.assertNotIn(says, out)

    def test_a_snapper_snapshot_the_plan_has_not(self):
        """It keeps the source's ID: no note, one for another source ID, or
        another filesystem's."""
        own = self.SUBS[:3] + [(self.SNAPPER, 266, 266, "@system")]
        self.snapper(own, want=0)
        moved = self.SUBS[:3] + [(self.SNAPPER, 266, 268, "@system")]
        note = self.SLOT
        for notes, uuid in (((), self.UUID), ((note.replace("266", "265"),), self.UUID), ((note,), "2925f3bf-0000-40b4-8b04-66046ae6a4c5")):
            self.assertIn(f"{self.SNAPPER}: ID 268, not 266 (the source's, as load's plan announced no other)", self.snapper(moved, *notes, uuid=uuid))

    def test_a_subvolume_in_a_snapper_snapshot_too(self):
        """A transactional system's /etc of each slot."""
        etc = self.SNAPPER + "/etc"
        for here, want in ((269, 0), (270, 1)):
            subs = self.LIVE + [(etc, 268, here, None)]
            out = self.snapper(subs, self.ETC, self.SLOT, f"{etc}: ID 268 on the source, 269 here", want=want)
            self.assertEqual(f"{etc}: ID 270, not 269 " in out, bool(want), out)

    def test_snapper_snapshots_after_a_rollback(self):
        """Slot 2 is / and made first; slot 1 gets the ID after it, and so slot 3
        the next, with no later one made before it: the plan's IDs, all the same."""
        slot = "@system/.snapshots/{}/snapshot".format
        subs = self.SUBS[:3] + [(slot(1), 259, 261, None), (slot(2), 260, 260, None), (slot(3), 261, 262, slot(2))]
        self.assertIn("the IDs that load's plan says: 3\n", self.snapper(subs, *self.notes(subs), want=0))
        self.assertIn(f"{slot(3)}: ID 262, not 261 ", self.snapper(subs, *self.notes(subs)[:1]))

    def test_a_snapper_snapshots_id_with_no_plan(self):
        """Not compared; nor is one that is missing, which is a DIFF by its path."""
        subs = self.SUBS[:3] + [(self.SNAPPER, 266, 768, "@system")]
        rc, out = self.judge(self.kde(False, subs), self.kde(True, subs))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("load's plan", out)
        self.snapper(subs, want=0, head="ssh: connect to host\n")
        rc, out = self.planned(self.kde(False, subs), self.kde(True, self.SUBS[:3]), *self.notes(subs))
        self.assertEqual(rc, 1, out)
        self.assertNotIn("snapper-ids", out)
        self.assertIn("DIFF storage.btrfs.0.subvolumes.3.path", out)

    def test_the_golden_plans_of_snapper_systems(self):
        """Each guest's own dump, with the IDs its golden plan says, passes the
        check; with another ID for any one of its snapper snapshots, it doesn't."""
        corpus = os.path.join(HERE, "../../holt/tests/corpus")
        if not os.path.isdir(corpus):
            self.skipTest("no corpus of bko-holt here")
        import importlib.util
        spec = importlib.util.spec_from_file_location("judge_under_test", JUDGE)
        judge = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(judge)
        for guest, count in (("tumbleweed", 2), ("garuda", 4), ("kdelinux", 1), ("microos", 16)):
            plan = os.path.join(corpus, guest, "plan.txt")
            with open(os.path.join(corpus, guest, "src.json")) as f:
                src = json.load(f)
            told = judge.plan_moved_ids(plan)
            dst = copy.deepcopy(src)
            for fs in dst["storage"]["btrfs"]:
                for v in fs["subvolumes"]:
                    moved = told.get(fs["uuid"], {}).get(v["path"].removeprefix("<FS_TREE>/"))
                    v["id"] = moved[1] if moved else v["id"]
            self.assertEqual(judge.snapper_ids(src, dst, told), ([], count), guest)
            for fs in dst["storage"]["btrfs"]:
                for v in fs["subvolumes"]:
                    if "/.snapshots/" in v["path"]:
                        v["id"] += 500
                        self.assertEqual(len(judge.snapper_ids(src, dst, told)[0]), 1, f"{guest}: {v['path']}")
                        v["id"] -= 500

    def test_too_many_ids_before_it(self):
        """More than load burns: the next free one, which is lower."""
        for gap, want in ((4097, 0), (4096, 1)):
            subs = [s for s in self.SUBS if s[1] < 262] + [("@system/.etc.1795820164", 259 + gap, 259, "@system/etc")]
            rc, out = self.planned(self.kde(False, subs), self.kde(True, subs), f"@system/.etc.1795820164: ID {259 + gap} on the source, 259 here", why=self.GAP)
            self.assertEqual(rc, want, out)

    def notes(self, subs):
        return [f"{p}: ID {a} on the source, {b} here" for p, a, b, _ in subs if a != b]

    def test_the_newest_first(self):
        """Where not all may fit, load makes the newest first.  Only its plan
        says so: without one, or where it has another order, each is a DIFF."""
        subs, other = self.more(269, 270), self.more(270, 269)
        rc, out = self.planned(self.kde(False, subs), self.kde(True, subs), *self.notes(subs))
        self.assertEqual(rc, 0, out)
        self.assertIn("@system/.etc.1795820166 260 -> 270", out)
        self.differs(subs, *self.notes(other))
        rc, out = self.judge(self.kde(False, subs), self.kde(True, subs))
        self.assertEqual(rc, 1, out)
        rc, out = self.planned(self.kde(False, other), self.kde(True, other), *self.notes(other))
        self.assertEqual(rc, 0, out)

    def test_what_is_no_plan(self):
        """It is said, and the strict rule holds, as with none given."""
        for subs, want in ((self.SUBS, 0), (self.LIVE, 1)):
            rc, out = self.planned(self.kde(False, subs), self.kde(True, subs), *self.notes(subs), head="ssh: connect to host\n")
            self.assertEqual(rc, want, out)
            self.assertIn("no plan to compare the btrfs snapshots' IDs with: ", out)

    @unittest.skipUnless(os.path.exists(os.path.join(HERE, "../../holt/src/load/shared.rs")), "no source of bko-holt here")
    def test_the_notes_are_loads(self):
        """A change of load's words, or of the gap it burns, fails here."""
        text = ""
        for n in ("shared.rs", "plan.rs", "commands/btrfsplan.rs"):
            with open(os.path.join(HERE, "../../holt/src/load", n)) as f:
                text += f.read()
        for w in ('"{path}: ID {id} on the source, {next} here ({why})"', f'"{self.AFTER}"', f'"{self.GAP}"', "<= 4096;",
                  '"# bko-holt load plan for {}\\n"', '"#   - {x}\\n"', 'format!("btrfs {uuid}: {n}")'):
            self.assertIn(w, text)

    def test_differences_that_still_count(self):
        """With no plan: not a snapshot; nothing after it on the source;
        another subvolume past it here; or three moved in another order."""
        plain = [(p, a, b, None if p.startswith("@system/.etc") else o) for p, a, b, o in self.SUBS]
        last = [s for s in self.SUBS if s[1] < 262 or s[0].startswith("@system/.etc")]
        past = [(p, a, 269 if a == 263 else b, o) for p, a, b, o in self.SUBS]
        for name, subs in (("plain", plain), ("last", last), ("past", past), ("live", self.LIVE), ("mixed", self.more(270, 269)),
                           ("reversed", self.more(269, 270))):
            rc, out = self.judge(self.kde(False, subs), self.kde(True, subs))
            self.assertEqual(rc, 1, f"{name}: {out}")
            self.assertIn("DIFF storage.btrfs.0.subvolumes", out, name)
            self.assertNotIn("compared with their IDs here", out, name)

    @unittest.skipUnless(BASH44, "an empty array under set -u needs bash 4.4 (the Mac has 3.2)")
    def test_ht1_gives_the_plan(self):
        with open(os.path.join(HERE, "ht1.sh")) as f:
            s = f.read()
        line = re.search(r"(?m)^    local plan=\(\).*$", s)[0]
        self.assertIn('"${plan[@]}" "${how[@]}" "$jsrc"', s)
        self.assertLess(s.index('|| kdl+=(--plan "$R/logs/rebuild-plan.txt")'), s.index('"${kdl[@]}" > "$R/logs/fsjudge.txt"'))
        for text, want in (("x", "--plan\n"), ("", "\n"), (None, "\n")):
            with tempfile.TemporaryDirectory() as t:
                os.mkdir(os.path.join(t, "logs"))
                if text is not None:
                    with open(os.path.join(t, "logs/rebuild-plan.txt"), "w") as f:
                        f.write(text)
                r = subprocess.run(["bash", "-euc", f'R=$1\nf() {{\n{line}\nprintf "%s\\n" "${{plan[@]}}"; }}\nf', "_", t], capture_output=True, text=True)
                self.assertEqual((r.returncode, r.stderr), (0, ""))
                self.assertEqual(r.stdout.replace(f"{t}/logs/rebuild-plan.txt\n", ""), want)


class EspProxmox(unittest.TestCase):
    """judge.py esp over proxmox9 and proxmox9-mirror's ESPs (P6): rebuilt by
    proxmox-boot-tool, judged by content under their volume IDs."""

    K = "7.0.14-28-pve"

    def esp(self, **change):
        """One ESP's fsmeta record, as proxmox-boot-tool leaves it; CHANGE
        maps a path to its new sha256, or None to leave it out."""
        files = {"EFI/BOOT/BOOTX64.EFI": "sd", "EFI/systemd/systemd-bootx64.efi": "sd", "EFI/memtest86+x64.efi": "mt",
                 f"EFI/proxmox/{self.K}/vmlinuz-{self.K}": "vm", f"EFI/proxmox/{self.K}/initrd.img-{self.K}": "in",
                 "loader/loader.conf": "lc", f"loader/entries/proxmox-{self.K}.conf": "en",
                 "loader/entries/memtest86+x64.efi.conf": "me", "loader/entries.srel": "sr", "loader/random-seed": "rs"}
        rec = {".": meta("dir")}
        for d in ("EFI", "EFI/BOOT", "EFI/systemd", "EFI/proxmox", f"EFI/proxmox/{self.K}", "loader", "loader/entries"):
            rec[d] = meta("dir")
        for p, h in files.items():
            h = change.get(p, h)
            if h is not None:
                rec[p] = meta("file", sha256=h, mtime=7 if change else 1)
        return rec

    def judge(self, ids, src, dst, su=None, du=None):
        with tempfile.TemporaryDirectory() as tmp:
            for name, text in (("src-uuids", su), ("dst-uuids", du)):
                with open(os.path.join(tmp, name), "w") as f:
                    f.write(text if text is not None else "".join(i + "\n" for i in ids))
            for who, recs in (("src", src), ("dst", dst)):
                for i, rec in recs.items():
                    with open(os.path.join(tmp, f"{who}-{i}.json"), "w") as f:
                        json.dump(rec, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "esp", tmp], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    REBUILT = {f"EFI/proxmox/{K}/initrd.img-{K}": "in2", "loader/random-seed": "rs2"}

    def test_a_rebuilt_esp_passes(self):
        rc, out = self.judge(["06D4-31B8"], {"06D4-31B8": self.esp()}, {"06D4-31B8": self.esp(**self.REBUILT)})
        self.assertEqual(rc, 0, out)
        self.assertIn("1 kernels and 1 proxmox entries byte for byte", out)
        self.assertIn("update-initramfs rebuilt it in the boot stage, and refresh copied it: 1", out)

    def test_the_mirrors_two_pass_when_equal(self):
        ids = ["2D89-C7E2", "2D8B-1862"]
        dst = {ids[0]: self.esp(**self.REBUILT), ids[1]: self.esp(**dict(self.REBUILT, **{"loader/random-seed": "rs3"}))}
        rc, out = self.judge(ids, {i: self.esp() for i in ids}, dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("the 2 restored ESPs are equal but for their random seeds", out)

    def test_the_mirrors_two_must_hold_the_same_initrd(self):
        ids = ["2D89-C7E2", "2D8B-1862"]
        dst = {ids[0]: self.esp(**self.REBUILT), ids[1]: self.esp(**dict(self.REBUILT, **{f"EFI/proxmox/{self.K}/initrd.img-{self.K}": "in3"}))}
        rc, out = self.judge(ids, {i: self.esp() for i in ids}, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF ESPs 2D89-C7E2 and 2D8B-1862 (restored): content: 1: EFI/proxmox/{self.K}/initrd.img-{self.K}", out)

    def test_a_kernel_must_be_the_sources(self):
        rc, out = self.judge(["A"], {"A": self.esp()}, {"A": self.esp(**{f"EFI/proxmox/{self.K}/vmlinuz-{self.K}": "vm2"})})
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF ESP A: content: 1: EFI/proxmox/{self.K}/vmlinuz-{self.K}", out)

    def test_whatever_is_gone_counts(self):
        """memtest86+'s file and entry, a loader, an entry, a kernel's initrd."""
        for p in ("EFI/memtest86+x64.efi", "loader/entries/memtest86+x64.efi.conf", "EFI/BOOT/BOOTX64.EFI",
                  f"loader/entries/proxmox-{self.K}.conf", f"EFI/proxmox/{self.K}/initrd.img-{self.K}"):
            rc, out = self.judge(["A"], {"A": self.esp()}, {"A": self.esp(**{p: None})})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF ESP A: missing: 1: {p}", out)

    def test_a_new_file_counts(self):
        dst = self.esp()
        dst["EFI/proxmox/7.0.2-6-pve/vmlinuz-7.0.2-6-pve"] = meta("file", sha256="x")
        rc, out = self.judge(["A"], {"A": self.esp()}, {"A": dst})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF ESP A: extra: 1", out)

    def test_the_uuid_list_is_byte_for_byte(self):
        rc, out = self.judge(["A", "B"], {"A": self.esp(), "B": self.esp()}, {"A": self.esp(), "B": self.esp()}, du="A\nB\nA\n")
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF etc/kernel/proxmox-boot-uuids", out)

    def test_an_esp_not_restored_counts(self):
        rc, out = self.judge(["A", "B"], {"A": self.esp(), "B": self.esp()}, {"A": self.esp()})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF ESP B: no record", out)

    def test_fs_lets_the_uuid_list_be_rewritten_not_changed(self):
        before = {"etc/kernel/proxmox-boot-uuids": meta("file", sha256="u")}
        rc, out = Fs.judge(self, before, {"etc/kernel/proxmox-boot-uuids": meta("file", sha256="u", mtime=9)})
        self.assertEqual(rc, 0, out)
        rc, out = Fs.judge(self, before, {"etc/kernel/proxmox-boot-uuids": meta("file", sha256="v", size=4, mtime=9)})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: etc/kernel/proxmox-boot-uuids", out)

    def test_fs_lets_proxmox_boot_tool_rewrite_76pveconf_not_change_it(self):
        """pve6-5: proxmox-auto-removal writes apt's list of kept kernels
        again, the same bytes; and proxmox-boot-tool's mount directory."""
        before = {"etc/apt/apt.conf.d": meta("dir"), "etc/apt/apt.conf.d/76pveconf": meta("file", sha256="k"), "var/tmp/espmounts": meta("dir")}
        after = {"etc/apt/apt.conf.d": meta("dir", mtime=9), "etc/apt/apt.conf.d/76pveconf": meta("file", sha256="k", mtime=9),
                 "var/tmp/espmounts": meta("dir", mtime=9)}
        rc, out = Fs.judge(self, before, after)
        self.assertEqual(rc, 0, out)
        after["etc/apt/apt.conf.d/76pveconf"] = meta("file", sha256="k2", mtime=9)
        rc, out = Fs.judge(self, before, after)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: etc/apt/apt.conf.d/76pveconf", out)

    @staticmethod
    def zvol(first, kind):
        d = disk("zd0", 64 * MIB, [])
        d.update(partition_table=None, links=["/dev/zvol/rpool/data/vm-100-disk-0"], boot_code={"kind": kind, "first_bytes": first})
        return d

    def test_a_zvol_made_empty(self):
        """pve6-5: the source's zvol held bytes ("unknown" boot code); load
        makes it empty.  A copy that isn't empty, or a disk that isn't a
        zvol, still counts."""
        src = dump([gpt_guest()["storage"]["disks"][0], self.zvol("4261636b", "unknown")])
        rc, out = Geli.judge(self, src, dump([src["storage"]["disks"][0], self.zvol("00000000", "none")]))
        self.assertEqual(rc, 0, out)
        self.assertIn("a zvol's bytes: load makes it empty", out)
        rc, out = Geli.judge(self, src, dump([src["storage"]["disks"][0], self.zvol("eb63", "grub")]))
        self.assertEqual(rc, 1, out)
        plain = copy.deepcopy(src)
        plain["storage"]["disks"][1]["links"] = []
        dst = copy.deepcopy(plain)
        dst["storage"]["disks"][1]["boot_code"] = {"kind": "none", "first_bytes": "00000000"}
        rc, out = Geli.judge(self, plain, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.disks.1.boot_code.kind", out)

    def test_proxmox_boot_esp_sizes(self):
        """The initrds' sizes in boot.proxmox_boot's own ESP list, as in boot.esps."""
        def d(size):
            x = dump([])
            x["boot"] = {"proxmox_boot": {"uuids": ["A"], "esps": [{"uuid": "A", "contents": {"files": [{"path": "EFI/proxmox/K/initrd.img-K", "size": size}]}}]}}
            return x
        rc, out = Geli.judge(self, d(1), d(2))
        self.assertEqual(rc, 0, out)


def renumbered(d, ren):
    """D with its dm-N renamed by REN ({old: new}) everywhere, as a boot that
    activates the groups in another order numbers them."""
    w = re.compile(r"\b(" + "|".join(map(re.escape, ren)) + r")\b")

    def walk(v):
        if isinstance(v, dict):
            return {k: walk(x) for k, x in v.items()}
        if isinstance(v, list):
            return [walk(x) for x in v]
        return w.sub(lambda m: ren[m.group(1)], v) if isinstance(v, str) else v
    return walk(d)


class DmByName(unittest.TestCase):
    """vanilla3 (V7): the restored machine activated its volume groups in
    another order, so the same LVs have other dm-N: compared by their
    device-mapper names instead; a device renamed or gone still counts."""

    judge = Geli.judge

    def test_renumbered_devices_compare_by_name(self):
        src = lvm_guest()
        dst = renumbered(copy.deepcopy(src), {"dm-0": "dm-1", "dm-1": "dm-0"})
        dst["storage"]["dm_devices"].reverse()
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("device-mapper devices compared by name: their dm-N differ (vg0-root dm-0, vg0-swap dm-1 on the source)", out)

    def test_same_numbers_change_nothing(self):
        src = lvm_guest()
        rc, out = self.judge(src, copy.deepcopy(src))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("compared by name", out)

    def test_a_renamed_device_still_counts(self):
        src = lvm_guest()
        dst = renumbered(copy.deepcopy(src), {"dm-0": "dm-1", "dm-1": "dm-0"})
        dst["storage"]["dm_devices"][1]["dm"]["dm_name"] = "vg0-swap2"
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("compared by name", out)


class ZvolsByLink(unittest.TestCase):
    """R11-A (2026-12-23): a pool's zvols come up as other zdN at each import,
    so the restored machine's zvols are the source's under other names, in
    another order: compared by their datasets (udev's /dev/zvol link)
    instead.  A zvol gone, new or changed still counts, on its own."""

    judge = Fit.judge
    SIZES = {"rpool/r11/odd": 1 * GIB, "rpool/r11/parted": 3 * GIB, "rpool/r11/sparse": 2 * GIB, "rpool/r11/thinafter": 256 * MIB}
    # The numbers of the source's zvols, and of the restored machine's.
    SRC = {"rpool/r11/thinafter": 0, "rpool/r11/sparse": 16, "rpool/r11/odd": 32, "rpool/r11/parted": 48}
    DST = {"rpool/r11/odd": 0, "rpool/r11/parted": 16, "rpool/r11/thinafter": 32, "rpool/r11/sparse": 48}
    NOTE = ("zvols compared by their /dev/zvol links: their zdN differ (rpool/r11/odd zd32 -> zd0, rpool/r11/parted zd48 -> zd16, "
            "rpool/r11/sparse zd16 -> zd48, rpool/r11/thinafter zd0 -> zd32)")

    @staticmethod
    def zvol(ds, n, size):
        """The dump's entry of the zvol DS as zdN: whole, or with two
        partitions (the ones named parted)."""
        name, parts = f"zd{n}", []
        if ds.endswith("/parted"):
            parts = [part(f"{name}p1", 1, 2048, 2097152, ext4(1 * GIB, "99999999-9999-4999-8999-999999999999"), gpt=True, devno=f"230:{n + 1}",
                          links=[f"/dev/zvol/{ds}-part1"], mounted_at=["/srv"]),
                     part(f"{name}p2", 2, 2099200, 2097152, swap(1 * GIB), gpt=True, devno=f"230:{n + 2}", links=[f"/dev/zvol/{ds}-part2"])]
        d = disk(name, size, parts, gpt=bool(parts))
        d.update(devno=f"230:{n}", physical_sector_size=16384, links=[f"/dev/disk/by-diskseq/{n + 9}", f"/dev/zvol/{ds}"], holders=[], slaves=[],
                 boot_code={"kind": "none", "first_bytes": "00000000"})
        if not parts:
            d["partition_table"] = None
        return d

    def guest(self, numbers, base=None, **storage):
        """BASE's (mbr_guest's) disks and the zvols of NUMBERS ({dataset: N}),
        as a dump lists them: in the order of their numbers."""
        d = base or mbr_guest()
        d["storage"]["disks"] += [self.zvol(ds, n, self.SIZES[ds]) for ds, n in sorted(numbers.items(), key=lambda x: x[1])]
        d["storage"].update(storage)
        return d

    @staticmethod
    def of(d, ds):
        return next(x for x in d["storage"]["disks"] if f"/dev/zvol/{ds}" in x.get("links", []))

    def differs(self, src, dst, *fields):
        """The judge's DIFF lines of SRC and DST are FIELDS's, no more."""
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertEqual(sorted(re.findall(r"^DIFF ([^ ]+): ", out, re.M)), sorted(fields), out)
        return out

    def test_renumbered_zvols_compare_by_link(self):
        rc, out = self.judge(self.guest(self.SRC), self.guest(self.DST))
        self.assertEqual(rc, 0, out)
        self.assertIn(self.NOTE, out.splitlines())
        self.assertNotIn("DIFF ", out)
        self.assertIn("ignored (by-diskseq links count the disks the kernel has seen since it booted): 4: ", out)

    def test_same_numbers_change_nothing(self):
        """No note, and a DIFF has the kernel's names, as before."""
        rc, out = self.judge(self.guest(self.SRC), self.guest(self.SRC))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("zvols compared", out)
        dst = self.guest(self.SRC)
        self.of(dst, "rpool/r11/parted")["partitions"][0]["name"] = "zd48p3"
        self.assertIn('"zd48p1" -> "zd48p3"', self.differs(self.guest(self.SRC), dst, "storage.disks.4.partitions.0.name"))

    def test_no_zvol_of_both_sides(self):
        """None to pair: the lists are compared as they are, and differ."""
        rc, out = self.judge(self.guest({"rpool/r11/odd": 0}), self.guest({"rpool/r11/sparse": 0}))
        self.assertEqual(rc, 1, out)
        self.assertNotIn("zvols compared", out)
        self.assertIn('DIFF storage.disks.1.links.1: "/dev/zvol/rpool/r11/odd" -> "/dev/zvol/rpool/r11/sparse"', out)

    def test_a_changed_zvol_still_counts(self):
        """Its size, its volblocksize (the physical sector size), a partition
        of it, and what it holds: each a DIFF of that zvol, the others none."""
        def resized(d):
            self.of(d, "rpool/r11/sparse")["size_bytes"] += MIB

        def blocks(d):
            self.of(d, "rpool/r11/thinafter")["physical_sector_size"] = 8192

        def partition(d):
            self.of(d, "rpool/r11/parted")["partitions"][1]["sectors"] -= 2048

        def held(d):
            self.of(d, "rpool/r11/odd")["content"] = swap(1 * GIB)
        # vda, then the zvols in the order of their datasets.
        for change, fields in ((resized, ["storage.disks.3.size_bytes"]), (blocks, ["storage.disks.4.physical_sector_size"]),
                               (partition, ["storage.disks.2.partitions.1.sectors"])):
            dst = self.guest(self.DST)
            change(dst)
            self.assertIn(self.NOTE, self.differs(self.guest(self.SRC), dst, *fields))
        dst = self.guest(self.DST)
        held(dst)
        rc, out = self.judge(self.guest(self.SRC), dst)
        self.assertEqual(rc, 1, out)
        fields = re.findall(r"^DIFF ([^ ]+): ", out, re.M)
        self.assertTrue(fields and all(x.startswith("storage.disks.1.content") for x in fields), out)

    def test_a_zvol_swapped_for_another_still_counts(self):
        """Two zvols with each other's contents, as a restore that mixed them
        up would make them: the links say which is which."""
        dst = self.guest(self.DST)
        a, b = self.of(dst, "rpool/r11/odd"), self.of(dst, "rpool/r11/sparse")
        a["links"][1], b["links"][1] = b["links"][1], a["links"][1]
        rc, out = self.judge(self.guest(self.SRC), dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.disks.1.size_bytes: 1073741824 -> 2147483648", out)
        self.assertIn("DIFF storage.disks.3.size_bytes: 2147483648 -> 1073741824", out)

    def test_a_missing_zvol_counts_alone(self):
        """rpool/r11/odd isn't there: DIFFs of it (last in the list), none of
        the zvols after it, which its loss would have moved up."""
        gone = {k: v for k, v in self.DST.items() if k != "rpool/r11/odd"}
        for src, dst, a, b in ((self.SRC, gone, '"zvol:rpool/r11/odd"', '"<absent>"'), (gone, self.SRC, '"<absent>"', '"zvol:rpool/r11/odd"')):
            rc, out = self.judge(self.guest(src), self.guest(dst))
            self.assertEqual(rc, 1, out)
            self.assertIn(f"DIFF storage.disks.4.name: {a} -> {b}", out)
            self.assertEqual({x.split(".")[2] for x in re.findall(r"^DIFF (storage\.disks\.[^ ]+): ", out, re.M)}, {"4"}, out)
            self.assertIn("rpool/r11/odd zd32 -> none" if src is self.SRC else "rpool/r11/odd none -> zd32", out)

    def test_a_renamed_zvol_counts_on_both_sides(self):
        dst = self.guest(self.DST)
        self.of(dst, "rpool/r11/odd")["links"][1] = "/dev/zvol/rpool/r11/odd2"
        rc, out = self.judge(self.guest(self.SRC), dst)
        self.assertEqual(rc, 1, out)
        self.assertIn('DIFF storage.disks.4.name: "zvol:rpool/r11/odd" -> "zvol:rpool/r11/odd2"', out)

    def test_a_zvol_without_its_link_counts(self):
        """udev's link is what tells the zvols apart: one without it is no
        dataset's, so it is never taken for the source's."""
        dst = self.guest(self.DST)
        self.of(dst, "rpool/r11/odd")["links"].pop()
        rc, out = self.judge(self.guest(self.SRC), dst)
        self.assertEqual(rc, 1, out)
        self.assertIn('DIFF storage.disks.4.name: "zvol:rpool/r11/odd" -> "zd0"', out)

    def stacked(self, n, k, conf="/dev/zd16"):
        """The dump where rpool/keystore (a LUKS container, open on dm-0) is
        zdN and rpool/r11/parted, with a mounted filesystem and swap, zdK."""
        lk = {"type": "crypto_LUKS", "usage": "crypto", "uuid": "ks", "version": "2"}
        ks = self.zvol("rpool/keystore", n, 512 * MIB)
        ks.update(content=lk, holders=["dm-0"])
        d = self.guest({"rpool/r11/parted": k})
        d["storage"]["disks"].append(ks)
        d["storage"]["disks"][1:] = sorted(d["storage"]["disks"][1:], key=lambda x: int(x["name"][2:]))
        d["storage"].update(
            dm_devices=[{"name": "dm-0", "kind": "dm", "devno": "253:0", "size_bytes": 496 * MIB, "slaves": [f"zd{n}"],
                         "dm": {"dm_name": "keystore-rpool", "target": "crypt", "luks_uuid": "ks"}, "content": ext4(496 * MIB)}],
            mounts=[{"target": "/srv", "source": f"/dev/zd{k}p1", "device": f"zd{k}p1", "fstype": "ext4", "devno": f"230:{k + 1}"}],
            swaps=[{"file": f"/dev/zd{k}p2", "device": f"zd{k}p2", "type": "partition", "size_bytes": GIB - 4096}],
            fstab=[{"spec": conf + "p1", "file": "/srv", "type": "ext4", "resolves_to": f"zd{k}p1"}],
            crypttab=[{"name": "keystore-rpool", "device": conf, "key_file": "none", "resolves_to": f"zd{n}"}])
        return d

    def test_what_is_on_a_zvol_follows_its_name(self):
        """dm slaves and holders, mounts, swaps and what fstab's and
        crypttab's lines name (the dump's word); the lines' own words, the
        file's, are compared as they are."""
        src, dst = self.stacked(0, 16), self.stacked(16, 0)
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("rpool/keystore zd0 -> zd16, rpool/r11/parted zd16 -> zd0", out)
        dst["storage"]["dm_devices"][0]["slaves"] = ["zd0"]
        dst["storage"]["mounts"][0].update(source="/dev/zd0p2", device="zd0p2")
        dst["storage"]["fstab"][0]["resolves_to"] = "zd16"
        out = self.differs(src, dst, "storage.dm_devices.0.slaves.0", "storage.mounts.0.source", "storage.mounts.0.device", "storage.fstab.0.resolves_to")
        self.assertIn('DIFF storage.mounts.0.source: "/dev/zvol/rpool/r11/parted-part1" -> "/dev/zvol/rpool/r11/parted-part2"', out)
        self.assertIn('DIFF storage.dm_devices.0.slaves.0: "zvol:rpool/keystore" -> "zvol:rpool/r11/parted"', out)
        # A file the restore rewrote for the new numbers is a change.
        out = self.differs(self.stacked(0, 16), self.stacked(16, 0, conf="/dev/zd0"), "storage.fstab.0.spec", "storage.crypttab.0.device")
        self.assertIn('DIFF storage.crypttab.0.device: "/dev/zd16" -> "/dev/zd0"', out)

    def test_a_fit_beside_renumbered_zvols(self):
        """--fit's plan goes by a disk's place in the source's list: the
        zvols, which have no table, are no disks to fit, wherever they are."""
        src, dst = (self.guest({k: v for k, v in n.items() if k != "rpool/r11/parted"}) for n in (self.SRC, self.DST))
        x = shrink_disk(dst, 0, -GIB)
        refit_fs(fit_part(x, 2, -GIB)["content"], -GIB)
        rc, out = self.judge(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        self.assertEqual(rc, 0, out)
        self.assertIn("fitted as --fit asks: vda by -1073741824 bytes, vda3 by -1073741824", out)


class ThinPoolMade(unittest.TestCase):
    """vanilla3 (V7): load makes a thin pool, its data and metadata LVs, the
    spare and the thin LVs anew by lvcreate, so their LV UUIDs, host and
    time, their order in the group's metadata and where lvcreate put the
    pool's hidden LVs are its own; their sizes, segments and the thin LVs'
    device ids, and every other LV, still count."""

    judge = Geli.judge

    @staticmethod
    def thin(order=("init", "root", "root-a", "root_tmeta", "lvol0_pmspare", "root_tdata"), at=(5120, 5376, 256), host="vanillaos", ids="s"):
        def seg(n, pe):
            return [{"start_extent": 0, "extent_count": n, "type": "striped", "stripe_count": 1, "stripes": ["pv0", pe]}]
        lvs = {
            "init": {"name": "init", "id": "lvinit", "creation_host": "vanillaos", "segments": seg(256, 0), "active_device": "dm-0"},
            "root": {"name": "root", "id": f"{ids}pool", "creation_host": host,
                     "segments": [{"start_extent": 0, "extent_count": 4864, "type": "thin-pool", "metadata": "root_tmeta", "pool": "root_tdata", "transaction_id": 2, "chunk_size": 128}]},
            "root-a": {"name": "root-a", "id": f"{ids}thina", "creation_host": host, "active_device": "dm-1",
                       "segments": [{"start_extent": 0, "extent_count": 4864, "type": "thin", "thin_pool": "root", "transaction_id": 0, "device_id": 1}]},
            "root_tmeta": {"name": "root_tmeta", "id": f"{ids}tmeta", "creation_host": host, "segments": seg(256, at[0])},
            "lvol0_pmspare": {"name": "lvol0_pmspare", "id": f"{ids}spare", "creation_host": host, "segments": seg(256, at[1])},
            "root_tdata": {"name": "root_tdata", "id": f"{ids}tdata", "creation_host": host, "segments": seg(4864, at[2])},
        }
        lvm = {"volume_groups": [{"name": "vos-root", "id": "vg1", "physical_volumes": [{"name": "pv0", "id": "pv1"}],
                                  "logical_volumes": [copy.deepcopy(lvs[n]) for n in order]}]}
        dms = [{"name": "dm-0", "dm": {"dm_name": "vos--root-init", "lv_uuid": "lvinit", "dm_uuid": "LVM-vg1lvinit"}, "links": ["/dev/disk/by-id/dm-uuid-LVM-vg1lvinit"]},
               {"name": "dm-1", "dm": {"dm_name": "vos--root-root--a", "lv_uuid": f"{ids}thina", "dm_uuid": f"LVM-vg1{ids}thina"}, "links": [f"/dev/disk/by-id/dm-uuid-LVM-vg1{ids}thina"]}]
        return dump([disk("vda", 16 * GIB, [])], lvm=lvm, dm_devices=dms)

    def test_made_anew(self):
        dst = self.thin(order=("init", "root", "root-a", "lvol0_pmspare", "root_tmeta", "root_tdata"), at=(5376, 256, 512), host="ubuntu26-uefi", ids="d")
        rc, out = self.judge(self.thin(), dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("made anew by lvcreate: new LV UUIDs, the rescuer's host and time): 10:", out)
        self.assertIn("where lvcreate puts a thin pool's data, metadata and spare LVs on the PV is its own): 3:", out)
        self.assertIn("device-mapper UUID holds its LV UUID, new from lvcreate): 3:", out)

    def test_sizes_device_ids_and_other_lvs_count(self):
        src = self.thin()
        # (Sorted by name: init, lvol0_pmspare, root, root-a, root_tdata, root_tmeta.)
        for change in (lambda lvs: lvs["root_tdata"]["segments"][0].update(extent_count=4000),
                       lambda lvs: lvs["root-a"]["segments"][0].update(device_id=3),
                       lambda lvs: lvs["init"].update(id="lvinit2"),
                       lambda lvs: lvs["init"]["segments"][0]["stripes"].__setitem__(1, 8)):
            dst = self.thin(ids="d")
            change({lv["name"]: lv for lv in dst["storage"]["lvm"]["volume_groups"][0]["logical_volumes"]})
            rc, out = self.judge(src, dst)
            self.assertEqual(rc, 1, out)
            self.assertEqual(out.count("DIFF "), 1, out)


class ThinCounters(unittest.TestCase):
    """vanilla3 (2026-11-17): bko-holt's thin_usage (08f427f) records a pool's
    data_used_bytes and metadata_used_bytes and a thin LV's mapped_bytes.  A
    thin LV that holds a filesystem the backup reads comes back with what
    the restore wrote, not the source's mapping (judge.py fs compares its
    files); one that holds anything else keeps its mapping compared, the
    only sign it came back empty, and so does its pool."""

    judge = Geli.judge

    @staticmethod
    def counted(fs=True, used=(13333233664, 21262336), mapped=6400507904, raw=False, **kw):
        d = ThinPoolMade.thin(**kw)
        lvs = {lv["name"]: lv for lv in d["storage"]["lvm"]["volume_groups"][0]["logical_volumes"]}
        lvs["root"].update(data_used_bytes=used[0], metadata_used_bytes=used[1])
        lvs["root-a"].update(mapped_bytes=mapped, size_bytes=20401094656)
        dm = d["storage"]["dm_devices"][1]
        dm["dm"].update(vg="vos-root", lv="root-a")
        if fs:
            dm["content"] = {"type": "btrfs", "usage": "filesystem", "uuid": "32e2ca47-95b4-4079-a174-e313954c37e0"}
            d["storage"]["backup_sources"] = [{"path": "/part-future", "device": "dm-1", "fstype": "btrfs"}]
        if raw:
            dm["raw_volume"] = {"image": "/.bko-holt/raw/vos-root/root-a.img", "why": "test"}
        return d

    DST = dict(order=("init", "root", "root-a", "lvol0_pmspare", "root_tmeta", "root_tdata"), at=(5376, 256, 512), host="ubuntu26-uefi", ids="d")

    def test_counters_of_a_filesystem_pool(self):
        rc, out = self.judge(self.counted(), self.counted(used=(13046317056, 20819968), mapped=6499926016, **self.DST))
        self.assertEqual(rc, 0, out)
        self.assertIn("a thin LV's mapped blocks, where it holds a filesystem the backup reads", out)
        self.assertIn("what the restore wrote into a new LV, not the source's history of writes and discards): 1: storage.lvm.volume_groups.0.logical_volumes.3.mapped_bytes", out)
        self.assertIn("what the restore wrote into a new pool): 2:", out)

    def test_size_still_counts(self):
        dst = self.counted(used=(13046317056, 20819968), mapped=6499926016, **self.DST)
        next(lv for lv in dst["storage"]["lvm"]["volume_groups"][0]["logical_volumes"] if lv["name"] == "root-a")["size_bytes"] = 10 * GIB
        rc, out = self.judge(self.counted(), dst)
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.count("DIFF "), 1, out)
        self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.3.size_bytes:", out)

    def test_a_thin_lv_without_a_filesystem_back_empty(self):
        """No filesystem, or a raw volume, or not a backup source: an LV's
        mapping going to 0 is a DIFF, and so are its pool's counters."""
        for src, dst in ((self.counted(fs=False), self.counted(fs=False, used=(0, 1 << 20), mapped=0, **self.DST)),
                         (self.counted(raw=True), self.counted(raw=True, used=(0, 1 << 20), mapped=0, **self.DST))):
            rc, out = self.judge(src, dst)
            self.assertEqual(rc, 1, out)
            self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.3.mapped_bytes: 6400507904 -> 0", out)
            self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.2.data_used_bytes:", out)
            self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.2.metadata_used_bytes:", out)
            self.assertEqual(out.count("DIFF "), 3, out)
        src, dst = self.counted(), self.counted(used=(0, 1 << 20), mapped=0, **self.DST)
        for d in (src, dst):
            d["storage"]["backup_sources"] = []
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.count("DIFF "), 3, out)

    def test_restored_without_its_filesystem(self):
        """The source's LV held a filesystem, the restored one doesn't: no excuse."""
        dst = self.counted(fs=False, used=(13046317056, 20819968), mapped=6499926016, **self.DST)
        rc, out = self.judge(self.counted(), dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("logical_volumes.3.mapped_bytes: 6400507904 -> 6499926016", out)
        self.assertIn("logical_volumes.2.data_used_bytes:", out)


class Holders(unittest.TestCase):
    """qf6b qubes43 (2026-12-03): sysfs lists a device's holders in the order
    they were made, load's order of lvcreates on the restored disk: the set
    is compared, not the order; a holder gone or new still counts."""

    judge = Geli.judge

    @staticmethod
    def held(holders, renumber=False):
        d = lvm_guest()
        if renumber:
            d = renumbered(d, {"dm-0": "dm-1", "dm-1": "dm-0"})
            d["storage"]["dm_devices"].reverse()
        d["storage"]["disks"][0]["partitions"][2]["holders"] = list(holders)
        return d

    def test_another_order_is_the_same_set(self):
        rc, out = self.judge(self.held(["dm-0", "dm-1"]), self.held(["dm-1", "dm-0"]))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("holders", out)

    def test_renumbered_and_reordered(self):
        """After dm_by_name: the holders' names, in another order."""
        rc, out = self.judge(self.held(["dm-0", "dm-1"]), self.held(["dm-0", "dm-1"], renumber=True))
        self.assertEqual(rc, 0, out)
        self.assertIn("compared by name", out)

    def test_another_set_still_counts(self):
        for dst in (["dm-1"], ["dm-1", "dm-0", "dm-2"]):
            rc, out = self.judge(self.held(["dm-0", "dm-1"]), self.held(dst))
            self.assertEqual(rc, 1, out)
            self.assertIn("DIFF storage.disks.0.partitions.2.holders.", out)


class ThinPoolData(unittest.TestCase):
    """qf6b qubes43 (2026-12-03): a thin pool's data device (tdata, and the
    tpool and pool devices over it) starts with whichever thin LV's blocks
    the pool placed first, so its boot_code is what the restore wrote; and
    lvcreate may split the pool's data or metadata LV into several segments
    (8826 extents -> 5120 + 3706): their total and their kinds still count."""

    judge = Geli.judge
    BOOT = "a thin pool's data (its tdata, tpool and pool devices) starts with whichever thin LV's blocks"
    SPLIT = "and in how many segments (their extents in all and their segments' types are the source's)"

    @staticmethod
    def pool(gap=296, layer="tdata", ids="s", tdata=None):
        d = ThinPoolMade.thin(ids=ids) if ids == "s" else ThinPoolMade.thin(**ThinCounters.DST)
        dm = {"name": "dm-2", "dm": {"dm_name": "vos--root-root_tdata", "vg": "vos-root", "lv": "root_tdata"},
              "boot_code": {"kind": "grub2", "first_bytes": "eb639000", "grub_core_present": False,
                            "post_mbr_gap": {"sectors": 2047, "nonzero_sectors_in_first_mib": gap}}}
        if layer:
            dm["dm"]["lv_layer"] = layer
        d["storage"]["dm_devices"].append(dm)
        if tdata is not None:
            lv = next(x for x in d["storage"]["lvm"]["volume_groups"][0]["logical_volumes"] if x["name"] == "root_tdata")
            lv["segments"] = tdata
        return d

    @staticmethod
    def segs(*parts):
        """Striped segments of (extents, PE, type) each, one after another."""
        out, at = [], 0
        for n, pe, *kind in parts:
            out.append({"start_extent": at, "extent_count": n, "type": kind[0] if kind else "striped", "stripe_count": 1, "stripes": ["pv0", pe]})
            at += n
        return out

    def test_pool_data_boot_code(self):
        for layer in ("tdata", "tpool", "pool"):
            rc, out = self.judge(self.pool(layer=layer), self.pool(gap=328, layer=layer, ids="d"))
            self.assertEqual(rc, 0, out)
            self.assertIn(self.BOOT, out)
            self.assertIn("storage.dm_devices.2.boot_code.post_mbr_gap.nonzero_sectors_in_first_mib", out)

    def test_other_boot_code_still_counts(self):
        """A thin LV's own device (no layer), or the pool's metadata: compared."""
        for layer in (None, "tmeta"):
            rc, out = self.judge(self.pool(layer=layer), self.pool(gap=328, layer=layer, ids="d"))
            self.assertEqual(rc, 1, out)
            self.assertIn("DIFF storage.dm_devices.2.boot_code.post_mbr_gap.nonzero_sectors_in_first_mib: 296 -> 328", out)
            self.assertNotIn(self.BOOT, out)

    def test_split_data_lv(self):
        rc, out = self.judge(self.pool(tdata=self.segs((4864, 256))), self.pool(ids="d", tdata=self.segs((2864, 512), (2000, 9000))))
        self.assertEqual(rc, 0, out)
        self.assertIn(self.SPLIT, out)
        self.assertIn("storage.lvm.volume_groups.0.logical_volumes.4.segments.1.extent_count", out)

    def test_split_data_lv_of_another_size_or_kind_still_counts(self):
        for dst in (self.segs((2864, 512), (1000, 9000)),
                    self.segs((2864, 512), (2000, 9000, "raid1"))):
            rc, out = self.judge(self.pool(tdata=self.segs((4864, 256))), self.pool(ids="d", tdata=dst))
            self.assertEqual(rc, 1, out)
            self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.4.segments.", out)
            self.assertNotIn(self.SPLIT, out)

    def test_split_plain_lv_still_counts(self):
        """An LV not of a thin pool (init), split by the restore: compared."""
        src, dst = self.pool(), self.pool(ids="d")
        init = next(x for x in dst["storage"]["lvm"]["volume_groups"][0]["logical_volumes"] if x["name"] == "init")
        init["segments"] = self.segs((128, 0), (128, 9000))
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.0.segments.", out)


class FsSnapshotHoles(unittest.TestCase):
    """anduinos2 (2026-11-17): load makes a deployment's snapshot from the
    restored live tree, and the restore keeps a file whose bytes match
    (--clone-from), filling holes only in NOCOW files.  A snapshot's file
    with its live copy's bytes but other holes on the source comes back with
    the restored live copy's allocation: excused only when that is so."""

    judge = Fs.judge
    SNAP = ".snapshots/anduinos-btrfs-snapshots-manager/deployments/e707f13a-749e-46de-95b3-963c1ed78b68/root/usr/lib/locale/locale-archive"
    LIVE = "usr/lib/locale/locale-archive"
    DENSE = dict(size=42580048, blocks=83168, sha256="016e9d61", holes=False, hole_blocks=0, flags=0)
    SPARSE = dict(DENSE, blocks=83104, holes=True, hole_blocks=64)
    RESTORED = dict(DENSE, blocks=83008, holes=True, hole_blocks=160)
    WHY = "a snapshot's file with its live copy's bytes but not its holes on the source"

    def records(self, snap, live, rsnap, rlive, snap_path=None, live_path=None):
        sp, lp = snap_path or self.SNAP, live_path or self.LIVE
        return ({sp: meta("file", **snap), lp: meta("file", **live)},
                {sp: meta("file", **rsnap), lp: meta("file", **rlive)})

    def test_dense_snapshot_sparse_live(self):
        rc, out = self.judge(*self.records(self.DENSE, self.SPARSE, self.RESTORED, self.RESTORED))
        self.assertEqual(rc, 0, out)
        self.assertIn(self.WHY, out)
        self.assertIn("0 differences", out)
        self.assertEqual(out.count(self.SNAP), 2, out)     # holes gained, allocation lost

    def test_sparse_snapshot_dense_live(self):
        dense = dict(self.DENSE)
        rc, out = self.judge(*self.records(self.SPARSE, dense, dense, dense))
        self.assertEqual(rc, 0, out)
        self.assertIn(self.WHY, out)

    def test_snapper_layout(self):
        rc, out = self.judge(*self.records(self.DENSE, self.SPARSE, self.RESTORED, self.RESTORED,
                                           snap_path=".snapshots/3/snapshot/usr/lib/locale/locale-archive"))
        self.assertEqual(rc, 0, out)
        self.assertIn(self.WHY, out)

    def test_differences(self):
        nocow = dict(self.DENSE, flags=0x00800000)
        for name, recs in (
                ("other bytes on the source", self.records(dict(self.DENSE, sha256="aa"), self.SPARSE, dict(self.RESTORED, sha256="aa"), self.RESTORED)),
                ("NOCOW", self.records(nocow, dict(self.SPARSE, flags=0x00800000), dict(self.RESTORED, flags=0x00800000), dict(self.RESTORED, flags=0x00800000))),
                ("not the restored live copy's allocation", self.records(self.DENSE, self.SPARSE, self.RESTORED, dict(self.RESTORED, blocks=83040, hole_blocks=128))),
                ("no root or snapshot component", self.records(self.DENSE, self.SPARSE, self.RESTORED, self.RESTORED,
                                                              snap_path=".snapshots/anduinos/deployments/e707/usr/lib/locale/locale-archive")),
                ("the same holes on the source", self.records(self.SPARSE, self.SPARSE, dict(self.DENSE), dict(self.SPARSE)))):
            rc, out = self.judge(*recs)
            self.assertEqual(rc, 1, f"{name}: {out}")
            self.assertNotIn(self.WHY, out, name)
            self.assertIn("DIFF ", out, name)

    def test_live_counterpart_missing(self):
        before, after = self.records(self.DENSE, self.SPARSE, self.RESTORED, self.RESTORED)
        for d in (before, after):
            del d[self.LIVE]
        rc, out = self.judge(before, after)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF holes gained: 1", out)
        self.assertIn("DIFF allocation lost: 1", out)


class FsTop(unittest.TestCase):
    """judge.py fs --top: the records of a btrfs's top level, without what is
    mounted, which the two systems' own records have."""

    H = FsSnapshotHoles
    DATE = "timeshift-btrfs/snapshots/2026-11-14_04-34-40"

    SUBS = [("@", None), ("@home", None), ("@/var/lib/portables", None), (f"{DATE}/@", "@"), (f"{DATE}/@home", "@home"), ("@snap/new", "@"),
            ("@old", None), ("@of-old", "@old"), ("@nested", "@"), ("@nested/x", None),
            ("@data", None), ("@data/.snapshots", None), ("@data/.snapshots/1/snapshot", "@data")]

    def judge(self, before, after, live_before=None, live_after=None):
        layout = {"storage": {"btrfs": [{"uuid": "u", "mounted_subvolumes": [{"target": "/", "subvol": "/@"}, {"target": "/home", "subvol": "/@home"}],
                                         "subvolumes": [{"path": p, "uuid": p, "parent_uuid": o} for p, o in self.SUBS]}],
                              "backup_sources": [{"path": "/.bko-holt/btrfs/u", "from": None, "fstype": "btrfs", "exclude": ["/@", "/@home"]}]}}
        with tempfile.TemporaryDirectory() as tmp:
            f = [os.path.join(tmp, str(i)) for i in range(5)]
            for path, d in zip(f, (before, after, layout, live_before or {}, live_after or {})):
                with open(path, "w") as o:
                    json.dump(d, o)
            r = subprocess.run([sys.executable, "-I", JUDGE, "fs", FSMETA, *f[:2], "--top", *f[2:]], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_no_rule_of_the_boot_stage_holds(self):
        src = {".": meta("dir"), "boot": meta("dir"), "boot/grub": meta("dir"), "boot/grub/grub.cfg": meta("file"), "boot/initramfs-7.0-x86_64.img": meta("file"),
               f"{self.DATE}/@/boot/grub/grub.cfg": meta("file"), f"{self.DATE}/info.json": meta("file")}
        rc, out = self.judge(src, src)
        self.assertEqual((rc, out), (0, f"0 differences, 0 excused, in {len(src)} paths\n"))
        for p in src:
            new = copy.deepcopy(src)
            new[p]["mtime"] += 1
            rc, out = self.judge(src, new)
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertRegex(out, rf"(?m)^DIFF mtime( \(dirs\))?: 1: {re.escape(p)}$")
        gone = {k: v for k, v in src.items() if not k.endswith("info.json")}
        self.assertIn(f"DIFF missing: 1: {self.DATE}/info.json", self.judge(src, gone)[1])

    def test_no_rule_of_a_distribution_holds(self):
        """An old root in the top level itself, or its files, turn on no rule by their names."""
        for marks, p in ((("etc/slackware-version",), "boot/initrd.gz"), (("etc/slackware-version",), "boot/initrd-tree/x"),
                         (("etc/lilo.conf", "boot/map"), "boot/map"), (("etc/mageia-release",), "etc/mageia-release"),
                         (("usr/sbin/tukit",), ".snapshots/1/snapshot/var/lib/x")):
            src = {q: meta("file") for q in (*marks, p)}
            if "var" in p:
                src.update({"var": meta("dir"), ".snapshots/1/snapshot/var": meta("dir"), ".snapshots/1/snapshot/var/lib": meta("dir")})
            self.assertEqual(self.judge(src, src)[0], 0, marks)
            rc, out = self.judge(src, {k: v for k, v in src.items() if k != p})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF missing: 1: {p}\n", out)
            new = copy.deepcopy(src)
            new[p]["sha256"] = "changed"
            self.assertIn(f"DIFF content: 1: {p}\n", self.judge(src, new)[1])

    def test_an_empty_folder_in_a_snapper_slot(self):
        p = "old/.snapshots/1/snapshot/emptydir"
        src = {p: meta("dir")}
        new = copy.deepcopy(src)
        new[p]["mtime"] += 1
        self.assertIn(f"DIFF mtime (dirs): 1: {p}\n", self.judge(src, new)[1])

    def test_the_time_of_a_nested_subvolumes_folder(self):
        rest = "var/lib/portables"
        for sub, path, inside, ok in ((f"{self.DATE}/@", rest, None, True), ("@nested", rest, None, True), (f"{self.DATE}/@", "var/lib/other", None, False),
                                      ("@data/.snapshots/1/snapshot", ".snapshots", None, True), (f"{self.DATE}/@home", rest, None, False), ("@old", rest, None, False), (f"{self.DATE}/@", rest, "x", False)):
            p = f"{sub}/{path}"
            src = {p: meta("dir")}
            if inside:
                src[f"{p}/{inside}"] = meta("file")
            new = copy.deepcopy(src)
            new[p]["mtime"] += 1
            rc, out = self.judge(src, new)
            self.assertEqual(rc, 0 if ok else 1, f"{p}: {out}")
            self.assertEqual("where its origin has a nested subvolume" in out, ok, out)
            new[p].update(mtime=src[p]["mtime"], mode="0o700")
            self.assertEqual(self.judge(src, new)[0], 1, p)

    def holes(self, snap, live, rsnap, rlive, sub=None, at=""):
        p = f"{sub or self.DATE + '/@'}/{self.H.LIVE}"
        return self.judge({p: meta("file", **snap)}, {p: meta("file", **rsnap)},
                          {at + self.H.LIVE: meta("file", **live)}, {at + self.H.LIVE: meta("file", **rlive)})

    def test_holes_of_the_live_copy(self):
        H = self.H
        for sub, at in ((None, ""), (f"{self.DATE}/@home", "home/"), ("@snap/new", "")):
            rc, out = self.holes(H.DENSE, H.SPARSE, H.RESTORED, H.RESTORED, sub, at)
            self.assertEqual(rc, 0, out)
            self.assertIn(H.WHY, out)
        for name, args in (("other bytes", (dict(H.DENSE, sha256="aa"), H.SPARSE, dict(H.RESTORED, sha256="aa"), H.RESTORED)),
                           ("not the live copy's", (H.DENSE, H.SPARSE, H.RESTORED, dict(H.RESTORED, blocks=83040, hole_blocks=128))),
                           ("no relative is mounted", (H.DENSE, H.SPARSE, H.RESTORED, H.RESTORED, "@of-old")),
                           ("restored in full", (H.DENSE, H.SPARSE, H.RESTORED, H.RESTORED, "@nested")),
                           ("in no subvolume", (H.DENSE, H.SPARSE, H.RESTORED, H.RESTORED, "folder")),
                           ("another's live copy", (H.DENSE, H.SPARSE, H.RESTORED, H.RESTORED, f"{self.DATE}/@home"))):
            rc, out = self.holes(*args)
            self.assertEqual(rc, 1, f"{name}: {out}")
            self.assertNotIn(H.WHY, out, name)


class FsTransactional(unittest.TestCase):
    """judge.py fs over a MicroOS restore (docs/design/aeon.md, M5): load's
    transactional arm regenerates nothing in a snapshot, so the ESP, every
    slot's /boot and /usr, grub.cfg and the initrds get no boot-stage
    excuse; load's log and health-check.state's rewritten ID do."""

    HELD = ["boot/efi/EFI/BOOT/bootx64.efi", "boot/efi/EFI/BOOT/grub.efi", "boot/efi/EFI/BOOT/grub.cfg",
            "boot/grub2/grub.cfg", "boot/initrd-7.3.3-1-default", "boot/vmlinuz-7.3.3-1-default",
            "usr/sbin/tukit", "usr/share/bko-tu/base.bin",
            ".snapshots/3/snapshot/boot/grub2/grub.cfg", ".snapshots/3/snapshot/boot/initrd-7.3.3-1-default",
            ".snapshots/3/snapshot/usr/share/bko-tu/base.bin"]
    SRC = {"boot": meta("dir"), "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"), "boot/efi/EFI/BOOT": meta("dir"),
           "boot/grub2": meta("dir"), "var": meta("dir"), "var/log": meta("dir"), "var/lib": meta("dir"),
           "var/lib/misc": meta("dir"), "var/lib/misc/health-check.state": meta("file"),
           **{p: meta("file") for p in HELD}}

    judge = Fs.judge

    def changed(self, src, changes):
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def test_loads_log_and_health_check_state_only(self):
        a = copy.deepcopy(self.SRC)
        a["var/log/bko-holt"] = meta("dir")
        a["var/log/bko-holt/load.log"] = meta("file")
        a["var/log"]["mtime"] = 2
        a["var/lib/misc"]["mtime"] = 2
        a["var/lib/misc/health-check.state"].update(sha256="cd", mtime=2)
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("rewrites health-checker's LAST_WORKING_BTRFS_ID", out)
        held = [p for p in self.SRC if re.search(r"^(boot|usr)(/|$)|^\.snapshots/\d+/snapshot/(boot|usr)(/|$)", p)]
        self.assertIn(f": {len(held)} paths of the ESP and every slot's /boot and /usr held to the source's", out)

    def test_nothing_in_a_snapshot_or_the_esp_may_change(self):
        """grub2-mkconfig, grub2-install, shim-install or dracut on any of
        them: the rules that excuse them on other systems don't apply."""
        for p in self.HELD:
            rc, out = self.changed(self.SRC, {p: {"sha256": "cd", "mtime": 2}})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF content: 1: {p}", out)
            self.assertIn(" 0 from the boot stage", out)
        rc, out = self.changed(self.SRC, {"boot/initrd-7.3.3-1-default": {"xattrs": {"security.selinux": "00"}}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF selinux: 1:", out)

    def test_the_booted_slots_dirs_under_a_mount(self):
        """Slot 3, at / on the source, has files in its own var/ that @/var
        hides: the record reaches them through .snapshots/3/snapshot, the
        restore can't, and its var/ comes back an empty mount point.  The
        same files missing where nothing hides them (slot 4's var/, which
        is in the backup) still count."""
        src = copy.deepcopy(self.SRC)
        src.update({"var/lib/misc/x": meta("file"), ".snapshots/3/snapshot/var": meta("dir"), ".snapshots/3/snapshot/var/lib": meta("dir"),
                    ".snapshots/3/snapshot/var/lib/zypp": meta("file"), ".snapshots/4/snapshot/var": meta("dir"),
                    ".snapshots/4/snapshot/var/lib": meta("dir"), ".snapshots/4/snapshot/var/lib/zypp": meta("file")})
        a = {p: m for p, m in src.items() if not p.startswith(".snapshots/3/snapshot/var/")}
        a[".snapshots/3/snapshot/var"] = meta("dir", mtime=2)
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 0, out)
        self.assertIn("hidden under a subvolume fstab mounts on it", out)
        del a[".snapshots/4/snapshot/var/lib/zypp"]
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF missing: 1: .snapshots/4/snapshot/var/lib/zypp", out)

    def test_other_systems_keep_their_rules(self):
        src = {p: m for p, m in self.SRC.items() if p != "usr/sbin/tukit"}
        rc, out = self.changed(src, {"boot/grub2/grub.cfg": {"sha256": "cd"}, "boot/initrd-7.3.3-1-default": {"sha256": "cd"}})
        self.assertEqual(rc, 0, out)
        self.assertNotIn("transactional", out)


class FsSnapcore(unittest.TestCase):
    """judge.py fs over an Ubuntu Core restore (docs/design/ubuntu-core.md,
    U6): vm-mount's tree has the roles under run/mnt/, /var/log is
    run/mnt/data/system-data/var/log, and load's snapcore boot stage writes
    nothing but its log there, so ubuntu-seed, ubuntu-boot, every .snap,
    modeenv and state.json get no excuse (uc24close, 2026-11-18: load's log
    and the var/log mtime were the only DIFFs)."""

    D = "run/mnt/data/system-data"
    HELD = ["run/mnt/ubuntu-seed/EFI/ubuntu/grubenv", "run/mnt/ubuntu-seed/EFI/ubuntu/grub.cfg",
            "run/mnt/ubuntu-seed/EFI/boot/bootx64.efi", "run/mnt/ubuntu-seed/snaps/pc-kernel_3908.snap",
            "run/mnt/ubuntu-seed/systems/20240603/model", "run/mnt/ubuntu-boot/EFI/ubuntu/grubenv",
            "run/mnt/ubuntu-boot/EFI/ubuntu/grub.cfg", "run/mnt/ubuntu-boot/EFI/boot/grubx64.efi",
            "run/mnt/ubuntu-boot/EFI/ubuntu/pc-kernel_3908.snap/kernel.efi",
            f"{D}/var/lib/snapd/modeenv", f"{D}/var/lib/snapd/state.json", f"{D}/var/lib/snapd/snaps/pc-kernel_3908.snap"]
    SRC = {"run": meta("dir"), "run/mnt": meta("dir"), "run/mnt/data": meta("dir"), "run/mnt/ubuntu-seed": meta("dir"),
           "run/mnt/ubuntu-boot": meta("dir"), "run/mnt/ubuntu-save": meta("dir"), "run/mnt/ubuntu-save/bko-mark": meta("file"),
           "run/mnt/data/bko-mark": meta("file"), D: meta("dir"), f"{D}/var": meta("dir"), f"{D}/var/log": meta("dir"),
           f"{D}/var/log/syslog": meta("file"), "run/mnt/ubuntu-boot/EFI/ubuntu/pc-kernel_3908.snap": meta("dir"),
           **{p: meta("file") for p in HELD}}

    judge = Fs.judge

    def changed(self, src, changes):
        a = copy.deepcopy(src)
        for p, kw in changes.items():
            a[p].update(kw)
        return self.judge(src, a)

    def with_log(self):
        a = copy.deepcopy(self.SRC)
        a[f"{self.D}/var/log/bko-holt"] = meta("dir")
        a[f"{self.D}/var/log/bko-holt/load.log"] = meta("file")
        a[f"{self.D}/var/log"]["mtime"] = 2
        return a

    def test_loads_log_under_system_data_only(self):
        """uc24close's three DIFFs, now the snapcore boot stage's."""
        rc, out = self.judge(self.SRC, self.with_log())
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn(f"copied in by the snapcore boot stage (Ubuntu Core's /var/log is ubuntu-data's system-data/var/log)): 2: {self.D}/var/log/bko-holt, {self.D}/var/log/bko-holt/load.log", out)
        self.assertIn(f"(system-data/var/log/bko-holt made): 1: {self.D}/var/log", out)
        held = [p for p in self.SRC if re.search(r"^run/mnt/(ubuntu-seed|ubuntu-boot)(/|$)|\.snap$|/snapd/(modeenv|state\.json)$", p)]
        self.assertIn(f"Ubuntu Core: no boot-stage excuse but load's log: {len(held)} paths of ubuntu-seed, ubuntu-boot, the .snaps, modeenv and state.json held to the source's", out)
        self.assertIn("0 differences, 3 from the boot stage", out)

    def test_seed_boot_snaps_and_snapd_state_are_held(self):
        for p in self.HELD:
            rc, out = self.changed(self.SRC, {p: {"sha256": "cd", "mtime": 2}})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF content: 1: {p}", out)
            self.assertIn(" 0 from the boot stage", out)
        rc, out = self.changed(self.SRC, {"run/mnt/ubuntu-boot/EFI/ubuntu/grub.cfg": {"mode": 0o600}})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF mode: 1: run/mnt/ubuntu-boot/EFI/ubuntu/grub.cfg", out)

    def test_the_rest_of_var_log_and_the_log_elsewhere_still_count(self):
        """Only system-data/var/log/bko-holt: another file in var/log, a log
        at the plain var/log/bko-holt (no such path on Ubuntu Core), or a
        mode change on system-data/var/log are the restore's."""
        a = self.with_log()
        a[f"{self.D}/var/log/syslog"].update(sha256="cd")
        a[f"{self.D}/var/log"]["mode"] = 0o700
        a["var/log/bko-holt/load.log"] = meta("file")
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: {self.D}/var/log/syslog", out)
        self.assertIn(f"DIFF mode: 1: {self.D}/var/log", out)
        self.assertIn("var/log/bko-holt/load.log", [l for l in out.splitlines() if l.startswith("DIFF extra")][0])

    def test_a_record_missing_a_role_fails(self):
        for gone in ("run/mnt/ubuntu-seed/", "run/mnt/ubuntu-boot/", f"{self.D}/var/lib/snapd/snaps/",
                     "run/mnt/ubuntu-boot/EFI/ubuntu/pc-kernel_3908.snap/", f"{self.D}/var/lib/snapd/state.json"):
            src = {p: m for p, m in self.SRC.items() if not p.startswith(gone)}
            rc, out = self.judge(src, copy.deepcopy(src))
            self.assertEqual(rc, 1, f"{gone}: {out}")
            self.assertIn("DIFF not in the source's record (Ubuntu Core's seed, boot and snaps):", out)

    def test_other_systems_keep_their_rules(self):
        src = {p: m for p, m in self.SRC.items() if p != f"{self.D}/var/lib/snapd/modeenv"}
        src.update({"var": meta("dir"), "var/log": meta("dir")})
        a = copy.deepcopy(src)
        a.update({"var/log/bko-holt": meta("dir"), "var/log/bko-holt/load.log": meta("file")})
        a["var/log"]["mtime"] = 2
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("Ubuntu Core", out)
        self.assertIn("(load's own log, copied in by the boot stage): 2: var/log/bko-holt, var/log/bko-holt/load.log", out)
        # Without modeenv, the system-data/ log is no boot stage's.
        a = copy.deepcopy(src)
        a.update({f"{self.D}/var/log/bko-holt": meta("dir"), f"{self.D}/var/log/bko-holt/load.log": meta("file")})
        rc, out = self.judge(src, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF extra: 2: {self.D}/var/log/bko-holt, {self.D}/var/log/bko-holt/load.log", out)


class FsDeepin(unittest.TestCase):
    """judge.py fs over a deepin 25 restore (docs/design/deepin.md): load's
    deepin boot stage regenerates nothing and writes its log to
    /persistent/var/log/bko-holt (/var is /persistent/var bound there), so
    that log and persistent/var/log's times are its only excuse; /boot and
    the ESP get none (t2h-20261214T1941-c179: the log and the var/log mtime
    were the only DIFFs)."""

    SRC = {"persistent": meta("dir"), "persistent/ostree": meta("dir"), "persistent/ostree/data": meta("dir"),
           "persistent/ostree/data/status.list": meta("file"), "persistent/var": meta("dir"),
           "persistent/var/log": meta("dir"), "persistent/var/log/syslog": meta("file"),
           "boot": meta("dir"), "boot/grub": meta("dir"), "boot/grub/grub.cfg": meta("file"),
           "boot/initrd.img-6.12.0-amd64": meta("file"), "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"),
           "boot/efi/EFI/deepin": meta("dir"), "boot/efi/EFI/deepin/grubx64.efi": meta("file"),
           "var": meta("dir"), "var/log": meta("dir")}

    judge = Fs.judge

    def with_log(self, src):
        a = copy.deepcopy(src)
        a["persistent/var/log/bko-holt"] = meta("dir")
        a["persistent/var/log/bko-holt/load.log"] = meta("file")
        a["persistent/var/log"]["mtime"] = 2
        return a

    def test_loads_log_under_persistent(self):
        rc, out = self.judge(self.SRC, self.with_log(self.SRC))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("copied in by the deepin boot stage (deepin's /var is /persistent/var)): 2: persistent/var/log/bko-holt, persistent/var/log/bko-holt/load.log", out)
        self.assertIn("(persistent/var/log/bko-holt made): 1: persistent/var/log", out)
        self.assertIn("deepin: no boot-stage excuse but load's log", out)
        self.assertIn("0 differences, 3 from the boot stage", out)

    def test_boot_esp_and_the_rest_of_var_log_still_count(self):
        """The generic boot stage's excuses (grub.cfg, an initramfs, the ESP's
        loaders, /var/log/bko-holt on /) are not deepin's: they count."""
        a = self.with_log(self.SRC)
        for p in ("boot/grub/grub.cfg", "boot/initrd.img-6.12.0-amd64", "boot/efi/EFI/deepin/grubx64.efi", "persistent/var/log/syslog"):
            a[p].update(sha256="cd")
        a["persistent/var/log"]["mode"] = 0o700
        a["var/log/bko-holt"] = meta("dir")
        rc, out = self.judge(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 4: boot/efi/EFI/deepin/grubx64.efi, boot/grub/grub.cfg, boot/initrd.img-6.12.0-amd64, persistent/var/log/syslog", out)
        self.assertIn("DIFF mode: 1: persistent/var/log", out)
        self.assertIn("DIFF extra: 1: var/log/bko-holt", out)

    def test_without_the_marker_the_log_under_persistent_counts(self):
        src = {p: m for p, m in self.SRC.items() if p != "persistent/ostree/data/status.list"}
        rc, out = self.judge(src, self.with_log(src))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF extra: 2: persistent/var/log/bko-holt, persistent/var/log/bko-holt/load.log", out)
        self.assertNotIn("deepin", out)


class Transactional(unittest.TestCase):
    """judge.py's boot.transactional (M5): the restored machine boots the
    source's default, its pending update, as its default, and
    health-checker's state names it by its restored ID.  A health-checker
    rollback on the restored first boot (another slot booted, the default
    set back) must be a DIFF, as must the source's booted slot booted."""

    judge = Fit.judge

    @staticmethod
    def tu(booted, default, hc=None, pending=None, tu_state=None):
        slot = lambda n, i: {"path": f"@/.snapshots/{n}/snapshot", "id": i, "snapshot": n}
        t = {"filesystem": "bc000000-0000-4000-8000-000000000005", "fstab_root_options": "ro=vfs",
             "tools": ["/usr/sbin/tukit", "/usr/sbin/transactional-update"], "booted": slot(*booted),
             "default": slot(*default), "pending_update": booted[0] != default[0] if pending is None else pending,
             "etc": "subvolume", "loader_mode": "grub",
             "transactional_update_state": tu_state or {"LAST_BOOTED": str(booted[0])},
             "health_check_state": None if hc is None else {"last_working_btrfs_id": hc[1], "last_working_btrfs_id_raw": str(hc[1]),
                                                            "last_working_snapshot": f"@/.snapshots/{hc[0]}/snapshot"}}
        d = dump([disk("vda", 16 * GIB, [])])
        d["boot"] = {"transactional": t}
        return d

    def src(self):
        return self.tu((3, 273), (7, 284), hc=(3, 273))

    def test_the_pending_update_booted(self):
        out = Fit.good(self, self.src(), self.tu((7, 280), (7, 280), hc=(7, 280)))
        self.assertIn("booted = default = the source's default @/.snapshots/7/snapshot (pending there; the source booted @/.snapshots/3/snapshot)", out)
        self.assertIn("transactional-update's state moved", out)

    def test_a_silent_health_checker_rollback_is_a_difference(self):
        """The first boot failed, health-checker set the default back to the
        last good slot and booted it: a running machine, the wrong slot."""
        out = Fit.bad(self, self.src(), self.tu((3, 270), (3, 270), hc=(3, 270)))
        self.assertIn("DIFF transactional: booted @/.snapshots/3/snapshot, not the source's default @/.snapshots/7/snapshot", out)
        self.assertIn("DIFF transactional: the default is @/.snapshots/3/snapshot", out)

    def test_the_sources_booted_slot_with_its_default_kept(self):
        out = Fit.bad(self, self.src(), self.tu((3, 270), (7, 280), hc=(3, 270)))
        self.assertIn("DIFF transactional: booted @/.snapshots/3/snapshot", out)
        self.assertIn("an update is pending", out)

    def test_health_check_state_must_name_the_restored_id(self):
        out = Fit.bad(self, self.src(), self.tu((7, 280), (7, 280), hc=(7, 284)))
        self.assertIn("DIFF transactional: health-check.state names @/.snapshots/7/snapshot ID 284, not the booted @/.snapshots/7/snapshot ID 280", out)
        out = Fit.bad(self, self.src(), self.tu((7, 280), (7, 280), hc=(3, 280)))
        self.assertIn("health-check.state names @/.snapshots/3/snapshot", out)
        out = Fit.bad(self, self.src(), self.tu((7, 280), (7, 280)))
        self.assertIn("DIFF transactional: no health-check.state on the restored system", out)

    def test_the_rest_must_match(self):
        dst = self.tu((7, 280), (7, 280), hc=(7, 280))
        dst["boot"]["transactional"]["etc"] = "overlay"
        out = Fit.bad(self, self.src(), dst)
        self.assertIn('DIFF transactional: etc: "subvolume" -> "overlay"', out)
        dst = self.tu((7, 280), (7, 280), hc=(7, 280))
        del dst["boot"]["transactional"]
        out = Fit.bad(self, self.src(), dst)
        self.assertIn("the source is transactional (boot.transactional), the restored system isn't", out)

    @staticmethod
    def with_btrfs(d, root, ids, syncpoint=False):
        """D with the btrfs and mounts of a MicroOS guest booted from slot
        ROOT: slots 3 and 7 and their /etc, IDS their IDs; 7's etc.syncpoint
        while 7 hasn't booted (SYNCPOINT)."""
        sub = lambda path, i, parent, ro: {"id": i, "parent": parent, "top_level": parent, "parent_uuid": True, "readonly": ro,
                                          "path": path if path.startswith(f"@/.snapshots/{root}/snapshot/") else f"<FS_TREE>/{path}"}
        subs = [sub("@/.snapshots", 257, 256, False)]
        for n, i in zip((3, 7), ids):
            subs += [sub(f"@/.snapshots/{n}/snapshot", i, 257, True), sub(f"@/.snapshots/{n}/snapshot/etc", i + 1, i, False)]
        if syncpoint:
            subs.append(sub("@/.snapshots/7/snapshot/etc/etc.syncpoint", ids[1] + 2, ids[1] + 1, False))
        rid = ids[(3, 7).index(root)]
        d["storage"]["btrfs"] = [{"uuid": "bc000000-0000-4000-8000-000000000005", "subvolumes": subs,
                                  "default_subvolume": {"id": ids[1], "path": "@/.snapshots/7/snapshot"},
                                  "mounted_subvolumes": [{"target": "/", "subvol": f"/@/.snapshots/{root}/snapshot"},
                                                         {"target": "/etc", "subvol": f"/@/.snapshots/{root}/snapshot/etc"}],
                                  "qgroups": [{"qgroupid": f"0/{s['id']}", "path": s["path"].removeprefix("<FS_TREE>/")} for s in subs]}]
        d["storage"]["mounts"] = [{"target": "/", "root": f"/@/.snapshots/{root}/snapshot",
                                   "super_options": f"rw,seclabel,subvolid={rid},subvol=/@/.snapshots/{root}/snapshot"},
                                  {"target": "/etc", "root": f"/@/.snapshots/{root}/snapshot/etc",
                                   "super_options": f"rw,seclabel,subvolid={rid + 1},subvol=/@/.snapshots/{root}/snapshot/etc"}]
        d["storage"]["backup_sources"] = [{"target": "/", "subvol": f"/@/.snapshots/{root}/snapshot"}]
        return d

    def test_the_restored_boot_moves_the_root(self):
        """The source booted 3 with 7 pending; the restored machine boots 7,
        whose IDs are new, and whose etc.syncpoint its /etc sync consumed:
        the mounts at / and /etc, the listing's <FS_TREE>/ and the nested
        subvolumes' IDs follow, nothing else."""
        src = self.with_btrfs(self.src(), 3, (273, 284), syncpoint=True)
        dst = self.with_btrfs(self.tu((7, 290), (7, 290), hc=(7, 290)), 7, (275, 290))
        out = Fit.good(self, src, dst)
        self.assertIn("7 fields of the source's mounts, mounted subvolumes and backup sources read with its default @/.snapshots/7/snapshot at / for its booted @/.snapshots/3/snapshot", out)
        self.assertIn("@/.snapshots/7/snapshot/etc/etc.syncpoint consumed by the restored first boot's /etc sync", out)

    def test_the_root_moved_elsewhere_or_a_syncpoint_kept(self):
        src = self.with_btrfs(self.src(), 3, (273, 284), syncpoint=True)
        # Booted 3 again (a health-checker rollback): its mounts don't move.
        dst = self.with_btrfs(self.tu((3, 273), (3, 273), hc=(3, 273)), 3, (273, 290))
        out = Fit.bad(self, src, dst)
        self.assertIn("DIFF transactional: booted @/.snapshots/3/snapshot", out)
        self.assertNotIn("read with its default", out)
        # 7 booted, its etc.syncpoint still there: the source's is compared as it was.
        dst = self.with_btrfs(self.tu((7, 290), (7, 290), hc=(7, 290)), 7, (275, 290), syncpoint=True)
        out = Fit.good(self, src, dst)
        self.assertNotIn("consumed", out)
        # A slot that lost its /etc.
        dst = self.with_btrfs(self.tu((7, 290), (7, 290), hc=(7, 290)), 7, (275, 290))
        dst["storage"]["btrfs"][0]["subvolumes"] = [v for v in dst["storage"]["btrfs"][0]["subvolumes"] if v["path"] != "<FS_TREE>/@/.snapshots/3/snapshot/etc"]
        out = Fit.bad(self, src, dst)
        self.assertIn('"@/.snapshots/3/snapshot/etc"', out)

    def test_no_update_pending(self):
        src = self.tu((5, 279), (5, 279), hc=(5, 279))
        out = Fit.good(self, src, self.tu((5, 281), (5, 281), hc=(5, 281)))
        self.assertIn("booted = default = the source's default @/.snapshots/5/snapshot, health-checker's", out)


class TransactionalBls(unittest.TestCase):
    """judge.py's BLS side of boot.transactional (aeon, A4): no
    health-check.state on either side (the BLS path keeps no IDs), the
    entries' boot counters taken off (the pending slot's `+3` is counted
    and blessed by the restored first boot), the kept LUKS2 headers of the
    source's dump, and the PCR list (fde-tools) held to the source's."""

    judge = Fit.judge

    @staticmethod
    def aeon(booted, default, entries, pcrs="4,5,7,9", headers=False):
        d = Transactional.tu(booted, default)
        t = d["boot"]["transactional"]
        t["loader_mode"] = "bls"
        if pcrs is not None:
            t["fde_seal_pcr_list"] = pcrs
        files = [{"path": "EFI/BOOT/BOOTX64.EFI", "size": 1042040}]
        files += [{"path": f"loader/entries/{e}", "size": 509} for e in entries]
        files += [{"path": "loader/loader.conf", "size": 31}]
        d["boot"]["esps"] = [{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": files}}]
        d["boot"]["systemd_boot"] = {"entries": [{"file": e, "linux": "/aeon/7.3.3-1-default/linux-1fe2", "options": "rootflags=subvol=@/.snapshots/%s/snapshot" % e.split("-")[-1].split("+")[0].split(".")[0]} for e in entries]}
        if headers:
            d["storage"]["luks_headers"] = [{"device": "vda2", "file": "luks2-header-bc000000-0000-4000-8000-000000000007.img", "sha256": "ab" * 32, "written_to": "/run/bko-holt/luks-headers/luks2-header-bc000000-0000-4000-8000-000000000007.img"}]
        return d

    K = "aeon-7.3.3-1-default-"

    def src(self):
        # Booted 3 (rolled back), 7 pending and never booted (+3), 6 bad (+0-3).
        return self.aeon((3, 273), (7, 284), [f"{self.K}{n}.conf" for n in (1, 2, 3, 4, 5)] + [f"{self.K}6+0-3.conf", f"{self.K}7+3.conf"], headers=True)

    def test_counters_off_and_no_state(self):
        dst = self.aeon((7, 290), (7, 290), [f"{self.K}{n}.conf" for n in (1, 2, 3, 4, 5)] + [f"{self.K}6+0-3.conf", f"{self.K}7.conf"])
        out = Fit.good(self, self.src(), dst)
        self.assertIn("BLS entries compared without their boot counters (4 on the source, 2 restored)", out)
        self.assertIn("booted = default = the source's default @/.snapshots/7/snapshot (pending there", out)
        self.assertNotIn("health-check.state", out)
        # The kept headers are the source dump's own.
        self.assertIn("the LUKS2 headers the source's dump was asked to keep", out)

    def test_an_entry_gone_or_another_pcr_list(self):
        dst = self.aeon((7, 290), (7, 290), [f"{self.K}{n}.conf" for n in (1, 2, 3, 4, 5)] + [f"{self.K}7.conf"])
        out = Fit.bad(self, self.src(), dst)
        self.assertIn("DIFF boot.esps.0.contents.files.", out)
        dst = self.aeon((7, 290), (7, 290), [f"{self.K}{n}.conf" for n in (1, 2, 3, 4, 5)] + [f"{self.K}6+0-3.conf", f"{self.K}7.conf"], pcrs="7")
        out = Fit.bad(self, self.src(), dst)
        self.assertIn('DIFF transactional: fde_seal_pcr_list: "4,5,7,9" -> "7"', out)

    def test_a_bls_rollback_on_the_first_boot(self):
        """The pending slot failed health-checker on the restored first boot
        and systemd-boot booted 3 again: a DIFF, whatever the counters."""
        dst = self.aeon((3, 273), (3, 273), [f"{self.K}{n}.conf" for n in (1, 2, 3, 4, 5)] + [f"{self.K}6+0-3.conf", f"{self.K}7+0-3.conf"])
        out = Fit.bad(self, self.src(), dst)
        self.assertIn("DIFF transactional: booted @/.snapshots/3/snapshot, not the source's default @/.snapshots/7/snapshot", out)

    def test_grub_names_untouched(self):
        """bls_uncount itself; and a GRUB source gets no counter note."""
        import importlib.util
        spec = importlib.util.spec_from_file_location("judge_under_test", JUDGE)
        judge = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(judge)
        src = Transactional.tu((5, 279), (5, 279), hc=(5, 279))
        d = {"boot": {"esps": [{"contents": {"files": [{"path": "loader/entries/x+3.conf"}]}}]}}
        self.assertEqual(judge.bls_uncount(d), 1)
        self.assertEqual(d["boot"]["esps"][0]["contents"]["files"][0]["path"], "loader/entries/x.conf")
        self.assertEqual(judge.BLS_COUNTER.sub("", "aeon-1+2-1.conf"), "aeon-1.conf")
        out = Fit.good(self, src, Transactional.tu((5, 281), (5, 281), hc=(5, 281)))
        self.assertNotIn("boot counters", out)


class TrueNas(unittest.TestCase):
    """judge.py esp over TrueNAS's ESPs and judge.py bes over its boot-pool
    (docs/design/truenas.md, T6)."""

    def esp(self, **change):
        """truenas25's ESP as its installer leaves it: shim's files, GRUB and
        its copy in the fallback path.  CHANGE maps a path to its new
        sha256, or None to leave it out."""
        files = {"EFI/debian/shimx64.efi": "sh", "EFI/debian/grubx64.efi": "gr", "EFI/debian/mmx64.efi": "mm",
                 "EFI/debian/fbx64.efi": "fb", "EFI/debian/BOOTX64.CSV": "cs", "EFI/debian/grub.cfg": "cf", "EFI/boot/bootx64.efi": "gr"}
        rec = {".": meta("dir"), "EFI": meta("dir"), "EFI/debian": meta("dir"), "EFI/boot": meta("dir")}
        for p, h in files.items():
            h = change.get(p, h)
            if h is not None:
                rec[p] = meta("file", sha256=h)
        return rec

    def judge(self, ids, src, dst):
        with tempfile.TemporaryDirectory() as tmp:
            for name in ("src", "dst"):
                with open(os.path.join(tmp, f"{name}-uuids"), "w") as f:
                    f.write("".join(i + "\n" for i in ids))
                with open(os.path.join(tmp, f"{name}-kind"), "w") as f:
                    f.write("truenas\n")
            for who, recs in (("src", src), ("dst", dst)):
                for i, rec in recs.items():
                    with open(os.path.join(tmp, f"{who}-{i}.json"), "w") as f:
                        json.dump(rec, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "esp", tmp], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_the_same_esp_passes(self):
        rc, out = self.judge(["AD14-E6D9"], {"AD14-E6D9": self.esp()}, {"AD14-E6D9": self.esp()})
        self.assertEqual(rc, 0, out)
        self.assertIn("7 of its 7 files byte for byte, EFI/boot/bootx64.efi its EFI/debian/grubx64.efi", out)

    def test_a_rebuilt_grub_passes_with_its_copy(self):
        rc, out = self.judge(["A"], {"A": self.esp()}, {"A": self.esp(**{"EFI/debian/grubx64.efi": "g2", "EFI/boot/bootx64.efi": "g2"})})
        self.assertEqual(rc, 0, out)
        self.assertIn("grub-install rebuilt it in the boot stage", out)

    def test_the_fallback_must_be_grub(self):
        rc, out = self.judge(["A"], {"A": self.esp()}, {"A": self.esp(**{"EFI/debian/grubx64.efi": "g2"})})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF ESP A: EFI/boot/bootx64.efi isn't EFI/debian/grubx64.efi", out)

    def test_a_missing_loader_counts(self):
        rc, out = self.judge(["A"], {"A": self.esp()}, {"A": self.esp(**{"EFI/debian/shimx64.efi": None})})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF ESP A: missing: 1: EFI/debian/shimx64.efi", out)

    def test_two_restored_esps_must_be_equal(self):
        ids = ["A", "B"]
        rc, out = self.judge(ids, {i: self.esp() for i in ids}, {"A": self.esp(), "B": self.esp(**{"EFI/debian/grub.cfg": "c2"})})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF ESPs A and B (restored): content: 1: EFI/debian/grub.cfg", out)

    def pool(self, restored=False, **props):
        """A dump of a boot-pool with two BEs, the older's data a clone (none
        restored), PROPS (name -> {prop: value}) changing local properties."""
        def ds(name, mp, local, origin=None):
            p = {k: {"value": v, "source": "local"} for k, v in dict(local, **props.get(name, {})).items() if v is not None}
            return {"name": name, "type": "filesystem", "mountpoint": mp, "canmount": "noauto" if "/ROOT/" in name and name.count("/") > 2 else "on",
                    "origin": None if restored else origin, "used": 7 if restored else 1, "properties": p}
        dss = [ds("boot-pool", "none", {"compression": "on"}), ds("boot-pool/ROOT", "none", {"canmount": "off"}), ds("boot-pool/grub", "legacy", {"mountpoint": "legacy"})]
        for v in ("25.10.7", "25.10.8"):
            dss.append(ds(f"boot-pool/ROOT/{v}", "legacy", {"readonly": "on", "truenas:kernel_version": f"6.12-{v}", "zectl:keep": "False"}))
            dss.append(ds(f"boot-pool/ROOT/{v}/data", "/data", {}, origin="boot-pool/ROOT/25.10.8/data@install" if v == "25.10.7" else None))
            dss.append(ds(f"boot-pool/ROOT/{v}/usr", "/usr", {"readonly": "on"}))
        return {"storage": {"zfs": {"tools": {"imported_pools": [{"name": "boot-pool", "properties": {"bootfs": "boot-pool/ROOT/25.10.8"}}], "datasets": dss}}}}

    def bes(self, src, dst):
        with tempfile.TemporaryDirectory() as tmp:
            for name, d in (("src.json", src), ("dst.json", dst)):
                with open(os.path.join(tmp, name), "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "bes", os.path.join(tmp, "src.json"), os.path.join(tmp, "dst.json")], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_bes_pass_with_clones_flattened(self):
        rc, out = self.bes(self.pool(), self.pool(restored=True))
        self.assertEqual(rc, 0, out)
        self.assertIn("2 boot environments (25.10.7, 25.10.8), bootfs boot-pool/ROOT/25.10.8", out)
        self.assertIn("1 clones on the source, 0 restored as clones", out)

    def test_bes_hold_readonly_and_user_properties(self):
        for change in ({"boot-pool/ROOT/25.10.7/usr": {"readonly": None}}, {"boot-pool/ROOT/25.10.7": {"zectl:keep": "True"}}):
            rc, out = self.bes(self.pool(), self.pool(restored=True, **change))
            self.assertEqual(rc, 1, f"{change}: {out}")
            self.assertIn("DIFF boot-pool/ROOT/25.10.7", out)

    def test_bes_hold_bootfs_and_the_list(self):
        dst = self.pool(restored=True)
        dst["storage"]["zfs"]["tools"]["imported_pools"][0]["properties"]["bootfs"] = "boot-pool/ROOT/25.10.7"
        dst["storage"]["zfs"]["tools"]["datasets"] = [d for d in dst["storage"]["zfs"]["tools"]["datasets"] if d["name"] != "boot-pool/ROOT/25.10.7/data"]
        rc, out = self.bes(self.pool(), dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF bootfs: boot-pool/ROOT/25.10.8 -> boot-pool/ROOT/25.10.7", out)
        self.assertIn("DIFF boot-pool/ROOT/25.10.7/data: missing", out)


class IllumosBes(unittest.TestCase):
    """illumos' boot environments (docs/design/openindiana.md, FO3): load
    makes each a plain dataset with files of its own.  What illumos_normalise
    sets aside, judge.py's dump form over a clone that came back plain and
    over any other origin, and judge.py bes over the root pool."""

    OLD = "rpool/ROOT/oi-2026:11:14"
    UUID = "org.opensolaris.libbe:uuid"

    def dump(self, restored=False, **ds_changes):
        """A dump of a machine booted from rpool/ROOT/oi-1 with an older BE,
        a clone of it, and its /var (a plain one each when RESTORED).
        DS_CHANGES: "name" -> {field or property: value}, None drops a
        property."""
        new, old = "rpool/ROOT/oi-1", self.OLD

        def ds(name, mp, canmount="noauto", origin=None, **props):
            p = {"canmount": canmount, "mountpoint": mp, **props}
            x = {"name": name, "type": "filesystem", "mountpoint": mp, "canmount": canmount,
                 "origin": None if restored else origin, "used": 9 if restored else 1}
            for k, v in ds_changes.get(name, {}).items():
                (p if ":" in k else x)[k] = v
            return dict(x, properties={k: {"value": v, "source": "local"} for k, v in p.items() if v is not None})
        dss = [ds("rpool", "/rpool", "on"), ds("rpool/ROOT", "legacy", "off"),
               ds(new, "/", **{self.UUID: "u1"}), ds(new + "/var", "/var"),
               ds(old, "/", origin=new + "@install", **{self.UUID: "u0"}), ds(old + "/var", "/var", origin=new + "/var@install")]
        b = "booted" if not restored else "again"
        return {"os": {"family": "illumos"},
                "boot": {"boot_environments": "\n".join([f"oi-2026:11:14;u0;;;{len(b)};static;1", f"oi-1;u1;NR;/;{len(b)};static;2", ""])},
                "storage": {"disks": [{"name": "c1t0d0", "partitions": [{"name": "c1t0d0s0", "content": {"type": "zfs_member", "uuid": b, "pool_guid": b}}]}],
                            "mounts": [{"target": "/", "source": new, "fstype": "zfs", "options": f"rw,dev={len(b)}10002"}],
                            "zfs": {"pools_from_labels": [{"name": "rpool", "pool_guid": b}], "zpool_cache": {"rpool": {"pool_guid": b}},
                                    "tools": {"imported_pools": [{"name": "rpool", "properties": {"guid": b, "bootfs": new}}], "datasets": dss}}}}

    def run_judge(self, src, dst, *form):
        with tempfile.TemporaryDirectory() as tmp:
            for name, d in (("src.json", src), ("dst.json", dst)):
                with open(os.path.join(tmp, name), "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, *form, os.path.join(tmp, "src.json"), os.path.join(tmp, "dst.json")], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def load_judge(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location("judge_under_test", JUDGE)
        judge = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(judge)
        return judge

    def test_normalise_sets_the_guids_aside(self):
        judge = self.load_judge()
        d = judge.illumos_normalise(self.dump())
        self.assertEqual(sorted(d["_illumos"]), ["c1t0d0.c1t0d0s0.pool_guid", "c1t0d0.c1t0d0s0.uuid", "cache.rpool.pool_guid", "label0.pool_guid", "pool0.guid"])
        self.assertNotIn("guid", d["storage"]["zfs"]["tools"]["imported_pools"][0]["properties"])
        self.assertEqual(d["storage"]["mounts"][0]["options"], "rw")
        # (The name, the mount point and the flags; not the size, the uuid or the time.)
        self.assertEqual(d["boot"]["boot_environments"], ["oi-1;/;NR", "oi-2026:11:14;;"])
        # (The origins stay: illumos_clones says which may differ.)
        self.assertEqual([x["origin"] for x in d["storage"]["zfs"]["tools"]["datasets"] if x["origin"]], ["rpool/ROOT/oi-1@install", "rpool/ROOT/oi-1/var@install"])

    def test_normalise_leaves_other_systems_alone(self):
        judge = self.load_judge()
        d = dict(self.dump(), os={"family": "freebsd"})
        self.assertIs(judge.illumos_normalise(d), d)
        e = copy.deepcopy(d)
        judge.illumos_clones(d, e)
        self.assertEqual(d, e)

    def test_a_clone_restored_plain_passes(self):
        rc, out = self.run_judge(self.dump(), self.dump(restored=True))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)

    def test_the_booted_be_may_be_the_clone(self):
        new = {"origin": self.OLD + "@x"}
        rc, out = self.run_judge(self.dump(**{"rpool/ROOT/oi-1": new}), self.dump(restored=True))
        self.assertEqual(rc, 0, out)

    def test_any_other_origin_is_a_difference(self):
        for where, src, dst in (("a clone where the source had none", {}, {"rpool/ROOT/oi-1": {"origin": "rpool/ROOT/x@y"}}),
                                ("a clone of something else", {}, {self.OLD: {"origin": "rpool/ROOT/x@y"}})):
            rc, out = self.run_judge(self.dump(**src), self.dump(restored=True, **dst))
            self.assertEqual(rc, 1, f"{where}: {out}")
            self.assertRegex(out, r"DIFF storage\.zfs\.tools\.datasets\.\d+\.origin", where)
            rc, out = self.run_judge(self.dump(**src), self.dump(restored=True, **dst), "bes")
            self.assertEqual(rc, 1, f"{where}: {out}")
            self.assertRegex(out, r"DIFF rpool/ROOT/\S+: origin .* -> rpool/ROOT/x@y", where)

    def test_bes_pass_with_clones_flattened(self):
        rc, out = self.run_judge(self.dump(), self.dump(restored=True), "bes")
        self.assertEqual(rc, 0, out)
        self.assertIn("2 boot environments (oi-1, oi-2026:11:14), bootfs rpool/ROOT/oi-1; 6 datasets of rpool", out)
        self.assertIn("2 clones on the source, 0 restored as clones", out)

    def test_bes_hold_what_beadm_reads(self):
        for field, change, want in (("the BE's uuid", {self.OLD: {self.UUID: "u9"}}, f"DIFF {self.OLD}: property {self.UUID}"),
                                    ("no uuid at all", {self.OLD: {self.UUID: None}}, f"DIFF {self.OLD}: property {self.UUID}"),
                                    ("a mountpoint", {self.OLD: {"mountpoint": "/a"}}, f"DIFF {self.OLD}: mountpoint / -> /a"),
                                    ("its /var's canmount", {self.OLD + "/var": {"canmount": "on"}}, f"DIFF {self.OLD}/var: canmount noauto -> on")):
            rc, out = self.run_judge(self.dump(), self.dump(restored=True, **change), "bes")
            self.assertEqual(rc, 1, f"{field}: {out}")
            self.assertIn(want, out)

    def test_bes_hold_bootfs_and_the_list(self):
        dst = self.dump(restored=True)
        tools = dst["storage"]["zfs"]["tools"]
        tools["imported_pools"][0]["properties"]["bootfs"] = self.OLD
        tools["datasets"] = [x for x in tools["datasets"] if x["name"] != self.OLD + "/var"]
        rc, out = self.run_judge(self.dump(), dst, "bes")
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF bootfs: rpool/ROOT/oi-1 -> {self.OLD}", out)
        self.assertIn(f"DIFF {self.OLD}/var: missing", out)

    def test_bes_want_a_zfs_root(self):
        src = self.dump()
        src["storage"]["mounts"] = []
        rc, out = self.run_judge(src, self.dump(restored=True), "bes")
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF the source's dump has no ZFS root datasets", out)


class ZfsBootMenu(unittest.TestCase):
    """judge.py fs and zbm over a ZFSBootMenu restore (void-zbm, Z7 of
    docs/design/zfsbootmenu.md): the ESP's images kept byte for byte, every
    boot environment there, the inactive one's /boot untouched, the pool's
    bootfs, compatibility and org.zfsbootmenu:* properties, and the
    encryption root's key settings."""

    IMG = "d4c2af93"
    K = ("6.18.63_1", "7.2.15_1")

    def rec(self, rebuilt=False, **change):
        """fsmeta.py's record of the guest: the default BE void at /, its
        clone void-6.18 at run/bko-be/void-6.18, the ESP at boot/efi.
        REBUILT: the default BE's initramfs files rebuilt (the boot
        stage's); CHANGE maps a path to its new sha256, or None to leave it
        out."""
        r = {"boot": meta("dir"), "boot/efi": meta("dir"), "boot/efi/EFI": meta("dir"), "boot/efi/EFI/ZBM": meta("dir"),
             "boot/efi/EFI/ZBM/VMLINUZ.EFI": meta("file", sha256=self.IMG), "boot/efi/EFI/ZBM/VMLINUZ-BACKUP.EFI": meta("file", sha256=self.IMG),
             "run": meta("dir"), "run/bko-be": meta("dir"), "run/bko-be/void-6.18": meta("dir"), "run/bko-be/void-6.18/boot": meta("dir"),
             f"run/bko-be/void-6.18/boot/vmlinuz-{self.K[0]}": meta("file", sha256="k0"),
             f"run/bko-be/void-6.18/boot/initramfs-{self.K[0]}.img": meta("file", sha256="i0")}
        for k in self.K:
            r[f"boot/vmlinuz-{k}"] = meta("file", sha256="k" + k[0])
            r[f"boot/initramfs-{k}.img"] = meta("file", sha256=("r" if rebuilt else "i") + k[0], mtime=2 if rebuilt else 1)
        for p, h in change.items():
            if h is None:
                r.pop(p, None)
            else:
                r[p] = meta("file", sha256=h)
        return r

    def fs(self, before, after):
        return Fs.judge(self, before, after)

    def test_fs_the_boot_stage_rebuilds_the_default_bes_initramfs_only(self):
        rc, out = self.fs(self.rec(), self.rec(rebuilt=True))
        self.assertEqual(rc, 0, out)
        self.assertIn("ZFSBootMenu's images kept: 2 held to the source's bytes: boot/efi/EFI/ZBM/VMLINUZ-BACKUP.EFI, boot/efi/EFI/ZBM/VMLINUZ.EFI", out)
        rc, out = self.fs(self.rec(), self.rec(rebuilt=True, **{f"run/bko-be/void-6.18/boot/initramfs-{self.K[0]}.img": "r6"}))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF content: 1: run/bko-be/void-6.18/boot/initramfs-{self.K[0]}.img", out)

    def test_fs_no_esp_rule_excuses_the_images(self):
        rc, out = self.fs(self.rec(), self.rec(**{"boot/efi/EFI/ZBM/VMLINUZ.EFI": "ff"}))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: boot/efi/EFI/ZBM/VMLINUZ.EFI", out)
        # Elsewhere the ESP rule stands (a GRUB source's EFI/ files).
        src = {"boot/efi/EFI": meta("dir"), "boot/efi/EFI/void": meta("dir"), "boot/efi/EFI/void/grubx64.efi": meta("file"), **GRUB_EFI}
        rc, out = self.fs(src, dict(src, **{"boot/efi/EFI/void/grubx64.efi": meta("file", sha256="cd"), CORE: meta("file", sha256="cd")}))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("ZFSBootMenu", out)

    def dump(self, restored=False, enc=False, **change):
        """The two dumps' fields judge.py zbm reads.  CHANGE: a field path
        (dots) to a new value."""
        def ds(name, mp, local, origin=None, **kw):
            d = {"name": name, "type": "filesystem", "mountpoint": mp, "canmount": "noauto" if mp == "/" else "on", "origin": origin,
                 "encryption": "aes-256-gcm" if enc else "off", "encryptionroot": "zroot" if enc else None,
                 "keyformat": "passphrase" if enc else "none", "keylocation": "none",
                 "properties": {k: {"value": v, "source": "local"} for k, v in local.items()}}
            d.update(kw)
            return d
        top = {"mountpoint": "none"}
        if enc:
            top["org.zfsbootmenu:keysource"] = "zroot/ROOT/void"
        dss = [ds("zroot", "none", top, keylocation="file:///etc/zfs/zroot.key" if enc else "none"),
               ds("zroot/ROOT", "none", {"mountpoint": "none", "org.zfsbootmenu:commandline": "loglevel=4"}),
               ds("zroot/ROOT/void", "/", {"mountpoint": "/", "canmount": "noauto"}),
               ds("zroot/ROOT/void-6.18", "/", {"mountpoint": "/", "canmount": "noauto", "org.zfsbootmenu:commandline": "%{parent} bko.be=void-6.18"},
                  origin=None if restored else "zroot/ROOT/void@pre-mainline"),
               ds("zroot/home", "/home", {"mountpoint": "/home"})]
        img = {"esp_mount": "/boot/efi", "path": "EFI/ZBM/VMLINUZ.EFI", "size": 64871424, "sha256": self.IMG, "kernel": "6.12.63_1", "cmdline": "quiet"}
        bes = [{"name": "void", "dataset": "zroot/ROOT/void", "pool": "zroot", "bootfs": True, "mounted": True, "origin": None,
                "commandline": "loglevel=4", "commandline_from": "zroot/ROOT", "locked": False, "read": True,
                "kernels": [f"vmlinuz-{k}" for k in self.K], "initramfs": [f"initramfs-{k}.img" for k in self.K]},
               {"name": "void-6.18", "dataset": "zroot/ROOT/void-6.18", "pool": "zroot", "bootfs": False, "mounted": False,
                "origin": None if restored else "zroot/ROOT/void@pre-mainline", "commandline": "%{parent} bko.be=void-6.18",
                "commandline_from": "zroot/ROOT/void-6.18", "locked": False, "read": True,
                "kernels": [f"vmlinuz-{self.K[0]}"], "initramfs": [f"initramfs-{self.K[0]}.img"]}]
        d = {"boot": {"loader": {"name": "zfsbootmenu"},
                      "zfsbootmenu": {"images": [img, dict(img, path="EFI/ZBM/VMLINUZ-BACKUP.EFI")], "pools": [{"name": "zroot", "bootfs": "zroot/ROOT/void"}], "bes": bes}},
             "storage": {"backup_sources": [{"path": "/run/bko-be/void-6.18", "from": None, "source": "zroot/ROOT/void-6.18"}],
                         "zfs": {"tools": {"imported_pools": [{"name": "zroot", "properties": {"bootfs": "zroot/ROOT/void", "compatibility": "openzfs-2.3-linux"}}],
                                           "datasets": dss}}}}
        for path, v in change.items():
            *head, last = path.split(".")
            at = d
            for h in head:
                at = at[int(h)] if isinstance(at, list) else at[h]
            if isinstance(at, list):
                at[int(last)] = v
            else:
                at[last] = v
        return d

    def zbm(self, src, dst, smeta, dmeta):
        with tempfile.TemporaryDirectory() as tmp:
            paths = []
            for name, d in (("src.json", src), ("dst.json", dst), ("src-meta.json", smeta), ("dst-meta.json", dmeta)):
                paths.append(os.path.join(tmp, name))
                with open(paths[-1], "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, "zbm", *paths], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_zbm_passes_with_the_clone_flattened(self):
        for enc in (False, True):
            rc, out = self.zbm(self.dump(enc=enc), self.dump(restored=True, enc=enc), self.rec(), self.rec(rebuilt=True))
            self.assertEqual(rc, 0, out)
            self.assertIn("2 images byte for byte (records and dumps): EFI/ZBM/VMLINUZ-BACKUP.EFI, EFI/ZBM/VMLINUZ.EFI", out)
            self.assertIn("BE zroot/ROOT/void-6.18 (inactive; origin zroot/ROOT/void@pre-mainline -> -): newest kernel 6.18.63_1; 2 byte for byte under run/bko-be/void-6.18/boot", out)
            self.assertIn("BE zroot/ROOT/void (booted, bootfs; origin - -> -): newest kernel 7.2.15_1; 2 byte for byte under boot, 2 initramfs rebuilt", out)
            self.assertIn("pool zroot: bootfs zroot/ROOT/void, compatibility openzfs-2.3-linux", out)
            self.assertIn("zroot/ROOT/void-6.18 commandline=%{parent} bko.be=void-6.18 (local)", out)
            if enc:
                self.assertIn("zroot keysource=zroot/ROOT/void (local)", out)
                self.assertIn("encryption root zroot: aes-256-gcm, passphrase, keylocation file:///etc/zfs/zroot.key", out)

    def test_zbm_inactive_be_must_be_in_both_records_byte_for_byte(self):
        p = f"run/bko-be/void-6.18/boot/initramfs-{self.K[0]}.img"
        rc, out = self.zbm(self.dump(), self.dump(restored=True), self.rec(), self.rec(rebuilt=True, **{p: "r6"}))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF BE zroot/ROOT/void-6.18 (inactive): {p}: its bytes differ", out)
        empty = {k: v for k, v in self.rec().items() if not k.startswith("run/bko-be/void-6.18/")}
        rc, out = self.zbm(self.dump(), self.dump(restored=True), empty, self.rec())
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF BE zroot/ROOT/void-6.18: the source record has nothing under run/bko-be/void-6.18 (vm-mount didn't mount it there)", out)

    def test_zbm_holds_images_bes_and_properties(self):
        cases = [
            ({"boot.zfsbootmenu.images.0.sha256": "ff"}, "DIFF image /boot/efi/EFI/ZBM/VMLINUZ.EFI: sha256 "),
            ({"boot.loader": {"name": "grub"}}, "DIFF the restored dump's loader is 'grub', not zfsbootmenu"),
            ({"boot.zfsbootmenu.bes.1.kernels": []}, "DIFF BE zroot/ROOT/void-6.18: kernels "),
            ({"boot.zfsbootmenu.bes.1.origin": "zroot/ROOT/void@x"}, "DIFF BE zroot/ROOT/void-6.18: origin "),
            ({"storage.zfs.tools.imported_pools.0.properties": {"bootfs": "zroot/ROOT/void-6.18", "compatibility": "openzfs-2.3-linux"}},
             "DIFF pool zroot: bootfs zroot/ROOT/void -> zroot/ROOT/void-6.18"),
            ({"storage.zfs.tools.imported_pools.0.properties": {"bootfs": "zroot/ROOT/void", "compatibility": "off"}},
             "DIFF pool zroot: compatibility openzfs-2.3-linux -> off"),
            ({"storage.zfs.tools.datasets.3.properties": {"mountpoint": {"value": "/", "source": "local"}}},
             "DIFF zroot/ROOT/void-6.18: org.zfsbootmenu:commandline ('%{parent} bko.be=void-6.18', 'local') -> ('loglevel=4', 'inherited from zroot/ROOT')"),
        ]
        for change, want in cases:
            rc, out = self.zbm(self.dump(), self.dump(restored=True, **change), self.rec(), self.rec(rebuilt=True))
            self.assertEqual(rc, 1, f"{change}: {out}")
            self.assertIn(want, out, change)

    def test_zbm_holds_the_key_settings(self):
        for change, want in (({"storage.zfs.tools.datasets.0.keylocation": "file:///mnt/share/passphrase"}, "DIFF zroot: keylocation file:///etc/zfs/zroot.key -> file:///mnt/share/passphrase"),
                             ({"storage.zfs.tools.datasets.0.properties": {"mountpoint": {"value": "none", "source": "local"}}}, "DIFF zroot: org.zfsbootmenu:keysource")):
            rc, out = self.zbm(self.dump(enc=True), self.dump(restored=True, enc=True, **change), self.rec(), self.rec(rebuilt=True))
            self.assertEqual(rc, 1, f"{change}: {out}")
            self.assertIn(want, out)

    def test_the_dump_form_lets_the_clones_origin_go(self):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = os.path.join(tmp, "a.json"), os.path.join(tmp, "b.json")
            for path, d in ((a, self.dump()), (b, self.dump(restored=True))):
                with open(path, "w") as f:
                    json.dump(d, f)
            r = subprocess.run([sys.executable, "-I", JUDGE, a, b], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("ZFSBootMenu: a clone boot environment comes back as a plain dataset", r.stdout)


class ZfsBootMenuBoot(unittest.TestCase):
    """judge.py zbm-boot over one boot of a ZFSBootMenu BE (ht1.sh's
    zbm_judge_boot, docs/design/zfsbootmenu.md Z7): ZBM's passphrase prompt
    before it boots the BE, then the BE's initramfs's own load-key once,
    nothing typed, no retry, and the key loaded from the file in that
    initramfs.  The consoles are z7b's (void-zbm-enc) and z7a's (void-zbm),
    cut down."""

    DS, K = "zroot/ROOT/void-6.18", "6.18.63_1"
    KEY = "key zroot file:///etc/zfs/zroot.key available initramfs:yes"

    def console(self, enc=True, initrd=None):
        """The serial console of a menu boot of void-6.18; INITRD replaces
        what follows ZBM's line booting it."""
        zbm = ("\x1b[2J\x1b[01;01HBdsDxe: starting Boot0008 \"ZFSBootMenu\" from HD(1,GPT,5650DFA9,0x800,0x100000)/\\EFI\\ZBM\\VMLINUZ.EFI\r\n"
               "\x1b%G\x1b[?25l\x1b[10;32H\x1b[0;32m[RETURN]\x1b[0m boot now \x1b[13;23HBooting \x1b[0;36mzroot/ROOT/void\x1b[0m in \x1b[1;33m5\x1b[0m seconds\r\n")
        if enc:
            zbm += "[console-keys.py: sent '\\x1b', the rest once the menu is drawn]\nEnter passphrase for 'zroot': \r\n[console-keys.py: passphrase typed]\n"
        zbm += "[console-keys.py: typed '\\x1b|||||||\\x1b[B||\\r']\n\x1b[H\x1b[J\r\nBooting \x1b[1;33m/boot/vmlinuz-6.18.63_1\x1b[0m for \x1b[0;36mzroot/ROOT/void-6.18\x1b[0m ...\r\n\r\n"
        if initrd is None:
            initrd = "Encrypted ZFS password for zroot:  [1/5]:" if enc else ""
        return zbm + initrd + "- runit: $Id: c66c1e3b $: booting.\r\n=> Scanning for and importing ZFS pools...\r\n"

    def run_judge(self, con, state, prompts=1, ds=DS, kver=K):
        with tempfile.TemporaryDirectory() as tmp:
            log, st = os.path.join(tmp, "serial.log"), os.path.join(tmp, "state.txt")
            with open(log, "w") as f:
                f.write(con)
            with open(st, "w") as f:
                f.write(f"bko-be void-6.18\nuname {kver}\nroot {ds}\ncmdline root=zfs:{ds}\n{state}\n")
            r = subprocess.run([sys.executable, "-I", JUDGE, "zbm-boot", st, log, ds, kver, str(prompts)], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_zbm_boot_passes(self):
        rc, out = self.run_judge(self.console(), self.KEY)
        self.assertEqual(rc, 0, out)
        self.assertIn("0 differences; 1 ZFSBootMenu passphrase prompt(s); the initramfs's load-key once (zroot [1/5]), no retry; "
                      "zroot's key available from file:///etc/zfs/zroot.key, in initramfs-6.18.63_1.img", out)
        rc, out = self.run_judge(self.console(enc=False), "key -", prompts=0)
        self.assertEqual(rc, 0, out)
        self.assertIn("0 differences; 0 ZFSBootMenu passphrase prompt(s)", out)

    def test_zbm_boot_second_prompt(self):
        cases = [
            ("Encrypted ZFS password for zroot:  [1/5]:Key load error: Failed to open key material file: No such file or directory\r\n"
             "Encrypted ZFS password for zroot:  [2/5]:", "asked 2 time(s) (for zroot [1/5], for zroot [2/5]), not once at [1/5]"),
            ("Encrypted ZFS password for zroot:  [1/5]:Enter passphrase for 'zroot': ", "a passphrase prompt in the BE's initramfs: \"Enter passphrase for 'zroot':"),
            ("Encrypted ZFS password for zroot:  [1/5]:\n[console-keys.py: passphrase typed]\n", "console-keys.py typed after ZFSBootMenu booted the BE"),
            ("", "the BE's initramfs never ran its load-key"),
        ]
        for initrd, want in cases:
            rc, out = self.run_judge(self.console(initrd=initrd), self.KEY)
            self.assertEqual(rc, 1, f"{initrd!r}: {out}")
            self.assertIn(want, out, initrd)

    def test_zbm_boot_key_state(self):
        for state in ("key zroot file:///etc/zfs/zroot.key available initramfs:no", "key zroot file:///etc/zfs/zroot.key unavailable initramfs:yes",
                      "key zroot prompt available initramfs:no", "key -", ""):
            rc, out = self.run_judge(self.console(), state)
            self.assertEqual(rc, 1, f"{state!r}: {out}")
            self.assertIn("DIFF key " if state else "DIFF no key line", out, state)
        rc, out = self.run_judge(self.console(enc=False), self.KEY, prompts=0)
        self.assertEqual(rc, 1, out)
        self.assertIn("on a pool ZFSBootMenu never asked for", out)

    def test_zbm_boot_counts_and_lines(self):
        rc, out = self.run_judge(self.console(enc=False), "key -", prompts=1)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF 0 of ZFSBootMenu's passphrase prompts before it booted the BE, not 1", out)
        rc, out = self.run_judge(self.console(), "key -", prompts=0)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF the BE's initramfs asked for a ZFS password on a pool without one", out)
        # void's line is not void-6.18's (a BE's name the prefix of another's).
        rc, out = self.run_judge(self.console(), self.KEY, ds="zroot/ROOT/void")
        self.assertEqual(rc, 1, out)
        self.assertIn('DIFF no "Booting /boot/vmlinuz-6.18.63_1 for zroot/ROOT/void" on the console', out)


class Qubes(unittest.TestCase):
    """Qubes OS (docs/design/qubes.md, Q7): judge.py qubes holds a thin
    snapshot's origin and new LV UUID, activation skip, a pool's sharing
    and growth within 5 % and each raw volume's checksum; judge.py qubes-check the
    restored boot's bko-qubes-check lines; main lets a pool with snapshots
    renumber its thin devices.  The field names are bko-holt Q2-Q4's."""

    @staticmethod
    def layout(ids="s", origin="vm-work-private-2-back", used=12 * GIB, skip=False, dev=3, tid=40):
        def thin(name, did, origin=None, flags=()):
            seg = {"start_extent": 0, "extent_count": 512, "type": "thin", "thin_pool": "vm-pool", "transaction_id": tid, "device_id": did}
            if origin:
                seg["origin"] = origin
            return {"name": name, "id": f"{ids}{name}", "flags": list(flags), "creation_host": "dom0" if ids == "s" else "rescuer",
                    "segments": [seg], "mapped_bytes": 6 * GIB if ids == "s" else 6 * GIB - 100 * MIB}
        lvs = [
            {"name": "vm-pool", "id": f"{ids}pool", "flags": [], "data_used_bytes": used, "metadata_used_bytes": 9 * MIB,
             "segments": [{"start_extent": 0, "extent_count": 8826, "type": "thin-pool", "metadata": "vm-pool_tmeta", "pool": "vm-pool_tdata",
                           "transaction_id": tid, "chunk_size": 128}]},
            thin("vm-work-private", dev, origin=origin),
            thin("vm-work-private-2-back", 2, origin="vm-work-private-1-back", flags=("ACTIVATION_SKIP",) if skip else ()),
            thin("vm-work-private-1-back", 1),
        ]
        lvm = {"volume_groups": [{"name": "qubes_dom0", "id": "vg1", "physical_volumes": [{"name": "pv0", "id": "pv1"}], "logical_volumes": lvs}]}
        dms = [{"name": "dm-5", "dm": {"dm_name": "qubes_dom0-vm--work--private", "lv_uuid": f"{ids}vm-work-private", "dm_uuid": f"LVM-vg1{ids}vm-work-private"},
                "raw_volume": {"image": "/.bko-holt/raw/qubes_dom0/vm-work-private.img", "why": "qubes.xml", "qube": "work", "volume": "private"}}]
        d = dump([disk("vda", 64 * GIB, [])], lvm=lvm, dm_devices=dms,
                 qubes={"pools": ["vm-pool"], "volumes": ["vm-work-private"]})
        d["boot"] = {"xen": {"version": "4.19.5", "hypervisor": "/boot/xen-4.19.5.gz", "cmdline_xen_default": "console=com1"}}
        return d

    def run_judge(self, *args, src=None, dst=None, sraw="qubes_dom0/vm-work-private aa\n", draw="qubes_dom0/vm-work-private aa\n"):
        with tempfile.TemporaryDirectory() as tmp:
            paths = []
            for name, v in (("src.json", src), ("dst.json", dst)):
                if v is not None:
                    paths.append(os.path.join(tmp, name))
                    with open(paths[-1], "w") as f:
                        json.dump(v, f)
            raws = []
            if args and args[0] == "qubes":
                for name, v in (("src-raw.txt", sraw), ("dst-raw.txt", draw)):
                    raws.append(os.path.join(tmp, name))
                    with open(raws[-1], "w") as f:
                        f.write(v)
            r = subprocess.run([sys.executable, "-I", JUDGE, *args, *paths, *raws], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_main_lets_a_snapshot_pool_renumber(self):
        rc, out = self.run_judge(src=self.layout(), dst=self.layout(ids="d", used=12 * GIB + 50 * MIB, dev=7, tid=4))
        self.assertEqual(rc, 0, out)
        self.assertIn("a thin LV's device id in a pool with snapshots", out)
        self.assertIn("a thin pool's used data and metadata (judge.py qubes holds its sharing and its growth within 5 %)", out)
        self.assertIn("a thin LV's mapped blocks: a zero run the source had provisioned stays unprovisioned", out)
        self.assertNotIn("holds a filesystem the backup reads", out)

    @classmethod
    def with_root_pool(cls, ids="s", backed=True, **kw):
        """layout plus Qubes's root-pool: a second thin pool, no snapshots,
        its thin LV root holding dom0's ext4 /, a backup source if BACKED."""
        d = cls.layout(ids=ids, **kw)
        src = ids == "s"
        d["storage"]["lvm"]["volume_groups"][0]["logical_volumes"] += [
            {"name": "root-pool", "id": f"{ids}rootpool", "flags": [], "creation_host": "dom0" if src else "rescuer",
             "data_used_bytes": 7 * GIB if src else 6 * GIB + 900 * MIB, "metadata_used_bytes": 4 * MIB if src else 3 * MIB,
             "segments": [{"start_extent": 0, "extent_count": 5120, "type": "thin-pool", "metadata": "root-pool_tmeta", "pool": "root-pool_tdata",
                           "transaction_id": 1, "chunk_size": 128}]},
            {"name": "root", "id": f"{ids}root", "flags": [], "creation_host": "dom0" if src else "rescuer",
             "mapped_bytes": 7 * GIB if src else 6 * GIB + 880 * MIB,
             "segments": [{"start_extent": 0, "extent_count": 5120, "type": "thin", "thin_pool": "root-pool", "transaction_id": 1, "device_id": 1}]},
        ]
        d["storage"]["dm_devices"].append({"name": "dm-1", "dm": {"dm_name": "qubes_dom0-root", "vg": "qubes_dom0", "lv": "root",
                                                                  "lv_uuid": f"{ids}root", "dm_uuid": f"LVM-vg1{ids}root"},
                                           "content": {"type": "ext4", "usage": "filesystem", "uuid": "5f0c0e3a-1d2b-4c3d-9e4f-0a1b2c3d4e5f"}})
        if backed:
            d["storage"]["backup_sources"] = [{"path": "/", "device": "dm-1", "fstype": "ext4"}]
        return d

    def test_main_root_pool_of_a_filesystem(self):
        """root-pool (no snapshots) holds dom0's backed-up ext4: its counters
        take the filesystem excuse; vm-pool keeps the Qubes one."""
        rc, out = self.run_judge(src=self.with_root_pool(), dst=self.with_root_pool(ids="d", used=12 * GIB + 50 * MIB, dev=7, tid=4))
        self.assertEqual(rc, 0, out)
        self.assertIn("a thin LV's mapped blocks, where it holds a filesystem the backup reads", out)
        self.assertIn("a thin pool's used data and metadata, where its every thin LV holds a filesystem the backup reads", out)
        self.assertIn("a thin pool's used data and metadata (judge.py qubes holds its sharing and its growth within 5 %)", out)
        self.assertIn("a thin LV's mapped blocks: a zero run the source had provisioned stays unprovisioned", out)
        fs_lines = [l for l in out.splitlines() if "holds a filesystem the backup reads" in l]
        self.assertEqual(len(fs_lines), 2, out)
        self.assertTrue(all("logical_volumes.0." in l or "logical_volumes.1." in l for l in fs_lines), out)    # root, root-pool

    def test_main_root_pool_not_backed_up(self):
        rc, out = self.run_judge(src=self.with_root_pool(backed=False), dst=self.with_root_pool(ids="d", backed=False))
        self.assertEqual(rc, 1, out)
        self.assertNotIn("holds a filesystem the backup reads", out)
        self.assertEqual(out.count("DIFF "), 3, out)
        self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.0.mapped_bytes:", out)

    def test_main_still_holds_origins(self):
        rc, out = self.run_judge(src=self.layout(), dst=self.layout(ids="d", origin="vm-work-private-1-back"))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.lvm.volume_groups.0.logical_volumes.1.segments.0.origin", out)

    def test_qubes_passes(self):
        rc, out = self.run_judge("qubes", src=self.layout(), dst=self.layout(ids="d", used=12 * GIB + 50 * MIB, dev=7))
        self.assertEqual(rc, 0, out)
        self.assertIn("2 thin snapshots made anew", out)
        self.assertIn("pool qubes_dom0/vm-pool sharing 1.50 -> 1.47", out)
        self.assertIn("1 raw volumes' checksums as the source's", out)

    def test_qubes_diffs(self):
        cases = (
            (dict(dst=self.layout(ids="d", origin="vm-work-private-1-back")), "origin"),
            (dict(dst=self.layout(ids="s")), "the source's LV UUID"),
            (dict(dst=self.layout(ids="d", used=14 * GIB)), "data_used_bytes 12884901888 -> 15032385536, grown more than 5 %"),
            (dict(dst=self.layout(ids="d", used=14 * GIB)), "sharing (its thin LVs' mapped bytes over its used data) 1.50 -> 1.26, down more than 5 %"),
            (dict(dst=self.layout(ids="d", skip=True)), "activation skip"),
            (dict(dst=self.layout(ids="d"), draw="qubes_dom0/vm-work-private bb\n"), "raw volume qubes_dom0/vm-work-private"),
        )
        for kw, want in cases:
            rc, out = self.run_judge("qubes", src=self.layout(), **kw)
            self.assertEqual(rc, 1, out)
            self.assertIn(want, out)

    def test_qubes_without_q2_fields(self):
        src = self.layout()
        del src["storage"]["lvm"]["volume_groups"][0]["logical_volumes"][0]["data_used_bytes"]
        del src["boot"]["xen"]
        rc, out = self.run_judge("qubes", src=src, dst=self.layout(ids="d"))
        self.assertEqual(rc, 1, out)
        self.assertIn("no data_used_bytes in the source dump", out)
        self.assertIn("no boot.xen in the source's dump", out)

    CHECK = """BKO-QUBES-CHECK BEGIN 2026-11-14T20:29:30Z boot x
BKO-QUBES-CHECK qubesd PASS answered after 0 s
BKO-QUBES-CHECK start-work PASS 13 s
BKO-QUBES-CHECK run-work PASS hostname=work seed=23b32456e48391da
BKO-QUBES-INFO lv vm-work-private|vm-pool|vm-work-private-1794688234-back|Vwi-a-tz--|2.00g
BKO-QUBES-CHECK lvm PASS thin=26 with-origin=14 work-private-chain=3
BKO-QUBES-CHECK DONE PASS
"""

    def check(self, dst):
        with tempfile.TemporaryDirectory() as tmp:
            a, b = os.path.join(tmp, "s.log"), os.path.join(tmp, "d.log")
            for path, v in ((a, self.CHECK), (b, dst)):
                with open(path, "w") as f:
                    f.write(v)
            r = subprocess.run([sys.executable, "-I", JUDGE, "qubes-check", a, b], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_check_passes_with_other_times(self):
        rc, out = self.check(self.CHECK.replace("13 s", "40 s").replace("1794688234", "1794699999"))
        self.assertEqual(rc, 0, out)
        self.assertIn("lvm thin=26 with-origin=14 work-private-chain=3", out)

    def test_check_diffs(self):
        for dst, want in ((self.CHECK.replace("seed=23b32456e48391da", "seed=ffff"), "run-work"),
                          (self.CHECK.replace("DONE PASS", "DONE FAIL"), "DONE is FAIL"),
                          (self.CHECK.replace("start-work PASS", "start-work FAIL"), "start-work: FAIL"),
                          (self.CHECK.replace("with-origin=14", "with-origin=0"), "lvm:")):
            rc, out = self.check(dst)
            self.assertEqual(rc, 1, out)
            self.assertIn(want, out)


class QubesPools(unittest.TestCase):
    """judge.py qubes over a Qubes thin pool's figures (qf6b qubes43,
    2026-12-03): the restored pool may hold less data and metadata (a zero
    run the source had provisioned stays unprovisioned) while its snapshots
    share their origins' blocks as before; sharing that fell more than 5 %,
    or data or metadata grown more than 5 %, fails."""

    @staticmethod
    def qubes(data, meta, mapped, ids="s"):
        """A vm-pool of DATA and META used bytes holding an origin and its
        snapshot, each of MAPPED bytes."""
        lvs = [{"name": "vm-pool", "id": f"{ids}pool", "flags": [], "data_used_bytes": data, "metadata_used_bytes": meta,
                "segments": [{"type": "thin-pool", "metadata": "vm-pool_tmeta", "pool": "vm-pool_tdata"}]},
               {"name": "vm-a-private", "id": f"{ids}a", "flags": [], "mapped_bytes": mapped,
                "segments": [{"type": "thin", "thin_pool": "vm-pool"}]},
               {"name": "vm-a-private-1-back", "id": f"{ids}b", "flags": ["ACTIVATION_SKIP"], "mapped_bytes": mapped,
                "segments": [{"type": "thin", "thin_pool": "vm-pool", "origin": "vm-a-private"}]}]
        d = dump([], lvm={"volume_groups": [{"name": "qubes_dom0", "logical_volumes": lvs}]}, dm_devices=[])
        d["storage"]["qubes"] = {"pools": ["vm-pool"]}
        d["boot"] = {"xen": {"version": "4.19.5"}}
        return d

    SRC = (12702515200, 8065024, 15483994112)       # sharing 2.44

    def judge(self, src, dst):
        with tempfile.TemporaryDirectory() as tmp:
            paths = [os.path.join(tmp, n) for n in ("src.json", "dst.json", "src-raw.txt", "dst-raw.txt")]
            for path, d in zip(paths, (src, dst)):
                with open(path, "w") as f:
                    json.dump(d, f)
            for path in paths[2:]:
                with open(path, "w") as f:
                    f.write("qubes_dom0/vm-a-volatile " + "ab" * 32 + "\n")
            r = subprocess.run([sys.executable, "-I", JUDGE, "qubes", *paths], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_qf6b_less_used_sharing_kept(self):
        rc, out = self.judge(self.qubes(*self.SRC), self.qubes(12086083584, 7585792, 15035662336, ids="d"))
        self.assertEqual(rc, 0, out)
        self.assertIn("pool qubes_dom0/vm-pool data_used_bytes 12702515200 -> 12086083584", out)
        self.assertIn("pool qubes_dom0/vm-pool metadata_used_bytes 8065024 -> 7585792", out)
        self.assertIn("pool qubes_dom0/vm-pool sharing 2.44 -> 2.49", out)

    def test_sharing_lost(self):
        """The snapshot's blocks copied, not shared: the pool's data about
        doubles, and so its sharing halves."""
        rc, out = self.judge(self.qubes(*self.SRC), self.qubes(24172167168, 8065024, 15035662336, ids="d"))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF pool qubes_dom0/vm-pool: data_used_bytes 12702515200 -> 24172167168, grown more than 5 %", out)
        self.assertIn("DIFF pool qubes_dom0/vm-pool: sharing (its thin LVs' mapped bytes over its used data) 2.44 -> 1.24, down more than 5 %", out)

    def test_sharing_down_alone(self):
        """Less data used, but the thin LVs map less still: sharing down 12 %."""
        rc, out = self.judge(self.qubes(*self.SRC), self.qubes(12086083584, 7585792, 12950000000, ids="d"))
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.count("DIFF "), 1, out)
        self.assertIn("sharing (its thin LVs' mapped bytes over its used data) 2.44 -> 2.14", out)

    def test_metadata_grown(self):
        rc, out = self.judge(self.qubes(*self.SRC), self.qubes(12702515200, 8600000, 15483994112, ids="d"))
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.count("DIFF "), 1, out)
        self.assertIn("DIFF pool qubes_dom0/vm-pool: metadata_used_bytes 8065024 -> 8600000, grown more than 5 %", out)

    def test_mapped_bytes_missing(self):
        dst = self.qubes(12086083584, 7585792, 15035662336, ids="d")
        del dst["storage"]["lvm"]["volume_groups"][0]["logical_volumes"][2]["mapped_bytes"]
        rc, out = self.judge(self.qubes(*self.SRC), dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("the restored dump: no mapped_bytes for its thin LV vm-a-private-1-back", out)


class Tinyhat(unittest.TestCase):
    """Tiny Hat (docs/design/tinyhat.md, TH6): judge.py fs's tinyhat stage
    and --tinyhat-booted / --tinyhat-grow, and the dump form's XFS ATTR bit
    and Tiny Hat's grow (cell c) and fit (cell d)."""

    R = "persist/root-1795643898"
    SRC = {"run": meta("dir"), "run/tinyhat": meta("dir"), "run/tinyhat/boot": meta("dir"),
           "run/tinyhat/boot/tinyhat": meta("dir"), "run/tinyhat/boot/tinyhat/root.sfs": meta("file"),
           "run/tinyhat/boot/boot": meta("dir"), "run/tinyhat/boot/boot/vmlinuz": meta("file"),
           "run/tinyhat/boot/boot/grub": meta("dir"), "run/tinyhat/boot/boot/grub/grub.cfg": meta("file"),
           "run/tinyhat/esp": meta("dir"), "run/tinyhat/esp/EFI": meta("dir"), "run/tinyhat/esp/EFI/BOOT": meta("dir"),
           "run/tinyhat/esp/EFI/BOOT/BOOTX64.EFI": meta("file"), "run/tinyhat/esp/tinyhat": meta("dir"),
           "run/tinyhat/esp/tinyhat/grubenv": meta("file"), "persist": meta("dir"), "persist/state": meta("dir"),
           R: meta("dir"), f"{R}/upper": meta("dir"), f"{R}/upper/etc": meta("dir"), f"{R}/upper/etc/bko-mark": meta("file"),
           f"{R}/upper/var": meta("dir"), f"{R}/upper/var/lib": meta("dir"), f"{R}/upper/var/lib/systemd": meta("dir"),
           f"{R}/upper/var/lib/systemd/random-seed": meta("file"), f"{R}/work": meta("dir"), f"{R}/work/work": meta("dir"),
           "persist/dropbear": meta("dir"), "persist/dropbear/dropbear_ed25519_host_key": meta("file")}

    def fs(self, before, after, *args):
        return FsReformat.judge(self, before, after, *args)

    judge = Fit.judge

    def restored(self):
        a = copy.deepcopy(self.SRC)
        a["persist/state/bko-holt"] = meta("dir")
        a["persist/state/bko-holt/load.log"] = meta("file")
        a["persist/state"]["mtime"] = 2
        return a

    def test_restore_holds_all_but_loads_log(self):
        rc, out = self.fs(self.SRC, self.restored())
        self.assertEqual(rc, 0, out)
        self.assertIn("Tiny Hat: no boot-stage excuse but load's log", out)
        a = self.restored()
        a["run/tinyhat/boot/boot/grub/grub.cfg"].update(sha256="cd")
        a[f"{self.R}/upper/var/lib/systemd/random-seed"].update(sha256="cd")
        rc, out = self.fs(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 2:", out)

    def test_booted_churn_and_the_host_key(self):
        a = self.restored()
        a["run/tinyhat/esp/tinyhat/grubenv"].update(sha256="cd")
        a[f"{self.R}/upper/var/lib/systemd/random-seed"].update(sha256="cd", mtime=3)
        a[f"{self.R}/upper/var"]["mtime"] = 3
        a[f"{self.R}/work/work/#5"] = meta("chardev", rdev=[0, 0])
        rc, out = self.fs(self.SRC, a)
        self.assertEqual(rc, 1, out)
        rc, out = self.fs(self.SRC, a, "--tinyhat-booted")
        self.assertEqual(rc, 0, out)
        a["persist/dropbear/dropbear_ed25519_host_key"].update(sha256="cd")
        rc, out = self.fs(self.SRC, a, "--tinyhat-booted")
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF content: 1: persist/dropbear/dropbear_ed25519_host_key", out)

    def test_grow_churn_only_with_its_flag(self):
        a = self.restored()
        a[f"{self.R}/upper/etc/bko-mark"]["atime"] = 9
        a[f"{self.R}/upper/var/lib/tinyhat"] = meta("dir")
        rc, out = self.fs(self.SRC, a, "--tinyhat-booted")
        self.assertEqual(rc, 1, out)
        rc, out = self.fs(self.SRC, a, "--tinyhat-booted", "--tinyhat-grow")
        self.assertEqual(rc, 0, out)

    def test_whiteout_hard_links_and_required_files(self):
        b = copy.deepcopy(self.SRC)
        b[f"{self.R}/upper/etc/gone"] = meta("chardev", rdev=[0, 0], links=[f"{self.R}/work/work/#c"])
        a = self.restored()
        a[f"{self.R}/upper/etc/gone"] = meta("chardev", rdev=[0, 0])
        rc, out = self.fs(b, a)
        self.assertEqual(rc, 0, out)
        self.assertIn("the archivers relink regular files only", out)
        src = {p: m for p, m in self.SRC.items() if p != "run/tinyhat/esp/tinyhat/grubenv"}
        rc, out = self.fs(src, copy.deepcopy(src))
        self.assertEqual(rc, 1, out)
        self.assertIn("not in the source's record (Tiny Hat's", out)
        rc, out = self.fs({"etc": meta("dir")}, {"etc": meta("dir")}, "--tinyhat-booted")
        self.assertNotEqual(rc, 0, out)

    def fs_arch(self, before, after, arch, *args):
        """judge.py fs with --tinyhat-dump of a dump whose arch.cfg says ARCH (None: no arch_cfg)."""
        with tempfile.TemporaryDirectory() as tmp:
            p = os.path.join(tmp, "src.json")
            th = {"live": arch != "i686", "boot": {"arch_cfg": {"present": True, "arch": arch}} if arch else {}}
            with open(p, "w") as f:
                json.dump({"boot": {"tinyhat": th}}, f)
            return self.fs(before, after, *args, "--tinyhat-dump", p)

    def test_loader_by_the_dumps_arch(self):
        """TH9: the 32-bit image's ESP has BOOTIA32.EFI and no BOOTX64.EFI;
        the source's dump (--tinyhat-dump) says which loader must be there."""
        ia32 = "run/tinyhat/esp/EFI/BOOT/BOOTIA32.EFI"
        src32 = {p: m for p, m in self.SRC.items() if p != "run/tinyhat/esp/EFI/BOOT/BOOTX64.EFI"}
        src32[ia32] = meta("file")
        dst32 = copy.deepcopy(src32)
        dst32.update({p: m for p, m in self.restored().items() if p.startswith("persist/state")})
        rc, out = self.fs_arch(src32, dst32, "i686")
        self.assertEqual(rc, 0, out)
        # Without the dump (or an x86_64 one) BOOTX64.EFI is wanted, as before TH9.
        for rc, out in (self.fs(src32, dst32), self.fs_arch(src32, dst32, "x86_64")):
            self.assertEqual(rc, 1, out)
            self.assertIn("run/tinyhat/esp/EFI/BOOT/BOOTX64.EFI", out)
        rc, out = self.fs_arch(src32, dst32, None)
        self.assertEqual(rc, 1, out)
        # The 64-bit image's record held to the i686 loader lacks BOOTIA32.EFI.
        rc, out = self.fs_arch(self.SRC, self.restored(), "i686")
        self.assertEqual(rc, 1, out)
        self.assertIn(ia32, out)
        rc, out = self.fs_arch(self.SRC, self.restored(), "x86_64")
        self.assertEqual(rc, 0, out)
        # An architecture judge.py has no loader for is a difference, not a pass.
        rc, out = self.fs_arch(src32, dst32, "aarch64")
        self.assertEqual(rc, 1, out)
        self.assertIn("a loader for arch.cfg's aarch64", out)
        # The booted form takes the dump too.
        b = copy.deepcopy(dst32)
        b["run/tinyhat/esp/tinyhat/grubenv"].update(sha256="cd")
        rc, out = self.fs_arch(src32, b, "i686", "--tinyhat-booted")
        self.assertEqual(rc, 0, out)

    @staticmethod
    def dump(p3=7821328384, disk=8589934592, flags=("nlink", "align"), links=True):
        p3l = ["/dev/disk/by-partuuid/7417a700-03", "/dev/disk/by-uuid/8ebe"] if links else ["/dev/disk/by-uuid/8ebe"]
        parts = [{"name": "vda1", "number": 1, "start_bytes": 1048576, "size_bytes": 16777216, "sectors": 32768,
                  "links": [], "content": {"type": "vfat"}},
                 {"name": "vda2", "number": 2, "start_bytes": 17825792, "size_bytes": 750780416, "sectors": 1466368,
                  "links": [], "content": {"type": "xfs", "version_flags": list(flags)}},
                 {"name": "vda3", "number": 3, "start_bytes": 768606208, "size_bytes": p3, "sectors": p3 // 512,
                  "links": p3l, "content": {"type": "xfs", "version_flags": ["attr", "nlink"]}}]
        return {"storage": {"disks": [{"name": "vda", "size_bytes": disk, "logical_sector_size": 512, "partitions": parts}]},
                "boot": {"tinyhat": {"live": True, "partitions": [
                    {"role": r, "device": p["name"], "size_bytes": p["size_bytes"]} for r, p in zip(("esp", "boot", "data"), parts)],
                    "data": {"size_bytes": p3 - 16777216}}}}

    def test_attr_bit_alone(self):
        src = self.dump()
        out = Fit.good(self, src, self.dump(flags=("attr", "nlink", "align")))
        self.assertIn("XFS's ATTR feature bit set on the restored storage.disks.0.partitions.1.content", out)
        out = Fit.bad(self, src, self.dump(flags=("attr", "nlink")))
        self.assertIn("version_flags", out)

    def test_grow_by_tiny_hat(self):
        g = 4 << 30
        src = self.dump()
        dst = self.dump(p3=7821328384 + g, disk=8589934592 + g, links=False)
        out = Fit.good(self, src, dst, "--grow", str(g))
        self.assertNotIn("DIFF", out)
        Fit.bad(self, src, self.dump(p3=7821328384 + g - (1 << 20), disk=8589934592 + g, links=False), "--grow", str(g))
        Fit.bad(self, src, dst, "--grow", str(1 << 30))

class AdjtimeMadeAtShutdown(unittest.TestCase):
    """slackware15: the source's live dump has no /etc/adjtime; its shutdown makes it."""

    judge, good, bad = Fit.judge, Fit.good, Fit.bad

    @staticmethod
    def dump(rtc_from, rtc="utc"):
        return {"time": {"zone": "UTC", "rtc": rtc, "rtc_from": rtc_from}}

    def test_made_at_shutdown(self):
        out = self.good(self.dump("default"), self.dump("/etc/adjtime"))
        self.assertIn("1 ignored", out)

    def test_nothing_else(self):
        self.bad(self.dump("/etc/adjtime"), self.dump("default"))
        self.bad(self.dump("default"), self.dump("/etc/rc.conf"))
        out = self.bad(self.dump("default"), self.dump("/etc/adjtime", "local"))
        self.assertIn("time.rtc_from", out)


class FallbackFirstBoot(unittest.TestCase):
    """MicroOS since its 2026-12-06 image: shim's fallback is on the ESP."""

    judge, good, bad = Fit.judge, Fit.good, Fit.bad

    DISK = {"number": "0001", "load_option_hex": "01aa", "description": "UEFI Misc Device",
            "device_path": ["PciRoot(0x0)/Pci(0x3,0x0)"], "file": None}
    ENTRY = {"number": "0006", "load_option_hex": "01bb", "description": "opensuse-secureboot",
             "device_path": ["HD(2,GPT,b41f,0x1800,0xa000)/File(\\EFI\\opensuse\\shim.efi)"], "file": "\\EFI\\opensuse\\shim.efi"}

    def dump(self, current, evidence, order=("0006", "0001"), esp="EFI/BOOT/fallback.efi", entry=None):
        return {"boot": {"efi": {"boot_current": current, "boot_order": list(order), "entries": [self.DISK, entry or self.ENTRY]},
                         "loader": {"name": "grub", "evidence": [evidence]},
                         "esps": [{"mounted_at": "/boot/efi", "contents": {"files": [{"path": esp, "size": 1}]}}]}}

    def src(self, **kw):
        return self.dump("0006", "firmware booted shim.efi", **kw)

    def dst(self, **kw):
        return self.dump("0001", "an ESP holds grubx64.efi", **kw)

    def test_first_boot_by_the_removable_path(self):
        out = self.good(self.src(), self.dst())
        self.assertIn("went by the removable path", out)
        self.assertNotIn("DIFF", out)
        self.good(self.src(esp="EFI/BOOT/fbx64.efi"), self.dst(esp="EFI/BOOT/fbx64.efi"))

    def test_otherwise_compared(self):
        # No shim fallback on the ESP; the entry not first; another entry in its place.
        cases = [(self.src(esp="EFI/BOOT/grub.efi"), self.dst(esp="EFI/BOOT/grub.efi")),
                 (self.src(), self.dst(order=("0001", "0006"))),
                 (self.src(), self.dst(entry=dict(self.ENTRY, load_option_hex="01cc")))]
        for src, dst in cases:
            self.assertIn("boot_current", self.bad(src, dst))
        # The other way round: the source by the removable path, the restored disk not.
        self.assertIn("boot_current", self.bad(self.dst(), self.src()))



class GrubEfiBootNext(unittest.TestCase):
    """GRUB 2.16's 31_efi_bootnext: a menu entry for each NVRAM boot entry
    grub-mkconfig found where it ran (holt:gentoo-systemd, t2h-20261209T1130-42b0
    on chopin: the restored grub.cfg, made in load's boot stage, had the
    rescue VM's three disks and its "Ubuntu" entry)."""

    judge, good, bad = Fit.judge, Fit.good, Fit.bad

    GENTOO = ["Gentoo GNU/Linux",
              "Advanced options for Gentoo GNU/Linux>Gentoo GNU/Linux, with Linux 6.18.65-gentoo-dist-bin",
              "Advanced options for Gentoo GNU/Linux>Gentoo GNU/Linux, with Linux 6.18.65-gentoo-dist-bin (recovery mode)",
              "Advanced options for Gentoo GNU/Linux>Gentoo GNU/Linux, with Linux 6.18.63-gentoo-dist-bin",
              "Advanced options for Gentoo GNU/Linux>Gentoo GNU/Linux, with Linux 6.18.63-gentoo-dist-bin (recovery mode)",
              "UEFI Firmware Settings"]
    NET = ["UEFI PXEv4 (MAC:525400123456)", "UEFI PXEv6 (MAC:525400123456)", "UEFI HTTPv4 (MAC:525400123456)", "UEFI HTTPv6 (MAC:525400123456)"]
    SRC = ["UiApp", "UEFI Misc Device", *NET, "EFI Internal Shell"]
    DST = ["UiApp", "UEFI Misc Device", "UEFI Misc Device 2", "UEFI Misc Device 3", *NET, "Ubuntu"]

    def dump(self, nvram, gentoo=None):
        entries = list(gentoo or self.GENTOO) + [f"{n} (EFI BootNext)" for n in nvram]
        return {"boot": {"grub": {"grub_cfg": {"entries": entries, "search_uuids": ["E0FD-012C"],
                                               "default_linux": "/kernel-6.18.65-gentoo-dist-bin root=/dev/mapper/vg0-root ro"}}}}

    def test_rescue_session_nvram(self):
        out = self.good(self.dump(self.SRC), self.dump(self.DST))
        self.assertNotIn("DIFF", out)
        self.assertIn("EFI BootNext", out)
        self.assertIn("7 on the source, 9 restored", out)

    def test_grub_entries_still_compared(self):
        older = [e.replace("6.18.63", "6.18.62") for e in self.GENTOO]
        self.assertIn("DIFF boot.grub.grub_cfg.entries.3", self.bad(self.dump(self.SRC), self.dump(self.DST, older)))
        self.assertIn("DIFF boot.grub.grub_cfg.entries.", self.bad(self.dump(self.SRC), self.dump(self.DST, self.GENTOO[:-1])))
        # Within a submenu, or not at the end of the title: not 31_efi_bootnext's.
        for odd in ("Advanced options for Gentoo GNU/Linux>Rescue (EFI BootNext)", "Gentoo (EFI BootNext) old"):
            self.assertIn("DIFF boot.grub.grub_cfg.entries.", self.bad(self.dump(self.SRC), self.dump(self.SRC, self.GENTOO + [odd])))


class GentooBlsInitrd(unittest.TestCase):
    """The size of an initrd load remade on the ESP, in Gentoo's bls layout
    (gentoo-sdboot, 2026-12-26 on czerny: 20438758 bytes, 20504145 restored):
    accepted only for an entry load remakes, with everything else the same."""

    judge, good, bad = Fit.judge, Fit.good, Fit.bad

    ID, OTHER = "5df5542acaad47549c22d71aecdfab7b", "0123456789abcdef0123456789abcdef"
    FIELD = "boot.gentoo.bls.kernels.0.initrd_bytes"

    def kernel(self, version="6.18.68-gentoo-dist-bin", token=ID, size=20438758):
        return {"entry": f"{token}-{version}.conf", "version": version, "token": token, "linux": f"/{token}/{version}/linux",
                "initrd": f"/{token}/{version}/initrd", "initrd_bytes": size, "modules_installed": True}

    def dump(self, *kernels):
        return {"boot": {"loader": {"name": "systemd-boot"},
                         "initramfs": {"generator": "dracut", "installkernel": {"layout": "bls", "initrd_generator": "dracut"}},
                         "gentoo": {"bls": {"esp": "/efi", "machine_id": self.ID, "entry_token": None,
                                            "kernels": list(kernels) or [self.kernel()]}}}}

    def pair(self, change=lambda d: None, size=20504145):
        """A source and its restore, CHANGEd alike; the first initrd SIZE bytes on the restored one."""
        src = self.dump()
        change(src)
        dst = copy.deepcopy(src)
        self.entry(dst)["initrd_bytes"] = size
        return src, dst

    @staticmethod
    def bls(d):
        return d["boot"]["gentoo"]["bls"]

    def entry(self, d, n=0):
        return self.bls(d)["kernels"][n]

    def refused(self, src, dst):
        self.assertIn(f"DIFF {self.FIELD}: ", self.bad(src, dst))

    def test_remade_initrd(self):
        out = self.good(*self.pair())
        self.assertNotIn("DIFF", out)
        self.assertRegex(out, r"ignored \(Gentoo's bls layout: [^\n]*\): 1: " + re.escape(self.FIELD) + r"\n")
        self.assertIn("0 differences, 1 ignored", out)

    def test_entry_token(self):
        def named(d):
            self.bls(d)["entry_token"] = "gentoo"
            self.entry(d)["token"] = "gentoo"
        self.good(*self.pair(named))
        # The machine ID's directory isn't the machine's once there is an entry token.
        self.refused(*self.pair(lambda d: self.bls(d).update(entry_token="gentoo")))

    def test_no_size(self):
        for size in (None, 0, -1, True, "20504145"):
            with self.subTest(size=size):
                src, dst = self.pair(size=size)
                self.refused(src, dst)
                self.refused(dst, src)
        src, dst = self.pair()
        del self.entry(dst)["initrd_bytes"]
        self.refused(src, dst)
        self.refused(dst, src)

    def test_far_smaller(self):
        self.good(*self.pair(size=20438758 * 3 // 4 + 1))
        self.refused(*self.pair(size=20438758 * 3 // 4 - 1))

    def test_not_remade(self):
        """What load leaves as it was: on both sides, and on either alone."""
        def set_in(*path, value):
            def f(d):
                for p in path[:-1]:
                    d = d[p]
                d[path[-1]] = value
            return f
        k = ("boot", "gentoo", "bls", "kernels", 0)
        for name, change in {
                "another system's token": set_in(*k, "token", value=self.OTHER),
                "no machine ID": set_in("boot", "gentoo", "bls", "machine_id", value=None),
                "no modules": set_in(*k, "modules_installed", value=False),
                "no initrd": set_in(*k, "initrd", value=None),
                "layout uki": set_in("boot", "initramfs", "installkernel", "layout", value="uki"),
                "no install.conf": set_in("boot", "initramfs", "installkernel", value=None),
                "generator none": set_in("boot", "initramfs", "generator", value="none"),
                "generator ugrd": set_in("boot", "initramfs", "generator", value="ugrd"),
                "GRUB": set_in("boot", "loader", "name", value="grub")}.items():
            with self.subTest(name):
                self.refused(*self.pair(change))
                src, dst = self.pair()
                change(dst)
                self.refused(src, dst)
                src, dst = self.pair()
                change(src)
                self.refused(src, dst)

    def test_another_field_differs(self):
        for f, v in (("version", "6.18.67-gentoo-dist-bin"), ("entry", "other.conf"), ("linux", "/x/y/linux"), ("initrd", "/x/y/initrd")):
            with self.subTest(f):
                src, dst = self.pair()
                self.entry(dst)[f] = v
                out = self.bad(src, dst)
                self.assertIn(f"DIFF boot.gentoo.bls.kernels.0.{f}: ", out)
                self.assertIn(f"DIFF {self.FIELD}: ", out)

    def test_kernels_must_line_up(self):
        old = self.kernel("6.12.122-gentoo-dist-bin", size=19000000)
        new = self.kernel()
        big = self.kernel(size=20504145)
        self.good(self.dump(new, old), self.dump(big, old))
        for name, dst in (("missing", self.dump(big)), ("swapped", self.dump(old, big)), ("one more", self.dump(big, old, old))):
            with self.subTest(name):
                self.refused(self.dump(new, old), dst)
        # The first kernel gone, the second in its place: not a size difference alone.
        self.assertIn("DIFF boot.gentoo.bls.kernels.0.version: ", self.bad(self.dump(new, old), self.dump(old)))

    def test_no_record_on_one_side(self):
        for path in (("boot", "gentoo", "bls"), ("boot", "gentoo")):
            src, dst = self.pair()
            d = dst
            for p in path[:-1]:
                d = d[p]
            d[path[-1]] = None
            self.refused(src, dst)
            self.refused(dst, src)

    def test_only_the_remade_one_of_two(self):
        other = self.kernel(token=self.OTHER)
        src = self.dump(self.kernel(), other)
        dst = self.dump(self.kernel(size=20504145), self.kernel(token=self.OTHER, size=20504145))
        out = self.bad(src, dst)
        self.assertIn("DIFF boot.gentoo.bls.kernels.1.initrd_bytes: ", out)
        self.assertNotIn(f"DIFF {self.FIELD}", out)

    def test_a_uki_is_compared(self):
        """gentoo-uki: no boot.gentoo.bls, only the generic UKI's flag."""
        src = self.dump()
        src["boot"]["initramfs"] = {"generator": "none", "installkernel": {"layout": "uki"}}
        src["boot"]["gentoo"] = {"generic_uki": True}
        dst = copy.deepcopy(src)
        self.good(src, dst)
        dst["boot"]["gentoo"]["generic_uki"] = False
        self.assertIn("DIFF boot.gentoo.generic_uki", self.bad(src, dst))


class MdArrayState(unittest.TestCase):
    """The kernel's md array_state on a live, running array: write-pending is
    active with a superblock write in flight (holt:debian13-stack,
    t2h-20261210T0106-d35f on cinqcent: the source dumped mid-write, the
    restored array clean)."""

    judge, good, bad = Fit.judge, Fit.good, Fit.bad

    def dump(self, *states):
        return {"storage": {"md_arrays": [{"md": {"array_state": s}} for s in states]}}

    def test_running_states_alike(self):
        for s in ("active", "clean", "active-idle", "write-pending"):
            for t in ("active", "clean", "active-idle", "write-pending"):
                self.assertNotIn("DIFF", self.good(self.dump("clean", s), self.dump("clean", t)))

    def test_stopped_or_readonly_still_compared(self):
        for s in ("inactive", "suspended", "readonly", "read-auto", "clear", "broken"):
            self.assertIn("DIFF storage.md_arrays.1.md.array_state", self.bad(self.dump("clean", "clean"), self.dump("clean", s)))
            self.assertIn("DIFF storage.md_arrays.1.md.array_state", self.bad(self.dump("clean", s), self.dump("clean", "write-pending")))


PARROT_UUID = "2794d27a-2003-4fab-a467-8c16062f8a33"
PARROT_SRC = f"""luks /dev/vda2 {PARROT_UUID} 1
slot 0 2005678
slot 1 1998765
opens keyfile 1
opens passphrase 0
initrd initrd.img-7.2.11+parrot7.1-amd64 600 keyfile=yes crypttab=yes
bootattr ---------------C-----m
bootcompression unset
grubefi cryptomount -u {PARROT_UUID}
esp Parrot 
grub-prompts 1
initramfs-prompts 0
nvram Boot0001* Parrot\tHD(1,GPT,6b1e0c2a-1f3d-4e5a-9b8c-7d6e5f4a3b2c,0x1000,0x96000)/\\EFI\\Parrot\\grubx64.efi
"""
# What load makes, as the reviewer read it: the passphrase in slot 1 at the
# source's first slot's iterations, the key file in slot 2 at its own cost.
PARROT_LOAD = (PARROT_SRC.replace("slot 0 2005678\nslot 1 1998765\n", "slot 1 2005678\nslot 2 1500000\n")
               .replace("opens keyfile 1\nopens passphrase 0\n", "opens keyfile 2\nopens passphrase 1\n"))
PARROT_BOOT = os.path.join(HERE, "parrot-boot.sh")


class Parrot(unittest.TestCase):
    """judge.py parrot (docs/design/parrot.md, "bko-holt support"): a Parrot
    OS 7 restore's boot chain record held to the source's.  Load's key slot
    numbers and the key file's slot's cost are KNOWN (printed, passing);
    everything else HoltTest must show is a DIFF when it is wrong.  And
    parrot-boot.sh, ht1.sh's PARROT_BOOT, run on stand-ins for the guest's
    tools, makes the lines the judge reads."""

    def judge(self, src, dst):
        with tempfile.TemporaryDirectory() as t:
            a, b = os.path.join(t, "src.txt"), os.path.join(t, "dst.txt")
            open(a, "w").write(src)
            open(b, "w").write(dst)
            r = subprocess.run([sys.executable, "-I", JUDGE, "parrot", a, b], capture_output=True, text=True)
        self.assertIn(r.returncode, (0, 1), r.stderr)
        return r.returncode, r.stdout

    def bad(self, dst, want, src=PARROT_SRC):
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF " + want, out)
        return out

    def test_the_same(self):
        rc, out = self.judge(PARROT_SRC, PARROT_SRC)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertNotIn("KNOWN", out)
        self.assertIn("0 differences, 0 known; LUKS1 " + PARROT_UUID, out)
        self.assertIn("key slots as the source's (passphrase 0, key file 1)", out)

    def test_loads_slots_are_known_not_silent(self):
        rc, out = self.judge(PARROT_SRC, PARROT_LOAD)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertIn("KNOWN key slot numbers: the source's passphrase in slot 0 and /crypto_keyfile.bin in slot 1, "
                      "the restored disk's in 1 and 2 (load's temporary key took slot 0 and was removed)", out)
        self.assertIn("KNOWN the key file's slot: 1998765 PBKDF2 iterations on the source, 1500000 restored", out)
        self.assertIn("0 differences, 2 known;", out)
        # Other numbers are KNOWN too, flagged as not what load was read to make.
        other = PARROT_LOAD.replace("slot 2 1500000", "slot 3 1500000").replace("opens keyfile 2", "opens keyfile 3")
        rc, out = self.judge(PARROT_SRC, other)
        self.assertEqual(rc, 0, out)
        self.assertIn("the restored disk's in 1 and 3 (not the 1 and 2 load was read to make", out)

    def test_slots(self):
        # A temporary key left: three slots.
        self.bad(PARROT_LOAD.replace("slot 2 1500000\n", "slot 2 1500000\nslot 0 1000\n"),
                 "the restored has 3 enabled key slots (0, 1, 2), not 2")
        # Two slots, but one the key file's and a stray one.
        self.bad(PARROT_LOAD.replace("slot 1 2005678", "slot 0 2005678"),
                 "the restored's enabled slots 0, 2 aren't the passphrase's (1) and the key file's (2): a temporary key left?")
        self.bad(PARROT_LOAD.replace("opens keyfile 2", "opens keyfile none"), "the restored's /crypto_keyfile.bin opens no key slot")
        self.bad(PARROT_LOAD.replace("opens passphrase 1", "opens passphrase none"), "the restored's passphrase opens no key slot")
        # The passphrase's slot at another cost than the source's: GRUB's.
        self.bad(PARROT_LOAD.replace("slot 1 2005678", "slot 1 1000"),
                 "the passphrase's slot: 2005678 PBKDF2 iterations on the source, 1000 restored")

    def test_container(self):
        self.bad(PARROT_LOAD.replace(f"/dev/vda2 {PARROT_UUID} 1", f"/dev/vda2 {PARROT_UUID} 2"), "/'s LUKS container is LUKS2, not LUKS1")
        self.bad(PARROT_LOAD.replace(f"luks /dev/vda2 {PARROT_UUID}", "luks /dev/vda2 0000"), f"/'s LUKS container: 0000, the source's {PARROT_UUID}")
        rc, out = self.judge("grub-prompts 1\n", PARROT_LOAD)
        self.assertEqual(rc, 1)
        self.assertIn("DIFF the source's record has no LUKS container for /", out)

    def test_initrds(self):
        self.bad(PARROT_LOAD.replace(" 600 keyfile=yes", " 644 keyfile=yes"),
                 "initrd.img-7.2.11+parrot7.1-amd64: mode 644, keyfile=yes, crypttab=yes (wanted 600 with crypto_keyfile.bin and etc/crypttab)")
        self.bad(PARROT_LOAD.replace("keyfile=yes", "keyfile=no"), "initrd.img-7.2.11+parrot7.1-amd64: mode 600, keyfile=no")
        self.bad(PARROT_LOAD.replace("crypttab=yes", "crypttab=no"), "initrd.img-7.2.11+parrot7.1-amd64: mode 600, keyfile=yes, crypttab=no")
        self.bad(PARROT_LOAD.replace("initrd.img-7.2.11+parrot7.1-amd64", "initrd.img-7.2.12"),
                 "initrds: initrd.img-7.2.12, the source's initrd.img-7.2.11+parrot7.1-amd64")

    def test_boot_flags_and_property(self):
        # fsmeta's judge lets a btrfs m go: this one holds /boot's.
        self.bad(PARROT_LOAD.replace("---------------C-----m", "---------------C------"),
                 "/boot's flags: ---------------C------, the source's ---------------C-----m")
        self.bad(PARROT_LOAD.replace("bootcompression unset", "bootcompression 'zstd'"),
                 "/boot's btrfs compression property: 'zstd', the source's unset")
        self.bad(PARROT_LOAD.replace("bootcompression unset", "bootcompression unknown"),
                 "/boot's btrfs compression property: unknown, the source's unknown",
                 src=PARROT_SRC.replace("bootcompression unset", "bootcompression unknown"))

    def test_grub_image_and_esp(self):
        out = self.bad(PARROT_LOAD.replace(f"grubefi cryptomount -u {PARROT_UUID}", "grubefi none"),
                       f"the restored's EFI/Parrot/grubx64.efi doesn't embed cryptomount -u {PARROT_UUID} (none)")
        self.assertNotIn("the source's EFI/Parrot", out)
        # GRUB without the dashes is the same volume.
        rc, out = self.judge(PARROT_SRC, PARROT_LOAD.replace(f"-u {PARROT_UUID}", "-u " + PARROT_UUID.replace("-", "")))
        self.assertEqual(rc, 0, out)
        self.bad(PARROT_LOAD.replace("esp Parrot ", "esp BOOT Parrot "), "the ESP's EFI/: BOOT Parrot, the source's Parrot")

    def test_nvram(self):
        self.bad(PARROT_LOAD.replace("Boot0001* Parrot", "Boot0003* UEFI Misc Device"),
                 "the restored didn't boot through NVRAM's Parrot entry for \\EFI\\Parrot\\grubx64.efi: Boot0003* UEFI Misc Device")
        self.bad(PARROT_LOAD.replace("6b1e0c2a", "00000000"), "the restored disk booted through Boot0001* Parrot HD(1,GPT,00000000")
        self.bad(re.sub(r"(?m)^nvram .*\n", "", PARROT_LOAD), "the restored didn't boot through NVRAM's Parrot entry for \\EFI\\Parrot\\grubx64.efi: no record")

    def test_prompts(self):
        self.bad(PARROT_LOAD.replace("grub-prompts 1", "grub-prompts 2"),
                 "the restored's console: GRUB asked 2 times (wanted 1), the initramfs 0 (wanted 0)")
        self.bad(PARROT_LOAD.replace("initramfs-prompts 0", "initramfs-prompts 1"),
                 "the restored's console: GRUB asked 1 times (wanted 1), the initramfs 1 (wanted 0)")

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_parrot_boot_lines(self):
        """parrot-boot.sh on stand-ins (findmnt, cryptsetup, lsinitramfs,
        lsattr), /boot, /run and the key file under a temporary root: the
        source's record, which judges as the source's."""
        with tempfile.TemporaryDirectory() as t:
            b = os.path.join(t, "bin")
            os.makedirs(os.path.join(t, "boot", "efi", "EFI", "Parrot"))
            os.makedirs(os.path.join(t, "run"))
            os.mkdir(b)
            open(os.path.join(t, "crypto_keyfile.bin"), "wb").write(b"K" * 2048)
            initrd = os.path.join(t, "boot", "initrd.img-7.2.11+parrot7.1-amd64")
            open(initrd, "wb").write(b"x")
            os.chmod(initrd, 0o600)
            open(os.path.join(t, "boot", "efi", "EFI", "Parrot", "grubx64.efi"), "wb").write(
                b"\0\0cryptomount -u " + PARROT_UUID.encode() + b"\0set root=\0")
            dump = (f"LUKS header information for /dev/vda2\n\nVersion:       \t1\nCipher name:   \taes\n"
                    f"UUID:          \t{PARROT_UUID}\n\n"
                    "Key Slot 0: ENABLED\n\tIterations:         \t2005678\n\tSalt:               \tab cd\n"
                    "\tKey material offset:\t8\n\tAF stripes:            \t4000\n"
                    "Key Slot 1: ENABLED\n\tIterations:         \t1998765\n\tSalt:               \tef 01\n"
                    "Key Slot 2: DISABLED\nKey Slot 3: DISABLED\n")
            open(os.path.join(t, "dump"), "w").write(dump)
            stubs = {
                "findmnt": f"echo '/dev/mapper/luks-{PARROT_UUID}[/@]'",
                "cryptsetup": f"""case $1 in
status) [ "$2" = /dev/mapper/luks-{PARROT_UUID} ] && echo '  device:  /dev/vda2' ;;
luksUUID) echo {PARROT_UUID} ;;
luksDump) cat {t}/dump ;;
open) for a; do case $a in --key-file) k=1 ;; *) [ -n "$k" ] && f=$a && k= ;; esac; done
      case $(cat "$f") in KK*) echo 'Key slot 1 unlocked.' ;; s3cret) echo 'Key slot 0 unlocked.' ;; *) echo 'No key available'; exit 2 ;; esac
      echo 'Command successful.' ;;
esac""",
                "lsinitramfs": "printf '%s\\n' . crypto_keyfile.bin cryptroot cryptroot/crypttab etc etc/crypttab usr/bin/cat",
                "lsattr": 'echo "---------------C-----m $2"',
            }
            for n, body in stubs.items():
                f = os.path.join(b, n)
                open(f, "w").write("#!/bin/sh\n" + body + "\n")
                os.chmod(f, 0o755)
            script = (open(PARROT_BOOT).read().replace("/boot", t + "/boot").replace("/run/ht1-parrot-pass", t + "/run/ht1-parrot-pass")
                      .replace("/crypto_keyfile.bin", t + "/crypto_keyfile.bin"))
            r = subprocess.run(["sh", "-c", script], input="s3cret", capture_output=True, text=True, timeout=60,
                               env={"PATH": b + ":/usr/bin:/bin", "LC_ALL": "C"})
            self.assertEqual(r.returncode, 0, r.stderr)
            lines = r.stdout.splitlines()
            self.assertEqual(lines[:5], [f"luks /dev/vda2 {PARROT_UUID} 1", "slot 0 2005678", "slot 1 1998765",
                                         "opens keyfile 1", "opens passphrase 0"])
            self.assertIn("initrd initrd.img-7.2.11+parrot7.1-amd64 600 keyfile=yes crypttab=yes", lines)
            self.assertIn("bootattr ---------------C-----m", lines)
            self.assertTrue(any(l.startswith("bootcompression ") and l != "bootcompression unknown" for l in lines), lines)
            self.assertIn(f"grubefi cryptomount -u {PARROT_UUID}", lines)
            self.assertIn("esp Parrot ", lines)
            self.assertFalse(os.path.exists(os.path.join(t, "run", "ht1-parrot-pass")), "the passphrase's file is left")
            self.assertNotIn("s3cret", r.stdout + r.stderr)
            rec = r.stdout + "grub-prompts 1\ninitramfs-prompts 0\n" + PARROT_SRC.splitlines(True)[-1]
            rc, out = self.judge(rec, rec)
            self.assertEqual(rc, 0, out)
            # Without a passphrase (none on stdin): none, never a guess.
            r = subprocess.run(["sh", "-c", script], input="", capture_output=True, text=True, timeout=60,
                               env={"PATH": b + ":/usr/bin:/bin", "LC_ALL": "C"})
            self.assertIn("opens passphrase none", r.stdout.splitlines())


class Easyos(unittest.TestCase):
    """EasyOS (docs/design/easyos.md; HoltTest1's easyos): judge.py fs's
    easyos stage (load's log beside the working directory, .session/tempwork
    restored empty, nothing else excused) and the dump form's session counts."""

    W = "mnt/nvme0n1p2"
    E = W + "/easyos"
    SFS = E + "/sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs"
    SRC = {"mnt": meta("dir"), W: meta("dir"), E: meta("dir"), f"{E}/vmlinuz": meta("file"), f"{E}/initrd": meta("file"),
           f"{E}/sfs": meta("dir"), f"{E}/sfs/easyos": meta("dir"), f"{E}/sfs/easyos/devuan": meta("dir"),
           f"{E}/sfs/easyos/devuan/excalibur": meta("dir"), SFS: meta("file"), f"{E}/.zramtl.flg": meta("file"),
           f"{E}/.session": meta("dir"), f"{E}/.session/session1": meta("dir"), f"{E}/.session/session1/root": meta("dir", mode=0o700),
           f"{E}/.session/session1/root/bko-persist": meta("file"),
           f"{E}/.session/session1/usr": meta("dir", xattrs={"trusted.overlay.opaque": "79"}),
           f"{E}/.session/session1/usr/gone": meta("chardev", rdev=[0, 0], links=[f"{E}/.session/tempwork/work/#7"]),
           f"{E}/.session/tempwork": meta("dir"), f"{E}/.session/tempwork/work": meta("dir"),
           f"{E}/.session/tempwork/work/#7": meta("chardev", rdev=[0, 0], links=[f"{E}/.session/session1/usr/gone"]),
           "run": meta("dir"), "run/easyos": meta("dir"), "run/easyos/esp": meta("dir"), "run/easyos/esp/limine.conf": meta("file"),
           "run/easyos/esp/limine-bios.sys": meta("file"), "run/easyos/esp/EFI": meta("dir"), "run/easyos/esp/EFI/BOOT": meta("dir"),
           "run/easyos/esp/EFI/BOOT/BOOTX64.EFI": meta("file")}

    def fs(self, before, after, *args):
        return FsReformat.judge(self, before, after, *args)

    judge, good, bad = Fit.judge, Fit.good, Fit.bad

    def restored(self):
        """What load leaves: tempwork empty, the whiteout unlinked, its log in mnt/NAME/bko-holt."""
        a = {p: copy.deepcopy(m) for p, m in self.SRC.items() if not p.startswith(f"{self.E}/.session/tempwork/")}
        a[f"{self.E}/.session/session1/usr/gone"] = meta("chardev", rdev=[0, 0])
        a[f"{self.E}/.session/tempwork"]["mtime"] = 2
        a[f"{self.W}/bko-holt"] = meta("dir", mode=0o700)
        a[f"{self.W}/bko-holt/load.log"] = meta("file")
        a[self.W]["mtime"] = 2
        return a

    def test_restore_holds_all_but_loads_log_and_tempwork(self):
        rc, out = self.fs(self.SRC, self.restored())
        self.assertEqual(rc, 0, out)
        self.assertIn("EasyOS: no boot-stage excuse but load's log and the emptied .session/tempwork", out)
        self.assertIn("mnt/nvme0n1p2/easyos", out)
        self.assertIn("load restores .session/tempwork empty", out)

    def test_nothing_else_is_excused(self):
        for path, change in ((self.SFS, {"sha256": "cd"}), ("run/easyos/esp/EFI/BOOT/BOOTX64.EFI", {"sha256": "cd"}),
                             ("run/easyos/esp/limine.conf", {"mtime": 5}), (f"{self.E}/initrd", {"mode": 0o600}),
                             (f"{self.E}/.session/session1/usr", {"xattrs": {}})):
            a = self.restored()
            a[path].update(change)
            rc, out = self.fs(self.SRC, a)
            self.assertEqual(rc, 1, f"{path}: {out}")
            self.assertIn(path, out)
        # The boot stage's generic excuses don't reach it: a var/log/bko-holt or boot/ path still counts.
        b, a = copy.deepcopy(self.SRC), self.restored()
        b["boot"] = meta("dir")
        a["boot"] = meta("dir", mtime=4)
        rc, out = self.fs(b, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF mtime (dirs): 1: boot", out)

    def test_tempwork_must_come_back_empty(self):
        a = self.restored()
        a[f"{self.E}/.session/tempwork/work"] = meta("dir")
        rc, out = self.fs(self.SRC, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("EasyOS's .session/tempwork, which load restores empty", out)
        a = self.restored()
        del a[f"{self.E}/.session/tempwork"]
        rc, out = self.fs(self.SRC, a)
        self.assertEqual(rc, 1, out)

    def test_required_files(self):
        for gone in (self.SFS, "run/easyos/esp/EFI/BOOT/BOOTX64.EFI", f"{self.E}/vmlinuz"):
            src = {p: m for p, m in self.SRC.items() if p != gone}
            rc, out = self.fs(src, {p: m for p, m in self.restored().items() if p != gone})
            self.assertEqual(rc, 1, f"{gone}: {out}")
            self.assertIn("not in the source's record (EasyOS's", out)
        # No limine.conf: not an EasyOS record, so the generic rules (and no EasyOS line).
        src = {p: m for p, m in self.SRC.items() if p != "run/easyos/esp/limine.conf"}
        rc, out = self.fs(src, copy.deepcopy(src))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("EasyOS", out)

    @staticmethod
    def sha(text):
        import hashlib
        return hashlib.sha256(text.encode()).hexdigest()

    def flags_fs(self, before, after, live=True, *extra):
        """judge.py fs with --easyos-dump of a dump that is LIVE (None: no dump)."""
        with tempfile.TemporaryDirectory() as tmp:
            args = list(extra)
            if live is not None:
                dump = os.path.join(tmp, "src.json")
                with open(dump, "w") as f:
                    json.dump({"boot": {"easyos": {"live": live, "partitions": [{"role": "wkg", "at": "/mnt/nvme0n1p2"}]}}}, f)
                args += ["--easyos-dump", dump]
            return self.fs(before, after, *args)

    def flags(self, fsck="nvme0n1p2,ext4,", xloaded="true"):
        """The source's record with the running flags, and what load's reset leaves."""
        b = copy.deepcopy(self.SRC)
        if fsck is not None:
            b[f"{self.E}/.fsckme.flg"] = meta("file", mode=0o666, size=len(fsck), sha256=self.sha(fsck))
        if xloaded is not None:
            b[f"{self.E}/.XLOADED"] = meta("file", size=len(xloaded), sha256=self.sha(xloaded), mtime=7)
        a = self.restored()
        a.update({p: copy.deepcopy(m) for p, m in b.items() if p.endswith((".fsckme.flg", ".XLOADED"))})
        if fsck is not None and "REQUEST" not in fsck:
            del a[f"{self.E}/.fsckme.flg"]
        if xloaded == "true":
            a[f"{self.E}/.XLOADED"].update(size=5, sha256=self.sha("false"))
        return b, a

    def test_running_flags_reset_for_a_live_dump(self):
        b, a = self.flags()
        rc, out = self.flags_fs(b, a)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"the running flags reset ({self.E}/.fsckme.flg, {self.E}/.XLOADED)", out)
        self.assertIn("load writes xwin's running flag .XLOADED false", out)
        # HoltTest1's easyos: the snapshot of a cleanly shut down disk has
        # .XLOADED true and no .fsckme.flg (the dump is the running system's).
        b, a = self.flags(fsck=None)
        rc, out = self.flags_fs(b, a)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"the running flags reset ({self.E}/.XLOADED)", out)
        # Neither flag: nothing to reset, nothing said.
        b, a = self.flags(fsck=None, xloaded=None)
        rc, out = self.flags_fs(b, a)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("running flags", out)

    def test_running_flags_must_have_been_reset(self):
        # Restored as they were (a bko-holt before the reset): differences.
        b, _ = self.flags()
        a = self.restored()
        a.update({p: copy.deepcopy(m) for p, m in b.items() if p.endswith((".fsckme.flg", ".XLOADED"))})
        rc, out = self.flags_fs(b, a)
        self.assertEqual(rc, 1, out)
        self.assertIn("not as load's reset of a running EasyOS's flags leaves it", out)
        self.assertIn(f"{self.E}/.fsckme.flg", out)
        # The working directory's mtime not kept (the removal changed it): a difference.
        b, a = self.flags()
        a[self.E]["mtime"] = 9
        rc, out = self.flags_fs(b, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF mtime (dirs): 1: {self.E}", out)
        # .XLOADED other bytes, or its mtime not kept.
        for change in ({"size": 4, "sha256": self.sha("fals")}, {"mtime": 9}, {"mode": 0o600}):
            b, a = self.flags()
            a[f"{self.E}/.XLOADED"].update(change)
            rc, out = self.flags_fs(b, a)
            self.assertEqual(rc, 1, f"{change}: {out}")

    def test_running_flags_kept_otherwise(self):
        # A check asked for (REQUEST): kept, and held to the source's.
        b, a = self.flags(fsck="nvme0n1p2,ext4,REQUEST")
        rc, out = self.flags_fs(b, a)
        self.assertEqual(rc, 0, out)
        del a[f"{self.E}/.fsckme.flg"]
        rc, out = self.flags_fs(b, a)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF missing: 1: {self.E}/.fsckme.flg", out)
        # An offline dump, or none: the flags held to the source's.
        for live in (False, None):
            b, a = self.flags()
            rc, out = self.flags_fs(b, a, live)
            self.assertEqual(rc, 1, f"{live}: {out}")
            self.assertNotIn("running flags reset", out)
            b, _ = self.flags()
            a = self.restored()
            a.update({p: copy.deepcopy(m) for p, m in b.items() if p.endswith((".fsckme.flg", ".XLOADED"))})
            rc, out = self.flags_fs(b, a, live)
            self.assertEqual(rc, 0, f"{live}: {out}")

    def test_dump_session_counts(self):
        def d(n, w, sha="aa"):
            return {"boot": {"easyos": {"session": {"upper": True, "tempwork": True, "upper_entries": n, "whiteouts": w,
                                                    "tempwork_entries": ["work"] if n == 1000 else []},
                                        "wkg": {"sfs": {"path": "easyos/sfs/x.sfs", "size_bytes": 9, "sha256": sha}}}}}
        out = self.good(d(1000, 3), d(1012, 4))
        self.assertIn("boot.easyos.session.upper_entries", out)
        self.assertIn("boot.easyos.session.tempwork_entries.0", out)
        self.assertIn("DIFF boot.easyos.wkg.sfs.sha256", self.bad(d(1000, 3), d(1000, 3, sha="bb")))


def steamos_hex(mark):
    """An origin's stand-in: bytes of its own for each MARK (a struct ovl_fb isn't needed to compare)."""
    return (b"\x00\xfb" + mark.encode()).hex()


SOS_UP = ("var/lib/overlays/etc/upper", "var/mnt/var/lib/overlays/etc/upper")


class FsSteamOs(unittest.TestCase):
    """judge.py fs over a SteamOS 3 restore (S7, docs/design/steamos.md): the
    tree vm-mount makes of both slots.  Both rootfs trees, each efi's GRUB
    and partsets and steamcl must be the source's; nothing else may differ
    but load's log and the /etc overlays' origins, judged by what they name."""

    @staticmethod
    def tree():
        t = {p: meta("dir") for p in ("var", "home", "efi", "esp", "var/mnt", "var/mnt/var", "var/mnt/efi")}

        def put(p, **kw):
            d = p.rsplit("/", 1)[0] if "/" in p else ""
            while d and d not in t:
                t[d] = meta("dir")
                d = d.rsplit("/", 1)[0] if "/" in d else ""
            t[p] = meta("file", **kw)
        for top in ("", "var/mnt/"):
            for p in ("usr/lib/steamos-atomupd/client.conf", "usr/bin/bash", "etc/fstab", "etc/steamos-atomupd/manifest.json",
                      "boot/vmlinuz-linux-neptune", "boot/initramfs-linux-neptune.img", "efi/EFI/steamos/grub.cfg", "efi/EFI/steamos/grubx64.efi",
                      *(f"efi/SteamOS/partsets/{n}" for n in ("all", "self", "other", "shared", "A", "B")), "var/lib/systemd/random-seed",
                      "var/lib/overlays/etc/upper/machine-id", "var/lib/overlays/etc/upper/hostname"):
                put(top + p)
        for p in ("esp/efi/steamos/steamcl.efi", "esp/efi/steamos/steamcl-version", "esp/efi/steamos/steamcl-restricted", "esp/efi/boot/bootx64.efi",
                  "esp/SteamOS/conf/A.conf", "esp/SteamOS/conf/B.conf", "home/deck/f", "home/.steamos/offload/var/log/wtmp"):
            put(p)
        for top in SOS_UP:
            t[top]["xattrs"]["trusted.overlay.origin"] = steamos_hex("src" + top)
            t[top + "/machine-id"]["xattrs"]["trusted.overlay.origin"] = steamos_hex("src-id" + top)
        return t

    @staticmethod
    def restored(t):
        """T as load leaves it: the origins rewritten, its log there."""
        a = copy.deepcopy(t)
        for p, e in a.items():
            if "trusted.overlay.origin" in e["xattrs"]:
                e["xattrs"]["trusted.overlay.origin"] = steamos_hex("new" + p)
        a["home/.steamos/offload/var/log"]["mtime"] = 2
        a["home/.steamos/offload/var/log/bko-holt"] = meta("dir")
        a["home/.steamos/offload/var/log/bko-holt/load.log"] = meta("file")
        return a

    @staticmethod
    def origins(t, **marks):
        """T's record as steamos-origins has it, each "lower" but for MARKS."""
        out = {p: [e["xattrs"]["trusted.overlay.origin"], "lower"] for p, e in t.items() if "trusted.overlay.origin" in e["xattrs"]}
        for p, m in marks.items():
            out[p][1] = m
        return out

    def judge(self, before, after, so=None, do=None, flag=True):
        so, do = so or self.origins(before), do or self.origins(after)
        with tempfile.TemporaryDirectory() as tmp:
            f = {}
            for name, d in (("src-meta.json", before), ("dst-meta.json", after), ("so.json", so), ("do.json", do)):
                f[name] = os.path.join(tmp, name)
                with open(f[name], "w") as h:
                    json.dump(d, h)
            extra = ["--steamos-origins", f["so.json"], f["do.json"]] if flag else []
            r = subprocess.run([sys.executable, "-I", JUDGE, "fs", FSMETA, f["src-meta.json"], f["dst-meta.json"], *extra], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def changed(self, changes):
        src = self.tree()
        a = self.restored(src)
        for p, c in changes.items():
            a[p].update(c)
        return self.judge(src, a)

    def test_a_restore_passes(self):
        rc, out = self.judge(self.tree(), self.restored(self.tree()))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("DIFF", out)
        self.assertRegex(out, r"SteamOS kept: \d+ paths")
        self.assertIn("4 /etc overlay origins name in the restored tree", out)
        self.assertRegex(out, r"load's own log .*: 2: home/\.steamos/offload/var/log/bko-holt, ")
        rc, out = self.judge(self.tree(), self.tree())
        self.assertEqual(rc, 0, out)

    def test_the_kept_paths_hold_to_a_changed_byte(self):
        for p in ("usr/bin/bash", "etc/fstab", "boot/initramfs-linux-neptune.img", "boot/vmlinuz-linux-neptune",
                  "var/mnt/usr/bin/bash", "var/mnt/etc/fstab", "var/mnt/boot/initramfs-linux-neptune.img",
                  "efi/EFI/steamos/grub.cfg", "efi/EFI/steamos/grubx64.efi", "efi/SteamOS/partsets/self",
                  "var/mnt/efi/EFI/steamos/grub.cfg", "var/mnt/efi/EFI/steamos/grubx64.efi", "var/mnt/efi/SteamOS/partsets/other",
                  "esp/efi/steamos/steamcl.efi", "esp/efi/boot/bootx64.efi", "esp/efi/steamos/steamcl-restricted"):
            for c, kind in (({"sha256": "cd"}, "content"), ({"mtime": 2}, "mtime"), ({"mode": 0o600}, "mode")):
                rc, out = self.changed({p: c})
                self.assertEqual(rc, 1, f"{p} {c}: {out}")
                self.assertIn(f"DIFF {kind}: 1: {p}", out)

    def test_the_rest_is_held_too(self):
        """Nothing of a boot's churn is excused: the record is made before the restored disk boots."""
        for p in ("esp/SteamOS/conf/A.conf", "esp/SteamOS/conf/B.conf", "var/lib/systemd/random-seed", "var/mnt/var/lib/systemd/random-seed",
                  "home/deck/f", "home/.steamos/offload/var/log/wtmp", SOS_UP[0] + "/hostname", SOS_UP[1] + "/machine-id"):
            rc, out = self.changed({p: {"sha256": "cd"}})
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF content: 1: {p}", out)
        # A path BOOT_STAGE would excuse elsewhere, and load's log anywhere but home's offload.
        src = self.tree()
        for p in ("var/log", "var/log/bko-holt", "boot/grub", "etc/mtab"):
            a = self.restored(src)
            a[p] = meta("dir")
            rc, out = self.judge(src, a)
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertIn(f"DIFF extra: 1: {p}", out)
        a = self.restored(src)
        del a["var/mnt/usr/bin/bash"]
        rc, out = self.judge(src, a)
        self.assertIn("DIFF missing: 1: var/mnt/usr/bin/bash", out)

    def test_origins(self):
        src = self.tree()
        a = self.restored(src)
        up, ent = SOS_UP[1], SOS_UP[0] + "/machine-id"
        so, do = self.origins(src), self.origins(a)
        # A root left as it was, byte for byte: no record differs, and the slot wouldn't boot.
        b = copy.deepcopy(a)
        b[up]["xattrs"] = dict(src[up]["xattrs"])
        rc, out = self.judge(src, b, so, self.origins(b, **{up: "unknown"}))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF overlay origin (an upper root's origin: names 'lower' on the source, 'unknown' restored): 1: {up}", out)
        # An entry: lower -> unknown or other fails, rewritten or left.
        for m in ("unknown", "other", "lower-null", "none"):
            rc, out = self.judge(src, a, so, self.origins(a, **{ent: m}))
            self.assertEqual(rc, 1, (m, out))
            self.assertIn(f"1: {ent}", out)
        # One the dump never saw, left as it was: the kernel's "origin unknown".
        b = copy.deepcopy(a)
        b[ent]["xattrs"] = dict(src[ent]["xattrs"])
        for m, want in (("lower-unpaired", 0), ("other", 0), ("lower", 1)):
            rc, out = self.judge(src, b, self.origins(src, **{ent: m}), self.origins(b, **{ent: "unknown"}))
            self.assertEqual(rc, want, (m, out))
        rc, out = self.judge(src, b, self.origins(src, **{ent: "lower-unpaired"}), self.origins(b, **{ent: "other"}))
        self.assertEqual(rc, 1, out)
        # Another trusted.* that differs isn't the origin's.
        b = copy.deepcopy(a)
        b[ent]["xattrs"]["trusted.overlay.metacopy"] = ""
        rc, out = self.judge(src, b)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"DIFF trusted-xattr: 2: {ent}, {ent}", out)
        # Origins of another tree, one left out, or none given at all.
        rc, out = self.judge(src, a, so, so)
        self.assertEqual(rc, 1, out)
        self.assertIn("its restored origin isn't the restored record's", out)
        rc, out = self.judge(src, a, so, {k: v for k, v in do.items() if k != ent})
        self.assertEqual(rc, 1, out)
        rc, out = self.judge(src, a, so, {k: v for k, v in do.items() if k != up})
        self.assertIn("have no such upper root", out)
        rc, out = self.judge(src, a, flag=False)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF not judged (what the /etc overlays' origins name: --steamos-origins)", out)
        self.assertIn("DIFF trusted-xattr: 4: ", out)

    def test_the_no_compress_mark(self):
        """m for c on a rootfs file with the same property is btrfs's own; any other flag or property isn't."""
        z = {"btrfs.compression": b"zstd".hex()}
        for (bf, bx, bb), (af, ax, ab), want in (
                ((0x400, z, True), (0x4, z, True), 0), ((0x1400, z, True), (0x4, z, True), 0), ((0x400, {}, True), (0x4, {}, True), 1),
                ((0x400, z, True), (0x4, {}, True), 1), ((0x400, z, True), (0x14, z, True), 1), ((0x4, z, True), (0x0, z, True), 1),
                ((0x400, z, True), (0x800000, z, True), 1), ((0x400, z, False), (0x4, z, False), 1)):
            for p in ("usr/bin/bash", "var/mnt/usr/bin/bash"):
                src = self.tree()
                src[p].update(flags=bf, xattrs=bx, btrfs=bb)
                a = self.restored(src)
                a[p].update(flags=af, xattrs=ax, btrfs=ab)
                rc, out = self.judge(src, a)
                self.assertEqual(rc, want, (hex(bf), hex(af), out))
                if want:
                    self.assertRegex(out, rf"DIFF (inode flags|other-xattr): 1: {p}")
                else:
                    self.assertIn("btrfs's own no-compress mark", out)

    def test_the_source_must_have_both_slots(self):
        src = self.tree()
        for p in ("var/mnt/efi/EFI/steamos/grub.cfg", "efi/SteamOS/partsets/self", "esp/efi/steamos/steamcl.efi", "esp/SteamOS/conf/B.conf",
                  "var/mnt/boot/vmlinuz-linux-neptune", "var/mnt/etc/steamos-atomupd/manifest.json", "var/mnt/usr/lib/steamos-atomupd/client.conf"):
            s = copy.deepcopy(src)
            del s[p]
            rc, out = self.judge(s, self.restored(s))
            self.assertEqual(rc, 1, f"{p}: {out}")
            self.assertRegex(out, r"DIFF not in the source's record \(SteamOS's two slots.*: 1: ")

    def test_refused_elsewhere(self):
        t = {"etc": meta("dir")}
        rc, out = self.judge(t, t, {"x": ["", "none"]}, {"x": ["", "none"]})
        self.assertEqual(rc, 1)
        self.assertIn("--steamos-origins is for a SteamOS tree", out)

    def test_the_rules_are_bs1_manifests(self):
        j = FsKdeLinux.judge_mod()
        bm = j.bs1_manifest()
        self.assertEqual(j.STEAMOS_SOURCE, bm.STEAMOS_SOURCE)
        self.assertEqual(j.STEAMOS_ORIGIN, bm.OVL_ORIGIN)
        self.assertEqual(tuple(bm.STEAMOS_UPPER_ROOTS), SOS_UP)
        import fnmatch
        kept = [bm.ci_pattern(p) for p in bm.STEAMOS_KEPT]
        paths = set(self.tree()) | {".", "opt", "variety", "homes/x", "espx", "efi/EFI", "efi/SteamOS/partsets", "efi/efi/STEAMOS/GRUB.CFG",
                                    "var/mnt2", "var/mnt/variety", "var/mnt/home/x", "var/mnt/esp", "var/mnt/efi/EFI", "var/mnt/var/lib/x",
                                    "esp/EFI/BOOT/BOOTX64.EFI", "esp/efi/boot/fonts/default.pf2", "esp/efi/steamos/steamos-bootconf", "ESP/x",
                                    "EFI/EFI/steamos/grub.cfg", "esp/efi/steamos/steamcl-menu", "esp/efi/steamos/steamcl-nvram-debug", "esp/efi/steamos/steamcl-verbose"}
        for p in sorted(paths):
            want = bm.steamos_strict(p) or any(fnmatch.fnmatchcase(p, k) for k in kept)
            self.assertEqual(bool(re.search(j.STEAMOS_KEPT, p)), want, p)
        for p in ("home/.steamos/offload/var/log/bko-holt", "home/.steamos/offload/var/log/bko-holt/load.log"):
            self.assertTrue(any(fnmatch.fnmatchcase(p, k) for k in bm.STEAMOS_ADDED), p)
            self.assertTrue(any(re.search(r, p) and "extra" in kinds for r, kinds, _ in j.STEAMOS_EXPECTED), p)

    @unittest.skipUnless(hasattr(os, "getxattr"), "judge.py reads xattrs with os.getxattr (Linux)")
    def test_origins_of_no_tree(self):
        with tempfile.TemporaryDirectory() as t:
            r = subprocess.run([sys.executable, "-I", JUDGE, "steamos-origins", t], capture_output=True, text=True)
            self.assertEqual(r.returncode, 1)
            self.assertIn("no var/lib/overlays/etc/upper in", r.stderr)
            for top, low in zip(SOS_UP, ("etc", "var/mnt/etc")):
                os.makedirs(os.path.join(t, top))
                os.makedirs(os.path.join(t, low))
            r = subprocess.run([sys.executable, "-I", JUDGE, "steamos-origins", t], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(json.loads(r.stdout), {p: ["", "none"] for p in SOS_UP})


class SteamOsDumps(unittest.TestCase):
    """judge.py on two dumps of a SteamOS machine: what each boot and each
    restore makes anew in boot.steamos is judged, the rest compared."""

    @staticmethod
    def dump(restored=False):
        n = 2 if restored else 1

        def slot(x):
            return {"slot": x, "ro": True, "grub_cfg": "aa", "etc_handle": f"01{n}{x}", "vmlinuz": {"sha256": "bb"},
                    "compsize": {"percent": 50 + n, "disk_bytes": 100 + n, "uncompressed_bytes": 200, "referenced_bytes": 210},
                    "etc_origins": [{"path": p, "lower": p, "origin": f"00fb{n}{i}"} for i, p in enumerate(("cups", "machine-id"))],
                    "etc_origins_unpaired": 1, "etc_origins_seen_unpaired": [{"path": "odd", "why": "other"}],
                    "etc_origins_walk_errors": 0, "etc_origins_walk_started": f"{n}00.000000000"}

        def conf(x, count, when):
            return {"boot-requested-at": "20261203081111", "boot-other": "0", "boot-attempts": "0", "boot-count": count, "boot-time": when,
                    "comment": f"[2026-12-0{n} 00:11:11 -0800] bootconf mode: boot-ok" if x == "B" else "[2026-12-03 00:11:11 -0800] bootconf mode: reboot (other)"}
        return {"boot": {"steamos": {"self": "B", "other": "A", "slots": [slot("A"), slot("B")],
                                     "esp": {"confs": {"A": conf("A", "2", "1"), "B": conf("B", str(n), str(n))}}}}}

    def judge(self, change=lambda b: None, preboot=None, disk=None, both=lambda s: None):
        """BOTH changes both dumps, CHANGE the restored one; PREBOOT and DISK: the records, a str as the file's text, "" for no file."""
        a, b = self.dump(), self.dump(True)
        both(a["boot"]["steamos"])
        both(b["boot"]["steamos"])
        change(b["boot"]["steamos"])
        with tempfile.TemporaryDirectory() as t:
            flag = []
            for n, d in (("a", a), ("b", b), ("--steamos-preboot", preboot), ("--steamos-source", disk)):
                if n.startswith("--") and d is not None:
                    flag += [n, os.path.join(t, n)]
                if d is not None and d != "":
                    with open(os.path.join(t, n), "w") as f:
                        f.write(d if isinstance(d, str) else json.dumps(d))
            r = subprocess.run([sys.executable, "-I", JUDGE, *flag, os.path.join(t, "a"), os.path.join(t, "b")], capture_output=True, text=True)
        return r.returncode, r.stdout + r.stderr

    def test_a_restore_passes(self):
        rc, out = self.judge()
        self.assertEqual(rc, 0, out)
        self.assertIn("slot B: 2 /etc origins paired with the source's lower files, as restored", out)

    def test_what_still_fails(self):
        def at(*path):
            def f(s):
                *p, k, v = path
                for x in p:
                    s = s[x]
                s[k] = v
            return f
        for change, want in (
                (at("slots", 0, "ro", False), "boot.steamos.slots.0.ro"),
                (at("slots", 1, "grub_cfg", "cc"), "boot.steamos.slots.1.grub_cfg"),
                (at("slots", 1, "etc_handle", None), "boot.steamos.slots.1.etc_handle"),
                (at("slots", 1, "etc_origins_walk_errors", 1), "etc_origins_walk_errors"),
                (at("esp", "confs", "A", "boot-count", "3"), "confs.A.boot-count"),
                (at("esp", "confs", "B", "boot-attempts", "1"), "confs.B.boot-attempts"),
                (at("esp", "confs", "B", "boot-other", "1"), "confs.B.boot-other"),
                (at("esp", "confs", "B", "comment", "[2026-12-02 00:11:11 -0800] bootconf mode: reboot (other)"), "confs.B.comment"),
                (at("slots", 0, "etc_origins", 1, "lower", "x"), "steamos: slot A: /etc's copied-up machine-id: its lower file machine-id -> x"),
                (at("slots", 1, "etc_origins", []), "steamos: slot B: /etc's copied-up cups was paired"),
                (at("slots", 1, "etc_origins_seen_unpaired", []), "steamos: slot B: /etc's copied-up odd had an origin with no pair"),
                (at("self", "A"), "boot.steamos.self")):
            rc, out = self.judge(change)
            self.assertEqual(rc, 1, (want, out))
            self.assertIn(f"DIFF {want}" if want.startswith(("boot", "steamos")) else want, out)

    def test_an_entry_copied_up_since(self):
        """The booted slot's overlay may have more than the source's dump saw; the other's, unbooted, may not."""
        for i, want in ((1, 0), (0, 1)):
            def more(s):
                s["slots"][i]["etc_origins"].append({"path": "new", "lower": "new", "origin": "00"})
                s["slots"][i]["etc_origins_seen_unpaired"].append({"path": "late", "why": "stale"})
            rc, out = self.judge(more)
            self.assertEqual(rc, want, out)
            self.assertIn("late, new", out)


    def test_an_entry_the_restored_system_changed(self):
        """A paired entry gone or replaced in the restored dump, made after the restored system's boot: a counted
        note only for the booted slot, and only when the record before that boot has it naming its own lower file."""
        own = SOS_UP[0]

        def gone(i):
            def f(s):
                s["slots"][i]["etc_origins"] = [e for e in s["slots"][i]["etc_origins"] if e["path"] != "cups"]
            return f

        def unpaired(s):
            gone(1)(s)
            s["slots"][1]["etc_origins_seen_unpaired"].append({"path": "cups", "why": "other-file"})

        def lower(s):
            s["slots"][1]["etc_origins"][0]["lower"] = "x"
        right = {f"{top}/{p}": [steamos_hex(p), "lower"] for top in SOS_UP for p in ("cups", "machine-id")}
        for change in (gone(1), unpaired, lower):
            for mark in ("lower", "lower-null"):
                rc, out = self.judge(change, right | {own + "/cups": ["00fb", mark]})
                self.assertEqual(rc, 0, out)
                self.assertIn("slot B: 1 paired /etc entries restored right (the record before the restored disk's first boot), "
                              "gone or replaced since by the restored system: cups;", out)
                self.assertIn("slot B: 1 /etc origins paired with the source's lower files, as restored", out)
            # No record, or one that doesn't have it right.
            rest = {p: v for p, v in right.items() if p != own + "/cups"}
            for o in (None, {}, rest, *(rest | {own + "/cups": v} for v in (
                    ["00fb", "unknown"], ["00fb", "other"], ["00fb", "unmarked"], ["00fb", "lower-unpaired"], ["", "none"], ["", "lower"], "lower"))):
                rc, out = self.judge(change, o)
                self.assertEqual(rc, 1, (o, out))
                self.assertIn("DIFF steamos: slot B: /etc's copied-up cups", out)
                self.assertNotIn("restored right", out)
        # The other slot's, which hasn't booted since.
        rc, out = self.judge(gone(0), right)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF steamos: slot A: /etc's copied-up cups was paired with its lower file on the source, and isn't restored", out)
        # One right, one not: the other is still a DIFF.
        def two(s):
            gone(1)(s)
            s["slots"][1]["etc_origins"][0]["lower"] = "x"
        rc, out = self.judge(two, {own + "/cups": ["00fb", "lower"]}, both=self.more(1))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF steamos: slot B: /etc's copied-up machine-id", out)
        self.assertNotIn("copied-up cups", out)

    @staticmethod
    def more(n):
        """N more paired entries in slot B, e0 and on."""
        def f(s):
            s["slots"][1]["etc_origins"] += [{"path": f"e{i}", "lower": f"e{i}", "origin": f"00fbe{i}"} for i in range(n)]
        return f

    @staticmethod
    def without(*names, why=None):
        """The restored dump's slot B without those entries, or with them unpaired for WHY."""
        def f(s):
            b = s["slots"][1]
            b["etc_origins"] = [e for e in b["etc_origins"] if e["path"] not in names]
            if why:
                b["etc_origins_seen_unpaired"] += [{"path": n, "why": why} for n in names]
        return f

    def test_why_a_changed_entry_is_unpaired(self):
        """Only a reason that another file in its place gives excuses a paired entry the restored dump left
        unpaired; the codes are holt's (ovlorigin.rs, Why::code)."""
        right = {f"{SOS_UP[0]}/cups": ["00fb", "lower"]}
        with open(os.path.join(HERE, "../../holt/src/ovlorigin.rs")) as f:
            s = f.read()
        s = s[s.index("pub const fn code(self)"):]
        codes = set(re.findall(r'Self::\w+ => "([a-z-]+)"', s[:s.index("\n    }\n")]))
        fine = {"other-file", "no-lower-file", "other-type", "no-lower-path"}
        self.assertEqual(codes - fine, {"lookup-failed", "other-uuid", "other-flags", "not-ovl-fb"})
        self.assertLess(fine, codes)
        for why in sorted(codes | {"new-code"}):
            rc, out = self.judge(self.without("cups", why=why), right)
            self.assertEqual(rc, 0 if why in fine else 1, (why, out))
            self.assertIn("slot B: 1 paired /etc entries restored right" if why in fine else
                          f"DIFF steamos: slot B: /etc's copied-up cups was paired with its lower file on the source, and isn't restored "
                          f"(it has an origin there, unpaired: {why})", out)

    def test_how_many_the_restored_system_may_change(self):
        """Three of the slot's paired entries, and never all of them."""
        names = [f"e{i}" for i in range(6)]
        right = {f"{SOS_UP[0]}/{p}": ["00fb", "lower"] for p in ["cups", "machine-id"] + names}
        for n, gone, want in ((6, names[:3], 0), (6, names[:4], 1), (6, names + ["cups", "machine-id"], 1),
                              (1, ["cups", "e0"], 0), (1, ["cups", "e0", "machine-id"], 1), (0, ["cups", "machine-id"], 1)):
            rc, out = self.judge(self.without(*gone), right, both=self.more(n))
            self.assertEqual(rc, want, (n, gone, out))
            self.assertEqual(out.count("DIFF steamos: slot B: /etc's copied-up"), len(gone) if want else 0, out)
            self.assertIn(f"DIFF steamos: slot B: {len(gone)} of {n + 2} paired /etc entries gone or replaced, more than" if want else
                          f"slot B: {len(gone)} paired /etc entries restored right", out)
        # One that isn't right counts too.
        rc, out = self.judge(self.without(*names[:4]), {p: v for p, v in right.items() if not p.endswith("/e0")}, both=self.more(6))
        self.assertEqual((rc, out.count("DIFF steamos: slot B: /etc's copied-up")), (1, 4), out)

    def records(self, **disk):
        """(preboot, disk), both as slot B's dump pairs but for cups, which neither has; DISK: more of both."""
        own = SOS_UP[0]
        src = {own: ["00fb99", "lower"], own + "/machine-id": ["00fb11", "lower"]}
        dst = {own: ["00fb98", "lower"], own + "/machine-id": ["00fb21", "lower"]}
        more = {f"{own}/{p}": v for p, v in disk.items()}
        return dst | more, src | more

    def test_an_entry_the_source_changed_after_its_dump(self):
        """A paired entry of the booted slot that the source's disk no longer has as its dump did, and the restored
        disk has as the source's: a counted note, whatever the restored dump has there."""
        def lower(s):
            s["slots"][1]["etc_origins"][0]["lower"] = "x"
        note = ("slot B: 1 paired /etc entries the source changed after its dump (its disk's record), "
                "restored as its disk had them: cups;")
        for change in (self.without("cups"), self.without("cups", why="other-file"), lower):
            for rows in ({}, {"cups": ["00fb77", "unknown"]}):
                pre, disk = self.records(**rows)
                rc, out = self.judge(change, pre, disk)
                self.assertEqual(rc, 0, (rows, out))
                self.assertIn(note, out)
                self.assertIn("slot B: 1 /etc origins paired with the source's lower files, as restored", out)
                self.assertNotIn("restored right", out)
        pre, disk = self.records()
        cups, root = SOS_UP[0] + "/cups", SOS_UP[0]
        for p, d, why in (
                (pre, disk | {cups: ["00fb10", "lower"]}, "the source's disk still has the dump's pair"),
                (pre | {cups: ["00fb10", "other"]}, disk | {cups: ["00fb10", "other"]}, "the dump's value, whatever it names"),
                (pre, disk | {cups: ["00fb77", "unknown"]}, "the restored disk lacks the source's"),
                (pre | {cups: ["00fb77", "unknown"]}, disk, "the restored disk has one the source's hasn't"),
                (pre | {cups: ["00fb78", "unknown"]}, disk | {cups: ["00fb77", "unknown"]}, "another value restored"),
                (pre | {cups: "x"}, disk | {cups: "x"}, "no row"),
                (pre, None, "no option"), (None, disk, "no restored record"),
                (pre, "", "no file"), ("", disk, "no restored file"), (pre, "{", "cut short"), ("{", disk, "a cut restored one"),
                (pre, [], "not a record"), (pre, {}, "an empty record"), ({}, disk, "an empty restored record"),
                (pre, {root: disk[root]}, "a record that has none of the dump's pairs"),
                (pre, disk | {root: ["", "none"]}, "an upper root with no origin"),
                (pre | {root: ["00fb98", "unknown"]}, disk, "a restored upper root that names nothing")):
            rc, out = self.judge(self.without("cups"), p, d)
            self.assertEqual(rc, 1, (why, out))
            self.assertIn("DIFF steamos: slot B: /etc's copied-up cups was paired with its lower file on the source, and isn't restored", out, why)
            self.assertNotIn("after its dump", out)
            self.assertNotIn("Traceback", out)
        # A reason no replaced file gives.
        rc, out = self.judge(self.without("cups", why="lookup-failed"), pre, disk)
        self.assertEqual(rc, 1, out)
        # The other slot, whose upper no boot has changed.
        def other(s):
            s["slots"][0]["etc_origins"] = s["slots"][0]["etc_origins"][1:]
        top = SOS_UP[1]
        rc, out = self.judge(other, pre | {top: ["00fb", "lower"]}, disk | {top: ["00fb", "lower"], cups: ["00fb10", "lower"]})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF steamos: slot A: /etc's copied-up cups was paired", out)

    def test_changed_before_and_after_the_restore(self):
        """The source's own changes don't count among the restored system's, nor save it from having changed all."""
        own = SOS_UP[0]
        pre, disk = self.records()
        rc, out = self.judge(self.without("cups", "e0", "e1", "e2"), pre | {f"{own}/e{i}": [f"00fbf{i}", "lower"] for i in range(4)},
                             disk | {f"{own}/e{i}": [f"00fbe{i}", "lower"] for i in range(4)}, both=self.more(4))
        self.assertEqual(rc, 0, out)
        self.assertIn("as its disk had them: cups;", out)
        self.assertIn("since by the restored system: e0, e1, e2;", out)
        self.assertIn("slot B: 2 /etc origins paired", out)
        rc, out = self.judge(self.without("cups", "machine-id"), pre, disk)
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF steamos: slot B: 1 of 1 paired /etc entries gone or replaced", out)
        self.assertNotIn("copied-up cups", out)

    @unittest.skipUnless(BASH44, "an empty array under set -u needs bash 4.4 (the Mac has 3.2)")
    def test_ht1_gives_both_records(self):
        with open(os.path.join(HERE, "ht1.sh")) as f:
            s = f.read()
        a = s.index("    local preboot=()\n")
        part = s[a:s.index("    # (--reformat first", a)]
        self.assertIn('judge.py" "${REFORMAT[@]}" "${preboot[@]}" "${plan[@]}" "${how[@]}" "$jsrc"', s[a:a + 1500])
        for is_, have, want in (("true", ("source", "restored"), ["--steamos-preboot", "restored", "--steamos-source", "source"]),
                                ("true", ("source",), ["--steamos-source", "source"]), ("true", (), []), ("false", ("source", "restored"), [])):
            with tempfile.TemporaryDirectory() as t:
                os.mkdir(os.path.join(t, "logs"))
                for w in have:
                    with open(os.path.join(t, "logs", f"{w}-steamos-origins.json"), "w") as f:
                        f.write("{}")
                r = subprocess.run(["bash", "-euc", f'steamos_is() {{ {is_}; }}\nR=$1\nf() {{\n{part}\nprintf "%s\\n" "${{preboot[@]}}"; }}\nf', "_", t],
                                   capture_output=True, text=True)
                self.assertEqual((r.returncode, r.stderr), (0, ""))
                self.assertEqual([x.replace(t + "/logs/", "").replace("-steamos-origins.json", "") for x in r.stdout.split()], want)


class SteamOsBoot(unittest.TestCase):
    """ht1.sh's boots of a SteamOS source and its restored disk (S7): the
    default slot, the other by --reboot-other and the default again, each
    state (STEAMOS_STATE) judged by judge.py's steamos-* forms."""

    @staticmethod
    def state(slot="B", **kw):
        s = {"slot": slot, "root": f"rootfs-{slot} {'a' if slot == 'A' else 'b'}0000000-0000-4000-8000-000000000000", "ro": "true",
             "build": "20260707.10 3.8.14 steamdeck-oobe" if slot == "A" else "20261023.100 3.9.5 steamdeck", "bko-slot": slot.lower(),
             "boot-unit": "steamos-boot.service success" if slot == "A" else "holo-boot.service success", "boot-attempts": "0",
             "cmdline": f"BOOT_IMAGE=/boot/vmlinuz root=PARTUUID={slot}"}
        for p in ("efi/EFI/steamos/grub.cfg", "efi/EFI/steamos/grubx64.efi", "efi/SteamOS/partsets/all", "efi/SteamOS/partsets/self",
                  "efi/SteamOS/partsets/other", "esp/efi/steamos/steamcl.efi", "esp/efi/boot/bootx64.efi"):
            s["file:/" + p] = ("c" if p.startswith("esp") else slot.lower()) * 64
        s.update(kw)
        return "".join(f"{k} {x}\n" for k, x in s.items() if x is not None)

    run_judge = KdeLinuxBoot.run_judge

    def test_slots(self):
        for s, want in (("A", "A B\n"), ("B", "B A\n")):
            self.assertEqual(self.run_judge("steamos-slots", "@s", files={"s": self.state(s)}), (0, want))
        for s in ("none", "C", None):
            rc, out = self.run_judge("steamos-slots", "@s", files={"s": self.state("A").replace("slot A", f"slot {s or ''}", 1)})
            self.assertEqual(rc, 1, out)
            self.assertIn("no slot in the boot's state", out)

    def test_boot(self):
        for s in ("A", "B"):
            rc, out = self.run_judge("steamos-boot", "@s", "@d", s, files={"s": self.state(s), "d": self.state(s)})
            self.assertEqual(rc, 0, out)
            self.assertIn(f"0 differences; {s}", out)
        for change in ({"ro": "false"}, {"boot-attempts": "1"}, {"build": "20260707.10 3.8.14 steamdeck"}, {"bko-slot": "a"}, {"cmdline": "x"},
                       {"root": "rootfs-B c0000000-0000-4000-8000-000000000000"}, {"boot-unit": "holo-boot.service never ran (inactive)"},
                       {"file:/efi/EFI/steamos/grub.cfg": "0" * 64}, {"file:/esp/efi/steamos/steamcl.efi": None},
                       {"file:/efi/SteamOS/partsets/new": "0" * 64}):
            rc, out = self.run_judge("steamos-boot", "@s", "@d", "B", files={"s": self.state(), "d": self.state(**change)})
            self.assertEqual(rc, 1, (change, out))
            self.assertIn(f"DIFF {next(iter(change))}: ", out)
        # The other slot never booted, on either side.
        rc, out = self.run_judge("steamos-boot", "@s", "@d", "A", files={"s": self.state(), "d": self.state()})
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF the source's boot of A: this-image says B, not A", out)
        # Bad in the same way on both is still bad.
        for change in ({"ro": "false"}, {"boot-attempts": "2"}, {"boot-unit": "holo-boot.service exit-code"}):
            rc, out = self.run_judge("steamos-boot", "@s", "@d", "B", files={"s": self.state(**change), "d": self.state(**change)})
            self.assertEqual(rc, 1, (change, out))

    def test_baseline(self):
        rc, out = self.run_judge("steamos-baseline", "B=@b", "A=@a", files={"a": self.state("A"), "b": self.state("B")})
        self.assertEqual(rc, 0, out)
        for a, want in ((self.state("B"), "A: this-image says B"), (self.state("A", **{"bko-slot": "b"}), "both slots have bko-slot 'b'"),
                        (self.state("A", **{"file:/esp/efi/boot/bootx64.efi": "d" * 64}), "file:/esp/efi/boot/bootx64.efi"),
                        (self.state("A", **{"boot-attempts": "1"}), "A: boot-attempts is 1, not 0")):
            rc, out = self.run_judge("steamos-baseline", "B=@b", "A=@a", files={"a": a, "b": self.state("B")})
            self.assertEqual(rc, 1, out)
            self.assertIn(want, out)
        rc, out = self.run_judge("steamos-baseline", "B=@b", files={"b": self.state("B")})
        self.assertEqual(rc, 1, out)
        self.assertIn("not both A and B", out)

    @unittest.skipUnless(sys.platform.startswith("linux"), "STEAMOS_STATE runs GNU coreutils (sha256sum) (Linux)")
    def test_state_snippet(self):
        """STEAMOS_STATE over a fake guest, 3.9's tool names and 3.8's: a state judge.py takes as a good boot."""
        with open(os.path.join(HERE, "ht1.sh")) as f:
            m = re.search(r"^STEAMOS_STATE='(.*?)'$", f.read(), re.S | re.M)
        self.assertIsNotNone(m, "ht1.sh has no STEAMOS_STATE")
        j = FsKdeLinux.judge_mod()
        for slot, gen in (("A", "steamos"), ("B", "holo")):
            with tempfile.TemporaryDirectory() as t:
                files = {"etc/steamos-atomupd/manifest.json": '{\n  "product": "steamos",\n  "variant": "steamdeck",\n  "version": "3.9.5",\n  "buildid": "20261023.100"\n}\n',
                         "etc/bko-slot": slot.lower() + "\n", "proc/cmdline": "a  b=c\n",
                         f"esp/SteamOS/conf/{slot}.conf": "boot-other: 0\nboot-attempts: 0\nboot-count: 7\n"}
                for k in j.STEAMOS_BOOT_FILES:
                    files[k[len("file:/"):]] = k
                for p, text in files.items():
                    os.makedirs(os.path.dirname(os.path.join(t, p)), exist_ok=True)
                    with open(os.path.join(t, p), "w") as f:
                        f.write(text)
                tools = {f"{gen}-bootconf": f"echo {slot}", "findmnt": "echo /dev/vda5", "btrfs": "echo ro=true", "sleep": ":",
                         "lsblk": f"echo 'rootfs-{slot}   b0000000-0000-4000-8000-000000000000'",
                         "systemctl": f'case "$*" in "cat {gen}-boot.service") ;; cat*) exit 1 ;; '
                                      f'*ActiveState*) if [ -e {t}/ran ]; then echo active; else : > {t}/ran; echo inactive; fi ;; '
                                      f'*ExecMain*) echo 0 ;; *Result*) echo success ;; esac'}
                os.makedirs(os.path.join(t, "bin"))
                for n, body in tools.items():
                    with open(os.path.join(t, "bin", n), "w") as f:
                        f.write(f"#!/bin/sh\n{body}\n")
                    os.chmod(os.path.join(t, "bin", n), 0o755)
                script = re.sub(r"(?<![\w.])/(etc|esp|efi|proc)/", rf"{t}/\1/", m[1])
                r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, env={"PATH": f"{t}/bin:/usr/bin:/bin"})
                self.assertEqual((r.returncode, r.stderr), (0, ""))
                out = r.stdout.replace(f"file:{t}/", "file:/")
                self.assertTrue(os.path.exists(f"{t}/ran"))
                st = j.steamos_state(out)
                self.assertEqual(j.steamos_boot_bad(st, slot), [], out)
                self.assertEqual(st["boot-unit"], f"{gen}-boot.service success")
                self.assertEqual((st["build"], st["cmdline"]), ("20261023.100 3.9.5 steamdeck", "a  b=c"))

    # ht1.sh's SteamOS functions over a fake guest whose --reboot-other moves
    # to the other slot (or, with IGNORE_OTHER, boots the same again).
    FAKE = r'''
set -uo pipefail
R=$1 HERE=$2 gkey=key fails=0
mkdir -p "$R/logs"
say() { echo "$*" >> "$R/report.txt"; }; ok() { say "PASS $*"; }; bad() { say "FAIL $*"; fails=$((fails + 1)); }
STEAMOS_STATE=STATE STEAMOS_OTHER=OTHER
sshk() { shift; echo "ssh $*" >> "$R/calls"; [[ $1 != STATE ]] || cat "$R/state-$(cat "$R/booted")"; }
vm_reboot() { echo "reboot ${2:-}" >> "$R/calls"; [[ -z ${NO_BOOT:-} ]] || return 1
    [[ -n ${IGNORE_OTHER:-} ]] || { if grep -q A "$R/booted"; then echo B; else echo A; fi > "$R/b"; mv "$R/b" "$R/booted"; }; }
bootstate() { echo running; }
eval "$(sed -n '/^steamos_is() {/p; /^steamos_state() {/p; /^bootstate_known() {/,/^}$/p; /^bootstate_same() {/,/^}$/p' "$HERE/ht1.sh")"
eval "$(for f in reboot_other source judge_boot bootstate verify; do sed -n "/^steamos_$f() {/,/^}$/p" "$HERE/ht1.sh"; done)"
"$3"; echo "rc $? fails $fails" >> "$R/report.txt"
'''

    def fake(self, fn, states, source=None, **env):
        with tempfile.TemporaryDirectory() as r:
            os.makedirs(os.path.join(r, "logs"))
            files = {f"state-{v}": s for v, s in states.items()}
            files.update({"booted": "B\n"}, **{f"logs/{n}": x for n, x in (source or {}).items()})
            for n, x in files.items():
                with open(os.path.join(r, n), "w") as f:
                    f.write(x)
            p = subprocess.run(["bash", "-c", self.FAKE, "fake", r, HERE, fn], capture_output=True, text=True, env=dict(os.environ, **env))
            self.assertEqual(p.stderr, "")
            out = []
            for n in ("report.txt", "calls"):
                with open(os.path.join(r, n)) as f:
                    out.append(f.read().splitlines())
            logs = {}
            for n in os.listdir(os.path.join(r, "logs")):
                with open(os.path.join(r, "logs", n)) as f:
                    logs[n] = f.read()
            return out[0], out[1], logs

    BOTH = ["ssh STATE", "reboot OTHER", "ssh STATE", "reboot OTHER", "ssh STATE"]

    def test_source(self):
        st = {s: self.state(s) for s in "AB"}
        rep, calls, logs = self.fake("steamos_source", st)
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertRegex(rep[0], r"^PASS steamos: the source booted its default slot B \(20261023\.100 3\.9\.5 steamdeck\), A \(.*\) by --reboot-other and B again")
        self.assertEqual(calls, self.BOTH)
        self.assertEqual(logs["source-steamos-slots.txt"], "B\nA\n")
        self.assertEqual((logs["source-steamos-A.txt"], logs["source-steamos-B.txt"]), (st["A"], st["B"]))
        for env in ({"IGNORE_OTHER": "1"}, {"NO_BOOT": "1"}):
            rep, _, logs = self.fake("steamos_source", st, **env)
            self.assertEqual(rep[-1], "rc 1 fails 1", rep)
            self.assertNotIn("source-steamos-slots.txt", logs)

    def test_verify(self):
        st = {s: self.state(s) for s in "AB"}
        src = {"source-steamos-A.txt": st["A"], "source-steamos-B.txt": st["B"], "source-steamos-slots.txt": "B\nA\n",
               "source-bootstate.txt": "running\n", "source-steamos-other-bootstate.txt": "running\n"}
        rep, calls, _ = self.fake("steamos_verify", st, src)
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        self.assertEqual([x.split(" is the source's")[0] for x in rep if "restored" in x],
                         ["PASS steamos: the restored default boot of slot B", "PASS steamos: the restored --reboot-other boot of slot A",
                          "PASS steamos: the restored --reboot-other boot back of slot B"])
        self.assertEqual(calls, self.BOTH)
        rep, _, _ = self.fake("steamos_verify", dict(st, A=self.state("A", ro="false")), src)
        self.assertEqual(rep[-1], "rc 0 fails 1", rep)
        self.assertRegex(rep[1], r"^FAIL steamos: the restored --reboot-other boot of slot A isn't the source's: DIFF .*ro")
        rep, _, _ = self.fake("steamos_verify", st, dict(src, **{"source-steamos-other-bootstate.txt": "degraded\nx.service failed\n"}))
        self.assertEqual(rep[-1], "rc 0 fails 0", rep)
        rep, _, _ = self.fake("steamos_verify", st, src, IGNORE_OTHER="1")
        self.assertRegex(rep[1], r"^FAIL .*this-image says B, not A")
        rep, _, _ = self.fake("steamos_verify", st, src, NO_BOOT="1")
        self.assertRegex(rep[1], r"^FAIL steamos: restored: slot A boots by --reboot-other \(no SSH")

    def test_the_dispatch(self):
        with open(os.path.join(HERE, "ht1.sh")) as f:
            s = f.read()
        for want in ("then echo steamos; else echo plain; fi') in", "        steamos) steamos_source || { vm_down \"$gkey\"; return; } ;;",
                     '    steamos_origins "$SRC_MP" source "$R/dumps/src.json"', '        steamos_origins "$DST_MP" restored',
                     "    ! steamos_is || steamos_verify", "    rm -f \"$R/logs/source-steamos\"*"):
            self.assertEqual(s.count(want), 1, want)
        # The records are made while the trees are mounted.
        self.assertLess(s.index('steamos_origins "$SRC_MP"'), s.index('"$T/vm-umount" "$SRC_MP"', s.index('steamos_origins "$SRC_MP"')))
        self.assertIn('"$T/vm-umount" "$DST_MP"', s[s.index('steamos_origins "$DST_MP"'):s.rindex('if python3 "$HERE/judge.py" fs ')])


class DevRootLink(unittest.TestCase):
    """HoltTest2 artix-dinit t2h-20261214T1426-4f5b clementi: udev-trigger's
    /run rule for /dev/root races udevd's 3-second rules check, and the
    restored boot of the same files had no /dev/root.  Only the device both
    dumps mount at /, and only /dev/root: any other link, or /dev/root on
    another device, still counts."""

    judge = Geli.judge
    BASE = ["/dev/disk/by-partuuid/7d118783-03", "/dev/disk/by-uuid/d12ea338-ce14-4c47-90c8-7e72c24a87c6"]

    def guest(self, root_links, root_at=("/",), other_links=()):
        return dump([disk("vda", 16 * GIB, [
            part("vda1", 1, 2048, 2097152, ext4(1 * GIB), links=list(other_links), mounted_at=["/boot"]),
            part("vda2", 2, 2099200, 20971520, ext4(10 * GIB, uuid="11111111-1111-4111-8111-222222222222"),
                 links=list(root_links), mounted_at=list(root_at))])])

    def test_the_restored_boot_without_it(self):
        rc, out = self.judge(self.guest(self.BASE + ["/dev/root"]), self.guest(self.BASE))
        self.assertEqual(rc, 0, out)
        self.assertIn("/dev/root is udev's link", out)
        self.assertIn("storage.disks.0.partitions.1.links.2", out)

    def test_the_source_without_it(self):
        rc, out = self.judge(self.guest(self.BASE), self.guest(self.BASE + ["/dev/root"]))
        self.assertEqual(rc, 0, out)
        self.assertIn("/dev/root is udev's link", out)

    def test_another_link_lost_with_it_still_counts(self):
        rc, out = self.judge(self.guest(self.BASE + ["/dev/root"]), self.guest(self.BASE[:1]))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.disks.0.partitions.1.links.", out)

    def test_not_the_root_device_still_counts(self):
        rc, out = self.judge(self.guest(self.BASE + ["/dev/root"], root_at=("/srv",)), self.guest(self.BASE, root_at=("/srv",)))
        self.assertEqual(rc, 1, out)
        self.assertIn('DIFF storage.disks.0.partitions.1.links.2: "/dev/root" -> "<absent>"', out)

    def test_on_another_device_still_counts(self):
        rc, out = self.judge(self.guest(self.BASE, other_links=["/dev/root"]), self.guest(self.BASE))
        self.assertEqual(rc, 1, out)
        self.assertIn('DIFF storage.disks.0.partitions.0.links.0: "/dev/root" -> "<absent>"', out)



class LvmSeqno(unittest.TestCase):
    """A volume group's seqno (judge.py lvm_seqno_why): load restores it at
    the source's, so the restored system's LVM finds /etc/lvm/backup current
    and writes neither it nor /etc/lvm/archive; before fix/lvm-pv-used every
    group came back one above (HoltTest1 rocky10-lvm 3 -> 4, ubuntu26-luks
    2 -> 3; lvmfix1: 3 -> 3, 2 -> 2).  A group with a thin pool, one the fit
    changed, and a source seqno below close's lvchanges land above."""

    judge = Fit.judge
    good = Fit.good
    bad = Fit.bad

    @staticmethod
    def seqno(d, n, v=0):
        d["storage"]["lvm"]["volume_groups"][v]["seqno"] = n
        return d

    @staticmethod
    def shrunk(src):
        """SRC (lvm_guest) fitted 1 GiB smaller, as Fit.test_lvm_shrink has it."""
        dst = copy.deepcopy(src)
        x = shrink_disk(dst, 0, -GIB)
        fit_part(x, 2, -GIB)["content"]["device_size"] -= GIB
        vg = dst["storage"]["lvm"]["volume_groups"][0]
        vg["physical_volumes"][0]["dev_size_bytes"] -= GIB
        vg["physical_volumes"][0]["pe_count"] -= 256
        root = vg["logical_volumes"][1]
        root["size_bytes"] -= GIB
        root["segments"][0]["extent_count"] -= 256
        vg["logical_volumes"][0]["segments"][0]["stripes"][1] -= 256
        refit_fs(dst["storage"]["dm_devices"][0]["content"], -GIB)
        dst["storage"]["dm_devices"][0]["size_bytes"] -= GIB
        return dst

    def test_equal_passes(self):
        src = lvm_guest()
        dst = copy.deepcopy(src)
        dst["storage"]["lvm"]["volume_groups"][0]["creation_host"] = "ubuntu26-uefi"
        self.good(src, dst)

    def test_one_above_fails(self):
        """main's bko-holt: vgcfgrestore's commit on top of the source's."""
        src = lvm_guest()
        out = self.bad(src, self.seqno(copy.deepcopy(src), 4))
        self.assertIn("DIFF storage.lvm.volume_groups.0.seqno: 3 -> 4", out)
        out = self.bad(src, self.seqno(copy.deepcopy(src), 2))
        self.assertIn("DIFF storage.lvm.volume_groups.0.seqno: 3 -> 2", out)

    def test_bigger_target_unfitted_fails(self):
        """--grow (HT_VARIANT=bigger): nothing fitted, so the seqno is the source's."""
        src = lvm_guest()
        dst = self.seqno(copy.deepcopy(src), 4)
        shrink_disk(dst, 0, GIB)
        out = self.bad(src, dst, "--grow", str(GIB))
        self.assertIn("DIFF storage.lvm.volume_groups.0.seqno: 3 -> 4", out)
        self.assertEqual(out.count("DIFF "), 1, out)

    def test_thin_group_above_ignored(self):
        """vanilla3's vos-root (10 -> 18): lvcreate's commits; below the source's is still a DIFF."""
        src = self.seqno(ThinPoolMade.thin(), 10)
        dst = self.seqno(ThinPoolMade.thin(order=("init", "root", "root-a", "lvol0_pmspare", "root_tmeta", "root_tdata"),
                                           at=(5376, 256, 512), host="ubuntu26-uefi", ids="d"), 18)
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)
        self.assertIn("a group with a thin pool", out)
        rc, out = self.judge(src, self.seqno(copy.deepcopy(src), 9))
        self.assertEqual(rc, 1, out)
        self.assertIn("DIFF storage.lvm.volume_groups.0.seqno: 10 -> 9", out)

    def test_fitted_group_above_ignored(self):
        src = lvm_guest()
        out = self.good(src, self.seqno(self.shrunk(src), 4), "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("a group the fit changed", out)
        self.good(src, self.shrunk(src), "--fit", str(-GIB), "--fit-pct", "10")
        out = self.bad(src, self.seqno(self.shrunk(src), 2), "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("DIFF storage.lvm.volume_groups.0.seqno: 3 -> 2", out)

    def test_fitted_flag_alone_holds_an_unchanged_group(self):
        """--fit with a second group the fit leaves alone: that one is held."""
        src = lvm_guest()
        other = copy.deepcopy(src["storage"]["lvm"]["volume_groups"][0])
        other.update(name="data", id="vguuid-0002", seqno=5, physical_volumes=[], logical_volumes=[])
        src["storage"]["lvm"]["volume_groups"].append(other)
        dst = self.seqno(self.shrunk(src), 4)
        self.good(src, dst, "--fit", str(-GIB), "--fit-pct", "10")
        out = self.bad(src, self.seqno(dst, 6, 1), "--fit", str(-GIB), "--fit-pct", "10")
        self.assertIn("DIFF storage.lvm.volume_groups.1.seqno: 5 -> 6", out)
        self.assertEqual(out.count("DIFF "), 1, out)

    def test_small_source_seqno_floor(self):
        """A read-only LV's lvchange and vgcfgrestore's commit: seqno 1 can't be kept, 2 is load's."""
        src = self.seqno(lvm_guest(), 1)
        src["storage"]["lvm"]["volume_groups"][0]["logical_volumes"][0]["status"] = ["READ", "VISIBLE"]
        out = self.good(src, self.seqno(copy.deepcopy(src), 2))
        self.assertIn("below vgcfgrestore's commit and close's 1 lvchange(s)", out)
        out = self.bad(src, self.seqno(copy.deepcopy(src), 3))
        self.assertIn("DIFF storage.lvm.volume_groups.0.seqno: 1 -> 3", out)
        # A writable LV makes no commit: 1 is kept.
        src["storage"]["lvm"]["volume_groups"][0]["logical_volumes"][0]["status"] = ["READ", "WRITE", "VISIBLE"]
        self.bad(src, self.seqno(copy.deepcopy(src), 2))


class LuksFormatId(unittest.TestCase):
    """A LUKS header's content.format_id (probe/luks.rs, a hash of the salt
    luksFormat wrote once): load's luksFormat makes another, so it differs
    where load made the container anew; a header the source's dump kept
    (storage.luks_headers) comes back with the source's, and is compared."""

    SRC = os.path.join(os.path.dirname(os.path.dirname(HERE)), "holt", "tests", "corpus", "debian13-stack", "src.json")
    judge = Fit.judge

    def pair(self, a, b, kept=False):
        with open(self.SRC) as f:
            src = json.load(f)
        dst = copy.deepcopy(src)
        n = 0
        for d, v in ((src, a), (dst, b)):
            for m in d["storage"]["md_arrays"]:
                if isinstance(m.get("content"), dict) and m["content"].get("type") == "crypto_LUKS":
                    m["content"]["format_id"] = v
                    n += 1
            if kept:
                d["storage"]["luks_headers"] = [{"device": m["name"], "file": f"luks2-header-{m['name']}.img", "sha256": "ab" * 32}
                                                for m in d["storage"]["md_arrays"]
                                                if isinstance(m.get("content"), dict) and m["content"].get("type") == "crypto_LUKS"]
        self.assertGreater(n, 0)
        return src, dst

    def test_made_anew_is_ignored(self):
        rc, out = self.judge(*self.pair("1" * 16, "2" * 16))
        self.assertEqual(rc, 0, out)
        self.assertIn("which luksFormat made a LUKS header", out)
        self.assertNotIn("DIFF ", out)

    def test_an_older_dump_without_it(self):
        src, dst = self.pair("1" * 16, "2" * 16)
        for m in src["storage"]["md_arrays"]:
            if isinstance(m.get("content"), dict):
                m["content"].pop("format_id", None)
        rc, out = self.judge(src, dst)
        self.assertEqual(rc, 0, out)

    def test_a_kept_header_is_compared(self):
        rc, out = self.judge(*self.pair("1" * 16, "2" * 16, kept=True))
        self.assertEqual(rc, 1, out)
        self.assertRegex(out, r'DIFF storage\.md_arrays\.\d+\.content\.format_id: "1{16}" -> "2{16}"')
        rc, out = self.judge(*self.pair("1" * 16, "1" * 16, kept=True))
        self.assertEqual(rc, 0, out)


class Ucfde(unittest.TestCase):
    """uc24-fde's cell c (docs/design/ubuntu-core.md): judge.py's ucfde-* forms, and ht1.sh's
    `# t2-only: uc24-fde` blocks round them."""

    DATA, SAVE = "b93c93b3-cf55-40e1-9972-c5b49656a810", "0c5d7a54-93e1-4d0c-8a55-1d5a2f2b7c11"
    KEYSHA = "5e" * 32
    TPM = f'2026/11/14 12:50:23.074441 secboot_sb.go:394: successfully activated encrypted device "/dev/disk/by-uuid/{DATA}" with TPM'
    LIST = ("Name          Version          Rev    Tracking       Publisher    Notes\n"
            "core24        20261022         2307   latest/stable  canonical**  base\n"
            "hello         2.10             42     latest/beta    canonical**  disabled\n"
            "hello         2.10.1           29     latest/beta    canonical**  -\n"
            "snapd         2.78             28332  latest/stable  canonical**  snapd")
    SECTIONS = {
        "cmdline": "snapd_recovery_mode=run console=ttyS0,115200n8 console=tty1 panic=-1",
        "secure-boot": "1", "luks-data": DATA, "luks-save": SAVE,
        "mounts": "data /dev/mapper/ubuntu-data-d9aafd94-300b-47a3-80d6-3bd7728b19e3\nubuntu-save /dev/mapper/ubuntu-save-b9be1756-7627-43fb-8b11-565b6e6eb1a4",
        "journal": TPM,
        "unlocked.json": '{"ubuntu-data":{"unlock-state":"unlocked","unlock-key":"run"},"ubuntu-boot":{},"ubuntu-save":{"unlock-state":"unlocked","unlock-key":"run"}}\n',
        "degraded.json": "absent", "snap-list": LIST,
        "snap-recovery": "Label         Brand        Model                 Notes\n20240603      canonical**  ubuntu-core-24-amd64  current,default-recovery\nbko-20261114  canonical**  ubuntu-core-24-amd64  -",
        "modeenv": "mode=run\ncurrent_recovery_systems=20240603,bko-20261114\ncurrent_kernels=pc-kernel_3908.snap",
        "mark-data": "uc24-fde data 2026-11-14T12:49:52Z", "mark-save": "uc24-fde save 2026-11-14T12:49:52Z",
        "recovery-keys": f"recovery {KEYSHA}\nall {'6f' * 32}"}
    SERIAL = ("BdsDxe: starting Boot0007\r\n[    0.000000] Command line: snapd_recovery_mode=run console=ttyS0,115200n8 console=tty1 panic=-1\r\n"
              "[    0.011476] Kernel command line: snapd_recovery_mode=run console=ttyS0,115200n8\r\n"
              "[    1.8] systemd[1]: Started systemd-ask-password-console.path - Dispatch Password Requests to Console Directory Watch.\r\nPress enter to configure.\r\n")

    def run_form(self, form, *files, args=()):
        """FORM over FILES' texts, then ARGS: (exit status, its lines)."""
        with tempfile.TemporaryDirectory() as t:
            ps = []
            for i, text in enumerate(files):
                ps.append(os.path.join(t, f"f{i}"))
                with open(ps[-1], "w", newline="") as f:
                    f.write(text)
            head = ["source"] if form == "ucfde-boot-source" else ["restored"] if form == "ucfde-boot" else []
            r = subprocess.run([sys.executable, "-I", JUDGE, form.replace("-source", ""), *head, *ps, *args], capture_output=True, text=True)
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout.splitlines()

    def rec(self, end=True, **over):
        s = dict(self.SECTIONS, **{k.replace("_", "-"): v for k, v in over.items()})
        s = {k.replace("-json", ".json"): v for k, v in s.items()}
        return "".join(f"== {k}\n{v}\n" for k, v in s.items() if v is not None) + ("== end\n" if end else "")

    def test_an_unattended_boot(self):
        rc, out = self.run_form("ucfde-boot", self.rec(), self.SERIAL)
        self.assertEqual((rc, len(out)), (0, 2), out)
        self.assertRegex(out[0], r"^PASS cell c: the restored disk booted in run mode, in one kernel boot")
        self.assertRegex(out[1], rf"^PASS cell c: the restored disk unlocked unattended: .*ubuntu-data \({self.DATA}\) opened with the TPM's key")
        rc, out = self.run_form("ucfde-boot-source", self.rec(), self.SERIAL)
        self.assertEqual((rc, [x[:26] for x in out]), (0, ["PASS uc24-fde: the source "] * 2), out)

    def test_not_run_mode(self):
        recover = self.SECTIONS["cmdline"].replace("=run", "=recover")
        rc, out = self.run_form("ucfde-boot", self.rec(cmdline=recover), self.SERIAL.replace("mode=run", "mode=recover"))
        self.assertEqual(rc, 1)
        self.assertRegex(out[0], "^FAIL cell c: the restored disk didn't boot straight to run mode: snapd_recovery_mode is recover")
        # Run mode at the second try only (a first boot that couldn't unlock).
        rc, out = self.run_form("ucfde-boot", self.rec(), self.SERIAL * 2)
        self.assertRegex(out[0], "^FAIL .* 2 kernel boots run, run$")
        # A serial log that says nothing is no evidence.
        rc, out = self.run_form("ucfde-boot", self.rec(), "")
        self.assertEqual((rc, out[0].split()[0]), (1, "HARNESS"), out)

    def test_a_key_asked_for_or_no_evidence_fails(self):
        fallback = self.TPM.replace("with TPM", "using a fallback activation method")
        cases = {
            "ask for a key: Please enter the recovery key": ({}, self.SERIAL + "Please enter the recovery key for disk /dev/disk/by-partuuid/x: \r\n"),
            "ask for a key: \\W*Please enter passphrase": ({}, self.SERIAL + "\U0001f510 Please enter passphrase for disk x:\r\n"),
            "no line that the TPM's key opened": ({"journal": ""}, self.SERIAL),
            "its journal: .*fallback activation": ({"journal": fallback}, self.SERIAL),
            "its journal: .*Error with keyslot": ({"journal": 'Error with keyslot "external:legacy"\n' + self.TPM}, self.SERIAL),
            "its journal: Enter recovery key for": ({"journal": "Enter recovery key for QEMU (ubuntu-data-enc) (/dev/vda5):\n" + self.TPM}, self.SERIAL),
            "not ubuntu-data": ({"journal": self.TPM.replace(self.DATA, self.SAVE)}, self.SERIAL),
            "left no unlocked.json": ({"unlocked_json": "absent"}, self.SERIAL),
            "unlocked.json can't be read": ({"unlocked_json": "{"}, self.SERIAL),
            "ubuntu-save was opened by the recovery key": ({"unlocked_json": '{"ubuntu-data":{"unlock-key":"run"},"ubuntu-save":{"unlock-key":"recovery"}}'}, self.SERIAL),
            "ubuntu-save was opened by the none named key": ({"unlocked_json": '{"ubuntu-data":{"unlock-key":"run"},"ubuntu-save":{}}'}, self.SERIAL),
            "left a degraded.json": ({"degraded_json": "{}"}, self.SERIAL),
            "/run/mnt/ubuntu-save is /dev/vda4": ({"mounts": "data /dev/mapper/ubuntu-data-x\nubuntu-save /dev/vda4"}, self.SERIAL),
            "UUIDs weren't found": ({"luks_save": ""}, self.SERIAL),
        }
        for want, (over, serial) in cases.items():
            with self.subTest(want):
                rc, out = self.run_form("ucfde-boot", self.rec(**over), serial)
                self.assertEqual((rc, len(out), out[0][:5]), (1, 2, "PASS "), out)
                self.assertRegex(out[1], "^FAIL cell c: the restored disk didn't unlock unattended by its TPM: .*" + want)
                self.assertRegex(self.run_form("ucfde-boot-source", self.rec(**over), serial)[1][1], "^HARNESS uc24-fde: the source")

    def test_a_record_cut_short(self):
        for form, files in (("ucfde-boot", (self.rec(end=False), self.SERIAL)), ("ucfde-same", ("", self.rec())), ("ucfde-revert", ("",))):
            rc, out = self.run_form(form, *files, args=[self.KEYSHA] if form == "ucfde-same" else ())
            self.assertEqual((rc, len(out)), (1, 1), out)
            self.assertRegex(out[0], r"^HARNESS uc24-fde: the record f0: it isn't whole")

    def test_the_same_as_the_source(self):
        # (The time in the journal and the mapper names are each boot's own.)
        dst = self.rec(journal=self.TPM.replace("12:50:23.074441", "13:01:02.1"), mounts="data /dev/mapper/ubuntu-data-x\nubuntu-save /dev/mapper/ubuntu-save-y")
        rc, out = self.run_form("ucfde-same", self.rec(), dst, args=[self.KEYSHA])
        self.assertEqual((rc, len(out)), (0, 8), out)
        self.assertTrue(all(x.startswith("PASS cell c: ") for x in out), out)
        self.assertNotIn(self.KEYSHA, "\n".join(out))

    def test_each_difference_fails(self):
        s = self.SECTIONS
        for k, v, want in (("snap_list", s["snap-list"].replace(" 42 ", " 41 "), "snap list --all"),
                           ("snap_recovery", s["snap-recovery"].rsplit("\n", 1)[0], "snap recovery"),
                           ("modeenv", s["modeenv"].replace("3908", "1803"), "modeenv"),
                           ("mark_data", "uc24-fde data 2026-11-15T12:49:52Z", "ubuntu-data's bko-mark"),
                           ("mark_save", "cat: /run/mnt/ubuntu-save/bko-mark: No such file or directory", "ubuntu-save's bko-mark"),
                           ("recovery_keys", f"recovery {'7a' * 32}\nall {'6f' * 32}", "snap recovery --show-keys"),
                           ("recovery_keys", "no recovery key in its output", "snap recovery --show-keys"),
                           ("secure_boot", "0", "Secure Boot"),
                           ("unlocked_json", "absent", "how its volumes were opened")):
            with self.subTest(k):
                rc, out = self.run_form("ucfde-same", self.rec(), self.rec(**{k: v}), args=[self.KEYSHA])
                bad = [x for x in out if not x.startswith("PASS ")]
                self.assertEqual((rc, len(bad)), (1, 1), out)
                self.assertTrue(bad[0].startswith(f"FAIL cell c: {want}"), bad)
                # Missing on both sides, it was compared with nothing.
                if k not in ("snap_list", "modeenv", "mark_data") and v != f"recovery {'7a' * 32}\nall {'6f' * 32}":
                    rc, out = self.run_form("ucfde-same", self.rec(**{k: ""}), self.rec(**{k: ""}), args=[self.KEYSHA])
                    self.assertEqual((rc, [x.split()[0] for x in out if not x.startswith("PASS ")]), (1, [] if k == "unlocked_json" else ["HARNESS"]) if k != "unlocked_json" else (rc, []), out)
        # Both have the same key, but not the guest's key file's.
        rc, out = self.run_form("ucfde-same", self.rec(), self.rec(), args=["00" * 32])
        self.assertRegex("\n".join(out), "(?m)^HARNESS cell c: snap recovery --show-keys .*isn't the one in the guest's key file$")

    def test_the_snaps_in_another_order(self):
        """snapd's order of a snap's revisions isn't fixed; every line, and how often, is held."""
        lines = self.LIST.splitlines()
        moved = "\n".join([lines[0], lines[1], lines[3], lines[2], *lines[4:]])
        rc, out = self.run_form("ucfde-same", self.rec(), self.rec(snap_list=moved), args=[self.KEYSHA])
        self.assertEqual((rc, len(out)), (0, 8), out)
        self.assertRegex(out[0], r"^PASS cell c: snap list --all .* is the source's: 5 lines, in another order")
        for what, text, want in (("missing", "\n".join([lines[0], lines[1], lines[3], *lines[4:]]), "-hello         2.10  .*disabled"),
                                 ("extra", moved + "\nzz            1                1      latest/stable  x             -", r"\+zz "),
                                 ("twice", moved + "\n" + lines[4], r"\+snapd "),
                                 ("one for another", "\n".join([lines[0], lines[1], lines[3], lines[3], lines[4]]), r"-hello         2\.10  .* \| \+hello         2\.10\.1"),
                                 ("Notes", "\n".join([lines[0], lines[1], lines[3] + ",disabled", lines[2].replace("disabled", "-"), lines[4]]), r"\+hello .*-,disabled")):
            with self.subTest(what):
                rc, out = self.run_form("ucfde-same", self.rec(), self.rec(snap_list=text), args=[self.KEYSHA])
                self.assertEqual((rc, [x[:4] for x in out].count("FAIL")), (1, 1), out)
                self.assertRegex(out[0], "^FAIL cell c: snap list --all .*" + want)
        # Every other section is held in its order.
        m = self.SECTIONS["modeenv"].splitlines()
        rc, out = self.run_form("ucfde-same", self.rec(), self.rec(modeenv="\n".join([m[0], m[2], m[1]])), args=[self.KEYSHA])
        self.assertRegex("\n".join(out), "(?m)^FAIL cell c: modeenv .*the same lines in another order$")

    # --- the dumps' comparison: the opened volumes by role ---
    ODATA, OSAVE = "ubuntu-data-bc000000-0000-4000-8000-000000000002", "ubuntu-save-bc000000-0000-4000-8000-000000000001"
    NDATA, NSAVE = "ubuntu-data-2d28575f-0526-4a35-beb4-c91c7fc899ce", "ubuntu-save-a15f8564-8661-49b0-bc9d-076f2e047a44"

    def dumps(self, change=lambda d: None, guest="uc24-fde"):
        """The corpus's GUEST against itself with the next boot's names, then CHANGE of that: (exit status, output)."""
        with open(os.path.join(HERE, "../../holt/tests/corpus", guest, "src.json")) as f:
            text = f.read()
        dst = json.loads(text.replace(self.ODATA, self.NDATA).replace(self.OSAVE, self.NSAVE))
        change(dst)
        with tempfile.TemporaryDirectory() as t:
            for n, x in (("src.json", text), ("dst.json", json.dumps(dst))):
                with open(os.path.join(t, n), "w") as f:
                    f.write(x)
            r = subprocess.run([sys.executable, "-I", JUDGE, os.path.join(t, "src.json"), os.path.join(t, "dst.json")], capture_output=True, text=True)
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout

    def test_the_dumps_with_another_boot_s_names(self):
        rc, out = self.dumps()
        self.assertEqual(rc, 0, out)
        self.assertRegex(out, "(?m)^Ubuntu Core's opened volumes compared by role.*: "
                         f"source {self.ODATA} as ubuntu-data-<opened>, {self.OSAVE} as ubuntu-save-<opened>; "
                         f"restored {self.NDATA} as ubuntu-data-<opened>, {self.NSAVE} as ubuntu-save-<opened>$")
        self.assertRegex(out, r"(?m)^0 differences, ")
        # The unencrypted guest opens none: nothing is said or done.
        rc, out = self.dumps(guest="uc24")
        self.assertEqual(rc, 0, out)
        self.assertNotIn("Ubuntu Core's opened volumes", out)

    def test_the_names_hide_no_real_difference(self):
        def swap(d):   # (every record of the two names swapped, but not the LUKS UUIDs, labels or devices)
            x = json.loads(json.dumps(d).replace(self.NDATA, "@").replace(self.NSAVE, self.NDATA).replace("@", self.NSAVE))
            d.clear()
            d.update(x)

        def swap_opened(d):
            p = {p["role"]: p["luks"] for p in d["boot"]["snapcore"]["partitions"] if p["luks"]}
            p["data"]["opened_as"], p["save"]["opened_as"] = p["save"]["opened_as"], p["data"]["opened_as"]

        def mount(target, source):
            def f(d):
                m = [m for m in d["storage"]["mounts"] if m["target"] == target]
                self.assertEqual(len(m), 1)
                m[0]["source"] = source
            return f

        def luks_uuid(d):
            dm = next(x["dm"] for x in d["storage"]["dm_devices"] if x["dm"]["dm_name"] == self.NDATA)
            dm["dm_uuid"] = "CRYPT-LUKS2-" + "f" * 32 + "-" + self.NDATA

        def opened(name):
            def f(d):
                next(p for p in d["boot"]["snapcore"]["partitions"] if p["role"] == "data")["luks"]["opened_as"] = name
            return f
        stray = "ubuntu-data-11111111-2222-4333-8444-555555555555"
        for what, change, want in (
                ("roles swapped everywhere", swap, r"boot\.snapcore\.partitions\.\d\.luks\.opened_as: "),
                ("roles swapped in opened_as", swap_opened, r"storage\.dm_devices\.\d\.dm\.dm_name: "),
                ("data's mount from save's name", mount("/run/mnt/data", "/dev/mapper/" + self.NSAVE), r'storage\.mounts\.\d+\.source: "/dev/mapper/ubuntu-data-<opened>" -> "/dev/mapper/ubuntu-save-<opened>"'),
                ("one stray mount source", mount("/run/mnt/data", "/dev/mapper/" + stray), r"storage\.mounts\.\d+\.source: .*" + stray),
                ("the source's own name on the restored disk", mount("/run/mnt/data", "/dev/mapper/" + self.ODATA), r"storage\.mounts\.\d+\.source: .*" + self.ODATA),
                ("a LUKS UUID in dm_uuid", luks_uuid, r"storage\.dm_devices\.\d\.dm\.dm_uuid: .*-f{32}-ubuntu-data-<opened>"),
                ("opened_as another name than the mapper's", opened(stray), r"storage\.dm_devices\.\d\.dm\.dm_name: "),
                ("opened_as no name of snapd's", opened("cryptdata"), r"boot\.snapcore\.partitions\.\d\.luks\.opened_as: .*cryptdata"),
                ("opened_as gone", opened(None), r"boot\.snapcore\.partitions\.\d\.luks\.opened_as: .* -> null")):
            with self.subTest(what):
                rc, out = self.dumps(change)
                self.assertEqual(rc, 1, out)
                self.assertRegex(out, "(?m)^DIFF " + want)
        # One stray source is one difference: the other fields are still the source's.
        self.assertRegex(self.dumps(mount("/run/mnt/data", "/dev/mapper/" + stray))[1], "(?m)^1 differences, ")

    def test_dm_devices_numbered_the_other_way(self):
        """dm-0 and dm-1 the other way round is the same machine still (dm_by_name, as for
        every guest), and no way to hide a volume opened from the other's container."""
        def renumber(d):
            x = json.loads(json.dumps(d).replace("dm-0", "@").replace("dm-1", "dm-0").replace("@", "dm-1"))
            x["storage"]["dm_devices"].sort(key=lambda v: v["name"])
            d.clear()
            d.update(x)
        rc, out = self.dumps(renumber)
        self.assertEqual(rc, 0, out)
        self.assertIn("device-mapper devices compared by name", out)

        def crossed(d):
            renumber(d)
            u = [x["dm"] for x in d["storage"]["dm_devices"]]
            u[0]["dm_uuid"], u[1]["dm_uuid"] = u[1]["dm_uuid"], u[0]["dm_uuid"]
        rc, out = self.dumps(crossed)
        self.assertEqual(rc, 1, out)
        self.assertRegex(out, r"(?m)^DIFF storage\.dm_devices\.\d\.dm\.dm_uuid: ")

    REVERT = ("== before\nName   Version  Rev  Tracking     Publisher    Notes\nhello  2.10     42   latest/beta  canonical**  disabled\nhello  2.10.1   29   latest/beta  canonical**  -\n"
              "== offline\n== revert\nhello reverted to 2.10\nexit 0\n"
              "== after\nName   Version  Rev  Tracking     Publisher    Notes\nhello  2.10     42   latest/beta  canonical**  -\nhello  2.10.1   29   latest/beta  canonical**  disabled\n"
              "== current\n42\nbko hello revision 42\n== run\nHello, world!\nexit 0\n== end\n")

    def test_revert(self):
        rc, out = self.run_form("ucfde-revert", self.REVERT)
        self.assertEqual((rc, len(out)), (0, 1), out)
        self.assertRegex(out[0], "^PASS cell c: snap revert hello works offline: revision 29 to 42")
        before, after = re.findall(r"== (?:before|after)\n(.*?)(?===)", self.REVERT, re.S)
        for a, b, kind, want in (("== offline\n", "== offline\na route to 1.1.1.1\n", "HARNESS", "wasn't offline"),
                                 ("hello reverted to 2.10\nexit 0", "error: cannot revert\nexit 1", "FAIL", "it failed: error: cannot revert"),
                                 (after, before, "FAIL", r"active after it: 29 \(before: 29\)"),
                                 ("== current\n42", "== current\n29", "FAIL", "/var/snap/hello/current is 29"),
                                 ("\nbko hello revision 42", "\ncat: No such file", "FAIL", "not revision 42's data")):
            with self.subTest(want):
                rc, out = self.run_form("ucfde-revert", self.REVERT.replace(a, b))
                self.assertEqual((rc, len(out)), (1, 1), out)
                self.assertRegex(out[0], f"^{kind} .*{want}")

    @unittest.skipUnless(shutil.which("qemu-img"), "no qemu-img")
    def test_headers(self):
        import struct
        import uuid
        size, parts = 65536, (("ubuntu-seed", 2048, 4095), ("ubuntu-save", 4096, 6143), ("ubuntu-data", 6144, 8191))
        with tempfile.TemporaryDirectory() as t:
            share = os.path.join(t, "share")
            os.mkdir(share)
            raw = bytearray(5 * MIB)
            raw[512:1024] = (b"EFI PART" + bytes(64) + struct.pack("<QII", 2, 128, 128)).ljust(512, b"\0")
            hdrs = []
            for i, (name, first, last) in enumerate(parts):
                raw[1024 + i * 128:1152 + i * 128] = uuid.uuid4().bytes + uuid.uuid4().bytes + struct.pack("<QQQ", first, last, 0) + name.encode("utf-16-le").ljust(72, b"\0")
                if name != "ubuntu-seed":
                    h = (b"LUKS\xba\xbe\x00\x02" + name.encode()).ljust(size, b"\x5a")
                    raw[first * 512:first * 512 + size] = h
                    with open(os.path.join(share, f"luks2-header-{name}.img"), "wb") as f:
                        f.write(h)
                    hdrs.append({"label": name + "-enc", "file": f"luks2-header-{name}.img", "bytes": size, "sha256": hashlib.sha256(h).hexdigest()})

            def judge(data=raw, dump=hdrs):
                with open(os.path.join(t, "raw"), "wb") as f:
                    f.write(data)
                with open(os.path.join(t, "src.json"), "w") as f:
                    json.dump({"storage": {"luks_headers": dump}}, f)
                subprocess.run(["qemu-img", "convert", "-f", "raw", "-O", "qcow2", os.path.join(t, "raw"), os.path.join(t, "d.qcow2")], check=True)
                r = subprocess.run([sys.executable, "-I", JUDGE, "ucfde-headers", os.path.join(t, "src.json"), share, os.path.join(t, "d.qcow2"), t], capture_output=True, text=True)
                self.assertEqual(r.stderr, "")
                self.assertEqual(sorted(os.listdir(t)), ["d.qcow2", "raw", "share", "src.json"])   # (no header left behind)
                return r.returncode, r.stdout
            rc, out = judge()
            self.assertEqual(rc, 0, out)
            self.assertRegex(out, "^PASS cell c: both LUKS2 headers on the restored disk, read before its first boot, are the source's byte for byte: ubuntu-data 65536 bytes")
            one = bytearray(raw)
            one[4096 * 512 + 40000] ^= 1
            self.assertEqual(judge(one), (1, "FAIL cell c: the restored disk's LUKS2 headers aren't the source's: ubuntu-save's differs in 1 of 65536 bytes, first at 40000\n"))
            self.assertRegex(judge(bytes(5 * MIB))[1], "^HARNESS .*no GPT$")
            self.assertRegex(judge(dump=hdrs[:1])[1], "^HARNESS .*kept the LUKS2 headers of ubuntu-save-enc, not of")
            self.assertRegex(judge(dump=[dict(hdrs[0], sha256="0" * 64), hdrs[1]])[1], "^HARNESS .*ubuntu-save's kept LUKS2 header file isn't the one the dump recorded")

    def test_vars(self):
        def store(**over):
            return json.dumps({"version": 2, "variables": [{"name": n, "guid": "g", "attr": 7, "data": over.get(n, "00")}
                                                          for n in ("PK", "KEK", "db", "dbx", "SbatLevel", "SecureBootEnable", "MTC")]})
        self.assertEqual(self.run_form("ucfde-vars", store(), store(MTC="01")), (0, ["PK, KEK, db, dbx, SbatLevel, SecureBootEnable as in the guest's store"]))
        self.assertEqual(self.run_form("ucfde-vars", store(), store(dbx="01")), (0, ["PK, KEK, db, SbatLevel, SecureBootEnable as in the guest's store; CHANGED: dbx"]))

    # --- ht1.sh's side ---
    @staticmethod
    def ht1():
        with open(os.path.join(HERE, "ht1.sh")) as f:
            return f.read()

    def bash(self, script, **env):
        return subprocess.run(["bash", "-c", "set -uo pipefail\n" + script], capture_output=True, text=True, env={"PATH": os.environ["PATH"], **env})

    def test_every_block_is_this_guest_s(self):
        """Each block of ht1.sh's does nothing without UCFDE, which only uc24-fde sets, and no
        line outside the blocks has any of it."""
        t = self.ht1()
        blocks = re.findall(r"^# t2-only: uc24-fde\n(.*?)^# t2-only-end\n", t, re.M | re.S)
        self.assertGreater(len(blocks), 10)
        self.assertNotIn("ucfde", re.sub(r"^# t2-only: uc24-fde\n.*?^# t2-only-end\n", "", t, flags=re.M | re.S).lower())
        for b in blocks:
            code = [x for x in b.splitlines() if not x.lstrip().startswith("#")]
            if code[0].startswith("    "):   # (inside a phase)
                self.assertEqual([x for x in code if not x.startswith("    [[ -z ${UCFDE:-} ]] || ")], [], b)

    def test_its_tpm_store_and_refusals(self):
        t = self.ht1()
        blocks = re.findall(r"^# t2-only: uc24-fde\n(.*?)^# t2-only-end\n", t, re.M | re.S)
        first = next(b for b in blocks if '\nUCFDE=""\n' in b)
        key = next(b for b in blocks if 'ckey=""' in b)
        with tempfile.TemporaryDirectory() as d:
            os.mkdir(os.path.join(d, "tpm"))
            digits = "-".join(["01234"] * 8)
            good = {"tpm/tpm2-00.permall": "x", "uefi-vars.fd": "v", "recovery-key": digits}

            def go(files, guest="uc24-fde", **env):
                for n in good:
                    p = os.path.join(d, n)
                    if os.path.exists(p):
                        os.unlink(p)
                for n, x in files.items():
                    with open(os.path.join(d, n), "w") as f:
                        f.write(x)
                return self.bash(f"""G={guest} GD={d} GTPM= GVFROM= VARIANT=${{V:-}} RF_VARIANT= JSON_RUN= RESCUE= ROLOG=
swtpm() {{ :; }}
{first}
gpass=; [[ ! -f $GD/recovery-key ]] || gpass=$GD/recovery-key; ckey=$gpass
{key}
echo "[$UCFDE] $GTPM $GVFROM ckey=[$ckey]" """, **env)
            p = go(good)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, f"[1] {d}/tpm {d}/uefi-vars.fd ckey=[]\n", ""))
            p = go(good, guest="gnomeos51-tpm")
            self.assertEqual((p.returncode, p.stdout), (0, f"[]   ckey=[{d}/recovery-key]\n"), p.stderr)
            for n, want in (("tpm/tpm2-00.permall", "no TPM state"), ("uefi-vars.fd", "no variable store"), ("recovery-key", "no recovery key on")):
                p = go({k: v for k, v in good.items() if k != n})
                self.assertEqual((p.returncode, p.stdout), (2, ""))
                self.assertIn(want, p.stderr)
            p = go(dict(good, **{"recovery-key": digits + "9"}))
            self.assertEqual(p.returncode, 2)
            self.assertIn("isn't a recovery key", p.stderr)
            self.assertNotIn("01234", p.stderr)
            for env in ({"V": "oneshot"}, {"HT_REFORMAT": "/=xfs"}, {"HT_SOURCE_PREP": "/x"}):
                self.assertIn("a plain run only", go(good, **env).stderr)

    FAKE = r'''
R=$1 HERE=$2 S=$1/share gpass=$1/key gkey=k fails=0 hfails=0 HARNESS_WHY= dst=("$1/dst.qcow2"); mkdir -p "$R/logs" "$S" "$R/tmp"
say() { echo "$*" >> "$R/report.txt"; }; ok() { say "PASS $*"; }; bad() { say "FAIL $*"; fails=$((fails + 1)); }; harness() { bad "HARNESS $*"; }
python3() { [[ $1 == -c ]] && { command python3 "$@"; return; }; printf "$SAYS"; return "${RC:-0}"; }
eval "$(sed -n '/^ucfde_judge() {/,/^}$/p; /^ucfde_same_machine() {/,/^}$/p; /^ucfde_key() {/,/^}$/p' "$HERE/ht1.sh")"
'''

    def fake(self, script, **env):
        with tempfile.TemporaryDirectory() as t:
            p = subprocess.run(["bash", "-c", "set -uo pipefail" + self.FAKE + script, "fake", t, HERE], capture_output=True, text=True,
                               env={"PATH": os.environ["PATH"], "SAYS": "", **env})
            with open(os.path.join(t, "report.txt")) as f:
                return p.stdout, f.read().splitlines()

    def test_a_judge_that_says_nothing_never_passes(self):
        for says, rc, want in ((r"PASS a\nPASS b\n", 0, ["PASS a", "PASS b"]), (r"PASS a\nFAIL b\n", 1, ["PASS a", "FAIL b"]), (r"HARNESS b\n", 1, ["FAIL HARNESS b"])):
            self.assertEqual(self.fake("ucfde_judge x ucfde-boot", SAYS=says, RC=str(rc))[1], want)
        for says, rc in (("", 0), (r"Traceback\nKeyError\n", 1), (r"PASS a\nTraceback\n", 1), (r"FAIL a\n", 0)):
            rep = self.fake("ucfde_judge x ucfde-boot", SAYS=says, RC=str(rc))[1]
            self.assertRegex(rep[-1], "^FAIL HARNESS uc24-fde: judge.py ucfde-boot exits", (says, rc))

    def test_the_restored_boot_s_tpm_and_store_are_the_source_s_as_it_left_them(self):
        out, _ = self.fake('''say x; mkdir "$R/source.tpm"; echo left > "$R/source.tpm/tpm2-00.permall"; echo vars > "$R/source-vars.fd"; chmod 400 "$R/source-vars.fd"
ucfde_same_machine; echo $?; cat "$R/restored-same.tpm/tpm2-00.permall" "$R/restored-same-vars.fd"; echo more >> "$R/restored-same-vars.fd"; cat "$R/source-vars.fd"''')
        self.assertEqual(out, "0\nleft\nvars\nvars\n")
        out, rep = self.fake("ucfde_same_machine; echo $?")
        self.assertEqual(out, "1\n")
        self.assertRegex(rep[0], "^FAIL HARNESS cell c: no copy of the TPM")

    def test_the_key_file(self):
        """The digits go in on stdin only, and 16 bytes must come out."""
        # (macOS's stat has no -c: only there, a stand-in for the one form used.)
        stub = r'''stat -c %s / >/dev/null 2>&1 || stat() { [[ $# == 3 && "$1 $2" == "-c %s" ]] && wc -c < "$3" | tr -d ' '; }
say x; echo 11111-22222 > "$gpass"; printf '#!/bin/sh\necho "$*" >> %s/argv; cat > /dev/null; head -c %s /dev/zero > "$2"\n' "$R" "$N" > "$S/bko-holt"; chmod +x "$S/bko-holt"
echo digits > "$S/passphrase"; ucfde_key; echo $?; [[ ! -e $S/passphrase ]] || stat -c %s "$S/passphrase"; grep -c 11111 "$R/argv" "$R/report.txt" "$R"/logs/* | sed 's/.*://' | sort -u'''
        out, rep = self.fake(stub, N="16")
        self.assertEqual((out, rep), ("0\n16\n0\n", ["x"]))
        out, rep = self.fake(stub, N="15")
        self.assertEqual(out, "1\n0\n")
        self.assertRegex(rep[-1], "^FAIL bko-holt recovery-key-file")


if __name__ == "__main__":
    unittest.main(verbosity=2)
