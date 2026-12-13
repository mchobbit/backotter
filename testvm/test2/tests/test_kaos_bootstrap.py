"""kaos-bootstrap.sh (testvm/realworld: KaOS 2026.11 on the Thinkpad from the
rescue stick, laid out as KaOS's Calamares does "Erase disk" with "Encrypt
system": LUKS1, XFS, the ESP at /boot, Limine; docs/design/kaos.md) and its
QEMU rehearsal: the arguments, and the installer's rules as the script's own
functions run them from its text: the partition table, the fstab module's
SSD test, mount options, /etc/fstab and /etc/crypttab to the byte as the
fstab module's Python formats them, the limine module's command line, disk
and partition and limine.conf (also as evaluated from a module's syntax
tree), the one deviation (rd.luks.uuid= added to both entries), userkf5's lists, the settings.conf and module-config readers,
localecfg, keyboard, the users module's /etc/hosts, driver_cleanup's
removals, the root disk's modules from sysfs, the passphrase file's shape.
The rehearsal's BackShot1 phase: what it stages (`backshot1 stage`'s
scripts) and its boots.  GUEST_OUT: HoltTest1's kaos guest folder from a
virtio install, as ht1.sh reads one.  No root, no disk: the script stops at
its root check.  Runs on bash 3.2."""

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
    raise unittest.SkipTest("kaos-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "kaos-bootstrap.sh"
QEMU = TESTVM / "realworld" / "kaos-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
PY = shutil.which("python3")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID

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


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+|\"[^\"]*\")$", TEXT, re.M)
    assert m, f"no {name}= in kaos-bootstrap.sh"
    return m.group(1).strip('"')


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("ESP_START_MIB", "ESP_MIB", "ESP_NAME", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "mount_options", "fstab_line",
             "crypttab_line", "fstab_text", "crypttab_text", "dracutlukscfg_text", "limine_cmdline", "limine_disk_part",
             "limine_conf_text", "limine_rd_luks", "limine_conf_py", "userkf5_py", "settings_exec", "yaml_get", "yaml_list",
             "yaml_mentions", "mount_conf_options", "locale_gen_rewrite", "locale_conf_text", "vconsole_rewrite", "x11_keyboard_text",
             "default_keyboard_text", "hosts_text", "used_gfx_removals", "disk_modules", "image_kernels",
             "builtin_module", "has_module", "disk_need", "net_modules", "net_check", "initramfs_lacks", "dinit_service", "sshd_option", "inside", "stale_entries"]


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

    def file(self, text, suffix=""):
        with tempfile.NamedTemporaryFile("w", suffix=suffix, delete=False) as f:
            f.write(text)
        self.addCleanup(os.unlink, f.name)
        return f.name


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
        iso = "/mnt/bs1-backup/backshot1/kaos/KaOS-2026.11-x86_64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "thinkpad")
        self.accepted("BKOKAOSTEST", iso, "/mnt/bs1-backup/backshot1/keys", "kaostest")

    def test_bad_command_lines(self):
        iso, keys = "/x/k.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "thinkpad", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "thinkpad")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "Thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-thinkpad")
        self.refused("absolute paths", "S7XMNF0Y787118", "k.iso", keys, "thinkpad")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "thinkpad")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "4d55b45c585e83e701be5ba2df0d7dfb0c501f62c4f46d07810497c8a6006757")
        self.assertEqual(pinned("ISO_NAME"), "KaOS-2026.11-x86_64.iso")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("ESP_NAME")), ("2", "512", "KaOS"))
        self.assertEqual(pinned("LUKS_FORMAT"), "-s 512 --batch-mode --force-password --type luks1")
        self.assertEqual(pinned("INITRAMFS"), "/boot/initramfs-linux.img")
        self.assertEqual(pinned("FALLBACK"), "/boot/initramfs-linux-fallback.img")
        self.assertEqual(pinned("LIMINE_LABEL"), "KaOS with Limine Bootloader")
        self.assertEqual(pinned("LIMINE_LOADER"), "/limine/BOOTX64.EFI")
        self.assertEqual(pinned("UNPACK_SOURCE"), "/run/initramfs/live/kdeos/x86_64/root-image.sqfs")
        self.assertEqual(pinned("DEFAULT_GROUPS").split(),
                         ["users", "lp", "video", "network", "storage", "wheel", "audio", "lpadmin", "seat"])

    def test_exec_sequence(self):
        self.assertEqual(pinned("EXEC_SEQUENCE").split(), [
            "partition", "zfs", "mount", "unpackfs", "machineid", "localeq", "keyboard", "localecfg",
            "luksbootkeyfile", "luksopenswaphookcfg", "dracutlukscfg", "fstab", "zfshostid", "dracut", "usersq",
            "networkcfg", "grubconf", "userkf5", "driver_cleanup", "nonfree_drivers", "package_removal", "limine",
            "refind", "grub", "umount"])

    def test_commands(self):
        self.assertIn('live mkfs.fat -F32 -I "$ESP"', TEXT)
        self.assertIn('live cryptsetup $LUKS_FORMAT luksFormat --key-file=- "$ROOTP" <"$KEY"', TEXT)
        self.assertIn('live mkfs.xfs -f "/dev/mapper/$MAP"', TEXT)
        self.assertIn('in_root dracut -f --hostonly --no-hostonly-cmdline "$INITRAMFS" --no-early-microcode --zstd --kver "$kver"', TEXT)
        self.assertIn('live efibootmgr --create --disk "$ldisk" --part "$lpart" --label "$LIMINE_LABEL" --loader "$LIMINE_LOADER"', TEXT)
        self.assertIn('live sgdisk "--typecode=$lpart:EF00" "$ldisk"', TEXT)
        self.assertIn("in_root useradd -m -U -s /bin/bash -c", TEXT)
        # The passphrase only ever on cryptsetup's stdin.
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_stock_unlock_and_dinit(self):
        # A stock installer-made system: BackShot1's unlock comes later; no systemd.
        for word in ("keyscript", "unlock-key", "rd.luks.key", "systemctl enable", "GUEST"):
            self.assertNotIn(word, TEXT)
        self.assertIn('ln -s "../$1" "$T/etc/dinit.d/boot.d/$1"', TEXT)
        self.assertIn("echo BKO-KAOS-INSTALL-OK", TEXT)


class Layout(Base):
    def test_sfdisk_512(self):
        self.assertEqual(self.out("layout_sfdisk 512").splitlines(), [
            "label: gpt",
            'start=4096, size=1048576, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="KaOS"',
            "start=1052672, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096").splitlines()[1:], [
            'start=512, size=131072, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="KaOS"',
            "start=131584, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])


class Ssd(Base):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        for disk, rot in (("nvme0n1", "0"), ("sda", "0"), ("sdb", "1"), ("mmcblk0", "0")):
            q = Path(self.tmp.name, disk, "queue")
            q.mkdir(parents=True)
            (q / "rotational").write_text(rot + "\n")

    def test_disk_names(self):
        out = self.out("for p in /dev/nvme0n1p2 /dev/sda2 /dev/sdb12 /dev/mmcblk0p2 /dev/vda1; do fstab_module_disk $p; done")
        self.assertEqual(out.splitlines(), ["nvme0n1", "sda", "sdb", "mmcblk0", "vda"])

    def test_ssd(self):
        d = self.tmp.name
        out = self.out(f"for p in /dev/nvme0n1p2 /dev/sda2 /dev/sdb2 /dev/vda2; do disk_ssd {d} $(fstab_module_disk $p); done")
        self.assertEqual(out.splitlines(), ["yes", "yes", "no", "no"])

    def test_mount_options(self):
        out = self.out("for fs in efi xfs vfat btrfs btrfs_swap ext4; do echo \"$fs $(mount_options $fs)\"; done")
        self.assertEqual(out.splitlines(), ["efi defaults,umask=0077", "xfs defaults", "vfat defaults",
                                            "btrfs defaults,compress=zstd:1", "btrfs_swap defaults,noatime",
                                            "ext4 defaults"])


class Tabs(Base):
    def test_line_formats(self):
        self.assertEqual(self.out(f"fstab_line /dev/mapper/{MAP} / xfs defaults 1"),
                         fstab_py(f"/dev/mapper/{MAP}", "/", "xfs", "defaults", 1) + "\n")
        self.assertEqual(self.out("fstab_line UUID=ABCD-1234 /boot vfat defaults,umask=0077 2"),
                         fstab_py("UUID=ABCD-1234", "/boot", "vfat", "defaults,umask=0077", 2) + "\n")
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} none ''"),
                         crypttab_py(MAP, "UUID=" + UUID, "none", "") + "\n")
        self.assertTrue(self.out(f"crypttab_line {MAP} UUID={UUID} none ''").endswith("none \n"))

    def fstab(self, ssd):
        lines = [fstab_py("UUID=ABCD-1234", "/boot", "vfat", "defaults,umask=0077", 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "xfs", "defaults", 1)]
        if ssd == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        got = self.out(f"fstab_text ABCD-1234 {MAP} \"$(mount_options efi)\" \"$(mount_options xfs)\" {ssd}")
        self.assertEqual(got, FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))

    def test_fstab_ssd(self):
        self.fstab("yes")

    def test_fstab_hard_disk(self):
        self.fstab("no")

    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID}"),
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", "") + "\n")

    def test_dracutlukscfg(self):
        self.assertEqual(self.out("dracutlukscfg_text"), textwrap.dedent("""\
            # Configuration file automatically written by the Calamares system installer
            # (This file is written once at install time and should be safe to edit.)
            # Enables support for LUKS full disk encryption with single sign on from GRUB.

            # force installing /etc/crypttab even if hostonly="no"
            install_items+=" /etc/crypttab "
            """))


