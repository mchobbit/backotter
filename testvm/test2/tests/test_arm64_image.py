"""ARM64 A4 (docs/design/arm64.md): the arm64 rescue image's build, with amd64's kept as it was.
stick/boot-test.py's --arch (arm64's QEMU: virt, AAVMF, xHCI or a SCSI CD, a NIC without a
ROM; no BIOS) and its "[ARCH] " lines in PLATFORM/checks.sh; slim-base-layer.sh --settings
and build-backotter-layer.sh --settings (tier 2's lists, mksquashfs's options, the bin
directory and DKMS's machine); make-img.sh's menu, against a small fake ISO.

The amd64 expectations are what each script did before A4.  The make-img.sh case needs
Linux's xorriso, mksquashfs, cpio, initramfs-tools, mtools, dosfstools and bash 4 (it
runs on the farm hosts, and is skipped elsewhere).  No VM."""

import importlib.util
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
STICK = os.path.join(REPO, "stick")
SLIM = os.path.join(STICK, "slim-base-layer.sh")
LAYER = os.path.join(STICK, "build-backotter-layer.sh")
MAKE_IMG = os.path.join(STICK, "make-img.sh")


def load_boot_test():
    spec = importlib.util.spec_from_file_location("boot_test_a4", os.path.join(STICK, "boot-test.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


BT = load_boot_test()
X86_HEAD = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "4096",
            "-display", "none", "-serial", "stdio", "-monitor", "none"]
X86_STICK = ["-device", "qemu-xhci,id=usb", "-drive", "if=none,id=stick,format=qcow2,file=/t/stick.qcow2",
             "-device", "usb-storage,bus=usb.0,drive=stick,bootindex=1"]


def command(*args, **kw):
    with mock.patch.object(BT.subprocess, "run") as run, mock.patch.object(BT.shutil, "copy") as copy:
        cmd = BT.qemu_command("/x/i.img", *args, tmp="/t", **kw)
    return cmd, run, copy


class BootTestQemu(unittest.TestCase):
    def test_amd64_is_as_before(self):
        # What boot-test.py built before A4, for one case of each kind.
        self.assertEqual(command("linux", "uefi-secureboot", "usb")[0], X86_HEAD + X86_STICK + [
            "-machine", "q35,smm=on", "-global", "driver=cfi.pflash01,property=secure,value=on",
            "-drive", "if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.secboot.fd",
            "-drive", "if=pflash,format=raw,unit=1,file=/t/OVMF_VARS.fd"])
        # The CD with bootindex=1 since cb2da703 (the zoo's disks).
        self.assertEqual(command("linux", "bios", "cdrom")[0], X86_HEAD + [
            "-drive", "if=none,id=cd,file=/x/i.img,format=raw,media=cdrom,readonly=on",
            "-device", "ide-cd,drive=cd,bootindex=1", "-machine", "q35"])
        self.assertEqual(command("dragonfly", "bios", "usb")[0], X86_HEAD + [
            "-device", "usb-ehci,id=usb", "-drive", "if=none,id=stick,format=qcow2,file=/t/stick.qcow2",
            "-device", "usb-storage,bus=usb.0,drive=stick,bootindex=1", "-machine", "pc"])
        # arch's default is amd64.
        self.assertEqual(command("linux", "uefi", "usb")[0], command("linux", "uefi", "usb", arch="amd64")[0])

    def test_quiet_com1(self):
        # UEFI's noise boot (boot-menu.md, "Headless boxes"): ConIn, ConOut and ErrOut written into
        # the copy of OVMF's variables with NV|BS (OVMF's own are NV|BS|RT, so it can't rewrite
        # them), none naming COM1; the command line is as without.
        with mock.patch.object(BT.shutil, "which", return_value="/usr/bin/virt-fw-vars"), \
                mock.patch("builtins.open", mock.mock_open()) as op, mock.patch.object(BT.json, "dump") as dump:
            cmd, run, copy = command("linux", "uefi", "usb", quiet=True)
        self.assertEqual(cmd, command("linux", "uefi", "usb")[0])
        op.assert_called_once_with("/t/quiet-com1.json", "w", encoding="utf-8")
        self.assertEqual(run.call_args.args[0], ["virt-fw-vars", "--inplace", "/t/OVMF_VARS.fd", "--set-json",
                                                 "/t/quiet-com1.json"])
        got = dump.call_args.args[0]
        self.assertEqual(got["version"], 2)
        self.assertEqual([(v["name"], v["guid"], v["attr"]) for v in got["variables"]],
                         [(n, "8be4df61-93ca-11d2-aa0d-00e098032b8c", 3) for n in ("ConIn", "ConOut", "ErrOut")])
        conin, conout, errout = (bytes.fromhex(v["data"]) for v in got["variables"])
        # PciRoot(0x0)/Pci(0x1F,0x0)/Acpi(PNP0303,0x0), then the end node.
        self.assertEqual(conin, bytes([2, 1, 12, 0]) + (0x0a0341d0).to_bytes(4, "little") + bytes(4)
                         + bytes([1, 1, 6, 0, 0, 0x1f])
                         + bytes([2, 1, 12, 0]) + (0x030341d0).to_bytes(4, "little") + bytes(4)
                         + bytes([0x7f, 0xff, 4, 0]))
        self.assertEqual(conout, bytes([0x7f, 0xff, 4, 0]))
        self.assertEqual(errout, conout)
        # Without it, or under BIOS, nothing is written.
        for args, kw in ((("linux", "uefi", "usb"), {}), (("linux", "bios", "usb"), {"quiet": True})):
            self.assertNotIn("virt-fw-vars", [c.args[0][0] for c in command(*args, **kw)[1].call_args_list])
        # No virt-fw-vars: the guest can't be set up (boot() reports it).
        with mock.patch.object(BT.shutil, "which", return_value=None), self.assertRaises(RuntimeError):
            command("linux", "uefi", "usb", quiet=True)

    def test_arm64_stick(self):
        cmd, run, copy = command("linux", "uefi", "usb", arch="arm64")
        self.assertEqual(cmd, [
            "qemu-system-aarch64", "-enable-kvm", "-machine", "virt,gic-version=host", "-cpu", "host",
            "-smp", "2", "-m", "4096", "-display", "none", "-serial", "stdio", "-monitor", "none",
            "-netdev", "user,id=net0", "-device", "virtio-net-pci,netdev=net0,romfile=",
            "-device", "qemu-xhci,id=usb", "-drive", "if=none,id=stick,format=qcow2,file=/t/stick.qcow2",
            "-device", "usb-storage,bus=usb.0,drive=stick,bootindex=1",
            "-drive", "if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd",
            "-drive", "if=pflash,format=raw,unit=1,file=/t/AAVMF_VARS.fd"])
        # The stick is an overlay on the image; the variables a copy of AAVMF's.
        self.assertIn("16G", run.call_args[0][0])
        copy.assert_called_once_with("/usr/share/AAVMF/AAVMF_VARS.fd", "/t/AAVMF_VARS.fd")

    def test_arm64_secure_boot_and_cd(self):
        cmd, _, copy = command("linux", "uefi-secureboot", "cdrom", arch="arm64")
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/AAVMF/AAVMF_CODE.ms.fd", cmd)
        copy.assert_called_once_with("/usr/share/AAVMF/AAVMF_VARS.ms.fd", "/t/AAVMF_VARS.fd")
        # No SMM on arm64, and the CD is on virtio-scsi (virt has no IDE).
        self.assertFalse([a for a in cmd if "smm" in a or "q35" in a])
        i = cmd.index("virtio-scsi-pci,id=scsi0")
        self.assertEqual(cmd[i + 1:i + 5], [
            "-drive", "if=none,id=cd,file=/x/i.img,format=raw,media=cdrom,readonly=on",
            "-device", "scsi-cd,bus=scsi0.0,drive=cd,bootindex=1"])
        self.assertNotIn("qemu-xhci,id=usb", cmd)

    def test_arm64_refusals(self):
        with self.assertRaisesRegex(ValueError, "no bios mode"):
            command("linux", "bios", "usb", arch="arm64")
        with self.assertRaisesRegex(ValueError, "no freebsd image"):
            command("freebsd", "uefi", "usb", arch="arm64")
        for argv in (["i.img", "bios", "--arch", "arm64"],
                     ["i.img", "uefi", "--arch", "arm64", "--platform", "openbsd"]):
            with mock.patch.object(sys, "argv", ["boot-test.py"] + argv), \
                    mock.patch.object(BT, "run") as run, \
                    mock.patch("sys.stderr"), self.assertRaises(SystemExit) as e:
                BT.main()
            self.assertEqual(e.exception.code, 2)
            run.assert_not_called()

    def test_the_default_arch_is_the_hosts(self):
        for machine, arch in (("aarch64", "arm64"), ("arm64", "arm64"), ("x86_64", "amd64")):
            with mock.patch.object(BT.os, "uname") as uname:
                uname.return_value = mock.Mock(machine=machine)
                self.assertEqual(BT.host_arch(), arch)

    def test_main_passes_the_arch(self):
        with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi", "--arch", "arm64"]), \
                mock.patch.object(BT, "run", return_value=True) as run:
            self.assertEqual(BT.main(), 0)
        self.assertEqual(run.call_args[0][-1], "arm64")


class CheckScript(unittest.TestCase):
    def lines(self, arch, media="usb"):
        return BT.check_script("linux", media, arch).splitlines()

    def test_arch_lines(self):
        amd64, arm64 = self.lines("amd64"), self.lines("arm64")
        self.assertIn("check llvm-gone '! ls /usr/lib/x86_64-linux-gnu/libLLVM* >/dev/null 2>&1'", amd64)
        self.assertIn("check llvm-gone '! ls /usr/lib/aarch64-linux-gnu/libLLVM* >/dev/null 2>&1'", arm64)
        names = lambda ls: [l.split()[1] for l in ls if l.startswith("check ")]
        self.assertIn("arm-firmware-gone", names(amd64))
        self.assertNotIn("x86-firmware-gone", names(amd64))
        self.assertNotIn("arm-firmware-kept", names(amd64))
        self.assertIn("x86-firmware-gone", names(arm64))
        self.assertIn("arm-firmware-kept", names(arm64))
        self.assertNotIn("arm-firmware-gone", names(arm64))
        for ls in (amd64, arm64):
            # No tag is typed, and each check is there once.
            self.assertFalse([l for l in ls if BT.ARCH_LINE.match(l)])
            self.assertEqual(len(names(ls)), len(set(names(ls))))
        # The splash's theme in the initrd and the root: amd64's alone (plymouth.md, OQ13).
        for n in ("initrd-plymouth", "plymouth-theme"):
            self.assertIn(n, names(amd64))
            self.assertNotIn(n, names(arm64))
        # fusermount3 is the layer's own on arm64 alone (rescue-tui.md, "More tools").
        self.assertIn("user-tools-fuse", names(arm64))
        self.assertNotIn("user-tools-fuse", names(amd64))
        # The rest is the same for both, in the same order.
        common = lambda ls: [l for l in ls if "firmware-" not in l and "llvm-gone" not in l
                             and not re.match(r"check (initrd-plymouth|plymouth-theme|user-tools-fuse) ", l)]
        self.assertEqual(common(amd64), common(arm64))
        self.assertIn("check modem-firmware-kept 'ls -d /usr/lib/firmware/qcom/sdx61'", arm64)

    def test_the_filter(self):
        tmp = tempfile.mkdtemp(prefix="a4-checks-")
        self.addCleanup(shutil.rmtree, tmp)
        os.makedirs(os.path.join(tmp, "p"))
        with open(os.path.join(tmp, "p", "checks.sh"), "w") as f:
            f.write("# a comment\n\ncheck a 'x'\n[amd64] check b 'y'\n[arm64] check c 'z'\n"
                    "[riscv64] check d 'w'\n [arm64] check e 'v'\n")
        with mock.patch.object(BT, "HERE", tmp):
            self.assertEqual(BT.check_script("p", "cdrom"),
                             "check a 'x'\ncheck b 'y'\n[riscv64] check d 'w'\n [arm64] check e 'v'\n")
            self.assertEqual(BT.check_script("p", "cdrom", "arm64"),
                             "check a 'x'\ncheck c 'z'\n[riscv64] check d 'w'\n [arm64] check e 'v'\n")

    def test_two_sticks(self):
        names = lambda s: [l.split()[1] for l in s.splitlines() if l.startswith("check ")]
        base = names(BT.check_script("linux", "usb"))
        both = BT.check_script("linux", "usb", booted_id="0a1b2c3d-0000-4000-8000-00000000abcd")
        self.assertEqual(names(both), base + ["other-stick-first", "cdrom-on-booted-stick", "booted-image",
                                              "booted-stick-menu"])
        self.assertIn('test "$i" = "0a1b2c3d-0000-4000-8000-00000000abcd"', both)
        # An older stick's menu under UEFI: the other stick's menu by design, so
        # its own checks, and none of the ones that must fail there.
        old = names(BT.check_script("linux", "usb", booted_id="x", old_menu=True))
        self.assertEqual(old, [n for n in base if n not in ("hostname", "live-media")]
                         + ["other-stick-first", "other-stick-menu", "no-live-media", "stick-backup-refuses"])


# make-img.sh's head on amd64 (GFX_CFG) for the design GRUB_DESIGN names, and the first line of the
# submenu's body (docs/design/plymouth.md, "GRUB theme").
with open(MAKE_IMG, encoding="utf-8") as _f:
    (GRUB_DESIGN,) = re.findall(r"^GRUB_DESIGN=(\S+)$", _f.read(), re.M)
GRUB_HEAD = """\
if [ "$grub_platform" = "pc" ]; then insmod vbe; insmod png; insmod jpeg; insmod gfxmenu; insmod gfxterm_background; fi
set gfxmode=auto
set bko_design_dir=
if [ -z "$bko_design" -o ! -f "$prefix/themes/$bko_design/theme.txt" ]; then set bko_design=%s; fi
if [ "$bko_menu" != "text" -a -f "$prefix/themes/$bko_design/theme.txt" ]; then
    if loadfont unicode; then
        if terminal_output --append gfxterm; then
            terminal_output --remove console
            set bko_design_dir=$prefix/themes/$bko_design
            if [ -f "$bko_design_dir/terminal.jpg" ]; then background_image "$bko_design_dir/terminal.jpg"; fi
            set theme=$bko_design_dir/theme.txt
            for i in restore backup options; do
                if [ ! -f "$bko_design_dir/drawn-rows.txt" -a ! -f "$bko_design_dir/icons/$i.png" ]; then set theme=$bko_design_dir/options.txt; fi
            done
            export theme
        fi
    fi
fi
export bko_design_dir""" % GRUB_DESIGN
GRUB_SUBMENU = """if [ -n "$bko_design_dir" ]; then
    set theme=$bko_design_dir/options.txt
    if [ -f "$bko_design_dir/options-$grub_platform.txt" ]; then set theme=$bko_design_dir/options-$grub_platform.txt; fi
fi""".replace("\n", "\n    ")


def spec_menu(test=True, serial="ttyS0", hide_restore=False, timeout=None, lowmem_everywhere=False):
    """A menu of docs/design/boot-menu.md's shape, as make-img.sh writes it (for boot-test.py's
    menu helpers, without a build): the top two (toram bko.lowmem=auto; on a --test image their
    console on the serial line too), Other Options... with Advanced's entries in it.
    LOWMEM_EVERYWHERE: bko.lowmem=auto on a serial twin too (wrong).  As make-img.sh writes it
    since the plymouth branch (docs/design/plymouth.md): $bko_test_args after $bko_media, exported
    in the head after a comment line; SCREEN and gfxpayload=keep on the entries whose console is the
    screen (amd64), VGA text under BIOS on the others; the GRUB design's block and classes (amd64)."""
    amd64 = serial == "ttyS0"
    pc_text = 'if [ "$grub_platform" = "pc" ]; then set gfxpayload=text; else set gfxpayload=keep; fi'

    def entry(title, eid, args, ind, picture=""):
        picture = f" --class {picture}" if picture and amd64 else ""
        text = "console=" in args or "nomodeset" in args.split()
        words = args if text or not amd64 else " ".join(w for w in (args, " ".join(SCREEN)) if w)
        return (f'{ind}menuentry "{title}" --id {eid}{picture} {{\n{ind}    {pc_text if text and amd64 else "set gfxpayload=keep"}\n'
                f"{ind}    linux  /casper/vmlinuz layerfs-path=x.squashfs hostname=backotter nopersistent $bko_media "
                f"$bko_test_args {words} ---\n{ind}    initrd /casper/initrd\n{ind}}}\n")
    gfx = GRUB_HEAD + "\n" if amd64 else ""

    def hidden(text):
        return 'if [ -e "($bko_disk,gpt4)/restorable.json" ]; then\n' + text + "fi\n" if hide_restore else text
    sc = f"console=tty0 console={serial},115200n8"
    top = sc + " " if test else ""
    default = f'set default="{BT.TEST_DEFAULT}"' if test else 'set default=""'
    harmless = "|".join(p.rsplit(">", 1)[1] for p in BT.HARMLESS)
    lowmem = " bko.lowmem=auto" if lowmem_everywhere else ""
    return (f"set timeout={timeout or ('3' if test else '-1')}\n{default.ljust(64)}\n\n"
            "loadfont unicode\n\n"
            "# Extra kernel words for every entry: empty in every image; only the QEMU tests set it.\n"
            "export bko_test_args\n\n"
            "if serial --unit=0 --speed=115200; then terminal_input console serial; terminal_output console serial; fi\n"
            "if [ -f ($bko_disk,gpt3)/backotter/boot.env ]; then\n"
            "    load_env --skip-sig --file ($bko_disk,gpt3)/backotter/boot.env bko_default bko_timeout bko_menu\n"
            "fi\n"
            "if regexp --set=1:bko_leaf '^advanced>(bko-rescue|bko-rescue-nomodeset)$' \"$bko_default\"; then\n"
            '    set bko_default="other>$bko_leaf"\n'
            "elif regexp --set=1:bko_leaf '^advanced>more>(bko-rescue-serial|bko-rescue-toram|bko-rescue-toram-serial)$' "
            '"$bko_default"; then\n'
            '    set bko_default="other>$bko_leaf"\n'
            f"elif regexp --set=1:bko_leaf '^other>advanced>({harmless})$' "
            '"$bko_default"; then\n'
            '    set bko_default="other>$bko_leaf"\n'
            "fi\n"
            f"if regexp '^other>({harmless})$' \"$bko_default\"; then\n"
            '    set default="$bko_default"\n    set timeout="$bko_timeout"\n'
            + ("    terminal_input console\n" if serial == "ttyS0" else "") + "fi\n"
            + gfx +
            "# An entry by its id path, for the QEMU tests.\n"
            'if [ -n "$bko_entry" ]; then set default="$bko_entry"; set timeout=1; fi\n\n'
            + entry("Restore this PC", "bko-restore-ram", top + "toram bko.lowmem=auto bko.restore", "",
                    "restore")
            + entry("Back up this PC", "bko-backup-ram", top + "toram bko.lowmem=auto bko.stick-backup", "",
                    "backup")
            + ('submenu "Other Options..." --id other --class options {\n    ' + GRUB_SUBMENU + "\n" if amd64 else
               'submenu "Other Options..." --id other {\n')
            + hidden(entry(f"Restore this PC (serial console {serial})", "bko-restore-serial", sc + " bko.restore",
                           "    "))
            + entry(f"Back up this PC (serial console {serial})", "bko-backup-serial", sc + " bko.stick-backup" + lowmem,
                    "    ")
            + entry("BackOtter menu", "bko-rescue", "", "    ")
            + entry("BackOtter menu (safe graphics)", "bko-rescue-nomodeset", "nomodeset", "    ")
            + entry(f"BackOtter menu (serial console {serial})", "bko-rescue-serial", sc, "    ")
            + entry("BackOtter menu (run from RAM)", "bko-rescue-toram", "toram", "    ")
            + entry(f"BackOtter menu (run from RAM, serial console {serial})", "bko-rescue-toram-serial", sc + " toram",
                    "    ")
            + entry("BackOtter rescue (dry run)", "bko-rescue-dry-run", "bko.dry-run", "    ")
            + '    menuentry "Reboot" --id bko-reboot {\n        reboot\n    }\n'
            + '    if [ "$grub_platform" = "efi" ]; then\n'
            + '    menuentry "UEFI firmware settings" --id bko-fwsetup {\n        fwsetup\n    }\n'
            + "    menuentry 'Boot from next volume' { exit 1 }\n    fi\n}\n")


def boot_env_default(head, value):
    """What the menu's head lines HEAD (make-img.sh's BOOT_ENV_CFG among them) make the default
    when boot.env's bko_default is VALUE, as GRUB runs them: an old path's alias first (the
    "regexp --set=1:bko_leaf" tests, if and elif: the first that matches), then the harmless
    ids' regexp; None when that rejects it.  GRUB's regexps here are POSIX EREs that Python's
    re reads the same."""
    v = value
    for n, line in enumerate(head):
        m = re.search(r"""regexp --set=1:bko_leaf '([^']*)' "\$bko_default"; then$""", line)
        if m:
            leaf = re.search(m[1], v)
            if leaf:
                v = re.fullmatch(r'\s*set bko_default="([^"$]*)\$bko_leaf"', head[n + 1])[1] + leaf[1]
                break
    tests = [re.search(r"""^\s*if regexp '([^']*)' "\$bko_default"; then$""", line) for line in head]
    (harmless,) = [m[1] for m in tests if m]
    return v if re.search(harmless, v) else None


def applied_branch(head):
    """The lines inside the head's branch that takes boot.env's default (BOOT_ENV_CFG's "if regexp
    '^other>(...)$' "$bko_default"; then" up to its own fi), comments left out."""
    (start,) = [n for n, line in enumerate(head) if re.match(r"""\s*if regexp '\^other>\(""", line)]
    depth, out = 0, []
    for line in head[start + 1:]:
        if re.match(r"\s*if\b", line):
            depth += 1
        elif re.match(r"\s*fi\b", line):
            if not depth:
                return out
            depth -= 1
        if not line.strip().startswith("#"):
            out.append(line.strip())
    raise AssertionError("the branch has no fi")


class BootMenuHarness(unittest.TestCase):
    """boot-test.py's side of docs/design/boot-menu.md: entries by id path, the default patched
    into make-img.sh's fixed field, the menu's shape, GRUB on the serial line, boot.env, and the
    new modes' flags."""

    def test_menu_items(self):
        t = {i["path"]: i for i in BT.menu_items(spec_menu())}
        self.assertEqual([p for p, i in t.items() if i["depth"] == 0], ["bko-restore-ram", "bko-backup-ram", "other"])
        self.assertEqual(t["other"]["kind"], "submenu")
        self.assertNotIn("other>advanced", t)
        self.assertEqual(t["other>bko-rescue-toram-serial"]["depth"], 1)
        self.assertEqual(t["other>bko-rescue-toram-serial"]["linux"][-3:],
                         ["console=ttyS0,115200n8", "toram", "---"])
        self.assertEqual(t["bko-restore-ram"]["linux"][-4:], ["toram", "bko.lowmem=auto", "bko.restore", "---"])
        self.assertEqual(t["other>bko-reboot"]["body"], ["reboot"])
        self.assertIsNone(t["other>bko-reboot"]["linux"])
        self.assertEqual(t["other>Boot from next volume"]["body"], ["exit 1"])
        self.assertEqual(t["other>bko-fwsetup"]["title"], "UEFI firmware settings")
        # Quoted ids, a brace inside an entry's lines, comments.
        got = BT.menu_items("# menuentry \"x\" --id no {\nmenuentry 'A' --id='a' {\n  echo '{'\n}\n"
                            "submenu \"S\" --id \"s\" {\n  menuentry \"B\" {\n  }\n}\n")
        self.assertEqual([i["path"] for i in got], ["a", "s", "s>B"])

    def write_img(self, text, at=(4096, 70000)):
        tmp = tempfile.mkdtemp(prefix="bm-img-")
        self.addCleanup(shutil.rmtree, tmp)
        img = os.path.join(tmp, "i.img")
        b = bytearray(128 << 10)
        for a in at:
            b[a:a + len(text)] = text
        with open(img, "wb") as f:
            f.write(b)
        return img, tmp

    def test_default_patches(self):
        text = spec_menu().encode()
        img, tmp = self.write_img(text)
        at = text.index(b'set default="')
        got = BT.default_patches(img, tmp, BT.TORAM_PATH, text)
        new = f'set default="{BT.TORAM_PATH}"'.ljust(64).encode()
        self.assertEqual(got, [(4096 + at, new), (70000 + at, new)])
        # The field's width is kept: the line after it stays where it was.
        patched = bytearray(text)
        patched[at:at + 64] = new
        self.assertEqual(BT.DEFAULT_FIELD.search(bytes(patched))[1].decode(), BT.TORAM_PATH)
        self.assertEqual(patched[at + 64:], text[at + 64:])
        with self.assertRaisesRegex(RuntimeError, "no entry other>nothing"):
            BT.default_patches(img, tmp, "other>nothing", text)
        # The older menus' paths: not there now.
        with self.assertRaisesRegex(RuntimeError, "no entry advanced>more>bko-rescue-toram-serial"):
            BT.default_patches(img, tmp, "advanced>more>bko-rescue-toram-serial", text)
        with self.assertRaisesRegex(RuntimeError, "no entry other>advanced>bko-rescue-toram-serial"):
            BT.default_patches(img, tmp, "other>advanced>bko-rescue-toram-serial", text)
        # --default-restore's: the top entry.
        self.assertEqual(BT.default_patches(img, tmp, "bko-restore-ram", text)[0][1],
                         'set default="bko-restore-ram"'.ljust(64).encode())
        short = text.replace(f'set default="{BT.TEST_DEFAULT}"'.ljust(64).encode(), f'set default="{BT.TEST_DEFAULT}"'.encode())
        img2, tmp2 = self.write_img(short)
        with self.assertRaisesRegex(RuntimeError, "too short"):
            BT.default_patches(img2, tmp2, BT.TORAM_PATH, short)
        # An older image's flat menu: the entry's number, as before.
        old = (b"set timeout=3\nset default=3\n" + b"".join(
            b'menuentry "%s" --id %s {\n}\n' % (e, e) for e in
            (b"bko-rescue", b"bko-rescue-toram", b"bko-rescue-nomodeset", b"bko-rescue-serial", b"bko-rescue-toram-serial")))
        img3, tmp3 = self.write_img(old, at=(512,))
        self.assertEqual(BT.default_patches(img3, tmp3, BT.TORAM_PATH, old), [(512 + len(b"set timeout=3\nset default="), b"4")])
        self.assertEqual(BT.toram_patches.__doc__.split()[0], "default_patches")
        # Words between the id and the brace, as "--class NAME".
        classes = re.sub(rb"(--id \S+) \{", rb"\1 --class x {", old)
        self.assertEqual(classes.count(b" --class x {"), 5)
        img4, tmp4 = self.write_img(classes, at=(512,))
        self.assertEqual(BT.default_patches(img4, tmp4, BT.TORAM_PATH, classes)[0][1], b"4")

    def test_inimage_finds_the_entries(self):
        """testvm/restmem/inimage.sh's changes to a copy of the menu, run on a file that holds only
        that menu: with the entries' classes and, as in older images, without."""
        text = pathlib.Path(REPO, "testvm", "restmem", "inimage.sh").read_text()
        lowmem, = [p for p in re.findall(r"<<'PY'.*?\n(.*?)\nPY\n", text, re.S) if "bko.lowmem   " in p]
        for menu in (spec_menu(), re.sub(r" --class \S+ \{", " {", spec_menu())):
            img, tmp = self.write_img(menu.encode())
            stick = os.path.join(tmp, "stick")
            os.mkdir(stick)
            # The real boot-test.py, but for the two functions that need xorriso and qemu-io.
            with open(os.path.join(stick, "boot-test.py"), "w") as f:
                f.write(f"import sys\nsys.path.insert(0, {STICK!r})\n"
                        f"exec(compile(open({os.path.join(STICK, 'boot-test.py')!r}).read(), 'boot-test.py', 'exec'))\n"
                        f"def menu_cfg(img, tmp): return {menu.encode()!r}\n"
                        "def write_overlay(qcow, img, off, data, tmp):\n"
                        "    with open(f'{qcow}.{off}', 'wb') as f: f.write(data)\n")
            for mode, entry, gone, words in (("", "bko-rescue-serial", "console=tty0 ", "bko.lowmem   "),
                                             ("default", "bko-restore-ram", " bko.restore ", " " * 13)):
                qcow = os.path.join(tmp, "q" + mode)
                r = subprocess.run([sys.executable, "-I", "-", stick, img, qcow, tmp, mode], input=lowmem, text=True,
                                   capture_output=True)
                self.assertEqual((r.returncode, r.stderr), (0, ""), mode)
                out = [pathlib.Path(f"{qcow}.{off}").read_text() for off in (4096, 70000)]
                self.assertEqual(out[0], out[1])
                was = next(i for i in BT.menu_items(menu) if i["id"] == entry)
                now = next(i for i in BT.menu_items(out[0]) if i["id"] == entry)
                self.assertEqual(" ".join(now["linux"]), " ".join(" ".join(was["linux"]).replace(gone, words, 1).split()))
                self.assertEqual(BT.DEFAULT_FIELD.search(out[0].encode())[1].decode(), was["path"])

    def test_menu_shape(self):
        for test in (True, False):
            checks = BT.menu_shape_checks(spec_menu(test=test).encode())
            self.assertEqual([n for n, _, _ in checks],
                             ["menu-top", "menu-timeout", "menu-restore", "menu-lowmem", "menu-dry-run", "menu-paths"])
            self.assertTrue(all(ok for _, ok, _ in checks), checks)
        bad = dict((n, ok) for n, ok, _ in BT.menu_shape_checks(spec_menu(hide_restore=True).encode()))
        self.assertFalse(bad["menu-restore"])
        bad = dict((n, ok) for n, ok, _ in BT.menu_shape_checks(spec_menu(timeout="10").encode()))
        self.assertFalse(bad["menu-timeout"])
        flipped = spec_menu().replace('menuentry "Restore this PC" --id bko-restore-ram', 'menuentry "Restore" --id bko-restore-ram')
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.menu_shape_checks(flipped.encode()))["menu-top"])
        # The dry run's entry (rescue-tui.md, D14): there, titled so, and bko.dry-run on it alone.
        for bad in (spec_menu().replace("--id bko-rescue-dry-run", "--id x"),
                    spec_menu().replace('"BackOtter rescue (dry run)"', '"Dry run"'),
                    spec_menu().replace("$bko_media $bko_test_args nomodeset ---", "$bko_media $bko_test_args nomodeset bko.dry-run ---")):
            self.assertFalse(dict((n, ok) for n, ok, _ in BT.menu_shape_checks(bad.encode()))["menu-dry-run"])
        # An image from before RT13 (its console's old menu first) has no dry run's entry: not
        # wanted there (D7).  One whose console shows bko-rescue first wants it.
        no_dry = spec_menu().replace("--id bko-rescue-dry-run", "--id x")
        checks = BT.menu_shape_checks(no_dry.encode())
        old_log = b"BackOtter rescue stick (placeholder console) on backotter\r\n  1) Shell\r\nChoose [1-6]: "
        new_log = (b"BackOtter rescue stick: the menu, on backotter\r\n\x1b[7m Arrows: move | s: shell | "
                   b"L: lines | C: colour | P: plain\x1b[0m\r\nChoose [1-6]: ")
        gated = dict((n, (ok, d)) for n, ok, d in BT.dry_run_gate(checks, old_log))
        self.assertTrue(gated["menu-dry-run"][0], gated["menu-dry-run"])
        self.assertIn("before RT13", gated["menu-dry-run"][1])
        self.assertEqual([c for c in BT.dry_run_gate(checks, old_log) if c[0] != "menu-dry-run"],
                         [c for c in checks if c[0] != "menu-dry-run"], "only menu-dry-run")
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.dry_run_gate(checks, new_log))["menu-dry-run"])
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.dry_run_gate(checks, old_log + new_log))["menu-dry-run"])
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.dry_run_gate(checks, b"login: "))["menu-dry-run"])
        gone = spec_menu().replace("--id bko-rescue-toram-serial", "--id x")
        checks = dict((n, (ok, d)) for n, ok, d in BT.menu_shape_checks(gone.encode()))
        self.assertEqual(checks["menu-paths"], (False, "missing: other>bko-rescue-toram-serial"))
        # The third top item is Other Options..., not the old Advanced...
        old_top = spec_menu().replace('submenu "Other Options..." --id other', 'submenu "Advanced..." --id advanced')
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.menu_shape_checks(old_top.encode()))["menu-top"])
        # bko.lowmem=auto only on the top two (boot-menu.md, "Automatic low-RAM mode"), bko.lowmem
        # on none (the user removed the low-RAM entries).
        checks = dict((n, (ok, d)) for n, ok, d in BT.menu_shape_checks(spec_menu(lowmem_everywhere=True).encode()))
        self.assertEqual(checks["menu-lowmem"], (False, "automatic low-RAM entries bko-restore-ram, bko-backup-ram: "
                                                        "toram bko.lowmem=auto; bko.lowmem=auto on others too: "
                                                        "other>bko-backup-serial; bko.lowmem on none"))
        for bad in ("toram bko.restore ---", "bko.lowmem=auto bko.restore ---", "toram bko.lowmem bko.restore ---"):
            menu = spec_menu().replace("toram bko.lowmem=auto bko.restore ---", bad)
            self.assertFalse(dict((n, ok) for n, ok, _ in BT.menu_shape_checks(menu.encode()))["menu-lowmem"], bad)
        forced = spec_menu().replace('hostname=backotter nopersistent $bko_media $bko_test_args nomodeset ---',
                                     'hostname=backotter nopersistent $bko_media $bko_test_args nomodeset bko.lowmem ---')
        self.assertNotEqual(forced, spec_menu())
        self.assertEqual(dict((n, (ok, d)) for n, ok, d in BT.menu_shape_checks(forced.encode()))["menu-lowmem"][1],
                         "automatic low-RAM entries bko-restore-ram, bko-backup-ram: toram bko.lowmem=auto; on no "
                         "other entry; bko.lowmem on other>bko-rescue-nomodeset")
        # A --test image's top two put the console on the serial line (--default-restore boots
        # them); a release image's don't.
        for test, menu in ((True, spec_menu(test=True).replace("console=tty0 console=ttyS0,115200n8 toram", "toram")),
                           (False, spec_menu(test=False).replace(" toram bko.lowmem=auto",
                                                                  " console=tty0 console=ttyS0,115200n8 toram bko.lowmem=auto"))):
            with self.subTest(test=test):
                self.assertFalse(dict((n, ok) for n, ok, _ in BT.menu_shape_checks(menu.encode()))["menu-top"])
        self.assertTrue(dict((n, ok) for n, ok, _ in
                             BT.menu_shape_checks(spec_menu(serial="ttyAMA0").encode()))["menu-top"])

    def test_boot_env_aliases(self):
        # The menu's head takes the harmless ids and, as aliases, their paths in the older
        # menus (before Other Options; Advanced inside Other Options); nothing else.
        head = head_lines(spec_menu())
        for p in BT.HARMLESS:
            self.assertEqual(boot_env_default(head, p), p)
        self.assertEqual(set(BT.BOOT_ENV_ALIASES.values()), set(BT.HARMLESS))
        for old, new in BT.BOOT_ENV_ALIASES.items():
            self.assertEqual(boot_env_default(head, old), new)
        self.assertEqual(len(BT.BOOT_ENV_ALIASES), 10)
        for p in ("", "bko-restore-ram", "bko-backup-ram", "other>bko-restore", "other>bko-backup",
                  "other>bko-restore-serial", "other>bko-backup-serial", "other>bko-reboot", "other>bko-fwsetup",
                  "other>advanced>bko-restore-serial", "other>advanced>bko-backup-serial", "other>advanced>bko-reboot",
                  "other>advanced>bko-fwsetup", "advanced>bko-restore", "advanced>bko-backup",
                  "advanced>more>bko-fwsetup", "advanced>bko-rescue-serial", "other>advanced>more>bko-rescue-serial",
                  "other>more>bko-rescue-serial", "advanced>more>bko-rescue", "xadvanced>bko-rescue",
                  "advanced>bko-rescue-x", "other>advanced>bko-rescue ", "other>bko-rescue ", "xother>bko-rescue"):
            self.assertIsNone(boot_env_default(head, p), p)

    def test_grub_on_the_serial_line(self):
        grub = (b"\x1b[2J\x1b[1;1H      GNU GRUB  version 2.14\r\n\x1b[7m Restore this PC \x1b[0m\r\n Back up this PC\r\n"
                b" Other Options...\r\n The highlighted entry will be executed automatically in 5s. \r\x1b[K4s")
        log = grub + b"\r\nEFI stub: Loaded initrd\r\n[    0.000000] Linux version 7.2\r\nChoose [1-6]: "
        self.assertEqual(BT.grub_serial_check(log)[:2], ("grub-serial", True))
        self.assertEqual(BT.grub_countdown(log), 5)
        # Seen only after the kernel started (the console's own menu): not GRUB's.
        late = b"EFI stub: Loaded initrd\r\n" + grub
        name, ok, detail = BT.grub_serial_check(late)
        self.assertFalse(ok)
        self.assertIn("Restore this PC", detail)
        self.assertIsNone(BT.grub_countdown(late))

    def test_menu_spec_keys_from_the_console(self):
        # spec_menu, as make-img.sh writes the head: a boot.env default taken reads keys from the
        # console alone (amd64), its timeout first; arm64's menu has no such line.
        self.assertEqual(applied_branch(head_lines(spec_menu())),
                         ['set default="$bko_default"', 'set timeout="$bko_timeout"', "terminal_input console"])
        self.assertEqual(applied_branch(head_lines(spec_menu(serial="ttyAMA0"))),
                         ['set default="$bko_default"', 'set timeout="$bko_timeout"'])

    def test_make_img_boot_env_takes_serial_keys_off(self):
        # make-img.sh's BOOT_ENV_CFG: its @SERIAL_KEYS@ marker last in the branch that takes the
        # default, and SERIAL_KEYS put there only with SERIAL_CFG (amd64).
        cfg = make_img_cfg("BOOT_ENV_CFG")
        branch = applied_branch(cfg.splitlines())
        self.assertEqual(branch[0], 'set default="$bko_default"')
        self.assertEqual(branch[-1], "@SERIAL_KEYS@")
        self.assertEqual(cfg.count("@SERIAL_KEYS@"), 1)
        bash = shutil.which("bash")
        if not bash or subprocess.run([bash, "-c", "((BASH_VERSINFO[0] >= 4))"]).returncode:
            self.skipTest("needs bash 4, as make-img.sh does")
        with open(MAKE_IMG) as f:
            text = f.read()
        start = text.index("IFS= read -r -d '' BOOT_ENV_CFG <<'EOF'")
        end = text.index("\n", text.index("BOOT_ENV_CFG=${BOOT_ENV_CFG//$'@SERIAL_KEYS@\\n'/$SERIAL_KEYS}")) + 1
        for arch, want in (("amd64", ["terminal_input console"]), ("arm64", [])):
            with self.subTest(arch=arch):
                r = subprocess.run([bash, "-c", f"arch={arch} CONFIG_PART=3 BOOT_ENV_TIMEOUT=10\n"
                                    + text[start:end] + 'printf "%s" "$BOOT_ENV_CFG"'],
                                   capture_output=True, text=True, check=True)
                self.assertNotIn("@", r.stdout)
                got = applied_branch(r.stdout.splitlines())
                self.assertEqual(got[:1], ['set default="$bko_default"'])
                self.assertEqual([ln for ln in got if ln.startswith("terminal_")], want)
                if want:
                    self.assertEqual(got[-1], "terminal_input console")

    def test_countdown_tick(self):
        raw = (b"\x1b[48;01H   The highlighted entry will be executed automatically in 5s.                 \x1b[07;78H"
               b"\x1b[48;01H   The highlighted entry will be executed automatically in 4s.    ")
        self.assertEqual(BT.countdown_tick().search(raw)[1], b"5")
        self.assertEqual(BT.countdown_tick(5).search(raw)[1], b"4")
        self.assertIsNone(BT.countdown_tick(4).search(raw))
        self.assertEqual(BT.countdown_tick().search(b"executed \x1b[0mautomatically in\x1b[1m 12 s")[1], b"12")
        # "in 14s" is no tick under 5.
        self.assertIsNone(BT.countdown_tick(5).search(b"executed automatically in 14s"))
        # The noise: no key that does anything in GRUB's menu, but a key (the space).
        self.assertEqual(BT.SERIAL_NOISE, "\x00 ")
        self.assertFalse(set(BT.SERIAL_NOISE) & set("ec\r\n\x1b0123456789^v"))
        self.assertEqual(BT.NOISE_MODES, ("bios", "uefi"))

    def noisy_console(self, serial, after=b""):
        """A Console on a pipe that holds SERIAL (what the guest printed), its log in a temporary
        file, AFTER put on the pipe once something is sent to the guest (what it printed after the
        noise); returns it, the log's path and what was sent to the guest."""
        tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, tmp)
        r, w = os.pipe()
        os.write(w, serial)
        self.addCleanup(os.close, w)
        sent = io.BytesIO()

        class Guest:
            def write(self, data):
                nonlocal after
                sent.write(data)
                if after:
                    os.write(w, after)
                    after = b""

            def flush(self):
                pass
        proc = mock.Mock(stdout=os.fdopen(r, "rb", buffering=0), stdin=Guest())
        self.addCleanup(proc.stdout.close)
        log_path = os.path.join(tmp, "serial.log")
        log = open(log_path, "wb")
        self.addCleanup(log.close)
        return BT.Console(proc, log), log_path, sent

    def grub_ticks(self, *secs):
        return b"".join(b"\x1b[48;01H   The highlighted entry will be executed automatically in %ds.   " % n
                        for n in secs)

    def test_serial_noise_and_the_countdown_goes_on(self):
        # A default from boot.env that reads no serial keys: the ticks go on after the noise,
        # down to the kernel and the console.  Two ticks came in one read before the noise: it
        # went in at the later one.
        con, log_path, sent = self.noisy_console(
            self.grub_ticks(5, 4), self.grub_ticks(3, 2, 1) + b"\x1b[2J[    0.000000] Linux version 7.2\r\nChoose [1-6]: ")
        host = []
        said, got = BT.serial_noise(con, log_path, host, "boot-env-serial-noise", timeout=5)
        self.assertEqual((host, got), ([], None))
        self.assertIn("at 4 s of GRUB's countdown, which went on", said)
        self.assertNotIn("kernel", said)
        self.assertEqual(sent.getvalue(), b"\x00 ")
        # The console's menu is still there for boot()'s wait.
        self.assertEqual(con.expect(BT.MENU, BT.LOGIN, BT.FAILURE, timeout=1), 0)

    def test_serial_noise_at_the_last_tick(self):
        # The noise at 1 s: GRUB prints no 0 s tick, the kernel's start says the countdown went on.
        con, log_path, sent = self.noisy_console(self.grub_ticks(5, 4, 3, 2, 1),
                                                 b"\x1b[2J[    0.000000] Linux version 7.2\r\nChoose [1-6]: ")
        host = []
        said, got = BT.serial_noise(con, log_path, host, "boot-env-serial-noise", timeout=5)
        self.assertEqual((host, got), ([], None))
        self.assertIn("at 1 s of GRUB's countdown, which went on (the kernel started)", said)
        self.assertEqual(con.expect(BT.MENU, BT.LOGIN, BT.FAILURE, timeout=1), 0)

    def test_serial_noise_and_a_tick_read_before_it(self):
        # Ticks 5 and 4 in one read, then the noise, and GRUB stops: the 4 tick, printed before
        # the noise, proves nothing.
        con, log_path, sent = self.noisy_console(self.grub_ticks(5, 4))
        host = []
        with mock.patch.object(BT, "NOISE_WAIT_S", 0.3), self.assertRaises(TimeoutError) as e:
            BT.serial_noise(con, log_path, host, "boot-env-serial-noise", timeout=5)
        self.assertIn("countdown stopped at 4 s", str(e.exception))
        self.assertEqual([(n, ok) for n, ok, _ in host], [("boot-env-serial-noise", False)])

    def test_serial_noise_and_the_countdown_stops(self):
        # An image from before the fix: GRUB reads the space, clears the countdown and waits.
        con, log_path, sent = self.noisy_console(self.grub_ticks(5) + b"\x1b[48;01H" + b" " * 70)
        host = []
        with mock.patch.object(BT, "NOISE_WAIT_S", 0.3), self.assertRaises(TimeoutError) as e:
            BT.serial_noise(con, log_path, host, "boot-env-serial-noise", timeout=5)
        self.assertIn("countdown stopped at 5 s", str(e.exception))
        self.assertEqual(sent.getvalue(), b"\x00 ")
        ((name, ok, detail),) = host
        self.assertEqual((name, ok), ("boot-env-serial-noise", False))
        self.assertIn("which stopped: no tick and no kernel in 0.3 s", detail)

    def test_serial_noise_without_a_countdown(self):
        # The console came first (no countdown seen): FAIL, no noise, and boot() gets the match.
        con, log_path, sent = self.noisy_console(b"[    0.000000] Linux version 7.2\r\nChoose [1-6]: ")
        host = []
        said, got = BT.serial_noise(con, log_path, host, "boot-env-serial-noise", timeout=5)
        self.assertEqual((said, got), (None, 0))
        self.assertEqual([(n, ok) for n, ok, _ in host], [("boot-env-serial-noise", False)])
        self.assertEqual(sent.getvalue(), b"")

    def test_boot_env_noise_under_bios_and_uefi(self):
        # --boot-env: the noise on its first boot (the boot.env default) under BIOS and UEFI on
        # amd64 (not uefi-secureboot, nor arm64, whose menu keeps serial keys); never on the
        # second, whose boot.env is ignored (serial keys kept, its countdown may stop).
        for mode, arch, noise in (("bios", "amd64", "boot-env-serial-noise"), ("uefi", "amd64", "boot-env-serial-noise"),
                                  ("uefi-secureboot", "amd64", None), ("uefi", "arm64", None)):
            with self.subTest(mode=mode, arch=arch), \
                    mock.patch.object(BT, "menu_cfg", return_value=b"set timeout=3\n"), \
                    mock.patch.object(BT, "boot", return_value=True) as boot, mock.patch("builtins.print"):
                self.assertTrue(BT.run_job("i.img", "linux", mode, "usb", "/o/b.log", 300, "u", None, arch,
                                           [], "boot-env", None))
            first, second = boot.call_args_list
            self.assertEqual((first.kwargs["job"], first.kwargs["noise"]), ("env-applied", noise))
            self.assertEqual(first.kwargs["countdown"], ("boot-env-countdown", 5))
            self.assertEqual(second.kwargs["job"], "env-ignored")
            self.assertIsNone(second.kwargs.get("noise"))

    def test_default_restore(self):
        # --default-restore (boot-menu.md, "Automatic low-RAM mode"): which side of the edge,
        # and the checks each side runs.
        self.assertEqual(BT.AUTO_EDGE_KIB, 3 * 1024 * 1024)
        self.assertEqual([BT.auto_kind(m) for m in (512, 2048, 2816, 3584, 4096, 8192)],
                         ["lowmem", "lowmem", "lowmem", "toram", "toram", "toram"])
        names = lambda s: [l.split()[1] for l in s.splitlines() if l.startswith("check ")]
        base = names(BT.check_script("linux", "usb"))
        low = names(BT.check_script("linux", "usb", auto="lowmem"))
        self.assertEqual(low, [n for n in base if n not in BT.AUTO_DROPS] + [
            "auto-cmdline", "auto-memtotal", "auto-no-ram-copy", "auto-mark", "auto-lowmem-mode",
            "auto-thread-cap", "auto-zram", "auto-boot-run"])
        ram = names(BT.check_script("linux", "usb", auto="toram"))
        self.assertFalse(set(ram) & (BT.AUTO_DROPS | BT.TORAM_DROPS), ram)
        self.assertEqual(ram[-7:], ["auto-cmdline", "auto-memtotal", "auto-no-mark", "auto-lowmem-mode",
                                    "auto-thread-cap", "auto-zram", "auto-boot-run"])
        self.assertTrue(set(names(BT.check_script("linux", "usb", ram="toram"))) - BT.AUTO_DROPS < set(ram))
        self.assertIn("bko-restore-ram", BT.HARNESS_PATHS)
        self.assertEqual(BT.AUTO_LOWMEM, {"bko-restore-ram": "bko.restore", "bko-backup-ram": "bko.stick-backup"})
        m = BT.AUTO_LOW_LINE.search("This PC has 1.8 GiB of RAM: running from this stick in low-RAM mode; "
                                    "leave it plugged in until the restore ends.")
        self.assertTrue(m)
        self.assertTrue(BT.AUTO_CAP_LINE.search("SAY low-RAM mode (automatic: under 3.0 GiB of RAM): the archiver "
                                                "runs with 2 thread(s) (BKO_ARCHIVER_THREADS, ...)"))
        # The command line: near the edge (MemTotal a little under the guest's MiB), with
        # another job or another RAM mode, refused.
        for bad in (["--default-restore", "2900"], ["--default-restore", "3072"], ["--default-restore", "3500"],
                    ["--default-restore", "256"],
                    ["--default-restore", "2048", "--toram"], ["--default-restore", "2048", "--low-memory"],
                    ["--default-restore", "2048", "--boot-env"]):
            with self.subTest(bad=bad):
                r = subprocess.run([sys.executable, os.path.join(STICK, "boot-test.py"), "x.img", "uefi", *bad], capture_output=True, text=True)
                self.assertEqual(r.returncode, 2, r.stderr)
                self.assertIn("--default-restore", r.stderr)

    def test_boot_env_block(self):
        b = BT.grub_env_block({"bko_default": "other>bko-rescue-serial", "bko_timeout": "5"})
        self.assertEqual(len(b), 1024)
        self.assertTrue(b.startswith(b"# GRUB Environment Block\nbko_default=other>bko-rescue-serial\n"
                                     b"bko_timeout=5\n#"))
        self.assertEqual(b.rstrip(b"#").count(b"\n"), 3)
        with self.assertRaises(ValueError):
            BT.grub_env_block({"x": "y" * 1024})

    def test_the_backup_scripts(self):
        names = lambda s: [l.split()[1] for l in s.splitlines() if l.startswith("check ")]
        ram = BT.backup_script("backup-ram", BT.SRC_ID)
        self.assertEqual(names(ram), ["backup-ram-run", "backup-ram-done", "backup-ram-p4", "backup-ram-from-ram"])
        self.assertIn(f"backotter/machines/{BT.SRC_ID}/repo", ram)
        setup = BT.backup_script("setup-backup", None)
        self.assertEqual(names(setup), ["setup-backup-run", "setup-backup-done", "setup-backup-p4"])
        for n in ("backup-ram-run", "setup-backup-run"):
            self.assertGreaterEqual(BT.CHECK_TIMEOUT[n], 1800)
        for script in (ram, setup, BT.ENV_APPLIED, BT.ENV_IGNORED, BT.RESTORED_TARGET):
            for line in script.splitlines():
                self.assertTrue(line.startswith("check "), line)
                self.assertLess(len(line), 1000, line[:60])
                # One single-quoted word after the name: check() runs it with sh -c.
                self.assertEqual(line.count("'"), 2, line)
        self.assertIn("printf \"YES\\n\" | bko-stick-backup --password-file /run/bko-bt-pw", ram)
        self.assertEqual(BT.side_log("/o/boot-uefi-boot-env.log", "ignored"), "/o/boot-uefi-boot-env.ignored.log")

    def test_main_takes_the_jobs(self):
        for flags, job, guest in ((["--backup-ram"], "backup", None), (["--boot-env"], "boot-env", None),
                                  (["--restore-otherdisk", HERE], "restore", HERE)):
            with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi"] + flags), \
                    mock.patch.object(BT, "run", return_value=True) as run:
                self.assertEqual(BT.main(), 0)
            self.assertEqual((run.call_args.kwargs["job"], run.call_args.kwargs["guest"], run.call_args.kwargs["ram"]),
                             (job, guest, None))
        with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi"]), \
                mock.patch.object(BT, "run", return_value=True) as run:
            self.assertEqual(BT.main(), 0)
        self.assertIsNone(run.call_args.kwargs["job"])
        for bad in (["--backup-ram", "--zoo", "/z"], ["--restore-otherdisk", HERE, "--zoo", "/z"],
                    ["--backup-ram", "--toram"], ["--boot-env", "--media", "cdrom"], ["--backup-ram", "--boot-env"],
                    ["--restore-otherdisk", "/nonexistent/guest"], ["--boot-env", "--swap-disk"]):
            with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi"] + bad), \
                    mock.patch.object(BT, "run") as run, mock.patch("sys.stderr"), \
                    self.assertRaises(SystemExit) as e:
                BT.main()
            self.assertEqual(e.exception.code, 2, bad)
            run.assert_not_called()
        # --boot-env keeps the zoo.
        with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi", "--boot-env", "--zoo", "/z"]), \
                mock.patch.object(BT, "run", return_value=True) as run:
            self.assertEqual(BT.main(), 0)
        self.assertEqual(run.call_args.kwargs["zoo"], "/z")


