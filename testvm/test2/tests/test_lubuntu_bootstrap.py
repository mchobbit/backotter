"""lubuntu-bootstrap.sh (testvm/realworld: Lubuntu 26.04.1 on the A100,
the Lenovo A100, from the rescue stick, laid out as Lubuntu's Calamares does
"Erase disk" with "Encrypt system" and the default ext4) and its QEMU
rehearsal: the arguments, and the installer's rules as the script's own
functions run them from its text: the partition table, the two modules' SSD
tests (the mount module's NVMe slip), mount options, /etc/fstab and
/etc/crypttab to the byte as the fstab module's Python formats them,
dracutlukscfg's file, the keyboard module's three files, networkcfg's
netplan file, GRUB's command line (dracut: rd.luks.uuid) and the grubcfg
module's rewrite of /etc/default/grub, localecfg's locale.gen and
locale.conf, the users module's /etc/hosts, the passphrase file's shape, the
order of Calamares's exec sequence.  The rehearsal's BackShot1 phase: what
it stages (`backshot1 stage`'s scripts), and bs1-luks's family S on the
installer's own crypttab (its "luks-UUID UUID=UUID none " line, no options
and a trailing space) and command line in a fake root, against what the
rehearsal then checks on the guest (want_crypttab, want_record).  No root,
no disk, no VM: the script stops at its root check.  Only that bs1-luks run
needs bash 4 (it is skipped without one); the rest runs on bash 3.2.  The
lubuntu2604 farm guest (class Guest): make-lubuntu.sh around the
rehearsal's LUBUNTU_GUEST mode."""