# A limine module's create_conf as KaOS's is shaped (strings and .format()s
# of the joined command line); the script evaluates the ISO's the same way.
LIMINE_MODULE = '''\
import os

def create_conf(uuid, conf_path, kernel_line):
    kernel_cmdline = " ".join(kernel_line)
    lines = [
        'timeout 10\\n',
        'default_entry: 1\\n',
        '\\n',
        '/KaOS 2026.11\\n',
        '    kernel_cmdline: {!s} rw\\n'.format(kernel_cmdline),
    ]
    with open(conf_path, "w") as f:
        for line in lines:
            f.write(line)
'''


class Limine(Base):
    CMD = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} resume=/dev/mapper/{MAP}"
    TOK = f"rd.luks.uuid={MAP}"

    def test_cmdline(self):
        self.assertEqual(self.out(f"limine_cmdline {UUID} {MAP}"), self.CMD + "\n")

    def test_disk_part(self):
        out = self.out("for d in /dev/nvme0n1p1 /dev/sda1 /dev/vda1 /dev/mmcblk0p1; do limine_disk_part $d; done")
        # The module's rule: the last character, the rest less one (two for NVMe).
        self.assertEqual(out.splitlines(), ["/dev/nvme0n1 1", "/dev/sda 1", "/dev/vda 1", "/dev/mmcblk0p 1"])

    def test_conf_text(self):
        lines = self.out(f"limine_conf_text '{self.CMD}'").splitlines()
        self.assertEqual(lines[:3], ["timeout 10", "default_entry: 1", "interface_branding_colour: c6a0f6"])
        self.assertIn("wallpaper: boot():/limine/wallpaper.jpg", lines)
        self.assertEqual([x for x in lines if x.startswith("/")], ["/KaOS 2026.11", "/KaOS 2026.11 Fallback"])
        self.assertEqual([x for x in lines if "module_path" in x],
                         ["    module_path: boot():/initramfs-linux.img", "    module_path: boot():/initramfs-linux-fallback.img"])
        self.assertEqual([x for x in lines if "kernel_cmdline" in x], [f"    kernel_cmdline: {self.CMD} rw"] * 2)
        self.assertEqual([x for x in lines if "kernel_path" in x], ["    kernel_path: boot():/vmlinuz-linux"] * 2)
        # EXTRA goes after each entry's "rw"; nothing else changes.
        extra = self.out(f"limine_conf_text '{self.CMD}' {self.TOK}").splitlines()
        self.assertEqual([x for x in extra if "kernel_cmdline" in x], [f"    kernel_cmdline: {self.CMD} rw {self.TOK}"] * 2)
        self.assertEqual([x for x in extra if "kernel_cmdline" not in x], [x for x in lines if "kernel_cmdline" not in x])

    def conf(self, text=None):
        return self.file(self.out(f"limine_conf_text '{self.CMD}'") if text is None else text, ".conf")

    def test_rd_luks_both_entries(self):
        f = self.conf()
        self.out(f"limine_rd_luks {f} {UUID}")
        self.assertEqual(Path(f).read_text(), self.out(f"limine_conf_text '{self.CMD}' {self.TOK}"))
        self.assertFalse(os.path.exists(f + ".rd-luks"))

    def test_rd_luks_idempotent(self):
        f = self.conf()
        self.out(f"limine_rd_luks {f} {UUID}")
        once = Path(f).read_text()
        self.out(f"limine_rd_luks {f} {UUID}")
        self.assertEqual(Path(f).read_text(), once)
        # One entry already with it: only the other is edited.
        stock = self.out(f"limine_conf_text '{self.CMD}'")
        half = stock.replace(f"{self.CMD} rw\n", f"{self.CMD} rw {self.TOK}\n", 1)
        self.assertNotEqual(half, stock)
        f = self.conf(half)
        self.out(f"limine_rd_luks {f} {UUID}")
        self.assertEqual(Path(f).read_text(), once)

    def refused(self, text, want, uuid=UUID):
        f = self.conf(text)
        rc, _, err = self.sh(f"limine_rd_luks {f} {uuid}")
        self.assertEqual(rc, 1, err)
        self.assertIn("can't add rd.luks.uuid= to", err)
        self.assertIn(want, err)
        self.assertEqual(Path(f).read_text(), text)
        self.assertFalse(os.path.exists(f + ".rd-luks"))

    def test_rd_luks_refuses(self):
        stock = self.out(f"limine_conf_text '{self.CMD}'")
        lines = stock.splitlines(keepends=True)
        one = "".join(lines[:lines.index("/KaOS 2026.11 Fallback\n")])
        self.refused(one, "1 kernel_cmdline lines, not 2")
        self.refused("".join(x for x in lines if "kernel_cmdline" not in x), "0 kernel_cmdline lines, not 2")
        self.refused(stock + f"    kernel_cmdline: {self.CMD} rw\n", "3 kernel_cmdline lines, not 2")
        self.refused(stock.replace(" rw\n", " ro\n"), 'entry 1 does not end in " rw"')
        self.refused(stock.replace(f" root=/dev/mapper/{MAP} ", " root=/dev/sda2 ", 1), f"entry 1 has no root=/dev/mapper/{MAP}")
        other = "11111111-4b5a-4968-8776-a5b4c3d2e1f0"
        self.refused(stock, f"entry 2 has no root=/dev/mapper/luks-{other}", other)

    @unittest.skipUnless(PY, "no python3")
    def test_limine_conf(self):
        # The script's limine_conf on a module that writes the stock
        # limine.conf: checked, then rd.luks.uuid= in both entries.
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        os.makedirs(f"{d}/m/limine")
        stock = self.out("limine_conf_text '{!s}'").splitlines()
        elts = "".join(f"        {(x + chr(10))!r}{'.format(kernel_cmdline)' if '{!s}' in x else ''},\n" for x in stock)
        Path(f"{d}/m/limine/main.py").write_text(
            "def create_conf(uuid, conf_path, kernel_line):\n    kernel_cmdline = ' '.join(kernel_line)\n"
            f"    lines = [\n{elts}    ]\n")
        body = f"live() {{ \"$@\"; }}\nW={d} MODS={d}/m\n" + function("limine_conf")
        self.out(body + f"limine_conf {UUID} {MAP}")
        self.assertEqual(Path(f"{d}/limine.conf").read_text(), self.out(f"limine_conf_text '{self.CMD}' {self.TOK}"))
        # A module whose limine.conf isn't the stock one stops it.
        m = Path(f"{d}/m/limine/main.py")
        m.write_text(m.read_text().replace("timeout 10", "timeout 5"))
        rc, _, err = self.sh(body + f"limine_conf {UUID} {MAP}")
        self.assertEqual(rc, 1)
        self.assertIn("writes another limine.conf than this script knows", err)

    @unittest.skipUnless(PY, "no python3")
    def test_conf_from_module(self):
        m = self.file(LIMINE_MODULE, ".py")
        self.assertEqual(self.out(f"limine_conf_py {m} '{self.CMD}' {PY}"),
                         f"timeout 10\ndefault_entry: 1\n\n/KaOS 2026.11\n    kernel_cmdline: {self.CMD} rw\n")

    @unittest.skipUnless(PY, "no python3")
    def test_conf_from_module_refuses_what_it_cannot_evaluate(self):
        m = self.file(LIMINE_MODULE.replace("'default_entry: 1\\n',", "'x {}'.format(uuid, 1),"), ".py")
        rc, _, err = self.sh(f"limine_conf_py {m} '{self.CMD}' {PY}")
        self.assertNotEqual(rc, 0)
        self.assertIn("can't evaluate", err)


