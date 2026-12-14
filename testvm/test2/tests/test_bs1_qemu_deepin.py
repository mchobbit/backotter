"""bs1-qemu.py's deepin round (docs/design/deepin.md): deepin is no ostree
guest there, its rollback entry is found in grub.cfg and booted once by
grub-reboot, each boot from power off so that the passphrase
can be typed, and no longer than that; the rollback confirmed, last;
--deepin-unlock and --luks-delays.  No VM: fakes."""

import importlib.machinery
import importlib.util
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

BS1 = Path(__file__).resolve().parents[2] / "realworld" / "backshot1"
QEMU = BS1 / "bs1-qemu.py"


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    m = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(m)
    return m


Q = load("bs1_qemu_deepin_under_test", QEMU)
TEXT = QEMU.read_text()
DEP = "9f25" * 16 + ".0"
# As run 6's grub.cfg has them.
GRUB = f"""menuentry 'Deepin 25 Community' --class gnu-linux  {{
\tlinux /boot/vmlinuz-6.18 root=UUID=1 ostree=auto
}}
menuentry 'Rollback to Deepin 25 Community (2026/12/13 22:14:40)' --class gnu-linux  {{
\tlinux /boot/immutable/{DEP}/vmlinuz-6.18 root=UUID=1 ostree=auto
}}
submenu 'Advanced options for Deepin 25 Community' {{
menuentry 'Rollback to Deepin 25 Community, with Linux 6.18' --class gnu-linux  {{
\tlinux /boot/immutable/{DEP}/vmlinuz-6.18 root=UUID=1 ostree=auto
}}
}}
"""


class Sh:
    """The guest: answers by the first of ANSWERS' words in the command."""

    def __init__(self, log, answers, up=True):
        self.log, self.answers, self.alive = log, answers, up

    def run(self, command, timeout=0):
        for word, (rc, out) in self.answers:
            if word in command:
                self.log.append(word)
                return rc, out() if callable(out) else out
        raise AssertionError(f"unexpected: {command}")

    show = run

    def up(self, proc):
        return self.alive


