"""peppermint-bootstrap.sh (testvm/realworld: Peppermint OS's Devuan edition,
runit as init, on the A100, from the rescue stick, laid
out as its Calamares 3.3.14 does "Erase disk" with "Encrypt system") and its
QEMU rehearsal: the arguments, the pins, the three fixes the user asked for
(cryptsetup-initramfs from a checked .deb; GRUB_ENABLE_CRYPTODISK=y and a
checked grub-install --removable; /crypto_keyfile.bin in a key slot before
crypttab and the initramfs), the one the install needs besides
(pep-cleanup-tool's sudoers name), the packages module's remove as the
installer runs it (its whole list: apt-get leaves the names the image hasn't
installed, live-config-systemd too, and exits 0), and the installer's rules as the script's own functions run them
from its text: the partition table, /etc/fstab and /etc/crypttab to the
byte as the fstab module's Python formats them, localecfg's locale.gen, the
keyboard module's files, the displaymanager module's lightdm with autologin
off, the users module's /etc/hosts, settings.conf's exec sequence, the
machineid module (D-Bus only), the passphrase file's shape.  The rehearsal:
what it stages (`backshot1 stage`'s scripts), its three boots, family A
(attended) as bs1-luks and backshot1 have it, and bs1-luks's luks_adopt on
a fake root as the bootstrap leaves it.  No root, no disk: the script stops
at its root check.  Runs on bash 3.2 (the luks_adopt test: bash 4)."""

import hashlib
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
    raise unittest.SkipTest("peppermint-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "peppermint-bootstrap.sh"
QEMU = TESTVM / "realworld" / "peppermint-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
DOC = TESTVM.parent / "docs" / "design" / "peppermint.md"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
CODE = TEXT[TEXT.index("# --- Arguments"):]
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

# fstab.conf's crypttabOptions (no discard, unlike Sparky's).
OPTIONS = "luks,keyscript=/bin/cat"

# The image's /etc/default/grub, byte for byte (its trailing blanks too).
GRUB_IMAGE = ('GRUB_DEFAULT=0 \nGRUB_TIMEOUT=10\nGRUB_DISTRIBUTOR="Peppermint"    \n'
              'GRUB_THEME="/boot/grub/themes/peppermint/theme.txt" \nGRUB_CMDLINE_LINUX=""\n'
              'GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\n')
GRUB_IMAGE_SHA256 = "d934cafd8b44d3a45d77f3ab2604a364abf5d51f76e8e574001e52f02f04801f"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in peppermint-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"$', TEXT, re.M | re.S)
    assert m, f"no {name}=\"...\" in peppermint-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ESP_START_MIB", "ESP_MIB", "GPT_OVERHEAD", "ESP_NAME", "ROOT_NAME", "GUID_ESP", "GUID_LINUX"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "fstab_module_disk", "disk_ssd", "fstab_line",
             "crypttab_line", "fstab_text", "crypttab_text", "grub_enable_cryptodisk", "locale_gen_rewrite",
             "locale_conf_text", "keyboard_default_text", "vconsole_rewrite", "x11_keyboard_text",
             "lightdm_autologin_off", "hosts_text", "exec_sequence", "deb_ok"]


def fstab_py(device, mountpoint, fs, options, check):
    """The fstab module's print_fstab_line."""
    return "{:41} {:<14} {:<7} {:<10} 0 {}".format(device, mountpoint, fs, options, check)


def crypttab_py(name, device, password, options):
    """The fstab module's print_crypttab_line."""
    return "{:21} {:<45} {} {}".format(name, device, password, options)


def write_lists():
    """peppermint-bootstrap.sh's WRITE_FILES and WRITE_DIRS, as words."""
    return tuple(re.search(rf'^{n}="([^"]*)"', TEXT, re.M | re.S).group(1).split() for n in ("WRITE_FILES", "WRITE_DIRS"))


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Base(unittest.TestCase):
    def sh(self, body, stdin=None, env=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30, env=env)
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
        iso = "/mnt/bs1-backup/backshot1/peppermint/peppermint_devuan-amd64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOPEPTEST", iso, "/mnt/bs1-backup/backshot1/keys", "peptest")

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

    def test_uefi_only(self):
        # pep-grub-tool's BIOS branch (its disk guess) is never taken.
        self.assertIn('[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn\'t booted by UEFI"', CODE)
        self.assertIn("/sys/firmware/efi/fw_platform_size", CODE)
        self.assertNotIn("--target=i386-pc", CODE)


class Pins(unittest.TestCase):
    def test_iso_and_layout_pins(self):
        self.assertEqual(pinned("ISO_SHA512"), "79a0acb217ac341f5dbb08f20be77a18f98dd04d99602d01f50942c947832a9b"
                                               "e4a03298569cc70c0fff700ad2c6a98a193536932fd9fda8e66fe09d81ef418c")
        self.assertEqual(pinned("ISO_BYTES"), "1984790528")
        self.assertEqual(pinned("ISO_NAME"), "peppermint_devuan-amd64.iso")
        self.assertIn('sum=$(sha512sum "$ISO"', CODE)
        self.assertEqual((pinned("ESP_START_MIB"), pinned("ESP_MIB"), pinned("GPT_OVERHEAD")), ("2", "300", "67"))
        self.assertEqual((pinned("ESP_NAME"), pinned("ROOT_NAME")), ("EFI", "root"))
        self.assertEqual(pinned("KEYFILE_BYTES"), "2048")
        self.assertEqual(pinned("CRYPTTAB_OPTIONS"), OPTIONS)
        self.assertEqual(pinned("KVER"), "6.12.86+deb13-amd64")
        self.assertEqual(pinned("EFI_ID"), "peppermint")
        self.assertEqual(pinned("IMAGE_MACHINE_ID"), "db459b69dd0d7f987d87281e6a4f4ed7")

    def test_installer_lists(self):
        self.assertEqual(quoted("GROUPS_WANTED").split(),
                         ["cdrom", "floppy", "sudo", "audio", "dip", "video", "plugdev", "netdev", "lpadmin",
                          "scanner", "bluetooth"])
        self.assertEqual(pinned("SUDO_GROUP"), "sudo")
        self.assertEqual(pinned("LIVE_USER"), "pep-live")
        rm = quoted("PKG_REMOVE").split()
        self.assertEqual(rm, ["live-boot", "live-boot-doc", "live-config", "live-config-doc", "live-config-systemd",
                              "live-config-systemd", "live-tools", "live-task-localisation", "live-task-recommended",
                              "calamares-settings-debian", "calamares"])
        # The names the image has installed (its dpkg status): the remove
        # purges these; apt-get leaves the rest as not installed.
        installed = quoted("PKG_INSTALLED").split()
        self.assertEqual(installed, ["calamares", "live-boot", "live-boot-doc", "live-config", "live-config-doc",
                                     "live-tools"])
        self.assertEqual(installed, sorted(installed))
        self.assertTrue(set(installed) < set(rm))
        self.assertEqual(pinned("INIT_PKG"), "runit-init")

    def test_installer_sums(self):
        sums = re.search(r'^INSTALLER_SUMS="\n(.*?)^"$', TEXT, re.M | re.S).group(1).splitlines()
        files = [line.split()[1] for line in sums]
        self.assertEqual(len(files), len(set(files)))
        for line in sums:
            self.assertRegex(line, r"^[0-9a-f]{64} (etc/calamares|usr/share/calamares|usr/lib/x86_64-linux-gnu/calamares/modules)/\S+$")
        for f in ("etc/calamares/settings.conf", "modules/partition.conf", "modules/fstab.conf", "modules/users.conf",
                  "modules/packages.conf", "modules/netinstall-packages.yaml", "modules/mount.conf",
                  "pep-grub-tool/main.py", "pep-cleanup-tool/main.py", "initramfscfg/encrypt_hook",
                  "displaymanager/main.py", "unpackfs/main.py", "fstab/main.py", "packages/main.py"):
            self.assertTrue(any(x.endswith(f) for x in files), f)
        self.assertIn("bd7c91598e46f93b36f1423d87a1fb23e194438a7a49f9c49f752dd721458884 etc/calamares/settings.conf", sums)
        self.assertIn('[[ $got == "$want" ]] || die', TEXT)
        self.assertIn("calamares) == 3.3.14-1", CODE)
        self.assertIn("libkpmcore12) == 24.12.3-2", CODE)

    def test_kpmcore_and_module_commands(self):
        for want in (
                'live cryptsetup -s 512 --batch-mode --force-password --type luks1 luksFormat --key-file=- "$ROOTP" <"$KEY"',
                'live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"',
                'live mkfs.fat -F32 -I -v "$ESP"',
                'live mkfs.ext4 -qF "/dev/mapper/$MAP"',
                'cryptsetup luksAddKey --key-file=- "$ROOTP" /crypto_keyfile.bin <"$KEY"',
                "in_root dd if=/dev/urandom of=/crypto_keyfile.bin bs=512 count=4",
                "in_root chmod g-rwx,o-rwx /crypto_keyfile.bin",
                "live rsync -aHAXSr '--filter=-x trusted.overlay.*' --exclude /proc/ --exclude /sys/ --exclude /dev/ --exclude /run/",
                "in_root dbus-uuidgen --ensure=/var/lib/dbus/machine-id",
                "in_root apt-get --purge -q -y remove $PKG_REMOVE",
                "in_root apt-get --purge -q -y autoremove",
                "in_root apt-get -q -y install",
                "in_root update-initramfs -k all -c -t",
                "printf 'UMASK=0077\\n' >\"$T/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf\"",
                "in_root grub-mkdevicemap -n",
                "in_root grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=$EFI_ID --recheck --removable --force",
                "in_root update-grub",
                'in_root userdel -r "$LIVE_USER"',
                'in_root useradd -m -U -s /bin/bash -c "$USERNAME" "$USERNAME"',
                "printf '%%%s ALL=(ALL) ALL\\n' \"$SUDO_GROUP\" >\"$T/etc/sudoers.d/10-installer\"",
                "chpasswd -c YESCRYPT",
                'live sed -i -e "s/^.*user-session=.*/user-session=xfce/"',
                'live sed -i -e "s/^.*greeter-session=.*/greeter-session=$greeter/"'):
            self.assertIn(want, CODE)
        # No autologin; root's password left alone; no NVRAM.
        self.assertNotIn("autologin-user=$USERNAME", CODE)
        self.assertNotIn("chpasswd -c YESCRYPT root", CODE)
        self.assertNotIn("efibootmgr -c", CODE)

    def test_exec_order(self):
        # settings.conf's order, but luksbootkeyfile before fstab (change 3),
        # cryptsetup-initramfs before initramfscfg (change 1), and the second
        # update-initramfs after packages.
        order = ["# --- partition", "# --- mount", "# --- unpackfs", "# --- machineid", "# --- luksbootkeyfile",
                 "# --- fstab", "# --- locale", "# --- users", "# --- displaymanager", "# --- cryptsetup-initramfs",
                 "# --- initramfscfg", "# --- pep-grub-tool", "# --- pep-cleanup-tool", "# --- packages",
                 "# --- update-initramfs -u -k all", "# --- BackShot1's SSH"]
        at = [CODE.index(o) for o in order]
        self.assertEqual(at, sorted(at))
        cmds = ["luksFormat", "in_root dbus-uuidgen", "luksAddKey", "crypttab_text \"$MAP\"", "in_root locale-gen", "in_root useradd",
                "lightdm_autologin_off", 'dpkg -i "/tmp/$CI_DEB"', "update-initramfs -k all -c -t",
                "grub_enable_cryptodisk \"$GRUB_DEFAULTS\"", "in_root grub-install", "in_root update-grub",
                'userdel -r "$LIVE_USER"', "apt-get --purge -q -y remove", 'apt_net "$INIT_PKG"',
                "update-initramfs -u -k all", "lsinitramfs \"$INITRD\"", 'apt_net "${extra[@]}"']
        at = [CODE.index(c) for c in cmds]
        self.assertEqual(at, sorted(at), [c for c, a in zip(cmds, at)])

    def test_passphrase_only_on_stdin(self):
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: nothing of BackShot1's unlock.
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("unlock-key", "rd.luks.key", "cryptomount -k", "bs1-"):
            self.assertNotIn(word, code)

    def test_daemons_policy_comes_back(self):
        self.assertEqual(len(re.findall(r"^no_daemons$", CODE, re.M)), 3)
        self.assertEqual(len(re.findall(r"^daemons_back$", CODE, re.M)), 3)
        self.assertIn('[[ ! -e $T/usr/sbin/policy-rc.d ]] || die', CODE)


