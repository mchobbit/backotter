"""kubuntu-bootstrap.sh (testvm/realworld: Kubuntu 26.04.1 on the A100,
the Lenovo A100, from the rescue stick, laid out as Kubuntu's Calamares does
"Erase disk" with "Encrypt system" and btrfs) and its QEMU rehearsal: the
arguments, and the installer's rules as the script's own functions run them
from its text: the partition table, the two modules' SSD tests (the mount
module's NVMe slip), mount options, /etc/fstab and /etc/crypttab to the
byte as the fstab module's Python formats them, GRUB's command line and the
grubcfg module's rewrite of /etc/default/grub, localecfg's locale.gen and
locale.conf, the users module's /etc/hosts, the passphrase file's shape.
The rehearsal's BackShot1 phase: what it stages (`backshot1 stage`'s
scripts), and bs1-luks's family D on the installer's own crypttab (its
"luks-UUID UUID=UUID none " line, no options and a trailing space) in a fake
root, against what the rehearsal then checks on the guest (want_crypttab,
want_record).  No root, no disk: the script stops at its root check.  Only
that bs1-luks run needs bash 4 (it is skipped without one); the rest runs
on bash 3.2."""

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
    raise unittest.SkipTest("kubuntu-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "kubuntu-bootstrap.sh"
QEMU = TESTVM / "realworld" / "kubuntu-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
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
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in kubuntu-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "BOOT_MIB", "BOOT_NAME", "ROOT_NAME", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "mount_module_disk", "fstab_module_disk", "disk_ssd",
             "mount_options", "fstab_line", "crypttab_line", "fstab_text", "crypttab_text", "grub_cmdline",
             "grub_default_params", "grub_default_rewrite", "locale_gen_rewrite", "locale_conf_text", "hosts_text"]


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
        iso = "/mnt/bs1-backup/backshot1/kubuntu/kubuntu-26.04.1-desktop-amd64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOKUBTEST", iso, "/mnt/bs1-backup/backshot1/keys", "kubtest")

    def test_bad_command_lines(self):
        iso, keys = "/x/k.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "k.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "831e4d4bb85098339ba43d3502cd6619b27e76daf37246a084cd68a6413090b8")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("BOOT_MIB")), ("2", "300", "4096"))
        self.assertEqual((pinned("BOOT_NAME"), pinned("ROOT_NAME")), ("kubuntu_boot", "kubuntu_2604"))
        self.assertEqual(pinned("SWAP_FILE_MIB"), "512")
        self.assertEqual(pinned("EFI_ID"), "ubuntu")

    def test_kpmcore_commands(self):
        self.assertIn("cryptsetup --use-random --key-size 512 --hash sha512 --batch-mode --force-password --type luks2", TEXT)
        self.assertIn('live mkfs.fat -F32 -I "$ESP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "$BOOTP"', TEXT)
        self.assertIn('live mkfs.btrfs --force "/dev/mapper/$MAP"', TEXT)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force", TEXT)
        # The passphrase only ever on cryptsetup's stdin.
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_family_d_hook(self):
        # A stock installer-made system: BackShot1's unlock comes later.
        self.assertNotIn("keyscript=", TEXT.replace("keyscript=/bin/cat", ""))
        self.assertNotIn("unlock-key", TEXT)