def ppm(w, h, fill, boxes=()):
    """A P6 PPM W x H of colour FILL, with BOXES ((x0, y0, x1, y1, colour)) drawn over it."""
    px = bytearray(bytes(fill) * (w * h))
    for x0, y0, x1, y1, c in boxes:
        for y in range(y0, y1):
            px[(y * w + x0) * 3:(y * w + x1) * 3] = bytes(c) * (x1 - x0)
    return b"P6\n%d %d\n255\n" % (w, h) + bytes(px)


def png_pixels(path):
    """An 8-bit RGB PNG with no filter (write_png's), decoded: width, height, RGB bytes."""
    import struct
    import zlib
    with open(path, "rb") as f:
        data = f.read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    at, idat = 8, b""
    w = h = 0
    while at < len(data):
        n, kind = struct.unpack(">I4s", data[at:at + 8])
        body = data[at + 8:at + 8 + n]
        if kind == b"IHDR":
            w, h, depth, colour = struct.unpack(">IIBB", body[:10])
            assert (depth, colour) == (8, 2)
        elif kind == b"IDAT":
            idat += body
        at += 12 + n
    rows = zlib.decompress(idat)
    return w, h, b"".join(rows[y * (w * 3 + 1) + 1:(y + 1) * (w * 3 + 1)] for y in range(h))