class Fix1CryptsetupInitramfs(Base):
    """The .deb that goes with the image's cryptsetup, fetched, its size and
    SHA-256 checked, dpkg -i in the target, before the initramfs is made."""

    def test_pins(self):
        self.assertEqual(pinned("CRYPTSETUP_VERSION"), "2:2.7.5-2")
        self.assertEqual(pinned("CI_DEB"), "cryptsetup-initramfs_2.7.5-2_all.deb")
        self.assertEqual(pinned("CI_BYTES"), "41676")
        self.assertEqual(pinned("CI_SHA256"), "da032fdf8c260a33af292b42c248e82da715b9570addcccbd7e3bfe3789dcb38")
        urls = re.search(r'^CI_URLS="([^"]*)"$', TEXT, re.M | re.S).group(1).split()
        self.assertEqual(len(urls), 3)
        self.assertTrue(urls[0].startswith("http://deb.devuan.org/merged/pool/DEBIAN/main/c/cryptsetup/"))
        for u in urls:
            self.assertTrue(u.endswith("/$CI_DEB"), u)
            self.assertRegex(u, r"^https?://(deb\.devuan\.org|deb\.debian\.org|snapshot\.debian\.org)/")

    def test_checked_before_dpkg(self):
        block = CODE[CODE.index("# --- cryptsetup-initramfs"):CODE.index("# --- initramfscfg")]
        self.assertIn('deb_ok "$T/tmp/$CI_DEB" "$CI_BYTES" "$CI_SHA256"', block)
        self.assertLess(block.index("deb_ok"), block.index('dpkg -i "/tmp/$CI_DEB"'))
        self.assertIn('[[ -n $got ]] || die "couldn\'t fetch $CI_DEB', block)
        self.assertIn('== "installed $CRYPTSETUP_VERSION" ]] ||', block)
        self.assertIn("hooks/cryptroot ]] || die", block)
        # The image lacks it: change 1 is what this ISO needs.
        self.assertIn("the image has cryptsetup-initramfs already", CODE)
        self.assertIn('[[ $(pkg_ver cryptsetup) == "$CRYPTSETUP_VERSION" ]]', CODE)

    def test_deb_ok(self):
        data = b"not really a deb\n" * 10
        f = self.tmpfile(data.decode())
        good = hashlib.sha256(data).hexdigest()
        n = len(data)
        self.assertEqual(self.out(f"deb_ok {f} {n} {good} && echo yes || echo no"), "yes\n")
        self.assertEqual(self.out(f"deb_ok {f} {n + 1} {good} && echo yes || echo no"), "no\n")
        self.assertEqual(self.out(f"deb_ok {f} {n} {'0' * 64} && echo yes || echo no"), "no\n")
        self.assertEqual(self.out(f"deb_ok /nonexistent {n} {good} && echo yes || echo no"), "no\n")


class Fix2Grub(Base):
    def test_image_file(self):
        self.assertEqual(hashlib.sha256(GRUB_IMAGE.encode()).hexdigest(), GRUB_IMAGE_SHA256)
        f = self.tmpfile(GRUB_IMAGE)
        self.assertEqual(self.out(f"grub_enable_cryptodisk {f}"), GRUB_IMAGE + "GRUB_ENABLE_CRYPTODISK=y\n")

    def test_existing_lines(self):
        for text, want in (("A=1\n#GRUB_ENABLE_CRYPTODISK=y\nB=2\n", "A=1\nGRUB_ENABLE_CRYPTODISK=y\nB=2\n"),
                           ("GRUB_ENABLE_CRYPTODISK=n\n", "GRUB_ENABLE_CRYPTODISK=y\n"),
                           ("  # GRUB_ENABLE_CRYPTODISK = y\nX=1\n", "GRUB_ENABLE_CRYPTODISK=y\nX=1\n"),
                           ("GRUB_ENABLE_CRYPTODISK=n\nGRUB_ENABLE_CRYPTODISK=n\n",
                            "GRUB_ENABLE_CRYPTODISK=y\nGRUB_ENABLE_CRYPTODISK=n\n"),
                           ("# GRUB_ENABLE_CRYPTODISKX=y\n", "# GRUB_ENABLE_CRYPTODISKX=y\nGRUB_ENABLE_CRYPTODISK=y\n")):
            f = self.tmpfile(text)
            self.assertEqual(self.out(f"grub_enable_cryptodisk {f}"), want, text)

    def test_statuses_checked(self):
        block = CODE[CODE.index("# --- pep-grub-tool"):CODE.index("# --- pep-cleanup-tool")]
        self.assertLess(block.index('grub_enable_cryptodisk "$GRUB_DEFAULTS"'), block.index("in_root grub-install"))
        self.assertRegex(block, r'in_root grub-install [^\n]*\\\n\s+>"\$W/grub-install.log" 2>&1 \|\| \{ [^}]*die "grub-install failed"; \}')
        self.assertRegex(block, r'in_root update-grub >"\$W/update-grub.log" 2>&1 \|\| \{ [^}]*die "update-grub failed"; \}')
        self.assertLess(block.index("in_root grub-install"), block.index("in_root update-grub"))
        # What GRUB needs to read /boot: cryptomount in grub.cfg and on the
        # ESP, EFI/BOOT/BOOTX64.EFI there.
        self.assertIn("has no cryptomount for the root's volume", block)
        self.assertIn("nothing on the ESP runs cryptomount", block)
        self.assertIn("grub-install put no EFI/BOOT/BOOTX64.EFI", block)
        self.assertIn('grep -qx GRUB_ENABLE_CRYPTODISK=y "$GRUB_DEFAULTS" || die', CODE)


class Fix3KeyFile(Base):
    def test_key_file_before_crypttab_and_initramfs(self):
        add = CODE.index("luksAddKey")
        self.assertLess(add, CODE.index('crypttab_text "$MAP" "$LUKS_UUID" /crypto_keyfile.bin "$CRYPTTAB_OPTIONS"'))
        self.assertLess(add, CODE.index("update-initramfs -k all -c -t"))
        self.assertLess(add, CODE.index("in_root update-initramfs -u -k all"))
        self.assertIn("[[ $(stat -c %s.%a \"$T/crypto_keyfile.bin\") == \"$KEYFILE_BYTES.600\" ]]", CODE)
        self.assertIn("in_root cryptsetup open --test-passphrase --key-file=/crypto_keyfile.bin", CODE)
        self.assertIn("hasn't two key slots", CODE)

    def test_initramfs_checked_last(self):
        tail = CODE[CODE.index("# --- update-initramfs -u -k all"):]
        for want in ("cryptroot/crypttab$", "etc/crypttab$", "crypto_keyfile\\.bin$", "sbin/cryptsetup$"):
            self.assertIn(want, tail)
        self.assertLess(CODE.index('apt_net "$INIT_PKG"'), CODE.index("in_root update-initramfs -u -k all"))


