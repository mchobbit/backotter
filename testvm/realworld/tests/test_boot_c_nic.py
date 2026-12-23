"""HN5, Q2-H3 (2026-12-10): boot C of leap16 reached "login:" but never answered over SSH.
Its only NetworkManager profile has interface-name=enp0s2, the slot vm-run gives the NIC
on q35, while the harness's virtio-net-pci came after qemu-xhci and the NVMe disks, at
00:04 (enp0s4), so NetworkManager left it disconnected.  Boots B and C now put the NIC at
vm-run's slot (2 on q35: --uefi or --q35; 3 on vm-run's PC machine), first, so that no
device takes that slot and B and C keep one PCI layout.  No VM here.

    python3 -m unittest discover -s testvm/realworld/tests
"""

import argparse
import importlib.machinery
import importlib.util
import os
import shutil
import sys
import tempfile
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stick-backup-qemu.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stick_backup_qemu_nic", SCRIPT)
    spec = importlib.util.spec_from_loader("stick_backup_qemu_nic", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


sbq = load()


class VmRunNicSlotTest(unittest.TestCase):
    def setUp(self):
        self.gdir = tempfile.mkdtemp(prefix="sbq-nic-")
        self.addCleanup(shutil.rmtree, self.gdir, True)

    def opts(self, text):
        with open(os.path.join(self.gdir, "vm-run-options"), "w") as f:
            f.write(text)

    def test_uefi_is_q35_slot_2(self):
        self.opts("--uefi\n")
        self.assertEqual(sbq.vmrun_nic_addr(self.gdir), 2)

    def test_q35_seabios_slot_2(self):
        self.opts("--q35 --disk x-b.qcow2\n")
        self.assertEqual(sbq.vmrun_nic_addr(self.gdir), 2)

    def test_pc_machine_slot_3(self):
        # rocky10-raid5, ubuntu26-zfsmirror: SeaBIOS on vm-run's PC machine.
        self.opts("--disk rocky10-raid5-b.qcow2 --disk rocky10-raid5-c.qcow2\n")
        self.assertEqual(sbq.vmrun_nic_addr(self.gdir), 3)

    def test_no_options_pc_slot_3(self):
        # rocky10-lvm, fedora44: an empty vm-run-options, or none.
        self.assertEqual(sbq.vmrun_nic_addr(self.gdir), 3)
        self.opts("")
        self.assertEqual(sbq.vmrun_nic_addr(self.gdir), 3)


class VmNicAddrTest(unittest.TestCase):
    def cmd(self, **kw):
        a = argparse.Namespace(port=2222, vars="/nonexistent-vars", work=tempfile.mkdtemp(prefix="sbq-nicvm-"))
        self.addCleanup(shutil.rmtree, a.work, True)
        seen = {}

        class Proc:
            stdout = None

        def popen(cmd, **_):
            seen["cmd"] = cmd
            return Proc()

        orig_popen, orig_thread = sbq.subprocess.Popen, sbq.threading.Thread
        sbq.subprocess.Popen = popen
        sbq.threading.Thread = lambda **_: types.SimpleNamespace(start=lambda: None)
        devnull = open(os.devnull, "w")
        out, sys.stdout = sys.stdout, devnull
        try:
            vm = sbq.VM(a, "x", [sbq.bkos_boot(0, "/nonexistent.qcow2")], **kw)
        finally:
            sys.stdout = out
            devnull.close()
            sbq.subprocess.Popen, sbq.threading.Thread = orig_popen, orig_thread
        sbq.VM.running.remove(vm)
        vm.console.close()
        return seen["cmd"]

    @staticmethod
    def devices(c):
        return [c[i + 1] for i, w in enumerate(c) if w == "-device"]

    def test_nic_at_slot_before_every_other_pci_device(self):
        c = self.cmd(nic_addr=2)
        devs = self.devices(c)
        nic = [d for d in devs if d.startswith("virtio-net-pci")]
        self.assertEqual(len(nic), 1, devs)
        self.assertIn("addr=0x2", nic[0].split(","))
        # First: QEMU gives a device without addr= the next free slot in order, so
        # qemu-xhci or an NVMe disk ahead of it would take slot 2 and the NIC's fail.
        self.assertTrue(devs[0].startswith("virtio-net-pci"), devs)
        self.assertEqual(c.count("-netdev"), 1)
        self.assertLess(c.index("-netdev"), c.index("-device"))

    def test_slot_3(self):
        nic = [d for d in self.devices(self.cmd(nic_addr=3, uefi=False)) if d.startswith("virtio-net-pci")]
        self.assertIn("addr=0x3", nic[0].split(","))

    def test_default_unchanged(self):
        devs = self.devices(self.cmd())
        nic = [d for d in devs if d.startswith("virtio-net-pci")]
        self.assertEqual(len(nic), 1)
        self.assertNotIn("addr=", nic[0])
        self.assertTrue(devs[-1].startswith("virtio-net-pci"), devs)


if __name__ == "__main__":
    unittest.main()
