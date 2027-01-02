"""mocaccino-bootstrap.sh (testvm/realworld: MocaccinoOS v26.12 KDE on the
A100, from the rescue stick, laid out as MocaccinoOS's
Calamares 3.4.2 does "Erase disk" with "Encrypt system") and its QEMU
rehearsal: the arguments, and the installer's rules as the script's own
functions run them from its text: the partition table (doAutopartition's
4 KiB-aligned end), /etc/fstab and /etc/crypttab to the byte as the fstab
module's Python formats them, GRUB's command line and the grubcfg module's
rewrite of /etc/default/grub (GRUB_ENABLE_CRYPTODISK=y), the mocaccino
module's locale.gen rewrite against its own Python, the keyboard module's
files, dracutlukscfg's file, the users module's /etc/hosts, the kernel's
name as mocaccino-dracut reads it, settings.conf's exec sequence, the
passphrase file's shape.  The rehearsal: what it stages (`backshot1
stage`'s scripts), its three boots, family A (attended) as bs1-luks and
backshot1 have it; with TOOLS_DIR its restore round (bs1-qemu.py
--luks-grub --source-probe, then restored-check): the arguments, its
checks' helpers on samples of the dump, the plan and the probe.  No root,
no disk: the script stops at its root check.  Runs on bash 3.2."""

import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("mocaccino-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "mocaccino-bootstrap.sh"
QEMU = TESTVM / "realworld" / "mocaccino-bootstrap-qemu.sh"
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
    assert m, f"no {name}= in mocaccino-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"$', TEXT, re.M)
    assert m, f"no {name}=\"...\" in mocaccino-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "GPT_OVERHEAD", "ROOT_NAME", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "fstab_line",
             "crypttab_line", "fstab_text", "crypttab_text", "grub_cmdline", "grub_default_params",
             "grub_default_rewrite", "locale_bases", "mocaccino_locale_gen_rewrite", "locale_conf_text",
             "vconsole_rewrite", "x11_keyboard_text", "dracut_luks_conf_text", "hosts_text", "kernel_version",
             "sshd_includes_dropins", "exec_sequence"]


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


def locale_gen_py(lines, locale_conf):
    """The mocaccino module's setup_locales, step 2 (main.py, as on
    mocaccinoOS/os-commons e6d2464c8f), on a list of lines."""
    required_bases = set()
    for val in locale_conf.values():
        if val and val not in ("C", "POSIX"):
            base = val.split(".")[0].split("@")[0]
            required_bases.add(base)
    new_lines = []
    found_bases = set()
    for line in lines:
        stripped = line.strip()
        if not stripped:
            new_lines.append(line)
            continue
        content = stripped.lstrip("# ").split()
        first_word = content[0] if content else ""
        line_base = first_word.split(".")[0].split("@")[0]
        if line_base in required_bases:
            if line_base not in found_bases:
                new_lines.append(f"{line_base}.UTF-8 UTF-8\n")
                found_bases.add(line_base)
        elif not stripped.startswith("#"):
            new_lines.append(f"# {line}")
        else:
            new_lines.append(line)
    for base in sorted(required_bases):
        if base not in found_bases:
            new_lines.append(f"{base}.UTF-8 UTF-8\n")
    return "".join(new_lines)


LOCALE_KEYS = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
               "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]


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
        iso = "/mnt/bs1-backup/backshot1/mocaccino/MocaccinoOS-KDE-0.20261201.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOMOCTEST", iso, "/mnt/bs1-backup/backshot1/keys", "moctest")

    def test_bad_command_lines(self):
        iso, keys = "/x/m.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "m.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "2b0d871f5e167845ce450e876bb506f5b1c3c53db21484ef522d1ac81c59a895")
        self.assertEqual(pinned("ISO_NAME"), "MocaccinoOS-KDE-0.20261201.iso")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("GPT_OVERHEAD")), ("2", "300", "67"))
        self.assertEqual(pinned("ROOT_NAME"), "root")
        self.assertEqual((pinned("SWAP_FILE_MIB"), pinned("KEYFILE_BYTES")), ("512", "2048"))

    def test_efi_id_is_the_branding_sanitized(self):
        # The bootloader module's efi_label: bootloaderEntryName with " /()"
        # made "_-__".
        self.assertEqual(quoted("DISTRIBUTOR").translate(str.maketrans(" /()", "_-__")), pinned("EFI_ID"))
        self.assertEqual(quoted("DISTRIBUTOR"), "Mocaccino Linux")

    def test_installer_lists(self):
        self.assertEqual(quoted("GROUPS_WANTED").split(),
                         ["users", "lp", "video", "wheel", "audio", "cdrom", "cdrw", "scanner", "usb", "plugdev",
                          "vboxusers", "vboxsf", "vboxguest", "messagebus", "lpadmin"])
        self.assertEqual(quoted("LUET_REMOVE").split(),
                         ["mocaccino/live-setup", "system/mocaccino-calamares", "apps/calamares", "repository/livecd"])
        self.assertEqual(quoted("SERVICES").split()[0], "enable:NetworkManager")
        self.assertIn("disable:cpupower-frequency-set", quoted("SERVICES").split())

    def test_kpmcore_and_module_commands(self):
        self.assertIn('live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$ROOTP" <"$KEY"', TEXT)
        self.assertIn('live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"', TEXT)
        self.assertIn('live mkfs.fat -F32 -I -v "$ESP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "/dev/mapper/$MAP"', TEXT)
        self.assertIn('in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"', TEXT)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force", TEXT)
        self.assertIn("grub-mkconfig -o /boot/grub/grub.cfg", TEXT)
        self.assertIn("mocaccino-dracut --rebuild-all --force", TEXT)
        self.assertIn("luet_rm kernel/mocaccino-lts-initramfs", TEXT)
        self.assertIn("useradd -m -U -s /bin/bash -c", TEXT)
        self.assertIn("printf '%%wheel ALL=(ALL) ALL\\n'", TEXT)
        # The installer's order: the initramfs package goes, dracut runs,
        # then the installer's packages go; grubcfg after the mocaccino module.
        order = ["luet_rm kernel/mocaccino-lts-initramfs", "mocaccino-dracut --rebuild-all --force",
                 'for p in $LUET_REMOVE; do luet_rm "$p"; done', "grub_default_rewrite \"$GRUB_DEFAULTS\"",
                 "in_root grub-install", "grub-mkconfig -o"]
        code = TEXT.index("# --- Arguments")
        self.assertEqual([TEXT.index(o, code) for o in order], sorted(TEXT.index(o, code) for o in order))

    def test_passphrase_only_on_stdin(self):
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: nothing of BackShot1's unlock.
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("keyscript", "unlock-key", "rd.luks.key", "cryptomount -k"):
            self.assertNotIn(word, code)

    def test_os_prober_off_and_back(self):
        self.assertIn('chmod a-x "$prober"', TEXT)
        self.assertLess(TEXT.index('chmod a-x "$prober"'), TEXT.index("in_root grub-mkconfig"))
        self.assertLess(TEXT.index("in_root grub-mkconfig"), TEXT.index('chmod "$OSPROBER_MODE" "$prober"'))


