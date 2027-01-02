"""openmandriva-bootstrap.sh (testvm/realworld: OpenMandriva Lx ROME 26.09
x86_64 Plasma 6 Wayland, the rolling snapshot of 2026-09-27, on the
A100, from the rescue stick, laid out as its Calamares
3.4.3 does "Erase disk" with "Encrypt system") and its QEMU rehearsal: the
arguments, and the installer's rules as the script's own functions run them
from its text: the partition table (the ESP, the root up to
alignEndSectorTo4K of the disk's end less 67 sectors), mount.conf's
options, /etc/fstab and /etc/crypttab to the byte as the fstab module's
Python formats them, dracutlukscfg's file, GRUB's command line and the
grubcfg module's rewrite of the image's /etc/default/grub
(GRUB_ENABLE_CRYPTODISK=y), localecfg's files, the keyboard module's files
(3.4.3), the users module's /etc/hosts, settings.conf's exec sequence,
users.conf's groups, packages.conf's try_remove, the displaymanager
module's sddm.conf rewrite (by Python's configparser, as the module does),
the passphrase file's shape.  The rehearsal: what it stages (`backshot1
stage`'s scripts), its three boots, family A (attended) as bs1-luks writes
it for this install (run on a fake root, with bash 4 or later).  No root,
no disk: the script stops at its root check.  Runs on bash 3.2."""

import ctypes.util
import gzip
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
    raise unittest.SkipTest("openmandriva-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "openmandriva-bootstrap.sh"
QEMU = TESTVM / "realworld" / "openmandriva-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
KVER = "7.2.7-desktop-1omv2690"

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

ESP_OPTS = "defaults,noatime,umask=0077,iocharset=iso8859-1"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in openmandriva-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"$', TEXT, re.M | re.S)
    assert m, f"no {name}=\"...\" in openmandriva-bootstrap.sh"
    return m.group(1)


def single_quoted(name):
    """NAME='...' (one or more lines) from the script."""
    m = re.search(rf"^{name}='(.*?)'\n", TEXT, re.M | re.S)
    assert m, f"no {name}='...' in openmandriva-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "ESP_NAME", "ROOT_NAME", "GPT_TAIL", "REQUIRED_GIB", "GUID_ESP",
                     "GUID_LINUX", "ESP_OPTS"))
FUNCTIONS = ["die", "check_passphrase", "urandom_pool_size", "align_end_4k", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "root_opts",
             "mount_options_of", "fstab_line", "crypttab_line", "fstab_text", "crypttab_text", "dracut_luks_text",
             "grub_cmdline", "grub_default_params", "grub_default_rewrite", "locale_conf_text", "vconsole_rewrite",
             "x11_keyboard_text", "default_keyboard_text", "hosts_text", "exec_sequence", "efi_label",
             "default_groups", "try_remove_list"]


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


def align_py(lss, sector):
    """Calamares 3.4.3's alignEndSectorTo4K (partition/core/PartitionActions)."""
    if lss != 512:
        return sector
    return sector - (sector + 1) % 8


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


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


# dracut's images as OpenMandriva's dracut 112 makes them (with its cpio,
# bsdcpio): newc, names with no leading ./, an optional early cpio
# (early_cpio and microcode) before the main archive, compressed (gzip
# here; OpenMandriva's is zstd, which bsdtar reads the same way).
def newc(entries):
    """A newc archive of (name, data or None for a directory)."""
    out, ino = b"", 1
    for name, data in entries + [("TRAILER!!!", b"")]:
        n = name.encode() + b"\0"
        mode = 0o40755 if data is None else 0o100644
        data = data or b""
        if name == "TRAILER!!!":
            mode = 0
        h = b"070701" + b"".join(b"%08X" % v for v in (ino, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(n), 0))
        out += h + n + b"\0" * (-(len(h) + len(n)) % 4) + data + b"\0" * (-len(data) % 4)
        ino += 1
    return out + b"\0" * (-len(out) % 512)


def dracut_image(main, early=True):
    head = newc([(".", None), ("early_cpio", b"1\n"), ("kernel", None), ("kernel/x86", None),
                 ("kernel/x86/microcode", None), ("kernel/x86/microcode/GenuineIntel.bin", b"\x01" * 64)]) if early else b""
    return head + gzip.compress(newc(main), mtime=0)


def dracut_main(crypttab, modules="systemd\nsystemd-initrd\ncrypt\nsystemd-cryptsetup\ndm\ndracut-systemd\n", key=True):
    m = [(".", None), ("etc", None), ("etc/crypttab", crypttab.encode()), ("usr", None), ("usr/lib", None),
         ("usr/lib/dracut", None), ("usr/lib/dracut/dracut-112-4", b"112-4\n"),
         ("usr/lib/dracut/modules.txt", modules.encode()),
         ("usr/lib/modules", None), (f"usr/lib/modules/{KVER}/kernel/drivers/usb/storage/usb-storage.ko.zst", b"ko")]
    if key:
        m.insert(1, ("crypto_keyfile.bin", b"\x02" * 2048))
    return m


# Stand-ins where there's no bsdtar (Debian): libarchive's bsdtar -tf
# FILE|- and -xOf FILE|- NAME... on newc (gzip or not), the first archive
# only; dracut's skipcpio (past a leading cpio and its zero padding).
FAKE_BSDTAR = r"""#!/usr/bin/env python3
import gzip, sys
a = sys.argv[1:]
mode, src, names = a[0], a[1], a[2:]
data = sys.stdin.buffer.read() if src == "-" else open(src, "rb").read()
if data[:2] == b"\x1f\x8b":
    data = gzip.decompress(data)
if data[:6] not in (b"070701", b"070702"):
    sys.exit("bsdtar: Unrecognized archive format")
p, found = 0, set()
while True:
    h = data[p:p + 110]
    f = [int(h[6 + 8 * i:14 + 8 * i], 16) for i in range(13)]
    size, nsz = f[6], f[11]
    name = data[p + 110:p + 110 + nsz - 1].decode()
    p += 110 + nsz
    p += -p % 4
    body = data[p:p + size]
    p += size + (-size % 4)
    if name == "TRAILER!!!":
        break
    n = name[2:] if name.startswith("./") else name
    if mode == "-tf":
        print(name)
    elif n in names:
        found.add(n)
        sys.stdout.buffer.write(body)
rc = 0
for n in names:
    if n not in found:
        print("bsdtar: %s: Not found in archive" % n, file=sys.stderr)
        rc = 1
sys.exit(rc)
"""
FAKE_SKIPCPIO = r"""#!/usr/bin/env python3
import sys
d = open(sys.argv[1], "rb").read()
p = 0
if d[:6] == b"070701":
    p = d.find(b"TRAILER!!!") + 11
    while p < len(d) and d[p] == 0:
        p += 1
sys.stdout.buffer.write(d[p:])
"""
# OpenMandriva's lsinitrd with bsdcpio: every --to-stdout fails.
OM_LSINITRD = "#!/bin/sh\necho 'bsdcpio: Option --to-stdout is not supported' >&2\nexit 2\n"
BSDCPIO = "#!/bin/sh\necho 'bsdcpio 3.8.9 - libarchive 3.8.9 zlib/1.3.1.zlib-ng liblzma/5.8.4 libzstd/1.5.7'\n"
GNU_CPIO = "#!/bin/sh\necho 'cpio (GNU cpio) 2.15'\n"


