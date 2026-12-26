"""bs1-qemu.py's deepin round (docs/design/deepin.md): deepin is no ostree
guest there, its rollback entry is found in grub.cfg and booted once by
grub-reboot, each boot from power off so that the passphrase
can be typed, and no longer than that; the rollback confirmed, last;
--deepin-unlock and --luks-delays; the whole of main() on a guest with LUKS
and on one without, where nothing is typed.  No VM: fakes."""

import contextlib
import importlib.machinery
import importlib.util
import io
import json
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

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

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

    def boots(self, entry=f"1 {DEP}\n", cmdlines=None, verify=None, typed=True, luks=True):
        log, booted = [], []
        cmdlines = cmdlines or [f"BOOT_IMAGE=/boot/immutable/{DEP}/vmlinuz-6.18 root=x", "BOOT_IMAGE=/boot/vmlinuz-6.18 root=x"]
        verify = verify or ["BOOT: rollback: PASS", "BOOT: default: PASS"]
        sh = Sh(log, [("awk 'BEGIN", (0, entry)), ("grub-reboot", (0, "next_entry=1")), ("/proc/cmdline", (0, lambda: cmdlines[len(booted) - 1])),
                      ("--boot RUN", (0, lambda: verify[len(booted) - 1]))])
        with mock.patch.object(Q, "fails", []) as fails, mock.patch("builtins.print"):
            vm, up = Q.deepin_boots(sh, mock.Mock(), "RUN", "/r/restores", lambda vm, s: log.append("off"),
                                    lambda name, typed: (booted.append(name), log.append((name, typed)), mock.Mock())[2], typed, luks=luks)
        return up, log, fails

    def test_the_rollback_then_the_default_each_from_power_off(self):
        up, log, fails = self.boots()
        self.assertEqual((up, fails), (True, []))
        self.assertEqual(log, ["awk 'BEGIN", "grub-reboot", "off", ("restored-rollback", True), "/proc/cmdline", "--boot RUN",
                               "off", ("restored-default", True), "/proc/cmdline", "--boot RUN"])
        # Hands-free: the rollback's own initrd asks all the same.
        log = self.boots(typed=False)[1]
        self.assertEqual([x for x in log if isinstance(x, tuple)], [("restored-rollback", True), ("restored-default", False)])
        # No LUKS: the same steps, and nobody asks (run p1).
        up, log, fails = self.boots(typed=False, luks=False)
        self.assertEqual((up, fails), (True, []))
        self.assertEqual(log, ["awk 'BEGIN", "grub-reboot", "off", ("restored-rollback", False), "/proc/cmdline", "--boot RUN",
                               "off", ("restored-default", False), "/proc/cmdline", "--boot RUN"])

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

    def confirm(self, asks=0, visit="rollback", ends=True, confirmed=0, failed="", typed=False, luks=True, unlock=(1, "")):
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
                      ("failed_units", (0, failed)), ("--unlock", unlock)])
        with mock.patch.object(Q, "fails", []) as fails, mock.patch("builtins.print"):
            Q.deepin_confirm(sh, "RUN", boot, lambda vm, s: log.append("off"), typed, lambda: log.append("ENTER"), luks=luks)
        return log, fails

    def test_a_confirmed_rollback(self):
        log, fails = self.confirm()
        self.assertEqual(fails, [])
        # The rollback's initrd asks, and so does the new default's, with the
        # drive's unlock too (run c5).
        self.assertEqual(log, [("confirm-default", False, False), "awk 'BEGIN", "grub-reboot 1", "off", ("confirm-rollback", True, True), "dde-rollback", "bs1-deepin visit",
                               "ENTER", ("confirmed", True, False), "/proc/cmdline", "deepin_settle", "confirmed-check", "failed_units", "--unlock", "off"])
        self.assertEqual(self.confirm(typed=True)[0][0], ("confirm-default", True, False))

    def test_a_confirmed_rollback_without_luks(self):
        log, fails = self.confirm(luks=False, unlock=(0, "none: nothing on nvme0n1 is encrypted\nUNLOCK=none\n"))
        self.assertEqual(fails, [])
        self.assertEqual([x for x in log if isinstance(x, tuple)], [("confirm-default", False, False), ("confirm-rollback", False, True), ("confirmed", False, False)])
        self.assertEqual([x for x in log if not isinstance(x, tuple)], [x for x in self.confirm()[0] if not isinstance(x, tuple)])
        self.assertEqual(len(self.confirm(luks=False, unlock=(1, "attended: x\nUNLOCK=attended\n"))[1]), 1)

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
        d = shtools.sock_dir(self)     # (TMPDIR's is too long a socket path on a Mac)
        with socket.socket(socket.AF_UNIX) as s, mock.patch.object(time, "sleep"):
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


