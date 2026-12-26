"""linuxlite-bootstrap.sh (testvm/realworld: Linux Lite 8.2, Ubuntu 26.04.1
underneath, on a BackShot1 testbed (a100, x13 or g3), from its rescue stick, laid
out as Linux Lite's Calamares 3.3.14 does "Erase disk" with "Encrypt
system") and its QEMU rehearsal: the arguments, and the installer's rules as
the script's own functions run them from its text: doAutopartition's table
(the ESP, the LUKS1 root, the LUKS1 swap sized by swapSuggestion, or none
when the disk is too small), the fstab module's SSD test, /etc/fstab and
/etc/crypttab to the byte as the fstab module's Python formats them,
luksopenswaphookcfg's openswap.conf, the keyboard module's three files,
GRUB's command line (resume= for the swap) and the grubcfg module's rewrite
of Linux Lite's own /etc/default/grub (GRUB_ENABLE_CRYPTODISK=y), localecfg's
locale.gen and locale.conf, the users module's /etc/hosts, the
displaymanager module's LightDM autologin rewrite of the image's
lightdm.conf, the passphrase file's shape; Linux Lite's shellprocess list in
its order.  The rehearsal's BackShot1 phase: what it stages (`backshot1
stage`'s scripts), the record it wants (family A: GRUB asks before Linux, as
bs1-luks's lk_grub_luks and bs1-common's grub_luks_reason word it), the four
boots, each later one typed.  No root, no disk: the script stops at its root
check.  The testbeds: each conf's serial and host name as arguments, g3's
SATA disk and RAM, the disk refusals failing closed, the Secure Boot
refusal, and docs/design/linuxlite.md's g3 command against g3.conf and the
script.  Everything here runs on bash 3.2."""

import os
import re
import shlex
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("linuxlite-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "linuxlite-bootstrap.sh"
QEMU = TESTVM / "realworld" / "linuxlite-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
DOC = TESTVM.parent / "docs" / "design" / "linuxlite.md"
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
SUUID = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d"
SMAP = "luks-" + SUUID
GIB = 1 << 30
MIB = 1 << 20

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
    assert m, f"no {name}= in linuxlite-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "GPT_TAIL", "REQUIRED_GIB", "ROOT_NAME", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "check_passphrase", "secure_boot_on", "swap_bytes", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "fstab_line",
             "crypttab_line", "fstab_text", "crypttab_text", "openswap_text", "xorg_keyboard_text",
             "default_keyboard_text", "vconsole_rewrite", "grub_cmdline", "grub_default_params",
             "grub_default_rewrite", "locale_gen_rewrite", "locale_conf_text", "hosts_text", "lightdm_autologin_off",
             "user_pw_field", "hash_kind"]


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


def qround64(d):
    """Qt's qRound64 for d >= 0."""
    return int(d + 0.5)


def swap_py(ram, avail):
    """libcalamares' swapSuggestion for SwapChoice::SmallSwap: the RAM
    rule, at most 8 GiB, times getTotalMemoryB's 1.1, at most a tenth of the
    available space."""
    if ram <= 4 * GIB:
        s = ram * 2
    elif ram <= 8 * GIB:
        s = 8 * GIB
    else:
        s = ram
    s = min(s, 8 * GIB)
    s = qround64(s * 1.1)
    return min(s, avail // 10)


def layout_py(ss, total, ram):
    """doAutopartition on UEFI and GPT (PartitionActions.cpp): the ESP at
    2 MiB, the root to lastSectorForRoot, the swap after it to the last
    usable sector (the disk's last less 67), when there's room."""
    first = 2 * MIB // ss
    esp = 512 * MIB // ss
    free = first + esp
    last = total - 67
    avail = (last - free + 1) * ss
    swap = swap_py(ram, avail)
    root_last = last
    if avail > 12 * GIB + 600 * MIB + swap:
        root_last = last - (swap // ss + 1)
    else:
        swap = 0
    out = ["label: gpt",
           f"start={first}, size={esp}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
           f'start={free}, size={root_last - free + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="rootfs"']
    if swap:
        out.append(f"start={root_last + 1}, size={last - root_last}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4")
    return out


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out

    def tmpfile(self, text, suffix=""):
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
        iso = "/mnt/bs1-backup/backshot1/linuxlite/linux-lite-8.2-64bit.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOLLTEST", iso, "/mnt/bs1-backup/backshot1/keys", "lltest")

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


SHELLPROCESS = [
    "readlink -f /etc/localtime | sed s,.*/zoneinfo/,, > /root/.calamares-tz",
    "/usr/libexec/linuxlite/broadcom-ac-blacklist",
    "/usr/libexec/linuxlite/calamares-write-language-chain.sh",
    "systemctl enable lightdm",
    "systemctl set-default graphical.target",
    "systemctl enable NetworkManager",
    "apt purge -y ubiquity",
    "rm -f /etc/gdm3/custom.conf",
    "rm -f /etc/mdm/mdm.conf",
    "rm -f /etc/lightdm/lightdm.conf.d/lightdm-autologin-greeter.conf",
    "rm -f /etc/lightdm/lightdm.conf.d/99-autologin.conf",
    "test -f /boot/efi/EFI/Linux_Lite/grub.cfg && install -d /boot/efi/EFI/ubuntu && "
    "cp -f /boot/efi/EFI/Linux_Lite/grub.cfg /boot/efi/EFI/ubuntu/grub.cfg",
    "/usr/libexec/linuxlite/choose-apt-mirror.sh",
    "/usr/libexec/linuxlite/calamares-purge-unused-langpacks.sh",
    "rm -f /usr/share/applications/calamares.desktop",
    "apt purge -y calamares calamares-settings-linuxlite",
    "swapoff /dev/mapper/luks-* 2>/dev/null || true",
]
# The ones shellprocess.conf has without a leading "-": their failure stops
# the installer, so the script lets none of them fail.
SHELLPROCESS_MUST = {"systemctl enable lightdm", "systemctl set-default graphical.target", "systemctl enable NetworkManager"}


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "c0967038ec23522648285d306021829bf4602327a137ecb1bdc3d4be4026e9b0")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("GPT_TAIL"), pinned("REQUIRED_GIB")),
                         ("2", "512", "67", "12"))
        self.assertEqual((pinned("ROOT_NAME"), pinned("SWAP_LABEL")), ("rootfs", "swap"))
        self.assertEqual(pinned("EFI_ID"), "Linux_Lite")
        self.assertEqual((pinned("TZONE"), pinned("LOCALE"), pinned("KB_MODEL"), pinned("KB_LAYOUT")),
                         ("Europe/Paris", "en_US.UTF-8", "pc105", "us"))
        self.assertEqual(pinned("USER_GROUPS"), "sudo,adm,cdrom,dip,plugdev,lpadmin,sambashare,users,video")
        self.assertEqual(pinned("DE_SESSION"), "xfce")

    def test_no_signature_claimed(self):
        # The vendor publishes a sha256 sum and no signature.
        self.assertNotRegex(TEXT, r"(?i)\bgpg\b|signature check|verif(y|ies) the signature")
        self.assertIn("no signature", TEXT)

    def test_kpmcore_commands(self):
        self.assertIn('cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$1" <"$KEY"', TEXT)
        self.assertIn('live mkfs.fat -F32 -I "$ESP"', TEXT)
        self.assertIn('live mkfs.ext4 -qF "/dev/mapper/$ROOT_MAP"', TEXT)
        self.assertIn('live e2label "/dev/mapper/$ROOT_MAP" "$ROOT_NAME"', TEXT)
        self.assertIn('live mkswap "/dev/mapper/$SWAP_MAP"', TEXT)
        self.assertIn('live swaplabel --label "$SWAP_LABEL" "/dev/mapper/$SWAP_MAP"', TEXT)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force", TEXT)
        self.assertIn("in_root update-initramfs -k all -c -t", TEXT)
        self.assertIn("printf 'UMASK=0077\\n' >\"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf\"", TEXT)
        self.assertIn('in_root cryptsetup luksAddKey "$p" /crypto_keyfile.bin <"$KEY"', TEXT)
        self.assertIn("head -c 2048 /dev/urandom >\"$T/crypto_keyfile.bin\"", TEXT)
        self.assertIn("chpasswd -c YESCRYPT", TEXT)
        self.assertIn("'--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/", TEXT)
        # The mount module's swap goes on before the root mount (and so into
        # /proc/swaps, where cryptroot's hook finds the resume device).  It
        # runs from the rescue's own root, as the installer's runs in the live
        # session's: /proc/swaps names it by its path from the namespace's
        # root, so a swapon chrooted into the live root would show
        # /run/bko-linuxlite/live/dev/dm-N to the target, which the hook's
        # ^/dev/ skips (the first rehearsal's initramfs lost the swap's line).
        on = 'if [[ -n $SWAP_MAP ]]; then swapon "/dev/mapper/$SWAP_MAP"; fi'
        self.assertIn(on, TEXT)
        self.assertLess(TEXT.index(on), TEXT.index('mount -t ext4 -o defaults "/dev/mapper/$ROOT_MAP" "$T"'))
        self.assertNotRegex(TEXT, r"(?m)^[^#]*\blive swapon\b")
        # No efivarfs in the target: a sysfs of its own.
        self.assertIn('mount -t sysfs sys "$T/sys"', TEXT)
        self.assertNotIn("efivarfs \"$T", TEXT)

    def test_passphrase_only_on_stdin(self):
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_module_order(self):
        # settings.conf's exec sequence, by each step's marker in the script.
        marks = ["# --- partition:", "# --- mount ---", "# --- unpackfs ---", "# --- machineid ---", "# --- fstab ---",
                 "# --- locale (the time zone)", "# --- luksbootkeyfile, luksopenswaphookcfg", "# --- initramfscfg, initramfs",
                 "# --- users ---", "# --- displaymanager ---", "# --- grubcfg ---", "# --- bootloader ---",
                 "# --- shellprocess ---", "# --- BackShot1's SSH"]
        where = [TEXT.index(m) for m in marks]
        self.assertEqual(where, sorted(where))

    def test_resume_device_checked_as_cryptroot_reads_it(self):
        # get_resume_devno's RESUME=auto line in Linux Lite 8.2's
        # /usr/share/initramfs-tools/hooks/cryptroot (cryptsetup-initramfs),
        # run in the target before update-initramfs: its answer must be the
        # claimed swap's /dev/dm-N.
        hook = "grep ^/dev/ /proc/swaps | sort -rnk3 | head -n 1 | cut -d \" \" -f 1"
        self.assertIn(f"resume_dev=$(in_root sh -c '{hook}')", TEXT)
        self.assertIn('swap_dev=$(realpath "/dev/mapper/$SWAP_MAP")', TEXT)
        self.assertIn('[[ $resume_dev == "$swap_dev" ]] ||', TEXT)
        self.assertLess(TEXT.index("resume_dev=$(in_root"), TEXT.index("in_root update-initramfs -k all -c -t"))
        # And after: the swap's line in the initramfs's cryptroot/crypttab,
        # as the installer's has it.
        self.assertIn("die \"the initramfs's cryptroot/crypttab has no line for the swap $SWAP_MAP (the installer's has it, as the resume device)\"", TEXT)
        # The rescue's own swaps go off first, before the claimed swap's on.
        self.assertLess(TEXT.index('host_swaps_off "$PROC_SWAPS"'), TEXT.index('swapon "/dev/mapper/$SWAP_MAP"; fi'))
        self.assertIn('ROOT_MAP="" SWAP_MAP="" HOST_SWAPS=() PROC_SWAPS=/proc/swaps\n', TEXT)

    def test_exit_trap_held_to_the_end(self):
        # The success path keeps cleanup() armed until the last line, so a
        # failed close still turns the rescue's own swap on again.
        tail = TEXT[TEXT.index('step "unmounting"'):]
        self.assertEqual(TEXT.count("trap - EXIT"), 1)
        order = ['cryptsetup close "$SWAP_MAP"', 'cryptsetup close "$ROOT_MAP"', "host_swaps_back",
                 "echo BKO-LINUXLITE-INSTALL-OK", "trap - EXIT"]
        where = [tail.index(o) for o in order]
        self.assertEqual(where, sorted(where))
        self.assertEqual(tail.rstrip().splitlines()[-1], "trap - EXIT")

    def test_shellprocess(self):
        block = TEXT[TEXT.index("# --- shellprocess ---"):TEXT.index("# --- BackShot1's SSH")]
        got = []
        for line in block.splitlines():
            m = re.match(r'^sp (?:"(.*)"|(\S+))( >/dev/null 2>&1)?( \|\| true)?$', line)
            if m:
                got.append((m.group(1) or m.group(2), bool(m.group(4))))
        self.assertEqual([c for c, _ in got], SHELLPROCESS)
        for cmd, may_fail in got:
            self.assertEqual(may_fail, cmd not in SHELLPROCESS_MUST, cmd)

    def test_no_family_d_hook(self):
        # A stock installer-made system: no BackShot1 unlock (family A).
        self.assertNotIn("keyscript=", TEXT)
        self.assertNotIn("unlock-key", TEXT)


