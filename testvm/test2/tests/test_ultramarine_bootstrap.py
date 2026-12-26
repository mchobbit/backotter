"""ultramarine-bootstrap.sh (testvm/realworld: Ultramarine Linux 45 on the
A100, from the rescue system, laid out as its Anaconda
Web UI does "Use entire disk" with "Encrypt") and its QEMU rehearsal: the
arguments, and the installer's rules as the script's own functions run them
from its text: the partition table (against the farm guest fedora44-uefi's
anaconda-made GPT), blivet's LUKS sector size and memory limit, /etc/fstab
and /etc/crypttab to the byte as blivet and libmount write them,
/etc/default/grub, the command line grub2-mkconfig writes, the small files
of the configuration queue, the NVRAM entries efi.py removes, restorecon's
list, the passphrase file's shape; the rsync passes and the SELinux relabel
as text.  The rehearsal's BackShot1 phase: what it stages (`backshot1
stage`'s scripts), and bs1-luks's family S on the installer's own crypttab
line (its options discard,x-initrd.attach) against what the rehearsal then
checks on the guest (want_crypttab, want_record).  The ultramarine45 farm
guest (make-ultramarine.sh, the rehearsal's ULTRAMARINE_GUEST mode): its
QEMU line, its stop before adopt, its first boot's setup script, the check
boot's, the evidence its failure keeps.  No root, no disk: the
script stops at its root check.  Only the bs1-luks runs need bash 4 (they
are skipped without one); the rest runs on bash 3.2."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("ultramarine-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "ultramarine-bootstrap.sh"
QEMU = TESTVM / "realworld" / "ultramarine-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
BTRFS = "1a2b3c4d-5e6f-4a5b-8c7d-9e0f1a2b3c4d"
BOOT = "bbbbbbbb-1111-2222-3333-cccccccccccc"
ESPU = "ABCD-1234"
KEYSPEC = "/backshot1/keys/disk-passphrase:LABEL=mybig512"
# Anaconda's restorecon -ir list (boss/installation.py SetContextsTask).
ANACONDA_RELABEL = ["/boot", "/dev", "/etc", "/lib64", "/root", "/usr/lib", "/usr/lib64", "/var/cache/yum",
                    "/var/home", "/var/lib", "/var/lock", "/var/log", "/var/media", "/var/mnt", "/var/opt",
                    "/var/roothome", "/var/run", "/var/spool", "/var/srv"]


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def line(name, text=TEXT):
    m = re.search(rf"^{name}=.*$", text, re.M)
    assert m, f"no {name}= in the script"
    return m.group(0)


def pinned(name):
    v = re.sub(r"\s+#.*$", "", line(name).split("=", 1)[1])
    return v[1:-1] if v.startswith('"') else v


CONSTANTS = "".join(line(n) + "\n" for n in
                    ("ESP_MIB", "BOOT_MIB", "ESP_NAME", "GUID_ESP", "GUID_LINUX", "BTRFS_COMPRESS",
                     "ANACONDA_VERSION", "RELABEL_DIRS"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "luks_sector_args", "luks_memory_kib", "asctime",
             "fstab_text", "crypttab_text", "initrd_crypttab_text", "grub_args", "grub_defaults_text", "kernel_cmdline",
             "sysconfig_kernel_text", "anaconda_sysconfig_text", "adjtime_text", "x11_keyboard_text",
             "efi_entries_named", "relabel_dirs"]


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
        iso = "/mnt/bs1-backup/backshot1/ultramarine/ultramarine-45-live-anaconda-x86_64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOUMTEST", iso, "/mnt/bs1-backup/backshot1/keys", "umtest")

    def test_bad_command_lines(self):
        iso, keys = "/x/u.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "u.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "98963feddad68572145d038ea129a5fe394a371a3f806b36a5b41ea70ee612c8")
        self.assertEqual(pinned("ISO_BYTES"), "4304371712")
        self.assertEqual((pinned("ESP_MIB"), pinned("BOOT_MIB"), pinned("ESP_NAME")), ("600", "2048", "EFI System Partition"))
        self.assertEqual((pinned("BTRFS_LABEL"), pinned("BTRFS_COMPRESS")), ("ultramarine", "zstd:1"))
        self.assertEqual((pinned("EFI_DIR"), pinned("EFI_LABEL")), ("fedora", "Ultramarine"))
        self.assertEqual((pinned("LUKS_CIPHER"), pinned("LUKS_KEY_BITS")), ("aes-xts-plain64", "512"))
        self.assertEqual(pinned("SYSROOT"), "/mnt/sysroot")
        self.assertEqual(pinned("RELABEL_DIRS").split(), ANACONDA_RELABEL)

    def test_tools_commands(self):
        self.assertIn('live mkfs.vfat -I --mbr=no "$ESP"', TEXT)
        self.assertIn('live mke2fs -q -t ext4 -F "$BOOTP"', TEXT)
        self.assertIn('live cryptsetup --type luks2 --cipher "$LUKS_CIPHER" --key-size "$LUKS_KEY_BITS" "${luks_opts[@]}"', TEXT)
        self.assertIn('live cryptsetup open --allow-discards --persistent --key-file=- "$ROOTP" "$MAP" <"$KEY"', TEXT)
        self.assertIn('live mkfs.btrfs --label "$BTRFS_LABEL" "/dev/mapper/$MAP"', TEXT)
        self.assertIn('for s in root home; do live btrfs subvolume create "$bt/$s"', TEXT)
        self.assertIn('-o "subvol=root,compress=$BTRFS_COMPRESS"', TEXT)
        self.assertIn('-o "subvol=home,compress=$BTRFS_COMPRESS"', TEXT)
        self.assertIn('mount -t vfat -o umask=0077,shortname=winnt "$ESP"', TEXT)
        # efi.py: -c -w -L <product> -d <disk> -p <part> -l \EFI\<efi_dir>\shimx64.efi.
        self.assertIn('efibootmgr -c -w -L "$EFI_LABEL" -d "$DISK" -p 1 -l "\\\\EFI\\\\$EFI_DIR\\\\shimx64.efi"', TEXT)
        self.assertIn('in_root gen_grub_cfgstub /boot/grub2 "/boot/efi/EFI/$EFI_DIR"', TEXT)
        self.assertIn('in_root grub2-set-default "$mid-$kver"', TEXT)
        self.assertIn("in_root grub2-editenv - set menu_auto_hide=1 boot_success=1", TEXT)
        self.assertIn('in_root kernel-install add "$kver" "/lib/modules/$kver/$f"', TEXT)
        self.assertIn('in_root dracut -f "/boot/initramfs-$kver.img" "$kver"', TEXT)
        self.assertIn("in_root firewall-offline-cmd --enabled --service=ssh", TEXT)
        self.assertIn('in_root chage -d "" root', TEXT)
        self.assertIn('in_root useradd -c "$USERNAME" -m -G wheel -- "$USERNAME"', TEXT)
        self.assertIn("GRUB_DISABLE_OS_PROBER=true", function("in_root"))

    def test_rsync_passes_are_anacondas(self):
        # live_image/installation.py, pass 1 (its flags and excludes, in order).
        m = re.search(r"live rsync -pogAXtlHrDx (.*?) /tmp/bko-erofs/ \"\$SYSROOT\"", TEXT, re.S)
        self.assertTrue(m)
        args = m.group(1).replace("\\\n", " ").split()
        self.assertEqual(args[:3], ["--stats", "--info=flist2,name,progress2", "--no-inc-recursive"])
        excl = [a.strip("'") for a in args[3:] if a != "--exclude"]
        self.assertEqual(excl, ["/dev/", "/proc/", "/tmp/*", "/sys/", "/run/", "/boot/*rescue*", "/boot/loader/",
                                "/boot/efi/", "/boot/grub2/", "/etc/sysconfig/", "/usr/lib/grub/",
                                "/etc/machine-id", "/etc/machine-info"])
        self.assertIn("live rsync -rx --stats --info=flist2,name,progress2 --no-inc-recursive --exclude /boot/efi/loader/", TEXT)
        self.assertIn("for rel in boot/grub2 etc/sysconfig usr/lib/grub; do", TEXT)
        self.assertIn('live rsync -rx --no-inc-recursive "/tmp/bko-erofs/$rel/" "$SYSROOT/$rel"', TEXT)

    def test_order_of_the_installers_tasks(self):
        """The installation queue, then the configuration queue
        (boss/installation.py), then the first boot's stand-in, then the
        labels."""
        marks = ["live rsync -pogAXtlHrDx", "crypttab_text \"$LUKS_UUID\" >\"$T/etc/crypttab\"",
                 "in_root systemd-machine-id-setup", "write_sysconfig_kernel\nrm -f",
                 "in_root kernel-install add", "in_root grub2-mkconfig -o /etc/grub2.cfg", "install_bootloader\n\n# --- The configuration",
                 "ln -s \"../usr/share/zoneinfo/$TZONE\"", "anaconda_sysconfig_text >", "x11_keyboard_text \"$VC_KEYMAP\"",
                 "in_root firewall-offline-cmd --enabled", "in_root chage -d", "in_root dracut -f", "write_sysconfig_kernel\ninstall_bootloader",
                 "root/anaconda-ks.cfg\"", "in_root useradd", "rm -f \"$T/.unconfigured\"", "PermitRootLogin prohibit-password",
                 "live setfiles -c \"$POL\" -r \"$SYSROOT\" -e", "echo BKO-ULTRAMARINE-INSTALL-OK"]
        where = [TEXT.index(m) for m in marks]
        self.assertEqual(where, sorted(where), [m for m, _ in sorted(zip(marks, where), key=lambda x: x[1])])

    def test_passphrase_only_on_stdin(self):
        for ln in TEXT.splitlines():
            if re.search(r"\$KEY\b", ln) and not ln.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', ln.strip()), ln)

    def test_disk_safety(self):
        # findmnt -v: a "[/subvol]" suffix would make lsblk fail silently.
        for ln in TEXT.splitlines():
            if "findmnt" in ln and "SOURCE" in ln and "--target" in ln or "SOURCE /cdrom" in ln:
                self.assertIn("findmnt -nvro SOURCE", ln)
        # mkdir is the lock, before the EXIT trap.
        self.assertLess(TEXT.index('mkdir -m 700 "$W" 2>/dev/null || die'), TEXT.index("trap cleanup EXIT"))
        # Holders taken down (and refused when they span another disk) before the wipe.
        for m in ("cryptsetup close \"$n\"", "dmsetup remove \"$n\"", "mdadm --stop \"$n\"", "also sits on $others"):
            self.assertLess(TEXT.index(m), TEXT.index("xargs wipefs -aq"), m)
        self.assertLess(TEXT.index('swapoff "$n"'), TEXT.index('cryptsetup close "$n"'))
        self.assertIn("crypto_keyfile\\.bin$' <<<\"$initrd_list\"", TEXT)

    def test_a_stock_system(self):
        # BackShot1's unlock comes later, from bs1-adopt.
        for word in ("unlock-key", "keyfile-timeout", "disk-passphrase:LABEL"):
            self.assertNotIn(word, TEXT)


class Layout(Base):
    def test_matches_fedora44_uefi(self):
        # The farm guest fedora44-uefi (anaconda's btrfs autopart, 16 GiB):
        # first usable 34, p1 2048..1230847, p2 1230848..5425151, p3
        # 5425152..33552383.
        self.assertEqual(self.out("layout_sfdisk 512 33554432").splitlines(), [
            "label: gpt",
            "first-lba: 34",
            'start=2048, size=1228800, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI System Partition"',
            "start=1230848, size=4194304, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4",
            f"start=5425152, size={33552383 - 5425152 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])

    def test_a_disk_off_the_mib(self):
        # 500107862016 bytes (a "500 GB" NVMe): p3 ends on a MiB, before the
        # backup table's 33 sectors.
        total = 976773168
        out = self.out(f"layout_sfdisk 512 {total}").splitlines()
        start, size = map(int, re.match(r"start=(\d+), size=(\d+),", out[4]).groups())
        end = start + size - 1
        self.assertEqual((end + 1) % 2048, 0)
        self.assertLessEqual(end, total - 34)
        self.assertGreater(end + 2048, total - 34)

    def test_4k_sectors(self):
        self.assertEqual(self.out("layout_sfdisk 4096 4194304").splitlines()[1:4], [
            "first-lba: 6",
            'start=256, size=153600, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI System Partition"',
            "start=153856, size=524288, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])
        start, size = map(int, re.match(r"start=(\d+), size=(\d+),", self.out("layout_sfdisk 4096 4194304").splitlines()[4]).groups())
        self.assertEqual((start, (start + size) % 256), (678144, 0))
        self.assertLessEqual(start + size - 1, 4194304 - 6)


class Luks(Base):
    def test_sector_size(self):
        self.assertEqual(self.out("luks_sector_args 512 512"), "\n")
        self.assertEqual(self.out("luks_sector_args 4096 4096"), "\n")
        self.assertEqual(self.out("luks_sector_args 512 4096"), "--sector-size 512\n")

    def test_memory(self):
        gib = 1048576
        cases = [((8 * gib, 8 * gib), ""), ((gib, 16 * gib), ""), ((900000, 1700000), ""),
                 ((900000, 4 * gib), "786432"), ((100000, 4 * gib), "131072"), ((500000, 2 * gib), "393216")]
        for (free, total), want in cases:
            self.assertEqual(self.out(f"luks_memory_kib {free} {total}"), want + "\n", (free, total))


FSTAB = f"""
#
# /etc/fstab
# Created by anaconda on Thu Dec  4 09:05:01 2026
#
# Accessible filesystems, by reference, are maintained under '/dev/disk/'.
# See man pages fstab(5), findfs(8), mount(8) and/or blkid(8) for more info.
#
# After editing this file, run 'systemctl daemon-reload' to update systemd
# units generated from this file.
#
UUID={BTRFS} / btrfs subvol=root,compress=zstd:1,x-systemd.device-timeout=0 0 0
UUID={BOOT} /boot ext4 defaults 1 2
UUID={ESPU} /boot/efi vfat umask=0077,shortname=winnt 0 2
UUID={BTRFS} /home btrfs subvol=home,compress=zstd:1,x-systemd.device-timeout=0 0 0
"""


class Tabs(Base):
    def test_fstab(self):
        self.assertEqual(self.out(f"fstab_text 'Thu Dec  4 09:05:01 2026' {BTRFS} {BOOT} {ESPU}"), FSTAB)

    def test_fstab_is_sorted_by_mount_point(self):
        mps = [ln.split()[1] for ln in FSTAB.splitlines() if ln.startswith("UUID=")]
        self.assertEqual(mps, sorted(mps))

    def test_crypttab(self):
        # CryptTab.crypttab: "%s UUID=%s %s %s\n", the options
        # _adjust_luks_options adds for the root's volume.
        self.assertEqual(self.out(f"crypttab_text {UUID}"), f"{MAP} UUID={UUID} none discard,x-initrd.attach\n")

    @staticmethod
    def dracut_crypt_filter(crypttab):
        """dracut 111's host-only crypttab filter (modules.d/70crypt/
        module-setup.sh install()) for lines with force or x-initrd.attach:
        `read -r _mapper _dev _luksfile _luksoptions`, UUID=/PARTUUID=/ID=
        made /dev/disk/by-*/ paths, then `echo "$_mapper $_dev $_luksfile
        $_luksoptions"`."""
        out = []
        for ln in crypttab.splitlines():
            f = ln.split(None, 3)
            if not f or f[0].startswith("#") or len(f) < 2:
                continue
            for tag, d in (("PARTUUID=", "by-partuuid"), ("UUID=", "by-uuid"), ("ID=", "by-id")):
                if f[1].startswith(tag):
                    f[1] = f"/dev/disk/{d}/{f[1][len(tag):]}"
            opts = f[3].split(",") if len(f) > 3 else []
            if "force" in opts or "x-initrd.attach" in opts:
                out.append(" ".join(f + [""] * (4 - len(f))) + "\n")
        return "".join(out)

    def test_initrd_crypttab_is_dracuts_copy(self):
        # The first rehearsal (2026-12-11) died here: the check looked for
        # "UUID=<U>" in the initramfs's crypttab, but dracut writes the
        # device as /dev/disk/by-uuid/<U>.
        installed = self.out(f"crypttab_text {UUID}")
        want = f"{MAP} /dev/disk/by-uuid/{UUID} none discard,x-initrd.attach\n"
        self.assertEqual(self.dracut_crypt_filter(installed), want)
        self.assertEqual(self.out(f"initrd_crypttab_text {UUID}"), want)

    def initrd_check(self, initrd_tab, lsinitrd_rc=0):
        """The script's check of the initramfs's crypttab, with lsinitrd
        stubbed to print INITRD_TAB."""
        m = re.search(r'^initrd_tab=\$\(in_root lsinitrd -f etc/crypttab .*?^fi\n', TEXT, re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as w:
            body = (f"W={w} LUKS_UUID={UUID} kver=7.3.6-300.fc45.x86_64\n"
                    f"in_root() {{ printf '%s' \"$TAB\"; return {lsinitrd_rc}; }}\n" + m.group(0) + "echo CHECK-OK\n")
            script = "set -euo pipefail\n" + "".join(function(f) for f in FUNCTIONS) + body
            r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                               env={**os.environ, "TAB": initrd_tab})
        return r.returncode == 0 and r.stdout.endswith("CHECK-OK\n"), r.stdout + r.stderr

    def test_initrd_crypttab_check(self):
        installed = self.out(f"crypttab_text {UUID}")
        ok, out = self.initrd_check(self.dracut_crypt_filter(installed))
        self.assertTrue(ok, out)
        # No line, or another volume's, or a second line: it couldn't
        # unlock the root as the installer set it up.
        for bad in ("", self.dracut_crypt_filter(installed.replace(UUID, BTRFS)),
                    self.dracut_crypt_filter(installed) + f"luks-{BTRFS} /dev/disk/by-uuid/{BTRFS} none\n"):
            ok, out = self.initrd_check(bad)
            self.assertFalse(ok, bad)
            self.assertIn("isn't dracut's copy of the volume's line", out)
        ok, out = self.initrd_check(self.dracut_crypt_filter(installed), lsinitrd_rc=1)
        self.assertFalse(ok)
        self.assertIn("lsinitrd can't read", out)

    def test_asctime(self):
        self.assertRegex(self.out("asctime"), r"^(Mon|Tue|Wed|Thu|Fri|Sat|Sun) [A-Z][a-z]{2} [ 123]\d \d\d:\d\d:\d\d \d{4}\n$")


class Grub(Base):
    def test_args_and_defaults(self):
        self.assertEqual(self.out(f"grub_args {UUID}"), f"rd.luks.uuid={MAP} rhgb quiet\n")
        self.assertEqual(self.out(f"grub_defaults_text \"$(grub_args {UUID})\""),
                         "GRUB_TIMEOUT=5\n"
                         "GRUB_DISTRIBUTOR=\"$(sed 's, release .*$,,g' /etc/system-release)\"\n"
                         "GRUB_DEFAULT=saved\nGRUB_DISABLE_SUBMENU=true\nGRUB_TERMINAL_OUTPUT=\"console\"\n"
                         f"GRUB_CMDLINE_LINUX=\"rd.luks.uuid={MAP} rhgb quiet\"\n"
                         "GRUB_DISABLE_RECOVERY=\"true\"\nGRUB_ENABLE_BLSCFG=true\n")

    def test_kernel_cmdline(self):
        # 10_linux's update_bls_cmdline: "root=${LINUX_ROOT_DEVICE} ro
        # ${GRUB_CMDLINE_LINUX} ${GRUB_CMDLINE_LINUX_DEFAULT}", rootflags
        # first in GRUB_CMDLINE_LINUX on btrfs.
        linux = f"rootflags=subvol=root rd.luks.uuid={MAP} rhgb quiet"
        want = f"root=UUID={BTRFS} ro {linux} "
        self.assertEqual(self.out(f"kernel_cmdline {BTRFS} {UUID}"), want.rstrip() + "\n")
        # The script accepts the text with or without the trailing space.
        self.assertIn('[[ $got == "$want" || $got == "$want " ]]', TEXT)

    def test_efi_entries_named(self):
        out = ("BootCurrent: 0001\nTimeout: 0 seconds\nBootOrder: 0003,0001,0000\n"
               "Boot0000* UiApp\tFvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)\n"
               "Boot0001* Fedora\tHD(1,GPT,0b0b,0x800,0x12c000)/\\EFI\\fedora\\shimx64.efi\n"
               "Boot0003* Ultramarine\tHD(1,GPT,0c0c,0x800,0x12c000)/\\EFI\\fedora\\shimx64.efi\n"
               "Boot000A  Ultramarine\tHD(1,GPT,0d0d,0x800,0x12c000)/\\EFI\\fedora\\shimx64.efi\n"
               "Boot0004* Ultramarine Linux\tHD(1,GPT,0e0e,0x800,0x12c000)/\\EFI\\x\\shimx64.efi\n"
               "Boot0005* Ultramarine\n")
        self.assertEqual(self.out("efi_entries_named Ultramarine", stdin=out).split(), ["0003", "000A", "0005"])


class SmallFiles(Base):
    def test_sysconfig_kernel(self):
        self.assertEqual(self.out("sysconfig_kernel_text kernel-core"),
                         "# UPDATEDEFAULT specifies if kernel-install should make\n# new kernels the default\n"
                         "UPDATEDEFAULT=yes\n\n# DEFAULTKERNEL specifies the default kernel package type\n"
                         "DEFAULTKERNEL=kernel-core\n")

    def test_sysconfig_anaconda(self):
        self.assertEqual(self.out("anaconda_sysconfig_text"),
                         "# This file has been generated by the Anaconda Installer 45.30\n\n"
                         "[General]\npost_install_tools_disabled = 0\n\n")

    def test_sysconfig_anaconda_is_configparsers(self):
        import configparser
        import io
        p = configparser.ConfigParser(delimiters=("=",), comment_prefixes=("#",))
        p.add_section("General")
        p["General"]["post_install_tools_disabled"] = "0"
        buf = io.StringIO()
        p.write(buf)
        self.assertTrue(self.out("anaconda_sysconfig_text").endswith(buf.getvalue()))

    def test_adjtime(self):
        with tempfile.TemporaryDirectory() as d:
            f = Path(d, "adjtime")
            f.write_text("0.0 0 0.0\n0\n")
            self.assertEqual(self.out(f"adjtime_text {f}"), "0.0 0 0.0\n0\nUTC\n")
            f.write_text("1.5 1700000000 0.0\n1700000000\nLOCAL\n")
            self.assertEqual(self.out(f"adjtime_text {f}"), "1.5 1700000000 0.0\n1700000000\nUTC\n")
            self.assertEqual(self.out(f"adjtime_text {d}/none"), "0.0 0 0.0\n0\nUTC\n")

    def test_x11_keyboard(self):
        self.assertEqual(self.out("x11_keyboard_text us"),
                         "# Written by systemd-localed(8), read by systemd-localed and Xorg. It's\n"
                         "# probably wise not to edit this file manually. Use localectl(1) to\n# update this file.\n"
                         'Section "InputClass"\n        Identifier "system-keyboard"\n        MatchIsKeyboard "on"\n'
                         '        Option "XkbLayout" "us"\nEndSection\n')

    def test_relabel_dirs(self):
        with tempfile.TemporaryDirectory() as d:
            for p in ("boot", "dev", "etc", "root", "usr/lib", "usr/lib64", "var/lib", "var/log", "var/spool"):
                Path(d, p).mkdir(parents=True)
            Path(d, "lib64").symlink_to("usr/lib64")
            Path(d, "var/run").symlink_to("../run")      # dangling here: still listed (-L)
            self.assertEqual(self.out(f"relabel_dirs {d}").split(),
                             ["/boot", "/etc", "/lib64", "/root", "/usr/lib", "/usr/lib64", "/var/lib", "/var/log",
                              "/var/run", "/var/spool"])

    def test_labels_cover_what_has_none(self):
        # Every file still without a label is labelled, and none may be left.
        self.assertIn('os.getxattr(p, "security.selinux", follow_symlinks=False)', TEXT)
        self.assertIn('live setfiles -c "$POL" -r "$SYSROOT" -0 -f - "$FC"', TEXT)
        self.assertIn('[[ $n == 0 ]] || die "$n files still have no SELinux label"', TEXT)
        # The last count goes through the policy's <<none>> check, against
        # the pristine image, bound again for it and unbound after.
        self.assertIn('live python3 -I -c "$POLICY_BLAMES_PY" "$SYSROOT" /tmp/bko-erofs "$FC"', TEXT)
        last = TEXT[TEXT.index('POLICY_BLAMES_PY" "$SYSROOT"'):TEXT.index('files still have no SELinux label"')]
        self.assertIn('umount "$L/tmp/bko-erofs"', last)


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
            self.assertNotIn(p.decode("latin-1"), out.replace("ultramarine-bootstrap:", ""))


class PolicyBlames(unittest.TestCase):
    """The last label check, POLICY_BLAMES_PY, run in-process against a
    stand-in for libselinux's selabel (the file_contexts lines, the last
    match winning) and for the security.selinux xattrs (no SELinux here).
    The second QEMU rehearsal stopped on /var/lib/nfs/rpc_pipefs: the
    policy gives it <<none>> (restorecon leaves it alone) and the image
    (KIWI's build) has no label on it either, so it stays as the image has
    it; anything else still without a label stops the run."""

    FC = ["/.*\tsystem_u:object_r:default_t:s0",
          "/\tsystem_u:object_r:root_t:s0",
          "/etc(/.*)?\tsystem_u:object_r:etc_t:s0",
          "/var/tmp/.*\t<<none>>",
          "/var/lib/nfs(/.*)?\tsystem_u:object_r:var_lib_nfs_t:s0",
          "/var/lib/nfs/rpc_pipefs(/.*)?\t<<none>>"]

    @staticmethod
    def snippet():
        m = re.search(r"^POLICY_BLAMES_PY='(.*?)'$", TEXT, re.M | re.S)
        assert m, "no POLICY_BLAMES_PY in the script"
        return m.group(1)

    def run_check(self, root, image, labelled, paths):
        import errno, io, sys, types
        from unittest import mock
        fc = Path(root).parent / "file_contexts"
        fc.write_text("\n".join(self.FC) + "\n")
        sel = types.ModuleType("selinux")
        sel.SELABEL_CTX_FILE, sel.SELABEL_OPT_PATH = 0, 1
        sel.selinux_opt = type("selinux_opt", (), {})

        def selabel_open(backend, opt, n):
            self.assertEqual((backend, opt.type, n), (0, 1, 1))
            return [ln.split("\t") for ln in Path(opt.value).read_text().splitlines()]

        def selabel_lookup(h, path, mode):
            for rx, ctx in reversed(h):
                if re.fullmatch(rx, path):
                    if ctx == "<<none>>":
                        break
                    return [0, ctx]
            raise OSError(errno.ENOENT, "none")
        sel.selabel_open, sel.selabel_lookup = selabel_open, selabel_lookup

        def getxattr(p, name, follow_symlinks=True):
            self.assertEqual((name, follow_symlinks), ("security.selinux", False))
            if not os.path.lexists(p):
                raise OSError(errno.ENOENT, "missing")
            if os.fsdecode(p) in labelled:
                return b"system_u:object_r:etc_t:s0"
            raise OSError(errno.ENODATA, "no label")
        stdin = io.TextIOWrapper(io.BytesIO(b"".join(os.fsencode(p) + b"\0" for p in paths)))
        stdout, stderr = io.TextIOWrapper(io.BytesIO()), io.StringIO()
        # (create: macOS's os has no getxattr; the snippet runs on Linux, and this stands in for it.)
        with mock.patch.dict(sys.modules, {"selinux": sel}), mock.patch("os.getxattr", getxattr, create=True), \
                mock.patch.object(sys, "argv", ["-c", str(root), str(image), str(fc)]), \
                mock.patch.object(sys, "stdin", stdin), mock.patch.object(sys, "stdout", stdout), \
                mock.patch.object(sys, "stderr", stderr):
            exec(compile(self.snippet(), "POLICY_BLAMES_PY", "exec"), {"__name__": "__main__"})
        stdout.flush()
        blamed = [os.fsdecode(b) for b in stdout.buffer.getvalue().split(b"\0") if b]
        return blamed, stderr.getvalue()

    def tree(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        root, image = d / "sysroot", d / "image"
        for top in (root, image):
            (top / "var/lib/nfs/rpc_pipefs").mkdir(parents=True)
            (top / "var/tmp").mkdir(parents=True)
            (top / "etc").mkdir()
            (top / "etc/hosts").write_text("x\n")
        return root, image

    def test_rpc_pipefs_as_the_image_has_it(self):
        root, image = self.tree()
        p = str(root / "var/lib/nfs/rpc_pipefs")
        blamed, err = self.run_check(root, image, set(), [p])
        self.assertEqual(blamed, [])
        self.assertEqual(err, "    /var/lib/nfs/rpc_pipefs: <<none>> in file_contexts, no label in the image: left so\n")

    def test_what_else_stops_the_run(self):
        root, image = self.tree()
        (root / "var/tmp/made-here").write_text("")                  # <<none>>, but not from the image
        (root / "var/lib/nfs/rpc_pipefs/x").mkdir()                   # <<none>>, the image has a file there
        (image / "var/lib/nfs/rpc_pipefs/x").write_text("")
        paths = [str(root), str(root / "etc/hosts"), str(root / "var/lib/nfs"), str(root / "var/tmp/made-here"),
                 str(root / "var/lib/nfs/rpc_pipefs/x"), str(root / "var/lib/nfs/rpc_pipefs")]
        # The image's rpc_pipefs labelled: the copy lost it, so it's blamed.
        blamed, err = self.run_check(root, image, {str(image / "var/lib/nfs/rpc_pipefs")}, paths)
        self.assertEqual(blamed, paths)
        self.assertEqual(err, "")


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), s.name)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: ultramarine-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/ultramarine", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("ultramarine-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-ULTRAMARINE-INSTALL-OK", QTEXT)
        self.assertIn("echo BKO-ULTRAMARINE-INSTALL-OK", TEXT)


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

    def test_four_boots(self):
        for want in ("vm rescue rescue", "vm ultramarine drive", "vm ultramarine-drive drive", "vm ultramarine-nodrive\n",
                     "adopt ultramarine;", "bs1-verify --unlock", "UNLOCK=drive", "UNLOCK=attended",
                     "no_leak /etc /root /var/log /boot"):
            self.assertIn(want, QTEXT)
        drive = QTEXT[QTEXT.index("vm ultramarine-drive drive"):QTEXT.index("vm ultramarine-nodrive")]
        self.assertNotIn("typer ", drive)
        delays = re.search(r"^    typer ultramarine-nodrive ((?:\d+ ?)+)$", QTEXT, re.M)
        self.assertTrue(delays)
        # After bs1-luks's keyfile-timeout (LUKS_WAIT, 30 s).
        wait = int(re.search(r"^LUKS_WAIT=\$\{BS1_LUKS_WAIT:-(\d+)\}$", (BS1 / "bs1-luks").read_text(), re.M).group(1))
        self.assertGreaterEqual(min(int(d) for d in delays.group(1).split()), 2 * wait)
        self.assertIn(f"keyfile-timeout={wait}s", QTEXT)

    def rehearsal(self, body):
        r = subprocess.run([BASH, "-c", f"BIG=mybig512\n{line('KEYSPEC', QTEXT)}\n" + function("want_crypttab", QTEXT) +
                            function("want_record", QTEXT) + body], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_record_fields(self):
        self.assertEqual(self.rehearsal(f"want_record {UUID}"),
                         f"family=S generator=dracut volumes={MAP}:{UUID}:S label=mybig512 "
                         "path=/backshot1/keys/disk-passphrase fstype=xfs\n")

    def test_only_mcelog_excused_and_only_where_it_refuses_an_amd_cpu(self):
        # Rehearsal 3: czerny's Ryzen (family 25) through -cpu host, and
        # mcelog "does not support this processor"; the A100 is Intel.
        self.assertEqual(QTEXT.count('no_failed_unit "$W/failed.txt"'), 1)
        self.assertEqual(QTEXT.count('no_failed_unit "$W/$n-failed.txt"'), 1)
        self.assertNotIn('check "no unit failed', QTEXT.replace(function("no_failed_unit", QTEXT), ""))
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        mce = "mcelog.service loaded failed failed Machine Check Exception Logging Daemon\n"
        other = "foo.service loaded failed failed Foo\n"
        refuses = ("mcelog: ERROR: AMD Processor family 25: mcelog does not support this processor.  "
                   "Please use the edac_mce_amd module instead.\nCPU is unsupported")
        stub = ('on() { case $2 in *cpuinfo*) printf "%s\\n" "$VENDOR" ;; *journalctl*) printf "%s\\n" "$JOURNAL" ;; '
                '*) return 1 ;; esac; }\n'
                'check() { if "${@:2}"; then echo "ok $1"; else echo "FAIL $1"; fi; }\n')
        for vendor, journal, failed, want in (
                ("AuthenticAMD", refuses, mce, "ok excused"), ("AuthenticAMD", refuses, "", "ok"),
                ("GenuineIntel", refuses, mce, "FAIL"), ("AuthenticAMD", "exited, status=1", mce, "FAIL"),
                ("AuthenticAMD", refuses, mce + other, "FAIL excused"), ("AuthenticAMD", refuses, other, "FAIL"),
                ("", refuses, mce, "FAIL")):
            f = d / "x-failed.txt"
            f.write_text(failed)
            r = subprocess.run([BASH, "-c", stub + function("no_failed_unit", QTEXT) + 'no_failed_unit "$1"', "x", str(f)],
                               capture_output=True, text=True, timeout=30, env={**os.environ, "VENDOR": vendor, "JOURNAL": journal})
            self.assertEqual(r.returncode, 0, r.stderr)
            got = r.stdout.strip()
            case = (vendor, journal[:20], failed)
            self.assertTrue(got.startswith(want.split()[0] + " no unit failed:"), (case, got))
            self.assertEqual("excused" in want, "(mcelog.service excused: the CPU is AuthenticAMD" in got, (case, got))
            self.assertEqual("foo.service" in failed, "foo.service" in got, (case, got))
            self.assertEqual(want == "FAIL" and "mcelog" in failed, "mcelog.service loaded" in got, (case, got))
            self.assertEqual(f.read_text(), failed)

    def test_display_manager_is_plasma_login(self):
        # Ultramarine 45's KDE ships plasma-login-manager, no SDDM: the
        # image's display-manager.service links to plasmalogin.service.
        for t in (TEXT, QTEXT):
            self.assertNotIn("sddm", t)
        self.assertIn('test "$(readlink /etc/systemd/system/display-manager.service)" = /usr/lib/systemd/system/plasmalogin.service', QTEXT)
        self.assertIn("systemctl is-active -q plasmalogin.service", QTEXT)
        self.assertIn("! systemctl is-enabled -q taidan-initial-setup-reconfiguration.service", QTEXT)
        self.assertIn('readlink "$T/etc/systemd/system/display-manager.service"', TEXT)

    def test_adopt_only_after_a_clean_boot_and_the_drive_unmounted_only_if_mounted(self):
        self.assertIn('if ((${#fails[@]} == 0)); then adopt ultramarine; else echo "  (skipped: this boot\'s checks failed)"; fi', QTEXT)
        self.assertIn('on root "! mountpoint -q $B || umount $B" || true', QTEXT)

    def test_sshd_check_takes_either_spelling_of_the_keyword_only(self):
        # Rehearsal 4: Ultramarine 45's sshd -T prints "PermitRootLogin
        # prohibit-password"; the value stays exact.
        m = re.search(r"""grep -qxE '(\(permitrootlogin\|PermitRootLogin\) [^']*)' "\$W/\$n-sshd\.txt"$""", QTEXT, re.M)
        self.assertTrue(m, "no sshd -T check")
        self.assertEqual(QTEXT.count("grep -qxE '(permitrootlogin|PermitRootLogin)"), 1)
        for text, ok in (("PermitRootLogin prohibit-password", True), ("permitrootlogin prohibit-password", True),
                         ("permitrootlogin without-password", True), ("PermitRootLogin without-password", True),
                         ("PermitRootLogin yes", False), ("permitrootlogin no", False),
                         ("PermitRootLogin Prohibit-Password", False), ("PERMITROOTLOGIN prohibit-password", False),
                         ("PermitRootLogin prohibit-password extra", False), ("", False)):
            r = subprocess.run(["grep", "-qxE", m.group(1)], input=text + "\n", text=True)
            self.assertEqual(r.returncode == 0, ok, text)

    def run_labels(self, paths, restorecon, on="shift; sh -c \"$*\""):
        """labels over PATHS with a stub `on` that runs its command here and a
        stub restorecon (a shell body); returns (rc, the record, restorecon's
        arguments)."""
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        rc_stub = d / "bin" / "restorecon"
        rc_stub.write_text(f'#!/bin/sh\necho "$@" >>"{d}/args"\n{restorecon}\n')
        rc_stub.chmod(0o755)
        script = f"W={d}\non() {{ {on}; }}\n" + function("labels", QTEXT) + 'labels adopt "$@"'
        r = subprocess.run([BASH, "-c", script, "x", *paths], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "PATH": f"{d / 'bin'}:{os.environ['PATH']}"})
        rec = d / "restorecon-adopt.txt"
        args = d / "args"
        return r.returncode, rec.read_text() if rec.exists() else None, args.read_text() if args.exists() else None

    def test_labels_skips_paths_that_dont_exist(self):
        # Rehearsal 4: family S makes no /usr/local/lib/backshot1, and
        # restorecon's own "No such file or directory" failed the check.
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "crypttab").write_text("x\n")
        (d / "ssh").mkdir()
        gone = d / "lib" / "backshot1"
        rc, rec, args = self.run_labels([str(d / "crypttab"), str(gone), str(d / "ssh")], "exit 0")
        self.assertEqual((rc, rec), (0, ""))
        self.assertEqual(args, f"-nvR {d / 'crypttab'} {d / 'ssh'}\n")

    def test_labels_fails_and_keeps_what_restorecon_would_relabel(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "crypttab").write_text("x\n")
        say = (f"echo 'Would relabel {d}/crypttab from system_u:object_r:user_tmp_t:s0 "
               "to system_u:object_r:etc_t:s0'")
        rc, rec, _ = self.run_labels([str(d / "crypttab")], say)
        self.assertNotEqual(rc, 0)
        self.assertIn(f"Would relabel {d}/crypttab from system_u:object_r:user_tmp_t:s0", rec)
        # restorecon's own error, on a path that exists, still fails it.
        rc, rec, _ = self.run_labels([str(d / "crypttab")], "echo 'restorecon: lstat failed' >&2; exit 255")
        self.assertNotEqual(rc, 0)
        self.assertIn("lstat failed", rec)

    def test_labels_fails_when_nothing_ran(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "crypttab").write_text("x\n")
        # ssh failing without a word, and no path there at all.
        self.assertNotEqual(self.run_labels([str(d / "crypttab")], "exit 0", on="return 255")[0], 0)
        rc, _, args = self.run_labels([str(d / "none")], "exit 0")
        self.assertNotEqual(rc, 0)
        self.assertIsNone(args)

    def test_both_label_checks_use_labels(self):
        self.assertNotIn("restorecon -nvR /", QTEXT)
        # The paths of rehearsal 4's check, and /etc/systemd/sleep.conf.d,
        # which bs1-adopt left etc_t then (docs/design/ultramarine.md,
        # Fourth run).
        self.assertIn("labels adopt /etc/crypttab /etc/backshot1 /etc/dracut.conf.d /usr/local/lib/backshot1 /etc/ssh "
                      "/root/.ssh /etc/systemd/sleep.conf.d\n", QTEXT)
        self.assertIn("labels ultramarine /root/.ssh /root/tester-password /etc/ssh /etc/crypttab /etc/fstab "
                      "/etc/hostname /home/tester\n", QTEXT)

    def test_sleep_drop_in_is_there_and_systemd_conf_t(self):
        # labels skips a path that isn't there, so this check asks for both.
        adopt = function("adopt", QTEXT)
        self.assertRegex(adopt, r'(?m)^    check "[^"]*\(sleep-labels\.txt\)" sleep_labels$')
        self.assertLess(adopt.index('"sh $BS1/bs1-adopt" >"$W/adopt.log"'), adopt.index(" sleep_labels\n"))
        d = "/etc/systemd/sleep.conf.d"
        f = d + "/90-backshot1.conf"
        self.assertIn(f, (BS1 / "bs1-adopt").read_text())
        good, user, etc = "system_u:object_r:systemd_conf_t:s0", "unconfined_u:object_r:systemd_conf_t:s0", "unconfined_u:object_r:etc_t:s0"
        for labels, ok in (({d: good, f: good}, True), ({d: user, f: user}, True),
                           ({d: etc, f: etc}, False), ({d: good, f: etc}, False), ({d: etc, f: good}, False),
                           ({d: good}, False), ({}, False), ({d: "?", f: "?"}, False)):
            with self.subTest(labels=labels), tempfile.TemporaryDirectory() as t:
                # A stub stat: the label and name of each path LABELS has.
                stat = Path(t) / "stat"
                stat.write_text("#!/bin/sh\ntest \"$1 $2\" = '-c %C %n' || exit 2\nshift 2\nrc=0\n"
                                'for p; do case $p in\n' + "".join(f"{p}) echo '{c} {p}' ;;\n" for p, c in labels.items()) +
                                '*) echo "stat: cannot statx $p" >&2; rc=1 ;;\nesac; done\nexit $rc\n')
                stat.chmod(0o755)
                script = (f'W={t}\non() {{ shift; sh -c "$*"; }}\n{line("SLEEP_D", QTEXT)}\n' +
                          function("sleep_labels", QTEXT) + "sleep_labels")
                r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                                   env={**os.environ, "PATH": f"{t}:{os.environ['PATH']}"})
                self.assertEqual((r.returncode == 0, r.stderr), (ok, ""))
                rec = (Path(t) / "sleep-labels.txt").read_text()
                for p in (d, f):
                    self.assertIn(f"{labels[p]} {p}\n" if p in labels else f"cannot statx {p}\n", rec)

    def test_installer_line_in_the_rehearsal(self):
        # The rehearsal's view of the installer's crypttab, the script's own.
        r = subprocess.run([BASH, "-c", function("crypttab_text") + f"crypttab_text {UUID}"], capture_output=True, text=True)
        self.assertIn(r.stdout.strip().replace(UUID, "<UUID>"),
                      QTEXT.replace("luks-$uuid UUID=$uuid", "luks-<UUID> UUID=<UUID>"))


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