RUN = "deepin-25-20261214-111605"


class Machine:
    """Every host command and QEMU of one main(), and the guest behind its
    SSH, which is on the last boot's entry.  LUKS: the family bs1-adopt
    leaves ("A", "D"), or None for a guest without encryption."""

    def __init__(self, luks):
        self.luks, self.boots, self.typers, self.keys, self.ssh, self.name = luks, [], [], [], [], None
        blob = self.blob = "AAAAfixed"
        machine = self

        class Popen:
            """As the real one, refuses a word that isn't a string."""

            def __init__(self, cmd, **kw):
                for x in cmd:
                    if not isinstance(x, (str, os.PathLike)):
                        raise TypeError(f"expected str, bytes or os.PathLike object, not {type(x).__name__}: {cmd}")
                self.rc = None
                if any(str(x).endswith("type-luks-passphrase.py") for x in cmd):
                    machine.typers.append((machine.name, cmd))
                else:
                    log = next(str(x) for x in (cmd if "console-" in " ".join(map(str, cmd[:4])) else [kw["stdout"].name]) if "console-" in str(x) and str(x).endswith(".log"))
                    machine.name = os.path.basename(log)[len("console-"):-len(".log")]
                    machine.boots.append((machine.name, cmd))

            def poll(self):
                return self.rc

            def wait(self, timeout=None):
                self.rc = 0
                return 0

            terminate = kill = wait

        class Ssh:
            def __init__(self, key, port, user):
                pass

            def up(self, proc, probe="true", timeout=420):
                return True

            def run(self, command, timeout=3600):
                machine.ssh.append((machine.name, command))
                return machine.answer(command)

            show = run

        self.Popen, self.Ssh = Popen, Ssh
        self.host = lambda cmd, **kw: subprocess.CompletedProcess(cmd, 0, json.dumps({"virtual-size": 64 << 30}) if cmd[0] == "qemu-img" else
                                                                  f"127.0.0.1 ssh-ed25519 {blob}\n" if cmd[0] == "ssh-keyscan" else "", "")

    def answer(self, c):
        entry = "rollback" if self.name.endswith("-rollback") else "default"
        typed = self.luks and (self.luks == "A" or self.name.endswith("-nodrive") or self.name == "confirmed")
        mode = "none" if not self.luks else "attended" if typed else "drive"
        unlock = {"none": "none: nothing on nvme0n1 is encrypted", "attended": "attended: typed\n  luks_crypt0 typed", "drive": "drive: the key\n  luks_crypt0 drive"}[mode] + f"\nUNLOCK={mode}\n"
        for word, said in (("/proc/sys/kernel/hostname", (0, "deepintest\n")), ("echo deepin-system", (0, "deepin-system\n")), ("echo ostree-booted", (0, "ostree-booted\n")),
                           ('echo "$family"', (0, f"{self.luks or ''}\n")), ("bs1-adopt", (0, "unchanged; the initramfs isn't remade\n")),
                           ("base64 -d", (0, "Boot0001* deepin HD(1,GPT,x)\n")), ("echo PROBE_DIR", (1, "")), ("--unlock", (int(mode == "attended"), unlock)),
                           ("bs1-backup --preflight", (0, unlock)), ("backshot1/bs1-backup", (0, f"RUN={RUN}\n")),
                           ("snapshots --json", (0, json.dumps([{"paths": ["/mnt/bs1-src"]}]))), ("--resolve nosuchdistro", (1, "")), ("--resolve", (0, RUN + "\n")),
                           ("WRONGSERIAL", (1, "isn't this machine's internal disk")), ("cat /run/backotter/restore.exit", (0, "0\n")),
                           ("awk 'BEGIN", (0, f"1 {DEP}\n")), ("cat /proc/cmdline", (0, "BOOT_IMAGE=/boot/" + (f"immutable/{DEP}/" if entry == "rollback" else "") + "vmlinuz-6.18 root=x")),
                           ("--boot ", (0, f"BOOT: {entry}: PASS\n")), ("RESULT | grep -c PASS", (0, "1\n1\n")), ("bs1-deepin visit", (0, "rollback\n")),
                           (f"bs1-verify {RUN}; rc=", (0, "")), (f"bs1-verify {RUN}", (2, "didn't finish\n"))):
            if word in c:
                return said
        # The rest is asked for its exit code only, or is absent on deepin.
        return 0, ""