class Deepin(unittest.TestCase):
    def test_the_rollback_entry(self):
        with tempfile.NamedTemporaryFile("w") as f:
            for text, want in ((GRUB, f"1 {DEP}"), (GRUB.replace("menuentry 'Rollback to Deepin 25 Community (", "menuentry 'Deepin ("), "")):
                f.seek(0)
                f.truncate()
                f.write(text)
                f.flush()
                r = subprocess.run(["sh", "-c", Q.DEEPIN_ROLLBACK.replace("/boot/grub/grub.cfg", f.name)], capture_output=True, text=True, timeout=30)
                self.assertEqual((r.stdout.strip(), r.stderr), (want, ""))

    def boots(self, entry=f"1 {DEP}\n", cmdlines=None, verify=None, typed=True):
        log, booted = [], []
        cmdlines = cmdlines or [f"BOOT_IMAGE=/boot/immutable/{DEP}/vmlinuz-6.18 root=x", "BOOT_IMAGE=/boot/vmlinuz-6.18 root=x"]
        verify = verify or ["BOOT: rollback: PASS", "BOOT: default: PASS"]
        sh = Sh(log, [("awk 'BEGIN", (0, entry)), ("grub-reboot", (0, "next_entry=1")), ("/proc/cmdline", (0, lambda: cmdlines[len(booted) - 1])),
                      ("--boot RUN", (0, lambda: verify[len(booted) - 1]))])
        with mock.patch.object(Q, "fails", []) as fails, mock.patch("builtins.print"):
            vm, up = Q.deepin_boots(sh, mock.Mock(), "RUN", "/r/restores", lambda vm, s: log.append("off"),
                                    lambda name, typed: (booted.append(name), log.append((name, typed)), mock.Mock())[2], typed)
        return up, log, fails

    def test_the_rollback_then_the_default_each_from_power_off(self):
        up, log, fails = self.boots()
        self.assertEqual((up, fails), (True, []))
        self.assertEqual(log, ["awk 'BEGIN", "grub-reboot", "off", ("restored-rollback", True), "/proc/cmdline", "--boot RUN",
                               "off", ("restored-default", True), "/proc/cmdline", "--boot RUN"])
        # Hands-free: the rollback's own initrd asks all the same.
        log = self.boots(typed=False)[1]
        self.assertEqual([x for x in log if isinstance(x, tuple)], [("restored-rollback", True), ("restored-default", False)])

    def test_the_wrong_kernel_or_verdict_fails(self):
        self.assertEqual(len(self.boots(cmdlines=["BOOT_IMAGE=/boot/vmlinuz-6.18"] * 2)[2]), 1)
        self.assertEqual(len(self.boots(verify=["BOOT: default: PASS", "BOOT: default: PASS"])[2]), 1)

    def test_no_rollback_entry_boots_nothing(self):
        up, log, fails = self.boots(entry="")
        self.assertEqual((up, len(fails), log), (True, 1, ["awk 'BEGIN"]))

    def test_deepin_is_no_ostree_guest(self):
        self.assertIn('ostree = "ostree-booted" in ostree and not deepin\n', TEXT)
        self.assertIn('[ -e /run/ostree-booted ] && [ ! -e {DEEPIN_STATUS} ] && r=/sysroot;', TEXT)
        self.assertIn("ID=deepin", Q.DEEPIN_PROBE)
        # The same two facts as bs1-common's is_deepin.
        common = (BS1 / "bs1-common").read_text()
        self.assertIn(f"DEEPIN_STATUS={Q.DEEPIN_STATUS}\n", common)
        self.assertIn('names.append(os.path.join(HERE, "bs1-deepin"))', TEXT)
        self.assertTrue((BS1 / "bs1-deepin").is_file())
        # bs1-luks's switch, at each bs1-adopt that isn't --luks-off.
        self.assertIn("${BS1_DEEPIN_UNLOCK:-} == no", (BS1 / "bs1-luks").read_text())
        self.assertIn('adopt = ("BS1_DEEPIN_UNLOCK=no " if deepin and not a.deepin_unlock', TEXT)
        self.assertNotIn('backshot1/bs1-adopt", 3600)', TEXT)

    def confirm(self, asks=0, visit="rollback", ends=True, confirmed=0, failed="", typed=False):
        log, vms = [], []

        def boot(name, typed, stay):
            log.append((name, typed, stay))
            vm = mock.Mock()
            if not ends:
                vm.proc.wait.side_effect = subprocess.TimeoutExpired("qemu", 1)
            vms.append(vm)
            return vm
        sh = Sh(log, [("awk 'BEGIN", (0, f"1 {DEP}\n")), ("grub-reboot 1", (0, "")), ("dde-rollback", (asks, "")), ("bs1-deepin visit", (0, visit + "\n")),
                      ("/proc/cmdline", (0, "BOOT_IMAGE=/boot/vmlinuz-6.18 root=x")), ("deepin_settle", (0, "")), ("confirmed-check", (confirmed, "")),
                      ("failed_units", (0, failed)), ("--unlock", (1, ""))])
        with mock.patch.object(Q, "fails", []) as fails, mock.patch("builtins.print"):
            Q.deepin_confirm(sh, "RUN", boot, lambda vm, s: log.append("off"), typed, lambda: log.append("ENTER"))
        return log, fails

    def test_a_confirmed_rollback(self):
        log, fails = self.confirm()
        self.assertEqual(fails, [])
        # The rollback's initrd asks, and so does the new default's, with the
        # drive's unlock too (run c5).
        self.assertEqual(log, [("confirm-default", False, False), "awk 'BEGIN", "grub-reboot 1", "off", ("confirm-rollback", True, True), "dde-rollback", "bs1-deepin visit",
                               "ENTER", ("confirmed", True, False), "/proc/cmdline", "deepin_settle", "confirmed-check", "failed_units", "--unlock", "off"])
        self.assertEqual(self.confirm(typed=True)[0][0], ("confirm-default", True, False))

    def test_a_confirmation_gone_wrong(self):
        for kw, pressed in (({"asks": 1}, False), ({"visit": "confirmed\nwhy"}, False), ({"ends": False}, True), ({"confirmed": 1}, True), ({"failed": "a.service\n"}, True)):
            with self.subTest(kw=kw):
                log, fails = self.confirm(**kw)
                self.assertEqual((len(fails), "ENTER" in log), (1, pressed), fails)

    def test_it_is_last_and_on_its_own_disks(self):
        at = TEXT.index('print("== deepin: the restored rollback confirmed')
        self.assertGreater(at, TEXT.index("== LUKS (f)"))
        block = TEXT[at:TEXT.index('print("FAILED: "', at)]
        for want in ("rw1a.overlay(internal2, internal,", "rw1a.overlay(drive2, drive,", "disks2", "vars_file)"):
            self.assertIn(want, block)

    def test_the_typist_stops_once_sshd_answers(self):
        answers = iter([False, True])
        with tempfile.TemporaryDirectory() as d:
            vm = Q.Vm(["sleep", "30"], f"{d}/log", ["sleep", "30"], lambda: next(answers))
            vm.typer.wait(timeout=10)
            self.assertIsNone(vm.proc.poll())
            vm.stop()
            vm.out.close()
        self.assertIn("lambda: ssh_banner(a.port))", TEXT)

    def test_ssh_banner(self):
        for said, want in ((b"SSH-2.0-OpenSSH_10.0\r\n", True), (b"", False)):
            with socket.create_server(("127.0.0.1", 0)) as s:
                def serve():
                    c, _ = s.accept()
                    c.sendall(said)
                    c.close()
                t = threading.Thread(target=serve)
                t.start()
                self.assertEqual(Q.ssh_banner(s.getsockname()[1]), want)
                t.join()

    def test_monitor_key(self):
        with tempfile.TemporaryDirectory() as d, socket.socket(socket.AF_UNIX) as s, mock.patch.object(time, "sleep"):
            s.bind(f"{d}/m")
            s.listen()
            got = []

            def serve():
                c, _ = s.accept()
                c.sendall(b"QEMU monitor\r\n(qemu) ")
                got.append(c.recv(100))
                c.close()
            t = threading.Thread(target=serve)
            t.start()
            Q.monitor_key(f"{d}/m", "ret")
            t.join()
        self.assertEqual(got, [b"sendkey ret\n"])

    def test_the_graphics_card(self):
        """The one deepin was installed on, or its desktop rewrites grub.cfg
        at the restored system's first login (run c3)."""
        for d, want in (("/x/guest/deepin25", "virtio"), ("/x/deepin25/", "virtio"), ("/x/deepin/ubuntu26-uefi", None), ("bazzite44", None)):
            self.assertEqual(Q.guest_vga(d), want, d)
        boot = (BS1.parent / "deepin-bootstrap-qemu.sh").read_text()
        self.assertIn("-device virtio-vga", boot)
        # In machine(), so in every boot, and before the BIOS's return.
        m = TEXT[TEXT.index("    def machine("):TEXT.index("# vm-run's firmware for the guest")]
        self.assertLess(m.index('cmd += ["-vga", vga]'), m.index("if not a.bios:"))
        self.assertIn("vga = a.vga or guest_vga(a.guest_dir)", m)

    def test_arguments(self):
        def run(*args):
            return subprocess.run([sys.executable, "-B", str(QEMU), "img", "guest", "tools", "/nonexistent/work", *args],
                                  capture_output=True, text=True, timeout=60)
        for args, said in ((("--deepin-unlock",), "--deepin-unlock needs --luks-typed --luks-monitor"),
                           (("--deepin-unlock", "--luks-typed"), "--deepin-unlock needs --luks-typed --luks-monitor"),
                           (("--vga", "cirrus"), "--vga: invalid choice"),
                           (("--luks-delays", "20;40"), "--luks-delays: seconds")):
            r = run(*args)
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn(said, r.stderr)


if __name__ == "__main__":
    unittest.main()
