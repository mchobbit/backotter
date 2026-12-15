"""obarun-bootstrap.sh (testvm/realworld: Obarun's JWM ISO from the rescue
stick, laid out as obinstall's partition step lays out a UEFI disk, with a
LUKS2 root holding XFS and GRUB, obinstall-cli's own pipeline on the
mounted target; docs/design/obarun.md) and its QEMU rehearsal: the
arguments, the pins (the ISO, obinstall's sizes and steps), and the rules as
the script's own functions run them from its text: the partition table,
the encrypt hook's place in HOOKS, GRUB's command line, install.toml (it
parses as TOML, with obinstall's keys), the theme manifest's readers, the
initramfs check, sshd -T, the NVRAM clean-up, the passphrase file's shape;
GUEST_OUT, HoltTest1's obarun guest folder from a virtio install.
No root, no disk: the script stops at its root check.  Runs on bash 3.2."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

try:
    import tomllib
except ImportError:  # Python < 3.11
    tomllib = None

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("obarun-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "obarun-bootstrap.sh"
QEMU = TESTVM / "realworld" / "obarun-bootstrap-qemu.sh"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+|\"[^\"]*\"|'[^']*')$", TEXT, re.M)
    assert m, f"no {name}= in obarun-bootstrap.sh"
    return m.group(1).strip("\"'")


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in (
    "GPT_RESERVE_MIB", "ESP_MIB", "GUID_ESP", "GUID_LINUX", "MIN_DISK_GIB", "NEWROOT", "MAP", "THEME"))
CONSTANTS += f'EXTRA_PACKAGES="{pinned("EXTRA_PACKAGES")}"\nEXTRA_SERVICES="{pinned("EXTRA_SERVICES")}"\n'
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "hooks_encrypt", "binaries_dmsetup", "grub_cmdline", "grub_default", "toml_str",
             "toml_list", "install_toml", "manifest_list", "users_field", "disk_modules", "image_kernels",
             "builtin_module", "has_module", "disk_need", "net_modules", "net_check", "initramfs_lacks",
             "sshd_option", "inside", "stale_entries"]

# Excerpts of the ISO's files, as they are (2026.12.01).
STOCK_HOOKS = "HOOKS=(base udev autodetect microcode modconf kms keyboard keymap consolefont block filesystems fsck)"
MKINITCPIO_CONF = f"""# vim:set ft=sh
MODULES=()
BINARIES=()
FILES=()
# HOOKS
#    HOOKS=(base)
#    HOOKS=(base udev autodetect modconf block filesystems fsck)
{STOCK_HOOKS}
#COMPRESSION="zstd"
"""
GRUB_DEFAULT = """# GRUB boot loader configuration

GRUB_DEFAULT=0
GRUB_TIMEOUT=5
GRUB_DISTRIBUTOR="Arch"
GRUB_CMDLINE_LINUX_DEFAULT="loglevel=3 quiet"
GRUB_CMDLINE_LINUX=""

# Uncomment to enable booting from LUKS encrypted devices
#GRUB_ENABLE_CRYPTODISK=y
"""
BOOTSTRAP_TOML = """[install]
# Package floor
packages = ["base", "boot@-66serv"]
services = [
    { name = "boot@system", required = true, configure = { HOSTNAME = "!{hostname}", KEYMAP = "!{keymap}", TZ = "{timezone}" } },
]

[[repos]]
name    = "obcore"
"""
MANIFEST = """# JWM desktop theme
# Packages mirror the historical base_X + desktop package lists.

name        = "jwm"
description = "Obarun base + JWM window manager"

packages = [
    # ── core install (absorbed from former bootstrap defaults) ──────
    "cryptsetup",
    "linux",
    "xfsprogs",   # fsck.xfs

    # obarun userland
    "dhcpcd",
    "connman",
]

services = [
    # Root tree
    "dbus",
    "connmand",
    { name = "xdg-user-dirs",  scope = "user" },
]

[system]
hostname   = "obarun-jwm"

[root]
password_hash = "$6$rVpg$0Zrl."
shell         = "/usr/bin/zsh"

