"""HT_TARGET_BUS=nvme (ht1.sh's "# t2-only: target-bus" blocks) and cmp-bus.py: a guest's
virtio disk restored onto an NVMe disk (testvm/holttest1d/README.md, "Comparison runs").
No VM, no root, no host."""

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import test_ht1_cmp as cmp

HT1, TOOL = cmp.HT1, cmp.HOLT / "cmp-bus.py"
VIRTIO = {"name": "vda", "path": "/dev/vda", "devno": "253:0", "size_bytes": 1 << 30, "model": None, "vendor": "0x1af4", "serial": "S1",
          "wwid": None, "firmware_revision": None, "transport": "virtio", "rotational": True,
          "links": ["/dev/disk/by-diskseq/2", "/dev/disk/by-id/virtio-S1"],
          "partitions": [{"name": "vda1", "path": "/dev/vda1", "devno": "253:1", "number": 1,
                          "links": ["/dev/disk/by-id/virtio-S1-part1", "/dev/disk/by-uuid/U1"]}]}
NVME = {"name": "nvme0n1", "path": "/dev/nvme0n1", "devno": "259:0", "size_bytes": 1 << 30, "model": "QEMU NVMe Ctrl", "vendor": None, "serial": "S1",
        "wwid": "nvme.1b36", "firmware_revision": "11.1.4", "transport": "nvme", "rotational": False,
        "links": ["/dev/disk/by-diskseq/9", "/dev/disk/by-id/nvme-QEMU_NVMe_Ctrl_S1", "/dev/disk/by-path/pci-0000:00:03.0-nvme-1"],
        "partitions": [{"name": "nvme0n1p1", "path": "/dev/nvme0n1p1", "devno": "259:1", "number": 1,
                        "links": ["/dev/disk/by-id/nvme-QEMU_NVMe_Ctrl_S1-part1", "/dev/disk/by-uuid/U1"]}]}


def dump(disk, part, options="rw,compress=zstd:1,discard=async", **more):
    return {"storage": {"topology": {f"{disk['name']} (disk, 1 GiB, gpt)": {f"{part} (partition, 1 GiB) btrfs on /": {}}}, "disks": [disk],
                        "mounts": [{"target": "/", "source": f"/dev/{part}[/@]", "device": part, "fstype": "btrfs", "super_options": options}]}, **more}


