"""cmp-blkdebug.sh (case 07-R of the fsmeta/judge comparisons, 2026-12-23;
testvm/holttest1d/README.md, "Comparison runs"): what its g_up gives vm-run.
The function runs in bash with vm-run, qemu-img, ss and ssh stubbed: no VM, no
root, no host.

QEMU makes an if=virtio disk, as vm-run's are, after every -device.  So the
scratch disk needs a PCI slot of its own, after the guest's disks: without one,
the firmware tried the empty scratch disk and booted nothing (07-R's first
run), and the guest would have called it vtbd0."""

import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

RIG = Path(__file__).resolve().parents[2] / "holttest1d" / "cmp-blkdebug.sh"

STUBS = """set -uo pipefail
WORK=$1 OUT=$1 PORT=2600 T=/t G=freebsd15 fw=(--cpus 2)
shift; imgs=("$@")
ss() { :; }; qemu-img() { :; }; qemu_pid() { :; }; gsh() { :; }; g_down() { :; }; sleep() { :; }
say() { echo "say $*"; }; harness() { echo "HARNESS $*"; }
setsid() { printf '%s\\n' "$@" >"$WORK/args"; }
"""


class GUp(unittest.TestCase):
    def boot(self, *imgs):
        """The words g_up gives vm-run for a guest with the disks IMGS: before and after its --."""
        body = re.search(r"^g_up\(\) {.*?^}\n", RIG.read_text(encoding="utf-8"), re.M | re.S).group(0)
        with tempfile.TemporaryDirectory() as work:
            os.mkdir(os.path.join(work, "logs"))
            r = subprocess.run(["bash", "-c", STUBS + body + 'g_up boot "$WORK/rules-boot.ini"; echo "rc=$?"\n', "x", work, *imgs],
                               capture_output=True, text=True, timeout=60)
            self.assertEqual((r.stdout, r.stderr), ("say boot boot: up (rules rules-boot.ini)\nrc=0\n", ""))
            args = Path(work, "args").read_text().replace(work + "/", "W/").splitlines()
        self.assertEqual(args[:2], ["-f", "/t/vm-run"])
        at = args.index("--")
        return args[2:at], args[at + 1:]

    def test_the_guests_disks_are_overlays(self):
        ours, _ = self.boot("/vms/g/g.qcow2", "/vms/g/more.qcow2")
        self.assertEqual(ours, ["--cpus", "2", "--serial-log", "W/logs/boot-serial.log", "--disk", "W/disk-1.qcow2", "W/disk-0.qcow2"])
        self.assertNotIn("--snapshot", ours)   # (QEMU's -snapshot is global: the fault would never fire.)

    def test_the_scratch_disk_comes_after_them(self):
        imgs = ["/vms/g/g.qcow2", "/vms/g/more.qcow2", "/vms/g/third.qcow2"]
        for n in (1, 3):
            _, after = self.boot(*imgs[:n])
            drive, dev = after[after.index("-drive") + 1], after[after.index("-device") + 1]
            self.assertTrue(drive.startswith("if=none,id=bad,snapshot=off,driver=raw,file.driver=blkdebug,"), drive)
            self.assertIn("file.config=W/rules-boot.ini", drive)
            m = re.fullmatch(r"virtio-blk-pci,drive=bad,serial=BKOBAD,addr=(0x[0-9a-f]+)", dev)
            self.assertIsNotNone(m, dev)
            # pc's own devices and the network card take slots 0 to 3, the guest's disks the
            # next ones; vm-run's balloon takes slot 30, or 29.
            slot = int(m.group(1), 16)
            self.assertGreater(slot, 3 + n)
            self.assertLess(slot, 29)


if __name__ == "__main__":
    unittest.main()
