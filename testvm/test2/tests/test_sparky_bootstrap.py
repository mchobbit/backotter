"""sparky-bootstrap.sh (testvm/realworld: SparkyLinux 8.4 Xfce on the
A100, from the rescue stick, laid out as Sparky's
Calamares 3.3.14 does "Erase disk" with "Encrypt system") and its QEMU
rehearsal: the arguments, the pins, and the installer's rules as the
script's own functions run them from its text: the partition table
(doAutopartition's end, no 4 KiB alignment in 3.3.14), /etc/fstab and
/etc/crypttab to the byte as the fstab module's Python formats them,
sparkyhooks' gsub of crypttab's key field, GRUB's command line and the
grubcfg module's rewrite of the image's /etc/default/grub
(GRUB_ENABLE_CRYPTODISK=y), localecfg's locale.gen, the keyboard module's
files, the displaymanager module's lightdm autologin, the users module's
/etc/hosts, the process modules' in-chroot scripts, settings.conf's exec
sequence, the passphrase file's shape.  The rehearsal: what it stages
(`backshot1 stage`'s scripts), its three boots, family A (attended) as
bs1-luks and backshot1 have it, and bs1-luks's luks_adopt on a fake root
as the bootstrap leaves it.  The farm guest: make-sparky.sh around the
rehearsal's SPARKY_GUEST mode.  No root, no disk: the script stops at its root
check.  Runs on bash 3.2 (the luks_adopt test: bash 4)."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("sparky-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "sparky-bootstrap.sh"
QEMU = TESTVM / "realworld" / "sparky-bootstrap-qemu.sh"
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

OPTIONS = "luks,discard,keyscript=/bin/cat"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in sparky-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"$', TEXT, re.M)
    assert m, f"no {name}=\"...\" in sparky-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "GPT_OVERHEAD", "ESP_NAME", "ROOT_NAME", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "fstab_line",
             "crypttab_line", "fstab_text", "crypttab_text", "sparky_crypttab_fix", "grub_cmdline",
             "grub_default_params", "grub_default_rewrite", "locale_gen_rewrite", "locale_conf_text",
             "keyboard_default_text", "vconsole_rewrite", "x11_keyboard_text", "lightdm_autologin_rewrite",
             "hosts_text", "exec_sequence", "process_script", "sparkyfix_script"]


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

    def tmpfile(self, text):
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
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
        iso = "/mnt/bs1-backup/backshot1/sparky/sparkylinux-8.4-x86_64-xfce.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOSPKTEST", iso, "/mnt/bs1-backup/backshot1/keys", "spktest")

    def test_bad_command_lines(self):
        iso, keys = "/x/s.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "s.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "7103af4d18741842202fca3cbe838855c51724d66563931c24522c0437796537")
        self.assertEqual(pinned("ISO_BYTES"), "2089811968")
        self.assertEqual(pinned("ISO_NAME"), "sparkylinux-8.4-x86_64-xfce.iso")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("GPT_OVERHEAD")), ("2", "300", "67"))
        self.assertEqual((pinned("ESP_NAME"), pinned("ROOT_NAME")), ("EFI", "root"))
        self.assertEqual(pinned("KEYFILE_BYTES"), "2048")
        self.assertEqual(pinned("CRYPTTAB_OPTIONS"), OPTIONS)
        self.assertEqual(pinned("KVER"), "6.12.101+deb13-amd64")

    def test_efi_id_is_the_branding(self):
        # The branding's bootloaderEntryName, "Sparky": nothing to sanitize.
        self.assertEqual(pinned("DISTRIBUTOR"), "Sparky")
        self.assertEqual(pinned("EFI_ID"), "Sparky")

    def test_installer_lists(self):
        self.assertEqual(quoted("GROUPS_WANTED").split(),
                         ["users", "wheel", "audio", "bluetooth", "cdrom", "dialout", "dip", "floppy", "lpadmin",
                          "netdev", "plugdev", "scanner", "sudo", "video", "users"])
        self.assertEqual(pinned("AUTOLOGIN_GROUP"), "autologin")

    def test_installer_sums(self):
        sums = re.search(r'^INSTALLER_SUMS="\n(.*?)^"$', TEXT, re.M | re.S).group(1).splitlines()
        files = [line.split()[1] for line in sums]
        self.assertEqual(len(files), len(set(files)))
        for line in sums:
            self.assertRegex(line, r"^[0-9a-f]{64} usr/(share/calamares|lib/x86_64-linux-gnu/calamares/modules)/\S+$")
        for f in ("settings.conf", "modules/partition.conf", "modules/fstab.conf", "modules/users.conf",
                  "grubefiinstall/bootloader-eficonfig", "sparkyhooks/sparkyhooks", "securebootinstall/secure-boot-install",
                  "securebootfix/secure-boot-fix", "initramfscfg/encrypt_hook", "grubcfg/main.py", "bootloader/main.py",
                  "displaymanager/main.py", "unpackfs/main.py", "fstab/main.py"):
            self.assertTrue(any(x.endswith("/" + f) for x in files), f)
        self.assertIn("efe8d35991df57154a4abfd5a793d2515ced5e9ff4c702f2f606f99c512d1d27 usr/share/calamares/modules/partition.conf", sums)
        self.assertIn('[[ $got == "$want" ]] || die', TEXT)

    def test_kpmcore_and_module_commands(self):
        self.assertIn('live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$ROOTP" <"$KEY"', TEXT)
        self.assertIn('live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"', TEXT)
        self.assertIn('live mkfs.fat -F32 -I -v "$ESP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "/dev/mapper/$MAP"', TEXT)
        self.assertIn('cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"', TEXT)
        self.assertIn("in_root dd if=/dev/urandom of=/crypto_keyfile.bin bs=512 count=4", TEXT)
        self.assertIn("in_root chmod g-rwx,o-rwx /crypto_keyfile.bin", TEXT)
        self.assertIn("live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/", TEXT)
        self.assertIn('live systemd-machine-id-setup --root="$TL"', TEXT)
        self.assertIn("in_root apt-get --purge -q -y remove 'sparky-backup-*' 'live-*' calamares", TEXT)
        self.assertIn("in_root apt-get --purge -q -y autoremove", TEXT)
        self.assertIn("in_root update-initramfs -k all -c -t", TEXT)
        self.assertIn("printf 'UMASK=0077\\n' >\"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf\"", TEXT)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force", TEXT)
        self.assertIn("in_root grub-mkconfig -o /boot/grub/grub.cfg", TEXT)
        self.assertIn('in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"', TEXT)
        self.assertIn("printf '%%wheel ALL=(ALL) ALL\\n'", TEXT)
        self.assertIn('live sed -i -e "s/^.*user-session=.*/user-session=xfce/"', TEXT)
        self.assertIn('cp "$W"/iso/offline/* "$T/debs/"', TEXT)
        self.assertIn('cp "$W"/iso/offlinesigned/* "$T/debs/"', TEXT)
        self.assertIn("compgen -G '/sys/firmware/efi/efivars/SecureBoot-*'", TEXT)

    def test_exec_order(self):
        # The exec sequence's order: grubefiinstall before packages, then
        # luksbootkeyfile, sparkyhooks, securebootinstall, initramfscfg,
        # initramfs, grubcfg, bootloader, securebootfix.
        order = ["# --- unpackfs", "# --- machineid", "# --- fstab", "# --- users", "# --- displaymanager",
                 "# --- grubefiinstall", "# --- packages", "# --- luksbootkeyfile", "# --- sparkyhooks",
                 "# --- securebootinstall", "# --- initramfscfg", "# --- grubcfg", "# --- bootloader",
                 "# --- securebootfix", "# --- BackShot1's SSH"]
        at = [TEXT.index(o) for o in order]
        self.assertEqual(at, sorted(at))
        code = TEXT.index("# --- Arguments")
        cmds = ["in_root /tmp/efi-install", "apt-get --purge -q -y remove", "luksAddKey", "sparky_crypttab_fix \"$T/etc/crypttab.bak\"",
                "in_root /tmp/signed-install", "update-initramfs -k all -c -t", "grub_default_rewrite \"$GRUB_DEFAULTS\"",
                "in_root grub-install", "grub-mkconfig -o", "apt-get -y -q install"]
        at = [TEXT.index(c, code) for c in cmds]
        self.assertEqual(at, sorted(at))

    def test_passphrase_only_on_stdin(self):
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: nothing of BackShot1's unlock.
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("unlock-key", "rd.luks.key", "cryptomount -k", "bs1-"):
            self.assertNotIn(word, code)

    def test_grub_probe_comes_back(self):
        # The process modules' stub stands in for grub-probe only while their
        # dpkg runs: back after each, and on a failure (cleanup).
        self.assertEqual(TEXT.count("\nprobe_stub\n") + TEXT.count("\n    probe_stub\n"), 2)
        self.assertEqual(TEXT.count("\nprobe_back\n") + TEXT.count("\n    probe_back\n"), 2)
        self.assertIn('mv -T "$T/usr/sbin/grub-probe.bak" "$T/usr/sbin/grub-probe"', function("cleanup"))
        self.assertIn('echo "exit 0" >"$T/usr/sbin/grub-probe"', function("probe_stub"))


class Layout(Base):
    @staticmethod
    def want(lss, total):
        mib = 1048576 // lss
        last = total - 67
        s2 = (2 + 300) * mib
        return ["label: gpt",
                f'start={2 * mib}, size={300 * mib}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
                f'start={s2}, size={last - s2 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"']

    def test_sfdisk_512(self):
        # The rehearsal's 40 GiB disk, and the A100's 512 GB one.
        for total in (83886080, 1000215216, 1000215215):
            got = self.out(f"layout_sfdisk 512 {total}").splitlines()
            self.assertEqual(got, self.want(512, total))
            m = re.search(r"start=(\d+), size=(\d+)", got[2])
            end = int(m.group(1)) + int(m.group(2)) - 1
            self.assertEqual(end, total - 67, "3.3.14: no 4 KiB end alignment")
            self.assertLessEqual(end, total - 34, "inside GPT's last usable sector")
        self.assertEqual(self.out("layout_sfdisk 512 83886080").splitlines()[1:], [
            'start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            'start=618496, size=83267518, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"'])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096 10485760").splitlines(), self.want(4096, 10485760))
        self.assertEqual(self.out("layout_sfdisk 4096 10485760").splitlines()[1:], [
            'start=512, size=76800, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            'start=77312, size=10408382, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"'])

    def test_rehearsal_checks_the_esp(self):
        self.assertIn("/sys/class/block/'\"$ESPP\"'/start)\" = 4096", QTEXT)
        self.assertIn("/sys/class/block/'\"$ESPP\"'/size)\" = 614400", QTEXT)


class Ssd(Base):
    def test_fstab_module_disk(self):
        out = self.out("for p in /dev/nvme0n1p2 /dev/sda2 /dev/sdb12 /dev/mmcblk0p2 /dev/vda1; do fstab_module_disk $p; done")
        self.assertEqual(out.splitlines(), ["nvme0n1", "sda", "sdb", "mmcblk0", "vda"])

    def test_disk_ssd(self):
        with tempfile.TemporaryDirectory() as d:
            for disk, rot in (("nvme0n1", "0"), ("sda", "1")):
                q = Path(d, disk, "queue")
                q.mkdir(parents=True)
                (q / "rotational").write_text(rot + "\n")
            self.assertEqual(self.out(f"disk_ssd {d} nvme0n1; disk_ssd {d} sda; disk_ssd {d} vdz").split(), ["yes", "no", "no"])


class Tabs(Base):
    def test_line_formats(self):
        self.assertEqual(self.out(f"fstab_line /dev/mapper/{MAP} / ext4 defaults 1"),
                         fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1) + "\n")
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} none {OPTIONS}"),
                         crypttab_py(MAP, "UUID=" + UUID, "none", OPTIONS) + "\n")

    def fstab(self, ssd):
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1)]
        if ssd == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        self.assertEqual(self.out(f"fstab_text ABCD-1234 {MAP} {ssd}"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))

    def test_fstab_ssd(self):
        # The A100's NVMe.
        self.fstab("yes")

    def test_fstab_hard_disk(self):
        self.fstab("no")

    def installed(self):
        return self.out(f"crypttab_text {MAP} {UUID} {OPTIONS}")

    def test_crypttab(self):
        self.assertEqual(self.installed(), CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", OPTIONS) + "\n")

    def test_sparkyhooks_key_field(self):
        f = self.tmpfile(self.installed())
        got = self.out(f"sparky_crypttab_fix {f}")
        # awk's gsub: every "none" in the file; the header has none, the
        # spacing of the line stays.
        self.assertNotIn("none", CRYPTTAB_HEADER)
        want = CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", OPTIONS).replace("none", "/crypto_keyfile.bin") + "\n"
        self.assertEqual(got, want)
        self.assertIn(f"UUID={UUID}" + " " * 4 + " /crypto_keyfile.bin luks,discard,keyscript=/bin/cat\n", got)

    def test_rehearsal_crypttab_pattern(self):
        f = self.tmpfile(self.installed())
        fixed = self.out(f"sparky_crypttab_fix {f}").splitlines()[-1]
        r = subprocess.run([BASH, "-c", function("want_crypttab", QTEXT) + f"want_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertRegex(fixed, r.stdout.strip())
        self.assertNotRegex(crypttab_py(MAP, "UUID=" + UUID, "none", OPTIONS), r.stdout.strip())


# SparkyLinux 8.4's /etc/default/grub, as its image has it (Debian's).
GRUB_IMAGE = """# If you change this file, run 'update-grub' afterwards to update
# /boot/grub/grub.cfg.
# For full documentation of the options in this file, see:
#   info -f grub -n 'Simple configuration'

