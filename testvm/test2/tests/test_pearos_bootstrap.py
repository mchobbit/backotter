"""pearos-bootstrap.sh (testvm/realworld: pearOS NiceC0re 2026.11 on the
A100, from the rescue stick, laid out as pearOS's
Calamares 3.4.2 does "Erase disk" with "Encrypt system") and its QEMU
rehearsal: the arguments, the installer files it pins, and the installer's
rules as the script's own functions run them from its text: the partition
table (the ESP's GPT name EFI, doAutopartition's 4 KiB-aligned end),
/etc/fstab and /etc/crypttab to the byte as the fstab module's Python
formats them, initcpiocfg's mkinitcpio.conf against its own Python, GRUB's
command line and the grubcfg module's rewrite of /etc/default/grub
(cryptdevice=, GRUB_ENABLE_CRYPTODISK=y), localecfg's locale.gen rewrite
against its own Python, the keyboard module's files, settings.conf's exec
sequence, the shellprocess commands as the script reads them (yaml) and
expands them, the passphrase file's shape.  The rehearsal: what it stages
(`backshot1 stage`'s scripts), its three boots, family A (attended, the
volume own) as bs1-luks and backshot1 have it.  No root, no disk: the
script stops at its root check.  Runs on bash 3.2."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("pearos-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "pearos-bootstrap.sh"
QEMU = TESTVM / "realworld" / "pearos-bootstrap-qemu.sh"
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
    assert m, f"no {name}= in pearos-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"$', TEXT, re.M)
    assert m, f"no {name}=\"...\" in pearos-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "GPT_OVERHEAD", "ESP_NAME", "ROOT_NAME", "GUID_ESP", "GUID_LINUX",
                     "ENTROPY_MIN"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "fstab_line",
             "crypttab_line", "fstab_text", "crypttab_text", "vconsole_rewrite", "x11_keyboard_text",
             "default_keyboard_text", "locale_gen_rewrite", "locale_conf_text", "initcpio_hooks", "initcpio_rewrite",
             "grub_cmdline", "grub_default_params", "grub_default_rewrite", "exec_sequence", "entropy_bytes",
             "shellprocess_expand", "stale_entries"]


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


RE_IS_COMMENT = re.compile("^ *#")
RE_TRAILING_COMMENT = re.compile("#.*$")
RE_REST_OF_LINE = re.compile("\\s.*$")


def locale_gen_py(text, locale_conf):
    """localecfg's rewrite_locale_gen (Calamares 3.4.2, as on the ISO), on a
    string."""
    def extract_locale(line):
        line = RE_IS_COMMENT.sub("", line)
        uncommented = line.strip()
        fields = RE_TRAILING_COMMENT.sub("", uncommented).strip().split()
        if len(fields) != 2:
            return "", uncommented
        return RE_REST_OF_LINE.sub("", uncommented), uncommented

    locale_values = set(locale_conf.values())
    locale_values.add("en_US.UTF-8")
    enabled, seen, out = {}, set(), []
    for line in text.splitlines(True):
        c = bool(RE_IS_COMMENT.match(line))
        locale, uncommented = extract_locale(line)
        if not c:
            seen.add(locale)
        else:
            for v in locale_values:
                if locale.startswith(v):
                    enabled[locale] = uncommented
        out.append(line)
    out.append("\n###\n#\n# Locales enabled by Calamares\n")
    for locale, line in enabled.items():
        if locale not in seen:
            out.append(line + "\n")
            seen.add(locale)
    for locale in sorted(locale_values):   # one value here: order moot
        if locale not in seen:
            out.append("# Missing: %s\n" % locale)
    return "".join(out)


def features_py(plymouth):
    """initcpiocfg's find_initcpio_features for this layout: useSystemdHook
    false, ESP fat32 at /boot/efi, / ext4 in LUKS, /crypto_keyfile.bin made,
    initcpiocfg.conf's bogus prepend/append/remove."""
    hooks = ["autodetect", "microcode", "kms", "modconf", "block", "keyboard"]
    hooks.insert(0, "udev")
    hooks.insert(0, "base")
    hooks += ["keymap", "consolefont"]
    if plymouth:
        hooks.append("plymouth")
    hooks.append("encrypt")
    files = ["/crypto_keyfile.bin"]
    hooks.append("filesystems")
    hooks.append("fsck")
    hooks = [h for h in (["bogus"] + hooks + ["bogus"]) if h not in ["bogus"]]
    return hooks, [], files, []


def initcpio_py(text, hooks, modules, files, binaries):
    """initcpiocfg's write_mkinitcpio_lines, on a string."""
    out = []
    for line in [x.strip() for x in text.splitlines(True)]:
        if line.startswith("HOOKS"):
            line = f"HOOKS=({str.join(' ', hooks)})"
        elif line.startswith("BINARIES"):
            line = f"BINARIES=({str.join(' ', binaries)})"
        elif line.startswith("MODULES"):
            line = f"MODULES=({str.join(' ', modules)})"
        elif line.startswith("FILES"):
            line = f"FILES=({str.join(' ', files)})"
        out.append(line + "\n")
    return "".join(out)