[[users]]
name          = "oblive"
password_hash = "$6$rVpg$0Zrl."
shell         = "/usr/bin/zsh"
groups        = ["audio", "floppy", "log", "wheel", "users"]
create_home   = true
"""


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out

    def file(self, text, suffix=""):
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
        iso = "/mnt/bs1-backup/backshot1/obarun/obarun-JWM-2026.12.01-x86_64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOOBARUNTEST", iso, "/mnt/bs1-backup/backshot1/keys", "obaruntest")

    def test_bad_command_lines(self):
        iso, keys = "/x/o.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("absolute paths", "S7XMNF0Y787118", "o.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso(self):
        self.assertEqual(pinned("ISO_NAME"), "obarun-JWM-2026.12.01-x86_64.iso")
        self.assertEqual(pinned("ISO_SIZE"), "1791410176")
        self.assertEqual(pinned("ISO_SHA256"), "ca85156cfe4b48c4e8c7ec703fa545c0f6b86b78caec193385f1ceb48f5649bf")
        self.assertEqual(pinned("OBINSTALL_VERSION"), "0.4.0")
        self.assertEqual(pinned("THEME"), "jwm")

    def test_obinstall_pins(self):
        # partition.py's _GPT_RESERVE_MIB and _ESP_MIB; cli/main.py's ALL_STEPS;
        # bootloader.py's --bootloader-id.
        self.assertEqual((pinned("GPT_RESERVE_MIB"), pinned("ESP_MIB")), ("1", "1024"))
        self.assertEqual(pinned("CLI_STEPS").split(), ["prepare", "pacstrap", "customize", "initramfs"])
        self.assertEqual(pinned("BOOTLOADER_ID"), "obarun")
        self.assertEqual(pinned("NEWROOT"), "/mnt")
        self.assertEqual(pinned("MAP"), "cryptroot")
        self.assertEqual(pinned("EXTRA_PACKAGES").split(), ["openssh", "sshd-66serv"])
        self.assertEqual(pinned("EXTRA_SERVICES").split(), ["sshd"])
        for p in ("linux", "cryptsetup", "xfsprogs"):
            self.assertIn(p, pinned("THEME_NEEDS").split())

    def test_the_isos_checks_are_made(self):
        for want in ('has cli/main.py "ALL_STEPS: tuple[str, ...] = (\\"$(sed \'s/ /", "/g\' <<<"$CLI_STEPS")\\")"',
                     'has lib/steps/partition.py "_ESP_MIB = $ESP_MIB"',
                     'has lib/steps/bootloader.py \'["grub-mkconfig", "-o", "/boot/grub/grub.cfg"]\'',
                     'live obinstall-cli --no-update validate "$CONF"',
                     'live obinstall-cli --no-update --config "$CONF" --dry-run --no-cleanup'):
            self.assertIn(want, TEXT)

    def test_commands(self):
        self.assertIn('live mkfs.fat -F 32 "$ESP"', TEXT)
        self.assertIn('live cryptsetup luksFormat --type luks2 --batch-mode --key-file=- "$ROOTP" <"$KEY"', TEXT)
        self.assertIn('live cryptsetup open --key-file=- "$ROOTP" "$MAP" <"$KEY"', TEXT)
        self.assertIn('live mkfs.xfs -f "/dev/mapper/$MAP"', TEXT)
        self.assertIn('live obinstall-cli --no-update --config "$CONF" --no-cleanup\n', TEXT)
        self.assertIn("bootloader.run_step(resolved, None, logger=log, dry_run=False)", TEXT)
        self.assertIn('live obinstall-cli --no-update cleanup --config "$CONF"', TEXT)
        self.assertIn("in_root 66 configure -r 'CRYPTTAB=!yes' boot@system", TEXT)
        self.assertIn("in_root 66 -zv3 reconfigure boot@system", TEXT)
        self.assertIn("in_root mkinitcpio -P", TEXT)
        # The passphrase only ever on cryptsetup's stdin.
        for line in TEXT.splitlines():
            if re.search(r"\$KEY\b", line) and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"|^KEY=', line.strip()), line)

    def test_no_systemd_no_syslinux(self):
        for word in ("systemctl enable", "syslinux-install", "efibootmgr --create", "GRUB_ENABLE_CRYPTODISK=y", "rd.luks.uuid"):
            self.assertNotIn(word, TEXT)
        self.assertIn("echo BKO-OBARUN-INSTALL-OK", TEXT)


class Layout(Base):
    def test_sfdisk_512(self):
        total = 40 * 1024 * 2048  # 40 GiB
        self.assertEqual(self.out(f"layout_sfdisk 512 {total}").splitlines(), [
            "label: gpt",
            "start=2048, size=2097152, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            f"start=2099200, size={total - 2048 - 2099200}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])

    def test_sfdisk_4k(self):
        total = 40 * 1024 * 256
        self.assertEqual(self.out(f"layout_sfdisk 4096 {total}").splitlines()[1:], [
            "start=256, size=262144, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            f"start=262400, size={total - 256 - 262400}, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4"])

    def test_too_small(self):
        rc, _, err = self.sh(f"layout_sfdisk 512 {20 * 1024 * 2048}")
        self.assertNotEqual(rc, 0)
        self.assertIn("under 24 GiB", err)
        self.out(f"layout_sfdisk 512 {24 * 1024 * 2048 + 2048}")


class Hooks(Base):
    def test_stock_hooks_get_encrypt_before_filesystems(self):
        f = self.file(MKINITCPIO_CONF)
        self.out(f'hooks_encrypt "{f}"')
        text = Path(f).read_text()
        self.assertEqual(text, MKINITCPIO_CONF.replace(STOCK_HOOKS, STOCK_HOOKS.replace("block filesystems", "block encrypt filesystems")))
        # Again: nothing changes.
        self.out(f'hooks_encrypt "{f}"')
        self.assertEqual(Path(f).read_text(), text)

    def test_refusals(self):
        for hooks, why in (
                ("HOOKS=(base systemd autodetect keyboard sd-vconsole block filesystems fsck)", "HOOKS has systemd"),
                ("HOOKS=(base udev autodetect keyboard block filesystems keymap fsck)", "keymap is not before filesystems"),
                ("HOOKS=(base udev autodetect keymap filesystems fsck)", "block is not before filesystems"),
                ("HOOKS=(base udev keymap block fsck)", "HOOKS has no filesystems"),
                ("HOOKS=(base udev keymap block filesystems encrypt fsck)", "encrypt is after filesystems"),
                (STOCK_HOOKS + "\n" + STOCK_HOOKS, "2 HOOKS= lines, not 1"),
                ("#" + STOCK_HOOKS, "0 HOOKS= lines, not 1")):
            f = self.file(f"MODULES=()\n{hooks}\n")
            rc, _, err = self.sh(f'hooks_encrypt "{f}"')
            self.assertNotEqual(rc, 0, hooks)
            self.assertIn(why, err)
            self.assertEqual(Path(f).read_text(), f"MODULES=()\n{hooks}\n")

    def test_binaries_dmsetup(self):
        f = self.file(MKINITCPIO_CONF)
        self.out(f'binaries_dmsetup "{f}"')
        want = MKINITCPIO_CONF.replace("\nBINARIES=()\n", "\nBINARIES=(dmsetup)\n")
        self.assertEqual(Path(f).read_text(), want)
        self.out(f'binaries_dmsetup "{f}"')
        self.assertEqual(Path(f).read_text(), want)
        g = self.file("BINARIES=(fsck.xfs)\n")
        self.out(f'binaries_dmsetup "{g}"')
        self.assertEqual(Path(g).read_text(), "BINARIES=(dmsetup fsck.xfs)\n")
        for text in ("#BINARIES=()\n", "BINARIES=()\nBINARIES=(x)\n"):
            h = self.file(text)
            rc, _, err = self.sh(f'binaries_dmsetup "{h}"')
            self.assertNotEqual(rc, 0)
            self.assertIn("BINARIES= lines, not 1", err)
            self.assertEqual(Path(h).read_text(), text)

    def test_comment_after(self):
        f = self.file("  HOOKS=(base udev keymap block filesystems)  # mine\n")
        self.out(f'hooks_encrypt "{f}"')
        self.assertEqual(Path(f).read_text(), "  HOOKS=(base udev keymap block encrypt filesystems)  # mine\n")


class Grub(Base):
    def test_cmdline(self):
        self.assertEqual(self.out(f"grub_cmdline {UUID}"),
                         f"cryptdevice=UUID={UUID}:cryptroot root=/dev/mapper/cryptroot\n")

    def test_default_set_once(self):
        f = self.file(GRUB_DEFAULT)
        self.out(f'grub_default "{f}" {UUID}')
        want = GRUB_DEFAULT.replace('GRUB_CMDLINE_LINUX=""',
                                    f'GRUB_CMDLINE_LINUX="cryptdevice=UUID={UUID}:cryptroot root=/dev/mapper/cryptroot"')
        self.assertEqual(Path(f).read_text(), want)
        self.out(f'grub_default "{f}" {UUID}')
        self.assertEqual(Path(f).read_text(), want)

    def test_default_refusals(self):
        for text, why in (
                (GRUB_DEFAULT.replace('GRUB_CMDLINE_LINUX=""', 'GRUB_CMDLINE_LINUX="splash"'), "is not empty"),
                (GRUB_DEFAULT.replace('#GRUB_ENABLE_CRYPTODISK=y', 'GRUB_ENABLE_CRYPTODISK=y'), "GRUB_ENABLE_CRYPTODISK"),
                (GRUB_DEFAULT.replace('GRUB_CMDLINE_LINUX=""\n', ''), "0 GRUB_CMDLINE_LINUX= lines"),
                (GRUB_DEFAULT + 'GRUB_CMDLINE_LINUX=""\n', "2 GRUB_CMDLINE_LINUX= lines")):
            f = self.file(text)
            rc, _, err = self.sh(f'grub_default "{f}" {UUID}')
            self.assertNotEqual(rc, 0)
            self.assertIn(why, err)
            self.assertEqual(Path(f).read_text(), text)


class Toml(Base):
    def toml(self):
        return self.out("install_toml obaruntest '$6$aa$root' tester '$6$bb$user' /usr/bin/zsh 'audio log wheel'")

    @unittest.skipIf(tomllib is None, "no tomllib")
    def test_parses_with_obinstalls_keys(self):
        d = tomllib.loads(self.toml())
        self.assertEqual(d["target"], {"newroot": "/mnt", "cache_dir": "/var/cache/pacman/pkg"})
        self.assertEqual(d["install"], {"theme": "jwm", "packages_extra": ["openssh", "sshd-66serv"],
                                        "services_extra": ["sshd"]})
        self.assertEqual(d["system"], {"hostname": "obaruntest"})
        self.assertEqual(d["root"], {"password_hash": "$6$aa$root"})
        self.assertEqual(d["users"], [{"name": "tester", "password_hash": "$6$bb$user", "shell": "/usr/bin/zsh",
                                       "groups": ["audio", "log", "wheel"], "create_home": True}])
        self.assertEqual(d["network"], {"mode": "default"})
        self.assertEqual(d["bootloader"], {"name": "grub"})
        # Only obinstall's Config sections (unknown keys are a hard error there).
        self.assertLessEqual(set(d), {"target", "install", "system", "root", "users", "repos", "logging", "disk",
                                      "bootloader", "network"})

    def test_refuses_odd_values(self):
        rc, _, err = self.sh("install_toml 'a\"b' x y z /bin/sh wheel")
        self.assertNotEqual(rc, 0)
        self.assertIn("can't go into the TOML", err)


class Readers(Base):
    def test_manifest_lists(self):
        m = self.file(MANIFEST)
        self.assertEqual(self.out(f'manifest_list "{m}" packages').split(),
                         ["cryptsetup", "linux", "xfsprogs", "dhcpcd", "connman"])
        self.assertIn("connmand", self.out(f'manifest_list "{m}" services').split())
        b = self.file(BOOTSTRAP_TOML)
        self.assertEqual(self.out(f'manifest_list "{b}" packages').split(), ["base", "boot@-66serv"])

    def test_users_field(self):
        m = self.file(MANIFEST)
        self.assertEqual(self.out(f'users_field "{m}" shell'), "/usr/bin/zsh\n")
        self.assertEqual(self.out(f'users_field "{m}" groups'), "audio floppy log wheel users\n")
        self.assertEqual(self.out(f'users_field "{m}" name'), "oblive\n")


class InitramfsCheck(Base):
    LIST = "\n".join(["./hooks/encrypt", "./usr/bin/cryptsetup", "./usr/bin/dmsetup", "./usr/lib/modules/7.3.6-arch1-2/kernel/drivers/md/dm-crypt.ko.zst",
                      "./usr/lib/modules/7.3.6-arch1-2/kernel/fs/xfs/xfs.ko.zst",
                      "./usr/lib/modules/7.3.6-arch1-2/kernel/drivers/nvme/host/nvme.ko.zst"])

    def lacks(self, listing, *mods):
        b = self.file("kernel/drivers/ata/libata.ko\n")
        return self.out(f'initramfs_lacks "$(cat)" "{b}" {" ".join(mods)}', stdin=listing).split("\n")[:-1]

    def test_all_there(self):
        self.assertEqual(self.lacks(self.LIST, "dm_crypt", "xfs", "nvme", "libata"), [])
        self.assertEqual(self.lacks(self.LIST.replace("./", ""), "dm_crypt", "xfs", "nvme"), [])

    def test_lacking(self):
        listing = self.LIST.replace("./hooks/encrypt\n", "").replace("./usr/bin/cryptsetup\n", "")
        self.assertEqual(self.lacks(listing, "dm_crypt", "virtio_blk"), ["the encrypt hook", "cryptsetup", "virtio_blk.ko"])
        # Rehearsal 1: without dmsetup, cryptsetup open hangs on the dm udev cookie.
        self.assertEqual(self.lacks(self.LIST.replace("./usr/bin/dmsetup\n", ""), "xfs"), ["dmsetup"])


class SshdT(Base):
    def test_any_case(self):
        out = self.out("sshd_option PermitRootLogin", stdin="PermitRootLogin prohibit-password\npubkeyauthentication yes\n")
        self.assertEqual(out, "prohibit-password\n")
        self.assertEqual(self.out("sshd_option pubkeyauthentication", stdin="PubkeyAuthentication yes\r\n"), "yes\n")


class Nvram(Base):
    def test_stale(self):
        nvram = ("BootCurrent: 0001\n"
                 "Boot0000* UiApp\tFvVol(7cb8bdc9)/FvFile(462caa21)\n"
                 "Boot0003* obarun\tHD(1,GPT,11111111-2222-3333-4444-555555555555,0x800,0x200000)/\\EFI\\obarun\\grubx64.efi\n"
                 "Boot0004* Linux\tHD(1,GPT,AAAAAAAA-2222-3333-4444-555555555555,0x800,0x200000)/\\EFI\\x.efi\n"
                 "Boot0005* obarun-old\tHD(1,GPT,99999999-2222-3333-4444-555555555555,0x800,0x200000)/\\EFI\\y.efi\n")
        out = self.out("stale_entries obarun aaaaaaaa-2222-3333-4444-555555555555", stdin=nvram)
        self.assertEqual(out.splitlines(), ["0003\tobarun", "0004\tLinux"])


class Passphrase(Base):
    def test_shapes(self):
        ok = self.file("abcdefgh12345678")
        self.out(f'check_passphrase "{ok}"')
        for text, why in (("short", "8 to 512"), ("abcdefgh12\n", "newline"), ("abcd\nefgh12", "newline"),
                          ("abcdéfgh1234", "printable ASCII")):
            rc, _, err = self.sh(f'check_passphrase "{self.file(text)}"')
            self.assertNotEqual(rc, 0, text)
            self.assertIn(why, err)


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
        self.assertIn("usage: obarun-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_layout_and_boots(self):
        self.assertIn("P=$B/backshot1/obarun", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("obarun-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-OBARUN-INSTALL-OK", QTEXT)
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOOBARUNTEST HOST=obaruntest$")
        self.assertRegex(QTEXT, r"(?m)^PORT=\$\{4:-3031\}$")
        for want in ("vm rescue rescue", "vm obarun\n", "vm obarun-again\n", "typer obarun ", "settled \"$n\"",
                     "SETTLED_Q=", "exec sh -c", "no_leak /etc /root /boot", "OVMF_CODE_4M.secboot.fd",
                     "type-luks-passphrase.py"):
            self.assertIn(want, QTEXT)
        self.assertNotIn("systemctl is-system-running", QTEXT)

    def test_port_is_unique(self):
        mine = re.search(r"(?m)^PORT=\$\{4:-(\d+)\}$", QTEXT).group(1)
        for other in (TESTVM / "realworld").glob("*-qemu.sh"):
            if other == QEMU:
                continue
            m = re.search(r"(?m)^PORT=\$\{4:-(\d+)\}", other.read_text())
            if m:
                self.assertNotEqual(m.group(1), mine, other.name)


HT1 = TESTVM / "holttest1d" / "ht1.sh"
VMRUN = TESTVM / "vm-run"


class GuestOut(unittest.TestCase):
    """GUEST_OUT=DIR: the rehearsal's install on a virtio disk, made into
    HoltTest1's guest folder (docs/design/obarun.md "HoltTest guest")."""

    def qsh(self, body, env=None):
        script = "set -euo pipefail\n" + "".join(function(f, QTEXT) for f in ("die", "target_dev", "guest_out_ok", "guest_dir")) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={**os.environ, **(env or {})})
        return r.returncode, r.stdout, r.stderr

    def tmp(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        return Path(d)

    def test_target_dev(self):
        self.assertEqual(self.qsh("target_dev nvme")[1], "nvme0n1 /dev/nvme0n1p2 /dev/nvme0n1p1\n")
        self.assertEqual(self.qsh("target_dev virtio")[1], "vda /dev/vda2 /dev/vda1\n")
        self.assertEqual(self.qsh("target_dev sata")[0], 1)
        self.assertIn('read -r TDEV ROOTP ESPP <<<"$tdev"\n', QTEXT)

    def test_guest_out_ok(self):
        d = self.tmp()
        self.assertEqual(self.qsh(f"guest_out_ok {d}/obarun")[0], 0)
        for bad in ("Obarun", "-obarun", "oba run"):
            rc, _, err = self.qsh(f"guest_out_ok '{d}/{bad}'")
            self.assertEqual(rc, 1, bad)
            self.assertIn("plain guest name", err)
        (d / "obarun").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/obarun")
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)
        (d / "obarun").rmdir()
        (d / "obarun.part").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/obarun")
        self.assertEqual(rc, 1)
        self.assertIn("obarun.part is left", err)

    def test_guest_dir(self):
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        # qemu-img convert -O qcow2 SRC DST, as a copy that says it ran.
        (bin_ / "qemu-img").write_text('#!/bin/sh\n[ "$1 $2 $3" = "convert -O qcow2" ] || exit 9\ncp "$4" "$5" && echo converted >>"$5"\n')
        (bin_ / "qemu-img").chmod(0o755)
        (d / "internal.qcow2").write_text("disk\n")
        (d / "vars.fd").write_bytes(b"\0vars")
        keys = d / "keys"
        keys.mkdir()
        (keys / "id_ed25519").write_text("private\n")
        (keys / "id_ed25519.pub").write_text("ssh-ed25519 AAAA obarun\n")
        (keys / "disk-passphrase").write_bytes(b"abc123def456ghi789jkl012")
        out = d / "vms" / "obarun"
        body = f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} {keys}/disk-passphrase {out}"
        env = {"PATH": f"{bin_}:{os.environ['PATH']}"}
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 0, err)
        self.assertEqual(sorted(p.name for p in out.iterdir()),
                         ["id_ed25519", "id_ed25519.pub", "luks-passphrase", "obarun.qcow2", "uefi-vars.fd", "vm-run-options"])
        self.assertFalse((d / "vms" / "obarun.part").exists())
        self.assertEqual((out / "obarun.qcow2").read_text(), "disk\nconverted\n")
        self.assertEqual((out / "uefi-vars.fd").read_bytes(), b"\0vars")
        self.assertEqual((out / "vm-run-options").read_text(), "--uefi --no-secure-boot\n")
        self.assertEqual((out / "luks-passphrase").read_bytes(), b"abc123def456ghi789jkl012")
        for f, mode in (("luks-passphrase", 0o600), ("id_ed25519", 0o600), ("id_ed25519.pub", 0o644), ("uefi-vars.fd", 0o644)):
            self.assertEqual((out / f).stat().st_mode & 0o777, mode, f)
        # Never over a guest that is there.
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)

    def test_guest_dir_failure_leaves_no_guest(self):
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        (bin_ / "qemu-img").write_text("#!/bin/sh\nexit 1\n")
        (bin_ / "qemu-img").chmod(0o755)
        rc, _, _ = self.qsh(f"guest_dir {d}/none {d}/none {d} {d}/none {d}/obarun", {"PATH": f"{bin_}:{os.environ['PATH']}"})
        self.assertNotEqual(rc, 0)
        self.assertFalse((d / "obarun").exists())

    def run_qemu(self, env, out):
        r = subprocess.run([BASH, str(QEMU), "/nonexistent.img", "/nonexistent.iso", str(out)], capture_output=True, text=True,
                           timeout=30, env={**os.environ, **env})
        self.assertFalse(out.exists(), "WORK_DIR made before the arguments were checked")
        return r

    def test_script_refuses_before_making_anything(self):
        d = self.tmp()
        r = self.run_qemu({"GUEST_OUT": str(d / "obarun"), "TARGET_BUS": "nvme"}, d / "w")
        self.assertEqual(r.returncode, 1)
        self.assertIn("GUEST_OUT needs TARGET_BUS=virtio", r.stderr)
        r = self.run_qemu({"TARGET_BUS": "sata"}, d / "w")
        self.assertEqual(r.returncode, 1)
        self.assertIn("TARGET_BUS=sata: nvme or virtio", r.stderr)
        (d / "obarun").mkdir()
        r = self.run_qemu({"GUEST_OUT": str(d / "obarun")}, d / "w")
        self.assertEqual(r.returncode, 1)
        self.assertIn("exists already", r.stderr)
        # Past those checks it stops at the missing image, WORK_DIR made.
        r = subprocess.run([BASH, str(QEMU), "/nonexistent.img", "/nonexistent.iso", str(d / "w")], capture_output=True,
                           text=True, timeout=30, env={**os.environ, "GUEST_OUT": str(d / "obarun2")})
        self.assertEqual(r.returncode, 1)
        self.assertIn("no /nonexistent.img or /nonexistent.iso", r.stderr)
        self.assertFalse((d / "obarun2").exists())

    def test_bus_and_firmware(self):
        self.assertIn('TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}', QTEXT)
        vm = function("vm", QTEXT)
        # The rehearsal's NVMe behind its root port, as before; the guest's
        # virtio disk on the root bus, as vm-run puts it.
        self.assertIn('nvme) d+=(-device "pcie-root-port,id=diskport,bus=pcie.0,addr=0x10,chassis=1,slot=1"\n', vm)
        self.assertIn('-device "nvme,drive=internal,serial=$SERIAL,bus=diskport,addr=0x0") ;;', vm)
        self.assertIn('virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;', vm)
        # The guest's firmware is vm-run --uefi --no-secure-boot's, its store
        # the one the rehearsal copies: no SMM, no secure flash.
        self.assertIn('[[ -z $GUEST_OUT ]] || fw=(-machine q35,hpet=off -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")', vm)
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"', QTEXT)
        if VMRUN.exists():
            vr = VMRUN.read_text()
            self.assertIn("        code=OVMF_CODE_4M.fd vars=OVMF_VARS_4M.fd\n", vr)
            self.assertIn("        args+=(-machine q35)\n", vr)
        # The rehearsal's own firmware is unchanged.
        self.assertIn("file=$OVMF/OVMF_CODE_4M.secboot.fd", vm)

    def test_virtio_drivers_in_the_images(self):
        # obarun-bootstrap.sh checks every image for the disk's drivers that
        # the stick's sysfs names (mkinitcpio's autodetect keeps only those);
        # on virtio the rehearsal wants virtio_blk in that list.
        self.assertIn('need=$(disk_need "/sys/block/${DISK##*/}/device" "$KM")', TEXT)
        self.assertIn('lacks=$(initramfs_lacks "$list" "$KM/modules.builtin" dm_crypt xfs $need)', TEXT)
        self.assertIn('echo "kernel $kver; disk drivers $(paste -sd \' \' - <<<"$need") (and dm_crypt, xfs)"', TEXT)
        line = re.search(r"grep -qE '(\^kernel [^']*)' \"\$W/bootstrap.log\"", QTEXT).group(1)
        for good in ("kernel 7.3.8-arch1-1; disk drivers virtio_blk virtio_pci (and dm_crypt, xfs)",
                     "kernel 7.3.8-arch1-1; disk drivers virtio_pci virtio_blk (and dm_crypt, xfs)"):
            self.assertTrue(re.search(line, good), good)
        for bad in ("kernel 7.3.8-arch1-1; disk drivers nvme (and dm_crypt, xfs)",
                    "kernel 7.3.8-arch1-1; disk drivers virtio_blkx (and dm_crypt, xfs)"):
            self.assertFalse(re.search(line, bad), bad)
        self.assertIn("[[ $TARGET_BUS != virtio ]] ||\n    check \"the images were checked for the virtio disk's driver", QTEXT)

    def test_boots(self):
        # The guest's boot is the disk alone, once; obarun-again is the
        # rehearsal's only.
        self.assertIn("    vm obarun\n", QTEXT)
        self.assertIn('if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then\n    echo "== obarun-again', QTEXT)
        # The folder only after every check, from the disk and the store
        # that boot powered off with.
        g = QTEXT[QTEXT.index('    echo "== guest: $GUEST_OUT"'):QTEXT.index('echo "== obarun-again')]
        self.assertIn('((${#fails[@]})) ||\n', g)
        self.assertIn('check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1', g)
        self.assertIn('kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }', function("vm_off", QTEXT))
        self.assertIn("grep -F 'title=\\\"obarun\\\"' | grep -qi 'devpath=Partition(.*$LOADER'", g)
        self.assertIn('guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"', g)
        self.assertLess(QTEXT.index('vm_off root "$OFF"'), QTEXT.index('guest_dir "$INTERNAL"'))

    def test_ht1_reads_this_folder(self):
        # ht1.sh's guest folder, W/vms/GUEST: the files guest_dir makes.
        ht1 = HT1.read_text()
        for want in ('imgs=("$W/vms/$G/$G.qcow2")', "gkey=$W/vms/$G/id_ed25519", 'read -ra o < "$W/vms/$G/vm-run-options"',
                     "GVARS=${GVFROM:-$W/vms/$G/uefi-vars.fd}", '" ${fw[*]} " == *" --no-secure-boot "*'):
            self.assertIn(want, ht1)
        gpass = re.search(r"^gpass=\"\"; for f in ([^;]*); do", ht1, re.M)
        self.assertTrue(gpass)
        self.assertIn("luks-passphrase", gpass.group(1).split())
        # A luks-passphrase is typed on the guest's keyboard: the encrypt
        # hook's prompt is on the screen.
        self.assertIn("elif [[ ${CONSOLE_KEY:-} == */luks-passphrase ]]; then", ht1)


if __name__ == "__main__":
    unittest.main()