USERKF5_MODULE = '''\
common_dirs = ["Desktop", ".config", ".config/autostart"]
distro_settings = [("kdeglobals", ".config/"), (".bashrc", ""), ("croeso.desktop", ".config/autostart/")]
def run():
    pass
'''

SETTINGS = """\
modules-search: [ local ]
sequence:
- show:
  - welcomeq
  - partition
- exec:
  - partition
  - mount    # a comment
  - unpackfs
- show:
  - finishedq
"""


class Readers(Base):
    @unittest.skipUnless(PY, "no python3")
    def test_userkf5(self):
        m = self.file(USERKF5_MODULE, ".py")
        self.assertEqual(self.out(f"userkf5_py {m} {PY}").splitlines(), [
            "dir Desktop", "dir .config", "dir .config/autostart",
            "file kdeglobals .config/", "file .bashrc .", "file croeso.desktop .config/autostart/"])

    def test_settings_exec(self):
        self.assertEqual(self.out(f"settings_exec {self.file(SETTINGS)}").split(), ["partition", "mount", "unpackfs"])

    def test_yaml(self):
        f = self.file(textwrap.dedent("""\
            # comment
            efi:
              mountPoint: "/boot"
              recommendedSize: 512MiB   # the ESP
              label: "KaOS"
            luksGeneration: luks1
            defaultGroups:
              - users
              - "wheel"
            user:
              shell: /bin/bash
            """))
        self.assertEqual(self.out(f"yaml_get {f} efi mountPoint; yaml_get {f} efi recommendedSize; yaml_get {f} efi label; "
                                  f"yaml_get {f} '' luksGeneration; yaml_get {f} user shell; yaml_list {f} defaultGroups").split(),
                         ["/boot", "512MiB", "KaOS", "luks1", "/bin/bash", "users", "wheel"])
        rc, _, _ = self.sh(f"yaml_get {f} '' nothere")
        self.assertNotEqual(rc, 0)
        rc, _, _ = self.sh(f"yaml_get {f} efi luksGeneration")
        self.assertNotEqual(rc, 0)

    def test_mount_conf(self):
        f = self.file(textwrap.dedent("""\
            extraMounts:
                - device: proc
                  fs: proc
                  mountPoint: /proc
            mountOptions:
                - filesystem: default
                  options: [ defaults ]
                - filesystem: efi
                  options: [ defaults, umask=0077 ]
                - filesystem: btrfs
                  options: [ defaults, compress=zstd:1 ]
            """))
        self.assertEqual(self.out(f"mount_conf_options {f}").splitlines(),
                         ["default defaults", "efi defaults,umask=0077", "btrfs defaults,compress=zstd:1"])

    def test_mount_conf_trailing_comment(self):
        f = self.file(textwrap.dedent("""\
            mountOptions:
                - filesystem: default   # everything else
                  options: [ defaults ]   # as the stock file
            """))
        self.assertEqual(self.out(f"mount_conf_options {f}").splitlines(), ["default defaults"])


def script_between(start, end):
    """The text of kaos-bootstrap.sh between START and the next END."""
    i = TEXT.index(start) + len(start)
    return TEXT[i:TEXT.index(end, i)]


# KaOS 2026.11's mount.conf (root-image.sqfs, /usr/share/calamares/modules),
# trimmed: ssdOptions and hddOptions only in its comments.
ISO_MOUNT_CONF = """\
# SPDX-License-Identifier: CC0-1.0
---
extraMounts:
    - device: proc
      fs: proc
      mountPoint: /proc
#   - If the mountOptions key is not present, "defaults" is used
#   ssdOptions - An array of mount options combined with options for ssds
#   hddOptions - An array of mount options combined with options for hdds
# mountOptions:
#    - filesystem: btrfs
#      options: [ defaults, noatime ]
#      ssdOptions: [ discard=async ]
#      hddOptions: [ autodefrag ]
mountOptions:
    - filesystem: default
      options: [ defaults ]
    - filesystem: efi
      options: [ defaults, umask=0077 ]
    - filesystem: btrfs
      options: [ defaults, compress=zstd:1 ]
    - filesystem: btrfs_swap
      options: [ defaults, noatime ]
"""


class ConfigChecks(Base):
    """The checks of the ISO's Calamares configs and module code that stop
    the run: what the stock files say in comments doesn't count, a real key
    or line does."""

    def mentions(self, ere, text):
        rc, _, err = self.sh(f"yaml_mentions {self.file(text)} '{ere}'")
        self.assertIn(rc, (0, 1), err)
        return rc == 0

    def test_ssd_hdd_options(self):
        ere = "(^|" + script_between("""! yaml_mentions "$c" '(^|""", "'")
        self.assertIn("(ssdOptions|hddOptions)", ere)
        self.assertFalse(self.mentions(ere, ISO_MOUNT_CONF))
        self.assertEqual(self.out(f"mount_conf_options {self.file(ISO_MOUNT_CONF)}").splitlines(),
                         ["default defaults", "efi defaults,umask=0077", "btrfs defaults,compress=zstd:1",
                          "btrfs_swap defaults,noatime"])
        xfs = "    - filesystem: xfs\n      options: [ defaults ]\n"
        self.assertTrue(self.mentions(ere, ISO_MOUNT_CONF + xfs + "      ssdOptions: [ discard ]\n"))
        self.assertTrue(self.mentions(ere, ISO_MOUNT_CONF + xfs + "      hddOptions:   [ x ]\n"))
        self.assertTrue(self.mentions(ere, ISO_MOUNT_CONF + "    - { filesystem: xfs, ssdOptions: [ discard ] }\n"))
        # In a trailing comment, or inside another key's name: not the key.
        self.assertFalse(self.mentions(ere, ISO_MOUNT_CONF.replace(
            "options: [ defaults ]\n", "options: [ defaults ]   # ssdOptions: [ discard ]\n", 1)))
        self.assertFalse(self.mentions(ere, ISO_MOUNT_CONF + xfs + "      oldssdOptions: [ x ]\n"))

    def test_partition_layout(self):
        ere = script_between("""! yaml_mentions "$c" '^(partitionLayout""", "'")
        ere = "^(partitionLayout" + ere
        stock = "luksGeneration: luks1\n# defaultPartitionTableType: msdos\n# partitionLayout:\n#     - name: rootfs\n"
        self.assertFalse(self.mentions(ere, stock))
        self.assertTrue(self.mentions(ere, stock + "partitionLayout:\n    - name: rootfs\n"))
        self.assertTrue(self.mentions(ere, stock + "defaultPartitionTableType: gpt\n"))

    def test_unpackfs_sources(self):
        cmd = script_between("""want "unpackfs.conf's sources" "$(""", """)" "$UNPACK_SOURCE\"""")
        f = self.file(textwrap.dedent("""\
            # unpack:
            #   -   source: "/path/to/filesystem.sqfs"
            unpack:
                -   source: "/run/initramfs/live/kdeos/x86_64/root-image.sqfs"   # the one image
                    sourcefs: "squashfs"
            """))
        self.assertEqual(self.out(f"c={f}; {cmd}").strip(), pinned("UNPACK_SOURCE"))

    def test_fstab_tmp_options(self):
        cmd = script_between("""want "fstab.conf tmpOptions.ssd" "$(""", """)" "tmpfs:true""")
        f = self.file(textwrap.dedent("""\
            ---
            # tmpOptions:
            #     ssd:
            #         tmpfs: false
            crypttabOptions: luks
            tmpOptions:
                default:
                    tmpfs: false
                    options: ""
                ssd:
                    tmpfs: true   # a tmpfs /tmp
                    options: "defaults,noatime,mode=1777"
            """))
        self.assertEqual(self.out(f"c={f}; {cmd}").strip(), "tmpfs:true options:defaults,noatime,mode=1777")

    def test_module_code(self):
        line = re.search(r"^has\(\) \{.*\}$", TEXT, re.M)
        self.assertTrue(line, "no has()")
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        os.makedirs(f"{d}/m/userkf5")
        Path(f"{d}/m/userkf5/main.py").write_text(
            "def run():\n"
            "    #shutil.copytree('/etc/skel/noctalia', '/home')\n"
            '    m = re.search("KAOS_\\d{8}", label);\n')
        pre = f"L={d}; MODS=/m\n{line.group(0)}\n"
        self.out(pre + """has userkf5 'm = re.search("KAOS_\\d{8}", label);'""")
        rc, _, err = self.sh(pre + "has userkf5 \"shutil.copytree('/etc/skel/noctalia'\"")
        self.assertNotEqual(rc, 0)
        self.assertIn("has no", err)

    def test_fallback_in_hook(self):
        cmd = script_between("\n", ' ||\n    die "the pacman hook\'s dracut-install makes no $FALLBACK')
        cmd = cmd[cmd.rindex("\n") + 1:]
        self.assertIn("ENVIRON", cmd)
        hook = "#!/bin/bash\nKERNEL_VERSION=7.2.15-1\n"
        fb = 'dracut -f --no-hostonly "/boot/initramfs-linux-fallback.img" --kver ${KERNEL_VERSION}\n'
        pre = f"FALLBACK={pinned('FALLBACK')}; SQ=/; "
        self.out(pre + f"HOOK={self.file(hook + fb)}; {cmd}")
        rc, _, _ = self.sh(pre + f"HOOK={self.file(hook + '# ' + fb)}; {cmd}")
        self.assertNotEqual(rc, 0)


