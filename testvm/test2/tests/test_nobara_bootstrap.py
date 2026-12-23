"""nobara-bootstrap.sh (testvm/realworld: Nobara 44 on the
A100, from the rescue stick, laid out as Nobara's Calamares does
"Erase disk" with "Encrypt system", its default: ext4 with LVM in LUKS2, a
plain ext4 /boot; or --fs btrfs: btrfs with @ and @home in LUKS2, swap an
unencrypted partition or a file in @swap) and its QEMU rehearsal: the arguments, and the installer's
rules as the script's own functions run them from its text: the partition
table (the 4 KiB-aligned last usable sector), the swap suggestion and
Nobara's LVM plan (against the reader's figures for the A100's 512 GB disk
and the rehearsal's 128 GiB one), /etc/fstab and /etc/crypttab to the byte
as the fstab module's Python formats them, nobaralvm's crypttab rewrite,
90-nobara-lvm.conf, storage.json and offline.json, grubcfg's
/etc/default/grub, the greetd config, the keyboard and locale files, the
users module's /etc/hosts, the NVIDIA test, the bootloader module's
partition number, the passphrase file's shape; for btrfs the table
(doAutopartition's swap partition and its room rule), fstab, crypttab,
calamares-luks.conf, grubcfg's command line, storage.json, and bs1-luks's
adopt on those files (family S).  The rehearsal's BackShot1
phase: what it stages (`backshot1 stage`'s scripts), its family S record,
and bs1-luks's adopt and --luks-off on Nobara's files as the script writes
them (family S, rd.luks.options taken off GRUB's BLS command line).  The
rehearsal's --fs/--swap (passed through to nobara-bootstrap.sh, the ext4
command line unchanged) and its layout-aware checks (the btrfs layout's
fstab, crypttab, GRUB and partition sizes judged on nobara-bootstrap.sh's
own files and plan line; which checks each layout runs).  The
nobara44 farm guest (make-nobara.sh, the rehearsal's NOBARA_GUEST mode):
its QEMU line (the disk first in the boot order past the rescue boot),
its stop before adopt, its first boot's setup script, the evidence its
failure keeps; its --fs/--swap (NAME fixed by the layout, passed through
to the rehearsal, nothing for ext4; the ext4 check boot's commands the
bytes of before --fs, the btrfs one's run against a faked guest).  No
root, no disk: the script stops at its root check.  Only the bs1-luks
tests need bash 4 (skipped without one); the rest runs on bash 3.2."""

import hashlib
import json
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
    raise unittest.SkipTest("nobara-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "nobara-bootstrap.sh"
QEMU = TESTVM / "realworld" / "nobara-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
VG = "nobara_0123456789ab"
GIB = 1024 ** 3
MIB = 1024 ** 2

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
    assert m, f"no {name}= in nobara-bootstrap.sh"
    return m.group(1)


def block(name):
    """A multi-line assignment NAME='...' from the script."""
    m = re.search(rf"^{name}='.*?'\n", TEXT, re.M | re.S)
    assert m, f"no {name}= block"
    return m.group(0)


PV_NAME_LINE = re.search(r'^PV_NAME="[^"]*"\n', TEXT, re.M).group(0)
CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "BOOT_MIB", "GPT_TAIL", "ESP_NAME", "BOOT_NAME",
                     "GUID_ESP", "GUID_LINUX", "ROOT_NAME", "GUID_SWAP", "BTRFS_OPTS", "BTRFS_SWAP_OPTS",
                     "REQUIRED_GIB")) + PV_NAME_LINE + block("CRYPTTAB_HEADER")
FUNCTIONS = ["die", "check_passphrase", "last_usable", "layout_sfdisk", "swap_partition_fits", "btrfs_root_end",
             "layout_btrfs_sfdisk", "swap_suggestion", "lvm_plan", "kernel_params", "btrfs_kernel_params",
             "fstab_disk_name", "disk_ssd", "fstab_line", "crypttab_line", "fstab_header", "fstab_text",
             "fstab_btrfs_text", "crypttab_text", "crypttab_rewrite", "dracut_lvm_conf", "dracut_luks_conf",
             "grub_default_text", "vconsole_rewrite",
             "x11_keyboard_text", "locale_conf_text", "hosts_text", "nvidia_gpu", "efi_partno",
             "greetd_command", "greetd_config", "nobaralvm_files"]
# The A100's Samsung PM9C1a 512 GB (IDEMA) and the rehearsal's 128 GiB disk.
A100_SECTORS = 1000215216
QEMU_SECTORS = 128 * GIB // 512


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