class View(unittest.TestCase):
    def run_it(self, src, dst):
        with tempfile.TemporaryDirectory() as t:
            a, b = Path(t, "a"), Path(t, "b")
            a.write_text(json.dumps(src))
            b.write_text(json.dumps(dst))
            return subprocess.run([sys.executable, "-I", str(TOOL), str(a), str(b)], capture_output=True, text=True)

    def test_a_good_restore_is_the_source(self):
        src = dump(VIRTIO, "vda1")
        r = self.run_it(src, dump(NVME, "nvme0n1p1"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads(r.stdout), src)
        self.assertIn("nvme0n1 named vda", r.stderr)

    def test_what_load_wrote_stays(self):
        wrong = json.loads(json.dumps(NVME))
        wrong["partitions"][0]["links"][1] = "/dev/disk/by-uuid/U2"
        wrong["partitions"][0]["size_bytes"] = 7
        out = json.loads(self.run_it(dump(VIRTIO, "vda1"), dump(wrong, "nvme0n1p1", note="nvme0n10, my-nvme0n1")).stdout)
        p = out["storage"]["disks"][0]["partitions"][0]
        self.assertEqual((p["links"], p["size_bytes"]), (["/dev/disk/by-id/virtio-S1-part1", "/dev/disk/by-uuid/U2"], 7))
        self.assertEqual(out["note"], "nvme0n10, my-nvme0n1")

    def test_btrfs_s_own_ssd(self):
        # btrfs adds it on a disk that doesn't rotate.  A source that has it too keeps it compared.
        on, off = "rw,compress=zstd:1,ssd,discard=async", "rw,compress=zstd:1,discard=async"
        for src, dst, want in ((off, on, off), (on, on, on), (on, off, off), (off, off + ",ssd_spread", off + ",ssd_spread")):
            r = self.run_it(dump(VIRTIO, "vda1", src), dump(NVME, "nvme0n1p1", dst))
            self.assertEqual(json.loads(r.stdout)["storage"]["mounts"][0]["super_options"], want)
            self.assertEqual("btrfs's own ssd" in r.stderr, want != dst)

    def test_no_such_pair(self):
        good = dump(VIRTIO, "vda1"), dump(NVME, "nvme0n1p1")
        two = dump(NVME, "nvme0n1p1")
        two["storage"]["disks"] = [NVME, dict(NVME, name="nvme1n1")]
        for src, dst, want in ((good[0], good[0], "0 nvme disks"), (good[1], good[1], "0 virtio disks"), (good[0], two, "2 nvme disks"),
                               (good[0], dump(dict(NVME, serial="S2"), "x"), "serial differ"), (good[0], dump(dict(NVME, size_bytes=9), "x"), "size_bytes differ"),
                               (dump(dict(VIRTIO, serial=None), "x"), dump(dict(NVME, serial=None), "x"), "serial differ")):
            r = self.run_it(src, dst)
            self.assertEqual((r.returncode, r.stdout), (1, ""))
            self.assertIn(want, r.stderr)


class Blocks(unittest.TestCase):
    B = cmp.blocks(HT1, "target-bus")

    def test_no_cell_keys_them(self):
        left = cmp.keys.only_text(HT1.read_bytes(), None)
        for word in (b"TBUS", b"HT_TARGET_BUS", b"cmp-bus", b"ht1target"):
            self.assertNotIn(word, left)
        self.assertEqual(len(self.B), 7)

    def settings(self, **env):
        script = ("set -uo pipefail; VARIANT=${V:-} RF_VARIANT= JSON_RUN= RESCUE= ROLOG= LUNREAD= SDISKS=()\n" + self.B[0] + 'echo "[$TBUS]"\n')
        r = cmp.bash(script, env)
        return r.returncode, r.stdout

    def test_settings(self):
        self.assertEqual(self.settings(), (0, "[]\n"))
        self.assertEqual(self.settings(HT_TARGET_BUS="nvme", HT_NO_T2_ROW="1"), (0, "[nvme]\n"))
        for bad in ({"HT_TARGET_BUS": "nvme"}, {"HT_TARGET_BUS": "scsi", "HT_NO_T2_ROW": "1"},
                    {"HT_TARGET_BUS": "nvme", "HT_NO_T2_ROW": "1", "V": "img"}, {"HT_TARGET_BUS": "nvme", "HT_NO_T2_ROW": "1", "HT_RESUME": "1"}):
            self.assertEqual(self.settings(**bad), (2, ""), bad)

    def guest(self, tbus="nvme", sbus="virtio", uefi=1, serials="--disk-serials S1", disks="a"):
        return cmp.bash(f"set -uo pipefail; TBUS={tbus} SBUS={sbus} uefi={uefi} G=g GARCH=amd64 GTPM= SBLK=() imgs=({disks}) fw=(--uefi {serials})\n"
                        + self.B[1]).returncode

    def test_the_guest(self):
        self.assertEqual(self.guest(), 0)
        for bad in ({"sbus": "nvme"}, {"uefi": 0}, {"serials": ""}, {"disks": "a b"}):
            self.assertEqual(self.guest(**bad), 2, bad)
            self.assertEqual(self.guest(tbus="''", **bad), 0, bad)

    def test_the_rescuer_s_disks(self):
        # The decoy takes vdb, where the target would be, so nothing else may be mapped or erased.
        script = ("set -uo pipefail; R=/r TBUS=$1 SD=(vda) dst=(/r/dst-0.qcow2) RKARGS=() decoy=/dev/vdc\n"
                  "map=(--map vda=vdb) erase=(--erase /dev/vdb) disks=(--disk /r/dst-0.qcow2 --disk /r/decoy.qcow2)\n"
                  + self.B[4] + 'echo "${map[*]} ${erase[*]} $decoy ${disks[*]}"; echo "${RKARGS[*]}"\n')
        on, off = (subprocess.run(["bash", "-c", script, "_", v], capture_output=True, text=True).stdout.splitlines() for v in ("nvme", ""))
        self.assertEqual(on, ["--map vda=nvme0n1 --erase /dev/nvme0n1 /dev/vdb --disk /r/decoy.qcow2",
                              "-drive if=none,id=ht1target,format=qcow2,file=/r/dst-0.qcow2 -device nvme,drive=ht1target,serial=ht1target"])
        self.assertEqual(off, ["--map vda=vdb --erase /dev/vdb /dev/vdc --disk /r/dst-0.qcow2 --disk /r/decoy.qcow2", ""])

    def test_the_blank_target_is_looked_at(self):
        for tbus, want in (("nvme", "/dev/nvme0n1"), ("", "/dev/vdb")):
            r = cmp.bash(f"TBUS={tbus}\n" + cmp.function(HT1, "vdb_blank") + self.B[3] + "declare -f vdb_blank | grep -o 'wipefs -n /dev/[a-z0-9]*'\n")
            self.assertEqual(r.stdout.split()[-1], want, r)


class RandomSwap(unittest.TestCase):
    """judge.py's random-swap block: a LUKS2 Soplos's swap has a new UUID at each boot, on any bus."""

    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("judge_for_bus", cmp.HOLT / "judge.py")
        cls.judge = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.judge)

    def why(self, key, src=None, dst=None, names=("swap",)):
        at = "storage.dm_devices.1."
        one = {at + "dm.dm_name": "swap", at + "dm.crypt_type": "PLAIN", at + "content.type": "swap"}
        a = {**one, at + "content.uuid": "A", at + "links.4": "/dev/disk/by-uuid/A", at + "content.label": "x", **(src or {})}
        b = {**one, at + "content.uuid": "B", at + "links.4": "/dev/disk/by-uuid/B", at + "content.label": "y", **(dst or {})}
        return self.judge.random_swap_why(at + key, a, b, set(names))

    def test_only_its_own_uuid(self):
        self.assertTrue(self.why("content.uuid"))
        self.assertTrue(self.why("links.4"))
        self.assertIsNone(self.why("content.label"))
        self.assertIsNone(self.why("content.uuid", names=()))
        at = "storage.dm_devices.1."
        for bad in ({at + "links.4": "/dev/disk/by-uuid/C"}, {at + "dm.crypt_type": "LUKS2"}, {at + "content.type": "ext4"}):
            self.assertIsNone(self.why("links.4", dst=bad), bad)

    def test_which_swaps(self):
        def names(**e):
            return self.judge.random_swaps({"storage": {"crypttab": [{"name": "s", "key_file": "/dev/urandom", "options": ["swap", "size=512"], **e}]}})
        self.assertEqual(names(), {"s"})
        self.assertEqual((names(key_file=None), names(key_file="/etc/key"), names(options=["luks"])), (set(), set(), set()))
        self.assertEqual(self.judge.random_swaps({}), set())

    def test_no_cell_keys_it(self):
        self.assertNotIn(b"random_swap", cmp.keys.only_text((cmp.HOLT / "judge.py").read_bytes(), None))


if __name__ == "__main__":
    unittest.main()
