"""parrot-bootstrap.sh (testvm/realworld: Parrot OS 7.5 "echo", the KDE
"home" edition, on the A100, from the rescue stick,
laid out as Parrot's Calamares 3.3.14 does "Erase disk" with "Encrypt
system") and its QEMU rehearsal: the arguments, and the installer's rules as
the script's own functions run them from its text: the partition table,
/etc/fstab and /etc/crypttab to the byte as the fstab module's Python
formats them, GRUB's command line and the grubcfg module's rewrite of
/etc/default/grub (GRUB_ENABLE_CRYPTODISK=y), the localecfg module's
locale.gen, the keyboard module's files, the users module's and
calamares-sources-final's /etc/hosts, settings.conf's exec sequence, the
passphrase file's shape, the replayed files' sha256 list.  The rehearsal:
what it stages (`backshot1 stage`'s scripts), its three boots, family A
(attended) as bs1-luks and backshot1 have it.  And bs1-luks's classification
of this install (Debian initramfs-tools, crypttab's keyscript=/bin/cat with
/crypto_keyfile.bin, GRUB cryptodisk): attended, not family D.  No root, no
disk: the script stops at its root check.  Runs on bash 3.2 (the bs1-luks
classes need bash 4, as test_bs1_luks.py's)."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("parrot-bootstrap.sh's tests don't run as root")

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_bs1_luks as bs1luks  # noqa: E402

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "parrot-bootstrap.sh"
QEMU = TESTVM / "realworld" / "parrot-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
CODE = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))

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
    assert m, f"no {name}= in parrot-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"$', TEXT, re.M | re.S)
    assert m, f"no {name}=\"...\" in parrot-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "GPT_OVERHEAD", "ESP_NAME", "GUID_ESP", "GUID_LINUX", "CRYPTTAB_OPTIONS"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "fstab_line",
             "crypttab_line", "fstab_text", "crypttab_text", "grub_cmdline", "grub_default_params",
             "grub_default_rewrite", "grub_cfg_boots", "locale_gen_rewrite", "locale_conf_text", "vconsole_rewrite", "x11_keyboard_text",
             "default_keyboard_text", "hosts_text", "final_hosts_text", "final_sources_text", "exec_sequence"]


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
        iso = "/mnt/bs1-backup/backshot1/parrot/Parrot-home-7.5_amd64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOPARTEST", iso, "/mnt/bs1-backup/backshot1/keys", "partest")

    def test_serial_matched_as_a_string(self):
        # awk compares numeric-looking fields as numbers unless forced:
        # 0012345 must not be serial 12345, nor 1E5 100000.
        line = next(l for l in TEXT.splitlines() if l.startswith("disks=$(lsblk -dnrpo NAME,TYPE,SERIAL"))
        prog = re.search(r"awk -v s=\"\$SERIAL\" '([^']*)'", line).group(1)
        lsblk = "/dev/a disk 0012345\n/dev/b disk 1E5\n/dev/c disk S7XMNF0Y787118\n/dev/d part 12345\n/dev/e disk 2345E8761234\n"
        for awk in sorted({a for a in (shutil.which("awk"), shutil.which("mawk"), shutil.which("gawk")) if a}):
            for serial, want in (("12345", ""), ("12345.0", ""), ("1.2345e4", ""), ("100000", ""), ("1E999", ""),
                                 ("0012345", "/dev/a\n"), ("1E5", "/dev/b\n"), ("S7XMNF0Y787118", "/dev/c\n")):
                got = subprocess.run([awk, "-v", "s=" + serial, prog], input=lsblk, capture_output=True, text=True).stdout
                self.assertEqual(got, want, (awk, serial))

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
        self.assertEqual(pinned("ISO_SHA256"), "f712c4ef0e0a47e4b32d67db74fc71d20e1b116a8a6e9f04fb735988a699da8d")
        self.assertEqual(pinned("ISO_NAME"), "Parrot-home-7.5_amd64.iso")
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("GPT_OVERHEAD")), ("2", "300", "67"))
        self.assertEqual(pinned("ESP_NAME"), "EFI")
        self.assertEqual((pinned("KEYFILE_BYTES"), pinned("ENTROPY_BYTES")), ("2048", "512"))
        self.assertEqual(pinned("CRYPTTAB_OPTIONS"), "luks,discard,keyscript=/bin/cat")
        self.assertEqual((pinned("CALAMARES_VERSION"), pinned("KPMCORE_VERSION")), ("3.3.14-1", "24.12.3-2"))

    def test_efi_id_is_the_branding(self):
        self.assertEqual((pinned("DISTRIBUTOR"), pinned("EFI_ID")), ("Parrot", "Parrot"))

    def test_installer_lists(self):
        self.assertEqual(quoted("GROUPS_WANTED").split(),
                         ["cdrom", "floppy", "sudo", "audio", "dip", "video", "plugdev", "netdev", "lpadmin", "scanner",
                          "bluetooth", "dialout"])
        seq = quoted("EXEC_SEQUENCE").split()
        self.assertEqual(seq[:6], ["partition", "mount", "unpackfs", "luksbootkeyfile", "dpkg-unsafe-io", "sources-media"])
        self.assertLess(seq.index("luksbootkeyfile"), seq.index("fstab"))
        self.assertLess(seq.index("bootloader-config"), seq.index("grubcfg"))
        self.assertEqual(seq[-4:], ["dpkg-unsafe-io-undo", "sources-media-unmount", "sources-final", "umount"])
        self.assertNotIn("packages", seq)

    def test_replayed_files(self):
        lines = quoted("REPLAYED").splitlines()
        paths = []
        for line in lines:
            m = re.fullmatch(r"([0-9a-f]{64})  ((?:\$MODDIR)?/\S+)", line)
            self.assertTrue(m, line)
            paths.append(m.group(2))
        self.assertEqual(len(paths), len(set(paths)))
        for h in ("bootloader-config", "dpkg-unsafe-io", "sources-final", "sources-media"):
            self.assertIn(f"/usr/share/calamares/helpers/calamares-{h}", paths)
        for m in ("mount", "fstab", "displaymanager", "networkcfg", "grubcfg", "bootloader", "initramfscfg", "unpackfs"):
            self.assertIn(f"$MODDIR/{m}/main.py", paths)
        self.assertIn("/etc/calamares/settings.conf", paths)
        self.assertEqual(pinned("MODDIR"), "/usr/lib/x86_64-linux-gnu/calamares/modules")
        # MODDIR is set before REPLAYED, which expands it.
        self.assertLess(TEXT.index("MODDIR="), TEXT.index('REPLAYED="'))
        self.assertIn('live sha256sum --quiet -c /tmp/bko-replayed.sha256 || die', TEXT)

    def test_kpmcore_and_module_commands(self):
        self.assertIn('live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$ROOTP" <"$KEY"', TEXT)
        self.assertIn('live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"', TEXT)
        self.assertIn('live mkfs.fat -F32 -I "$ESP"', TEXT)
        self.assertIn('live mkfs.btrfs --force "/dev/mapper/$MAP"', TEXT)
        self.assertIn('in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"', TEXT)
        self.assertIn("in_root apt -y install grub-efi-amd64", TEXT)
        self.assertIn("in_root apt-get -y install cryptsetup-initramfs cryptsetup keyutils", TEXT)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --force", TEXT)
        self.assertIn("grub-mkconfig -o /boot/grub/grub.cfg", TEXT)
        self.assertIn("update-initramfs -k all -c -t", TEXT)
        self.assertIn("useradd -m -U -s /bin/bash -c", TEXT)
        self.assertIn("printf '%%sudo ALL=(ALL) ALL\\n'", TEXT)
        self.assertIn("apt -y purge live-boot live-config live-config-doc live-config-systemd live-tools calamares-settings-parrot", TEXT)
        self.assertIn("apt -y autopurge", TEXT)
        self.assertIn('echo "deb [trusted=yes] file:/run/live/medium echo main"', TEXT)
        # Every apt-get install (and apt install) says -y.
        found = 0
        for m in re.finditer(r'(?<!echo ")\b(apt|apt-get|apt_bko)((?:[ \t]+-\S+)*)[ \t]+install\b', CODE):
            found += 1
            self.assertIn("-y", m.group(2).split(), m.group(0))
        self.assertEqual(found, 3)

    def test_installer_order(self):
        # The exec sequence's order in the code, then BackShot1's steps.
        order = ["in_root cryptsetup luksAddKey", "calamares-force-unsafe-io\"\n", "parrot-live-media.list\"\n",
                 "live systemd-machine-id-setup --root", "fstab_text \"$ESP_UUID\"", "locale_gen_rewrite \"$T/etc/locale.gen\"",
                 "in_root useradd", "set_autologin", "hwclock --systohc", "in_root apt -y install grub-efi-amd64",
                 "grub_default_rewrite \"$GRUB_DEFAULTS\"", "in_root grub-install", "in_root grub-mkconfig",
                 "initramfscfg/encrypt_hook\"", "update-initramfs -k all -c -t", "rm \"$T/etc/dpkg/dpkg.cfg.d/calamares-force-unsafe-io\"",
                 "mv \"$T/etc/apt/sources.list.installer\" \"$T/etc/apt/sources.list\"", "systemctl disable ssh",
                 "echo parrot >", "apt -y purge", "apt -y autopurge", "umount \"$T/run/live/medium\"",
                 "echo \"$HOST\" >\"$T/etc/hostname\"\nfinal_hosts_text \"$HOST\"", "apt_bko -y install $SSH_PKGS",
                 "systemctl enable ssh.service"]
        code = TEXT.index("# --- Arguments")
        pos = [TEXT.index(o, code) for o in order]
        self.assertEqual(pos, sorted(pos), [o for o, p in zip(order, pos) if p != sorted(pos)[pos.index(p)]])

    def test_passphrase_only_on_stdin(self):
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: nothing of BackShot1's unlock (the
        # keyscript is the installer's own /bin/cat).
        for word in ("unlock-key", "rd.luks.key", "cryptomount -k", "backshot1/unlock"):
            self.assertNotIn(word, CODE)
        self.assertEqual(re.findall(r"keyscript=\S+", CODE), ["keyscript=/bin/cat"])

    def test_os_prober_off_while_building_and_gone_after(self):
        self.assertIn("echo 'GRUB_DISABLE_OS_PROBER=true' >\"$no_prober\"", TEXT)
        self.assertEqual(pinned("no_prober"), "$T/etc/default/grub.d/zz-bko-build-no-os-prober.cfg")
        # It sorts after the image's grub.d/grub.cfg, which turns os-prober on.
        self.assertLess("grub.cfg", "zz-bko-build-no-os-prober.cfg")
        on = TEXT.index("echo 'GRUB_DISABLE_OS_PROBER=true'")
        for later in ("in_root apt -y install grub-efi-amd64", "in_root /usr/sbin/update-grub", "in_root grub-mkconfig", "apt -y purge"):
            self.assertLess(on, TEXT.index(later))
        self.assertLess(TEXT.index("apt_bko -y install $SSH_PKGS"), TEXT.index('rm -f "$T/usr/sbin/policy-rc.d" "$no_prober"'))

    def test_openssh_from_parrot_through_private_apt_dirs(self):
        self.assertEqual(pinned("PARROT_URI"), "https://deb.parrotsec.io/parrot")
        self.assertEqual(quoted("PARROT_SUITES"), "echo echo-backports")
        self.assertEqual(pinned("PARROT_KEYRING"), "/usr/share/keyrings/parrot-archive-keyring.gpg")
        self.assertIn("""for s in $PARROT_SUITES; do
    printf 'deb [signed-by=%s] %s %s main\\n' "$PARROT_KEYRING" "$PARROT_URI" "$s"