class Packages(Base):
    """The packages module's remove, as PMApt.remove runs it: the whole list
    (apt-get says "not installed, so not removed" of the names the image
    hasn't installed, live-config-systemd too, and exits 0), then autoremove;
    the run stops if the image has other names of the list installed, if the
    remove takes anything else, or if apt-get fails."""

    BLOCK = CODE[CODE.index("before=$(dpkg_state)", CODE.index("# --- packages")):
                 CODE.index("in_root apt-get --purge -q -y autoremove")]
    OTHERS = ["bash", "live-config-sysvinit", "sysvinit-core"]

    def run_block(self, before, after, rc=0):
        w = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, w)
        Path(w, "state").write_text("".join(f"{p}\n" for p in sorted(before)))
        Path(w, "after").write_text("".join(f"{p}\n" for p in sorted(after)))
        stubs = textwrap.dedent(f"""\
            W={w}
            PKG_REMOVE="{quoted("PKG_REMOVE")}"
            PKG_INSTALLED="{quoted("PKG_INSTALLED")}"
            dpkg_state() {{ LC_ALL=C sort "$W/state"; }}
            no_daemons() {{ :; }}
            in_root() {{ echo "$*" >>"$W/calls"; echo "Package 'live-config-systemd' is not installed, so not removed";
                         cp "$W/after" "$W/state"; return {rc}; }}
            """)
        code, out, err = self.sh(stubs + self.BLOCK + 'echo "done: $purged"\n')
        calls = Path(w, "calls").read_text() if Path(w, "calls").exists() else ""
        return code, out, err, calls

    def test_the_whole_list_and_only_the_installed_go(self):
        installed = quoted("PKG_INSTALLED").split()
        code, out, err, calls = self.run_block(installed + self.OTHERS, self.OTHERS)
        self.assertEqual(code, 0, err)
        self.assertEqual(calls, "apt-get --purge -q -y remove " + quoted("PKG_REMOVE") + "\n")
        self.assertIn("    Package 'live-config-systemd' is not installed, so not removed\n", out)
        self.assertIn("done: " + " ".join(installed) + "\n", out)

    def test_another_installed_name_stops(self):
        installed = quoted("PKG_INSTALLED").split() + ["calamares-settings-debian"]
        code, _, err, calls = self.run_block(installed + self.OTHERS, self.OTHERS)
        self.assertEqual(code, 1)
        self.assertIn("the image has \"calamares calamares-settings-debian live-boot", err)
        self.assertEqual(calls, "")

    def test_a_missing_installed_name_stops(self):
        installed = quoted("PKG_INSTALLED").split()[1:]
        code, _, err, _ = self.run_block(installed + self.OTHERS, self.OTHERS)
        self.assertEqual(code, 1)
        self.assertIn("of packages.conf's remove list, the image has", err)

    def test_the_remove_taking_more_stops(self):
        installed = quoted("PKG_INSTALLED").split()
        code, _, err, _ = self.run_block(installed + self.OTHERS, ["bash"])
        self.assertEqual(code, 1)
        self.assertIn("the packages module's remove took \"calamares live-boot", err)

    def test_apt_failing_stops(self):
        installed = quoted("PKG_INSTALLED").split()
        code, out, err, _ = self.run_block(installed + self.OTHERS, self.OTHERS, rc=100)
        self.assertEqual(code, 1)
        self.assertIn("the packages module's remove failed", err)

    def test_nothing_filtered(self):
        self.assertNotIn("apt-cache", CODE)
        self.assertNotIn("PKG_UNKNOWN", TEXT)
        self.assertLess(CODE.index("in_root apt-get --purge -q -y remove $PKG_REMOVE"),
                        CODE.index("in_root apt-get --purge -q -y autoremove"))

    def test_runit_must_go_in(self):
        self.assertIn('grep -qx "$INIT_PKG" <<<"$after" || die', CODE)
        self.assertIn("! grep -qx sysvinit-core <<<\"$after\" || die", CODE)
        # apt_net: the image's lists first, then apt-get update, the image's
        # lists put back.
        fn = function("apt_net")
        self.assertLess(fn.index("apt-get -q -y install"), fn.index("apt-get -q update"))
        self.assertIn('cp -a "$W/apt-lists" "$T/var/lib/apt/lists"', fn)


class RunitEnable(Base):
    """runit_enable: the runit-helper postinst calls the policy-rc.d denied
    (it returns before linking the service into
    /etc/runit/runsvdir/default: the third rehearsal booted with no sshd),
    run again as dpkg's configure ran them, then trigger_sv setup and
    upgrade.  The packages' own lines, as Devuan 6's postinsts have them."""

    POSTINSTS = {
        "runit": ["    NAME='default-syslog' ENABLE='yes' ONUPGRADE='nostop' /usr/lib/runit-helper/runit-helper postinst \"$@\""],
        "getty-run": [f"    NAME='getty-{t}' ENABLE='{e}' ONUPGRADE='nostop' /usr/lib/runit-helper/runit-helper postinst \"$@\""
                      for t, e in (("tty1", "yes"), ("tty2", "yes"), ("ttyS0", "yes"), ("hvc0", "no"))],
        "openssh-server": ["    NAME='ssh' ENABLE='yes' ONUPGRADE='restart' /usr/lib/runit-helper/runit-helper postinst \"$@\""],
    }
    GUARD = ("if  [ ! -e /usr/lib/runit-helper/runit-helper ]; then\n"
             "    echo \"warning: can't find runit-helper, postinst action skipped!\"\nfi\n"
             "if [ -z \"${DPKG_ROOT:-}\" ] && [ -x /usr/lib/runit-helper/runit-helper ]; then\n")

    def run_enable(self, pkgs, link=True, extra=None, prep=""):
        t = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, t)
        info = Path(t, "var/lib/dpkg/info")
        info.mkdir(parents=True)
        for p, lines in {**self.POSTINSTS, **(extra or {})}.items():
            info.joinpath(f"{p}.postinst").write_text(
                "#!/bin/sh\nset -e\n" + "".join(self.GUARD + line + "\nfi\n" for line in lines))
        Path(t, "etc/runit/runsvdir/default").mkdir(parents=True)
        Path(t, "lib/runit").mkdir(parents=True)
        exe(Path(t, "lib/runit/trigger_sv"), "#!/bin/sh\n")
        Path(t, "run").mkdir()
        # in_root: records each call; runit-helper's postinst links an
        # ENABLE=yes service (unless link is off).
        stubs = textwrap.dedent(f"""\
            T={t} W={t} LINK={1 if link else 0}
            in_root() {{
                echo "$*" >>"$W/calls"
                if [[ $* == *"runit-helper postinst configure" && $LINK == 1 ]]; then
                    local name=${{1#NAME=}} enable=${{2#ENABLE=}}
                    [[ $enable != yes || -e $T/etc/runit/runsvdir/default/$name ]] ||
                        ln -s "/etc/sv/$name" "$T/etc/runit/runsvdir/default/$name"
                fi
            }}
            """)
        body = stubs + prep + function("runit_enable") + f"runit_enable {' '.join(pkgs)}\n"
        script = "set -euo pipefail\n" + function("die") + \
            re.search(r"^q=\"'\"\nRUNIT_HELPER_RE=.*\nunset q\n", TEXT, re.M).group(0) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        calls = Path(t, "calls").read_text() if Path(t, "calls").exists() else ""
        return r.returncode, r.stdout, r.stderr, calls, t

    def test_reruns_each_call_as_configure(self):
        code, out, err, calls, t = self.run_enable(["getty-run", "runit", "runit-helper", "runit-init"])
        self.assertEqual(code, 0, err)
        want = [f"NAME={n} ENABLE={e} ONUPGRADE=nostop /usr/lib/runit-helper/runit-helper postinst configure"
                for n, e in (("getty-tty1", "yes"), ("getty-tty2", "yes"), ("getty-ttyS0", "yes"), ("getty-hvc0", "no"),
                             ("default-syslog", "yes"))]
        want += ["/lib/runit/trigger_sv setup", "/lib/runit/trigger_sv upgrade"]
        self.assertEqual(calls.splitlines(), want)
        self.assertIn("runit-helper again, no policy-rc.d: getty-tty1 getty-tty2 getty-ttyS0 default-syslog in /etc/runit/runsvdir/default", out)
        self.assertEqual(sorted(os.listdir(Path(t, "etc/runit/runsvdir/default"))),
                         ["default-syslog", "getty-tty1", "getty-tty2", "getty-ttyS0"])

    def test_ssh_linked(self):
        code, out, err, calls, t = self.run_enable(["openssh-server"])
        self.assertEqual(code, 0, err)
        self.assertEqual(calls.splitlines()[0],
                         "NAME=ssh ENABLE=yes ONUPGRADE=restart /usr/lib/runit-helper/runit-helper postinst configure")
        self.assertEqual(os.readlink(Path(t, "etc/runit/runsvdir/default/ssh")), "/etc/sv/ssh")

    def test_no_postinst_or_no_call(self):
        code, out, err, calls, _ = self.run_enable(["sysuser-helper", "runit-init"], extra={"runit-init": []})
        self.assertEqual(code, 0, err)
        self.assertIn("runit-helper again, no policy-rc.d: nothing in", out)
        self.assertEqual(calls.splitlines(), ["/lib/runit/trigger_sv setup", "/lib/runit/trigger_sv upgrade"])

    def test_unlinked_service_stops(self):
        code, _, err, _, _ = self.run_enable(["openssh-server"], link=False)
        self.assertEqual(code, 1)
        self.assertIn("runit-helper didn't link ssh (openssh-server) into /etc/runit/runsvdir/default", err)

    def test_policy_still_there_stops(self):
        code, _, err, calls, _ = self.run_enable(["openssh-server"], prep='mkdir -p "$T/usr/sbin"; touch "$T/usr/sbin/policy-rc.d"\n')
        self.assertEqual(code, 1)
        self.assertIn("the policy-rc.d is still there", err)
        self.assertEqual(calls, "")

    def test_runit_running_stops(self):
        # runit-helper and trigger_sv would start services, in the chroot.
        code, _, err, calls, _ = self.run_enable(["openssh-server"], prep='touch "$T/run/runit.stopit"\n')
        self.assertEqual(code, 1)
        self.assertIn("runit.stopit", err)
        self.assertEqual(calls, "")

    def test_unknown_call_stops(self):
        code, _, err, _, _ = self.run_enable(["foo"], extra={
            "foo": ["    NAME=\"foo\" ENABLE=yes /usr/lib/runit-helper/runit-helper postinst \"$@\""]})
        self.assertEqual(code, 1)
        self.assertIn("foo's postinst calls runit-helper postinst in a way this script doesn't know", err)

    def test_after_each_policy_install(self):
        # After the policy-rc.d is gone, for the packages each install brought.
        pk = CODE[CODE.index("# --- packages"):CODE.index("# --- update-initramfs -u -k all")]
        self.assertLess(pk.index('apt_net "$INIT_PKG"'), pk.index("daemons_back"))
        self.assertLess(pk.index("daemons_back"), pk.index("runit_enable $pkgs_in"))
        ssh = CODE[CODE.index("# --- BackShot1's SSH"):CODE.index('step "tidying and checking"')]
        self.assertLess(ssh.index('apt_net "${extra[@]}"'), ssh.index("daemons_back"))
        self.assertLess(ssh.index("daemons_back"), ssh.index("runit_enable $pkgs_in"))
        self.assertLess(ssh.index("runit_enable $pkgs_in"), ssh.index("nothing starts ssh at boot"))
        # The cryptsetup-initramfs .deb has no runit service.
        self.assertEqual(CODE.count("runit_enable $pkgs_in"), 2)

    def test_ssh_must_be_linked(self):
        ssh = CODE[CODE.index("# --- BackShot1's SSH"):CODE.index('step "tidying and checking"')]
        self.assertIn('$(readlink "$T/etc/runit/runsvdir/default/ssh") == /etc/sv/ssh', ssh)
        # rc2.d's S..ssh isn't enough: runit-default skips a service with an
        # /etc/sv directory and no link.
        self.assertNotIn("etc/rc2.d/S[0-9][0-9]", ssh)