GRUB_DEFAULT=0
GRUB_TIMEOUT=5
GRUB_DISTRIBUTOR=`lsb_release -i -s 2> /dev/null || echo Debian`
GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"
GRUB_CMDLINE_LINUX=""

# Uncomment to enable BadRAM filtering, modify to suit your needs
# This works with Linux (no patch required) and with any kernel that obtains
# the memory map information from GRUB (GNU Mach, kernel of FreeBSD ...)
#GRUB_BADRAM="0x01234567,0xfefefefe,0x89abcdef,0xefefefef"

# Uncomment to disable graphical terminal (grub-pc only)
#GRUB_TERMINAL=console

# The resolution used on graphical terminal
# note that you can use only modes which your graphic card supports via VBE
# you can see them in real GRUB with the command `vbeinfo'
#GRUB_GFXMODE=640x480

# Uncomment if you don't want GRUB to pass "root=UUID=xxx" parameter to Linux
#GRUB_DISABLE_LINUX_UUID=true

# Uncomment to disable generation of recovery mode menu entries
#GRUB_DISABLE_RECOVERY="true"

# Uncomment to get a beep at grub start
#GRUB_INIT_TUNE="480 440 1"
#GRUB_DISABLE_OS_PROBER=false
"""


class Grub(Base):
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

    def cmdline(self):
        return f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash"

    def test_cmdline_image(self):
        f = self.tmpfile(GRUB_IMAGE)
        self.assertEqual(self.out(f"grub_default_params {f}").split(), ["quiet", "splash"])
        self.assertEqual(self.out(f"grub_cmdline {UUID} {MAP} yes no $(grub_default_params {f})"), self.cmdline() + "\n")

    def test_cmdline_others(self):
        self.assertEqual(self.out(f"grub_cmdline {UUID} {MAP} no no quiet splash root=/x resume=/y nomodeset"),
                         f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} nomodeset\n")
        self.assertEqual(self.out(f"grub_cmdline {UUID} {MAP} yes yes"), f"quiet rd.luks.uuid={UUID} splash\n")

    def test_rewrite_image_file(self):
        f = self.tmpfile(GRUB_IMAGE)
        got = self.out(f"grub_default_rewrite {f} '{self.cmdline()}' Sparky yes")
        want = self.rewrite_py(GRUB_IMAGE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{self.cmdline()}'",
                                            "GRUB_DISTRIBUTOR": "'Sparky'", "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        self.assertIn("GRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR='Sparky'\n", got)
        self.assertIn(f"GRUB_CMDLINE_LINUX_DEFAULT='{self.cmdline()}'\nGRUB_CMDLINE_LINUX=\"\"\n", got)
        # No line for it in the image's file: appended.
        self.assertTrue(got.endswith("#GRUB_DISABLE_OS_PROBER=false\nGRUB_ENABLE_CRYPTODISK=y\n"))
        # bs1-common's grub_luks_reason finds it.
        self.assertRegex(got, re.compile(r"^[ \t]*GRUB_ENABLE_CRYPTODISK=[\"']?y", re.M))

    def test_rehearsal_wants_the_same(self):
        self.assertIn("GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=$uuid:luks-$uuid root=/dev/mapper/luks-$uuid splash'", QTEXT)
        self.assertIn("GRUB_DISTRIBUTOR='Sparky'", QTEXT)


LOCALE_GEN = """# This file lists locales that you wish to have built. You can find a list
# of valid supported locales at /usr/share/i18n/SUPPORTED, and you can add
# user defined locales to /usr/local/share/i18n/SUPPORTED. If you change
# this file, you need to rerun locale-gen.
#
# de_DE.UTF-8 UTF-8
# en_GB.UTF-8 UTF-8
# en_US ISO-8859-1
# en_US.UTF-8 UTF-8
# fr_FR.UTF-8 UTF-8
"""


class Locale(Base):
    def test_locale_gen(self):
        f = self.tmpfile(LOCALE_GEN)
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n")

    def test_locale_gen_already_enabled(self):
        f = self.tmpfile("en_US.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\n")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         "en_US.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\n\n###\n#\n# Locales enabled by Calamares\n")

    def test_locale_conf(self):
        keys = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in keys))

    def test_keyboard_default(self):
        # The keyboard module's writeDefaultKeyboardData, byte for byte the
        # image's own /etc/default/keyboard for a US keyboard.
        self.assertEqual(self.out("keyboard_default_text pc105 us"),
                         "# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n"
                         'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n')

    def test_vconsole(self):
        self.assertEqual(self.out("vconsole_rewrite /nonexistent/vconsole.conf us"), "KEYMAP=us\n")
        f = self.tmpfile("FONT=ter-v16n\n  KEYMAP=de\nKEYMAP_TOGGLE=x\n")
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), "FONT=ter-v16n\nKEYMAP=us\nKEYMAP_TOGGLE=x\n")

    def test_x11_keyboard(self):
        self.assertEqual(self.out("x11_keyboard_text us ''"),
                         "# Read and parsed by systemd-localed. It's probably wise not to edit this file\n"
                         "# manually too freely.\n"
                         "Section \"InputClass\"\n"
                         "        Identifier \"system-keyboard\"\n"
                         "        MatchIsKeyboard \"on\"\n"
                         "        Option \"XkbLayout\" \"us\"\n"
                         "        Option \"XkbVariant\" \"\"\n"
                         "EndSection\n")

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text a100"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  a100\n")


# lightdm's /etc/lightdm/lightdm.conf, shortened, as the module's two seds
# have left it.
LIGHTDM = """[LightDM]
#start-default-seat=true

