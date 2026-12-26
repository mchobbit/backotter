"""xubuntu-bootstrap.sh (testvm/realworld: Xubuntu 26.04.1 on the A100,
the Lenovo A100, from the rescue stick, laid out as Xubuntu's installer,
ubuntu-desktop-bootstrap over subiquity and curtin, does "Erase disk" with
"Use LVM and encryption") and its QEMU rehearsal: the arguments, and the
installer's rules as the script's own functions run them from its text:
subiquity's scaled partition sizes and curtin's sfdisk script, the VG and LV
sizes, curtin's mkfs flags, its swap size, fstab and crypttab to the byte,
GRUB's carried-over command line and the /etc/default/grub rewrite, the
installer's /etc/hosts, keyboard, netplan and cloud-init files, the user's
groups, the kernels curtin reconfigures, the live kernel apt keeps as the
booted one, curtin's purge of the old kernel, the unattended-upgrades file, the
passphrase file's shape, the order of the steps.  The rehearsal's BackShot1
phase: what it stages (`backshot1 stage`'s scripts), and bs1-luks's family S
on the installer's own crypttab ("dm_crypt-0 UUID=UUID none luks") in a fake
root, against what the rehearsal then checks on the guest (want_crypttab,
want_record).  No root, no disk, no VM: the script stops at its root check.
Only that bs1-luks run needs bash 4 (it is skipped without one), and the
cloud-init files need PyYAML (skipped without it); the rest runs on bash
3.2."""

import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("xubuntu-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "xubuntu-bootstrap.sh"
QEMU = TESTVM / "realworld" / "xubuntu-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
# The script without its comment lines.
CODE = "".join(line for line in TEXT.splitlines(True) if not line.lstrip().startswith("#"))
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "dm_crypt-0"
KVER = "7.0.0-30-generic"
MIB = 1 << 20
GIB = 1 << 30

# curtin's distro.fstab_header.
FSTAB_HEADER = """# /etc/fstab: static file system information.
#
# Use 'blkid' to print the universally unique identifier for a
# device; this may be used with UUID= as a more robust way to name devices
# that works even if disks are added and removed. See fstab(5).
#
# <file system> <mount point>   <type>  <options>       <dump>  <pass>
"""

# The image's /etc/default/keyboard (minimal.squashfs), which subiquity's
# keyboard model writes again, byte for byte.
DEFAULT_KEYBOARD = """# KEYBOARD CONFIGURATION FILE

# Consult the keyboard(5) manual page.

XKBMODEL="pc105"
XKBLAYOUT="us"
XKBVARIANT=""
XKBOPTIONS=""

BACKSPACE="guess"
"""

# subiquity's HOSTS_CONTENT.
HOSTS = """127.0.0.1 localhost
127.0.1.1 a100

# The following lines are desirable for IPv6 capable hosts
::1     ip6-localhost ip6-loopback
fe00::0 ip6-localnet
ff00::0 ip6-mcastprefix
ff02::1 ip6-allnodes
ff02::2 ip6-allrouters
"""


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in xubuntu-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("MIB", "GUID_ESP", "LUKS_OVERHEAD_MIB", "LVM_OVERHEAD_MIB", "LVM_CHUNK_MIB", "SWAP_FILE"))
FUNCTIONS = ["die", "check_passphrase", "scale_part", "align_up", "align_down", "layout_bytes", "layout_sfdisk",
             "vg_bytes", "lv_bytes", "mkfs_args", "swap_bytes", "volume_spec", "fstab_text", "crypttab_text",
             "carryover_params", "grub_default_replace", "hosts_text", "keyboard_text", "netplan_text",
             "installer_groups", "linux_images", "bzimage_release", "booted_kernel_conf", "uu_conf_text",
             "cloudinit_py"]


# subiquity's sizes, in Python as subiquity computes them (its
# scale_partitions over the uefi, bootfs and rootfs factors).
def scale_py(available, priority, lo, hi):
    v = int((available / 11562) * priority)
    return max(lo, min(v, hi))


def align_up_py(n, a=MIB):
    return (n + a - 1) // a * a


def layout_py(disk):
    end = (disk - MIB) // MIB * MIB
    esp = align_up_py(scale_py(disk, 538, 538 * MIB, 1075 * MIB))
    s2 = MIB + esp
    boot = align_up_py(scale_py(end - s2, 1024, 1792 * MIB, 2048 * MIB))
    s3 = s2 + boot
    return [MIB, esp, s2, boot, s3, end - s3]