class Layout(Base):
    @staticmethod
    def want(lss, total):
        mib = 1048576 // lss
        e = total - 67
        last = e - (e + 1) % 8 if lss == 512 else e
        s2 = (2 + 300) * mib
        return ["label: gpt",
                f"start={2 * mib}, size={300 * mib}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
                f'start={s2}, size={last - s2 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"']

    def test_sfdisk_512(self):
        # The rehearsal's 40 GiB disk, and the A100's 512 GB one.
        for total in (83886080, 1000215216, 1000215215, 1000215211):
            got = self.out(f"layout_sfdisk 512 {total}").splitlines()
            self.assertEqual(got, self.want(512, total))
            end = int(re.search(r"start=(\d+), size=(\d+)", got[2]).group(1)) + int(re.search(r"size=(\d+), type=0FC", got[2]).group(1)) - 1
            self.assertEqual((end + 1) % 8, 0, "the root ends on a 4 KiB boundary")
            self.assertLessEqual(end, total - 34, "inside GPT's last usable sector")
        self.assertEqual(self.out("layout_sfdisk 512 83886080").splitlines()[1:], [
            "start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            'start=618496, size=83267512, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"'])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096 10485760").splitlines(), self.want(4096, 10485760))
        self.assertEqual(self.out("layout_sfdisk 4096 10485760").splitlines()[1:], [
            "start=512, size=76800, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            'start=77312, size=10408382, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"'])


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
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} none luks"),
                         crypttab_py(MAP, "UUID=" + UUID, "none", "luks") + "\n")

    def fstab(self, ssd):
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1),
                 fstab_py("/swapfile", "swap", "swap", "defaults", 0)]
        if ssd == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        self.assertEqual(self.out(f"fstab_text ABCD-1234 {MAP} {ssd}"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))

    def test_fstab_ssd(self):
        # The A100's NVMe.
        self.fstab("yes")

    def test_fstab_hard_disk(self):
        self.fstab("no")

    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID}"),
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", "luks") + "\n")

    def test_rehearsal_crypttab_pattern(self):
        r = subprocess.run([BASH, "-c", function("want_crypttab", QTEXT) + f"want_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        line = crypttab_py(MAP, "UUID=" + UUID, "none", "luks")
        self.assertRegex(line, r.stdout.strip())


# MocaccinoOS's /etc/default/grub as its apps/grub package leaves Gentoo's
# (GRUB_DISTRIBUTOR to Mocaccino, the command line, the background, then two
# lines appended), shortened.
GRUB_IMAGE = """# If you change this file, run 'grub-mkconfig -o /boot/grub/grub.cfg' afterwards to update
# /boot/grub/grub.cfg.

GRUB_DISTRIBUTOR="Mocaccino"

# Default menu entry
#GRUB_DEFAULT=0

# Append parameters to the linux kernel command line for non-recovery entries
GRUB_CMDLINE_LINUX_DEFAULT="quiet splash rd.udev.log-priority=3"

# Uncomment to enable cryptodisk
  #GRUB_ENABLE_CRYPTODISK=y

GRUB_BACKGROUND="/boot/grub/grub-background.png"

GRUB_DISABLE_OS_PROBER=false
GRUB_DISABLE_BOOTNEXT=true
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

    def test_cmdline_dracut_plymouth(self):
        f = self.tmpfile(GRUB_IMAGE)
        out = self.out(f"grub_cmdline {UUID} {MAP} yes yes $(grub_default_params {f})")
        self.assertEqual(out, f"quiet rd.luks.uuid={UUID} splash rd.udev.log-priority=3\n")

    def test_cmdline_no_plymouth(self):
        out = self.out(f"grub_cmdline {UUID} {MAP} no yes quiet splash rd.udev.log-priority=3 rd.luks.uuid=zz resume=/x")
        self.assertEqual(out, f"quiet rd.luks.uuid={UUID} rd.udev.log-priority=3\n")

    def test_rewrite_image_file(self):
        f = self.tmpfile(GRUB_IMAGE)
        cmd = f"quiet rd.luks.uuid={UUID} splash rd.udev.log-priority=3"
        got = self.out(f"grub_default_rewrite {f} '{cmd}' 'Mocaccino Linux' yes")
        want = self.rewrite_py(GRUB_IMAGE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{cmd}'",
                                            "GRUB_DISTRIBUTOR": "'Mocaccino Linux'", "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        self.assertIn("GRUB_DISTRIBUTOR='Mocaccino Linux'\n", got)
        # The commented-out line becomes the setting, in its place.
        self.assertEqual(got.count("GRUB_ENABLE_CRYPTODISK"), 1)
        self.assertIn("# Uncomment to enable cryptodisk\nGRUB_ENABLE_CRYPTODISK=y\n", got)
        self.assertIn("GRUB_DISABLE_OS_PROBER=false\n", got)

    def test_rewrite_appends(self):
        text = "#GRUB_DISTRIBUTOR=x\nGRUB_DISTRIBUTOR=y\nGRUB_SAVEDEFAULT=true\n"
        f = self.tmpfile(text)
        got = self.out(f"grub_default_rewrite {f} 'quiet' 'Mocaccino Linux' yes")
        want = self.rewrite_py(text, {"GRUB_CMDLINE_LINUX_DEFAULT": "'quiet'", "GRUB_DISTRIBUTOR": "'Mocaccino Linux'",
                                      "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        # ext4: GRUB_SAVEDEFAULT is left as it was.
        self.assertIn("GRUB_SAVEDEFAULT=true\n", got)
        self.assertTrue(got.endswith("GRUB_CMDLINE_LINUX_DEFAULT='quiet'\nGRUB_ENABLE_CRYPTODISK=y\n"))

    def test_rewrite_without_cryptodisk(self):
        f = self.tmpfile(GRUB_IMAGE)
        got = self.out(f"grub_default_rewrite {f} quiet 'Mocaccino Linux' no")
        self.assertIn("#GRUB_ENABLE_CRYPTODISK=y\n", got)


# Gentoo's /etc/locale.gen, shortened, with an active line and comments the
# module's rule touches.
LOCALE_GEN = """# /etc/locale.gen: list all of the locales you want to have on your system.
#
# The format of each line:
# <locale name> <charset>
#
#en_US ISO-8859-1
#en_US.UTF-8 UTF-8
#ja_JP.EUC-JP EUC-JP
#de_DE@euro ISO-8859-15
# en_US is the default
C.UTF8 UTF-8

	#\tfr_FR.UTF-8 UTF-8
"""


class Locale(Base):
    def check_gen(self, text, values):
        f = self.tmpfile(text)
        args = " ".join(values)
        want = locale_gen_py(text.splitlines(True), dict(zip(LOCALE_KEYS, values)))
        self.assertEqual(self.out(f"mocaccino_locale_gen_rewrite {f} {args}"), want)
        return want

    def test_locale_gen_en_us(self):
        want = self.check_gen(LOCALE_GEN, ["en_US.UTF-8"] * 10)
        self.assertIn("\nen_US.UTF-8 UTF-8\n#ja_JP", want)
        self.assertNotIn("#en_US", want)
        self.assertIn("# C.UTF8 UTF-8\n", want)

    def test_locale_gen_mixed_and_appended(self):
        values = ["en_US.UTF-8", "nl_NL.UTF-8", "C", "POSIX", "de_DE@euro", "en_US.UTF-8", "fr_FR.UTF-8",
                  "en_US.UTF-8", "pt_BR.UTF-8", "en_US.UTF-8"]
        want = self.check_gen(LOCALE_GEN, values)
        self.assertTrue(want.endswith("nl_NL.UTF-8 UTF-8\npt_BR.UTF-8 UTF-8\n"))

    def test_locale_bases(self):
        self.assertEqual(self.out("locale_bases en_US.UTF-8 C POSIX de_DE@euro sr_RS.UTF-8@latin en_US ''").split(),
                         ["de_DE", "en_US", "sr_RS"])

    def test_locale_conf(self):
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in LOCALE_KEYS))

    def test_vconsole(self):
        self.assertEqual(self.out("vconsole_rewrite /nonexistent/vconsole.conf us"), "KEYMAP=us\n")
        f = self.tmpfile("FONT=ter-v16n\n  KEYMAP=de\nKEYMAP_TOGGLE=x\nKEYMAP=fr")
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), "FONT=ter-v16n\nKEYMAP=us\nKEYMAP_TOGGLE=x\nKEYMAP=us\n")
        f = self.tmpfile("FONT=x\n")
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), "FONT=x\nKEYMAP=us\n")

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

    def test_dracut_luks_conf(self):
        # DracutLuksCfgJob's CONFIG_FILE_HEADER and CONFIG_FILE_CRYPTTAB_KEYFILE_LINE.
        self.assertEqual(self.out("dracut_luks_conf_text"),
                         "# Configuration file automatically written by the Calamares system installer\n"
                         "# (This file is written once at install time and should be safe to edit.)\n"
                         "# Enables support for LUKS full disk encryption with single sign on from GRUB.\n"
                         "\n"
                         "# force installing /etc/crypttab even if hostonly=\"no\", install the keyfile\n"
                         "install_items+=\" /etc/crypttab /crypto_keyfile.bin \"\n")

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text a100"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  a100\n")


SETTINGS = """---
modules-search: [ local ]
sequence:
- show:
  - welcome
  - locale
  - partition
- exec:
  - partition
  - mount
  - unpackfs
  - machineid
  - fstab
  - locale
  - keyboard
  - luksbootkeyfile
  - dracutlukscfg
  - users
  - displaymanager
  - networkcfg
  - hwclock
  - services-systemd
  - mocaccino
  - grubcfg
  - bootloader
  - umount
- show:
  - finished
branding: default
"""


class Image(Base):
    def test_exec_sequence(self):
        f = self.tmpfile(SETTINGS)
        self.assertEqual(self.out(f"exec_sequence {f}").strip(), quoted("EXEC_SEQUENCE"))

    def test_kernel_version(self):
        # The ISO's own (MocaccinoOS-KDE-0.20261201.iso's rootfs.squashfs).
        self.assertEqual(self.out("kernel_version kernel-vanilla-x86_64-6.18.65-mocaccino"), "vanilla 6.18.65\n")
        self.assertEqual(self.out("kernel_version kernel-vanilla-x86_64-6.18.67-mocaccino"), "vanilla 6.18.67\n")
        self.assertEqual(self.out("kernel_version kernel-vanilla-x86_64-6.18-mocaccino"), "vanilla 6.18\n")
        for name in ("bzImage", "kernel-vanilla-aarch64-6.18.67-mocaccino", "kernel-vanilla-x86_64-6.18.67",
                     "vmlinuz-6.18.67", "kernel-vanilla-x86_64--mocaccino"):
            self.assertEqual(self.out(f"kernel_version {name}"), "", name)


    def test_sshd_include(self):
        # The ISO's sshd_config: its one active line is the Include, quoted.
        for text, want in (('#Port 22\nInclude "/etc/ssh/sshd_config.d/*.conf"\n', 0),
                           ("Include /etc/ssh/sshd_config.d/*.conf\n", 0),
                           ('  Include  "/etc/ssh/sshd_config.d/*.conf"  \n', 0),
                           ('#Include "/etc/ssh/sshd_config.d/*.conf"\n', 1),
                           ('Include "/etc/ssh/other.d/*.conf"\n', 1),
                           ('Include "/etc/ssh/sshd_config.d/*.conf\n', 1),
                           ("PermitRootLogin no\n", 1)):
            f = self.tmpfile(text)
            rc, _, err = self.sh(f"sshd_includes_dropins {f}")
            self.assertEqual(rc, want, (text, err))
        self.assertIn('sshd_includes_dropins "$T/etc/ssh/sshd_config" || die', TEXT)


# The top level of the ISO's rootfs.squashfs (unsquashfs -lls), its links
# left out: no sys.
SQUASHFS_TOP = "boot dev etc home media mnt opt proc root run tmp usr var".split()


class Mounts(unittest.TestCase):
    """The live root's and the target's mount points, with mount faked: it
    stops on a mount point that isn't a directory."""

    FAKE_MOUNT = 'mount() { local a; for a; do :; done; [[ -d $a ]] || { echo "mount point $a does not exist"; exit 32; }; }\n'

    def test_live_mount_points_on_the_isos_top_level(self):
        start = TEXT.index('mkdir -p "$L"/{dev,proc,sys,run,tmp}')
        end = TEXT.index('\n', TEXT.index('mount --bind "$W/iso" "$L/tmp/mnt/device"'))
        block = TEXT[start:end + 1]
        self.assertLess(start, TEXT.index('mount --rbind /sys "$L/sys"'))
        with tempfile.TemporaryDirectory() as t:
            live = Path(t, "live")
            for d in SQUASHFS_TOP:
                (live / d).mkdir(parents=True)
            Path(t, "iso").mkdir()
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nL={live} W={t}\n{self.FAKE_MOUNT}{block}echo mounted\n"],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertIn("mounted", r.stdout)
            self.assertTrue((live / "sys").is_dir())
            # Without the mkdir, the ISO's tree stops it as the first rehearsal
            # stopped.
            shutil.rmtree(live / "sys")
            unmade = block.replace('mkdir -p "$L"/{dev,proc,sys,run,tmp}', ":")
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nL={live} W={t}\n{self.FAKE_MOUNT}{unmade}echo mounted\n"],
                               capture_output=True, text=True, timeout=30)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("/sys does not exist", r.stdout)

    def test_target_mount_points_made_first(self):
        # The mount module's os.makedirs before each mount, /sys included,
        # which the squashfs hasn't and unpackfs's rsync leaves in place.
        start = TEXT.index('mount -t ext4 -o defaults "/dev/mapper/$MAP" "$T"')
        end = TEXT.index('\n', TEXT.index('mount -t efivarfs'))
        block = TEXT[start:end + 1]
        with tempfile.TemporaryDirectory() as t:
            tgt, live = Path(t, "target"), Path(t, "live")
            tgt.mkdir()
            (live / "run" / "lock").mkdir(parents=True)
            # sysfs, faked: efivars is the kernel's, under the fresh /sys mount.
            fake = self.FAKE_MOUNT + f'mkdir() {{ command mkdir "$@"; [[ $* != *"{tgt}/sys" ]] || command mkdir -p "{tgt}/sys/firmware/efi/efivars"; }}\n'
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nT={tgt} L={live} MAP=m ESP=/dev/x1\n{fake}{block}echo mounted\n"],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            for d in ("boot/efi", "dev", "proc", "run/lock", "sys"):
                self.assertTrue((tgt / d).is_dir(), d)
        rsync = TEXT[TEXT.index("live rsync -aHAXSr"):]
        rsync = rsync[:rsync.index('"$TL"')]
        self.assertNotIn("--delete", rsync)
        for x in ("/proc/", "/sys/", "/dev/", "/run/", "/run/udev/", "/run/lock/", "/sys/firmware/efi/efivars/"):
            self.assertIn(f"--exclude {x} ", rsync)


class Tools(unittest.TestCase):
    """What the script runs where: the live root's tools, the image's."""

    def tools(self, start):
        m = re.search(rf"^for t in ({start}[^;]*); do", TEXT, re.M | re.S)
        self.assertTrue(m, start)
        return m.group(1).replace("\\\n", " ").split()

    def test_live_tools(self):
        # unpackfs stops when the live system has no unsquashfs.
        self.assertEqual(self.tools("sfdisk"), ["sfdisk", "mkfs.fat", "mkfs.ext4", "cryptsetup", "rsync", "unsquashfs",
                                                "mkswap", "systemd-machine-id-setup", "python3"])

    def test_image_tools(self):
        got = self.tools("luet")
        for t in ("luet", "mocaccino-dracut", "dracut", "lsinitrd", "grub-install", "grub-mkconfig", "efibootmgr",
                  "locale-gen", "env-update", "chpasswd", "getent", "cryptsetup", "systemctl", "ssh-keygen"):
            self.assertIn(t, got)
        code = "\n".join(l for l in TEXT.splitlines() if not l.lstrip().startswith("#"))
        for t in re.findall(r"\bin_root ([a-z][a-z0-9.-]+)", code):
            if t not in ("sh", "rm", "ln", "chown", "id", "hwclock"):
                self.assertIn(t, got, t)

    def test_initramfs_rebuilt_not_the_live_one(self):
        # The live initramfs has mocaccino-dracut's very name: its sum, taken
        # before the luet uninstall, must differ from the result's.
        taken = TEXT.index('live_initramfs=$(sha256sum 2>/dev/null <"$T$INITRAMFS"')
        self.assertLess(taken, TEXT.index("luet_rm kernel/mocaccino-lts-initramfs"))
        checked = TEXT.index('[[ $(sha256sum <"$T$INITRAMFS" | cut -d\' \' -f1) != "$live_initramfs" ]] ||')
        self.assertLess(TEXT.index("in_root mocaccino-dracut --rebuild-all --force"), checked)
        self.assertLess(checked, TEXT.index("in_root lsinitrd -m"))

    def test_rehearsal_initramfs_check(self):
        # /boot/Initrd (the ISO's link to the live initramfs's name) may stay:
        # the rebuilt image is told by its crypttab.
        self.assertNotIn("test ! -e /boot/Initrd", QTEXT)
        self.assertIn('lsinitrd "$i" | grep -qE "(^|[[:space:]])etc/crypttab$"', QTEXT)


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
            self.assertNotIn(p.decode("latin-1"), out.replace("mocaccino-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: mocaccino-bootstrap-qemu.sh TEST_IMG ISO [TOOLS_DIR] WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/mocaccino", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("mocaccino-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-MOCACCINO-INSTALL-OK", QTEXT)
        self.assertIn("BKO-MOCACCINO-INSTALL-OK", TEXT)

    # The rehearsals' sshd -T root-login check, in either form:
    #   check "sshd -T: ..." grep -q.. 'RX' "$W/$n-sshd.txt"
    #   checkv "sshd -T: ..." SHOW grep -q.. 'RX' "$W/$n-sshd.txt"
    # (checkv NAME SHOW CMD...: SHOW, "..." or '...', is what a failure prints).
    SSHD_T = re.compile(
        r"""^\s*(?:check "sshd -T: [^"]*"|checkv "sshd -T: [^"]*" (?:"(?:[^"\\]|\\.)*"|'[^']*'))"""
        r""" grep (-q\w*) '([^']*)' "\$W/\$n-sshd\.txt"\s*$""", re.M)
    # Any check or checkv line of that name on the same file: each must parse.
    SSHD_T_ANY = re.compile(r"""^\s*checkv? "sshd -T: .*"\$W/\$n-sshd\.txt"\s*$""", re.M)
    # MocaccinoOS 26.12's sshd -T prints "PermitRootLogin prohibit-password"
    # (rehearsal): the keyword matches in any case, the line still whole.
    SSHD_T_CASES = (("PermitRootLogin prohibit-password", 0), ("permitrootlogin prohibit-password", 0),
                    ("PermitRootLogin without-password", 0), ("permitrootlogin without-password", 0),
                    ("PermitRootLogin yes", 1), ("permitrootlogin no", 1),
                    ("PermitRootLogin prohibit-password-x", 1), ("# permitrootlogin prohibit-password", 1),
                    ("xpermitrootlogin prohibit-password", 1))

    def sshd_T_misses(self, flags, rx):
        """The sample lines on which grep FLAGS RX's status isn't the one wanted."""
        if "x" not in flags:
            return ["no -x"]
        miss = []
        for line, want in self.SSHD_T_CASES:
            r = subprocess.run(["grep", flags, rx], input=line + "\n", text=True, capture_output=True)
            if r.returncode != want:
                miss.append(line)
        return miss

    def test_sshd_T_check_forms(self):
        # Both forms parse, SHOW in either quoting; unrelated checkv lines don't.
        found = (
            """    check "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"\n"""
            """    checkv "sshd -T: permitrootlogin prohibit-password/without-password (root by key only)" "@cat '$W/$n-sshd.txt'" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"\n"""
            """    checkv "sshd -T: root by key" 'grep -i "^permitrootlogin" /etc/ssh/sshd_config' grep -qxE '(permitrootlogin|PermitRootLogin) (prohibit-password|without-password)' "$W/$n-sshd.txt"\n"""
            """    checkv "sshd -T: root by key" "@echo \\"$(cat '$W/$n-sshd.txt')\\"" grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"\n""")
        got = self.SSHD_T.findall(found)
        self.assertEqual(len(got), 4, got)
        self.assertEqual(len(self.SSHD_T_ANY.findall(found)), 4)
        for flags, rx in got:
            self.assertEqual(self.sshd_T_misses(flags, rx), [], rx)
        unrelated = (
            """    checkv "bs1-adopt passes" "@echo 'exit $rc'; tail -n 15 '$W/adopt.log'" test "$rc" = 0\n"""
            """    checkv "the record: family A (attended)" "@cat '$W/luks-record.txt'" grep -qE "$(want_family_a)" "$W/luks-record.txt"\n"""
            """    checkv "hostname is $HOST" 'cat /etc/hostname' grep -qixE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"\n"""
            """    check "sshd -T: PubkeyAuthentication yes" grep -qixE 'pubkeyauthentication yes' "$W/kaos-sshd.txt"\n"""
            """    check "sshd -T: x" "@cat '$W/$n-sshd.txt'" grep -qixE 'permitrootlogin prohibit-password' "$W/$n-sshd.txt"\n"""
            """    checkv "sshd -T: x" grep -qixE 'permitrootlogin prohibit-password' "$W/$n-sshd.txt"\n""")
        self.assertEqual(self.SSHD_T.findall(unrelated), [])
        # Near misses in either form are caught: case-sensitive, no -x, too loose.
        for line in (
                """    checkv "sshd -T: r" "@cat '$W/$n-sshd.txt'" grep -qxE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"\n""",
                """    checkv "sshd -T: r" "@cat '$W/$n-sshd.txt'" grep -qiE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"\n""",
                """    checkv "sshd -T: r" "@cat '$W/$n-sshd.txt'" grep -qixE 'permitrootlogin .*' "$W/$n-sshd.txt"\n""",
                """    check "sshd -T: r" grep -qxE 'permitrootlogin (prohibit-password|without-password)' "$W/$n-sshd.txt"\n"""):
            (flags, rx), = self.SSHD_T.findall(line)
            self.assertNotEqual(self.sshd_T_misses(flags, rx), [], line)

    def test_sshd_T_match_is_case_blind(self):
        # Every rehearsal with this check, check or checkv form.
        seen, bad = [], []
        for q in sorted(QEMU.parent.glob("*-bootstrap-qemu.sh")):
            text = q.read_text()
            got = self.SSHD_T.findall(text)
            self.assertEqual(len(got), len(self.SSHD_T_ANY.findall(text)),
                             f"{q.name}: an sshd -T check on $n-sshd.txt this test can't read")
            for flags, rx in got:
                seen.append(q.name)
                miss = self.sshd_T_misses(flags, rx)
                if miss:
                    bad.append(f"{q.name}: grep {flags} '{rx}': {miss}")
        self.assertEqual(bad, [])
        self.assertIn(QEMU.name, seen)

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
        self.assertIn('local s=${1%%\\[*}', TEXT)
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
            # [[ -b ]] stands in for the fakes' devices, which don't exist.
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

    def test_writes_resolve_inside_the_target(self):
        self.assertNotIn("Calamares.log", "\n".join(l for l in TEXT.splitlines() if not l.lstrip().startswith("#")))
        files = re.search(r'^WRITE_FILES="([^"]*)"', TEXT, re.M | re.S).group(1).split()
        dirs = re.search(r'^WRITE_DIRS="([^"]*)"', TEXT, re.M | re.S).group(1).split()
        for f in ("root/.ssh/authorized_keys", "etc/ssh/sshd_config.d/10-backshot1.conf", "etc/fstab", "swapfile"):
            self.assertIn(f, files)
        for d in ("etc", "etc/ssh", "etc/default", "root/.ssh"):
            self.assertIn(d, dirs)
        self.assertIn('realpath -m -- "$T/$f"', TEXT)
        self.assertEqual(len(re.findall(r"^check_writes$", TEXT, re.M)), 2)
        self.assertLess(TEXT.index("luet_rm kernel/mocaccino-lts-initramfs"), [m.start() for m in re.finditer(r"^check_writes$", TEXT, re.M)][1])

    def test_rehearsal_passphrase_never_on_a_command_line(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn('$(cat "$PASS")', code)
        self.assertNotRegex(code, r"\$\(<\s*\"?\$PASS")

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"^PORT=\$\{{\d:-{port}\}}", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))

    def test_rehearsal_port_probe_passes_time_wait_not_a_listener(self):
        """Every rehearsal's free-port probe, run as its vm() runs it: a port
        whose last boot left TIME_WAIT sockets (its ssh sessions through the
        forward; QEMU's own listener sets SO_REUSEADDR and binds past them)
        is free, a port with a listener on it (another VM's forward, which
        sets SO_REUSEADDR too) is taken.  Mocaccino's third boot died on the
        first before the probe set SO_REUSEADDR."""
        probe = re.compile(r"""^\s*python3 -c '([^']*)' "\$PORT" 2>/dev/null \|\|\n\s*die "127\.0\.0\.1:\$PORT is taken \(another session's VM\?\)""", re.M)
        probes = {}
        for q in sorted((TESTVM / "realworld").glob("*-bootstrap-qemu.sh")):
            text = q.read_text()
            if "is taken (another session's VM?)" in text:
                m = probe.findall(function("vm", text))
                self.assertEqual(len(m), 1, q.name)
                probes[q.name] = m[0]
        self.assertIn(QEMU.name, probes)

        def free(code, port):
            return subprocess.run([sys.executable, "-c", code, str(port)],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                  timeout=30).returncode == 0

        def listener():
            s = socket.socket()
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            s.bind(("127.0.0.1", 0))
            s.listen()
            return s, s.getsockname()[1]

        # A listener, in another process, as another session's QEMU.
        held = subprocess.Popen([sys.executable, "-c",
            "import socket, sys; s = socket.socket(); "
            "s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); "
            "s.bind(('127.0.0.1', 0)); s.listen(); "
            "print(s.getsockname()[1], flush=True); sys.stdin.read()"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        try:
            port = int(held.stdout.readline())
            for name, code in probes.items():
                self.assertFalse(free(code, port), f"{name}: a listener on the port")
        finally:
            held.stdin.close()
            held.wait(timeout=30)

        # TIME_WAIT only: the server side closes first, as sshd's end of a
        # forwarded session does through QEMU.
        lst, port = listener()
        cli = socket.create_connection(("127.0.0.1", port))
        acc, _ = lst.accept()
        acc.close()
        time.sleep(0.2)
        cli.close()
        lst.close()
        time.sleep(0.2)
        if sys.platform.startswith("linux"):
            # The fixture holds: the probe without SO_REUSEADDR fails here.
            self.assertFalse(free('import socket, sys; socket.socket().bind(("127.0.0.1", int(sys.argv[1])))', port))
        for name, code in probes.items():
            self.assertTrue(free(code, port), f"{name}: only TIME_WAIT on the port")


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
        for want in ("vm rescue rescue", "vm mocaccino drive typed", "vm mocaccino-nodrive - typed",
                     "adopt mocaccino\n", "bs1-verify --unlock", "UNLOCK=attended", "no_leak /etc /root /var/log /boot",
                     "console-boot.py", "type-luks-passphrase.py", "Slot [0-9]+ opened"):
            self.assertIn(want, QTEXT)
        # No drive-only boot: family A unlocks nothing from the drive.
        self.assertNotIn("UNLOCK=drive", QTEXT)
        # The three, and the restore round's restored-check (TOOLS_DIR).
        self.assertEqual(re.findall(r"^\s*vm (\S+)", QTEXT, re.M), ["rescue", "mocaccino", "mocaccino-nodrive", "restored-check"])
        for f in ("console-boot.py", "omarchy/type-luks-passphrase.py"):
            self.assertTrue((TESTVM / f).is_file(), f)

    def test_family_a_record(self):
        r = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + "want_family_a"],
                           capture_output=True, text=True, timeout=30)
        pat = r.stdout.strip()
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        # bs1-luks's reason: lk_grub_luks puts GRUB's first.  (Its dracut
        # branch adds its own family-A reason after it: lk_current_image
        # finds mocaccino-dracut's image, which has no systemd module;
        # docs/design/mocaccino.md.)
        grub = ("GRUB asks for the passphrase of " + MAP + " before Linux: /boot is inside LUKS"
                " (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)")
        rec = f"family=A\ngenerator=dracut\nvolumes=''\nreason='{grub}'\n"
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(rec)
        self.addCleanup(os.unlink, f.name)
        out = subprocess.run([BASH, "-c", f'. "{f.name}" && {fields}'], capture_output=True, text=True).stdout.strip()
        self.assertRegex(out, pat)
        self.assertNotRegex(out.replace("family=A", "family=S"), pat)
        dracut_only = out.replace(grub, "dracut without its systemd module (rd.luks.key needs the command line)")
        self.assertNotRegex(dracut_only, pat)

    def test_bs1_has_family_a_for_this(self):
        # What docs/design/mocaccino.md says BackShot1 does with this install:
        # GRUB opening /boot from LUKS is attended (lk_grub_luks, its reason
        # first), and the cycle refuses an attended run that no Pi can type
        # for.  lk_current_image
        # knows mocaccino-dracut's /boot/initramfs-vanilla-x86_64-K too, so
        # the dracut branch says family A as well (its image has no systemd
        # module: test_bs1_mocaccino.py).
        luks = (BS1 / "bs1-luks").read_text()
        self.assertIn("lk_grub_luks", luks)
        self.assertIn('unhandled=("$(grub_luks_reason "$g")" ${unhandled[@]+"${unhandled[@]}"})', luks)
        self.assertIn("GRUB asks for the passphrase of", (BS1 / "bs1-common").read_text())
        img = re.search(r"^lk_current_image\(\) \{.*?^\}", luks, re.M | re.S).group(0)
        self.assertIn('"${LK_CUR_ROOT-}/boot/initramfs-"*"-$(uname -m)-$k"', img)
        shtools.attended_cycle(self, BS1 / "backshot1")

    def test_vm_typed_wraps_qemu_in_console_boot(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOMOCTEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            for args, wrapped in (("mocaccino drive typed", True), ("rescue rescue", False), ("mocaccino-nodrive - typed", True),
                                  ("restored-check restored typed", True)):
                log.unlink(missing_ok=True)
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=2993 INTERNAL=/i.qcow2 HERE=/h PASS=/p RD=/rd\n"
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
                if args.split()[1] == "restored":
                    # bs1-qemu.py's restored disk, drive, NVRAM and firmware
                    # (rw1a: no Secure Boot code, no SMM).
                    self.assertIn("file=/rd/internal.qcow2", drives)
                    self.assertIn("nvme,drive=internal,serial=BKOINTERNAL", drives)
                    self.assertIn("file=/rd/drive.qcow2", drives)
                    self.assertIn("usb-storage,bus=usb.0,drive=bs1drive,serial=BKOBACKUPA", drives)
                    self.assertIn("if=pflash,format=raw,unit=1,file=/rd/vars.fd", drives)
                    self.assertIn("file=/o/OVMF_CODE_4M.fd", drives)
                    self.assertNotIn("secboot", drives)
                    self.assertEqual(argv[argv.index("-machine") + 1], "q35")
                else:
                    self.assertIn("nvme,drive=internal,serial=BKOMOCTEST", drives)
                    self.assertIn(f"if=pflash,format=raw,unit=1,file={t}/vars.fd", drives)
                    self.assertIn("file=/o/OVMF_CODE_4M.secboot.fd", drives)



# A plan's boot stage as bko-holt load prints it for this install with
# bs1-restore's --key-file (holt/src/scenarios/mocaccino.rs's lines; the
# script elided).
PLAN = """# bko-holt load plan for /mnt/bs1-backup/backshot1/runs/r/layout.json
#
# Disks:
#   nvme0n1 -> /dev/nvme0n1

# ---- assemble ----
cryptsetup luksFormat --type luks1 --uuid=UUID --key-file=/mnt/bs1-backup/backshot1/keys/disk-passphrase /dev/nvme0n1p2

# ---- boot ----
# luks-UUID: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside --key-file's
cryptsetup luksAddKey --key-file=/mnt/bs1-backup/backshot1/keys/disk-passphrase /dev/nvme0n1p2 /mnt/bko-target/crypto_keyfile.bin
# MocaccinoOS: /boot/initramfs-vanilla-x86_64-6.18.65-mocaccino remade by mocaccino-dracut --rebuild-all (each kernel with an image, under its own type; none made for a kernel without one)
chroot /mnt/bko-target sh -c 'd=/etc/dracut.conf.d; mocaccino-dracut --rebuild-all </dev/null; s=$?' sh /etc/crypttab /crypto_keyfile.bin
chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Mocaccino_Linux --no-nvram
# the fallback loader, EFI/boot/bootx64.efi, a copy of GRUB on the source, renewed with it
cp /mnt/bko-target/boot/efi/EFI/Mocaccino_Linux/grubx64.efi /mnt/bko-target/boot/efi/EFI/boot/bootx64.efi
GRUB_DISABLE_OS_PROBER=true chroot /mnt/bko-target grub-mkconfig -o /boot/grub/grub.cfg
efibootmgr --quiet --create --disk /dev/nvme0n1 --part 1 --label Mocaccino_Linux --loader '\\EFI\\Mocaccino_Linux\\grubx64.efi'

# ---- close ----
umount -R /mnt/bko-target

# Nothing was written."""

PROBE_BEFORE = """luetdb /var/luet/db/luet.db 1f2e3d 2026-12-12_10:00:00.123456789_+0000
luetcopies 
initramfs initramfs-vanilla-x86_64-6.18.65-mocaccino 1765533600
link Initrd initramfs-vanilla-x86_64-6.18.65-mocaccino
link bzImage kernel-vanilla-x86_64-6.18.65-mocaccino
dracutconfd 2026-12-12_09:00:00.000000000_+0000
keepconf 0
"""


# LUKS_KEYS's output on a LUKS1 container as MocaccinoOS's installer makes
# it (run 7's slots: the passphrase's 0, the key file's 1).
LUKS1_RAW = """== passphrase
Key slot 0 unlocked.
Command successful.
rc 0
== keyfile
Key slot 1 unlocked.
Command successful.
rc 0
== luksDump
LUKS header information for /dev/nvme0n1p2

Version:       \t1
Cipher name:   \taes
Cipher mode:   \txts-plain64
Hash spec:     \tsha256
Payload offset:\t4096
MK bits:       \t512
MK digest:     \t1a 2b 3c 4d 5e 6f 70 81 92 a3 b4 c5 d6 e7 f8 09 1a 2b 3c 4d
MK salt:       \t11 22 33 44 55 66 77 88 99 00 aa bb cc dd ee ff
               \t11 22 33 44 55 66 77 88 99 00 aa bb cc dd ee ff
MK iterations: \t123456
UUID:          \te142fb5b-2c2a-4969-80dd-8ea729c1b683

Key Slot 0: ENABLED
\tIterations:         \t2007843
\tSalt:               \t3c 4d 5e 6f 70 81 92 a3 b4 c5 d6 e7 f8 09 1a 2b
\t                      \t3c 4d 5e 6f 70 81 92 a3 b4 c5 d6 e7 f8 09 1a 2b
\tKey material offset:\t8
\tAF stripes:            \t4000
Key Slot 1: ENABLED
\tIterations:         \t1000
\tSalt:               \t01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f 10
\t                      \t01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f 10
\tKey material offset:\t512
\tAF stripes:            \t4000
""" + "".join(f"Key Slot {n}: DISABLED\n" for n in range(2, 8)) + "rc 0\n"

LUKS2_RAW = """== passphrase
Key slot 0 unlocked.
rc 0
== keyfile
Key slot 1 unlocked.
rc 0
== luksDump
LUKS header information
Version:       \t2
UUID:          \te142fb5b-2c2a-4969-80dd-8ea729c1b683

Data segments:
  0: crypt
\toffset: 16777216 [bytes]
Keyslots:
  0: luks2
\tKey:        512 bits
\tPBKDF:      argon2id
\tTime cost:  4
  1: luks2
\tPBKDF:      pbkdf2
\tIterations: 1000
Tokens:
Digests:
  0: pbkdf2
\tIterations: 99999
rc 0
"""


class RehearsalRestoreRound(unittest.TestCase):
    """The restore round (TOOLS_DIR): its arguments, bs1-qemu.py's flags it
    needs, and its checks' helpers, run from the script's text on samples."""

    def bash(self, body, **kw):
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + body], capture_output=True, text=True, timeout=30, **kw)

    def files(self, **texts):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        for name, text in texts.items():
            Path(d, name).write_text(text)
        return d

    def test_arguments_old_and_new_forms(self):
        block = re.search(r"^USAGE=.*?^PORT=.*?\n", QTEXT, re.M | re.S).group(0)
        for args, want in (("img iso /w", "TOOLS= W=/w PORT=2996"),
                           ("img iso /w 3001", "TOOLS= W=/w PORT=3001"),
                           ("img iso /t /w", "TOOLS=/t W=/w PORT=2996"),
                           ("img iso /t /w 3001", "TOOLS=/t W=/w PORT=3001")):
            r = self.bash(f"set -- {args}\n{block}echo \"TOOLS=$TOOLS W=$W PORT=$PORT\"")
            self.assertEqual(r.stdout.strip(), want, args + r.stderr)
        r = self.bash(f"set -- a b c d e f\n{block}echo ran")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("[TOOLS_DIR] WORK_DIR", r.stderr)

    def test_tools_dir_must_hold_this_branchs_bko_holt(self):
        d = self.files(img="x", iso="x")
        tools = Path(d, "tools")
        tools.mkdir()
        exe(tools / "rustic-bko", "#!/bin/sh\necho rustic-bko 0\n")
        for body, want in (("#!/bin/sh\necho bko-holt 0\n", "has no MocaccinoOS initramfs step"),):
            exe(tools / "bko-holt", body)
            r = subprocess.run([BASH, str(QEMU), f"{d}/img", f"{d}/iso", str(tools), f"{d}/w"],
                               capture_output=True, text=True, timeout=30, env={**os.environ, "DISK_DIR": f"{d}/disk"})
            self.assertNotEqual(r.returncode, 0)
            self.assertIn(want, r.stderr)
            self.assertFalse(Path(d, "w", "keys").exists(), "refused before anything is made")
        r = subprocess.run([BASH, str(QEMU), f"{d}/img", f"{d}/iso", f"{d}/nosuch", f"{d}/w"], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "DISK_DIR": f"{d}/disk"})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("no TOOLS_DIR", r.stderr)
        # bs1-qemu.py's disks never in WORK_DIR (the RAM disk).
        env = {k: v for k, v in os.environ.items() if k != "DISK_DIR"}
        r = subprocess.run([BASH, str(QEMU), f"{d}/img", f"{d}/iso", str(tools), f"{d}/w"], capture_output=True, text=True, timeout=30, env=env)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("needs DISK_DIR", r.stderr)
        # The refusal reads what os/mocaccino's binary has: its step's text.
        self.assertIn('"mocaccino-dracut --rebuild-all </dev/null; s=$?; "',
                      (TESTVM.parent / "holt" / "src" / "load" / "commands" / "scripts.rs").read_text())

    def test_bs1_qemu_call(self):
        self.assertIn('python3 "$HERE/backshot1/bs1-qemu.py" "$IMG" "$G" "$TOOLS" "$RD" --port "$BS1_PORT" --luks-typed --luks-monitor --luks-grub \\\n'
                      '        --source-probe "$W/source-probe.sh"', QTEXT)
        for want in ('ln -s "$INTERNAL" "$G/mocaccino.qcow2"', 'cp "$W/vars.fd" "$G/uefi-vars.fd"', 'cp "$PASS" "$G/console-passphrase"',
                     'echo "--uefi --no-secure-boot" >"$G/vm-run-options"', "RD=$D/bs1", "BS1_PORT=${BS1_PORT:-3096}",
                     "grep -qx '  (LUKS: A)'", "grep -qx 'UNLOCK=attended'", '"$RD/console-restored1.log"'):
            self.assertIn(want, QTEXT)
        port = re.search(r"^BS1_PORT=\$\{BS1_PORT:-(\d+)\}", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            self.assertNotRegex(other.read_text(), rf"PORT=\$\{{\d:-{port}\}}", other.name)

    def test_bs1_qemu_luks_grub_and_source_probe(self):
        q = (BS1 / "bs1-qemu.py").read_text()
        for flag in ('"--luks-grub"', '"--source-probe"'):
            self.assertIn(flag, q)
        self.assertIn('source_probe("before")\n    rc, out = root.show("bash /mnt/bs1-backup/backshot1/bs1-backup --preflight")', q)
        self.assertIn('source_probe("after")\n    root.run("umount /mnt/bs1-backup; " + POWEROFF)', q)
        self.assertIn('print(f"probe {when}: {ln}", flush=True)', q)
        # The keyboard waits for GRUB's console to say a key slot opened.
        m = re.search(r"^AFTER_GRUB = \((.*?)\)\n", q, re.M | re.S)
        code = "".join(eval(x) for x in re.findall(r"r'[^']*'|r\"\"\".*?\"\"\"", m.group(1), re.S))  # noqa: S307 (our own literals)
        d = self.files(log="GRUB\r\nSlot 1 opened\r\n", empty="nothing yet")
        r = subprocess.run(["sh", "-c", code, "sh", f"{d}/log", "echo", "typed"], capture_output=True, text=True, timeout=10)
        self.assertEqual(r.stdout, "typed\n")
        p = subprocess.Popen(["sh", "-c", code, "sh", f"{d}/empty", "echo", "typed"], stdout=subprocess.PIPE, text=True)
        time.sleep(3)
        self.assertIsNone(p.poll(), "it waits while GRUB hasn't opened a key slot")
        with open(f"{d}/empty", "a") as f:
            f.write("\nSlot 0 opened\n")
        self.assertEqual(p.communicate(timeout=10)[0], "typed\n")

    def test_source_probe_is_plain_sh(self):
        probe = re.search(r"^SOURCE_PROBE='([^']*)'$", QTEXT, re.M).group(1)
        r = subprocess.run(["sh", "-n"], input=probe, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        keys = {ln.split()[0] for ln in probe.splitlines() if "echo \"" in ln for ln in [ln[ln.index('echo "') + 6:]]}
        self.assertEqual(keys, {"luetdb", "luetcopies", "initramfs", "link", "dracutconfd", "keepconf"})

    def helpers(self, *names):
        return "".join(function(n, QTEXT) for n in names)

    def test_same_and_remade(self):
        newer = PROBE_BEFORE.replace("1765533600", "1765540000")
        d = self.files(before=PROBE_BEFORE, after=PROBE_BEFORE, restored=newer,
                       touched=PROBE_BEFORE.replace("1f2e3d", "999999"), copies=PROBE_BEFORE.replace("luetcopies ", "luetcopies /run/bko-holt/luet-db.42 "),
                       old=PROBE_BEFORE, extra=newer + "initramfs initramfs-6.18.65-mocaccino.img 1765540000\n",
                       nolink=newer.replace("link Initrd initramfs-vanilla-x86_64-6.18.65-mocaccino", "link Initrd -"),
                       empty="")
        h = self.helpers("fields", "same", "remade")

        def ok(call):
            return self.bash(h + call).returncode == 0
        self.assertTrue(ok(f"same luetdb {d}/before {d}/after"))
        self.assertFalse(ok(f"same luetdb {d}/before {d}/touched"))
        self.assertFalse(ok(f"same luetdb {d}/empty {d}/empty"), "no database read is no proof")
        self.assertEqual(self.bash(h + f"fields luetcopies {d}/after").stdout.strip(), "")
        self.assertEqual(self.bash(h + f"fields luetcopies {d}/copies").stdout.strip(), "/run/bko-holt/luet-db.42")
        self.assertTrue(ok(f"remade {d}/before {d}/restored"))
        self.assertFalse(ok(f"remade {d}/before {d}/old"), "not remade: the same mtime")
        self.assertFalse(ok(f"remade {d}/before {d}/extra"), "a new image")
        self.assertFalse(ok(f"remade {d}/empty {d}/restored"))
        self.assertTrue(ok(f"same link {d}/before {d}/restored"))
        self.assertFalse(ok(f"same link {d}/before {d}/nolink"))
        self.assertTrue(ok(f"same dracutconfd {d}/before {d}/restored"))
        # The round's own check of the copies: a line, and nothing on it.
        self.assertIn("! grep -q '^luetcopies .*[^ ]'", QTEXT)

    def test_luet_copies_of_both_readers(self):
        """Rehearsal run 5: bs1-common's package list changed luet.db during
        bs1-backup.  The probe lists the copies of bko-holt's dump and of
        bs1-common's luet_packages; the restored system's luet.db must be the
        source's after bs1-verify's package list, with no copy left; and
        bs1-backup's packages.txt is luet's list, read from its copy."""
        probe = re.search(r"^SOURCE_PROBE='([^']*)'$", QTEXT, re.M).group(1)
        self.assertIn("ls -d /run/bko-holt/luet-db.* /run/bs1-luet.* 2>/dev/null", probe)
        self.assertIn('same luetdb "$W/probe-before.txt" "$W/probe-restored.txt"', QTEXT)
        self.assertIn("! grep -q '^luetcopies .*[^ ]' '$W/probe-restored.txt'", QTEXT)
        self.assertIn("baseline/packages.txt' >\"$W/bs1-packages.txt\"", QTEXT)
        self.assertIn("grep -qE '^[^[:space:]/]+/[^[:space:]]+$' \"$W/bs1-packages.txt\"", QTEXT)
        # The packages.txt check: luet's lines yes, the fallback line no.
        for text, want in (("apps/grub-2.16-r2+3\nlayers/system-x-0.20261210\n", 0), ("luet listed no installed packages\n", 1)):
            d = self.files(p=text)
            r = subprocess.run(["grep", "-qE", "^[^[:space:]/]+/[^[:space:]]+$", f"{d}/p"])
            self.assertEqual(r.returncode, want, text)

    def test_dump_checks(self):
        import json
        u = UUID
        good = {"boot": {"packages": {"dracut": "112+1", "grub": "2.12+5"},
                         "initramfs": {"generator": "dracut", "dracut_key": {"file": "/crypto_keyfile.bin", "present": True,
                                                                             "luks_uuid": [u], "opens": {u: True}}}}}
        d = self.files(good=json.dumps(good),
                       no=json.dumps({**good, "boot": {**good["boot"], "initramfs": {"dracut_key": {"opens": {u: False}}}}}),
                       older=json.dumps({"boot": {"packages": {}, "initramfs": {"dracut_key": {"present": True}}}}),
                       bad="not json")
        h = self.helpers("dracut_key_opens", "packages_filled")
        self.assertEqual(self.bash(h + f"dracut_key_opens {d}/good {u}").returncode, 0)
        for f in ("no", "older", "bad"):
            self.assertNotEqual(self.bash(h + f"dracut_key_opens {d}/{f} {u}").returncode, 0, f)
        self.assertNotEqual(self.bash(h + f"dracut_key_opens {d}/good 00000000-0000-0000-0000-000000000000").returncode, 0)
        self.assertEqual(self.bash(h + f"packages_filled {d}/good").returncode, 0)
        self.assertNotEqual(self.bash(h + f"packages_filled {d}/older").returncode, 0)

    def test_plan_boot_in_order(self):
        lines = PLAN.splitlines()

        def run(text):
            d = self.files(plan=text)
            return self.bash(self.helpers("boot_stage", "plan_boot_in_order") + f"plan_boot_in_order {d}/plan")
        r = run(PLAN)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertRegex(r.stdout, r"^luksAddKey 2, mocaccino-dracut 4, grub-install 5, cp 7, grub-mkconfig 8, efibootmgr 9$")
        i = {k: next(n for n, ln in enumerate(lines) if k in ln and not ln.startswith("#"))
             for k in ("luksAddKey", "mocaccino-dracut", "grub-install", "cp ", "grub-mkconfig", "efibootmgr")}
        # Each one missing, or out of order, fails; so does --force anywhere.
        for k, n in i.items():
            self.assertNotEqual(run("\n".join(lines[:n] + lines[n + 1:])).returncode, 0, f"without {k}")
        swapped = list(lines)
        swapped[i["grub-install"]], swapped[i["mocaccino-dracut"]] = swapped[i["mocaccino-dracut"]], swapped[i["grub-install"]]
        self.assertNotEqual(run("\n".join(swapped)).returncode, 0, "grub-install before the initramfs")
        self.assertNotEqual(run(PLAN.replace("--no-nvram", "--no-nvram --force")).returncode, 0)
        self.assertNotEqual(run(PLAN.replace("--rebuild-all </dev/null", "--rebuild-all --force </dev/null")).returncode, 0)
        self.assertNotEqual(run(PLAN.replace("--bootloader-id=Mocaccino_Linux", "--bootloader-id=Mocaccino")).returncode, 0)
        # A comment that names --force is no command.
        self.assertEqual(run(PLAN.replace("# MocaccinoOS:", "# MocaccinoOS (no --force):")).returncode, 0)
        # Only the boot stage counts: the same lines in another stage don't.
        moved = PLAN.replace("# ---- boot ----", "# ---- mount ----")
        self.assertNotEqual(run(moved).returncode, 0)

    def luks_keys_text(self):
        return re.search(r"^LUKS_KEYS='(.*?)'$", QTEXT, re.M | re.S).group(1)

    def test_luks_summary_luks1(self):
        r = self.bash(self.helpers("luks_summary") + "luks_summary", input=LUKS1_RAW)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "version 1\n"
                         "slot 0: enabled iterations=2007843 opens=passphrase\n"
                         "slot 1: enabled iterations=1000 opens=keyfile\n"
                         + "".join(f"slot {n}: disabled iterations=- opens=-\n" for n in range(2, 8))
                         + "passphrase: rc=0 slot=0\nkeyfile: rc=0 slot=1\n")
        # Both keys in one slot; the passphrase refused.
        both = LUKS1_RAW.replace("Key slot 1 unlocked.", "Key slot 0 unlocked.")
        refused = LUKS1_RAW.replace("Key slot 0 unlocked.\nCommand successful.\nrc 0",
                                    "No key available with this passphrase.\nrc 2")
        out = self.bash(self.helpers("luks_summary") + "luks_summary", input=both).stdout
        self.assertIn("slot 0: enabled iterations=2007843 opens=passphrase+keyfile\n", out)
        self.assertIn("slot 1: enabled iterations=1000 opens=-\n", out)
        out = self.bash(self.helpers("luks_summary") + "luks_summary", input=refused).stdout
        self.assertIn("slot 0: enabled iterations=2007843 opens=-\n", out)
        self.assertIn("passphrase: rc=2 slot=-\n", out)

    def test_luks_summary_luks2_and_nothing(self):
        r = self.bash(self.helpers("luks_summary") + "luks_summary", input=LUKS2_RAW)
        self.assertEqual(r.stdout, "version 2\n"
                         "slot 0: enabled iterations=- opens=passphrase\n"
                         "slot 1: enabled iterations=1000 opens=keyfile\n"
                         "passphrase: rc=0 slot=0\nkeyfile: rc=0 slot=1\n", "a digest's Iterations is no slot's")
        r = self.bash(self.helpers("luks_summary") + "luks_summary", input="ssh: connect refused\n")
        self.assertEqual(r.stdout, "version -\npassphrase: rc=- slot=-\nkeyfile: rc=- slot=-\n")

    def test_luks_keys_is_plain_sh_passphrase_on_stdin(self):
        code = self.luks_keys_text()
        r = subprocess.run(["sh", "-n"], input=code, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(re.findall(r"--key-file=\S+", code), ["--key-file=-", "--key-file=/crypto_keyfile.bin"])
        self.assertEqual(code.count("</dev/null"), 2, "only the passphrase's open reads stdin")
        self.assertLess(code.index("--key-file=-"), code.index("luksDump"))
        self.assertIn('luks_keys "$W/luks-source.txt" /dev/nvme0n1p2 source\n', QTEXT)
        self.assertIn('luks_keys "$W/luks-restored.txt" "$dev" restored\n', QTEXT)
        self.assertIn('raw=$(on root "d=\'$2\'; $LUKS_KEYS" <"$PASS" 2>&1 || true)', QTEXT)
        # The source's, before bs1-adopt; the restored, after dev= is read.
        self.assertLess(QTEXT.index('luks_keys "$W/luks-source.txt"'), QTEXT.index("adopt mocaccino\n"))
        self.assertLess(QTEXT.index("dev=$(sed -n 's/^dev //p'"), QTEXT.index('luks_keys "$W/luks-restored.txt"'))

    def test_luks_keys_writes_the_file(self):
        """luks_keys with ssh replaced by a local sh and a fake cryptsetup:
        the file's form, the passphrase only on stdin and in no file."""
        pw = "abc123def456ghi789jkl012"
        d = self.files(PASS=pw, dump=LUKS1_RAW.split("== luksDump\n")[1].rsplit("rc 0", 1)[0])
        b = Path(d, "bin")
        b.mkdir()
        exe(b / "cryptsetup", f"""#!/bin/sh
echo "$*" >>{d}/argv
case "$*" in
*luksDump*) cat {d}/dump ;;
*--key-file=-*) if [ "$(cat)" = "$(cat {d}/PASS)" ]; then echo "Key slot 0 unlocked."; echo "Command successful."; exit 0; fi
                echo "No key available with this passphrase."; exit 2 ;;
*--key-file=/crypto_keyfile.bin*) echo "Key slot 1 unlocked."; echo "Command successful." ;;
esac
""")
        body = (f'fails=()\nPASS={d}/PASS\nLUKS_KEYS=\'{self.luks_keys_text()}\'\n'
                'on() { shift; sh -c "$1"; }\n'
                + self.helpers("check", "luks_summary", "luks_keys")
                + f'luks_keys {d}/luks-source.txt /dev/nvme0n1p2 source\necho "fails=${{#fails[@]}}"\n')
        r = self.bash(body, env={**os.environ, "PATH": f"{b}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("  ok    the passphrase is not in luks-source.txt\n", r.stdout)
        self.assertIn("        slot 0: enabled iterations=2007843 opens=passphrase\n", r.stdout)
        self.assertTrue(r.stdout.endswith("fails=0\n"), r.stdout)
        text = Path(d, "luks-source.txt").read_text()
        head, raw = text.split("\n\n", 1)
        self.assertEqual(head.splitlines()[0], "# source: /dev/nvme0n1p2, cryptsetup luksDump and the slot each key opens"
                         " (open --test-passphrase --verbose)")
        self.assertEqual(head.splitlines()[1:4], ["version 1", "slot 0: enabled iterations=2007843 opens=passphrase",
                                                  "slot 1: enabled iterations=1000 opens=keyfile"])
        self.assertEqual(head.splitlines()[-2:], ["passphrase: rc=0 slot=0", "keyfile: rc=0 slot=1"])
        self.assertTrue(raw.startswith("== passphrase\nKey slot 0 unlocked.\n"), raw)
        self.assertIn("Key Slot 7: DISABLED\n", raw)
        self.assertNotIn(pw, text)
        self.assertNotIn(pw, Path(d, "argv").read_text())
        self.assertIn("--key-file=- /dev/nvme0n1p2", Path(d, "argv").read_text())


if __name__ == "__main__":
    unittest.main()