def grub_params_py(existing, plymouth):
    """grubcfg's kernel parameters, non-systemd naming, / in LUKS."""
    params = ["quiet", f"cryptdevice=UUID={UUID}:{MAP}", f"root=/dev/mapper/{MAP}"]
    if plymouth:
        params.append("splash")
    for p in existing:
        name = p.split("=")[0]
        if name in ("quiet", "resume", "splash"):
            continue
        if not any(q.split("=")[0] == name for q in params):
            params.append(p)
    return " ".join(params)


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
        iso = "/mnt/bs1-backup/backshot1/pearos/pearOS-NiceC0re-2026.11-x86_64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOPEARTEST", iso, "/mnt/bs1-backup/backshot1/keys", "peartest")

    def test_bad_command_lines(self):
        iso, keys = "/x/p.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "p.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "9f3cab6015c99cf013d4a0d62a04312809c6a2d21999a00463ebbb6ea125452c")
        self.assertEqual(pinned("ISO_NAME"), "pearOS-NiceC0re-2026.11-x86_64.iso")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("GPT_OVERHEAD")), ("2", "300", "67"))
        self.assertEqual((pinned("ESP_NAME"), pinned("ROOT_NAME")), ("EFI", "root"))
        self.assertEqual((pinned("KEYFILE_BYTES"), pinned("ENTROPY_MIN")), ("2048", "512"))
        self.assertEqual((pinned("KERNEL_PKG"), pinned("KVER"), pinned("LIVE_USER")),
                         ("linux-cachyos-lts", "6.18.60-2-cachyos-lts", "liveuser"))

    def test_efi_id_is_the_branding_sanitized(self):
        # The bootloader module's efi_label: bootloaderEntryName with " /()"
        # made "_-__".
        self.assertEqual(quoted("DISTRIBUTOR").translate(str.maketrans(" /()", "_-__")), pinned("EFI_ID"))
        self.assertEqual(quoted("DISTRIBUTOR"), "pearOS NiceC0re")

    def test_installer_lists(self):
        self.assertEqual(quoted("PKG_REMOVE").split(),
                         ["calamares", "hwinfo", "squashfs-tools", "linux-atm", "mkinitcpio-archiso",
                          "arch-install-scripts", "ckbcomp", "pearos-livecd-desktop"])
        self.assertEqual(quoted("DM_LIST").split()[:3], ["slim", "plasmalogin", "sddm"])

    def test_installer_files_pinned(self):
        pins = re.search(r'^PINS="([^"]*)"$', TEXT, re.M | re.S).group(1).splitlines()
        paths = []
        for line in pins:
            m = re.fullmatch(r"([0-9a-f]{64}) (\S+)", line)
            self.assertTrue(m, line)
            paths.append(m.group(2))
        self.assertEqual(len(paths), len(set(paths)))
        for p in ("etc/calamares/settings.conf", "etc/calamares/launch.sh", "etc/calamares/scripts/chwd-install",
                  "usr/local/bin/alg-preset", "usr/local/bin/alg-remove-nvidia", "usr/local/bin/alg-finalisation",
                  "etc/calamares/modules/shellprocess-pear-autouser.conf", "etc/calamares/modules/shellprocess-chwd.conf",
                  "etc/calamares/modules/shellprocess-alg-mkinitcpio.conf",
                  "etc/calamares/modules/shellprocess-remove-livecd.conf", "etc/calamares/modules/partition.conf",
                  "etc/calamares/modules/mount.conf", "etc/calamares/modules/fstab.conf", "etc/mkinitcpio.conf",
                  "etc/default/grub", "usr/lib/calamares/modules/initcpiocfg/main.py",
                  "usr/lib/calamares/modules/grubcfg/main.py", "usr/share/calamares/modules/grubcfg.conf"):
            self.assertIn(p, paths)
        self.assertIn('done <<<"$PINS"', TEXT)

    def test_kpmcore_and_module_commands(self):
        self.assertIn('live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$ROOTP" <"$KEY"', TEXT)
        self.assertIn('live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"', TEXT)
        self.assertIn('live mkfs.fat -F32 -I -v "$ESP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "/dev/mapper/$MAP"', TEXT)
        self.assertIn('mount -t vfat -o defaults,umask=0077 "$ESP" "$T/boot/efi"', TEXT)
        self.assertIn('in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"', TEXT)
        self.assertIn('in_root mkinitcpio -p "$KERNEL_PKG"', TEXT)
        self.assertIn('in_root userdel -f -r "$LIVE_USER"', TEXT)
        self.assertIn('in_root pacman -Rs --noconfirm "$p"', TEXT)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force", TEXT)
        self.assertIn("grub-mkconfig -o /boot/grub/grub.cfg", TEXT)
        self.assertIn('"/usr/lib/modules/$KVER/vmlinuz" "$TL/boot/vmlinuz-$KERNEL_PKG"', TEXT)

    def test_steps_in_the_exec_sequence_order(self):
        # Each module of settings.conf's exec sequence, by the line that
        # does it, in the code's order.
        marks = [("partition", "live sfdisk --quiet"), ("mount", 'mount -t ext4 -o defaults "/dev/mapper/$MAP"'),
                 ("unpackfs", "/tmp/bko-squashfs/ \"$TL\""), ("machineid", "live systemd-machine-id-setup"),
                 ("fstab", 'fstab_text "$ESP_UUID"'), ("locale", "/usr/share/zoneinfo/$TZONE\" /etc/localtime"),
                 ("keyboard", 'x11_keyboard_text "$KEYMAP"'), ("localecfg", 'locale_gen_rewrite "$T/etc/locale.gen"'),
                 ("luksbootkeyfile", "luksAddKey"), ("luksopenswaphookcfg", "# luksopenswaphookcfg"),
                 ("shellprocess@algmkinitcpio", "shellprocess algmkinitcpio shellprocess-alg-mkinitcpio.conf target"),
                 ("initcpiocfg", 'initcpio_rewrite "$L/etc/mkinitcpio.conf"'),
                 ("initcpio", 'in_root mkinitcpio -p "$KERNEL_PKG"'), ("removeuser", "in_root userdel -f -r"),
                 ("shellprocess@pear-autouser", "shellprocess pear-autouser shellprocess-pear-autouser.conf live"),
                 ("displaymanager", "for conf in /etc/plasmalogin.conf /etc/sddm.conf"),
                 ("networkcfg", 'cp -P --preserve=mode "$L/etc/resolv.conf"'), ("hwclock", "in_root hwclock --systohc --utc"),
                 ("services-systemd", "# services-systemd: units: []"), ("packages", "in_root pacman -Rs --noconfirm"),
                 ("shellprocess@chwd", "shellprocess chwd shellprocess-chwd.conf live"),
                 ("grubcfg", 'grub_default_rewrite "$GRUB_DEFAULTS"'),
                 ("shellprocess@remove-livecd", "shellprocess remove-livecd shellprocess-remove-livecd.conf target"),
                 ("bootloader", "in_root grub-install"), ("umount", "# umount copies no log")]
        self.assertEqual([m for m, _ in marks], quoted("EXEC_SEQUENCE").split())
        code = TEXT.index("# --- partition: erase")
        at = [TEXT.index(w, code) for _, w in marks]
        self.assertEqual(at, sorted(at))
        # BackShot1's own writes come after the installer's last step.
        self.assertLess(at[-1], TEXT.index('echo "$HOST" >"$T/etc/hostname"'))

    def test_passphrase_only_on_stdin(self):
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: nothing of BackShot1's unlock, and
        # no sshd drop-in (the image's sshd_config has no Include).
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("keyscript", "unlock-key", "rd.luks.key", "cryptomount -k", "cryptkey=", "sshd_config.d/"):
            self.assertNotIn(word, code)

    def test_stock_left_alone(self):
        # Root's empty password and default's NOPASSWD line are pearOS's:
        # the script neither sets a password nor edits sudoers.
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("chpasswd", "passwd -", "usermod", '>"$T/etc/sudoers"', '>>"$T/etc/sudoers"'):
            self.assertNotIn(word, code)