def swap_py(mem, avail):
    """curtin's suggested_swapsize."""
    maxsize = min(avail // 4, 8 * GIB)
    for top, size in ((GIB, mem * 2), (2 * GIB, 2 * GIB), (4 * GIB, mem), (16 * GIB, 4 * GIB), (64 * GIB, mem // 2)):
        if mem <= top:
            size = min(size, maxsize)
            if size < mem / 2 and size < 4 * GIB:
                return 0
            return size
    return maxsize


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
        iso = "/mnt/bs1-backup/backshot1/xubuntu/xubuntu-26.04.1-desktop-amd64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOXUBTEST", iso, "/mnt/bs1-backup/backshot1/keys", "xubtest")

    def test_bad_command_lines(self):
        iso, keys = "/x/x.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "x.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "0cd5160f72ae6b7a26be7a29248b60cbd579b9e6aa8fbd274e95264da0ade43d")
        self.assertIn('ISO_INFO=\'Xubuntu 26.04.1 LTS "Resolute Raccoon" - Release amd64 (20260826.1)\'', TEXT)
        self.assertEqual((pinned("DM_NAME"), pinned("VG"), pinned("LV")), ("dm_crypt-0", "ubuntu-vg", "ubuntu-lv"))
        self.assertEqual(pinned("GUID_ESP"), "C12A7328-F81F-11D2-BA4B-00A0C93EC93B")
        self.assertEqual((pinned("LUKS_OVERHEAD_MIB"), pinned("LVM_OVERHEAD_MIB"), pinned("LVM_CHUNK_MIB")), ("16", "1", "4"))
        self.assertEqual(pinned("SIZING"), "all")
        self.assertEqual(pinned("SWAP_FILE"), "/swap.img")
        self.assertEqual(pinned("EFI_ID"), "ubuntu")
        self.assertEqual(pinned("W"), "/run/bko-xubuntu")
        self.assertEqual((pinned("TZONE"), pinned("LOCALE"), pinned("KEYMAP"), pinned("USERNAME")),
                         ("Europe/Paris", "en_US.UTF-8", "us", "tester"))
        self.assertEqual(pinned("UU_POLICY"), "security")

    def test_stacked_layers(self):
        # The live root is all three layers; the source (install-sources.yaml's
        # default) the first two.
        for sq in ("minimal.squashfs", "minimal.standard.squashfs", "minimal.standard.live.squashfs"):
            self.assertIn(sq, TEXT)
        self.assertFalse("filesystem.squashfs" in CODE, "Xubuntu's casper has no filesystem.squashfs")
        self.assertIn('lowerdir=$W/livelayer:$W/standard:$W/minimal,', TEXT)
        self.assertIn('-o "lowerdir=$W/standard:$W/minimal" "$L/source"', TEXT)
        self.assertIn("rsync -aXHAS --one-file-system", TEXT)

    def test_curtin_commands(self):
        self.assertIn('live cryptsetup --batch-mode luksFormat --key-file=- "$ROOTP" <"$KEY"', TEXT)
        self.assertIn('live cryptsetup open --type luks "$ROOTP" "$DM_NAME" --key-file=- <"$KEY"', TEXT)
        self.assertIn('live vgcreate --force --zero=y --yes "$VG" "/dev/mapper/$DM_NAME"', TEXT)
        self.assertIn('live lvcreate "$VG" --name "$LV" --zero=y --wipesignatures=y --yes --size "${LV_BYTES}B"', TEXT)
        self.assertIn("in_root /usr/lib/grub/grub-multi-install\n", TEXT)
        self.assertIn("in_root dpkg-reconfigure grub-efi-amd64\n", TEXT)
        self.assertIn("--quiet --assume-yes --option=Dpkg::options::=--force-unsafe-io --option=Dpkg::Options::=--force-confold", TEXT)
        self.assertNotIn("grub-install", CODE)
        # luksFormat with nothing of the script's own: the live cryptsetup's defaults.
        line = next(x for x in CODE.splitlines() if "luksFormat" in x)
        for opt in ("--type", "--cipher", "--key-size", "--hash", "--pbkdf", "--use-random"):
            self.assertNotIn(opt, line)
        # The passphrase only ever on cryptsetup's stdin.
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_update_initramfs_diverted_then_restored(self):
        self.assertIn('dpkg-divert --add --rename --divert "$UPD.curtin-disabled" "$UPD"', TEXT)
        self.assertIn("printf '#!/bin/true\\n# diverted by curtin' >\"$T$UPD\"", TEXT)
        self.assertIn('in_root dpkg-divert --rename --remove "$UPD"', TEXT)
        self.assertIn('dpkg-reconfigure --frontend=noninteractive "$k"', TEXT)
        self.assertNotIn("in_root dracut", CODE, "dracut runs from the kernel's postinst, as with curtin")

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: BackShot1's unlock comes later.
        for word in ("keyscript=", "unlock-key", "keyfile-timeout", "disk-passphrase:LABEL"):
            self.assertFalse(word in CODE, word)

    def test_apt_get_install_takes_yes(self):
        for line in CODE.splitlines():
            if re.search(r"apt-get\b.*\binstall\b", line):
                self.assertTrue("--assume-yes" in line or " -y" in line or "APT_OPTS" in line, line)

    def test_cloud_init_keeps_the_host_key(self):
        self.assertIn("ssh_deletekeys: false", TEXT)
        self.assertIn("etc/cloud/cloud.cfg.d/90-backshot1.cfg", TEXT)


class Sequence(unittest.TestCase):
    """curtin's and subiquity's steps, in the script's order."""

    MARKS = ['layout_sfdisk "$LSS" "$DISK_BYTES" | live sfdisk', 'live mkfs.vfat', 'luksFormat --key-file=-',
             'live vgcreate', 'live lvcreate', 'rsync -aXHAS', 'live systemd-id128 new', 'netplan_text "$eth"',
             'curtin-preserve-sources.cfg"\n', 'in_root apt-get update >/dev/null\n', 'in_root setupcon --save-only',
             'in_root ubuntu-drivers list-oem', "# diverted by curtin'", 'apt_install "${need[@]}"',
             'apt_install linux-generic', 'setup_swap "$TL$SWAP_FILE"', 'fstab_text "$ROOT_SPEC"', 'crypttab_text "$DM_NAME"',
             'dpkg-divert --rename --remove', 'dpkg-reconfigure --frontend=noninteractive "$k"',
             'grub_default_replace "$T/etc/default/grub"', 'in_root dpkg-reconfigure grub-efi-amd64',
             'in_root /usr/lib/grub/grub-multi-install', '"$T/var/log/installer/media-info"', 'in_root useradd',
             'chpasswd --encrypted', 'check-language-support', 'cloudinit_py >', 'in_root unattended-upgrades -v',
             'rm -f "$T/etc/apt/sources.list.d/original.list"', 'rm -f "$T/etc/apt/sources.list.d/cdrom.sources"',
             'step "late commands', 'openssh-server avahi-daemon', 'grep -rlaF -f "$KEY"', 'echo BKO-XUBUNTU-INSTALL-OK']

    def test_order(self):
        at = [CODE.index(m) for m in self.MARKS]
        self.assertEqual(at, sorted(at), [m for m, a, b in zip(self.MARKS, at, sorted(at)) if a != b])


class Layout(Base):
    DISKS = (40 * GIB, 25 * GIB, 256060514304, 512110190592, 1000204886016, 2000398934016)

    def test_scale_matches_python(self):
        for a in (10 * GIB, 16 * GIB, 17179869184 + 12345, 20 * GIB, 22 * GIB, 23 * GIB, 100 * GIB):
            self.assertEqual(int(self.out(f"scale_part efi {a}")), scale_py(a, 538, 538 * MIB, 1075 * MIB), a)
            self.assertEqual(int(self.out(f"scale_part bootfs {a}")), scale_py(a, 1024, 1792 * MIB, 2048 * MIB), a)

    def test_layout_matches_python(self):
        for d in self.DISKS:
            self.assertEqual([int(x) for x in self.out(f"layout_bytes {d}").split()], layout_py(d), d)

    def test_big_disks_take_the_maxima(self):
        for d in self.DISKS:
            l = layout_py(d)
            self.assertEqual(l[:4], [MIB, 1075 * MIB, 1076 * MIB, 2048 * MIB])
            self.assertEqual(l[4] + l[5], (d - MIB) // MIB * MIB)

    def test_small_disk_refused(self):
        rc, _, err = self.sh(f"layout_bytes {5 * GIB}")
        self.assertEqual(rc, 1)
        self.assertIn("leaves p3 only", err)

    def test_sfdisk_512(self):
        d = 40 * GIB
        l = layout_py(d)
        self.assertEqual(self.out(f"layout_sfdisk 512 {d}").split("\n"), [
            "label: gpt", "",
            f"1:  start=2048 size={1075 * 2048} type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            f"2:  start={1076 * 2048} size={2048 * 2048}",
            f"3:  start={3124 * 2048} size={l[5] // 512}"])
        # The rehearsal's partition check is this layout.
        self.assertIn(f'"2048 {1075 * 2048}"', QTEXT)
        self.assertIn(f"p2/size)\" = {2048 * 2048}", QTEXT)

    def test_sfdisk_4096(self):
        d = 512110190592
        out = self.out(f"layout_sfdisk 4096 {d}").split("\n")
        self.assertEqual(out[:3], ["label: gpt", "first-lba: 256", ""])
        self.assertEqual(out[3], f"1:  start=256 size={1075 * 256} type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B")
        self.assertEqual(out[4], f"2:  start={1076 * 256} size={2048 * 256}")

    def test_vg_and_lv(self):
        p3 = layout_py(40 * GIB)[5]
        vg = int(self.out(f"vg_bytes {p3}"))
        self.assertEqual(vg, (p3 - 17 * MIB) // (4 * MIB) * (4 * MIB))
        self.assertEqual(int(self.out(f"lv_bytes all {vg}")), vg)
        for v, want in ((8 * GIB, 8 * GIB), (15 * GIB, 10 * GIB), (100 * GIB + 4 * MIB, 50 * GIB + 2 * MIB - 2 * MIB),
                        (150 * GIB + 12 * MIB, 75 * GIB + 4 * MIB), (300 * GIB, 100 * GIB)):
            self.assertEqual(int(self.out(f"lv_bytes scaled {v}")), want, v)
        rc, _, err = self.sh(f"lv_bytes most {vg}")
        self.assertEqual(rc, 1)

    def test_mkfs_args(self):
        self.assertEqual(self.out("mkfs_args ext4 512"), "-F\n")
        self.assertEqual(self.out("mkfs_args ext4 4096"), "-F -b 4096\n")
        self.assertEqual(self.out("mkfs_args fat32 512"), "-I -F 32\n")
        self.assertEqual(self.out("mkfs_args fat32 4096"), "-I -F 32 -S 4096 -s 1\n")


class Swap(Base):
    def test_matches_curtin(self):
        for mem in (512 * MIB, GIB, 1536 * MIB, 3 * GIB, 7900 * MIB, 8 * GIB, 16 * GIB, 24 * GIB, 32 * GIB, 64 * GIB, 128 * GIB):
            for avail in (8 * GIB, 30 * GIB, 200 * GIB):
                self.assertEqual(int(self.out(f"swap_bytes {mem} {avail}")), swap_py(mem, avail), (mem, avail))

    def test_the_a100s_ram(self):
        # 8 GiB of RAM (MemTotal a little less) and a big /: 4 GiB, as the
        # rehearsal checks.
        self.assertEqual(int(self.out(f"swap_bytes {7800 * MIB} {35 * GIB}")), 4 * GIB)
        self.assertIn('test "$(stat -c %s /swap.img)" = 4294967296', QTEXT)

    def test_none(self):
        self.assertEqual(self.out(f"swap_bytes {32 * GIB} {8 * GIB}"), "0\n")


class Tabs(Base):
    ROOT = "/dev/disk/by-id/dm-uuid-LVM-AbCdEf0123456789AbCdEf0123456789GhIjKl0123456789GhIjKl0123456789"
    BOOT = "/dev/disk/by-uuid/11111111-2222-4333-8444-555555555555"
    ESP = "/dev/disk/by-uuid/ABCD-1234"

    def test_volume_spec(self):
        links = f"/dev/disk/by-id/dm-name-ubuntu--vg-ubuntu--lv {self.ROOT} /dev/ubuntu-vg/ubuntu-lv /dev/disk/by-uuid/x"
        self.assertEqual(self.out(f"volume_spec lvm {links}"), self.ROOT + "\n")
        links = f"/dev/disk/by-id/nvme-x-part2 /dev/disk/by-partuuid/p {self.BOOT} /dev/disk/by-path/q"
        self.assertEqual(self.out(f"volume_spec part {links}"), self.BOOT + "\n")
        rc, out, _ = self.sh("volume_spec lvm /dev/disk/by-uuid/x")
        self.assertEqual((rc, out), (1, ""))

    def test_fstab(self):
        out = self.out(f'fstab_text {self.ROOT} /dev/ubuntu-vg/ubuntu-lv {self.BOOT} /dev/nvme0n1p2 {self.ESP} /dev/nvme0n1p1 4096')
        self.assertEqual(out, FSTAB_HEADER +
                         "# / was on /dev/ubuntu-vg/ubuntu-lv during curtin installation\n"
                         f"{self.ROOT} / ext4 defaults 0 1\n"
                         "# /boot was on /dev/nvme0n1p2 during curtin installation\n"
                         f"{self.BOOT} /boot ext4 defaults 0 1\n"
                         "# /boot/efi was on /dev/nvme0n1p1 during curtin installation\n"
                         f"{self.ESP} /boot/efi vfat defaults 0 1\n"
                         "/swap.img\tnone\tswap\tsw\t0\t0\n")

    def test_fstab_no_swap(self):
        out = self.out(f'fstab_text {self.ROOT} /dev/ubuntu-vg/ubuntu-lv {self.BOOT} /dev/sda2 {self.ESP} /dev/sda1 0')
        self.assertNotIn("swap", out)
        self.assertTrue(out.endswith(f"{self.ESP} /boot/efi vfat defaults 0 1\n"))

    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID}"), f"{MAP} UUID={UUID} none luks\n")


class Grub(Base):
    def test_carryover(self):
        for cmdline, want in (
                ("BOOT_IMAGE=/casper/vmlinuz --- quiet splash", "quiet splash"),
                ("BOOT_IMAGE=/casper/vmlinuz nomodeset --- quiet splash", "quiet splash"),
                ("BOOT_IMAGE=/casper/vmlinuz console=ttyS0,115200 --- quiet splash", "console=ttyS0,115200 quiet splash"),
                ("BOOT_IMAGE=/casper/vmlinuz console=tty0 --- console=tty0 quiet", "console=tty0 quiet"),
                ("BOOT_IMAGE=/casper/vmlinuz -- quiet BOOTIF=01-aa initrd=/x", "quiet"),
                ("BOOT_IMAGE=/casper/vmlinuz quiet splash", ""),
                ("BOOT_IMAGE=/casper/vmlinuz --- a --- b", "a --- b")):
            self.assertEqual(self.out(f'carryover_params "{cmdline}"'), want + "\n", cmdline)

    def test_iso_grub_cfg_line(self):
        # What the script reads off the ISO's grub.cfg ("linux  /casper/vmlinuz
        # --- quiet splash", the first linux line) gives the image's own value.
        r = subprocess.run([BASH, "-c", function("carryover_params") +
                            'carryover_params "BOOT_IMAGE=$(awk \'$1 == "linux" { $1 = ""; sub(/^ +/, ""); print; exit }\')"'],
                           input='menuentry "Try or Install Xubuntu" {\n    set gfxpayload=keep\n    linux  /casper/vmlinuz  --- quiet splash\n'
                                 '    initrd /casper/initrd\n}\nmenuentry "Xubuntu (safe graphics)" {\n    linux  /casper/vmlinuz nomodeset  --- quiet splash\n',
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, "quiet splash\n", r.stderr)
        self.assertIn('"$W/iso/boot/grub/grub.cfg"', TEXT)

    def test_replace(self):
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write('GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\nGRUB_CMDLINE_LINUX=""\n')
        self.addCleanup(os.unlink, f.name)
        self.assertEqual(self.out(f'grub_default_replace {f.name} "quiet splash"'),
                         'GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\nGRUB_CMDLINE_LINUX=""\n')
        self.assertEqual(self.out(f'grub_default_replace {f.name} "console=ttyS0 quiet"'),
                         'GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=hidden\nGRUB_CMDLINE_LINUX_DEFAULT="console=ttyS0 quiet"\nGRUB_CMDLINE_LINUX=""\n')

    def test_replace_first_only_and_append(self):
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write('#GRUB_CMDLINE_LINUX_DEFAULT="a"\nGRUB_CMDLINE_LINUX_DEFAULT="b"\n')
        self.addCleanup(os.unlink, f.name)
        self.assertEqual(self.out(f'grub_default_replace {f.name} "q"'),
                         '#GRUB_CMDLINE_LINUX_DEFAULT="q"\nGRUB_CMDLINE_LINUX_DEFAULT="b"\n')
        Path(f.name).write_text("GRUB_DEFAULT=0\n")
        self.assertEqual(self.out(f'grub_default_replace {f.name} "q"'), 'GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT="q"\n')


class Files(Base):
    def test_hosts(self):
        self.assertEqual(self.out("hosts_text a100"), HOSTS)

    def test_keyboard(self):
        self.assertEqual(self.out('keyboard_text us "" ""'), DEFAULT_KEYBOARD)

    def test_netplan(self):
        head = "# This is the network config written by 'subiquity'\nnetwork:\n"
        self.assertEqual(self.out("netplan_text yes no"), head + "  ethernets: {}\n  version: 2\n")
        self.assertEqual(self.out("netplan_text yes yes"), head + "  ethernets: {}\n  version: 2\n  wifis: {}\n")
        self.assertEqual(self.out("netplan_text no no"), head + "  version: 2\n")

    def test_groups(self):
        have = "root\ndaemon\nadm\ncdrom\nsudo\ndip\nplugdev\nusers\nlpadmin\nlxd\nnogroup\n"
        self.assertEqual(self.out("installer_groups", have), "adm,cdrom,dip,lpadmin,lxd,plugdev,sudo,users\n")
        self.assertEqual(self.out("installer_groups", have + "sambashare\n"), "adm,cdrom,dip,lpadmin,lxd,plugdev,sambashare,sudo,users\n")

    def test_linux_images(self):
        q = (f"linux-image-{KVER}/ii /linux-image, linux-image-{KVER}-x\n"
             "linux-image-6.9.0-1-generic/rc /linux-image\n"
             "linux-generic/ii /\n"
             "linux-headers-generic/ii /linux-headers\n"
             "linux-image-7.0.0-31-generic/ii /fuse-module, linux-image\n")
        self.assertEqual(self.out("linux_images", q), f"linux-image-{KVER}\nlinux-image-7.0.0-31-generic\n")

    def bzimage(self, release):
        """A file with an x86 boot setup header whose kernel_version string
        (at its pointer + 0x200) is RELEASE's uname -v-style line."""
        img = bytearray(0x400)
        img[0x202:0x206] = b"HdrS"
        img[0x20E:0x210] = (0x380 - 0x200).to_bytes(2, "little")
        line = f"{release} (buildd@lcy02-amd64-048) #30-Ubuntu SMP PREEMPT_DYNAMIC".encode() + b"\0junk"
        img[0x380:0x380 + len(line)] = line
        d = Path(tempfile.mkdtemp(prefix="xub-bz-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "vmlinuz").write_bytes(bytes(img))
        return d / "vmlinuz"

    def test_bzimage_release(self):
        self.assertEqual(self.out(f"bzimage_release '{self.bzimage(KVER)}'"), f"{KVER}\n")
        self.assertEqual(self.out(f"bzimage_release '{self.bzimage('7.2.12+deb13-amd64')}'"), "7.2.12+deb13-amd64\n")
        d = Path(tempfile.mkdtemp(prefix="xub-bz-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "not").write_bytes(b"\0" * 0x400)
        self.assertNotEqual(self.sh(f"bzimage_release '{d / 'not'}'")[0], 0)

    def test_booted_kernel_conf(self):
        # libapt's kernel protection regex for the booted kernel, as apt-get
        # -o Debug::pkgAutoRemove=1 prints it in the target (26.04's
        # APT::VersionedKernelPackages), one NeverAutoRemove entry a pattern.
        pats = ["linux-.*", "kfreebsd-.*", "gnumach-.*", ".*-modules", ".*-kernel"]
        out = self.out("booted_kernel_conf " + " ".join(f"'{x}'" for x in [KVER] + pats))
        self.assertEqual(out, "APT::NeverAutoRemove {\n"
                              '  "^linux-.*-7\\.0\\.0-30-generic$";\n'
                              '  "^kfreebsd-.*-7\\.0\\.0-30-generic$";\n'
                              '  "^gnumach-.*-7\\.0\\.0-30-generic$";\n'
                              '  "^.*-modules-7\\.0\\.0-30-generic$";\n'
                              '  "^.*-kernel-7\\.0\\.0-30-generic$";\n'
                              "};\n")
        regexes = re.findall(r'"(.*)";', out)
        for name in (f"linux-image-unsigned-{KVER}", f"linux-modules-{KVER}", f"linux-main-modules-zfs-{KVER}",
                     f"linux-headers-{KVER}", f"linux-tools-{KVER}"):
            self.assertTrue(any(re.match(x, name) for x in regexes), name)
        for name in ("linux-image-7.0.0-48-generic", "linux-image-7.0.0-300-generic", "linux-image-7x0x0-30-generic"):
            self.assertFalse(any(re.match(x, name) for x in regexes), name)
        self.assertIn('"^linux-.*-7\\.2\\.12\\+deb13-amd64$";', self.out("booted_kernel_conf 7.2.12+deb13-amd64 'linux-.*'"))

    def test_unattended_upgrades(self):
        out = self.out("uu_conf_text security")
        self.assertIn('Unattended-Upgrade::OnlyOnACPower "false";\n', out)
        self.assertIn('Unattended-Upgrade::MinimalSteps "false";\n', out)
        self.assertIn("# A copy of the current default unattended-upgrades config to grab\n# security.\n", out)
        self.assertTrue(out.endswith('Unattended-Upgrade::Allowed-Origins {\n'
                                     '        "${distro_id}:${distro_codename}";\n'
                                     '        "${distro_id}:${distro_codename}-security";\n'
                                     '        "${distro_id}ESMApps:${distro_codename}-apps-security";\n'
                                     '        "${distro_id}ESM:${distro_codename}-infra-security";\n};\n'))
        self.assertNotIn("-updates", out)
        self.assertIn('"${distro_id}:${distro_codename}-updates";', self.out("uu_conf_text all"))


def has_yaml():
    r = subprocess.run(["python3", "-I", "-c", "import yaml"], capture_output=True)
    return r.returncode == 0


@unittest.skipUnless(has_yaml(), "the cloud-init files need PyYAML")
class CloudInit(Base):
    def test_files(self):
        out = Path(tempfile.mkdtemp(prefix="xub-ci-"))
        self.addCleanup(shutil.rmtree, out, True)
        prog = out / "ci.py"
        prog.write_text(self.out("cloudinit_py"))
        extra = '["/etc/cloud/cloud.cfg.d/00-subiquity-disable-cloudinit-networking.cfg", "/etc/netplan/00-installer-config.yaml"]'
        r = subprocess.run(["python3", "-I", str(prog), "tester", "en_US.UTF-8", "Europe/Paris", "a100", str(out), extra],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        import yaml  # noqa: PLC0415 (only with PyYAML)
        c = out / "etc/cloud"

        def mode(p):
            return stat.S_IMODE(p.stat().st_mode)

        self.assertEqual((c / "cloud.cfg.d/20-disable-cc-dpkg-grub.cfg").read_text(), "grub_dpkg:\n  enabled: false\n")
        self.assertEqual(mode(c / "cloud.cfg.d/20-disable-cc-dpkg-grub.cfg"), 0o644)
        self.assertEqual((c / "ds-identify.cfg").read_text(), "policy: enabled\n")
        ds = yaml.safe_load((c / "cloud.cfg.d/99-installer.cfg").read_text())
        self.assertEqual(mode(c / "cloud.cfg.d/99-installer.cfg"), 0o600)
        self.assertEqual(ds["datasource_list"], ["None"])
        ud = ds["datasource"]["None"]["userdata_raw"]
        self.assertTrue(ud.startswith("#cloud-config\n"))
        cfg = yaml.safe_load(ud)
        self.assertEqual(cfg["users"], [{"name": "tester", "lock_passwd": False}])
        self.assertEqual((cfg["locale"], cfg["timezone"], cfg["preserve_hostname"], cfg["resize_rootfs"]),
                         ("en_US.UTF-8", "Europe/Paris", True, False))
        self.assertEqual(cfg["growpart"], {"mode": "off"})
        self.assertEqual(cfg["write_files"][0]["path"], "/etc/cloud/cloud-init.disabled")
        self.assertTrue(cfg["write_files"][0]["defer"])
        self.assertRegex(ds["datasource"]["None"]["metadata"]["instance-id"], r"^[0-9a-f-]{36}$")
        self.assertEqual((out / "etc/hostname").read_text(), "a100\n")
        clean = (c / "clean.d/99-installer").read_text()
        self.assertEqual(mode(c / "clean.d/99-installer"), 0o755)
        self.assertTrue(clean.startswith("#!/usr/bin/env python3\n# Remove live-installer config artifacts when running: sudo cloud-init clean\n"))
        listed = json.loads(re.search(r"for cfg_file in (\[.*\]):", clean).group(1))
        self.assertEqual(listed, sorted(["/etc/cloud/cloud.cfg.d/20-disable-cc-dpkg-grub.cfg", "/etc/cloud/cloud.cfg.d/99-installer.cfg",
                                         "/etc/cloud/ds-identify.cfg", "/etc/cloud/cloud.cfg.d/00-subiquity-disable-cloudinit-networking.cfg",
                                         "/etc/netplan/00-installer-config.yaml", "/etc/cloud/cloud-init.disabled"]))
        self.assertFalse((out / "etc/hosts").exists(), "hosts_text writes /etc/hosts")


class InstallerSteps(unittest.TestCase):
    """subiquity's steps around curthooks, as the script replays them."""

    def test_language_packs_keep_the_country(self):
        # subiquity's locale model: selected_language.split(".")[0], so
        # en_US, not en (every English country's packages).
        line = next(x for x in CODE.splitlines() if "check-language-support" in x)
        self.assertIn('check-language-support -l "${LOCALE%%.*}"', line)
        r = subprocess.run([BASH, "-c", 'LOCALE=en_US.UTF-8; echo "${LOCALE%%.*}"'], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, "en_US\n")

    def test_curtin_preserve_sources(self):
        # curtin's apply_preserve_sources_list: config.dump_config of
        # {"apt": {"preserve_sources_list": True}}, mode 644.
        self.assertIn("printf 'apt:\\n  preserve_sources_list: true\\n' >\"$T/etc/cloud/cloud.cfg.d/curtin-preserve-sources.cfg\"", TEXT)
        self.assertIn('chmod 644 "$T/etc/cloud/cloud.cfg.d/curtin-preserve-sources.cfg"', TEXT)
        try:
            import yaml  # noqa: PLC0415 (only with PyYAML)
        except ImportError:
            return
        self.assertEqual(yaml.dump({"apt": {"preserve_sources_list": True}}, default_flow_style=False, indent=2),
                         "apt:\n  preserve_sources_list: true\n")

    def test_setupcon_and_oem(self):
        self.assertIn('in_root setupcon --save-only || die', CODE)
        self.assertIn("oem=$(in_root ubuntu-drivers list-oem) || die", CODE)
        self.assertIn('[[ -z $oem ]] || die "this machine takes OEM metapackages', CODE)

    def test_kernel_purge_as_curtin(self):
        # curtin's distro.purge_packages: run_apt_command("autopurge",
        # assume_downloaded=True): eatmydata when the target has it,
        # run_apt_command's default options, no apt-get update; its output
        # in the log (apt's resolver installs linux-image-unsigned-<old>).
        self.assertIn('if in_root sh -c \'command -v eatmydata\' >/dev/null; then emd=(eatmydata); fi', CODE)
        self.assertIn('    in_root "${emd[@]}" apt-get "${APT_OPTS[@]}" autopurge $before\n', CODE)
        for line in CODE.splitlines():
            if "autopurge" in line:
                self.assertNotIn("/dev/null", line)
        self.assertNotIn(" purge ", CODE)
        self.assertIn("APT_OPTS=(--quiet --assume-yes --option=Dpkg::options::=--force-unsafe-io "
                      "--option=Dpkg::Options::=--force-confold)", CODE)
        # ensure_one_kernel's before/after: purge only when the install brought a kernel.
        i = CODE.index("before=$(kernels)")
        self.assertLess(i, CODE.index("apt_install linux-generic"))
        self.assertLess(CODE.index("apt_install linux-generic"), CODE.index("after=$(kernels)"))

    def test_chroot_dev_as_curtin(self):
        # ChrootableTarget: mount --bind /dev (not recursive: no /dev/pts).
        self.assertIn('mount --bind /dev "$T/dev"\n', CODE)
        self.assertNotIn('--rbind /dev "$T/dev"', CODE)

    def test_apt_sees_the_live_kernel(self):
        # The installer's apt and unattended-upgrades run under the live
        # kernel (casper/vmlinuz), which they keep as the booted one.
        self.assertIn('LIVE_KREL=$(bzimage_release "$C/vmlinuz") || die', CODE)
        self.assertRegex(CODE, r"(?m)^APT_LIVE_KERNEL=/run/\S+\.conf$")
        self.assertIn('DEBIAN_FRONTEND=noninteractive APT_CONFIG="$APT_LIVE_KERNEL" "$@"; }', CODE)
        self.assertIn('booted_kernel_conf "$LIVE_KREL" "${kpats[@]}" >"$T$APT_LIVE_KERNEL"', CODE)
        self.assertIn("apt-config dump --format '%v%n' APT::VersionedKernelPackages", CODE)
        # Written before any in_root, and in the target's /run (a tmpfs).
        self.assertLess(CODE.index('mount -t tmpfs tmpfs "$T/run"'), CODE.index(': >"$T$APT_LIVE_KERNEL"'))
        self.assertLess(CODE.index(': >"$T$APT_LIVE_KERNEL"'), CODE.index("in_root "))
        self.assertLess(CODE.index('>"$T$APT_LIVE_KERNEL"\n'), CODE.index("in_root apt-get update"))

    def guard(self, all_vgs, pvs_map):
        """The 'another disk has a VG' guard from the script's text, with
        lsblk, pvs and vgs stubbed on PATH (xargs runs pvs as a program):
        pvs exits 5 for any name not a PV, as lvm does."""
        m = re.search(r"^on_disk_vgs\(\) .*?^fi\n", TEXT, re.M | re.S)
        self.assertTrue(m)
        bin_dir = Path(tempfile.mkdtemp(prefix="xub-vg-"))
        self.addCleanup(shutil.rmtree, bin_dir, True)
        cases = "".join(f"        {k}) echo '  {v}' ;;\n" for k, v in pvs_map.items())
        stubs = {
            "lsblk": "#!/bin/sh\nprintf '%s\\n' /dev/nvme0n1 /dev/nvme0n1p1 /dev/nvme0n1p2 /dev/nvme0n1p3 /dev/mapper/dm_crypt-0\n",
            "vgs": "#!/bin/sh\n" + "".join(f"echo '  {v}'\n" for v in all_vgs),
            "pvs": "#!/bin/sh\nrc=0\nfor d in \"$@\"; do\n    case $d in -*|vg_name) continue ;; esac\n    case $d in\n"
                   + cases + "        *) rc=5 ;;\n    esac\ndone\nexit $rc\n",
        }
        for name, body in stubs.items():
            (bin_dir / name).write_text(body)
            (bin_dir / name).chmod(0o755)
        body = ("set -euo pipefail\ndie() { echo \"DIE: $*\"; exit 1; }\nDISK=/dev/nvme0n1 VG=ubuntu-vg\n"
                + m.group(0) + "echo PASSED\n")
        env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}")
        r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=30, env=env)
        return r.stdout

    def test_vg_guard_on_this_disk(self):
        # ubuntu-vg on DISK itself (a failed run, Ubuntu Server's layout): no refusal.
        self.assertIn("PASSED", self.guard(["ubuntu-vg"], {"/dev/mapper/dm_crypt-0": "ubuntu-vg"}))

    def test_vg_guard_on_another_disk(self):
        self.assertIn("DIE: another disk has a VG ubuntu-vg", self.guard(["ubuntu-vg"], {}))
        self.assertIn("DIE: another disk has a VG ubuntu-vg", self.guard(["ubuntu-vg", "other"], {"/dev/nvme0n1p3": "other"}))

    def test_vg_guard_no_vg(self):
        self.assertIn("PASSED", self.guard([], {}))
        self.assertIn("PASSED", self.guard(["data"], {}))


class Passphrase(Base):
    def check(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        rc, out, err = self.sh(f"check_passphrase {f.name}; echo good")
        return rc, out + err

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 512, b"~!@#$%^&*()_+ {}"):
            rc, out = self.check(p)
            self.assertEqual((rc, out), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"short", "8 to 512"), (b"x" * 513, "8 to 512"), (b"abcdefgh\n", "ends with a newline"),
                        (b"abcd\nefgh", "newline or CR"), ("abcdéfgh".encode(), "printable ASCII"),
                        (b"abcd\x00efgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("xubuntu-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: xubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("backshot1/xubuntu", QTEXT)
        self.assertIn("backshot1/keys", QTEXT)
        self.assertIn("xubuntu-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-XUBUNTU-INSTALL-OK", QTEXT)
        self.assertTrue(CODE.rstrip().endswith("echo BKO-XUBUNTU-INSTALL-OK"))
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOXUBTEST HOST=xubtest$")
        self.assertIn("SIZE=40G", QTEXT)

    def test_qemu_cloud_init_disabled_not_done(self):
        # The marker file makes cloud-init status say "disabled", never "done".
        self.assertIn('cloud-init status | grep -qx "status: disabled" && test -s /etc/cloud/cloud-init.disabled', QTEXT)
        self.assertNotIn('"status: done"', QTEXT)
        self.assertIn("/var/lib/cloud/instance/boot-finished", QTEXT)
        self.assertIn("curtin-preserve-sources.cfg", QTEXT)

    def test_qemu_old_kernel_state(self):
        # The rehearsal's check of what curtin's purge leaves of the image's kernel.
        self.assertRegex(QTEXT, rf"(?m)^IMAGE_KREL={re.escape(KVER)}\s")
        for s in ('test "$(st linux-image-$r)" = installed', 'test "$(st linux-image-unsigned-$k)" != installed',
                  'test "$s" != installed && test "$s" != config-files',
                  "for p in linux-image-unsigned-$k linux-modules-$k linux-main-modules-zfs-$k; do test \"$(st $p)\" = installed",
                  "test -s /boot/vmlinuz-$k && test -s /boot/initrd.img-$k"):
            self.assertIn(s, QTEXT)

    def test_qemu_port_is_its_own(self):
        port = re.search(r"(?m)^PORT=\$\{4:-(\d+)\}", QTEXT).group(1)
        for other in (TESTVM / "realworld").glob("*-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{4:-{port}\}}", other.name)


class RehearsalBs1(unittest.TestCase):
    """The rehearsal's BackShot1 phases, as text: the fake mybig512, the
    scripts `backshot1 stage` puts on the drive, the four boots."""

    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M)
        self.assertTrue(ours)
        self.assertEqual(ours.group(1).split(), m.group(1).split(","))
        for x in ours.group(1).split():
            self.assertTrue((BS1 / f"bs1-{x}").is_file(), x)

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)

    def test_four_boots(self):
        for want in ("vm rescue rescue", "vm xubuntu drive", "vm xubuntu-drive drive", "vm xubuntu-nodrive\n",
                     "adopt xubuntu\n", "bs1-verify --unlock", "UNLOCK=drive", "UNLOCK=attended",
                     "no_leak /etc /root /var/log /boot"):
            self.assertIn(want, QTEXT)
        drive = QTEXT[QTEXT.index("vm xubuntu-drive drive"):QTEXT.index("vm xubuntu-nodrive")]
        self.assertNotIn("typer ", drive)
        delays = re.search(r"^    typer xubuntu-nodrive ((?:\d+ ?)+)$", QTEXT, re.M)
        self.assertTrue(delays)
        # The nodrive boot types only after keyfile-timeout's 30 s.
        self.assertGreaterEqual(min(int(d) for d in delays.group(1).split()), 60)
        self.assertNotIn("GUEST", QTEXT)

    def test_record_fields(self):
        r = subprocess.run([BASH, "-c", f"BIG=mybig512 MAPNAME={MAP}\n{function('want_record', QTEXT)}want_record {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, f"family=S generator=dracut volumes={MAP}:{UUID}:S label=mybig512 "
                                   "path=/backshot1/keys/disk-passphrase fstype=xfs\n")

    def test_names_match_the_script(self):
        self.assertIn(f"MAPNAME={MAP} ", QTEXT)
        self.assertIn("LVMAP=/dev/mapper/ubuntu--vg-ubuntu--lv", QTEXT)


def modern_bash():
    for b in ("bash", "/usr/local/bin/bash", "/opt/homebrew/bin/bash"):
        try:
            out = subprocess.run([b, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if out.returncode == 0 and out.stdout.strip().isdigit() and int(out.stdout.strip()) >= 4:
            return b
    return None


BASH4 = modern_bash()
# What GRUB boots the installed system with: 10_linux's root= (the LV) and
# ro, then GRUB_CMDLINE_LINUX_DEFAULT.  rd.luks.uuid= is in the host-only
# initrd's own etc/cmdline.d, not here.
XUBUNTU_CMDLINE = f"BOOT_IMAGE=/vmlinuz-{KVER} root=/dev/mapper/ubuntu--vg-ubuntu--lv ro quiet splash"


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class CommandLine(unittest.TestCase):
    def test_command_line_leaves_crypttab_in_charge(self):
        m = re.search(r"over='([^']*)'", (BS1 / "bs1-luks").read_text())
        self.assertIsNotNone(m)
        r = subprocess.run([BASH, "-c", f"over='{m.group(1)}'; [[ $1 =~ $over ]]", "x", XUBUNTU_CMDLINE])
        self.assertEqual(r.returncode, 1, "the Xubuntu command line would make bs1-adopt attended")

    def test_bs1_luks_finds_dracut_first(self):
        # Xubuntu's /usr/sbin/update-initramfs is dracut's wrapper: bs1-luks
        # must call it dracut, not initramfs-tools.
        body = function("lk_generator", (BS1 / "bs1-luks").read_text())
        self.assertLess(body.index("command -v dracut"), body.index("command -v update-initramfs"))


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class AdoptFamilyS(unittest.TestCase):
    """bs1-luks's luks_adopt, rerun and luks_off on a fake Xubuntu 26.04.1 as
    xubuntu-bootstrap.sh leaves it: systemd, dracut host-only with its
    systemd module (lsinitrd -m lists systemd; its etc/crypttab is 70crypt's
    copy), the root's LUKS2 volume dm_crypt-0 under the LV, the installer's
    crypttab (crypttab_text: "dm_crypt-0 UUID=UUID none luks") and GRUB's
    command line.  Family S: the key field becomes the drive's key spec,
    keyfile-timeout=30s after luks; the rehearsal's want_crypttab and
    want_record are what this writes."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="xub-adopt-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.bin = t / "bin"
        self.bin.mkdir()
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cretpassphrase")
        for d in ("boot", "etc/dracut.conf.d"):
            (t / d).mkdir(parents=True)
        (t / f"boot/initrd.img-{KVER}").write_text("old")
        (t / "proc-cmdline").write_text(XUBUNTU_CMDLINE + "\n")
        r = subprocess.run([BASH, "-c", function("crypttab_text") + f"crypttab_text {MAP} {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.tab = r.stdout
        self.assertEqual(self.tab, f"{MAP} UUID={UUID} none luks\n")
        (t / "crypttab").write_text(self.tab)
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 0\n")
        # bs1-luks sleeps after the stamp its new images must be newer than: the fake one lets the
        # file clock's tick (up to 10 ms) pass, or a fake remake is as old as the stamp.
        exe(self.bin / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.02\n")
        # dracut's image, host-only: systemd and lvm among its modules; its
        # etc/crypttab 70crypt's copy of the root's line (the device as
        # /dev/disk/by-uuid/), made from crypttab as it is at the remake.
        # Read by lsinitrd with GNU cpio (with bsdcpio, macOS's, bs1-luks
        # reads images with bsdtar).
        exe(self.bin / "cpio", "#!/bin/sh\necho 'cpio (GNU cpio) 2.15'\n")
        exe(self.bin / "lsinitrd", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1" in
            -m) printf 'dracut modules:\\nsystemd\\nsystemd-initrd\\ncrypt\\nsystemd-cryptsetup\\ndm\\nlvm\\ndracut-systemd\\n' ;;
            -f) awk '!/^#/ && NF {{ d = $2; sub(/^UUID=/, "/dev/disk/by-uuid/", d); print $1, d, $3, $4 }}' "{t}/crypttab" ;;
            *) echo "-rw-r--r--   1 root root 12345 Jan  1 00:00 usr/lib/modules/{KVER}/kernel/drivers/usb/storage/usb-storage.ko.zst" ;;
            esac
            """))

    def adopt(self, what="luks_adopt"):
        t = self.t
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_DRACUT_CONF="{t}/etc/dracut.conf.d/90-backshot1.conf" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOXUBTEST
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo dracut; }}
            lk_current_image() {{ echo "{t}/boot/initrd.img-{KVER}"; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p3 {UUID} {MAP}"; }}
            lk_early() {{ [[ $1 == {MAP} ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{t}/boot/initrd.img-{KVER}"; }}
            {what}
            """)
        r = subprocess.run([BASH4, "-c", script], capture_output=True, text=True, timeout=60,
                           env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def remakes(self):
        p = self.t / "remakes"
        return len(p.read_text().splitlines()) if p.exists() else 0

    def rehearsal(self, body):
        r = subprocess.run([BASH, "-c", f"BIG=mybig512 MAPNAME={MAP}\n" + function("want_crypttab", QTEXT) +
                            function("want_record", QTEXT) + body], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_adopt_rerun_and_off(self):
        t = self.t
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): {MAP}:{UUID}:S", out)
        want = self.rehearsal(f"want_crypttab {UUID}")
        self.assertEqual(want, f"{MAP}\tUUID={UUID}\t/backshot1/keys/disk-passphrase:LABEL=mybig512\tluks,keyfile-timeout=30s\n")
        self.assertEqual((t / "crypttab").read_text(), want)
        self.assertEqual((t / f"etc/backshot1/orig/{str(t / 'crypttab').replace('/', '%')}").read_text(), self.tab)
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        r = subprocess.run([BASH, "-c", f'. "{t}/etc/backshot1/luks-unlock" && {fields}'], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.rehearsal(f"want_record {UUID}"))
        conf = (t / "etc/dracut.conf.d/90-backshot1.conf").read_text()
        self.assertIn('filesystems+=" xfs "', conf)
        self.assertIn("add_drivers+=", conf)
        # Host-only carries crypttab into the initrd: no install_items needed.
        self.assertNotIn("install_items", conf)
        self.assertFalse((t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertEqual(self.remakes(), 1)

        out = self.adopt()
        self.assertIn(f"{MAP}:{UUID}:S", out)
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.remakes(), 1)
        self.assertEqual((t / "crypttab").read_text(), want)

        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab, "--luks-off brings the installer's line back")
        self.assertFalse((t / "etc/dracut.conf.d/90-backshot1.conf").exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertEqual(self.remakes(), 2)

    def test_crypttab_line_as_bs1_luks_reads_it(self):
        # The installer's line has four fields: key none, options luks.
        script = f'. "{BS1}/bs1-luks"; lk_tab_line "$1" {MAP} /dev/nvme0n1p3 {UUID}'
        r = subprocess.run([BASH4, "-c", script, "x", str(self.t / "crypttab")], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "none luks\n"), r.stderr)


if __name__ == "__main__":
    unittest.main()