LOCALE_GEN = """# This file lists locales that you wish to have built.
#
#de_DE.UTF-8 UTF-8
#en_GB.UTF-8 UTF-8
#en_US ISO-8859-1
#en_US.UTF-8 UTF-8
#fr_FR.UTF-8 UTF-8
"""


class Locale(Base):
    def test_locale_gen(self):
        f = self.file(LOCALE_GEN, ".gen")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n")

    def test_locale_conf(self):
        keys = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in keys))

    def test_vconsole(self):
        # The filesystem package's file, one with a KEYMAP, none at all.
        self.assertEqual(self.out(f"vconsole_rewrite {self.file('FONT=' + chr(10) + 'FONT_MAP=' + chr(10))} us"),
                         "FONT=\nFONT_MAP=\nKEYMAP=us\n")
        self.assertEqual(self.out(f"vconsole_rewrite {self.file('KEYMAP=de' + chr(10) + 'FONT=x' + chr(10))} us"),
                         "KEYMAP=us\nFONT=x\n")
        self.assertEqual(self.out("vconsole_rewrite /nonexistent/vconsole.conf us"), "KEYMAP=us\n")

    def test_keyboard_files(self):
        x = self.out("x11_keyboard_text us ''")
        self.assertIn('        Option "XkbLayout" "us"\n        Option "XkbVariant" ""\nEndSection\n', x)
        self.assertTrue(x.startswith("# Read and parsed by systemd-localed."))
        self.assertEqual(self.out("default_keyboard_text pc105 us ''"),
                         '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                         'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nBACKSPACE="guess"\n')

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text thinkpad"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  thinkpad\n")


class Hardware(Base):
    def test_used_gfx(self):
        self.assertEqual(self.out("used_gfx_removals i915").split(),
                         ["xf86-video-nouveau", "xf86-video-amdgpu", "xf86-video-ati", "xf86-video-vmware"])
        self.assertEqual(self.out("used_gfx_removals ''").split(),
                         ["xf86-video-intel", "xf86-video-nouveau", "xf86-video-amdgpu", "xf86-video-ati", "xf86-video-vmware"])
        self.assertEqual(self.out("used_gfx_removals 'amdgpu radeon'").split(),
                         ["xf86-video-intel", "xf86-video-nouveau", "xf86-video-vmware"])

    def test_disk_modules(self):
        t = Path(tempfile.mkdtemp(prefix="kaos-sys-"))
        self.addCleanup(shutil.rmtree, t, True)
        for m in ("nvme", "xhci_pci"):
            (t / "module" / m).mkdir(parents=True)
            (t / "drivers" / m).mkdir(parents=True)
            os.symlink(f"../../module/{m}", t / "drivers" / m / "module")
        ctrl = t / "devices/pci0000:00/0000:00:06.0/0000:01:00.0"
        dev = ctrl / "nvme/nvme0/nvme0n1"
        dev.mkdir(parents=True)
        os.symlink("../../../../drivers/nvme", ctrl / "driver")
        (t / "block/nvme0n1").mkdir(parents=True)
        os.symlink("../../devices/pci0000:00/0000:00:06.0/0000:01:00.0/nvme/nvme0", t / "block/nvme0n1/device")
        self.assertEqual(self.out(f"disk_modules {t}/block/nvme0n1/device").split(), ["nvme"])