class Change4Sudoers(unittest.TestCase):
    def test_both_names_removed(self):
        block = CODE[CODE.index("# --- pep-cleanup-tool"):CODE.index("# --- packages")]
        self.assertIn("etc/sudoers.d/pep-live", block)
        self.assertIn('rm -f "$T/etc/sudoers.d/99-pep-live"', block)
        self.assertIn("etc/polkit-1/rules.d/10-calamares.rules", block)
        self.assertIn("usr/share/applications/install-peppermint.desktop", block)


class DevBound(unittest.TestCase):
    def test_dev_bound_from_the_mount_step(self):
        block = CODE[CODE.index("# --- mount"):CODE.index("# --- unpackfs")]
        self.assertIn('mount --bind /dev "$T/dev"', block)
        self.assertIn('mount --bind /dev/pts "$T/dev/pts"', block)
        self.assertNotIn("efivarfs", block)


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
        for total in (83886080, 1000215216, 1000215215):
            got = self.out(f"layout_sfdisk 512 {total}").splitlines()
            self.assertEqual(got, self.want(512, total))
            m = re.search(r"start=(\d+), size=(\d+)", got[2])
            end = int(m.group(1)) + int(m.group(2)) - 1
            self.assertEqual(end, total - 67)
            self.assertLessEqual(end, total - 34, "inside GPT's last usable sector")
        self.assertEqual(self.out("layout_sfdisk 512 83886080").splitlines()[1:], [
            'start=4096, size=614400, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="EFI"',
            'start=618496, size=83267518, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="root"'])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096 10485760").splitlines(), self.want(4096, 10485760))

    def test_rehearsal_checks_the_esp(self):
        # ESPP: nvme0n1p1 in a rehearsal, vda1 in a guest's install (Guest below).
        self.assertIn('/sys/class/block/\'"$ESPP"\'/start)" = 4096', QTEXT)
        self.assertIn('/sys/class/block/\'"$ESPP"\'/size)" = 614400', QTEXT)
        self.assertNotIn("nvme0n1p", QTEXT)


