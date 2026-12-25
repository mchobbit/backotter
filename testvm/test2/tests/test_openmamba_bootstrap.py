"""openmamba-bootstrap.sh (testvm/realworld: openmamba 2026.11, the live CD
snapshot of 2026-12-10, KDE Plasma, on a BackShot1 testbed from the rescue
stick, laid out as its Calamares 3.4.3 does "Erase disk" with "Encrypt
system": LUKS1, btrfs with the mount module's subvolumes and a swap file,
/boot inside, GRUB cryptodisk) and its QEMU rehearsal: the arguments, and
the installer's rules as the script's own functions run them from its
text: the partition table, mount.conf's options, subvolumes and
extraMounts, /etc/fstab and /etc/crypttab (none) to the byte as the fstab
module's Python formats them, dracutlukscfg's file, GRUB's command line
and the grubcfg module's rewrite of the image's /etc/default/grub
(GRUB_SAVEDEFAULT=false, GRUB_ENABLE_CRYPTODISK=y), localecfg's files, the
keyboard module's files, the users module's /etc/hosts, settings.conf's
exec sequence, users.conf's groups, packages.conf's remove,
openmamba-postinstall's snapper files, BackShot1's ufw rule, the NVRAM's
stale entries, the displaymanager module's sddm.conf rewrite (by Python's
configparser, as the module does), the passphrase file's shape.  The
image's files used here are its own (their sha256 the script's pins).  The
rehearsal: what it stages, its three boots, the typed initramfs prompt,
family A (attended) as bs1-luks writes it for this install (run on a fake
root, with bash 4 or later).  The disk's drivers, from a fake sysfs (NVMe
and virtio-blk), against the image's kernel and the initramfs.  GUEST_OUT:
HoltTest1's openmamba guest folder from a virtio install, as ht1.sh reads
one.  No root, no disk: the script stops at its root check."""

import configparser
import ctypes
import ctypes.util
import hashlib
import io
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("openmamba-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "openmamba-bootstrap.sh"
QEMU = TESTVM / "realworld" / "openmamba-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
KVER = "6.18.67-1mamba-x86_64"
CMDLINE = f"quiet rd.luks.uuid={UUID} splash"

# The image's files, as read from the ISO's squashfs (their sha256 pinned
# in the script's IMAGE_SUMS, checked below).
GRUB_IMAGE = ('GRUB_DISTRIBUTOR="openmamba"\nGRUB_CMDLINE_LINUX=""\nGRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\n'
              '#GRUB_DISABLE_LINUX_UUID=true\nGRUB_DISABLE_LINUX_RECOVERY=true\nGRUB_DEFAULT=saved\nGRUB_SAVEDEFAULT=true\n'
              '#GRUB_TIMEOUT=5\n#GRUB_TERMINAL=\n#GRUB_SERIAL_COMMAND=\nGRUB_GFXPAYLOAD_LINUX=keep\nGRUB_DISABLE_RECOVERY=true\n'
              'GRUB_DISABLE_OS_PROBER=false\nGRUB_DISABLE_BOOTNEXT=true\n'
              'GRUB_THEME="/usr/share/grub/themes/breeze/theme.txt"\nGRUB_THEME="/usr/share/grub/themes/breeze/theme.txt"\n')
SDDM_IMAGE = "[Autologin]\nUser=liveuser\nSession=plasma\n"
UFW4_IMAGE = ('*filter\n:ufw-user-input - [0:0]\n:ufw-user-output - [0:0]\n:ufw-user-forward - [0:0]\n'
              ':ufw-user-limit - [0:0]\n:ufw-user-limit-accept - [0:0]\n### RULES ###\n'
              '-A ufw-user-limit -m limit --limit 3/minute -j LOG --log-prefix "[UFW LIMIT BLOCK] "\n'
              '-A ufw-user-limit -j REJECT\n-A ufw-user-limit-accept -j ACCEPT\nCOMMIT\n')
UFW6_IMAGE = '*filter\n:ufw6-user-input - [0:0]\n:ufw6-user-output - [0:0]\n:ufw6-user-forward - [0:0]\n### RULES ###\nCOMMIT\n'
VCONSOLE_IMAGE = "KEYMAP=us\nXKBLAYOUT=us\nFONT=LatGrkCyr-8x16\nFONT_MAP=latin2u\nFONT_UNIMAP=\nUNICODE=1\n"
SNAPPER_SYSCONFIG_IMAGE = ('## Path: System/Snapper\n\n## Type:        string\n## Default:     ""\n'
                           '# List of snapper configurations.\nSNAPPER_CONFIGS=""\n\n')

# The installer's settings as the ISO has them (comments dropped).
SETTINGS = textwrap.dedent("""\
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
      - luksbootkeyfile
      - luksopenswaphookcfg
      - dracutlukscfg
      - plymouthcfg
      - users
      - displaymanager
      - networkcfg
      - hwclock
      - services-systemd
      - dracut
      - packages
      - grubcfg
      - bootloader
      - openmamba-postinstall
      - umount
    - show:
      - finished
    branding: openmamba
    """)
MOUNT_CONF = textwrap.dedent("""\
    ---
    # The extra mounts.
    extraMounts:
        - device: proc
          fs: proc
          mountPoint: /proc
        - device: sys
          fs: sysfs
          mountPoint: /sys
        - device: /dev
          mountPoint: /dev
          options: [ bind ]
        - device: /run
          mountPoint: /run
          options: [ bind ]
        - device: /run/udev
          mountPoint: /run/udev
          options: [ bind ]
        - device: efivarfs
          fs: efivarfs
          mountPoint: /sys/firmware/efi/efivars
          efi: true
    btrfsSubvolumes:
        - mountPoint: /
          subvolume: /@
        - mountPoint: /home
          subvolume: /@home
        - mountPoint: /var/cache
          subvolume: /@cache
        - mountPoint: /var/log
          subvolume: /@log
        - mountPoint: /.snapshots
          subvolume: /@snapshots
    btrfsSwapSubvol: /@swap
    mountOptions:
        - filesystem: default
          options: [ defaults ]
        - filesystem: efi
          options: [ defaults, umask=0077 ]
        - filesystem: btrfs
          options: [ defaults, compress=zstd:1 ]
        - filesystem: btrfs_swap
          options: [ defaults, noatime ]
    """)
USERS_CONF = textwrap.dedent("""\
    defaultGroups:
        - name: users
          must_exist: true
          system: true
        - lp
        - video
        - filesharing
        - name: sysadmin
          must_exist: false
          system: true
        - lpadmin
        - audio
        - systemd-journal



    sudoersConfigureWithGroup: false
    """)
PACKAGES_CONF = textwrap.dedent("""\
    ---
    backend: dnf5
    skip_if_no_internet: false
    update_db: false
    update_system: false
    operations:
      - remove:
          - livecd-tools
          - live-user-environment
          - calamares
    """)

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


def pinned(name, text=TEXT):
    m = re.search(rf"^{name}=(\S+)$", text, re.M)
    assert m, f"no {name}= in the script"
    return m.group(1)


def quoted(name, text=TEXT):
    m = re.search(rf'^{name}="([^"]*)"$', text, re.M | re.S)
    assert m, f"no {name}=\"...\" in the script"
    return m.group(1)


def single_quoted(name, text=TEXT):
    m = re.search(rf"^{name}='(.*?)'\n", text, re.M | re.S)
    assert m, f"no {name}='...' in the script"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "ESP_NAME", "ROOT_NAME", "GPT_TAIL", "REQUIRED_GIB", "GUID_ESP",
                     "GUID_LINUX", "ESP_OPTS", "BTRFS_OPTS", "SWAP_OPTS", "SWAP_SUBVOL"))
CONSTANTS += f'SUBVOLS="{quoted("SUBVOLS")}"\n'
FUNCTIONS = ["die", "check_passphrase", "urandom_pool_size", "align_end_4k", "layout_sfdisk", "fstab_module_disk",
             "disk_ssd", "mount_options_of", "btrfs_subvolumes", "extra_mounts", "fstab_line", "crypttab_line",
             "fstab_text", "crypttab_text", "initrd_crypttab_text", "dracut_luks_text", "grub_cmdline", "grub_default_params",
             "grub_default_rewrite", "locale_gen_rewrite", "locale_conf_text", "vconsole_rewrite", "x11_keyboard_text",
             "default_keyboard_text", "hosts_text", "exec_sequence", "default_groups", "remove_list",
             "snapper_config_text", "snapper_sysconfig_text", "ufw_allow_ssh", "stale_entries",
             "builtin_module", "has_module", "alias_modules", "device_modules", "disk_modules", "disk_need", "initramfs_lacks_modules"]


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


def dracut_hostonly_crypttab(text, luks_devices):
    """dracut 113's 70crypt/module-setup.sh, host-only: each /etc/crypttab
    line (read -r _mapper _dev _luksfile _luksoptions) but comments and
    lines without a device; PARTUUID=, UUID=, ID= as /dev/disk/by-*/ paths;
    kept when an option is force or x-initrd.attach, or the device is one
    of the host's crypto_LUKS devices; written with single spaces.  No line
    kept: no file (None)."""
    out = []
    for line in text.splitlines():
        f = line.split(None, 3)
        if not f or f[0].startswith("#") or len(f) < 2:
            continue
        f += [""] * (4 - len(f))
        m, d, k, o = f[0], f[1], f[2], f[3].rstrip()
        for pre, path in (("PARTUUID=", "/dev/disk/by-partuuid/"), ("UUID=", "/dev/disk/by-uuid/"), ("ID=", "/dev/disk/by-id/")):
            if d.startswith(pre):
                d = path + d[len(pre):]
        if {"force", "x-initrd.attach"} & set(o.split(",")) or d in luks_devices:
            out.append(f"{m} {d} {k} {o}")
    return "\n".join(out) + "\n" if out else None


def align_py(lss, sector):
    """Calamares 3.4.3's alignEndSectorTo4K."""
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
GNU_CPIO = "#!/bin/sh\necho 'cpio (GNU cpio) 2.15'\n"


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
        iso = "/mnt/bs1-backup/backshot1/openmamba/" + pinned("ISO_NAME")
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "g3")
        self.accepted("BKOMAMBATEST", iso, "/mnt/bs1-backup/backshot1/keys", "mambatest")

    def test_bad_command_lines(self):
        iso, keys = "/x/o.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "g3", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "g3")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "g3")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "G3")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-g3")
        self.refused("absolute paths", "S7XMNF0Y787118", "o.iso", keys, "g3")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "g3")