def plan_py(pv, swap, required):
    """NobaraLvm::plan (core/NobaraLvmLayout.h), in Python."""
    e = 4 * MIB
    up = lambda n: (n + e - 1) // e * e  # noqa: E731
    down = lambda n: n // e * e  # noqa: E731
    s = up(swap)
    if pv <= 64 * MIB + s:
        return None
    avail = down(pv - 64 * MIB - s)
    root = max(up(max(40 * GIB, required)), down(min(96 * GIB, avail * 45 // 100)))
    res = up(root * 105 // 100 + 8 * MIB)
    if avail < root + res + 4 * GIB:
        return None
    return root, avail - root - res, res, s


def btrfs_layout_py(sectors, swap):
    """doAutopartition for btrfs (core/PartitionActions.cpp, Nobara's
    patches): (boot start, root start, root end, swap end or None)."""
    u = sectors - 67
    last = u - (u + 1) % 8
    first = (2 + 600) * 2048
    fits = (last - first + 1) * 512 > 32 * GIB + 600 * MIB + swap
    end = last
    if swap and fits:
        end = last - (swap // 512 + 1)
        end -= (end + 1) % 8
    return first, first + 4194304, end, (last if swap and fits else None)


BTRFS = "9a8b7c6d-5e4f-4321-8765-0fedcba98765"
BTRFS_OPTS = "defaults,relatime,compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0"
BTRFS_SWAP_OPTS = "defaults,relatime,discard=async,X-fstrim.notrim"
# dracutlukscfg's file (DracutLuksCfgJob.cpp's strings) for an encrypted
# root, an unencrypted /boot and no LUKS swap.
CALAMARES_LUKS = ("# Configuration file automatically written by the Calamares system installer\n"
                  "# (This file is written once at install time and should be safe to edit.)\n"
                  "# Enables support for LUKS full disk encryption with single sign on from GRUB.\n"
                  "\n"
                  "# force installing /etc/crypttab even if hostonly=\"no\"\n"
                  "install_items+=\" /etc/crypttab \"\n")


def swap_py(ram):
    """swapSuggestion for FullSwap: qRound64(qreal(base) * 1.1)."""
    base = ram * 2 if ram <= 4 * GIB else 8 * GIB if ram <= 8 * GIB else ram
    return int(float(base) * 1.1 + 0.5)


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = ("set -euo pipefail\n" + CONSTANTS + "PY=(python3)\n" + "".join(function(f) for f in FUNCTIONS)
                  + body)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=60)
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
        # Made-up serials and paths that can't exist: nothing past the root
        # check could find a disk or an ISO.
        iso = "/nonexistent/bko-test/Nobara-44-Desktop-2026-12-04.iso"
        self.accepted("BKOTESTNOSUCHDISK1", iso, "/nonexistent/bko-test/keys", "a100")
        self.accepted("BKOTESTNOSUCHDISK2", iso, "/nonexistent/bko-test/keys", "nobtest")
        keys = "/nonexistent/bko-test/keys"
        self.accepted("--fs", "btrfs", "BKOTESTNOSUCHDISK1", iso, keys, "g3")
        self.accepted("--fs", "btrfs", "--swap", "file", "BKOTESTNOSUCHDISK1", iso, keys, "g3")
        self.accepted("--swap", "suspend", "--fs", "btrfs", "BKOTESTNOSUCHDISK1", iso, keys, "g3")
        self.accepted("--fs", "ext4", "--swap", "suspend", "BKOTESTNOSUCHDISK1", iso, keys, "g3")

    def test_bad_command_lines(self):
        iso, keys = "/x/n.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "n.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")
        self.refused("--fs takes ext4 or btrfs", "--fs", "xfs", "S7XMNF0Y787118", iso, keys, "a100")
        self.refused("--swap takes suspend or file", "--fs", "btrfs", "--swap", "small", "S7XMNF0Y787118", iso, keys, "a100")
        self.refused("is for --fs btrfs", "--swap", "file", "S7XMNF0Y787118", iso, keys, "a100")
        self.refused("usage:", "--fs", "btrfs", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "--fs")
        self.refused("usage:", "--fs=btrfs", "S7XMNF0Y787118", iso, keys, "a100")
        self.refused("usage:", "--zap", "x", "S7XMNF0Y787118", iso, keys, "a100")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "0d2c5426370645b6590ac785607cc9d7d858dd54385ebc4d987887af2e8124ea")
        self.assertEqual(pinned("ISO_NAME"), "Nobara-44-Desktop-2026-12-04.iso")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("BOOT_MIB"), pinned("GPT_TAIL")),
                         ("2", "600", "2048", "67"))
        self.assertEqual((pinned("ESP_NAME"), pinned("BOOT_NAME")), ("EFI", "boot"))
        self.assertIn('PV_NAME="Nobara LVM (system, home, rollback)"', TEXT)
        self.assertEqual((pinned("REQUIRED_GIB"), pinned("EFI_ID")), ("32", "fedora"))
        self.assertEqual((pinned("KN"), pinned("KEAC")),
                         ("7.3.7-201.nobara.fc44.x86_64", "7.3.7-201.eac.nobara.fc44.x86_64"))
        self.assertEqual((pinned("DESKTOP"), pinned("GREETER_USER")), ("tessel", "tom_bombadil"))

    def test_kpmcore_and_nobaralvm_commands(self):
        for want in ("cryptsetup --use-random --sector-size 4096 --key-size 512 --hash sha512 --batch-mode "
                     "--force-password --type luks2",
                     'live mkfs.fat -F32 -I -v "$ESP"', 'live fatlabel "$ESP" -r', 'live mkfs.ext4 -qF "$BOOTP"',
                     'live e2label "$BOOTP" ""', 'live lvm pvcreate --force "$PV"',
                     'live lvm vgcreate --physicalextentsize 4M --devices "$PV" "$VG" "$PV"',
                     "--permission r --zero n --wipesignatures n --addtag nobara.rollback.reserve",
                     'live mkfs.ext4 -L nobara_root -O metadata_csum', 'live mkfs.ext4 -L nobara_home -O metadata_csum',
                     'live mkswap -L swap "/dev/$VG/swap"', 'in_root lvmdevices --adddev "$PV"',
                     'in_root dracut -f /boot/initramfs-freebsd.img "$LIVE_KVER"',
                     'in_root /usr/bin/dracut -f --kver "$LIVE_KVER"',
                     '-l "$TL/boot/efi/shimx64.efi"', '-d "$edisk"$\'\\n\'',
                     "/usr/lib/nobara-kernel-manager/kernel-manager rescue reinstall",
                     "in_root rm -Rf /home/liveuser", "in_root dracut -f --regenerate-all",
                     "--exclude /usr/lib/nobara-desktops/", "VG=nobara_$(od -An -tx1 -N6 /dev/urandom"):
            self.assertIn(want, TEXT)
        # The volumes in nobaralvm's order.
        order = [TEXT.index(f"--name {n}") for n in ("root", "home", "swap", "nobara_reserve")]
        self.assertEqual(order, sorted(order))
        # The passphrase only ever on cryptsetup's stdin.
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_exec_order(self):
        # Calamares's exec sequence, as the script's step markers follow it.
        marks = ["# --- partition:", "# --- nobaralvm (create)", "# --- mount", "# --- unpackfs", "# --- machineid",
                 "# --- locale (the time zone)", "# --- fstab", "# --- nobaralvm@lvmconfigure",
                 "# --- shellprocess@desktop", "# --- displaymanager", "# --- grubcfg", "# --- bootloader",
                 "# --- packages", "# --- shellprocess -", "# --- BackShot1's SSH"]
        pos = [TEXT.index(m) for m in marks]
        self.assertEqual(pos, sorted(pos))

    def test_btrfs_pins(self):
        # partition.conf's and mount.conf's btrfs settings (checked against
        # the ISO's files at run time), kpmcore's commands for btrfs inside
        # LUKS and for the swap partition, the fstab module's swap file.
        self.assertEqual((pinned("ROOT_NAME"), pinned("GUID_SWAP"), pinned("SWAPFILE_MIB")),
                         ("root", "0657FD6D-A4AB-43C4-84E5-0933C84B4F4F", "512"))
        self.assertEqual((pinned("BTRFS_OPTS"), pinned("BTRFS_SWAP_OPTS")), (BTRFS_OPTS, BTRFS_SWAP_OPTS))
        for want in ('live mkfs.btrfs --force "/dev/mapper/$MAP"', 'live btrfs filesystem label "/dev/mapper/$MAP" ""',
                     'live btrfs check "/dev/mapper/$MAP"', 'live mkswap "$SWAPP"', 'live swaplabel --label swap "$SWAPP"',
                     'mount -t btrfs -o "$BTRFS_OPTS" "/dev/mapper/$MAP" "$T"',
                     'subvols=(@ @home); [[ $SWAP != file ]] || subvols+=(@swap)',
                     'live btrfs subvolume create "$TL/$s"',
                     'mount -t btrfs -o "subvol=/@,$BTRFS_OPTS" "/dev/mapper/$MAP" "$T"',
                     'mount -t btrfs -o "subvol=/@home,$BTRFS_OPTS" "/dev/mapper/$MAP" "$T/home"',
                     'mount -t btrfs -o "subvol=/@swap,$BTRFS_SWAP_OPTS" "/dev/mapper/$MAP" "$T/swap"',
                     'live chattr +C +m "$TL/swap/swapfile"', 'chmod 600 "$T/swap/swapfile"',
                     'live mkswap "$TL/swap/swapfile"', 'dracut_luks_conf >"$T/etc/dracut.conf.d/calamares-luks.conf"',
                     'nobaralvm_files "$TL"\n', "'availableFileSystemTypes:  [\"ext4\",\"btrfs\"]'",
                     "'btrfsSwapSubvol: /@swap'", '"      options: [ ${BTRFS_OPTS//,/, } ]"',
                     'rootflags=subvol=@ "rd.luks.uuid=$LUKS_UUID"'):
            self.assertIn(want, TEXT)
        # The mount module's order: the btrfs as a whole, its subvolumes
        # made, unmounted, then @ and @home (before /boot).
        order = [TEXT.index(w) for w in ('mount -t btrfs -o "$BTRFS_OPTS"', 'live btrfs subvolume create', 'umount "$T"\n',
                                         'mount -t btrfs -o "subvol=/@,', 'mount -t btrfs -o "subvol=/@home,',
                                         'mount -t ext4 -o defaults,relatime,nodiscard "$BOOTP" "$T/boot"')]
        self.assertEqual(order, sorted(order))
        # create_swapfile's order: chattr on the empty file, then the zeros.
        order = [TEXT.index(w) for w in (': >"$T/swap/swapfile"', "live chattr +C +m", "head -c $((SWAPFILE_MIB",
                                         'chmod 600 "$T/swap/swapfile"', 'live mkswap "$TL/swap/swapfile"',
                                         'fstab_btrfs_text "$ESP_UUID"')]
        self.assertEqual(order, sorted(order))

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: BackShot1's unlock comes later.
        self.assertNotIn("keyfile-timeout", TEXT)
        self.assertNotIn("unlock-key", TEXT)
        self.assertNotIn("rd.luks.key", TEXT)


class Layout(Base):
    def test_last_usable(self):
        # (N - 67), its end plus one on 8 sectors.
        self.assertEqual(self.out(f"last_usable {A100_SECTORS}"), "1000215143\n")
        self.assertEqual(self.out(f"last_usable {QEMU_SECTORS}"), "268435383\n")

    def test_sfdisk_a100(self):
        self.assertEqual(self.out(f"layout_sfdisk {A100_SECTORS}").splitlines(), [
            "label: gpt",
            'start=4096, size=1228800, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            'start=1232896, size=4194304, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="boot"',
            'start=5427200, size=994787944, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, '
            'name="Nobara LVM (system, home, rollback)"'])

    def test_every_partition_on_4k(self):
        for n in (A100_SECTORS, QEMU_SECTORS, 500118192, 976773168 + 5):
            for line in self.out(f"layout_sfdisk {n}").splitlines()[1:]:
                start, size = (int(x) for x in re.findall(r"(?:start|size)=(\d+)", line))
                self.assertEqual((start % 8, size % 8), (0, 0), (n, line))
                self.assertLessEqual(start + size, n - 67)


class BtrfsLayout(Base):
    """doAutopartition's btrfs table: the root to the swap partition's
    start (4 KiB-aligned), the swap partition to the last usable sector,
    left out without room for requiredStorage + 600 MiB + the swap."""

    def table(self, n, swap):
        return [tuple(int(x) for x in re.findall(r"(?:start|size)=(\d+)", line))
                for line in self.out(f"layout_btrfs_sfdisk {n} {swap}").splitlines()[1:]]

    def test_a100_suspend(self):
        out = self.out(f"layout_btrfs_sfdisk {A100_SECTORS} 9448928051").splitlines()
        self.assertEqual(out, [
            "label: gpt",
            'start=4096, size=1228800, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            'start=1232896, size=4194304, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="boot"',
            'start=5427200, size=976333000, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"',
            "start=981760200, size=18454944, type=0657FD6D-A4AB-43C4-84E5-0933C84B4F4F"])

    def test_against_the_installer(self):
        for n in (A100_SECTORS, QEMU_SECTORS, 500118192, 976773168 + 5, 2000409264, 80 * GIB // 512):
            for swap in (0, 2 * GIB, 9448928051, 17_000_000_000, 35 * GIB):
                boot, root, end, swap_end = btrfs_layout_py(n, swap)
                fits = swap_end is not None
                rc, _, _ = self.sh(f"swap_partition_fits {n} {swap}")
                if swap:
                    self.assertEqual(rc == 0, fits, (n, swap))
                t = self.table(n, swap if fits else 0)
                self.assertEqual(t[0], (4096, 1228800))
                self.assertEqual(t[1], (boot, 4194304))
                self.assertEqual(t[2], (root, end - root + 1), (n, swap))
                if fits:
                    self.assertEqual(t[3], (end + 1, swap_end - end), (n, swap))
                    # At least the suggestion: the installer's partition is never smaller.
                    self.assertGreaterEqual(t[3][1] * 512, swap)
                else:
                    self.assertEqual(len(t), 3)
                for start, size in t:
                    self.assertEqual((start % 8, size % 8), (0, 0), (n, swap))
                # The last partition (the swap, or the root) ends on the last usable sector.
                self.assertEqual(sum(t[-1]) - 1, int(self.out(f"last_usable {n}")), (n, swap))

    def test_no_room_for_the_swap(self):
        # 40 GiB: 32 GiB + 600 MiB + 9 GiB doesn't fit after the ESP.
        n = 40 * GIB // 512
        rc, _, _ = self.sh(f"swap_partition_fits {n} 9448928051")
        self.assertEqual(rc, 1)
        rc, _, _ = self.sh(f"swap_partition_fits {n} {2 * GIB}")
        self.assertEqual(rc, 0)
        self.assertEqual(self.out(f"btrfs_root_end {n} 0"), self.out(f"last_usable {n}"))


class Plan(Base):
    def test_swap_suggestion(self):
        # An 8 GiB machine (MemTotal a little under 8 GiB): 8 GiB x 1.1.
        for ram in (7_900_000_000, 8 * GIB, 3 * GIB, 4 * GIB, 4 * GIB + 1, 16_123_456_512, 15_728_640 * 1024):
            self.assertEqual(int(self.out(f"swap_suggestion {ram}")), swap_py(ram), ram)
        self.assertEqual(self.out("swap_suggestion 8000000000"), "9448928051\n")

    def test_plan_a100(self):
        pv = 994787944 * 512
        got = self.out(f"lvm_plan {pv} 9448928051 {32 * GIB}").split()
        self.assertEqual([int(x) for x in got], [103079215104, 288492617728, 108242403328, 9449766912])
        self.assertEqual(tuple(int(x) for x in got), plan_py(pv, 9448928051, 32 * GIB))

    def test_plan_rehearsal_disk(self):
        pv = (268435383 - 5427200 + 1) * 512
        got = tuple(int(x) for x in self.out(f"lvm_plan {pv} 9448928051 {32 * GIB}").split())
        self.assertEqual(got, plan_py(pv, 9448928051, 32 * GIB))
        self.assertEqual(got[0], 56312725504)
        self.assertGreaterEqual(got[1], 4 * GIB)
        # The rehearsal's disk is that size.
        self.assertIn("SIZE=128G", QTEXT)

    def test_plan_many(self):
        for pv in (100 * GIB, 150 * GIB, 300 * GIB, 2000 * GIB, 97 * GIB, 90 * GIB):
            for sw in (2 * GIB, 9448928051, 17_000_000_000):
                rc, out, _ = self.sh(f"lvm_plan {pv} {sw} {32 * GIB}")
                want = plan_py(pv, sw, 32 * GIB)
                if want is None:
                    self.assertEqual((rc, out), (1, ""), (pv, sw))
                else:
                    self.assertEqual(tuple(int(x) for x in out.split()), want, (pv, sw))

    def test_too_small(self):
        rc, out, _ = self.sh(f"lvm_plan {64 * GIB} 9448928051 {32 * GIB}")
        self.assertEqual((rc, out), (1, ""))


class Tabs(Base):
    def test_fstab(self):
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults,relatime,umask=0077", 2),
                 fstab_py("UUID=b1", "/boot", "ext4", "defaults,relatime,nodiscard", 2),
                 fstab_py("UUID=r1", "/", "ext4", "defaults,relatime,nodiscard", 1),
                 fstab_py("UUID=h1", "/home", "ext4", "defaults,relatime,nodiscard", 2),
                 fstab_py("UUID=s1", "swap", "swap", "defaults", 0)]
        want = FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines)
        self.assertEqual(self.out("fstab_text ABCD-1234 b1 r1 h1 s1 no"), want)
        tmp = fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,relatime,mode=1777", 0) + "\n"
        self.assertEqual(self.out("fstab_text ABCD-1234 b1 r1 h1 s1 yes"), want + tmp)

    def test_root_volume_is_no_ssd(self):
        # The fstab module's disk name for /dev/VG/root is "root": no
        # /sys/block/root, so no /tmp line.
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        Path(d, "nvme0n1", "queue").mkdir(parents=True)
        Path(d, "nvme0n1", "queue", "rotational").write_text("0\n")
        out = self.out(f"for p in /dev/{VG}/root /dev/nvme0n1p1 /dev/sda2 /dev/mmcblk0p3; do "
                       f"echo \"$(fstab_disk_name $p) $(disk_ssd {d} $(fstab_disk_name $p))\"; done")
        self.assertEqual(out.splitlines(), ["root no", "nvme0n1 yes", "sda no", "mmcblk0 no"])

    def test_crypttab_and_rewrite(self):
        tab = self.out(f"crypttab_text {MAP} {UUID}")
        self.assertEqual(tab, CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none",
                                                                   "luks,discard,x-initrd.attach") + "\n")
        f = Path(tempfile.mkdtemp(), "crypttab")
        self.addCleanup(shutil.rmtree, f.parent, True)
        f.write_text(tab)
        # nobaralvm's configure: the line with single spaces, the header kept.
        lines = tab.splitlines()
        i = [n for n, line in enumerate(lines) if line.split() and line.split()[0] == MAP]
        self.assertEqual(len(i), 1)
        lines[i[0]] = MAP + " UUID=" + UUID + " none luks,discard,x-initrd.attach"
        self.assertEqual(self.out(f"crypttab_rewrite {f} {MAP} {UUID}"), "\n".join(lines) + "\n")
        rc, _, _ = self.sh(f"crypttab_rewrite {f} luks-other {UUID}")
        self.assertEqual(rc, 1)

    def test_kernel_params_and_dracut(self):
        p = f"rd.lvm.lv={VG}/root rd.lvm.lv={VG}/swap rd.luks.uuid={UUID} rd.luks.options={UUID}=discard,x-initrd.attach"
        self.assertEqual(self.out(f"kernel_params {VG} {UUID}"), p + "\n")
        self.assertEqual(self.out(f"dracut_lvm_conf {VG} {UUID}"),
                         'add_dracutmodules+=" lvm crypt systemd-cryptsetup "\nadd_drivers+=" dm_snapshot "\n'
                         f'kernel_cmdline+=" {p} "\n')

    def test_grub_default(self):
        p = self.out(f"kernel_params {VG} {UUID}").strip()
        # grubcfg.conf's defaults in key order (a QVariantMap), then the
        # command line and the distributor.
        want = ("GRUB_DEFAULT='saved'\nGRUB_DISABLE_RECOVERY='true'\nGRUB_DISABLE_SUBMENU='true'\nGRUB_ENABLE_BLSCFG='true'\n"
                "GRUB_TERMINAL_OUTPUT='console'\nGRUB_TIMEOUT='5'\n"
                f"GRUB_CMDLINE_LINUX_DEFAULT='quiet rhgb {p} splash resume=UUID=s1'\nGRUB_DISTRIBUTOR='Nobara'\n")
        self.assertEqual(self.out(f"grub_default_text '{p}' s1 yes Nobara"), want)
        self.assertEqual(self.out(f"grub_default_text '{p}' s1 no Nobara"), want.replace(" splash", ""))