[Seat:*]
#type=local
greeter-session=lightdm-greeter
user-session=xfce
#autologin-guest=false
#autologin-user=
#autologin-user-timeout=0
#autologin-session=
"""


class Lightdm(Base):
    def set_autologin_py(self, text, user):
        """DMlightdm.set_autologin, autologin on."""
        lines = text.splitlines(True)
        out = []
        if "[Seat:*]" not in lines and "[SeatDefaults]" not in lines:
            out.append("[Seat:*]\n")
        for line in lines:
            out.append(f"autologin-user={user}\n" if "autologin-user=" in line else line)
        return "".join(out)

    def test_autologin(self):
        f = self.tmpfile(LIGHTDM)
        got = self.out(f"lightdm_autologin_rewrite {f} tester")
        self.assertEqual(got, self.set_autologin_py(LIGHTDM, "tester"))
        self.assertTrue(got.startswith("[Seat:*]\n[LightDM]\n"))
        self.assertIn("\nautologin-user=tester\n#autologin-user-timeout=0\n", got)

    def test_autologin_last_line_seat(self):
        for text in ("[LightDM]\n[Seat:*]", "x=1\n[SeatDefaults]", "[Seat:*]\n", "#autologin-user=bob"):
            f = self.tmpfile(text)
            self.assertEqual(self.out(f"lightdm_autologin_rewrite {f} tester"), self.set_autologin_py(text, "tester"), text)


SETTINGS = """---
modules-search: [ local ]
sequence:
- show:
  - welcome
  - locale
  - keyboard
  - partition
  - users
  - summary
- exec:
  - partition
  - mount
  - unpackfs
  - machineid
  - fstab
  - locale
  - keyboard
  - localecfg
  - users
  - displaymanager
  - networkcfg
  - hwclock
  - services-systemd
  - grubefiinstall
  - packages
  - luksbootkeyfile
  - sparkyhooks
  - securebootinstall
  - initramfscfg
  - initramfs
  - grubcfg
  - bootloader
  - securebootfix
  - umount
- show:
  - finished