class Drivers(Base):
    """The disk's and the network's drivers, by the stick's sysfs, against
    the installed kernel's modules directory.  The sysfs is x13's (2026-12-13):
    an NVMe disk behind a PCIe root port, whose driver pcieport is the
    built-in module pcieportdrv, in no modules.builtin; a USB cdc_ncm NIC."""

    BUILTIN = "kernel/drivers/nvme/host/nvme.ko\nkernel/drivers/nvme/host/nvme-core.ko\n"

    def tmp(self, prefix):
        t = Path(tempfile.mkdtemp(prefix=prefix))
        self.addCleanup(shutil.rmtree, t, True)
        return t

    def bind(self, t, dev, module, bus="pci"):
        (t / "module" / module).mkdir(parents=True, exist_ok=True)
        drv = t / "bus" / bus / "drivers" / module
        if not drv.exists():
            drv.mkdir(parents=True)
            os.symlink(t / "module" / module, drv / "module")
        dev.mkdir(parents=True, exist_ok=True)
        os.symlink(drv, dev / "driver")
        os.symlink(t / "bus" / bus, dev / "subsystem")

    def disk(self, controller="nvme", port="pcieportdrv"):
        t = self.tmp("kaos-sys-")
        root = t / "devices/pci0000:00/0000:00:1d.4"
        self.bind(t, root, port)
        self.bind(t, root / "0000:03:00.0", controller)
        (root / "0000:03:00.0/nvme/nvme0").mkdir(parents=True)
        (t / "block/nvme0n1").mkdir(parents=True)
        os.symlink(root / "0000:03:00.0/nvme/nvme0", t / "block/nvme0n1/device")
        return f"{t}/block/nvme0n1/device"

    def kernel(self, *kos, builtin=BUILTIN):
        t = self.tmp("kaos-mod-")
        (t / "modules.builtin").write_text(builtin)
        for k in kos:
            (t / "kernel" / k).parent.mkdir(parents=True, exist_ok=True)
            (t / "kernel" / k).write_text("")
        return t

    def test_has_module(self):
        k = self.kernel("drivers/md/dm-crypt.ko.zst", "fs/xfs/xfs.ko", "net/cdc_ncm.ko.xz")
        names = "nvme nvme_core dm_crypt dm-crypt xfs cdc-ncm crypt xf pcieportdrv"
        self.assertEqual(self.out(f"for m in {names}; do if has_module {k} $m; then echo $m; fi; done").split(),
                         ["nvme", "nvme_core", "dm_crypt", "dm-crypt", "xfs", "cdc-ncm"])

    def test_root_port_dropped(self):
        d = self.disk()
        self.assertEqual(self.out(f"disk_modules {d}").split(), ["nvme", "pcieportdrv"])
        self.assertEqual(self.out(f"disk_modules {d} own").split(), ["nvme"])
        rc, out, err = self.sh(f"disk_need {d} {self.kernel()}")
        self.assertEqual((rc, out), (0, "nvme\n"), err)
        self.assertIn("disk driver pcieportdrv: its kernel has no module of that name", err)
        self.assertNotIn("disk driver nvme", err)

    def test_ko_missing_from_the_image_still_reported(self):
        # Above the controller or not, a module the kernel has is kept, and
        # initramfs_lacks reports it when the image has no such file.
        k = self.kernel("drivers/pci/controller/vmd.ko.zst", "drivers/ata/ahci.ko.zst")
        need = self.out(f"disk_need {self.disk('ahci', 'vmd')} {k}").split()
        self.assertEqual(need, ["ahci", "vmd"])
        lacks = self.out(f"initramfs_lacks '' '' '' {MAP} {UUID} {k}/modules.builtin {' '.join(need)}").splitlines()
        self.assertEqual(lacks[-2:], ["ahci.ko", "vmd.ko"])

    def test_controller_without_a_module_stops(self):
        # Also with another name left (the port's), and with none at all.
        for k in (self.kernel("drivers/pci/pcieportdrv.ko", builtin=""), self.kernel(builtin="")):
            rc, out, err = self.sh(f"need=$(disk_need {self.disk()} {k}); echo went on")
            self.assertEqual((rc, out), (1, ""), err)
            self.assertIn("has no nvme, the disk's own driver", err)
        bare = self.tmp("kaos-sys-") / "devices/x"
        bare.mkdir(parents=True)
        rc, out, err = self.sh(f"need=$(disk_need {bare} {self.kernel()}); echo went on")
        self.assertEqual((rc, out), (1, ""), err)
        self.assertIn("no driver is known for the disk", err)

    def net(self, **ifaces):
        """SYS_NET with IFACE=(MODULE or None for no device, carrier)."""
        t = self.tmp("kaos-net-")
        for n, (module, carrier) in ifaces.items():
            c = t / "class/net" / n
            c.mkdir(parents=True)
            if carrier is not None:
                (c / "carrier").write_text(f"{carrier}\n")
            if module:
                self.bind(t, t / "devices" / n, module, "usb")
                os.symlink(t / "devices" / n, c / "device")
        (t / "class/net/bonding_masters").write_text("")
        return t / "class/net"

    def test_network_drivers(self):
        # lo and a bridge have no device; a port that is down (its carrier
        # unreadable, or 0) isn't what the machine is reached through.
        n = self.net(lo=(None, 1), br0=(None, 1), eth0=("cdc_ncm", 1), eth1=("r8169", 0), wlan0=("iwlwifi", None))
        self.assertEqual(self.out(f"net_modules {n}"), "eth0 cdc_ncm\n")
        self.assertIn("eth0's driver cdc_ncm is in", self.out(f"net_check {n} {self.kernel('net/usb/cdc_ncm.ko.zst')}"))
        rc, out, err = self.sh(f"net_check {n} {self.kernel()}; echo went on")
        self.assertEqual((rc, out), (1, ""), err)
        self.assertIn("has no cdc_ncm, the driver of eth0", err)
        v = self.net(lo=(None, 1), ens3=("virtio_net", 1))
        self.out(f"net_check {v} {self.kernel(builtin='kernel/drivers/net/virtio_net.ko' + chr(10))}")
        self.assertIn("no interface has a carrier", self.out(f"net_check {self.net(lo=(None, 1))} {self.kernel()}"))


class Image(Base):
    """The target's kernel and dinit services, read from a tree laid out as
    KaOS's packages lay it out (not usr-merged: linux's modules_install puts
    its modules in /lib/modules)."""

    def tree(self, moddirs=("lib/modules",), kver="6.18.3-1"):
        t = Path(tempfile.mkdtemp(prefix="kaos-root-"))
        self.addCleanup(shutil.rmtree, t, True)
        for m in moddirs:
            (t / m / kver / "kernel/drivers").mkdir(parents=True)
            (t / m / kver / "modules.builtin").write_text(
                "kernel/drivers/nvme/host/nvme.ko\nkernel/drivers/nvme/host/nvme-core.ko\nkernel/fs/ext4/ext4.ko\n")
            (t / m / f"extramodules-{kver[:4]}").mkdir()
        return t

    def test_kaos_layout(self):
        t = self.tree()
        self.assertEqual(self.out(f"image_kernels {t}"), "lib/modules 6.18.3-1\n")
        # The built-in lookup at the kernel image_kernels found.
        b = f"{t}/lib/modules/6.18.3-1/modules.builtin"
        self.assertEqual(self.out(f"for m in nvme nvme_core ext4 dm_crypt xfs nvm; do builtin_module {b} $m && echo $m; done; true").split(),
                         ["nvme", "nvme_core", "ext4"])

    def test_usr_merged_and_none(self):
        self.assertEqual(self.out(f"image_kernels {self.tree(('usr/lib/modules',))}"), "usr/lib/modules 6.18.3-1\n")
        self.assertEqual(self.out(f"image_kernels {self.tree(('lib/modules', 'usr/lib/modules'))}"), "lib/modules 6.18.3-1\n")
        empty = Path(tempfile.mkdtemp(prefix="kaos-root-"))
        self.addCleanup(shutil.rmtree, empty, True)
        self.assertEqual(self.out(f"image_kernels {empty}"), "")

    def test_two_kernels(self):
        t = self.tree()
        (t / "lib/modules/6.17.9-1/kernel").mkdir(parents=True)
        self.assertEqual(self.out(f"image_kernels {t}").split("\n")[:2], ["lib/modules 6.17.9-1", "lib/modules 6.18.3-1"])

    def test_dinit_service(self):
        t = self.tree()
        (t / "etc/dinit.d").mkdir(parents=True)
        (t / "usr/lib/dinit.d").mkdir(parents=True)
        (t / "etc/dinit.d/sshd").write_text("type = process\n")
        (t / "usr/lib/dinit.d/avahi").write_text("type = process\n")
        self.assertEqual(self.out(f"dinit_service {t} sshd"), "sshd\n")
        self.assertEqual(self.out(f"dinit_service {t} avahi-daemon avahi"), "avahi\n")
        self.assertEqual(self.sh(f"dinit_service {t} NetworkManager networkmanager")[0], 1)

    @unittest.skipUnless(subprocess.run(["realpath", "-m", "/x/y"], capture_output=True).returncode == 0,
                         "no realpath -m (GNU coreutils) here")
    def test_inside(self):
        t = self.tree()
        (t / "etc/ssh").mkdir(parents=True)
        (t / "etc/fstab").write_text("")
        os.symlink("../usr/lib/os-release", t / "etc/os-release")
        self.out(f"inside {t} etc/fstab etc/os-release etc/ssh/sshd_config.d/10-backshot1.conf etc/new etc/.")
        os.symlink("/etc/hosts", t / "etc/hosts")
        os.symlink("../../../../../../../../../../etc/crypttab", t / "etc/crypttab")
        os.symlink("/root", t / "root")
        for f in ("etc/hosts", "etc/crypttab", "root/.ssh/authorized_keys"):
            rc, out, err = self.sh(f"inside {t} etc/fstab {f}")
            self.assertEqual(rc, 1, f)
            self.assertIn(f"the image's /{f} leads out of the target", err)