class FamilyS(unittest.TestCase):
    """bs1-luks on what this installer writes: the root's crypttab line with
    the options discard,x-initrd.attach, and a command line with
    rd.luks.uuid only, which doesn't override crypttab, so dracut with
    systemd is family S: the key field becomes the drive's key, the
    installer's options kept, keyfile-timeout added; the rehearsal's
    want_crypttab is what this writes."""

    def tab(self):
        r = subprocess.run([BASH, "-c", function("crypttab_text") + f"crypttab_text {UUID}"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_command_line_leaves_crypttab_in_charge(self):
        m = re.search(r"over='([^']*)'", (BS1 / "bs1-luks").read_text())
        self.assertIsNotNone(m)
        r = subprocess.run([BASH, "-c", function("grub_args") + function("kernel_cmdline") + f"kernel_cmdline {BTRFS} {UUID}"],
                           capture_output=True, text=True)
        cmdline = "BOOT_IMAGE=(hd0,gpt2)/vmlinuz-7.3.6-300.fc45.x86_64 " + r.stdout.strip()
        r = subprocess.run([BASH, "-c", f"over='{m.group(1)}'; [[ $1 =~ $over ]]", "x", cmdline])
        self.assertEqual(r.returncode, 1, "the command line would make bs1-adopt attended")

    @unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
    def test_tab_line_and_edit(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        tab = d / "crypttab"
        tab.write_text(self.tab())
        r = subprocess.run([BASH4, "-c", f'. "{BS1}/bs1-luks"; lk_tab_line "$1" {MAP} /dev/nvme0n1p3 {UUID}', "x", str(tab)],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "none discard,x-initrd.attach\n"), r.stderr)
        script = f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; lk_tab_edit "$@"'
        edit = f"{MAP}|S|{UUID}|1|0"
        r = subprocess.run([BASH4, "-c", script, "x", str(tab), edit], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        want = RehearsalBs1.rehearsal(self, f"want_crypttab {UUID}")
        self.assertEqual(r.stdout, want)
        self.assertEqual(want, f"{MAP}\tUUID={UUID}\t{KEYSPEC}\tdiscard,x-initrd.attach,keyfile-timeout=30s\n")
        # A second run over its own output reproduces it.
        tab.write_text(r.stdout)
        r2 = subprocess.run([BASH4, "-c", script, "x", str(tab), edit], capture_output=True, text=True, timeout=30)
        self.assertEqual(r2.stdout, r.stdout)


class Guest(Base):
    """The ultramarine45 farm guest: make-ultramarine.sh around the
    rehearsal's ULTRAMARINE_GUEST mode, which a rehearsal never enters (its
    QEMU line, its checks and its boots stay as they were); the guest's own
    hardware (a 32 GiB disk on virtio, OVMF without Secure Boot), its
    partitions' names (vda1, not nvme0n1p1), its stop before BackShot1's
    adopt, the first boot's setup script (the serial console after the
    installer's words in GRUB_CMDLINE_LINUX, /etc/kernel/cmdline and every
    BLS entry), the prompt console-boot.py must see.
    ultramarine-bootstrap.sh itself has no guest case."""

    MAKE = TESTVM / "make-ultramarine.sh"
    HEAD = re.compile(r"^SERIAL=BKOUMTEST.*?^fi\n", re.M | re.S)
    KARGS = "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="um-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.log = self.t / "qemu-argv"

    def exe(self, name, text):
        p = self.bin / name
        p.write_text(text)
        p.chmod(0o755)

    def bash(self, script, env=None):
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C",
                                   "HOME": str(self.t), **(env or {})})

    def qemu_argv(self, guest, what="rescue"):
        """vm()'s QEMU command line, the rehearsal's head run for real with GUEST."""
        self.exe("qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{self.log}\n")
        (self.t / "setup.sh").write_text("true\n")
        env = {"ULTRAMARINE_GUEST": guest, "ULTRAMARINE_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        r = self.bash(f"""W={self.t} OVMF=/o PORT=2997 INTERNAL=/i.qcow2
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
        for what in ("rescue", "drive", ""):
            names, argv = self.qemu_argv("", what)
            self.assertEqual(names, "umtest nvme0n1 [p] 40G")
            dev = self.opts(argv, "-device")
            self.assertIn("nvme,drive=internal,serial=BKOUMTEST", dev)
            self.assertEqual([d for d in dev if "bootindex" in d],
                             ["usb-storage,bus=usb.0,drive=stick,bootindex=1"] if what == "rescue" else [])
            self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
            self.assertEqual(self.opts(argv, "-global"), ["driver=cfi.pflash01,property=secure,value=on"])
            self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", self.opts(argv, "-drive"))
        # Its ultramarine boot and what follows, outside guest mode.
        self.assertIn('        echo "== ultramarine: the disk and $BIG, from NVRAM, the passphrase typed"\n        vm ultramarine drive\n    fi\n', QTEXT)
        self.assertIn("else shots ultramarine 20 40 70; fi", QTEXT)

    def test_guest_hardware(self):
        names, argv = self.qemu_argv("ultramarine45")
        self.assertEqual(names, "ultramarine45 vda [] 32G")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOUMTEST", dev)
        self.assertFalse([d for d in dev if d.startswith("nvme")])
        self.assertIn("usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512", dev)
        self.assertEqual([d for d in dev if "bootindex" in d], ["usb-storage,bus=usb.0,drive=stick,bootindex=1"])
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", self.opts(argv, "-drive"))
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The first boot: the disk alone, and first in the boot order (that
        # firmware has an "EFI Internal Shell": nobara44's first build).
        _, argv = self.qemu_argv("ultramarine45", "")
        dev = self.opts(argv, "-device")
        self.assertEqual([d for d in dev if d.startswith("usb-storage")], [])
        self.assertEqual([d for d in dev if "bootindex" in d], ["virtio-blk-pci,drive=internal,serial=BKOUMTEST,bootindex=1"])
        # The installer wants MIN_DISK_GIB, 16.
        self.assertLess(int(re.search(r"^MIN_DISK_GIB=(\d+)$", TEXT, re.M).group(1)), 32)

    def test_guest_mode_needs_its_setup(self):
        (self.t / "empty").write_text("")
        for env in ({}, {"ULTRAMARINE_GUEST_SETUP": str(self.t / "empty")}):
            r = self.bash(self.HEAD.search(QTEXT).group(0), {"ULTRAMARINE_GUEST": "ultramarine45", **env})
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn("ULTRAMARINE_GUEST needs ULTRAMARINE_GUEST_SETUP", r.stderr)

    def test_firmware_boots_on_a_failed_boot(self):
        (self.t / "console-ultramarine.log").write_bytes(
            b"\x1b[2J\x1b[01;01HBdsDxe: loading Boot0002 \"EFI Internal Shell\" from Fv(7cb8)/FvFile(7c04)\r\n\x1b[0mShell> \r\n")
        r = self.bash(f"W={self.t}\n{function('firmware_boots', QTEXT)}firmware_boots ultramarine; firmware_boots none\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), [
            "        the firmware's boot options (console-ultramarine.log):",
            '          BdsDxe: loading Boot0002 "EFI Internal Shell" from Fv(7cb8)/FvFile(7c04)',
            "        the firmware's boot options (console-none.log):",
            "          none on the serial console"])
        self.assertIn("[[ -z $GUEST ]] || firmware_boots ultramarine\n", QTEXT)

    def test_partition_names_follow_the_disk(self):
        # Every partition the ultramarine boot's checks name is TDEV + PS + N
        # (nvme0n1p1 in the rehearsal, vda1 in a guest).
        self.assertEqual(QTEXT.count("nvme0n1"), 2)   # TDEV's value and its comment
        self.assertNotRegex(QTEXT, r"\}p[123]\b")
        # The GPT check as the guest's shell gets it, in both modes.
        m = re.search(r'check "GPT: p1 .*? \\\n\s+on root (.*?% 2048 \)\) = 0\')\n', QTEXT, re.S)
        self.assertTrue(m)
        for env, d, p in (("TDEV=nvme0n1 PS=p", "nvme0n1", "nvme0n1p"), ("TDEV=vda PS=''", "vda", "vda")):
            r = self.bash(f"{env}\nprintf '%s' {m.group(1)}\n")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.exe("findmnt", f"#!/bin/sh\ncase $3 in /boot/efi) echo /dev/{p}1 ;; /boot) echo /dev/{p}2 ;; esac\n")
            self.exe("lsblk", f"""#!/bin/sh
case "$2 $3" in
"PTTYPE /dev/{d}") echo gpt ;;
"TYPE /dev/{d}") printf 'disk\\npart\\npart\\npart\\n' ;;
"FSTYPE /dev/{p}1") echo vfat ;; "FSTYPE /dev/{p}2") echo ext4 ;; "FSTYPE /dev/{p}3") echo crypto_LUKS ;;
"SIZE /dev/{p}1") echo 629145600 ;; "SIZE /dev/{p}2") echo 2147483648 ;;
"PARTLABEL /dev/{p}1") echo "EFI System Partition" ;; "PARTTYPE /dev/{p}1") echo c12a7328-f81f-11d2-ba4b-00a0c93ec93b ;;
"PARTLABEL /dev/{p}2"|"PARTLABEL /dev/{p}3") echo ;;
*) echo "lsblk $*" >&2; exit 1 ;;
esac
""")
            self.exe("cat", f"""#!/bin/sh
case $1 in /sys/class/block/{p}1/start) echo 2048 ;; /sys/class/block/{p}3/start) echo 5425152 ;; /sys/class/block/{p}3/size) echo 61681664 ;;
*) echo "cat $*" >&2; exit 1 ;; esac
""")
            r2 = self.bash(r.stdout)
            self.assertEqual((r2.returncode, r2.stderr), (0, ""), env)
            for f in ("findmnt", "lsblk", "cat"):
                (self.bin / f).unlink()

    def test_guest_mode_stops_before_adopt_and_the_later_boots(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$ULTRAMARINE_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm ultramarine-drive drive"))
        self.assertLess(stop, QTEXT.index("vm ultramarine-nodrive\n"))
        # adopt runs only outside guest mode, in the same boot; the guest's
        # first boot has no drive.
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertRegex(block, r"(?s)        else\n            echo \"== ultramarine: BackShot1's bs1-adopt, twice\"\n.*?then adopt ultramarine;")
        first = QTEXT[QTEXT.index('echo "== ultramarine: the guest'):QTEXT.index("    typer ultramarine ")]
        self.assertIn("        vm ultramarine\n    else\n", first)
        self.assertIn('"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}"', QTEXT)
        self.assertIn('qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"', QTEXT)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "ttyS0", "plymouth.enable"):
            self.assertNotIn(word, TEXT)

    def setup_script(self):
        text = self.MAKE.read_text()
        consts = "".join(line(n, text) + "\n" for n in ("USERNAME", "KARGS"))
        r = self.bash(consts + function("setup_script", text) + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def fake_root(self, entries, mkconfig=""):
        """The installer's files under self.t/r (GRUB's defaults and the
        command line as ultramarine-bootstrap.sh writes and checks them, the
        space of the empty GRUB_CMDLINE_LINUX_DEFAULT at its end), the
        setup's tools faked (grub2-mkconfig also runs MKCONFIG); returns the
        setup script with its paths moved there."""
        self.cmd = self.out(f"kernel_cmdline {BTRFS} {UUID}").strip()
        self.root = root = self.t / "r"
        for d in ("etc/default", "etc/kernel", "boot/loader/entries", "boot/grub2", "root", "proc/sys/kernel"):
            (root / d).mkdir(parents=True)
        # The guest's host name, which the setup prints last (a Mac has no /proc).
        (root / "proc/sys/kernel/hostname").write_text("ultramarine45\n")
        (root / "etc/default/grub").write_text(self.out(f'grub_defaults_text "$(grub_args {UUID})"'))
        (root / "etc/kernel/cmdline").write_text(self.cmd + " \n")
        os.chmod(root / "etc/kernel/cmdline", 0o640)
        for name, opts in entries.items():
            (root / "boot/loader/entries" / name).write_text(
                f"title Ultramarine Linux (7.3.6-300.fc45.x86_64) 45 (KDE Plasma Edition)\nversion 7.3.6-300.fc45.x86_64\n"
                f"linux /vmlinuz-7.3.6\ninitrd /initramfs-7.3.6.img\noptions {self.cmd + ' ' if opts is None else opts}\n"
                f"grub_users $grub_users\ngrub_arg --unrestricted\ngrub_class ultramarine\n")
        (root / "root/tester-password").write_text("x\n")
        self.exe("chpasswd", "#!/bin/sh\ncat >/dev/null\n")
        for f in ("systemctl", "id"):
            self.exe(f, "#!/bin/sh\nexit 0\n")
        self.exe("restorecon", f"#!/bin/sh\necho \"$@\" >>{self.t}/restorecon-argv\n")
        self.exe("grub2-mkconfig", f"#!/bin/sh\n[ \"$1 $2\" = \"-o /boot/grub2/grub.cfg\" ] || exit 9\n{mkconfig}\n"
                                   f"echo blscfg >{root}/boot/grub2/grub.cfg\necho done\n")
        s = self.setup_script()
        for path in ("/etc/default/grub", "/etc/kernel/cmdline", "/boot/loader/entries", "/root/", "/proc/sys/kernel/hostname"):
            s = s.replace(path, f"{root}{path}")
        # (grub2-mkconfig's -o stays as it is: the fake checks it.)
        return s.replace("/boot/grub2/grub.cfg || {", f"{root}/boot/grub2/grub.cfg || {{")

    def check_result(self, end=""):
        root = self.root
        grub = (root / "etc/default/grub").read_text()
        self.assertEqual(grub, self.out(f'grub_defaults_text "$(grub_args {UUID}) {self.KARGS}"'))
        self.assertEqual((root / "etc/kernel/cmdline").read_text(), f"{self.cmd} {self.KARGS}{end}\n")
        for e in (root / "boot/loader/entries").iterdir():
            lines = e.read_text().splitlines()
            self.assertEqual([l for l in lines if l.startswith("options ")], [f"options {self.cmd} {self.KARGS}{end}"], e.name)
            self.assertIn("grub_users $grub_users", lines)
        self.assertEqual(list(root.rglob("*.bko-new")), [])

    def test_setup_script_adds_the_serial_console_once(self):
        body = self.fake_root({"m-7.3.6-300.fc45.x86_64.conf": None, "m-0-rescue.conf": None})
        self.assertIn("chpasswd -e", body)
        self.assertIn("systemctl set-default multi-user.target", body)
        files = [self.root / "etc/default/grub", self.root / "etc/kernel/cmdline", *(self.root / "boot/loader/entries").iterdir()]
        inodes = [f.stat().st_ino for f in files]
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.check_result()
        self.assertNotIn("$6$salt", r.stdout + r.stderr)
        # Written in place: the mode and the SELinux label stay; restorecon
        # is asked about each, and the files the tools wrote.
        self.assertEqual([f.stat().st_ino for f in files], inodes)
        self.assertEqual((self.root / "etc/kernel/cmdline").stat().st_mode & 0o777, 0o640)
        asked = (self.t / "restorecon-argv").read_text().split()
        self.assertEqual(asked[0], "-v")
        for f in (*map(str, files), "/etc/shadow", "/boot/grub2/grub.cfg", "/etc/systemd/system/default.target"):
            self.assertIn(f, asked)
        self.assertEqual(list((self.root / "root").iterdir()), [])
        self.assertEqual((self.root / "boot/grub2/grub.cfg").read_text(), "blscfg\n")

    def test_setup_script_takes_grub2_mkconfigs_own_command_lines(self):
        # 10_linux's update_bls_cmdline writes /etc/kernel/cmdline and every
        # entry's options from GRUB_CMDLINE_LINUX, a space at the end; a
        # second run doesn't add the words again.
        r = self.t / "r"
        body = self.fake_root({"m-7.3.6.conf": None, "m-0-rescue.conf": None}, f"""
. {r}/etc/default/grub 2>/dev/null
c="root=UUID={BTRFS} ro rootflags=subvol=root $GRUB_CMDLINE_LINUX "
echo "$c" >{r}/etc/kernel/cmdline
for e in {r}/boot/loader/entries/*.conf; do sed "s|^options .*|options $c|" "$e" >{r}/x; cat {r}/x >"$e"; done; rm {r}/x""")
        for _ in range(2):
            p = self.bash(body)
            self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
            self.check_result(" ")

    def test_setup_script_refuses(self):
        # An entry that takes its options from grubenv's kernelopts, no
        # entry at all, an entry grub2-mkconfig wrote without the words, no
        # GRUB_CMDLINE_LINUX line: nothing would carry the serial console.
        r = self.t / "r"
        for entries, mkconfig, spoil, why in (
                ({"m.conf": "$kernelopts"}, "", "", "takes $kernelopts from grubenv"),
                ({}, "", "", "no BLS entry"),
                ({"m.conf": None}, f"e={r}/boot/loader/entries/m.conf; sed 's/ console=ttyS0[^ ]*//' $e >{r}/x; cat {r}/x >$e", "", "hasn't the serial console once"),
                ({"m.conf": None}, "", f"echo GRUB_TIMEOUT=5 >{r}/etc/default/grub", 'not one GRUB_CMDLINE_LINUX="..." line')):
            body = self.fake_root(entries, mkconfig)
            p = self.bash(f"{spoil}\n{body}")
            self.assertEqual(p.returncode, 1, p.stdout + p.stderr)
            self.assertIn(why, p.stdout)
            shutil.rmtree(r)

    def check_boot(self, cpu="GenuineIntel", failed="", mce="", **files):
        """check_script's checks in a faked ultramarine45; returns (rc, output)."""
        text = self.MAKE.read_text()
        s = self.bash(function("check_script", text) + "check_script").stdout
        r = self.t / "c"
        shutil.rmtree(r, True)
        (r / "root").mkdir(parents=True)
        cmd = self.out(f"kernel_cmdline {BTRFS} {UUID}").strip()
        have = {"cpuinfo": f"vendor_id\t: {cpu}\n", "cmdline": f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz-7 {cmd} {self.KARGS} \n", "hostname": "ultramarine45\n",
                "os-release": "ID=ultramarine\nVERSION_ID=45\n", "crypttab": f"{MAP} UUID={UUID} none discard,x-initrd.attach\n", "fstab": FSTAB, **files}
        for k, v in have.items():
            (r / k).write_text(v)
        for a, b in (("/proc/cpuinfo", "cpuinfo"), ("/proc/cmdline", "cmdline"), ("/proc/sys/kernel/hostname", "hostname"),
                     ("/etc/os-release", "os-release"), ("/etc/crypttab", "crypttab"), ("/etc/fstab", "fstab")):
            s = s.replace(a, str(r / b))
        (r / "failed").write_text(failed)
        (r / "mce").write_text(mce)
        self.exe("systemctl", f"""#!/bin/sh
case $1 in is-system-running) [ -s {r}/failed ] && {{ echo degraded; exit 1; }}; echo running ;; --failed) cat {r}/failed ;;
get-default) echo multi-user.target ;; is-enabled) exit 0 ;; esac
""")
        self.exe("journalctl", f"#!/bin/sh\ncat {r}/mce\n")
        self.exe("findmnt", f"""#!/bin/sh
case "$*" in "-no SOURCE /") echo "/dev/mapper/{MAP}[/root]" ;; "-no FSTYPE,SOURCE /") echo "btrfs  /dev/mapper/{MAP}[/root]" ;;
"-no FSTYPE,SOURCE /home") echo "btrfs  /dev/mapper/{MAP}[/home]" ;; esac
""")
        self.exe("efibootmgr", "#!/bin/sh\nprintf 'BootCurrent: 0002\\nBootOrder: 0002,0000\\nBoot0000* UiApp\\nBoot0002* Ultramarine\\tHD(1,GPT)/\\\\EFI\\\\fedora\\\\shimx64.efi\\n'\n")
        for n, o in (("swapon", "echo /dev/zram0"), ("blkid", "echo ultramarine"), ("getenforce", "echo Enforcing"), ("restorecon", ":"), ("timeout", 'shift; exec "$@"'),
                     ("getent", "echo 'x:$6$a$b:1::::::'"), ("lsblk", ":"), ("btrfs", ":"), ("df", ":"), ("ausearch", "cat >/dev/null")):
            self.exe(n, f"#!/bin/sh\n{o}\n")
        p = subprocess.run([BASH, "-s"], input=s, capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{self.bin}:/usr/bin:/bin", "LC_ALL": "C"})
        self.assertEqual(p.stderr, "")
        return p.returncode, p.stdout

    def test_check_boot(self):
        rc, out = self.check_boot()
        self.assertEqual((rc, re.findall(r"(?m)^FAIL.*", out)), (0, []), out)
        self.assertEqual(len(re.findall(r"(?m)^ok    ", out)), 12, out)
        mce = "mcelog.service loaded failed failed Machine Check Exception Logging Daemon\n"
        refuses = "mcelog: ERROR: AMD Processor family 25: mcelog does not support this processor.\n"
        for kw, bad in ((dict(cpu="AuthenticAMD", failed=mce, mce=refuses), None),
                        (dict(failed=mce, mce=refuses), "no unit failed"),
                        (dict(cpu="AuthenticAMD", failed=mce, mce="exited"), "no unit failed"),
                        (dict(cpu="AuthenticAMD", failed=mce + "foo.service loaded failed failed Foo\n", mce=refuses), "no unit failed"),
                        (dict(hostname="umtest\n"), "hostname"),
                        (dict(cmdline=f"root=UUID={BTRFS} ro rootflags=subvol=root rd.luks.uuid={MAP} rhgb quiet\n"), "the command line"),
                        (dict(crypttab=f"{MAP} UUID={UUID} {KEYSPEC} discard\n"), "crypttab")):
            rc, out = self.check_boot(**kw)
            fails = re.findall(r"(?m)^FAIL  (.*)", out)
            self.assertEqual((rc, len(fails)), (1, 1) if bad else (0, 0), (kw, out))
            if bad:
                self.assertIn(bad, fails[0])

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
        iso = self.t / "ultramarine-45-live-anaconda-x86_64.iso"
        iso.write_text("")
        for args, why in ((["ultramarine44", "/x", "/y", "/z"], "NAME is ultramarine45"),
                          (["ultramarine45", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["ultramarine45", str(self.MAKE), "/y", "/z"], "the ISO should be ultramarine-45-live-anaconda-x86_64.iso"),
                          (["ultramarine45", str(iso), "/nonexistent.img", "/z"], "no such rescue image"),
                          (["ultramarine45"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)

    def run_cleanup(self, rc):
        """make-ultramarine's cleanup trap on exit RC, over a work dir as the
        rehearsal leaves it; returns WORK_DIR's failed-* dirs."""
        text = self.MAKE.read_text()
        self.assertIn("trap cleanup EXIT\n", text)
        wdir, work = self.t / "wd", self.t / "work"
        uq = work / "uq"
        (uq / "keys").mkdir(parents=True)
        wdir.mkdir()
        for f in ("console-ultramarine.log", "bootstrap.log", "ultramarine-avc.txt", "screen-ultramarine-40s.png", "vars.fd",
                  "stick.img", "stick.qcow2", "mybig512.raw", "monitor-ultramarine.sock"):
            (uq / f).write_text(f)
        for f in ("disk-passphrase", "id_ed25519", "id_ed25519.pub", "ssh_host_ed25519_key"):
            (uq / "keys" / f).write_text(f)
        (work / "vm-run.log").write_text("vm-run")
        (work / "setup.sh").write_text("HASH=x")
        os.chmod(uq / "bootstrap.log", 0o444)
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
        self.assertEqual(sorted(p.name for p in dirs[0].iterdir()),
                         sorted(["console-ultramarine.log", "bootstrap.log", "ultramarine-avc.txt", "screen-ultramarine-40s.png",
                                 "vars.fd", "vm-run.log", "disk-passphrase", "id_ed25519", "id_ed25519.pub"]))
        for f in ("disk-passphrase", "id_ed25519", "id_ed25519.pub"):
            self.assertEqual(os.stat(dirs[0] / f).st_mode & 0o777, 0o600, f)

    def test_success_keeps_no_failed_dir(self):
        self.assertEqual(self.run_cleanup(0), ([], ""))

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        self.assertIn(f'KARGS="{self.KARGS}"', text)
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOUMTEST --memory 4096"', text)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOUMTEST ")
        for f in ("console-passphrase", "uefi-vars.fd", "root-password", "id_ed25519", "vm-run-options",
                  "qemu-img snapshot -c fresh-install", "console-boot.py", "ULTRAMARINE_GUEST=$name ULTRAMARINE_GUEST_SETUP=",
                  "DISK_DIR=$wdir", "realworld/ultramarine-bootstrap-qemu.sh", "== INSTALLED"):
            self.assertIn(f, text)

    def test_rebuild_one(self):
        one = TESTVM / "rebuild-one.sh"
        r = subprocess.run([BASH, str(one), "--inputs", "ultramarine45"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]), (0, ["own ultramarine45", "uses kubuntu2604-rescue"]), r.stderr)
        text = one.read_text()
        self.assertRegex(text, r"\nultramarine45\) cmd=\(asm \$T/make-ultramarine\.sh ultramarine45 "
                               r"\"\$SRC/ultramarine-45-live-anaconda-x86_64\.iso\" \$IN/kubuntu2604-rescue/rescue-test\.img \"\$W\"\) ;;\n")
        self.assertRegex(text, r"\ncase \$G in [^\n]*\|ultramarine45[|)]")


if __name__ == "__main__":
    unittest.main()