def working_bsdtar():
    """The first bsdtar here that runs (PATH's, else macOS's own /usr/bin/bsdtar), or None.  A
    MacPorts bsdtar can be first on a Mac's PATH and not start (a library of an older ICU
    gone)."""
    for t in (shutil.which("bsdtar"), "/usr/bin/bsdtar"):
        if not t or not os.access(t, os.X_OK):
            continue
        try:
            r = subprocess.run([t, "--version"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and r.stdout.startswith("bsdtar "):
            return t
    return None


def bsdtar_into(bin_dir):
    """bin_dir/bsdtar: a real one that runs if there is one (macOS), else the stand-in."""
    real = working_bsdtar()
    if real:
        os.symlink(real, bin_dir / "bsdtar")
    else:
        exe(bin_dir / "bsdtar", FAKE_BSDTAR)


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
        iso = "/mnt/bs1-backup/backshot1/openmandriva/" + pinned("ISO_NAME")
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOOMVTEST", iso, "/mnt/bs1-backup/backshot1/keys", "omvtest")

    def test_bad_command_lines(self):
        iso, keys = "/x/o.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "o.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "da25d092140288983a823e54666ae9649ea1306fb447d8d8302f000a00d9eb2a")
        self.assertEqual(pinned("ISO_NAME"), "OpenMandrivaLx.rolling-snapshot.20260927.4765-plasma6wayland.x86_64.iso")
        self.assertEqual((pinned("OMV_VERSION_ID"), pinned("OMV_BUILD_ID"), pinned("KVER")),
                         ("26.09", "20260915.01", KVER))
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("ESP_NAME"), pinned("ROOT_NAME"),
                          pinned("GPT_TAIL")), ("2", "300", "EFI", "root", "67"))
        self.assertEqual((pinned("REQUIRED_GIB"), pinned("KEYFILE_BYTES")), ("8", "2048"))
        self.assertEqual(pinned("EFI_ID"), "'OpenMandriva_Lx_[GRUB]'")
        self.assertEqual(quoted("EFI_ID_CONF"), "OpenMandriva Lx [GRUB]")
        self.assertEqual(pinned("DISTRIBUTOR"), "openmandriva")
        self.assertEqual(pinned("ESP_OPTS"), ESP_OPTS)

    def test_module_pins(self):
        sums = dict(line.split(":") for line in quoted("MODULE_SUMS").split())
        self.assertEqual(sorted(sums), sorted(["fstab", "grubcfg", "bootloader", "displaymanager", "localecfg", "mount",
                                               "unpackfs", "packages", "networkcfg", "hwclock", "dracut"]))
        for s in sums.values():
            self.assertRegex(s, r"^[0-9a-f]{64}$")
        self.assertEqual(sums["grubcfg"], "612ea6295ff8ef486aae0cc8d137960d738c92cfb1f134155f0575f4c5707b12")
        self.assertEqual(sums["fstab"], "d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17")
        self.assertEqual(pinned("POST_SCRIPT_SHA256"), "e6aa3875da4bc86eca035ed1d61aae63bffab8b980fb42c11fdda40e3d7e5291")

    def test_installer_lists(self):
        self.assertEqual(quoted("GROUPS_WANTED").split(),
                         ["users", "lp", "lpadmin", "video", "network", "storage", "wheel", "audio", "sambashare",
                          "pipewire", "render", "input", "kvm"])
        self.assertEqual(quoted("TRY_REMOVE").split(),
                         ["calamares", "console-setup", "squashfs-tools", "distro-release-installer"])
        self.assertEqual((pinned("TZONE"), pinned("LOCALE"), pinned("USERNAME"), pinned("LIVE_USER"), pinned("SESSION")),
                         ("Europe/London", "en_US.UTF-8", "tester", "live", "plasma"))

    def test_kpmcore_and_module_commands(self):
        self.assertIn('live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$ROOTP" <"$KEY"', TEXT)
        self.assertIn('live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"', TEXT)
        self.assertIn('MAP=luks-$LUKS_UUID', TEXT)
        self.assertIn('live mkfs.fat -F32 -I -v "$ESP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "/dev/mapper/$MAP"', TEXT)
        self.assertIn('in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"', TEXT)
        self.assertIn('in_root grub2-install --target=x86_64-efi --efi-directory=/boot/efi "--bootloader-id=$EFI_ID" --force', TEXT)
        self.assertIn("in_root env GRUB_DISABLE_OS_PROBER=true grub2-mkconfig -o /boot/grub2/grub.cfg", TEXT)
        self.assertIn('in_root dracut -f --kver "$KVER"', TEXT)
        self.assertIn('in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"', TEXT)
        self.assertIn('in_root usermod -aG "$(tr \' \' \',\' <<<"$GROUPS_WANTED")" "$USERNAME"', TEXT)
        self.assertIn("printf '%%wheel ALL=(ALL) ALL\\n' >\"$T/etc/sudoers.d/10-installer\"", TEXT)
        self.assertIn('in_root usermod -p "$h" "$u"', TEXT)
        self.assertIn('in_root userdel -f -r "$LIVE_USER"', TEXT)
        self.assertIn("in_root dnf5 '--disablerepo=*' -C -y remove \"$p\"", TEXT)
        self.assertIn("'--filter=-x trusted.overlay.*'", TEXT)
        self.assertIn('live systemd-machine-id-setup --root="$TL"', TEXT)
        self.assertIn("in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id", TEXT)
        self.assertIn('in_root ln -s "/usr/share/zoneinfo/$TZONE" /etc/localtime', TEXT)
        self.assertIn("in_root hwclock --systohc --utc", TEXT)
        # The ESP's mount options are mount.conf's "efi" entry.
        self.assertIn('mount -t vfat -o "$ESP_OPTS" "$ESP" "$T/boot/efi"', TEXT)
        self.assertIn('mount -t ext4 -o "$ROOT_OPTS" "/dev/mapper/$MAP" "$T"', TEXT)

    def test_exec_order(self):
        # The installer's exec sequence, as the script replays it.
        order = ["live sfdisk --quiet --wipe always", "luksFormat", "mount -t ext4 -o", "live rsync -aHAXSr",
                 "systemd-machine-id-setup", "/etc/localtime", "vconsole_rewrite \"$T", "locale_conf_text \"$LOCALE\" >",
                 "luksAddKey", "dracut_luks_text >", "fstab_text \"$ESP_UUID\"", "useradd -m", "userdel -f -r",
                 "live python3 -I -c \"$SDDM_PY\"", "etc/NetworkManager/system-connections", "in_root hwclock",
                 "in_root dracut -f", "grub_default_rewrite \"$T", "in_root grub2-install",
                 "cp --preserve=mode,timestamps \"$efi_dir", "grub2-mkconfig -o", "calamares-post-script </dev/null",
                 "for p in $TRY_REMOVE", "var/log/Calamares.log\"", "authorized_keys\" \"$T/root/.ssh",
                 "echo BKO-OPENMANDRIVA-INSTALL-OK"]
        code = TEXT.index("# --- partition: erase")
        where = [TEXT.index(o, code) for o in order]
        self.assertEqual(where, sorted(where), [o for o, w in zip(order, where)])
        seq = quoted("EXEC_SEQUENCE").split()
        self.assertEqual(len(seq), 23)
        self.assertEqual(seq[:4], ["partition", "mount", "unpackfs", "machineid"])
        self.assertEqual(seq[-1], "umount")
        for a, b in (("luksbootkeyfile", "dracutlukscfg"), ("luksbootkeyfile", "fstab"), ("dracutlukscfg", "dracut"),
                     ("users", "removeuser"), ("dracut", "grubcfg"), ("grubcfg", "bootloader"),
                     ("bootloader", "shellprocess"), ("shellprocess", "packages")):
            self.assertLess(seq.index(a), seq.index(b), (a, b))

    def test_passphrase_only_on_stdin(self):
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: nothing of BackShot1's unlock.
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("unlock-key", "rd.luks.key", "cryptomount -k", "bs1-"):
            self.assertNotIn(word, code)

    def test_settings_checks_cover_the_replayed_defaults(self):
        # Modules with no conf in the image are replayed with their
        # defaults: the run stops if the ISO has one.
        for m in ("luksbootkeyfile", "dracutlukscfg", "localecfg", "networkcfg", "hwclock", "dracut"):
            self.assertIn(f"{m}.conf", re.search(r"^for m in (.*); do$", TEXT, re.M).group(1))
        self.assertIn("lacks partition.conf '^(luksGeneration|partitionLayout|efi|enableLuksAutomatedPartitioning):'", TEXT)
        self.assertIn('[[ $(efi_label "$EFI_ID_CONF") == "$EFI_ID" ]]', TEXT)

    def test_sshd_for_backshot1(self):
        self.assertIn("PermitRootLogin prohibit-password", TEXT)
        self.assertIn('rm -f "$T"/etc/ssh/ssh_host_*', TEXT)
        self.assertIn("in_root systemctl is-enabled -q sshd.socket", TEXT)
        self.assertIn("in_root systemctl enable avahi-daemon.service", TEXT)
        self.assertLess(TEXT.index('rm -f "$T"/etc/ssh/ssh_host_*'), TEXT.index("in_root ssh-keygen -A"))