done >"$T$A/sources.list.d/parrot.list"
""", TEXT)
        # The image's openssh-client is echo-backports' build, and
        # openssh-server and openssh-sftp-server want exactly their own
        # client version: all three from echo-backports, named so (the
        # image's parrot-pinning keeps echo's, older, the candidate).
        self.assertEqual(quoted("SSH_PKGS").split(),
                         ["openssh-server/echo-backports", "openssh-sftp-server/echo-backports",
                          "openssh-client/echo-backports"])
        self.assertIn("apt_bko -y install $SSH_PKGS >>", TEXT)
        self.assertNotIn("-t echo-backports", CODE)
        self.assertIn("aren't one version", TEXT)
        self.assertLess(TEXT.index("apt_bko -y install $SSH_PKGS"), TEXT.index("aren't one version"))
        start = TEXT.index("apt_bko() {")
        fn = TEXT[start:TEXT.index('"$@"; }', start)]
        for o in ("Dir::State::Lists=$A/lists", "Dir::Cache=$A/cache", "Dir::Etc::SourceList=/dev/null",
                  "Dir::Etc::SourceParts=$A/sources.list.d"):
            self.assertIn(o, fn)
        self.assertEqual(pinned("A"), "/run/bko-apt")
        self.assertIn('mount --bind "$W/resolv.conf" "$T/etc/resolv.conf"', TEXT)
        self.assertLess(TEXT.index('mount --bind "$W/resolv.conf"'), TEXT.index("apt_bko update"))
        self.assertLess(TEXT.index("apt_bko -y install"), TEXT.index('umount "$T/etc/resolv.conf"'))


class Layout(Base):
    @staticmethod
    def want(lss, total):
        mib = 1048576 // lss
        last = total - 67
        s2 = (2 + 300) * mib
        return ["label: gpt",
                f'start={2 * mib}, size={300 * mib}, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
                f"start={s2}, size={last - s2 + 1}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"]

    def test_sfdisk_512(self):
        # The rehearsal's 40 GiB disk, and the A100's 512 GB one.
        for total in (83886080, 1000215216, 1000215215):
            got = self.out(f"layout_sfdisk 512 {total}").splitlines()
            self.assertEqual(got, self.want(512, total))
            start, size = map(int, re.search(r"start=(\d+), size=(\d+)", got[2]).groups())
            self.assertEqual(start + size - 1, total - 67, "the root ends at doAutopartition's last usable sector")
            self.assertLessEqual(start + size - 1, total - 34, "inside GPT's last usable sector")
        self.assertEqual(self.out("layout_sfdisk 512 83886080").splitlines()[1:], [
            'start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            "start=618496, size=83267518, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])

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
        self.assertEqual(self.out(f"fstab_line /dev/mapper/{MAP} / btrfs subvol=/@,defaults 0"),
                         fstab_py(f"/dev/mapper/{MAP}", "/", "btrfs", "subvol=/@,defaults", 0) + "\n")
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} /crypto_keyfile.bin luks,discard,keyscript=/bin/cat"),
                         crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", "luks,discard,keyscript=/bin/cat") + "\n")

    def fstab(self, ssd):
        # The fstab module: the ESP (disk order), the btrfs root as one line
        # per btrfsSubvolumes entry, "subvol=" put before the options; check 0
        # for btrfs; /tmp last on an SSD.
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "btrfs", "subvol={},".format("/@") + "defaults", 0),
                 fstab_py(f"/dev/mapper/{MAP}", "/home", "btrfs", "subvol={},".format("/@home") + "defaults", 0)]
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
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin",
                                                              "luks,discard,keyscript=/bin/cat") + "\n")

    def test_rehearsal_crypttab_pattern(self):
        r = subprocess.run([BASH, "-c", function("want_crypttab", QTEXT) + f"want_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        line = crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", "luks,discard,keyscript=/bin/cat")
        self.assertRegex(line, r.stdout.strip())
        self.assertNotRegex(line.replace("/crypto_keyfile.bin", "none"), r.stdout.strip())


# grub2-common's /usr/share/grub/default/grub (2.14-2parrot3), which
# grub-efi-amd64's postinst makes /etc/default/grub of.
GRUB_TEMPLATE = """# If you change this file or any /etc/default/grub.d/*.cfg file,
# run 'update-grub' afterwards to update /boot/grub/grub.cfg.
# For full documentation of the options in these files, see:
#   info -f grub -n 'Simple configuration'