class WholeRun(unittest.TestCase):
    """main() from the source's boot to the confirmed rollback."""

    def whole(self, luks, *args):
        m = Machine(luks)
        with tempfile.TemporaryDirectory() as d:
            guest, work, img = f"{d}/deepin25{'' if luks else '-plain'}", f"{d}/w", f"{d}/stick.img"
            os.makedirs(guest)
            os.makedirs(f"{work}/keys")
            Path(f"{work}/keys/ssh_host_ed25519_key.pub").write_text(f"ssh-ed25519 {m.blob}\n")
            for f in (img, f"{guest}/disk.qcow2", f"{guest}/uefi-vars.fd", f"{guest}/id_ed25519"):
                Path(f).write_text("x")
            Path(f"{guest}/vm-run-options").write_text("--uefi --guest-vars uefi-vars.fd --memory 4096\n")
            if luks:
                Path(f"{guest}/luks-passphrase").write_text("test\n")

            def sh(cmd, **kw):
                if cmd[0] == "truncate":
                    Path(cmd[-1]).touch()
                return m.host(cmd, **kw)
            out = io.StringIO()
            with mock.patch.object(Q, "fails", []), mock.patch.object(Q, "Ssh", m.Ssh), mock.patch.object(Q.subprocess, "Popen", m.Popen), \
                    mock.patch.object(Q.subprocess, "run", sh), mock.patch.object(Q.rw1a, "overlay", lambda p, *a: Path(p).touch()), \
                    mock.patch.object(Q, "ssh_banner", lambda port: True), mock.patch.object(Q, "monitor_key", lambda sock, key: m.keys.append((m.name, os.path.basename(sock), key))), \
                    mock.patch.object(Q.time, "sleep"), mock.patch.object(sys, "argv", ["bs1-qemu.py", img, guest, "tools", work, "--discard-on-pass", *args]), \
                    contextlib.redirect_stdout(out):
                rc = Q.main()
            left = sorted(f for f in os.listdir(work) if f.endswith((".qcow2", ".raw", ".img", ".fd")))
        self.assertEqual((rc, out.getvalue().strip().splitlines()[-1]), (0, "PASS"), out.getvalue())
        self.assertNotIn("  FAIL  ", out.getvalue())
        self.assertEqual(left, [], "--discard-on-pass")
        # The Enter that confirms, at that boot's own monitor; QEMU ends there.
        self.assertEqual(m.keys, [("confirm-rollback", "monitor-confirm-rollback.sock", "ret")])
        for name, cmd in m.boots:
            self.assertEqual("-no-reboot" in cmd, name == "confirm-rollback", name)
            has = cmd[cmd.index("-monitor") + 1].split(",")[0].endswith(f"/monitor-{name}.sock")
            self.assertEqual(has, name == "confirm-rollback" or name in [n for n, _ in m.typers], name)
            self.assertNotIn("console-boot.py", " ".join(cmd))
        return m, out.getvalue()

    LAST = ["restored1", "restored-rollback", "restored-default"]
    CONFIRM = ["confirm-default", "confirm-rollback", "confirmed"]

    def test_without_luks_nothing_is_typed(self):
        m, out = self.whole(None)
        self.assertEqual([n for n, _ in m.boots], ["source", "rescue1", *self.LAST, *self.CONFIRM])
        self.assertEqual(m.typers, [])
        self.assertNotIn("the passphrase is typed", out)
        self.assertIn("  ok    bs1-verify --unlock: there is no LUKS volume (UNLOCK=none)", out)
        self.assertEqual([n for n, c in m.ssh if "--unlock" in c], ["confirmed"])

    def test_attended(self):
        m, out = self.whole("A", "--luks-typed", "--luks-monitor")
        self.assertEqual([n for n, _ in m.boots], ["source", "rescue1", *self.LAST, *self.CONFIRM])
        self.assertEqual([n for n, _ in m.typers], ["source", *self.LAST, *self.CONFIRM])
        self.assertTrue(any("BS1_DEEPIN_UNLOCK=no sh " in c for _, c in m.ssh))
        self.assertNotIn("there is no LUKS volume", out)

    def test_hands_free(self):
        m, out = self.whole("D", "--luks-typed", "--luks-monitor", "--deepin-unlock")
        self.assertEqual([n for n, _ in m.boots], ["source", "source-drive", "source-nodrive", "source-backup", "rescue1", *self.LAST, "restored1-nodrive", *self.CONFIRM])
        self.assertEqual([n for n, _ in m.typers], ["source", "source-nodrive", "restored-rollback", "restored1-nodrive", "confirm-rollback", "confirmed"])
        self.assertFalse(any("BS1_DEEPIN_UNLOCK" in c for _, c in m.ssh))
        self.assertNotIn("there is no LUKS volume", out)


if __name__ == "__main__":
    unittest.main()