class InitramfsCheck(Base):
    """What the script reads from both images after package_removal, as
    lsinitrd printed it for the QEMU rehearsal's images (KaOS 2026.11, dracut
    112, run kaos-wt-run3): cpio -tv's lines, the path last with no leading
    /; the host-only image's crypttab as 70crypt rewrites it
    (/dev/disk/by-uuid/), the fallback's the installer's."""

    LIST = textwrap.dedent("""\
        drwxr-xr-x  12 root     root            0 Dec 11 20:22 .
        -rw-------   1 root     root          103 Dec 11 20:22 etc/crypttab
        -rw-r--r--   1 root     root        36086 Nov  1 14:53 lib/modules/7.2.15-1/kernel/drivers/md/dm-crypt.ko.zst
        -rw-r--r--   1 root     root      1692365 Nov  1 14:53 lib/modules/7.2.15-1/kernel/fs/xfs/xfs.ko.zst
        -rw-r--r--   1 root     root        30000 Nov  1 14:53 lib/modules/7.2.15-1/kernel/drivers/block/virtio_blk.ko.zst
        -rwxr-xr-x   1 root     root       605160 Sep  7 14:31 usr/lib/libcryptsetup.so.12.11.0
        lrwxrwxrwx   1 root     root           24 Dec 11 20:22 usr/lib/libcryptsetup.so.12 -> libcryptsetup.so.12.11.0
        -rwxr-xr-x   1 root     root       230088 Sep  7 14:31 usr/sbin/cryptsetup
        """)
    MODS = "dracut modules:\nbash\ni18n\ncrypt\ncrypt-lib\ndm\nfs-lib\nkernel-modules\nrootfs-block\nbase\n"
    HOSTONLY_TAB = f"{MAP} /dev/disk/by-uuid/{UUID} none \n"
    FALLBACK_TAB = crypttab_py(MAP, "UUID=" + UUID, "none", "") + "\n"
    BUILTIN = "kernel/drivers/nvme/host/nvme.ko\nkernel/drivers/nvme/host/nvme-core.ko\n"

    def lacks(self, list_=LIST, mods=MODS, itab=HOSTONLY_TAB, need="nvme dm_crypt xfs virtio_blk"):
        files = [self.file(t) for t in (list_, mods, itab)]
        b = self.file(self.BUILTIN)
        return self.out(f'initramfs_lacks "$(cat {files[0]})" "$(cat {files[1]})" "$(cat {files[2]})" '
                        f"{MAP} {UUID} {b} {need}").splitlines()

    def test_both_images_pass(self):
        # The run3 failure: cryptsetup is there, after ls -l's fields.
        self.assertEqual(self.lacks(), [])
        self.assertEqual(self.lacks(itab=self.FALLBACK_TAB), [])
        self.assertEqual(self.lacks(list_=self.LIST.replace("usr/sbin/cryptsetup", "usr/bin/cryptsetup")), [])

    def test_what_is_missing(self):
        self.assertEqual(self.lacks(list_=self.LIST.replace("usr/sbin/cryptsetup", "usr/sbin/cryptsetup-ssh")),
                         ["cryptsetup"])
        self.assertEqual(self.lacks(list_=self.LIST.replace("usr/sbin/cryptsetup", "xusr/sbin/cryptsetup")),
                         ["cryptsetup"])
        self.assertEqual(self.lacks(mods=self.MODS.replace("crypt\n", "")), ["dracut's crypt module"])
        self.assertEqual(self.lacks(mods=self.MODS.replace("crypt\n", "systemd-crypt\n")), ["dracut's crypt module"])
        self.assertEqual(self.lacks(itab=""), ["the installer's crypttab entry"])
        self.assertEqual(self.lacks(itab=self.HOSTONLY_TAB.replace(UUID + " ", UUID + "0 ")),
                         ["the installer's crypttab entry"])
        self.assertEqual(self.lacks(itab=self.FALLBACK_TAB.replace("none", "/crypto_keyfile.bin")),
                         ["the installer's crypttab entry"])
        self.assertEqual(self.lacks(need="nvme dm_crypt xfs virtio_scsi ahci"), ["virtio_scsi.ko", "ahci.ko"])
        self.assertEqual(self.lacks(list_="", mods="", itab="", need="nvme"),
                         ["dracut's crypt module", "cryptsetup", "the installer's crypttab entry"])

    def test_script_uses_it(self):
        self.assertIn('need=$(disk_need "/sys/block/${DISK##*/}/device" "$T/$MODDIR/$kver")', TEXT)
        self.assertIn('lacks=$(initramfs_lacks "$list" "$mods" "$itab" "$MAP" "$LUKS_UUID" "$builtin" $need)', TEXT)
        self.assertNotIn("(^|/)usr/s?bin/cryptsetup", TEXT)


class Nvram(Base):
    EFI = ("BootCurrent: 0001\nBootOrder: 0003,0001,0000,0004\n"
           "Boot0000* KaOS with Limine Bootloader\tHD(1,GPT,11111111-2222-3333-4444-555555555555,0x1000,0x100000)/\\limine\\BOOTX64.EFI\n"
           "      dp: 04 01 2a 00\n"
           "Boot0001* BKO rescue\tHD(1,GPT,99999999-2222-3333-4444-555555555555,0x800,0x100000)/\\EFI\\BOOT\\BOOTX64.EFI\n"
           "Boot0003* Fedora\tHD(1,GPT,AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE,0x800,0x100000)/\\EFI\\fedora\\shimx64.efi\n"
           "Boot0004* KaOS with Limine Bootloader extra\tHD(1,GPT,77777777-2222-3333-4444-555555555555,0x800,0x1)/\\x.efi\n"
           "Boot0005* KaOS with Limine Bootloader HD(1,GPT,66666666-2222-3333-4444-555555555555,0x800,0x1)/\\limine\\BOOTX64.EFI\n")

    def test_stale(self):
        out = self.out("stale_entries 'KaOS with Limine Bootloader' aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee 0f0f0f0f-1111-2222-3333-444444444444",
                       stdin=self.EFI)
        self.assertEqual(out.splitlines(), ["0000\tKaOS with Limine Bootloader", "0003\tFedora",
                                            "0005\tKaOS with Limine Bootloader HD(1,GPT,66666666-2222-3333-4444-555555555555,0x800,0x1)/\\limine\\BOOTX64.EFI"])
        self.assertEqual(self.out("stale_entries 'KaOS with Limine Bootloader'", stdin="BootOrder: 0001\n"), "")


# `sshd -T` in the new system (rehearsal 4's KaOS 2026.11 root-image,
# OpenSSH_10.6p2, its stock sshd_config, ssh-keygen -A's host keys; read in
# a chroot of root-image on copland, 2026-12-11), trimmed: exit 0, nothing
# on stderr, 98 lines, the keywords as sshd_config spells them.
SSHD_T = """\
Port 22
AddressFamily any
ListenAddress [::]:22
ListenAddress 0.0.0.0:22
UsePAM yes
PAMServiceName sshd
LoginGraceTime 120
MaxAuthTries 6
UnusedConnectionTimeout none
PermitRootLogin prohibit-password
IgnoreRhosts yes
HostbasedAuthentication no
PubkeyAuthentication yes
KerberosAuthentication no
PasswordAuthentication yes
KbdInteractiveAuthentication yes
WarnWeakCrypto true
PidFile /run/sshd.pid
SshdSessionPath /usr/lib/ssh/sshd-session
SshdAuthPath /usr/lib/ssh/sshd-auth
AuthorizedKeysFile .ssh/authorized_keys
HostKey /etc/ssh/ssh_host_ed25519_key
Subsystem sftp /usr/lib/ssh/sftp-server
PubkeyAuthOptions none max-pk-ok:6
"""


