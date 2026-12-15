"""BackShot1's FreeBSD rehearsal, bs1-qemu-bsd.py (docs/design/freebsd-bs1.md,
F7): what it reads off FreeBSD's efibootmgr, the console's GELI prompts, the
guard's refusals and the driver's cycle, the churn sorting it settles
bs1-manifest's FreeBSD list with, and its talk with QEMU's monitor.  No VM."""

import importlib.machinery
import importlib.util
import os
import shutil
import socket
import tempfile
import threading
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


Q = load("bs1_qemu_bsd", BS1 / "bs1-qemu-bsd.py")
MF = load("bs1_manifest_for_qbsd", BS1 / "bs1-manifest")

# FreeBSD 15.1's efibootmgr -v in OVMF, as to-stick leaves it on the stick.
NVRAM = """BootNext : 0009
BootCurrent: 0009
Timeout    : 0 seconds
BootOrder  : 0003, 0000, 0001, 0002, 0004
 Boot0009* BKO rescue HD(1,MBR,0x90909090,0x1,0x10418)/File(\\EFI\\BOOT\\bootx64.efi)
                         da1s1:/EFI/BOOT/bootx64.efi (null)
 Boot0003* FreeBSD HD(1,GPT,0b3e2b6a-1f24-11f0-8a3b-1c872c6a1ef3,0x28,0x82000)/File(\\efi\\freebsd\\loader.efi)
                         nda0p1:/efi/freebsd/loader.efi /boot/efi//efi/freebsd/loader.efi
 Boot0000* UiApp Fv(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)
 Boot0001* UEFI QEMU NVMe Ctrl BKOBSDNVME01 1 PciRoot(0x0)/Pci(0x2,0x0)/NVMe(0x1,00-00-00-00-00-00-00-00)
 Boot0002  EFI Internal Shell Fv(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(7c04a583-9e3e-4f1c-ad65-e05268d0b4d1)
+Boot0004* UEFI QEMU USB HARDDRIVE BKOBSDSTICK1 PciRoot(0x0)/Pci(0x1d,0x7)/USB(0x0,0x0)
"""


class Efibootmgr(unittest.TestCase):
    def test_variables_and_entries(self):
        nv = Q.parse_efibootmgr(NVRAM)
        self.assertEqual((nv["current"], nv["next"]), ("0009", "0009"))
        self.assertEqual(nv["order"], ["0003", "0000", "0001", "0002", "0004"])
        self.assertEqual(sorted(nv["entries"]), ["0000", "0001", "0002", "0003", "0004", "0009"])
        self.assertEqual(nv["entries"]["0002"][0], False)
        self.assertEqual(nv["entries"]["0003"][0], True)

    def test_labels(self):
        nv = Q.parse_efibootmgr(NVRAM)
        self.assertEqual(Q.labelled(nv, "BKO rescue"), ["0009"])
        self.assertEqual(Q.labelled(nv, "FreeBSD"), ["0003"])
        self.assertEqual(Q.labelled(nv, "UEFI QEMU NVMe Ctrl BKOBSDNVME01 1"), ["0001"])
        # A label that only starts another's is not it.
        self.assertEqual(Q.labelled(nv, "BKO"), [])
        self.assertEqual(Q.label_of("BKO restored"), "BKO restored")

    def test_no_bootnext_and_lower_case(self):
        nv = Q.parse_efibootmgr("BootCurrent: 000a\nBootOrder  : 000a\n+Boot000a* FreeBSD HD(1,GPT,x,0x28,0x1)/File(x)\n")
        self.assertEqual((nv["current"], nv["next"], nv["order"]), ("000A", None, ["000A"]))
        self.assertEqual(Q.labelled(nv, "FreeBSD"), ["000A"])

    def test_nothing(self):
        nv = Q.parse_efibootmgr("efibootmgr: efi variables not supported on this system\n")
        self.assertEqual(nv, {"current": None, "next": None, "order": [], "entries": {}})


