"""avlinux-bootstrap.sh (testvm/realworld: AV Linux MX Edition 25.3.1 from the
rescue stick, laid out as its installer does "Regular install using the entire
disk" with "Encrypt" and nothing else changed: one LUKS volume, /home in /).

The arguments, the pins and names, and the installer's rules as the script's
own functions run them from its text: autopart's sizes and parted arguments,
blkdiscard's ranges, the mount options, /etc/fstab and /etc/crypttab to the
byte, copyLinux's sources, the swap file's size, zram's settings, /etc/hosts,
the DHCP client's host name, GRUB's command line, the firmware's entries; what
apt may not do.  The Secure Boot check and the guards of the erase and of the
writes.  No root, no disk: the script stops at its root check.  Runs on bash
3.2."""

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
    raise unittest.SkipTest("avlinux-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "avlinux-bootstrap.sh"
BASH = shutil.which("bash")
# sed -i with no suffix, realpath -m: GNU's.
shtools.gnu_first("sed", "realpath")
GNU_SED = shtools.gnu("sed")
TEXT = SCRIPT.read_text()
# TEXT without its comment lines.
CODE = "".join(line for line in TEXT.splitlines(keepends=True) if not line.lstrip().startswith("#"))
ROOT = "6d1b0a3e-2c4f-4e5d-9a8b-7c6d5e4f3a2b"
BOOT_UUID = "a1b2c3d4-0011-4223-8445-566778899aab"
ESP_UUID = "1A2B-3C4D"
DISK_512G = 512110190592     # the a100's disk
MIB = 1 << 20

# From the 25.3.1 image.
HOSTS = "127.0.0.1\tlocalhost\n127.0.1.1      mx1.example.dom mx1\n\n::1     localhost ip6-localhost ip6-loopback\n"


def function(name):
    return shtools.bash_function(TEXT, name)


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


def bash(body, stdin=None, env=None):
    r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, input=stdin, timeout=60, env=env)
    return r.returncode, r.stdout, r.stderr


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
        r = subprocess.run([BASH, "-n", str(SCRIPT)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.access(SCRIPT, os.X_OK))

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-S", "warning", str(SCRIPT)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)


if __name__ == "__main__":
    unittest.main()