class Layout(Base):
    def layout(self, ss, total, ram):
        got = self.out(f"layout_sfdisk {ss} {total} {ram}").splitlines()
        self.assertEqual(got, layout_py(ss, total, ram))
        return got

    def test_swap_rule(self):
        big = 400 * GIB
        for ram in (2 * GIB, 4 * GIB, 4 * GIB + 1, 6 * GIB, 7_900_000_000, 8 * GIB, 16 * GIB, 64 * GIB):
            self.assertEqual(self.out(f"swap_bytes {ram} {big}"), f"{swap_py(ram, big)}\n", ram)
        # 8 GiB times 1.1, qRound64'd; at most a tenth of the free space.
        self.assertEqual(swap_py(8 * GIB, big), 9448928051)
        self.assertEqual(self.out(f"swap_bytes {8 * GIB} {big}"), "9448928051\n")
        self.assertEqual(self.out(f"swap_bytes {8 * GIB} 42410671104"), "4241067110\n")

    def test_rehearsal_disk(self):
        # The QEMU rehearsal's 40 GiB NVMe and 8 GiB guest: the swap is a
        # tenth of the free space.
        got = self.layout(512, 40 * GIB // 512, 8 * GIB - 300 * MIB)
        self.assertEqual(got[1], "start=4096, size=1048576, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B")
        self.assertEqual(got[2], 'start=1052672, size=74550007, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="rootfs"')
        self.assertEqual(got[3], "start=75602679, size=8283335, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4")
        # p3 ends 67 sectors before the disk's end.
        self.assertEqual(75602679 + 8283335, 40 * GIB // 512 - 66)

    def test_a100_disk(self):
        # A 512 GB NVMe and 8 GiB of RAM: 8 GiB x 1.1.
        got = self.layout(512, 1000215216, 7_900_000_000)
        self.assertEqual(int(got[3].split("size=")[1].split(",")[0]), 9448928051 // 512 + 1)

    def test_4096_sectors(self):
        got = self.layout(4096, 256 * GIB // 4096, 16 * GIB)
        self.assertEqual(got[1], "start=512, size=131072, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B")
        self.assertTrue(got[2].startswith("start=131584, "))

    def test_small_disks(self):
        # Room for a swap only past 12 GiB + 600 MiB + the swap.
        self.assertEqual(len(self.layout(512, 16 * GIB // 512, 8 * GIB)), 4)
        got = self.layout(512, 13 * GIB // 512, 8 * GIB)
        self.assertEqual(len(got), 3)
        self.assertEqual(got[2], f'start=1052672, size={13 * GIB // 512 - 67 - 1052672 + 1}, '
                                 'type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="rootfs"')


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
        out = self.out(f"for x in nvme0n1 sda sdb mmcblk0 vda; do disk_ssd {d} $x; done")
        self.assertEqual(out.splitlines(), ["yes", "yes", "no", "yes", "no"])


class Tabs(Base):
    def test_line_formats(self):
        self.assertEqual(self.out(f"fstab_line /dev/mapper/{SMAP} swap swap defaults 0"),
                         fstab_py(f"/dev/mapper/{SMAP}", "swap", "swap", "defaults", 0) + "\n")
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} none luks"),
                         crypttab_py(MAP, "UUID=" + UUID, "none", "luks") + "\n")

    def fstab(self, swap, ssd):
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1)]
        if swap:
            lines.append(fstab_py(f"/dev/mapper/{SMAP}", "swap", "swap", "defaults", 0))
        if ssd == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        want = FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines)
        self.assertEqual(self.out(f"fstab_text ABCD-1234 {MAP} '{SMAP if swap else ''}' {ssd}"), want)

    def test_fstab_nvme(self):
        # The A100 and the rehearsal: the swap, /tmp a tmpfs.
        self.fstab(True, "yes")

    def test_fstab_hard_disk(self):
        self.fstab(True, "no")

    def test_fstab_no_swap(self):
        self.fstab(False, "yes")

    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID} {SMAP} {SUUID}"),
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", "luks") + "\n"
                         + crypttab_py(SMAP, "UUID=" + SUUID, "none", "luks") + "\n")
        self.assertEqual(self.out(f"crypttab_text {MAP} {UUID}"),
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", "luks") + "\n")

    def test_openswap(self):
        # luksopenswaphookcfg's default lines, its four key=value lines set.
        self.assertEqual(self.out(f"openswap_text {SUUID} {SMAP} {MAP}"),
                         f"swap_device=/dev/disk/by-uuid/{SUUID}\ncrypt_swap_name={SMAP}\n"
                         f"keyfile_device=/dev/mapper/{MAP}\nkeyfile_filename=crypto_keyfile.bin\n"
                         "# keyfile_device_mount_options\n")


class Keyboard(Base):
    def test_xorg(self):
        self.assertEqual(self.out("xorg_keyboard_text us ''"),
                         "# Read and parsed by systemd-localed. It's probably wise not to edit this file\n"
                         "# manually too freely.\n"
                         'Section "InputClass"\n'
                         '        Identifier "system-keyboard"\n'
                         '        MatchIsKeyboard "on"\n'
                         '        Option "XkbLayout" "us"\n'
                         '        Option "XkbVariant" ""\n'
                         "EndSection\n")

    def test_default_keyboard(self):
        # The image's file had XKBOPTIONS=""; the module's has none.
        self.assertEqual(self.out("default_keyboard_text pc105 us ''"),
                         '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                         'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nBACKSPACE="guess"\n')

    def test_vconsole(self):
        self.assertEqual(self.out("vconsole_rewrite /nonexistent/vconsole.conf us"), "KEYMAP=us\n")
        f = self.tmpfile("FONT=x\n  KEYMAP=de\n")
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), "FONT=x\nKEYMAP=us\n")
        f = self.tmpfile("FONT=x\n")
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), "FONT=x\nKEYMAP=us\n")

    def test_vconsole_through_the_link(self):
        # The image's /etc/vconsole.conf is a link to default/keyboard: the
        # module writes KEYMAP= through it, then writes /etc/default/keyboard
        # whole, so the installed system keeps the link and has no KEYMAP=.
        # The script checks the link before and the result after, in that order.
        block = TEXT[TEXT.index("# --- locale (the time zone)"):TEXT.index("# --- luksbootkeyfile, luksopenswaphookcfg")]
        order = ['[[ $(readlink "$T/etc/vconsole.conf") == default/keyboard ]] || die',
                 'vconsole_rewrite "$T/etc/vconsole.conf"', 'cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"',
                 'xorg_keyboard_text "$KB_LAYOUT"', 'default_keyboard_text "$KB_MODEL"',
                 '[[ $(readlink "$T/etc/vconsole.conf") == default/keyboard ]] && ! grep -q \'^KEYMAP=\' "$T/etc/vconsole.conf" ||']
        where = [block.index(o) for o in order]
        self.assertEqual(where, sorted(where))
        # Replayed on a fake root: the link survives and holds no KEYMAP.
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        (d / "default").mkdir()
        (d / "default" / "keyboard").write_text('XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n')
        (d / "vconsole.conf").symlink_to("default/keyboard")
        self.out(f"vconsole_rewrite {d}/vconsole.conf us >{d}/v.new && cat {d}/v.new >{d}/vconsole.conf")
        self.assertIn("KEYMAP=us\n", (d / "default" / "keyboard").read_text())
        self.out(f"default_keyboard_text pc105 us '' >{d}/default/keyboard")
        self.assertTrue((d / "vconsole.conf").is_symlink())
        self.assertNotIn("KEYMAP=", (d / "vconsole.conf").read_text())
        # The rehearsal checks the same.
        self.assertIn('test "$(readlink /etc/vconsole.conf)" = default/keyboard && ! grep -q "^KEYMAP=" /etc/vconsole.conf', QTEXT)
        self.assertNotIn("grep -qx KEYMAP=us", QTEXT)


# Linux Lite 8.2's /etc/default/grub, as the ISO's squashfs has it.
GRUB_IMAGE = """# If you change this file, run 'update-grub' afterwards to update
# /boot/grub/grub.cfg.
# For full documentation of the options in this file, see:
#   info -f grub -n 'Simple configuration'

GRUB_DEFAULT=0
GRUB_TIMEOUT_STYLE=hidden
GRUB_TIMEOUT=0
#GRUB_DISTRIBUTOR='Linux Lite'
#lkm-original# GRUB_DISTRIBUTOR=`lsb_release -i -s 2> /dev/null || echo Debian`
GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"
GRUB_CMDLINE_LINUX=""

# Linux Lite Grub background
GRUB_BACKGROUND="/boot/grub_linux_lite.png"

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

# lite-kernel-manager: GRUB_DISTRIBUTOR override
GRUB_DISTRIBUTOR="Linux Lite"
"""