class Layout(Base):
    @staticmethod
    def want(lss, total):
        mib = 1048576 // lss
        last = align_py(lss, total - 67)
        s2 = (2 + 300) * mib
        return ["label: gpt",
                f'start={2 * mib}, size={300 * mib}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
                f'start={s2}, size={last - s2 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"']

    def test_align_end_4k(self):
        for lss, s in ((512, 83886013), (512, 83886015), (512, 83886016), (512, 1000215149), (4096, 10485693), (512, 7)):
            self.assertEqual(self.out(f"align_end_4k {lss} {s}"), f"{align_py(lss, s)}\n", (lss, s))
        self.assertEqual(self.out("align_end_4k 512 83886015"), "83886015\n")

    def test_sfdisk_512(self):
        # The rehearsal's 40 GiB disk, and the A100's 512 GB one.
        for total in (83886080, 1000215216, 1000215215):
            got = self.out(f"layout_sfdisk 512 {total}").splitlines()
            self.assertEqual(got, self.want(512, total))
            s2, n2 = (int(x) for x in re.search(r"start=(\d+), size=(\d+)", got[2]).groups())
            self.assertEqual((s2 + n2) % 8, 0, "the root ends on a 4 KiB page")
            self.assertLessEqual(s2 + n2 - 1, total - 67)
            self.assertGreater(s2 + n2 - 1, total - 67 - 8)
        self.assertEqual(self.out("layout_sfdisk 512 83886080").splitlines()[1:], [
            'start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            'start=618496, size=83267512, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"'])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096 10485760").splitlines(), self.want(4096, 10485760))

    def test_too_small(self):
        rc, out, err = self.sh("layout_sfdisk 512 16777215")
        self.assertEqual(rc, 1)
        self.assertIn("requiredStorage", err)
        self.assertEqual(self.sh("layout_sfdisk 512 16777216")[0], 0)


# mount.conf's mountOptions, as in the image (other keys cut).
MOUNT_CONF = """---
extraMounts:
    - device: proc
      fs: proc
      mountPoint: /proc
    - device: /dev
      mountPoint: /dev
      options: [ bind ]
    - device: efivarfs
      fs: efivarfs
      mountPoint: /sys/firmware/efi/efivars
      efi: true
btrfsSwapSubvol: /@swap
mountOptions:
    - filesystem: default
      options: [ defaults, noatime ]
    - filesystem: btrfs
      options: [ defaults, noatime, compress=zstd:1 ]
      ssdOptions: [ discard=async ]
      hddOptions: [ autodefrag ]
    - filesystem: efi
      options: [ defaults, noatime, umask=0077, iocharset=iso8859-1 ]
    - filesystem: ext4
      options: [ defaults, noatime ]
      ssdOptions: [ discard ]
    - filesystem: swap
      options: [ defaults ]
      ssdOptions: [ discard ]
"""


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

    def test_root_opts(self):
        self.assertEqual(self.out("root_opts yes; root_opts no").split(), ["defaults,noatime,discard", "defaults,noatime"])

    def test_mount_options_of(self):
        f = self.tmpfile(MOUNT_CONF)
        got = {fs: self.out(f"mount_options_of {f} {fs}").strip() for fs in ("default", "efi", "ext4", "btrfs", "xfs")}
        self.assertEqual(got, {"default": "options=defaults,noatime ssd= hdd=",
                               "efi": f"options={ESP_OPTS} ssd= hdd=",
                               "ext4": "options=defaults,noatime ssd=discard hdd=",
                               "btrfs": "options=defaults,noatime,compress=zstd:1 ssd=discard=async hdd=autodefrag",
                               "xfs": ""})
        # The script's checks want exactly these.
        for want in ('"options=defaults,noatime ssd= hdd="', '"options=$ESP_OPTS ssd= hdd="',
                     '"options=defaults,noatime ssd=discard hdd="'):
            self.assertIn(want, TEXT)


class Tabs(Base):
    def test_line_formats(self):
        self.assertEqual(self.out(f"fstab_line /dev/mapper/{MAP} / ext4 defaults,noatime,discard 1"),
                         fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults,noatime,discard", 1) + "\n")
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} /crypto_keyfile.bin luks"),
                         crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", "luks") + "\n")

    def fstab(self, ssd):
        root = "defaults,noatime,discard" if ssd == "yes" else "defaults,noatime"
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", ESP_OPTS, 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", root, 1)]
        if ssd == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        self.assertEqual(self.out(f"fstab_text ABCD-1234 {MAP} $(root_opts {ssd}) {ssd}"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))

    def test_fstab_ssd(self):
        # The A100's NVMe.
        self.fstab("yes")

    def test_fstab_hard_disk(self):
        self.fstab("no")

    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID}"),
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", "luks") + "\n")

    def test_dracut_luks_conf(self):
        self.assertEqual(self.out("dracut_luks_text"),
                         "# Configuration file automatically written by the Calamares system installer\n"
                         "# (This file is written once at install time and should be safe to edit.)\n"
                         "# Enables support for LUKS full disk encryption with single sign on from GRUB.\n\n"
                         "# force installing /etc/crypttab even if hostonly=\"no\", install the keyfile\n"
                         "install_items+=\" /etc/crypttab /crypto_keyfile.bin \"\n")

    def test_rehearsal_crypttab_pattern(self):
        r = subprocess.run([BASH, "-c", function("want_crypttab", QTEXT) + f"want_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertRegex(crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", "luks"), r.stdout.strip())
        self.assertNotRegex(crypttab_py(MAP, "UUID=" + UUID, "none", "luks"), r.stdout.strip())
        self.assertNotRegex(crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", "luks,discard"), r.stdout.strip())

    def test_rehearsal_fstab_patterns(self):
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", ESP_OPTS, 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults,noatime,discard", 1),
                 fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0)]
        pats = re.findall(r"grep -qE '(\^[^']*\$)' /etc/fstab", QTEXT)
        self.assertEqual(len(pats), 3)
        for pat, line in zip(pats, lines):
            self.assertRegex(line, pat.replace("$uuid", UUID).replace(r"\S", r"[^\s]"))