class Layout(Base):
    @staticmethod
    def want(lss, total):
        mib = 1048576 // lss
        e = total - 67
        last = e - (e + 1) % 8 if lss == 512 else e
        s2 = (2 + 300) * mib
        return ["label: gpt",
                f'start={2 * mib}, size={300 * mib}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
                f'start={s2}, size={last - s2 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"']

    def test_sfdisk_512(self):
        for total in (83886080, 1000215216, 1000215215, 1000215211):
            got = self.out(f"layout_sfdisk 512 {total}").splitlines()
            self.assertEqual(got, self.want(512, total))
            start, size = (int(x) for x in re.search(r"start=(\d+), size=(\d+)", got[2]).groups())
            end = start + size - 1
            self.assertEqual((end + 1) % 8, 0, "the root ends on a 4 KiB boundary")
            self.assertLessEqual(end, total - 34, "inside GPT's last usable sector")
        self.assertEqual(self.out("layout_sfdisk 512 83886080").splitlines()[1:], [
            'start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            'start=618496, size=83267512, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"'])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096 10485760").splitlines(), self.want(4096, 10485760))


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
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults,umask=0077", 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1)]
        if ssd == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        self.assertEqual(self.out(f"fstab_text ABCD-1234 {MAP} {ssd}"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))

    def test_fstab_ssd(self):
        self.fstab("yes")

    def test_fstab_hard_disk(self):
        # tmpOptions' default: no tmpfs.
        self.fstab("no")

    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID}"),
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", "luks") + "\n")

    def test_rehearsal_crypttab_pattern(self):
        r = subprocess.run([BASH, "-c", function("want_crypttab", QTEXT) + f"want_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertRegex(crypttab_py(MAP, "UUID=" + UUID, "none", "luks"), r.stdout.strip())


# The image's /etc/default/grub, shortened (its comment lines and the
# commented-out GRUB_ENABLE_CRYPTODISK as the ISO has them).
GRUB_IMAGE = """# GRUB boot loader configuration

GRUB_DEFAULT=0
GRUB_TIMEOUT=5
GRUB_DISTRIBUTOR="Arch"
GRUB_CMDLINE_LINUX_DEFAULT="loglevel=3 quiet"
GRUB_CMDLINE_LINUX=""

# Uncomment to enable booting from LUKS encrypted devices
#GRUB_ENABLE_CRYPTODISK=y

GRUB_DISABLE_RECOVERY=true
GRUB_THEME="/usr/share/grub/themes/pearOS/theme.txt"
#GRUB_SAVEDEFAULT=true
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

    def test_cmdline_image(self):
        f = self.tmpfile(GRUB_IMAGE)
        out = self.out(f"grub_cmdline {UUID} {MAP} yes no $(grub_default_params {f})")
        want = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash loglevel=3"
        self.assertEqual(out, want + "\n")
        self.assertEqual(want, grub_params_py(["loglevel=3", "quiet"], True))

    def test_cmdline_no_plymouth_and_dups(self):
        out = self.out(f"grub_cmdline {UUID} {MAP} no no quiet splash resume=/x root=/dev/sda2 nowatchdog")
        self.assertEqual(out, grub_params_py(["quiet", "splash", "resume=/x", "root=/dev/sda2", "nowatchdog"], False) + "\n")

    def test_rewrite_image_file(self):
        f = self.tmpfile(GRUB_IMAGE)
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash loglevel=3"
        got = self.out(f"grub_default_rewrite {f} '{cmd}' 'pearOS NiceC0re' yes")
        want = self.rewrite_py(GRUB_IMAGE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{cmd}'",
                                            "GRUB_DISTRIBUTOR": "'pearOS NiceC0re'", "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        # The commented-out line becomes the setting, in its place.
        self.assertEqual(got.count("GRUB_ENABLE_CRYPTODISK"), 1)
        self.assertIn("# Uncomment to enable booting from LUKS encrypted devices\nGRUB_ENABLE_CRYPTODISK=y\n", got)
        # ext4: GRUB_SAVEDEFAULT left; os-prober stays off (commented out).
        self.assertIn("#GRUB_SAVEDEFAULT=true\n#GRUB_DISABLE_OS_PROBER=false\n", got)

    def test_alg_finalisation_distributor(self):
        # alg-finalisation's sed after grubcfg: the value grubcfg wrote, in
        # double quotes, which the rehearsal checks for.
        self.assertIn("grep -qx 'GRUB_DISTRIBUTOR=\\\"pearOS NiceC0re\\\"' /etc/default/grub", QTEXT)


# The image's /etc/mkinitcpio.conf, shortened: comments, the archiso lines.
MKINITCPIO_IMAGE = """# vim:set ft=sh
# MODULES
# The following modules are loaded before any boot hooks are
# run.
MODULES=(i915 amdgpu vmwgfx virtio_gpu)

# BINARIES
BINARIES=()

  # FILES
FILES=()

#    HOOKS=(base)
HOOKS=(base udev modconf memdisk archiso archiso_loop_mnt archiso_pxe_common archiso_pxe_nbd archiso_pxe_http archiso_pxe_nfs plymouth block filesystems keyboard)

COMPRESSION="zstd"
#COMPRESSION_OPTIONS=()
"""


class Initcpio(Base):
    def test_hooks(self):
        for ply in (True, False):
            hooks, _, _, _ = features_py(ply)
            self.assertEqual(self.out(f"initcpio_hooks {'yes' if ply else 'no'}").split(), hooks)
        self.assertEqual(self.out("initcpio_hooks yes").strip(),
                         "base udev autodetect microcode kms modconf block keyboard keymap consolefont plymouth encrypt filesystems fsck")

    def test_rewrite(self):
        f = self.tmpfile(MKINITCPIO_IMAGE)
        hooks, modules, files, binaries = features_py(True)
        got = self.out(f"initcpio_rewrite {f} \"$(initcpio_hooks yes)\" /crypto_keyfile.bin")
        self.assertEqual(got, initcpio_py(MKINITCPIO_IMAGE, hooks, modules, files, binaries))
        self.assertIn("\nMODULES=()\n", got)
        self.assertIn("\nFILES=(/crypto_keyfile.bin)\n", got)
        self.assertIn("\n# FILES\n", got)   # stripped, as Python's strip() does
        self.assertIn("#    HOOKS=(base)\n", got)

    def test_rewrite_no_key_file(self):
        f = self.tmpfile("FILES=(x)\n")
        self.assertEqual(self.out(f"initcpio_rewrite {f} 'base' ''"), "FILES=()\n")


# The image's /etc/locale.gen, shortened: its active en_US line (two
# trailing spaces) and the commented lines near it.
LOCALE_GEN = "".join(line + ("  \n" if line[:1] in "#e" and " " in line and not line.startswith("# ") else "\n") for line in (
    "# Configuration file for locale-gen",
    "#",
    "#     <locale> <charset>",
    "#",
    "#en_SG ISO-8859-1",
    "#en_US.UTF-8 UTF-8",
    "en_US.UTF-8 UTF-8",
    "#en_US ISO-8859-1",
    "#fr_FR.UTF-8 UTF-8",
    "#fr_FR@euro ISO-8859-15"))


class Locale(Base):
    def test_locale_gen_en_us(self):
        f = self.tmpfile(LOCALE_GEN)
        got = self.out(f"locale_gen_rewrite {f} en_US.UTF-8")
        self.assertEqual(got, locale_gen_py(LOCALE_GEN, {k: "en_US.UTF-8" for k in LOCALE_KEYS}))
        self.assertTrue(got.endswith("\n###\n#\n# Locales enabled by Calamares\n"))

    def test_locale_gen_enables(self):
        text = LOCALE_GEN.replace("\nen_US.UTF-8 UTF-8  \n", "\n")
        self.assertNotEqual(text, LOCALE_GEN)
        f = self.tmpfile(text)
        got = self.out(f"locale_gen_rewrite {f} en_US.UTF-8")
        self.assertEqual(got, locale_gen_py(text, {"LANG": "en_US.UTF-8"}))
        self.assertTrue(got.endswith("# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n"))

    def test_locale_conf(self):
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in LOCALE_KEYS))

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

    def test_default_keyboard(self):
        self.assertEqual(self.out("default_keyboard_text pc105 us ''"),
                         "# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n"
                         "XKBMODEL=\"pc105\"\nXKBLAYOUT=\"us\"\nXKBVARIANT=\"\"\nBACKSPACE=\"guess\"\n")


# The ISO's settings.conf, shortened: its instances and sequence.
SETTINGS = """---
modules-search: [ local ]
instances:
- id:       chwd
  module:   shellprocess
  config:   shellprocess-chwd.conf
sequence:
- show:
  - welcome
  - locale
  - keyboard
  - partition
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
  - luksbootkeyfile
  - luksopenswaphookcfg
  - shellprocess@algmkinitcpio
  - initcpiocfg
  - initcpio
  - removeuser
  - shellprocess@pear-autouser
  - displaymanager
  - networkcfg
  - hwclock
  - services-systemd
  - packages
  - shellprocess@chwd
  - grubcfg
  - shellprocess@remove-livecd
  - bootloader
  - umount
- show:
  - finished
branding: pearOS
dont-chroot: false
"""

# Shellprocess confs shaped as the ISO's: a top-level timeout, command
# entries, YAML's "\\n" and "\\"" escapes, a leading "-".
SHELLPROCESS = r'''---
i18n:
    name: "Configure pearOS default user and post-install"
dontChroot: true
timeout: 1000
script:
    - command: "mkdir -p ${ROOT}/usr/share"
    - command: "bash -c 'echo \"[Desktop Entry]\" > ${ROOT}/etc/skel/x.desktop'"
    - command: "bash -c \"printf 'default ALL=(ALL) NOPASSWD:ALL\n' >> ${ROOT}/etc/sudoers\""
    - command: "-arch-chroot ${ROOT} /etc/calamares/scripts/chwd-install"
      timeout: 3600
'''


class Image(Base):
    def test_exec_sequence(self):
        f = self.tmpfile(SETTINGS)
        self.assertEqual(self.out(f"exec_sequence {f}").strip(), quoted("EXEC_SEQUENCE"))

    def test_entropy_bytes(self):
        self.assertEqual(self.out("entropy_bytes 256; entropy_bytes 4096; entropy_bytes ''; entropy_bytes x").split(),
                         ["512", "4096", "512", "512"])

    def test_shellprocess_expand(self):
        out = self.out("shellprocess_expand 'cp -r /a ${ROOT}/usr/share/ ${ROOT}/x' /tmp/calamares-root-ab12")
        self.assertEqual(out, "cp -r /a /tmp/calamares-root-ab12/usr/share/ /tmp/calamares-root-ab12/x\n")
        rc, _, _ = self.sh("shellprocess_expand 'echo ${USER}' /t")
        self.assertEqual(rc, 1)

    def test_shellprocess_cmds_reads_yaml(self):
        try:
            import yaml  # noqa: F401
        except ImportError:
            self.skipTest("no yaml here")
        py = re.search(r"^shellprocess_cmds\(\) \{\n.*?<<'PY'\n(.*?)^PY$", TEXT, re.M | re.S).group(1)
        f = self.tmpfile(SHELLPROCESS)
        r = subprocess.run(["python3", "-I", "-", f], input=py, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        recs = r.stdout.split("\0")
        self.assertEqual(recs[-1], "")
        self.assertEqual(recs[:-1], [
            "true",
            "1000\tmkdir -p ${ROOT}/usr/share",
            "1000\tbash -c 'echo \"[Desktop Entry]\" > ${ROOT}/etc/skel/x.desktop'",
            "1000\tbash -c \"printf 'default ALL=(ALL) NOPASSWD:ALL\n' >> ${ROOT}/etc/sudoers\"",
            "3600\t-arch-chroot ${ROOT} /etc/calamares/scripts/chwd-install"])

    def test_shellprocess_runs_as_calamares(self):
        fn = function("shellprocess")
        self.assertIn('if [[ $cmd == -* ]]; then ign=yes cmd=${cmd#-}; fi', fn)
        self.assertIn('in_root timeout "$to" /bin/sh -c "$cmd" </dev/null', fn)
        self.assertIn('live timeout "$to" /bin/sh -c "$cmd" </dev/null', fn)
        self.assertIn("the installer stops here", fn)
        self.assertIn("check_writes", fn)
        # One rc per branch: PIPESTATUS is the pipeline's just run.
        self.assertEqual(fn.count("rc=${PIPESTATUS[0]}"), 2)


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
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("pearos-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: pearos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/pearos", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("pearos-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-PEAROS-INSTALL-OK", QTEXT)
        self.assertIn("BKO-PEAROS-INSTALL-OK", TEXT)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class StaleEntries(Base):
    """An earlier pearOS's firmware entries go before grub-install: GRUB
    2.16's makes none when one with its loader's path is there (x13,
    2027-01-01)."""

    OLD = ("Boot000B* pearOS_NiceC0re\tHD(1,GPT,4cfaa895-c734-4bf4-a269-9e1ec67e7fb4,0x1000,0x96000)/"
           "\\EFI\\pearOS_NiceC0re\\grubx64.efi\n")
    OTHERS = ("BootCurrent: 0006\nTimeout: 0 seconds\nBootOrder: 0005,000B,0003,0006\n"
              "Boot0003* Nitrux\tHD(1,GPT,56de3d6d-36b7-4e3c-9110-062650b542af,0x1000,0x32000)/\\EFI\\Nitrux\\grubx64.efi\n"
              "Boot0005* Kubuntu\tHD(1,GPT,b52df6ef-c371-4be5-9910-f20dd4144c36,0x1000,0x96000)/\\EFI\\ubuntu\\shimx64.efi\n"
              "Boot0006* BKO rescue\tHD(2,GPT,4ebd2890-9f01-42df-81a4-187e8a8286e6,0x1dabf0,0x2838)/\\EFI\\boot\\bootx64.efi\n"
              "Boot0010  Setup\tFvFile(721c8b66-426c-4e86-8e99-3457c46ab0b9)\n"
              "      dp: 04 01 2a 00 / 7f ff 04 00\n")

    def block(self):
        """The script's own lines, from the boot loader's step to grub-install."""
        start = TEXT.index('step "the boot loader"')
        return TEXT[start:TEXT.index("\n", TEXT.index("in_root grub-install", start)) + 1]

    def run_block(self, nvram, fail=""):
        # A fake in_root: efibootmgr -v prints NVRAM, the rest is logged.
        log = self.tmpfile("")
        rc, out, err = self.sh(
            "step() { :; }\nEFI_ID=" + pinned("EFI_ID") + "\n"
            'in_root() { if [[ $* == "efibootmgr -v" ]]; then cat "$NV"; else echo "$*" >>"$LOG"; [[ $* != "$FAIL" ]]; fi; }\n'
            f"NV={self.tmpfile(nvram)} LOG={log} FAIL='{fail}'\n" + self.block())
        return rc, out, err, Path(log).read_text().splitlines()

    def test_earlier_entries_go_before_grub_install(self):
        # By the label, and by the path alone in another case.
        renamed = self.OLD.replace("000B", "00AC", 1).replace("* pearOS_NiceC0re", "* old", 1).replace("grubx64", "GRUBX64")
        rc, out, err, calls = self.run_block(self.OTHERS + self.OLD + renamed)
        self.assertEqual(rc, 0, err)
        self.assertEqual(calls[:-1], ["efibootmgr -q -b 000B -B", "efibootmgr -q -b 00AC -B"])
        self.assertTrue(calls[-1].startswith("grub-install "), calls)
        self.assertIn("NVRAM: deleting Boot000B (pearOS_NiceC0re)\n", out)

    def test_other_systems_entries_stay(self):
        rc, _, err, calls = self.run_block(self.OTHERS)
        self.assertEqual(rc, 0, err)
        self.assertEqual(len(calls), 1, calls)
        self.assertTrue(calls[0].startswith("grub-install "), calls)

    def test_failed_deletion_stops_the_run(self):
        rc, _, err, calls = self.run_block(self.OLD, fail="efibootmgr -q -b 000B -B")
        self.assertEqual(rc, 1)
        self.assertIn("can't delete Boot000B", err)
        self.assertEqual(calls, ["efibootmgr -q -b 000B -B"])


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
        self.assertLess(TEXT.index('zv=$(zpool_vdevs) || die'), TEXT.index("xargs wipefs -aq"))
        self.assertIn('local s=${1%%\\[*}', TEXT)
        self.assertNotIn("2>/dev/null | awk '$2 == \"disk\"", TEXT)

    def test_pins_checked_before_the_erase(self):
        self.assertLess(TEXT.index('done <<<"$PINS"'), TEXT.index("# --- partition: erase"))
        self.assertLess(TEXT.index('[[ $sum == "$ISO_SHA256" ]]'), TEXT.index("# --- partition: erase"))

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
                "/dev/sdc3) printf '/dev/sdc3 part\\n/dev/sdc disk\\n' ;;\n"
                "/dev/sdd3) printf '/dev/sdd3 part\\n/dev/sdd disk\\n' ;;\n"
                "/dev/odd) printf '/dev/odd mpath\\n' ;;\nesac\n")
            exe(b / "losetup", "#!/bin/sh\necho '/srv/x.img  '\n")
            exe(b / "findmnt", "#!/bin/sh\necho '/dev/sda2[/srv]'\n")
            # A fake zpool: pool "tank", a mirror of /dev/sdc3 and /dev/sdd3.
            exe(b / "zpool", "#!/bin/sh\ncase \"$*\" in\n"
                "'list -Ho name') echo tank ;;\n"
                "'list -vHPL tank') printf 'tank\\t9G\\t-\\tONLINE\\n\\tmirror-0\\t9G\\t-\\tONLINE\\n"
                "\\t\\t/dev/sdc3\\t-\\t-\\tONLINE\\n\\t\\t/dev/sdd3\\t-\\t-\\tONLINE\\n' ;;\n"
                "*) exit 1 ;;\nesac\n")
            fn = function("zpool_vdevs", TEXT) + function("on_disk", TEXT)
            self.assertIn("[[ -b $s ]] || return 0", fn)
            self.assertIn("-e /dev/zfs", fn)
            fn = fn.replace("[[ -b $s ]]", "[[ $s == /dev/* ]]").replace("! -b $s", "$s != /dev/*")
            fn = fn.replace("-e /dev/zfs", "-n zfs")
            for src, disk, want in (("/dev/sdb1", "/dev/sda", 0), ("/dev/sdb1[/@]", "/dev/sdb", 1),
                                    ("/dev/md0", "/dev/sda", 1), ("/dev/md0", "/dev/nvme0n1", 0),
                                    ("/dev/loop0", "/dev/sda", 1), ("/dev/loop0", "/dev/sdb", 0),
                                    ("tmpfs", "/dev/sda", 0), ("/dev/odd", "/dev/sda", 1), ("", "/dev/sda", 1),
                                    ("tank/data", "/dev/sdd", 1), ("tank", "/dev/sdc", 1),
                                    ("tank/data", "/dev/sda", 0), ("other/x", "/dev/sdc", 0)):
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
        for f in ("root/.ssh/authorized_keys", "etc/fstab", "etc/hostname", "etc/sddm.conf", "etc/plasmalogin.conf",
                  "etc/mkinitcpio.conf", "etc/default/grub", "crypto_keyfile.bin"):
            self.assertIn(f, files)
        for d in ("etc", "etc/ssh", "etc/default", "root/.ssh", "boot/efi", "var/lib/dbus", "var/lib/urandom",
                  "var/lib/systemd"):
            self.assertIn(d, dirs)
        self.assertEqual(quoted("REPLACE_FILES"), "$ENTROPY_FILES etc/machine-id var/lib/dbus/machine-id etc/resolv.conf")
        self.assertFalse(set(files) & {"etc/machine-id", "var/lib/dbus/machine-id", "etc/resolv.conf"}
                         | set(files) & set(quoted("ENTROPY_FILES").split()))
        self.assertIn('realpath -m -- "$T/$f"', TEXT)
        self.assertIn('realpath -m -- "$T/$d"', TEXT)
        # After unpackfs, inside shellprocess (each vendor step), after the
        # packages module, and before BackShot1's writes.
        self.assertEqual(len(re.findall(r"^ *check_writes$", TEXT, re.M)), 4)
        last = [m.start() for m in re.finditer(r"^check_writes$", TEXT, re.M)][-1]
        self.assertLess(TEXT.index("shellprocess remove-livecd"), last)
        self.assertLess(last, TEXT.index('echo "$HOST" >"$T/etc/hostname"'))

    def test_replaced_files_are_removed_before_they_are_made(self):
        # REPLACE_FILES' own links aren't checked: each is rm -f'd (which
        # doesn't follow the link) before anything makes it anew, and nothing
        # out here touches it through a link before that.
        code = "\n".join(l for l in TEXT.splitlines() if not l.lstrip().startswith("#"))
        ent_rm = code.index('for f in $ENTROPY_FILES; do rm -f "$T/$f"; done')
        self.assertLess(ent_rm, code.index('head -c "$eb" /dev/urandom >"$T/$f"'))
        mid_rm = code.index('rm -f "$T/var/lib/dbus/machine-id" "$T/etc/machine-id"')
        self.assertLess(mid_rm, code.index('live systemd-machine-id-setup --root="$TL"'))
        self.assertLess(mid_rm, code.index("in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id"))
        res_rm = code.index('rm -f "$T/etc/resolv.conf"')
        self.assertLess(res_rm, code.index('cp -P --preserve=mode "$L/etc/resolv.conf" "$T/etc/resolv.conf"'))
        for f in ("etc/machine-id", "var/lib/dbus/machine-id", "etc/resolv.conf"):
            uses = [l.strip() for l in code.splitlines() if f"$T/{f}" in l]
            for l in uses:
                self.assertRegex(l, r"^(rm -f |cp -P |\[\[ -s \$T/etc/machine-id \]\])", (f, l))
        for f in quoted("ENTROPY_FILES").split():
            self.assertNotIn(f"$T/{f}", code)

    def test_rehearsal_passphrase_never_on_a_command_line(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn('$(cat "$PASS")', code)
        self.assertNotRegex(code, r"\$\(<\s*\"?\$PASS")

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        self.assertEqual(port, "2971")
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"^PORT=\$\{{\d:-{port}\}}", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))


@unittest.skipUnless(subprocess.run(["realpath", "-m", "/x/y"], capture_output=True).returncode == 0,
                     "no realpath -m (GNU coreutils) here")
class CheckWrites(unittest.TestCase):
    """check_writes on a tree: the image's own absolute D-Bus link passes; a
    link that a write from out here would follow out of the target, or a
    parent directory that climbs out, stops the run."""

    LISTS = "".join(re.search(rf'^{n}="[^"]*"\n', TEXT, re.M | re.S).group(0)
                    for n in ("WRITE_FILES", "REPLACE_FILES", "WRITE_DIRS"))

    def tree(self):
        t = Path(tempfile.mkdtemp(prefix="pearos-target-"))
        self.addCleanup(shutil.rmtree, t, True)
        for d in ("etc/default", "etc/ssh", "etc/X11/xorg.conf.d", "etc/NetworkManager/system-connections", "root/.ssh",
                  "var/lib/dbus", "var/lib/systemd", "boot/efi"):
            (t / d).mkdir(parents=True)
        for f in ("etc/fstab", "etc/sddm.conf", "etc/default/grub", "etc/resolv.conf", "etc/machine-id"):
            (t / f).write_text("")
        # As the image has it (Arch's dbus), and as machineid leaves it.
        os.symlink("/etc/machine-id", t / "var/lib/dbus/machine-id")
        return t

    def run_check(self, t, lists=LISTS):
        script = (f"set -euo pipefail\n{function('die')}KERNEL_PKG={pinned('KERNEL_PKG')}\n"
                  f"ENTROPY_FILES=\"{quoted('ENTROPY_FILES')}\"\n{lists}T={t}\nTR=$(realpath \"$T\")\n"
                  f"{function('check_writes')}check_writes; echo fine")
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def test_image_links_pass(self):
        t = self.tree()
        self.assertEqual(self.run_check(t)[:2], (0, "fine\n"))
        # Links that are removed before they are made anew, or that stay
        # inside: none is followed out of the target.
        os.unlink(t / "etc/resolv.conf")
        os.symlink("/run/systemd/resolve/stub-resolv.conf", t / "etc/resolv.conf")
        os.unlink(t / "etc/machine-id")
        os.symlink("/run/machine-id", t / "etc/machine-id")
        os.symlink("/var/lib/systemd/random-seed", t / "var/lib/systemd/random-seed")
        os.symlink("../usr/share/x.conf", t / "etc/plasmalogin.conf")
        os.symlink("ssh", t / "etc/ssh2")
        self.assertEqual(self.run_check(t)[:2], (0, "fine\n"))

    def test_escapes_refused(self):
        for path, target, want in (
                ("etc/sddm.conf", "/etc/sddm.conf", "the image's /etc/sddm.conf resolves to /etc/sddm.conf"),
                ("etc/fstab", "../../../../../../../../../../etc/fstab", "the image's /etc/fstab resolves to /etc/fstab"),
                ("etc/default/grub", "/etc/default/grub", "the image's /etc/default/grub resolves to"),
                ("etc/ssh", "/etc/ssh", "the image's /etc/ssh/ssh_host_ed25519_key resolves to /etc/ssh/"),
                ("root/.ssh", "/root/.ssh", "the image's /root/.ssh/authorized_keys resolves to /root/.ssh/"),
                # A replaced file's directory is followed: the rm and the
                # write would land out there.
                ("var/lib/dbus", "/var/lib/dbus", "the image's /var/lib/dbus"),
                ("var/lib/systemd", "../../../../../../../../../../var/lib/systemd", "the image's /var/lib/systemd"),
                ("etc", "/etc", "the image's /etc/")):
            t = self.tree()
            p = t / path
            if p.is_dir() and not p.is_symlink():
                shutil.rmtree(p)
            elif p.exists() or p.is_symlink():
                p.unlink()
            os.symlink(target, p)
            rc, out, err = self.run_check(t)
            self.assertEqual((rc, out), (1, ""), (path, target, err))
            self.assertIn(want, err, (path, target))
            self.assertIn("outside the target", err, (path, target))

    def test_replaced_files_directory_message(self):
        t = self.tree()
        shutil.rmtree(t / "var/lib/dbus")
        os.symlink("/var/lib/dbus", t / "var/lib/dbus")
        # WRITE_DIRS lists it too, and is checked first; without that entry
        # the REPLACE_FILES check still stops it.
        lists = self.LISTS.replace(" var/lib/dbus var/lib/urandom", " var/lib/urandom")
        self.assertNotEqual(lists, self.LISTS)
        rc, out, err = self.run_check(t, lists)
        self.assertEqual(rc, 1, err)
        self.assertIn("the image's /var/lib/dbus (holding /var/lib/dbus/machine-id) resolves to /var/lib/dbus, outside the target", err)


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
        for want in ("vm rescue rescue", "vm pearos drive typed", "vm pearos-nodrive - typed",
                     "adopt pearos\n", "bs1-verify --unlock", "UNLOCK=attended", "no_leak /etc /root /var/log /boot",
                     "console-boot.py"):
            self.assertIn(want, QTEXT)
        self.assertNotIn("UNLOCK=drive", QTEXT)
        # (The fourth: PEAROS_GUEST's first boot, the disk alone: class Guest.)
        self.assertEqual(len(re.findall(r"^\s*vm \S+", QTEXT, re.M)), 4)
        self.assertIn("vm pearos - typed", QTEXT)
        # Nothing typed after GRUB: keys would land in Plasma's autologin
        # session; the initramfs opens the volume with the key file.
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn("type-luks-passphrase.py", code)
        self.assertNotIn("-monitor", code)
        self.assertTrue((TESTVM / "console-boot.py").is_file())

    def test_family_a_record(self):
        r = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + "want_family_a"],
                           capture_output=True, text=True, timeout=30)
        pat = r.stdout.strip()
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        grub = ("GRUB asks for the passphrase of " + MAP + " before Linux: /boot is inside LUKS"
                " (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)")
        rec = f"family=A\ngenerator=mkinitcpio\nvolumes=''\nown='{MAP}:{UUID}'\nreason='{grub}'\n"
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(rec)
        self.addCleanup(os.unlink, f.name)
        out = subprocess.run([BASH, "-c", f'. "{f.name}" && {fields}'], capture_output=True, text=True).stdout.strip()
        self.assertRegex(out, pat)
        self.assertNotRegex(out.replace("family=A", "family=E"), pat)
        self.assertNotRegex(out.replace(f"own={MAP}:{UUID}", f"own={MAP}:0f1e2d3c-4b5a-4968-8776-000000000000"), pat)
        self.assertNotRegex(out.replace(grub, "x"), pat)

    def test_bs1_has_family_a_for_this(self):
        # What docs/design/pearos.md says BackShot1 does with this install:
        # FILES=(/crypto_keyfile.bin) makes the volume own, and GRUB opening
        # /boot from LUKS makes it attended (lk_grub_luks, its reason first);
        # the cycle refuses an attended run that no Pi can type for.
        luks = (BS1 / "bs1-luks").read_text()
        self.assertIn('[[ " $files " == *" /crypto_keyfile.bin "* ]]', luks)
        self.assertIn('unhandled=("$(grub_luks_reason "$g")" ${unhandled[@]+"${unhandled[@]}"})', luks)
        self.assertIn("GRUB asks for the passphrase of", (BS1 / "bs1-common").read_text())
        shtools.attended_cycle(self, BS1 / "backshot1")

    def test_vm_typed_wraps_qemu_in_console_boot(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOPEARTEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            for args, wrapped in (("pearos drive typed", True), ("rescue rescue", False), ("pearos-nodrive - typed", True)):
                log.unlink(missing_ok=True)
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=2993 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
                                    f"die() {{ echo \"$*\" >&2; exit 1; }}\n{head}{function('vm', QTEXT)}vm {args}\nwait\n"],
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
                self.assertIn("nvme,drive=internal,serial=BKOPEARTEST", drives)



class Guest(unittest.TestCase):
    """The pearos2611 farm guest: make-pearos.sh around the rehearsal's
    PEAROS_GUEST mode, which a rehearsal never enters (its QEMU line, its
    checks and its boots stay as they were); the guest's own hardware (a
    virtio disk, OVMF without Secure Boot), its first boot without the drive
    and its stop before BackShot1's adopt, the first boot's setup script
    (the serial console after the installer's GRUB words, the screen kept
    /dev/console), the check boot's checks, rebuild-one.sh's recipe.
    pearos-bootstrap.sh itself has no guest case."""

    MAKE = TESTVM / "make-pearos.sh"
    HEAD = re.compile(r"^SERIAL=BKOPEARTEST.*?^KD=.*?\n", re.M | re.S)

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="pear-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.log = self.t / "argv"

    def bash(self, script, env=None):
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C",
                                   "HOME": str(self.t), **(env or {})})

    def qemu_argv(self, guest, args="rescue rescue"):
        """vm()'s command line (console-boot.py's when typed), the
        rehearsal's head run for real with GUEST; and HOST TDEV SIZE PT."""
        exe(self.bin / "python3", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{self.log}\n")
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{self.log}\n")
        (self.t / "setup.sh").write_text("true\n")
        env = {"PEAROS_GUEST": guest, "PEAROS_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        r = self.bash(f"""W={self.t} OVMF=/o PORT=2971 INTERNAL=/i.qcow2 HERE=/h PASS=/p
die() {{ echo "$*" >&2; exit 1; }}
{self.HEAD.search(QTEXT).group(0)}{function('vm', QTEXT)}vm {args}
wait
echo "$HOST $TDEV $SIZE $PT"
""", env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip(), self.log.read_text().splitlines()

    @staticmethod
    def opts(argv, flag):
        return [b for a, b in zip(argv, argv[1:]) if a == flag]

    def test_rehearsal_unchanged(self):
        names, argv = self.qemu_argv("")
        self.assertEqual(names, "peartest nvme0n1 40G nvme0n1p")
        self.assertIn("nvme,drive=internal,serial=BKOPEARTEST", self.opts(argv, "-device"))
        self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
        self.assertIn("driver=cfi.pflash01,property=secure,value=on", self.opts(argv, "-global"))
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", self.opts(argv, "-drive"))

    def test_guest_hardware(self):
        names, argv = self.qemu_argv("pearos2611")
        self.assertEqual(names, "pearos2611 vda 32G vda")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOPEARTEST", dev)
        self.assertNotIn("nvme,drive=internal,serial=BKOPEARTEST", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", dev)
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", self.opts(argv, "-drive"))
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The first boot: the disk alone, GRUB's prompt typed by console-boot.py.
        _, argv = self.qemu_argv("pearos2611", "pearos - typed")
        self.assertEqual(argv[:4], ["/h/../console-boot.py", f"{self.t}/console-pearos.log", "/p", "--"])
        self.assertEqual([d for d in self.opts(argv, "-device") if d.startswith("usb-storage")], [])
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOPEARTEST", self.opts(argv, "-device"))

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"PEAROS_GUEST=pearos2611\n{self.HEAD.search(QTEXT).group(0)}")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("PEAROS_GUEST needs PEAROS_GUEST_SETUP", r.stderr)

    def test_guest_mode_stops_before_adopt_and_the_nodrive_boot(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$PEAROS_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), QTEXT.index("vm pearos - typed"))
        self.assertLess(QTEXT.index("vm pearos - typed"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm pearos-nodrive - typed"))
        # adopt runs only outside guest mode, in the same boot; the guest's
        # first boot has no drive.
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== pearos: BackShot1's bs1-adopt, twice\"\n            adopt pearos\n", block)
        boot = QTEXT[QTEXT.index("    if [[ -n $GUEST ]]; then\n        echo \"== pearos: the guest's"):]
        self.assertLess(boot.index("vm pearos - typed"), boot.index("vm pearos drive typed"))
        self.assertIn('qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"', QTEXT)

    def test_layout_checks_name_the_target_partitions(self):
        code = QTEXT[QTEXT.index("vm pearos - typed"):QTEXT.index("    echo INSTALLED\n")]
        self.assertNotIn("nvme0n1", code)
        for want in ('"cryptsetup luksUUID /dev/${PT}2"', '"d=/dev/${PT}2; "', '"e=${PT}1 tmpl=$tmpl; "',
                     'cat /sys/block/$TDEV/queue/rotational'):
            self.assertIn(want, code)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "ttyS0", "multi-user.target"):
            self.assertNotIn(word, TEXT)

    def setup_script(self):
        text = self.MAKE.read_text()
        consts = re.search(r"^KARGS=.*\n", text, re.M).group(0)
        r = self.bash(consts + function("setup_script", text) + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_setup_script(self):
        s = self.setup_script()
        self.assertTrue(s.startswith("HASH=") and "set -euo pipefail\n" in s)
        self.assertIn("chpasswd -e", s)
        self.assertNotIn("useradd", s)
        self.assertIn("systemctl set-default multi-user.target", s)
        # Its GRUB part, on a copy of the installer's /etc/default/grub (as
        # grubcfg and alg-finalisation leave it), twice: the farm's words
        # once, after the installer's.
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash loglevel=3"
        grub = self.t / "grub"
        grub.write_text(f"GRUB_DEFAULT=0\nGRUB_DISTRIBUTOR=\"pearOS NiceC0re\"\nGRUB_CMDLINE_LINUX_DEFAULT='{cmd}'\n"
                        "GRUB_CMDLINE_LINUX=\"\"\nGRUB_ENABLE_CRYPTODISK=y\n")
        cfg = self.t / "grub.cfg"
        for f in ("systemctl", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", "#!/bin/sh\ncat >/dev/null\n")
        exe(self.bin / "grub-mkconfig", "#!/bin/sh\n{ echo '  cryptomount -u 0f1e2d3c4b5a49688776a5b4c3d2e1f0'; "
            f"sed -n \"s/^GRUB_CMDLINE_LINUX_DEFAULT='\\(.*\\)'$/  linux \\/boot\\/vmlinuz-linux-cachyos-lts \\1/p\" {grub}; }} >{cfg}\n")
        if subprocess.run(["sed", "--version"], capture_output=True).returncode != 0:
            # BSD sed (the Mac's): its -i takes a suffix; the guest's is GNU's.
            exe(self.bin / "sed", '#!/bin/sh\nif [ "$1" = -i ]; then shift; exec /usr/bin/sed -i "" "$@"; fi\nexec /usr/bin/sed "$@"\n')
        body = s.replace("f=/etc/default/grub", f"f={grub}").replace("/boot/grub/grub.cfg", str(cfg))
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        want = f"GRUB_CMDLINE_LINUX_DEFAULT='{cmd} console=ttyS0,115200n8 console=tty0'"
        self.assertEqual(grub.read_text().splitlines()[2], want)
        self.assertIn("loglevel=3 console=ttyS0,115200n8 console=tty0", cfg.read_text())
        self.assertNotIn("$6$salt", r.stdout + r.stderr)
        # A grub.cfg that lost GRUB's cryptomount stops it.
        exe(self.bin / "grub-mkconfig", f"#!/bin/sh\necho '  linux /boot/vmlinuz {cmd} console=ttyS0,115200n8 console=tty0' >{cfg}\n")
        r = self.bash(body)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("cryptomount -u", r.stdout)

    def test_kargs_keep_the_screen_dev_console(self):
        """The kernel's console= words: ttyS0 for its messages, tty0 last,
        so /dev/console (where the encrypt hook would ask) is the screen,
        which nothing types at: a restore that lost the key file's slot
        stops there instead of being typed past (pearos.md, bko-holt
        8da7317e)."""
        kargs = re.search(r'^KARGS="(.*)"$', self.MAKE.read_text(), re.M).group(1).split()
        cons = [w for w in kargs if w.startswith("console=")]
        self.assertEqual(cons[-1], "console=tty0")
        self.assertTrue(any(w.startswith("console=ttyS0") for w in cons))
        self.assertNotIn("plymouth.enable=0", kargs)

    def remote(self):
        """The check boot's script, as ssh hands it to the guest's shell."""
        text = self.MAKE.read_text()
        m = re.search(r'timeout 600 "\$\{ssh_root\[@\]\}" ("FAILED_OK=.*?exit \$fail\')', text, re.S)
        self.assertTrue(m, "no check boot in make-pearos.sh")
        consts = re.search(r"^FAILED_OK=.*\n", text, re.M).group(0)
        r = self.bash(f"{consts}printf '%s' {m.group(1)}")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def run_checks(self, **facts):
        """The check boot's checks on the installer's facts (stubbed
        commands, the guest's files copied in), FACTS overriding them."""
        f = {"state": "degraded", "failed": "bootsound.service", "slot1": "ENABLED", "host": "pearos2611",
             "target": "multi-user.target",
             "cmdline": f"BOOT_IMAGE=/boot/vmlinuz-linux-cachyos-lts root=/dev/mapper/{MAP} rw quiet cryptdevice=UUID={UUID}:{MAP} "
                        f"root=/dev/mapper/{MAP} splash loglevel=3 console=ttyS0,115200n8 console=tty0",
             "crypttab": f"{MAP} UUID={UUID} none luks", **facts}
        root = self.t / "root"
        root.mkdir(exist_ok=True)
        (root / "cmdline").write_text(f["cmdline"] + "\n")
        (root / "crypttab").write_text("# <name> <device> <password> <options>\n" + f["crypttab"] + "\n")
        (root / "mkinitcpio.conf").write_text("MODULES=()\nBINARIES=()\nFILES=(/crypto_keyfile.bin)\nHOOKS=(base udev autodetect "
                                              "microcode kms modconf block keyboard keymap consolefont plymouth encrypt filesystems fsck)\n")
        (root / "fstab").write_text("")
        failed = f"{f['failed']} loaded failed failed {f['failed']}" if f["failed"] else ""
        exe(self.bin / "systemctl", f"""#!/bin/sh
case "$1" in is-system-running) echo {f['state']} ;; --failed) [ -z "{failed}" ] || echo "{failed}" ;;
get-default) echo {f['target']} ;; is-enabled) exit 0 ;; esac
""")
        exe(self.bin / "findmnt", f"""#!/bin/sh
case "$*" in *"FSTYPE /boot/efi") echo vfat ;; *"FSTYPE /") echo ext4 ;; *"SOURCE /") echo /dev/mapper/{MAP} ;; esac
""")
        exe(self.bin / "cryptsetup", f"""#!/bin/sh
case "$1" in status) echo "  device:  {root / 'vda2'}" ;;
luksDump) printf 'Version:       \\t1\\nKey Slot 0: ENABLED\\nKey Slot 1: {f['slot1']}\\nKey Slot 2: DISABLED\\n' ;; open) exit 0 ;; esac
""")
        exe(self.bin / "efibootmgr", "#!/bin/sh\nprintf '%s\\n' 'BootCurrent: 0002'\n"
            "printf '%s\\n' 'Boot0002* pearOS_NiceC0re HD(1,GPT,x)/\\EFI\\pearOS_NiceC0re\\grubx64.efi'\n")
        exe(self.bin / "passwd", "#!/bin/sh\necho 'root P 2026-12-12 -1 -1 -1 -1'\n")
        exe(self.bin / "hostname", f"#!/bin/sh\necho {f['host']}\n")
        for n in ("uname", "swapon", "lsblk"):
            exe(self.bin / n, "#!/bin/sh\n:\n")
        script = self.remote()
        for path in ("/proc/cmdline", "/etc/crypttab", "/etc/mkinitcpio.conf", "/etc/fstab"):
            script = script.replace(path, str(root / path.rsplit("/", 1)[1]))
        self.assertIn('[ -b \\"\\$d\\" ]', script)
        script = script.replace('[ -b \\"\\$d\\" ]', '[ -e \\"\\$d\\" ]')    # (a file stands for the block device)
        (root / "vda2").write_text("")
        # As ssh runs it: no set -e (the facts' greps may find nothing).
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C", "HOME": str(self.t)})
        return r.returncode, [l for l in r.stdout.splitlines() if l.startswith(("ok", "FAIL"))]

    def test_check_boot_passes_on_the_installers_system(self):
        rc, lines = self.run_checks()
        self.assertEqual(rc, 0, lines)
        self.assertEqual(len(lines), 10, lines)
        rc, lines = self.run_checks(state="running", failed="")
        self.assertEqual(rc, 0, lines)

    def test_check_boot_fails(self):
        for facts, what in (({"slot1": "DISABLED"}, "two key slots"),
                            ({"failed": "sshd.service"}, "no unit failed"),
                            ({"state": "starting"}, "no unit failed"),
                            ({"target": "graphical.target"}, "multi-user.target"),
                            ({"host": "peartest"}, "hostname pearos2611"),
                            ({"cmdline": f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash loglevel=3"}, "serial console"),
                            ({"crypttab": f"{MAP} UUID={UUID} /crypto_keyfile.bin luks"}, "crypttab")):
            rc, lines = self.run_checks(**facts)
            self.assertEqual(rc, 1, (facts, lines))
            self.assertEqual([l for l in lines if l.startswith("FAIL")], [l for l in lines if l.startswith("FAIL") and what in l],
                             (facts, lines))
            self.assertTrue(any(l.startswith("FAIL") for l in lines), (facts, lines))

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(self.MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        for args, why in ((["pearos", "/x", "/y", "/z"], "NAME is pearos2611"),
                          (["pearos2611", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["pearos2611"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)
        iso = self.t / "other.iso"
        iso.write_text("")
        r = subprocess.run([BASH, str(self.MAKE), "pearos2611", str(iso), "/y", "/z"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("the ISO should be pearOS-NiceC0re-2026.11-x86_64.iso", r.stderr)

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --memory 4096"', text)
        self.assertIn(f"ISO_NAME={pinned('ISO_NAME')}\n", text)
        for f in ("console-passphrase", "uefi-vars.fd", "root-password", "id_ed25519", "vm-run-options",
                  "qemu-img snapshot -c fresh-install", "console-boot.py", "enter passphrase for hd",
                  "PEAROS_GUEST=$name PEAROS_GUEST_SETUP=$work/setup.sh", "== INSTALLED ]]"):
            self.assertIn(f, text)
        # vm_boot, compare.py and ht1.sh type console-passphrase at GRUB's prompt.
        boot = (TESTVM / "console-boot.py").read_text()
        self.assertIn("enter passphrase[^\\n]*", boot)

    def test_rebuild_one(self):
        one = TESTVM / "rebuild-one.sh"
        r = subprocess.run([BASH, str(one), "--inputs", "pearos2611"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]), (0, ["own pearos2611", "uses pearos2611-rescue"]), r.stderr)
        text = one.read_text()
        self.assertRegex(text, r"\npearos2611\) cmd=\(asm \$T/make-pearos\.sh pearos2611 \"\$SRC/pearOS-NiceC0re-2026\.11-x86_64\.iso\" "
                               r"\$IN/pearos2611-rescue/rescue-test\.img \"\$W\"\) ;;\n")
        self.assertRegex(text, r"\ncase \$G in [^\n]*\|pearos2611[|)]")

    def test_janitor_rule_for_the_first_build(self):
        rules = (TESTVM / "janitor-rules.tsv").read_text()
        self.assertRegex(rules, r"(?m)^/bkoscratch/pearos2611-build\tparked\tdays=30\tarchive-then-delete\tattic\tchopin\t")


if __name__ == "__main__":
    unittest.main()