class BtrfsTabs(Base):
    """The btrfs choice's fstab (the fstab module's lines for each subvolume,
    named by the LUKS mapping), crypttab (its padded line, no rewrite),
    calamares-luks.conf and grubcfg's command line."""

    def test_fstab_suspend(self):
        dev = "/dev/mapper/" + MAP
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults,relatime,umask=0077", 2),
                 fstab_py("UUID=b1", "/boot", "ext4", "defaults,relatime,nodiscard", 2),
                 fstab_py(dev, "/", "btrfs", "subvol=/@," + BTRFS_OPTS, 0),
                 fstab_py(dev, "/home", "btrfs", "subvol=/@home," + BTRFS_OPTS, 0),
                 fstab_py("UUID=s1", "swap", "swap", "defaults", 0),
                 fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,relatime,mode=1777", 0)]
        self.assertEqual(self.out(f"fstab_btrfs_text ABCD-1234 b1 {MAP} s1 no yes"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))
        self.assertEqual(self.out(f"fstab_btrfs_text ABCD-1234 b1 {MAP} s1 no no"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines[:-1]))

    def test_fstab_file(self):
        dev = "/dev/mapper/" + MAP
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults,relatime,umask=0077", 2),
                 fstab_py("UUID=b1", "/boot", "ext4", "defaults,relatime,nodiscard", 2),
                 fstab_py(dev, "/", "btrfs", "subvol=/@," + BTRFS_OPTS, 0),
                 fstab_py(dev, "/home", "btrfs", "subvol=/@home," + BTRFS_OPTS, 0),
                 fstab_py(dev, "/swap", "btrfs", "subvol=/@swap," + BTRFS_SWAP_OPTS, 0),
                 fstab_py("/swap/swapfile", "swap", "swap", "defaults", 0)]
        self.assertEqual(self.out(f"fstab_btrfs_text ABCD-1234 b1 {MAP} '' yes no"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))
        # The shellprocess's ESP stub reads /boot's UUID from it, as from ext4's.
        text = self.out(f"fstab_btrfs_text ABCD-1234 b1 {MAP} '' yes yes")
        boot = [line for line in text.splitlines() if "boot" in line and "efi" not in line]
        self.assertEqual([line.split(" ")[0].split("=")[1] for line in boot], ["b1"])

    def test_root_partition_disk(self):
        # The SSD test reads the LUKS partition's disk (globalstorage's device).
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        Path(d, "nvme0n1", "queue").mkdir(parents=True)
        Path(d, "nvme0n1", "queue", "rotational").write_text("0\n")
        self.assertEqual(self.out(f"disk_ssd {d} $(fstab_disk_name /dev/nvme0n1p3)"), "yes\n")

    def test_crypttab_dracut_grub(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID}").splitlines()[-1],
                         crypttab_py(MAP, "UUID=" + UUID, "none", "luks,discard,x-initrd.attach"))
        self.assertEqual(self.out("dracut_luks_conf"), CALAMARES_LUKS)
        p = f"rd.luks.uuid={UUID} rd.luks.options={UUID}=discard,x-initrd.attach"
        self.assertEqual(self.out(f"btrfs_kernel_params {UUID}"), p + "\n")
        head = ("GRUB_DEFAULT='saved'\nGRUB_DISABLE_RECOVERY='true'\nGRUB_DISABLE_SUBMENU='true'\nGRUB_ENABLE_BLSCFG='true'\n"
                "GRUB_TERMINAL_OUTPUT='console'\nGRUB_TIMEOUT='5'\n")
        self.assertEqual(self.out(f"grub_default_text '{p}' s1 yes Nobara"),
                         head + f"GRUB_CMDLINE_LINUX_DEFAULT='quiet rhgb {p} splash resume=UUID=s1'\nGRUB_DISTRIBUTOR='Nobara'\n")
        # The swap file: no resume= (no swap partition in globalstorage).
        self.assertEqual(self.out(f"grub_default_text '{p}' '' yes Nobara"),
                         head + f"GRUB_CMDLINE_LINUX_DEFAULT='quiet rhgb {p} splash'\nGRUB_DISTRIBUTOR='Nobara'\n")