class Layout(Base):
    def test_sfdisk_512(self):
        self.assertEqual(self.out("layout_sfdisk 512").splitlines(), [
            "label: gpt",
            "start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            'start=618496, size=8388608, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="kubuntu_boot"',
            'start=9007104, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="kubuntu_2604"'])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096").splitlines()[1:], [
            "start=512, size=76800, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            'start=77312, size=1048576, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="kubuntu_boot"',
            'start=1125888, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="kubuntu_2604"'])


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
        # The mount module looks for nvme0n1p and takes the NVMe for a hard
        # disk; the fstab module finds nvme0n1, an SSD.
        out = self.out(f"d={self.tmp.name}; p=/dev/nvme0n1p3; "
                       "echo \"$(disk_ssd $d $(mount_module_disk $p)) $(disk_ssd $d $(fstab_module_disk $p))\"")
        self.assertEqual(out, "no yes\n")

    def test_sata(self):
        d = self.tmp.name
        out = self.out(f"for p in /dev/sda3 /dev/sdb3; do echo \"$(disk_ssd {d} $(mount_module_disk $p)) "
                       f"$(disk_ssd {d} $(fstab_module_disk $p))\"; done")
        self.assertEqual(out.splitlines(), ["yes yes", "no no"])

    def test_mount_options(self):
        out = self.out("for fs in btrfs ext4 efi vfat btrfs_swap; do for s in yes no; do "
                       "echo \"$fs $s $(mount_options $fs $s)\"; done; done")
        self.assertEqual(out.splitlines(), [
            "btrfs yes defaults,noatime,autodefrag,discard,compress=lzo",
            "btrfs no defaults,noatime,autodefrag",
            "ext4 yes discard", "ext4 no defaults",
            "efi yes defaults", "efi no defaults",
            "vfat yes defaults", "vfat no defaults",
            "btrfs_swap yes defaults", "btrfs_swap no defaults"])


class Tabs(Base):
    def test_line_formats(self):
        self.assertEqual(self.out(f"fstab_line /dev/mapper/{MAP} /home btrfs subvol=/@home,defaults 0"),
                         fstab_py(f"/dev/mapper/{MAP}", "/home", "btrfs", "subvol=/@home,defaults", 0) + "\n")
        self.assertEqual(self.out("fstab_line UUID=ABCD-1234 /boot/efi vfat defaults 2"),
                         fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2) + "\n")
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} none ''"),
                         crypttab_py(MAP, "UUID=" + UUID, "none", "") + "\n")
        self.assertTrue(self.out(f"crypttab_line {MAP} UUID={UUID} none ''").endswith("none \n"))

    def fstab(self, ssd_mount, ssd_fstab):
        root = "defaults,noatime,autodefrag" + (",discard,compress=lzo" if ssd_mount == "yes" else "")
        boot = "discard" if ssd_mount == "yes" else "defaults"
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                 fstab_py("UUID=" + "b" * 8 + "-1111-2222-3333-" + "c" * 12, "/boot", "ext4", boot, 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "btrfs", "subvol=/@," + root, 0),
                 fstab_py(f"/dev/mapper/{MAP}", "/home", "btrfs", "subvol=/@home," + root, 0),
                 fstab_py(f"/dev/mapper/{MAP}", "/swap", "btrfs", "subvol=/@swap,defaults", 0),
                 fstab_py("/swap/swapfile", "swap", "swap", "defaults", 0)]
        if ssd_fstab == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        want = FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines)
        got = self.out(f"o=$(mount_options btrfs {ssd_mount}); b=$(mount_options ext4 {ssd_mount}); "
                       f"e=$(mount_options efi {ssd_mount}); "
                       f"fstab_text ABCD-1234 {'b' * 8}-1111-2222-3333-{'c' * 12} {MAP} \"$o\" \"$b\" \"$e\" {ssd_fstab}")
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