class SshdT(Base):
    """The SSH step's check of `sshd -T`, run as the script has it with
    in_root printing a recorded output: root by key only and public keys
    on, whatever case the keywords come in; anything else refused.
    Rehearsal 4 stopped here: the check wanted `permitrootlogin` in lower
    case, and OpenSSH 10.6p2 prints `PermitRootLogin`."""

    BLOCK = script_between("in_root ssh-keygen -A >/dev/null\n", "# dinit_enable NAME")

    def check(self, text, rc=0):
        f = self.file(text)
        return self.sh(f"in_root() {{ cat {f}; return {rc}; }}\n" + self.BLOCK)

    def test_kaos_output_passes(self):
        self.assertIn("sshd_option PermitRootLogin", self.BLOCK)
        rc, out, err = self.check(SSHD_T)
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, "sshd -T: PermitRootLogin prohibit-password, PubkeyAuthentication yes\n")
        self.assertEqual(self.out(f"sshd_option permitrootlogin <{self.file(SSHD_T)}"), "prohibit-password\n")
        self.assertEqual(self.out(f"sshd_option PubkeyAuthOptions <{self.file(SSHD_T)}"), "none max-pk-ok:6\n")

    def test_other_spellings_pass(self):
        # Older OpenSSH's lower case, the old name, a CR, a warning mixed in by 2>&1.
        for t in (SSHD_T.lower(), SSHD_T.replace("prohibit-password", "without-password"),
                  SSHD_T.replace("\n", "\r\n"),
                  "/etc/ssh/sshd_config line 3: Deprecated option PermitRootLogin\n" + SSHD_T):
            rc, _, err = self.check(t)
            self.assertEqual(rc, 0, err)

    def test_refused(self):
        for t, why in ((SSHD_T.replace("PermitRootLogin prohibit-password", "PermitRootLogin yes"),
                        'PermitRootLogin "yes"'),
                       (SSHD_T.replace("PermitRootLogin prohibit-password\n", ""), 'PermitRootLogin ""'),
                       (SSHD_T + "PermitRootLogin yes\n", 'PermitRootLogin "prohibit-password yes"'),
                       (SSHD_T.replace("PermitRootLogin prohibit-password", "PermitRootLogin forced-commands-only"),
                        'PermitRootLogin "forced-commands-only"'),
                       (SSHD_T.replace("PubkeyAuthentication yes", "PubkeyAuthentication no"),
                        'PubkeyAuthentication "no", not yes'),
                       (SSHD_T.replace("PubkeyAuthentication yes\n", ""), 'PubkeyAuthentication "", not yes')):
            rc, _, err = self.check(t)
            self.assertEqual(rc, 1, why)
            self.assertIn(f"sshd -T says {why}", err)
        rc, _, err = self.check("sshd: no hostkeys available -- exiting.\n", rc=1)
        self.assertEqual(rc, 1)
        self.assertIn("sshd -T fails on the new system: sshd: no hostkeys available", err)


class Order(unittest.TestCase):
    """What only the ISO can tell is checked before the disk is erased; the
    firmware's entry is made last."""

    def test_checks_before_the_erase(self):
        erase = TEXT.index('step "erasing $DISK')
        for want in ('kern=$(image_kernels "$SQ")', '$SQ/boot/limine/BOOTX64.EFI', 'S=$FALLBACK awk',
                     'readlink "$SQ/usr/sbin/init"', 'dinit_service "$SQ" sshd', 'dinit_service "$SQ" avahi-daemon avahi',
                     'dinit_service "$SQ" NetworkManager networkmanager', '[[ -d $SQ/etc/dinit.d/boot.d ]]',
                     'in_sq sh -c "command -v $t"', 'limine_conf 00000000-0000-4000-8000-000000000000 luks-00000000',
                     'need=$(disk_need "/sys/block/${DISK##*/}/device" "$SQ/$MODDIR/$kver")',
                     'has_module "$SQ/$MODDIR/$kver" "$m" || die', 'net_check /sys/class/net "$SQ/$MODDIR/$kver"',
                     'old_partuuids=$(lsblk -rno PARTUUID "$DISK"'):
            self.assertLess(TEXT.index(want), erase, want)
        self.assertNotIn("usr/lib/modules/$kver", TEXT)
        self.assertIn("builtin=$T/$MODDIR/$kver/modules.builtin", TEXT)

    def test_nvram_last(self):
        create = TEXT.index("live efibootmgr --create")
        for want in ('limine_conf "$LUKS_UUID" "$MAP"', 'cat "$W/limine.conf" >"$T/boot/limine/limine.conf"',
                     'rw rd\\.luks\\.uuid=$MAP" "$T/boot/limine/limine.conf"',
                     'live sgdisk "--typecode=$lpart:EF00"', 'live efibootmgr -q -b "$n" -B'):
            self.assertLess(TEXT.index(want), create, want)

    def test_closed_before_the_trap_goes(self):
        tail = TEXT[TEXT.index('step "unmounting"'):]
        self.assertLess(tail.index('still_mounted "/dev/mapper/$MAP" "$ESP"'), tail.index('cryptsetup close "$MAP"'))
        self.assertLess(tail.index('cryptsetup close "$MAP"'), tail.index("trap - EXIT"))