class Console(unittest.TestCase):
    def test_prompts_between_offsets(self):
        log = (b"Consoles: EFI console\r\nGELI Passphrase for disk0p3: \r\nCalculating GELI Decryption Key\r\n"
               b"...login: \r\n")
        cut = len(log)
        log += b"\x1b[1;1HGELI\x1b[0m Passphrase for disk0p3 \r\nboot\r\n"
        self.assertEqual(Q.prompts(log, 0), 2)
        self.assertEqual(Q.prompts(log, 0, cut), 1)
        self.assertEqual(Q.prompts(log, cut), 1)
        self.assertEqual(Q.prompts(b"no prompt here", 0), 0)


class Refusals(unittest.TestCase):
    OUT = """bs1-lane: stopping: a disk here isn't one of this lane's, or is mybig512's:
  da3: ident 012345678921 is mybig512's (NEVER_SERIAL)
  da3p1: holds XFS (mybig512's file system)
  da3: a partition's GUID 6f1c2d3e-aaaa-bbbb-cccc-0123456789ab is mybig512's (NEVER_PARTUUIDS)
backshot1: the guard refused: nothing done
"""

    def test_names_all_three(self):
        self.assertTrue(Q.names_standin(self.OUT, "012345678921", "6F1C2D3E-AAAA-BBBB-CCCC-0123456789AB"))

    def test_any_missing_is_not_enough(self):
        for drop in ("ident 012345678921", "holds XFS", "GUID 6f1c2d3e"):
            out = "\n".join(ln for ln in self.OUT.splitlines() if drop not in ln)
            self.assertFalse(Q.names_standin(out, "012345678921", "6f1c2d3e-aaaa-bbbb-cccc-0123456789ab"), drop)
        self.assertFalse(Q.names_standin(self.OUT, "012345678921", "00000000-aaaa-bbbb-cccc-0123456789ab"))

    def test_conf_value(self):
        conf = 'NEVER_PARTUUIDS=""\n# x\nNEVER_PARTUUIDS="abc-def"\n  LANE_SERIAL=BKOBSDLANE01\n'
        self.assertEqual(Q.conf_value(conf, "NEVER_PARTUUIDS"), "abc-def")
        self.assertEqual(Q.conf_value(conf, "LANE_SERIAL"), "BKOBSDLANE01")
        self.assertIsNone(Q.conf_value(conf, "STICK_SERIAL"))

    def test_cycle_entries(self):
        out = ("=== round 1 of 2: freebsd-15.1-x\n=== round 1 of 2: PASS in 5 min\n"
               "=== round 1 of 2: 11 firmware boot entries (round 1: 11)\n"
               "=== round 2 of 2: 12 firmware boot entries (round 1: 11)\n")
        self.assertEqual(Q.cycle_entries(out), {1: 11, 2: 12})
        self.assertEqual(Q.cycle_entries("backshot1: round 1 of 2 failed at plan\n"), {})


def row(mode="100644", size="10", digest="aa", mtime="1"):
    # bs1-manifest's columns after the path: mode, uid:gid-ish, size, mtime,
    # digest... compared by same(); the test only needs them to differ or not.
    return [mode, "0", "0", size, mtime, digest, "-"]