GRUB_IMAGE = """# If you change this file or any /etc/default/grub.d/*.cfg file,
# run 'update-grub' afterwards to update /boot/grub/grub.cfg.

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

    def test_cmdline_initramfs_tools(self):
        self.f.write_text(GRUB_IMAGE)
        out = self.out(f"grub_cmdline {UUID} {MAP} yes no $(grub_default_params {self.f})")
        self.assertEqual(out, f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash\n")

    def test_cmdline_dracut_and_extras(self):
        out = self.out(f"grub_cmdline {UUID} {MAP} no yes quiet splash resume=/dev/x nomodeset rd.luks.uuid=zz")
        self.assertEqual(out, f"quiet rd.luks.uuid={UUID} nomodeset\n")

    def test_params(self):
        self.f.write_text("GRUB_CMDLINE_LINUX_DEFAULT='quiet  splash nomodeset'\n#GRUB_CMDLINE_LINUX_DEFAULT=\"x\"\n")
        self.assertEqual(self.out(f"grub_default_params {self.f}").split(), ["quiet", "splash", "nomodeset"])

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
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash"
        got = self.out(f"grub_default_rewrite {self.f} '{cmd}' Kubuntu")
        want = self.rewrite_py(GRUB_IMAGE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{cmd}'", "GRUB_DISTRIBUTOR": "'Kubuntu'"})
        self.assertEqual(got, want)
        self.assertIn("GRUB_DISTRIBUTOR='Kubuntu'\n", got)
        self.assertIn("#GRUB_TERMINAL=console\n", got)
        self.assertNotIn("CRYPTODISK", got)

    def test_rewrite_appends_and_savedefault(self):
        text = "#GRUB_DISTRIBUTOR=x\nGRUB_DISTRIBUTOR=y\nGRUB_SAVEDEFAULT=true\n"
        self.f.write_text(text)
        got = self.out(f"grub_default_rewrite {self.f} 'quiet' Kubuntu")
        want = self.rewrite_py(text, {"GRUB_SAVEDEFAULT": "false", "GRUB_CMDLINE_LINUX_DEFAULT": "'quiet'",
                                      "GRUB_DISTRIBUTOR": "'Kubuntu'"})
        self.assertEqual(got, want)


LOCALE_GEN = """# This file lists locales that you wish to have built.
#
# de_DE.UTF-8 UTF-8
# en_GB.UTF-8 UTF-8
# en_US ISO-8859-1
# en_US.UTF-8 UTF-8
# fr_FR.UTF-8 UTF-8
"""


class Locale(Base):
    def test_locale_gen(self):
        with tempfile.NamedTemporaryFile("w", suffix=".gen", delete=False) as f:
            f.write(LOCALE_GEN)
        self.addCleanup(os.unlink, f.name)
        self.assertEqual(self.out(f"locale_gen_rewrite {f.name} en_US.UTF-8"),
                         LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n")
        # Another locale: it and en_US.UTF-8, each once.
        self.assertEqual(self.out(f"locale_gen_rewrite {f.name} fr_FR.UTF-8"),
                         LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\nfr_FR.UTF-8 UTF-8\n")

    def test_locale_gen_already_enabled(self):
        with tempfile.NamedTemporaryFile("w", suffix=".gen", delete=False) as f:
            f.write("en_US.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\n")
        self.addCleanup(os.unlink, f.name)
        self.assertEqual(self.out(f"locale_gen_rewrite {f.name} en_US.UTF-8"),
                         "en_US.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\n\n###\n#\n# Locales enabled by Calamares\n")

    def test_locale_conf(self):
        keys = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in keys))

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
                        (b"abcd\nefgh", "newline or CR"), (b"abcd\refgh", "newline or CR"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII"),
                        (b"abcd\x00efgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("kubuntu-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: kubuntu-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        q = QEMU.read_text()
        self.assertIn("backshot1/kubuntu", q)
        self.assertIn("backshot1/keys", q)
        self.assertIn("kubuntu-bootstrap.sh $SERIAL", q)
        self.assertIn("BKO-KUBUNTU-INSTALL-OK", q)
        self.assertIn("BKO-KUBUNTU-INSTALL-OK", TEXT)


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
        self.assertIn('"$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"', QTEXT)

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)
        self.assertNotIn("mkfs.ext4", QTEXT)

    def test_four_boots(self):
        for want in ("vm rescue rescue", "vm kubuntu drive", "vm kubuntu-drive drive", "vm kubuntu-nodrive\n",
                     "adopt kubuntu\n", "bs1-verify --unlock", "UNLOCK=drive", "UNLOCK=attended",
                     "no_leak /etc /root /var/log /boot"):
            self.assertIn(want, QTEXT)
        # The drive boot types nothing; the nodrive one waits out the keyscript first.
        drive = QTEXT[QTEXT.index("vm kubuntu-drive drive"):QTEXT.index("vm kubuntu-nodrive")]
        self.assertNotIn("typer ", drive)
        delays = re.search(r"^    typer kubuntu-nodrive ((?:\d+ ?)+)$", QTEXT, re.M)
        self.assertTrue(delays)
        self.assertGreaterEqual(min(int(d) for d in delays.group(1).split()), 60)

    def test_record_fields(self):
        r = subprocess.run([BASH, "-c", f"BIG=mybig512\n{function('want_record', QTEXT)}want_record {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, f"family=D generator=initramfs-tools volumes={MAP}:{UUID}:D label=mybig512 "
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


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class AdoptFamilyD(unittest.TestCase):
    """bs1-luks's luks_adopt, rerun and luks_off on a fake Kubuntu 26.04.1 as
    kubuntu-bootstrap.sh leaves it: systemd, initramfs-tools, the root's
    LUKS2 volume luks-UUID opened by cryptroot, and the installer's crypttab
    (crypttab_text: its comments, then "luks-UUID UUID=UUID none " with no
    options).  Family D: BackShot1's keyscript as the line's only option,
    the key field none kept; the rehearsal's want_crypttab and want_record
    are what this writes."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="kub-adopt-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.bin = t / "bin"
        self.bin.mkdir()
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cretpassphrase")
        for d in ("boot", "etc/initramfs-tools/hooks"):
            (t / d).mkdir(parents=True)
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/vmlinuz-7.0.0-28-generic root=/dev/mapper/{MAP} ro quiet "
                                        f"cryptdevice=UUID={UUID}:{MAP} splash\n")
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
        # The remade image: the keyscript and the record when the line in
        # crypttab gives cryptroot the keyscript (its hook copies it).
        rel = str(t).lstrip("/")
        exe(self.bin / "lsinitramfs", textwrap.dedent(f"""\
            #!/bin/sh
            echo usr/lib/modules/7.0.0-28-generic/kernel/drivers/usb/storage/usb-storage.ko.zst
            if grep -q "keyscript={t}/usr/local/lib/backshot1/unlock-key" "{t}/crypttab"; then
                echo "{rel}/usr/local/lib/backshot1/unlock-key"
                echo "{rel}/etc/backshot1/luks-unlock"
            fi
            """))

    def adopt(self, what="luks_adopt"):
        t = self.t
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_ITH_HOOK="{t}/etc/initramfs-tools/hooks/backshot1" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOKUBTEST
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo initramfs-tools; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p3 {UUID} {MAP}"; }}
            lk_early() {{ [[ $1 == {MAP} ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{t}/boot/initrd.img-7.0.0-28-generic"; }}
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
        ks = f"{t}/usr/local/lib/backshot1/unlock-key"
        out = self.adopt()
        self.assertIn(f"family D (initramfs: initramfs-tools): {MAP}:{UUID}:D", out)
        # crypttab: the comments as they were, the line as the rehearsal
        # wants it (but the fake root's keyscript path).
        want = self.rehearsal(f"want_crypttab {UUID}").replace("/usr/local/lib/backshot1/unlock-key", ks)
        self.assertEqual(want, f"{MAP}\tUUID={UUID}\tnone\tkeyscript={ks}\n")
        self.assertEqual((t / "crypttab").read_text(), CRYPTTAB_HEADER + "\n" + want)
        self.assertEqual((t / f"etc/backshot1/orig/{str(t / 'crypttab').replace('/', '%')}").read_text(), self.tab)
        # The record, read as the rehearsal reads it on the guest.
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        r = subprocess.run([BASH, "-c", f'. "{t}/etc/backshot1/luks-unlock" && {fields}'], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.rehearsal(f"want_record {UUID}"))
        self.assertEqual(Path(ks).read_text(), (BS1 / "bs1-unlock-key").read_text())
        hook = (t / "etc/initramfs-tools/hooks/backshot1").read_text()
        self.assertIn("manual_add_modules", hook)
        self.assertRegex(hook, r"for m in [^;]*\bxfs\b")
        self.assertEqual(self.remakes(), 1)

        out = self.adopt()
        self.assertIn(f"{MAP}:{UUID}:D", out)
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.remakes(), 1)
        self.assertEqual((t / "crypttab").read_text(), CRYPTTAB_HEADER + "\n" + want)

        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab, "--luks-off brings the installer's line back, its space too")
        self.assertFalse(Path(ks).exists())
        self.assertFalse((t / "etc/initramfs-tools/hooks/backshot1").exists())
        self.assertFalse((t / "etc/backshot1").exists())
        self.assertEqual(self.remakes(), 2)

    def test_crypttab_line_as_bs1_luks_reads_it(self):
        # The installer's line has three fields: key none, options none.
        script = f'. "{BS1}/bs1-luks"; lk_tab_line "$1" {MAP} /dev/nvme0n1p3 {UUID}'
        r = subprocess.run([BASH4, "-c", script, "x", str(self.t / "crypttab")], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "none -\n"), r.stderr)


class Guest(unittest.TestCase):
    """The kubuntu2604 farm guest: make-kubuntu.sh around the rehearsal's
    KUBUNTU_GUEST mode, which a rehearsal never enters (its QEMU line, its
    checks and its boots stay as they were); the guest's own hardware (a
    virtio disk, OVMF without Secure Boot), its stop before BackShot1's
    adopt, the first boot's setup script (the serial console after the
    installer's GRUB words), rebuild-one.sh's recipe.  kubuntu-bootstrap.sh
    itself has no guest case."""

    MAKE = TESTVM / "make-kubuntu.sh"
    HEAD = re.compile(r"^SERIAL=BKOKUBTEST.*?^fi\n", re.M | re.S)

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="kub-guest-"))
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
        env = {"KUBUNTU_GUEST": guest, "KUBUNTU_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        r = self.bash(f"""W={self.t} OVMF=/o PORT=2991 INTERNAL=/i.qcow2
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
        self.assertEqual(names, "kubtest nvme0n1 40G")
        self.assertIn("nvme,drive=internal,serial=BKOKUBTEST", self.opts(argv, "-device"))
        self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
        self.assertIn("driver=cfi.pflash01,property=secure,value=on", self.opts(argv, "-global"))
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", self.opts(argv, "-drive"))

    def test_guest_hardware(self):
        names, argv = self.qemu_argv("kubuntu2604")
        self.assertEqual(names, "kubuntu2604 vda 32G")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOKUBTEST", dev)
        self.assertNotIn("nvme,drive=internal,serial=BKOKUBTEST", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", dev)
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", self.opts(argv, "-drive"))
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The first boot: the disk alone.
        _, argv = self.qemu_argv("kubuntu2604", "")
        self.assertEqual([d for d in self.opts(argv, "-device") if d.startswith("usb-storage")], [])

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"KUBUNTU_GUEST=kubuntu2604\n{self.HEAD.search(QTEXT).group(0)}")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("KUBUNTU_GUEST needs KUBUNTU_GUEST_SETUP", r.stderr)

    def test_guest_mode_stops_before_adopt_and_the_later_boots(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$KUBUNTU_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm kubuntu-drive drive"))
        self.assertLess(stop, QTEXT.index("vm kubuntu-nodrive\n"))
        # adopt runs only outside guest mode, in the same boot.
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== kubuntu: BackShot1's bs1-adopt, twice\"\n            adopt kubuntu\n", block)
        self.assertIn('"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}"', QTEXT)
        self.assertIn('qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"', QTEXT)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "ttyS0", "plymouth.enable"):
            self.assertNotIn(word, TEXT)

    def setup_script(self):
        text = self.MAKE.read_text()
        consts = "".join(re.search(rf"^{n}=.*\n", text, re.M).group(0) for n in ("USERNAME", "KARGS"))
        r = self.bash(consts + function("setup_script", text) + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_setup_script(self):
        s = self.setup_script()
        self.assertTrue(s.startswith("HASH=") and "set -euo pipefail\n" in s)
        self.assertIn("chpasswd -e", s)
        self.assertIn("systemctl set-default multi-user.target", s)
        # Its GRUB part, on a copy of the installer's /etc/default/grub (as
        # grub_default_rewrite leaves it), twice: the farm's words once, after
        # the installer's.
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash"
        grub = self.t / "grub"
        grub.write_text(f"GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT='{cmd}'\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_DISTRIBUTOR='Kubuntu'\n")
        cfg = self.t / "grub.cfg"
        for f in ("rm", "systemctl", "id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", "#!/bin/sh\ncat >/dev/null\n")
        exe(self.bin / "update-grub", f"#!/bin/sh\nsed -n \"s/^GRUB_CMDLINE_LINUX_DEFAULT='\\(.*\\)'$/  linux \\/vmlinuz \\1/p\" {grub} >{cfg}\n")
        if subprocess.run(["sed", "--version"], capture_output=True).returncode != 0:
            # BSD sed (the Mac's): its -i takes a suffix; the guest's is GNU's.
            exe(self.bin / "sed", '#!/bin/sh\nif [ "$1" = -i ]; then shift; exec /usr/bin/sed -i "" "$@"; fi\nexec /usr/bin/sed "$@"\n')
        body = s.replace("f=/etc/default/grub", f"f={grub}").replace("/boot/grub/grub.cfg", str(cfg))
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        want = f"GRUB_CMDLINE_LINUX_DEFAULT='{cmd} console=tty0 console=ttyS0,115200n8 plymouth.enable=0'"
        self.assertEqual(grub.read_text().splitlines()[1], want)
        self.assertIn("splash console=tty0 console=ttyS0,115200n8 plymouth.enable=0", cfg.read_text())
        self.assertNotIn("$6$salt", r.stdout + r.stderr)

    def test_plymouth_off_after_splash(self):
        """initramfs-tools' plymouth script (Ubuntu's, as on the ISO): the last
        of splash and plymouth.enable=0 wins, so the farm's words go after."""
        script = textwrap.dedent("""\
            SPLASH=false
            for ARGUMENT in $CMDLINE; do
                case "${ARGUMENT}" in
                    splash*) SPLASH=true ;;
                    nosplash*|plymouth.enable=0) SPLASH=false ;;
                esac
            done
            echo $SPLASH""")
        kargs = re.search(r'^KARGS="(.*)"$', self.MAKE.read_text(), re.M).group(1)
        r = self.bash(script, {"CMDLINE": f"quiet splash {kargs}"})
        self.assertEqual(r.stdout.strip(), "false")
        self.assertTrue(kargs.split()[-2].startswith("console=ttyS0"))

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(self.MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        for args, why in ((["kubuntu26", "/x", "/y", "/z"], "NAME is kubuntu2604"),
                          (["kubuntu2604", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["kubuntu2604"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOKUBTEST --memory 4096"', text)
        # The serial the install disk had: debconf's grub-efi/install_devices
        # names the ESP as /dev/disk/by-id/virtio-BKOKUBTEST-part1.
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOKUBTEST ")
        for f in ("console-passphrase", "uefi-vars.fd", "root-password", "id_ed25519", "vm-run-options",
                  "qemu-img snapshot -c fresh-install", "console-boot.py", "please unlock disk luks-"):
            self.assertIn(f, text)

    def test_rebuild_one(self):
        one = TESTVM / "rebuild-one.sh"
        r = subprocess.run([BASH, str(one), "--inputs", "kubuntu2604"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]), (0, ["own kubuntu2604", "uses kubuntu2604-rescue"]), r.stderr)
        text = one.read_text()
        self.assertRegex(text, r"\nkubuntu2604\) cmd=\(asm \$T/make-kubuntu\.sh kubuntu2604 \"\$SRC/kubuntu-26\.04\.1-desktop-amd64\.iso\" "
                               r"\$IN/kubuntu2604-rescue/rescue-test\.img \"\$W\"\) ;;\n")
        self.assertRegex(text, r"\ncase \$G in [^\n]*\|kubuntu2604[|)]")


if __name__ == "__main__":
    unittest.main()