class Passphrase(Base):
    def check(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        rc, out, err = self.sh(f"check_passphrase {f.name}; echo good")
        return rc, out + err

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 512, b"~!@#$%^&*()_+ {}"):
            self.assertEqual(self.check(p), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"short", "8 to 512"), (b"x" * 513, "8 to 512"), (b"abcdefgh\n", "ends with a newline"),
                        (b"abcd\nefgh", "newline or CR"), (b"abcd\refgh", "newline or CR"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII"),
                        (b"abcd\x00efgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("kaos-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_executable(self):
        for s in (SCRIPT, QEMU):
            self.assertTrue(os.access(s, os.X_OK), s.name)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: kaos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/kaos", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("kaos-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-KAOS-INSTALL-OK", QTEXT)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOKAOSTEST HOST=kaostest$")
        self.assertRegex(QTEXT, r"(?m)^PORT=\$\{4:-2997\}$")


class RehearsalBs1(unittest.TestCase):
    """The rehearsal's BackShot1 phases, as text: the fake mybig512, the
    scripts `backshot1 stage` puts on the drive, the boots."""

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
        self.assertIn("BACKUP_LABEL=mybig512", (BS1 / "thinkpad.conf").read_text())

    def test_boots(self):
        for want in ("vm rescue rescue", "vm kaos drive", "vm kaos-drive drive", "vm kaos-nodrive\n",
                     "adopt\n", "bs1-verify --unlock", "UNLOCK=drive", "UNLOCK=attended",
                     "no_leak /etc /root /var/log /boot", "dinitctl status boot"):
            self.assertIn(want, QTEXT)
        self.assertNotIn("systemctl is-system-running", QTEXT)
        # The drive boot types nothing and runs only for a family other than A.
        drive = QTEXT[QTEXT.index("vm kaos-drive drive"):QTEXT.index("vm kaos-nodrive")]
        self.assertNotIn("typer ", drive)
        self.assertIn('if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT && $family != A ]]; then\n    echo "== kaos-drive', QTEXT)

    def test_checks_the_deviation(self):
        # kaos-bootstrap.sh's one deviation (docs/design/kaos.md): rd.luks.uuid=
        # in both of limine.conf's entries, and on the booted command line.
        self.assertIn('resume=/dev/mapper/luks-$u rw rd.luks.uuid=luks-$u" /boot/limine/limine.conf)" = 2', QTEXT)
        self.assertIn('test "$(grep -c "^    kernel_cmdline: " /boot/limine/limine.conf)" = 2', QTEXT)
        booted = QTEXT[QTEXT.index("booted() {"):QTEXT.index("\n}\n", QTEXT.index("booted() {"))]
        self.assertIn("</proc/cmdline | grep -qxF rd.luks.uuid=luks-$uuid", booted)
        self.assertIn('The one deviation from the installer in the installed system', TEXT)



HT1 = TESTVM / "holttest1d" / "ht1.sh"
VMRUN = TESTVM / "vm-run"


class GuestOut(unittest.TestCase):
    """GUEST_OUT=DIR: the rehearsal's install on a virtio disk, made into
    HoltTest1's guest folder (docs/design/kaos.md "HoltTest guest")."""

    def qsh(self, body, env=None):
        script = "set -euo pipefail\n" + "".join(function(f, QTEXT) for f in ("die", "target_dev", "guest_out_ok", "guest_dir")) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={**os.environ, **(env or {})})
        return r.returncode, r.stdout, r.stderr

    def tmp(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        return Path(d)

    def test_target_dev(self):
        self.assertEqual(self.qsh("target_dev nvme")[1], "nvme0n1 /dev/nvme0n1p2\n")
        self.assertEqual(self.qsh("target_dev virtio")[1], "vda /dev/vda2\n")
        self.assertEqual(self.qsh("target_dev sata")[0], 1)

    def test_guest_out_ok(self):
        d = self.tmp()
        self.assertEqual(self.qsh(f"guest_out_ok {d}/kaos")[0], 0)
        for bad, why in (("Kaos", "plain guest name"), ("-kaos", "plain guest name"), ("ka os", "plain guest name")):
            rc, _, err = self.qsh(f"guest_out_ok '{d}/{bad}'")
            self.assertEqual(rc, 1, bad)
            self.assertIn(why, err)
        (d / "kaos").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/kaos")
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)
        (d / "kaos").rmdir()
        (d / "kaos.part").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/kaos")
        self.assertEqual(rc, 1)
        self.assertIn("kaos.part is left", err)

    def test_guest_dir(self):
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        # qemu-img convert -O qcow2 SRC DST, as a copy that says it ran.
        (bin_ / "qemu-img").write_text('#!/bin/sh\n[ "$1 $2 $3" = "convert -O qcow2" ] || exit 9\ncp "$4" "$5" && echo converted >>"$5"\n')
        (bin_ / "qemu-img").chmod(0o755)
        (d / "internal.qcow2").write_text("disk\n")
        (d / "vars.fd").write_bytes(b"\0vars")
        keys = d / "keys"
        keys.mkdir()
        (keys / "id_ed25519").write_text("private\n")
        (keys / "id_ed25519.pub").write_text("ssh-ed25519 AAAA kaos\n")
        (keys / "disk-passphrase").write_bytes(b"abc123def456ghi789jkl012")
        out = d / "vms" / "kaos"
        body = f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} {keys}/disk-passphrase {out}"
        env = {"PATH": f"{bin_}:{os.environ['PATH']}"}
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 0, err)
        self.assertEqual(sorted(p.name for p in out.iterdir()),
                         ["id_ed25519", "id_ed25519.pub", "kaos.qcow2", "luks-passphrase", "uefi-vars.fd", "vm-run-options"])
        self.assertFalse((d / "vms" / "kaos.part").exists())
        self.assertEqual((out / "kaos.qcow2").read_text(), "disk\nconverted\n")
        self.assertEqual((out / "uefi-vars.fd").read_bytes(), b"\0vars")
        self.assertEqual((out / "vm-run-options").read_text(), "--uefi --no-secure-boot\n")
        self.assertEqual((out / "luks-passphrase").read_bytes(), b"abc123def456ghi789jkl012")
        for f, mode in (("luks-passphrase", 0o600), ("id_ed25519", 0o600), ("id_ed25519.pub", 0o644), ("uefi-vars.fd", 0o644)):
            self.assertEqual((out / f).stat().st_mode & 0o777, mode, f)
        # Never over a guest that is there.
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)

    def test_guest_dir_failure_leaves_no_guest(self):
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        (bin_ / "qemu-img").write_text("#!/bin/sh\nexit 1\n")
        (bin_ / "qemu-img").chmod(0o755)
        rc, _, _ = self.qsh(f"guest_dir {d}/none {d}/none {d} {d}/none {d}/kaos", {"PATH": f"{bin_}:{os.environ['PATH']}"})
        self.assertNotEqual(rc, 0)
        self.assertFalse((d / "kaos").exists())

    def run_qemu(self, env, out):
        r = subprocess.run([BASH, str(QEMU), "/nonexistent.img", "/nonexistent.iso", str(out)], capture_output=True, text=True,
                           timeout=30, env={**os.environ, **env})
        self.assertFalse(out.exists(), "WORK_DIR made before the arguments were checked")
        return r

    def test_script_refuses_before_making_anything(self):
        d = self.tmp()
        r = self.run_qemu({"GUEST_OUT": str(d / "kaos"), "TARGET_BUS": "nvme"}, d / "w")
        self.assertEqual(r.returncode, 1)
        self.assertIn("GUEST_OUT needs TARGET_BUS=virtio", r.stderr)
        r = self.run_qemu({"TARGET_BUS": "sata"}, d / "w")
        self.assertEqual(r.returncode, 1)
        self.assertIn("TARGET_BUS=sata: nvme or virtio", r.stderr)
        (d / "kaos").mkdir()
        r = self.run_qemu({"GUEST_OUT": str(d / "kaos")}, d / "w")
        self.assertEqual(r.returncode, 1)
        self.assertIn("exists already", r.stderr)
        # Past those checks it stops at the missing image, WORK_DIR made.
        r = subprocess.run([BASH, str(QEMU), "/nonexistent.img", "/nonexistent.iso", str(d / "w")], capture_output=True,
                           text=True, timeout=30, env={**os.environ, "GUEST_OUT": str(d / "kaos2")})
        self.assertEqual(r.returncode, 1)
        self.assertIn("no /nonexistent.img or /nonexistent.iso", r.stderr)

    def test_bus_and_firmware(self):
        self.assertIn('TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}', QTEXT)
        vm = function("vm", QTEXT)
        # The NVMe behind a root port at a fixed slot, as x13's, in every boot.
        self.assertIn('nvme) d+=(-device "pcie-root-port,id=diskport,bus=pcie.0,addr=0x10,chassis=1,slot=1"\n', vm)
        self.assertIn('-device "nvme,drive=internal,serial=$SERIAL,bus=diskport,addr=0x0") ;;', vm)
        self.assertIn("grep -q '^disk driver pcieportdrv: its kernel has no module of that name' \"$W/bootstrap.log\"", QTEXT)
        self.assertIn("echo \"disk driver $m: its kernel has no module of that name", TEXT)
        self.assertIn('virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;', vm)
        # The guest's firmware is vm-run --uefi --no-secure-boot's, its store
        # the one the rehearsal copies: no SMM, no secure flash.
        self.assertIn('[[ -z $GUEST_OUT ]] || fw=(-machine q35,hpet=off -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")', vm)
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"', QTEXT)
        vr = VMRUN.read_text()
        self.assertIn("        code=OVMF_CODE_4M.fd vars=OVMF_VARS_4M.fd\n", vr)
        self.assertIn("        args+=(-machine q35)\n", vr)
        # The rehearsal's own firmware is unchanged.
        self.assertIn("file=$OVMF/OVMF_CODE_4M.secboot.fd", vm)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOKAOSTEST HOST=kaostest$")

    def test_boots(self):
        # The guest's boot has no drive and no BackShot1; the rehearsal's
        # boots are as they were.
        self.assertIn("        vm kaos\n    else\n", QTEXT)
        self.assertIn("        vm kaos drive\n", QTEXT)
        self.assertIn('        if [[ -z $GUEST_OUT ]]; then\n            echo "== kaos: BackShot1\'s bs1-adopt, twice"\n            adopt\n', QTEXT)
        self.assertIn("if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT && $family != A ]]; then\n", QTEXT)
        self.assertIn("if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then\n    echo \"== kaos-nodrive", QTEXT)
        # The folder only after every check, from the disk and the store
        # that boot powered off with.
        g = QTEXT[QTEXT.index('    echo "== guest: $GUEST_OUT"'):]
        self.assertIn('((${#fails[@]})) ||\n', g)
        self.assertIn('check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1', g)
        self.assertIn('kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }', function("vm_off", QTEXT))
        self.assertIn('guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"', g)
        self.assertLess(QTEXT.index('vm_off root "$OFF"'), QTEXT.index('guest_dir "$INTERNAL"'))
        # /tmp's tmpfs as the installer decides it: by the disk's rotational flag.
        self.assertIn('[[ $(on backotter "cat /sys/block/$TDEV/queue/rotational" 2>/dev/null) == 0 ]] || ssd=no', QTEXT)

    def test_ht1_reads_this_folder(self):
        # ht1.sh's guest folder, W/vms/GUEST: the files guest_dir makes.
        ht1 = HT1.read_text()
        for want in ('imgs=("$W/vms/$G/$G.qcow2")', "gkey=$W/vms/$G/id_ed25519", 'read -ra o < "$W/vms/$G/vm-run-options"',
                     "GVARS=${GVFROM:-$W/vms/$G/uefi-vars.fd}", "luks-passphrase", '" ${fw[*]} " == *" --no-secure-boot "*'):
            self.assertIn(want, ht1)
        gpass = re.search(r"^gpass=\"\"; for f in ([^;]*); do", ht1, re.M)
        self.assertTrue(gpass)
        self.assertIn("luks-passphrase", gpass.group(1).split())
        # A luks-passphrase is typed on the guest's keyboard (Plymouth's
        # way; dracut's prompt is on the screen too).
        self.assertIn("elif [[ ${CONSOLE_KEY:-} == */luks-passphrase ]]; then", ht1)


if __name__ == "__main__":
    unittest.main()