class InstallerFiles(Base):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="nob-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def test_nobaralvm_files(self):
        (self.t / "etc/default").mkdir(parents=True)
        (self.t / "etc/default/grub").write_text("")
        self.out(f"nobaralvm_files {self.t} {VG} /dev/mapper/{MAP} 103079215104 288492617728 108242403328 9449766912")
        self.assertEqual((self.t / "etc/default/grub").read_text(), "\nGRUB_DEFAULT=saved\n")
        self.assertEqual((self.t / "etc/nobara-updater/offline.json").read_text(),
                         '{\n  "require_offline_recovery": true\n}\n')
        s = (self.t / "etc/nobara-updater/storage.json").read_text()
        self.assertEqual(list(json.loads(s)),
                         ["encrypted", "fs", "homeBytes", "pv", "reserveBytes", "rootBytes", "swapBytes", "vg"])
        self.assertEqual(json.loads(s)["vg"], VG)
        self.assertTrue(s.startswith('{\n  "encrypted": true,\n  "fs": "ext4",\n'))
        # A second run keeps offline.json's other keys and one GRUB_DEFAULT.
        (self.t / "etc/nobara-updater/offline.json").write_text('{"a": 1}')
        (self.t / "etc/default/grub").write_text("GRUB_TIMEOUT=5\n  GRUB_DEFAULT=0\n")
        self.out(f"nobaralvm_files {self.t} {VG} /dev/mapper/{MAP} 1 2 3 4")
        self.assertEqual(json.loads((self.t / "etc/nobara-updater/offline.json").read_text()),
                         {"a": 1, "require_offline_recovery": True})
        self.assertEqual((self.t / "etc/default/grub").read_text(), "GRUB_TIMEOUT=5\nGRUB_DEFAULT=saved\n")

    def test_nobaralvm_files_btrfs(self):
        # nobaraGuidedStorage without nobaraLvmCreated: {"fs": "btrfs"}.
        (self.t / "etc/default").mkdir(parents=True)
        (self.t / "etc/default/grub").write_text("")
        self.out(f"nobaralvm_files {self.t}")
        self.assertEqual((self.t / "etc/nobara-updater/storage.json").read_text(), '{\n  "fs": "btrfs"\n}\n')
        self.assertEqual((self.t / "etc/nobara-updater/offline.json").read_text(),
                         '{\n  "require_offline_recovery": true\n}\n')
        self.assertEqual((self.t / "etc/default/grub").read_text(), "\nGRUB_DEFAULT=saved\n")

    @unittest.skipUnless(sys.version_info >= (3, 11), "tomllib")
    def test_greetd(self):
        f = self.t / "config.toml"
        f.write_text('[terminal]\nvt = 1\n\n[default_session]\ncommand = "agreety --cmd /bin/sh"\nuser = "greeter"\n\n'
                     '[initial_session]\ncommand = "x"\nuser = "liveuser"\n')
        (self.t / "usr/bin").mkdir(parents=True)
        cmd = self.out(f"greetd_command {self.t} /usr/lib/tessel/tessel-session-launch").strip()
        self.assertEqual(cmd, "agreety --cmd /usr/lib/tessel/tessel-session-launch")
        self.out(f"greetd_config {f} tom_bombadil '{cmd}'")
        self.assertEqual(f.read_text(), '[terminal]\nvt = "next"\n\n[default_session]\n'
                                        'command = "agreety --cmd /usr/lib/tessel/tessel-session-launch"\n'
                                        'user = "tom_bombadil"\n')
        (self.t / "usr/bin/tuigreet").write_text("")
        self.assertEqual(self.out(f"greetd_command {self.t} /x").strip(),
                         "tuigreet --remember --time --issue --asterisks --cmd /x")
        (self.t / "usr/bin/gtkgreet").write_text("")
        (self.t / "usr/bin/cage").write_text("")
        self.assertEqual(self.out(f"greetd_command {self.t} /x").strip(),
                         "cage -d -s -- gtkgreet -s /etc/greetd/style.css")

    def test_vconsole_and_x11(self):
        f = self.t / "vconsole.conf"
        f.write_text('KEYMAP="us"\nFONT="eurlatgr"\n')
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), 'KEYMAP=us\nFONT="eurlatgr"\n')
        f.write_text('FONT="eurlatgr"\n')
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), 'FONT="eurlatgr"\nKEYMAP=us\n')
        self.assertEqual(self.out("x11_keyboard_text us"),
                         "# Read and parsed by systemd-localed. It's probably wise not to edit this file\n"
                         "# manually too freely.\nSection \"InputClass\"\n        Identifier \"system-keyboard\"\n"
                         "        MatchIsKeyboard \"on\"\n        Option \"XkbLayout\" \"us\"\n"
                         "        Option \"XkbVariant\" \"\"\nEndSection\n")

    def test_locale_and_hosts(self):
        keys = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in keys))
        self.assertEqual(self.out("hosts_text a100"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  a100\n")

    def test_nvidia(self):
        def dev(name, vendor, cls):
            d = self.t / "pci" / name
            d.mkdir(parents=True)
            (d / "vendor").write_text(vendor + "\n")
            (d / "class").write_text(cls + "\n")
        dev("0000:00:02.0", "0x8086", "0x030000")
        dev("0000:01:00.1", "0x10de", "0x040300")   # an NVIDIA audio function
        self.assertEqual(self.out(f"nvidia_gpu {self.t}/pci"), "")
        dev("0000:01:00.0", "0x10de", "0x030000")
        self.assertEqual(self.out(f"nvidia_gpu {self.t}/pci"), "1\n")

    def test_efi_partno(self):
        self.assertEqual(self.out("efi_partno \"(hd0,gpt1)\"$'\\n'"), "1\n")
        self.assertEqual(self.out("efi_partno \"(hd2,gpt12)\"$'\\n'"), "12\n")
        rc, out, _ = self.sh("efi_partno '(hd0)'")
        self.assertNotEqual(rc, 0)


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
            self.assertNotIn(p.decode("latin-1"), out.replace("nobara-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), s.name)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: nobara-bootstrap-qemu.sh [--fs ext4|btrfs] [--swap suspend|file] TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("backshot1/nobara", QTEXT)
        self.assertIn("backshot1/keys", QTEXT)
        self.assertIn("nobara-bootstrap.sh ${BOOTSTRAP_ARGS}$SERIAL", QTEXT)
        self.assertIn("BKO-NOBARA-INSTALL-OK", QTEXT)
        self.assertTrue(TEXT.rstrip().endswith("echo BKO-NOBARA-INSTALL-OK"))
        # The plan line the rehearsal reads.
        self.assertIn('echo "plan: root=$ROOT_B home=$HOME_B reserve=$RESERVE_B swap=$SWAP_B (', TEXT)
        self.assertIn("s/^plan: root=", QTEXT)

    def test_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}$", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"PORT=\$\{{\d:-{port}\}}", other.name)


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
        self.assertTrue((TESTVM / "omarchy" / "type-luks-passphrase.py").is_file())

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)

    def test_four_boots(self):
        for want in ("vm rescue rescue", "vm nobara drive", "vm nobara-drive drive", "vm nobara-nodrive\n",
                     "adopt nobara\n", "bs1-verify --unlock", "UNLOCK=drive", "UNLOCK=attended",
                     "no_leak /etc /root /var/log /boot", "EFI.fedora.shimx64.efi"):
            self.assertIn(want, QTEXT)
        drive = QTEXT[QTEXT.index("vm nobara-drive drive"):QTEXT.index("vm nobara-nodrive")]
        self.assertNotIn("typer ", drive)
        # The first boot's typing waits out GRUB's 5 s menu (and fbx64, which
        # in this TPM-less guest starts the new entry without a reset);
        # the nodrive boot's waits out keyfile-timeout's 30 s.
        first = re.search(r"^    typer nobara ((?:\d+ ?)+)$", QTEXT, re.M)
        nodrive = re.search(r"^    typer nobara-nodrive ((?:\d+ ?)+)$", QTEXT, re.M)
        self.assertGreaterEqual(min(int(d) for d in first.group(1).split()), 45)
        self.assertGreaterEqual(min(int(d) for d in nodrive.group(1).split()), 60)

    def rehearsal(self, body):
        r = subprocess.run([BASH, "-c", "BIG=mybig512\n" + function("want_record", QTEXT)
                            + function("want_crypttab_re", QTEXT) + body], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_record_fields(self):
        self.assertEqual(self.rehearsal(f"want_record {UUID}"),
                         f"family=S generator=dracut volumes={MAP}:{UUID}:S label=mybig512 "
                         "path=/backshot1/keys/disk-passphrase fstype=xfs\n")

    def test_crypttab_re(self):
        rx = self.rehearsal(f"want_crypttab_re {UUID}")
        line = f"{MAP}\tUUID={UUID}\t/backshot1/keys/disk-passphrase:LABEL=mybig512\tluks,discard,x-initrd.attach,keyfile-timeout=30s"
        self.assertRegex(line, rx)


# The rehearsal's layout block (BOOTSTRAP_ARGS, the btrfs words) and the
# block after the rescue boot that reads the plan and picks the LUKS
# partition (PLAN, LUKS_PART), as the script has them.
Q_LAYOUT = re.search(r"^BOOTSTRAP_ARGS=\n.*?^fi\n", QTEXT, re.M | re.S).group(0)
Q_PLAN = re.search(r"^PLAN=\$\(sed .*?^fi\n", QTEXT, re.M | re.S).group(0)
Q_FUNCS = ["btrfs_plan", "btrfs_crypttab_line", "btrfs_fstab_ok", "btrfs_grub_ok", "has_words",
           "layout_ext4", "layout_btrfs", "adopt_ext4", "adopt_btrfs", "booted"]
# nobara-bootstrap.sh's btrfs plan: from "SWAP_B=0" to its plan line.
B_PLAN = re.search(r"^    SWAP_B=0\n.*?^    echo \"plan: btrfs [^\n]*\n", TEXT, re.M | re.S).group(0)
# The rehearsal's 8 GiB guest's MemTotal (about 7.7 GiB: the swap
# suggestion's 8 GiB ramp step).
QEMU_RAM = 8_123_456_512


class RehearsalLayout(Base):
    """nobara-bootstrap-qemu.sh's --fs/--swap: parsed and refused as
    nobara-bootstrap.sh does, passed through to it (ext4's command line
    unchanged), in guest mode too; and its layout-aware checks: which ones
    each layout runs, and the btrfs ones judged on nobara-bootstrap.sh's own
    fstab, crypttab, GRUB defaults and plan line.  No QEMU: the script stops
    at its missing TEST_IMG, the checks run with `on` and `check` faked."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="nob-qlayout-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def run_qemu(self, *args, env=None):
        e = {k: v for k, v in os.environ.items() if not k.startswith("NOBARA_")}
        r = subprocess.run([BASH, str(QEMU), *args], capture_output=True, text=True, timeout=30, env={**e, **(env or {})})
        return r.returncode, r.stderr

    def test_arguments(self):
        img, iso = "/nonexistent/bko-test/test.img", "/nonexistent/bko-test/Nobara.iso"
        for i, opts in enumerate(([], ["--fs", "ext4"], ["--fs", "btrfs"], ["--fs", "btrfs", "--swap", "file"],
                                  ["--swap", "suspend", "--fs", "btrfs"], ["--fs", "ext4", "--swap", "suspend"])):
            w = self.t / f"ok{i}"
            rc, err = self.run_qemu(*opts, img, iso, str(w))
            # Accepted: as far as the missing TEST_IMG.
            self.assertEqual((rc, err), (1, f"nobara-bootstrap-qemu: no {img} or {iso}\n"), opts)
        for i, (opts, want) in enumerate(((["--fs", "xfs"], '--fs takes ext4 or btrfs, not "xfs"'),
                                          (["--fs", "btrfs", "--swap", "small"], '--swap takes suspend or file, not "small"'),
                                          (["--swap", "file"], "--swap file is for --fs btrfs"),
                                          (["--fs", "ext4", "--swap", "file"], "--swap file is for --fs btrfs"),
                                          (["--fs=btrfs"], "usage: nobara-bootstrap-qemu.sh [--fs ext4|btrfs]"),
                                          (["--zap", "x"], "usage: nobara-bootstrap-qemu.sh [--fs ext4|btrfs]"))):
            w = self.t / f"bad{i}"
            rc, err = self.run_qemu(*opts, img, iso, str(w))
            self.assertEqual(rc, 2, (opts, err))
            self.assertIn(want, err)
            self.assertFalse(w.exists(), opts)
        rc, err = self.run_qemu("--fs")
        self.assertEqual(rc, 2)
        self.assertIn("usage: nobara-bootstrap-qemu.sh [--fs ext4|btrfs]", err)
        rc, err = self.run_qemu("--fs", "btrfs", img)
        self.assertNotEqual(rc, 0)
        self.assertIn("usage: nobara-bootstrap-qemu.sh [--fs ext4|btrfs]", err)

    def test_guest_mode_takes_the_options(self):
        (self.t / "setup.sh").write_text("true\n")
        img, iso = "/nonexistent/bko-test/test.img", "/nonexistent/bko-test/Nobara.iso"
        env = {"NOBARA_GUEST": "nobara44", "NOBARA_GUEST_SETUP": str(self.t / "setup.sh")}
        rc, err = self.run_qemu("--fs", "btrfs", "--swap", "file", img, iso, str(self.t / "g"), env=env)
        self.assertEqual((rc, err), (1, f"nobara-bootstrap-qemu: no {img} or {iso}\n"))
        rc, err = self.run_qemu("--fs", "btrfs", img, iso, str(self.t / "g2"), env={"NOBARA_GUEST": "nobara44"})
        self.assertEqual(rc, 2)
        self.assertIn("NOBARA_GUEST needs NOBARA_GUEST_SETUP", err)

    def words(self, fs, swap):
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nFS={fs} SWAP={swap}\n{Q_LAYOUT}"
                            'printf "[%s]|%s|%s|%s|%s\\n" "$BOOTSTRAP_ARGS" "${SUBVOLS:-}" "${BTRFS_OPTS:-}" '
                            '"${BTRFS_SWAP_OPTS:-}" "${SWAPFILE_B:-}"'], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.rstrip("\n").split("|")

    def test_passed_through_and_ext4_unchanged(self):
        self.assertEqual(self.words("ext4", "suspend"), ["[]", "", "", "", ""])
        sf = str(int(pinned("SWAPFILE_MIB")) * MIB)
        self.assertEqual(self.words("btrfs", "suspend"), ["[--fs btrfs --swap suspend ]", "@ @home", pinned("BTRFS_OPTS"),
                                                          pinned("BTRFS_SWAP_OPTS"), sf])
        self.assertEqual(self.words("btrfs", "file"), ["[--fs btrfs --swap file ]", "@ @home @swap", pinned("BTRFS_OPTS"),
                                                       pinned("BTRFS_SWAP_OPTS"), sf])
        # The bootstrap's command line: for ext4 exactly the one before --fs.
        cmd = re.search(r'^ON_TIMEOUT=7200 on backotter ("sudo -n bash -c .*?") >"\$W/bootstrap.log" 2>&1$', QTEXT, re.M).group(1)
        before = "\"sudo -n bash -c 'cd / && bash $P/nobara-bootstrap.sh $SERIAL $P/$(basename \"$ISO\") $KD $HOST'\""

        def expand(fs, swap, text):
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nFS={fs} SWAP={swap}\n{Q_LAYOUT}"
                                f"P=/mnt/bs1-backup/backshot1/nobara SERIAL=BKONOBTEST ISO=/x/{pinned('ISO_NAME')} "
                                f"KD=/mnt/bs1-backup/backshot1/keys HOST=nobtest\nprintf '%s\\n' {text}"],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout
        self.assertEqual(expand("ext4", "suspend", cmd), expand("ext4", "suspend", before))
        self.assertEqual(expand("btrfs", "file", cmd),
                         "sudo -n bash -c 'cd / && bash /mnt/bs1-backup/backshot1/nobara/nobara-bootstrap.sh --fs btrfs --swap file "
                         f"BKONOBTEST /mnt/bs1-backup/backshot1/nobara/{pinned('ISO_NAME')} /mnt/bs1-backup/backshot1/keys nobtest'\n")
        # The main flow picks the layout's checks by --fs.
        self.assertIn('\n        "layout_$FS"\n', QTEXT)
        self.assertIn('\n    "adopt_$FS"\n', QTEXT)

    def plan_line(self, sectors, ram, swap):
        """nobara-bootstrap.sh's own btrfs plan line for SECTORS and RAM."""
        return self.out(f"DISK=/dev/nvme0n1; part() {{ echo \"${{DISK}}p$1\"; }}\nSWAPFILE_MIB={pinned('SWAPFILE_MIB')}\n"
                        f"sectors={sectors} ram={ram} SWAP={swap} SWAPP=''\nSWAP_SUGGESTED=$(swap_suggestion $ram)\n" + B_PLAN)

    def qbash(self, body, fs="btrfs", swap="suspend", stdin=None):
        script = (f"set -euo pipefail\nFS={fs} SWAP={swap} W={self.t} TDEV=nvme0n1 PS=p BIG=mybig512 B=/mnt/bs1-backup\n"
                  + Q_LAYOUT + "".join(function(f, QTEXT) for f in Q_FUNCS) + body)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60, input=stdin)
        return r.returncode, r.stdout, r.stderr

    def test_btrfs_plan_against_the_bootstrap(self):
        """The rehearsal's reading of the plan line gives the partitions
        nobara-bootstrap.sh's table makes (layout_btrfs_sfdisk)."""
        for swap in ("suspend", "file"):
            line = self.plan_line(QEMU_SECTORS, QEMU_RAM, swap)
            (self.t / "bootstrap.log").write_text("copy took 1 s\n" + line + "BKO-NOBARA-INSTALL-OK\n")
            rc, out, err = self.qbash('btrfs_plan "$W/bootstrap.log"', swap=swap)
            self.assertEqual(rc, 0, err)
            sw = swap_py(QEMU_RAM) if swap == "suspend" else 0
            table = [tuple(int(x) for x in re.findall(r"(?:start|size)=(\d+)", t))
                     for t in self.out(f"layout_btrfs_sfdisk {QEMU_SECTORS} {sw}").splitlines()[1:]]
            want = f"p3 {table[2][1] * 512}" + (f" p4 {table[3][1] * 512}" if swap == "suspend" else "")
            self.assertEqual(out, want + "\n", line)
            self.assertEqual(len(table), 4 if swap == "suspend" else 3)
        # No room: "swap none".
        line = self.plan_line(40 * GIB // 512, QEMU_RAM, "suspend")
        self.assertIn("swap none (", line)
        (self.t / "bootstrap.log").write_text(line)
        rc, out, _ = self.qbash('btrfs_plan "$W/bootstrap.log"')
        self.assertRegex(out, r"^p3 \d+\n$")
        # ext4's plan line gives nothing.
        (self.t / "bootstrap.log").write_text("plan: root=1 home=2 reserve=3 swap=4 (MemTotal 5 B)\n")
        rc, out, _ = self.qbash('btrfs_plan "$W/bootstrap.log"')
        self.assertEqual((rc, out), (0, ""))

    def fstab(self, swap_uuid, swapfile, ssd):
        return self.out(f"fstab_btrfs_text ABCD-1234 b1b1b1b1-0000-4000-8000-000000000001 {MAP} '{swap_uuid}' {swapfile} {ssd}")

    def judge(self, fn, text, *args, swap="suspend"):
        f = self.t / "file"
        f.write_text(text)
        rc, out, err = self.qbash(f'{fn} "$W/file" ' + " ".join(f"'{a}'" for a in args), swap=swap)
        return rc

    def test_fstab_judged_on_the_bootstraps(self):
        s4 = SWAP_UUID
        for ssd, rot in (("yes", "0"), ("no", "1")):
            self.assertEqual(self.judge("btrfs_fstab_ok", self.fstab(s4, "no", ssd), UUID, s4, rot), 0, ssd)
            self.assertEqual(self.judge("btrfs_fstab_ok", self.fstab("", "yes", ssd), UUID, "", rot, swap="file"), 0, ssd)
            # /tmp's line disagreeing with the disk's rotational.
            other = "1" if rot == "0" else "0"
            self.assertEqual(self.judge("btrfs_fstab_ok", self.fstab(s4, "no", ssd), UUID, s4, other), 1, ssd)
        good = self.fstab(s4, "no", "yes")
        self.assertEqual(self.judge("btrfs_fstab_ok", good, UUID, s4, "0", swap="file"), 1)
        self.assertEqual(self.judge("btrfs_fstab_ok", self.fstab("", "yes", "yes"), UUID, "", "0"), 1)
        self.assertEqual(self.judge("btrfs_fstab_ok", good, UUID, "0" * 8 + SWAP_UUID[8:], "0"), 1)
        self.assertEqual(self.judge("btrfs_fstab_ok", good.replace(MAP, "luks-" + "f" * 8 + UUID[8:]), UUID, s4, "0"), 1)
        self.assertEqual(self.judge("btrfs_fstab_ok", good + good.splitlines()[-1] + "\n", UUID, s4, "0"), 1)
        self.assertEqual(self.judge("btrfs_fstab_ok", good + "/dev/sdz1 /mnt ext4 defaults 0 2\n", UUID, s4, "0"), 1)
        self.assertEqual(self.judge("btrfs_fstab_ok", good.replace("compress=zstd:1,", ""), UUID, s4, "0"), 1)
        ext4 = self.out(f"fstab_text ABCD-1234 b1 r1 h1 {s4} yes")
        self.assertEqual(self.judge("btrfs_fstab_ok", ext4, UUID, s4, "0"), 1)

    def test_crypttab_and_grub_judged_on_the_bootstraps(self):
        rc, out, err = self.qbash(f"btrfs_crypttab_line {UUID}")
        self.assertEqual(out, self.out(f"crypttab_text {MAP} {UUID}").splitlines()[-1])
        self.assertNotEqual(out, NOBARA_TAB.rstrip("\n"))   # nobaralvm's rewrite is ext4's only
        p = f'"$(btrfs_kernel_params {UUID})"'
        grub4 = self.out(f"grub_default_text {p} {SWAP_UUID} yes Nobara")
        grubf = self.out(f"grub_default_text {p} '' yes Nobara")
        self.assertEqual(self.judge("btrfs_grub_ok", grub4, UUID, SWAP_UUID), 0)
        self.assertEqual(self.judge("btrfs_grub_ok", grubf, UUID, ""), 0)
        self.assertEqual(self.judge("btrfs_grub_ok", grub4, UUID, ""), 1)
        self.assertEqual(self.judge("btrfs_grub_ok", grubf, UUID, SWAP_UUID), 1)
        self.assertEqual(self.judge("btrfs_grub_ok", grub4 + "GRUB_ENABLE_CRYPTODISK=y\n", UUID, SWAP_UUID), 1)
        lvm = self.out(f'grub_default_text "$(kernel_params {VG} {UUID})" {SWAP_UUID} yes Nobara')
        self.assertEqual(self.judge("btrfs_grub_ok", lvm, UUID, SWAP_UUID), 1)
        (self.t / "cmdline").write_text(f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz root=UUID={BTRFS} ro rootflags=subvol=@ quiet\n")
        rc, out, _ = self.qbash(f'has_words "$W/cmdline" root=UUID={BTRFS} rootflags=subvol=@')
        self.assertEqual(rc, 0, out)
        rc, out, _ = self.qbash(f'has_words "$W/cmdline" root=UUID={BTRFS} rd.luks.uuid={UUID}')
        self.assertEqual((rc, out), (1, f"        no rd.luks.uuid={UUID}\n"))

    # The faked ssh: the installed system's answers, from files nobara-bootstrap.sh's own functions wrote.
    FAKES = r'''
check() {
    if [[ $2 == on ]]; then printf 'REMOTE %s\n' "$1"; printf '%s\n' "${@:4}" >>"$W/remote.txt"
    elif "${@:2}" >/dev/null 2>&1; then printf 'ok %s\n' "$1"; else printf 'FAIL %s\n' "$1"; fi
}
on() {
    shift
    case $1 in
    "cryptsetup luksUUID "*) echo "$FX_U" ;;
    "blkid -s UUID -o value /dev/mapper/"*) echo "$FX_B" ;;
    "blkid -s UUID -o value /dev/nvme0n1p4") echo "$FX_S4" ;;
    "cat /sys/block/nvme0n1/queue/rotational") echo 0 ;;
    "for n in 1 2 3 4;"*) cat "$W/fx-parts" ;;
    "cat /etc/fstab") cat "$W/fx-fstab" ;;
    "cat /etc/crypttab") cat "$W/fx-crypttab" ;;
    "cat /etc/default/grub") cat "$W/fx-grub" ;;
    "cat /proc/cmdline") cat "$W/fx-cmdline" ;;
    *) return 0 ;;
    esac
}
fails=()
'''

    def installed(self, swap):
        """The installed btrfs system's answers, as nobara-bootstrap.sh
        writes its files, for the rehearsal's disk."""
        sw = swap_py(QEMU_RAM) if swap == "suspend" else 0
        s4 = SWAP_UUID if swap == "suspend" else ""
        (self.t / "bootstrap.log").write_text(self.plan_line(QEMU_SECTORS, QEMU_RAM, swap))
        parts = [tuple(int(x) for x in re.findall(r"(?:start|size)=(\d+)", t))
                 for t in self.out(f"layout_btrfs_sfdisk {QEMU_SECTORS} {sw}").splitlines()[1:]]
        (self.t / "fx-parts").write_text("".join(f"p{i} {a} {b}\n" for i, (a, b) in enumerate(parts, 1)))
        (self.t / "fx-fstab").write_text(self.fstab(s4, "yes" if swap == "file" else "no", "yes"))
        (self.t / "fx-crypttab").write_text(self.out(f"crypttab_text {MAP} {UUID}"))
        (self.t / "fx-grub").write_text(self.out(f'grub_default_text "$(btrfs_kernel_params {UUID})" "{s4}" yes Nobara'))
        cmd = self.out(f'grub_default_text "$(btrfs_kernel_params {UUID})" "{s4}" yes Nobara').split("LINUX_DEFAULT='")[1].split("'")[0]
        (self.t / "fx-cmdline").write_text(f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz-7.3.7 root=UUID={BTRFS} ro rootflags=subvol=@ {cmd}\n")
        return f"FX_U={UUID} FX_B={BTRFS} FX_S4={s4}\n"

    def layout_run(self, fs, swap, what):
        fx = self.installed(swap) if fs == "btrfs" else (
            (self.t / "bootstrap.log").write_text("plan: root=1 home=2 reserve=3 swap=4 (MemTotal 5 B)\n") and "")
        (self.t / "remote.txt").write_text("")
        rc, out, err = self.qbash(self.FAKES + fx + Q_PLAN + what, fs=fs, swap=swap)
        self.assertEqual(rc, 0, err)
        return out.splitlines(), (self.t / "remote.txt").read_text()

    def test_btrfs_layout_checks_pass_on_the_bootstraps_files(self):
        for swap in ("suspend", "file"):
            out, remote = self.layout_run("btrfs", swap, '"layout_$FS"')
            self.assertEqual([line for line in out if line.startswith("FAIL")], [], swap)
            local = [line for line in out if line.startswith("ok ")]
            self.assertEqual(len(local), 5, out)    # sizes, fstab, crypttab, GRUB, /proc/cmdline
            names = "\n".join(out)
            self.assertIn("the partitions have the plan's sizes (p1 4096 1228800 p2 1232896 4194304 p3 5427200 ", names)
            self.assertNotRegex(names, r"VG nobara_|Nobara LVM|volumes have|ext4 nobara_root|90-nobara-lvm.conf;")
            self.assertIn("REMOTE no LVM: no PV, no LV (no nobara_reserve), no 90-nobara-lvm.conf", out)
            self.assertIn("compress=zstd:1; the top level's subvolumes: " + ("@ @home @swap" if swap == "file" else "@ @home"), names)
            self.assertIn('storage.json {"fs": "btrfs"}', names)
            self.assertIn("awk '$2 == \"root\" { print $1 }'", remote)
            self.assertNotIn("Nobara LVM", remote)
            if swap == "file":
                self.assertIn("REMOTE the swap in use: /swap/swapfile (536870912 B, mode 600, chattr C) on /swap, /@swap of the same btrfs", out)
                self.assertIn("and no p4 (a swap file)", names)
                self.assertNotIn("resume=", names)
            else:
                self.assertIn("REMOTE the swap in use: p4, labelled swap", out)
                self.assertIn("p4 (no GPT name, type 0657fd6d, swap labelled swap)", names)
                self.assertIn("ok /proc/cmdline: root=UUID=<btrfs> rootflags=subvol=@ rd.luks.uuid=<UUID> resume=UUID=<p4>", out)
                self.assertRegex(names, r"p3 5427200 \d+ p4 \d+ \d+\)")

    def test_ext4_layout_checks_are_the_lvm_ones(self):
        out, remote = self.layout_run("ext4", "suspend", '"layout_$FS"')
        names = "\n".join(out)
        for want in ('"Nobara LVM (system, home, rollback)"', "the VG nobara_<12 hex>", "the volumes have the plan's sizes "
                     "(root 1 home 2 nobara_reserve 3 swap 4)", "ext4 nobara_root and nobara_home", "90-nobara-lvm.conf",
                     "rd.luks words and resume=", "no calamares; offline.json and storage.json; /etc/nobara/newinstall"):
            self.assertIn(want, names)
        self.assertIn("awk '/Nobara LVM/ { print $1 }'", remote)
        self.assertIn('grep -q "\\"fs\\": \\"ext4\\"" /etc/nobara-updater/storage.json', remote)
        self.assertNotIn("subvol", remote)

    def test_adopt_and_later_boots_by_layout(self):
        for fs in ("ext4", "btrfs"):
            out, remote = self.layout_run(fs, "file" if fs == "btrfs" else "suspend",
                                          f'uuid={UUID}\n"adopt_$FS"\nbooted nobara-drive\n')
            names = "\n".join(out)
            if fs == "btrfs":
                self.assertIn("REMOTE the installer's crypttab kept for --luks-off (the fstab module's padded line)", out)
                self.assertIn(f"grep -qxF '{crypttab_py(MAP, 'UUID=' + UUID, 'none', 'luks,discard,x-initrd.attach')}'", remote)
                self.assertIn("REMOTE root=UUID= and rootflags=subvol=@ kept on /etc/kernel/cmdline and the running kernel's entry", out)
                self.assertIn("no etc/cmdline.d file of the initramfs has rd.luks.options", names)
                self.assertNotIn("/etc/dracut.conf.d/90-nobara-lvm.conf'", remote)
                self.assertIn(f"REMOTE / is /@ of the btrfs on /dev/mapper/{MAP} (crypt)", out)
                self.assertNotIn("/ is LVM", names)
            else:
                self.assertIn("REMOTE the installer's crypttab kept for --luks-off", out)
                self.assertIn(f"grep -qxF '{MAP} UUID={UUID} none luks,discard,x-initrd.attach'", remote)
                self.assertIn("every BLS entry and 90-nobara-lvm.conf; rd.luks.uuid kept", names)
                self.assertIn("the initramfs's etc/cmdline.d/01-default.conf has rd.luks.uuid=<UUID> and no rd.luks.options", names)
                self.assertIn(f"REMOTE / is LVM on /dev/mapper/{MAP}", out)
                self.assertNotIn("subvol", names)
            for both in ("REMOTE the installer's GRUB defaults kept for --luks-off", "the remade initramfs has that crypttab"):
                self.assertIn(both, names)

    def test_family_s_record_is_the_same_for_btrfs(self):
        # want_record has no layout in it: bs1-luks makes both family S (dracut).
        self.assertNotIn("$FS", function("want_record", QTEXT))
        self.assertNotIn("$FS", function("want_crypttab_re", QTEXT))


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
KEYSPEC = "/backshot1/keys/disk-passphrase:LABEL=mybig512"
# The installed system's crypttab line (nobaralvm's rewrite) and /proc/cmdline
# (grub2-mkconfig copies GRUB_CMDLINE_LINUX_DEFAULT into the BLS entries).
NOBARA_TAB = f"{MAP} UUID={UUID} none luks,discard,x-initrd.attach\n"
NOBARA_CMDLINE = (f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz-7.3.7-201.nobara.fc44.x86_64 root=/dev/mapper/{VG}-root ro "
                  f"quiet rhgb rd.lvm.lv={VG}/root rd.lvm.lv={VG}/swap rd.luks.uuid={UUID} "
                  f"rd.luks.options={UUID}=discard,x-initrd.attach splash resume=UUID=11111111-2222-3333-4444-555555555555")


def bootstrap_out(body):
    """BODY's output, run with nobara-bootstrap.sh's own functions."""
    r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + CONSTANTS + "PY=(python3)\n"
                        + "".join(function(f) for f in FUNCTIONS) + body], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stderr
    return r.stdout


def rehearsal_out(body):
    """BODY's output, run with the rehearsal's want_record and want_crypttab_re."""
    r = subprocess.run([BASH, "-c", "BIG=mybig512\n" + function("want_record", QTEXT)
                        + function("want_crypttab_re", QTEXT) + body], capture_output=True, text=True, timeout=30)
    assert r.returncode == 0, r.stderr
    return r.stdout


SWAP_UUID = "11111111-2222-3333-4444-555555555555"

if BASH4:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import test_bs1_luks as luks  # noqa: E402  (GrubBlsFakes: a fake dracut + GRUB-BLS root)
    FakesBase = luks.GrubBlsFakes
else:
    FakesBase = unittest.TestCase


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class FamilyS(FakesBase):
    """bs1-luks on what Nobara's installer writes: crypttab, GRUB's defaults
    (grub_default_text), 90-nobara-lvm.conf (dracut_lvm_conf), the BLS
    entries and /etc/kernel/cmdline that grub2-mkconfig and kernel-install
    make from them; dracut with systemd."""

    def setUp(self):
        super().setUp()
        self.vols = [f"/dev/nvme0n1p3 {UUID} {MAP}"]
        grub = bootstrap_out(f'grub_default_text "$(kernel_params {VG} {UUID})" {SWAP_UUID} yes Nobara')
        dconf = bootstrap_out(f"dracut_lvm_conf {VG} {UUID}")
        self.options = NOBARA_CMDLINE.split(" ", 1)[1]
        self.write(CRYPTTAB_HEADER + "\n" + NOBARA_TAB, grub, self.options + "\n", self.options, dconf, luks.gb_grubenv(""))
        self.over = re.search(r"over='([^']*)'", (BS1 / "bs1-luks").read_text()).group(1)

    def overrides(self, text):
        r = subprocess.run([BASH4, "-c", f"over='{self.over}'; [[ $1 =~ $over ]]", "x", text])
        return r.returncode == 0

    def test_command_line_overrides_crypttab(self):
        """rd.luks.options=UUID=... on GRUB's BLS command line replaces
        crypttab's options for that volume (systemd-cryptsetup-generator).
        bs1-adopt takes it out of every file that gives the next boot's
        command line, and Nobara is family S, with the record and crypttab
        line the rehearsal wants."""
        self.assertTrue(self.overrides(NOBARA_CMDLINE))
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): {MAP}:{UUID}:S", out)
        for f in (self.grub, self.kcmd, self.entry, self.rescue, self.dconf):
            self.assertFalse(self.overrides(f.read_text()), f)
            self.assertIn(f"rd.luks.uuid={UUID}", f.read_text(), f)
        self.assertIn(f"GRUB_CMDLINE_LINUX_DEFAULT='quiet rhgb rd.lvm.lv={VG}/root rd.lvm.lv={VG}/swap rd.luks.uuid={UUID} splash "
                      f"resume=UUID={SWAP_UUID}'\n", self.grub.read_text())
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        rec = subprocess.run([BASH4, "-c", f'. "$1"; {fields}', "x", str(self.t / "etc/backshot1/luks-unlock")],
                             capture_output=True, text=True)
        self.assertEqual(rec.stdout, rehearsal_out(f"want_record {UUID}"))
        line = [x for x in self.tab.read_text().splitlines() if x.startswith(MAP)]
        self.assertEqual(len(line), 1)
        self.assertRegex(line[0], rehearsal_out(f"want_crypttab_re {UUID}"))
        self.assertNotIn("rd.luks.options", self.image()["etc/cmdline.d/01-default.conf"])

    def test_rerun_and_luks_off(self):
        before = self.files()
        self.adopt()
        adopted = self.files()
        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertEqual(self.files(), adopted)
        self.adopt("luks_off")
        self.assertEqual(self.files(), before)
        self.assertFalse((self.t / "etc/backshot1").exists())
        self.assertEqual(len(self.dracut_calls()), 2)

    @unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
    def test_tab_line_and_edit(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        tab = d / "crypttab"
        tab.write_text(CRYPTTAB_HEADER + "\n" + NOBARA_TAB)
        r = subprocess.run([BASH4, "-c", f'. "{BS1}/bs1-luks"; lk_tab_line "$1" {MAP} /dev/nvme0n1p3 {UUID}', "x", str(tab)],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "none luks,discard,x-initrd.attach\n"), r.stderr)
        script = f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; lk_tab_edit "$1" "$2"'
        r = subprocess.run([BASH4, "-c", script, "x", str(tab), f"{MAP}|S|{UUID}|1|0"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"{MAP}\tUUID={UUID}\t{KEYSPEC}\tluks,discard,x-initrd.attach,keyfile-timeout=30s\n", r.stdout)


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class FamilySBtrfs(FakesBase):
    """bs1-luks on what the btrfs choice writes: the fstab module's padded
    crypttab line, GRUB's defaults with btrfs_kernel_params, the BLS options
    grub2-mkconfig's 10_linux makes (root=UUID=, rootflags=subvol=@),
    calamares-luks.conf and no 90-nobara-lvm.conf."""

    def setUp(self):
        super().setUp()
        self.vols = [f"/dev/nvme0n1p3 {UUID} {MAP}"]
        grub = bootstrap_out(f'grub_default_text "$(btrfs_kernel_params {UUID})" {SWAP_UUID} yes Nobara')
        tab = bootstrap_out(f"crypttab_text {MAP} {UUID}")
        self.options = (f"root=UUID={BTRFS} ro rootflags=subvol=@ quiet rhgb rd.luks.uuid={UUID} "
                        f"rd.luks.options={UUID}=discard,x-initrd.attach splash resume=UUID={SWAP_UUID}")
        self.write(tab, grub, self.options + "\n", self.options, "", luks.gb_grubenv(""))
        self.dconf.unlink()
        self.dconf = self.t / "etc/dracut.conf.d/calamares-luks.conf"
        self.dconf.write_text(bootstrap_out("dracut_luks_conf"))

    def test_family_s(self):
        out = self.adopt()
        self.assertIn(f"family S (initramfs: dracut): {MAP}:{UUID}:S", out)
        for f in (self.grub, self.kcmd, self.entry, self.rescue):
            text = f.read_text()
            self.assertNotIn("rd.luks.options", text, f)
            self.assertIn(f"rd.luks.uuid={UUID}", text, f)
            self.assertIn(f"resume=UUID={SWAP_UUID}", text, f)
        for f in (self.kcmd, self.entry, self.rescue):
            self.assertIn(f"root=UUID={BTRFS} ro rootflags=subvol=@ ", f.read_text(), f)
        self.assertEqual(self.dconf.read_text(), CALAMARES_LUKS)
        line = [x for x in self.tab.read_text().splitlines() if x.startswith(MAP)]
        self.assertEqual(len(line), 1)
        self.assertRegex(line[0], rehearsal_out(f"want_crypttab_re {UUID}"))
        self.assertNotIn("rd.luks.options", self.image().get("etc/cmdline.d/01-default.conf", ""))

    def test_rerun_and_luks_off(self):
        before = self.files()
        self.adopt()
        adopted = self.files()
        self.assertIn("unchanged; the initramfs isn't remade", self.adopt())
        self.assertEqual(self.files(), adopted)
        self.adopt("luks_off")
        # The padded crypttab line comes back byte for byte.
        self.assertEqual(self.files(), before)

    def test_tab_line(self):
        r = subprocess.run([BASH4, "-c", f'. "{BS1}/bs1-luks"; lk_tab_line "$1" {MAP} /dev/nvme0n1p3 {UUID}', "x", str(self.tab)],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "none luks,discard,x-initrd.attach\n"), r.stderr)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Guest(unittest.TestCase):
    """The nobara44 farm guest: make-nobara.sh around the rehearsal's
    NOBARA_GUEST mode, which a rehearsal never enters (its QEMU line, its
    checks and its boots stay as they were); the guest's own hardware (the
    128 GiB disk on virtio, OVMF without Secure Boot), its partitions'
    names (vda1, not nvme0n1p1), its stop before BackShot1's adopt, the
    first boot's setup script (the serial console after the installer's
    words in GRUB's defaults, /etc/kernel/cmdline and every BLS entry), the
    prompt console-boot.py must see.  nobara-bootstrap.sh itself has no
    guest case."""

    MAKE = TESTVM / "make-nobara.sh"
    HEAD = re.compile(r"^SERIAL=BKONOBTEST.*?^fi\n", re.M | re.S)
    KARGS = "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="nob-guest-"))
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
        env = {"NOBARA_GUEST": guest, "NOBARA_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        r = self.bash(f"""W={self.t} OVMF=/o PORT=3014 INTERNAL=/i.qcow2
{self.HEAD.search(QTEXT).group(0)}BIG=mybig512
{function('vm', QTEXT)}vm rescue {what}
wait
echo "$HOST $TDEV [$PS] $SIZE"
""", env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip(), self.log.read_text().splitlines()

    @staticmethod
    def opts(argv, flag):
        return [b for a, b in zip(argv, argv[1:]) if a == flag]

    def test_rehearsal_unchanged(self):
        names, argv = self.qemu_argv("")
        self.assertEqual(names, "nobtest nvme0n1 [p] 128G")
        self.assertIn("nvme,drive=internal,serial=BKONOBTEST", self.opts(argv, "-device"))
        self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
        self.assertIn("driver=cfi.pflash01,property=secure,value=on", self.opts(argv, "-global"))
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", self.opts(argv, "-drive"))
        # No bootindex on the NVMe disk in any boot (the Secure Boot build
        # has no shell to come before it).
        for what in ("", "drive"):
            _, argv = self.qemu_argv("", what)
            self.assertIn("nvme,drive=internal,serial=BKONOBTEST", self.opts(argv, "-device"))

    def test_guest_disk_boots_first_past_the_rescue_boot(self):
        """OVMF_CODE_4M.fd's NVRAM after the rescue boot (make-nobara's
        first run, bootstrap.log): UiApp, the stick, "EFI Internal Shell",
        no entry for the disk (the installer's efibootmgr call fails); with
        no bootindex the firmware started the shell and the guest never
        answered.  The disk gets one, past the rescue boot (where the stick
        has bootindex 1)."""
        _, argv = self.qemu_argv("nobara44")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKONOBTEST", dev)
        self.assertEqual([d for d in dev if "bootindex" in d], ["usb-storage,bus=usb.0,drive=stick,bootindex=1"])
        _, argv = self.qemu_argv("nobara44", "")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKONOBTEST,bootindex=1", dev)
        self.assertEqual([d for d in dev if "bootindex" in d], ["virtio-blk-pci,drive=internal,serial=BKONOBTEST,bootindex=1"])

    def test_firmware_boots_on_a_failed_boot(self):
        (self.t / "console-nobara.log").write_bytes(
            b"\x1b[2J\x1b[01;01HBdsDxe: failed to load Boot0001 \"UEFI QEMU QEMU USB HARDDRIVE 1\" from PciRoot(0x0)/USB(0x0,0x0): Not Found\r\n"
            b"BdsDxe: loading Boot0002 \"EFI Internal Shell\" from Fv(7cb8)/FvFile(7c04)\r\n"
            b"BdsDxe: starting Boot0002 \"EFI Internal Shell\" from Fv(7cb8)/FvFile(7c04)\r\n\x1b[0mShell> \r\n")
        r = self.bash(f"W={self.t}\n{function('firmware_boots', QTEXT)}firmware_boots nobara; firmware_boots none\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), [
            "        the firmware's boot options (console-nobara.log):",
            '          BdsDxe: failed to load Boot0001 "UEFI QEMU QEMU USB HARDDRIVE 1" from PciRoot(0x0)/USB(0x0,0x0): Not Found',
            '          BdsDxe: loading Boot0002 "EFI Internal Shell" from Fv(7cb8)/FvFile(7c04)',
            '          BdsDxe: starting Boot0002 "EFI Internal Shell" from Fv(7cb8)/FvFile(7c04)',
            "        the firmware's boot options (console-none.log):",
            "          none on the serial console"])
        for n in ("nobara", "nobara-drive", "nobara-nodrive"):
            self.assertRegex(QTEXT, rf"FAIL  [^\n]*\n        firmware_boots {n}\n")

    def test_guest_hardware(self):
        names, argv = self.qemu_argv("nobara44")
        # The same 128 GiB: the installer's plan refuses under about 98 GiB.
        self.assertEqual(names, "nobara44 vda [] 128G")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKONOBTEST", dev)
        self.assertNotIn("nvme,drive=internal,serial=BKONOBTEST", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512", dev)
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", self.opts(argv, "-drive"))
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The first boot: the disk alone.
        _, argv = self.qemu_argv("nobara44", "")
        self.assertEqual([d for d in self.opts(argv, "-device") if d.startswith("usb-storage")], [])

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"NOBARA_GUEST=nobara44\n{self.HEAD.search(QTEXT).group(0)}", {"NOBARA_GUEST": "nobara44"})
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("NOBARA_GUEST needs NOBARA_GUEST_SETUP", r.stderr)

    def test_partition_names_follow_the_disk(self):
        # Every partition the nobara boot's checks name is TDEV + PS + N
        # (nvme0n1p1 in the rehearsal, vda1 in a guest).
        self.assertNotRegex(QTEXT, r"\}p[123]\b")
        for n in "123":
            self.assertIn(f"\\${{d}}${{PS}}{n}", QTEXT)
            self.assertIn(f"${{TDEV}}${{PS}}{n}/start", QTEXT)

    def test_guest_mode_stops_before_adopt_and_the_later_boots(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$NOBARA_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm nobara-drive drive"))
        self.assertLess(stop, QTEXT.index("vm nobara-nodrive\n"))
        # adopt runs only outside guest mode, in the same boot; the guest's
        # first boot has no drive.
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== nobara: BackShot1's bs1-adopt, twice\"\n            adopt nobara\n", block)
        first = QTEXT[QTEXT.index('echo "== nobara: the guest'):QTEXT.index("    typer nobara ")]
        self.assertIn("        vm nobara\n    else\n", first)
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

    def fake_root(self, entries):
        """The installer's files under self.t (GRUB's defaults as
        nobara-bootstrap.sh's grub_default_text writes them, its
        /etc/kernel/cmdline and BLS entries), the setup's tools faked;
        returns the setup script with its paths moved there."""
        p = f"rd.lvm.lv={VG}/root rd.lvm.lv={VG}/swap rd.luks.uuid={UUID} rd.luks.options={UUID}=discard,x-initrd.attach"
        self.cmd = f"quiet rhgb {p} splash resume=UUID={SWAP_UUID}"
        self.opts_line = f"options root=/dev/mapper/{VG}-root ro {self.cmd}"
        root = self.t / "r"
        for d in ("etc/default", "etc/kernel", "boot/loader/entries", "boot/grub2", "root"):
            (root / d).mkdir(parents=True)
        (root / "etc/default/grub").write_text(bootstrap_out(f"grub_default_text '{p}' {SWAP_UUID} yes Nobara"))
        (root / "etc/kernel/cmdline").write_text(f"root=/dev/mapper/{VG}-root ro {self.cmd}\n")
        for name, opts in entries.items():
            (root / "boot/loader/entries" / name).write_text(
                f"title Nobara Linux (7.3.7-201.nobara.fc44.x86_64) 44\nversion 7.3.7\nlinux /vmlinuz-7.3.7\n"
                f"initrd /initramfs-7.3.7.img\n{self.opts_line if opts is None else opts}\ngrub_users $grub_users\ngrub_arg --unrestricted\ngrub_class nobara\n")
        for n in ("root-password", "tester-password"):
            (root / "root" / n).write_text("x\n")
        for f in ("systemctl", "id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", "#!/bin/sh\ncat >/dev/null\n")
        exe(self.bin / "grub2-mkconfig", f"#!/bin/sh\n[ \"$1 $2\" = \"-o /boot/grub2/grub.cfg\" ] || exit 9\n"
                                         f"echo 'insmod blscfg' >{root}/boot/grub2/grub.cfg\necho done\n")
        s = self.setup_script()
        for path in ("/etc/default/grub", "/etc/kernel/cmdline", "/boot/loader/entries", "/root/"):
            s = s.replace(path, f"{root}{path}")
        # (grub2-mkconfig's -o stays as it is: the fake checks it.)
        return root, s.replace("/boot/grub2/grub.cfg || {", f"{root}/boot/grub2/grub.cfg || {{")

    def test_setup_script_adds_the_serial_console_once(self):
        root, body = self.fake_root({"m-7.3.7-201.nobara.fc44.x86_64.conf": None, "m-0-rescue.conf": None})
        self.assertIn("chpasswd -e", body)
        self.assertIn("systemctl set-default multi-user.target", body)
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("$6$salt", r.stdout + r.stderr)
        grub = (root / "etc/default/grub").read_text().splitlines()
        self.assertEqual(grub[6], f"GRUB_CMDLINE_LINUX_DEFAULT='{self.cmd} {self.KARGS}'")
        self.assertEqual([l for i, l in enumerate(grub) if i != 6][:6], ["GRUB_DEFAULT='saved'", "GRUB_DISABLE_RECOVERY='true'",
                         "GRUB_DISABLE_SUBMENU='true'", "GRUB_ENABLE_BLSCFG='true'", "GRUB_TERMINAL_OUTPUT='console'", "GRUB_TIMEOUT='5'"])
        self.assertEqual(grub[7], "GRUB_DISTRIBUTOR='Nobara'")
        self.assertEqual((root / "etc/kernel/cmdline").read_text(), f"root=/dev/mapper/{VG}-root ro {self.cmd} {self.KARGS}\n")
        for e in (root / "boot/loader/entries").iterdir():
            lines = e.read_text().splitlines()
            self.assertEqual([l for l in lines if l.startswith("options ")], [f"{self.opts_line} {self.KARGS}"], e.name)
            self.assertIn("grub_users $grub_users", lines)
        self.assertEqual(list((root / "boot/loader/entries").glob("*.bko-new")), [])
        self.assertEqual(list((root / "root").iterdir()), [])
        self.assertIn("insmod blscfg", (root / "boot/grub2/grub.cfg").read_text())

    def test_setup_script_refuses(self):
        # An entry that takes its options from grubenv's kernelopts, and no
        # entry at all: nothing would carry the serial console.
        root, body = self.fake_root({"m-7.3.7.conf": "options $kernelopts"})
        r = self.bash(body)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("takes $kernelopts from grubenv", r.stdout)
        shutil.rmtree(self.t / "r")
        root, body = self.fake_root({})
        r = self.bash(body)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("no BLS entry", r.stdout)

    def test_console_boot_sees_systemds_prompt(self):
        """console-boot.py types the passphrase at systemd-cryptsetup's
        prompt (the initramfs asks on the last console=, ttyS0)."""
        src = (TESTVM / "console-boot.py").read_text()
        prompt = re.compile(eval(re.search(r"^PROMPT = re\.compile\((rb\".*\")\)$", src, re.M).group(1)))
        self.assertTrue(prompt.search(f"\r\nPlease enter passphrase for disk {MAP}: ".encode()))
        self.assertIn("enter passphrase for disk", self.MAKE.read_text())
        self.assertTrue(self.KARGS.split()[-2].startswith("console=ttyS0"))

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(self.MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.access(self.MAKE, os.X_OK))
        iso = self.t / "Nobara-44-Desktop-2026-12-04.iso"
        iso.write_text("")
        for args, why in ((["nobara43", "/x", "/y", "/z"], "NAME is nobara44"),
                          (["nobara44", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["nobara44", str(self.MAKE), "/y", "/z"], "the ISO should be Nobara-44-Desktop-2026-12-04.iso"),
                          (["nobara44", str(iso), "/nonexistent.img", "/z"], "no such rescue image"),
                          (["nobara44"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)

    def run_cleanup(self, rc):
        """make-nobara's cleanup trap on exit RC, over a work dir as the
        rehearsal leaves it; returns WORK_DIR's failed-* dirs."""
        text = self.MAKE.read_text()
        self.assertIn("trap cleanup EXIT\n", text)
        wdir, work = self.t / "wd", self.t / "work"
        nq = work / "nq"
        (nq / "keys").mkdir(parents=True)
        wdir.mkdir()
        for f in ("console-nobara.log", "qemu-nobara.log", "typer-nobara.log", "bootstrap.log", "efibootmgr-rescue.txt",
                  "screen-nobara-45s.png", "vars.fd", "stick.img", "stick.qcow2", "mybig512.raw", "monitor-nobara.sock"):
            (nq / f).write_text(f)
        for f in ("disk-passphrase", "id_ed25519", "id_ed25519.pub", "ssh_host_ed25519_key"):
            (nq / "keys" / f).write_text(f)
        (work / "vm-run.log").write_text("vm-run")
        (work / "setup.sh").write_text("HASH=x")
        os.chmod(nq / "bootstrap.log", 0o444)
        r = self.bash(f"wdir={wdir} work={work} qemu_pid=''\n{function('keep_evidence', text)}{function('cleanup', text)}"
                      f"trap cleanup EXIT\nexit {rc}\n")
        self.assertEqual(r.returncode, rc, r.stderr)
        self.assertFalse(work.exists())
        return sorted(wdir.glob("failed-*")), r.stderr

    def test_failure_keeps_the_evidence(self):
        dirs, err = self.run_cleanup(1)
        self.assertEqual(len(dirs), 1)
        self.assertRegex(dirs[0].name, r"^failed-\d{8}T\d{6}$")
        self.assertIn(f"the failure's logs, screens and NVRAM are in {dirs[0]}", err)
        kept = sorted(p.name for p in dirs[0].iterdir())
        self.assertEqual(kept, sorted(["console-nobara.log", "qemu-nobara.log", "typer-nobara.log", "bootstrap.log",
                                       "efibootmgr-rescue.txt", "screen-nobara-45s.png", "vars.fd", "vm-run.log",
                                       "disk-passphrase", "id_ed25519", "id_ed25519.pub"]))
        for f in ("disk-passphrase", "id_ed25519", "id_ed25519.pub"):
            self.assertEqual(os.stat(dirs[0] / f).st_mode & 0o777, 0o600, f)
        self.assertEqual((dirs[0] / "screen-nobara-45s.png").read_text(), "screen-nobara-45s.png")

    def test_success_keeps_no_failed_dir(self):
        dirs, err = self.run_cleanup(0)
        self.assertEqual(dirs, [])
        self.assertEqual(err, "")

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        self.assertIn(f'KARGS="{self.KARGS}"', text)
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKONOBTEST --memory 4096"', text)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKONOBTEST ")
        for f in ("console-passphrase", "uefi-vars.fd", "root-password", "id_ed25519", "vm-run-options",
                  "qemu-img snapshot -c fresh-install", "console-boot.py", "NOBARA_GUEST=$name NOBARA_GUEST_SETUP=",
                  "DISK_DIR=$wdir", "realworld/nobara-bootstrap-qemu.sh", "== INSTALLED"):
            self.assertIn(f, text)


class GuestLayout(unittest.TestCase):
    """make-nobara.sh's --fs/--swap: parsed and refused as the rehearsal
    does, NAME fixed by the layout (nobara44, nobara44btrfs,
    nobara44btrfsfile: a btrfs build never overwrites nobara44), passed
    through to nobara-bootstrap-qemu.sh (nothing for ext4: its command line
    as before), and the check boot's commands: for ext4 the bytes of before
    --fs, for btrfs the layout's checks, run here against a faked guest.
    No QEMU: the install is a fake bash that records its arguments."""

    MAKE = TESTVM / "make-nobara.sh"
    MTEXT = MAKE.read_text()
    ISO = "Nobara-44-Desktop-2026-12-04.iso"
    KARGS = "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
    # sha256 of the check boot's commands as make-nobara.sh sent them before
    # --fs (46b091bd); FS=ext4 must send the same bytes.
    EXT4_SHA256 = "6fd7872daf5ef27dd1edc83c76a32b78f92eb581e41d269217b707e3581bb1bc"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="nob-glayout-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    def make(self, *args, env=None):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("NOBARA_", "ADD_SSH_KEY"))}
        r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=60,
                           env={**e, **(env or {})})
        return r.returncode, r.stderr

    def test_arguments_and_names(self):
        iso = self.t / self.ISO
        iso.write_text("")
        rest = [str(iso), "/nonexistent/bko-test/rescue.img", str(self.t / "wd")]
        # Accepted, as far as the missing rescue image.
        for opts, name in (([], "nobara44"), (["--fs", "ext4"], "nobara44"),
                           (["--fs", "ext4", "--swap", "suspend"], "nobara44"),
                           (["--fs", "btrfs"], "nobara44btrfs"), (["--swap", "suspend", "--fs", "btrfs"], "nobara44btrfs"),
                           (["--fs", "btrfs", "--swap", "file"], "nobara44btrfsfile")):
            rc, err = self.make(*opts, name, *rest)
            self.assertEqual((rc, err), (1, "make-nobara: no such rescue image: /nonexistent/bko-test/rescue.img\n"), opts)
        usage = "[--fs ext4|btrfs] [--swap suspend|file] NAME ISO TEST_IMG WORK_DIR"
        for opts, name, want in (
                (["--fs", "xfs"], "nobara44", '--fs takes ext4 or btrfs, not "xfs"'),
                (["--fs", "btrfs", "--swap", "small"], "nobara44btrfs", '--swap takes suspend or file, not "small"'),
                (["--swap", "file"], "nobara44", "--swap file is for --fs btrfs"),
                (["--fs", "ext4", "--swap", "file"], "nobara44", "--swap file is for --fs btrfs"),
                (["--fs=btrfs"], "nobara44btrfs", usage), (["--zap", "x"], "nobara44", usage),
                ([], "nobara44btrfs", "NAME is nobara44, not 'nobara44btrfs'"),
                (["--fs", "btrfs"], "nobara44", "NAME is nobara44btrfs for --fs btrfs --swap suspend, not 'nobara44'"),
                (["--fs", "btrfs"], "nobara44btrfsfile", "NAME is nobara44btrfs for --fs btrfs --swap suspend"),
                (["--fs", "btrfs", "--swap", "file"], "nobara44btrfs",
                 "NAME is nobara44btrfsfile for --fs btrfs --swap file, not 'nobara44btrfs'")):
            rc, err = self.make(*opts, name, *rest)
            self.assertEqual(rc, 1, (opts, err))
            self.assertIn(want, err)
        self.assertFalse((self.t / "wd").exists())
        for args in (["--fs"], ["--fs", "btrfs", "nobara44btrfs"]):
            rc, err = self.make(*args)
            self.assertEqual(rc, 1)
            self.assertIn(usage, err)

    def install_argv(self, *opts):
        """The rehearsal's command line as make-nobara.sh runs it (a fake
        bash records it, and its NOBARA_GUEST, and fails)."""
        log = self.t / "argv"
        exe(self.bin / "bash", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{log}\nenv | grep '^NOBARA_GUEST=' >>{log}\n"
                               "echo 'the fake install'\nexit 1\n")
        for f in ("qemu-system-x86_64", "qemu-img", "mkfs.xfs", "sfdisk", "ssh"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        iso, img, key = self.t / self.ISO, self.t / "rescue.img", self.t / "add-ssh-key.sh"
        for f in (iso, img, key):
            f.write_text("")
        name = opts[-1]
        wd = self.t / f"wd-{len(list(self.t.glob('wd-*')))}"
        path = ":".join([str(self.bin), os.path.dirname(sys.executable),
                         os.path.dirname(shutil.which("openssl") or "/usr/bin"), "/usr/bin", "/bin"])
        rc, err = self.make(*opts, str(iso), str(img), str(wd),
                            env={"PATH": path, "ADD_SSH_KEY": str(key), "TMPDIR": str(self.t)})
        self.assertEqual(rc, 1, err)
        self.assertIn("make-nobara: the install failed (exit 1)", err)
        self.assertEqual((wd / "install.log").read_text(), "the fake install\n")
        self.assertFalse((wd / f"{name}.qcow2").exists())
        lines = log.read_text().splitlines()
        self.assertEqual(lines[-1], f"NOBARA_GUEST={name}")
        argv = lines[:-1]
        self.assertEqual(argv[0], str(TESTVM / "realworld" / "nobara-bootstrap-qemu.sh"))
        self.assertEqual(argv[-4:-2], [str(img.resolve()), str(iso.resolve())])
        self.assertTrue(argv[-2].startswith(str(self.t) + "/") and argv[-2].endswith("/nq"), argv)
        self.assertRegex(argv[-1], r"^\d+$")
        return argv[1:-4]

    def test_passed_through(self):
        if not shutil.which("openssl"):
            self.skipTest("no openssl")
        # ext4: no option, the command line as before --fs (also when named).
        self.assertEqual(self.install_argv("nobara44"), [])
        self.assertEqual(self.install_argv("--fs", "ext4", "--swap", "suspend", "nobara44"), [])
        self.assertEqual(self.install_argv("--fs", "btrfs", "nobara44btrfs"), ["--fs", "btrfs", "--swap", "suspend"])
        self.assertEqual(self.install_argv("--swap", "file", "--fs", "btrfs", "nobara44btrfsfile"),
                         ["--fs", "btrfs", "--swap", "file"])
        self.assertIn('bash "$here/realworld/nobara-bootstrap-qemu.sh" ${LAYOUT_ARGS[@]+"${LAYOUT_ARGS[@]}"} "$img" "$iso" ',
                      self.MTEXT)

    def check_script(self, fs, swap, name):
        subvols = {"ext4": "", "suspend": "@ @home", "file": "@ @home @swap"}[swap if fs == "btrfs" else "ext4"]
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nFS={fs} SWAP={swap} name={name} SUBVOLS='{subvols}'\n"
                            + function("check_script", self.MTEXT) + 'x=$(check_script); printf "%s" "$x"'],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_ext4_check_is_the_one_before_fs(self):
        s = self.check_script("ext4", "suspend", "nobara44")
        self.assertEqual(hashlib.sha256(s.encode()).hexdigest(), self.EXT4_SHA256)
        self.assertIn("\n    lvs -o lv_name,lv_size,lv_attr --units b\n", s)
        self.assertIn('t "/ is ext4 nobara_root on LVM', s)
        self.assertNotIn("btrfs", s)
        self.assertIn('timeout 600 "${ssh_root[@]}" "$(check_script)" </dev/null >check-boot.txt', self.MTEXT)
        for swap, name in (("suspend", "nobara44btrfs"), ("file", "nobara44btrfsfile")):
            s = self.check_script("btrfs", swap, name)
            self.assertNotIn("nobara_root", s)
            self.assertNotIn("lvs -o lv_name", s)
            self.assertIn(f'\n    t "hostname {name}" "[ \\"\\$(hostname)\\" = {name} ]"\n', s)
            self.assertTrue(s.endswith("\n    exit $fail"))

    def fake_guest(self, swap, name, subvols=None, lvm=False, vda4=None, crypttab=None, cmdline=None):
        """The btrfs check run against a faked guest (its commands faked,
        its files under self.t/r); returns (exit, output)."""
        root = self.t / "r"
        if root.exists():
            shutil.rmtree(root)
        for d in ("proc", "etc/dracut.conf.d", "swap", "dev", "root"):
            (root / d).mkdir(parents=True)
        vda4 = swap == "suspend" if vda4 is None else vda4
        params = bootstrap_out(f"btrfs_kernel_params {UUID}").strip()
        resume = f" resume=UUID={SWAP_UUID}" if swap == "suspend" else ""
        (root / "proc/cmdline").write_text(
            cmdline or f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz-7.3.7-201.nobara.fc44.x86_64 root=UUID={BTRFS} ro "
                       f"rootflags=subvol=@ quiet rhgb {params} splash{resume} {self.KARGS}\n")
        (root / "etc/os-release").write_text('NAME="Nobara Linux"\nID=nobara\nVERSION_ID=44\n')
        (root / "etc/crypttab").write_text(crypttab or bootstrap_out(f"crypttab_text {MAP} {UUID}"))
        (root / "etc/fstab").write_text("# fstab\n")
        sw = root / "swap/swapfile"
        sw.write_text("")
        os.chmod(sw, 0o600)
        if vda4:
            (root / "dev/vda4").write_text("")
        subvols = subvols or {"suspend": ["@", "@home"], "file": ["@", "@home", "@swap"]}[swap]
        swapdev = str(root / "dev/vda4") if swap == "suspend" else str(sw)
        fakes = {
            "systemctl": 'case "$1" in is-system-running) echo running ;; get-default) echo multi-user.target ;; esac',
            "hostname": f"echo {name}",
            "efibootmgr": "printf 'BootCurrent: 0003\\nBootOrder: 0003,0001\\n"
                          "Boot0003* Fedora\\tHD(1,GPT,x)/\\\\EFI\\\\fedora\\\\shimx64.efi\\n'",
            "findmnt": (
                'case "$*" in\n'
                f'    "-nvo SOURCE /"|"-nvo SOURCE /home"|"-nvo SOURCE /swap") echo /dev/mapper/{MAP} ;;\n'
                '    "-no FSTYPE /") echo btrfs ;;\n'
                '    "-no FSROOT /") echo /@ ;;\n'
                '    "-no FSROOT /home") echo /@home ;;\n'
                '    "-no FSROOT /swap") echo /@swap ;;\n'
                '    "-no OPTIONS /") echo rw,relatime,compress=zstd:1,ssd,discard=async,space_cache=v2,subvolid=256,subvol=/@ ;;\n'
                f'    "-no UUID /") echo {BTRFS} ;;\n'
                f'    "-R /"|"-no TARGET,SOURCE,FSROOT,OPTIONS -t btrfs") echo "/ /dev/mapper/{MAP}[/@] btrfs" ;;\n'
                '    *) echo "findmnt: $*?" >&2; exit 1 ;;\n'
                'esac'),
            "swapon": f'case "$*" in "--show=NAME --noheadings --raw") echo {swapdev} ;; *) echo "NAME TYPE"; echo {swapdev} ;; esac',
            "lsblk": f'case "$*" in "-dnro TYPE /dev/mapper/{MAP}") echo crypt ;; *) echo "vda 128G" ;; esac',
            "pvs": f"echo /dev/mapper/{MAP}" if lvm else "true",
            "lvs": "echo root" if lvm else "true",
            "btrfs": "".join(f"echo 'ID {256 + i} gen 9 top level 5 path {v}'\n" for i, v in enumerate(subvols)),
            "blkid": (f'case "$*" in "-s LABEL -o value {root}/dev/vda4") echo swap ;; '
                      f'"-s UUID -o value {root}/dev/vda4") echo {SWAP_UUID} ;; esac'),
            "lsattr": 'echo "---------------C------ $1"',
            "getent": 'echo "$2:\\$6\\$salt\\$h4sh:20000:0:99999:7:::"',
            # GNU stat's -c %a on any host (the Mac's BSD stat has no -c).
            "stat": ('if [ "$1" = -c ] && [ "$2" = %a ]; then '
                     'python3 -c "import os, sys; print(oct(os.stat(sys.argv[1]).st_mode & 0o777)[2:])" "$3"; '
                     'else exec /usr/bin/stat "$@"; fi'),
        }
        for f, body in fakes.items():
            exe(self.bin / f, f"#!/bin/sh\n{body}\n")
        script = re.sub(r"/proc/cmdline|/etc/|/root/|/swap/swapfile|/dev/vda4", lambda m: f"{root}{m.group(0)}",
                        self.check_script("btrfs", swap, name))
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60,
                           env={"PATH": f"{self.bin}:/usr/bin:/bin", "LC_ALL": "C"})
        return r.returncode, r.stdout

    @staticmethod
    def results(out):
        return [l for l in out.splitlines() if l.startswith(("ok    ", "FAIL  "))]

    def test_btrfs_check_passes_on_the_layout(self):
        for swap, name in (("suspend", "nobara44btrfs"), ("file", "nobara44btrfsfile")):
            rc, out = self.fake_guest(swap, name)
            self.assertEqual(rc, 0, out)
            lines = self.results(out)
            self.assertEqual(len(lines), 14, out)
            self.assertTrue(all(l.startswith("ok    ") for l in lines), out)
            self.assertIn(f"ok    hostname {name}", lines)
            want = "@ @home" + (" @swap" if swap == "file" else "")
            self.assertIn(f"ok    the top level's subvolumes: {want}", lines)

    def test_btrfs_check_fails_on_the_wrong_layout(self):
        def failed(rc, out):
            self.assertEqual(rc, 1, out)
            return [l[6:] for l in self.results(out) if l.startswith("FAIL  ")]
        f = failed(*self.fake_guest("suspend", "nobara44btrfs", subvols=["@", "@home", "@snapshots"]))
        self.assertEqual(f, ["the top level's subvolumes: @ @home"])
        f = failed(*self.fake_guest("suspend", "nobara44btrfs", lvm=True))
        self.assertEqual(f, ["no LVM: no PV, no LV, no 90-nobara-lvm.conf"])
        f = failed(*self.fake_guest("file", "nobara44btrfsfile", vda4=True))
        self.assertEqual(len(f), 1, f)
        self.assertTrue(f[0].startswith("the swap in use: ") and f[0].endswith("/@swap of the same btrfs; no vda4, no resume="), f)
        f = failed(*self.fake_guest("suspend", "nobara44btrfs", crypttab=NOBARA_TAB + NOBARA_TAB))
        self.assertEqual(f, ["crypttab: the installer's padded line, its only one"])
        f = failed(*self.fake_guest("suspend", "nobara44btrfs", crypttab=NOBARA_TAB.replace(" none ", " /k ")))
        self.assertEqual(f, ["crypttab: the installer's padded line, its only one"])
        # No resume= for the swap partition.
        cmd = f"BOOT_IMAGE=/vmlinuz root=UUID={BTRFS} ro rootflags=subvol=@ quiet rd.luks.uuid={UUID} splash {self.KARGS}\n"
        f = failed(*self.fake_guest("suspend", "nobara44btrfs", cmdline=cmd))
        self.assertEqual(len(f), 1, f)
        self.assertTrue(f[0].startswith("the swap in use: vda4"), f)
        # / mounted without rootflags=subvol=@ on the command line.
        f = failed(*self.fake_guest("file", "nobara44btrfsfile", cmdline=cmd.replace(" rootflags=subvol=@", "")))
        self.assertEqual(len(f), 1, f)
        self.assertTrue(f[0].endswith("/proc/cmdline: root=UUID=<the btrfs> rootflags=subvol=@"), f)


if __name__ == "__main__":
    unittest.main()