class Grub(Base):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.f = Path(self.tmp.name, "grub")

    def test_cmdline(self):
        self.f.write_text(GRUB_IMAGE)
        out = self.out(f"grub_cmdline {UUID} {MAP} yes {SMAP} $(grub_default_params {self.f})")
        self.assertEqual(out, f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash resume=/dev/mapper/{SMAP}\n")

    def test_cmdline_no_swap_no_plymouth_extras(self):
        out = self.out(f"grub_cmdline {UUID} {MAP} no '' quiet splash resume=/dev/x nomodeset root=/dev/y")
        self.assertEqual(out, f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} nomodeset\n")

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
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash resume=/dev/mapper/{SMAP}"
        got = self.out(f"grub_default_rewrite {self.f} '{cmd}' 'Linux Lite' yes")
        want = self.rewrite_py(GRUB_IMAGE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{cmd}'", "GRUB_DISTRIBUTOR": "'Linux Lite'",
                                            "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        lines = got.splitlines()
        # The commented line becomes the setting; lite-kernel-manager's
        # later one stays; the cryptodisk line goes at the end.
        self.assertEqual(lines[8], "GRUB_DISTRIBUTOR='Linux Lite'")
        self.assertEqual(lines[9], "#lkm-original# GRUB_DISTRIBUTOR=`lsb_release -i -s 2> /dev/null || echo Debian`")
        self.assertEqual(lines[10], f"GRUB_CMDLINE_LINUX_DEFAULT='{cmd}'")
        self.assertEqual(lines[-2], 'GRUB_DISTRIBUTOR="Linux Lite"')
        self.assertEqual(lines[-1], "GRUB_ENABLE_CRYPTODISK=y")
        self.assertNotIn("SAVEDEFAULT", got)

    def test_rewrite_existing_cryptodisk(self):
        text = "#GRUB_ENABLE_CRYPTODISK=n\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"\n"
        self.f.write_text(text)
        got = self.out(f"grub_default_rewrite {self.f} 'quiet' 'Linux Lite' yes")
        self.assertEqual(got, self.rewrite_py(text, {"GRUB_CMDLINE_LINUX_DEFAULT": "'quiet'", "GRUB_DISTRIBUTOR": "'Linux Lite'",
                                                    "GRUB_ENABLE_CRYPTODISK": "y"}))
        self.assertTrue(got.startswith("GRUB_ENABLE_CRYPTODISK=y\n"))


class Locale(Base):
    def test_locale_gen_image(self):
        # The image's locale.gen has en_US.UTF-8 on already: an empty block.
        f = self.tmpfile("# This file lists locales.\n# de_DE.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\n", ".gen")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         "# This file lists locales.\n# de_DE.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\n"
                         "\n###\n#\n# Locales enabled by Calamares\n")

    def test_locale_gen_commented(self):
        f = self.tmpfile("# en_US ISO-8859-1\n# en_US.UTF-8 UTF-8\n", ".gen")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         "# en_US ISO-8859-1\n# en_US.UTF-8 UTF-8\n\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n")

    def test_locale_gen_script_call(self):
        # The script's call: LANG en_US (already active in the image's file),
        # LC_* fr_FR (Europe/Paris's default): only fr_FR's line in the block,
        # in the file's line order, whatever the arguments' order.
        text = "# This file lists locales.\n# de_DE.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n# fr_FR ISO-8859-1\n# fr_FR.UTF-8 UTF-8\n# fr_FR@euro ISO-8859-15\n"
        f = self.tmpfile(text, ".gen")
        want = text + "\n###\n#\n# Locales enabled by Calamares\nfr_FR.UTF-8 UTF-8\n"
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8 fr_FR.UTF-8"), want)
        self.assertEqual(self.out(f"locale_gen_rewrite {f} fr_FR.UTF-8 en_US.UTF-8"), want)
        self.assertEqual(self.out(f"locale_gen_rewrite {f} fr_FR.UTF-8"), want)
        self.assertIn('locale_gen_rewrite "$T/etc/locale.gen" "$LOCALE" "$LC_LOCALE"', TEXT)

    def test_locale_gen_missing(self):
        f = self.tmpfile("en_US.UTF-8 UTF-8\n", ".gen")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8 fr_FR.UTF-8"),
                         "en_US.UTF-8 UTF-8\n\n###\n#\n# Locales enabled by Calamares\n# Missing: fr_FR.UTF-8\n")

    def test_locale_conf(self):
        keys = ["LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8 fr_FR.UTF-8"),
                         "LANG=en_US.UTF-8\n" + "".join(f"{k}=fr_FR.UTF-8\n" for k in keys))
        self.assertEqual(keys, sorted(keys))
        self.assertEqual(pinned("LOCALE"), "en_US.UTF-8")
        self.assertEqual(pinned("LC_LOCALE"), "fr_FR.UTF-8")
        for target in ('"$T/etc/locale.conf"', '"$T/etc/default/locale"'):
            self.assertIn(f'locale_conf_text "$LOCALE" "$LC_LOCALE" >{target}', TEXT)

    def test_locale_supported_guard(self):
        # The LC_* default holds only while SUPPORTED has fr_FR.UTF-8 and no en_FR.
        self.assertIn("grep -qx 'fr_FR.UTF-8 UTF-8' \"$L/usr/share/i18n/SUPPORTED\"", TEXT)
        self.assertIn("grep -q '^en_FR' \"$L/usr/share/i18n/SUPPORTED\"", TEXT)
        self.assertLess(TEXT.index("/usr/share/i18n/SUPPORTED"), TEXT.index('locale_gen_rewrite "$T/etc/locale.gen"'))

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text a100"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  a100\n")


# Linux Lite 8.2's /etc/lightdm/lightdm.conf, as the ISO's squashfs has it.
LIGHTDM_IMAGE = """[LightDM]

[Seat:*]
user-session=xfce
allow-guest=false
autologin-guest=false
autologin-user=linux
autologin-user-timeout=0
greeter-setup-script=/usr/bin/numlockx on

[SeatDefaults]
allow-guest=false
autologin-guest=false
autologin-user=linux
autologin-user-timeout=0
"""


def set_autologin_py(text):
    """DMlightdm.set_autologin(username, False, ...) on an existing file."""
    lines = text.splitlines(True)
    if "[SeatDefaults]" not in lines and "[Seat:*]" not in lines:
        lines = ["[Seat:*]\n"] + lines
    return "".join("#autologin-user=\n" if "autologin-user=" in line else line for line in lines)


class Lightdm(Base):
    def test_image_file(self):
        f = self.tmpfile(LIGHTDM_IMAGE)
        got = self.out(f"lightdm_autologin_off {f}")
        self.assertEqual(got, set_autologin_py(LIGHTDM_IMAGE))
        # readlines keeps the newlines, so "[Seat:*]" is never "in" them: a
        # second one goes first.  autologin-user-timeout= stays (no
        # "autologin-user=" in it).
        self.assertTrue(got.startswith("[Seat:*]\n[LightDM]\n"))
        self.assertEqual(got.count("#autologin-user=\n"), 2)
        self.assertEqual(got.count("autologin-user-timeout=0\n"), 2)
        self.assertNotRegex(got, r"(?m)^autologin-user=")

    def test_unterminated_last_line(self):
        # Only an unterminated last line can equal "[Seat:*]" or
        # "[SeatDefaults]"; the script's awk ends every line it writes.
        for text in ("a=1\n[Seat:*]", "autologin-user=x\n[SeatDefaults]", "[Seat:*]\nautologin-user=x"):
            f = self.tmpfile(text)
            want = set_autologin_py(text)
            if not want.endswith("\n"):
                want += "\n"
            self.assertEqual(self.out(f"lightdm_autologin_off {f}"), want, text)
        self.assertTrue(set_autologin_py("[Seat:*]\nautologin-user=x").startswith("[Seat:*]\n[Seat:*]\n"))
        self.assertFalse(set_autologin_py("a=1\n[Seat:*]").startswith("[Seat:*]"))


# Linux Lite 8.2's image: no /etc/shadow, every passwd line "x"; useradd
# then puts "!" in passwd and chpasswd (as the installer's usermod -p) the hash.
HASH = "$y$j9T$saltsaltsaltsaltsalt0$hashhashhashhashhashhashhashhashhashhashhas"


class Passwords(Base):
    def root(self, passwd, shadow=None):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        os.mkdir(os.path.join(d, "etc"))
        Path(d, "etc", "passwd").write_text(passwd)
        if shadow is not None:
            Path(d, "etc", "shadow").write_text(shadow)
        return d

    def field(self, root, user="tester"):
        return self.out(f"user_pw_field {shlex.quote(root)} {user}").rstrip("\n")

    def test_hash_in_passwd_without_shadow(self):
        d = self.root(f"root:x:0:0:root:/root:/bin/bash\ntester:{HASH}:1000:1000:tester:/home/tester:/bin/bash\n")
        self.assertEqual(self.field(d), HASH)
        self.assertEqual(self.field(d, "root"), "x")
        self.assertEqual(self.field(d, "nobody"), "")
        d = self.root("tester:!:1000:1000:tester:/home/tester:/bin/bash\n")
        self.assertEqual(self.field(d), "!")

    def test_shadow_when_passwd_says_x(self):
        d = self.root("root:x:0:0::/root:/bin/bash\ntester:x:1000:1000::/home/tester:/bin/bash\n",
                      f"root:*:20000:0:99999:7:::\ntester:{HASH}:20000:0:99999:7:::\n")
        self.assertEqual(self.field(d), HASH)
        self.assertEqual(self.field(d, "root"), "*")
        # A shadow line with an empty field is empty, not passwd's "x".
        d = self.root("tester:x:1000:1000::/home/tester:/bin/bash\n", "tester::20000:0:99999:7:::\n")
        self.assertEqual(self.field(d), "")
        # No shadow line: passwd's "x" stays.
        d = self.root("tester:x:1000:1000::/home/tester:/bin/bash\n", "root:*:20000:0:99999:7:::\n")
        self.assertEqual(self.field(d), "x")

    def test_hash_kind(self):
        for f, want in ((HASH, "$y$j9T$"), ("$6$salt$hash", "$6$"), ("$y$$", "$y$$"), ("!", "!"), ("!!", "!!"),
                        ("*", "*"), ("", "empty"), ("x", "x"), ("!" + HASH, "!$y$j9T$"), ("!x", "!x"),
                        ("plaintext", "an unrecognised field"), ("$nodollar", "an unrecognised field")):
            got = self.out(f"hash_kind {shlex.quote(f)}")
            self.assertEqual(got, want + "\n", f)
            self.assertNotIn("salt", got)

    def test_check_reads_the_files_not_nss(self):
        self.assertIn("chpasswd -c YESCRYPT", TEXT)
        self.assertNotRegex(TEXT, r"(?m)^[^#]*getent shadow")
        self.assertIn('hash=$(user_pw_field "$T" "$USERNAME")', TEXT)
        self.assertIn("[[ $hash == '$y$j9T$'* ]] ||", TEXT)
        self.assertIn('$(hash_kind "$hash")', TEXT)
        # The password only on chpasswd's stdin, never printed.
        users = TEXT[TEXT.index("# --- users ---"):TEXT.index("# --- displaymanager ---")]
        for line in users.splitlines():
            if re.search(r"\$pw\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'^pw=|>"\$T/root/tester-password"$|\| in_root chpasswd -c YESCRYPT$|^unset pw$',
                                          line.strip()), line)
        # The hash itself only tested, and named in a message by hash_kind.
        rest = users.replace("[[ $hash == ", "").replace('$(hash_kind "$hash")', "")
        self.assertNotRegex(rest, r"\$\{?hash\b")
        # The rehearsal: passwd's field, shadow's only for an "x" with a line.
        self.assertNotIn("getent shadow tester | cut", QTEXT)
        self.assertIn('case $(pwf tester) in "\\$y\\$j9T\\$"*)', QTEXT)
        self.assertIn('case $(pwf root) in x|"!"*|"*"*)', QTEXT)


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
            self.assertNotIn(p.decode("latin-1"), out.replace("linuxlite-bootstrap:", ""))