import os
import re
import shutil
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("lubuntu-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "lubuntu-bootstrap.sh"
QEMU = TESTVM / "realworld" / "lubuntu-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
# The script without its comment lines.
CODE = "".join(line for line in TEXT.splitlines(True) if not line.lstrip().startswith("#"))
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
KVER = "7.0.0-30-generic"

FSTAB_HEADER = """# /etc/fstab: static file system information.
#
# Use 'blkid' to print the universally unique identifier for a device; this may
# be used with UUID= as a more robust way to name devices that works even if
# disks are added and removed. See fstab(5).
#
# <file system>             <mount point>  <type>  <options>  <dump>  <pass>"""

CRYPTTAB_HEADER = """# /etc/crypttab: mappings for encrypted partitions.
#
# Each mapped device will be created in /dev/mapper, so your /etc/fstab
# should use the /dev/mapper/<name> paths for encrypted devices.
#
# See crypttab(5) for the supported syntax.
#
# NOTE: You need not list your root (/) partition here, but it must be set up
#       beforehand by the initramfs (/etc/mkinitcpio.conf). The same applies
#       to encrypted swap, which should be set up with mkinitcpio-openswap
#       for resume support.
#
# <name>               <device>                         <password> <options>"""

# dracutlukscfg's strings (libcalamares_job_dracutlukscfg.so, Calamares
# 3.3.14-0ubuntu25): CONFIG_FILE_HEADER, then the crypttab line without the
# key file (/boot unencrypted).
DRACUT_LUKS = ("# Configuration file automatically written by the Calamares system installer\n"
               "# (This file is written once at install time and should be safe to edit.)\n"
               "# Enables support for LUKS full disk encryption with single sign on from GRUB.\n\n"
               "# force installing /etc/crypttab even if hostonly=\"no\"\ninstall_items+=\" /etc/crypttab \"\n")

# The image's /etc/default/keyboard (minimal.squashfs), which the keyboard
# module's writeDefaultKeyboardData writes again, byte for byte.
DEFAULT_KEYBOARD = """# KEYBOARD CONFIGURATION FILE

# Consult the keyboard(5) manual page.

XKBMODEL="pc105"
XKBLAYOUT="us"
XKBVARIANT=""
XKBOPTIONS=""

BACKSPACE="guess"
"""

# networkcfg/main.py's nm_renderer.
NETPLAN_NM = """# This file was written by calamares.
# Let NetworkManager manage all devices on this system.
# For more information, see netplan(5).
network:
  version: 2
  renderer: NetworkManager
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
    assert m, f"no {name}= in lubuntu-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "BOOT_MIB", "BOOT_NAME", "ROOT_NAME", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "mount_module_disk", "fstab_module_disk", "disk_ssd",
             "mount_options", "fstab_line", "crypttab_line", "fstab_text", "crypttab_text", "dracut_luks_text",
             "keyboard_x11_text", "keyboard_default_text", "vconsole_rewrite", "grub_cmdline", "grub_default_params",
             "grub_default_rewrite", "locale_gen_rewrite", "locale_conf_text", "hosts_text", "netplan_nm_text"]


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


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
        iso = "/mnt/bs1-backup/backshot1/lubuntu/lubuntu-26.04.1-desktop-amd64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOLUBTEST", iso, "/mnt/bs1-backup/backshot1/keys", "lubtest")

    def test_bad_command_lines(self):
        iso, keys = "/x/l.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "l.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "a8038585420f2270845549c6f493e0ec98e68d4b2c49571cbe500a4b5fab3062")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("BOOT_MIB")), ("2", "300", "4096"))
        self.assertEqual((pinned("BOOT_NAME"), pinned("ROOT_NAME")), ("lubuntu_boot", "lubuntu_2604"))
        self.assertEqual(pinned("SWAP_FILE_MIB"), "512")
        self.assertEqual(pinned("EFI_ID"), "ubuntu")
        self.assertEqual(pinned("W"), "/run/bko-lubuntu")

    def test_stacked_layers(self):
        # The live root is all three layers, the target the first two, in
        # unpackfs.conf's order.
        for sq in ("minimal.squashfs", "minimal.standard.squashfs", "minimal.standard.live.squashfs"):
            self.assertIn(sq, TEXT)
        self.assertFalse("filesystem.squashfs" in CODE, "Lubuntu's casper has no filesystem.squashfs")
        self.assertIn('lowerdir=$W/livelayer:$W/standard:$W/minimal,', TEXT)
        self.assertIn("for entry in minimal:minimal standard:minimal.standard; do", TEXT)
        self.assertNotIn('mount --bind "$W/livelayer" "$L/tmp/bko-squashfs"', TEXT)

    def test_kpmcore_commands(self):
        self.assertIn("cryptsetup --use-random --key-size 512 --hash sha512 --batch-mode --force-password --type luks2", TEXT)
        self.assertIn('live mkfs.fat -F32 -I "$ESP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "$BOOTP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "/dev/mapper/$MAP"', TEXT)
        self.assertIn('live e2label "/dev/mapper/$MAP" "$ROOT_NAME"', TEXT)
        self.assertFalse("mkfs.btrfs" in CODE or "chattr" in CODE, "btrfs's tools in an ext4 install")
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force", TEXT)
        # The passphrase only ever on cryptsetup's stdin.
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_dracut_not_initramfs_tools(self):
        self.assertIn("\nin_root dracut -f\n", CODE)
        for word in ("update-initramfs", "lsinitramfs", "encrypt_hook", "calamares-safe-initramfs"):
            self.assertFalse(word in CODE, word)

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: BackShot1's unlock comes later.
        for word in ("keyscript=", "unlock-key", "keyfile-timeout", "disk-passphrase:LABEL"):
            self.assertFalse(word in CODE, word)

    def test_no_package_removal(self):
        # packages.conf has only the $LOCALE try_install, dropped for "en".
        self.assertFalse(re.search(r"apt-get[^\n]* (remove|purge|autoremove)\b", CODE), "a package removal")


class Sequence(unittest.TestCase):
    """settings.conf's exec sequence, in the script's order."""

    MARKS = ['live mkfs.fat -F32', 'live rsync -aHAXSr', 'systemd-machine-id-setup --root', 'fstab_text "$ESP_UUID"',
             'in_root ln -s "/usr/share/zoneinfo/$TZONE"', 'keyboard_x11_text us', 'locale_gen_rewrite "$T/etc/locale.gen"',
             'in_root useradd -m', "Session=Lubuntu", 'netplan_nm_text >', 'in_root hwclock --systohc',
             'live cp /cdrom/casper/vmlinuz', 'get_sources_template', 'in_root setupcon --save-only',
             'dracut_luks_text >', 'in_root dracut -f', 'in_root touch "/boot/initrd.img-$kver"',
             'dpkg --add-architecture i386', 'grub-efi-amd64-signed 2>/dev/null', 'grub_default_rewrite "$T/etc/default/grub"',
             'in_root grub-install', 'in_root grub-mkconfig', 'in_root apt-get update >/dev/null ||',
             'rm "$T/etc/apt/sources.list.d/cdrom.sources"', '"$inst/media-info"', 'openssh-server avahi-daemon']

    def test_order(self):
        at = [TEXT.index(m) for m in self.MARKS]
        self.assertEqual(at, sorted(at), [m for m, a, b in zip(self.MARKS, at, sorted(at)) if a != b])


class Layout(Base):
    def test_sfdisk_512(self):
        self.assertEqual(self.out("layout_sfdisk 512").splitlines(), [
            "label: gpt",
            "start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            'start=618496, size=8388608, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="lubuntu_boot"',
            'start=9007104, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="lubuntu_2604"'])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096").splitlines()[1:], [
            "start=512, size=76800, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            'start=77312, size=1048576, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="lubuntu_boot"',
            'start=1125888, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="lubuntu_2604"'])


class Ssd(Base):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        for disk, rot in (("nvme0n1", "0"), ("sda", "0"), ("sdb", "1"), ("mmcblk0", "0")):
            q = Path(self.tmp.name, disk, "queue")
            q.mkdir(parents=True)
            (q / "rotational").write_text(rot + "\n")

    def test_disk_names(self):
        out = self.out("for p in /dev/nvme0n1p3 /dev/sda3 /dev/sdb12 /dev/mmcblk0p2 /dev/vda1; do "
                       "echo \"$(mount_module_disk $p) $(fstab_module_disk $p)\"; done")
        self.assertEqual(out.splitlines(), ["nvme0n1p nvme0n1", "sda sda", "sdb sdb", "mmcblk0p mmcblk0", "vda vda"])

    def test_nvme_slip(self):
        out = self.out(f"d={self.tmp.name}; p=/dev/nvme0n1p3; "
                       "echo \"$(disk_ssd $d $(mount_module_disk $p)) $(disk_ssd $d $(fstab_module_disk $p))\"")
        self.assertEqual(out, "no yes\n")

    def test_mount_options(self):
        out = self.out("for fs in ext4 efi vfat; do for s in yes no; do echo \"$fs $s $(mount_options $fs $s)\"; done; done")
        self.assertEqual(out.splitlines(), ["ext4 yes discard", "ext4 no defaults", "efi yes defaults", "efi no defaults",
                                            "vfat yes defaults", "vfat no defaults"])


class Tabs(Base):
    def test_line_formats(self):
        self.assertEqual(self.out(f"fstab_line /dev/mapper/{MAP} / ext4 defaults 1"),
                         fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1) + "\n")
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} none ''"),
                         crypttab_py(MAP, "UUID=" + UUID, "none", "") + "\n")
        self.assertTrue(self.out(f"crypttab_line {MAP} UUID={UUID} none ''").endswith("none \n"))

    def fstab(self, ssd_mount, ssd_fstab):
        opt = "discard" if ssd_mount == "yes" else "defaults"
        boot_uuid = "b" * 8 + "-1111-2222-3333-" + "c" * 12
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                 fstab_py("UUID=" + boot_uuid, "/boot", "ext4", opt, 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", opt, 1),
                 fstab_py("/swapfile", "swap", "swap", "defaults", 0)]
        if ssd_fstab == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        want = FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines)
        got = self.out(f"o=$(mount_options ext4 {ssd_mount}); e=$(mount_options efi {ssd_mount}); "
                       f"fstab_text ABCD-1234 {boot_uuid} {MAP} \"$o\" \"$o\" \"$e\" {ssd_fstab}")
        self.assertEqual(got, want)

    def test_fstab_nvme(self):
        # The A100: the mount module's options for a hard disk, /tmp a tmpfs.
        self.fstab("no", "yes")

    def test_fstab_sata_ssd(self):
        self.fstab("yes", "yes")

    def test_fstab_hard_disk(self):
        self.fstab("no", "no")

    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID}"),
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", "") + "\n")


class Files(Base):
    """The files the C++ and Python modules write, to the byte."""

    def test_dracut_luks(self):
        self.assertEqual(self.out("dracut_luks_text"), DRACUT_LUKS)
        self.assertIn('"$T/etc/dracut.conf.d/calamares-luks.conf"', TEXT)

    def test_keyboard(self):
        self.assertEqual(self.out("keyboard_default_text pc105 us '' ''"), DEFAULT_KEYBOARD)
        self.assertEqual(self.out("keyboard_x11_text us ''"),
                         "# Read and parsed by systemd-localed. It's probably wise not to edit this file\n"
                         "# manually too freely.\nSection \"InputClass\"\n        Identifier \"system-keyboard\"\n"
                         "        MatchIsKeyboard \"on\"\n        Option \"XkbLayout\" \"us\"\n"
                         "        Option \"XkbVariant\" \"\"\nEndSection\n")
        self.assertIn('"$T/etc/X11/xorg.conf.d/00-keyboard.conf"', TEXT)

    def test_vconsole(self):
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(DEFAULT_KEYBOARD)
        self.addCleanup(os.unlink, f.name)
        self.assertEqual(self.out(f"vconsole_rewrite {f.name} us"), DEFAULT_KEYBOARD + "KEYMAP=us\n")
        Path(f.name).write_text("FONT=x\n  KEYMAP=de\n")
        self.assertEqual(self.out(f"vconsole_rewrite {f.name} us"), "FONT=x\nKEYMAP=us\n")

    def test_netplan(self):
        self.assertEqual(self.out("netplan_nm_text"), NETPLAN_NM)


GRUB_IMAGE = """# If you change this file or any /etc/default/grub.d/*.cfg file,
# run 'update-grub' afterwards to update /boot/grub/grub.cfg.
# For full documentation of the options in these files, see:
#   info -f grub -n 'Simple configuration'

GRUB_DEFAULT=0
GRUB_TIMEOUT_STYLE=hidden
GRUB_TIMEOUT=0
GRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`
GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"
GRUB_CMDLINE_LINUX=""

# Uncomment to disable graphical terminal
#GRUB_TERMINAL=console
"""


class Grub(Base):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.f = Path(self.tmp.name, "grub")

    def test_cmdline_dracut(self):
        self.f.write_text(GRUB_IMAGE)
        out = self.out(f"grub_cmdline {UUID} {MAP} yes yes $(grub_default_params {self.f})")
        self.assertEqual(out, f"quiet rd.luks.uuid={UUID} splash\n")

    def rewrite_py(self, text, items):
        """The grubcfg module's update_existing_config."""
        out = []
        items = dict(items)
        for line in text.splitlines(True):
            line = line.strip()
            if "=" in line:
                key = line.lstrip("#").split("=")[0].strip()
                if key in items:
                    out.append(f"{key}={items.pop(key)}")
                    continue
            out.append(line)
        out += [f"{k}={v}" for k, v in items.items()]
        return "".join(line + "\n" for line in out)

    def test_rewrite_image_file(self):
        self.f.write_text(GRUB_IMAGE)
        cmd = f"quiet rd.luks.uuid={UUID} splash"
        got = self.out(f"grub_default_rewrite {self.f} '{cmd}' Ubuntu")
        want = self.rewrite_py(GRUB_IMAGE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{cmd}'", "GRUB_DISTRIBUTOR": "'Ubuntu'"})
        self.assertEqual(got, want)
        self.assertIn("GRUB_DISTRIBUTOR='Ubuntu'\n", got)
        self.assertNotIn("CRYPTODISK", got)
        self.assertNotIn("SAVEDEFAULT", got)

    def test_rewrite_appends_never_savedefault(self):
        # ext4: no_save_default stays false, so GRUB_SAVEDEFAULT is left as it is.
        text = "#GRUB_DISTRIBUTOR=x\nGRUB_DISTRIBUTOR=y\nGRUB_SAVEDEFAULT=true\n"
        self.f.write_text(text)
        got = self.out(f"grub_default_rewrite {self.f} 'quiet' Ubuntu")
        self.assertEqual(got, self.rewrite_py(text, {"GRUB_CMDLINE_LINUX_DEFAULT": "'quiet'", "GRUB_DISTRIBUTOR": "'Ubuntu'"}))
        self.assertIn("GRUB_SAVEDEFAULT=true\n", got)

    def test_distributor_is_the_branding(self):
        # branding.desc's bootloaderEntryName, not its productName.
        self.assertIn('[[ $DISTRIBUTOR == Ubuntu ]]', TEXT)
        self.assertIn("etc/calamares/branding/lubuntu/branding.desc", TEXT)


LOCALE_GEN = """# This file lists locales that you wish to have built.
#
# de_DE.UTF-8 UTF-8
# en_US ISO-8859-1
# en_US.UTF-8 UTF-8
# fr_FR ISO-8859-1
# fr_FR.UTF-8 UTF-8
# fr_FR@euro ISO-8859-15
"""


class Locale(Base):
    def gen(self, text=LOCALE_GEN):
        with tempfile.NamedTemporaryFile("w", suffix=".gen", delete=False) as f:
            f.write(text)
        self.addCleanup(os.unlink, f.name)
        return f.name

    def test_locale_gen(self):
        # The script's call: LANG en_US, LC_* fr_FR (Europe/Paris's defaults).
        # Enabled in the file's line order (the module's dict), not the arguments'.
        f = self.gen()
        want = LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\nfr_FR.UTF-8 UTF-8\n"
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8 fr_FR.UTF-8"), want)
        self.assertEqual(self.out(f"locale_gen_rewrite {f} fr_FR.UTF-8"), want)
        self.assertIn('locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" "$LC_LOCALE"', TEXT)

    def test_locale_gen_en_only(self):
        f = self.gen()
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n")

    def test_locale_gen_missing(self):
        f = self.gen("# en_US.UTF-8 UTF-8\n")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8 fr_FR.UTF-8"),
                         "# en_US.UTF-8 UTF-8\n\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n"
                         "# Missing: fr_FR.UTF-8\n")

    def test_locale_conf(self):
        keys = ["LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8 fr_FR.UTF-8"),
                         "LANG=en_US.UTF-8\n" + "".join(f"{k}=fr_FR.UTF-8\n" for k in keys))
        self.assertIn("LOCALE=en_US.UTF-8\nLC_LOCALE=fr_FR.UTF-8\n", TEXT)
        self.assertEqual(TEXT.count('locale_conf_text "$LOCALE" "$LC_LOCALE" >'), 2)

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text a100"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  a100\n")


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
            self.assertNotIn(p.decode("latin-1"), out.replace("lubuntu-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: lubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("backshot1/lubuntu", QTEXT)
        self.assertIn("backshot1/keys", QTEXT)
        self.assertIn("lubuntu-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-LUBUNTU-INSTALL-OK", QTEXT)
        self.assertIn("BKO-LUBUNTU-INSTALL-OK", TEXT)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOLUBTEST HOST=lubtest$")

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
        for want in ("vm rescue rescue", "vm lubuntu drive", "vm lubuntu-drive drive", "vm lubuntu-nodrive\n",
                     "adopt lubuntu\n", "bs1-verify --unlock", "UNLOCK=drive", "UNLOCK=attended",
                     "no_leak /etc /root /var/log /boot"):
            self.assertIn(want, QTEXT)
        drive = QTEXT[QTEXT.index("vm lubuntu-drive drive"):QTEXT.index("vm lubuntu-nodrive")]
        self.assertNotIn("typer ", drive)
        delays = re.search(r"^    typer lubuntu-nodrive ((?:\d+ ?)+)$", QTEXT, re.M)
        self.assertTrue(delays)
        # The nodrive boot types only after keyfile-timeout's 30 s.
        self.assertGreaterEqual(min(int(d) for d in delays.group(1).split()), 60)
        # The guest mode (class Guest) is entered only with LUBUNTU_GUEST.
        self.assertEqual(re.findall(r"\bGUEST=.*", QTEXT), ['GUEST=${LUBUNTU_GUEST:-}        # a guest\'s install (above)'])

    def test_record_fields(self):
        r = subprocess.run([BASH, "-c", f"BIG=mybig512\n{function('want_record', QTEXT)}want_record {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, f"family=S generator=dracut volumes={MAP}:{UUID}:S label=mybig512 "
                                   "path=/backshot1/keys/disk-passphrase fstype=xfs\n")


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
# What GRUB boots the installed system with: 10_linux's root= and ro, then
# grubcfg's GRUB_CMDLINE_LINUX_DEFAULT.
LUBUNTU_CMDLINE = f"BOOT_IMAGE=/vmlinuz-{KVER} root=/dev/mapper/{MAP} ro quiet rd.luks.uuid={UUID} splash"


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class CommandLine(unittest.TestCase):
    def test_command_line_leaves_crypttab_in_charge(self):
        # rd.luks.uuid doesn't override crypttab (rd.luks.options, .key and
        # .crypttab would, and make bs1-adopt attended).
        m = re.search(r"over='([^']*)'", (BS1 / "bs1-luks").read_text())
        self.assertIsNotNone(m)
        r = subprocess.run([BASH, "-c", f"over='{m.group(1)}'; [[ $1 =~ $over ]]", "x", LUBUNTU_CMDLINE])
        self.assertEqual(r.returncode, 1, "the Lubuntu command line would make bs1-adopt attended")

    def test_bs1_luks_finds_dracut_first(self):
        # Lubuntu's /usr/sbin/update-initramfs is dracut's wrapper: bs1-luks
        # must call it dracut, not initramfs-tools.
        text = (BS1 / "bs1-luks").read_text()
        body = function("lk_generator", text)
        self.assertLess(body.index("command -v dracut"), body.index("command -v update-initramfs"))


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class AdoptFamilyS(unittest.TestCase):
    """bs1-luks's luks_adopt, rerun and luks_off on a fake Lubuntu 26.04.1 as
    lubuntu-bootstrap.sh leaves it: systemd, dracut with its systemd module
    (lsinitrd -m lists systemd), the root's LUKS2 volume luks-UUID, the
    installer's crypttab (crypttab_text: its comments, then "luks-UUID
    UUID=UUID none " with no options) and GRUB's command line.  Family S:
    the key field becomes the drive's key spec, keyfile-timeout=30s its only
    option; the rehearsal's want_crypttab and want_record are what this
    writes."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="lub-adopt-"))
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
        (t / "etc/dracut.conf.d/calamares-luks.conf").write_text(DRACUT_LUKS)
        (t / "proc-cmdline").write_text(LUBUNTU_CMDLINE + "\n")
        r = subprocess.run([BASH, "-c", function("crypttab_line") + function("crypttab_text") + f"crypttab_text {MAP} {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.tab = r.stdout
        self.assertTrue(self.tab.endswith(" none \n"))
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
        # dracut's image, host-only: systemd among its modules; its
        # etc/crypttab 70crypt's copy of the root's line (the device as
        # /dev/disk/by-uuid/), made from crypttab as it is at the remake.
        # Read by lsinitrd with GNU cpio (with bsdcpio, macOS's, bs1-luks
        # reads images with bsdtar).
        exe(self.bin / "cpio", "#!/bin/sh\necho 'cpio (GNU cpio) 2.15'\n")
        exe(self.bin / "lsinitrd", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1" in
            -m) printf 'dracut modules:\\nsystemd\\nsystemd-initrd\\ncrypt\\nsystemd-cryptsetup\\ndracut-systemd\\n' ;;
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
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOLUBTEST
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
        r = subprocess.run([BASH, "-c", "BIG=mybig512\n" + function("want_crypttab", QTEXT) +
                            function("want_record", QTEXT) + body], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_adopt_rerun_and_off(self):
        t = self.t
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): {MAP}:{UUID}:S", out)
        want = self.rehearsal(f"want_crypttab {UUID}")
        self.assertEqual(want, f"{MAP}\tUUID={UUID}\t/backshot1/keys/disk-passphrase:LABEL=mybig512\tkeyfile-timeout=30s\n")
        self.assertEqual((t / "crypttab").read_text(), CRYPTTAB_HEADER + "\n" + want)
        self.assertEqual((t / f"etc/backshot1/orig/{str(t / 'crypttab').replace('/', '%')}").read_text(), self.tab)
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        r = subprocess.run([BASH, "-c", f'. "{t}/etc/backshot1/luks-unlock" && {fields}'], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.rehearsal(f"want_record {UUID}"))
        conf = (t / "etc/dracut.conf.d/90-backshot1.conf").read_text()
        self.assertIn('filesystems+=" xfs "', conf)
        self.assertIn("add_drivers+=", conf)
        # Calamares's drop-in stays as it was; S needs no keyscript.
        self.assertEqual((t / "etc/dracut.conf.d/calamares-luks.conf").read_text(), DRACUT_LUKS)
        self.assertFalse((t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertEqual(self.remakes(), 1)

        out = self.adopt()
        self.assertIn(f"{MAP}:{UUID}:S", out)
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.remakes(), 1)
        self.assertEqual((t / "crypttab").read_text(), CRYPTTAB_HEADER + "\n" + want)

        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab, "--luks-off brings the installer's line back, its space too")
        self.assertFalse((t / "etc/dracut.conf.d/90-backshot1.conf").exists())
        self.assertTrue((t / "etc/dracut.conf.d/calamares-luks.conf").exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertEqual(self.remakes(), 2)

    def test_crypttab_line_as_bs1_luks_reads_it(self):
        # The installer's line has three fields: key none, options none.
        script = f'. "{BS1}/bs1-luks"; lk_tab_line "$1" {MAP} /dev/nvme0n1p3 {UUID}'
        r = subprocess.run([BASH4, "-c", script, "x", str(self.t / "crypttab")], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "none -\n"), r.stderr)


class Guest(unittest.TestCase):
    """The lubuntu2604 farm guest: make-lubuntu.sh around the rehearsal's
    LUBUNTU_GUEST mode, which a rehearsal never enters (its QEMU line, its
    checks and its boots stay as they were); the guest's own hardware (a
    virtio disk, OVMF without Secure Boot), the fstab check for vda's
    rotational flag, its stop before BackShot1's adopt, the first boot's
    setup script (dracut's console agent checked, the serial console after
    the installer's GRUB words), systemd's prompt as console-boot.py reads
    it, rebuild-one.sh's recipe.  lubuntu-bootstrap.sh itself has no guest
    case."""

    MAKE = TESTVM / "make-lubuntu.sh"
    HEAD = re.compile(r"^SERIAL=BKOLUBTEST.*?^fi\n", re.M | re.S)

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="lub-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.log = self.t / "qemu-argv"

    def bash(self, script, env=None):
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C",
                                   "HOME": str(self.t), **(env or {})})

    def qemu_argv(self, guest, what="rescue"):
        """vm()'s QEMU command line, the rehearsal's head run for real with GUEST."""
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{self.log}\n")
        (self.t / "setup.sh").write_text("true\n")
        env = {"LUBUNTU_GUEST": guest, "LUBUNTU_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        r = self.bash(f"""W={self.t} OVMF=/o PORT=2999 INTERNAL=/i.qcow2
{self.HEAD.search(QTEXT).group(0)}BIG=mybig512
{function('vm', QTEXT)}vm rescue {what}
wait
echo "$HOST $TDEV $SIZE"
""", env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip(), self.log.read_text().splitlines()

    @staticmethod
    def opts(argv, flag):
        return [b for a, b in zip(argv, argv[1:]) if a == flag]

    def test_rehearsal_unchanged(self):
        names, argv = self.qemu_argv("")
        self.assertEqual(names, "lubtest nvme0n1 40G")
        self.assertIn("nvme,drive=internal,serial=BKOLUBTEST", self.opts(argv, "-device"))
        self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
        self.assertIn("driver=cfi.pflash01,property=secure,value=on", self.opts(argv, "-global"))
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", self.opts(argv, "-drive"))
        # The installed system's boot: the disk and the drive.
        _, argv = self.qemu_argv("", "drive")
        self.assertIn("usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512", self.opts(argv, "-device"))
        self.assertIn('        echo "== lubuntu: the disk and $BIG, from NVRAM, the passphrase typed"\n        vm lubuntu drive\n', QTEXT)

    def test_guest_hardware(self):
        names, argv = self.qemu_argv("lubuntu2604")
        self.assertEqual(names, "lubuntu2604 vda 32G")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOLUBTEST", dev)
        self.assertNotIn("nvme,drive=internal,serial=BKOLUBTEST", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", dev)
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", self.opts(argv, "-drive"))
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The first boot: the disk alone.
        _, argv = self.qemu_argv("lubuntu2604", "")
        self.assertEqual([d for d in self.opts(argv, "-device") if d.startswith("usb-storage")], [])
        self.assertIn('        echo "== lubuntu: the guest\'s disk alone, from NVRAM, the passphrase typed"\n        vm lubuntu\n', QTEXT)

    def test_guest_keeps_the_rescue_boots_store(self):
        """The guest's first boot is from NVRAM, on the rescue boot's store,
        as kubuntu2604's: grub-install's efibootmgr put the ubuntu entry
        first in its BootOrder (the rescue boot checks the entry; the boot
        checks BootCurrent is it), so OVMF's shell, which this firmware has,
        comes after it.  peppermint's fresh store (ac8b9f7a) was for a
        removable-path boot with no NVRAM entry; a fresh store here would
        lose the ubuntu entry that uefi-vars.fd keeps for the farm."""
        self.assertEqual(QTEXT.count('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"'), 1)
        self.assertLess(QTEXT.index('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"'), QTEXT.index("vm rescue rescue"))
        self.assertIn("grub-install made an NVRAM entry for", QTEXT)
        self.assertIn('cp "$work/kq/vars.fd" uefi-vars.fd', self.MAKE.read_text())

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"LUBUNTU_GUEST=lubuntu2604\n{self.HEAD.search(QTEXT).group(0)}")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("LUBUNTU_GUEST needs LUBUNTU_GUEST_SETUP", r.stderr)

    def test_guest_mode_stops_before_adopt_and_the_later_boots(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$LUBUNTU_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm lubuntu-drive drive"))
        self.assertLess(stop, QTEXT.index("vm lubuntu-nodrive\n"))
        # adopt runs only outside guest mode, in the same boot.
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== lubuntu: BackShot1's bs1-adopt, twice\"\n            adopt lubuntu\n", block)
        self.assertIn('"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}"', QTEXT)
        self.assertIn('qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"', QTEXT)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "ttyS0", "plymouth.enable", "rd.plymouth"):
            self.assertNotIn(word, TEXT)

    def fstab_check(self, rot, ssd):
        """The guest's fstab check (run here, on a file) on the fstab the
        bootstrap writes for vda3 when vda's rotational flag says SSD's."""
        fstab, flag = self.t / "fstab", self.t / "rotational"
        flag.write_text(f"{rot}\n")
        funcs = "".join(function(f) for f in ("mount_options", "fstab_line", "fstab_text"))
        r = self.bash(funcs + f"o=$(mount_options ext4 {ssd}); e=$(mount_options efi {ssd})\n"
                      f"fstab_text ESPU BOOTU {MAP} $o $o $e {ssd} >{fstab}\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        start = QTEXT.index("        rot=$(on root")
        block = QTEXT[start:QTEXT.index("\n        fi\n", start)]
        block = block.replace("/sys/block/$TDEV/queue/rotational", str(flag)).replace("/etc/fstab", str(fstab))
        self.assertEqual(block.count(str(fstab)), 6)
        r = self.bash('check() { if "${@:2}"; then echo "ok $1"; else echo "FAIL $1"; fi; }\n'
                      'on() { shift; bash -c "$1"; }\nTDEV=vda\n' + block + "\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_guest_fstab_check(self):
        # The farm's virtio disks say rotational 1: a hard disk's fstab.
        self.assertTrue(self.fstab_check(1, "no").startswith("ok "))
        self.assertTrue(self.fstab_check(0, "yes").startswith("ok "))
        # The other's fstab fails it.
        self.assertTrue(self.fstab_check(1, "yes").startswith("FAIL "))
        self.assertTrue(self.fstab_check(0, "no").startswith("FAIL "))
        # vda3's disk is vda for both modules (no NVMe slip).
        r = self.bash(function("mount_module_disk") + function("fstab_module_disk") +
                      "mount_module_disk /dev/vda3; fstab_module_disk /dev/vda3")
        self.assertEqual(r.stdout, "vda\nvda\n")

    def setup_script(self):
        text = self.MAKE.read_text()
        consts = "".join(re.search(rf"^{n}=.*\n", text, re.M).group(0) for n in ("USERNAME", "KARGS"))
        r = self.bash(consts + function("setup_script", text) + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def run_setup(self, units=True):
        s = self.setup_script()
        cmd = f"quiet rd.luks.uuid={UUID} splash"
        grub = self.t / "grub"
        grub.write_text(f"GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT='{cmd}'\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_DISTRIBUTOR='Ubuntu'\n")
        cfg = self.t / "grub.cfg"
        for f in ("rm", "systemctl", "id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", "#!/bin/sh\ncat >/dev/null\n")
        exe(self.bin / "update-grub", f"#!/bin/sh\nsed -n \"s/^GRUB_CMDLINE_LINUX_DEFAULT='\\(.*\\)'$/  linux \\/vmlinuz \\1/p\" {grub} >{cfg}\n")
        # lsinitrd on dracut's host-only initrd: -m its modules, else its files.
        files = ["usr/lib/systemd/systemd-cryptsetup"]
        if units:
            files += ["usr/bin/systemd-tty-ask-password-agent", "usr/lib/systemd/system/systemd-ask-password-console.path",
                      "usr/lib/systemd/system/systemd-ask-password-console.service"]
        listing = "".join(f"-rw-r--r--   1 root     root          544 Aug 26 12:00 {f}\n" for f in files)
        (self.t / "listing").write_text(listing)
        exe(self.bin / "lsinitrd", f'#!/bin/sh\nif [ "$1" = -m ]; then printf "systemd\\nsystemd-cryptsetup\\ncrypt\\n"; '
                                   f'else cat {self.t}/listing; fi\n')
        if subprocess.run(["sed", "--version"], capture_output=True).returncode != 0:
            # BSD sed (the Mac's): its -i takes a suffix; the guest's is GNU's.
            exe(self.bin / "sed", '#!/bin/sh\nif [ "$1" = -i ]; then shift; exec /usr/bin/sed -i "" "$@"; fi\nexec /usr/bin/sed "$@"\n')
        body = s.replace("f=/etc/default/grub", f"f={grub}").replace("/boot/grub/grub.cfg", str(cfg))
        return cmd, grub, cfg, body

    def test_setup_script(self):
        cmd, grub, cfg, body = self.run_setup()
        self.assertTrue(body.startswith("HASH=") and "set -euo pipefail\n" in body)
        self.assertIn("chpasswd -e", body)
        self.assertIn("systemctl set-default multi-user.target", body)
        # Its GRUB part, on a copy of the installer's /etc/default/grub (as
        # grub_default_rewrite leaves it), twice: the farm's words once, after
        # the installer's.
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        kargs = "console=tty0 console=ttyS0,115200n8 plymouth.enable=0 rd.plymouth=0"
        self.assertEqual(grub.read_text().splitlines()[1], f"GRUB_CMDLINE_LINUX_DEFAULT='{cmd} {kargs}'")
        self.assertIn(f"splash {kargs}", cfg.read_text())
        self.assertIn("initrd modules: systemd systemd-cryptsetup crypt", r.stdout)
        self.assertNotIn("$6$salt", r.stdout + r.stderr)

    def test_setup_refuses_an_initrd_without_the_console_agent(self):
        _, grub, _, body = self.run_setup(units=False)
        before = grub.read_text()
        r = self.bash(body)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("has no systemd-ask-password-console", r.stdout)
        self.assertEqual(grub.read_text(), before)

    def test_kernel_words(self):
        """Lubuntu's initrd is dracut's: systemd-cryptsetup asks through
        systemd's agents.  The serial console is the last console=
        (/dev/console, where systemd-ask-password-console asks); Plymouth is
        off for plymouth-start.service (plymouth.enable=0) and for dracut's
        plymouth module (rd.plymouth=0), as mageia10-luks's guest has it."""
        kargs = re.search(r'^KARGS="(.*)"$', self.MAKE.read_text(), re.M).group(1).split()
        consoles = [k for k in kargs if k.startswith("console=")]
        self.assertEqual(consoles[-1], "console=ttyS0,115200n8")
        self.assertIn("plymouth.enable=0", kargs)
        self.assertIn("rd.plymouth=0", kargs)

    def test_console_boot_types_at_systemds_prompt(self):
        """console-boot.py's PROMPT takes systemd-ask-password-console's
        question (as KDE Linux's ttyS0 shows it), and the builder's check
        greps a word of it."""
        cb = (TESTVM / "console-boot.py").read_text()
        prompt = re.compile(eval(re.search(r"^PROMPT = re\.compile\((rb\".*\")\)$", cb, re.M).group(1)))
        ansi = re.compile(eval(re.search(r"^ANSI = re\.compile\((rb\".*\")\)$", cb, re.M).group(1)))
        line = ("\x1b[0;1;39m\U0001f510 Please enter passphrase for disk lubuntu_2604 (" + MAP +
                "): (press TAB for no echo) \x1b[0m").encode()
        self.assertTrue(prompt.search(ansi.sub(b"", b"[  OK  ] Started units.\r\n" + line)))
        self.assertIn("grep -aqi 'enter passphrase for disk' check-boot-serial.log", self.MAKE.read_text())
        self.assertIn(b"enter passphrase for disk", line.lower())

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(self.MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.access(self.MAKE, os.X_OK))
        for args, why in ((["lubuntu26", "/x", "/y", "/z"], "NAME is lubuntu2604"),
                          (["lubuntu2604", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["lubuntu2604"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)
        iso = self.t / "kubuntu-26.04.1-desktop-amd64.iso"
        iso.write_text("")
        r = subprocess.run([BASH, str(self.MAKE), "lubuntu2604", str(iso), "/y", "/z"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("the ISO should be lubuntu-26.04.1-desktop-amd64.iso", r.stderr)

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOLUBTEST --memory 4096"', text)
        # The serial the install disk had: debconf's grub-efi/install_devices
        # names the ESP as /dev/disk/by-id/virtio-BKOLUBTEST-part1.
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOLUBTEST ")
        self.assertIn("grub-efi/install_devices", TEXT)
        for f in ("console-passphrase", "uefi-vars.fd", "root-password", "id_ed25519", "vm-run-options",
                  "qemu-img snapshot -c fresh-install", "console-boot.py", "realworld/lubuntu-bootstrap-qemu.sh",
                  "LUBUNTU_GUEST=$name LUBUNTU_GUEST_SETUP=$work/setup.sh", 'ISO_NAME=lubuntu-26.04.1-desktop-amd64.iso'):
            self.assertIn(f, text)
        self.assertNotRegex(text, r"(?i)kubuntu(?!2604's)")

    def test_rebuild_one(self):
        one = TESTVM / "rebuild-one.sh"
        r = subprocess.run([BASH, str(one), "--inputs", "lubuntu2604"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]), (0, ["own lubuntu2604", "uses lubuntu2604-rescue"]), r.stderr)
        text = one.read_text()
        self.assertRegex(text, r"\nlubuntu2604\) cmd=\(asm \$T/make-lubuntu\.sh lubuntu2604 \"\$SRC/lubuntu-26\.04\.1-desktop-amd64\.iso\" "
                               r"\$IN/lubuntu2604-rescue/rescue-test\.img \"\$W\"\) ;;\n")
        self.assertRegex(text, r"\ncase \$G in [^\n]*\|lubuntu2604[|)]")

    def test_janitor_rule(self):
        rules = (TESTVM / "janitor-rules.tsv").read_text().splitlines()
        mine = [r.split("\t") for r in rules if r.startswith("/bkoscratch/lubuntu-wt\t")]
        self.assertEqual(len(mine), 1)
        self.assertEqual(mine[0][:6], ["/bkoscratch/lubuntu-wt", "parked", "days=30", "archive-then-delete", "attic", "*"])
        # Above the general /bkoscratch/*-wt rule (the first match decides).
        self.assertLess(rules.index("\t".join(mine[0])), [i for i, r in enumerate(rules) if r.startswith("/bkoscratch/*-wt\t")][0])


if __name__ == "__main__":
    unittest.main()