class Churn(unittest.TestCase):
    def test_sorted_by_the_lists(self):
        old = {MF.FREEBSD_SOURCE: row(), "boot/entropy": row(digest="1"), "var/run/dmesg.boot": row(digest="1"),
               "etc/zfs/exports": row(mtime="1"), "etc/rc.conf": row(digest="1"), "usr/bin/true": row()}
        new = dict(old)
        new["boot/entropy"] = row(digest="2")
        new["var/run/dmesg.boot"] = row(digest="2")
        new["etc/zfs/exports"] = row(mtime="2")
        new["etc/rc.conf"] = row(digest="2")
        new["var/run/new.pid"] = row()
        got = Q.churn(MF, old, new)
        self.assertEqual(got.get("boot/entropy"), ["boot/entropy"])
        self.assertEqual(sorted(got.get("var/run/*")), ["var/run/dmesg.boot", "var/run/new.pid"])
        self.assertEqual(got.get("remade:etc/zfs/exports"), ["etc/zfs/exports"])
        self.assertEqual(got.get("unexpected"), ["etc/rc.conf"])
        self.assertNotIn("usr/bin/true", sum(got.values(), []))

    def test_the_boot_pool_layout(self):
        # F11's first round: the kernel and /boot's files under bootpool/,
        # the GELI metadata backup written again by load.
        k = MF.FREEBSD_BOOTPOOL + MF.FREEBSD_SOURCE
        old = {k: row(), "bootpool/boot/entropy": row(digest="1"), "bootpool/boot/nda0p4.eli": row(digest="1"),
               "bootpool/boot/zfs/zpool.cache": row(digest="1"), "bootpool/boot/loader.conf": row(digest="1"),
               "var/run/dmesg.boot": row(digest="1")}
        new = {p: row(digest="2") for p in old}
        new[k] = row()
        got = Q.churn(MF, old, new)
        self.assertEqual(got.get("bootpool/boot/entropy"), ["bootpool/boot/entropy"])
        self.assertEqual(got.get("bootpool/boot/*.eli"), ["bootpool/boot/nda0p4.eli"])
        self.assertEqual(got.get("bootpool/boot/zfs/zpool.cache"), ["bootpool/boot/zfs/zpool.cache"])
        self.assertEqual(got.get("var/run/*"), ["var/run/dmesg.boot"])
        self.assertEqual(got.get("unexpected"), ["bootpool/boot/loader.conf"])
        pats = [ln.split("\t")[0] for ln in Q.churn_lines({}, MF)]
        self.assertIn("bootpool/boot/*.eli", pats)

    def test_not_freebsd_no_bsd_list(self):
        old = {"boot/entropy": row(digest="1")}
        new = {"boot/entropy": row(digest="2")}
        self.assertEqual(Q.churn(MF, old, new), {"unexpected": ["boot/entropy"]})

    def test_report_lists_every_pattern(self):
        seen = {"boot/entropy": [("zfs-1", ["boot/entropy"]), ("zfs-2", ["boot/entropy"])], "unexpected": [("zfs-1", [])]}
        lines = Q.churn_lines(seen, MF)
        pats = [ln.split("\t")[0] for ln in lines]
        self.assertEqual(pats[:len(MF.FREEBSD_EXPECTED)], list(MF.FREEBSD_EXPECTED))
        self.assertIn("general", pats)
        self.assertIn("unexpected", pats)
        ent = next(ln for ln in lines if ln.startswith("boot/entropy\t"))
        self.assertEqual(ent.split("\t")[1:3], ["2 verifies", "1 paths"])
        unx = next(ln for ln in lines if ln.startswith("unexpected\t"))
        self.assertEqual(unx.split("\t")[1:], ["0 verifies", "0 paths", "-"])


class Monitor(unittest.TestCase):
    def test_one_command_one_answer(self):
        # Under /tmp: a socket's path has 104 bytes at most on the Mac (108 on Linux), which
        # the self-test's TMPDIR (/var/folders/.../t2-selftest-.../) leaves too few of.
        t = Path(tempfile.mkdtemp(prefix="bs1-qmon-", dir="/tmp"))
        self.addCleanup(shutil.rmtree, t, True)
        path = str(t / "mon.sock")
        srv = socket.socket(socket.AF_UNIX)
        srv.bind(path)
        srv.listen(1)
        got = []

        def serve():
            c, _ = srv.accept()
            c.sendall(b"QEMU 9.2.0 monitor - type 'help' for more information\r\n\x1b[K(qemu) ")
            buf = b""
            while not buf.endswith(b"\n"):
                buf += c.recv(100)
            got.append(buf)
            c.sendall(b"device_add usb-storage\r\n\x1b[KOK\r\n(qemu) ")
            c.close()
        th = threading.Thread(target=serve, daemon=True)
        th.start()
        out = Q.Monitor(path).cmd("device_add usb-storage,bus=ehci.0,drive=never1", timeout=10)
        th.join(5)
        srv.close()
        self.assertEqual(got, [b"device_add usb-storage,bus=ehci.0,drive=never1\n"])
        self.assertIn("OK", out)


if __name__ == "__main__":
    unittest.main()