class SplashHarness(unittest.TestCase):
    """boot-test.py --screen (docs/design/plymouth.md, "Tests"): the screen transport in the menu's
    $bko_test_args, the screendumps and what they show, the guest's screen checks, the host's."""
    GRUB = [(0, 0, 160, 100, BT.THEME_RGB), (60, 4, 100, 18, BT.LOGO_RGB), (50, 30, 110, 34, BT.LOGO_RGB)]
    SPLASH = [(0, 0, 160, 100, BT.THEME_RGB), (60, 36, 100, 48, BT.LOGO_RGB), (76, 66, 84, 70, (255, 255, 255))]
    TEXT = [(0, 0, 160, 100, (0, 0, 0))] + [(2, y, 120, y + 3, (200, 200, 200)) for y in range(2, 98, 6)]
    # The viewer early in the initrd (PL10, F5): black but for the subtitle.
    EMPTY_VIEWER = [(0, 0, 160, 100, (0, 0, 0)), (70, 90, 72, 91, (200, 200, 200))]
    # systemd's emergency prompt (PL10's PNG 29): a few lines at the top of a black tty1.
    EMERGENCY = [(0, 0, 160, 100, (0, 0, 0))] + [(0, y, 60, y + 1, (200, 200, 200)) for y in (1, 3, 5, 7)]

    def write_img(self, text, at=(4096, 70000)):
        tmp = tempfile.mkdtemp(prefix="pl8-img-")
        self.addCleanup(shutil.rmtree, tmp)
        img = os.path.join(tmp, "i.img")
        b = bytearray(128 << 10)
        for a in at:
            b[a:a + len(text)] = text
        with open(img, "wb") as f:
            f.write(b)
        return img, tmp

    def test_test_args_patches(self):
        text = spec_menu().encode()
        img, tmp = self.write_img(text)
        comment = b"# Extra kernel words for every entry: empty in every image; only the QEMU tests set it."
        at = text.index(comment)
        got = BT.test_args_patches(img, tmp, BT.TRANSPORT_ARGS, text)
        new = f'set bko_test_args="{BT.TRANSPORT_ARGS}"'.encode().ljust(len(comment))
        self.assertEqual(got, [(4096 + at, new), (70000 + at, new)])
        patched = text[:at] + new + text[at + len(comment):]
        self.assertEqual(len(patched), len(text))
        head = head_lines(patched.decode())
        n = head.index(new.decode())
        self.assertEqual(head[n + 1], "export bko_test_args")
        # With the default patched too (the same menu, another line): both land, the rest is kept.
        both = dict(BT.default_patches(img, tmp, BT.SCREEN_ENTRY["splash"], text) + got)
        self.assertEqual(len(both), 4)
        # A by-hand mode's words after the transport's, while they fit (67 bytes of words here).
        self.assertEqual(len(BT.test_args_patches(img, tmp, BT.TRANSPORT_ARGS + " emergency", text)[0][1]), len(comment))
        with self.assertRaisesRegex(RuntimeError, "too short"):
            BT.test_args_patches(img, tmp, BT.TRANSPORT_ARGS + " systemd.unit=emergency.target", text)
        for bad in ('a"b', "a$b", "a\nb"):
            with self.assertRaises(ValueError):
                BT.test_args_patches(img, tmp, bad, text)
        # A menu from before the plymouth branch: no export; one whose line before it is no comment.
        old = text.replace(b"export bko_test_args\n", b"")
        img2, tmp2 = self.write_img(old)
        with self.assertRaisesRegex(RuntimeError, "exports no bko_test_args"):
            BT.test_args_patches(img2, tmp2, BT.TRANSPORT_ARGS, old)
        bare = text.replace(comment + b"\n", b"loadfont unicode\n")
        img3, tmp3 = self.write_img(bare)
        with self.assertRaisesRegex(RuntimeError, "no comment"):
            BT.test_args_patches(img3, tmp3, BT.TRANSPORT_ARGS, bare)

    def test_sector_runs_keep_every_patch(self):
        # The default's field and bko_test_args's line share a sector of the menu: both land (the
        # first PL8 run on Chopin booted the serial entry, its default put back by the second write).
        tmp = tempfile.mkdtemp(prefix="pl8-sec-")
        self.addCleanup(shutil.rmtree, tmp)
        img = os.path.join(tmp, "i.img")
        base = bytes(range(256)) * 16
        with open(img, "wb") as f:
            f.write(base)
        runs = BT.sector_runs(img, [(530, b"AAAA"), (900, b"BB"), (1020, b"CCCCCCCC"), (3000, b"D")])
        self.assertEqual([(o, len(d)) for o, d in runs], [(512, 1024), (2560, 512)])
        want = bytearray(base)
        for off, data in ((530, b"AAAA"), (900, b"BB"), (1020, b"CCCCCCCC"), (3000, b"D")):
            want[off:off + len(data)] = data
        for off, data in runs:
            self.assertEqual(data, bytes(want[off:off + len(data)]))

    def test_make_img_leaves_room_for_the_transport(self):
        # make-img.sh's head: the comment right before "export bko_test_args" holds the transport and a
        # by-hand mode's word (boot-modes.sh: 67 bytes of words), and nothing sets it.
        with open(MAKE_IMG, encoding="utf-8") as f:
            lines = f.read().splitlines()
        n = lines.index("export bko_test_args")
        self.assertTrue(lines[n - 1].startswith("# "), lines[n - 1])
        self.assertGreaterEqual(len(lines[n - 1]), len(f'set bko_test_args="{BT.TRANSPORT_ARGS} emergency"'))
        self.assertEqual(len(lines[n - 1]) - len('set bko_test_args=""'), 67)

    def test_frame_kind(self):
        for boxes, kind in ((self.GRUB, "grub"), (self.SPLASH, "splash"), (self.TEXT, "text"),
                            ([(0, 0, 160, 100, (0, 0, 0))], "black"), ([(0, 0, 160, 100, (0, 0, 170))], "other")):
            data = ppm(160, 100, (9, 9, 9), boxes)
            w, h, px = 160, 100, data[len(b"P6\n160 100\n255\n"):]
            with self.subTest(kind=kind):
                self.assertEqual(BT.frame_kind(w, h, px)["kind"], kind)
        # The toram bar (accent at .66) is no GRUB: the logo's band only counts at the top.
        bar = self.SPLASH + [(40, 64, 120, 66, BT.LOGO_RGB)]
        self.assertEqual(BT.frame_kind(160, 100, ppm(160, 100, (0, 0, 0), bar)[15:])["kind"], "splash")

    def test_ppm_and_png(self):
        tmp = tempfile.mkdtemp(prefix="pl8-png-")
        self.addCleanup(shutil.rmtree, tmp)
        p = os.path.join(tmp, "f.ppm")
        with open(p, "wb") as f:
            f.write(ppm(31, 7, (1, 2, 3), [(3, 1, 9, 5, (250, 128, 0))]))
        w, h, px = BT.read_ppm(p)
        self.assertEqual((w, h, len(px)), (31, 7, 31 * 7 * 3))
        BT.write_png(os.path.join(tmp, "f.png"), w, h, px)
        self.assertEqual(png_pixels(os.path.join(tmp, "f.png")), (w, h, px))
        self.assertFalse(os.path.exists(os.path.join(tmp, "f.png.part")))
        with open(p, "wb") as f:
            f.write(b"P6\n31 7\n255\n" + b"\0" * 10)
        with self.assertRaises(ValueError):
            BT.read_ppm(p)

    def test_screens(self):
        # The thread's screendumps (QMP mocked: each writes the next frame), a PNG on each change of
        # kind and for each named frame, Esc once the splash has been up ESC_AFTER_S.
        tmp = tempfile.mkdtemp(prefix="pl8-screens-")
        self.addCleanup(shutil.rmtree, tmp)
        out = os.path.join(tmp, "boot-uefi-splash.screens")
        os.makedirs(out)
        with open(os.path.join(out, "old.png"), "w") as f:
            f.write("x")
        seq = [ppm(160, 100, (0, 0, 0))] + [ppm(160, 100, (0, 0, 0), self.GRUB)] * 2 + \
              [ppm(160, 100, (0, 0, 0), self.SPLASH)] * 4
        state = {"n": 0, "esc": 0, "keys": []}

        def qmp(sock, command, arguments=None, timeout=30):
            if command == "send-key":
                state["keys"].append(arguments["keys"][0]["data"])
                state["esc"] += 1
                return {}
            self.assertEqual(command, "screendump")
            if state["esc"] == 1:
                frame = ppm(160, 100, (0, 0, 0), self.TEXT)
            else:
                frame = seq[min(state["n"], len(seq) - 1)]
                state["n"] += 1
            with open(arguments["filename"], "wb") as f:
                f.write(frame)
            return {}
        with mock.patch.object(BT, "qmp", qmp), mock.patch.object(BT, "SCREEN_STEP", 0.01), \
                mock.patch.object(BT, "ESC_AFTER_S", 0.02), mock.patch.object(BT, "ESC_SETTLE_S", 0.01):
            s = BT.Screens(os.path.join(tmp, "q"), tmp, out, BT.time.monotonic(), esc=True)
            for _ in range(500):
                if "esc-back" in s.esc_frames:
                    break
                BT.time.sleep(0.01)
            s.pause()
            grub = s.shoot("grub")
            s.stop()
        self.assertFalse(os.path.exists(os.path.join(out, "old.png")))
        self.assertEqual(state["keys"], ["esc", "esc"])
        self.assertEqual((s.esc_frames["esc"]["kind"], s.esc_frames["esc-back"]["kind"]), ("text", "splash"))
        self.assertEqual(grub["tag"], "grub")
        kinds = [f["kind"] for f in s.frames]
        self.assertEqual(kinds[:4], ["black", "grub", "grub", "splash"])
        kept = sorted(f for f in os.listdir(out) if f.endswith(".png"))
        self.assertEqual([f.split("-", 2)[2] for f in kept][:3], ["black.png", "grub.png", "splash.png"])
        self.assertIn("text-esc.png", [f.split("-", 2)[2] for f in kept])
        self.assertIn("splash-esc-back.png", [f.split("-", 2)[2] for f in kept])
        self.assertEqual(kept[-1].split("-", 2)[2], "splash-grub.png")
        self.assertEqual([f["png"] != "" for f in s.frames],
                         [i == 0 or s.frames[i]["tag"] != "" or s.frames[i]["kind"] != s.frames[i - 1]["kind"]
                          for i in range(len(s.frames))])
        self.assertEqual(len(kept), sum(1 for f in s.frames if f["png"]))
        for f in kept:
            self.assertEqual(png_pixels(os.path.join(out, f))[:2], (160, 100))
        listed = rd_lines(os.path.join(out, "frames.txt"))
        self.assertEqual(len(listed), len(s.frames))
        checks = dict((n, (ok, d)) for n, ok, d in BT.screen_checks(s, "splash", s.now() + 1, 0.5, True))
        self.assertTrue(all(ok for ok, _ in checks.values()), checks)
        self.assertEqual(list(checks), ["grub-theme", "splash-shown", "splash-esc"])
        self.assertIn("a second Esc: splash", checks["splash-esc"][1])
        self.assertIn("(try 1)", checks["splash-esc"][1])
        self.assertFalse(BT.screen_checks(s, "safe", s.now() + 1, None, False)[0][1])

    def test_screens_before_qmp(self):
        # PL10: a screendump that fails before QMP has answered one (QEMU still starting, no socket
        # yet) is not an error; one that fails after is.
        tmp = tempfile.mkdtemp(prefix="pl10-screens-")
        self.addCleanup(shutil.rmtree, tmp)
        outcomes = [FileNotFoundError, ConnectionRefusedError, None, EOFError, None]
        calls = []

        def qmp(sock, command, arguments=None, timeout=30):
            e = outcomes[len(calls)]
            calls.append(command)
            if e is not None:
                raise e("not up" if e is not EOFError else "QEMU closed the socket")
            with open(arguments["filename"], "wb") as f:
                f.write(ppm(160, 100, (0, 0, 0)))
            return {}
        with mock.patch.object(BT, "qmp", qmp), mock.patch.object(BT, "SCREEN_STEP", 100):
            s = BT.Screens(os.path.join(tmp, "q"), tmp, os.path.join(tmp, "out"), BT.time.monotonic())
            for _ in range(500):
                if calls:
                    break
                BT.time.sleep(0.01)
            got = [s.shoot() is not None for _ in range(4)]
            s.stop()
        self.assertEqual(got, [False, True, False, True])
        self.assertEqual((s.not_up, s.errors, len(s.frames)), (2, 1, 2))

    def esc_run(self, viewers, backs, try_s=None):
        """Screens with --esc over a mocked QMP: the splash, then for Esc number 2k+1 the frame
        VIEWERS[k] (boxes), for Esc 2k+2 BACKS[k] (the last of each list repeated); the Screens and
        the keys sent."""
        tmp = tempfile.mkdtemp(prefix="pl10-esc-")
        self.addCleanup(shutil.rmtree, tmp)
        state = {"keys": 0}

        def qmp(sock, command, arguments=None, timeout=30):
            if command == "send-key":
                state["keys"] += 1
                return {}
            k = state["keys"]
            if k == 0:
                frame = ppm(160, 100, (0, 0, 0), self.SPLASH)
            elif k % 2:
                frame = ppm(160, 100, (0, 0, 0), viewers[min((k - 1) // 2, len(viewers) - 1)])
            else:
                frame = ppm(160, 100, (0, 0, 0), backs[min((k - 2) // 2, len(backs) - 1)])
            with open(arguments["filename"], "wb") as f:
                f.write(frame)
            return {}
        patches = [mock.patch.object(BT, "qmp", qmp), mock.patch.object(BT, "SCREEN_STEP", 0.01),
                   mock.patch.object(BT, "ESC_AFTER_S", 0.02), mock.patch.object(BT, "ESC_SETTLE_S", 0.01),
                   mock.patch.object(BT, "ESC_RETRY_S", 0.01)]
        if try_s is not None:
            patches.append(mock.patch.object(BT, "ESC_TRY_S", try_s))
        for p in patches:
            p.start()
            self.addCleanup(p.stop)
        s = BT.Screens(os.path.join(tmp, "q"), tmp, os.path.join(tmp, "out"), BT.time.monotonic(), esc=True)
        for _ in range(500):
            if s.esc_tries and s.esc_idle.is_set():
                break
            BT.time.sleep(0.01)
        s.pause()
        s.stop()
        return s, state["keys"]

    def test_esc_tries_until_the_boot_messages(self):
        # PL10, F5: Esc early in the initrd shows an empty viewer; it does not pass, and the pair is
        # tried again (the splash back each time) until the viewer shows the boot messages.
        s, keys = self.esc_run([self.EMPTY_VIEWER, self.EMPTY_VIEWER, self.TEXT], [self.SPLASH])
        self.assertEqual((keys, s.esc_tries, s.esc_error), (6, 3, ""))
        self.assertEqual((s.esc_frames["esc"]["kind"], s.esc_frames["esc-back"]["kind"]), ("text", "splash"))
        self.assertEqual(sum(1 for f in s.frames if f["tag"] == "esc"), 3)
        got = dict((n, (ok, d)) for n, ok, d in BT.screen_checks(s, "splash", s.now() + 1, 0.5, True))
        self.assertTrue(got["splash-esc"][0], got)
        self.assertIn("(try 3)", got["splash-esc"][1])
        self.assertIn("the boot messages", got["splash-esc"][1])

    def test_esc_stops_when_the_splash_is_gone(self):
        # The second Esc doesn't bring the splash back (plymouth has quit): no more tries, a fail.
        s, keys = self.esc_run([self.EMPTY_VIEWER], [[(0, 0, 160, 100, (0, 0, 0))]])
        self.assertEqual((keys, s.esc_tries), (2, 1))
        got = dict((n, (ok, d)) for n, ok, d in BT.screen_checks(s, "splash", s.now() + 1, 0.5, True))
        self.assertFalse(got["splash-esc"][0])
        self.assertIn("no boot messages", got["splash-esc"][1])

    def test_esc_gives_up_after_esc_try_s(self):
        # The viewer stays empty: tries stop once ESC_TRY_S is up, and splash-esc fails on it.
        s, keys = self.esc_run([self.EMPTY_VIEWER], [self.SPLASH], try_s=0.0)
        self.assertEqual((keys, s.esc_tries), (2, 1))
        self.assertEqual(s.esc_frames["esc"]["kind"], "black")
        self.assertFalse(BT.viewer_text(s.esc_frames["esc"]))
        got = dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", s.now() + 1, 0.5, True))
        self.assertFalse(got["splash-esc"])

    def test_viewer_text(self):
        kind = lambda boxes: BT.frame_kind(160, 100, ppm(160, 100, (0, 0, 0), boxes)[15:])
        self.assertTrue(BT.viewer_text(kind(self.TEXT)))
        self.assertFalse(BT.viewer_text(kind(self.EMPTY_VIEWER)))
        self.assertFalse(BT.viewer_text(kind(self.SPLASH)))
        # PL10's frames (frames.txt): the empty viewer, the one with systemd's [ OK ] lines.
        self.assertFalse(BT.viewer_text({"bg": 0.0, "black": 0.999}))
        self.assertTrue(BT.viewer_text({"bg": 0.0, "black": 0.924}))
        self.assertFalse(BT.viewer_text({"bg": 0.982, "black": 0.0}))

    def test_screen_checks(self):
        class S:
            frames, esc_frames, esc_error, esc_tries = [], {}, "", 1
            kinds = BT.Screens.kinds
            last_grub = BT.Screens.last_grub
        s = S()
        f = lambda t, kind, bg=0.0, tag="", black=None: {"t": t, "kind": kind, "bg": bg, "tag": tag, "png": f"{t}.png",
                                                         "black": 1.0 - bg if black is None else black}
        s.frames = [f(1, "black"), f(4, "grub", 0.97, "grub"), f(9, "splash", 0.98), f(23, "splash", 0.98),
                    f(26, "black"), f(40, "splash", 0.98)]
        got = dict((n, (ok, d)) for n, ok, d in BT.screen_checks(s, "splash", 30.0, 4.0, False))
        self.assertEqual(list(got), ["grub-theme", "splash-shown"])
        self.assertTrue(got["grub-theme"][0])
        self.assertIn("the splash from 9.0 to 23.0 s", got["splash-shown"][1])
        self.assertIn("at 30.0 s", got["splash-shown"][1])
        # Esc asked for and never sent; sent, and the splash stayed (fails); safe graphics.
        got = dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", 30.0, 4.0, True))
        self.assertFalse(got["splash-esc"])
        s.esc_frames = {"esc": dict(f(12, "splash", 0.98), sent=10.5)}
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", 30.0, 4.0, True))["splash-esc"])
        s.esc_frames = {"esc": dict(f(12, "text", 0.0, black=0.92), sent=10.5)}
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", 30.0, 4.0, True))["splash-esc"])
        # An empty viewer (PL10, F5) fails even when the second Esc brings the splash back.
        s.esc_frames = {"esc": dict(f(12, "black", 0.0, black=0.999), sent=10.5),
                        "esc-back": dict(f(14, "splash", 0.98), sent=13.5)}
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", 30.0, 4.0, True))["splash-esc"])
        s.esc_frames = {"esc": dict(f(12, "text", 0.0, black=0.92), sent=10.5)}
        # The second Esc must bring the splash back.
        s.esc_frames["esc-back"] = dict(f(14, "text", 0.0), sent=13.5)
        self.assertFalse(dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", 30.0, 4.0, True))["splash-esc"])
        s.esc_frames["esc-back"] = dict(f(14, "splash", 0.98), sent=13.5)
        self.assertTrue(dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", 30.0, 4.0, True))["splash-esc"])
        self.assertFalse(BT.screen_checks(s, "safe", 30.0, 4.0, False)[0][1])
        self.assertTrue(BT.screen_checks(s, "safe", 8.0, 4.0, False)[0][1])
        # A frame of GRUB's that classes "splash" (its logo missed the top band) before GRUB's
        # last frame is no splash.
        s.frames = [f(1, "black"), f(3, "splash", 0.97), f(4, "grub", 0.97, "grub"), f(26, "black")]
        got = dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", 30.0, 4.0, False))
        self.assertEqual(got, {"grub-theme": True, "splash-shown": False})
        self.assertTrue(BT.screen_checks(s, "safe", 30.0, 4.0, False)[0][1])
        # Neither GRUB's theme nor the splash before the console.
        s.frames = [f(1, "black"), f(30, "other")]
        got = dict((n, ok) for n, ok, _ in BT.screen_checks(s, "splash", 30.0, None, False))
        self.assertEqual(got, {"grub-theme": False, "splash-shown": False})

    def test_esc_waits_for_grubs_last_frame(self):
        class S:
            frames = []
            kinds = BT.Screens.kinds
            last_grub = BT.Screens.last_grub
            splash_since = BT.Screens.splash_since
        s = S()
        f = lambda t, kind: {"t": t, "kind": kind}
        s.frames = [f(1, "black"), f(2, "splash"), f(3, "splash"), f(4, "splash")]
        self.assertEqual(s.splash_since(), 2)
        s.frames += [f(5, "grub")]
        self.assertIsNone(s.splash_since())
        s.frames += [f(6, "splash"), f(7, "black"), f(8, "splash")]
        self.assertEqual(s.splash_since(), 6)
        self.assertEqual(s.last_grub(5), -1.0)
        self.assertEqual(s.last_grub(), 5)

    def test_frame_kind_lit(self):
        kind = lambda boxes: BT.frame_kind(160, 100, ppm(160, 100, (0, 0, 0), boxes)[15:])
        f = kind(self.EMERGENCY)
        self.assertEqual(f["kind"], "black")
        self.assertAlmostEqual(f["lit"], 240 / 16000)
        self.assertAlmostEqual(f["lit_end"], 0.08)
        self.assertEqual((kind([(0, 0, 160, 100, (0, 0, 0))])["lit"], kind([(0, 0, 160, 100, (0, 0, 0))])["lit_end"]),
                         (0.0, 0.0))
        self.assertAlmostEqual(kind(self.EMPTY_VIEWER)["lit_end"], 0.91)
        # The theme's background is not lit; the splash's logo is.
        self.assertGreater(kind(self.SPLASH)["lit"], 0.0)
        self.assertAlmostEqual(kind([(0, 0, 160, 100, BT.THEME_RGB)])["lit"], 0.0)

    def test_emergency_screen(self):
        kind = lambda boxes: BT.frame_kind(160, 100, ppm(160, 100, (0, 0, 0), boxes)[15:])
        self.assertTrue(BT.emergency_screen(kind(self.EMERGENCY)))
        for name, boxes in (("empty viewer", self.EMPTY_VIEWER), ("a console's text", self.TEXT),
                            ("splash", self.SPLASH), ("grub", self.GRUB), ("black", [(0, 0, 160, 100, (0, 0, 0))]),
                            ("blue", [(0, 0, 160, 100, (0, 0, 170))]),
                            ("a line too low", self.EMERGENCY + [(0, 40, 30, 41, (200, 200, 200))])):
            with self.subTest(name):
                self.assertFalse(BT.emergency_screen(kind(boxes)))
        # PL10's frames (frames.txt and its PNGs): the prompt at 30.6 and 60 s; the empty viewer; the
        # viewer with the boot messages.
        self.assertTrue(BT.emergency_screen({"bg": 0.0, "lit": 0.00217, "lit_end": 0.091}))
        self.assertTrue(BT.emergency_screen({"bg": 0.0, "lit": 0.00131, "lit_end": 0.096}))
        self.assertFalse(BT.emergency_screen({"bg": 0.0, "lit": 0.00064, "lit_end": 0.831}))
        self.assertFalse(BT.emergency_screen({"bg": 0.0, "lit": 0.0723, "lit_end": 0.971}))

    def test_emergency_run(self):
        e = {"kind": "black", "bg": 0.0, "lit": 0.002, "lit_end": 0.09}
        f = lambda t, kind, **kw: dict({"t": t, "kind": kind, "bg": 0.0, "lit": 0.0, "lit_end": 0.0}, **kw)
        em = lambda t: dict(e, t=t)
        # OVMF's lines at the top before GRUB: no splash yet, so no run.
        self.assertEqual(BT.emergency_run([em(1), em(2), em(3)]), [])
        frames = [em(1), f(4, "grub", bg=0.97), f(9, "splash", bg=0.98), f(20, "black"), em(30), em(31), em(32)]
        self.assertEqual([x["t"] for x in BT.emergency_run(frames)], [30, 31, 32])
        # Something else after the prompt ends the run; the splash again ends it too.
        self.assertEqual(BT.emergency_run(frames + [f(33, "other", bg=0.0, lit=0.9, lit_end=1.0)]), [])
        self.assertEqual(BT.emergency_run(frames + [f(33, "splash", bg=0.98)]), [])
        self.assertEqual([x["t"] for x in BT.emergency_run(frames[:5] + [f(31, "black"), em(32)])], [32])

    def emergency_pass(self, seq, by_s):
        """emergency_wait and emergency_checks over a mocked QMP (frame N of the thread's is SEQ[N],
        the last repeated) and a serial line with GRUB's countdown and nothing after; BY_S for
        EMERGENCY_BY_S.  The checks and the Screens."""
        tmp = tempfile.mkdtemp(prefix="pl10-emergency-")
        self.addCleanup(shutil.rmtree, tmp)
        state = {"n": 0}

        def qmp(sock, command, arguments=None, timeout=30):
            self.assertEqual(command, "screendump")
            frame = ppm(160, 100, (0, 0, 0), seq[min(state["n"], len(seq) - 1)])
            state["n"] += 1
            with open(arguments["filename"], "wb") as fh:
                fh.write(frame)
            return {}

        def expect(*pats, timeout, nudge=None):
            if pats[0] is not BT.NEVER:
                return 0
            BT.time.sleep(min(timeout, 0.01))
            raise TimeoutError("nothing")
        con = mock.Mock()
        con.expect.side_effect = expect
        with mock.patch.object(BT, "qmp", qmp), mock.patch.object(BT, "SCREEN_STEP", 0.01), \
                mock.patch.object(BT, "EMERGENCY_BY_S", by_s):
            s = BT.Screens(os.path.join(tmp, "q"), tmp, os.path.join(tmp, "out"), BT.time.monotonic())
            try:
                grub_t = BT.emergency_wait(con, s)
                checks = BT.emergency_checks(s, grub_t)
            finally:
                s.stop()
        return dict((n, (ok, d)) for n, ok, d in checks), s

    def test_emergency_pass(self):
        # PL10's run: GRUB, the splash, a black gap, then the prompt: done as soon as it holds.
        seq = [[(0, 0, 160, 100, (0, 0, 0))]] + [self.GRUB] * 2 + [self.SPLASH] * 4 + \
              [[(0, 0, 160, 100, (0, 0, 0))]] * 2 + [self.EMERGENCY]
        got, s = self.emergency_pass(seq, 30.0)
        self.assertEqual(list(got), ["grub-theme", "splash-shown", "emergency-screen"])
        self.assertTrue(all(ok for ok, _ in got.values()), got)
        self.assertLess(s.frames[-1]["t"], 10.0)
        self.assertEqual(s.frames[-1]["tag"], "emergency")
        self.assertTrue(s.frames[-1]["png"])
        self.assertIn("the emergency prompt from", got["emergency-screen"][1])
        self.assertIn("the splash's last frame at", got["emergency-screen"][1])
        self.assertIn("the end of the emergency pass at", got["splash-shown"][1])
        self.assertIn("GRUB's countdown on the serial line", got["grub-theme"][1])

    def test_emergency_pass_fails_when_the_splash_stays(self):
        got, s = self.emergency_pass([self.GRUB] * 2 + [self.SPLASH], 0.3)
        self.assertFalse(got["emergency-screen"][0])
        self.assertIn("no emergency prompt by", got["emergency-screen"][1])
        self.assertIn("the last frame splash", got["emergency-screen"][1])
        self.assertGreaterEqual(s.frames[-1]["t"], 0.3)
        # A console's text after the splash (a boot that went on) is no emergency prompt either.
        got, _ = self.emergency_pass([self.GRUB] * 2 + [self.SPLASH] * 2 + [self.TEXT], 0.3)
        self.assertFalse(got["emergency-screen"][0])
        self.assertTrue(got["splash-shown"][0])
        # The prompt, but never the splash before it.
        got, _ = self.emergency_pass([self.GRUB] * 2 + [self.EMERGENCY], 0.3)
        self.assertEqual((got["splash-shown"][0], got["emergency-screen"][0]), (False, False))

    def test_boot_emergency_words_and_no_shell(self):
        # boot()'s --emergency: the word after the transport's in the menu, the screendumps' checks
        # and the host's, no shell typed, and QEMU left to boot()'s finally.
        tmp = tempfile.mkdtemp(prefix="pl10-boot-em-")
        self.addCleanup(shutil.rmtree, tmp)
        words, proc = [], mock.Mock()
        proc.poll.return_value = None
        screens = mock.Mock(frames=[{"png": "a.png"}, {"png": ""}], out=os.path.join(tmp, "out"))

        def tap(img, tmp_, w, text=None):
            words.append(w)
            return []
        with mock.patch.object(BT, "menu_cfg", return_value=b"menu"), \
                mock.patch.object(BT, "menu_shape_checks", return_value=[("menu-top", True, "m")]), \
                mock.patch.object(BT, "default_patches", return_value=[]) as dp, \
                mock.patch.object(BT, "test_args_patches", tap), \
                mock.patch.object(BT, "qemu_command", return_value=["qemu", "-m", "4096"]), \
                mock.patch.object(BT.subprocess, "Popen", return_value=proc), \
                mock.patch.object(BT, "Screens", return_value=screens), \
                mock.patch.object(BT, "emergency_wait", return_value=7.0) as wait, \
                mock.patch.object(BT, "emergency_checks", return_value=[("emergency-screen", True, "e")]) as em, \
                mock.patch.object(BT, "grub_serial_check", return_value=("grub-serial", True, "g")), \
                mock.patch("sys.stdout", new_callable=io.StringIO) as out:
            ok = BT.boot("i.img", "linux", "uefi", "usb", os.path.join(tmp, "b.log"), 300, "u",
                         screen="splash", emergency=True)
        self.assertTrue(ok, out.getvalue())
        self.assertEqual(words, [BT.TRANSPORT_ARGS + " emergency"])
        self.assertEqual(dp.call_args.args[2], BT.SCREEN_ENTRY["splash"])
        em.assert_called_once_with(screens, 7.0)
        self.assertEqual(wait.call_count, 1)
        proc.stdin.write.assert_not_called()
        proc.kill.assert_called_once()
        for name in ("menu-top", "grub-serial", "emergency-screen"):
            self.assertRegex(out.getvalue(), r"ok +" + name)
        # A FAIL among them fails the boot.
        with mock.patch.object(BT, "menu_cfg", return_value=b"menu"), \
                mock.patch.object(BT, "menu_shape_checks", return_value=[]), \
                mock.patch.object(BT, "default_patches", return_value=[]), \
                mock.patch.object(BT, "test_args_patches", tap), \
                mock.patch.object(BT, "qemu_command", return_value=["qemu", "-m", "4096"]), \
                mock.patch.object(BT.subprocess, "Popen", return_value=proc), \
                mock.patch.object(BT, "Screens", return_value=screens), \
                mock.patch.object(BT, "emergency_wait", return_value=None), \
                mock.patch.object(BT, "emergency_checks", return_value=[("emergency-screen", False, "e")]), \
                mock.patch.object(BT, "grub_serial_check", return_value=("grub-serial", True, "g")), \
                mock.patch("sys.stdout", new_callable=io.StringIO):
            self.assertFalse(BT.boot("i.img", "linux", "uefi", "usb", os.path.join(tmp, "b.log"), 300, "u",
                                     screen="splash", emergency=True, test_args="x=1"))
        self.assertEqual(words[-1], BT.TRANSPORT_ARGS + " emergency x=1")

    def run_check(self, line, stubs, cd=None):
        """LINE (a check, its tag gone) under sh with CHECK_FUNCTION, STUBS (name: script) first
        on PATH: (its result, what it said)."""
        tmp = tempfile.mkdtemp(prefix="pl8-check-")
        self.addCleanup(shutil.rmtree, tmp, True)
        for name, body in stubs.items():
            with open(os.path.join(tmp, name), "w", encoding="utf-8") as fh:
                fh.write("#!/bin/sh\n" + body + "\n")
            os.chmod(os.path.join(tmp, name), 0o755)
        env = dict(os.environ, PATH=tmp + os.pathsep + os.environ["PATH"])
        out = subprocess.run(["sh", "-c", BT.CHECK_FUNCTION + line], capture_output=True, text=True,
                             env=env, cwd=cd or tmp).stdout
        m = re.search(r"BKO-CHECK \S+ (ok|FAIL) ?(.*)", out)
        self.assertTrue(m, out)
        return m[1], m[2]

    def test_console_font_goes_by_the_screen(self):
        def line(px):
            text = BT.check_script("linux", "usb", screen="splash", firmware="uefi", screen_px=px)
            self.assertNotIn("@SCREEN_PX@", text)
            return next(l for l in text.splitlines() if l.startswith("check console-font "))
        font = lambda wh, rows, cols: {"showconsolefont": f'echo "{wh}x512"', "stty": f'echo "{rows} {cols}"'}
        r, said = self.run_check(line("1280x800"), font("16x32", 25, 80))
        self.assertEqual(r, "ok", said)
        self.assertIn("the screen 1280x800", said)
        # The font right for tty1's cells, but not for QEMU's screen; the cells short of the screen's.
        self.assertEqual(self.run_check(line("1024x768"), font("16x32", 24, 64))[0], "FAIL")
        self.assertEqual(self.run_check(line("1280x800"), font("16x32", 24, 80))[0], "FAIL")
        self.assertEqual(self.run_check(line("1024x768"), font("12x24", 32, 85))[0], "ok")
        # No screendump: no size, so no verdict but a FAIL.
        r, said = self.run_check(line(""), font("16x32", 25, 80))
        self.assertEqual(r, "FAIL")
        self.assertIn("no screen size", said)

    def test_plymouth_theme_needs_every_file(self):
        theme = "/usr/share/plymouth/themes/bko"
        line = next(l for l in BT.check_script("linux", "usb").splitlines() if l.startswith("check plymouth-theme "))
        self.assertIn(f"cd {theme} ", line)
        tmp = tempfile.mkdtemp(prefix="pl8-theme-")
        self.addCleanup(shutil.rmtree, tmp, True)
        line = line.replace(theme, tmp)
        names = ["bko.plymouth", "lock.png", "entry.png", "bullet.png", "throbber-0001.png"]
        for n in names:
            with open(os.path.join(tmp, n), "w", encoding="utf-8") as fh:
                fh.write("[Plymouth Theme]\nModuleName=two-step\n" if n == "bko.plymouth" else "png")
        self.assertEqual(self.run_check(line, {})[0], "ok")
        for n in ("lock.png", "bullet.png"):
            os.rename(os.path.join(tmp, n), os.path.join(tmp, n + ".x"))
            r, said = self.run_check(line, {})
            self.assertEqual((r, f"no {n}" in said), ("FAIL", True), said)
            os.rename(os.path.join(tmp, n + ".x"), os.path.join(tmp, n))
        open(os.path.join(tmp, "entry.png"), "w").close()
        self.assertEqual(self.run_check(line, {})[0], "FAIL")

    def test_splash_shutdown(self):
        class S:
            def __init__(self, frames):
                self.frames, self.t, self.steps = frames, 50.0, []
            kinds = BT.Screens.kinds
            def now(self):
                return self.t
            def resume(self, step):
                self.steps.append(step)
            def stop(self):
                self.t = 53.0
        con, proc = mock.Mock(), mock.Mock()
        s = S([{"t": 51.0, "kind": "splash", "png": "x.png"}])
        name, ok, detail = BT.splash_shutdown(con, proc, s, "linux")
        con.send.assert_called_once_with("poweroff\n")
        proc.wait.assert_called_once_with(timeout=BT.SHUTDOWN_WAIT_S)
        self.assertEqual((name, ok, s.steps), ("splash-shutdown", True, [BT.SHUTDOWN_STEP]))
        self.assertIn("the shutdown splash at 51.0 s", detail)
        proc.wait.side_effect = BT.subprocess.TimeoutExpired("q", 90)
        self.assertFalse(BT.splash_shutdown(con, proc, S([{"t": 51.0, "kind": "splash", "png": ""}]), "linux")[1])
        proc.wait.side_effect = None
        self.assertFalse(BT.splash_shutdown(con, proc, S([{"t": 49.0, "kind": "splash", "png": ""}]), "linux")[1])

    def test_serial_stream(self):
        grub = b"Restore this PC\r\n The highlighted entry will be executed automatically in 3s.\r\n"
        ok = grub + b"[    0.000000] Linux version 7.3\r\nChoose [1-6]: "
        self.assertTrue(BT.serial_stream_check(ok)[1])
        self.assertFalse(BT.serial_stream_check(grub + b"Choose [1-6]: ")[1])
        self.assertFalse(BT.serial_stream_check(b"Restore this PC\r\n[    0.0] Linux version 7.3\r\nChoose [1-6]: ")[1])

    def test_the_screen_checks(self):
        names = lambda s: [l.split()[1] for l in s.splitlines() if l.startswith("check ")]
        base = names(BT.check_script("linux", "usb"))
        self.assertIn("serial-plain", base)
        for screen, ram, fw, want in (
                ("splash", None, "uefi", ["splash-boot", "splash-quit", "splash-watchdog", "console-font"]),
                ("splash", None, "uefi-secureboot", ["splash-boot", "splash-quit", "splash-watchdog", "console-font"]),
                ("splash", None, "bios", ["splash-boot", "splash-quit", "splash-watchdog", "console-font", "bios-simpledrm"]),
                ("splash", "toram", "uefi", ["splash-boot", "splash-quit", "splash-watchdog", "console-font", "toram-progress",
                                             "shutdown-hold"]),
                ("safe", None, "bios", ["safe-plain", "safe-vgacon"]),
                ("safe", None, "uefi", ["safe-plain"])):
            with self.subTest(screen=screen, ram=ram, fw=fw):
                text = BT.check_script("linux", "usb", ram=ram, screen=screen, firmware=fw)
                got = names(text)
                plain = names(BT.check_script("linux", "usb", ram=ram))
                drops = BT.SCREEN_DROPS[screen]
                self.assertEqual(got, [n for n in plain if n not in drops] + want)
                self.assertFalse([l for l in text.splitlines() if BT.SCREEN_TAG.match(l)])
                self.assertFalse([l for l in text.splitlines() if l.startswith("#") and "[splash" in l])
        self.assertNotIn("serial-plain", names(BT.check_script("linux", "usb", screen="splash", firmware="uefi")))
        self.assertIn("serial-plain", names(BT.check_script("linux", "usb", screen="safe", firmware="bios")))
        # The splash watchdog: its own check on every splash boot, the opposite one on every other.
        for kw, want in (({}, "no-splash-watchdog"), ({"ram": "toram"}, "no-splash-watchdog"),
                         ({"screen": "safe", "firmware": "uefi"}, "no-splash-watchdog"),
                         ({"screen": "splash", "firmware": "bios"}, "splash-watchdog"),
                         ({"screen": "splash", "firmware": "uefi", "ram": "toram"}, "splash-watchdog")):
            self.assertEqual([n for n in names(BT.check_script("linux", "usb", **kw)) if "watchdog" in n],
                             [want], kw)
        # The run from RAM twin's checks leave out what reads the stick's /cdrom, the theme in the
        # initrd's archive among them.
        self.assertNotIn("initrd-plymouth", names(BT.check_script("linux", "usb", ram="toram", screen="splash",
                                                                   firmware="uefi")))
        # Every tagged line is one check of three shell words, typed one at a time (the tty's 4 KB).
        import shlex
        with open(os.path.join(STICK, "linux", "screen-checks.sh"), encoding="utf-8") as f:
            for line in f:
                if line.startswith("#") or not line.strip():
                    continue
                t = BT.SCREEN_TAG.match(line)
                self.assertTrue(t, line[:60])
                self.assertEqual(len(shlex.split(line[t.end():])), 3, line[:60])
                self.assertLess(len(line), 3000)

    def test_main_takes_the_screen(self):
        for argv, want in ((["uefi", "--screen", "splash", "--esc"], ("splash", True, None, None)),
                           (["uefi", "--screen", "splash", "--toram"], ("splash", False, None, "toram")),
                           (["bios", "--screen", "safe", "--zoo", "/z"], ("safe", False, None, None)),
                           (["uefi", "--screen", "splash", "--test-args", "layerfs-path=x"], ("splash", False, "layerfs-path=x", None)),
                           (["uefi", "--screen", "splash", "--emergency"], ("splash", False, None, None, True))):
            with mock.patch.object(sys, "argv", ["boot-test.py", "i.img"] + argv + ["--arch", "amd64"]), \
                    mock.patch.object(BT, "run", return_value=True) as run:
                self.assertEqual(BT.main(), 0, argv)
            kw = run.call_args.kwargs
            self.assertEqual((kw["screen"], kw["esc"], kw["test_args"], kw["ram"], kw["emergency"]),
                             want if len(want) == 5 else want + (False,), argv)
        for argv in (["uefi", "--esc"], ["uefi", "--test-args", "x"], ["uefi", "--screen", "safe", "--toram"],
                     ["uefi", "--screen", "splash", "--boot-env"], ["uefi", "--screen", "splash", "--low-memory"],
                     ["uefi", "--screen", "splash", "--media", "cdrom"], ["uefi", "--screen", "splash", "--arch", "arm64"],
                     ["uefi", "--screen", "splash", "--default-restore", "2048"], ["uefi", "--screen", "nope"],
                     ["uefi", "--emergency"], ["uefi", "--screen", "safe", "--emergency"],
                     ["uefi", "--screen", "splash", "--emergency", "--esc"],
                     ["uefi", "--screen", "splash", "--emergency", "--toram"],
                     ["uefi", "--screen", "splash", "--emergency", "--manifest", "m.json"],
                     ["uefi", "--screen", "splash", "--test-args", "emergency"],
                     ["uefi", "--screen", "splash", "--test-args", "x=1 systemd.unit=emergency.target"],
                     ["uefi", "--screen", "splash", "--emergency", "--test-args", "emergency"]):
            arch = [] if "--arch" in argv else ["--arch", "amd64"]
            with mock.patch.object(sys, "argv", ["boot-test.py", "i.img"] + argv + arch), \
                    mock.patch.object(BT, "run") as run, mock.patch("sys.stderr"), self.assertRaises(SystemExit) as e:
                BT.main()
            self.assertEqual(e.exception.code, 2, argv)
            run.assert_not_called()


def rd_lines(path):
    with open(path, encoding="utf-8") as f:
        return f.read().splitlines()


class RepoDisk(unittest.TestCase):
    """boot-test.py --repo-disk (docs/design/rescue-ram.md, R5d): the toram modes' copy of
    the config partition made at boot, and a restore from a disk plugged in after the
    stick is pulled."""
    names = staticmethod(lambda s: [l.split()[1] for l in s.splitlines() if l.startswith("check ")])

    def test_the_checks(self):
        toram = BT.check_script("linux", "usb", ram="toram")
        repo = BT.check_script("linux", "usb", ram="toram", repo=True)
        self.assertEqual(self.names(repo), self.names(toram) + ["config-unmounted", "ram-copy-at-boot",
                                                                "ram-copy-machine", "stick-json-from-stick"])
        self.assertNotIn("@REPO", repo)
        self.assertIn(f"backotter/machines/{BT.REPO_ID};", repo)
        after = BT.repo_vars(BT.named_script("linux", "toram-repo-checks.sh"), "ab" * 32)
        self.assertEqual(self.names(after), ["stick-json-ram-copy", "no-config-mount", "repo-disk",
                                             "restore-without-stick", "repo-unmounted", "pending-seeded",
                                             "pending-waits"])
        # L2: the stick plugged in again, the files waiting for it saved there.
        replug = BT.repo_vars(BT.named_script("linux", "replug-checks.sh"))
        self.assertEqual(self.names(replug), ["stick-back", "save-pending", "pending-on-stick"])
        self.assertNotIn("@REPO", replug)
        self.assertIn(f"backotter/machines/{BT.REPO_ID}/restore-logs/20261209T000000Z.log.gz", replug)
        self.assertIn(f"$d/machines/{BT.REPO_ID}/restore-logs/20261209T000000Z.log.gz", after)
        after += replug
        self.assertNotIn("@REPO", after)
        self.assertIn(f"r5d-repo,ok,{BT.REPO_ID},{BT.REPO_URL}", after)
        self.assertIn('test "$s" = ' + "ab" * 32, after)
        self.assertIn(BT.REPO_HELLO, after)
        self.assertIn(BT.REPO_PASSWORD, after)
        # Each line is a check, typed one at a time (the tty's 4 KB).
        for line in (repo + after).splitlines():
            self.assertLess(len(line), 3000, line[:60])

    def test_main(self):
        with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi", "--repo-disk"]), \
                mock.patch.object(BT, "run") as run, mock.patch("sys.stderr"), \
                self.assertRaises(SystemExit) as e:
            BT.main()
        self.assertEqual(e.exception.code, 2)
        run.assert_not_called()
        with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi", "--toram", "--repo-disk"]), \
                mock.patch.object(BT, "run", return_value=True) as run:
            self.assertEqual(BT.main(), 0)
        self.assertEqual((run.call_args.kwargs["ram"], run.call_args.kwargs["repo"]), ("toram", True))

    def test_replug_stick(self):
        # The stick's drive kept by QEMU: plugged in again as it is; else its overlay opened
        # again as a new node.
        for kept in (True, False):
            calls = []

            def qmp(sock, command, arguments=None, timeout=30):
                calls.append((command, arguments))
                if command == "query-block":
                    return [{"device": "stick" if kept else "", "qdev": "x"}, {"device": "", "qdev": "repodev"}]
                return {}
            with mock.patch.object(BT, "qmp", qmp):
                drive = BT.replug_stick("/t/qmp.sock", "/t")
            self.assertEqual(drive, "stick" if kept else "stick2")
            add = ("device_add", {"driver": "usb-storage", "id": "stickdev2", "bus": "usb.0", "drive": drive})
            if kept:
                self.assertEqual(calls, [("query-block", None), add])
            else:
                self.assertEqual(calls, [("query-block", None),
                                         ("blockdev-add", {"driver": "qcow2", "node-name": "stick2",
                                                           "file": {"driver": "file",
                                                                    "filename": "/t/stick.qcow2"}}),
                                         add])

    def test_main_refuses_another_arch(self):
        # rescue-ram.md, L4: the backup is made by the image's own rustic-bko on this host,
        # so an arm64 image's --repo-disk can't run on an amd64 host, nor the other way.
        for host, arch in (("amd64", "arm64"), ("arm64", "amd64")):
            err = io.StringIO()
            with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi", "--toram", "--repo-disk",
                                                 "--arch", arch]), \
                    mock.patch.object(BT, "host_arch", return_value=host), \
                    mock.patch.object(BT, "run") as run, mock.patch("sys.stderr", err), \
                    self.assertRaises(SystemExit) as e:
                BT.main()
            self.assertEqual(e.exception.code, 2)
            run.assert_not_called()
            self.assertIn(f"an {arch} image needs an {arch} host, and this one is {host}", err.getvalue())
        with mock.patch.object(sys, "argv", ["boot-test.py", "i.img", "uefi", "--toram", "--repo-disk",
                                             "--arch", "arm64"]), \
                mock.patch.object(BT, "host_arch", return_value="arm64"), \
                mock.patch.object(BT, "run", return_value=True) as run:
            self.assertEqual(BT.main(), 0)
        self.assertEqual(run.call_args.args[8], "arm64")   # run(img, platform, mode, media, log, timeout, user, manifest, arch)

    def test_the_system_json(self):
        d = json.loads(BT.repo_system_json())
        self.assertEqual((d["format"], d["machine"]["install_id"], d["machine"]["hostname"]),
                         ("backotter-system", BT.REPO_ID, BT.REPO_HOST))
        self.assertEqual(d["backup"]["repository"], {"kind": "local", "url": BT.REPO_URL})
        self.assertNotIn("layout", d)

    @unittest.skipUnless(all(shutil.which(t) for t in ("sgdisk", "mkfs.vfat", "mmd", "mcopy", "mtype", "mkfs.ext4",
                                                      "debugfs")),
                         "needs sgdisk, dosfstools, mtools and e2fsprogs (the farm hosts)")
    def test_repo_setup(self):
        tmp = tempfile.mkdtemp(prefix="r5d-repo-")
        self.addCleanup(shutil.rmtree, tmp)
        # An image: a GPT whose partition 3 is a FAT holding backotter/machines and a
        # stand-in rustic-bko in backotter/bin, which records its arguments and makes
        # repo/config on init.
        img, fat = os.path.join(tmp, "i.img"), os.path.join(tmp, "p3.raw")
        with open(img, "wb") as f:
            f.truncate(48 << 20)
        subprocess.run(["sgdisk", "-n", "1:2048:+4M", "-n", "2:0:+4M", "-n", "3:0:+32M", img],
                       check=True, capture_output=True)
        off, size = BT.partition_extent(img, 3)
        self.assertEqual(size, 32 << 20)
        with open(fat, "wb") as f:
            f.truncate(size)
        subprocess.run(["mkfs.vfat", "-F", "16", "-n", "BACKOTTER", fat], check=True, capture_output=True)
        stand_in = os.path.join(tmp, "rustic-bko")
        with open(stand_in, "w") as f:
            f.write("#!/bin/sh\necho \"$@\" >>\"$RUSTIC_ARGS\"\n"
                    "case \" $* \" in *\" init \"*) mkdir -p \"$2\" && echo cfg >\"$2/config\";; esac\n")
        subprocess.run(["mmd", "-i", fat, "::/backotter", "::/backotter/machines", "::/backotter/bin"], check=True)
        subprocess.run(["mcopy", "-i", fat, stand_in, "::/backotter/bin/rustic-bko"], check=True)
        with open(fat, "rb") as src, open(img, "r+b") as dst:
            dst.seek(off)
            shutil.copyfileobj(src, dst)
        before = pathlib.Path(img).read_bytes()
        work = os.path.join(tmp, "work")
        os.makedirs(work)
        args = os.path.join(tmp, "args")
        with mock.patch.dict(os.environ, {"RUSTIC_ARGS": args}):
            patches, disk, sha = BT.repo_setup(img, work)
        self.assertEqual(pathlib.Path(img).read_bytes(), before)
        self.assertTrue(patches and all(off <= o < off + size for o, _ in patches))
        # Only the repository disk is left in TMP.
        self.assertEqual(sorted(os.listdir(work)), ["repo.raw"])
        after = bytearray(before)
        for o, b in patches:
            after[o:o + len(b)] = b
        with open(fat, "wb") as f:
            f.write(after[off:off + size])
        m = f"::/backotter/machines/{BT.REPO_ID}"
        body = subprocess.run(["mtype", "-i", fat, f"{m}/system.json"], check=True, capture_output=True).stdout
        line = subprocess.run(["mtype", "-i", fat, f"{m}/system.json.sha256"], check=True,
                              capture_output=True, text=True).stdout
        import hashlib
        self.assertEqual(line, hashlib.sha256(body).hexdigest() + "  system.json\n")
        self.assertEqual(json.loads(body)["machine"]["install_id"], BT.REPO_ID)
        calls = pathlib.Path(args).read_text().splitlines()
        self.assertEqual([c.split()[-1] for c in calls], ["init", "data"])
        self.assertTrue(all(" --password-file " in c and c.endswith(("init", "backup data")) for c in calls), calls)
        self.assertEqual(len(sha), 64)
        # The disk: ext4 labelled BKOREPO, the repository at /repo.
        r = subprocess.run(["debugfs", "-R", "cat /repo/config", disk], capture_output=True, text=True)
        self.assertEqual(r.stdout, "cfg\n", r.stderr)
        lab = subprocess.run(["blkid", "-o", "value", "-s", "LABEL", disk], capture_output=True, text=True).stdout
        self.assertEqual(lab.strip(), "BKOREPO")


def settings(script, *args, env=None):
    """The arrays and words a --settings run declares, as {name: value or [values]}."""
    sh = ('eval "$("$@")" || exit 1; for n in $(compgen -A variable); do '
          'case $n in TIER2_*|MKSQUASHFS_OPTS|BKO_ARCH|BIN_OS|ELF_MACHINE|KERNEL_MACHINE) '
          'eval "printf \'%s\\x1f\' $n \\"\\${$n[@]}\\""; echo;; esac; done')
    e = dict(os.environ, BKO_BIN="/nonexistent/bko-bin", BKO_HOLT_BIN="/nonexistent/holt-bin")
    e.pop("BKO_ARCH", None)
    e.update(env or {})
    r = subprocess.run(["bash", "-c", sh, "x", "bash", script] + list(args),
                       capture_output=True, text=True, env=e)
    if r.returncode:
        raise AssertionError(r.stderr)
    out = {}
    for line in r.stdout.splitlines():
        name, *vals = line.split("\x1f")[:-1]
        out[name] = vals
    return out


OLD_TIER2_EXCLUDE = [
    "qcom/*", "a300_p*.fw.zst", "nvidia/tegra*", "nvidia/gk20a/*", "nvidia/gm20b/*", "nvidia/gp10b/*",
    "dpaa2/*", "mediatek/mt81*", "mediatek/sof/*", "mediatek/sof-tplg/*", "vpu_[dp].bin.zst",
    "mediatek/mt7622*", "mediatek/mt798*", "amlogic/*", "meson/*", "rockchip/*", "imx/*", "amphion/*",
    "cnm/*", "arm/*", "powervr/*", "s5p-mfc*", "rcar_gen4_pcie*", "r8a779x_usb3_*"]
OLD_TIER2_INCLUDE = ["qcom/sdx35/*", "qcom/sdx61/*", "qcom/aic100/*", "qcom/qdu100/*"]
OLD_SQUASHFS = ["-comp", "xz", "-Xbcj", "x86", "-b", "1M", "-Xdict-size", "1M", "-noappend", "-no-progress"]
ARM64_SQUASHFS = ["-comp", "xz", "-b", "1M", "-Xdict-size", "1M", "-noappend", "-no-progress"]


class SlimSettings(unittest.TestCase):
    def test_amd64_is_as_before(self):
        s = settings(SLIM, "--settings", "amd64")
        self.assertEqual(s["TIER2_EXCLUDE"], OLD_TIER2_EXCLUDE)
        self.assertEqual(s["TIER2_INCLUDE"], OLD_TIER2_INCLUDE)
        self.assertEqual(s["MKSQUASHFS_OPTS"], OLD_SQUASHFS)

    def test_arm64(self):
        s = settings(SLIM, "--settings", "arm64")
        self.assertEqual(s["MKSQUASHFS_OPTS"], ARM64_SQUASHFS)
        self.assertEqual(s["TIER2_INCLUDE"], [])
        # x86 SoCs' firmware goes, and none of the ARM firmware amd64's image drops.
        for pat in ("intel/sof*", "intel/ish/*", "intel/ipu/*", "intel/vpu/*", "amdnpu/*"):
            self.assertIn(pat, s["TIER2_EXCLUDE"])
        self.assertFalse(set(s["TIER2_EXCLUDE"]) & set(OLD_TIER2_EXCLUDE))
        # What the arm64 kernel's PCIe and USB drivers load stays.
        for kept in ("iwlwifi-", "intel/ibt-", "intel/ice/", "intel/qat/", "i915/", "xe/", "amdgpu/",
                     "intel/vsc/", "qcom/x1e80100/", "nvidia/tegra194/"):
            self.assertFalse([p for p in s["TIER2_EXCLUDE"] if p.startswith(kept)], kept)

    def test_an_unknown_arch(self):
        r = subprocess.run(["bash", SLIM, "--settings", "riscv64"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("amd64 or arm64 only", r.stderr)


class LayerSettings(unittest.TestCase):
    def test_amd64_is_as_before(self):
        for env in ({}, {"BKO_ARCH": "amd64"}):
            s = settings(LAYER, "--settings", env=env)
            self.assertEqual(s["MKSQUASHFS_OPTS"], OLD_SQUASHFS)
            self.assertEqual((s["BKO_ARCH"], s["BIN_OS"], s["ELF_MACHINE"], s["KERNEL_MACHINE"]),
                             (["amd64"], ["linux"], ["3e00"], ["x86_64"]))

    def test_arm64(self):
        s = settings(LAYER, "--settings", env={"BKO_ARCH": "arm64"})
        self.assertEqual(s["MKSQUASHFS_OPTS"], ARM64_SQUASHFS)
        self.assertEqual((s["BIN_OS"], s["ELF_MACHINE"], s["KERNEL_MACHINE"]),
                         (["linux-arm64"], ["b700"], ["aarch64"]))

    def test_the_dkms_path_reads_the_machine(self):
        with open(LAYER, encoding="utf-8") as f:
            text = f.read()
        self.assertIn("kb_dkms=/var/lib/dkms/bcachefs/$BCACHEFS_VERSION/$KVER/$KERNEL_MACHINE\n", text)
        self.assertNotIn("/x86_64\n", text)

    def test_the_keyring_is_pinned_with_the_tools(self):
        # bcachefs-tools Depends bcachefs-archive-keyring (= its version); with the tools
        # pinned and the keyring not, apt takes the newest keyring and gives up
        # (2026-12-16, keyring 1.40.2 beside 1.40.1).
        with open(LAYER, encoding="utf-8") as f:
            text = f.read()
        tools = re.findall(r'"bcachefs-tools=([^"]*)"', text)
        self.assertTrue(tools)
        self.assertEqual(re.findall(r'"bcachefs-archive-keyring=([^"]*)"', text), tools)
        self.assertEqual(set(tools), {"$BCACHEFS_DEB_VERSION"})


# --- make-img.sh against a fake ISO ------------------------------------------------------------

STOCK_GRUB = {
    "amd64": """set timeout=30

loadfont unicode

set menu_color_normal=white/black
set menu_color_highlight=black/light-gray

menuentry "Try or Install Ubuntu Server" {
    set gfxpayload=keep
    linux  /casper/vmlinuz  ---
    initrd /casper/initrd
}
grub_platform
if [ "$grub_platform" = "efi" ]; then
menuentry 'Boot from next volume' {
    exit 1
}
menuentry 'UEFI Firmware Settings' {
    fwsetup
}
fi
""",
    "arm64": """set timeout=30

loadfont unicode

set menu_color_normal=white/black
set menu_color_highlight=black/light-gray

set cmdline=
smbios --type 4 --get-string 5 --set proc_version
regexp "Snapdragon.*" "$proc_version"
if [ $? = 0 ]; then
  # Work around Snapdragon X firmware bug. cutmem is not allowed in lockdown mode.
  if [ $lockdown != "y" ]; then
    cutmem 0x8800000000 0x8fffffffff
  fi
  # arm64.nopauth works around 8cx Gen 3 firmware bug
  cmdline="clk_ignore_unused pd_ignore_unused arm64.nopauth"
fi

menuentry "Try or Install Ubuntu Server" {
    set gfxpayload=keep
    linux  /casper/vmlinuz $cmdline  ---  console=tty0
    initrd /casper/initrd
}
menuentry 'Boot from next volume' {
    exit 1
}
menuentry 'UEFI Firmware Settings' {
    fwsetup
}
""",
}


def make_img_cfg(name):
    """make-img.sh's GRUB config NAME (PIN_CFG, ESP_CFG), as it writes it."""
    with open(MAKE_IMG) as f:
        text = f.read()
    m = re.search(r"^IFS= read -r -d '' %s <<'EOF' \|\| true\n(.*?)^EOF\n" % name, text, re.S | re.M)
    cfg = m.group(1)
    timeout = re.search(r"^LIVE_MEDIA_TIMEOUT=(\d+)", text, re.M).group(1)
    return cfg.replace("@TIMEOUT@", timeout)


def tree(grub):
    """The menu's entries and submenus by their id paths (stick/boot-test.py's menu_items)."""
    return {i["path"]: i for i in BT.menu_items(grub)}


def head_lines(grub):
    """The menu's lines before its first entry or submenu, comments left out."""
    out = []
    for line in grub.splitlines():
        if BT.ENTRY_HEAD.match(line):
            break
        if line.strip() and not line.strip().startswith("#"):
            out.append(line)
    return out


def wr(path, data, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data.encode() if isinstance(data, str) else data)
    os.chmod(path, mode)


def holt_api(arch):
    """The api document of an ARCH bko-holt, as `--version --json` prints it."""
    m = {"amd64": "x86_64", "arm64": "aarch64"}[arch]
    return ('{"format":"bko-holt-api","schema":1,"version":"0.3.0","dump_schemas":[1],'
            '"features":["stick","luks_headers","snapshot_layout"],"platform":{"os":"linux","arch":"%s"}}' % m)


# The stock slim initrd's files that make-img.sh checks and patches (casper
# 26.10.2, initramfs-tools), cut down to the lines it looks for.
SLIM_INITRD = {
    "init": "#!/bin/sh\nfor conf in conf/conf.d/*; do\n    [ -f \"${conf}\" ] && . \"${conf}\"\ndone\n",
    "conf/uuid.conf": "0a1b2c3d-0000-4000-8000-00000000abcd\n",
    "conf/conf.d/zz-resume-auto": "RESUME=none\n",
    "scripts/casper-helpers": """#!/bin/sh

is_supported_fs(){
    [ -z "${1}" ] && return 1
    case ${1} in
        ext2|ext3|ext4|xfs|jfs|reiserfs|vfat|ntfs|iso9660|btrfs|udf)
            return 0
            ;;
    esac
    return 1
}
""",
    # check_dev's "|| continue" and find_livefs's order as casper's; its
    # autodetection a stand-in (MakeImgMenu.test_live_media_that_never_comes).
    "scripts/casper": """#!/bin/sh
check_dev ()
{
    devname="${2}"
    [ -e "$devname" ] || continue
    if is_supported_fs ${fstype}; then
        mount -t ${fstype} -o ro,noatime "${devname}" $mountpoint || return 1
    fi
    return 1
}

find_livefs() {
    timeout="${1}"
    # first look at the one specified in the command line
    if [ ! -z "${LIVEMEDIA}" ]; then
        if check_dev "null" "${LIVEMEDIA}" "skip_uuid_check"; then
            return 0
        fi
    fi
    # don't start autodetection before timeout has expired
    if [ -n "${LIVEMEDIA_TIMEOUT}" ]; then
        if [ "${timeout}" -lt "${LIVEMEDIA_TIMEOUT}" ]; then
            return 1
        fi
    fi
    echo autodetected
    return 0
}

copy_live_to() {
    copyfrom="${1}"
    copytodev="${2}"
    copyto="${copyfrom}_swap"

    size=$(fs_size "" ${copyfrom} "used")

    if [ "${copytodev}" = "ram" ]; then
        # copying to ram:
        freespace=$(awk '/^MemFree:/{f=$2} /^Cached:/{c=$2} END{print f+c}' /proc/meminfo)
        mount_options="-o size=${size}k"
        free_string="memory"
        fstype="tmpfs"
        dev="/dev/shm"
    else
        # it should be a writable block device
        if [ -b "${copytodev}" ]; then
            dev="${copytodev}"
            free_string="space"
            fstype=$(get_fstype "${dev}")
            freespace=$(fs_size "${dev}")
        else
            [ "$quiet" != "y" ] && log_warning_msg "${copytodev} is not a block device."
            return 1
        fi
    fi
    if [ "${freespace}" -lt "${size}" ] ; then
        [ "$quiet" != "y" ] && log_warning_msg "Not enough free ${free_string} (${freespace}k < ${size}k) to copy live media in ${copytodev}."
        return 1
    fi

    # begin copying..
    mkdir "${copyto}"
    echo "mount -t ${fstype} ${mount_options} ${dev} ${copyto}"
    mount -t "${fstype}" ${mount_options} "${dev}" "${copyto}"
    cp -a ${copyfrom}/* ${copyto}
    if [ -e ${copyfrom}/.disk ]; then
        cp -a ${copyfrom}/.disk ${copyto}
    fi
    umount ${copyfrom}
    mount -r -o move ${copyto} ${copyfrom}
    rmdir ${copyto}
    return 0
}

# mountroot's toram lines (rescue-ram.md, R3b), cut down.
toram_stand_in() {
    if [ "${TORAM}" ]; then
        live_dest="ram"
    fi
    if [ "${live_dest}" ]; then
        copy_live_to "${livefs_root}" "${live_dest}"
    fi
}
""",
    "scripts/casper-bottom/13swap": """#!/bin/sh
PREREQ=""
prereqs()
{
    echo "$PREREQ"
}
case $1 in
prereqs)
    prereqs
    exit 0
    ;;
esac
swapon -a
""",
    # The slim's plymouth (docs/design/plymouth.md, PL3): what make-img.sh's checks look
    # for, as Ubuntu's initramfs hook copies them.
    "usr/sbin/plymouthd": "#!/bin/sh\n",
    "usr/bin/plymouth": "#!/bin/sh\n",
    "usr/lib/x86_64-linux-gnu/plymouth/two-step.so": "elf\n",
    "usr/lib/x86_64-linux-gnu/plymouth/label-pango.so": "elf\n",
    "usr/share/plymouth/themes/default.plymouth": "[Plymouth Theme]\nModuleName=two-step\n",
    # Where the splash watchdog's line goes (docs/design/plymouth.md, "Failure visibility"):
    # init-premount's ORDER as mkinitramfs writes it, plymouth its only script.
    "scripts/init-premount/ORDER": '/scripts/init-premount/plymouth "$@"\n[ -e /conf/param.conf ] && . /conf/param.conf\n',
    "scripts/init-premount/plymouth": "#!/bin/sh\n",
    # The initrd's busybox, run by its own loader for the watchdog's builtins check:
    # stand-ins, whose sh is the host's.
    "usr/bin/busybox": '#!/bin/sh\n[ "$1" = sh ] && shift\nexec sh "$@"\n',
    "usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2": '#!/bin/sh\n[ "$1" = --library-path ] && shift 2\nexec "$@"\n',
}
WATCHDOG = "scripts/init-premount/backotter-splash-watchdog"

# The splash's theme in the layer (stick/layer's bko.plymouth, and the spinner PNGs
# build-backotter-layer.sh copies in), cut down: make-img.sh takes it into the initrd.
PLYMOUTH_THEME = "usr/share/plymouth/themes/bko"
THEME_FILES = {
    "bko.plymouth": "[Plymouth Theme]\nName=BackOtter\nModuleName=two-step\n\n[two-step]\n"
                    "ImageDir=/usr/share/plymouth/themes/bko\n",
    "watermark.png": "png\n", "lock.png": "png\n", "entry.png": "png\n", "bullet.png": "png\n",
    "throbber-0001.png": "png\n", "throbber-0002.png": "png\n", "animation-0001.png": "png\n",
}

# make-img.sh's SCREEN: the words of a screen boot (plymouth.md, "Kernel line per entry").
SCREEN = "quiet splash loglevel=3 systemd.show_status=true plymouth.splash=bko plymouth.use-simpledrm=2".split()


# mkfs.vfat and blkid are in /sbin, outside a user's PATH on Debian.
TOOL_PATH = os.environ.get("PATH", "") + ":/usr/sbin:/sbin"


def tool(name):
    return shutil.which(name, path=TOOL_PATH)


def fake_esp(path, arch):
    """A stock ISO's EFI partition: a FAT image with the removable-media loader."""
    loader = {"amd64": "bootx64.efi", "arm64": "bootaa64.efi"}[arch]
    env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
    subprocess.run([tool("mkfs.vfat"), "-C", path, "2048"], check=True, capture_output=True)
    src = path + ".loader"
    wr(src, "not really an EFI program\n")
    for c in (["mmd", "-i", path, "::/EFI", "::/EFI/boot"], ["mcopy", "-i", path, src, "::/EFI/boot/" + loader]):
        subprocess.run(c, check=True, capture_output=True, env=env)


def fake_inputs(tmp, arch, holt_runs=True, api_file=None, initrd_drop=(), theme_drop=(), initrd_over=None,
                stock_grub=None):
    """A stock ISO with the files make-img.sh reads and drops, its UEFI El Torito
    image appended as partition 2, and slim and layer directories as
    slim-base-layer.sh and build-backotter-layer.sh would leave them.  API_FILE:
    the layer's holt-api.json, as build-backotter-layer.sh writes it (None: a
    layer from before it).  HOLT_RUNS=False: the layer's bko-holt can't run on
    this host (an arm64 layer on an amd64 host).  INITRD_DROP: the slim initrd's files
    (SLIM_INITRD's keys) left out; INITRD_OVER: {file: text} in place of SLIM_INITRD's;
    THEME_DROP: the layer theme's (THEME_FILES') left out.  STOCK_GRUB: the stock menu, not
    STOCK_GRUB[ARCH]."""
    iso = os.path.join(tmp, "iso")
    base = "ubuntu-server-minimal"
    files = {
        "boot/grub/grub.cfg": stock_grub or STOCK_GRUB[arch],
        ".disk/info": f'Ubuntu-Server 26.04.1 LTS "Resolute Raccoon" - Release {arch} (20260826)\n',
        ".disk/casper-uuid-generic": "0a1b2c3d-0000-4000-8000-00000000abcd\n",
        f"casper/{base}.squashfs": "stock base\n", f"casper/{base}.manifest.full": "x\n",
        f"casper/{base}.ubuntu-server.squashfs": "server\n", "casper/install-sources.yaml": "-\n",
        "casper/vmlinuz": "old kernel\n", "casper/initrd": "old initrd\n",
        "pool/main/z/zfs.deb": "deb\n", "dists/resolute/Release": "release\n",
    }
    import hashlib
    for p, d in files.items():
        wr(os.path.join(iso, p), d)
    wr(os.path.join(iso, "md5sum.txt"), "".join(
        f"{hashlib.md5(d.encode()).hexdigest()}  ./{p}\n" for p, d in sorted(files.items())))
    esp = os.path.join(tmp, "stock-esp.img")
    fake_esp(esp, arch)
    subprocess.run(["xorriso", "-as", "mkisofs", "-quiet", "-R", "-V", "Ubuntu-Server 26.04.1 LTS",
                    "-o", os.path.join(tmp, "stock.iso"), "-append_partition", "2", "0xef", esp,
                    "-appended_part_as_gpt", "-e", "--interval:appended_partition_2:all::", "-no-emul-boot",
                    iso], check=True, capture_output=True)
    slim, layer = os.path.join(tmp, "slim"), os.path.join(tmp, "layer")
    for p in (f"{base}.squashfs", f"{base}.manifest", f"{base}.size", "vmlinuz"):
        wr(os.path.join(slim, p), f"slim {p}\n")
    initrd = os.path.join(tmp, "initrd-tree")
    for p, d in dict(SLIM_INITRD, **(initrd_over or {})).items():
        if p not in initrd_drop:
            wr(os.path.join(initrd, p), d, 0o755 if p == "init" or p.startswith(("scripts/", "usr/")) else 0o644)
    names = subprocess.run("find . | LC_ALL=C sort", shell=True, cwd=initrd, check=True, capture_output=True).stdout
    archive = subprocess.run(["cpio", "-o", "-H", "newc", "-R", "0:0", "--quiet"], input=names, cwd=initrd,
                             check=True, capture_output=True).stdout
    with open(os.path.join(slim, "initrd"), "wb") as f:
        # Not a multiple of 4 long, as the real one isn't: make-img.sh pads it.
        f.write(subprocess.run(["gzip", "-n"], input=archive, check=True, capture_output=True).stdout + b"\0")
    tree = os.path.join(tmp, "layer-tree")
    # make-img.sh runs it for the marker's dump_schemas when the layer has no holt-api.json.
    wr(os.path.join(tree, "usr/local/bin/bko-holt"),
       ("#!/bin/sh\necho '%s'\n" % holt_api(arch)) if holt_runs else "#!/nonexistent/aarch64-only\n", 0o755)
    wr(os.path.join(tree, "usr/local/bin/rustic-bko"), "#!/bin/sh\n", 0o755)
    wr(os.path.join(tree, "usr/share/zfs/compatibility.d/openzfs-2.4"), "# features\nasync_destroy\nzilsaxattr\n")
    for n, d in THEME_FILES.items():
        if n not in theme_drop:
            wr(os.path.join(tree, PLYMOUTH_THEME, n), d)
    os.makedirs(layer)
    subprocess.run(["mksquashfs", tree, os.path.join(layer, f"{base}.backotter.squashfs"), "-quiet",
                    "-noappend", "-no-progress"], check=True, capture_output=True)
    wr(os.path.join(layer, f"{base}.backotter.manifest"),
       f"linux-image-7.0.0-43-generic:{arch}\t7.0.0-43.43\nzfsutils-linux\t2.4.1-1ubuntu5\n")
    wr(os.path.join(layer, f"{base}.backotter.size"), "1234\n")
    if api_file is not None:
        wr(os.path.join(layer, f"{base}.backotter.holt-api.json"), api_file + "\n")
    # The config partition's FAT tools: stand-ins (marker.py only runs them);
    # the EFI partition's (esp.img) are the real ones.
    stubs = os.path.join(tmp, "stubs")
    for c in ("mkfs.vfat", "mmd", "mcopy"):
        real = tool(c)
        wr(os.path.join(stubs, c), f'#!/bin/sh\ncase "$*" in */esp.img*) exec {real} "$@" ;; esac\nexit 0\n', 0o755)
    return os.path.join(tmp, "stock.iso"), slim, layer, stubs


def bash_major():
    try:
        r = subprocess.run(["bash", "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True)
        return int(r.stdout.strip() or 0)
    except (OSError, ValueError):
        return 0


@unittest.skipUnless(sys.platform.startswith("linux") and bash_major() >= 4 and all(
    tool(c) for c in ("xorriso", "mksquashfs", "cpio", "unmkinitramfs", "mkfs.vfat", "mtype", "blkid")),
    "needs Linux's xorriso, mksquashfs, cpio, initramfs-tools, dosfstools, mtools, blkid and bash 4")
class MakeImgMenu(unittest.TestCase):
    def make(self, arch, *opts, rows_check="", **inputs):
        """ROWS_CHECK: shell to run in place of check-theme.py --rows."""
        tmp = tempfile.mkdtemp(prefix=f"a4-img-{arch}-")
        self.addCleanup(shutil.rmtree, tmp)
        iso, slim, layer, stubs = fake_inputs(tmp, arch, **inputs)
        if rows_check:
            with open(os.path.join(stubs, "python3"), "w") as f:
                f.write(f'#!/bin/sh\ncase "$*" in *"check-theme.py --rows"*) {rows_check} ;; esac\nexec {tool("python3")} "$@"\n')
            os.chmod(f.name, 0o755)
        out = os.path.join(tmp, "out")
        os.mkdir(out)
        env = dict(os.environ, PATH=stubs + ":" + TOOL_PATH)
        r = subprocess.run(["bash", MAKE_IMG, *opts, iso, slim, layer, out], capture_output=True, text=True,
                           env=env)
        return tmp, out, r

    def build(self, arch, *opts, **inputs):
        tmp, out, r = self.make(arch, *opts, **inputs)
        self.assertEqual(r.returncode, 0, r.stderr)
        (img,) = os.listdir(out)
        self.img_path, self.tmp = os.path.join(out, img), tmp
        got = os.path.join(tmp, "got")
        subprocess.run(["xorriso", "-osirrox", "on", "-indev", os.path.join(out, img),
                        "-extract", "/boot/grub/grub.cfg", got + "-grub.cfg",
                        "-extract", "/md5sum.txt", got + "-md5sum.txt",
                        "-extract", "/.disk/backotter.json", got + "-marker.json",
                        "-extract", "/.disk/casper-uuid-generic", got + "-casper-uuid"],
                       check=True, capture_output=True)
        with open(got + "-marker.json") as f:
            self.marker = json.load(f)
        r = subprocess.run(["xorriso", "-indev", os.path.join(out, img), "-report_el_torito", "as_mkisofs"],
                           capture_output=True, text=True)
        self.layout = r.stdout
        # Every build its own casper UUID, the image_id ...
        with open(got + "-casper-uuid") as f:
            self.assertEqual(f.read().strip(), self.marker["image_id"])
        # ... and its EFI partition's boot/grub/grub.cfg, ESP_CFG, roots GRUB on its own stick.
        m = re.search(r"^-append_partition 2 [0-9a-fx]+ --interval:local_fs:(\d+)d-(\d+)d::", self.layout, re.M)
        self.assertTrue(m, self.layout)
        first, last = int(m.group(1)), int(m.group(2))
        with open(os.path.join(out, img), "rb") as f, open(got + "-esp.img", "wb") as g:
            f.seek(first * 512)
            g.write(f.read((last - first + 1) * 512))
        r = subprocess.run(["mtype", "-i", got + "-esp.img", "::/boot/grub/grub.cfg"], capture_output=True,
                           text=True, env=dict(os.environ, MTOOLS_SKIP_CHECK="1"))
        self.assertEqual(r.stdout, make_img_cfg("ESP_CFG"), r.stderr)
        with open(got + "-grub.cfg") as f, open(got + "-md5sum.txt") as g:
            return img, f.read(), g.read()

    def check_menu(self, grub, arch, test):
        """docs/design/boot-menu.md's menu: the top (toram bko.lowmem=auto; on a --test image
        their console on the serial line too), Other Options... holding Advanced's entries
        (no Advanced, no low-RAM entries, "Automatic low-RAM mode"), each entry's kernel words
        as its twin's plus its own, the default and timeout, the serial terminal (amd64), the
        boot.env read (the older paths as aliases) and the bko_entry hook, last."""
        serial = {"amd64": "ttyS0", "arm64": "ttyAMA0"}[arch]
        shape = BT.menu_shape_checks(grub.encode())
        self.assertTrue(all(ok for _, ok, _ in shape), shape)
        t = tree(grub)
        self.assertEqual([p for p, i in t.items() if i["depth"] == 0], ["bko-restore-ram", "bko-backup-ram", "other"])
        self.assertEqual([t[p]["title"] for p in ("bko-restore-ram", "bko-backup-ram", "other")],
                         ["Restore this PC", "Back up this PC", "Other Options..."])
        self.assertEqual(t["other"]["kind"], "submenu")
        other = {p: i["title"] for p, i in t.items() if i["depth"] == 1 and i["id"] and i["id"].startswith("bko-")}
        self.assertEqual(other, {
            "other>bko-restore-serial": f"Restore this PC (serial console {serial})",
            "other>bko-backup-serial": f"Back up this PC (serial console {serial})",
            "other>bko-rescue": "BackOtter menu",
            "other>bko-rescue-nomodeset": "BackOtter menu (safe graphics)",
            "other>bko-rescue-serial": f"BackOtter menu (serial console {serial})",
            "other>bko-rescue-toram": "BackOtter menu (run from RAM)",
            "other>bko-rescue-toram-serial": f"BackOtter menu (run from RAM, serial console {serial})",
            "other>bko-rescue-dry-run": "BackOtter rescue (dry run)",
            "other>bko-reboot": "Reboot",
            "other>bko-fwsetup": "UEFI firmware settings"})
        self.assertEqual(list(other), [
            "other>bko-restore-serial", "other>bko-backup-serial", "other>bko-rescue",
            "other>bko-rescue-nomodeset", "other>bko-rescue-serial", "other>bko-rescue-toram",
            "other>bko-rescue-toram-serial", "other>bko-rescue-dry-run", "other>bko-reboot", "other>bko-fwsetup"])
        # No submenu inside Other Options..., no Advanced or "more", no low-RAM entries.
        self.assertFalse([p for p, i in t.items() if i["depth"] > 1], t.keys())
        self.assertFalse([p for p in t if p.split(">")[-1] in ("more", "advanced") or ">more>" in p
                          or ">advanced>" in p])
        self.assertFalse([i["title"] for i in t.values() if "low RAM" in i["title"]])
        self.assertNotIn("other>bko-restore", t)
        self.assertNotIn("other>bko-backup", t)
        # The stock firmware entries, as before, now right in Other Options...
        self.assertIn("other>Boot from next volume", t)
        self.assertIn("fwsetup", t["other>bko-fwsetup"]["body"])
        self.assertEqual(t["other>bko-reboot"]["body"], ["reboot"])
        self.assertIsNone(t["other>bko-reboot"]["linux"])
        # Each entry: its twin's kernel words and its own (order aside), and SCREEN's
        # (docs/design/plymouth.md, "Kernel line per entry") exactly when it has no
        # console= and no nomodeset, right before "---" (amd64; arm64 none, OQ13): on a
        # --test image not the top two, whose console is the serial line.
        screen_words = SCREEN if arch == "amd64" else []
        rescue = t["other>bko-rescue"]["linux"]
        self.assertEqual(rescue[-1], "---")
        self.assertEqual(rescue[len(rescue) - 1 - len(screen_words):-1], screen_words)
        base = rescue[:len(rescue) - 1 - len(screen_words)] + ["---"]
        self.assertFalse([w for w in base if w in SCREEN], base)
        sc = ["console=tty0", f"console={serial},115200n8"]
        top = sc if test else []
        own = {"other>bko-rescue-nomodeset": ["nomodeset"], "other>bko-rescue-serial": sc,
               "other>bko-rescue-toram": ["toram"], "other>bko-rescue-toram-serial": sc + ["toram"],
               "other>bko-rescue-dry-run": ["bko.dry-run"],
               "other>bko-backup-serial": sc + ["bko.stick-backup"],
               "other>bko-restore-serial": sc + ["bko.restore"],
               "bko-backup-ram": top + ["toram", "bko.lowmem=auto", "bko.stick-backup"],
               "bko-restore-ram": top + ["toram", "bko.lowmem=auto", "bko.restore"]}
        for p, extra in own.items():
            screen = not any(w.startswith("console=") or w == "nomodeset" for w in extra)
            words = t[p]["linux"]
            self.assertEqual(sorted(words), sorted(base + extra + (screen_words if screen else [])), p)
            self.assertEqual(words[-1], "---", p)
            if screen:
                self.assertEqual(words[len(words) - 1 - len(screen_words):-1], screen_words, p)
        on = sorted(p for p, i in t.items() if i["linux"] and "splash" in i["linux"])
        if arch == "amd64":
            self.assertEqual(on, sorted(["other>bko-rescue", "other>bko-rescue-toram", "other>bko-rescue-dry-run"]
                                        + ([] if test else ["bko-restore-ram", "bko-backup-ram"])))
        else:
            self.assertEqual(on, [])
        self.assertFalse([p for p, i in t.items() if i["linux"] and "splash" in i["linux"]
                          and any(w.startswith("console=") or w == "nomodeset" for w in i["linux"])])
        # bko.lowmem (whatever the RAM) is on no entry: a kernel argument only.
        self.assertFalse([p for p, i in t.items() if "bko.lowmem" in (i["linux"] or [])])
        live = [ln for ln in grub.splitlines() if not ln.strip().startswith("#")]
        self.assertFalse([ln for ln in live if "bko.stick-restore" in ln or "restorable.json" in ln])
        # The head: the default field, 64 bytes; the serial terminal (amd64; arm64 relies on the
        # firmware's copy of its console, OQ2); boot.env read for two names only and held to
        # the harmless ids, the old paths taken as aliases; the tests' hook last.
        head = head_lines(grub)
        field = [ln for ln in head if BT.DEFAULT_FIELD.match(ln.encode())]
        if test or field:   # a release image: no default (an empty field, or none)
            self.assertEqual(len(field), 1, head)
            self.assertEqual(len(field[0]), 64, field)
            self.assertEqual(field[0].rstrip(), f'set default="{BT.TEST_DEFAULT}"' if test else 'set default=""')
        self.assertEqual(BT.menu_timeout(grub), "3" if test else "-1")
        text = "\n".join(head)
        if arch == "amd64":
            for w in ("serial --unit=0 --speed=115200", "terminal_input console serial", "terminal_output console serial"):
                self.assertIn(w, text)
        # A boot.env default taken reads keys from the console alone (amd64, with the serial
        # terminal; boot-menu.md, "Headless boxes"): the branch that takes it ends so; arm64's
        # menu has no such line.
        branch = applied_branch(head)
        self.assertEqual(branch[0], 'set default="$bko_default"')
        self.assertEqual(branch.count("terminal_input console"), 1 if arch == "amd64" else 0, branch)
        if arch == "amd64":
            self.assertEqual(branch[-1], "terminal_input console", branch)
        self.assertEqual([ln.strip() for ln in head if ln.strip() == "terminal_input console"],
                         ["terminal_input console"] if arch == "amd64" else [])
        self.assertRegex(text, r'load_env --skip-sig --file "?\(\$bko_disk,gpt3\)/backotter/boot\.env"? '
                               r'bko_default bko_timeout bko_menu\n')
        for h in BT.HARMLESS:
            self.assertEqual(boot_env_default(head, h), h)
        for old, new in BT.BOOT_ENV_ALIASES.items():
            self.assertEqual(boot_env_default(head, old), new)
        for p in ("bko-restore-ram", "bko-backup-ram", "other>bko-restore", "other>bko-backup",
                  "other>bko-restore-serial", "other>bko-backup-serial", "other>bko-reboot", "other>bko-fwsetup",
                  "other>advanced>bko-restore-serial", "other>advanced>bko-backup-serial", "advanced>bko-restore",
                  "advanced>bko-backup", "other>advanced>bko-reboot", "advanced>more>bko-fwsetup"):
            self.assertIsNone(boot_env_default(head, p), p)
        self.assertNotIn("bko-restore", text)
        self.assertNotIn("bko-backup", text)
        hook = [n for n, ln in enumerate(head) if '[ -n "$bko_entry" ]' in ln]
        self.assertEqual(len(hook), 1, head)
        self.assertIn('set default="$bko_entry"', head[hook[0]])
        self.assertGreater(hook[0], max(n for n, ln in enumerate(head) if "load_env" in ln or "bko_default" in ln))
        # BackOtter's GRUB theme (docs/design/plymouth.md, "GRUB theme"): amd64 only, after
        # boot.env's read (bko_menu=text keeps the plain menu), before the tests' hook; the theme
        # exported for the submenu.  arm64's menu stays plain.
        stripped = [ln.strip() for ln in head]
        gfx = [n for n, ln in enumerate(stripped) if "gfxterm" in ln or "theme" in ln or "gfxmode" in ln
               or "vbe" in ln]
        if arch == "amd64":
            block = [ln.strip() for ln in GRUB_HEAD.splitlines()]
            at = stripped.index(block[0])
            self.assertEqual(stripped[at:at + len(block)], block)
            self.assertTrue(set(gfx) <= set(range(at, at + len(block))), head)
            # Its entries' pictures, and the submenu's own theme, first in its body.
            self.assertEqual(re.findall(r"--id (\S+) --class (\S+) \{", grub),
                             [("bko-restore-ram", "restore"), ("bko-backup-ram", "backup"), ("other", "options")])
            lines = grub.splitlines()
            (sub,) = [n for n, ln in enumerate(lines) if ln.startswith("submenu ")]
            self.assertEqual("\n".join(lines[sub + 1:sub + 5]), "    " + GRUB_SUBMENU)
            self.assertGreater(at, max(n for n, ln in enumerate(head) if "load_env" in ln or "bko_default" in ln))
            self.assertGreater(hook[0], at + len(block) - 1)
        else:
            self.assertEqual(gfx, [], head)
            self.assertNotRegex(grub, r"--id \S+ --class")
            self.assertNotIn("bko_design", grub)
        self.assertIn("export bko_test_args", stripped)
        self.assertNotIn("set bko_test_args", text)
        # The screen transport's room (boot-test.py's test_args_patches: the comment before the export).
        whole = grub.splitlines()
        before = whole[whole.index("export bko_test_args") - 1]
        self.assertTrue(before.startswith("#") and len(before) >= len(f'set bko_test_args="{BT.TRANSPORT_ARGS}"'), before)
        # Every entry: $bko_test_args after $bko_media; gfxpayload kept on entries whose
        # console is the screen, and on the others VGA text under BIOS (amd64; arm64 keeps).
        pc_text = 'if [ "$grub_platform" = "pc" ]; then set gfxpayload=text; else set gfxpayload=keep; fi'
        for p, i in t.items():
            if i["linux"] is None:
                continue
            words = i["linux"]
            self.assertEqual(words[words.index("$bko_media") + 1], "$bko_test_args", p)
            text_entry = any(w.startswith("console=") or w == "nomodeset" for w in words)
            want = pc_text if text_entry and arch == "amd64" else "set gfxpayload=keep"
            self.assertEqual(i["body"][0], want, p)
        screen = sorted(p for p, i in t.items() if i["linux"] and i["body"][0] == "set gfxpayload=keep")
        if arch == "amd64":
            self.assertEqual(screen, sorted(["other>bko-rescue", "other>bko-rescue-toram", "other>bko-rescue-dry-run"]
                                            + ([] if test else ["bko-restore-ram", "bko-backup-ram"])))

    def test_amd64_is_as_before(self):
        img, grub, md5 = self.build("amd64")
        self.assertTrue(img.startswith("backotter-live-linux-dev.") and img.endswith("-amd64.img"), img)
        self.check_menu(grub, "amd64", test=False)
        # Every GRUB design's files, from stick/grub/themes/, in the ISO tree and md5sum.txt.
        themes = os.path.join(STICK, "grub", "themes")
        names = sorted(os.path.relpath(os.path.join(d, n), themes) for d, _, fs in os.walk(themes) for n in fs)
        self.assertIn(f"{GRUB_DESIGN}/theme.txt", names)
        import hashlib
        for n in names:
            with open(os.path.join(themes, n), "rb") as f:
                self.assertIn(f"{hashlib.md5(f.read()).hexdigest()}  ./boot/grub/themes/{n}\n", md5)
        r = subprocess.run(["xorriso", "-indev", self.img_path, "-find", "/boot/grub/themes", "-type", "f"],
                           capture_output=True, text=True)
        self.assertEqual(sorted(re.findall(r"^'/boot/grub/themes/([^']+)'$", r.stdout, re.M)), names, r.stdout)
        self.assertNotIn("-partition_offset 16", self.layout)
        self.assertIn("  ./boot/grub/grub.cfg\n", md5)
        self.assertNotIn("./pool/", md5)

    def test_other_firmware_entries_than_the_design_shows(self):
        # Another Ubuntu's menu: Hello's and Origami's pictures of "Other Options..."'s UEFI rows would be wrong, so
        # those theme files stay out, and GRUB takes options.txt, which shows the titles.
        for title in ("'Boot from the next disk'", "Memtest"):
            stock = STOCK_GRUB["amd64"].replace("'Boot from next volume'", title)
            self.assertNotEqual(stock, STOCK_GRUB["amd64"])
            _, out, r = self.make("amd64", stock_grub=stock)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("warning: other rows than the menu's, so not in the image: hello/options-efi.txt origami/options-efi.txt\n", r.stderr)
        (img,) = os.listdir(out)
        for design in ("hello", "origami"):
            r = subprocess.run(["xorriso", "-indev", os.path.join(out, img), "-find", f"/boot/grub/themes/{design}", "-name", "*.txt"],
                               capture_output=True, text=True)
            self.assertEqual(sorted(re.findall(rf"/{design}/([^']+)'$", r.stdout, re.M)),
                             ["drawn-rows.txt", "options-pc.txt", "options.txt", "theme.txt"])

    def test_the_rows_check_says_why_it_stops(self):
        other, broken = "has other rows than the menu", "couldn't compare the GRUB designs' rows with the menu"
        for code, says, not_says in ((3, other, broken), (1, broken, other), (2, broken, other)):
            _, out, r = self.make("amd64", rows_check=f"exit {code}")
            self.assertEqual((r.returncode, os.listdir(out)), (1, []), code)
            self.assertIn(says, r.stderr)
            self.assertNotIn(not_says, r.stderr)

    @unittest.skipUnless(shutil.which("busybox"), "needs busybox, whose ash is the initrd's shell")
    def test_live_media_that_never_comes(self):
        # A CD under BIOS got live-media= naming a partition Linux never shows
        # (ro-boot.md, "Two sticks"), and casper never searched: under busybox
        # ash, check_dev's "[ -e ] || continue", inside mountroot's while loop,
        # ends find_livefs at once, every try.  The patched find_livefs asks
        # check_dev only once the device is there, so casper searches after
        # LIVEMEDIA_TIMEOUT tries.
        tmp, out, r = self.make("amd64")
        self.assertEqual(r.returncode, 0, r.stderr)
        (img,) = os.listdir(out)
        initrd = os.path.join(tmp, "got-initrd")
        subprocess.run(["xorriso", "-osirrox", "on", "-indev", os.path.join(out, img),
                        "-extract", "/casper/initrd", initrd], check=True, capture_output=True)
        with open(os.path.join(tmp, "slim", "initrd"), "rb") as f:
            at = -(-len(f.read()) // 512) * 512   # make-img.sh pads it to 512
        with open(initrd, "rb") as f:
            f.seek(at)
            extra = f.read()
        ours = subprocess.run(["cpio", "-i", "--to-stdout", "--quiet", "scripts/casper"], input=extra,
                              check=True, capture_output=True).stdout.decode()

        def search(casper):
            """mountroot's loop, 5 tries, with live-media= a device that never comes."""
            script = casper + ('i=0\nwhile [ "$i" -lt 5 ]; do\n    r=$(find_livefs $i)\n'
                               '    [ -n "$r" ] && break\n    i=$((i + 1))\ndone\necho "$i $r"\n')
            env = dict(os.environ, LIVEMEDIA="/nonexistent/by-partuuid/x", LIVEMEDIA_TIMEOUT="2")
            return subprocess.run(["busybox", "sh", "-c", script], env=env, capture_output=True,
                                  text=True).stdout.strip()
        self.assertEqual(search(SLIM_INITRD["scripts/casper"]), "5")   # the stock line: never
        self.assertEqual(search(ours), "2 autodetected")

    @unittest.skipUnless(shutil.which("busybox"), "needs busybox, whose ash is the initrd's shell")
    def test_toram_copies_only_what_is_mounted(self):
        # rescue-ram.md, R3b: with toram, the patched copy_live_to copies
        # casper/*.squashfs and .disk/ to RAM, not the kernel, the initrd,
        # boot/ or EFI/, and sizes the tmpfs and the free-memory test to that
        # (fs_size's 5% on top); too little memory, and it stays on the stick.
        tmp, out, r = self.make("amd64")
        self.assertEqual(r.returncode, 0, r.stderr)
        (img,) = os.listdir(out)
        initrd = os.path.join(tmp, "got-initrd")
        subprocess.run(["xorriso", "-osirrox", "on", "-indev", os.path.join(out, img),
                        "-extract", "/casper/initrd", initrd], check=True, capture_output=True)
        with open(os.path.join(tmp, "slim", "initrd"), "rb") as f:
            at = -(-len(f.read()) // 512) * 512   # make-img.sh pads it to 512
        with open(initrd, "rb") as f:
            f.seek(at)
            extra = f.read()
        ours = subprocess.run(["cpio", "-i", "--to-stdout", "--quiet", "scripts/casper"], input=extra,
                              check=True, capture_output=True).stdout.decode()
        self.assertEqual(ours.count("\ncopy_live_to() {\n"), 1)
        base = "ubuntu-server-minimal"
        medium = os.path.join(tmp, "cdrom")
        for p, kib in ((f"casper/{base}.squashfs", 160), (f"casper/{base}.backotter.squashfs", 40),
                       ("casper/initrd", 2048), ("casper/vmlinuz", 1024), (f"casper/{base}.manifest", 4),
                       ("boot/grub/grub.cfg", 4), ("EFI/boot/bootx64.efi", 512), ("md5sum.txt", 4),
                       (".disk/info", 1), (".disk/backotter.json", 1)):
            wr(os.path.join(medium, p), os.urandom(kib * 1024))
        # mount and umount stand-ins (the copy goes to a plain directory);
        # awk's /proc/meminfo answer is $FREE (KiB).
        stubs = ('fs_size() { echo 99999999; }\nlog_warning_msg() { echo "WARN $*"; }\n'
                 'mount() { :; }\numount() { :; }\n'
                 'awk() { case "$*" in *meminfo*) echo "$FREE" ;; *) command awk "$@" ;; esac; }\n'
                 'LIVE_MEDIA_PATH=casper\ncopy_live_to "$MEDIUM" ram\necho "rc=$?"\n')

        def run(free):
            shutil.rmtree(medium + "_swap", ignore_errors=True)
            return subprocess.run(["busybox", "sh", "-c", ours + stubs], capture_output=True, text=True,
                                  env=dict(os.environ, MEDIUM=medium, FREE=str(free))).stdout
        got = run(10 ** 7)
        self.assertIn("rc=0", got)
        size = int(re.search(r"-o size=(\d+)k /dev/shm ", got).group(1))
        self.assertTrue(200 <= size <= 260, got)   # 202 KiB and 5%: not the 3.6 MiB of the rest
        copied = sorted(os.path.relpath(os.path.join(d, f), medium + "_swap")
                        for d, _, fs in os.walk(medium + "_swap") for f in fs)
        self.assertEqual(copied, [".disk/backotter.json", ".disk/info", f"casper/{base}.backotter.squashfs",
                                  f"casper/{base}.squashfs"])
        # Less free memory than that: a warning, no copy, and casper goes on from the stick.
        got = run(size - 1)
        self.assertIn("rc=1", got)
        self.assertIn(f"WARN Not enough free memory ({size - 1}k < {size}k)", got)
        self.assertFalse(os.path.exists(medium + "_swap"))

    @unittest.skipUnless(shutil.which("busybox"), "needs busybox, whose ash is the initrd's shell")
    def test_toram_under_3_gib_is_low_ram_mode(self):
        # boot-menu.md, "Automatic low-RAM mode": the top entries' bko.lowmem=auto on a PC with
        # under 3.0 GiB of MemTotal (the user, 2026-12-15): copy_live_to copies nothing, leaves the mark and returns
        # as when the copy doesn't fit (casper goes on from the stick); at the edge or without
        # bko.lowmem=auto it copies as before; bko.lowmem itself never copies.
        tmp, out, r = self.make("amd64")
        self.assertEqual(r.returncode, 0, r.stderr)
        (img,) = os.listdir(out)
        initrd = os.path.join(tmp, "got-initrd")
        subprocess.run(["xorriso", "-osirrox", "on", "-indev", os.path.join(out, img),
                        "-extract", "/casper/initrd", initrd], check=True, capture_output=True)
        with open(os.path.join(tmp, "slim", "initrd"), "rb") as f:
            at = -(-len(f.read()) // 512) * 512   # make-img.sh pads it to 512
        with open(initrd, "rb") as f:
            f.seek(at)
            extra = f.read()
        ours = subprocess.run(["cpio", "-i", "--to-stdout", "--quiet", "scripts/casper"], input=extra,
                              check=True, capture_output=True).stdout.decode()
        mark = os.path.join(tmp, "mark")
        self.assertEqual(ours.count("/run/backotter-lowmem"), 1)
        ours = ours.replace("/run/backotter-lowmem", mark)
        medium = os.path.join(tmp, "cdrom")
        wr(os.path.join(medium, "casper", "ubuntu-server-minimal.squashfs"), os.urandom(64 * 1024))
        wr(os.path.join(medium, ".disk", "info"), "x\n")
        stubs = ('fs_size() { echo 99999999; }\nlog_warning_msg() { echo "WARN $*"; }\n'
                 'mount() { :; }\numount() { :; }\n'
                 'cat() { case "$1" in /proc/cmdline) echo "$CMDLINE" ;; *) command cat "$@" ;; esac; }\n'
                 'awk() { case "$*" in *MemTotal*) echo "$TOTAL" ;; *meminfo*) echo 99999999 ;; '
                 '*) command awk "$@" ;; esac; }\n'
                 'LIVE_MEDIA_PATH=casper\ncopy_live_to "$MEDIUM" ram\necho "rc=$?"\n')

        def run(cmdline, total):
            shutil.rmtree(medium + "_swap", ignore_errors=True)
            if os.path.exists(mark):
                os.remove(mark)
            return subprocess.run(["busybox", "sh", "-c", ours + stubs], capture_output=True, text=True,
                                  env=dict(os.environ, MEDIUM=medium, CMDLINE=cmdline, TOTAL=str(total))).stdout
        # Just under the edge, and a real 3 GiB PC (MemTotal about 2.8 GiB).
        for total in (3145727, 2936013):
            with self.subTest(total=total):
                got = run("BOOT_IMAGE=/casper/vmlinuz toram bko.lowmem=auto bko.restore", total)
                self.assertIn("rc=1", got)
                self.assertIn(f"WARN BackOtter: {total}k of RAM, under 3.0 GiB: low-RAM mode", got)
                self.assertFalse(os.path.exists(medium + "_swap"))
                with open(mark) as f:
                    self.assertEqual(f.read(), f"{total}\n")
        # bko.lowmem itself (GRUB's e on a top entry, scripts): from the stick whatever the
        # RAM, so no copy beside toram either, and no mark (the system reads the argument).
        for cmdline in ("toram bko.lowmem=auto bko.restore bko.lowmem", "toram bko.lowmem",
                        "bko.lowmem toram bko.lowmem=auto bko.restore"):
            with self.subTest(cmdline=cmdline):
                got = run(cmdline, 8388608)
                self.assertIn("rc=1", got)
                self.assertIn("WARN BackOtter: bko.lowmem: low-RAM mode, running from the stick", got)
                self.assertFalse(os.path.exists(medium + "_swap"))
                self.assertFalse(os.path.exists(mark))
        # At the edge, a 4 GiB PC with 512 MiB taken by graphics (about 3.4 GiB), more, and
        # Other Options' run from RAM on a small PC.
        for cmdline, total in (("toram bko.lowmem=auto bko.restore", 3145728),
                               ("toram bko.lowmem=auto bko.restore", 3565158),
                               ("toram bko.lowmem=auto bko.restore", 8388608),
                               ("toram", 2097152)):
            with self.subTest(cmdline=cmdline, total=total):
                got = run(cmdline, total)
                self.assertIn("rc=0", got)
                self.assertTrue(os.path.isdir(medium + "_swap"), got)
                self.assertFalse(os.path.exists(mark))

    def appended(self, tmp, out):
        """The image's initrd's appended archive (make-img.sh pads the slim's to 512)."""
        (img,) = os.listdir(out)
        initrd = os.path.join(tmp, "got-initrd")
        subprocess.run(["xorriso", "-osirrox", "on", "-indev", os.path.join(out, img),
                        "-extract", "/casper/initrd", initrd], check=True, capture_output=True)
        with open(os.path.join(tmp, "slim", "initrd"), "rb") as f:
            at = -(-len(f.read()) // 512) * 512
        with open(initrd, "rb") as f:
            f.seek(at)
            return f.read()

    def test_amd64_splash_theme_in_the_initrd(self):
        # docs/design/plymouth.md, "Where everything goes": the layer's theme bko, every
        # file, in the appended archive (plymouth.splash=bko picks only a theme the
        # initrd has), mode 644, the same bytes.
        tmp, out, r = self.make("amd64", "--test")
        self.assertEqual(r.returncode, 0, r.stderr)
        extra = self.appended(tmp, out)
        listing = subprocess.run(["cpio", "-t", "-v", "--quiet"], input=extra, check=True,
                                 capture_output=True).stdout.decode().splitlines()
        got = {ln.split()[-1]: ln.split()[0] for ln in listing if ln.split()[-1].startswith(PLYMOUTH_THEME + "/")}
        self.assertEqual(sorted(got), sorted(f"{PLYMOUTH_THEME}/{n}" for n in THEME_FILES))
        self.assertEqual(set(got.values()), {"-rw-r--r--"}, got)
        for d in ("usr", "usr/share", "usr/share/plymouth", "usr/share/plymouth/themes", PLYMOUTH_THEME):
            self.assertTrue([ln for ln in listing if ln.split()[-1] == d and ln.startswith("drwxr-xr-x")], d)
        body = subprocess.run(["cpio", "-i", "--to-stdout", "--quiet", f"{PLYMOUTH_THEME}/bko.plymouth"],
                              input=extra, check=True, capture_output=True).stdout.decode()
        self.assertEqual(body, THEME_FILES["bko.plymouth"])

    def test_amd64_without_plymouth_stops(self):
        # docs/design/plymouth.md, "Make-img.sh's checks": a slim initrd without plymouthd,
        # two-step or the pango label, or a layer theme two-step would refuse (no lock,
        # entry or bullet, no throbber frames), or none at all: the build stops, where the
        # image would have shown bgrt without a word.
        plugins = "usr/lib/x86_64-linux-gnu/plymouth/"
        for drop, why in (({"initrd_drop": ("usr/sbin/plymouthd",)}, "plymouthd"),
                          ({"initrd_drop": (plugins + "two-step.so",)}, "two-step.so"),
                          ({"initrd_drop": (plugins + "label-pango.so",)}, "label-pango.so"),
                          ({"theme_drop": ("lock.png",)}, "lock.png"),
                          ({"theme_drop": ("entry.png",)}, "entry.png"),
                          ({"theme_drop": ("bullet.png",)}, "bullet.png"),
                          ({"theme_drop": ("throbber-0001.png",)}, "throbber-0001.png"),
                          ({"theme_drop": tuple(THEME_FILES)}, "bko.plymouth")):
            with self.subTest(why=why):
                tmp, out, r = self.make("amd64", **drop)
                self.assertNotEqual(r.returncode, 0, why)
                self.assertIn(why, r.stderr)
                self.assertEqual(os.listdir(out), [])

    def test_arm64_needs_no_plymouth(self):
        # arm64 has no SCREEN words yet (OQ13, PL1c): an arm64 slim and layer without
        # plymouth build, and the appended archive has no theme.
        tmp, out, r = self.make("arm64", "--test", initrd_drop=tuple(k for k in SLIM_INITRD if "plymouth" in k),
                                theme_drop=tuple(THEME_FILES))
        self.assertEqual(r.returncode, 0, r.stderr)
        listing = subprocess.run(["cpio", "-t", "--quiet"], input=self.appended(tmp, out), check=True,
                                 capture_output=True).stdout.decode().split()
        self.assertFalse([n for n in listing if "plymouth" in n], listing)
        # Nor the splash watchdog: no entry boots a splash.
        self.assertFalse([n for n in listing if "init-premount" in n], listing)
        self.assertNotIn("splash watchdog", r.stderr)

    def test_amd64_splash_watchdog_in_the_initrd(self):
        # docs/design/plymouth.md, "Failure visibility": stick/initrd's watchdog, mode 755, the
        # same bytes, and init-premount's ORDER: the watchdog's lines, then the stock ones.
        tmp, out, r = self.make("amd64", "--test")
        self.assertEqual(r.returncode, 0, r.stderr)
        extra = self.appended(tmp, out)
        listing = subprocess.run(["cpio", "-t", "-v", "--quiet"], input=extra, check=True,
                                 capture_output=True).stdout.decode().splitlines()
        modes = {ln.split()[-1]: ln.split()[0] for ln in listing}
        self.assertEqual(modes[WATCHDOG], "-rwxr-xr-x")
        self.assertEqual(modes["scripts/init-premount"], "drwxr-xr-x")
        body = {}
        for f in (WATCHDOG, "scripts/init-premount/ORDER"):
            body[f] = subprocess.run(["cpio", "-i", "--to-stdout", "--quiet", f], input=extra, check=True,
                                     capture_output=True).stdout.decode()
        with open(os.path.join(REPO, "stick", "initrd", WATCHDOG)) as f:
            self.assertEqual(body[WATCHDOG], f.read())
        self.assertEqual(body["scripts/init-premount/ORDER"],
                         f'/{WATCHDOG} "$@"\n[ -e /conf/param.conf ] && . /conf/param.conf\n'
                         + SLIM_INITRD["scripts/init-premount/ORDER"])

    def test_amd64_splash_watchdog_needs_plymouths_order_line(self):
        for order in ("", '/scripts/init-premount/plymouth "$@"\n' * 2):
            with self.subTest(order=order):
                tmp, out, r = self.make("amd64", initrd_over={"scripts/init-premount/ORDER": order})
                self.assertNotEqual(r.returncode, 0)
                self.assertIn("scripts/init-premount/ORDER doesn't run plymouth once", r.stderr)
                self.assertEqual(os.listdir(out), [])

    @unittest.skipUnless(os.uname().machine == "x86_64", "the amd64 initrd's busybox runs on x86_64 only")
    def test_amd64_splash_watchdog_needs_the_builtins(self):
        # After the switch to the real root the initrd's programs are gone, so a busybox sh
        # without a kill builtin would leave the watchdog nothing to kill with.
        bb = ('#!/bin/sh\n[ "$1" = sh ] && shift\n'
              'type() { case $1 in kill) echo "kill is /usr/bin/kill" ;; *) command type "$@" ;; esac; }\n'
              'eval "$2"\n')
        tmp, out, r = self.make("amd64", initrd_over={"usr/bin/busybox": bb})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("the initrd's busybox sh has no kill builtin (kill is /usr/bin/kill)", r.stderr)
        self.assertEqual(os.listdir(out), [])

    @unittest.skipUnless(shutil.which("busybox"), "needs busybox, whose ash is the initrd's shell")
    def test_toram_progress_on_the_splash(self):
        # docs/design/plymouth.md, "Run from RAM": with plymouth up, the system-upgrade mode, a
        # du of the copy each second as the bar (at most 99 until done) and a line "UPTIME KIB
        # TOTAL_KIB PERCENT" for each in /run/backotter-toram-progress, then 100 and the
        # boot-up mode again.  Without a daemon (a serial boot): no loop, no file, nothing
        # more on the console.  And in low-RAM mode the line casper's quiet would hide, on
        # the splash.
        tmp, out, r = self.make("amd64")
        self.assertEqual(r.returncode, 0, r.stderr)
        ours = subprocess.run(["cpio", "-i", "--to-stdout", "--quiet", "scripts/casper"],
                              input=self.appended(tmp, out), check=True, capture_output=True).stdout.decode()
        progress, calls = os.path.join(tmp, "progress"), os.path.join(tmp, "calls")
        self.assertEqual(ours.count(">>/run/backotter-toram-progress"), 2)
        ours = ours.replace("/run/backotter-toram-progress", progress)
        ours = ours.replace("/run/backotter-lowmem", os.path.join(tmp, "lowmem-mark"))
        base = "ubuntu-server-minimal"
        medium = os.path.join(tmp, "cdrom")
        for p, kib in ((f"casper/{base}.squashfs", 600), (f"casper/{base}.backotter.squashfs", 200),
                       ("casper/initrd", 64), (".disk/info", 1)):
            wr(os.path.join(medium, p), os.urandom(kib * 1024))
        # The copy takes about 2.5 s (cp waits before and after), so the loop runs 2 or 3
        # times; plymouth is a stand-in that logs its words, its --ping answered by $PING.
        stubs = ('fs_size() { echo 99999999; }\nlog_warning_msg() { echo "WARN $*"; }\n'
                 'mount() { :; }\numount() { :; }\n'
                 'cat() { case "$1" in /proc/cmdline) echo "$CMDLINE" ;; *) command cat "$@" ;; esac; }\n'
                 'awk() { case "$*" in *MemTotal*) echo "$TOTAL" ;; *meminfo*) echo 99999999 ;; '
                 '*) command awk "$@" ;; esac; }\n'
                 'cp() { sleep 1.2; if [ "$CPFAIL" = yes ]; then command cp "$2" "$4"; sleep 1.3; return 1; fi; '
                 'command cp "$@"; sleep 1.3; }\n'
                 'plymouth() { echo "$*" >>"$CALLS"; [ "$1" != --ping ] || [ "$PING" = yes ]; }\n'
                 'LIVE_MEDIA_PATH=casper\ncopy_live_to "$MEDIUM" ram\necho "rc=$?"\n')

        def run(ping, cmdline="toram", total=8388608, cpfail="no"):
            shutil.rmtree(medium + "_swap", ignore_errors=True)
            for f in (progress, calls):
                if os.path.exists(f):
                    os.remove(f)
            r = subprocess.run(["busybox", "sh", "-c", ours + stubs], capture_output=True, text=True,
                               env=dict(os.environ, MEDIUM=medium, PING=ping, CALLS=calls, CMDLINE=cmdline,
                                        TOTAL=str(total), CPFAIL=cpfail))
            log = pathlib.Path(calls).read_text().splitlines() if os.path.exists(calls) else []
            lines = pathlib.Path(progress).read_text().splitlines() if os.path.exists(progress) else None
            return r.stdout + r.stderr, log, lines
        got, log, lines = run("yes")
        self.assertIn("rc=0", got)
        self.assertEqual(log[:2], ["--ping", "change-mode --system-upgrade"], log)
        # The empty message clears two-step's "100% complete" before the boot-up mode,
        # where it would stay over the spinner (PL10 F2).
        self.assertEqual(log[-3:], ["system-update --progress=100", "display-message --text=",
                                    "change-mode --boot-up"], log)
        bar = log[2:-3]
        self.assertTrue(2 <= len(bar) <= 4, log)
        self.assertTrue(all(re.fullmatch(r"system-update --progress=\d+", c) for c in bar), log)
        rows = [ln.split() for ln in lines]
        self.assertTrue(all(len(w) == 4 for w in rows), lines)
        self.assertEqual([f"system-update --progress={w[3]}" for w in rows[:-1]], bar)
        pct = [int(w[3]) for w in rows]
        self.assertEqual(pct, sorted(pct), lines)
        self.assertEqual(pct[0], 0, lines)
        self.assertEqual(pct[-1], 100, lines)
        self.assertTrue(all(p <= 99 for p in pct[:-1]), lines)
        total = int(rows[0][2])
        self.assertTrue(800 <= total <= 820, lines)   # the two squashfs files and .disk, no 5%
        self.assertEqual(int(rows[-1][2]), total)
        self.assertTrue(abs(int(rows[-1][1]) - 800) <= 16, lines)
        self.assertEqual(sorted(os.listdir(os.path.join(medium + "_swap", "casper"))),
                         [f"{base}.backotter.squashfs", f"{base}.squashfs"])
        # A copy cp says failed (here only the smaller file made it): the bar and the last
        # line end on the real percent, never 100, and the boot-up mode comes back; casper
        # goes on as the stock function does.
        _, log, lines = run("yes", cpfail="yes")
        rows = [ln.split() for ln in lines]
        kib, tot, last = int(rows[-1][1]), int(rows[-1][2]), int(rows[-1][3])
        self.assertTrue(abs(kib - 200) <= 16, lines)
        self.assertEqual(last, kib * 100 // tot, lines)
        self.assertNotIn("100", [w[3] for w in rows], lines)
        self.assertEqual(log[-3:], [f"system-update --progress={last}", "display-message --text=",
                                    "change-mode --boot-up"], log)
        # No daemon: only the ping, no file, and the same console text.
        plain, log, lines = run("no")
        self.assertEqual(log, ["--ping"])
        self.assertIsNone(lines)
        self.assertEqual(plain, got)
        # Low-RAM mode: the warning on the splash too, no copy and no bar.
        got, log, lines = run("yes", "toram bko.lowmem=auto bko.restore", 2936013)
        self.assertIn("rc=1", got)
        self.assertEqual(log, ["--ping", "display-message --text=Low-RAM mode: 2867 MiB of RAM, under 3.0 GiB: "
                                         "running from the stick"])
        self.assertIsNone(lines)
        got, log, lines = run("yes", "toram bko.lowmem")
        self.assertEqual(log, ["--ping", "display-message --text=Low-RAM mode (bko.lowmem): running from the stick"])
        got, log, lines = run("no", "toram bko.lowmem")
        self.assertEqual(log, ["--ping"])

    def test_amd64_test_menu(self):
        grub = self.build("amd64", "--test")[1]
        self.check_menu(grub, "amd64", test=True)
        # boot-test.py's default patch: the field, in the image, made another path, its width kept.
        patches = BT.default_patches(self.img_path, self.tmp, BT.TORAM_PATH)
        self.assertTrue(patches)
        with open(self.img_path, "rb") as f:
            for off, new in patches:
                f.seek(off)
                self.assertEqual(f.read(64).decode().rstrip(), f'set default="{BT.TEST_DEFAULT}"')
                self.assertEqual(new, f'set default="{BT.TORAM_PATH}"'.ljust(64).encode())

    def test_arm64(self):
        img, grub, md5 = self.build("arm64", "--test")
        self.assertTrue(img.endswith("-arm64.img"), img)
        self.check_menu(grub, "arm64", test=True)
        self.assertNotIn("/themes/", md5)
        self.assertIn("console=tty0 console=ttyAMA0,115200n8 ---", grub)
        self.assertNotIn("ttyS0", grub)
        # Not amd64's stock firmware block (its bare grub_platform line and test); PIN_CFG's own
        # "pc" test is shared, and bko-fwsetup's "efi" test is the menu's own.
        self.assertNotIn("\ngrub_platform\n", grub)
        self.assertEqual(grub.count('if [ "$grub_platform" = "efi" ]'), 1)
        # The ISO 9660 tree again at partition 1's start, so casper mounts that, not the stick.
        self.assertIn("-partition_offset 16", self.layout)

    def test_arm64_on_another_host(self):
        # The layer's holt-api.json, from its chroot: its bko-holt isn't run
        # here, so an amd64 host (Chopin) makes the arm64 image (review of oq11).
        api = holt_api("arm64").replace('"dump_schemas":[1]', '"dump_schemas":[1,2]')
        img, grub, md5 = self.build("arm64", "--test", holt_runs=False, api_file=api)
        self.assertEqual(self.marker["dump_schemas"], [1, 2])
        self.check_menu(grub, "arm64", test=True)

    def test_a_layer_from_before_holt_api_json(self):
        # Its bko-holt runs here when it can, as before ...
        self.build("amd64")
        self.assertEqual(self.marker["dump_schemas"], [1])
        # ... and when it can't, the build stops at once and says what to do.
        _, _, r = self.make("arm64", holt_runs=False)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("has no ubuntu-server-minimal.backotter.holt-api.json and the layer's bko-holt can't run here", r.stderr)

    def test_a_layer_of_another_arch(self):
        _, _, r = self.make("arm64", holt_runs=False, api_file=holt_api("amd64"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("isn't an arm64 bko-holt's (want platform.arch aarch64)", r.stderr)


if __name__ == "__main__":
    unittest.main()