class Pins(unittest.TestCase):
    def test_iso_and_kernel(self):
        self.assertEqual(pinned("ISO_SHA256"), "55cc6dc84812819c03700fdd5baf7b6a2e76c210c38b947cbd652405511fe556")
        self.assertEqual(pinned("ISO_NAME"), "openmamba-livecd-en-snapshot-20261210.x86_64.iso")
        self.assertEqual(pinned("OS_VERSION_ID"), "2026.11")
        self.assertEqual(pinned("KVER"), KVER)
        self.assertEqual(pinned("EFI_ID"), "openmamba")
        self.assertEqual(pinned("DISTRIBUTOR"), "openmamba")

    def test_layout_pins(self):
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("ESP_NAME"), pinned("ROOT_NAME"),
                          pinned("GPT_TAIL"), pinned("REQUIRED_GIB"), pinned("KEYFILE_BYTES"), pinned("SWAP_MIB")),
                         ("2", "300", "EFI", "root", "67", "10", "2048", "512"))
        self.assertEqual(pinned("BTRFS_OPTS"), "defaults,compress=zstd:1")
        self.assertEqual(pinned("SWAP_OPTS"), "defaults,noatime")
        self.assertEqual(pinned("ESP_OPTS"), "defaults,umask=0077")
        self.assertEqual(pinned("SWAP_SUBVOL"), "/@swap")

    def test_module_pins(self):
        sums = dict(line.split(":") for line in quoted("MODULE_SUMS").splitlines())
        self.assertEqual(set(sums), {"mount", "unpackfs", "fstab", "localecfg", "plymouthcfg", "displaymanager",
                                     "networkcfg", "hwclock", "services-systemd", "dracut", "packages", "grubcfg",
                                     "bootloader", "openmamba-postinstall"})
        for s in sums.values():
            self.assertRegex(s, r"^[0-9a-f]{64}$")
        self.assertEqual(sums["openmamba-postinstall"], "13c2c6dafa0d351210b5cc7e6223087c6416a89719eb9b756dcf28b9a39cf429")
        self.assertEqual(sums["fstab"], "d9f6e5f455c783f18d17ee07383807d41b5dc6a097b024d4c97ddc9c0ae51a17")

    def test_image_pins_are_these_files(self):
        sums = dict(line.split(":") for line in quoted("IMAGE_SUMS").splitlines())
        for path, text in (("etc/default/grub", GRUB_IMAGE), ("etc/sddm.conf", SDDM_IMAGE),
                           ("etc/ufw/user.rules", UFW4_IMAGE), ("etc/ufw/user6.rules", UFW6_IMAGE)):
            self.assertEqual(hashlib.sha256(text.encode()).hexdigest(), sums[path], path)
        for path in ("usr/bin/sb-setup", "usr/bin/update-grub", "etc/ssh/sshd_config", "etc/ufw/ufw.conf"):
            self.assertRegex(sums[path], r"^[0-9a-f]{64}$")

    def test_installer_lists(self):
        self.assertEqual(quoted("GROUPS_WANTED"), "users lp video filesharing sysadmin lpadmin audio systemd-journal")
        self.assertEqual(quoted("REMOVE"), "livecd-tools live-user-environment calamares")
        self.assertEqual(quoted("SUBVOLS"), "/:/@ /home:/@home /var/cache:/@cache /var/log:/@log /.snapshots:/@snapshots")
        self.assertEqual((pinned("TZONE"), pinned("LOCALE"), pinned("SESSION_LANG"), pinned("USERNAME"),
                          pinned("LIVE_USER"), pinned("SESSION")),
                         ("Europe/London", "en_US.UTF-8", "en_US.UTF-8", "tester", "liveuser", "plasma"))

    def test_kpmcore_and_module_commands(self):
        for want in ("live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- \"$ROOTP\" <\"$KEY\"",
                     'live mkfs.btrfs --force "/dev/mapper/$MAP"',
                     'live mkfs.fat -F32 -I -v "$ESP"',
                     'live btrfs subvolume create "$TL${e#*:}"',
                     'live chattr +C +m "$TL/swap/swapfile"',
                     'dd if=/dev/zero of="$T/swap/swapfile" bs=16384 count=$((SWAP_MIB * 64))',
                     'live mkswap "$TL/swap/swapfile"',
                     'in_root cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"',
                     'in_root useradd -m -U -s /bin/bash -c "$USERNAME" -K UMASK=077 "$USERNAME"',
                     'in_root dracut -f -H --kver "$KVER"',
                     "in_root dnf5 '--disablerepo=*' -C -y remove $REMOVE",
                     'in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi "--bootloader-id=$EFI_ID" --force',
                     'in_root grub-mkconfig -o /boot/grub/grub.cfg',
                     "module_call snapper --no-dbus -c root create -d 'after installation' -u important=yes",
                     "module_call update-grub",
                     "module_call sb-setup",
                     'module_call ln -s /usr/share/mambabase/mambabase-autostart.desktop "/home/$USERNAME/.config/autostart/mambabase.desktop"',
                     'module_call chown -R "$USERNAME:users" "/home/$USERNAME"',
                     "module_call chmod 0755 /",
                     "module_call chmod 0750 /.snapshots",
                     'live systemd-machine-id-setup --root="$TL"',
                     "in_root ln -sf /etc/machine-id /var/lib/dbus/machine-id"):
            self.assertIn(want, TEXT)

    def test_exec_order(self):
        steps = ["# --- partition:", 'mount -t btrfs -o "$BTRFS_OPTS"', "# --- unpackfs", "# --- machineid",
                 "# --- fstab", "# --- locale (the time zone)", "# --- luksbootkeyfile", "# --- users",
                 "# --- displaymanager", "# --- dracut", "# --- packages", "# --- grubcfg", "# --- bootloader",
                 "# --- openmamba-postinstall", "# --- BackShot1's SSH", 'step "checks"', 'step "unmounting"']
        at = [TEXT.index(s) for s in steps]
        self.assertEqual(at, sorted(at))
        # The swap file before fstab (create_swapfile first), the subvolumes
        # made on the whole btrfs then mounted one by one.
        self.assertLess(TEXT.index("live mkswap"), TEXT.index('fstab_text "$ESP_UUID"'))
        self.assertLess(TEXT.index("live btrfs subvolume create"), TEXT.index('umount "$T"\n'))
        # Snapshot 1 before BackShot1's additions.
        self.assertLess(TEXT.index("module_call snapper --no-dbus"), TEXT.index('install -m 600 "$KEYS/authorized_keys"'))

    def test_passphrase_only_on_stdin(self):
        for m in re.finditer(r'\$KEY\b', TEXT):
            line = TEXT[TEXT.rfind("\n", 0, m.start()) + 1:TEXT.find("\n", m.start())]
            self.assertTrue('<"$KEY"' in line or "KEY=$KEYS/disk-passphrase" in line or 'check_passphrase "$KEY"' in line
                            or '-f "$KEY"' in line, line)

    def test_no_backshot1_unlock(self):
        # The installer's install: bs1-adopt decides; nothing here unlocks.
        self.assertNotIn("bs1-unlock-key", TEXT)
        self.assertNotIn("90-backshot1.conf", TEXT)

    def test_settings_checks(self):
        for want in ("'^luksGeneration:[[:space:]]*luks1[[:space:]]*$'", "'^initialSwapChoice:[[:space:]]*file[[:space:]]*$'",
                     "'^defaultFileSystemType:[[:space:]]*\"btrfs\"'", "'^overwrite:[[:space:]]*false'",
                     "'^installEFIFallback:[[:space:]]*true'", "'^doReusePassword:[[:space:]]*true'",
                     "'^crypttabOptions:[[:space:]]*luks[[:space:]]*$'", "'^backend:[[:space:]]*dnf5'"):
            self.assertIn(want, TEXT)
        for conf in ("luksbootkeyfile.conf", "dracutlukscfg.conf", "localecfg.conf", "networkcfg.conf", "hwclock.conf",
                     "plymouthcfg.conf"):
            self.assertIn(conf, TEXT)
        self.assertIn("Secure Boot is on", TEXT)
        self.assertIn("libkpmcore.so.26.08.3", TEXT)
        self.assertIn("libcalamares.so.3.4.3", TEXT)

    def test_sshd_and_ufw_for_backshot1(self):
        self.assertIn("printf '# BackShot1\\nPermitRootLogin prohibit-password\\n'", TEXT)
        self.assertIn("the image's sshd_config has an Include", TEXT)
        # bs1-adopt leaves a sshd_config that has its BackShot1 mark alone.
        self.assertIn("BackShot1", function("allow_root_key_login", (BS1 / "bs1-adopt").read_text()))
        self.assertIn('ufw_allow_ssh "$T/etc/ufw/user.rules" 4', TEXT)
        self.assertIn('ufw_allow_ssh "$T/etc/ufw/user6.rules" 6', TEXT)
        self.assertNotRegex(TEXT, r"in_root ufw ")


# libkpmcore.so.26.08.3's UTF-16 strings around its LUKS classes, as
# strings -a -el prints them from the image's library (lines 112 to 136).
KPM_STRINGS_IMAGE = ["--list", "--noheadings", "--paths", "--json", "--output", "type,name", "open", "--tries",
                     "luksDump", "\\d+ (\\d+)", "dmsetup", "table", "--batch-mode", "luks1", "luksFormat",
                     "--use-random", "--sector-size", "4096", "--key-size", "--hash", "sha512", "luks2", "--pbkdf",
                     "keyring", "dm-crypt"]


class Kpmcore(Base):
    """The pre-erase check of libkpmcore's LUKS strings (rehearsal 1 stopped
    there: its window took luks2's --use-random for luks1's)."""

    def check(self, strings):
        block = TEXT[TEXT.index('kstr=$(live strings -a -el "/$kpm")'):]
        block = block[:block.index("read its luks (LUKS1) class again\"\n") + len("read its luks (LUKS1) class again\"\n")]
        f = self.tmpfile("".join(x + "\n" for x in strings))
        return self.sh(f'KPM_LUKS_STRINGS="{quoted("KPM_LUKS_STRINGS")}"\nkpm=x\nlive() {{ cat {f}; }}\n' + block)

    def test_pins(self):
        self.assertEqual(quoted("KPM_LUKS_STRINGS"),
                         "--batch-mode luks1 luksFormat --use-random --sector-size 4096 --key-size --hash sha512 luks2 --pbkdf")
        sums = dict(line.split(":") for line in quoted("IMAGE_SUMS").splitlines())
        self.assertEqual(sums["usr/lib64/libkpmcore.so.26.08.3"],
                         "d9b2ca85b6b5ad9fe531e2828e0bbaf77a5fb60658b7f99459d1b229800d7e8d")

    def test_image_strings_pass(self):
        rc, out, err = self.check(KPM_STRINGS_IMAGE)
        self.assertEqual(rc, 0, err)
        self.assertIn("kpmcore's LUKS strings: --batch-mode luks1 luksFormat --use-random", out)

    def test_any_change_stops(self):
        i = KPM_STRINGS_IMAGE.index
        for changed in (KPM_STRINGS_IMAGE[:i("luksFormat")] + ["--use-random"] + KPM_STRINGS_IMAGE[i("luksFormat"):],
                        [x for x in KPM_STRINGS_IMAGE if x != "--key-size"],
                        [x for x in KPM_STRINGS_IMAGE if x != "luks1"],
                        [x for x in KPM_STRINGS_IMAGE if x != "--pbkdf"],
                        [x for x in KPM_STRINGS_IMAGE if x != "--batch-mode"],
                        KPM_STRINGS_IMAGE[:i("luks2")] + ["--cipher"] + KPM_STRINGS_IMAGE[i("luks2"):],
                        [x.replace("sha512", "sha256") for x in KPM_STRINGS_IMAGE]):
            rc, _, err = self.check(changed)
            self.assertNotEqual(rc, 0, changed)
            self.assertIn("read its luks (LUKS1) class again", err)

    def test_luks1_commands_are_kpmcores(self):
        # FS::luks::create's argv (the passphrase on stdin; see the design
        # doc for --key-file=-), and nothing of luks2's.
        self.assertIn('live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$ROOTP" <"$KEY"',
                      TEXT)
        self.assertIn('live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"', TEXT)
        for flag in ("--use-random", "--sector-size", "--key-size", "--hash", "--pbkdf"):
            self.assertNotRegex(TEXT, rf"live cryptsetup [^\n]*{flag}")


class Layout(Base):
    def sfdisk(self, lss, n):
        return self.out(f"layout_sfdisk {lss} {n}\n").splitlines()

    def test_align_end_4k(self):
        for lss, s in ((512, 83886079 - 67), (512, 1000), (512, 1007), (4096, 1000)):
            self.assertEqual(self.out(f"align_end_4k {lss} {s}\n").strip(), str(align_py(lss, s)))

    def test_sfdisk_512(self):
        n = 40 * 1024 ** 3 // 512
        lines = self.sfdisk(512, n)
        last = align_py(512, n - 67)
        self.assertEqual(lines, ["label: gpt",
                                 f"start=4096, size=614400, type={pinned('GUID_ESP')}, name=\"EFI\"",
                                 f"start=618496, size={last - 618496 + 1}, type={pinned('GUID_LINUX')}, name=\"root\""])

    def test_sfdisk_4096(self):
        n = 40 * 1024 ** 3 // 4096
        lines = self.sfdisk(4096, n)
        self.assertEqual(lines[1], f"start=512, size=76800, type={pinned('GUID_ESP')}, name=\"EFI\"")
        self.assertEqual(lines[2], f"start=77312, size={n - 67 - 77312 + 1}, type={pinned('GUID_LINUX')}, name=\"root\"")

    def test_too_small(self):
        rc, out, err = self.sh(f"layout_sfdisk 512 {10 * 1024 ** 3 // 512 - 1}\n")
        self.assertEqual(rc, 1)
        self.assertIn("requiredStorage (10 GiB)", err)
        self.assertEqual(self.sh(f"layout_sfdisk 512 {10 * 1024 ** 3 // 512}\n")[0], 0)


