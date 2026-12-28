"""avlinux-bootstrap.sh (testvm/realworld: AV Linux MX Edition 25.3.1 from the
rescue stick, laid out as its installer does "Regular install using the entire
disk" with "Encrypt" and nothing else changed: one LUKS volume, /home in /) and
its QEMU rehearsal.

The arguments, the pins and names, and the installer's rules as the script's
own functions run them from its text: autopart's sizes and parted arguments,
blkdiscard's ranges, the mount options, /etc/fstab and /etc/crypttab to the
byte, copyLinux's sources, the swap file's size, zram's settings, /etc/hosts,
the DHCP client's host name, GRUB's command line, the firmware's entries; what
apt may not do.  The Secure Boot check and the guards of the erase and of the
writes.  The rehearsal: what it stages (`backshot1 stage`'s scripts), its boots,
its firmware, what it hands to bs1-qemu.py, what it expects of the installed
system (the same table, fstab and crypttab as the bootstrap's functions make),
its checks and notes on the guest run here with fake tools, and bs1-luks's
luks_adopt (family D) on a fake root with the bootstrap's crypttab.  Its
AVL_GUEST mode and make-avlinux.sh are test_make_avlinux.py's.  No root, no disk:
the script stops at its root check.  Runs on bash 3.2 (the luks_adopt test:
bash 4)."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("avlinux-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "avlinux-bootstrap.sh"
QEMU = TESTVM / "realworld" / "avlinux-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
BASH4 = shtools.bash()
# sed -i with no suffix, realpath -m: GNU's.
shtools.gnu_first("sed", "realpath")
GNU_SED = shtools.gnu("sed")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()


def code(text):
    """TEXT without its comment lines."""
    return "".join(line for line in text.splitlines(keepends=True) if not line.lstrip().startswith("#"))


CODE, QCODE = code(TEXT), code(QTEXT)
ROOT = "6d1b0a3e-2c4f-4e5d-9a8b-7c6d5e4f3a2b"
BOOT_UUID = "a1b2c3d4-0011-4223-8445-566778899aab"
ESP_UUID = "1A2B-3C4D"
DISK_512G = 512110190592     # the a100's disk
MIB = 1 << 20

# From the 25.3.1 image.
HOSTS = "127.0.0.1\tlocalhost\n127.0.1.1      mx1.example.dom mx1\n\n::1     localhost ip6-localhost ip6-loopback\n"


def function(name, text=TEXT):
    return shtools.bash_function(text, name)


def pinned(name):
    m = re.search(rf"^{name}=([^\s\"]+)", TEXT, re.M)
    assert m, f"no {name}= in avlinux-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"', TEXT, re.M)
    assert m, f"no {name}=\"...\" in avlinux-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("SAFETY_MIB", "ESP_MIB", "BOOT_MIB", "EXT4_OPTS", "ESP_OPTS"))
FUNCTIONS = ["die", "check_passphrase", "root_mib", "mkpart_args", "blank_args", "mount_options", "fstab_text", "swap_line",
             "crypttab_text", "copy_sources", "hosts_rewrite", "dir_mode", "replace_in", "swap_mib", "zram_text",
             "grub_cmdline", "grub_default_params", "nvram_entries", "apt_refused", "package_changes"]
PRELUDE = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS)


# The rehearsal's settings, AVL_GUEST's among them, then its expectations and
# its checks for the guest: assignments and functions only, up to where it
# starts to write.
HEAD = f"HERE={SCRIPT.parent}\n" + re.search(r"^SERIAL=BKOAVLTEST.*?^fi\n", QTEXT, re.M | re.S).group(0)
EXPECT = (HEAD + QTEXT[QTEXT.index("# --- What must come out"):QTEXT.index('\nmkdir -p "$W"\n')] + "\n"
          + re.search(r"^BS1=\$B/backshot1\n.*?^LUKS_FILES='[^']*'\n", QTEXT, re.M | re.S).group(0))


def bash(body, stdin=None, env=None, shell=BASH):
    r = subprocess.run([shell, "-c", body], capture_output=True, text=True, input=stdin, timeout=60, env=env)
    return r.returncode, r.stdout, r.stderr


def expect(body, guest=""):
    """BODY's output, with the rehearsal's expectations defined; GUEST's
    install's (its setup script is any file that isn't empty)."""
    mode = f"AVL_GUEST={guest} AVL_GUEST_SETUP={SCRIPT}\n" if guest else ""
    rc, out, err = bash("set -euo pipefail\n" + mode + EXPECT + body)
    assert rc == 0, err
    return out


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Tmp(unittest.TestCase):
    """A temporary directory, with a bin/ first on PATH for fake tools."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="avlinux-bootstrap-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    def file(self, name, data):
        p = self.t / name
        p.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(data, bytes):
            p.write_bytes(data)
        else:
            p.write_text(data)
        return p

    def env(self):
        return {**os.environ, "PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}", "LC_ALL": "C"}

    def sh(self, body, stdin=None):
        return bash(PRELUDE + body, stdin, self.env())

    def vm(self, args, guest=""):
        """The rehearsal's vm ARGS with a fake python3 (the port is free) and
        QEMU: its argv."""
        log = self.t / "argv"
        log.unlink(missing_ok=True)
        exe(self.bin / "python3", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{log}\n")
        mode = f"AVL_GUEST={guest} AVL_GUEST_SETUP={SCRIPT}\n" if guest else ""
        rc, out, err = bash(f"set -euo pipefail\n{mode}{HEAD}W={self.t} OVMF=/o PORT=3067 INTERNAL=/i.qcow2\n"
                            f"{function('die', QTEXT)}{function('vm', QTEXT)}vm {args}\nwait\n", env=self.env())
        self.assertEqual(rc, 0, err)
        return log.read_text().splitlines()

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
        iso = "/mnt/bs1-backup/backshot1/avlinux/AVL_MXe-25.3.1-E-XFCE4_x64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOAVLTEST", iso, "/mnt/bs1-backup/backshot1/keys", "avltest")

    def test_bad_command_lines(self):
        iso, keys = "/x/m.iso", "/x/keys"
        self.refused("usage: avlinux-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME")
        self.refused("usage:", "S7XMNF0Y787118", iso, keys)
        self.refused("usage:", "S7XMNF0Y787118", iso, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", iso, keys, "a.100")
        self.refused("absolute paths", "S7XMNF0Y787118", "m.iso", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", iso, "keys", "a100")


class Pins(unittest.TestCase):
    def test_iso(self):
        self.assertEqual(pinned("ISO_NAME"), "AVL_MXe-25.3.1-E-XFCE4_x64.iso")
        self.assertEqual(pinned("ISO_BYTES"), "5166333952")
        self.assertEqual(pinned("ISO_SHA256"), "d53ee20c9b38c270080823f3463b8cd12043baa0745fd2ac82e1dd25aae30498")
        self.assertEqual(quoted("ISO_VERSION"), "AVL_MXe-25.3.1-E-XFCE4_x64 Ease December 5, 2026")
        self.assertEqual(pinned("KVER"), "7.3.6-1-liquorix-amd64")

    def test_layout(self):
        self.assertEqual([pinned(n) for n in ("ZRAM_PCT", "SAFETY_MIB", "ESP_MIB", "BOOT_MIB", "ROOT_MIN_MIB")],
                         ["100", "2", "256", "1024", "20480"])
        self.assertEqual([pinned(n) for n in ("USERNAME", "LIVE_USER", "DOMAIN", "TL", "W")],
                         ["tester", "demo", "example.dom", "/mnt/antiX", "/run/bko-avlinux"])

    def test_names_are_the_images_own(self):
        # The image's /etc/gazelle-installer-data/installer.conf, not MX's.
        self.assertEqual([pinned(n) for n in ("ESP_LABEL", "BOOT_LABEL", "ROOT_LABEL", "EFI_ID", "NVRAM_LABEL")],
                         ["EFI-SYSTEM", "boot", "rootAVL-MXe25", "AVL-MXe", "AVL-MXe"])
        self.assertLessEqual(len(pinned("ROOT_LABEL")), 16)     # ext4's limit

    def test_names_are_checked_on_the_image(self):
        # The script's own loop on the file's lines, and on MX's.
        loop = CODE[CODE.index("CONF=$L/etc/gazelle"):CODE.index("done\n", CODE.index("CONF=$L/etc/gazelle")) + 5]
        self.assertLess(CODE.index(loop), CODE.index("wipefs -aq"))
        for name, short, want in (("AVL-MXe", "AVL-MXe", 0), ("MX Linux", "MX", 1), ("AVL-MXe", "MX", 1)):
            with tempfile.TemporaryDirectory() as t:
                f = Path(t, "etc/gazelle-installer-data/installer.conf")
                f.parent.mkdir(parents=True)
                f.write_text(f"#Project Info\nName = {name}\nShortName = {short}\nVersion = 25\n")
                rc, out, err = bash(f"set -euo pipefail\n{function('die')}L={t} EFI_ID={pinned('EFI_ID')} "
                                    f"NVRAM_LABEL={pinned('NVRAM_LABEL')}\n{loop}")
                self.assertEqual(rc, want, out + err)

    def test_the_installers_commands(self):
        for want in ('live parted -s "$DISK" mklabel gpt',
                     'live parted -s --align optimal "$DISK" $p',
                     'live parted -s "$DISK" set 1 esp on',
                     'live partx -u "$DISK"',
                     'live cryptsetup --batch-mode --key-size=512 --hash=sha512 luksFormat "$ROOTP" <"$KEY"',
                     'open "$ROOTP" "$OPENED" --type luks <"$KEY"',
                     'live mkfs.msdos -F 32 -n "$ESP_LABEL" "$ESP"',
                     'live mkfs.ext4 -F "$1" -L "$2"; live tune2fs -c0 -C0 -i1m "$1"',
                     'live cp -av "${srcs[@]}" "$TL"',
                     "in_root dbus-uuidgen --ensure=/etc/machine-id",
                     'in_root update-locale "LANG=$LOCALE"',
                     "in_root passwd -l root",
                     'live mkswap -q --size "${swap}M" --file "$TL/swap/swap"',
                     'in_root grub-install --no-nvram --force-extra-removable --target=x86_64-efi "--bootloader-id=$EFI_ID" --recheck --locales=',
                     'in_root efibootmgr -qcL "$NVRAM_LABEL" -d "$DISK" -p 1 -l "/EFI/$EFI_ID/shimx64.efi"',
                     "in_root update-grub",
                     "in_root update-initramfs -u -t -k all"):
            self.assertIn(want, CODE)

    def test_what_isnt_done_on_the_rescue(self):
        # The rescue's clock, swap, firewall and crash dumps are its own.
        for never in ("hwclock", "zramswap start", "swapon ", "ufw allow", "ufw enable", "ufw reload"):
            self.assertNotIn(never, CODE)
        self.assertNotRegex(CODE, r"rm [^\n]*efivars")

    def test_systemd_is_asserted(self):
        # After live-to-installed, and once more after the packages.
        self.assertIn("== ../lib/systemd/systemd", function("init_is_systemd"))
        checks = [m.start() for m in re.finditer(r"^init_is_systemd$", CODE, re.M)]
        self.assertEqual(len(checks), 2)
        self.assertLess(CODE.index('live-to-installed $TL"'), checks[0])
        self.assertLess(CODE.index("--no-download install openssh-server"), checks[1])
        self.assertNotRegex(CODE, r"update-rc\.d|insserv|lib/sysvinit")

    def test_the_live_sessions_generator_masks_are_gone(self):
        self.assertIn("for f in systemd-fstab-generator systemd-gpt-auto-generator; do\n"
                      "    [[ ! -e $T/etc/systemd/system-generators/$f ]] || die", CODE)
        self.assertLess(CODE.index('live-to-installed $TL"'), CODE.index("systemd-gpt-auto-generator"))

    def test_services(self):
        self.assertEqual(quoted("LINKED_SERVICES"), "sudo saned")
        # zramswap stays masked, as the image has it.
        self.assertNotRegex(CODE, r"systemctl (unmask|enable|start) \"?zramswap")
        self.assertIn('[[ $(readlink "$T/etc/systemd/system/zramswap.service") == /dev/null ]] || die', CODE)
        self.assertIn("in_root systemctl enable ssh.service", CODE)
        self.assertIn('for s in ssh connman avahi-daemon; do\n    [[ $(in_root systemctl is-enabled "$s.service" 2>/dev/null) == enabled ]] || die', CODE)

    def test_steps_in_the_installers_order(self):
        cmds = ['live parted -s "$DISK" mklabel gpt', "luksFormat", "live mkfs.msdos", 'mount_target "$ROOTDEV"', "live cp -av",
                'live-to-installed $TL"', 'fstab_text "$ROOT_LUKS"', 'crypttab_text "$ROOT_LUKS"', "dbus-uuidgen --ensure=/etc/machine-id",
                "for s in $LINKED_SERVICES", 'hosts_rewrite "$T/etc/hosts"', "in_root update-locale", "in_root passwd -l root",
                "in_root_stdin chpasswd", 'live cp -a "$TL/etc/skel"', "live mkswap", "in_root grub-install",
                "in_root update-grub", "in_root update-initramfs", "--no-download install openssh-server",
                "PermitRootLogin prohibit-password", "echo BKO-AVL-INSTALL-OK"]
        start = CODE.index("[[ $# -eq 4 ]]")
        at = [CODE.index(c, start) for c in cmds]
        self.assertEqual(at, sorted(at), list(zip(at, cmds)))
        self.assertEqual(TEXT.rstrip().splitlines()[-1], "echo BKO-AVL-INSTALL-OK")

    def test_ssh_is_fetched_before_the_disk_is_touched(self):
        fetched = CODE.index("--download-only install openssh-server")
        for first in ("wipefs -aq", "live blkdiscard", "mklabel gpt", 'swapoff "$n"'):
            self.assertLess(fetched, CODE.index(first), first)
        # From Debian's own list, signatures checked, nothing removed.
        apt = re.search(r"^APT=\((.*?)\)$", CODE, re.M | re.S).group(1)
        for want in ("Dir::Etc::sourcelist=/etc/apt/sources.list.d/debian.sources", "Dir::Etc::sourceparts=-", "APT::Get::Remove=false",
                     "APT::Update::Error-Mode=any", " -y"):
            self.assertIn(want, apt)
        for never in ("allow-unauthenticated", "AllowUnauthenticated", "AllowInsecure", "trusted=yes", "--force-yes"):
            self.assertNotIn(never, CODE)

    def test_passphrase_only_on_stdin(self):
        for line in CODE.splitlines():
            if re.search(r"\$KEY\b", line):
                self.assertTrue(re.search(r'<"\$KEY"|check_passphrase "\$KEY"|grep -rlaF -f "\$KEY"', line), line)
        self.assertEqual(CODE.count("disk-passphrase"), 2)      # the keys' loop, KEY=

    def test_testers_password_is_printed_nowhere(self):
        lines = [line.strip() for line in CODE.splitlines() if re.search(r"\$\{?pw\b", line)]
        self.assertEqual(lines, ["printf '%s\\n' \"$pw\" >\"$T/root/tester-password\"",
                                 "printf '%s:%s' \"$LIVE_USER\" \"$pw\" | in_root_stdin chpasswd"])

    def test_no_backshot1_unlock(self):
        # A stock installer-made system: nothing of BackShot1's unlock.
        for word in ("unlock-key", "rd.luks.key", "bs1-", "luks-unlock"):
            self.assertNotIn(word, CODE)


class Layout(Tmp):
    @staticmethod
    def sectors(parts):
        rows = []
        for n, line in enumerate(parts.splitlines(), 1):
            m = re.fullmatch(r"mkpart primary (\d+)MiB (\d+)MiB", line)
            rows.append((n, int(m.group(1)) * 2048, (int(m.group(2)) - int(m.group(1))) * 2048))
        return rows

    def test_the_a100s_disk(self):
        # The slider at 100 %: no /home partition.
        self.assertEqual(self.out(f"mkpart_args {DISK_512G}"),
                         "mkpart primary 1MiB 257MiB\nmkpart primary 257MiB 1281MiB\nmkpart primary 1281MiB 488385MiB\n")
        self.assertEqual(self.out(f"root_mib {DISK_512G}"), "487104\n")

    def test_ends_inside_the_disk(self):
        for size in (DISK_512G, 64 << 30, 256060514304, 1000204886016, 100_000_000_001):
            parts = self.sectors(self.out(f"mkpart_args {size}"))
            self.assertEqual(len(parts), 3)
            for (_, s, z), (_, s2, _) in zip(parts, parts[1:]):
                self.assertEqual(s + z, s2)
            end = (parts[-1][1] + parts[-1][2]) * 512
            self.assertLessEqual(end, size - MIB, size)
            self.assertGreater(end, size - 4 * MIB, size)

    def test_a_small_disk_is_refused(self):
        lines = CODE[CODE.index('root_size=$(root_mib'):CODE.index("\n", CODE.index("(( root_size >="))]
        for gib, want in ((20, 1), (24, 0)):
            rc, out, err = self.sh(f"DISK=/dev/x ROOT_MIN_MIB={pinned('ROOT_MIN_MIB')} bytes={gib << 30}\n{lines}")
            self.assertEqual(rc, want, out + err)

    def test_blank_ranges(self):
        self.assertEqual(self.out(f"blank_args {DISK_512G} 512 512"), "-fv -l 4194304\n-fv -o 512105996288\n")
        self.assertEqual(self.out(f"blank_args {DISK_512G} 0 512"), "-fvz -l 4194304\n-fvz -o 512105996288\n")
        odd = 10_000_000_000
        self.assertEqual(self.out(f"blank_args {odd} 4096 512"), f"-fv -l {4 * MIB}\n-fv -o {(odd - 4 * MIB) // 4096 * 4096}\n")
        self.assertEqual(self.out(f"blank_args {odd} 0 4096"), f"-fvz -l {4 * MIB}\n-fvz -o {(odd - 4 * MIB) // 4096 * 4096}\n")

    def test_mount_options(self):
        self.assertEqual(self.out('mount_options "$EXT4_OPTS" ext4'), "noatime,lazytime,noinit_itable,async,noiversion\n")
        self.assertEqual(self.out('mount_options "$ESP_OPTS" vfat'),
                         "noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8,async,noiversion\n")


class Tabs(Tmp):
    def test_fstab(self):
        got = self.out(f"fstab_text {ROOT} {BOOT_UUID} {ESP_UUID}; swap_line")
        self.assertEqual(got, textwrap.dedent(f"""\
            # Pluggable devices are handled by uDev, they are not in fstab
            /dev/mapper/luks-{ROOT} / ext4 noatime,lazytime 1 1
            UUID={BOOT_UUID} /boot ext4 noatime,lazytime 1 1
            UUID={ESP_UUID} /boot/efi vfat noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8 0 0
            /swap/swap swap swap defaults 0 0
            """))

    def test_crypttab(self):
        # One volume: no keyscript.
        for rotational, gran, options in ((0, 512, "luks,no-read-workqueue,no-write-workqueue,discard"),
                                          (0, 0, "luks,no-read-workqueue,no-write-workqueue"), (1, 0, "luks"), (1, 512, "luks,discard")):
            self.assertEqual(self.out(f"crypttab_text {ROOT} {rotational} {gran}"), f"luks-{ROOT} UUID={ROOT} none {options}\n")


class Base(Tmp):
    def test_copy_sources(self):
        # The linuxfs's root: base.cpp's list has no srv, and run, sys, proc and
        # tmp aren't copied either.
        r = self.t / "aufs"
        for n in ("boot", "dev", "etc", "home", "media", "mnt", "opt", "proc", "root", "run", "srv", "sys", "tmp", "usr", "var"):
            (r / n).mkdir(parents=True)
        for n in ("bin", "lib", "lib64", "sbin"):
            (r / n).symlink_to(f"usr/{n}")
        got = [p[len(str(r)) + 1:] for p in self.out(f"copy_sources {r}").split()]
        self.assertEqual(got, ["boot", "bin", "dev", "etc", "lib", "media", "mnt", "root", "sbin", "usr", "var", "lib64", "opt", "home"])

    def test_hosts(self):
        f = self.file("hosts", HOSTS)
        self.assertEqual(self.out(f"hosts_rewrite {f} a100 example.dom"),
                         HOSTS.replace("127.0.1.1      mx1.example.dom mx1", "127.0.1.1    a100.example.dom a100"))
        f = self.file("hosts2", "127.0.0.1 localhost\n127.0.1.10 other\n")
        self.assertEqual(self.out(f"hosts_rewrite {f} a100 example.dom"),
                         "127.0.0.1 localhost\n127.0.1.10 other\n127.0.1.1    a100.example.dom a100\n")

    def test_dir_mode(self):
        f = self.file("adduser.conf", "#DIR_MODE=0700\nDSHELL=/bin/bash\n")
        self.assertEqual(self.out(f"dir_mode {f}"), "0700\n")
        self.file("adduser.conf", '#DIR_MODE=0700\nDIR_MODE="0750"\n')
        self.assertEqual(self.out(f"dir_mode {f}"), "0750\n")
        self.assertEqual(self.out(f"dir_mode {self.t}/none"), "0700\n")

    @unittest.skipUnless(GNU_SED, "needs GNU sed (-i with no suffix)")
    def test_the_live_user_is_renamed(self):
        for name, before, after in (
                ("passwd", "root:x:0:0:root:/root:/bin/bash\ndemo:x:1000:1000::/home/demo:/bin/bash\n",
                 "root:x:0:0:root:/root:/bin/bash\ntester:x:1000:1000::/home/tester:/bin/bash\n"),
                ("group", "sudo:x:27:demo\nscanner:x:104:saned,demo\ndemo:x:1000:\n",
                 "sudo:x:27:tester\nscanner:x:104:saned,tester\ntester:x:1000:\n"),
                ("subuid", "demo:100000:65536\n", "tester:100000:65536\n")):
            f = self.file(name, before)
            self.out(f"replace_in demo tester {f}")
            self.assertEqual(f.read_text(), after)
        f = self.file("lightdm.conf", "[Seat:*]\nautologin-user=demo\nautologin-user-timeout=0\n")
        self.out(f"replace_in demo tester {f}; replace_in 'autologin-user=' '#autologin-user=' {f}")
        self.assertEqual(f.read_text(), "[Seat:*]\n#autologin-user=tester\nautologin-user-timeout=0\n")

    @unittest.skipUnless(GNU_SED, "needs GNU sed (-i with no suffix)")
    def test_dhcp_host_name(self):
        line = re.search(r'^sed -i [^\n]*dhclient\.conf"$', CODE, re.M).group(0)
        f = self.file("etc/dhcp/dhclient.conf", "option x;\nsend host-name = gethostname();\nrequest subnet-mask, host-name,\n")
        self.out(f"T={self.t} HOST=a100\n{line}\n")
        self.assertEqual(f.read_text(), 'option x;\nsend host-name "a100";\nrequest subnet-mask, host-name,\n')


class Swap(Tmp):
    def test_swap_file(self):
        # round(sqrt(GiB)) GiB: the a100's 16 GB, an 8 GiB guest.
        for ram, want in ((16484917248, 4096), (8327016448, 3072), (6 << 30, 2048), (1 << 30, 1024), (512 * MIB, 512)):
            self.assertEqual(int(self.out(f"swap_mib {ram}")), want, ram)

    def test_zram_settings(self):
        f = self.file("zramswap", "# Compression algorithm selection\nALGO=lz4\n\n# Specifies the amount of RAM\nPERCENT=50\n\n"
                      "# static size\n#SIZE=256\nSIZE=512\nPRIORITY=100\n")
        self.assertEqual(self.out(f'zram_text {pinned("ZRAM_PCT")} {f}'), "ALGO=lz4\nPERCENT=100\nSIZE=512\nPRIORITY=100\n")


class Grub(Tmp):
    def test_cmdline(self):
        f = self.file("grub", 'GRUB_DEFAULT=0\n#GRUB_CMDLINE_LINUX_DEFAULT="x"\n'
                      'GRUB_CMDLINE_LINUX_DEFAULT="quiet threadirqs splash"\nGRUB_CMDLINE_LINUX=""\n')
        self.assertEqual(self.out(f"grub_default_params {f}"), "quiet\nthreadirqs\nsplash\n")
        self.assertIn('cmdline=$(grub_cmdline quiet threadirqs "${defparams[@]}")', CODE)
        self.assertEqual(self.out("grub_cmdline quiet threadirqs quiet threadirqs splash"), "quiet threadirqs splash\n")

    def test_cmdline_drops(self):
        self.assertEqual(self.out("grub_cmdline quiet '' resume=UUID=x RESUME_OFFSET=3 vga=ask toram=min toram=store nosplash "
                                  "BOOT_IMAGE=/antiX/vmlinuz splash quiet splash acpi=off"), "quiet splash acpi=off\n")
        self.assertEqual(self.out("grub_cmdline ''"), "\n")

    def test_nvram_entries(self):
        boot = ("BootCurrent: 0003\nBootOrder: 0003,0001,0002\n"
                "Boot0001* AVL-MXe\tHD(1,GPT,x)/\\EFI\\AVL-MXe\\shimx64.efi\n"
                "Boot0002* AVL-MXe 23\tHD(1,GPT,x)/\\EFI\\AVL-MXe\\grubx64.efi\n"
                "Boot0003* MX Linux\tHD(1,GPT,x)/\\EFI\\MX\\shimx64.efi\n"
                "Boot000A AVL-MXe\tVenHw(x)\n")
        self.assertEqual(self.out("nvram_entries AVL-MXe", boot).split(), ["0001", "000A"])
        self.assertEqual(self.out("nvram_entries AVL", boot), "")


class Ssh(Tmp):
    def test_apt_refused(self):
        plan = ("NOTE: This is only a simulation!\n"
                "Inst openssh-sftp-server (1:10.0p1-7+deb13u1 Debian:13.8/stable [amd64])\n"
                "Inst openssh-client [1:10.0p1-7] (1:10.0p1-7+deb13u1 Debian-Security:13/stable-security [amd64])\n"
                "Inst openssh-server (1:10.0p1-7+deb13u1 Debian:13.8/stable [amd64])\n"
                "Conf openssh-server (1:10.0p1-7+deb13u1 Debian:13.8/stable [amd64])\n")
        self.assertEqual(self.out("apt_refused", plan), "")
        for bad, want in (("Remv ufw [0.36.2-9]", "remove ufw"), ("Inst udev [257.8-1] (257.9-1 Debian:13)", "install udev"),
                          ("Inst libsystemd0 [257] (258 Debian:13)", "install libsystemd0"), ("Inst grub-common (2.12 Debian:13)", "install grub-common"),
                          ("Inst linux-image-amd64 (6.12 Debian:13)", "install linux-image-amd64"), ("Inst sysvinit-core (3 Debian:13)", "install sysvinit-core")):
            self.assertEqual(self.out("apt_refused", plan + bad + "\n"), want + "\n", bad)

    def test_package_changes_are_in_the_output(self):
        a = self.file("a", "openssh-client 1:10.0p1-7\nufw 0.36.2-9\nold 1\n")
        b = self.file("b", "openssh-client 1:10.0p1-7+deb13u1\nopenssh-server 1:10.0p1-7+deb13u1\nufw 0.36.2-9\n")
        self.assertEqual(self.out(f"package_changes {a} {b}").splitlines(),
                         ["upgraded: openssh-client 1:10.0p1-7 -> 1:10.0p1-7+deb13u1", "new: openssh-server 1:10.0p1-7+deb13u1", "removed: old 1"])
        self.assertIn('package_changes "$W/packages.before" "$W/packages.after" | sed \'s/^/    /\'', CODE)

    def test_ufw_stays_off(self):
        check = "grep -qx 'ENABLED=no' \"$L/etc/ufw/ufw.conf\" || die"
        self.assertLess(CODE.index(check), CODE.index("wipefs -aq"))
        self.assertEqual(re.findall(r"^.*etc/(?:default/)?ufw.*$", CODE.replace(check, ""), re.M),
                         ["grep '^ENABLED=' \"$T/etc/ufw/ufw.conf\" | sed 's/^/ufw.conf: /'"])

    def test_ssh_config(self):
        self.assertIn("PermitRootLogin prohibit-password", CODE)
        self.assertNotIn("PasswordAuthentication", CODE)
        self.assertLess(CODE.index('rm -f "$T"/etc/ssh/ssh_host_*'), CODE.index('install -m 600 -o 0 -g 0 "$KEYS/ssh_host_ed25519_key"'))
        self.assertIn('cmp -s "$KEYS/ssh_host_ed25519_key" "$T/etc/ssh/ssh_host_ed25519_key" ||', CODE)


class Passphrase(Tmp):
    def check(self, data):
        rc, out, err = self.sh(f"check_passphrase {self.file('p', data)}; echo good")
        return rc, out + err

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 512, b"~!@#$%^&*()_+ {}"):
            self.assertEqual(self.check(p), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"short", "8 to 512"), (b"x" * 513, "8 to 512"), (b"abcdefgh\n", "ends with a newline"),
                        (b"abcd\nefgh", "newline or CR"), (b"abcd\refgh", "newline or CR"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1").strip(), out.replace("avlinux-bootstrap:", ""))

    def test_the_last_search_fails_closed(self):
        # The script's own lines: a clean system passes, a leak doesn't, nor
        # does a search that grep couldn't make.
        lines = CODE[CODE.index("rc=0\nleaks="):CODE.index('step "facts"')]
        key = self.file("key", "abcdefghij0123456789")
        for d in ("etc", "root", "boot"):
            self.file(f"T/{d}/f", "nothing\n")

        def search():
            rc, out, err = self.sh(f"T={self.t}/T KEY={key}\n{lines}echo passed\n")
            self.assertNotIn("abcdefghij", out + err)
            return rc, out + err

        self.assertEqual(search(), (0, "passed\n"))
        leak = self.file("T/etc/x/crypttab", "a b abcdefghij0123456789 luks\n")
        rc, out = search()
        self.assertEqual(rc, 1)
        self.assertIn(f"the passphrase is in {leak}", out)
        leak.unlink()
        shutil.rmtree(self.t / "T/boot")
        rc, out = search()
        self.assertEqual(rc, 1, "a directory that isn't there")
        self.assertIn("the search for the passphrase failed", out)
        self.file("T/boot/f", "nothing\n")
        key.unlink()
        rc, out = search()
        self.assertEqual(rc, 1, "no key file")
        self.assertIn("the search for the passphrase failed", out)


class Guards(Tmp):
    """The erase's and the writes' guards."""

    def test_checks_come_before_the_first_write(self):
        first = min(CODE.index(w, CODE.index("[[ $# -eq 4 ]]")) for w in ("wipefs -aq", 'live blkdiscard $', 'swapoff "$n"', 'cryptsetup close "$n"'))
        for want in ('[[ $EUID -eq 0 ]] || die', "wasn't booted by UEFI", '[[ $(stat -c %s "$ISO") -eq $ISO_BYTES ]] || die',
                     '[[ $sum == "$ISO_SHA256" ]] || die', "not exactly one disk has serial", "is a USB disk", 'on_disk "$src" "$p"',
                     'on_disk "$src" "the stick"', "is mounted\"; fi", '(( root_size >= ROOT_MIN_MIB )) || die', "isn't AV Linux",
                     "Secure Boot is on", "would use other names", "it would keep SSH out"):
            self.assertLess(CODE.index(want), first, want)

    def test_disk_checks_fail_closed(self):
        self.assertIn('mps=$(lsblk -nro MOUNTPOINTS "$DISK") || die', TEXT)
        self.assertIn('tran=$(lsblk -dno TRAN "$DISK") || die', TEXT)
        self.assertIn('src=$(findmnt -nro SOURCE --target "$p") || die', TEXT)
        self.assertNotIn("[[ $(lsblk -dno TRAN", TEXT)
        self.assertIn('for p in "$ISO" "$KEYS"; do', TEXT)

    def test_holders_checked_before_the_wipe(self):
        c = CODE[CODE.index("holders="):]
        self.assertIn("also sits on $others: take it down by hand first", c)
        self.assertIn("crypt|lvm|raid*) ;; *) die", c)
        self.assertLess(c.index("also sits on $others"), c.index('cryptsetup close "$n"'))
        self.assertLess(c.index('cryptsetup close "$n"'), c.index("xargs wipefs -aq"))

    def test_disk_by_serial(self):
        # The script's own lines on a fake lsblk.
        lines = CODE[CODE.index("disks=$(lsblk"):CODE.index("DISK=$disks")]
        exe(self.bin / "lsblk", "#!/bin/sh\nprintf '%s\\n' '/dev/sda disk BKOBACKUPA' '/dev/sda1 part ' '/dev/vda disk DUP' '/dev/vdb disk DUP'"
            " '/dev/nvme0n1 disk S1' '/dev/zram0 disk ' '/dev/loop0 loop S9'\n")
        for serial, rc, want in (("S1", 0, "/dev/nvme0n1"), ("DUP", 1, "(found: /dev/vda /dev/vdb)"), ("NONE", 1, "(found: none)"),
                                 ("S9", 1, "(found: none)"), ("S", 1, "(found: none)"), (".*", 1, "(found: none)")):
            got, out, err = self.sh(f"SERIAL='{serial}'\n{lines}echo \"$disks\"\n")
            self.assertEqual(got, rc, (serial, out, err))
            self.assertIn(want, out + err)

    def test_on_disk(self):
        # /dev/sdb1 on sdb; /dev/md0 on sda and sdb; /dev/loop0 backed by a
        # file on /dev/sda2.
        exe(self.bin / "lsblk", "#!/bin/sh\nfor a; do d=$a; done\ncase $d in\n"
            "/dev/sdb1) printf '/dev/sdb1 part\\n/dev/sdb disk\\n' ;;\n"
            "/dev/md0) printf '/dev/md0 raid1\\n/dev/sda1 part\\n/dev/sda disk\\n/dev/sdb2 part\\n/dev/sdb disk\\n' ;;\n"
            "/dev/loop0) printf '/dev/loop0 loop\\n' ;;\n"
            "/dev/sda2) printf '/dev/sda2 part\\n/dev/sda disk\\n' ;;\n"
            "/dev/bad) exit 1 ;;\n"
            "/dev/odd) printf '/dev/odd mpath\\n' ;;\nesac\n")
        exe(self.bin / "losetup", "#!/bin/sh\necho '/srv/x.img  '\n")
        exe(self.bin / "findmnt", "#!/bin/sh\necho '/dev/sda2[/srv]'\n")
        fn = function("on_disk")
        self.assertIn("[[ -b $s ]] || return 0", fn)
        fn = fn.replace("[[ -b $s ]]", "[[ $s == /dev/* ]]")
        for src, disk, want in (("/dev/sdb1", "/dev/sda", 0), ("/dev/sdb1[/@]", "/dev/sdb", 1), ("/dev/md0", "/dev/sda", 1),
                                ("/dev/md0", "/dev/nvme0n1", 0), ("/dev/loop0", "/dev/sda", 1), ("/dev/loop0", "/dev/sdb", 0),
                                ("tmpfs", "/dev/sda", 0), ("/dev/odd", "/dev/sda", 1), ("/dev/bad", "/dev/sda", 1), ("", "/dev/sda", 1)):
            rc, out, err = self.sh(f"DISK={disk}\n{fn}on_disk '{src}' it\necho fine\n")
            self.assertEqual(rc, want, (src, disk, out, err))
            self.assertEqual("fine" in out, want == 0, (src, disk, out))

    def test_cleanup_never_takes_a_neighbours_mount(self):
        m = re.search(r'grep -qE "(\^\$W[^"]*)"; then', function("cleanup"))
        pat = bash(f'W=/run/bko-avlinux; printf %s "{m.group(1)}"')[1]
        self.assertRegex("/run/bko-avlinux", pat)
        self.assertRegex("/run/bko-avlinux/live/dev", pat)
        self.assertNotRegex("/run/bko-avlinux-other", pat)
        # Only processes whose root is in our own tree are stopped.
        self.assertIn('[[ $r == "$W"/* ]] && echo "${p#/proc/}"', function("in_chroot_procs"))
        self.assertNotRegex(CODE, r"\b(pkill|killall)\b")

    @staticmethod
    def write_lists():
        return [re.search(rf'^{n}="([^"]*)"', TEXT, re.M | re.S).group(1).split()
                for n in ("WRITE_FILES", "PLACE_FILES", "WRITE_DIRS")]

    def test_every_write_is_checked(self):
        """Each literal path under $T that the script writes from outside the
        chroot, after the copy, is in the lists check_writes goes by."""
        files, place, dirs = self.write_lists()
        after = CODE[CODE.index("\ncheck_writes\n"):]
        through = set(re.findall(r'>{1,2}"\$T/([^"$]+)"', after)) | set(re.findall(r'\breplace_in [^\n]*? "\$T/([^"$]+)"', after))
        through |= set(re.findall(r'\bcp "\$T/[^"$]+" "\$T/([^"$]+)"', after))
        self.assertGreater(len(through), 12)
        self.assertEqual(sorted(through - set(files)), [])
        for f in ("swap/swap", "etc/adjtime", "etc/dhcp/dhclient.conf", "etc/default/grub",
                  "root/.ssh/authorized_keys", "etc/default/grub.d/zz-bko-build-no-os-prober.cfg") \
                + tuple(f"etc/{x}" for x in ("group", "gshadow", "passwd", "shadow", "subuid", "subgid", "lightdm/lightdm.conf")):
            self.assertIn(f, files)
        for f in ("etc/localtime", "etc/machine-id", "etc/ssh/ssh_host_ed25519_key"):
            self.assertIn(f, place)
            self.assertNotIn(f, files)
        for d in ("etc", "etc/ssh", "etc/default", "root/.ssh", "swap", "boot/uefi-mt", "var/lib/apt/lists", "var/cache/apt/archives"):
            self.assertIn(d, dirs)
        # Before the first of them, and again after the packages' scripts ran.
        checks = [m.start() for m in re.finditer(r"^check_writes$", CODE, re.M)]
        self.assertEqual(len(checks), 2)
        self.assertLess(CODE.index("live cp -av"), checks[0])
        self.assertLess(CODE.index("--no-download install openssh-server"), checks[1])
        self.assertLess(checks[1], CODE.index('"$T/root/.ssh/authorized_keys"'))

    def run_check(self, links):
        """check_writes on a fake target holding LINKS {path: link target}."""
        if not shtools.gnu("realpath"):
            self.skipTest("check_writes needs GNU realpath (-m) (on a Mac, Homebrew's coreutils)")
        files, place, dirs = self.write_lists()
        with tempfile.TemporaryDirectory() as t:
            root = Path(t, "target")
            for d in ("etc/default", "etc/ssh", "var/lib/dbus", "usr/sbin", "root", "swap"):
                (root / d).mkdir(parents=True, exist_ok=True)
            Path(t, "outside").mkdir()
            for p, to in links.items():
                if (root / p).is_dir():
                    (root / p).rmdir()
                (root / p).parent.mkdir(parents=True, exist_ok=True)
                (root / p).symlink_to(to)
            rc, out, err = self.sh(f"T='{root}'\nTR=$(realpath \"$T\")\nWRITE_FILES='{' '.join(files)}'\nPLACE_FILES='{' '.join(place)}'\n"
                                   f"WRITE_DIRS='{' '.join(dirs)}'\n" + function("check_writes") + "check_writes\necho fine\n")
            return rc, out + err

    def test_check_writes_on_a_fake_target(self):
        rc, out = self.run_check({"etc/localtime": "/usr/share/zoneinfo/America/New_York",
                                  "var/lib/dbus/machine-id": "/etc/machine-id", "etc/hostname": "default/hostname"})
        self.assertEqual((rc, "fine" in out), (0, True), out)
        for links, what in (({"etc/fstab": "/etc/fstab"}, "/etc/fstab resolves"),
                            ({"etc/timezone": "../../outside/tz"}, "/etc/timezone resolves"),
                            ({"etc/ssh": "/etc/ssh"}, "/etc/ssh/sshd_config.d/10-backshot1.conf resolves"),
                            ({"root": "/root"}, "/root/tester-password resolves"),
                            ({"swap": "/swap"}, "/swap/swap resolves"),
                            ({"var/lib/dbus": "/var/lib/dbus"}, "/var/lib/dbus resolves")):
            with self.subTest(links=links):
                rc, out = self.run_check(links)
                self.assertEqual(rc, 1, out)
                self.assertIn(what, out)
                self.assertIn("outside the target", out)


class SecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """The Secure Boot refusal (secure_boot_on, run on the rescue stick, whose
    od is uutils'): the kernel isn't signed."""
    SB_TEXT = TEXT
    SB_ASSIGN = "SECURE_BOOT_VAR="
    SB_CALL = 'if secure_boot_on "$SECURE_BOOT_VAR"; then\n    die "Secure Boot is on'
    SB_AFTER = ("findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs",)
    SB_BEFORE = ("wipefs -aq",)

    def sb_body(self):
        return function("secure_boot_on")

    def sb_run(self, v, first):
        return shtools.sb_check(function("die") + self.sb_body(), v, first, bash=BASH)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for f in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{f.name}: {r.stderr}")
            self.assertTrue(os.access(f, os.X_OK), f.name)

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-S", "warning", str(SCRIPT), str(QEMU)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_qemu_usage(self):
        for args in ([], ["/a.img"], ["/a.img", "/m.iso", "/tools"]):
            r = subprocess.run([BASH, str(QEMU), *args], capture_output=True, text=True, timeout=30)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("usage: avlinux-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]", r.stderr)

    def test_janitor_row(self):
        rows = [line.split("\t") for line in (TESTVM / "janitor-rules.tsv").read_text().splitlines() if not line.startswith("#")]
        ours = [r for r in rows if r[0] == "/mnt/bko-ram/avlinux-wt"]
        self.assertEqual(len(ours), 1)
        self.assertEqual(ours[0][1:6], ["record", "-", "report", "-", "*"])
        self.assertIn("avlinux-bootstrap-qemu.sh", ours[0][6])
        self.assertTrue(any(r[0] == "/bkoscratch/*-wt" for r in rows))

    def test_bs1_all_row(self):
        rows = [r for r in json.loads((BS1 / "bs1-all/rows.json").read_text())["rows"] if r["id"] == "bs-avlinux"]
        self.assertEqual(len(rows), 1)
        b = rows[0]["bootstrap"]
        self.assertEqual((b["script"], b["inputs"][0]["name"]), (SCRIPT.name, pinned("ISO_NAME")))
        self.assertEqual(b["ok"], CODE.rstrip().splitlines()[-1].removeprefix("echo "))


class Rehearsal(Tmp):
    def test_pins_come_from_the_script(self):
        for n in ("ISO_NAME", "ISO_BYTES", "KVER"):
            line = re.search(rf"^{n}=\$\(sed [^\n]*\)$", QTEXT, re.M).group(0)
            rc, out, err = bash(f'set -euo pipefail\nHERE={SCRIPT.parent}\n{line}\nprintf %s "${n}"')
            self.assertEqual((rc, out), (0, pinned(n)), err)

    def test_nothing_of_mx_is_left(self):
        # Its two volumes, its sysvinit, its names.
        for word in ("HOME_LUKS", "decrypt_keyctl", "runlevel", "elogind", "EFI/MX", "MX Linux", "rootMX", "bko-mx", "UFW_INSTALLED", "vm mx"):
            self.assertNotIn(word, QCODE)

    def test_drive_layout(self):
        for want in ("P=$B/backshot1/avlinux\n", "KD=$B/backshot1/keys\n", 'put "$HERE/avlinux-bootstrap.sh" "$P/avlinux-bootstrap.sh" 755',
                     'put "$ISO" "$P/$ISO_NAME" 644', "for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put",
                     "bash $P/avlinux-bootstrap.sh $SERIAL $P/$ISO_NAME $KD $HOST", "grep -qx BKO-AVL-INSTALL-OK"):
            self.assertIn(want, QTEXT)
        # The ISO fits on the drive, with room for BackShot1's scripts.
        gib = int(re.search(r'^truncate -s (\d+)G "\$W/drive\.raw"$', QTEXT, re.M).group(1))
        mib = int(re.search(r'"\$W/drive\.raw" (\d+)M$', QTEXT, re.M).group(1))
        self.assertLess(mib, gib * 1024 - 2)
        self.assertGreater(mib * MIB, int(pinned("ISO_BYTES")) + (1 << 30))
        # The rehearsal's own directory on the stick isn't in the script's way.
        self.assertIn("R=/run/avlinux-rehearse ", QTEXT)
        self.assertFalse("/run/avlinux-rehearse".startswith(pinned("W")))
        self.assertIn(f"'! grep -qsE \\\" {pinned('W')}[ /]\\\"", QTEXT)

    def test_boots(self):
        # ("avlinux", "-"): a guest's only (test_make_avlinux.py).
        self.assertEqual(re.findall(r"^\s*vm (\S+) (\S+)$", QCODE, re.M),
                         [("rescue", "rescue"), ("avlinux", "-"), ("avlinux", "drive"), ("avlinux-drive", "drive")])
        # The passphrase is typed at the first boot only.
        self.assertEqual(re.findall(r"^\s*typer (\S+)", QCODE, re.M), ["avlinux"])
        self.assertEqual(re.findall(r"^\s*booted (\S+)$", QCODE, re.M), ["avlinux", "avlinux-drive"])
        self.assertEqual(len(re.findall(r'^    on root "sh \$BS1/bs1-adopt" ', QCODE, re.M)), 2)
        self.assertEqual(expect('echo "$HOST $TDEV $TP $SIZE"'), f"avltest /dev/nvme0n1 /dev/nvme0n1p {DISK_512G}\n")

    def test_port_is_its_own(self):
        port = int(re.search(r"^PORT=\$\{5:-(\d+)\}$", QTEXT, re.M).group(1))
        for other in (TESTVM / "realworld").glob("*-qemu.*"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"\b({port}|{port + 1})\b", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))
        self.assertIn('port_free "$((PORT + 1))" || die', QTEXT)

    def test_passphrase_never_on_a_command_line(self):
        self.assertNotIn('$(cat "$PASS")', QCODE)
        self.assertNotRegex(QCODE, r"\$\(<\s*\"?\$PASS")
        for line in QCODE.splitlines():
            if "$PASS" in line:
                self.assertRegex(line, r'>"\$PASS"|<"\$PASS"|grep -qaF -f "\$PASS" |type-luks-passphrase\.py|cp -p ', line)

    def test_ssh_goes_under_timeout(self):
        for line in QCODE.splitlines():
            if re.search(r"(^|[\s;&|(])(ssh|scp) \"\$\{", line):
                self.assertRegex(line, r"timeout --foreground \S+ (ssh|scp) ", line)

    def test_vm(self):
        for args, rescue in (("rescue rescue", True), ("avlinux drive", False), ("avlinux-drive drive", False)):
            argv = self.vm(args)
            self.assertIn("nvme,drive=internal,serial=BKOAVLTEST", argv)
            self.assertIn("usb-storage,bus=usb.0,drive=drive,serial=BKOBACKUPA", argv)
            self.assertEqual("bootindex=1" in " ".join(argv), rescue)
            self.assertEqual([a for a in argv if a.startswith("virtio-blk-pci")],
                             ["virtio-blk-pci,drive=dup1,serial=BKODUPSERIAL", "virtio-blk-pci,drive=dup2,serial=BKODUPSERIAL",
                              "virtio-blk-pci,drive=holder,serial=BKOHOLDER"] if rescue else [])
            # Secure Boot's firmware with an empty store: off.
            self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", argv)
            self.assertIn("driver=cfi.pflash01,property=secure,value=on", argv)
            self.assertIn("user,id=n,hostfwd=tcp:127.0.0.1:3067-:22", argv)
            self.assertEqual(argv[argv.index("-m") + 1], "8192")
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"', QTEXT)

    def test_refusals_match_the_scripts_words(self):
        """What the script says at each refusal, its own words with the
        rehearsal's names in, fits the pattern the rehearsal looks for."""
        names = ("ISO_BYTES=5166333952 ISO_NAME=x.iso ISO_SHA256=y R=/run/avlinux-rehearse DUP=BKODUPSERIAL drive_serial=BKOBACKUPA TDEV=/dev/nvme0n1\n"
                 "stat() { echo 2; }\n")
        want = dict(re.findall(r'^\s*refused "([^"]*)" "((?:[^"\\]|\\.)*)"', QTEXT, re.M))
        self.assertEqual(len(want), 7)
        for what, words, given in (
                ("an ISO of another size", r"\$ISO is \$\(stat [^\n]*?bytes, not [^\n]*?\)", "ISO=/run/avlinux-rehearse/short.iso"),
                ("an ISO of the right size with other bytes", r"\$ISO's sha256 is \$sum, not [^\"]*", f"ISO=/run/avlinux-rehearse/other.iso sum={'a' * 64}"),
                ("a serial no disk has", r"not exactly one disk has serial [^\n]*\)\)?", "SERIAL=NOSUCHSERIAL0 disks="),
                ("a serial two disks share", r"not exactly one disk has serial [^\n]*\)\)?", "SERIAL=BKODUPSERIAL disks=$'/dev/vda\\n/dev/vdb'"),
                ("a USB disk (the drive)", r"\$DISK \(serial \$SERIAL\) is a USB disk", "DISK=/dev/sdb SERIAL=BKOBACKUPA"),
                ("the disk holding KEYS_DIR", r"\$2 is on \$DISK", "DISK=/dev/vdc; set -- x /run/avlinux-rehearse/holder"),
                ("the target with its ESP mounted", r"something on \$DISK is mounted", "DISK=/dev/nvme0n1")):
            with self.subTest(what=what):
                line = next(x for x in TEXT.splitlines() if "die \"" in x and re.search(words, x))
                said = re.search(r'die "(.*)"(?:; (?:fi|continue; fi))?$', line).group(1)
                rc, out, err = bash(f'{names}{given}\nprintf "%s\\n" "avlinux-bootstrap: {said}"\nprintf "%s" "{want[what]}"')
                self.assertEqual(rc, 0, err)
                msg, pat = out.split("\n", 1)
                r = subprocess.run(["grep", "-qE", pat], input=msg + "\n", text=True)
                self.assertEqual(r.returncode, 0, (msg, pat))

    def test_nvram_first(self):
        good = ("BootCurrent: 0001\nTimeout: 0 seconds\nBootOrder: 0004,0001,0002\nBoot0001* UiApp\tFvVol(x)\n"
                "Boot0004* AVL-MXe\tHD(1,GPT,5,0x800,0x80000)/\\EFI\\AVL-MXe\\shimx64.efi\n")
        fn = function("nvram_first", QTEXT)
        for text, ok in ((good, True), (good.replace("0004,0001", "0001,0004"), False), (good.replace("shimx64", "grubx64"), False),
                         (good + "Boot0005* AVL-MXe\tHD(1,GPT,6)/\\EFI\\AVL-MXe\\shimx64.efi\n", False), ("", False),
                         # shim's own entry, by its CSV file, beside ours: noted in the facts, no failure.
                         (good + "Boot0005* MX Linux\tHD(1,GPT,5)/\\EFI\\AVL-MXe\\shimx64.efi\n", True),
                         (good.replace("* AVL-MXe", "* AVL-MXe2"), False)):
            self.assertEqual(bash(f"{fn}nvram_first {self.file('nvram', text)}")[0] == 0, ok, text)


class Expectations(Tmp):
    """What the rehearsal wants of the installed system is what the bootstrap's
    own functions make."""

    def test_table(self):
        for guest, size in (("", DISK_512G), ("avlinux25luks", 32 << 30)):
            table = expect('printf %s "$TABLE"', guest)
            parts = Layout.sectors(self.out(f"mkpart_args {size}"))
            self.assertEqual([tuple(int(x) for x in line.split()[:3]) for line in table.splitlines()], parts)
            dump = "".join(f'/dev/x{n} : start= {s}, size= {z}, type={line.split()[3]}, uuid=X, name="primary"\n'
                           for (n, s, z), line in zip(parts, table.splitlines()))
            rc, out, err = bash("set -euo pipefail\n" + EXPECT + "table_of", dump)
            self.assertEqual((rc, out.rstrip("\n")), (0, table), err)

    def test_fstab_and_crypttab(self):
        self.assertEqual(expect(f"want_fstab {ROOT} {BOOT_UUID} {ESP_UUID}"), self.out(f"fstab_text {ROOT} {BOOT_UUID} {ESP_UUID}; swap_line"))
        self.assertEqual(expect(f"installer_crypttab {ROOT}"), self.out(f"crypttab_text {ROOT} 0 512"))

    def test_names(self):
        for n in ("ESP_LABEL", "BOOT_LABEL", "ROOT_LABEL"):
            self.assertRegex(QTEXT, rf'= "[^"]*\b{re.escape(pinned(n))}\b[^"]*"\n')
        self.assertEqual(pinned("EFI_ID"), pinned("NVRAM_LABEL"))
        files = expect("echo $ESP_FILES").split()
        self.assertEqual({f.split("/")[1] for f in files}, {"BOOT", "debian", pinned("EFI_ID")})

    def test_command_line(self):
        pat = re.search(r"grep -qxE '([^']*BOOT_IMAGE[^']*)' /proc/cmdline", QTEXT).group(1).replace("${KVER//[.+]/.}", "7.3.6-1-liquorix-amd64")
        words = self.out("grub_cmdline quiet threadirqs quiet threadirqs splash").strip()
        ours = f"BOOT_IMAGE=/vmlinuz-7.3.6-1-liquorix-amd64 root=UUID={ROOT} ro {words}"
        built_in = "audit=0 intel_pstate=disable amd_pstate=disable split_lock_detect=off "
        for line, ok in ((built_in + ours, True), (ours, True), (built_in + ours + " ", True), (built_in + ours + " init=/x", False),
                         (built_in + ours.replace(" threadirqs", ""), False), (built_in, False)):
            r = subprocess.run(["grep", "-qxE", pat], input=line + "\n", text=True)
            self.assertEqual(r.returncode == 0, ok, line)


class RehearsalBs1(Tmp):
    """The rehearsal's BackShot1 half, and what bs1-qemu.py is given."""

    def test_stages_what_backshot1_stage_does(self):
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', (BS1 / "backshot1").read_text(), re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M).group(1).split()
        self.assertEqual(ours, m.group(1).split(","))
        self.assertIn('"$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"', QTEXT)

    def test_hands_the_disk_to_bs1_qemu(self):
        tool = (BS1 / "bs1-qemu.py").read_text()
        call = re.search(r'^    python3 "\$HERE/backshot1/bs1-qemu\.py" (.*?) >"\$W/bs1-qemu\.log" 2>&1$', QTEXT, re.M | re.S).group(1).replace("\\\n", " ")
        self.assertEqual(call.split()[:4], ['"$IMG"', '"$G"', '"$TOOLS"', '"$BS1_W"'])
        flags = re.findall(r"--[a-z-]+", call)
        self.assertEqual(sorted(flags), ["--adopted", "--discard-on-pass", "--luks-monitor", "--luks-typed", "--port"])
        for f in flags:
            self.assertIn(f'ap.add_argument("{f}"', tool)
        # Its drive has the label adopt's record names, and the guest's files
        # their names; its boots use our variables (no --no-secure-boot).
        label = re.search(r'^SERIAL, LABEL = "\w+", "(\w+)"$', tool, re.M).group(1)
        self.assertRegex(QTEXT, rf"(?m)^LABEL={label}\b")
        for f in ("id_ed25519", "uefi-vars.fd", "vm-run-options", "luks-passphrase"):
            self.assertIn(f'"$G/{f}"', QTEXT)
            self.assertIn(f, tool)
        self.assertIn('ln -s "$INTERNAL" "$G/avlinux.qcow2"', QTEXT)
        self.assertIn('echo "--uefi --guest-vars uefi-vars.fd --memory $MEMORY" >"$G/vm-run-options"', QTEXT)
        # The passphrase by a link that holds when WORK_DIR has been moved.
        for line in ("PASS=$K/disk-passphrase\n", "K=$W/keys\n", "G=$W/guest\n", 'ln -s ../keys/disk-passphrase "$G/luks-passphrase"'):
            self.assertIn(line, QTEXT)

    def test_a_pass_deletes_the_bulk_and_a_failure_keeps_it(self):
        end = QTEXT[QTEXT.index("if ((${#fails[@]})); then echo \"FAILED"):]
        self.assertLess(end.index("exit 1"), end.index("rm -f"))
        for f in ("stick.img", "stick.qcow2", "drive.raw", "dup1.raw", "dup2.raw", "holder.raw"):
            self.assertIn(f'"$W/{f}"', end)
        self.assertIn('"$INTERNAL"', end)
        self.assertEqual(QTEXT.rstrip().splitlines()[-1], "echo PASS")


class Leaks(Tmp):
    """The rehearsal's searches for the passphrase: a leak is found, and a
    search that couldn't be made doesn't pass."""

    KEY = "abcdefghij0123456789wxyz"

    def setUp(self):
        super().setUp()
        self.key = self.file("keys/disk-passphrase", self.KEY)

    def search(self, fn, on="", *args):
        """FN's exit status and what it printed, never the passphrase."""
        rc, out, err = bash(f"set -uo pipefail\nPASS={self.key}\n{on}\n{function(fn, QTEXT)}{fn} {' '.join(map(str, args))}\n", env=self.env())
        self.assertNotIn(self.KEY, out + err)
        return rc, out + err

    def passes(self, fn, on="", *args):
        return self.search(fn, on, *args)[0] == 0

    def test_no_pass(self):
        clean, leak = self.file("a.log", "nothing\n"), self.file("b.log", b"\x00x " + self.KEY.encode() + b"\n")
        self.assertTrue(self.passes("no_pass", "", clean, clean))
        self.assertFalse(self.passes("no_pass", "", clean, leak))
        self.assertFalse(self.passes("no_pass", "", clean, self.t / "gone.log"), "a log that isn't there")
        self.key.unlink()
        self.assertFalse(self.passes("no_pass", "", clean), "no passphrase to look for")

    def test_no_leak(self):
        # "on" runs the guest's command here, with /run in our directory.  Its
        # grep notes each search and fails the first $(cat fail) of them, as
        # when a log goes away under it; its sleep doesn't.
        run, tries, fail = self.t / "run", self.t / "tries", self.file("fail", "0")
        run.mkdir()
        guest = self.file("guest.sh", f"""\
sleep() {{ :; }}
grep() {{
    echo >>{tries}
    [ $(wc -l <{tries}) -gt $(cat {fail}) ] || {{ echo "grep: rotated.log: gone" >&2; return 2; }}
    command grep "$@"
}}
""")
        here = f'on() {{ shift; bash -c ". {guest}; ${{1//\\/run\\/bko-pw/{run}/bko-pw}}"; }}'
        etc, clean, gone = self.t / "etc", self.t / "clean", self.t / "gone"
        self.file("clean/f", "nothing\n")

        def search(*dirs, failing=0):
            tries.write_text("")
            fail.write_text(str(failing))
            rc, out = self.search("no_leak", here, *dirs)
            self.assertEqual(list(run.iterdir()), [], "the pattern's file is left on /run")
            return rc == 0, len(tries.read_text()), out

        self.assertEqual(search(clean), (True, 1, ""))
        leak = self.file("etc/x/crypttab", f"a b {self.KEY} luks\n")
        ok, n, out = search(clean, etc)
        self.assertEqual((ok, n), (False, 1))
        self.assertIn(str(leak), out)
        # A search that fails is made again, and is no pass if it goes on so.
        ok, n, out = search(clean, gone)
        self.assertEqual((ok, n), (False, 3), "a directory that isn't there")
        self.assertRegex(out, rf"\(grep: 2\).*{gone}: No such file")
        self.assertEqual(search(clean, failing=2), (True, 3, ""))
        ok, n, out = search(clean, failing=3)
        self.assertEqual((ok, n), (False, 3))
        self.assertIn("rotated.log: gone", out)
        # A leak is one whatever else failed, before it or beside it.
        for dirs, failing, tried in (((etc, gone), 0, 1), ((gone, etc), 0, 1), ((etc,), 1, 2)):
            ok, n, out = search(*dirs, failing=failing)
            self.assertEqual((ok, n), (False, tried), dirs)
            self.assertIn(str(leak), out)
        for broken in ("on() { return 255; }", "on() { :; }", here.replace("shift;", "shift; exec </dev/null;")):
            self.assertFalse(self.passes("no_leak", broken, clean), broken)

    def watch(self):
        sh = re.search(r"""^cat >"\$W/pw-watch\.sh" <<'SH'\n(.*?)^SH$""", QTEXT, re.M | re.S).group(1)
        return self.file("pw-watch.sh", sh)

    def test_watch_without_a_key(self):
        # Nothing to look for is said as a hit.
        hits = self.t / "hits"
        subprocess.run(["sh", str(self.watch()), str(self.t / "nokey"), str(hits), str(self.file("stop", ""))], timeout=30)
        self.assertIn("no key", hits.read_text())
        self.assertIn('"the watch never ran" >>"$W/pw-hits.txt"', QTEXT)

    @unittest.skipUnless(os.path.isdir("/proc/self"), "needs Linux's /proc")
    def test_watch_sees_an_environment(self):
        hits, stop = self.t / "hits", self.t / "stop"
        leaker = subprocess.Popen(["sleep", "60"], env={**os.environ, "SECRET": self.KEY})
        w = subprocess.Popen(["sh", str(self.watch()), str(self.key), str(hits), str(stop)])
        try:
            end = time.monotonic() + 30
            while time.monotonic() < end and not (hits.exists() and hits.read_text()):
                time.sleep(0.1)
        finally:
            stop.write_text("")
            leaker.kill()
            leaker.wait()
            w.wait(timeout=30)
        self.assertIn(f"{leaker.pid} sleep environ", hits.read_text())


class GuestChecks(Tmp):
    """The rehearsal's checks for the guest, run here with fake tools: what
    must pass passes, and one thing wrong fails."""

    NAMES = ("PID1", "MOUNTED", "UFW_OFF", "SWAP", "RUNNING", "TESTER", "FACTS", "SEEN", "REC_FIELDS", "MOUNT_DRIVE", "ADOPT_FILES", "LUKS_FILES")

    def run_check(self, name, *args, paths=()):
        """NAME's text as the guest's shell runs it, its $1.. ARGS, each path in
        PATHS' (old, new) pairs replaced."""
        text = expect(f'printf %s "${name}"')
        for old, new in paths:
            self.assertIn(old, text)
            text = text.replace(old, str(new))
        rc, out, err = bash("set -- " + " ".join(f"'{a}'" for a in args) + "\n" + text, env=self.env())
        return rc, out + err

    def test_syntax(self):
        for shell in {BASH, shutil.which("dash") or BASH}:
            for n in self.NAMES:
                r = subprocess.run([shell, "-n", "-c", expect(f'printf %s "${n}"')], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, f"{n} ({shell}): {r.stderr}")

    def test_pid1(self):
        (self.t / "systemd").mkdir()
        for comm, run, cmdline, ok in (("systemd", "systemd", "ro quiet", True), ("init", "systemd", "ro quiet", False), ("systemd", "none", "ro quiet", False),
                                       ("systemd", "systemd", "ro init=/bin/sh", False)):
            paths = (("/proc/1/comm", self.file("comm", comm + "\n")), ("/run/systemd/system", self.t / run), ("/proc/cmdline", self.file("cmdline", cmdline + "\n")))
            self.assertEqual(self.run_check("PID1", paths=paths)[0] == 0, ok, (comm, run, cmdline))

    def mounts(self, **change):
        g = {"/": f"/dev/mapper/luks-{ROOT}", "/boot": "/dev/nvme0n1p2", "/boot/efi": "/dev/nvme0n1p1", "home": "/", "fs": "ext4", "under": "/dev/nvme0n1p3"}
        g.update(change)
        exe(self.bin / "findmnt", "#!/bin/sh\ncase \"$2 $3\" in\n" + "".join(f"'SOURCE {m}') echo '{g[m]}' ;;\n" for m in ("/", "/boot", "/boot/efi"))
            + f"'TARGET --target') echo '{g['home']}' ;;\n'FSTYPE /') echo {g['fs']} ;;\n'FSTYPE /boot') echo ext4 ;;\n'FSTYPE /boot/efi') echo vfat ;;\nesac\n")
        exe(self.bin / "readlink", "#!/bin/sh\necho \"$2\"\n")
        exe(self.bin / "cryptsetup", f"#!/bin/sh\n[ \"$2\" = luks-{ROOT} ] && printf '%s\\n' '/dev/mapper/$2 is active and is in use.' '  type:    LUKS2' '  device:  {g['under']}'\n")
        return self.run_check("MOUNTED", ROOT)

    def test_mounted(self):
        rc, out = self.mounts()
        self.assertEqual(rc, 0, out)
        for change in ({"/": "/dev/nvme0n1p3"}, {"/boot": "/dev/nvme0n1p1"}, {"fs": "btrfs"}, {"home": "/home"}, {"under": "/dev/nvme0n1p4"}):
            self.assertNotEqual(self.mounts(**change)[0], 0, change)

    def test_swap_file(self):
        for names, st, ok in (("/swap/swap", "600 root 3221225472", True), ("/swap/swap\\n/dev/zram0", "600 root 3221225472", True),
                              ("/dev/zram0", "600 root 3221225472", False), ("/swap/swap", "644 root 3221225472", False),
                              ("/swap/swap", "600 root 4294967296", False)):
            exe(self.bin / "swapon", f"#!/bin/sh\nprintf '{names}\\n'\n")
            exe(self.bin / "stat", f"#!/bin/sh\necho '{st}'\n")
            self.assertEqual(self.run_check("SWAP")[0] == 0, ok, (names, st))
        # The rehearsal's 8 GiB of RAM (a little less in Linux's count) give that size.
        self.assertEqual(self.out(f"swap_mib {8131852 * 1024}"), f"{3221225472 // MIB}\n")

    def test_ufw_off(self):
        for status, ok in (("inactive", True), ("active", False)):
            exe(self.bin / "ufw", f"#!/bin/sh\necho 'Status: {status}'\n")
            self.assertEqual(self.run_check("UFW_OFF")[0] == 0, ok)

    def test_running(self):
        for gone in ("none", "connman", "display-manager"):
            exe(self.bin / "systemctl", f"#!/bin/sh\n[ \"$1 $2\" = 'is-active -q' ] && [ \"$3\" != {gone}.service ]\n")
            rc, out = self.run_check("RUNNING")
            self.assertEqual(rc == 0, gone == "none", out)
            if gone != "none":
                self.assertIn(f"not active: {gone}.service", out)

    def test_tester(self):
        perl = shutil.which("perl")
        hashed = perl and subprocess.run([perl, "-e", 'print crypt("Secret123", q($6$abcdefgh$)) // ""'], capture_output=True, text=True).stdout
        if not hashed or not hashed.startswith("$6$"):
            self.skipTest("no perl here, or its crypt has no SHA-512 (a Mac's)")
        # getpwnam as the guest's: tester's hash, whoever runs this.
        self.file("hash", hashed)
        exe(self.bin / "perl", f"#!/bin/sh\nexec {perl} -e 'BEGIN {{ *CORE::GLOBAL::getpwnam = sub {{ open(H, \"<\", \"{self.t}/hash\"); ($_[0], scalar <H>) }} }}' \"$@\"\n")
        exe(self.bin / "id", "#!/bin/sh\ncase \"$*\" in '-u tester') echo 1000 ;; '-nG tester') echo 'tester lp sudo users' ;; *) exit 1 ;; esac\n")
        exe(self.bin / "stat", "#!/bin/sh\necho '600 root'\n")
        for pw, locked, ok in (("Secret123\n", "L", True), ("Secret124\n", "L", False), ("\n", "L", False), ("Secret123\n", "P", False)):
            exe(self.bin / "passwd", f"#!/bin/sh\necho 'root {locked} 2026-12-20 0 99999 7 -1'\n")
            rc, out = self.run_check("TESTER", paths=(("</root/tester-password", f"<{self.file('tester-password', pw)}"),))
            self.assertEqual(rc == 0, ok, (pw, locked, out))

    def seen(self, failed="", cmdline="ro quiet\n", swaps="", state="", hosts=""):
        exe(self.bin / "systemctl", f"#!/bin/sh\ncase $1 in --failed) printf '{failed}' ;; is-enabled) echo masked; exit 1 ;; esac\n")
        exe(self.bin / "swapon", f"#!/bin/sh\nprintf '{swaps}'\n")
        exe(self.bin / "connmanctl", f"#!/bin/sh\nprintf '{state}'\n")
        exe(self.bin / "timeout", "#!/bin/sh\nshift\nexec \"$@\"\n")
        exe(self.bin / "getent", f"#!/bin/sh\nprintf '{hosts}'\n")
        exe(self.bin / "df", "#!/bin/sh\nprintf 'Avail  Size Use%%\\n 480M  974M  48%%\\n'\n")
        rc, out = self.run_check("SEEN", paths=(("/proc/cmdline", self.file("cmdline", cmdline)),))
        self.assertEqual(rc, 0, out)
        return out.splitlines()

    def test_notes(self):
        self.assertEqual(self.seen(), ["failed units: none", "words before BOOT_IMAGE=: none", "zram: no swap on it; zramswap.service masked",
                                       "ConnMan: unknown", "a name looked up: no answer", "/boot: 480M 974M 48% (free, size, used)"])
        self.assertEqual(self.seen("a.service loaded failed failed A\\nb.service loaded failed failed B\\n",
                                   f"audit=0 split_lock_detect=off BOOT_IMAGE=/vmlinuz-x root=UUID={ROOT} ro\n", "/dev/zram0 7.8G\\n/swap/swap 3G\\n",
                                   "  State = online\\n  OfflineMode = False\\n  SessionMode = False\\n", "2a04::644   debian.map.fastlydns.net deb.debian.org\\n"),
                         ["failed units: a.service b.service", "words before BOOT_IMAGE=: audit=0 split_lock_detect=off",
                          "zram: /dev/zram0 7.8G; zramswap.service masked", "ConnMan: State = online,OfflineMode = False,SessionMode = False",
                          "a name looked up: 2a04::644 debian.map.fastlydns.net deb.debian.org", "/boot: 480M 974M 48% (free, size, used)"])

    def test_notes_fail_nothing(self):
        # booted, all its commands answered by a fake "on": a degraded boot with a failed unit passes, and is told.
        fails = 'fails=()\n' + function("check", QTEXT)
        on = ("on() { case $2 in *is-system-running*) echo $STATE; return 1 ;; *BootCurrent*) echo 0004 ;; \"$FACTS\") printf 'Boot0004* AVL-MXe\\tHD(1)/\\\\EFI\\\\AVL-MXe\\\\shimx64.efi\\n' ;; "
              "\"$SEEN\") echo 'failed units: x.service'; return 1 ;; esac; }\n")
        for state, n in (("running", 0), ("degraded", 0), ("starting", 1), ("", 1)):
            rc, out, err = bash(f"set -euo pipefail\n{EXPECT}W={self.t} STATE={state}\n{fails}{on}{function('booted', QTEXT)}booted avlinux\necho \"n=${{#fails[@]}}\"\n", env=self.env())
            self.assertEqual((rc, out.splitlines()[-2:]), (0, ["  note  failed units: x.service", f"n={n}"]), (state, out, err))


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class AdoptFamilyD(Tmp):
    """bs1-luks's luks_adopt on a fake AV Linux as avlinux-bootstrap.sh leaves
    it: systemd, initramfs-tools, its crypttab (no comment line, one volume, no
    keyscript).  What comes out is what the rehearsal looks for."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cretpassphrase")
        for d in ("boot", "etc/initramfs-tools/hooks"):
            (t / d).mkdir(parents=True)
        self.file("proc-cmdline", f"audit=0 BOOT_IMAGE=/vmlinuz-{pinned('KVER')} root=UUID={ROOT} ro quiet threadirqs splash\n")
        self.tab = self.out(f"crypttab_text {ROOT} 0 512")
        self.file("crypttab", self.tab)
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sda1 ;; FSTYPE) echo ext4 ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho BKOBACKUPA\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        # ext4 and sd_mod are built into the kernel, usb-storage is a module.
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 0\n")
        # Past the file clock's tick (test_bs1_luks.py's AdoptD says why).
        exe(self.bin / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.02\n")
        rel = str(t).lstrip("/")
        exe(self.bin / "lsinitramfs", textwrap.dedent(f"""\
            #!/bin/sh
            echo usr/lib/modules/{pinned('KVER')}/kernel/drivers/usb/storage/usb-storage.ko.zst
            if grep -q "keyscript={t}/usr/local/lib/backshot1/unlock-key" "{t}/crypttab"; then
                echo "{rel}/usr/local/lib/backshot1/unlock-key"
                echo "{rel}/etc/backshot1/luks-unlock"
            fi
            """))

    def adopt(self, what="luks_adopt"):
        t = self.t
        rc, out, err = bash(textwrap.dedent(f"""\
            set -uo pipefail
            . "{BS1}/bs1-luks"
            LUKS_DIR="{t}/etc/backshot1" LUKS_ORIG="{t}/etc/backshot1/orig" LUKS_MADE="{t}/etc/backshot1/made" LUKS_REC="{t}/etc/backshot1/luks-unlock"
            LK_CMDLINE="{t}/proc-cmdline" LK_CRYPTTAB="{t}/crypttab" LK_IMG_DIRS="{t}/boot"
            LK_ITH_HOOK="{t}/etc/initramfs-tools/hooks/backshot1" UNLOCK_KEY="{t}/usr/local/lib/backshot1/unlock-key"
            here="{self.here}" init=systemd BACKUP_LABEL=BKOBACKUPA INTERNAL_SERIAL=BKOAVLTEST
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo initramfs-tools; }}
            lk_luks_volumes() {{ printf '%s\\n' "/dev/nvme0n1p3 {ROOT} luks-{ROOT}"; }}
            lk_early() {{ [[ $1 == luks-{ROOT} ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{t}/boot/initrd.img-{pinned('KVER')}"; }}
            {what}
            """), env=self.env(), shell=BASH4)
        self.assertEqual(rc, 0, out + err)
        self.assertNotIn("command not found", err)
        return out + err

    def test_what_the_rehearsal_looks_for(self):
        t = self.t
        self.assertIn("family D (initramfs: initramfs-tools)", self.adopt())
        ours = "/usr/local/lib/backshot1/unlock-key"
        self.assertEqual((t / "crypttab").read_text(), expect(f"want_crypttab {ROOT}").replace(ours, f"{t}{ours}"))
        # The fake drive's mount point is the drive's root: the same path.
        fields = expect('printf %s "$REC_FIELDS"')
        rc, got, err = bash(f'. "{t}/etc/backshot1/luks-unlock" && {fields}', shell=BASH4)
        self.assertEqual((rc, got), (0, expect(f"want_record {ROOT}")), err)
        orig = [p for p in (t / "etc/backshot1/orig").iterdir() if p.name.endswith("crypttab")]
        self.assertEqual([p.read_text() for p in orig], [self.tab])
        self.assertIn("unchanged; the initramfs isn't remade", self.adopt())
        self.assertIn("unchanged; the initramfs isn'\\''t remade", QTEXT, "the rehearsal looks for other words")
        self.assertEqual(len((t / "remakes").read_text().splitlines()), 1)
        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab, "--luks-off brings the installer's crypttab back")


if __name__ == "__main__":
    unittest.main()