GRUB_DEFAULT=0
GRUB_TIMEOUT=5
GRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`
GRUB_CMDLINE_LINUX_DEFAULT="quiet"
GRUB_CMDLINE_LINUX=""

# If your computer has multiple operating systems installed, then you
# probably want to run os-prober. However, if your computer is a host
# for guest OSes installed via LVM or raw disk devices, running
# os-prober can cause damage to those guest OSes as it mounts
# filesystems to look for things.
GRUB_DISABLE_OS_PROBER=true

# Uncomment to enable BadRAM filtering, modify to suit your needs
#GRUB_BADRAM="0x01234567,0xfefefefe,0x89abcdef,0xefefefef"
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

    def test_cmdline_initramfs_tools_plymouth(self):
        f = self.tmpfile(GRUB_TEMPLATE)
        out = self.out(f"grub_cmdline {UUID} {MAP} yes no $(grub_default_params {f})")
        self.assertEqual(out, f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash\n")

    def test_cmdline_keeps_other_parameters(self):
        out = self.out(f"grub_cmdline {UUID} {MAP} no no quiet splash root=/dev/sda1 noautomount resume=/x")
        self.assertEqual(out, f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} noautomount\n")

    def test_rewrite_template(self):
        f = self.tmpfile(GRUB_TEMPLATE)
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash"
        got = self.out(f"grub_default_rewrite {f} '{cmd}' Parrot yes")
        want = self.rewrite_py(GRUB_TEMPLATE, {"GRUB_CMDLINE_LINUX_DEFAULT": f"'{cmd}'",
                                               "GRUB_DISTRIBUTOR": "'Parrot'", "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        self.assertIn("GRUB_DISTRIBUTOR='Parrot'\n", got)
        self.assertTrue(got.endswith("GRUB_ENABLE_CRYPTODISK=y\n"))
        self.assertNotIn("GRUB_SAVEDEFAULT", got)
        self.assertIn("GRUB_DISABLE_OS_PROBER=true\n", got)

    def test_rewrite_savedefault_on_btrfs(self):
        # An active GRUB_SAVEDEFAULT line (btrfs root): false, in its place.
        text = "#GRUB_DISTRIBUTOR=x\n  GRUB_SAVEDEFAULT=true\nGRUB_DEFAULT=saved\n"
        f = self.tmpfile(text)
        got = self.out(f"grub_default_rewrite {f} quiet Parrot yes")
        want = self.rewrite_py(text, {"GRUB_SAVEDEFAULT": "false", "GRUB_CMDLINE_LINUX_DEFAULT": "'quiet'",
                                      "GRUB_DISTRIBUTOR": "'Parrot'", "GRUB_ENABLE_CRYPTODISK": "y"})
        self.assertEqual(got, want)
        self.assertTrue(got.startswith("GRUB_DISTRIBUTOR='Parrot'\nGRUB_SAVEDEFAULT=false\n"))
        # A commented-out one alone isn't set.
        f = self.tmpfile("#GRUB_SAVEDEFAULT=true\n")
        self.assertEqual(self.out(f"grub_default_rewrite {f} quiet Parrot yes"),
                         "#GRUB_SAVEDEFAULT=true\nGRUB_CMDLINE_LINUX_DEFAULT='quiet'\nGRUB_DISTRIBUTOR='Parrot'\nGRUB_ENABLE_CRYPTODISK=y\n")

    def test_rewrite_without_cryptodisk(self):
        f = self.tmpfile("#GRUB_ENABLE_CRYPTODISK=y\n")
        self.assertIn("#GRUB_ENABLE_CRYPTODISK=y\n", self.out(f"grub_default_rewrite {f} quiet Parrot no"))

    def test_cfg_boots_kernel_version_is_a_string(self):
        # Rehearsal run 1 (2026-12-12): Parrot 7.5's kernel has a + in its
        # name; as an ERE the literal line never matched.
        kver = "7.2.11+parrot7.1-amd64"
        args = f"root=/dev/mapper/{MAP} ro quiet"

        def boots(text, k=kver):
            return self.sh(f"grub_cfg_boots {self.tmpfile(text)} '{k}'")[0] == 0

        self.assertTrue(boots(f"menuentry 'Parrot' {{\n\tlinux\t/boot/vmlinuz-{kver} {args}\n}}\n"))
        self.assertTrue(boots(f"  linux /@/boot/vmlinuz-{kver} {args}\n"))
        self.assertTrue(boots(f"linux /boot/vmlinuz-{kver} \n"))
        # The + and the .s are themselves, not "one or more" and "any".
        self.assertFalse(boots(f"\tlinux /boot/vmlinuz-7.2.11parrot7.1-amd64 {args}\n"))
        self.assertFalse(boots(f"\tlinux /boot/vmlinuz-7.2.111parrot7.1-amd64 {args}\n"))
        self.assertFalse(boots(f"\tlinux /boot/vmlinuz-7x2.11+parrot7.1-amd64 {args}\n"))
        # The exact path, then white space; linux itself, first on its line.
        self.assertFalse(boots(f"\tlinux /boot/vmlinuz-{kver}\n"))
        self.assertFalse(boots(f"\tlinux /boot/vmlinuz-{kver}.old {args}\n"))
        self.assertFalse(boots(f"\tlinux /x/boot/vmlinuz-{kver} {args}\n"))
        self.assertFalse(boots(f"\tlinux16 /boot/vmlinuz-{kver} {args}\n"))
        self.assertFalse(boots(f"\t# linux /boot/vmlinuz-{kver} {args}\n"))
        self.assertFalse(boots(f"\tlinux /boot/vmlinuz-{kver} {args}\n", "7.2.11+parrot7.1"))


# Parrot's /etc/locale.gen (Debian's), shortened: no active line.
LOCALE_GEN = """# This file lists locales that you wish to have built. You can find a list
# of valid supported locales at /usr/share/i18n/SUPPORTED, and you can add
# user defined locales to /usr/local/share/i18n/SUPPORTED. If you change
# this file, you need to rerun locale-gen.
#

# en_US ISO-8859-1
# en_US.ISO-8859-15 ISO-8859-15
# en_US.UTF-8 UTF-8
# fr_FR.UTF-8 UTF-8
"""


class Locale(Base):
    def test_locale_gen(self):
        f = self.tmpfile(LOCALE_GEN)
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8"),
                         LOCALE_GEN + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n")

    def test_locale_conf(self):
        keys = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in keys))

    def test_keyboard_files(self):
        # vconsole.conf is a link to default/keyboard in the image: the
        # keyboard module adds KEYMAP= to it, then writes default/keyboard.
        f = self.tmpfile('XKBMODEL="pc105"\nXKBLAYOUT="us"\n')
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), 'XKBMODEL="pc105"\nXKBLAYOUT="us"\nKEYMAP=us\n')
        self.assertEqual(self.out("vconsole_rewrite /nonexistent/vconsole.conf us"), "KEYMAP=us\n")
        self.assertEqual(self.out("default_keyboard_text pc105 us ''"),
                         '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                         'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nBACKSPACE="guess"\n')
        self.assertIn('        Option "XkbLayout" "us"\n', self.out("x11_keyboard_text us ''"))
        self.assertIn("vconsole_rewrite", TEXT)
        self.assertLess(TEXT.index('cat "$W/vconsole.conf" >"$T/etc/vconsole.conf"'),
                        TEXT.index('default_keyboard_text pc105 "$KEYMAP" "" >"$T/etc/default/keyboard"'))

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text a100"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  a100\n")
        # calamares-sources-final's heredoc.
        self.assertEqual(self.out("final_hosts_text parrot"),
                         "# Host addresses\n127.0.0.1  localhost\n127.0.1.1  parrot\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# Others\n")

    def test_final_sources_has_no_repository(self):
        out = self.out("final_sources_text")
        self.assertTrue(out.startswith("# This file is empty, feel free to\n"))
        self.assertTrue(out.endswith("# or read https://www.parrotsec.org/docs/mirrors/mirrors-list/ for more info\n"))
        self.assertEqual([l for l in out.splitlines() if l and not l.startswith("#")], [])


# Parrot 7.5's settings.conf, shortened.
SETTINGS = """---
modules-search: [ local, /usr/lib/calamares/modules ]
sequence:
- show:
  - welcome
  - partition
- exec:
  - partition
  - mount
  - unpackfs
  - luksbootkeyfile
  - dpkg-unsafe-io
  - sources-media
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
  - bootloader-config
  - grubcfg
  - bootloader
  - plymouthcfg
  - initramfscfg
  - initramfs
  - dpkg-unsafe-io-undo
  - sources-media-unmount
  - sources-final
  - umount
- show:
  - finished
branding: parrot
"""


class Image(Base):
    def test_exec_sequence(self):
        f = self.tmpfile(SETTINGS)
        self.assertEqual(self.out(f"exec_sequence {f}").strip(), quoted("EXEC_SEQUENCE"))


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
            self.assertNotIn(p.decode("latin-1"), out.replace("parrot-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: parrot-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/parrot", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("parrot-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-PARROT-INSTALL-OK", QTEXT)
        self.assertIn("BKO-PARROT-INSTALL-OK", TEXT)
        self.assertIn("WEAR_TAG=parrot:rehearse", QTEXT)
        self.assertIn("cmp-run.sh --reserve 8 12", QTEXT)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Unmounting(unittest.TestCase):
    """The end: a mount that another mount namespace copied, and a LUKS
    mapping that is busy for a while (the A100, 2027-01-01: "Device or
    resource busy" for cryptsetup's 5 s, free less than a minute later)."""

    NAMES = ("copied_mounts", "unmount_elsewhere", "map_users", "close_map")

    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t = Path(os.path.realpath(t.name))
        (self.t / "bin").mkdir()
        (self.t / "w").mkdir()

    def script(self, body, proc="/proc", limit=120):
        return ("set -euo pipefail\n" + f"W={self.t}/w MAP=luks-bko-test PROC={proc} SYS_BLOCK={self.t}/sys "
                f"CLOSE_LIMIT={limit} CLOSE_PAUSE=0\n" + "".join(function(f) for f in self.NAMES) + body)

    def closing(self, fails, limit=120):
        """close_map with a cryptsetup that is busy FAILS times."""
        (self.t / "proc" / "self").mkdir(parents=True)
        b = self.t / "bin"
        exe(b / "udevadm", "#!/bin/sh\nexit 0\n")
        exe(b / "cryptsetup", f"#!/bin/sh\necho \"$*\" >>{self.t}/calls\n"
            f"[ $(wc -l <{self.t}/calls) -gt {fails} ] || {{ echo 'Device x is still in use.' >&2; exit 5; }}\n")
        r = subprocess.run([BASH, "-c", self.script("close_map || { echo FAILED; exit 0; }\necho CLOSED\n", self.t / "proc", limit)],
                           capture_output=True, text=True, timeout=60, env={"PATH": f"{b}:/usr/bin:/bin", "LC_ALL": "C"})
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout, (self.t / "calls").read_text().splitlines()

    def test_close_at_once(self):
        out, calls = self.closing(0)
        self.assertEqual(out, "CLOSED\n")
        self.assertEqual(calls, ["close luks-bko-test"])

    def test_close_when_it_is_free_again(self):
        out, calls = self.closing(3)
        self.assertEqual(len(calls), 4)
        self.assertEqual(out.count("can't be closed yet: Device x is still in use."), 1)
        self.assertEqual(out.count("no mount, swap, device or process is seen to use it"), 1)
        self.assertTrue(out.endswith("LUKS luks-bko-test closed\nCLOSED\n"), out)

    def test_close_gives_up_and_says_so(self):
        out, calls = self.closing(10 ** 6, limit=0)
        self.assertEqual(len(calls), 1)
        self.assertIn("is left open after 0 s: Device x is still in use.", out)
        self.assertTrue(out.endswith("FAILED\n"), out)

    def test_which_namespaces_have_a_copy(self):
        """copied_mounts on a made-up /proc: a mount at or below $W, each
        namespace once, never this one; a process that ends meanwhile is
        passed over."""
        proc, w = self.t / "proc", self.t / "w"
        (proc / "self/ns").mkdir(parents=True)
        (proc / "self/ns/mnt").symlink_to("mnt:[1]")
        for pid, ns, where in ((10, 1, w), (11, 2, "/"), (12, 3, w), (13, 3, w), (14, 4, f"{w}/in"), (15, 5, f"{w}2"),
                               (16, 6, f"/mnt{w}"), (17, None, w), (18, 7, None), (19, 8, f"{w}/in")):
            (proc / f"{pid}/ns").mkdir(parents=True)
            if ns:
                (proc / f"{pid}/ns/mnt").symlink_to(f"mnt:[{ns}]")
            if where:
                # $W as a mount's source or root is no mount at $W.
                (proc / f"{pid}/mountinfo").write_text(f"20 1 0:5 / / rw - ext4 /dev/vda1 rw\n"
                                                       f"21 20 0:6 {w} {where} rw - tmpfs {w} rw\n")
        (proc / "18/mountinfo").symlink_to("gone")      # listed, but not there when it's read
        r = subprocess.run([BASH, "-c", self.script("copied_mounts", proc)], capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "mnt:[3] 12\nmnt:[4] 14\nmnt:[8] 19\n", ""))

    def test_a_copy_in_another_namespace_goes(self):
        """Real namespaces, in a user namespace: umount -R here leaves the
        copy of a process that has its own; unmount_elsewhere takes it."""
        if not all(map(shutil.which, ("unshare", "nsenter"))) or subprocess.run(
                ["unshare", "-Urm", "true"], capture_output=True, timeout=30).returncode:
            self.skipTest("no unprivileged user namespaces here")
        body = """
mount -t tmpfs bko-test "$W"; mount --make-private "$W"
mkdir "$W/in"; mount -t tmpfs bko-in "$W/in"
unshare -m --propagation private sleep 300 & pid=$!
trap 'kill $pid' EXIT
for _ in $(seq 100); do [[ $(readlink /proc/$pid/ns/mnt) == "$(readlink /proc/self/ns/mnt)" || $(cat /proc/$pid/comm) != sleep ]] || break; sleep 0.1; done
umount -R "$W"
copies() { grep -c " $W[ /]" /proc/$1/mountinfo || true; }
echo "here $(copies self), there $(copies $pid), found $(copied_mounts | wc -l)"
unmount_elsewhere
echo "there $(copies $pid), found $(copied_mounts | wc -l)"
kill -0 $pid && echo "the process lives"
"""
        r = subprocess.run(["unshare", "-Urm", "--propagation", "private", BASH, "-c", self.script(body)],
                           capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.splitlines()
        self.assertEqual(lines[0], "here 0, there 2, found 1")
        self.assertRegex(lines[1], r"^unmounting \S+/w in mnt:\[\d+\] too \(process \d+, sleep\)$")
        self.assertEqual(lines[2:], ["there 0, found 0", "the process lives"])

    def test_every_close_of_the_new_mapping_waits(self):
        self.assertIn("close_map", function("cleanup"))
        end = CODE[CODE.index('step "unmounting"'):]
        self.assertLess(end.index("\nteardown\n"), end.index("\nclose_map || die "))
        self.assertLess(end.index("\nclose_map || die "), end.index("BKO-PARROT-INSTALL-OK"))
        self.assertEqual(CODE.count('cryptsetup close "$MAP"'), 1)    # close_map's
        self.assertIn("umount -R $W failed, so lazily", function("teardown"))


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
        files = re.search(r'^WRITE_FILES="([^"]*)"', TEXT, re.M | re.S).group(1).split()
        dirs = re.search(r'^WRITE_DIRS="([^"]*)"', TEXT, re.M | re.S).group(1).split()
        for f in ("root/.ssh/authorized_keys", "etc/ssh/sshd_config.d/10-backshot1.conf", "etc/fstab", "etc/crypttab",
                  "crypto_keyfile.bin", "etc/vconsole.conf", "etc/default/locale", "etc/lightdm/lightdm.conf",
                  "etc/resolv.conf", "usr/sbin/policy-rc.d", "etc/default/grub.d/zz-bko-build-no-os-prober.cfg"):
            self.assertIn(f, files)
        for d in ("etc", "etc/ssh", "etc/default", "root/.ssh", "etc/apt/sources.list.d"):
            self.assertIn(d, dirs)
        self.assertIn('realpath -m -- "$T/$f"', TEXT)
        checks = [m.start() for m in re.finditer(r"^check_writes$", TEXT, re.M)]
        self.assertEqual(len(checks), 3)
        self.assertLess(TEXT.index("apt -y autopurge"), checks[1])
        self.assertLess(checks[1], TEXT.index("apt_bko -y install"))
        # Last after openssh's maintainer scripts, before this shell's
        # writes into etc/ssh and root/.ssh.
        self.assertLess(TEXT.index("apt_bko -y install"), checks[2])
        for later in ('rm -rf "${T:?}$A"', 'install -d -m 700 "$T/root/.ssh"', 'install -m 600 "$KEYS/authorized_keys"',
                      '>"$T/etc/ssh/sshd_config.d/10-backshot1.conf"', 'rm -f "$T"/etc/ssh/ssh_host_*'):
            self.assertLess(checks[2], TEXT.index(later), later)

    def test_initrd_checked_twice(self):
        # After update-initramfs, and after the purge's trigger remade it.
        calls = [m.start() for m in re.finditer(r"^check_initrd$", TEXT, re.M)]
        self.assertEqual(len(calls), 2)
        self.assertLess(TEXT.index("update-initramfs -k all -c -t"), calls[0])
        self.assertLess(TEXT.index("apt -y autopurge"), calls[1])
        fn = function("check_initrd")
        for w in ("cryptroot/crypttab", "crypto_keyfile", "etc/crypttab", "bin/cat", "!= 600", "== 600"):
            if w.startswith(("!=", "==")):
                continue
            self.assertIn(w, fn)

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

    def test_three_boots_typed_at_grub_only(self):
        for want in ("vm rescue rescue", "vm parrot drive typed", "vm parrot-nodrive - typed",
                     "adopt parrot\n", "bs1-verify --unlock", "UNLOCK=attended", "no_leak /etc /root /var/log /boot",
                     "console-boot.py", "GRUB asked for the passphrase on the console, once"):
            self.assertIn(want, QTEXT)
        # Nothing typed after GRUB: the initramfs uses the key file.
        self.assertNotIn("type-luks-passphrase.py", QTEXT)
        self.assertNotIn("UNLOCK=drive", QTEXT)
        # Three boots; the parrot7 guest's first boot (PARROT_GUEST) takes
        # the second's place, the disk alone (class Guest).
        self.assertEqual(sorted(re.findall(r"^\s*vm (\S+ \S+(?: typed)?)$", QTEXT, re.M)),
                         ["parrot - typed", "parrot drive typed", "parrot-nodrive - typed", "rescue rescue"])
        self.assertTrue((TESTVM / "console-boot.py").is_file())

    def test_family_a_record(self):
        r = subprocess.run([BASH, "-c", function("want_family_a", QTEXT) + "want_family_a"],
                           capture_output=True, text=True, timeout=30)
        pat = r.stdout.strip()
        fields = re.search(r"^REC_FIELDS='(.*)'$", QTEXT, re.M).group(1)
        grub = ("GRUB asks for the passphrase of " + MAP + " before Linux: /boot is inside LUKS"
                " (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)")
        rec = f"family=A\ngenerator=initramfs-tools\nvolumes=''\nreason='{grub}'\n"
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(rec)
        self.addCleanup(os.unlink, f.name)
        out = subprocess.run([BASH, "-c", f'. "{f.name}" && {fields}'], capture_output=True, text=True).stdout.strip()
        self.assertRegex(out, pat)
        self.assertNotRegex(out.replace("family=A", "family=D"), pat)
        self.assertNotRegex(out.replace("initramfs-tools", "dracut"), pat)

    def test_vm_typed_wraps_qemu_in_console_boot(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\ncase $1 in -c) exit 0 ;; esac\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOPARTEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            for args, wrapped in (("parrot drive typed", True), ("rescue rescue", False), ("parrot-nodrive - typed", True)):
                log.unlink(missing_ok=True)
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=2977 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
                                    f"{function('die', QTEXT)}{head}{function('vm', QTEXT)}vm {args}\nwait\n"],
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
                self.assertIn("nvme,drive=internal,serial=BKOPARTEST", drives)


CPUPOWER_LINE = "cpupower-gui.service loaded failed failed Apply cpupower-gui config at boot"


class RehearsalChecks(unittest.TestCase):
    """The boot checks that run 2 (cinqcent) failed on a right install: sshd
    -T's keyword in any case, and cpupower-gui.service excused only without
    cpufreq."""

    def test_sshd_permitrootlogin_matched_in_any_case(self):
        m = re.search(r"grep -qixE '(permitrootlogin [^']*)' \"\$W/\$n-sshd.txt\"", QTEXT)
        self.assertTrue(m, "the sshd -T check isn't a case-blind whole-line grep")
        pat = m.group(1)
        with tempfile.TemporaryDirectory() as t:
            f = Path(t, "sshd.txt")
            for line, ok in (("permitrootlogin prohibit-password", True),
                             ("PermitRootLogin prohibit-password", True),
                             ("permitrootlogin without-password", True),
                             ("PermitRootLogin yes", False),
                             ("permitrootlogin no", False),
                             ("PermitRootLogin prohibit-password extra", False)):
                f.write_text(line + "\n")
                r = subprocess.run(["grep", "-qixE", pat, str(f)])
                self.assertEqual(r.returncode == 0, ok, line)

    def unexcused(self, failed, cpupower):
        with tempfile.TemporaryDirectory() as t:
            Path(t, "failed").write_text(failed)
            if cpupower is not None:
                Path(t, "cpupower").write_text(cpupower)
            r = subprocess.run([BASH, "-c", function("unexcused", QTEXT) + f'unexcused "{t}/failed" "{t}/cpupower"'],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout

    def test_cpupower_excused_only_without_cpufreq(self):
        journal = "Dec 12 cpupower-gui[512]: no cpufreq driver\n"
        self.assertEqual(self.unexcused(CPUPOWER_LINE + "\n", "cpufreq: none\n" + journal), "")
        # cpufreq there: a real failure.
        self.assertEqual(self.unexcused(CPUPOWER_LINE + "\n", "cpufreq: present\n" + journal), CPUPOWER_LINE + "\n")
        # The evidence missing or garbled: nothing excused.
        self.assertEqual(self.unexcused(CPUPOWER_LINE + "\n", None), CPUPOWER_LINE + "\n")
        self.assertEqual(self.unexcused(CPUPOWER_LINE + "\n", "ssh: connect to host 127.0.0.1: refused\ncpufreq: none\n"),
                         CPUPOWER_LINE + "\n")
        self.assertEqual(self.unexcused(CPUPOWER_LINE + "\n", ""), CPUPOWER_LINE + "\n")

    def test_cpupower_excuse_is_that_unit_only(self):
        other = "lightdm.service loaded failed failed Light Display Manager"
        look = "cpupower-gui-helper.service loaded failed failed Not the unit"
        for failed, left in ((CPUPOWER_LINE + "\n" + other + "\n", other + "\n"),
                             (other + "\n", other + "\n"),
                             (look + "\n", look + "\n"),
                             ("", "")):
            self.assertEqual(self.unexcused(failed, "cpufreq: none\n"), left, failed)

    def booted(self, state, failed, cpupower):
        """booted's output with `on` answering from the given texts."""
        with tempfile.TemporaryDirectory() as t:
            for name, text in (("state", state), ("failed", failed), ("cpupower", cpupower)):
                Path(t, name).write_text(text)
            on = (f"on() {{ case $2 in *is-system-running*) cat {t}/state ;; *cpufreq*) cat {t}/cpupower ;;\n"
                  f"  *--failed*) cat {t}/failed ;; *) return 1 ;; esac; }}\n")
            r = subprocess.run([BASH, "-c", f"W={t} uuid={UUID} fails=()\n{function('check', QTEXT)}{on}"
                                f"{function('unexcused', QTEXT)}{function('booted', QTEXT)}booted parrot\n"
                                f"[ -s {t}/parrot-cpupower.txt ] && echo CPUPOWER-SAVED\n"],
                               capture_output=True, text=True, timeout=30)
            return r.stdout

    def test_booted_notes_the_excuse_and_counts_the_rest(self):
        out = self.booted("degraded\n", CPUPOWER_LINE + "\n", "cpufreq: none\n")
        self.assertIn("  ok    the boot finished: degraded", out)
        self.assertIn("  note  cpupower-gui.service failed: no cpufreq in QEMU (stock unit, excused; parrot-cpupower.txt)", out)
        self.assertRegex(out, r"(?m)^  ok    no unit failed: *$")
        self.assertIn("CPUPOWER-SAVED", out)
        out = self.booted("degraded\n", CPUPOWER_LINE + "\n", "cpufreq: present\n")
        self.assertNotIn("  note  cpupower-gui", out)
        self.assertIn("  FAIL  no unit failed: " + CPUPOWER_LINE, out)
        other = "lightdm.service loaded failed failed Light Display Manager"
        out = self.booted("degraded\n", CPUPOWER_LINE + "\n" + other + "\n", "cpufreq: none\n")
        self.assertIn("  note  cpupower-gui.service failed", out)
        self.assertIn("  FAIL  no unit failed: " + other, out)
        out = self.booted("running\n", "", "cpufreq: none\n")
        self.assertNotIn("  note  ", out)
        self.assertRegex(out, r"(?m)^  ok    no unit failed: *$")

    def test_cpupower_evidence_saved_before_the_check(self):
        body = function("booted", QTEXT)
        self.assertIn("journalctl -b -u cpupower-gui.service --no-pager | tail -n 30", body)
        self.assertIn("test -d /sys/devices/system/cpu/cpu0/cpufreq", body)
        self.assertLess(body.index('>"$W/$n-cpupower.txt"'), body.index('check "no unit failed'))


PARROT_TAB_OPTS = "luks,discard,keyscript=/bin/cat"


@unittest.skipUnless(bs1luks.BASH, "needs bash 4 or newer")
class Bs1LuksOnParrot(bs1luks.GrubFakes):
    """bs1-luks on a fake Parrot as its Calamares leaves it: Debian
    initramfs-tools under systemd, the btrfs root's LUKS1 volume in crypttab
    with /crypto_keyfile.bin and keyscript=/bin/cat (the key file in the
    initramfs), /boot in @ on it and GRUB_ENABLE_CRYPTODISK=y.  GRUB's prompt
    makes it family A (attended), never family D: crypttab and the
    initramfs are left alone.  Without GRUB reading /boot from LUKS the
    volume opens with no one typing (own), still not D."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.uuid = bs1luks.ROOT_UUID
        self.grub_on(f"/dev/mapper/luks-{self.uuid}[/@]")
        # grubcfg's /etc/default/grub, and the image's grub.d/grub.cfg.
        (t / "etc/default/grub").write_text("GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=x splash'\n"
                                            "GRUB_DISTRIBUTOR='Parrot'\nGRUB_ENABLE_CRYPTODISK=y\n")
        (t / "etc/default/grub.d").mkdir()
        (t / "etc/default/grub.d/grub.cfg").write_text('GRUB_DISTRIBUTOR="Parrot OS 7"\nGRUB_ENABLE_CRYPTODISK=y\n')
        self.here = self.drive / "backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cret")
        for d in ("boot", "etc/initramfs-tools/hooks"):
            (t / d).mkdir(parents=True, exist_ok=True)
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/@/boot/vmlinuz-7.2.11+parrot7.1-amd64 root=UUID=r ro rootflags=subvol=@ "
                                        f"quiet splash noautomount quiet cryptdevice=UUID={self.uuid}:luks-{self.uuid} "
                                        f"root=/dev/mapper/luks-{self.uuid} splash\n")
        self.tab = (f"# <name>               <device>                         <password> <options>\n"
                    f"{crypttab_py('luks-' + self.uuid, 'UUID=' + self.uuid, '/crypto_keyfile.bin', PARROT_TAB_OPTS)}\n")
        (t / "crypttab").write_text(self.tab)
        self.findmnt()
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "lsinitramfs", "#!/bin/sh\necho crypto_keyfile.bin\necho cryptroot/crypttab\n")

    def adopt(self, rc=0):
        t = self.t
        lib = bs1luks.functions(BS1 / "bs1-common", "grub_luks_boot", "grub_luks_reason")
        script = textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_ITH_HOOK="{t}/etc/initramfs-tools/hooks/backshot1" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            {self.grub_vars()}
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=S1
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo initramfs-tools; }}
            lk_luks_volumes() {{ printf '%s\\n' "/dev/nvme0n1p2 {self.uuid} luks-{self.uuid}"; }}
            lk_early() {{ [[ $1 == luks-{self.uuid} ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; }}
            """) + lib + "\nluks_adopt\n"
        r = subprocess.run([BASH_4, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        self.assertNotIn("command not found", r.stderr)
        return r.stdout + r.stderr

    def rec(self):
        return (self.t / "etc/backshot1/luks-unlock").read_text()

    def why(self):
        return (f"GRUB asks for the passphrase of luks-{self.uuid} before Linux: /boot is inside LUKS "
                f"(GRUB_ENABLE_CRYPTODISK=y in {self.t}/etc/default/grub)")

    def untouched(self):
        self.assertEqual((self.t / "crypttab").read_text(), self.tab)
        self.assertFalse((self.t / "usr/local/lib/backshot1/unlock-key").exists())
        self.assertFalse((self.t / "etc/initramfs-tools/hooks/backshot1").exists())
        self.assertFalse((self.t / "remakes").exists())

    def test_grub_cryptodisk_is_attended_not_d(self):
        out = self.adopt()
        self.assertIn(f"luks: A: {self.why()}", out)
        self.assertNotIn("family D", out)
        self.assertIn("family=A\n", self.rec())
        self.assertIn("generator=initramfs-tools\n", self.rec())
        self.assertIn(f"reason='{self.why()}'", self.rec())
        self.untouched()
        # A second run: the same, nothing remade.
        self.adopt()
        self.assertIn("family=A\n", self.rec())
        self.untouched()

    def test_the_hint_from_grub_d_alone(self):
        # Before grubcfg (or with its line gone): the image's grub.d file
        # still turns cryptodisk on.
        (self.t / "etc/default/grub").write_text("GRUB_DEFAULT=0\n")
        out = self.adopt()
        self.assertIn(f"(GRUB_ENABLE_CRYPTODISK=y in {self.t}/etc/default/grub.d/grub.cfg)", out)
        self.assertIn("family=A\n", self.rec())
        self.untouched()

    def test_without_grub_reading_luks_it_is_own_not_d(self):
        # A separate unencrypted /boot: the key file opens the volume with no
        # one typing; the foreign keyscript keeps it out of family D.
        self.grub_on("/dev/nvme0n1p1")
        out = self.adopt()
        self.assertNotIn("family D", out)
        self.assertIn("luks: own: ", out)
        self.assertIn("family=own\n", self.rec())
        self.untouched()

    def test_unlock_mode_says_attended(self):
        self.adopt()
        lib = bs1luks.functions(BS1 / "bs1-common", "luks_rec", "unlock_how", "grub_luks_boot", "grub_luks_reason", "unlock_mode")
        script = (f'LUKS_REC="{self.t}/etc/backshot1/luks-unlock" UNLOCK_MARK="{self.t}/mark" {self.grub_vars()}\n{lib}\n'
                  f'luks_names() {{ printf "%s" "luks-{self.uuid}"; }}\nzfs_passphrase_roots() {{ :; }}\nunlock_mode nvme0n1')
        r = subprocess.run([BASH_4, "-c", script], capture_output=True, text=True, env=self.env())
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), [f"attended: {self.why()}", f"  luks-{self.uuid} typed"])


BASH_4 = bs1luks.BASH


class Guest(unittest.TestCase):
    """The parrot7 farm guest (HoltTest1's, unpublished): make-parrot.sh
    around the rehearsal's PARROT_GUEST mode, which a rehearsal never enters
    (its QEMU line, its checks and its boots stay as they were); the guest's
    own hardware (a virtio disk, OVMF without Secure Boot), its partitions
    (vda1, vda2), its stop before BackShot1's adopt and parrot-nodrive, the
    first boot's setup script (the serial console after the installer's GRUB
    words), rebuild-one.sh's recipe.  parrot-bootstrap.sh itself has no
    guest case."""

    MAKE = TESTVM / "make-parrot.sh"
    HEAD = re.compile(r"^SERIAL=BKOPARTEST.*?^fi\n# The target's partitions.*?\n.*?\n", re.M | re.S)

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="parrot-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.log = self.t / "qemu-argv"

    def bash(self, script, env=None):
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C",
                                   "HOME": str(self.t), **(env or {})})

    def qemu_argv(self, guest, what="rescue"):
        """vm()'s QEMU command line, the rehearsal's head run for real with GUEST.
        Port 0: vm() binds the port for a moment to see that it's free, and
        a fixed one may be another run's of this test."""
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{self.log}\n")
        (self.t / "setup.sh").write_text("true\n")
        env = {"PARROT_GUEST": guest, "PARROT_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        r = self.bash(f"""W={self.t} OVMF=/o PORT=0 INTERNAL=/i.qcow2 HERE={self.t}
{self.HEAD.search(QTEXT).group(0)}BIG=mybig512
{function('vm', QTEXT)}vm rescue {what}
wait
echo "$HOST $TDEV $SIZE $ESPP $ROOTP"
""", env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip(), self.log.read_text().splitlines()

    @staticmethod
    def opts(argv, flag):
        return [b for a, b in zip(argv, argv[1:]) if a == flag]

    def test_rehearsal_unchanged(self):
        names, argv = self.qemu_argv("")
        self.assertEqual(names, "partest nvme0n1 40G /dev/nvme0n1p1 /dev/nvme0n1p2")
        self.assertIn("nvme,drive=internal,serial=BKOPARTEST", self.opts(argv, "-device"))
        self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
        self.assertIn("driver=cfi.pflash01,property=secure,value=on", self.opts(argv, "-global"))
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", self.opts(argv, "-drive"))
        # The rehearsal's boots and BackShot1's adopt are still there.
        for s in ("vm parrot drive typed", "vm parrot-nodrive - typed", "adopt parrot\n"):
            self.assertIn(s, QTEXT)

    def test_guest_hardware(self):
        names, argv = self.qemu_argv("parrot7")
        self.assertEqual(names, "parrot7 vda 32G /dev/vda1 /dev/vda2")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOPARTEST", dev)
        self.assertNotIn("nvme,drive=internal,serial=BKOPARTEST", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", dev)
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", self.opts(argv, "-drive"))
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The first boot: the disk alone (no backup drive either).
        _, argv = self.qemu_argv("parrot7", "-")
        self.assertEqual([d for d in self.opts(argv, "-device") if d.startswith("usb-storage")], [])
        self.assertIn("        vm parrot - typed\n", QTEXT)

    def test_no_nvme_literal_left(self):
        # The checks name the target's partitions by ESPP and ROOTP.
        self.assertNotIn("/dev/nvme0n1p", QTEXT)
        self.assertNotIn("nvme0n1p1/start", QTEXT)

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"PARROT_GUEST=parrot7\n{self.HEAD.search(QTEXT).group(0)}")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("PARROT_GUEST needs PARROT_GUEST_SETUP", r.stderr)

    def test_guest_mode_stops_before_adopt_and_the_later_boots(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$PARROT_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm parrot-nodrive - typed"))
        # adopt runs only outside guest mode, in the same boot.
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== parrot: BackShot1's bs1-adopt, twice\"\n            adopt parrot\n", block)
        self.assertIn('check "the guest powered itself off (a clean disk to keep)" test "$off_clean" = 1', block)
        self.assertIn('qemu-img create -q -f qcow2 "$INTERNAL" "$SIZE"', QTEXT)

    def test_guest_ssd_from_the_bootstrap(self):
        """The /tmp checks follow what the bootstrap's fstab module said of
        the disk: a virtio disk may be no SSD, and then has no /tmp line."""
        line = re.search(r"^    ssd=\$\(sed .*\n", QTEXT, re.M).group(0)
        for said, want in (("fstab module: vda ssd=no\n", "no"), ("fstab module: nvme0n1 ssd=yes\n", "yes")):
            (self.t / "bootstrap.log").write_text("x\n" + said)
            r = self.bash(f"W={self.t} TDEV=vda\n{line}echo \"$ssd\"")
            self.assertEqual(r.stdout.strip(), want, r.stderr)
        self.assertIn("""tmp_line='! grep -qE "^\\S+ +/tmp " /etc/fstab'""", QTEXT)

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
        self.assertIn("rm -f /root/tester-password", s)
        self.assertIn("systemctl set-default multi-user.target", s)
        # Its GRUB part, on a copy of the bootstrap's /etc/default/grub, twice:
        # the farm's words once, after the installer's.
        cmd = f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP} splash"
        grub = self.t / "grub"
        grub.write_text(f"GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT='{cmd}'\nGRUB_DISTRIBUTOR='Parrot'\nGRUB_ENABLE_CRYPTODISK=y\n")
        cfg = self.t / "grub.cfg"
        # chpasswd reads its input, as the real one does: else the printf that
        # feeds it can die of SIGPIPE, and pipefail makes that the script's status.
        exe(self.bin / "chpasswd", "#!/bin/sh\nexec cat >/dev/null\n")
        for f in ("rm", "systemctl", "id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\ncat >/dev/null 2>&1 </dev/null; exit 0\n")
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
        self.assertIn("GRUB_ENABLE_CRYPTODISK=y", grub.read_text())
        self.assertIn("splash console=tty0 console=ttyS0,115200n8 plymouth.enable=0", cfg.read_text())
        self.assertNotIn("$6$salt", r.stdout + r.stderr)

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(self.MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        iso = self.t / "Parrot-home-7.5_amd64.iso"
        iso.write_text("")
        for args, why in ((["parrot", "/x", "/y", "/z/parrot"], "NAME is parrot7"),
                          (["parrot7", str(iso), "/y", "/z/vms/other"], "WORK_DIR's name should be parrot7"),
                          (["parrot7", "/nonexistent.iso", "/y", "/z/parrot7"], "no such ISO"),
                          (["parrot7", str(self.MAKE), "/y", "/z/parrot7"], "the ISO should be Parrot-home-7.5_amd64.iso"),
                          (["parrot7", str(iso), "/nonexistent.img", "/z/parrot7"], "no such rescue image"),
                          (["parrot7"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOPARTEST --memory 4096"', text)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOPARTEST ")
        for f in ("console-passphrase", "uefi-vars.fd", "root-password", "id_ed25519", "vm-run-options",
                  "qemu-img snapshot -c fresh-install", "console-boot.py", "please unlock disk", "enter passphrase for",
                  "PARROT_GUEST=$name PARROT_GUEST_SETUP=$work/setup.sh", "cpupower-gui.service"):
            self.assertIn(f, text)
        # console-boot.py types at GRUB's prompt, and would see the initramfs's.
        boot = (TESTVM / "console-boot.py").read_text().lower()
        self.assertIn("enter passphrase", boot)

    def test_rebuild_one(self):
        one = TESTVM / "rebuild-one.sh"
        r = subprocess.run([BASH, str(one), "--inputs", "parrot7"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout.split("\n")[:-1]), (0, ["own parrot7", "uses parrot7-rescue"]), r.stderr)
        text = one.read_text()
        self.assertRegex(text, r"\nparrot7\) +cmd=\(asm \$T/make-parrot\.sh parrot7 \"\$SRC/Parrot-home-7\.5_amd64\.iso\" "
                               r"\$IN/parrot7-rescue/rescue-test\.img \"\$W\"\) ;;\n")
        self.assertRegex(text, r"\ncase \$G in [^\n]*\|parrot7[|)][^\n]*\n")

    def test_not_registered_in_test2(self):
        """The user's choice (2026-12-12): HoltTest1's guest, unpublished and
        not in Test2's guests."""
        for f in (TESTVM / "test2" / "guest" / "spec.json", TESTVM / "test2" / "classes.json"):
            if f.exists():
                self.assertNotIn('"parrot7"', f.read_text())


if __name__ == "__main__":
    unittest.main()