class MountConf(Base):
    def test_options(self):
        f = self.tmpfile(MOUNT_CONF)
        for fs, want in (("default", "defaults"), ("efi", "defaults,umask=0077"), ("btrfs", "defaults,compress=zstd:1"),
                         ("btrfs_swap", "defaults,noatime"), ("ext4", None)):
            got = self.out(f"mount_options_of {f} {fs}\n").strip()
            self.assertEqual(got, f"options={want} ssd= hdd=" if want else "")

    def test_subvolumes(self):
        f = self.tmpfile(MOUNT_CONF)
        self.assertEqual(self.out(f"btrfs_subvolumes {f}\n").strip(), quoted("SUBVOLS"))
        f2 = self.tmpfile(MOUNT_CONF.replace("subvolume: /@cache", "subvolume: /@var_cache"))
        self.assertNotEqual(self.out(f"btrfs_subvolumes {f2}\n").strip(), quoted("SUBVOLS"))

    def test_extra_mounts(self):
        f = self.tmpfile(MOUNT_CONF)
        got = self.out(f"extra_mounts {f} | paste -sd ' ' -\n").strip()
        want = re.search(r'\[\[ \$xm == "([^"]*)" \]\]', TEXT).group(1)
        self.assertEqual(got, want)

    def test_fstab_module_disk_and_ssd(self):
        for part, disk in (("/dev/nvme0n1p2", "nvme0n1"), ("/dev/sda2", "sda"), ("/dev/mmcblk0p2", "mmcblk0")):
            self.assertEqual(self.out(f"fstab_module_disk {part}\n").strip(), disk)
        with tempfile.TemporaryDirectory() as t:
            Path(t, "nvme0n1/queue").mkdir(parents=True)
            Path(t, "nvme0n1/queue/rotational").write_text("0\n")
            Path(t, "sda/queue").mkdir(parents=True)
            Path(t, "sda/queue/rotational").write_text("1\n")
            self.assertEqual(self.out(f"disk_ssd {t} nvme0n1\n").strip(), "yes")
            self.assertEqual(self.out(f"disk_ssd {t} sda\n").strip(), "no")
            self.assertEqual(self.out(f"disk_ssd {t} vda\n").strip(), "no")