class EspFilesCheck(unittest.TestCase):
    """The rehearsal's "the ESP: EFI/BOOT/..." check, run on a fake ESP.
    Rehearsal 4 failed it on a right ESP: `find /boot/efi -maxdepth 1 -iname
    efi` matched /boot/efi itself first."""

    @staticmethod
    def command():
        m = re.search(r'check "the ESP: EFI/BOOT/BOOTX64\.EFI[^"]*" \\\n\s*on root \'([^\']*)\'', QTEXT)
        assert m, "no ESP files check in peppermint-bootstrap-qemu.sh"
        return m.group(1)

    def run_on(self, files, dirs=()):
        with tempfile.TemporaryDirectory() as d:
            esp = Path(d) / "boot" / "efi"
            for f in files:
                (esp / f).parent.mkdir(parents=True, exist_ok=True)
                (esp / f).write_bytes(b"x")
            for e in dirs:
                (esp / e).mkdir(parents=True, exist_ok=True)
            cmd = self.command()
            self.assertIn("/boot/efi ", cmd)
            r = subprocess.run([BASH, "-c", cmd.replace("/boot/efi ", f"{esp} ")], capture_output=True, text=True,
                               timeout=30)
            return r.returncode

    # Rehearsal 4's ESP, as find listed it.
    REAL = ["EFI/BOOT/BOOTX64.CSV", "EFI/BOOT/BOOTX64.EFI", "EFI/BOOT/grub.cfg", "EFI/BOOT/grubx64.efi",
            "EFI/BOOT/mmx64.efi"]

    def test_the_real_layout_passes(self):
        self.assertEqual(self.run_on(self.REAL), 0)

    def test_the_start_point_is_not_its_own_match(self):
        self.assertIn("find /boot/efi -mindepth 1 -maxdepth 1 -iname efi", self.command())

    def test_another_directory_in_efi_fails(self):
        self.assertNotEqual(self.run_on(self.REAL, dirs=["EFI/debian"]), 0)
        self.assertNotEqual(self.run_on(self.REAL + ["EFI/debian/shimx64.efi"]), 0)

    def test_a_missing_loader_fails(self):
        self.assertNotEqual(self.run_on([f for f in self.REAL if f != "EFI/BOOT/grubx64.efi"]), 0)
        self.assertNotEqual(self.run_on([f for f in self.REAL if f != "EFI/BOOT/BOOTX64.EFI"]), 0)
        self.assertNotEqual(self.run_on([]), 0)
        self.assertNotEqual(self.run_on(["BOOT/BOOTX64.EFI", "BOOT/grubx64.efi"]), 0)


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
        self.assertEqual(self.out(f"crypttab_line {MAP} UUID={UUID} /crypto_keyfile.bin {OPTIONS}"),
                         crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", OPTIONS) + "\n")

    def fstab(self, ssd):
        lines = [fstab_py("UUID=ABCD-1234", "/boot/efi", "vfat", "defaults", 2),
                 fstab_py(f"/dev/mapper/{MAP}", "/", "ext4", "defaults", 1)]
        if ssd == "yes":
            lines.append(fstab_py("tmpfs", "/tmp", "tmpfs", "defaults,noatime,mode=1777", 0))
        self.assertEqual(self.out(f"fstab_text ABCD-1234 {MAP} {ssd}"),
                         FSTAB_HEADER + "\n" + "".join(line + "\n" for line in lines))

    def test_fstab_ssd(self):
        self.fstab("yes")

    def test_fstab_hard_disk(self):
        self.fstab("no")

    def installed(self):
        return self.out(f"crypttab_text {MAP} {UUID} /crypto_keyfile.bin {OPTIONS}")

    def test_crypttab(self):
        self.assertEqual(self.installed(),
                         CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", OPTIONS) + "\n")

    def test_rehearsal_crypttab_pattern(self):
        line = self.installed().splitlines()[-1]
        r = subprocess.run([BASH, "-c", function("want_crypttab", QTEXT) + f"want_crypttab {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertRegex(line, r.stdout.strip())
        self.assertNotRegex(crypttab_py(MAP, "UUID=" + UUID, "none", OPTIONS), r.stdout.strip())


LOCALE_GEN = """# This file lists locales that you wish to have built. You can find a list
# of valid supported locales at /usr/share/i18n/SUPPORTED, and you can add
# user defined locales to /usr/local/share/i18n/SUPPORTED. If you change
# this file, you need to rerun locale-gen.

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

    def test_locale_conf(self):
        keys = ["LANG", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_MONETARY", "LC_NAME",
                "LC_NUMERIC", "LC_PAPER", "LC_TELEPHONE", "LC_TIME"]
        self.assertEqual(self.out("locale_conf_text en_US.UTF-8"), "".join(f"{k}=en_US.UTF-8\n" for k in keys))

    def test_keyboard_default(self):
        self.assertEqual(self.out("keyboard_default_text pc105 us"),
                         "# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n"
                         'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n')

    def test_vconsole(self):
        self.assertEqual(self.out("vconsole_rewrite /nonexistent/vconsole.conf us"), "KEYMAP=us\n")
        f = self.tmpfile("FONT=ter-v16n\n  KEYMAP=de\n")
        self.assertEqual(self.out(f"vconsole_rewrite {f} us"), "FONT=ter-v16n\nKEYMAP=us\n")

    def test_x11_keyboard(self):
        self.assertIn('        Option "XkbLayout" "us"\n', self.out("x11_keyboard_text us ''"))

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text peptest"),
                         "# Standard host addresses\n127.0.0.1  localhost\n::1        localhost ip6-localhost ip6-loopback\n"
                         "ff02::1    ip6-allnodes\nff02::2    ip6-allrouters\n# This host address\n127.0.1.1  peptest\n")


# The image's /etc/lightdm/lightdm.conf, shortened, as the module's two seds
# leave it: its [Seat:*] block's commented defaults, and the live session's
# own [Seat:*] at the end (autologin of pep-live).
LIGHTDM = """[LightDM]
#start-default-seat=true

[Seat:*]
greeter-session=lightdm-greeter
user-session=xfce
#autologin-guest=false
#autologin-user=
#autologin-user-timeout=0
#autologin-session=

[XDMCPServer]
#enabled=false

[Seat:*]
autologin-user=pep-live
autologin-session=xfce
greeter-session=lightdm-greeter

"""


class Lightdm(Base):
    def set_autologin_py(self, text):
        """DMlightdm.set_autologin, autologin off."""
        lines = text.splitlines(True)
        out = []
        if "[Seat:*]" not in lines and "[SeatDefaults]" not in lines:
            out.append("[Seat:*]\n")
        for line in lines:
            out.append("#autologin-user=\n" if "autologin-user=" in line else line)
        return "".join(out)

    def test_autologin_off(self):
        f = self.tmpfile(LIGHTDM)
        got = self.out(f"lightdm_autologin_off {f}")
        self.assertEqual(got, self.set_autologin_py(LIGHTDM))
        self.assertTrue(got.startswith("[Seat:*]\n[LightDM]\n"))
        self.assertNotIn("autologin-user=pep-live", got)
        self.assertNotRegex(got, r"(?m)^autologin-user=")

    def test_last_line_seat(self):
        for text in ("[LightDM]\n[Seat:*]", "x=1\n[SeatDefaults]", "[Seat:*]\n", "autologin-user=bob"):
            f = self.tmpfile(text)
            self.assertEqual(self.out(f"lightdm_autologin_off {f}"), self.set_autologin_py(text), text)


SETTINGS = """---
modules-search: [ local ]
instances:
- id: packages
  module: netinstall
  config: netinstall-packages.conf
sequence:
- show:
  - welcome
  - locale
  - keyboard
  - partition
  - netinstall@packages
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
  - initramfscfg
  - initramfs
  - pep-grub-tool
  - pep-cleanup-tool
  - packages
  - luksbootkeyfile
  - luksopenswaphookcfg
  - plymouthcfg
  - shellprocess
  - umount
- show:
  - finished
branding: peppermint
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
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("peppermint-bootstrap:", ""))


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_shellcheck(self):
        sc = shutil.which("shellcheck")
        if not sc:
            self.skipTest("no shellcheck")
        r = subprocess.run([sc, "-S", "warning", str(SCRIPT), str(QEMU)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: peppermint-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_wants_absolute_paths(self):
        # cmp-run.sh runs it from ~/backotter-work.
        with tempfile.TemporaryDirectory() as t:
            r = subprocess.run([BASH, str(QEMU), "test.img", "/x/p.iso", t], capture_output=True, text=True, timeout=30)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("take absolute paths", r.stderr)
            self.assertEqual(os.listdir(t), [])
        self.assertIn('HERE=$(cd "$(dirname "$0")" && pwd)', QTEXT)
        self.assertIn('W=$(cd "$W" && pwd)', QTEXT)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/peppermint", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("peppermint-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-PEPPERMINT-INSTALL-OK", QTEXT)
        self.assertIn("BKO-PEPPERMINT-INSTALL-OK", TEXT)
        self.assertIn("KVER=" + pinned("KVER"), QTEXT)
        self.assertIn("IMAGE_MACHINE_ID=" + pinned("IMAGE_MACHINE_ID"), QTEXT)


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
        self.assertIn('tran=$(lsblk -dno TRAN "$DISK") || die', TEXT)
        self.assertNotIn('[[ $(lsblk -dno TRAN', TEXT)
        self.assertIn('local s=${1%%\\[*}', TEXT)
        self.assertIn("is a USB disk", TEXT)
        self.assertIn('on_disk "$src" "the stick"', TEXT)
        self.assertIn("not exactly one disk has serial $SERIAL", TEXT)
        self.assertIn("lsblk -dnrpo NAME,TYPE,SERIAL", TEXT)

    def test_on_disk(self):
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
        files, dirs = write_lists()
        for f in ("root/.ssh/authorized_keys", "etc/ssh/sshd_config.d/10-backshot1.conf", "etc/fstab", "etc/crypttab",
                  "usr/sbin/policy-rc.d", "etc/lightdm/lightdm.conf", "usr/share/initramfs-tools/hooks/encrypt_hook",
                  "etc/default/grub", "root/tester-password", "etc/default/locale", "etc/timezone"):
            self.assertIn(f, files)
        for d in ("etc", "etc/ssh", "etc/default", "root/.ssh", "tmp", "var/lib/apt", "var/lib/apt/lists",
                  "var/lib/urandom", "var/lib/systemd", "var/lib/dbus", "etc/sudoers.d", "etc/polkit-1/rules.d",
                  "usr/share/applications"):
            self.assertIn(d, dirs)
        self.assertIn('realpath -m -- "$T/$f"', TEXT)
        checks = [m.start() for m in re.finditer(r"^check_writes$", TEXT, re.M)]
        self.assertEqual(len(checks), 4)
        # Again after each run of the image's own packages' scripts.
        for after in ('dpkg -i "/tmp/$CI_DEB"', 'apt_net "$INIT_PKG"', 'apt_net "${extra[@]}"'):
            i = TEXT.index(after)
            self.assertTrue(any(c > i for c in checks), after)

    def test_only_outside_writes_listed(self):
        """What only the target's own tools write is not checked from
        outside: the image's /etc/localtime is an absolute link to its
        zoneinfo (the first rehearsal stopped there)."""
        files, dirs = write_lists()
        for f in ("etc/localtime", "crypto_keyfile.bin", "boot/efi/EFI", "boot/grub", "boot/grub/grub.cfg"):
            self.assertNotIn(f, files + dirs)
        self.assertIn('in_root ln -s -f "/usr/share/zoneinfo/$TZONE" /etc/localtime', CODE)
        self.assertNotIn("$T/etc/localtime", CODE)
        self.assertIn("in_root dd if=/dev/urandom of=/crypto_keyfile.bin", CODE)
        # Each entry is written from outside: by a redirect, cp, install,
        # mkdir, the live root's sed, or cat after a rewrite.
        code = "\n".join(l for l in CODE.splitlines() if not l.lstrip().startswith("#"))
        for f in files:
            self.assertTrue(re.search(rf'(>|cp .*|install .*|sed -i .*)"\$(T|TL)/{re.escape(f)}"', code)
                            or (f == "etc/default/grub" and '>"$GRUB_DEFAULTS"' in code), f)

    def test_outside_writes_all_checked(self):
        """Every file this shell writes into the target is in WRITE_FILES;
        every one it removes (and may make anew) has its directory in
        WRITE_DIRS, and isn't in WRITE_FILES (the link is removed, not
        followed)."""
        files, dirs = write_lists()
        code = "\n".join(l for l in CODE.splitlines() if not l.lstrip().startswith("#"))
        written = set(re.findall(r'>\s*"\$T/([^"$]+)"', code))
        written |= set(re.findall(r'^\s*(?:cp|install)\b(?!.* -d ).* "\$T/([^"$]+)"$', code, re.M))
        written |= set(re.findall(r'live sed -i .* "\$TL/([^"$]+)"$', code, re.M))
        self.assertGreaterEqual(len(written), 15)
        made = set(re.findall(r'(?:install -d|mkdir -p) (?:-m \d+ )?"\$T/([^"$]+)"', code))
        for d in ("root/.ssh", "etc/ssh/sshd_config.d", "etc/X11/xorg.conf.d"):
            self.assertIn(d, made)
        for d in made - {"boot/efi", "dev", "dev/pts", "proc", "run", "sys"}:
            self.assertIn(d, dirs, d)
        for f in written:
            if f.endswith("/"):
                self.assertIn(f.rstrip("/"), dirs, f)
            elif f in ("etc/resolv.conf", "etc/ssh/ssh_host_ed25519_key", "etc/ssh/ssh_host_ed25519_key.pub"):
                continue
            elif f == "var/lib/apt/lists":
                self.assertIn(f, dirs)  # put back whole (apt_net)
            else:
                self.assertIn(f, files, f)
        removed = set(re.findall(r'rm -f "\$T/([^"]+)"', code)) | set(re.findall(r'rm -f "\$T"/([^ \n]+)', code))
        removed |= {"var/lib/urandom/random-seed", "var/lib/systemd/random-seed", "var/lib/dbus/machine-id",
                    "etc/sudoers.d/pep-live", "etc/polkit-1/rules.d/10-calamares.rules",
                    "usr/share/applications/install-peppermint.desktop"}
        for f in ("etc/resolv.conf", "tmp/$CI_DEB", "etc/sudoers.d/99-pep-live", "etc/ssh/ssh_host_*"):
            self.assertIn(f, removed)
        for f in removed:
            if f in ("$e", "$f"):
                continue
            d = f.rsplit("/", 1)[0] if "/" in f else ""
            self.assertIn(d, dirs, f)
            if f != "usr/sbin/policy-rc.d":
                self.assertNotIn(f, files, f)
        self.assertIn('for e in $ENTROPY_FILES var/lib/dbus/machine-id; do rm -f "$T/$e"; done', code)
        self.assertIn("rm -rf \"$T/var/lib/apt/lists\"", code)
        for f in ("etc/resolv.conf", "etc/ssh/ssh_host_ed25519_key", "etc/ssh/ssh_host_ed25519_key.pub"):
            self.assertLess(code.index(f'rm -f "$T/{f}"' if f == "etc/resolv.conf" else 'rm -f "$T"/etc/ssh/ssh_host_*'),
                            code.index(f'"$T/{f}"\n' if f != "etc/resolv.conf" else 'cp -L /etc/resolv.conf "$T/etc/resolv.conf"'), f)

    def test_check_writes(self):
        """check_writes on a fake target, as the image has it (absolute
        links where only the target's tools write, or where this shell
        removes the link first) and with links that would send a write out."""
        if subprocess.run(["realpath", "-m", "--", "/nonexistent/x/y"], capture_output=True).returncode != 0:
            self.skipTest("no GNU realpath -m")
        start = TEXT.index('TR=$(realpath "$T")\n')
        snippet = TEXT[start:TEXT.index("\n}\n", TEXT.index("check_writes() {", start)) + 3]
        with tempfile.TemporaryDirectory() as t:
            t = os.path.realpath(t)

            def run(links):
                target = Path(t, "live", "tmp", "calamares-root-x")
                if target.parent.parent.exists():
                    shutil.rmtree(target.parent.parent)
                for d in ("etc/default", "etc/sudoers.d", "etc/lightdm", "etc/ssh", "var/lib/dbus", "tmp", "root",
                          "usr/share/applications", "usr/share/zoneinfo/Etc", "etc/polkit-1/rules.d"):
                    (target / d).mkdir(parents=True, exist_ok=True)
                Path(target, "etc/locale.conf").write_text("LANG=C\n")
                Path(target, "etc/hostname").write_text("x\n")
                Path(target, "etc/sudoers.d/99-pep-live").write_text("x\n")
                # The image's own links.
                os.symlink("../locale.conf", target / "etc/default/locale")
                os.symlink("/usr/share/zoneinfo/Etc/UTC", target / "etc/localtime")
                os.symlink("/usr/share/xgreeters/x.desktop", target / "etc/alternatives-x")
                for p, to in links.items():
                    q = target / p
                    if q.is_symlink() or q.is_file():
                        q.unlink()
                    elif q.is_dir():
                        shutil.rmtree(q)
                    q.parent.mkdir(parents=True, exist_ok=True)
                    os.symlink(to, q)
                r = subprocess.run([BASH, "-c", "set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n"
                                    f"T={target}\nCI_DEB=c.deb\n{snippet}check_writes; echo fine"],
                                   capture_output=True, text=True, timeout=30, env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"})
                return r.returncode, r.stdout

            # As the image has it, and links outside where only the target's
            # tools write or where the link itself is removed first.
            for links in ({}, {"etc/resolv.conf": "/run/resolvconf/resolv.conf"},
                          {"var/lib/dbus/machine-id": "/etc/machine-id"}, {"crypto_keyfile.bin": "/crypto_keyfile.bin"},
                          {"etc/sudoers.d/99-pep-live": "/etc/sudoers.d/99-pep-live"},
                          {"tmp/c.deb": "/tmp/c.deb"}, {"etc/ssh/ssh_host_ed25519_key": "/etc/ssh/ssh_host_ed25519_key"},
                          {"boot/grub": "/boot/grub"}, {"etc/locale.conf": "../usr/lib/locale.conf"}):
                rc, out = run(links)
                self.assertEqual((rc, "fine" in out), (0, True), (links, out))
            # A write through these would leave the target.
            for links, what in (({"etc/hostname": "/etc/hostname"}, "/etc/hostname"),
                                ({"etc/fstab": "../../../../../etc/fstab"}, "/etc/fstab"),
                                ({"etc/sudoers.d": "/etc/sudoers.d"}, "/etc/sudoers.d"),
                                ({"usr/share/applications": "/usr/share/applications"}, "/usr/share/applications"),
                                ({"var/lib/urandom": "/var/lib/urandom"}, "/var/lib/urandom"),
                                ({"etc/locale.conf": "/etc/locale.conf"}, "/etc/locale.conf"),
                                ({"etc/lightdm/lightdm.conf": "/etc/lightdm/lightdm.conf"}, "/etc/lightdm/lightdm.conf"),
                                ({"root": "/root"}, "/root"),
                                ({"var/lib/apt/lists": "/var/lib/apt/lists"}, "/var/lib/apt/lists")):
                rc, out = run(links)
                self.assertEqual(rc, 1, (links, out))
                self.assertRegex(out, rf"^die: the image's {re.escape(what)}(/\S*)? resolves to /\S+, outside the target$")
                self.assertNotIn(t, out.split(" resolves to ")[1])

    def test_rehearsal_passphrase_never_on_a_command_line(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn('$(cat "$PASS")', code)
        self.assertNotRegex(code, r"\$\(<\s*\"?\$PASS")

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        self.assertEqual(port, "2981")
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)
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

    def test_ssh_linked_under_runit(self):
        booted = function("booted", QTEXT)
        self.assertIn("test \"$(readlink /etc/runit/runsvdir/default/ssh)\" = /etc/sv/ssh", booted)

    def test_no_ssh_says_how_far_the_console_got(self):
        # Both boots' FAILs say what the serial console showed.
        self.assertIn("$(no_ssh peppermint)", QTEXT)
        self.assertIn("$(no_ssh peppermint-nodrive)", QTEXT)
        fn = function("no_ssh", QTEXT)
        with tempfile.TemporaryDirectory() as w:
            def say(console):
                Path(w, "console-x.log").write_bytes(console)
                r = subprocess.run([BASH, "-c", fn + 'no_ssh x'], capture_output=True, text=True, env={"W": w, "PATH": os.environ["PATH"]})
                self.assertEqual(r.returncode, 0, r.stderr)
                return r.stdout
            grub = b"Enter passphrase for hd1,gpt2 (92959d64):\r\nAttempting to decrypt master key...\r\nSlot 0 opened\r\n\x1b[0m\x1b[2J"
            self.assertIn("runit's stage 2 ran", say(grub + b"\r\nPeppermint GNU/Linux peptest ttyS0\r\n\r\npeptest login: "))
            self.assertIn("GRUB opened the volume, then no login prompt", say(grub))
            self.assertIn("GRUB never opened the volume", say(b"Enter passphrase for hd1,gpt2 (92959d64):\r\n"))

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)

    def test_three_boots(self):
        for want in ("vm rescue rescue", "vm peppermint drive typed", "vm peppermint-nodrive - typed", "vm peppermint - typed",
                     "adopt peppermint\n", "bs1-verify --unlock", "UNLOCK=attended", "no_leak /etc /root /var/log /boot",
                     "console-boot.py", "enter passphrase for"):
            self.assertIn(want, QTEXT)
        self.assertNotIn("UNLOCK=drive", QTEXT)
        self.assertNotIn("type-luks-passphrase.py", QTEXT)
        # Four vm lines: the peppermint boot's is "- typed" in a guest's install (Guest below).
        self.assertEqual(len(re.findall(r"^\s*vm \S+", QTEXT, re.M)), 4)
        self.assertTrue((TESTVM / "console-boot.py").is_file())

    def test_runit_not_systemd_on_the_installed_disk(self):
        # The rescue is systemd; the installed system is runit.
        after = QTEXT[QTEXT.index("BS1=$B/backshot1"):]
        self.assertNotIn("systemctl", after)
        self.assertIn("PID 1 is runit", after)
        self.assertIn("vm_off root 'poweroff'", after)

    def test_no_nvram_entry(self):
        self.assertIn("made no NVRAM entry", QTEXT)
        self.assertIn('FW_DISK=nvme FW_WHAT="the NVMe\'s"', QTEXT)
        self.assertIn("$FW_WHAT removable path (no Peppermint entry)", QTEXT)
        self.assertIn("efivarfs", QTEXT)

    def test_secure_boot_firmware_empty_store(self):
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
        self.assertIn("GRUB asks for the passphrase of", (BS1 / "bs1-common").read_text())
        shtools.attended_cycle(self, BS1 / "backshot1")

    def test_vm_typed_wraps_qemu_in_console_boot(self):
        with tempfile.TemporaryDirectory() as t:
            b = Path(t, "bin")
            b.mkdir()
            log = Path(t, "argv")
            exe(b / "python3", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{log}\n")
            exe(b / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' qemu \"$@\" >{log}\n")
            head = re.search(r"^SERIAL=BKOPEPTEST.*?^KD=.*?\n", QTEXT, re.M | re.S).group(0)
            for args, wrapped in (("peppermint drive typed", True), ("rescue rescue", False),
                                  ("peppermint-nodrive - typed", True)):
                log.unlink(missing_ok=True)
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={t} OVMF=/o PORT=2981 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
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
                self.assertIn("nvme,drive=internal,serial=BKOPEPTEST", drives)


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
    """bs1-luks's luks_adopt on a fake Peppermint (Devuan) as
    peppermint-bootstrap.sh leaves it: runit, initramfs-tools, the root's
    LUKS1 volume luks-UUID opened by cryptroot with /crypto_keyfile.bin
    (crypttab's key field, as the fstab module writes it), GRUB's /boot
    inside it (GRUB_ENABLE_CRYPTODISK=y), no cryptdevice= on the command
    line.  GRUB's prompt makes the install family A: nothing is changed, the
    record says why.  grub_luks_boot stands in as the volume;
    grub_luks_reason is bs1-common's."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="pep-adopt-"))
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
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/boot/vmlinuz-{pinned('KVER')} root=/dev/mapper/{MAP} ro quiet splash\n")
        fns = "".join(function(f) for f in ("crypttab_line", "crypttab_text", "grub_enable_cryptodisk"))
        script = (fns + f'crypttab_text {MAP} {UUID} /crypto_keyfile.bin {OPTIONS} >"$1/crypttab"\n'
                  'grub_enable_cryptodisk "$1/grub.in" >"$1/etc/default/grub"\n')
        (t / "grub.in").write_text(GRUB_IMAGE)
        r = subprocess.run([BASH, "-c", script, "x", str(t)], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.tab = (t / "crypttab").read_text()
        self.assertIn(" /crypto_keyfile.bin luks,keyscript=/bin/cat\n", self.tab)
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sdb1 ;; FSTYPE) echo xfs ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho mybig512\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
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
            here="{self.here}" init=runit BACKUP_LABEL=mybig512 INTERNAL_SERIAL=BKOPEPTEST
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
        out = self.adopt()
        self.assertIn("A: GRUB asks for the passphrase of " + MAP, out)
        self.assertEqual((t / "crypttab").read_text(), self.tab)
        self.assertFalse((t / "remakes").exists())


class MachineId(unittest.TestCase):
    # The machineid block on a fake target holding what the image has: no
    # /etc/machine-id, a regular /var/lib/dbus/machine-id with the ISO's
    # fixed ID, /var/lib/systemd/random-seed, no /var/lib/urandom.
    # dbus-uuidgen --ensure makes an ID only where there is none.
    UUIDGEN = 'f=${1#--ensure=}; [[ -s $T$f ]] || echo 0123456789abcdef0123456789abcdef >"$T$f"'

    def run_block(self, t, gen=UUIDGEN):
        block = TEXT[TEXT.index("# --- machineid"):TEXT.index("# --- luksbootkeyfile")]
        script = textwrap.dedent(f"""\
            set -euo pipefail
            umask 022
            T={t}/target TL={t}/target IMAGE_MACHINE_ID={pinned('IMAGE_MACHINE_ID')}
            die() {{ echo "DIE: $*"; exit 1; }}
            step() {{ :; }}
            uuidgen() {{ {gen}; }}
            in_root() {{ [[ $1 == dbus-uuidgen ]] && uuidgen "$2"; }}
            """) + block
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)

    def target(self, d):
        tg = Path(d) / "target"
        for p in ("etc", "var/lib/dbus", "var/lib/systemd"):
            (tg / p).mkdir(parents=True)
        (tg / "var/lib/dbus/machine-id").write_text(pinned("IMAGE_MACHINE_ID") + "\n")
        (tg / "var/lib/systemd/random-seed").write_bytes(b"x" * 512)
        return tg

    def test_fresh_id_and_both_seeds(self):
        with tempfile.TemporaryDirectory() as d:
            tg = self.target(d)
            r = self.run_block(Path(d))
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertEqual((tg / "var/lib/dbus/machine-id").read_text().strip(), "0123456789abcdef0123456789abcdef")
            self.assertFalse((tg / "etc/machine-id").exists())
            for s in ("var/lib/urandom/random-seed", "var/lib/systemd/random-seed"):
                f = tg / s
                self.assertEqual(f.stat().st_size, 512, s)
                self.assertEqual(f.stat().st_mode & 0o777, 0o600, s)
                self.assertNotEqual(f.read_bytes(), b"x" * 512, s)

    def test_the_image_id_stops_the_run(self):
        with tempfile.TemporaryDirectory() as d:
            self.target(d)
            r = self.run_block(Path(d), f'echo {pinned("IMAGE_MACHINE_ID")} >"$T/var/lib/dbus/machine-id"')
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("DIE: the new D-Bus machine ID is the image's", r.stdout)

    def test_an_etc_machine_id_stops_the_run(self):
        with tempfile.TemporaryDirectory() as d:
            tg = self.target(d)
            (tg / "etc/machine-id").write_text("x\n")
            r = self.run_block(Path(d))
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("DIE: the image has an /etc/machine-id", r.stdout)


class Guest(unittest.TestCase):
    """The peppermint farm guest: make-peppermint.sh around the rehearsal's
    PEPPERMINT_GUEST mode, which a rehearsal never enters (its QEMU line, its
    checks and its boots stay as they were); the guest's own hardware (a
    virtio disk, OVMF without Secure Boot), its partition names and the
    firmware's entry for the disk, its fstab checks for a rotational vda, its
    stop before BackShot1's adopt and the nodrive boot, the first boot's
    setup script (the serial console after the installer's GRUB words), the
    check boot's commands.  peppermint-bootstrap.sh itself has no guest
    case."""

    MAKE = TESTVM / "make-peppermint.sh"
    HEAD = re.compile(r"^SERIAL=BKOPEPTEST.*?^KD=.*?\n", re.M | re.S)

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="pep-guest-"))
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
        env = {"PEPPERMINT_GUEST": guest, "PEPPERMINT_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        return self.bash(f"W={self.t} OVMF=/o PORT=2981 INTERNAL=/i.qcow2 HERE=/h PASS=/p\n"
                         f"{self.HEAD.search(QTEXT).group(0)}{tail}", env)

    def names(self, guest):
        r = self.head(guest, 'echo "$HOST $TDEV $SIZE $ESPP $ROOTP"; echo "$FW_DISK"\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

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
        self.assertEqual(self.names(""), ["peptest nvme0n1 40G nvme0n1p1 nvme0n1p2", "nvme"])
        argv = self.qemu_argv("", "rescue rescue")
        self.assertIn("nvme,drive=internal,serial=BKOPEPTEST", self.opts(argv, "-device"))
        self.assertEqual(self.opts(argv, "-machine"), ["q35,smm=on"])
        self.assertIn("driver=cfi.pflash01,property=secure,value=on", self.opts(argv, "-global"))
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", self.opts(argv, "-drive"))

    def test_guest_hardware(self):
        self.assertEqual(self.names("peppermint"),
                         ["peppermint vda 32G vda1 vda2", "UEFI Misc Device|auto_created_boot_option"])
        argv = self.qemu_argv("peppermint", "rescue rescue")
        dev = self.opts(argv, "-device")
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOPEPTEST", dev)
        self.assertNotIn("nvme,drive=internal,serial=BKOPEPTEST", dev)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", dev)
        self.assertEqual(self.opts(argv, "-machine"), ["q35"])
        self.assertEqual(self.opts(argv, "-global"), [])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", self.opts(argv, "-drive"))
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", self.opts(argv, "-drive"))
        # The first boot: the disk alone, the passphrase typed by console-boot.py.
        argv = self.qemu_argv("peppermint", "peppermint - typed")
        self.assertEqual(argv[:4], ["/h/../console-boot.py", f"{self.t}/console-peppermint.log", "/p", "--"])
        self.assertEqual([d for d in self.opts(argv, "-device") if d.startswith("usb-storage")], [])
        self.assertIn("virtio-blk-pci,drive=internal,serial=BKOPEPTEST", self.opts(argv, "-device"))

    def test_guest_first_boot_has_a_fresh_store(self):
        """The guest's first boot gets a fresh variable store, as vm-run's
        every boot: the rescue boot's (its BootOrder pruned of the disk by
        the stick's bootindex) put the disk's entry after OVMF's EFI shell,
        and the first build's first boot started the shell.  The rehearsal
        keeps its one store (its Secure Boot firmware has no shell)."""
        start = QTEXT.index('    if [[ -n $GUEST ]]; then\n        echo "== peppermint: ')
        block = QTEXT[start:QTEXT.index("    shots peppermint 30 60 90 150\n", start)]
        ovmf = self.t / "ovmf"
        ovmf.mkdir()
        (ovmf / "OVMF_VARS_4M.fd").write_text("fresh\n")
        for guest, want, boot in (("peppermint", "fresh\n", "vm peppermint - typed"),
                                  ("", "rescue's\n", "vm peppermint drive typed")):
            (self.t / "vars.fd").write_text("rescue's\n")
            r = self.bash(f'W={self.t} OVMF={ovmf} BIG=mybig512 GUEST={guest}\n'
                          f'vm() {{ echo "vm $*"; cat "$W/vars.fd"; }}\n{block}')
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(r.stdout.splitlines()[1:], [boot, want.strip()], guest)
            self.assertEqual((self.t / "vars.fd").read_text(), want, guest)

    def test_firmware_entry_words(self):
        """booted()'s BootCurrent check: OVMF's own entry for each disk."""
        nvme = "Boot0004* UEFI QEMU NVMe Ctrl BKOPEPTEST 1\tPciRoot(0x0)/Pci(0x2,0x0)/NVMe(0x1,00-00-00-00-00-00-00-00)"
        misc = "Boot0001* UEFI Misc Device\tPciRoot(0x0)/Pci(0x3,0x0){auto_created_boot_option}"
        for guest, line, ok in (("", nvme, True), ("", misc, False), ("peppermint", misc, True), ("peppermint", nvme, False)):
            fw = self.names(guest)[1]
            r = subprocess.run(["grep", "-qiE", fw], input=line + "\n", text=True)
            self.assertEqual(r.returncode == 0, ok, (guest, line))
        self.assertIn("grep -qiE '$FW_DISK'", function("booted", QTEXT))

    def test_guest_mode_needs_its_setup(self):
        r = self.bash(f"PEPPERMINT_GUEST=peppermint\n{self.HEAD.search(QTEXT).group(0)}")
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("PEPPERMINT_GUEST needs PEPPERMINT_GUEST_SETUP", r.stderr)

    def test_guest_mode_stops_before_adopt_and_nodrive(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$PEPPERMINT_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("vm rescue rescue"), setup)
        self.assertLess(QTEXT.index("vm peppermint - typed"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm peppermint-nodrive - typed"))
        block = QTEXT[QTEXT.index('        if [[ -n $GUEST ]]; then\n            echo "== $GUEST'):stop]
        self.assertIn("        else\n            echo \"== peppermint: BackShot1's bs1-adopt, twice\"\n            adopt peppermint\n", block)
        self.assertIn("the passphrase is not in guest-setup.log", block)

    def fstab_checks(self):
        """The rehearsal's fstab checks on the installed system, as commands:
        (an SSD's, a rotational disk's)."""
        base = re.search(r"^        FSTAB_OK='(.*?)'\n", QTEXT, re.M | re.S).group(1)
        ssd = re.search(r'its only lines" \\\n\s*on root "\$FSTAB_OK"\'(.*?)\'\n', QTEXT, re.S).group(1)
        hdd = re.search(r'a hard disk\), its only lines" \\\n\s*on root "\$FSTAB_OK"\'(.*?)\'\n', QTEXT, re.S).group(1)
        return base + ssd, base + hdd

    def test_fstab_checks_follow_the_rotational_flag(self):
        ssd_check, hdd_check = self.fstab_checks()
        for ssd in ("yes", "no"):
            fstab = self.t / f"fstab-{ssd}"
            fstab.write_text(subprocess.run(
                [BASH, "-c", CONSTANTS + function("fstab_line") + function("fstab_text") + f"fstab_text 1234-ABCD {MAP} {ssd}"],
                capture_output=True, text=True, check=True).stdout)
            for check, want in ((ssd_check, ssd == "yes"), (hdd_check, ssd == "no")):
                r = subprocess.run([BASH, "-c", check.replace("/etc/fstab", str(fstab))], capture_output=True, text=True)
                self.assertEqual(r.returncode == 0, want, (ssd, check))
        self.assertIn('rot=$(on root "cat /sys/block/$TDEV/queue/rotational" || true)', QTEXT)
        self.assertIn("[[ -z $GUEST ]] || rot=", QTEXT)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "console=ttyS0"):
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
        self.assertNotIn("systemctl", s)     # runit: nothing of systemd's
        # Its GRUB part, on the image's /etc/default/grub as the bootstrap
        # leaves it (GRUB_ENABLE_CRYPTODISK=y appended), twice: the farm's
        # words once, after the installer's.
        grub = self.t / "grub"
        grub.write_text(GRUB_IMAGE + "GRUB_ENABLE_CRYPTODISK=y\n")
        cfg = self.t / "grub.cfg"
        for f in ("rm", "id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", "#!/bin/sh\ncat >/dev/null\n")
        exe(self.bin / "update-grub", f"#!/bin/sh\n{{ echo '  cryptomount -u 0f1e2d3c4b5a49688776a5b4c3d2e1f0'; "
                                      f"sed -n 's/^GRUB_CMDLINE_LINUX_DEFAULT=\"\\(.*\\)\"$/  linux \\/vmlinuz ro \\1/p' {grub}; }} >{cfg}\n")
        if subprocess.run(["sed", "--version"], capture_output=True).returncode != 0:
            # BSD sed (the Mac's): its -i takes a suffix; the guest's is GNU's.
            exe(self.bin / "sed", '#!/bin/sh\nif [ "$1" = -i ]; then shift; exec /usr/bin/sed -i "" "$@"; fi\nexec /usr/bin/sed "$@"\n')
        body = s.replace("f=/etc/default/grub", f"f={grub}").replace("/boot/grub/grub.cfg", str(cfg))
        for _ in range(2):
            r = self.bash(body)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        want = (GRUB_IMAGE + "GRUB_ENABLE_CRYPTODISK=y\n").replace(
            'GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"',
            'GRUB_CMDLINE_LINUX_DEFAULT="quiet splash console=tty0 console=ttyS0,115200n8"')
        # The farm's words, and nothing else of the image's file moved (its trailing blanks too).
        self.assertEqual(grub.read_text(), want)
        self.assertIn("ro quiet splash console=tty0 console=ttyS0,115200n8", cfg.read_text())
        self.assertNotIn("$6$salt", r.stdout + r.stderr)
        # Without GRUB_ENABLE_CRYPTODISK=y, GRUB couldn't open /boot: it stops.
        grub.write_text(GRUB_IMAGE)
        r = self.bash(body)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("lost GRUB_ENABLE_CRYPTODISK=y", r.stdout)

    def test_check_boot_commands(self):
        """The check boot's remote script parses, and each check's command too."""
        text = self.MAKE.read_text()
        body = re.search(r"\"\$\{ssh_root\[@\]\}\" '(exec 2>&1; fail=0.*?exit \$fail)' </dev/null >check-boot\.txt",
                         text, re.S).group(1).replace("'\"'\"'", "'")
        r = subprocess.run([BASH, "-n", "-c", body], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        printed = body.replace('t() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1"; fail=1; fi; }',
                               't() { printf "%s\\n" "$2"; }')
        printed = "\n".join(line for line in printed.splitlines() if line.lstrip().startswith(("t ", "t() ")))
        cmds = subprocess.run([BASH, "-c", printed], capture_output=True, text=True).stdout.splitlines()
        self.assertEqual(len(cmds), 9, cmds)
        for c in cmds:
            self.assertEqual(subprocess.run([BASH, "-n", "-c", c], capture_output=True).returncode, 0, c)
        joined = "\n".join(cmds)
        self.assertIn('"quiet splash console=tty0 console=ttyS0,115200n8( |\\$)"', joined)
        self.assertIn('+/crypto_keyfile.bin +luks,keyscript=/bin/cat\\$', joined)
        self.assertIn("UEFI Misc Device|auto_created_boot_option", joined)
        self.assertIn("readlink /etc/runit/runsvdir/default/ssh", joined)
        # The crypttab check against the installer's own line, as the fstab module writes it.
        tab = self.t / "crypttab"
        tab.write_text(CRYPTTAB_HEADER + "\n" + crypttab_py(MAP, "UUID=" + UUID, "/crypto_keyfile.bin", OPTIONS) + "\n")
        c = next(c for c in cmds if "/etc/crypttab" in c).replace("/etc/crypttab", str(tab))
        self.assertEqual(subprocess.run([BASH, "-c", c]).returncode, 0, c)
        tab.write_text(crypttab_py(MAP, "UUID=" + UUID, "none", OPTIONS) + "\n")
        self.assertNotEqual(subprocess.run([BASH, "-c", c]).returncode, 0, c)

    def test_builder_parses_and_refuses(self):
        r = subprocess.run([BASH, "-n", str(self.MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.access(self.MAKE, os.X_OK))
        for args, why in ((["peppermint-luks", "/x", "/y", "/z"], "NAME is peppermint"),
                          (["peppermint", "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          (["peppermint"], "usage:")):
            r = subprocess.run([BASH, str(self.MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)
        iso = self.t / "other.iso"
        iso.write_text("x")
        r = subprocess.run([BASH, str(self.MAKE), "peppermint", str(iso), "/y", str(self.t / "w")],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("the ISO should be peppermint_devuan-amd64.iso", r.stderr)
        self.assertFalse((self.t / "w").exists())

    def test_builder_shellcheck(self):
        sc = shutil.which("shellcheck")
        if not sc:
            self.skipTest("no shellcheck")
        r = subprocess.run([sc, "-S", "warning", str(self.MAKE)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_builder_names_what_the_farm_reads(self):
        text = self.MAKE.read_text()
        # No --guest-vars: no NVRAM entry to boot through (a fresh store finds EFI/BOOT).
        self.assertIn('RUN_OPTIONS="--uefi --no-secure-boot --disk-serials BKOPEPTEST --memory 4096"', text)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOPEPTEST ")
        self.assertIn("ISO_NAME=peppermint_devuan-amd64.iso", text)
        for f in ("console-passphrase", "root-password", "id_ed25519", "vm-run-options", "PEPPERMINT_GUEST=$name",
                  "PEPPERMINT_GUEST_SETUP=$work/setup.sh", "qemu-img snapshot -c fresh-install", "console-boot.py",
                  "enter passphrase for", "== INSTALLED"):
            self.assertIn(f, text)
        # ht1.sh types a guest's console-passphrase at every boot, and reads
        # its vm-run-options and id_ed25519 from ~/backotter-work/vms/GUEST.
        ht1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
        for f in ("console-passphrase", 'gkey=$GD/id_ed25519', '$GD/vm-run-options', "W=/home/m/backotter-work"):
            self.assertIn(f, ht1)


class RealRun(unittest.TestCase):
    # BackShot1 passed on the A100 (2026-12-13), after bko-holt's support
    # passed its review and HoltTest (os/peppermint); the doc records it, and
    # the rehearsal still proves the install only, never a backup.
    def test_doc_records_the_pass(self):
        doc = DOC.read_text()
        real = doc[doc.index("## Real run"):doc.index("## Open doubts")]
        self.assertIn("**PASS on the A100, 2026-12-13**", real)
        self.assertIn("peppermint-20261213-035120", real)
        self.assertIn("`peppermint`", real)
        self.assertNotIn("**NOT DONE.**", real)

    def test_doc_names_the_scripts_and_command(self):
        doc = DOC.read_text()
        for want in ("peppermint-bootstrap.sh", "peppermint-bootstrap-qemu.sh", "test_peppermint_bootstrap.py",
                     "WEAR_TAG=peppermint:rehearse", "cmp-run.sh --reserve 8 12"):
            self.assertIn(want, doc)

    def test_rehearsal_header_says_install_only(self):
        head = QTEXT[:QTEXT.index("set -euo pipefail")]
        self.assertIn("never a backup", head)
        self.assertIn("PASSED on the A100", head)


if __name__ == "__main__":
    unittest.main()