class HostSwaps(unittest.TestCase):
    """The rescue's own swaps, off while the script installs and on again
    after, with stand-ins for systemctl, systemd-escape, swapoff and swapon.
    zram-generator's systemd-zram-setup@zram0.service is BindsTo=
    dev-zram0.swap, so a bare swapoff of zram0 resets the device and a bare
    swapon then fails ("read swap header failed", the first rehearsal): a
    unit's swap goes off and on through systemctl."""

    HEAD = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n"

    def swaps(self, *entries):
        return self.HEAD + "".join(f"{d:<40}partition\t4018552\t\t0\t\t{p}\n" for d, p in entries)

    def run_sh(self, before, after, body, units=(), fail="", path=None):
        """before: /proc/swaps when the swaps go off; after: when they come
        back; units: the active swap units; fail: a systemctl verb that fails.
        Returns rc, stdout, stderr, the commands run."""
        t = Path(tempfile.mkdtemp(prefix="ll-swaps-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "before").write_text(before)
        (t / "after").write_text(after)
        log = t / "log"
        log.write_text("")
        stubs = (f"LOG={log}\n"
                 "swapoff() { echo \"swapoff $*\" >>\"$LOG\"; }\n"
                 "swapon() { echo \"swapon $*\" >>\"$LOG\"; }\n")
        if path is None:
            stubs += ("systemd-escape() { [ \"$1 $2\" = '-p --suffix=swap' ] || return 1; local p=${3#/}; "
                      "printf '%s.swap\\n' \"${p//\\//-}\"; }\n"
                      "systemctl() { case $1 in show) [ \"$2 $3\" = '--property=ActiveState --value' ] || return 1; "
                      f"case ' {' '.join(units)} ' in *\" $4 \"*) echo active ;; *) echo inactive ;; esac ;; "
                      f"{fail or 'no-such-verb'}) echo \"systemctl $*\" >>\"$LOG\"; return 1 ;; "
                      "*) echo \"systemctl $*\" >>\"$LOG\" ;; esac; }\n")
        script = ("set -euo pipefail\nHOST_SWAPS=()\n" + function("die") + function("swap_unit") +
                  function("host_swaps_off") + function("host_swaps_back") + stubs +
                  f"PROC_SWAPS={t}/after\n" + body.replace("BEFORE", f"{t}/before"))
        env = None
        if path is not None:
            # No systemd at all: only the tools the functions need.
            (t / "bin").mkdir()
            for tool in ("tail", "awk"):
                os.symlink(shutil.which(tool), t / "bin" / tool)
            env = {"PATH": str(t / "bin")}
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30, env=env)
        return r.returncode, r.stdout, r.stderr, log.read_text().splitlines()

    def test_zram_unit_off_and_on_through_systemctl(self):
        zram = self.swaps(("/dev/zram0", 100))
        rc, out, err, cmds = self.run_sh(zram, zram, 'host_swaps_off BEFORE\nprintf "<%s>\\n" "${HOST_SWAPS[@]}"\n'
                                         'host_swaps_back\necho "left: ${#HOST_SWAPS[@]}"\n', units=["dev-zram0.swap"])
        self.assertEqual(rc, 0, err)
        self.assertEqual(err, "")
        self.assertEqual(cmds, ["systemctl stop dev-zram0.swap", "systemctl start dev-zram0.swap"])
        self.assertEqual(out.splitlines(), [
            "the rescue's swap /dev/zram0 is off until the end (priority 100, dev-zram0.swap)",
            "</dev/zram0 100 dev-zram0.swap>", "left: 0"])

    def test_bare_swaps_by_swapoff_and_swapon(self):
        # No unit holds them: swapoff, then swapon with the priority it had
        # (none for the kernel's own negative count).
        before = self.swaps(("/dev/sdb2", 5), ("/swapfile", -2))
        after = self.swaps(("/dev/sdb2", 5), ("/swapfile", -3))
        rc, out, err, cmds = self.run_sh(before, after, "host_swaps_off BEFORE\nhost_swaps_back\n")
        self.assertEqual(rc, 0, err)
        self.assertEqual(err, "")
        self.assertEqual(cmds, ["swapoff /dev/sdb2", "swapoff /swapfile", "swapon -p 5 /dev/sdb2", "swapon /swapfile"])
        self.assertIn("the rescue's swap /dev/sdb2 is off until the end (priority 5)\n", out)

    def test_no_systemd(self):
        rc, out, err, cmds = self.run_sh(self.swaps(("/dev/zram0", 100)), self.swaps(("/dev/zram0", 100)),
                                         "host_swaps_off BEFORE\nhost_swaps_back\n", path="bare")
        self.assertEqual(rc, 0, err)
        self.assertEqual(cmds, ["swapoff /dev/zram0", "swapon -p 100 /dev/zram0"])

    def test_back_only_warns(self):
        zram = self.swaps(("/dev/zram0", 100))
        body = "host_swaps_off BEFORE\nhost_swaps_back\necho done\n"
        rc, out, err, _ = self.run_sh(zram, self.HEAD, body, units=["dev-zram0.swap"])
        self.assertEqual((rc, out.splitlines()[-1]), (0, "done"), err)
        self.assertIn("the rescue's swap /dev/zram0 isn't on again", err)
        rc, out, err, _ = self.run_sh(zram, self.swaps(("/dev/zram0", 50)), body, units=["dev-zram0.swap"])
        self.assertEqual(rc, 0, err)
        self.assertIn("the rescue's swap /dev/zram0 is on again with priority 50, not 100", err)
        rc, out, err, _ = self.run_sh(zram, self.HEAD, body, units=["dev-zram0.swap"], fail="start")
        self.assertEqual(rc, 0, err)
        self.assertIn("couldn't start dev-zram0.swap (/dev/zram0) again", err)

    def test_off_stops_when_a_swap_stays_on(self):
        zram = self.swaps(("/dev/zram0", 100))
        rc, out, err, _ = self.run_sh(zram, zram, "host_swaps_off BEFORE\necho past\n", units=["dev-zram0.swap"], fail="stop")
        self.assertEqual(rc, 1)
        self.assertNotIn("past", out)
        self.assertIn("couldn't stop the rescue's swap /dev/zram0 (dev-zram0.swap)", err)

    def test_cleanup_and_the_end_bring_them_back(self):
        self.assertIn("host_swaps_back", function("cleanup"))
        self.assertEqual(TEXT.count('host_swaps_off "$PROC_SWAPS"'), 1)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: linuxlite-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/linuxlite", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("linuxlite-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-LINUXLITE-INSTALL-OK", QTEXT)
        self.assertIn("echo BKO-LINUXLITE-INSTALL-OK", TEXT)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOLLTEST HOST=lltest$")
        self.assertRegex(QTEXT, r"(?m)^PORT=\$\{4:-2986\}$")
        # Every other rehearsal's default port differs.
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotIn("PORT=${4:-2986}", other.read_text(), other.name)

    def test_ssh_under_timeout(self):
        self.assertIn('timeout --foreground "${ON_TIMEOUT:-900}" ssh', QTEXT)
        n = 0
        for line in QTEXT.splitlines():
            if line.lstrip().startswith("#"):
                continue
            for m in re.finditer(r"(?<![\w.-])(ssh|scp) ", line):
                n += 1
                self.assertRegex(line[:m.start()], r"\btimeout\b", line)
        # on() and the two scp lines at least: the loop never passes empty.
        self.assertGreaterEqual(n, 3)


class RehearsalBs1(unittest.TestCase):
    """The rehearsal's BackShot1 phases, as text: the fake mybig512, the
    scripts `backshot1 stage` puts on the drive, the record family A, the
    four boots."""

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
        for want in ("vm rescue rescue", "vm linuxlite drive typed", 'vm "$n" "$how" typed',
                     "later linuxlite-drive drive", "later linuxlite-nodrive -", "adopt linuxlite\n",
                     "bs1-verify --unlock", "UNLOCK=attended", "no_leak /etc /root /var/log /boot"):
            self.assertIn(want, QTEXT)
        # Family A: the drive never opens a volume, so no boot waits for it
        # untyped, and none says UNLOCK=drive.
        self.assertNotIn("UNLOCK=drive", QTEXT)
        self.assertNotIn("vm linuxlite-drive drive\n", QTEXT)
        # GRUB's prompt on the console (console-boot.py), then the keyboard.
        self.assertIn('wrap=(python3 "$HERE/../console-boot.py" "$W/console-$1.log" "$PASS" --)', QTEXT)
        self.assertTrue((TESTVM / "console-boot.py").is_file())
        self.assertTrue((TESTVM / "omarchy" / "type-luks-passphrase.py").is_file())
        self.assertIn("Slot [0-9]+ opened", QTEXT)
        self.assertRegex((TESTVM / "console-boot.py").read_text(), r"enter passphrase")

    def qemu_argv(self, *args):
        """vm()'s command line (console-boot.py's, then QEMU's), run for
        real with stand-ins for both."""
        t = Path(tempfile.mkdtemp(prefix="ll-vm-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "realworld").mkdir()
        log = t / "argv"
        for name in ("bin/qemu-system-x86_64", "console-boot.py"):
            p = t / name
            p.write_text(f"#!/bin/sh\nprintf '%s\\n' \"$0\" \"$@\" >>{log}\n")
            os.chmod(p, 0o755)
        (t / "bin/python3").write_text(f"#!/bin/sh\ncase $1 in -c) exit 0 ;; esac\nexec \"$@\"\n")
        os.chmod(t / "bin/python3", 0o755)
        script = (f"set -euo pipefail\nW={t} OVMF=/o PORT=29999 INTERNAL=/i.qcow2 HERE={t}/realworld PASS={t}/pass\n"
                  "SERIAL=BKOLLTEST BIG=mybig512\n" + function("die", QTEXT) + function("vm", QTEXT) +
                  f"vm {' '.join(args)}\nwait\n")
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{t}/bin:/usr/bin:/bin"})
        self.assertEqual(r.returncode, 0, r.stderr)
        return log.read_text().splitlines()

    def test_vm_command_lines(self):
        argv = self.qemu_argv("rescue", "rescue")
        self.assertTrue(argv[0].endswith("qemu-system-x86_64"))
        self.assertIn("nvme,drive=internal,serial=BKOLLTEST", argv)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", argv)
        self.assertIn("usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512", argv)
        self.assertTrue(argv[argv.index("-serial") + 1].endswith("/console-rescue.log"))
        self.assertIn("nvme,drive=internal,serial=BKOLLTEST", argv)
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", argv)
        # The installed disk: console-boot.py around QEMU, the console on
        # stdio, the NVMe first.
        argv = self.qemu_argv("linuxlite", "drive", "typed")
        self.assertTrue(argv[0].endswith("console-boot.py"))
        self.assertEqual(argv[2:4], [argv[2], "--"])
        self.assertTrue(argv[2].endswith("/pass"))
        self.assertEqual(argv[argv.index("-serial") + 1], "stdio")
        self.assertIn("nvme,drive=internal,serial=BKOLLTEST,bootindex=1", argv)
        self.assertIn("usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512", argv)
        self.assertFalse([a for a in argv if "drive=stick" in a])
        argv = self.qemu_argv("linuxlite-nodrive", "-", "typed")
        self.assertFalse([a for a in argv if a.startswith("usb-storage")])

    def test_record_wanted(self):
        """want_family_a against a record as bs1-luks writes one (lk_record,
        its values lk_q-quoted, sourced and printed by REC_FIELDS), the
        reason grub_luks_reason's words."""
        common = (BS1 / "bs1-common").read_text()
        reason_fn = function("grub_luks_reason", common)
        luks = (BS1 / "bs1-luks").read_text()
        self.assertIn("lk_grub_luks \"$vols\"", luks)
        tmp = Path(tempfile.mkdtemp(prefix="ll-rec-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        (tmp / "grub").write_text("GRUB_ENABLE_CRYPTODISK=y\n")
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        script = (f"GRUB_DEFAULTS={tmp}/grub\n{reason_fn}{function('lk_q', luks)}{function('lk_record', luks)}"
                  f"BACKUP_LABEL=mybig512 LUKS_WAIT=30\n"
                  f"lk_record A initramfs-tools ext4 '' '' \"$(grub_luks_reason {MAP})\" >{tmp}/rec\n"
                  f". {tmp}/rec && {fields}\n{function('want_family_a', QTEXT)}want_family_a\n")
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        rec, want = r.stdout.splitlines()
        self.assertRegex(rec, want)
        self.assertTrue(rec.endswith(f"(GRUB_ENABLE_CRYPTODISK=y in {tmp}/grub)"), rec)


def language_chain(lang):
    """Linux Lite's calamares-write-language-chain.sh (shellprocess, its
    third step): the LANGUAGE line it appends to /etc/default/locale, from
    LANG (read from the ISO's squashfs, 2026-12-11)."""
    base = lang.split(".", 1)[0]
    short = base.split("_", 1)[0]
    return f"LANGUAGE={base}:en" if short == "en" else f"LANGUAGE={base}:{short}:en"


KNOWN_LINE = "user@110.service loaded failed failed User Manager for UID 110"
PAM_LINE = "user@110.service: Failed to set up PAM session: Operation not permitted"
CHKPWD_LINE = "could not obtain user info (lightdm)"


class RehearsalChecks(unittest.TestCase):
    """The rehearsal's boot checks, run from its text: the locale.conf it
    wants, the one failed unit the image makes itself (rehearsal run 3), and
    what a failed check prints."""

    def run_q(self, body, env=None):
        script = ("set -euo pipefail\nfails=()\n" + function("check", QTEXT) + function("found", QTEXT) +
                  function("checkv", QTEXT) + function("other_failed", QTEXT) +
                  function("want_locale_conf", QTEXT) + body)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30, env=env)
        return r

    def test_locale_conf_wanted(self):
        # localecfg's file (the script's own locale_conf_text), then the
        # helper's LANGUAGE line: eleven lines, as on run 3's disk.
        r = subprocess.run([BASH, "-c", function("locale_conf_text") + "locale_conf_text en_US.UTF-8 fr_FR.UTF-8"],
                           capture_output=True, text=True, timeout=30)
        localecfg = r.stdout
        want = self.run_q("want_locale_conf\n").stdout
        self.assertEqual(want, localecfg + language_chain("en_US.UTF-8") + "\n")
        self.assertEqual(len(want.splitlines()), 11)
        self.assertTrue(want.endswith("\nLANGUAGE=en_US:en\n"))
        self.assertEqual(language_chain("fr_FR.UTF-8"), "LANGUAGE=fr_FR:fr:en")
        self.assertEqual(pinned("LOCALE"), "en_US.UTF-8")
        # The helper runs in shellprocess, after localecfg wrote the file.
        self.assertIn("/usr/libexec/linuxlite/calamares-write-language-chain.sh", SHELLPROCESS)
        self.assertLess(TEXT.index('locale_conf_text "$LOCALE" "$LC_LOCALE" >"$T/etc/default/locale"'),
                        TEXT.index("sp /usr/libexec/linuxlite/calamares-write-language-chain.sh"))
        # The check compares the whole file, and no longer counts ten lines.
        self.assertIn('cmp -s "$W/linuxlite-locale.want" "$W/linuxlite-locale.conf"', QTEXT)
        self.assertNotIn("wc -l </etc/locale.conf", QTEXT)

    def known_failed(self, passwd_field="x", shadow=False, journal=PAM_LINE, chkpwd=CHKPWD_LINE):
        # Run 3's journal (cage, 2026-12-11): unix_chkpwd's line, then
        # (systemd)'s; the stub journalctl gives unix_chkpwd's for -t.
        t = Path(tempfile.mkdtemp(prefix="ll-known-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        stubs = {"id": "echo 110",
                 "getent": f"echo 'lightdm:{passwd_field}:110:122:Light Display Manager:/var/lib/lightdm:/bin/false'",
                 "journalctl": (f"case \"$*\" in *'-t unix_chkpwd'*) printf '%s\\n' '{chkpwd}' ;;"
                                f" *) printf '%s\\n' 'something else' '{chkpwd}' '{journal}' ;; esac")}
        for name, body in stubs.items():
            (t / "bin" / name).write_text(f"#!/bin/sh\n{body}\n")
            os.chmod(t / "bin" / name, 0o755)
        if shadow:
            (t / "shadow").write_text("lightdm:*:20000:0:99999:7:::\n")
        cmd = re.search(r"^KNOWN_FAILED='(.*?)'$", QTEXT, re.M | re.S).group(1)
        self.assertIn("test ! -e /etc/shadow", cmd)
        cmd = cmd.replace("/etc/shadow", str(t / "shadow"))
        r = subprocess.run(["sh", "-c", cmd], capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{t}/bin:/usr/bin:/bin"})
        return r.stdout

    def test_known_failed_only_for_its_cause(self):
        self.assertEqual(self.known_failed(), KNOWN_LINE + "\n")
        self.assertEqual(self.known_failed(shadow=True), "")
        self.assertEqual(self.known_failed(passwd_field="!"), "")
        self.assertEqual(self.known_failed(journal="user@110.service: Main process exited, code=exited, status=1/FAILURE"), "")
        # PAM refused for another reason than lightdm's missing shadow entry.
        self.assertEqual(self.known_failed(chkpwd="something else"), "")
        self.assertIn('journalctl -b -o cat -t unix_chkpwd | grep -qx "could not obtain user info (lightdm)"', QTEXT)

    def test_other_failed(self):
        t = Path(tempfile.mkdtemp(prefix="ll-failed-"))
        self.addCleanup(shutil.rmtree, t, True)
        other = "foo.service loaded failed failed Foo"
        (t / "failed").write_text(f"{KNOWN_LINE}\n{other}\n")
        (t / "known").write_text(KNOWN_LINE + "\n")
        (t / "none").write_text("")
        (t / "only").write_text(KNOWN_LINE + "\n")
        (t / "uid").write_text(KNOWN_LINE.replace("110", "111") + "\n")
        r = self.run_q(f"other_failed {t}/failed {t}/known; echo .; other_failed {t}/failed {t}/none; echo .;"
                       f" other_failed {t}/only {t}/known; echo .; other_failed {t}/uid {t}/known\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"{other}\n.\n{KNOWN_LINE}\n{other}\n.\n.\n{KNOWN_LINE.replace('110', '111')}\n")
        # booted() checks what is left, and keeps the boot's evidence.
        booted = function("booted", QTEXT)
        self.assertIn('on root "$KNOWN_FAILED" >"$W/$n-failed-known.txt"', booted)
        self.assertIn('test ! -s "$W/$n-failed-other.txt"', booted)
        self.assertNotIn('test ! -s "$W/$n-failed.txt"', booted)
        self.assertIn("journalctl -b -p warning -o short-monotonic --no-pager | tail -n 400", booted)
        self.assertIn('>"$W/$n-journal-warnings.txt"', booted)
        self.assertIn('>"$W/$n-failed-status.txt"', booted)

    def test_a_failed_check_prints_what_it_found(self):
        t = Path(tempfile.mkdtemp(prefix="ll-found-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "pass").write_text("sekritpassphrase")
        lines = "".join(f"line {i}\\n" for i in range(40))
        r = self.run_q(f"PASS={t}/pass\n"
                       f"checkv good '@echo never' true\n"
                       f"checkv bad \"@printf 'value 1\\nthe sekritpassphrase here\\n{lines}'\" false\n"
                       "printf 'fails: %s\\n' \"${fails[@]}\"\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        out = r.stdout.splitlines()
        self.assertEqual(out[0], "  ok    good")
        self.assertEqual(out[1], "  FAIL  bad")
        self.assertEqual(out[2], "        found: value 1")
        self.assertNotIn("sekrit", r.stdout)
        self.assertEqual(sum(1 for line in out if line.startswith("        found: ")), 30)
        self.assertEqual(out[-1], "fails: bad")
        self.assertNotIn("never", r.stdout)

    def test_every_installed_boot_check_shows(self):
        # On the installed boots (booted, the first boot's checks, adopt),
        # every check but those naming their findings already is a checkv.
        start = QTEXT.index("# adopt NAME:")
        end = QTEXT.index("# later NAME DRIVE:")
        plain = [line.strip() for line in QTEXT[start:end].splitlines() if re.match(r"\s*check ", line)]
        self.assertEqual(sorted(plain), sorted([
            "check \"BackShot1's scripts staged on the drive\" timeout --foreground 600 scp \"${SCP_OPTS[@]}\" "
            "\"${names[@]}\" \"$HERE/../ostree_paths.py\" \"$W/bs1.conf\" \"root@127.0.0.1:$BS1/\"",
            "check \"the boot finished: $(cat \"$W/$n-state.txt\")\" grep -qxE 'running|degraded' \"$W/$n-state.txt\"",
            "check \"the passphrase is in no file of /etc, /root or /boot\" no_leak /etc /root /boot"]))
        # The tester's show names the hash's kind, never the hash.
        show = QTEXT[QTEXT.index('checkv "the user tester'):QTEXT.index("pwf() {")]
        self.assertIn('echo "$u: $k (from $f)"', show)
        self.assertNotRegex(show, r'echo[^;]*\$p\b')


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


def conf(name):
    """A testbed conf's plain assignments (backshot1/NAME.conf)."""
    out = {}
    for line in (BS1 / f"{name}.conf").read_text().splitlines():
        m = re.match(r"^([A-Z_][A-Z0-9_]*)=(\S*)$", line)
        if m:
            out[m.group(1)] = m.group(2)
    return out


class Testbeds(Base):
    """The script on each BackShot1 testbed: what `backshot1 bootstrap`
    gives it (the conf's INTERNAL_SERIAL and SOURCE_HOST, the ISO and the
    keys on the drive, whatever the drive is), and g3's SATA disk."""

    TESTBEDS = ("a100", "x13", "g3")

    def test_each_conf_is_a_command_line(self):
        d = "/mnt/bs1-backup/backshot1"
        for t in self.TESTBEDS:
            c = conf(t)
            self.assertEqual(c["SOURCE_HOST"], t)
            self.assertTrue(c["BACKUP_LABEL"].startswith("bs1-"), t)
            r = subprocess.run([BASH, str(SCRIPT), c["INTERNAL_SERIAL"], f"{d}/bootstrap/bs-linuxlite/linux-lite-8.2-64bit.iso",
                                f"{d}/keys", c["SOURCE_HOST"]], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1, r.stderr)
            self.assertIn("run it as root", r.stderr, t)

    def test_no_testbed_in_the_script(self):
        # The drive and the machine come from the arguments alone.
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for t in self.TESTBEDS:
            c = conf(t)
            for k in ("INTERNAL_SERIAL", "BACKUP_LABEL", "ONBOARD_MACS"):
                self.assertNotIn(c[k], code, (t, k))
        for word in ("mybig512", "bs1-backup", "S7XMNF0Y787118", "TTSMA259LX00914", "214532A60C34"):
            self.assertNotIn(word, code)

    def test_g3_disk(self):
        # g3: a 477 GB SATA SSD (512-byte sectors) and 16 GB of RAM, of
        # which MemTotal shows less: over 8 GiB, so 8 GiB x 1.1, as the A100.
        for ram in (15_700_000_000, 16 * GIB):
            got = self.layout_of(512, 1000215216, ram)
            self.assertEqual(len(got), 4)
            self.assertTrue(got[3].endswith(f"size={9448928051 // 512 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"))
            start3 = int(got[3].split("start=")[1].split(",")[0])
            self.assertEqual(start3 + 9448928051 // 512 + 1, 1000215216 - 66)

    def layout_of(self, ss, total, ram):
        got = self.out(f"layout_sfdisk {ss} {total} {ram}").splitlines()
        self.assertEqual(got, layout_py(ss, total, ram))
        return got

    def test_sata_partition_names(self):
        part = function("part")
        for disk, want in (("/dev/sda", "/dev/sda1 /dev/sda2 /dev/sda3"), ("/dev/sdb", "/dev/sdb1 /dev/sdb2 /dev/sdb3"),
                           ("/dev/nvme0n1", "/dev/nvme0n1p1 /dev/nvme0n1p2 /dev/nvme0n1p3")):
            r = subprocess.run([BASH, "-c", f"DISK={disk}\n{part}echo $(part 1) $(part 2) $(part 3)"],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stdout.strip(), want)
        # The fstab module's disk for a SATA root partition, and its SSD test.
        self.assertEqual(self.out("fstab_module_disk /dev/sda2"), "sda\n")
        with tempfile.TemporaryDirectory() as t:
            Path(t, "sda", "queue").mkdir(parents=True)
            Path(t, "sda", "queue", "rotational").write_text("0\n")
            self.assertEqual(self.out(f"disk_ssd {t} sda"), "yes\n")


class SecureBoot(Base):
    def state(self, data):
        with tempfile.TemporaryDirectory() as t:
            v = Path(t, "SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
            if data is not None:
                v.write_bytes(data)
            return self.out(f"if secure_boot_on '{v}'; then echo on; else echo off; fi").strip()

    def test_variable(self):
        # efivarfs: four bytes of attributes (NV|BS|RT = 7), then the value.
        self.assertEqual(self.state(b"\x06\x00\x00\x00\x01"), "on")
        self.assertEqual(self.state(b"\x06\x00\x00\x00\x00"), "off")
        self.assertEqual(self.state(None), "off")

    def refused(self, make):
        with tempfile.TemporaryDirectory() as t:
            v = Path(t, "SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
            make(v)
            rc, out, err = self.sh(f"if secure_boot_on '{v}'; then echo on; else echo off; fi")
        self.assertEqual(rc, 1, (out, err))
        self.assertEqual(out, "")
        return err

    def test_fails_closed(self):
        # There but unreadable (a directory: od fails, root or not), empty,
        # attributes only, or a value that isn't 0 or 1: never "off".
        self.assertIn("can't read", self.refused(lambda v: v.mkdir()))
        self.assertIn("can't read", self.refused(lambda v: v.write_bytes(b"")))
        self.assertIn("can't read", self.refused(lambda v: v.write_bytes(b"\x06\x00\x00\x00")))
        self.assertIn("value is 2", self.refused(lambda v: v.write_bytes(b"\x06\x00\x00\x00\x02")))
        # A value of more than one byte: not SecureBoot's UINT8.
        self.assertIn("6 bytes", self.refused(lambda v: v.write_bytes(b"\x06\x00\x00\x00\x00\x00")))
        # A dangling link is there too.
        self.assertIn("can't read", self.refused(lambda v: v.symlink_to(Path(v.parent, "gone"))))

    def test_an_od_that_cannot_skip(self):
        # The rescue's od (Ubuntu 26.10's uutils 0.12) fails on an efivarfs
        # file read with -j ("cannot skip past end of combined input"), where
        # GNU od reads it: the QEMU rehearsal of 2026-12-19 died at once,
        # Secure Boot off.  Here an od that fails on -j or -N: the variable
        # is read whole, no skip.
        real = shutil.which("od")
        with tempfile.TemporaryDirectory() as bindir, tempfile.TemporaryDirectory() as t:
            od = Path(bindir, "od")
            od.write_text("#!/bin/sh\n"
                          "for a in \"$@\"; do case $a in -j*|-N*) "
                          "echo 'od: cannot skip past end of combined input' >&2; exit 1;; esac; done\n"
                          f"exec '{real}' \"$@\"\n")
            od.chmod(0o755)
            v = Path(t, "SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
            for data, want in ((b"\x06\x00\x00\x00\x00", "off"), (b"\x06\x00\x00\x00\x01", "on")):
                v.write_bytes(data)
                self.assertEqual(self.out(f"PATH='{bindir}':$PATH\n"
                                          f"if secure_boot_on '{v}'; then echo on; else echo off; fi").strip(), want)

    def test_od_failure_shown(self):
        # A failing od's own words go into the refusal, not to /dev/null.
        with tempfile.TemporaryDirectory() as bindir, tempfile.TemporaryDirectory() as t:
            od = Path(bindir, "od")
            od.write_text("#!/bin/sh\necho 'od: some read error' >&2\nexit 1\n")
            od.chmod(0o755)
            v = Path(t, "SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
            v.write_bytes(b"\x06\x00\x00\x00\x00")
            rc, out, err = self.sh(f"PATH='{bindir}':$PATH\n"
                                   f"if secure_boot_on '{v}'; then echo on; else echo off; fi")
        self.assertEqual((rc, out), (1, ""), err)
        self.assertIn("can't read", err)
        self.assertIn("od: some read error", err)

    def test_no_skip_in_the_read(self):
        body = function("secure_boot_on")
        self.assertNotRegex(body, r"\bod\b[^\n]* -[jN]")

    @unittest.skipIf(os.geteuid() == 0, "root reads a mode-000 file")
    def test_unreadable_file(self):
        def make(v):
            v.write_bytes(b"\x06\x00\x00\x00\x00")
            v.chmod(0)
        self.assertIn("can't read", self.refused(make))

    def test_efi_global_variable_guid(self):
        # SecureBoot lives under EFI_GLOBAL_VARIABLE's GUID, nowhere else.
        self.assertRegex(TEXT, r"\nSB_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c\n")
        self.assertEqual(TEXT.count("SecureBoot-"), 1)

    def test_refused_before_anything_is_touched(self):
        self.assertIn("SB_VAR=/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c\n", TEXT)
        sb = TEXT.index('! secure_boot_on "$SB_VAR" || die "Secure Boot is on')
        mounted = TEXT.index("findmnt -rn -t efivarfs /sys/firmware/efi/efivars >/dev/null || die")
        self.assertLess(mounted, sb)
        for later in ('step "checking $(basename "$ISO")"', "on_disk() {", 'mount -t tmpfs -o size=2G', 'step "erasing $DISK'):
            self.assertLess(sb, TEXT.index(later), later)


class DiskGuards(unittest.TestCase):
    """The disk's refusals: not USB, not the disk holding the ISO, the keys
    (the drive: on the testbeds a partition of the stick) or the stick, and
    nothing on it mounted; each fails closed."""

    def test_checks_fail_closed(self):
        self.assertIn('tran=$(lsblk -dno TRAN "$DISK") || die', TEXT)
        self.assertNotIn("[[ $(lsblk -dno TRAN", TEXT)
        self.assertIn('mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die', TEXT)
        self.assertIn('src=$(findmnt -nro SOURCE --target "$p") || die', TEXT)
        self.assertIn('on_disk "$src" "$p"', TEXT)
        self.assertIn('on_disk "$src" "the stick"', TEXT)
        self.assertIn("is a USB disk", TEXT)
        self.assertNotIn("holder()", TEXT)
        # All before the erase.
        erase = TEXT.index('step "erasing $DISK')
        for c in ('mps=$(lsblk -nro MOUNTPOINTS "$DISK")', 'on_disk "$src" "the stick"'):
            self.assertLess(TEXT.index(c), erase)

    def test_on_disk(self):
        # A fake lsblk/losetup/findmnt: g3's stick sdb, its partition 4 (the
        # drive bs1-g3) on it; /dev/md0 on sda and sdb; /dev/loop0 backed by
        # a file on /dev/sda2.
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            exe(b / "lsblk", "#!/bin/sh\nfor a; do d=$a; done\ncase $d in\n"
                "/dev/sdb4) printf '/dev/sdb4 part\\n/dev/sdb disk\\n' ;;\n"
                "/dev/md0) printf '/dev/md0 raid1\\n/dev/sda1 part\\n/dev/sda disk\\n/dev/sdb2 part\\n/dev/sdb disk\\n' ;;\n"
                "/dev/loop0) printf '/dev/loop0 loop\\n' ;;\n"
                "/dev/sda2) printf '/dev/sda2 part\\n/dev/sda disk\\n' ;;\n"
                "/dev/odd) printf '/dev/odd mpath\\n' ;;\n"
                "/dev/broken) exit 1 ;;\nesac\n")
            exe(b / "losetup", "#!/bin/sh\necho '/srv/x.img  '\n")
            exe(b / "findmnt", "#!/bin/sh\necho '/dev/sda2[/srv]'\n")
            fn = function("on_disk", TEXT)
            self.assertIn("[[ -b $s ]] || return 0", fn)
            fn = fn.replace("[[ -b $s ]]", "[[ $s == /dev/* ]]")
            for src, disk, want in (("/dev/sdb4", "/dev/sda", 0), ("/dev/sdb4", "/dev/sdb", 1),
                                    ("/dev/sdb4[/@]", "/dev/sdb", 1), ("/dev/md0", "/dev/sda", 1),
                                    ("/dev/md0", "/dev/nvme0n1", 0), ("/dev/loop0", "/dev/sda", 1),
                                    ("/dev/loop0", "/dev/sdb", 0), ("tmpfs", "/dev/sda", 0),
                                    ("/dev/odd", "/dev/sda", 1), ("/dev/broken", "/dev/sda", 1), ("", "/dev/sda", 1)):
                r = subprocess.run([BASH, "-c", "set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n"
                                    f"DISK={disk}\n{fn}on_disk '{src}' it; echo fine"],
                                   capture_output=True, text=True, timeout=30,
                                   env={"PATH": f"{b}:/usr/bin:/bin", "LC_ALL": "C"})
                self.assertEqual(r.returncode, want, (src, disk, r.stdout, r.stderr))
                self.assertEqual("fine" in r.stdout, want == 0, (src, disk, r.stdout))


class RealRunDoc(unittest.TestCase):
    """docs/design/linuxlite.md's g3 command line against g3.conf, the script
    and `backshot1 bootstrap`'s placeholders."""

    def command(self):
        doc = DOC.read_text()
        m = re.search(r"^bs bootstrap bs-linuxlite linuxlite-bootstrap\.sh (.*?)(?: 2>&1 \| tee \S+)?$",
                      doc.replace("\\\n", " "), re.M)
        self.assertIsNotNone(m, "no `bs bootstrap bs-linuxlite` line in linuxlite.md")
        return shlex.split(re.sub(r"\s+", " ", m.group(1)))

    def test_g3_command(self):
        a = self.command()
        g3 = conf("g3")
        self.assertEqual(a[a.index("--erase-serial") + 1], g3["INTERNAL_SERIAL"])
        last = [line for line in TEXT.splitlines() if line.startswith("echo BKO-")][-1].split()[1]
        self.assertEqual(a[a.index("--ok") + 1], last)
        self.assertEqual(TEXT.rstrip().splitlines()[-2:], [f"echo {last}", "trap - EXIT"])
        inputs = [a[i + 1] for i, x in enumerate(a) if x == "--input"]
        self.assertEqual([i.rsplit("/", 1)[1] for i in inputs],
                         ["linux-lite-8.2-64bit.iso", "linux-lite-8.2-64bit.iso.sha256"])
        for i in inputs:
            host = i.split(":", 1)[0]
            self.assertIn(host, ("cage", "czerny"))
        # The script's four arguments, in its order.
        self.assertEqual(a[a.index("--") + 1:], ["{SERIAL}", "{INPUT:linux-lite-8.2-64bit.iso}", "{KEYS}", "{HOST}"])
        self.assertIn("SERIAL=$1 ISO=$2 KEYS=$3 HOST=$4", TEXT)

    def test_doc_names_g3s_drive_and_switch(self):
        doc = DOC.read_text()
        g3 = conf("g3")
        self.assertIn(f"LABEL={g3['BACKUP_LABEL']}", doc)
        self.assertEqual(g3["BACKUP_FSTYPE"], "ext4")
        self.assertIn(f"mount -t {g3['BACKUP_FSTYPE']} LABEL={g3['BACKUP_LABEL']}", doc)
        self.assertEqual(g3["STICK_SWITCH"], "yes")
        # The doc is the record of a run with g3's stick of that time, not
        # g3.conf's STICK_SERIAL of today (another stick since 2026-12-26).
        self.assertIn("FC012A3B5455B", doc)
        self.assertNotIn("## Real run (the A100)", doc)



MAKE = TESTVM / "make-linuxlite.sh"
MTEXT = MAKE.read_text()
RUN_OPTIONS = "--uefi --no-secure-boot --disk-bus nvme --disk-serials BKOLLTEST --memory 4096"
KARGS = "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"


class Guest(Base):
    """The linuxlite82 HoltTest guest: make-linuxlite.sh around the
    rehearsal's LINUXLITE_GUEST mode, which a rehearsal never enters (its
    QEMU lines, checks and boots stay as they were); the guest's hardware
    (the rehearsal's NVMe disk, OVMF without Secure Boot), its stop before
    BackShot1's adopt and the drive boots, the first boot's setup script on
    the /etc/default/grub the bootstrap writes, the check boot's script on
    stand-ins, the prompts console-boot.py must answer, vm-run-options as
    ht1.sh and vm-run read them, the builder's arguments, and the doc's
    commands.  linuxlite-bootstrap.sh itself has no guest case."""

    HEAD = re.compile(r"^SERIAL=BKOLLTEST HOST=lltest\n.*?^KD=.*?\n", re.M | re.S)

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="ll-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    def bash(self, script, env=None):
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60,
                              env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C",
                                   "HOME": str(self.t), **(env or {})})

    def head(self, guest, tail):
        (self.t / "setup.sh").write_text("true\n")
        env = {"LINUXLITE_GUEST": guest, "LINUXLITE_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        return self.bash(f"set -euo pipefail\n{self.HEAD.search(QTEXT).group(0)}{tail}", env)

    def qemu_argv(self, guest, *args):
        """vm()'s command line (console-boot.py's, then QEMU's), GUEST set or not."""
        log = self.t / "argv"
        (self.t / "realworld").mkdir(exist_ok=True)
        for name in ("bin/qemu-system-x86_64", "console-boot.py"):
            exe(self.t / name, f"#!/bin/sh\nprintf '%s\\n' \"$0\" \"$@\" >>{log}\n")
        exe(self.bin / "python3", "#!/bin/sh\ncase $1 in -c) exit 0 ;; esac\nexec \"$@\"\n")
        r = self.head(guest, f"W={self.t} OVMF=/o PORT=29999 INTERNAL=/i.qcow2 HERE={self.t}/realworld PASS={self.t}/pass\n"
                             + function("die", QTEXT) + function("vm", QTEXT) + f"vm {' '.join(args)}\nwait\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        out = log.read_text().splitlines()
        log.unlink()
        return out

    def test_names(self):
        r = self.head("", 'echo "$HOST $TDEV $SIZE ${GUEST:-none}"\n')
        self.assertEqual((r.returncode, r.stdout), (0, "lltest nvme0n1 40G none\n"), r.stderr)
        r = self.head("linuxlite82", 'echo "$HOST $TDEV $SIZE $GUEST"\n')
        self.assertEqual((r.returncode, r.stdout), (0, "linuxlite82 nvme0n1 40G linuxlite82\n"), r.stderr)

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"set -euo pipefail\nLINUXLITE_GUEST=linuxlite82\n{self.HEAD.search(QTEXT).group(0)}")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("LINUXLITE_GUEST needs LINUXLITE_GUEST_SETUP", r.stderr)

    def test_rehearsal_hardware_unchanged(self):
        argv = self.qemu_argv("", "rescue", "rescue")
        self.assertIn("q35,smm=on", argv)
        self.assertIn("driver=cfi.pflash01,property=secure,value=on", argv)
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", argv)
        argv = self.qemu_argv("", "linuxlite", "drive", "typed")
        self.assertIn("usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512", argv)

    def test_guest_hardware(self):
        argv = self.qemu_argv("linuxlite82", "rescue", "rescue")
        self.assertIn("nvme,drive=internal,serial=BKOLLTEST", argv)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", argv)
        self.assertEqual([b for a, b in zip(argv, argv[1:]) if a == "-machine"], ["q35"])
        self.assertNotIn("-global", argv)
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", argv)
        self.assertNotIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", argv)
        # The first installed boot: the disk alone (no drive), NVMe first,
        # console-boot.py on the serial console for GRUB's prompt.
        argv = self.qemu_argv("linuxlite82", "linuxlite", "-", "typed")
        self.assertTrue(argv[0].endswith("console-boot.py"))
        self.assertIn("nvme,drive=internal,serial=BKOLLTEST,bootindex=1", argv)
        self.assertFalse([a for a in argv if a.startswith("usb-storage")], argv)
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", argv)

    def test_guest_mode_stops_before_adopt_and_the_drive_boots(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$LINUXLITE_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), QTEXT.index("        vm linuxlite - typed\n"))
        self.assertLess(QTEXT.index("        vm linuxlite - typed\n"), setup)
        self.assertLess(setup, stop)
        self.assertLess(QTEXT.index("adopt linuxlite\n"), stop)
        self.assertLess(stop, QTEXT.index("later linuxlite-drive drive"))
        self.assertLess(stop, QTEXT.index("later linuxlite-nodrive -"))
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== linuxlite: BackShot1's bs1-adopt, twice\"\n            adopt linuxlite\n", block)
        self.assertIn("the passphrase is not in guest-setup.log", block)
        # The rehearsal's own first boot still has the drive.
        self.assertIn("    else\n        echo \"== linuxlite: the disk and $BIG", QTEXT)
        self.assertIn("        vm linuxlite drive typed\n", QTEXT)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "console=ttyS0", "plymouth.enable"):
            self.assertNotIn(word, TEXT)

    # --- The setup script ---------------------------------------------------

    def installed_grub(self):
        """/etc/default/grub as the bootstrap leaves it (grub_default_rewrite on the image's)."""
        f = self.t / "image-grub"
        f.write_text(GRUB_IMAGE)
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash resume=/dev/mapper/{SMAP}"
        return self.out(f"grub_default_rewrite {f} '{cmd}' 'Linux Lite' yes"), cmd

    def setup_body(self, grub, grub_d=None):
        """make-linuxlite.sh's setup script on GRUB (and GRUB.d/x.cfg), with
        update-grub writing grub.cfg's lines from what it reads."""
        r = self.bash(re.search(r"^KARGS=.*\n", MTEXT, re.M).group(0) + function("setup_script", MTEXT) + "setup_script")
        self.assertEqual(r.returncode, 0, r.stderr)
        s = r.stdout
        g = self.t / "grub"
        g.write_text(grub)
        (self.t / "grub.d").mkdir(exist_ok=True)
        if grub_d is not None:
            (self.t / "grub.d" / "x.cfg").write_text(grub_d)
        cfg = self.t / "grub.cfg"
        exe(self.bin / "systemctl", "#!/bin/sh\necho graphical.target\n")
        exe(self.bin / "hostname", "#!/bin/sh\necho linuxlite82\n")
        exe(self.bin / "update-grub", f"#!/bin/bash\n. {g}; for x in {g}.d/*.cfg; do [ -e \"$x\" ] && . \"$x\"; done\n"
                                      f"printf '  cryptomount -u {UUID.replace('-', '')}\\n  linux /boot/vmlinuz root=/dev/mapper/{MAP} ro %s\\n' "
                                      f"\"$GRUB_CMDLINE_LINUX_DEFAULT\" >{cfg}\n")
        body = s.replace("f=/etc/default/grub", f"f={g}").replace("/boot/grub/grub.cfg", str(cfg))
        self.assertNotIn("/etc/default", body)
        return s, body, g, cfg

    def test_setup_script(self):
        grub, cmd = self.installed_grub()
        self.assertIn(f"GRUB_CMDLINE_LINUX_DEFAULT='{cmd}'\n", grub)
        s, body, g, cfg = self.setup_body(grub)
        self.assertTrue(s.startswith("KARGS=") and "set -euo pipefail\n" in s)
        self.assertIn("update-grub", s)
        # Nothing of the users, the target or the initramfs.
        for no in ("chpasswd", "passwd", "set-default", "update-initramfs", "tester-password"):
            self.assertNotIn(no, s)
        # Twice: the farm's words once, after the installer's, in its single quotes.
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(g.read_text(), grub.replace(f"GRUB_CMDLINE_LINUX_DEFAULT='{cmd}'",
                                                     f"GRUB_CMDLINE_LINUX_DEFAULT='{cmd} {KARGS}'"))
        self.assertIn(f"ro {cmd} {KARGS}\n", cfg.read_text())
        self.assertIn("default: graphical.target", r.stdout)

    def test_setup_script_double_quotes(self):
        s, body, g, cfg = self.setup_body('GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\n')
        r = self.bash(body)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(g.read_text(), f'GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT="quiet splash {KARGS}"\n')

    def test_setup_script_refuses(self):
        grub, cmd = self.installed_grub()
        for text, grub_d, why in (
                (grub, "GRUB_CMDLINE_LINUX_DEFAULT='quiet'\n", "GRUB_CMDLINE_LINUX_DEFAULT is \"quiet\" after"),
                (grub + "GRUB_CMDLINE_LINUX_DEFAULT='quiet'\n", None, "not one GRUB_CMDLINE_LINUX_DEFAULT line"),
                (grub.replace(f"'{cmd}'", "quiet"), None, "isn't quoted"),
                (grub.replace(f"'{cmd}'", f"'{cmd}' # x"), None, "isn't one quoted word"),
                (grub.replace(f"'{cmd}'", "'quiet $X'"), None, "more than plain words"),
                (grub.replace(f"'{cmd}'", "''"), None, "is empty")):
            _, body, g, _ = self.setup_body(text, grub_d)
            r = self.bash(body)
            self.assertNotEqual(r.returncode, 0, why)
            self.assertIn(why, r.stdout, why)
            if grub_d is None:
                self.assertEqual(g.read_text(), text, why)
            if grub_d is not None:
                (self.t / "grub.d" / "x.cfg").unlink()
        # A grub.cfg that lost GRUB's cryptomount line, or lists another system.
        for line, why in (("  linux /boot/vmlinuz %s\\n", "no cryptomount -u line"),
                          ('  cryptomount -u x\\nmenuentry "Other (on /dev/sdb1)" {\\n  linux %s\\n', "names another system")):
            _, body, g, cfg = self.setup_body(grub)
            exe(self.bin / "update-grub", f"#!/bin/bash\n. {g}\nprintf '{line}' \"$GRUB_CMDLINE_LINUX_DEFAULT\" >{cfg}\n")
            r = self.bash(body)
            self.assertNotEqual(r.returncode, 0, why)
            self.assertIn(why, r.stdout)

    # --- The check boot -----------------------------------------------------

    RU, SU = UUID, SUUID

    def check_env(self, **over):
        """Stand-ins for the guest's commands and files; OVER changes one."""
        t = self.t
        esp = t / "efi"
        for x, data in (("EFI/BOOT/BOOTX64.EFI", "grub"), ("EFI/Linux_Lite/grubx64.efi", "grub"),
                        ("EFI/ubuntu/grub.cfg", "cfg")):
            (esp / x).parent.mkdir(parents=True, exist_ok=True)
            (esp / x).write_text(data)
        files = {
            "cmdline": over.get("cmdline", f"BOOT_IMAGE=/boot/vmlinuz-7.3.0-linuxlite root=/dev/mapper/{MAP} ro quiet "
                                           f"cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash "
                                           f"resume=/dev/mapper/{SMAP} {KARGS}\n"),
            "os-release": 'PRETTY_NAME="Linux Lite 8.2"\nID=ubuntu\nVERSION_ID="26.04"\n',
            "crypttab": over.get("crypttab", f"# header\n{MAP} UUID={UUID} none luks\n{SMAP} UUID={SUUID} none luks\n"),
            "tester-password": "pw\n",
        }
        for k, v in files.items():
            (t / k).write_text(v)
        os.chmod(t / "tester-password", 0o600)
        initrd = over.get("initrd", f"{MAP} UUID={UUID} none luks,keyscript=x\n{SMAP} UUID={SUUID} none luks\n")
        failed = over.get("failed", KNOWN_LINE + "\n")
        b = self.bin
        exe(b / "systemctl", "#!/bin/sh\ncase $1 in is-system-running) echo degraded; exit 1 ;;\n"
                             f"  --failed) printf '%b' '{failed}' ;; get-default) echo graphical.target ;; is-enabled) exit 0 ;; esac\n")
        exe(b / "id", "#!/bin/sh\n[ \"$1 $2\" = '-u lightdm' ] && { echo 110; exit 0; }\n[ \"$1\" = tester ] && exit 0\nexit 1\n")
        exe(b / "hostname", "#!/bin/sh\necho linuxlite82\n")
        exe(b / "uname", "#!/bin/sh\necho 7.3.0-linuxlite\n")
        exe(b / "cryptsetup", "#!/bin/sh\ncase $1 in\n"
                              f"  luksUUID) case $2 in *p2) echo {UUID} ;; *p3) echo {SUUID} ;; esac ;;\n"
                              f"  status) case $2 in {MAP}) d=/dev/nvme0n1p2 ;; {SMAP}) d=/dev/nvme0n1p3 ;; *) exit 4 ;; esac; "
                              "printf '  type:    LUKS1\\n  device:  %s\\n' $d ;;\n"
                              "  luksDump) printf 'LUKS header information for %s\\n\\nVersion:       \\t1\\n' $2 ;;\nesac\n")
        exe(b / "findmnt", "#!/bin/sh\nfor a; do last=$a; done\ncase \"$* \" in\n"
                           f"  '-no SOURCE / ') echo /dev/mapper/{MAP} ;;\n  '-no FSTYPE / ') echo ext4 ;;\n"
                           f"  '-no SOURCE {esp} ') echo /dev/nvme0n1p1 ;;\n  '-R / ') echo '/ /dev/mapper/{MAP} ext4 rw' ;;\n"
                           "  *) exit 1 ;;\nesac\n")
        exe(b / "swapon", over.get("swapon", "#!/bin/sh\necho /dev/dm-1\n"))
        exe(b / "readlink", f"#!/bin/sh\ncase $2 in /dev/dm-1|/dev/mapper/{SMAP}) echo /dev/dm-1 ;; *) echo \"$2\" ;; esac\n")
        exe(b / "efibootmgr", "#!/bin/sh\nprintf 'BootCurrent: 0001\\nBoot0001* UEFI QEMU NVMe Ctrl BKOLLTEST 1\\tPciRoot(0x0)\\n'\n")
        exe(b / "sshd", "#!/bin/sh\nprintf 'port 22\\npermitrootlogin without-password\\n'\n")
        exe(b / "lsblk", "#!/bin/sh\nexit 0\n")
        # The guest's GNU stat -c %a; the file's real mode (a Mac's BSD stat has -f %Lp).
        exe(b / "stat", "#!/bin/sh\n[ \"$1 $2\" = '-c %a' ] || exit 2\n"
                        "/usr/bin/stat -c %a \"$3\" 2>/dev/null || /usr/bin/stat -f %Lp \"$3\"\n")
        exe(b / "df", "#!/bin/sh\nprintf 'Filesystem 1B-blocks Used Available Use%% Mounted on\\n"
                      f"/dev/mapper/{MAP} 40000000000 7516192768 30000000000 20%% /\\n'\n")
        exe(b / "unmkinitramfs", f"#!/bin/sh\nmkdir -p \"$2/main/cryptroot\" && printf '%s' '{initrd}' >\"$2/main/cryptroot/crypttab\"\n")
        body = function("check_script", MTEXT)
        r = self.bash(body + "check_script")
        self.assertEqual(r.returncode, 0, r.stderr)
        s = r.stdout
        for path, local in (("/proc/cmdline", t / "cmdline"), ("/usr/lib/os-release", t / "os-release"),
                            ("/etc/crypttab", t / "crypttab"), ("/root/tester-password", t / "tester-password"),
                            ("/boot/efi", esp), ("/etc/fstab", t / "crypttab")):
            self.assertIn(path, s)
            s = s.replace(path, str(local))
        return s

    def run_check(self, **over):
        r = self.bash(self.check_env(**over))
        lines = [ln for ln in r.stdout.splitlines() if ln.startswith(("ok    ", "FAIL  "))]
        return r.returncode, lines

    def test_check_boot_script(self):
        rc, lines = self.run_check()
        self.assertEqual(len(lines), 12, lines)
        self.assertEqual([ln for ln in lines if not ln.startswith("ok    ")], [])
        self.assertEqual(rc, 0)
        self.assertIn("ok    the boot finished; no unit failed but the image's own user@110.service", lines)
        script = function("check_script", MTEXT)
        self.assertIn("the layout CRYPT_SWAPS_VIEW keeps", script)

    def test_check_boot_script_fails(self):
        cases = {
            "the initrd's cryptroot/crypttab has / and the swap": {"initrd": f"{MAP} UUID={UUID} none luks\n"},
            "the command line": {"cmdline": f"BOOT_IMAGE=/x root=/dev/mapper/{MAP} ro quiet splash\n"},
            "crypttab": {"crypttab": f"{MAP} UUID={UUID} none luks\n"},
            "the boot finished": {"failed": KNOWN_LINE + "\\nfoo.service loaded failed failed Foo\n"},
            "the swap": {"swapon": "#!/bin/sh\nexit 0\n"},
        }
        for name, over in cases.items():
            rc, lines = self.run_check(**over)
            self.assertNotEqual(rc, 0, name)
            bad = [ln for ln in lines if ln.startswith("FAIL  ")]
            self.assertEqual(len(bad), 1, (name, bad))
            self.assertTrue(bad[0].startswith("FAIL  " + name), (name, bad))

    def test_prompts_are_console_boots(self):
        """The three prompts the guest asks on the serial console, and
        systemd-cryptsetup's (a restored initrd without the swap's line), are
        ones console-boot.py types at."""
        m = re.search(r"^PROMPT = re\.compile\(rb\"(.*)\"\)$", (TESTVM / "console-boot.py").read_text(), re.M)
        prompt = re.compile(m.group(1).encode())
        for text in (b"Enter passphrase for hd0,gpt2 (0f1e2d3c4b5a49688776a5b4c3d2e1f0): ",
                     f"\r\nPlease unlock disk {MAP}: ".encode(), f"\r\nPlease unlock disk {SMAP}: ".encode(),
                     f"\r\nPlease enter passphrase for disk {SMAP}: ".encode()):
            self.assertTrue(prompt.search(text), text)
        self.assertIn("grep -aqi 'enter passphrase for hd0,gpt2' check-boot-serial.log", MTEXT)
        self.assertIn("grep -aoiE 'please unlock disk luks-[0-9a-f-]{36}' check-boot-serial.log", MTEXT)

    def test_run_options_as_ht1_and_vm_run_read_them(self):
        self.assertIn(f'RUN_OPTIONS="{RUN_OPTIONS}"', MTEXT)
        opts = RUN_OPTIONS.split()
        self.assertEqual(opts[opts.index("--disk-bus") + 1], "nvme")
        self.assertEqual(opts[opts.index("--disk-serials") + 1], "BKOLLTEST")
        self.assertNotIn("--guest-vars", opts)
        ht1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
        self.assertIn('[[ $SBUS == virtio || $SBUS == nvme ]]', ht1)
        self.assertIn("for f in console-passphrase zfs-passphrase", ht1)
        # A uefi-vars.fd in the guest dir would be booted on (GVARS): none is written, one there is refused.
        self.assertIn("GVARS=${GVFROM:-$GD/uefi-vars.fd}", ht1)
        self.assertNotRegex(MTEXT, r"(?m)^[^#]*(cp|install)[^\n]*uefi-vars\.fd")
        self.assertIn("[[ -e uefi-vars.fd ]] && die", MTEXT)
        vmrun = (TESTVM / "vm-run").read_text()
        self.assertIn('nvme) disk_args+=(-device "nvme,drive=disk$i,serial=${serials[$i]:-backotter$i}', vmrun)
        # The check boot boots it as vm-run-options says, through console-boot.py.
        self.assertIn('python3 "$here/console-boot.py" check-boot-serial.log console-passphrase --', MTEXT)
        self.assertIn('"$here/vm-run" "${opts[@]}" --snapshot "$DISK"', MTEXT)

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.access(MAKE, os.X_OK))
        self.assertRegex(MTEXT, r"(?m)^ISO_NAME=linux-lite-8\.2-64bit\.iso$")
        for args, why in ((["linuxlite"], "usage:"), (["linuxlite8", "/x", "/y", "/z"], "NAME is linuxlite82"),
                          (["linuxlite82", "/nonexistent.iso", "/y", "/z"], "no such ISO")):
            r = subprocess.run([BASH, str(MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1, args)
            self.assertIn(why, r.stderr)
        w = self.t / "w"
        iso = self.t / "other.iso"
        iso.write_text("x")
        r = subprocess.run([BASH, str(MAKE), "linuxlite82", str(iso), "/y", str(w)], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("the ISO should be linux-lite-8.2-64bit.iso", r.stderr)
        iso = self.t / "linux-lite-8.2-64bit.iso"
        iso.write_text("x")
        r = subprocess.run([BASH, str(MAKE), "linuxlite82", str(iso), str(self.t / "none.img"), str(w)],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("no such rescue image", r.stderr)
        self.assertFalse(w.exists())
        # A built guest is never overwritten, nor a dir with a uefi-vars.fd used.
        img = self.t / "rescue.img"
        img.write_text("x")
        exe(self.t / "add-ssh-key.sh", "#!/bin/sh\nexit 0\n")
        w.mkdir()
        for f, why in (("linuxlite82.qcow2", "already exists; move it away"), ("uefi-vars.fd", "uefi-vars.fd is there")):
            (w / f).write_text("x")
            r = subprocess.run([BASH, str(MAKE), "linuxlite82", str(iso), str(img), str(w)], capture_output=True, text=True,
                               timeout=30, env={**os.environ, "ADD_SSH_KEY": str(self.t / "add-ssh-key.sh")})
            self.assertEqual(r.returncode, 1)
            self.assertTrue(why in r.stderr or "needs " in r.stderr, r.stderr)
            self.assertEqual(sorted(p.name for p in w.iterdir()), [f])
            (w / f).unlink()

    def test_shellcheck(self):
        sc = shutil.which("shellcheck")
        if not sc:
            self.skipTest("no shellcheck")
        r = subprocess.run([sc, "-S", "warning", str(MAKE), str(QEMU)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_doc(self):
        doc = DOC.read_text()
        sec = doc[doc.index("## HoltTest guest\n"):doc.index("## Real run")]
        flat = sec.replace("\\\n", " ")
        self.assertIn(pinned("ISO_SHA256") + "  linux-lite-8.2-64bit.iso", sec)
        self.assertRegex(flat, r"cmp-run\.sh --reserve 8 12 env TMPDIR=\S+\s+~/backotter-work/linuxlite-wt/testvm/make-linuxlite\.sh linuxlite82")
        self.assertIn("testvm/pick-host --reserve 8 12", sec)
        self.assertIn("czerny", sec)
        self.assertIn("/bkoscratch/rebuild-inputs/linuxlite82/linux-lite-8.2-64bit.iso", sec)
        self.assertIn("rsync -a --delete --exclude .git --exclude target ./ \"$H\":backotter-work/linuxlite-wt/", sec)
        runs = re.findall(r"HT_PORT=(\d+) HT_HOLT=\S+ +setsid -f ./cmp-run\.sh --reserve (\d+) (\d+) sudo -E "
                          r"~/backotter-work/linuxlite-wt/testvm/holttest1d/ht1\.sh linuxlite82 (\S+)", flat)
        self.assertTrue(runs, "no ht1.sh line")
        for port, d, m, _ in runs:
            self.assertTrue(2690 <= int(port) <= 2699)
            self.assertEqual((d, m), ("14", "4"))
        self.assertIn("git archive 66adafc2 holt", sec)
        r = subprocess.run(["git", "-C", str(TESTVM.parent), "log", "--format=%s", "-1", "66adafc2"],
                           capture_output=True, text=True)
        if r.returncode == 0:
            self.assertNotIn("CRYPT_SWAPS_VIEW", r.stdout)
        self.assertIn("plymouth.enable=0", sec)
        self.assertIn("does not test the Plymouth-only prompts", re.sub(r"\s+", " ", sec))
        self.assertIn("/bkoscratch/linuxlite-wt/vms/linuxlite82", sec)


if __name__ == "__main__":
    unittest.main()