# OpenMandriva 26.09's /etc/default/grub, as in its live image.
GRUB_IMAGE = """GRUB_GFXPAYLOAD_LINUX=keep
GRUB_DISABLE_RECOVERY=false
GRUB_DISTRIBUTOR="OpenMandriva Lx"
# Prefer a VBE-safe mode first. "auto" (EDID / native) first hangs or
# resets some legacy BIOSes before the menu appears.
GRUB_GFXMODE=1024x768,1280x800,1360x768,1680x1050,1024x600,800x600,640x480,auto
GRUB_DEFAULT=saved
GRUB_SAVEDEFAULT=true
GRUB_TIMEOUT="10"
GRUB_CMDLINE_LINUX_DEFAULT=" quiet splash=silent logo.nologo audit=0 rd.timeout=120 dm_mod.use_blk_mq=1 rd.systemd.show_status=0 systemd.show_status=0 "
GRUB_CMDLINE_LINUX_RECOVERY=" failsafe drm.edid_firmware=edid/1024x768.bin vga=788 systemd.log_level=debug systemd.log_target=kmsg log_buf_len=1M audit=0 rd.timeout=120 "
GRUB_NOECHO="true"
"""

CMDLINE = (f"quiet rd.luks.uuid={UUID} splash logo.nologo audit=0 rd.timeout=120 dm_mod.use_blk_mq=1 "
           "rd.systemd.show_status=0 systemd.show_status=0")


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

    def params_py(self, text):
        """The grubcfg module's reading of GRUB_CMDLINE_LINUX_DEFAULT."""
        out = []
        for line in text.splitlines():
            line = line.strip()
            if line.startswith("GRUB_CMDLINE_LINUX_DEFAULT"):
                out += line.split("=", 1)[1].strip().strip("'\"").split()
        return out

    def test_params_image(self):
        f = self.tmpfile(GRUB_IMAGE)
        self.assertEqual(self.out(f"grub_default_params {f}").split(), self.params_py(GRUB_IMAGE))
        self.assertNotIn("GRUB_CMDLINE_LINUX_RECOVERY", self.out(f"grub_default_params {f}"))

    def test_cmdline_image(self):
        # dracut (systemd naming), Plymouth: splash=silent's name is splash,
        # so it goes.
        f = self.tmpfile(GRUB_IMAGE)
        out = self.out(f"grub_cmdline {UUID} {MAP} yes yes $(grub_default_params {f})")
        self.assertEqual(out, CMDLINE + "\n")

    def test_cmdline_other_branches(self):
        self.assertEqual(self.out(f"grub_cmdline {UUID} {MAP} no no quiet loglevel=3 resume=/x loglevel=4"),
                         f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} loglevel=3\n")

    def test_rewrite_image_file(self):
        f = self.tmpfile(GRUB_IMAGE)
        got = self.out(f"grub_default_rewrite {f} '{CMDLINE}' openmandriva yes")
        want = self.rewrite_py(GRUB_IMAGE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{CMDLINE}'",
                                            "GRUB_DISTRIBUTOR": "'openmandriva'", "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        self.assertTrue(got.startswith("GRUB_GFXPAYLOAD_LINUX=keep\nGRUB_DISABLE_RECOVERY=false\nGRUB_DISTRIBUTOR='openmandriva'\n"))
        self.assertTrue(got.endswith('GRUB_NOECHO="true"\nGRUB_ENABLE_CRYPTODISK=y\n'))
        self.assertIn(f"\nGRUB_CMDLINE_LINUX_DEFAULT='{CMDLINE}'\nGRUB_CMDLINE_LINUX_RECOVERY=", got)
        self.assertIn("GRUB_SAVEDEFAULT=true\n", got)

    def test_rewrite_appends(self):
        text = "#GRUB_DISTRIBUTOR=x\nGRUB_DISTRIBUTOR=y\n  GRUB_SAVEDEFAULT=true  \n"
        f = self.tmpfile(text)
        got = self.out(f"grub_default_rewrite {f} 'quiet' openmandriva yes")
        want = self.rewrite_py(text, {"GRUB_CMDLINE_LINUX_DEFAULT": "'quiet'", "GRUB_DISTRIBUTOR": "'openmandriva'",
                                      "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        self.assertTrue(got.endswith("GRUB_CMDLINE_LINUX_DEFAULT='quiet'\nGRUB_ENABLE_CRYPTODISK=y\n"))

    def test_rehearsal_checks_this_command_line(self):
        self.assertIn("GRUB_CMDLINE_LINUX_DEFAULT='" + CMDLINE.replace(UUID, "$uuid") + "'", QTEXT)
        self.assertIn("GRUB_DISTRIBUTOR='openmandriva'", QTEXT)


# The image's /etc/vconsole.conf (a file of its own, not a link).
VCONSOLE_IMAGE = ("# Written by systemd-localed(8) or systemd-firstboot(1), read by systemd-localed\n"
                  "# and systemd-vconsole-setup(8). Use localectl(1) to update this file.\n"
                  "KEYMAP=us\nXKBLAYOUT=us\nXKBMODEL=pc105+inet\nXKBOPTIONS=terminate:ctrl_alt_bksp\n")


class Locale(Base):
    def test_locale_conf(self):
        keys = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(keys, sorted(keys), "a QVariantMap's order")
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in keys))

    def test_vconsole(self):
        self.assertEqual(self.out("vconsole_rewrite /nonexistent/vconsole.conf us"), "KEYMAP=us\n")
        f = self.tmpfile(VCONSOLE_IMAGE)
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), VCONSOLE_IMAGE)
        f = self.tmpfile("FONT=ter-v16n\n  KEYMAP=de\nKEYMAP_TOGGLE=x\n")
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), "FONT=ter-v16n\nKEYMAP=us\nKEYMAP_TOGGLE=x\n")

    def test_default_keyboard(self):
        # 3.4.3's template: no XKBOPTIONS line without an additional layout,
        # no blank line before BACKSPACE.
        self.assertEqual(self.out("default_keyboard_text pc105 us"),
                         '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                         'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nBACKSPACE="guess"\n')

    def test_keyboard_writes(self):
        # The module's order: vconsole.conf, the X.org file, then
        # /etc/default/keyboard.
        v, x, d = (TEXT.index('cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"'),
                   TEXT.index('x11_keyboard_text us >"$T/etc/X11/xorg.conf.d/00-keyboard.conf"'),
                   TEXT.index('default_keyboard_text pc105 us >"$T/etc/default/keyboard"'))
        self.assertLess(v, x)
        self.assertLess(x, d)

    def test_x11_keyboard(self):
        self.assertEqual(self.out("x11_keyboard_text us"),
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
""" + "".join(f"  - {m}\n" for m in quoted("EXEC_SEQUENCE").split()) + """- show:
  - finished
branding: auto
prompt-install: true
dont-chroot: false
oem-setup: false
"""

USERS_CONF = """---
defaultGroups:
    - name: users
      must_exist: true
      system: true
    - lp
    - lpadmin
    - video
    - network
    - storage
    - wheel
    - audio
    - sambashare
    - pipewire
    - render
    - input
    - kvm
autologinGroup:  autologin
doAutologin:     false
sudoersGroup:    wheel
"""

PACKAGES_CONF = """---
backend: dnf5
skip_if_no_internet: false
update_db: false
update_system: false
operations:
  - try_remove:
      - calamares
      - console-setup
      - squashfs-tools
      - distro-release-installer
"""


class Image(Base):
    def test_exec_sequence(self):
        f = self.tmpfile(SETTINGS)
        self.assertEqual(self.out(f"exec_sequence {f}").strip(), quoted("EXEC_SEQUENCE"))

    def test_default_groups(self):
        f = self.tmpfile(USERS_CONF)
        self.assertEqual(self.out(f"default_groups {f}").strip(), quoted("GROUPS_WANTED"))

    def test_try_remove(self):
        f = self.tmpfile(PACKAGES_CONF)
        self.assertEqual(self.out(f"try_remove_list {f}").strip(), quoted("TRY_REMOVE"))
        f = self.tmpfile(PACKAGES_CONF + "  - remove:\n      - foo\n")
        self.assertEqual(self.out(f"try_remove_list {f}").strip(), quoted("TRY_REMOVE"))

    def test_efi_label(self):
        # The bootloader module's str.maketrans(" /()", "_-__").
        for s in ("OpenMandriva Lx [GRUB]", "a/b (c)", "plain"):
            self.assertEqual(self.out(f"efi_label '{s}'").strip(), s.translate(str.maketrans(" /()", "_-__")))
        self.assertEqual(self.out("efi_label 'OpenMandriva Lx [GRUB]'").strip(), "OpenMandriva_Lx_[GRUB]")


# The image's /etc/sddm.conf, its [Autologin] and the start of [General].
SDDM_IMAGE = """[Autologin]
# Autologin again on session exit
Relogin=false

# Autologin session
Session=plasma.desktop

# Autologin user
User=live

[General]
# Halt command
HaltCommand=/bin/systemctl poweroff

# Initial NumLock state
Numlock=none

[Wayland]
SessionDir=/usr/share/wayland-sessions
"""


class Sddm(unittest.TestCase):
    def test_displaymanager_rewrite(self):
        py = single_quoted("SDDM_PY")
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "sddm.conf")
            p.write_text(SDDM_IMAGE)
            r = subprocess.run([sys.executable, "-I", "-c", py, str(p), "plasma"], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            got = p.read_text()
        self.assertEqual(got, "[Autologin]\nRelogin=false\nSession=plasma\n\n[General]\nHaltCommand=/bin/systemctl poweroff\n"
                              "Numlock=none\n\n[Wayland]\nSessionDir=/usr/share/wayland-sessions\n\n")
        # Then the post script's sed adds DefaultSession=plasma after
        # [General] (plasma.desktop is a Wayland session; no plasmax11).
        self.assertIn("python3 -I -c \"$SDDM_PY\" \"$TL/etc/sddm.conf\" \"$SESSION\"", TEXT)
        self.assertIn('grep -qx "DefaultSession=$SESSION" "$T/etc/sddm.conf"', TEXT)

    def test_no_section(self):
        py = single_quoted("SDDM_PY")
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "sddm.conf")
            r = subprocess.run([sys.executable, "-I", "-c", py, str(p), "plasma"], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(p.read_text(), "[Autologin]\nSession=plasma\n\n")


@unittest.skipUnless(ctypes.util.find_library("crypt") and sys.platform.startswith("linux"), "needs libxcrypt")
class Hash(unittest.TestCase):
    def test_hash_py(self):
        py = single_quoted("HASH_PY")
        try:
            ctypes.CDLL("libcrypt.so.2")
        except OSError:
            self.skipTest("no libcrypt.so.2")
        r = subprocess.run([sys.executable, "-I", "-c", py], input="hunter22\n", capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        h = r.stdout.strip()
        self.assertTrue(h.startswith("$"), h)
        self.assertNotIn("hunter22", h)


class HashText(unittest.TestCase):
    def test_hash_py_reads_stdin_only(self):
        py = single_quoted("HASH_PY")
        self.assertIn('lc.crypt_gensalt(None, 0, None, 0)', py)
        self.assertIn("sys.stdin.buffer.readline()", py)
        self.assertIn('h=$(printf \'%s\\n\' "$pw" | live python3 -I -c "$HASH_PY")', TEXT)
        self.assertIn("unset pw h", TEXT)


class Passphrase(Base):
    def check(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        rc, out, err = self.sh(f"check_passphrase {f.name}; echo good")
        return rc, out + err

    def test_good(self):
        # 254: all GRUB's cryptodisk prompt keeps (GRUB_CRYPTODISK_MAX_PASSPHRASE
        # 256, grub_password_get storing a key only while cur_len + 2 < 256).
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 254, b"~!@#$%^&*()_+ {}"):
            rc, out = self.check(p)
            self.assertEqual((rc, out), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"short", "8 to 254"), (b"x" * 255, "8 to 254"), (b"x" * 512, "8 to 254"), (b"abcdefgh\n", "ends with a newline"),
                        (b"abcd\nefgh", "newline or CR"), (b"abcd\refgh", "newline or CR"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("openmandriva-bootstrap:", ""))


class Entropy(Base):
    """machineid's getUrandomPoolSize: the poolsize file's number, never
    below minimumPoolSize (512); 512 when it is short or no number."""

    def test_pool_size(self):
        for text, want in (("256\n", 512), ("4096\n", 4096), ("512\n", 512), ("511\n", 512),
                           ("8192", 8192), ("12\n", 512), ("abc\n", 512), ("", 512)):
            self.assertEqual(self.out(f"urandom_pool_size {self.tmpfile(text)}"), f"{want}\n", text)
        self.assertEqual(self.out("urandom_pool_size /nonexistent/poolsize"), "512\n")

    def test_the_seed_uses_it(self):
        self.assertIn('pool=$(urandom_pool_size /proc/sys/kernel/random/poolsize)', TEXT)
        self.assertIn('head -c "$pool" /dev/urandom >"$T/var/lib/urandom/random-seed"', TEXT)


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
        self.assertIn("usage: openmandriva-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/openmandriva", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("openmandriva-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-OPENMANDRIVA-INSTALL-OK", QTEXT)
        self.assertIn("BKO-OPENMANDRIVA-INSTALL-OK", TEXT)

    def test_rehearsal_reads_the_scripts_lines(self):
        # The lines the rehearsal greps in bootstrap.log are the script's.
        self.assertIn('echo "initramfs: $IMG opens $MAP with /crypto_keyfile.bin ($(stat -c %a "$T$IMG"))"', TEXT)
        self.assertIn("'^initramfs: /boot/initrd-[^ ]+\\.img opens luks-[0-9a-f-]+ with /crypto_keyfile\\.bin \\(600\\)$'", QTEXT)
        self.assertIn('echo "mount module: $(fstab_module_disk "$ROOTP") ssd=$ssd: / $ROOT_OPTS, /boot/efi $ESP_OPTS"', TEXT)
        self.assertIn("'^mount module: nvme0n1 ssd=yes: / defaults,noatime,discard,'", QTEXT)

    def test_sshd_T_match_is_case_blind(self):
        # OpenMandriva's sshd -T prints "PermitRootLogin prohibit-password"
        # (rehearsal run 2): the check matches in any case, still whole-line.
        m = re.search(r"check \"sshd -T: [^\"]*\" grep (-q\w*) '([^']*)'", QTEXT)
        self.assertIsNotNone(m)
        flags, pat = m.group(1), m.group(2)
        self.assertIn("i", flags)
        self.assertIn("x", flags)
        for line, want in (("PermitRootLogin prohibit-password", 0), ("permitrootlogin without-password", 0),
                           ("PermitRootLogin yes", 1), ("PermitRootLogin prohibit-password-x", 1)):
            r = subprocess.run(["grep", flags, pat], input=line + "\n", text=True)
            self.assertEqual(r.returncode, want, line)

    def test_esp_check_in_target(self):
        # The installed system has no cmp (no diffutils), and the image's
        # EFI/openmandriva/grub.efi goes with grub2-efi, which the packages
        # module's "dnf5 remove calamares" takes as an unused dependency.
        i = QTEXT.index('check "the ESP: ')
        block = QTEXT[i:QTEXT.index("\n        check ", i + 1)]
        self.assertNotRegex(block, r"\bcmp\b")
        self.assertIn("sha256sum", block)
        self.assertIn("test ! -e /boot/efi/EFI/openmandriva/grub.efi", block)
        self.assertIn("! rpm -q grub2-efi", block)
        self.assertNotIn("test -s /boot/efi/EFI/openmandriva/grub.efi", block)


class Guards(unittest.TestCase):
    """The erase's and the writes' guards, as text."""

    def test_holders_checked_before_the_wipe(self):
        code = TEXT[TEXT.index("# --- partition: erase"):]
        self.assertIn("also sits on $others: take it down by hand first", code)
        self.assertIn("crypt|lvm|raid*) ;;", code)
        self.assertLess(code.index("also sits on $others"), code.index('cryptsetup close "$n"'))
        self.assertLess(code.index('cryptsetup close "$n"'), code.index("xargs wipefs -aq"))

    def test_disk_checks_fail_closed(self):
        self.assertIn('mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die', TEXT)
        self.assertIn('local s=${1%%\\[*}', TEXT)
        self.assertIn("is a USB disk", TEXT)
        self.assertIn('on_disk "$src" "the stick"', TEXT)
        self.assertIn('for p in "$ISO" "$KEYS"; do', TEXT)
        # All before anything is written to the disk.
        first_write = TEXT.index("lsblk -lnpo NAME \"$DISK\" | sort -r | xargs wipefs -aq")
        for g in ("is a USB disk", 'on_disk "$src" "$p"', 'on_disk "$src" "the stick"', "something on $DISK is mounted",
                  "requiredStorage ($REQUIRED_GIB GiB)\"", "the installer isn't the one this script replays"):
            self.assertLess(TEXT.index(g), first_write, g)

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

    def test_writes_resolve_inside_the_target(self):
        files = re.search(r'^WRITE_FILES="([^"]*)"', TEXT, re.M | re.S).group(1).split()
        dirs = re.search(r'^WRITE_DIRS="([^"]*)"', TEXT, re.M | re.S).group(1).split()
        # Every path this shell writes under $T is listed.
        written = set(re.findall(r'>"\$T/([^"$]+)"', TEXT))
        written |= set(re.findall(r'install -m 6\d\d (?:-o 0 -g 0 )?"\$KEYS/[^"]+" "\$T/([^"]+)"', TEXT))
        self.assertTrue(written)
        for f in written:
            self.assertIn(f, files, f)
        for f in ("root/.ssh/authorized_keys", "etc/ssh/sshd_config.d/10-backshot1.conf", "etc/fstab", "etc/crypttab",
                  "crypto_keyfile.bin", "etc/default/grub", "etc/dracut.conf.d/calamares-luks.conf"):
            self.assertIn(f, files)
        for d in ("etc", "etc/ssh", "etc/default", "root/.ssh", "boot/efi", "var/lib/urandom"):
            self.assertIn(d, dirs)
        self.assertIn('realpath -m -- "$T/$f"', TEXT)
        checks = [m.start() for m in re.finditer(r"^check_writes$", TEXT, re.M)]
        self.assertEqual(len(checks), 2)
        # Again after the post script and the packages module have run.
        self.assertLess(TEXT.index("calamares-post-script </dev/null"), checks[1])
        self.assertLess(TEXT.index("for p in $TRY_REMOVE"), checks[1])
        self.assertLess(checks[1], TEXT.index('install -m 600 "$KEYS/authorized_keys"'))

    def test_teardown_closes_the_volume(self):
        cleanup = function("cleanup")
        self.assertIn('cryptsetup close "$MAP"', cleanup)
        self.assertLess(cleanup.index("teardown"), cleanup.index("cryptsetup close"))
        self.assertIn("kill -9", function("teardown"))

    def test_post_script_runs_as_shellprocess(self):
        self.assertIn("/bin/sh -c /usr/sbin/calamares-post-script </dev/null", TEXT)
        self.assertIn('die "calamares-post-script failed with $rc"', TEXT)

    def test_rehearsal_passphrase_never_on_a_command_line(self):
        code = "\n".join(line for line in QTEXT.splitlines() if not line.lstrip().startswith("#"))
        self.assertNotIn('$(cat "$PASS")', code)
        self.assertNotRegex(code, r"\$\(<\s*\"?\$PASS")

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        self.assertEqual(port, "3021")
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))


GRUB_REASON = ("GRUB asks for the passphrase of " + MAP + " before Linux: /boot is inside LUKS"
               " (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)")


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

    def test_zram_is_the_only_swap_allowed(self):
        # The image's zram-generator makes /dev/zram0 swap at every boot.
        self.assertIn("! swapon --show=NAME --noheadings --raw | grep -qv '^/dev/zram[0-9]*\\$'", QTEXT)
        self.assertNotIn("test -z \\\"\\$(swapon", QTEXT)

    def test_a_pass_deletes_the_bulk(self):
        tail = QTEXT[QTEXT.rindex('if ((${#fails[@]})); then echo "FAILED'):]
        self.assertIn('rm -f "$W/$BIG.raw" "$INTERNAL" "$W/stick.qcow2" "$W/stick.img"', tail)
        self.assertLess(tail.index("rm -f"), tail.index("echo PASS"))
        self.assertTrue(tail.rstrip().endswith("echo PASS"))

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)

    def test_three_boots(self):
        for want in ("vm rescue rescue", "vm omv drive typed", "vm omv-nodrive - typed",
                     "adopt omv\n", "bs1-verify --unlock", "UNLOCK=attended", "no_leak /etc /root /var/log /boot",
                     "console-boot.py", "NV_RE='EFI.OpenMandriva_Lx_.GRUB..grubx64.efi'"):
            self.assertIn(want, QTEXT)
        self.assertNotIn("UNLOCK=drive", QTEXT)
        self.assertNotIn("type-luks-passphrase.py", QTEXT)
        self.assertEqual(len(re.findall(r"^\s*vm \S+", QTEXT, re.M)), 3)
        self.assertTrue((TESTVM / "console-boot.py").is_file())

    def test_nvram_pattern(self):
        nv = re.search(r"^NV_RE='([^']*)'", QTEXT, re.M).group(1)
        self.assertRegex(r"Boot0003* OpenMandriva_Lx_[GRUB]	HD(1,GPT,x,0x1000,0x96000)/\EFI\OpenMandriva_Lx_[GRUB]\grubx64.efi", nv)
        self.assertNotRegex(r"HD(1,GPT,x)/\EFI\openmandriva\grub.efi", nv)

    def rehearsal_pattern(self):
        r = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + f"want_family_a {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def record_fields(self, rec):
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(rec)
        self.addCleanup(os.unlink, f.name)
        return subprocess.run([BASH, "-c", f'. "{f.name}" && {fields}'], capture_output=True, text=True).stdout.strip()

    def test_family_a_record(self):
        pat = self.rehearsal_pattern()
        own = f"{MAP}:{UUID}"
        out = self.record_fields(f"family=A\ngenerator=dracut\nvolumes=''\nown='{own}'\nreason='{GRUB_REASON}'\n")
        self.assertRegex(out, pat)
        self.assertNotRegex(out.replace("family=A", "family=S"), pat)
        self.assertNotRegex(out.replace("generator=dracut", "generator=initramfs-tools"), pat)
        self.assertNotRegex(out.replace(f"own={own}", "own="), pat)
        self.assertNotRegex(out.replace(GRUB_REASON, GRUB_REASON + "; another"), pat)

    def test_bs1_has_family_a_for_this(self):
        # What docs/design/openmandriva.md says BackShot1 does with this
        # install: dracut with its systemd module makes it a family S
        # candidate, crypttab's key file makes the volume own, and GRUB
        # opening /boot from LUKS makes it attended (lk_grub_luks); the
        # cycle refuses an attended run that no Pi can type for.
        luks = (BS1 / "bs1-luks").read_text()
        self.assertIn("elif lk_dracut_systemd; then family=S", luks)
        self.assertIn('"/boot/initrd-$k.img"', function("lk_current_image", luks))
        self.assertIn('unhandled=("$(grub_luks_reason "$g")" ${unhandled[@]+"${unhandled[@]}"})', luks)
        common = (BS1 / "bs1-common").read_text()
        self.assertIn("GRUB asks for the passphrase of", common)
        self.assertIn('GRUB_DIRS="/boot/grub /boot/grub2"', common)
        shtools.attended_cycle(self, BS1 / "backshot1")

    def test_vm_typed_wraps_qemu_in_console_boot(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\ncase $2 in *socket*) exit 0 ;; esac\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOOMVTEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            for args, wrapped in (("omv drive typed", True), ("rescue rescue", False), ("omv-nodrive - typed", True)):
                log.unlink(missing_ok=True)
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=3021 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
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
                self.assertIn("nvme,drive=internal,serial=BKOOMVTEST", drives)
                self.assertIn("OVMF_CODE_4M.secboot.fd", drives)


class InitrdRead(unittest.TestCase):
    """The dracut step's initramfs checks with the target's own tools: its
    cpio is bsdcpio, so its lsinitrd reads no file (the first rehearsal):
    the image is read with bsdtar, past the early cpio with dracut's
    skipcpio.  A failure dies with a message, not set -e's silence."""

    TAB = f"{MAP} UUID={UUID} /crypto_keyfile.bin luks\n"
    IMG = f"/boot/initrd-{KVER}.img"

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="omv-initrd-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.root = t / "root"
        self.bin = t / "bin"
        for d in (self.bin, self.root / "boot", self.root / "usr/lib/dracut"):
            d.mkdir(parents=True)
        exe(self.bin / "cpio", BSDCPIO)
        exe(self.bin / "lsinitrd", OM_LSINITRD)
        bsdtar_into(self.bin)
        exe(self.root / "usr/lib/dracut/skipcpio", FAKE_SKIPCPIO)
        self.img = self.root / self.IMG.lstrip("/")

    def run_sh(self, body):
        # in_root: the target's paths under T, its tools first in PATH.
        fake_in_root = ('in_root() { local a=() x; for x in "$@"; do if [[ $x == /* && -e $T$x ]]; then x=$T$x; fi; '
                        'a+=("$x"); done; PATH="$BIN:$PATH" "${a[@]}"; }\n')
        script = ("set -euo pipefail\n" + f'T="{self.root}" BIN="{self.bin}" KVER={KVER} MAP={MAP} LUKS_UUID={UUID}\n'
                  + function("die") + fake_in_root
                  + "".join(function(f) for f in ("initrd_lsinitrd", "initrd_skip", "initrd_main", "initrd_read")) + body)
        # LC_ALL=C: initrd_skip reads an image's first bytes with tr, which is GNU's on the target
        # (bytes in any locale); a Mac's BSD tr says "Illegal byte sequence" at a gzip header
        # in a UTF-8 locale (Python sets LC_CTYPE to one for its children).
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60,
                           env={**os.environ, "LC_ALL": "C"})
        return r.returncode, r.stdout, r.stderr

    def read(self, *args):
        rc, out, err = self.run_sh("initrd_read " + " ".join(args) + "\n")
        self.assertEqual(rc, 0, err)
        return out

    def test_early_and_main(self):
        self.img.write_bytes(dracut_image(dracut_main(self.TAB)))
        names = self.read("ls", self.IMG).splitlines()
        for n in ("early_cpio", "kernel/x86/microcode/GenuineIntel.bin", "crypto_keyfile.bin", "etc/crypttab"):
            self.assertIn(n, names)
        self.assertIn("systemd", self.read("modules", self.IMG).splitlines())
        self.assertEqual(self.read("cat", self.IMG, "etc/crypttab"), self.TAB)

    def test_main_alone_compressed_or_not(self):
        for data in (dracut_image(dracut_main(self.TAB), early=False), newc(dracut_main(self.TAB))):
            self.img.write_bytes(data)
            self.assertIn("crypto_keyfile.bin", self.read("ls", self.IMG).splitlines())
            self.assertIn("systemd", self.read("modules", self.IMG).splitlines())
            self.assertEqual(self.read("cat", self.IMG, "etc/crypttab"), self.TAB)

    def test_early_cpio_without_skipcpio(self):
        self.img.write_bytes(dracut_image(dracut_main(self.TAB)))
        (self.root / "usr/lib/dracut/skipcpio").unlink()
        rc, out, err = self.run_sh(f"initrd_read ls {self.IMG}\n")
        self.assertNotEqual(rc, 0)
        self.assertIn("no /usr/lib/dracut/skipcpio", err)

    def test_gnu_cpio_keeps_lsinitrd(self):
        exe(self.bin / "cpio", GNU_CPIO)
        exe(self.bin / "lsinitrd", '#!/bin/sh\necho "lsinitrd $*"\n')
        self.assertEqual(self.read("modules", "/boot/i.img"), "lsinitrd -m /boot/i.img\n")
        self.assertEqual(self.read("cat", "/boot/i.img", "etc/crypttab"), "lsinitrd -f etc/crypttab /boot/i.img\n")
        self.assertEqual(self.read("ls", "/boot/i.img"), "/boot/i.img\n")

    def step(self):
        """The dracut step's checks, after dracut -f."""
        m = re.search(r"^IMG=/boot/initrd-\$KVER\.img\n.*?^    die \"the initramfs's etc/crypttab doesn't open \$MAP with the key file\"\n",
                      TEXT, re.M | re.S)
        self.assertIsNotNone(m)
        self.assertNotIn("lsinitrd", m.group(0))
        return self.run_sh(m.group(0) + "echo checked\n")

    def test_step_passes(self):
        self.img.write_bytes(dracut_image(dracut_main(self.TAB)))
        rc, out, err = self.step()
        self.assertEqual((rc, out), (0, "checked\n"), err)

    def test_step_dies_with_its_messages(self):
        for main, msg in ((dracut_main(self.TAB, key=False), "the initramfs has no crypto_keyfile.bin"),
                          ([e for e in dracut_main(self.TAB) if e[0] != "etc/crypttab"], "the initramfs has no etc/crypttab"),
                          (dracut_main(self.TAB, modules="crypt\ndm\nsystemd-initrd\n"), "the initramfs has no systemd module"),
                          ([e for e in dracut_main(self.TAB) if "modules.txt" not in e[0]], "the initramfs has no systemd module"),
                          (dracut_main(self.TAB.replace("/crypto_keyfile.bin", "none")), "the initramfs's etc/crypttab doesn't open " + MAP)):
            with self.subTest(msg=msg):
                self.img.write_bytes(dracut_image(main))
                rc, out, err = self.step()
                self.assertEqual(rc, 1, out)
                self.assertIn("openmandriva-bootstrap: " + msg, err)

    def test_step_dies_when_unreadable(self):
        for skipcpio in (True, False):
            with self.subTest(skipcpio=skipcpio):
                if skipcpio:
                    self.img.write_bytes(b"070701" + b"0" * 200)
                else:
                    (self.root / "usr/lib/dracut/skipcpio").unlink()
                    self.img.write_bytes(dracut_image(dracut_main(self.TAB)))
                rc, out, err = self.step()
                self.assertEqual(rc, 1, out)
                self.assertIn("openmandriva-bootstrap: the target's tools can't list", err)

    def test_rehearsal_lists_with_bsdtar(self):
        self.assertNotIn("lsinitrd", QTEXT)
        self.assertIn('l=$({ bsdtar -tf "$i"; /usr/lib/dracut/skipcpio "$i" | bsdtar -tf -; } 2>/dev/null; :) &&', QTEXT)


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or later")
class AdoptFamilyA(unittest.TestCase):
    """bs1-luks's luks_adopt on a fake OpenMandriva 26.09 as
    openmandriva-bootstrap.sh leaves it: systemd, dracut (not host-only)
    with its systemd module (lsinitrd -m lists systemd; its etc/crypttab the
    installer's, put in by calamares-luks.conf's install_items), the root's
    LUKS1 volume opened from /crypto_keyfile.bin (crypttab_text's line),
    /boot/initrd-K.img, GRUB opening the volume (/boot inside it).  Family
    A: the volume own, GRUB's reason alone; crypttab and the initramfs
    untouched; the record the rehearsal's want_family_a wants."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="omv-adopt-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.bin = t / "bin"
        self.bin.mkdir()
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cretpassphrase")
        for d in ("boot", "etc/dracut.conf.d", "etc/default"):
            (t / d).mkdir(parents=True)
        r = subprocess.run([BASH, "-c", function("dracut_luks_text")], capture_output=True, text=True, timeout=30)
        (t / "etc/dracut.conf.d/calamares-luks.conf").write_text(r.stdout)
        r = subprocess.run([BASH, "-c", function("grub_default_rewrite") + 'grub_default_rewrite "$1" "$2" openmandriva yes',
                            "x", self.tmp_grub(), CMDLINE], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        (t / "etc/default/grub").write_text(r.stdout)
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/boot/vmlinuz-{KVER} root=/dev/mapper/{MAP} {CMDLINE}\n")
        r = subprocess.run([BASH, "-c", function("crypttab_line") + function("crypttab_text") + f"crypttab_text {MAP} {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.tab = r.stdout
        (t / "crypttab").write_text(self.tab)
        (t / f"boot/initrd-{KVER}.img").write_text("image\n")
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        # dracut's image, not host-only: systemd among its modules; its
        # etc/crypttab the installer's file, copied by install_items.  Read
        # by lsinitrd with GNU cpio here (AdoptFamilyABsdcpio: the target's).
        exe(self.bin / "cpio", GNU_CPIO)
        exe(self.bin / "lsinitrd", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1" in
            -m) printf 'dracut modules:\\nsystemd\\nsystemd-initrd\\ncrypt\\nsystemd-cryptsetup\\ndm\\nlvm\\ndracut-systemd\\n' ;;
            -f) cat "{t}/crypttab" ;;
            *) printf '%s\\n' "-rw-------   1 root root 2048 Jan  1 00:00 crypto_keyfile.bin" \\
                   "-rw-r--r--   1 root root  700 Jan  1 00:00 etc/crypttab" \\
                   "-rw-r--r--   1 root root 1234 Jan  1 00:00 usr/lib/modules/{KVER}/kernel/drivers/usb/storage/usb-storage.ko.zst" ;;
            esac
            """))

    def tmp_grub(self):
        p = self.t / "grub.image"
        p.write_text(GRUB_IMAGE)
        return str(p)

    def adopt(self):
        t = self.t
        reason_fn = function("grub_luks_reason", (BS1 / "bs1-common").read_text())
        for a, b in (('for f in "$GRUB_DEFAULTS" "$GRUB_DEFAULTS".d/*.cfg; do', f'for f in "{t}$GRUB_DEFAULTS"; do'),
                     ("in $f)", "in ${f#" + str(t) + "})")):
            self.assertIn(a, reason_fn)
            reason_fn = reason_fn.replace(a, b)
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot" LK_DRACUT_LIB="{t}/usr/lib/dracut"
            LK_DRACUT_CONF="{t}/etc/dracut.conf.d/90-backshot1.conf" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOOMVTEST
            GRUB_DEFAULTS=/etc/default/grub
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo dracut; }}
            lk_current_image() {{ echo "{t}/boot/initrd-{KVER}.img"; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p2 {UUID} {MAP}"; }}
            lk_early() {{ true; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; }}
            # bs1-common's: GRUB's /boot is on the root's volume; the reason
            # read from the fake root's /etc/default/grub.
            grub_luks_boot() {{ local n; for n; do [[ $n != {MAP} ]] || echo "$n"; done; }}
            {reason_fn}
            luks_adopt
            """)
        r = subprocess.run([BASH4, "-c", script], capture_output=True, text=True, timeout=60,
                           env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def test_adopt_records_family_a(self):
        t = self.t
        out = self.adopt()
        self.assertIn("A: " + GRUB_REASON, out)
        self.assertEqual((t / "crypttab").read_text(), self.tab, "family A leaves crypttab alone")
        self.assertFalse((t / "remakes").exists(), "nor remakes the initramfs")
        self.assertFalse((t / "etc/dracut.conf.d/90-backshot1.conf").exists())
        rec = (t / "etc/backshot1/luks-unlock").read_text()
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        r = subprocess.run([BASH, "-c", f'. "{t}/etc/backshot1/luks-unlock" && {fields}'], capture_output=True, text=True)
        r2 = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + f"want_family_a {UUID}"],
                            capture_output=True, text=True, timeout=30)
        self.assertRegex(r.stdout.strip(), r2.stdout.strip(), rec)
        # Again: the same record, nothing else.
        self.adopt()
        self.assertEqual((t / "etc/backshot1/luks-unlock").read_text(), rec)
        self.assertEqual((t / "crypttab").read_text(), self.tab)


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or later")
class AdoptFamilyABsdcpio(AdoptFamilyA):
    """The same, with the target's own image tools: cpio is bsdcpio, so its
    lsinitrd reads no file (OM_LSINITRD), and bs1-luks reads a real image
    (early cpio, then the main archive) with bsdtar and dracut's skipcpio.
    The same record.  (Without systemd in modules.txt, lk_dracut_systemd
    says no; the record is the same, GRUB's reason replacing dracut's.)"""

    def setUp(self):
        super().setUp()
        t = self.t
        exe(self.bin / "cpio", BSDCPIO)
        exe(self.bin / "lsinitrd", OM_LSINITRD)
        bsdtar_into(self.bin)
        (t / "usr/lib/dracut").mkdir(parents=True)
        exe(t / "usr/lib/dracut/skipcpio", FAKE_SKIPCPIO)
        self.image()

    def image(self, **kw):
        (self.t / f"boot/initrd-{KVER}.img").write_bytes(dracut_image(dracut_main(self.tab, **kw)))

    def luks(self, body):
        t = self.t
        r = subprocess.run([BASH4, "-c", f'set -uo pipefail\n. "{BS1}/bs1-luks"\nLK_DRACUT_LIB="{t}/usr/lib/dracut"\n{body}'],
                           capture_output=True, text=True, timeout=60,
                           env={**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"})
        return r.returncode, r.stdout, r.stderr

    def test_reads_the_image(self):
        img = f"{self.t}/boot/initrd-{KVER}.img"
        rc, out, err = self.luks(f'lk_list dracut "{img}"')
        self.assertEqual(rc, 0, err)
        for n in ("early_cpio", "crypto_keyfile.bin", "etc/crypttab", f"usr/lib/modules/{KVER}/kernel/drivers/usb/storage/usb-storage.ko.zst"):
            self.assertIn(n, out.splitlines())
        self.assertEqual(self.luks(f'lk_crypttab_in dracut "{img}"')[1], self.tab)
        rc, out, err = self.luks(f'lk_dracut_modules "{img}" | grep -x systemd')
        self.assertEqual((rc, out), (0, "systemd\n"), err)
        (self.t / "usr/lib/dracut/skipcpio").unlink()
        rc, out, err = self.luks(f'lk_dracut_modules "{img}"')
        self.assertNotEqual(rc, 0)
        self.assertIn("no " + str(self.t) + "/usr/lib/dracut/skipcpio", err)

    def test_systemd_module(self):
        cur = f'lk_current_image() {{ echo "{self.t}/boot/initrd-{KVER}.img"; }}\n'
        self.assertEqual(self.luks(cur + "lk_dracut_systemd")[0], 0)
        self.image(modules="crypt\ndm\n")
        self.assertEqual(self.luks(cur + "lk_dracut_systemd")[0], 1)


if __name__ == "__main__":
    unittest.main()