branding: sparky
"""


class Image(Base):
    def test_exec_sequence(self):
        f = self.tmpfile(SETTINGS)
        self.assertEqual(self.out(f"exec_sequence {f}").strip(), quoted("EXEC_SEQUENCE"))

    def test_process_scripts(self):
        # bootloader-eficonfig's and secure-boot-install's here-documents.
        self.assertEqual(self.out("process_script"),
                         "#!/bin/bash\n#cd debs\ndpkg -i /debs/*.deb\ndpkg --configure -a\napt install -f -y\n#cd ..\n")
        self.assertEqual(self.out("sparkyfix_script tester"), "#!/bin/bash\nchown -R tester:tester /home/tester\n# \n")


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
            self.assertNotIn(p.decode("latin-1"), out.replace("sparky-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: sparky-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/sparky", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("sparky-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-SPARKY-INSTALL-OK", QTEXT)
        self.assertIn("BKO-SPARKY-INSTALL-OK", TEXT)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Guards(unittest.TestCase):
    """The erase's and the writes' guards, as text."""

    def test_holders_checked_before_the_wipe(self):
        code = TEXT[TEXT.index("# --- partition: erase"):]
        self.assertIn("also sits on $others: take it down by hand first", code)
        self.assertIn("crypt|lvm|raid*) ;;", code)
        self.assertLess(code.index("also sits on $others"), code.index("cryptsetup close"))
        self.assertLess(code.index("cryptsetup close"), code.index("xargs wipefs -aq"))
        self.assertLess(code.index('swapoff "$n"'), code.index("cryptsetup close"))

    def test_disk_checks_fail_closed(self):
        self.assertIn('mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die', TEXT)
        # The USB check too: an lsblk that fails or prints nothing inside
        # [[ $(...) ]] would pass it.
        self.assertIn('tran=$(lsblk -dno TRAN "$DISK") || die', TEXT)
        self.assertNotIn('[[ $(lsblk -dno TRAN', TEXT)
        self.assertIn('local s=${1%%\\[*}', TEXT)
        self.assertIn("is a USB disk", TEXT)
        self.assertIn('on_disk "$src" "the stick"', TEXT)
        self.assertNotIn("2>/dev/null | awk '$2 == \"disk\"", TEXT)

    def test_on_disk(self):
        # A fake lsblk/losetup/findmnt: /dev/sdb1 on sdb; /dev/md0 on sda and
        # sdb; /dev/loop0 backed by a file on /dev/sda2.
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            exe(b / "lsblk", "#!/bin/sh\nfor a; do d=$a; done\ncase $d in\n"
                "/dev/sdb1) printf '/dev/sdb1 part\\n/dev/sdb disk\\n' ;;\n"
                "/dev/md0) printf '/dev/md0 raid1\\n/dev/sda1 part\\n/dev/sda disk\\n/dev/sdb2 part\\n/dev/sdb disk\\n' ;;\n"
                "/dev/loop0) printf '/dev/loop0 loop\\n' ;;\n"
                "/dev/sda2) printf '/dev/sda2 part\\n/dev/sda disk\\n' ;;\n"
                "/dev/odd) printf '/dev/odd mpath\\n' ;;\nesac\n")
            exe(b / "losetup", "#!/bin/sh\necho '/srv/x.img  '\n")
            exe(b / "findmnt", "#!/bin/sh\necho '/dev/sda2[/srv]'\n")
            fn = function("on_disk", TEXT)
            self.assertIn("[[ -b $s ]] || return 0", fn)
            fn = fn.replace("[[ -b $s ]]", "[[ $s == /dev/* ]]")
            for src, disk, want in (("/dev/sdb1", "/dev/sda", 0), ("/dev/sdb1[/@]", "/dev/sdb", 1),
                                    ("/dev/md0", "/dev/sda", 1), ("/dev/md0", "/dev/nvme0n1", 0),
                                    ("/dev/loop0", "/dev/sda", 1), ("/dev/loop0", "/dev/sdb", 0),
                                    ("tmpfs", "/dev/sda", 0), ("/dev/odd", "/dev/sda", 1), ("", "/dev/sda", 1)):
                r = subprocess.run([BASH, "-c", "set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n"
                                    f"DISK={disk}\n{fn}on_disk '{src}' it; echo fine"],
                                   capture_output=True, text=True, timeout=30,
                                   env={"PATH": f"{b}:/usr/bin:/bin", "LC_ALL": "C"})
                self.assertEqual(r.returncode, want, (src, disk, r.stdout, r.stderr))
                self.assertEqual("fine" in r.stdout, want == 0, (src, disk, r.stdout))

    @staticmethod
    def write_lists():
        return [re.search(rf'^{n}="([^"]*)"', TEXT, re.M | re.S).group(1).split()
                for n in ("WRITE_FILES", "PLACE_FILES", "WRITE_DIRS")]

    def test_writes_resolve_inside_the_target(self):
        files, place, dirs = self.write_lists()
        for f in ("root/.ssh/authorized_keys", "etc/ssh/sshd_config.d/10-backshot1.conf", "etc/fstab", "etc/crypttab",
                  "usr/sbin/policy-rc.d", "tmp/efi-install", "tmp/signed-install", "tmp/sparkyfix",
                  "etc/lightdm/lightdm.conf", "usr/share/initramfs-tools/hooks/encrypt_hook", "etc/default/grub",
                  "root/tester-password", "etc/timezone", "etc/default/locale", "etc/locale.gen"):
            self.assertIn(f, files)
        # Replaced (rm -f, mv -T) or made in the chroot: their directory only.
        for f in ("etc/localtime", "etc/resolv.conf", "etc/crypttab.bak", "crypto_keyfile.bin", "etc/machine-id",
                  "var/lib/dbus/machine-id", "usr/sbin/grub-probe", "usr/sbin/grub-probe.bak",
                  "var/lib/urandom/random-seed", "etc/ssh/ssh_host_ed25519_key"):
            self.assertIn(f, place)
            self.assertNotIn(f, files)
        for d in ("etc", "etc/ssh", "etc/default", "root/.ssh", "debs", "tmp", "boot/efi/EFI"):
            self.assertIn(d, dirs)
        self.assertIn('realpath -m -- "$T/$f"', TEXT)
        self.assertIn('realpath -m -- "$T/$d"', TEXT)
        checks = [m.start() for m in re.finditer(r"^check_writes$", TEXT, re.M)]
        self.assertEqual(len(checks), 4)
        # Again after each run of the image's own packages' scripts.
        for after in ("in_root apt-get --purge -q -y autoremove", "in_root /tmp/signed-install", "apt-get -y -q install"):
            i = TEXT.index(after)
            self.assertTrue(any(c > i for c in checks), after)

    def test_place_files_are_replaced(self):
        """A PLACE_FILES entry's own link is never followed from outside:
        SetTimezoneJob's rm -f and ln -s in the target (the first rehearsal
        stopped at the image's absolute /etc/localtime link), mv -T over
        the others."""
        self.assertIn('in_root rm -f /etc/localtime || true\nin_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime\n',
                      TEXT)
        self.assertNotIn("$T/etc/localtime", TEXT)
        self.assertNotIn("ln -s -f \"/usr/share/zoneinfo", TEXT)
        self.assertIn('rm -f "$T/etc/resolv.conf"\n    cp -L /etc/resolv.conf "$T/etc/resolv.conf"', TEXT)
        self.assertIn('mv -T "$T/etc/crypttab" "$T/etc/crypttab.bak"', TEXT)
        self.assertIn('mv -T "$T/usr/sbin/grub-probe" "$T/usr/sbin/grub-probe.bak"', function("probe_stub"))
        self.assertIn('mv -T "$T/usr/sbin/grub-probe.bak" "$T/usr/sbin/grub-probe"', function("probe_back"))
        self.assertIn('rm -f "$T"/etc/ssh/ssh_host_*\ninstall', TEXT)
        self.assertIn("in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id", TEXT)
        self.assertIn("in_root dd if=/dev/urandom of=/crypto_keyfile.bin", TEXT)
        # No PLACE_FILES entry is written through by a redirect from here
        # (grub-probe's stub only once the mv has taken the image's away).
        code = "\n".join(l for l in TEXT.splitlines() if not l.lstrip().startswith("#"))
        for f in self.write_lists()[1]:
            if f != "usr/sbin/grub-probe":
                self.assertNotRegex(code, rf'>>?"\$T/{re.escape(f)}"', f)
        # grub-probe's stub is made only after the mv took the image's away.
        stub = function("probe_stub")
        self.assertLess(stub.index("mv -T"), stub.index('>"$T/usr/sbin/grub-probe"'))

    def run_check(self, links):
        """check_writes from the script's text on a fake target holding
        LINKS {path: link target}; its status and output."""
        files, place, dirs = self.write_lists()
        with tempfile.TemporaryDirectory() as t:
            # check_writes resolves with GNU realpath -m.
            Path(t, "bin").mkdir()
            if not shtools.gnu_bin(Path(t, "bin"), "realpath"):
                self.skipTest("check_writes needs GNU realpath (-m) (on a Mac, Homebrew's coreutils)")
            root = Path(t, "target")
            for d in ("etc/default", "etc/ssh", "var/lib/dbus", "usr/sbin", "usr/share/zoneinfo/Etc"):
                (root / d).mkdir(parents=True, exist_ok=True)
            Path(t, "outside").mkdir()
            for p, to in links.items():
                if (root / p).is_dir():
                    shutil.rmtree(root / p)
                (root / p).parent.mkdir(parents=True, exist_ok=True)
                (root / p).symlink_to(to)
            script = ("set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n"
                      f"T='{root}'\nTR=$(realpath \"$T\")\nUSERNAME=tester\n"
                      f"WRITE_FILES='{' '.join(files)}'\nPLACE_FILES='{' '.join(place)}'\n"
                      f"WRITE_DIRS='{' '.join(dirs).replace('$USERNAME', 'tester')}'\n"
                      + function("check_writes") + "check_writes\necho fine\n")
            r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                               env={**os.environ, "PATH": f"{t}/bin:{os.environ['PATH']}"})
            return r.returncode, r.stdout

    def test_check_writes_on_a_fake_target(self):
        # The image's own absolute links on replaced files pass: localtime
        # (as the Sparky ISO has it), resolv.conf, the D-Bus ID's link.
        rc, out = self.run_check({"etc/localtime": "/usr/share/zoneinfo/Etc/UTC",
                                  "etc/resolv.conf": "/run/NetworkManager/resolv.conf",
                                  "var/lib/dbus/machine-id": "/etc/machine-id",
                                  "etc/default/locale": "../locale.conf"})
        self.assertEqual((rc, "fine" in out), (0, True), out)
        for links, what in (({"etc/fstab": "/etc/fstab"}, "/etc/fstab resolves"),
                            ({"etc/timezone": "../../outside/tz"}, "/etc/timezone resolves"),
                            ({"etc/ssh": "/etc/ssh"}, "/etc/ssh/sshd_config.d/10-backshot1.conf resolves"),
                            ({"var/lib/urandom": "../../../outside"}, "/var/lib/urandom (for"),
                            ({"usr/sbin/grub-probe.bak": "/usr/sbin"}, None),
                            ({"etc/localtime": "/usr/share/zoneinfo/Etc/UTC", "etc/default": "/etc/default"},
                             "/etc/default/locale resolves")):
            with self.subTest(links=links):
                rc, out = self.run_check(links)
                if what is None:
                    # A link in a PLACE_FILES entry's own name: mv -T replaces it.
                    self.assertEqual(rc, 0, out)
                else:
                    self.assertEqual(rc, 1, out)
                    self.assertIn(what, out)
                    self.assertIn("outside the target", out)

    def test_rehearsal_passphrase_never_on_a_command_line(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn('$(cat "$PASS")', code)
        self.assertNotRegex(code, r"\$\(<\s*\"?\$PASS")

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        self.assertEqual(port, "2992")
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"^PORT=\$\{{\d:-{port}\}}", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))


class RehearsalBs1(unittest.TestCase):
    """The rehearsal's BackShot1 phases, as text: the fake mybig512, the
    scripts `backshot1 stage` puts on the drive, the boots, family A."""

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
        for want in ("vm rescue rescue", "vm sparky drive typed", "vm sparky-nodrive - typed",
                     "adopt sparky\n", "bs1-verify --unlock", "UNLOCK=attended", "no_leak /etc /root /var/log /boot",
                     "console-boot.py", "enter passphrase for"):
            self.assertIn(want, QTEXT)
        # No drive-only boot: family A unlocks nothing from the drive; and
        # one prompt only (the initramfs has the key file): no second typer.
        self.assertNotIn("UNLOCK=drive", QTEXT)
        self.assertNotIn("type-luks-passphrase.py", QTEXT)
        # Four vm lines: the sparky boot's is "- typed" in a guest's install (Guest below).
        self.assertEqual(len(re.findall(r"^\s*vm \S+", QTEXT, re.M)), 4)
        self.assertTrue((TESTVM / "console-boot.py").is_file())

    def test_secure_boot_firmware_empty_store(self):
        # A SecureBoot variable there (securebootinstall runs), Secure Boot off.
        self.assertIn("OVMF_CODE_4M.secboot.fd", QTEXT)
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"', QTEXT)
        self.assertNotIn("OVMF_VARS_4M.ms.fd", QTEXT)

    def test_family_a_record(self):
        r = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + "want_family_a"],
                           capture_output=True, text=True, timeout=30)
        pat = r.stdout.strip()
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        grub = ("GRUB asks for the passphrase of " + MAP + " before Linux: /boot is inside LUKS"
                " (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)")
        rec = f"family=A\ngenerator=initramfs-tools\nvolumes=''\nreason='{grub}'\n"
        f = tempfile.NamedTemporaryFile("w", delete=False)
        f.write(rec)
        f.close()
        self.addCleanup(os.unlink, f.name)
        out = subprocess.run([BASH, "-c", f'. "{f.name}" && {fields}'], capture_output=True, text=True).stdout.strip()
        self.assertRegex(out, pat)
        self.assertNotRegex(out.replace("family=A", "family=D"), pat)
        self.assertNotRegex(out.replace("initramfs-tools", "dracut"), pat)

    def test_bs1_has_family_a_for_this(self):
        luks = (BS1 / "bs1-luks").read_text()
        self.assertIn("lk_grub_luks", luks)
        self.assertIn('unhandled=("$(grub_luks_reason "$g")" ${unhandled[@]+"${unhandled[@]}"})', luks)
        self.assertIn("GRUB asks for the passphrase of", (BS1 / "bs1-common").read_text())
        self.assertRegex((BS1 / "backshot1").read_text(), r"attended\) die .*restore it by hand")

    def test_vm_typed_wraps_qemu_in_console_boot(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOSPKTEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            for args, wrapped in (("sparky drive typed", True), ("rescue rescue", False), ("sparky-nodrive - typed", True)):
                log.unlink(missing_ok=True)
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=2992 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
                                    f"{head}{function('vm', QTEXT)}vm {args}\nwait\n"],
                                   capture_output=True, text=True, timeout=30,
                                   env={"PATH": f"{b}:/usr/bin:/bin", "LC_ALL": "C"})
                self.assertEqual(r.returncode, 0, r.stderr)
                argv = log.read_text().splitlines()
                name = args.split()[0]
                if wrapped:
                    self.assertEqual(argv[:4], ["/h/../console-boot.py", f"{t}/console-{name}.log", "/p", "--"])
                    self.assertIn("stdio", argv)
                else:
                    self.assertEqual(argv[0], "qemu")
                    self.assertIn(f"file:{t}/console-{name}.log", argv)
                drives = " ".join(argv)
                self.assertEqual("usb-storage,bus=usb.0,drive=big" in drives, args.split()[1] in ("drive", "rescue"))
                self.assertIn("nvme,drive=internal,serial=BKOSPKTEST", drives)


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


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class AdoptFamilyA(unittest.TestCase):
    """bs1-luks's luks_adopt on a fake SparkyLinux 8.4 as sparky-bootstrap.sh
    leaves it: systemd, initramfs-tools, the root's LUKS1 volume luks-UUID
    opened by cryptroot with /crypto_keyfile.bin (crypttab's key field, as
    sparkyhooks puts it), GRUB's /boot inside it (GRUB_ENABLE_CRYPTODISK=y).
    The key file makes the volume own; GRUB's prompt makes the install
    family A: nothing is changed, the record says why.  grub_luks_boot (which
    asks findmnt and lsblk) stands in as the volume; grub_luks_reason is
    bs1-common's."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="spk-adopt-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.bin = t / "bin"
        self.bin.mkdir()
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cretpassphrase")
        for d in ("boot/grub", "etc/initramfs-tools/hooks", "etc/default"):
            (t / d).mkdir(parents=True)
        (t / "boot/grub/grub.cfg").write_text(f"cryptomount -u {UUID.replace('-', '')}\n")
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/boot/vmlinuz-6.12.101+deb13-amd64 root=/dev/mapper/{MAP} ro quiet "
                                        f"cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash\n")
        fns = "".join(function(f) for f in ("crypttab_line", "crypttab_text", "sparky_crypttab_fix",
                                             "grub_default_rewrite"))
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash"
        script = (fns + f'crypttab_text {MAP} {UUID} {OPTIONS} >"$1/crypttab.bak"\n'
                  'sparky_crypttab_fix "$1/crypttab.bak" >"$1/crypttab"\n'
                  f'grub_default_rewrite "$1/grub.in" "{cmd}" Sparky yes >"$1/etc/default/grub"\n')
        (t / "grub.in").write_text(GRUB_IMAGE)
        r = subprocess.run([BASH, "-c", script, "x", str(t)], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.tab = (t / "crypttab").read_text()
        self.assertIn(" /crypto_keyfile.bin luks,discard,keyscript=/bin/cat\n", self.tab)
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        # The image as encrypt_hook and cryptroot make it.
        exe(self.bin / "lsinitramfs", textwrap.dedent("""\
            #!/bin/sh
            echo cryptroot/crypttab
            echo etc/crypttab
            echo crypto_keyfile.bin
            """))

    def adopt(self):
        t = self.t
        reason = function("grub_luks_reason", (BS1 / "bs1-common").read_text())
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_ITH_HOOK="{t}/etc/initramfs-tools/hooks/backshot1" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            GRUB_DEFAULTS="{t}/etc/default/grub" GRUB_DIRS="{t}/boot/grub" GRUB_LOADER_INFO=/nonexistent
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOSPKTEST
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo initramfs-tools; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p2 {UUID} {MAP}"; }}
            lk_early() {{ [[ $1 == {MAP} ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; }}
            grub_luks_boot() {{ local n; for n; do [[ $n != {MAP} ]] || echo "$n"; done; }}
            """) + reason + "luks_adopt\n"
        r = subprocess.run([BASH4, "-c", script], capture_output=True, text=True, timeout=60,
                           env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def test_adopt_is_family_a_and_changes_nothing(self):
        t = self.t
        out = self.adopt()
        self.assertIn("A: GRUB asks for the passphrase of " + MAP, out)
        self.assertEqual((t / "crypttab").read_text(), self.tab)
        self.assertFalse((t / "remakes").exists())
        self.assertFalse((t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertFalse((t / "etc/initramfs-tools/hooks/backshot1").exists())
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        r = subprocess.run([BASH, "-c", f'. "{t}/etc/backshot1/luks-unlock" && {fields}'], capture_output=True, text=True)
        pat = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + "want_family_a"],
                             capture_output=True, text=True, timeout=30).stdout.strip()
        self.assertRegex(r.stdout.strip(), pat)
        self.assertIn(f"(GRUB_ENABLE_CRYPTODISK=y in {t}/etc/default/grub)", r.stdout)
        # Again: the same.
        out = self.adopt()
        self.assertIn("A: GRUB asks for the passphrase of " + MAP, out)
        self.assertEqual((t / "crypttab").read_text(), self.tab)
        self.assertFalse((t / "remakes").exists())


IMAGE_ID = "ff8057572243789f9012bd8251a353af"


class MachineId(unittest.TestCase):
    # The machineid block, run on a fake target holding what the image has:
    # /etc/machine-id and a regular /var/lib/dbus/machine-id with the ISO's
    # fixed ID, /var/lib/systemd/random-seed, no /var/lib/urandom.  The fake
    # systemd-machine-id-setup does what the real one does first: it takes a
    # D-Bus machine ID when one is there.
    TAKES_DBUS = (
        'if [[ -s $r/var/lib/dbus/machine-id ]]; then cp "$r/var/lib/dbus/machine-id" "$r/etc/machine-id"\n'
        'else echo 0123456789abcdef0123456789abcdef >"$r/etc/machine-id"; fi\n')

    def run_block(self, t, body=TAKES_DBUS):
        block = TEXT[TEXT.index("# --- machineid"):TEXT.index("# --- fstab")]
        b = t / "bin"
        b.mkdir()
        fake = b / "systemd-machine-id-setup"
        fake.write_text(textwrap.dedent(f"""\
            #!{BASH}
            r=${{1#--root=}}
            """) + body)
        fake.chmod(0o755)
        script = textwrap.dedent(f"""\
            set -euo pipefail
            umask 022
            T={t}/target TL={t}/target
            die() {{ echo "DIE: $*"; exit 1; }}
            step() {{ :; }}
            live() {{ "$@"; }}
            in_root() {{ [[ $1 == ln ]] && ln "$2" "$3" "$T$4"; }}
            """) + block
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                              env={**os.environ, "PATH": f"{b}:{os.environ['PATH']}"})

    def test_fresh_id_and_both_seeds(self):
        with tempfile.TemporaryDirectory() as d:
            t = Path(d)
            tg = t / "target"
            for p in ("etc", "var/lib/dbus", "var/lib/systemd"):
                (tg / p).mkdir(parents=True)
            (tg / "etc/machine-id").write_text(IMAGE_ID + "\n")
            (tg / "var/lib/dbus/machine-id").write_text(IMAGE_ID + "\n")
            (tg / "var/lib/systemd/random-seed").write_bytes(b"x" * 512)
            r = self.run_block(t)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertNotEqual((tg / "etc/machine-id").read_text().strip(), IMAGE_ID)
            self.assertEqual(os.readlink(tg / "var/lib/dbus/machine-id"), "/etc/machine-id")
            for s in ("var/lib/urandom/random-seed", "var/lib/systemd/random-seed"):
                f = tg / s
                self.assertEqual(f.stat().st_size, 512, s)
                self.assertEqual(f.stat().st_mode & 0o777, 0o600, s)
                self.assertNotEqual(f.read_bytes(), b"x" * 512, s)
            self.assertEqual((tg / "var/lib/urandom").stat().st_mode & 0o777, 0o755)

    def test_the_image_id_stops_the_run(self):
        # A systemd-machine-id-setup that still writes the image's ID (any
        # way at all) is caught.
        with tempfile.TemporaryDirectory() as d:
            t = Path(d)
            tg = t / "target"
            for p in ("etc", "var/lib/dbus", "var/lib/systemd"):
                (tg / p).mkdir(parents=True)
            r = self.run_block(t, f'echo {IMAGE_ID} >"$r/etc/machine-id"\n')
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("DIE: the new /etc/machine-id is the image's", r.stdout)


class Guest(unittest.TestCase):
    """The sparky farm guest: make-sparky.sh around the rehearsal's
    SPARKY_GUEST mode, which a rehearsal never enters (its QEMU line, its
    checks and its boots stay as they were); the guest's own hardware (a
    virtio disk; the rescue boot on the Secure Boot build, whose SecureBoot
    variable makes securebootinstall run, the later boots on OVMF without
    it, all on one variable store), its partition names, the check that
    "Sparky" comes first in that store, its fstab checks for a rotational
    vda, its stop before BackShot1's adopt and the nodrive boot, the first
    boot's setup script (the serial console after the installer's GRUB
    words), the check boot's commands, the builder's arguments.
    sparky-bootstrap.sh itself has no guest case."""

    MAKE = TESTVM / "make-sparky.sh"
    HEAD = re.compile(r"^SERIAL=BKOSPKTEST.*?^KD=.*?\n", re.M | re.S)
    CMDLINE = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash"
    KARGS = "console=tty0 console=ttyS0,115200n8"
    SECBOOT = "if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd"
    PLAIN = "if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd"
    # The rehearsal's store after the rescue boot (2026-12-13), without the dp: lines.
    EFIBOOTMGR = ("BootCurrent: 0001\nTimeout: 0 seconds\nBootOrder: 0002,0001,0000\n"
                  "Boot0000* UiApp\tFvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)\n"
                  "Boot0001* UEFI QEMU QEMU USB HARDDRIVE 1-0000:00:02.0-1\tPciRoot(0x0)/Pci(0x2,0x0)/USB(0,0){auto_created_boot_option}\n"
                  "Boot0002* Sparky\tHD(1,GPT,7a137110-6092-4ded-9bfa-3e0ef056f56d,0x1000,0x96000)/\\EFI\\Sparky\\shimx64.efi\n")

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="spk-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.log = self.t / "argv"

    def bash(self, script, env=None):
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C",
                                   "HOME": str(self.t), **(env or {})})

    def head(self, guest, tail):
        """The rehearsal's head run for real, GUEST set or not, then TAIL."""
        (self.t / "setup.sh").write_text("true\n")
        env = {"SPARKY_GUEST": guest, "SPARKY_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        return self.bash(f"W={self.t} OVMF=/o PORT=2992 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
                         f"{self.HEAD.search(QTEXT).group(0)}{tail}", env)

    def names(self, guest):
        r = self.head(guest, 'echo "$HOST $TDEV $SIZE $ESPP $ROOTP"\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def qemu_argv(self, guest, args):
        """vm()'s QEMU command line (console-boot.py's, when typed)."""
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{self.log}\n")
        exe(self.bin / "python3", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{self.log}\n")
        r = self.head(guest, f"{function('vm', QTEXT)}vm {args}\nwait\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return self.log.read_text().splitlines()

    @staticmethod
    def opts(argv, flag):
        return [b for a, b in zip(argv, argv[1:]) if a == flag]

    def test_rehearsal_unchanged(self):
        self.assertEqual(self.names(""), "spktest nvme0n1 40G nvme0n1p1 nvme0n1p2")
        for args in ("rescue rescue", "sparky drive typed", "sparky-nodrive - typed"):
            argv = self.qemu_argv("", args)
            self.assertIn("nvme,drive=internal,serial=BKOSPKTEST", self.opts(argv, "-device"))
            self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
            self.assertEqual(self.opts(argv, "-global"), ["driver=cfi.pflash01,property=secure,value=on"])
            self.assertIn(self.SECBOOT, self.opts(argv, "-drive"))

    def test_guest_hardware(self):
        self.assertEqual(self.names("sparky"), "sparky vda 32G vda1 vda2")
        store = f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd"
        # The rescue boot: the Secure Boot build, whose SecureBoot variable
        # the installer looks for (OVMF_CODE_4M.fd has none).
        argv = self.qemu_argv("sparky", "rescue rescue")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOSPKTEST", dev)
        self.assertNotIn("nvme,drive=internal,serial=BKOSPKTEST", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", dev)
        self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
        self.assertIn(self.SECBOOT, self.opts(argv, "-drive"))
        self.assertIn(store, self.opts(argv, "-drive"))
        self.assertIn("SecureBoot-*", TEXT)
        # The first boot: vm-run --no-secure-boot's firmware, the disk alone,
        # no bootindex, the same store, the passphrase typed by console-boot.py.
        argv = self.qemu_argv("sparky", "sparky - typed")
        self.assertEqual(argv[:4], ["/h/../console-boot.py", f"{self.t}/console-sparky.log", "/p", "--"])
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOSPKTEST", self.opts(argv, "-device"))
        self.assertEqual([d for d in self.opts(argv, "-device") if d.startswith("usb-storage")], [])
        self.assertFalse([a for a in argv if "bootindex" in a], argv)
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn(self.PLAIN, self.opts(argv, "-drive"))
        self.assertNotIn(self.SECBOOT, self.opts(argv, "-drive"))
        self.assertIn(store, self.opts(argv, "-drive"))
        # The store is the rescue boot's, never refreshed before the guest's first boot.
        self.assertEqual(QTEXT.count('cp "$OVMF/OVMF_VARS_4M.fd"'), 1)

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"SPARKY_GUEST=sparky\n{self.HEAD.search(QTEXT).group(0)}")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("SPARKY_GUEST needs SPARKY_GUEST_SETUP", r.stderr)

    def test_nvram_first(self):
        def first(text):
            f = self.t / "efibootmgr.txt"
            f.write_text(text)
            return self.bash(function("nvram_first", QTEXT) + f"nvram_first {f}").returncode == 0
        good = self.EFIBOOTMGR
        self.assertTrue(first(good))
        # efibootmgr's other form, with File(...).
        self.assertTrue(first(good.replace("/\\EFI\\Sparky\\shimx64.efi", "/File(\\EFI\\Sparky\\shimx64.efi)")))
        # Another entry first (the shell's, say); unsigned GRUB's (no shim); no BootOrder.
        self.assertFalse(first(good.replace("BootOrder: 0002,0001,0000", "BootOrder: 0000,0002,0001")))
        self.assertFalse(first(good.replace("shimx64.efi", "grubx64.efi")))
        self.assertFalse(first(good.replace("BootOrder: 0002,0001,0000\n", "")))
        block = QTEXT[QTEXT.index("if [[ -n $GUEST ]]; then\n    # The guest boots on this store"):QTEXT.index('check "the drive unmounts')]
        self.assertIn('nvram_first "$W/efibootmgr-rescue.txt"', block)

    def test_guest_mode_stops_before_adopt_and_nodrive(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$SPARKY_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), setup)
        self.assertLess(QTEXT.index("vm sparky - typed"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm sparky-nodrive - typed"))
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== sparky: BackShot1's bs1-adopt, twice\"\n            adopt sparky\n", block)
        self.assertIn("the passphrase is not in guest-setup.log", block)
        # Partitions by ESPP and ROOTP only.
        self.assertNotIn("nvme0n1p", QTEXT)

    def test_fstab_checks_follow_the_rotational_flag(self):
        base = re.search(r"^        FSTAB_OK='(.*?)'\n", QTEXT, re.M | re.S).group(1)
        ssd_check = base + re.search(r'an SSD\), its only lines" \\\n\s*on root "\$FSTAB_OK"\'(.*?)\'\n', QTEXT, re.S).group(1)
        hdd_check = base + re.search(r'a hard disk\), its only lines" \\\n\s*on root "\$FSTAB_OK"\'(.*?)\'\n', QTEXT, re.S).group(1)
        for ssd in ("yes", "no"):
            lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                     fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1)]
            if ssd == "yes":
                lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
            fstab = self.t / f"fstab-{ssd}"
            fstab.write_text(FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))
            for check, want in ((ssd_check, ssd == "yes"), (hdd_check, ssd == "no")):
                r = subprocess.run([BASH, "-c", check.replace("/etc/fstab", str(fstab))], capture_output=True, text=True)
                self.assertEqual(r.returncode == 0, want, (ssd, check))
        self.assertIn('[[ -z $GUEST ]] || rot=$(on root "cat /sys/block/$TDEV/queue/rotational" || true)', QTEXT)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "console=ttyS0"):
            self.assertNotIn(word, TEXT)

    def installed_grub(self):
        """/etc/default/grub as the bootstrap leaves it."""
        (self.t / "grub.in").write_text(GRUB_IMAGE)
        r = self.bash(function("grub_default_rewrite") +
                      f"grub_default_rewrite {self.t}/grub.in '{self.CMDLINE}' Sparky yes")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_setup_script(self):
        text = self.MAKE.read_text()
        consts = "".join(re.search(rf"^{n}=.*\n", text, re.M).group(0) for n in ("USERNAME", "KARGS"))
        r = self.bash(consts + function("setup_script", text) + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(r.returncode, 0, r.stderr)
        s = r.stdout
        self.assertTrue(s.startswith("HASH=") and "set -euo pipefail\n" in s)
        self.assertIn("chpasswd -e", s)
        self.assertIn("rm -f /root/tester-password", s)
        # As little as that: the installer's target, Plymouth and GRUB's terminal stay.
        for word in ("set-default", "plymouth", "GRUB_TERMINAL", "grub-install"):
            self.assertNotIn(word, s)
        installed = self.installed_grub()
        grub, cfg = self.t / "grub", self.t / "grub.cfg"
        grub.write_text(installed)
        for f in ("rm", "id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", "#!/bin/sh\ncat >/dev/null\n")
        exe(self.bin / "update-grub", f"#!/bin/bash\n. {grub} 2>/dev/null\n{{ echo '  cryptomount -u {UUID.replace('-', '')}'\n"
                                      f"echo \"  linux /boot/vmlinuz ro $GRUB_CMDLINE_LINUX_DEFAULT\"; }} >{cfg}\n")
        if subprocess.run(["sed", "--version"], capture_output=True).returncode != 0:
            # BSD sed (the Mac's): its -i takes a suffix; the guest's is GNU's.
            exe(self.bin / "sed", '#!/bin/sh\nif [ "$1" = -i ]; then shift; exec /usr/bin/sed -i "" "$@"; fi\nexec /usr/bin/sed "$@"\n')
        body = s.replace("f=/etc/default/grub", f"f={grub}").replace("/boot/grub/grub.cfg", str(cfg))
        # Twice: the farm's words once, after the installer's, and nothing else of the file moved.
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(grub.read_text(), installed.replace(self.CMDLINE, f"{self.CMDLINE} {self.KARGS}"))
        self.assertIn(f"ro {self.CMDLINE} {self.KARGS}\n", cfg.read_text())
        self.assertNotIn("$6$salt", r.stdout + r.stderr)
        for bad, why in ((installed.replace("GRUB_ENABLE_CRYPTODISK=y\n", ""), "lost GRUB_ENABLE_CRYPTODISK=y"),
                         (installed + "GRUB_CMDLINE_LINUX_DEFAULT='quiet'\n", "not one GRUB_CMDLINE_LINUX_DEFAULT line"),
                         (GRUB_IMAGE, "no GRUB_CMDLINE_LINUX_DEFAULT='...' line")):
            grub.write_text(bad)
            r = self.bash(body)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn(why, r.stdout)

    def test_check_boot_commands(self):
        """The check boot's remote script parses, and each check's command too."""
        body = re.search(r"\"\$\{ssh_root\[@\]\}\" '(exec 2>&1; fail=0.*?exit \$fail)' </dev/null >check-boot\.txt",
                         self.MAKE.read_text(), re.S).group(1)
        self.assertNotIn("'", body)
        r = subprocess.run([BASH, "-n", "-c", body], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        printed = body.replace('t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }',
                               't() { printf "%s\\n" "$2"; }')
        printed = "\n".join(line for line in printed.splitlines() if line.lstrip().startswith(("t ", "t() ")))
        cmds = subprocess.run([BASH, "-c", printed], capture_output=True, text=True).stdout.splitlines()
        self.assertEqual(len(cmds), 11, cmds)
        for c in cmds:
            self.assertEqual(subprocess.run([BASH, "-n", "-c", c], capture_output=True).returncode, 0, c)

        def holds(path, text):
            """The check that reads PATH, as eval runs it, on TEXT in its place."""
            f = self.t / "fake"
            f.write_text(text)
            c = next(c for c in cmds if path in c).replace(path, str(f))
            return subprocess.run([BASH, "-c", 'eval "$1"', "x", c], capture_output=True).returncode == 0
        # Against the installer's own words and line.
        line = f"BOOT_IMAGE=/boot/vmlinuz root=UUID=x ro {self.CMDLINE} {self.KARGS}\n"
        self.assertTrue(holds("/proc/cmdline", line))
        self.assertFalse(holds("/proc/cmdline", line.replace(" " + self.KARGS, "")))
        self.assertFalse(holds("/proc/cmdline", line.replace(UUID, "1" + UUID[1:], 1)))
        tab = CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", OPTIONS) + "\n"
        self.assertTrue(holds("/etc/crypttab", tab))
        self.assertFalse(holds("/etc/crypttab", tab.replace("/crypto_keyfile.bin", "none")))
        self.assertFalse(holds("/etc/crypttab", tab + "swap /dev/vda3 /dev/urandom swap\n"))
        osr = 'PRETTY_NAME="SparkyLinux 8.4 (Seven-Sisters)"\nVERSION_ID="8.4"\nID=sparky\nID_LIKE=debian\n'
        self.assertTrue(holds("/etc/os-release", osr))
        self.assertFalse(holds("/etc/os-release", osr.replace("ID=sparky", "ID=debian")))
        self.assertFalse(holds("/etc/os-release", osr.replace('"8.4"', '"9.0"')))
        exe(self.bin / "efibootmgr", f"#!/bin/sh\ncat {self.t}/efibootmgr.txt\n")
        c = next(c for c in cmds if "BootCurrent" in c)
        for cur, ok in (("0002", True), ("0001", False)):
            (self.t / "efibootmgr.txt").write_text(self.EFIBOOTMGR.replace("BootCurrent: 0001", f"BootCurrent: {cur}"))
            self.assertEqual(self.bash(c).returncode == 0, ok, cur)
        # The ESP, on a fake one (names in the case the check gives).
        esp = self.t / "efi" / "EFI"
        for x in ("sparky/shimx64.efi", "sparky/grubx64.efi", "sparky/grub.cfg", "debian/shimx64.efi",
                  "debian/grubx64.efi", "debian/grub.cfg", "boot/bootx64.efi"):
            (esp / x).parent.mkdir(parents=True, exist_ok=True)
            (esp / x).write_text("shim" if "shim" in x else "grub")
        c = next(c for c in cmds if "/boot/efi/EFI" in c).replace("/boot/efi/EFI", str(esp))
        self.assertEqual(self.bash(c).returncode, 0, c)
        (esp / "boot/bootx64.efi").write_text("shim")
        self.assertNotEqual(self.bash(c).returncode, 0)
        (esp / "boot/bootx64.efi").write_text("grub")
        (esp / "debian/shimx64.efi").unlink()       # no securebootinstall
        self.assertNotEqual(self.bash(c).returncode, 0)

    def test_serial_prompt_is_console_boots(self):
        """GRUB's prompt, as the rehearsal's serial console had it, is one console-boot.py answers."""
        m = re.search(r"^PROMPT = re\.compile\(rb\"(.*)\"\)$", (TESTVM / "console-boot.py").read_text(), re.M)
        self.assertTrue(m)
        self.assertTrue(re.search(m.group(1).encode(), f"\r\nEnter passphrase for hd1,gpt2 ({UUID}): ".encode()))
        text = self.MAKE.read_text()
        self.assertIn("grep -aqi 'enter passphrase for' check-boot-serial.log", text)
        # And the initramfs's prompt is none, as ht1.sh's keyfiles_record has it.
        self.assertIn("! grep -aqi 'please unlock disk' check-boot-serial.log", text)
        self.assertIn("grep -aq 'Please unlock disk'", (TESTVM / "holttest1d" / "ht1.sh").read_text())

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(self.MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.access(self.MAKE, os.X_OK))
        other, iso = self.t / "other.iso", self.t / "sparkylinux-8.4-x86_64-xfce.iso"
        img, w = self.t / "rescue.img", self.t / "w"
        for f in (other, iso, img):
            f.write_text("x")
        for args, why in ((["sparky84", "/x", "/y", "/z"], "NAME is sparky"),
                          (["sparky", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["sparky"], "usage:"),
                          (["sparky", other, "/y", w], "the ISO should be sparkylinux-8.4-x86_64-xfce.iso"),
                          (["sparky", iso, self.t / "none.img", w], "no such rescue image")):
            r = subprocess.run([BASH, str(self.MAKE), *map(str, args)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)
            self.assertFalse(w.exists())
        # A built guest is never overwritten.
        w.mkdir()
        (w / "sparky.qcow2").write_text("x")
        exe(self.t / "add-ssh-key.sh", "#!/bin/sh\nexit 0\n")
        r = subprocess.run([BASH, str(self.MAKE), "sparky", str(iso), str(img), str(w)], capture_output=True, text=True,
                           timeout=30, env={**os.environ, "ADD_SSH_KEY": str(self.t / "add-ssh-key.sh")})
        self.assertEqual(r.returncode, 1)
        self.assertTrue("already exists; move it away" in r.stderr or "needs " in r.stderr, r.stderr)
        self.assertEqual(sorted(p.name for p in w.iterdir()), ["sparky.qcow2"])

    def test_builder_keeps_a_failures_evidence(self):
        text = self.MAKE.read_text()
        keep = function("keep_evidence", text)
        for want in ('"$work"/sq/*.log', '"$work"/sq/*.png', '"$work"/sq/vars.fd', '"$work"/vm-run.log',
                     'install -m 600 "$work/sq/keys/$f"', "failed-$(date"):
            self.assertIn(want, keep)
        # What it copies: never the stick's copy, the fake mybig512 with the ISO or setup.sh.
        copied = "\n".join(line for line in keep.splitlines() if not line.lstrip().startswith("#"))
        for never in ("stick", "mybig512", ".raw", "setup.sh"):
            self.assertNotIn(never, copied)
        self.assertIn("if ((rc != 0)); then keep_evidence || :; fi", function("cleanup", text))
        # Kept, and the work dir gone, also when the check boot's VM died by itself.
        for vm in ("true & qemu_pid=$!; wait $qemu_pid", "qemu_pid="):
            work = self.t / "work"
            work.mkdir()
            r = self.bash(f"work={work}\nkeep_evidence() {{ echo KEPT; }}\n{function('cleanup', text)}"
                          f"trap cleanup EXIT\n{vm}\nexit 1\n")
            self.assertEqual((r.returncode, r.stdout), (1, "KEPT\n"), r.stderr)
            self.assertFalse(work.exists())

    def test_builder_shellcheck(self):
        sc = shutil.which("shellcheck")
        if not sc:
            self.skipTest("no shellcheck")
        r = subprocess.run([sc, "-S", "warning", str(self.MAKE), str(QEMU)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        # --guest-vars: the installer's entry, as the A100 boots through it (ht1.sh's GVARS).
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOSPKTEST --memory 4096"', text)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOSPKTEST ")
        self.assertEqual(re.search(r"^ISO_NAME=(\S+)$", text, re.M).group(1), pinned("ISO_NAME"))
        for f in ('"$work/sq/keys/disk-passphrase" console-passphrase', ">root-password", '"$work/sq/keys/id_ed25519" id_ed25519',
                  ">vm-run-options", 'cp "$work/sq/vars.fd" uefi-vars.fd', 'mv internal.qcow2 "$DISK"', "DISK=$name.qcow2",
                  "SPARKY_GUEST=$name", "SPARKY_GUEST_SETUP=$work/setup.sh", "qemu-img snapshot -c fresh-install",
                  "console-boot.py", "== INSTALLED", "devpath=Partition"):
            self.assertIn(f, text)
        # ht1.sh types a guest's console-passphrase at every boot, boots it on
        # copies of uefi-vars.fd with --no-secure-boot (GVARS), and reads its
        # vm-run-options and id_ed25519 from ~/backotter-work/vms/GUEST.
        ht1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
        for f in ("console-passphrase", 'gkey=$W/vms/$G/id_ed25519', '$W/vms/$G/vm-run-options', "W=/home/m/backotter-work",
                  '--guest-vars) d=${o[++i]}', "devpath=Partition\\(", '" --no-secure-boot "'):
            self.assertIn(f, ht1)


class RealRun(unittest.TestCase):
    # BackShot1 passed on the A100 (2026-12-14), with bko-holt's support for
    # ID=sparky (os/sparky); the rehearsal still proves the install only.
    DOC = TESTVM.parent / "docs" / "design" / "sparky.md"

    def test_doc_records_the_pass(self):
        doc = self.DOC.read_text()
        real = doc[doc.index("## Real run"):doc.index("## Open doubts")]
        self.assertIn("**PASS on 2026-12-14**", real)
        self.assertIn("sparky-8.4-20261214-110145", real)
        self.assertIn('("sparky", "8", "SparkyLinux 8")', doc)

    def test_doc_has_the_guest(self):
        doc = self.DOC.read_text()
        guest = doc[doc.index("## The farm guest (sparky)"):doc.index("## HoltTest")]
        for want in ("make-sparky.sh", "SPARKY_GUEST", "--guest-vars uefi-vars.fd", "cmp-run.sh --reserve 8 12"):
            self.assertIn(want, guest)

    def test_rehearsal_header_says_install_only(self):
        head = QTEXT[:QTEXT.index("set -euo pipefail")]
        self.assertIn("never a backup", head)
        self.assertIn("PASSED on the A100", head)
        self.assertNotIn("BLOCKED", head)


if __name__ == "__main__":
    unittest.main()
