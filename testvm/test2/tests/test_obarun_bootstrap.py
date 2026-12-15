"""obarun-bootstrap.sh (testvm/realworld: Obarun's JWM ISO from the rescue
stick, laid out as obinstall's partition step lays out a UEFI disk, with a
LUKS2 root holding XFS and GRUB, obinstall-cli's own pipeline on the
mounted target; docs/design/obarun.md) and its QEMU rehearsal: the
arguments, the pins (the ISO, obinstall's sizes and steps), and the rules as
the script's own functions run them from its text: the partition table,
the encrypt hook's place in HOOKS, GRUB's command line, install.toml (it
parses as TOML, with obinstall's keys), the theme manifest's readers, the
initramfs check, sshd -T, the NVRAM clean-up, the passphrase file's shape.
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


if __name__ == "__main__":
    unittest.main()