class Tabs(Base):
    def fstab_want(self, ssd):
        lines = [FSTAB_HEADER, fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults,umask=0077", 2)]
        for mp, sv in (("/", "/@"), ("/home", "/@home"), ("/var/cache", "/@cache"), ("/var/log", "/@log"),
                       ("/.snapshots", "/@snapshots")):
            lines.append(fstab_py("/dev/mapper/" + MAP, mp, "btrfs", f"subvol={sv},defaults,compress=zstd:1", 0))
        lines.append(fstab_py("/dev/mapper/" + MAP, "/swap", "btrfs", "subvol=/@swap,defaults,noatime", 0))
        lines.append(fstab_py("/swap/swapfile", "swap", "swap", "defaults", 0))
        if ssd:
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        return "\n".join(lines) + "\n"

    def test_fstab(self):
        for ssd in (True, False):
            got = self.out(f"fstab_text ABCD-1234 {MAP} {'yes' if ssd else 'no'}\n")
            self.assertEqual(got, self.fstab_want(ssd))

    def test_crypttab_none(self):
        got = self.out(f"crypttab_text {MAP} {UUID}\n")
        self.assertEqual(got, CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "none", "luks") + "\n")

    def test_dracut_luks_conf(self):
        got = self.out("dracut_luks_text\n")
        self.assertTrue(got.endswith('install_items+=" /etc/crypttab /crypto_keyfile.bin "\n'))
        self.assertIn("single sign on from GRUB", got)

    def test_rehearsal_crypttab_pattern(self):
        r = subprocess.run([BASH, "-c", function("want_crypttab", QTEXT) + f"want_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        pat = r.stdout.strip()
        self.assertRegex(crypttab_py(MAP, "UUID=" + UUID, "none", "luks"), pat)
        self.assertNotRegex(crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", "luks"), pat)

    def test_initramfs_crypttab_is_dracut_hostonly_rewrite(self):
        # Rehearsal 2: dracut -H's crypt module overwrites install_items'
        # verbatim copy (installed before the modules) with its filtered
        # rewrite: by-uuid, single spaces, the comments gone; still none.
        tab = self.out(f"crypttab_text {MAP} {UUID}\n")
        want = dracut_hostonly_crypttab(tab, {f"/dev/disk/by-uuid/{UUID}"})
        self.assertEqual(want, f"{MAP} /dev/disk/by-uuid/{UUID} none luks\n")
        self.assertEqual(self.out(f"initrd_crypttab_text {MAP} {UUID}\n"), want)
        # The root's device not matched (no by-uuid link): no line, no file.
        self.assertIsNone(dracut_hostonly_crypttab(tab, set()))

    def test_initramfs_crypttab_check_is_exact(self):
        self.assertIn('ict_want=$(initrd_crypttab_text "$MAP" "$LUKS_UUID")', TEXT)
        self.assertIn('[[ $ict == "$ict_want" ]] ||', TEXT)
        self.assertNotIn("as the fstab module wrote it (none)", TEXT)
        self.assertIn('echo "initramfs: $IMG has $ict_want: the initramfs asks for the passphrase', TEXT)

    def test_rehearsal_initramfs_crypttab(self):
        r = subprocess.run([BASH, "-c", function("want_initrd_crypttab", QTEXT) + f"want_initrd_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, self.out(f"initrd_crypttab_text {MAP} {UUID}\n"))
        self.assertIn('test "$(lsinitrd -f etc/crypttab "$i")" = "\'"$(want_initrd_crypttab "$uuid")"\'"', QTEXT)
        self.assertNotIn("+UUID=\\S+ +none", QTEXT)
        # The bootstrap's log line, as the rehearsal greps it.
        pat = re.search(r"grep -qE '(\^initramfs: [^']*)' \"\$W/bootstrap.log\"", QTEXT).group(1)
        line = f"initramfs: /boot/initramfs-{KVER}.img has " + self.out(f"initrd_crypttab_text {MAP} {UUID}\n").strip()
        self.assertRegex(line + ": the initramfs asks for the passphrase (600)", pat)
        self.assertNotRegex(f"initramfs: /boot/initramfs-{KVER}.img has {MAP} with none: the initramfs asks for the passphrase (600)", pat)


class Grub(Base):
    def test_params_image(self):
        f = self.tmpfile(GRUB_IMAGE)
        self.assertEqual(self.out(f"grub_default_params {f}\n").split(), ["quiet", "splash"])

    def test_cmdline(self):
        self.assertEqual(self.out(f"grub_cmdline {UUID} {MAP} yes yes quiet splash\n").strip(), CMDLINE)
        self.assertEqual(self.out(f"grub_cmdline {UUID} {MAP} no yes quiet splash rd.luks.uuid=x foo=1\n").strip(),
                         f"quiet rd.luks.uuid={UUID} foo=1")
        self.assertEqual(self.out(f"grub_cmdline {UUID} {MAP} no no\n").strip(),
                         f"quiet cryptdevice=UUID={UUID}:{MAP} root=/dev/mapper/{MAP}")

    def test_rewrite_image_file(self):
        f = self.tmpfile(GRUB_IMAGE)
        got = self.out(f'grub_default_rewrite {f} "{CMDLINE}" openmamba yes\n')
        want = (GRUB_IMAGE.replace('GRUB_DISTRIBUTOR="openmamba"', "GRUB_DISTRIBUTOR='openmamba'")
                .replace('GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"', f"GRUB_CMDLINE_LINUX_DEFAULT='{CMDLINE}'")
                .replace("GRUB_SAVEDEFAULT=true", "GRUB_SAVEDEFAULT=false") + "GRUB_ENABLE_CRYPTODISK=y\n")
        self.assertEqual(got, want)

    def test_no_savedefault_without_an_active_line(self):
        f = self.tmpfile(GRUB_IMAGE.replace("GRUB_SAVEDEFAULT=true\n", "#GRUB_SAVEDEFAULT=true\n"))
        got = self.out(f'grub_default_rewrite {f} "{CMDLINE}" openmamba yes\n')
        self.assertIn("#GRUB_SAVEDEFAULT=true\n", got)
        self.assertNotIn("GRUB_SAVEDEFAULT=false", got)

    def test_rehearsal_checks_this(self):
        self.assertIn("GRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid=$uuid splash'", QTEXT)
        self.assertIn("GRUB_SAVEDEFAULT=false", QTEXT)
        self.assertIn("GRUB_DISTRIBUTOR='openmamba'", QTEXT)


class OsProber(unittest.TestCase):
    def test_quiet_from_mkconfig_to_update_grub(self):
        bind = TEXT.index('mount --bind "$W/os-prober" "$T/usr/bin/os-prober"')
        self.assertLess(bind, TEXT.index("in_root grub-mkconfig -o /boot/grub/grub.cfg"))
        self.assertLess(TEXT.index("module_call update-grub"), TEXT.index('umount "$T/usr/bin/os-prober"'))
        self.assertIn("printf '#!/bin/sh\\nexit 0\\n' >\"$W/os-prober\"", TEXT)
        self.assertIn("os-prober ran", TEXT)


class Locale(Base):
    def test_locale_gen(self):
        lg = "# en_US ISO-8859-1\n#en_US.UTF-8 UTF-8\n#fr_FR.UTF-8 UTF-8\n"
        f = self.tmpfile(lg)
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8\n"),
                         lg + "\n###\n#\n# Locales enabled by Calamares\nen_US.UTF-8 UTF-8\n")
        # The image's: en_US.UTF-8 already on, nothing added.
        f = self.tmpfile("#de_DE.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n")
        self.assertEqual(self.out(f"locale_gen_rewrite {f} en_US.UTF-8\n"),
                         "#de_DE.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n\n###\n#\n# Locales enabled by Calamares\n")
        f = self.tmpfile("#de_DE.UTF-8 UTF-8\n")
        self.assertIn("# Missing: en_US.UTF-8\n", self.out(f"locale_gen_rewrite {f} en_US.UTF-8\n"))

    def test_locale_conf(self):
        got = self.out("locale_conf_text en_US.UTF-8\n").splitlines()
        self.assertEqual(len(got), 10)
        self.assertEqual(got[0], "LANG=en_US.UTF-8")
        self.assertEqual(sorted(got), got)

    def test_vconsole_image_unchanged(self):
        f = self.tmpfile(VCONSOLE_IMAGE)
        self.assertEqual(self.out(f"vconsole_rewrite {f} us\n"), VCONSOLE_IMAGE)
        self.assertEqual(self.out("vconsole_rewrite /nonexistent us\n"), "KEYMAP=us\n")

    def test_keyboard_files(self):
        x = self.out("x11_keyboard_text us\n")
        self.assertIn('        Option "XkbLayout" "us"\n', x)
        self.assertNotIn("XkbModel", x)
        self.assertNotIn("XkbOptions", x)
        d = self.out("default_keyboard_text pc105 us\n")
        self.assertEqual(d, '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                            'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nBACKSPACE="guess"\n')

    def test_hosts(self):
        got = self.out("hosts_text mambatest\n")
        self.assertTrue(got.startswith("# Standard host addresses\n127.0.0.1  localhost\n"))
        self.assertTrue(got.endswith("# This host address\n127.0.1.1  mambatest\n"))


class Image(Base):
    def test_exec_sequence(self):
        f = self.tmpfile(SETTINGS)
        self.assertEqual(self.out(f"exec_sequence {f}\n").strip(), quoted("EXEC_SEQUENCE"))

    def test_default_groups(self):
        f = self.tmpfile(USERS_CONF)
        self.assertEqual(self.out(f"default_groups {f}\n").strip(), quoted("GROUPS_WANTED"))

    def test_remove_list(self):
        f = self.tmpfile(PACKAGES_CONF)
        self.assertEqual(self.out(f"remove_list {f}\n").strip(), quoted("REMOVE"))
        f = self.tmpfile(PACKAGES_CONF + "  - try_remove:\n      - foo\n")
        self.assertEqual(self.out(f"remove_list {f}\n").strip(), quoted("REMOVE"))


class Snapper(Base):
    TEMPLATE = ('\n# subvolume to snapshot\nSUBVOLUME="/"\n\nNUMBER_LIMIT="50"\nNUMBER_LIMIT_IMPORTANT="10"\n'
                'TIMELINE_CREATE="yes"\n# NUMBER_LIMIT="1"\nTIMELINE_LIMIT_DAILY="10"\n')

    def test_config(self):
        f = self.tmpfile(self.TEMPLATE)
        self.assertEqual(self.out(f"snapper_config_text {f}\n"),
                         self.TEMPLATE.replace('NUMBER_LIMIT="50"', 'NUMBER_LIMIT="2-10"')
                         .replace('NUMBER_LIMIT_IMPORTANT="10"', 'NUMBER_LIMIT_IMPORTANT="4-10"')
                         .replace('TIMELINE_CREATE="yes"', 'TIMELINE_CREATE="no"'))

    def test_postinstall_regexes(self):
        # openmamba-postinstall's re.sub(r'^KEY=.*$', ..., flags=re.M).
        t = self.TEMPLATE
        for k, v in (("TIMELINE_CREATE", "no"), ("NUMBER_LIMIT", "2-10"), ("NUMBER_LIMIT_IMPORTANT", "4-10")):
            t = re.sub(rf"^{k}=.*$", f'{k}="{v}"', t, flags=re.M)
        f = self.tmpfile(self.TEMPLATE)
        self.assertEqual(self.out(f"snapper_config_text {f}\n"), t)

    def test_sysconfig(self):
        f = self.tmpfile(SNAPPER_SYSCONFIG_IMAGE)
        self.assertEqual(self.out(f"snapper_sysconfig_text {f}\n"),
                         SNAPPER_SYSCONFIG_IMAGE.replace('SNAPPER_CONFIGS=""', 'SNAPPER_CONFIGS="root"'))


class Ufw(Base):
    def test_ipv4(self):
        f = self.tmpfile(UFW4_IMAGE)
        self.assertEqual(self.out(f"ufw_allow_ssh {f} 4\n"), UFW4_IMAGE.replace(
            "### RULES ###\n", "### RULES ###\n\n### tuple ### allow tcp 22 0.0.0.0/0 any 0.0.0.0/0 in\n"
                               "-A ufw-user-input -p tcp --dport 22 -j ACCEPT\n"))

    def test_ipv6(self):
        f = self.tmpfile(UFW6_IMAGE)
        self.assertEqual(self.out(f"ufw_allow_ssh {f} 6\n"), UFW6_IMAGE.replace(
            "### RULES ###\n", "### RULES ###\n\n### tuple ### allow tcp 22 ::/0 any ::/0 in\n"
                               "-A ufw6-user-input -p tcp --dport 22 -j ACCEPT\n"))

    def test_no_rules_line(self):
        f = self.tmpfile("*filter\nCOMMIT\n")
        rc, out, err = self.sh(f"ufw_allow_ssh {f} 4 >/dev/null\n")
        self.assertEqual(rc, 1)
        self.assertIn('has no "### RULES ###" line', err)


class Nvram(Base):
    NV = textwrap.dedent("""\
        BootCurrent: 0001
        BootOrder: 0003,0001,0000
        Boot0000* UiApp\tFvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)
        Boot0001* UEFI QEMU USB\tPciRoot(0x0)/Pci(0x2,0x0)/USB(0,0)
        Boot0003* openmamba\tHD(1,GPT,11111111-2222-3333-4444-555555555555,0x1000,0x96000)/\\EFI\\openmamba\\grubx64.efi
        Boot0004* Other\tHD(1,GPT,AAAAAAAA-0000-0000-0000-000000000000,0x800,0x1000)/\\EFI\\other\\x.efi
        Boot0005* openmambaX\tHD(1,GPT,99999999-0000-0000-0000-000000000000,0x800,0x1000)/\\EFI\\x\\x.efi
        """)

    def test_stale_entries(self):
        got = self.out("stale_entries openmamba aaaaaaaa-0000-0000-0000-000000000000\n", stdin=self.NV)
        self.assertEqual(got, "0003\topenmamba\n0004\tOther\n")
        got = self.out("stale_entries openmamba\n", stdin=self.NV)
        self.assertEqual(got, "0003\topenmamba\n")

    def test_before_grub_install(self):
        self.assertLess(TEXT.index("live efibootmgr -q -b \"$n\" -B"), TEXT.index("in_root grub-install"))
        self.assertLess(TEXT.index("old_partuuids=$(lsblk"), TEXT.index("xargs wipefs -aq"))


class Sddm(unittest.TestCase):
    def run_py(self, text):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t, "sddm.conf")
            if text is not None:
                p.write_text(text)
            r = subprocess.run(["python3", "-I", "-c", single_quoted("SDDM_PY"), str(p), "tester", "plasma"],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            return p.read_text()

    def test_displaymanager_rewrite(self):
        self.assertEqual(self.run_py(SDDM_IMAGE), "[Autologin]\nUser=tester\nSession=plasma\n\n")
        # The module's: configparser with the case kept, no spaces.
        c = configparser.ConfigParser(strict=False)
        c.optionxform = str
        c.read_string(SDDM_IMAGE)
        c.set("Autologin", "User", "tester")
        c.set("Autologin", "Session", "plasma")
        buf = io.StringIO()
        c.write(buf, space_around_delimiters=False)
        self.assertEqual(self.run_py(SDDM_IMAGE), buf.getvalue())

    def test_no_file(self):
        self.assertEqual(self.run_py(None), "[Autologin]\nUser=tester\nSession=plasma\n\n")


def libcrypt1():
    try:
        lc = ctypes.CDLL("libcrypt.so.1")
        return hasattr(lc, "crypt_gensalt")
    except OSError:
        return False


class Hash(unittest.TestCase):
    @unittest.skipUnless(libcrypt1(), "no libcrypt.so.1 with crypt_gensalt here")
    def test_hash_py(self):
        r = subprocess.run(["python3", "-I", "-c", single_quoted("HASH_PY")], input="pw1234\n",
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        h = r.stdout.strip()
        self.assertRegex(h, r"^\$[0-9a-z]+\$")
        lc = ctypes.CDLL("libcrypt.so.1")
        lc.crypt.restype = ctypes.c_char_p
        lc.crypt.argtypes = [ctypes.c_char_p, ctypes.c_char_p]
        self.assertEqual(lc.crypt(b"pw1234", h.encode()).decode(), h)

    def test_hash_reads_stdin_only(self):
        py = single_quoted("HASH_PY")
        self.assertIn('ctypes.CDLL("libcrypt.so.1")', py)
        self.assertIn("sys.stdin.buffer.readline()", py)
        self.assertIn('printf \'%s\\n\' "$pw" | live python3 -I -c "$HASH_PY"', TEXT)


class Passphrase(Base):
    def check(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        return self.sh(f"check_passphrase {f.name}\n")

    def test_good(self):
        for p in (b"12345678", b"a" * 254, b"correct horse ~battery!"):
            self.assertEqual(self.check(p)[0], 0, p)

    def test_bad(self):
        for p, msg in ((b"1234567", "8 to 254"), (b"a" * 255, "8 to 254"), (b"password\n", "ends with a newline"),
                       (b"pass\nword1", "newline or CR"), (b"pass\x01word", "isn't printable ASCII"),
                       ("pässwörd".encode(), "isn't printable ASCII")):
            rc, out, err = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(msg, err, p)


class Entropy(Base):
    def test_pool_size(self):
        for text, want in (("256\n", 512), ("4096\n", 4096), ("", 512), ("x\n", 512), ("12", 512)):
            f = self.tmpfile(text)
            self.assertEqual(self.out(f"urandom_pool_size {f}\n").strip(), str(want), repr(text))
        self.assertEqual(self.out("urandom_pool_size /nonexistent\n").strip(), "512")


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_executable(self):
        for s in (SCRIPT, QEMU):
            self.assertTrue(os.access(s, os.X_OK), s)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: openmamba-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_marker(self):
        self.assertTrue(TEXT.rstrip().endswith("echo BKO-OPENMAMBA-INSTALL-OK"))
        self.assertIn("grep -qx BKO-OPENMAMBA-INSTALL-OK", QTEXT)


class Guards(unittest.TestCase):
    def test_holders_checked_before_the_wipe(self):
        code = TEXT[TEXT.index("# --- partition: erase"):]
        self.assertIn("also sits on $others: take it down by hand first", code)
        self.assertLess(code.index("also sits on $others"), code.index('cryptsetup close "$n"'))
        self.assertLess(code.index('cryptsetup close "$n"'), code.index("xargs wipefs -aq"))

    def test_disk_checks_fail_closed(self):
        first_write = TEXT.index("lsblk -lnpo NAME \"$DISK\" | sort -r | xargs wipefs -aq")
        for g in ("is a USB disk", 'on_disk "$src" "$p"', 'on_disk "$src" "the stick"', "something on $DISK is mounted",
                  "requiredStorage ($REQUIRED_GIB GiB)\"", "the installer isn't the one this script replays",
                  "Secure Boot is on: openmamba", "isn't the one this script was written for"):
            self.assertLess(TEXT.index(g), first_write, g)

    def test_on_disk(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            exe(b / "lsblk", "#!/bin/sh\nfor a; do d=$a; done\ncase $d in\n"
                "/dev/sdb1) printf '/dev/sdb1 part\\n/dev/sdb disk\\n' ;;\n"
                "/dev/md0) printf '/dev/md0 raid1\\n/dev/sda1 part\\n/dev/sda disk\\n/dev/sdb2 part\\n/dev/sdb disk\\n' ;;\n"
                "/dev/loop0) printf '/dev/loop0 loop\\n' ;;\n"
                "/dev/sda2) printf '/dev/sda2 part\\n/dev/sda disk\\n' ;;\nesac\n")
            exe(b / "losetup", "#!/bin/sh\necho '/srv/x.img  '\n")
            exe(b / "findmnt", "#!/bin/sh\necho '/dev/sda2[/srv]'\n")
            fn = function("on_disk").replace("[[ -b $s ]]", "[[ $s == /dev/* ]]")
            for src, disk, want in (("/dev/sdb1", "/dev/sda", 0), ("/dev/sdb1[/@]", "/dev/sdb", 1),
                                    ("/dev/md0", "/dev/sda", 1), ("/dev/md0", "/dev/nvme0n1", 0),
                                    ("/dev/loop0", "/dev/sda", 1), ("/dev/loop0", "/dev/sdb", 0),
                                    ("tmpfs", "/dev/sda", 0), ("", "/dev/sda", 1)):
                r = subprocess.run([BASH, "-c", "set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n"
                                    f"DISK={disk}\n{fn}on_disk '{src}' it; echo fine"],
                                   capture_output=True, text=True, timeout=30,
                                   env={"PATH": f"{b}:/usr/bin:/bin", "LC_ALL": "C"})
                self.assertEqual(r.returncode, want, (src, disk, r.stdout, r.stderr))

    def test_writes_resolve_inside_the_target(self):
        files = quoted("WRITE_FILES").split()
        dirs = quoted("WRITE_DIRS").split()
        written = set(re.findall(r'>"\$T/([^"$]+)"', TEXT))
        written |= set(re.findall(r'install -m 6\d\d (?:-o 0 -g 0 )?"\$KEYS/[^"]+" "\$T/([^"]+)"', TEXT))
        written |= set(re.findall(r'dd if=/dev/zero of="\$T/([^"]+)"', TEXT))
        self.assertTrue(written)
        for f in written:
            self.assertIn(f, files, f)
        for f in ("etc/sddm.conf",):
            self.assertNotIn(f, written, "written by the live python3, inside the chroot")
        for d in ("etc", "etc/ssh", "root/.ssh", "boot/efi", "var/lib/urandom", "swap", "etc/snapper/configs"):
            self.assertIn(d, dirs)
        checks = [m.start() for m in re.finditer(r"^check_writes$", TEXT, re.M)]
        self.assertEqual(len(checks), 2)
        self.assertLess(TEXT.index("module_call update-grub"), checks[1])
        self.assertLess(TEXT.index("in_root dnf5"), checks[1])
        self.assertLess(checks[1], TEXT.index('install -m 600 "$KEYS/authorized_keys"'))

    def test_teardown_and_unmount(self):
        cleanup = function("cleanup")
        self.assertLess(cleanup.index("teardown"), cleanup.index('cryptsetup close "$MAP"'))
        self.assertIn("still_mounted", cleanup)
        self.assertIn("kill -9", function("teardown"))
        tail = TEXT[TEXT.index('step "unmounting"'):]
        self.assertLess(tail.index('still_mounted "/dev/mapper/$MAP" "$ESP"'), tail.index('cryptsetup close "$MAP"'))
        self.assertLess(tail.index("trap - EXIT"), tail.index("echo BKO-OPENMAMBA-INSTALL-OK"))

    def test_rehearsal_passphrase_never_on_a_command_line(self):
        code = "\n".join(line for line in QTEXT.splitlines() if not line.lstrip().startswith("#"))
        self.assertNotIn('$(cat "$PASS")', code)
        self.assertNotRegex(code, r"\$\(<\s*\"?\$PASS")

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        self.assertEqual(port, "3027")
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))


GRUB_REASON = ("GRUB asks for the passphrase of " + MAP + " before Linux: /boot is inside LUKS"
               " (GRUB_ENABLE_CRYPTODISK=y in /etc/default/grub)")


class RehearsalBs1(unittest.TestCase):
    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        self.assertEqual(quoted("BS1_SCRIPTS", QTEXT).split(), m.group(1).split(","))
        self.assertIn('"$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"', QTEXT)

    def test_a_pass_deletes_the_bulk(self):
        tail = QTEXT[QTEXT.rindex('if ((${#fails[@]})); then echo "FAILED'):]
        self.assertIn('rm -f "$W/$BIG.raw" "$INTERNAL" "$W/stick.qcow2" "$W/stick.img"', tail)
        self.assertTrue(tail.rstrip().endswith("echo PASS"))

    def test_three_boots(self):
        for want in ("vm rescue rescue", "vm mamba drive typed", "vm mamba-nodrive - typed", "adopt mamba\n",
                     "typer mamba\n", "typer mamba-nodrive\n", "bs1-verify --unlock", "UNLOCK=attended",
                     "no_leak /etc /root /var/log /boot", "BIG=mybig512", 'mkfs.xfs -q -L "$BIG"'):
            self.assertIn(want, QTEXT)
        self.assertNotIn("UNLOCK=drive", QTEXT)
        # The rehearsal's three, and GUEST_OUT's mamba boot without the
        # drive (its rescue boot is the rehearsal's).
        self.assertEqual(len(re.findall(r"^\s*vm \S+", QTEXT, re.M)), 4)
        self.assertIn("        vm mamba - typed\n    else\n", QTEXT)
        self.assertTrue((TESTVM / "console-boot.py").is_file())
        self.assertTrue((TESTVM / "omarchy" / "type-luks-passphrase.py").is_file())

    # Rehearsal 3: the booted / is 555 (systemd's tmpfiles.d/root.conf,
    # z / 555, undoes openmamba-postinstall's chmod 0755 at every boot); the
    # bootstrap still checks the 755 at the install's end.
    def test_root_mode_at_boot_and_at_install(self):
        self.assertIn("""on root 'test "$(stat -c %a.%U.%G /)" = 555.root.root'""", QTEXT)
        self.assertIn('grep -qxE "z +/ +555 +- +- +-" /usr/lib/tmpfiles.d/root.conf', QTEXT)
        self.assertNotIn('stat -c %a /)" = 755', QTEXT)
        self.assertIn('[[ $(stat -c %a "$T") == 755 ]]', TEXT)

    def test_postinstall_checks_one_condition_each(self):
        lines = [ln for ln in QTEXT.splitlines() if re.match(r'\s*check "', ln)]
        for want in ("/ is 555 at boot", "systemd's tmpfiles.d/root.conf", "snapper's config root: 640",
                     "snapper's config root: SYNC_ACL", "/etc/sysconfig/snapper", "/.snapshots 750",
                     "/.snapshots' ACL", "snapper's snapshot 1"):
            self.assertEqual(sum(f'check "{want}' in ln for ln in lines), 1, want)
        self.assertNotIn("openmamba-postinstall: / 755", QTEXT)

    def acl_py(self, xattr):
        # ACL_PY with os.getxattr replaced: returns XATTR (or raises ENODATA if None).
        code = (f"import errno, os, sys\nsys.argv = ['x', '/.snapshots']\nx = {xattr!r}\n"
                "def g(p, n):\n    assert (p, n) == ('/.snapshots', 'system.posix_acl_access')\n"
                "    if x is None: raise OSError(errno.ENODATA, 'No data available')\n    return x\n"
                f"os.getxattr = g\nexec({single_quoted('ACL_PY', QTEXT)!r})\n")
        return subprocess.run(["python3", "-I", "-c", code], capture_output=True, text=True, timeout=30)

    def test_acl_py(self):
        import grp
        import struct
        g = grp.getgrall()[0]
        none = 0xFFFFFFFF
        entries = [(1, 7, none), (4, 5, none), (8, 5, g.gr_gid), (16, 5, none), (32, 0, none)]
        x = struct.pack("<I", 2) + b"".join(struct.pack("<HHI", *e) for e in entries)
        r = self.acl_py(x)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"user::rwx,group::r-x,group:{g.gr_name}:r-x,mask::r-x,other::---\n")
        r = self.acl_py(None)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stdout, "")
        self.assertIn('test "$(on root \'python3 -I - /.snapshots\' <<<"$ACL_PY")" = '
                      '"user::rwx,group::r-x,group:sysadmin:r-x,mask::r-x,other::---"', QTEXT)

    def test_snapper_list_pattern(self):
        # snapper 0.13.2's `--no-dbus -c root list` in rehearsal 3 (UTF-8),
        # and the same table in ASCII (a locale that isn't UTF-8).
        table = ("# │ Type   │ Pre # │ Date                            │ User │ Cleanup │ Description        │ Userdata\n"
                 "──┼────────┼───────┼─────────────────────────────────┼──────┼─────────┼────────────────────┼──────────────\n"
                 "0 │ single │       │                                 │ root │         │ current            │\n"
                 "1 │ single │       │ Tue 15 Dec 2026 08:11:20 AM GMT │ root │         │ after installation │ important=yes\n")
        cmd = re.search(r"snapper --no-dbus -c root list \| (grep -qE \"[^']*\")'", QTEXT).group(1)
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)

        def matches(text, loc="C.UTF-8"):
            f = d / "list.txt"
            f.write_text(text, encoding="utf-8")
            env = dict(os.environ, LC_ALL=loc)
            return subprocess.run([BASH, "-c", f"{cmd} <'{f}'"], env=env, timeout=30).returncode == 0

        self.assertTrue(matches(table))
        self.assertTrue(matches(table, "C"))
        self.assertTrue(matches(table.replace("│", "|").replace("┼", "+").replace("─", "-"), "C"))
        for bad in (table.replace("after installation", "after install     "),
                    table.replace("important=yes", "important=no "),
                    table.replace("│ root │         │ after", "│ root │ number  │ after"),
                    table.replace("1 │ single", "11 │ single"), table.splitlines(True)[2]):
            self.assertFalse(matches(bad), bad)

    def test_typer_waits_for_grubs_unlock(self):
        typer = function("typer", QTEXT)
        self.assertIn("Slot.{0,8}opened", typer)
        self.assertLess(typer.index("Slot.{0,8}opened"), typer.index("exec python3"))
        self.assertIn("type-luks-passphrase.py\" \"$W/monitor-$n.sock\" \"$PASS\"", typer)
        self.assertIn('-monitor "unix:$W/monitor-$1.sock,server,nowait"', QTEXT)
        self.assertIn("typer_stop", function("vm_kill", QTEXT))

    def test_nvram_pattern(self):
        nv = re.search(r"^NV_RE='([^']*)'", QTEXT, re.M).group(1)
        self.assertRegex(r"Boot0003* openmamba	HD(1,GPT,x,0x1000,0x96000)/\EFI\openmamba\grubx64.efi", nv)
        self.assertNotRegex(r"HD(1,GPT,x)/\EFI\boot\bootx64.efi", nv)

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
        out = self.record_fields(f"family=A\ngenerator=dracut\nvolumes=''\nown=''\nreason='{GRUB_REASON}'\n")
        self.assertRegex(out, pat)
        self.assertNotRegex(out.replace("family=A", "family=S"), pat)
        self.assertNotRegex(out.replace("own=", f"own={MAP}:{UUID}"), pat)
        self.assertNotRegex(out.replace(GRUB_REASON, GRUB_REASON + "; another"), pat)

    def test_bs1_reads_this_image(self):
        luks = (BS1 / "bs1-luks").read_text()
        self.assertIn('"/boot/initramfs-$k.img"', function("lk_current_image", luks))
        common = (BS1 / "bs1-common").read_text()
        self.assertIn("GRUB asks for the passphrase of", common)
        self.assertIn('GRUB_DIRS="/boot/grub /boot/grub2"', common)

    def test_vm_typed_wraps_qemu_in_console_boot(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\ncase $2 in *socket*) exit 0 ;; esac\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOMAMBATEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            for args, wrapped in (("mamba drive typed", True), ("rescue rescue", False), ("mamba-nodrive - typed", True)):
                log.unlink(missing_ok=True)
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=3027 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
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
                self.assertIn("nvme,drive=internal,serial=BKOMAMBATEST", drives)
                self.assertIn("OVMF_CODE_4M.secboot.fd", drives)
                self.assertIn(f"unix:{t}/monitor-{name}.sock,server,nowait", drives)


class Drivers(Base):
    """The disk's drivers, by the stick's sysfs, against the image's kernel
    (before the erase) and the initramfs dracut -H made (after it): NVMe as
    on the testbeds and the rehearsal, virtio-blk as on HoltTest's guest."""

    def tmp(self, prefix):
        t = Path(tempfile.mkdtemp(prefix=prefix))
        self.addCleanup(shutil.rmtree, t, True)
        return t

    def bind(self, t, dev, module, bus, linked=True):
        """DEV bound to the driver MODULE of BUS; linked: the driver has a
        module link (a module, or a built-in PCI driver), else none (a
        built-in driver of another bus)."""
        drv = t / "bus" / bus / "drivers" / module
        if not drv.exists():
            drv.mkdir(parents=True)
            if linked:
                (t / "module" / module).mkdir(parents=True, exist_ok=True)
                os.symlink(t / "module" / module, drv / "module")
        dev.mkdir(parents=True, exist_ok=True)
        os.symlink(drv, dev / "driver")
        os.symlink(t / "bus" / bus, dev / "subsystem")

    def virtio_disk(self, blk_linked=True):
        """/sys/block/vda/device: virtio1 (virtio_blk) on a PCI function
        (virtio_pci), as QEMU's virtio-blk-pci on q35.  blk_linked False:
        the stick's Ubuntu kernel, virtio_blk built in (no module link)."""
        t = self.tmp("mamba-sys-")
        fn = t / "devices/pci0000:00/0000:00:05.0"
        self.bind(t, fn, "virtio_pci", "pci")
        (fn / "modalias").write_text("pci:v00001AF4d00001001sv00001AF4sd00000002bc01sc00i00\n")
        self.bind(t, fn / "virtio1", "virtio_blk", "virtio", linked=blk_linked)
        (fn / "virtio1/modalias").write_text("virtio:d00000002v00001AF4\n")
        (fn / "virtio1/block/vda").mkdir(parents=True)
        (t / "block/vda").mkdir(parents=True)
        os.symlink(fn / "virtio1", t / "block/vda/device")
        return f"{t}/block/vda/device"

    def nvme_disk(self):
        """/sys/block/nvme0n1/device: nvme0 (no driver) under the PCI
        function nvme binds, on pcie.0 as the rehearsal's."""
        t = self.tmp("mamba-sys-")
        fn = t / "devices/pci0000:00/0000:00:04.0"
        self.bind(t, fn, "nvme", "pci")
        (fn / "nvme/nvme0").mkdir(parents=True)
        (t / "block/nvme0n1").mkdir(parents=True)
        os.symlink(fn / "nvme/nvme0", t / "block/nvme0n1/device")
        return f"{t}/block/nvme0n1/device"

    def sata_disk(self, sd_linked=False):
        """/sys/block/sda/device: g3's SATA disk as its rescue stick showed
        it (2026-12-15): the scsi_device 0:0:0:0 (driver sd, modalias
        scsi:t-0x00) under target0:0:0, host0 and ata1 (no drivers), under
        the AHCI function ahci binds (a module).  sd_linked False: the
        stick's Ubuntu kernel, sd_mod built in (no module link)."""
        t = self.tmp("mamba-sys-")
        fn = t / "devices/pci0000:00/0000:00:17.0"
        self.bind(t, fn, "ahci", "pci")
        (fn / "modalias").write_text("pci:v00008086d000002D3sv00008086sd00007270bc01sc06i01\n")
        host = fn / "ata1/host0"
        for d in (host, host / "target0:0:0"):
            d.mkdir(parents=True)
            os.symlink(t / "bus/scsi", d / "subsystem")
        dev = host / "target0:0:0/0:0:0:0"
        self.bind(t, dev, "sd_mod" if sd_linked else "sd", "scsi", linked=sd_linked)
        (dev / "modalias").write_text("scsi:t-0x00\n")
        (t / "block/sda").mkdir(parents=True)
        os.symlink(dev, t / "block/sda/device")
        return f"{t}/block/sda/device"

    def kernel(self, *kos, builtin="", alias=None, builtin_alias=None, modinfo=None):
        """An image kernel's modules directory; modinfo: its
        modules.builtin.modinfo, as (MODULE, KEY, VALUE) entries."""
        t = self.tmp("mamba-mod-")
        (t / "modules.builtin").write_text(builtin)
        if modinfo is not None:
            (t / "modules.builtin.modinfo").write_bytes(b"".join(f"{m}.{k}={v}".encode() + b"\0"
                                                                for m, k, v in modinfo))
        if alias is not None:
            (t / "modules.alias").write_text(alias)
        if builtin_alias is not None:
            (t / "modules.builtin.alias").write_text(builtin_alias)
        for k in kos:
            (t / "kernel" / k).parent.mkdir(parents=True, exist_ok=True)
            (t / "kernel" / k).write_text("")
        return t

    def test_virtio(self):
        d = self.virtio_disk()
        k = self.kernel("drivers/block/virtio_blk.ko.zst", builtin="kernel/drivers/virtio/virtio_pci.ko\n")
        self.assertEqual(self.out(f"disk_modules {d} {k}").split(), ["virtio_blk", "virtio_pci"])
        self.assertEqual(self.out(f"disk_modules {d} {k} own").split(), ["virtio_blk", "virtio_pci"])
        self.assertEqual(self.out(f"disk_need {d} {k}").split(), ["virtio_blk", "virtio_pci"])
        # Without virtio_blk the installed system couldn't read its disk.
        rc, out, err = self.sh(f"need=$(disk_need {d} {self.kernel(builtin='kernel/drivers/virtio/virtio_pci.ko')}); echo went on")
        self.assertEqual((rc, out), (1, ""), err)
        self.assertIn("has no virtio_blk, the disk's own driver", err)

    # The image's kernel's aliases for the virtio-blk disk (openmamba's:
    # both modules; the lines as depmod writes them).
    ALIAS = ("alias virtio:d00000008v* virtio_scsi\nalias virtio:d00000002v* virtio_blk\n"
             "alias pci:v00001AF4d*sv*sd*bc*sc*i* virtio_pci\n")

    def test_virtio_blk_built_in_on_the_stick(self):
        # Guest build 1 (2026-12-15): the stick's kernel has virtio_blk built
        # in, so virtio1's driver has no module link; its modalias names the
        # image's module, so the disk's own driver is still asked for.
        d = self.virtio_disk(blk_linked=False)
        k = self.kernel("drivers/block/virtio_blk.ko.zst", "drivers/virtio/virtio_pci.ko.zst", alias=self.ALIAS)
        self.assertEqual(self.out(f"disk_modules {d} {k} own").split(), ["virtio_blk", "virtio_pci"])
        self.assertEqual(self.out(f"disk_need {d} {k}").split(), ["virtio_blk", "virtio_pci"])
        # The image's kernel with virtio_blk built in: modules.builtin.alias.
        k = self.kernel("drivers/virtio/virtio_pci.ko.zst", builtin="kernel/drivers/block/virtio_blk.ko\n",
                        alias=self.ALIAS.replace("alias virtio:d00000002v* virtio_blk\n", ""),
                        builtin_alias="alias virtio:d00000002v* virtio_blk\n")
        self.assertEqual(self.out(f"disk_need {d} {k}").split(), ["virtio_blk", "virtio_pci"])
        # No alias claims it: the driver's name, and still the disk's own.
        k = self.kernel("drivers/virtio/virtio_pci.ko.zst", alias="alias pci:v00001AF4d*sv*sd*bc*sc*i* virtio_pci\n")
        self.assertEqual(self.out(f"disk_modules {d} {k} own").split(), ["virtio_blk", "virtio_pci"])
        rc, out, err = self.sh(f"need=$(disk_need {d} {k}); echo went on")
        self.assertEqual((rc, out), (1, ""), err)
        self.assertIn("has no virtio_blk, the disk's own driver", err)

    def test_alias_modules(self):
        k = self.kernel(alias=self.ALIAS + "alias of:N*T*Cfoo.b?r dotty\n", builtin_alias="alias scsi:t-0x00* sd_mod\n")
        for ma, want in (("virtio:d00000002v00001AF4", "virtio_blk\n"), ("virtio:d00000008v00001AF4", "virtio_scsi\n"),
                         ("scsi:t-0x00", "sd_mod\n"), ("of:NxTyCfoo.bar", "dotty\n"), ("of:NxTyCfooxbar", ""),
                         ("virtio:d00000002", "")):
            self.assertEqual(self.out(f"alias_modules {k} '{ma}'"), want, ma)
        self.assertEqual(self.out(f"alias_modules {self.kernel()} virtio:d00000002v00001AF4"), "")
        # modules.builtin.modinfo's aliases (only its "alias" keys), and
        # fnmatch's [!...].
        k = self.kernel(modinfo=self.SD_MODINFO + (("odd", "alias", "x:[!a]*"), ("odd", "aliasx", "scsi:*")))
        for ma, want in (("scsi:t-0x00", "sd_mod\n"), ("scsi:t-0x0e", "sd_mod\n"), ("scsi:t-0x01", ""),
                         ("SCSI core", ""), ("x:b1", "odd\n"), ("x:a1", "")):
            self.assertEqual(self.out(f"alias_modules {k} '{ma}'"), want, ma)

    def test_nvme(self):
        d = self.nvme_disk()
        self.assertEqual(self.out(f"disk_modules {d} {self.kernel()}").split(), ["nvme"])
        self.assertEqual(self.out(f"disk_need {d} {self.kernel('drivers/nvme/host/nvme.ko.xz')}"), "nvme\n")
        self.assertEqual(self.out(f"disk_need {d} {self.kernel(builtin='kernel/drivers/nvme/host/nvme.ko')}"), "nvme\n")

    # openmamba 6.18.67's own lines (its modules.builtin.modinfo; it ships
    # no text modules.builtin.alias) and its AHCI alias.
    SD_MODINFO = (("scsi_mod", "description", "SCSI core"), ("sd_mod", "description", "SCSI disk (sd) driver"),
                  ("sd_mod", "alias", "scsi:t-0x14*"), ("sd_mod", "alias", "scsi:t-0x0e*"),
                  ("sd_mod", "alias", "scsi:t-0x07*"), ("sd_mod", "alias", "scsi:t-0x00*"),
                  ("sd_mod", "alias", "block-major-8-*"), ("sd_mod", "license", "GPL"))
    SD_BUILTIN = "kernel/drivers/scsi/scsi_mod.ko\nkernel/drivers/scsi/sd_mod.ko\n"
    AHCI_ALIAS = "alias pci:v*d*sv*sd*bc01sc06i01* ahci\nalias pci:v00008086d000002D3sv*sd*bc*sc*i* ahci\n"
    AHCI_KOS = ("drivers/ata/ahci.ko.xz", "drivers/ata/libahci.ko.xz", "drivers/ata/libata.ko.xz")

    def test_sata_sd_built_in(self):
        # BackShot1 on g3, first try (2026-12-15): the stick has sd built in
        # (sd's driver has no module link) and so has the image, whose
        # aliases for it are only in modules.builtin.modinfo: sd_mod, not
        # "sd", which no module is called.
        d = self.sata_disk()
        k = self.kernel(*self.AHCI_KOS, builtin=self.SD_BUILTIN, alias=self.AHCI_ALIAS, modinfo=self.SD_MODINFO)
        self.assertEqual(self.out(f"alias_modules {k} scsi:t-0x00"), "sd_mod\n")
        self.assertEqual(self.out(f"disk_modules {d} {k}").split(), ["sd_mod", "ahci"])
        self.assertEqual(self.out(f"disk_modules {d} {k} own").split(), ["sd_mod", "ahci"])
        need = self.out(f"disk_need {d} {k}").split()
        self.assertEqual(need, ["ahci", "sd_mod"])
        # After dracut -H: sd_mod is built in, ahci must be in the image.
        ahci = f"usr/lib/modules/{KVER}/kernel/drivers/ata/ahci.ko.xz"
        self.assertEqual(self.out(f"initramfs_lacks_modules '{ahci}' {k}/modules.builtin {' '.join(need)}"), "")
        self.assertEqual(self.out(f"initramfs_lacks_modules 'x/libata.ko.xz' {k}/modules.builtin {' '.join(need)}"),
                         "ahci.ko\n")
        # The stick with sd_mod a module: its link names it.
        self.assertEqual(self.out(f"disk_modules {self.sata_disk(sd_linked=True)} {k} own").split(), ["sd_mod", "ahci"])

    def test_sata_sd_a_module_in_the_image(self):
        d = self.sata_disk()
        k = self.kernel("drivers/scsi/sd_mod.ko.xz", *self.AHCI_KOS,
                        alias="alias scsi:t-0x00* sd_mod\nalias scsi:t-0x0e* sd_mod\n" + self.AHCI_ALIAS)
        need = self.out(f"disk_need {d} {k}").split()
        self.assertEqual(need, ["ahci", "sd_mod"])
        ahci = f"usr/lib/modules/{KVER}/kernel/drivers/ata/ahci.ko.xz"
        self.assertEqual(self.out(f"initramfs_lacks_modules '{ahci}' {k}/modules.builtin {' '.join(need)}"),
                         "sd_mod.ko\n")
        self.assertEqual(self.out(f"initramfs_lacks_modules '{ahci}\nx/sd_mod.ko.xz' {k}/modules.builtin "
                                  f"{' '.join(need)}"), "")

    def test_sata_image_lacks_the_driver(self):
        # Without sd_mod (no alias claims scsi:t-0x00, no sd): refused
        # before the erase; likewise without ahci.
        d = self.sata_disk()
        k = self.kernel(*self.AHCI_KOS, alias=self.AHCI_ALIAS,
                        modinfo=[e for e in self.SD_MODINFO if e[0] != "sd_mod"])
        self.assertEqual(self.out(f"disk_modules {d} {k} own").split(), ["sd", "ahci"])
        rc, out, err = self.sh(f"need=$(disk_need {d} {k}); echo went on")
        self.assertEqual((rc, out), (1, ""), err)
        self.assertIn("has no sd, the disk's own driver", err)
        k = self.kernel("drivers/ata/libata.ko.xz", builtin=self.SD_BUILTIN, modinfo=self.SD_MODINFO)
        rc, out, err = self.sh(f"need=$(disk_need {d} {k}); echo went on")
        self.assertEqual((rc, out), (1, ""), err)
        self.assertIn("has no ahci, the disk's own driver", err)

    def test_initramfs_lacks_modules(self):
        k = self.kernel(builtin="kernel/drivers/virtio/virtio_pci.ko\nkernel/drivers/md/dm-crypt.ko\n")
        # lsinitrd's paths, as the script cuts them (an NVMe install's image).
        nvme_image = (f"usr/lib/modules/{KVER}/kernel/drivers/nvme/host/nvme.ko.xz\n"
                      f"usr/lib/modules/{KVER}/kernel/fs/btrfs/btrfs.ko.xz\netc/crypttab\n")
        need = "btrfs dm_crypt virtio_blk virtio_pci"
        self.assertEqual(self.out(f"initramfs_lacks_modules '{nvme_image}' {k}/modules.builtin {need}").split(),
                         ["virtio_blk.ko"])
        virtio_image = nvme_image + f"usr/lib/modules/{KVER}/kernel/drivers/block/virtio_blk.ko.xz\n"
        self.assertEqual(self.out(f"initramfs_lacks_modules '{virtio_image}' {k}/modules.builtin {need}"), "")
        # A name is matched whole, - and _ alike.
        self.assertEqual(self.out(f"initramfs_lacks_modules 'x/virtio-blk.ko' {k}/modules.builtin virtio_blk"), "")
        self.assertEqual(self.out(f"initramfs_lacks_modules 'x/virtio_blk2.ko' {k}/modules.builtin virtio_blk"),
                         "virtio_blk.ko\n")

    def test_script_uses_them(self):
        # Before the erase: the image's kernel has the disk's drivers,
        # dm_crypt and btrfs; after dracut -H: its image has them.
        first_write = TEXT.index('lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq')
        pre = TEXT.index('need=$(disk_need "/sys/block/${DISK##*/}/device" "$IMODS")')
        self.assertLess(pre, first_write)
        self.assertIn("IMODS=$SQ/usr/lib/modules/$KVER\n", TEXT)
        self.assertIn("for m in dm_crypt btrfs; do", TEXT)
        post = TEXT.index('drv_missing=$(initramfs_lacks_modules "$initrd_list" "$T/usr/lib/modules/$KVER/modules.builtin" $need)')
        self.assertLess(TEXT.index('in_root dracut -f -H --kver "$KVER"'), post)
        self.assertLess(post, TEXT.index('step "packages (remove: $REMOVE)"'))
        self.assertIn('[[ -z $drv_missing ]] || die', TEXT)

    def test_log_line_is_what_the_rehearsal_reads(self):
        line = re.search(r'^echo "initramfs: \$IMG has the drivers .*$', TEXT, re.M).group(0)
        for bus, need, drv in (("virtio", "btrfs\ndm_crypt\nvirtio_blk\nvirtio_pci", "virtio_blk"),
                               ("nvme", "btrfs\ndm_crypt\nnvme", "nvme")):
            r = subprocess.run([BASH, "-c", f'IMG=/boot/initramfs-{KVER}.img need="$1"; {line}', "x", need],
                               capture_output=True, text=True, timeout=30)
            got = r.stdout.strip()
            self.assertTrue(got.endswith(" " + need.replace("\n", " ")), got)
            pat = re.search(r'grep -qE "(\^initramfs: [^"]*)" "\$W/bootstrap.log"', QTEXT).group(1)
            r2 = subprocess.run([BASH, "-c", f'drv={drv}; printf "%s\\n" "$1" | grep -qE "{pat}"', "x", got],
                                capture_output=True, text=True, timeout=30)
            self.assertEqual(r2.returncode, 0, (bus, got, pat))
            r3 = subprocess.run([BASH, "-c", f'drv=virtio_blk2; printf "%s\\n" "$1" | grep -qE "{pat}"', "x", got],
                                capture_output=True, text=True, timeout=30)
            self.assertNotEqual(r3.returncode, 0, got)


HT1 = TESTVM / "holttest1d" / "ht1.sh"
VMRUN = TESTVM / "vm-run"


class GuestOut(unittest.TestCase):
    """GUEST_OUT=DIR: the rehearsal's install on a virtio disk, made into
    HoltTest1's guest folder (docs/design/openmamba.md "HoltTest guest")."""

    def qsh(self, body, env=None):
        script = ("set -euo pipefail\n"
                  + "".join(function(f, QTEXT) for f in ("die", "target_dev", "guest_out_ok", "guest_dir")) + body)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={**os.environ, **(env or {})})
        return r.returncode, r.stdout, r.stderr

    def tmp(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        return Path(d)

    def test_target_dev(self):
        self.assertEqual(self.qsh("target_dev nvme")[1], "nvme0n1 nvme0n1p\n")
        self.assertEqual(self.qsh("target_dev virtio")[1], "vda vda\n")
        self.assertEqual(self.qsh("target_dev sata")[0], 1)
        self.assertIn("\nROOTP=/dev/${PART}2\n", QTEXT)
        # No disk named but through TDEV, PART and ROOTP.
        code = "\n".join(ln for ln in QTEXT.splitlines() if not ln.lstrip().startswith("#"))
        self.assertEqual(re.findall(r"nvme0n1\S*", code), ["nvme0n1", "nvme0n1p\""])
        self.assertIn('volumes() { uuid=$(on root "cryptsetup luksUUID $ROOTP" || true); }', QTEXT)
        self.assertIn('on root "k=$TDEV p=$PART; "\'test "$(findmnt -no FSTYPE /boot/efi)" = vfat', QTEXT)

    def test_guest_out_ok(self):
        d = self.tmp()
        self.assertEqual(self.qsh(f"guest_out_ok {d}/openmamba")[0], 0)
        for bad in ("OpenMamba", "-openmamba", "open mamba"):
            rc, _, err = self.qsh(f"guest_out_ok '{d}/{bad}'")
            self.assertEqual(rc, 1, bad)
            self.assertIn("plain guest name", err)
        (d / "openmamba").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/openmamba")
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)
        (d / "openmamba").rmdir()
        (d / "openmamba").symlink_to(d / "nowhere")
        rc, _, err = self.qsh(f"guest_out_ok {d}/openmamba")
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)
        (d / "openmamba").unlink()
        (d / "openmamba.part").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/openmamba")
        self.assertEqual(rc, 1)
        self.assertIn("openmamba.part is left", err)

    def test_guest_dir(self):
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        # qemu-img convert -O qcow2 SRC DST, as a copy that says it ran.
        exe(bin_ / "qemu-img", '#!/bin/sh\n[ "$1 $2 $3" = "convert -O qcow2" ] || exit 9\ncp "$4" "$5" && echo converted >>"$5"\n')
        (d / "internal.qcow2").write_text("disk\n")
        (d / "vars.fd").write_bytes(b"\0vars")
        keys = d / "keys"
        keys.mkdir()
        (keys / "id_ed25519").write_text("private\n")
        (keys / "id_ed25519.pub").write_text("ssh-ed25519 AAAA openmamba\n")
        (keys / "disk-passphrase").write_bytes(b"abc123def456ghi789jkl012")
        out = d / "vms" / "openmamba"
        body = f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} {keys}/disk-passphrase {out}"
        env = {"PATH": f"{bin_}:{os.environ['PATH']}"}
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 0, err)
        self.assertEqual(sorted(p.name for p in out.iterdir()),
                         ["id_ed25519", "id_ed25519.pub", "luks-passphrase", "openmamba.qcow2", "uefi-vars.fd", "vm-run-options"])
        self.assertFalse((d / "vms" / "openmamba.part").exists())
        self.assertEqual((out / "openmamba.qcow2").read_text(), "disk\nconverted\n")
        self.assertEqual((out / "uefi-vars.fd").read_bytes(), b"\0vars")
        self.assertEqual((out / "vm-run-options").read_text(), "--uefi --no-secure-boot\n")
        self.assertEqual((out / "luks-passphrase").read_bytes(), b"abc123def456ghi789jkl012")
        self.assertEqual((out / "id_ed25519").read_text(), "private\n")
        for f, mode in (("luks-passphrase", 0o600), ("id_ed25519", 0o600), ("id_ed25519.pub", 0o644), ("uefi-vars.fd", 0o644)):
            self.assertEqual(stat.S_IMODE((out / f).stat().st_mode), mode, f)
        self.assertEqual(stat.S_IMODE(out.stat().st_mode), 0o755)
        # Never over a guest that is there.
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)

    def test_guest_dir_failure_leaves_no_guest(self):
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        exe(bin_ / "qemu-img", "#!/bin/sh\nexit 1\n")
        rc, _, _ = self.qsh(f"guest_dir {d}/none {d}/none {d} {d}/none {d}/openmamba", {"PATH": f"{bin_}:{os.environ['PATH']}"})
        self.assertNotEqual(rc, 0)
        self.assertFalse((d / "openmamba").exists())

    def run_qemu(self, env, w, img="/nonexistent.img", iso="/nonexistent.iso"):
        return subprocess.run([BASH, str(QEMU), img, iso, str(w)], capture_output=True, text=True, timeout=30,
                              env={**os.environ, **env})

    def test_script_refuses_before_making_anything(self):
        d = self.tmp()
        w = d / "w"
        for env, want in (({"GUEST_OUT": str(d / "openmamba"), "TARGET_BUS": "nvme"}, "GUEST_OUT needs TARGET_BUS=virtio"),
                          ({"TARGET_BUS": "sata"}, "TARGET_BUS=sata: nvme or virtio"),
                          ({"GUEST_OUT": str(d / "OpenMamba")}, "plain guest name")):
            r = self.run_qemu(env, w)
            self.assertEqual(r.returncode, 1, env)
            self.assertIn(want, r.stderr)
            self.assertFalse(w.exists(), "WORK_DIR made before the arguments were checked")
        (d / "openmamba").mkdir()
        r = self.run_qemu({"GUEST_OUT": str(d / "openmamba")}, w)
        self.assertEqual(r.returncode, 1)
        self.assertIn("exists already", r.stderr)
        self.assertFalse(w.exists())
        # Past those checks it stops at the missing image, nothing of the guest made.
        r = self.run_qemu({"GUEST_OUT": str(d / "openmamba2")}, w)
        self.assertEqual(r.returncode, 1)
        self.assertIn("no /nonexistent.img or /nonexistent.iso", r.stderr)
        self.assertFalse((d / "openmamba2").exists())

    def vm_argv(self, args, env):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\ncase $2 in *socket*) exit 0 ;; esac\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOMAMBATEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=3027 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
                                f"die() {{ echo \"$*\" >&2; exit 1; }}\n{head}{function('vm', QTEXT)}vm {args}\nwait\n"],
                               capture_output=True, text=True, timeout=30,
                               env={"PATH": f"{b}:/usr/bin:/bin", "LC_ALL": "C", **env})
            self.assertEqual(r.returncode, 0, r.stderr)
            return log.read_text().splitlines()

    def test_bus_and_firmware(self):
        self.assertIn("TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}", QTEXT)
        argv = self.vm_argv("mamba - typed", {"GUEST_OUT": "/x/openmamba"})
        self.assertEqual(argv[:4], ["/h/../console-boot.py", f"{argv[1].rsplit('/', 1)[0]}/console-mamba.log", "/p", "--"])
        a = " ".join(argv)
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOMAMBATEST", a)
        self.assertNotIn("nvme,drive", a)
        self.assertNotIn("usb-storage,bus=usb.0,drive=big", a)
        # vm-run --uefi --no-secure-boot's firmware: OVMF_CODE_4M.fd on a
        # plain q35 (no SMM, no secure flash; its HPET as vm-run has it).
        i = argv.index("-machine")
        self.assertEqual(argv[i + 1], "q35")
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", argv)
        self.assertNotIn("secboot", a)
        self.assertNotIn("cfi.pflash01", a)
        self.assertIn("if=pflash,format=raw,unit=1,file=" + argv[1].rsplit("/", 1)[0] + "/vars.fd", argv)
        # TARGET_BUS=virtio alone: the rehearsal's firmware on a virtio disk.
        a = " ".join(self.vm_argv("rescue rescue", {"TARGET_BUS": "virtio"}))
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOMAMBATEST", a)
        self.assertIn("OVMF_CODE_4M.secboot.fd", a)
        self.assertIn("q35,smm=on", a)
        # vm-run's own: the guest is booted so.
        vr = VMRUN.read_text()
        self.assertIn("        code=OVMF_CODE_4M.fd vars=OVMF_VARS_4M.fd\n", vr)
        self.assertIn("        args+=(-machine q35)\n", vr)
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"', QTEXT)
        # A serial openmamba-bootstrap.sh takes, within virtio-blk's 20 bytes.
        self.assertRegex("BKOMAMBATEST", r"^[A-Za-z0-9._-]{1,20}$")

    def test_boots(self):
        # The guest's boot: no drive, no BackShot1, no mamba-nodrive; the
        # folder only after every check, from the disk and store that boot
        # powered off with.
        self.assertIn('        if [[ -z $GUEST_OUT ]]; then\n            echo "== mamba: BackShot1\'s bs1-adopt, twice"\n'
                      '            adopt mamba\n', QTEXT)
        self.assertIn('if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then\n    echo "== mamba-nodrive', QTEXT)
        g = QTEXT[QTEXT.index('    echo "== guest: $GUEST_OUT"'):QTEXT.index('    echo "== mamba-nodrive')]
        self.assertIn('((${#fails[@]})) ||\n', g)
        self.assertIn('check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1', g)
        self.assertIn('kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }', function("vm_off", QTEXT))
        self.assertIn('guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"', g)
        self.assertLess(QTEXT.index("        vm_off root 'systemctl poweroff'"), QTEXT.index('guest_dir "$INTERNAL"'))
        # Both prompts typed as in the rehearsal: GRUB's on the serial,
        # the initramfs's once GRUB has opened the volume.
        mamba = QTEXT[QTEXT.index('    if [[ -n $GUEST_OUT ]]; then\n        echo "== mamba: the disk alone'):
                      QTEXT.index('    echo "== guest: $GUEST_OUT"')]
        self.assertIn("        vm mamba - typed\n", mamba)
        self.assertIn("    typer mamba\n", mamba)
        self.assertIn("booted mamba\n", mamba)
        # A pass removes the internal disk: the folder has its copy.
        tail = QTEXT[QTEXT.rindex('if ((${#fails[@]})); then echo "FAILED'):]
        self.assertIn('"$INTERNAL"', tail)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_tmp_follows_the_ssd_flag(self):
        sed = re.search(r'^ssd=\$\(sed -n "([^"]*)" "\$W/bootstrap.log" \| tail -n 1\)$', QTEXT, re.M).group(1)
        for tdev, line, want in (("vda", "mount module: btrfs x, @swap y, /boot/efi z; fstab module: vda ssd=no", "no"),
                                 ("vda", "mount module: btrfs x, @swap y, /boot/efi z; fstab module: vda ssd=yes", "yes"),
                                 ("nvme0n1", "mount module: btrfs x; fstab module: nvme0n1 ssd=yes", "yes"),
                                 ("vda", "mount module: btrfs x; fstab module: nvme0n1 ssd=yes", ""),
                                 ("vda", "mount module: btrfs x; fstab module: vda ssd=maybe", "")):
            r = subprocess.run([BASH, "-c", f'TDEV={tdev}; printf "%s\\n" "$1" | sed -n "{sed}"', "x", line],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stdout.strip(), want, line)
        self.assertIn('        if [[ $ssd == yes ]]; then\n            check "/tmp a tmpfs"', QTEXT)
        self.assertIn("tmp_lines=8 tmp_test=\"! grep -qE '^\\S+ +/tmp ' /etc/fstab\"", QTEXT)

    def test_entry_check_reads_virt_fw_vars(self):
        # The store check's pipeline on virt-fw-vars' --print lines: an
        # entry ht1.sh counts as GV_ENTRY, titled openmamba, for its GRUB.
        g = QTEXT[QTEXT.index('    echo "== guest: $GUEST_OUT"'):QTEXT.index('    echo "== mamba-nodrive')]
        m = re.search(r'sh -c "(virt-fw-vars .*?)"\n', g)
        self.assertIsNotNone(m)
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        good = ('Boot0004 : title="openmamba" devpath=Partition(nr=1,uuid=0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0)'
                '/FilePath(\\EFI\\openmamba\\grubx64.efi)\n')
        shell = 'Boot0002 : title="EFI Internal Shell" devpath=FvName(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFileName(...)\n'
        full = good.replace("devpath=Partition", "devpath=PciRoot(0x0)/Pci(dev=05:0)/Partition")
        for lines, ok in ((shell + good, True), (shell, False), (full, False),
                          (good.replace('"openmamba"', '"UEFI Misc Device"'), False),
                          (good.replace("openmamba\\grubx64", "boot\\bootx64"), False)):
            exe(bin_ / "virt-fw-vars", "#!/bin/sh\ncat <<'X'\n" + lines + "X\n")
            cmd = (m.group(1).replace('\\"', '"').replace("'$W/vars.fd'", "/dev/null")
                   .replace("$EFI_ID", "openmamba").replace("$NV_RE", re.search(r"^NV_RE='([^']*)'", QTEXT, re.M).group(1)))
            r = subprocess.run([BASH, "-c", cmd], capture_output=True, text=True, timeout=30,
                               env={**os.environ, "PATH": f"{bin_}:{os.environ['PATH']}"})
            self.assertEqual(r.returncode == 0, ok, lines)

    def test_ht1_reads_this_folder(self):
        # ht1.sh's guest folder, W/vms/GUEST: the files guest_dir makes.
        ht1 = HT1.read_text()
        for want in ('imgs=("$GD/$G.qcow2")', "gkey=$GD/id_ed25519", 'read -ra o < "$GD/vm-run-options"',
                     "GVARS=${GVFROM:-$GD/uefi-vars.fd}",
                     "grep -qE '^Boot[0-9A-F]{4} .*devpath=Partition\\(' && GV_ENTRY=1"):
            self.assertIn(want, ht1)
        gpass = re.search(r"^gpass=\"\"; for f in ([^;]*); do", ht1, re.M)
        self.assertTrue(gpass)
        names = gpass.group(1).split()
        self.assertIn("luks-passphrase", names)
        # Plymouth asks on the screen: a luks-passphrase is typed on the
        # guest's keyboard, every 30 s from 25 s until SSH answers; GRUB's
        # prompt, on OVMF's console, reads the same keyboard (ConIn).
        self.assertIn("elif [[ ${CONSOLE_KEY:-} == */luks-passphrase ]]; then", ht1)
        self.assertIn('"$T/omarchy/type-luks-passphrase.py" "$log.monitor" "$CONSOLE_KEY" $(seq 25 30 295)', ht1)


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or later")
class AdoptFamilyA(unittest.TestCase):
    """bs1-luks's luks_adopt on a fake openmamba 2026.11 as
    openmamba-bootstrap.sh leaves it: systemd, dracut -H with its systemd
    module, its etc/crypttab dracut -H's rewrite of the installer's (none,
    by-uuid) and the unused key
    file (calamares-luks.conf's install_items), the root's LUKS1 volume,
    /boot/initramfs-K.img, GRUB opening the volume.  Family A: no volume
    own (crypttab's none), GRUB's reason alone; crypttab and the initramfs
    untouched; the record the rehearsal's want_family_a wants."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="mamba-adopt-"))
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
        g = t / "grub.image"
        g.write_text(GRUB_IMAGE)
        r = subprocess.run([BASH, "-c", function("grub_default_rewrite") + 'grub_default_rewrite "$1" "$2" openmamba yes',
                            "x", str(g), CMDLINE], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        (t / "etc/default/grub").write_text(r.stdout)
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/boot/vmlinuz-{KVER} root=/dev/mapper/{MAP} rootflags=subvol=@ {CMDLINE}\n")
        r = subprocess.run([BASH, "-c", function("crypttab_line") + function("crypttab_text") + f"crypttab_text {MAP} {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.tab = r.stdout
        (t / "crypttab").write_text(self.tab)
        (t / f"boot/initramfs-{KVER}.img").write_text("image\n")
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "cpio", GNU_CPIO)
        # dracut -H's crypt module rewrites the volume's line (by-uuid, single spaces).
        exe(self.bin / "lsinitrd", textwrap.dedent(f"""\
            #!/bin/sh
            case "$1" in
            -m) printf 'dracut modules:\\nsystemd\\nsystemd-initrd\\ncrypt\\nsystemd-cryptsetup\\ndm\\nplymouth\\ndracut-systemd\\n' ;;
            -f) echo "{MAP} /dev/disk/by-uuid/{UUID} none luks" ;;
            *) printf '%s\\n' "-rw-------   1 root root 2048 Jan  1 00:00 crypto_keyfile.bin" \\
                   "-rw-r--r--   1 root root  100 Jan  1 00:00 etc/crypttab" \\
                   "-rw-r--r--   1 root root 1234 Jan  1 00:00 usr/lib/modules/{KVER}/kernel/drivers/usb/storage/usb-storage.ko.xz" ;;
            esac
            """))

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
            here="{self.here}" init=systemd BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOMAMBATEST
            GRUB_DEFAULTS=/etc/default/grub
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo dracut; }}
            lk_current_image() {{ echo "{t}/boot/initramfs-{KVER}.img"; }}
            lk_luks_volumes() {{ echo "/dev/nvme0n1p2 {UUID} {MAP}"; }}
            lk_early() {{ true; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; }}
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
        self.adopt()
        self.assertEqual((t / "etc/backshot1/luks-unlock").read_text(), rec)
        self.assertEqual((t / "crypttab").read_text(), self.tab)


# Secure Boot's variable in efivarfs: EFI_GLOBAL_VARIABLE's GUID, four bytes
# of attributes (NV|BS|RT: 6 or 7), then the value.  (Main's shtools has
# these as uutils_od and SecureBootRead; this branch's doesn't yet.)
SB_GUID = "8be4df61-93ca-11d2-aa0d-00e098032b8c"
SB_BAD_GUID = "8be4df61-93ca-11d2-aa0d-e98c2b0e0b8c"
SB_NAME = "SecureBoot-" + SB_GUID
SB_ON, SB_OFF = b"\x06\x00\x00\x00\x01", b"\x06\x00\x00\x00\x00"
UUTILS_OD_ERR = "od: cannot skip past end of combined input"


def uutils_od(d):
    """D/od (D a directory, for PATH; returned): an od that fails on a skip or
    a count (-j, -N, --skip-bytes, --read-bytes) of a file named with the EFI
    global variable GUID, as the rescue stick's (Ubuntu 26.10's uutils
    coreutils 0.12) does on an efivarfs file, and is the real od otherwise."""
    real = shutil.which("od")
    exe(Path(d, "od"), "#!/bin/sh\nskip=no hit=no\nfor a in \"$@\"; do\n"
        "    case $a in -j*|-N*|--skip-bytes*|--read-bytes*) skip=yes ;; esac\n"
        f"    case $a in *'{SB_GUID}'*) hit=yes ;; esac\ndone\n"
        f"if [ $skip = yes ] && [ $hit = yes ]; then echo '{UUTILS_OD_ERR}' >&2; exit 1; fi\n"
        f"exec '{real}' \"$@\"\n")
    return Path(d)


class SecureBoot(unittest.TestCase):
    """The Secure Boot refusal (secure_boot_on, run on the rescue stick, whose
    od is uutils'): sb-setup would sign GRUB with a new MOK, which the script
    doesn't replay.  No variable or 0: off; 1: on; the whole variable read,
    no -j or -N; anything else fails closed with od's own words.  Checked
    once efivarfs is mounted, before the disk is touched."""
    CALL = 'if secure_boot_on "$SB_VAR"; then\n    die "Secure Boot is on'

    def run_check(self, v, first=None):
        script = ("set -euo pipefail\n" + function("die") + function("secure_boot_on") + f"SB_VAR='{v}'\n"
                  + (f"PATH='{first}':$PATH\n" if first else "")
                  + 'if secure_boot_on "$SB_VAR"; then echo on; else echo off; fi\n')
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60)

    def try_(self, make=None, first=None):
        with tempfile.TemporaryDirectory() as t:
            v = Path(t, SB_NAME)
            if make is not None:
                make(v)
            return self.run_check(v, first)

    def state(self, data, first=None):
        r = self.try_(None if data is None else lambda v: v.write_bytes(data), first)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout.strip()

    def refused(self, make, first=None):
        r = self.try_(make, first)
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.strip(), "", r.stderr)
        self.assertIn("openmamba-bootstrap: ", r.stderr)
        return r.stderr

    def test_variable(self):
        self.assertEqual(self.state(SB_ON), "on")
        self.assertEqual(self.state(SB_OFF), "off")
        self.assertEqual(self.state(b"\x07\x00\x00\x00\x01"), "on")
        self.assertEqual(self.state(None), "off")

    def test_fails_closed(self):
        # Garbage od output, empty, attributes only, a value that isn't 0 or
        # 1, more than SecureBoot's one byte, a directory, a dangling link:
        # never "off".
        with tempfile.TemporaryDirectory() as b:
            exe(Path(b, "od"), "#!/bin/sh\necho ' 6 0 0 0 zz'\n")
            err = self.refused(lambda v: v.write_bytes(SB_OFF), Path(b))
        self.assertIn("can't read", err)
        self.assertIn("od said:  6 0 0 0 zz", err)
        self.assertIn("can't read", self.refused(lambda v: v.write_bytes(b"")))
        self.assertIn("0 bytes", self.refused(lambda v: v.write_bytes(b"")))
        self.assertIn("4 bytes", self.refused(lambda v: v.write_bytes(SB_OFF[:4])))
        self.assertIn("6 bytes", self.refused(lambda v: v.write_bytes(SB_OFF + b"\x00")))
        self.assertIn("value is 2, not 0 or 1", self.refused(lambda v: v.write_bytes(SB_OFF[:4] + b"\x02")))
        self.assertIn("can't read", self.refused(lambda v: v.mkdir()))
        self.assertIn("can't read", self.refused(lambda v: v.symlink_to(Path(v.parent, "gone"))))

    def test_rescue_od(self):
        # The rescue's od can't skip in an efivarfs file; read whole, it tells
        # on from off.  (The fake does fail a skip, so the test means it.)
        with tempfile.TemporaryDirectory() as b:
            od = uutils_od(b)
            with tempfile.TemporaryDirectory() as t:
                v = Path(t, SB_NAME)
                v.write_bytes(SB_ON)
                r = subprocess.run([str(od / "od"), "-An", "-tx1", "-j4", "-N1", str(v)],
                                   capture_output=True, text=True, timeout=30)
                self.assertEqual((r.returncode, r.stderr.strip()), (1, UUTILS_OD_ERR))
            self.assertEqual(self.state(SB_OFF, od), "off")
            self.assertEqual(self.state(SB_ON, od), "on")

    def test_od_failure_shown(self):
        with tempfile.TemporaryDirectory() as b:
            exe(Path(b, "od"), "#!/bin/sh\necho 'od: some read error' >&2\nexit 1\n")
            err = self.refused(lambda v: v.write_bytes(SB_OFF), Path(b))
        self.assertIn("can't read", err)
        self.assertIn("od: some read error", err)
        self.assertIn("whether Secure Boot is on can't be told", err)

    def test_no_skip(self):
        body = function("secure_boot_on")
        self.assertRegex(body, r"\bod -An -t ?u1 -v ")
        self.assertNotRegex(body, r"\bod\b[^\n]* -[jN]")

    def test_wired(self):
        # EFI_GLOBAL_VARIABLE's GUID, the only SecureBoot variable named; no glob.
        self.assertNotIn(SB_BAD_GUID, TEXT)
        self.assertIn(f"\nSB_VAR=/sys/firmware/efi/efivars/{SB_NAME}\n", TEXT)
        self.assertEqual(TEXT.count("SecureBoot-"), 1)
        self.assertNotIn("SecureBoot-*", TEXT)
        self.assertEqual(TEXT.count(self.CALL), 1)
        self.assertIn('die "Secure Boot is on: openmamba-postinstall\'s sb-setup would sign GRUB with a new MOK', TEXT)
        c = TEXT.index(self.CALL)
        for before in ("[[ $EUID -eq 0 ]] || die \"run it as root\"",
                       "findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs efivarfs /sys/firmware/efi/efivars"):
            self.assertLess(TEXT.index(before), c, before)
        for after in ('lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq', 'step "checking'):
            self.assertLess(c, TEXT.index(after), after)


if __name__ == "__main__":
    unittest.main()
