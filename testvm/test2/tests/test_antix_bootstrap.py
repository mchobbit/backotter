"""antix-bootstrap.sh (testvm/realworld: antiX 26.1 on the Thinkpad, the
Lenovo A100, booted by legacy BIOS (CSM), from the rescue stick, laid out as
antiX's minstall does a custom root and swap layout on a BIOS machine) and
its SeaBIOS QEMU rehearsal: the arguments, and the installer's rules as the
script's own functions run them from its text: partman's parted mkpart
arguments and blkdiscard ranges, autoFill's swap options, mountPartitions'
mount options, makeFstab's /etc/fstab to the byte, copyLinux's sources,
setComputerName's 127.0.1.1 names, bootman's GRUB_CMDLINE_LINUX_DEFAULT and
its debconf disk name from udevadm's lines, setUserInfo's home mode and its
sed renames, setUserClockFormat's 12-hour edits.  The rehearsal: SeaBIOS
(no OVMF), its boots, what it stages (`backshot1 stage`'s scripts).  No
root, no disk: the script stops at its root check."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("antix-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "antix-bootstrap.sh"
QEMU = TESTVM / "realworld" / "antix-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()


def code(text):
    """TEXT without its comment lines."""
    return "".join(line for line in text.splitlines(keepends=True) if not line.lstrip().startswith("#"))


CODE, QCODE = code(TEXT), code(QTEXT)
ROOT = "6d1b0a3e-2c4f-4e5d-9a8b-7c6d5e4f3a2b"
SWAP = "0a9b8c7d-6e5f-4a3b-8c2d-1e0f9a8b7c6d"
MIB = 1 << 20


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)", TEXT, re.M)
    assert m, f"no {name}= in antix-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("SWAP_MIB", "SAFETY_MIB"))
FUNCTIONS = ["die", "root_mib", "mkpart_args", "blank_args", "swap_options", "mount_options", "fstab_text",
             "copy_sources", "hosts_entry", "grub_cmdline", "grub_default_params", "debconf_disk", "dir_mode",
             "clock_12h", "replace_in"]


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def accepted(self, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)

    def refused(self, want, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def test_good_command_lines(self):
        iso = "/mnt/bs1-backup/backshot1/antix/antiX-26.1_x64-full.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "thinkpad")
        self.accepted("BKOANXTEST", iso, "/mnt/bs1-backup/backshot1/keys", "anxtest")

    def test_bad_command_lines(self):
        iso, keys = "/x/a.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "thinkpad", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "thinkpad")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "Thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "a.iso", keys, "thinkpad")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "thinkpad")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "293381af0b7c48399abe015da8f67d41fd34372b73c4aafcf53747fbaed22371")
        self.assertIn('ISO_VERSION="antiX-26.1_x64-full Stephen Kapos 28 September 2026"', TEXT)
        self.assertEqual((pinned("SWAP_MIB"), pinned("SAFETY_MIB")), ("3072", "2"))
        self.assertEqual((pinned("ROOT_LABEL"), pinned("SWAP_LABEL")), ("rootantiX26", "swapantiX"))
        self.assertEqual((pinned("USERNAME"), pinned("LIVE_USER"), pinned("DOMAIN")), ("tester", "demo", "example.dom"))
        self.assertEqual(pinned("TL"), "/mnt/antiX")

    def test_the_installers_commands(self):
        for want in ('live parted -s "$DISK" mklabel msdos',
                     'live parted -s --align optimal "$DISK" "${a[@]}"',
                     'live parted -s "$DISK" set 1 boot on',
                     'live partx -u "$DISK"',
                     'live mkfs.ext4 -F "$ROOTP" -L "$ROOT_LABEL"',
                     'live tune2fs -c0 -C0 -i1m "$ROOTP"',
                     'live mkswap -q "$SWAPP" -L "$SWAP_LABEL"',
                     'live cp -av "${srcs[@]}" "$TL"',
                     'live sh -c "cd /root && /usr/sbin/live-to-installed $TL"',
                     "in_root dbus-uuidgen --ensure=/etc/machine-id",
                     'in_root update-locale "LANG=$LOCALE"',
                     "in_root passwd -l root",
                     'live grub-install --target=i386-pc --recheck --no-floppy --force --locales= "--boot-directory=$TL/boot" "$DISK"',
                     "in_root update-grub",
                     "grub-pc grub-pc/install_devices multiselect /dev/%s",
                     "in_root update-initramfs -u -t -k all"):
            self.assertIn(want, TEXT)
        # The BIOS loader alone: nothing of UEFI, and the rescue's own
        # firmware (the stick may boot by UEFI on the A100) doesn't matter.
        for never in ("efibootmgr", "x86_64-efi", "efivarfs", "wasn't booted by UEFI", "systemctl"):
            self.assertFalse(never in CODE, never)

    def test_runit_services(self):
        self.assertIn("in_root ln -s /etc/sv/avahi-daemon /etc/service/avahi-daemon", TEXT)
        self.assertIn("in_root test -x /etc/service/ssh/run", TEXT)
        self.assertIn("PermitRootLogin prohibit-password", TEXT)


class Layout(Base):
    def test_root_and_swap_on_the_a100(self):
        # The PM9C1a: 512110190592 bytes, 488386 whole MiB.
        self.assertEqual(self.out("root_mib 512110190592"), "485312\n")
        self.assertEqual(self.out("mkpart_args 512110190592"),
                         "mkpart primary 1MiB 485313MiB\nmkpart primary 485313MiB 488385MiB\n")

    def test_root_and_swap_on_the_rehearsal_disk(self):
        self.assertEqual(self.out(f"mkpart_args {40 << 30}"),
                         "mkpart primary 1MiB 37887MiB\nmkpart primary 37887MiB 40959MiB\n")

    def test_blank_ranges(self):
        size = 40 << 30
        self.assertEqual(self.out(f"blank_args {size} 512 512"), f"-fv -l {4 * MIB}\n-fv -o {size - 4 * MIB}\n")
        self.assertEqual(self.out(f"blank_args {size} 0 512"), f"-fvz -l {4 * MIB}\n-fvz -o {size - 4 * MIB}\n")
        odd = 10_000_000_000
        self.assertEqual(self.out(f"blank_args {odd} 4096 512"),
                         f"-fv -l {4 * MIB}\n-fv -o {(odd - 4 * MIB) // 4096 * 4096}\n")
        self.assertEqual(self.out(f"blank_args {odd} 0 4096"),
                         f"-fvz -l {4 * MIB}\n-fvz -o {(odd - 4 * MIB) // 4096 * 4096}\n")

    def test_swap_options(self):
        self.assertEqual(self.out("swap_options 512"), "discard=once\n")
        self.assertEqual(self.out("swap_options 0"), "defaults\n")

    def test_mount_options(self):
        self.assertEqual(self.out("mount_options noatime,lazytime"), "noatime,lazytime,noinit_itable,async,noiversion\n")
        self.assertEqual(self.out("mount_options defaults,relatime,ro"), "noinit_itable,async,noiversion,noatime,lazytime\n")

    def test_fstab(self):
        self.assertEqual(self.out(f"fstab_text {ROOT} {SWAP} discard=once"),
                         "# Pluggable devices are handled by uDev, they are not in fstab\n"
                         f"UUID={ROOT} / ext4 noatime,lazytime 1 1\n"
                         f"UUID={SWAP} swap swap discard=once 0 0\n")

    def test_copy_sources(self):
        # antiX 26.1's linuxfs top level (bin, lib, lib32, lib64 and sbin are
        # links into usr); lib32, srv and the API mounts aren't in copyLinux's list.
        with tempfile.TemporaryDirectory() as d:
            for n in ("boot", "dev", "etc", "home", "media", "mnt", "opt", "proc", "root", "run", "srv", "sys", "tmp", "usr", "var"):
                os.mkdir(os.path.join(d, n))
            for n in ("bin", "lib", "lib32", "lib64", "sbin"):
                os.symlink(f"usr/{n}", os.path.join(d, n))
            got = self.out(f"copy_sources {d}").split()
        self.assertEqual([p[len(d) + 1:] for p in got],
                         ["boot", "bin", "dev", "etc", "lib", "media", "mnt", "root", "sbin", "usr", "var", "lib64", "opt", "home"])


class Names(Base):
    def test_hosts_entry(self):
        self.assertEqual(self.out("hosts_entry thinkpad example.dom"), "thinkpad.example.dom thinkpad\n")
        self.assertEqual(self.out("hosts_entry thinkpad ''"), "thinkpad\n")

    def test_hosts_edits(self):
        # The live image's /etc/hosts has no 127.0.1.1 line: one is appended
        # (and its 127.0.0.1 antix1 line stays, as minstall leaves it).
        self.assertIn('sed -E -i "s/^127\\.0\\.1\\.1\\s+.*/127.0.1.1    $entry/" "$T/etc/hosts"', TEXT)
        self.assertIn("grep -qE '^127\\.0\\.1\\.1\\s' \"$T/etc/hosts\" || echo \"127.0.1.1    $entry\" >>\"$T/etc/hosts\"", TEXT)

    def test_dir_mode(self):
        with tempfile.TemporaryDirectory() as d:
            f = os.path.join(d, "adduser.conf")
            Path(f).write_text("# DIR_MODE=0750\nDSHELL=/bin/bash\n")
            self.assertEqual(self.out(f"dir_mode {f}"), "0700\n")
            Path(f).write_text('DIR_MODE="0750"\n')
            self.assertEqual(self.out(f"dir_mode {f}"), "0750\n")
            self.assertEqual(self.out(f"dir_mode {d}/none"), "0700\n")

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_renames(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "passwd")
            p.write_text("root:x:0:0:root:/root:/bin/bash\ndemo:x:1000:1000::/home/demo:/bin/bash\n")
            g = Path(d, "slimski.local.conf")
            g.write_text("autologin_enabled true\ndefault_user demo\n")
            self.out(f"replace_in demo tester {p}; replace_in demo tester {g}; replace_in demo tester {d}/none;"
                     f" replace_in autologin_enabled '#autologin_enabled' {g}; replace_in 'default_user ' '#default_user ' {g}")
            self.assertEqual(p.read_text(), "root:x:0:0:root:/root:/bin/bash\ntester:x:1000:1000::/home/tester:/bin/bash\n")
            self.assertEqual(g.read_text(), "#autologin_enabled true\n#default_user tester\n")

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_clock_12h(self):
        with tempfile.TemporaryDirectory() as d:
            for rel, text in ((".icewm/preferences", 'TimeFormat="%H:%M"\n'), (".fluxbox/init", "session.screen0.strftimeFormat: %k:%M\n"),
                              (".jwm/tray", "<Clock format=\"%H:%M\"/>\n")):
                Path(d, rel).parent.mkdir(parents=True, exist_ok=True)
                Path(d, rel).write_text(text)
            self.out(f"clock_12h {d}")
            self.assertEqual(Path(d, ".icewm/preferences").read_text(), 'TimeFormat="%l:%M"\n')
            self.assertEqual(Path(d, ".fluxbox/init").read_text(), "session.screen0.strftimeFormat: %l:%M\n")
            self.assertEqual(Path(d, ".jwm/tray").read_text(), "<Clock format=\"%l:%M\"/>\n")


class Grub(Base):
    def test_cmdline_default_live_boot(self):
        # non-live-cmdline's "quiet " (split on spaces: an empty one too) and
        # antiX's /etc/default/grub.
        self.assertEqual(self.out("grub_cmdline quiet '' quiet selinux=0"), "quiet selinux=0\n")

    def test_cmdline_drops(self):
        self.assertEqual(self.out("grub_cmdline quiet resume=UUID=x RESUME_offset=3 vga=ask toram=min toram=store "
                                  "BOOT_IMAGE=/antiX/vmlinuz splash quiet '' selinux=0 splash"),
                         "quiet splash selinux=0\n")

    def test_default_params(self):
        with tempfile.TemporaryDirectory() as d:
            f = os.path.join(d, "grub")
            Path(f).write_text('GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT="quiet selinux=0"\nGRUB_CMDLINE_LINUX=""\n')
            self.assertEqual(self.out(f"grub_default_params {f}"), "quiet\nselinux=0\n")

    def test_debconf_disk(self):
        lines = ("P: /devices/pci0000:00/0000:00:04.0/nvme/nvme0/nvme0n1\nN: nvme0n1\nS: disk/by-diskseq/1\n"
                 "S: disk/by-id/nvme-eui.0001\nS: disk/by-id/nvme-QEMU_NVMe_Ctrl_BKOANXTEST\n"
                 "S: disk/by-path/pci-0000:00:04.0-nvme-1\nE: DEVNAME=/dev/nvme0n1\n")
        self.assertEqual(self.out("debconf_disk", lines), "disk/by-id/nvme-eui.0001\n")
        self.assertEqual(self.out("debconf_disk", "S: disk/by-diskseq/1\nS: disk/by-path/pci-x\n"), "disk/by-path/pci-x\n")
        self.assertEqual(self.out("debconf_disk", "S: disk/by-diskseq/1\nS: disk/by-diskseq/2\n"), "disk/by-diskseq/1\n")
        self.assertEqual(self.out("debconf_disk", "S: disk/by-id/a\nS: disk/by-uuid/u\n"), "disk/by-uuid/u\n")
        self.assertEqual(self.out("debconf_disk", "E: X=1\n"), "")


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), s.name)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: antix-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/antix", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("antix-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-ANTIX-INSTALL-OK", QTEXT)
        self.assertIn("BKO-ANTIX-INSTALL-OK", TEXT)
        # The keys the bootstrap wants, and no disk passphrase (no LUKS).
        self.assertIn("for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do put", QTEXT)
        self.assertFalse("disk-passphrase" in QTEXT)

    def test_seabios(self):
        # Legacy BIOS: QEMU's SeaBIOS, no OVMF or variable store.
        for never in ("OVMF", "pflash", "vars.fd", "efibootmgr"):
            self.assertFalse(never in QCODE, never)
        self.assertIn("SERIAL=BKOANXTEST", QTEXT)
        self.assertIn('-device "nvme,drive=internal,serial=$SERIAL,bootindex=1"', QTEXT)
        self.assertIn('-device "usb-storage,bus=usb.0,drive=stick,bootindex=2"', QTEXT)
        self.assertIn('-device "usb-storage,bus=usb.0,drive=stick,bootindex=1"', QTEXT)
        self.assertIn("-m 8192", QTEXT)

    def test_seabios_keeps_the_nvme_bar_below_4g(self):
        # 8 GiB of RAM: SeaBIOS 1.17 would put the NVMe's 64-bit BAR above
        # 4 GiB, where its NVMe driver can't boot it, and the stick would win.
        self.assertIn("-fw_cfg name=opt/org.seabios/pci64,string=no", QCODE)
        self.assertIn('-chardev "file,id=seabios,path=$W/seabios-$1.log" -device isa-debugcon,iobase=0x402,chardev=seabios', QCODE)
        size = re.search(r"^TDEV=nvme0n1 SIZE=(\d+)G\b", QTEXT, re.M).group(1)
        self.assertEqual(int(re.search(r"^SIZE_SECTORS=(\d+)", QTEXT, re.M).group(1)), int(size) << 21)
        for boot in ("rescue", "antix", "rescue2"):
            self.assertRegex(QCODE, rf"check \"SeaBIOS had the NVMe disk as a boot disk[^\"]*\" bios_disk {boot}\n")

    def test_bios_disk(self):
        f = function("bios_disk", QTEXT)
        disk = "drive 0x000f5170: PCHS=0/0/0 translation=lba LCHS=1024/255/63 s=83886080\n"
        stick = "drive 0x000f5130: PCHS=0/0/0 translation=lba LCHS=619/64/63 s=2498560\n"
        with tempfile.TemporaryDirectory() as w:
            for name, log, want in (("listed", "Booting from Hard Disk...\n" + stick + disk, 0),
                                    ("unlisted", "Can not map memory bar over 4Gig\n" + stick, 1),
                                    ("longer", disk.replace("s=83886080", "s=838860800"), 1)):
                Path(w, f"seabios-{name}.log").write_text(log)
                r = subprocess.run([BASH, "-c", f"SIZE_SECTORS=83886080 W={w}\n{f}bios_disk {name}"])
                self.assertEqual(r.returncode, want, name)

    def test_disk_dir(self):
        self.assertIn("D=${DISK_DIR:-$W}", QTEXT)
        self.assertIn('INTERNAL=$(cd "$D" && pwd)/internal.qcow2', QTEXT)

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))

    def test_layout_checks_match_the_script(self):
        self.assertIn(f"SWAP_SECTORS={int(pinned('SWAP_MIB')) * 2048}", QTEXT)


class RehearsalBs1(unittest.TestCase):
    """The rehearsal's BackShot1 phase, as text: the fake mybig512, the
    scripts `backshot1 stage` puts on the drive, the three boots."""

    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M)
        self.assertTrue(ours)
        self.assertEqual(ours.group(1).split(), m.group(1).split(","))
        for x in ours.group(1).split():
            self.assertTrue((BS1 / f"bs1-{x}").is_file(), x)
        self.assertIn('"$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"', QTEXT)

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)

    def test_three_boots(self):
        boots = re.findall(r"^\s*vm (\S+) (rescue|antix)$", QTEXT, re.M)
        self.assertEqual(boots, [("rescue", "rescue"), ("antix", "antix"), ("rescue2", "rescue")])
        self.assertEqual(QTEXT.count("\n        adopt\n"), 1)


if __name__ == "__main__":
    unittest.main()
