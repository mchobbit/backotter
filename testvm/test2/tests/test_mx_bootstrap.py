"""mx-bootstrap.sh (testvm/realworld: MX Linux 25.4 Xfce on the a100, from the
rescue stick, laid out as MX's minstall does "Regular install using the
entire disk" with "Encrypt" and its slider at 27 %) and its QEMU rehearsal.

The bootstrap: the arguments, the pins, and the installer's rules as the
script's own functions run them from its text: autopart's sizes and parted
arguments (on the a100's disk the table MX 25.3 made there), blkdiscard's
ranges, the mount options, /etc/fstab and /etc/crypttab to the byte,
copyLinux's sources, the swap file's size, zram's settings, /etc/hosts, the
12-hour clock, GRUB's command line, the firmware's entries, setService; what
apt may not do, and ufw's rule for SSH.  The guards of the erase and of the
writes.  The rehearsal: what it stages (`backshot1 stage`'s scripts), its
boots, its firmware, what it hands to bs1-qemu.py, what it expects of the
installed system (the same table, fstab and crypttab as the bootstrap's
functions make), its checks on the guest run here with fake tools, and
bs1-luks's luks_adopt (family D) on a fake root with the bootstrap's
crypttab.  The mx254luks guest: the rehearsal's MX_GUEST mode, which a
rehearsal never enters, and make-mx.sh around it.  No root, no disk: the
script stops at its root check.  Runs on bash 3.2 (the luks_adopt test:
bash 4)."""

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
    raise unittest.SkipTest("mx-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "mx-bootstrap.sh"
QEMU = TESTVM / "realworld" / "mx-bootstrap-qemu.sh"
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
HOME = "0a9b8c7d-6e5f-4a3b-8c2d-1e0f9a8b7c6d"
BOOT_UUID = "a1b2c3d4-0011-4223-8445-566778899aab"
ESP_UUID = "1A2B-3C4D"
A100 = 512110190592     # the PM9C1a's and the MZVL8512's bytes
MIB = 1 << 20
OPTIONS = "luks,keyscript=decrypt_keyctl,no-read-workqueue,no-write-workqueue,discard"

# sfdisk -d of MX 25.3 as its installer made it on the a100 (BackShot1's
# baseline of 2026-11-21), with other partition UUIDs.
SFDISK_253 = """label: gpt
label-id: 11111111-2222-4333-8444-555555555555
device: /dev/nvme0n1
unit: sectors
first-lba: 34
last-lba: 1000215182
sector-size: 512

/dev/nvme0n1p1 : start=        2048, size=      524288, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=00000000-0000-4000-8000-000000000001, name="primary"
/dev/nvme0n1p2 : start=      526336, size=     2097152, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=00000000-0000-4000-8000-000000000002, name="primary"
/dev/nvme0n1p3 : start=     2623488, size=   269350912, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=00000000-0000-4000-8000-000000000003, name="primary"
/dev/nvme0n1p4 : start=   271974400, size=   728238080, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, uuid=00000000-0000-4000-8000-000000000004, name="primary"
"""

# From the 25.4 image.
HOSTS = "127.0.0.1\tlocalhost\n127.0.1.1      mx1.example.dom mx1\n\n::1     localhost ip6-localhost ip6-loopback\n"
USER_RULES = """*filter
:ufw-user-input - [0:0]
:ufw-user-output - [0:0]
:ufw-user-forward - [0:0]
:ufw-user-limit - [0:0]
:ufw-user-limit-accept - [0:0]
### RULES ###
-A ufw-user-limit -m limit --limit 3/minute -j LOG --log-prefix "[UFW LIMIT BLOCK] "
-A ufw-user-limit -j REJECT
-A ufw-user-limit-accept -j ACCEPT
COMMIT
"""
USER6_RULES = """*filter
:ufw6-user-input - [0:0]
:ufw6-user-output - [0:0]
:ufw6-user-forward - [0:0]
### RULES ###
COMMIT
"""


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=([^\s\"]+)", TEXT, re.M)
    assert m, f"no {name}= in mx-bootstrap.sh"
    return m.group(1)


def quoted(name):
    m = re.search(rf'^{name}="([^"]*)"', TEXT, re.M)
    assert m, f"no {name}=\"...\" in mx-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in
                    ("ROOT_PCT", "SAFETY_MIB", "ESP_MIB", "BOOT_MIB", "EXT4_OPTS", "ESP_OPTS"))
FUNCTIONS = ["die", "check_passphrase", "available", "portion", "mkpart_args", "blank_args", "mount_options", "fstab_text",
             "swap_line", "crypttab_options", "crypttab_text", "copy_sources", "hosts_rewrite", "clock_12h", "dir_mode",
             "replace_in", "swap_mib", "zram_text", "grub_cmdline", "grub_default_params", "nvram_entries", "set_service",
             "apt_refused", "package_changes", "ufw_allow_ssh"]
PRELUDE = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS)

# The rehearsal's settings, MX_GUEST's among them, then its expectations and
# its checks for the guest: assignments and functions only, up to where it
# starts to write.
HEAD = f"HERE={SCRIPT.parent}\n" + re.search(r"^SERIAL=BKOMXTEST.*?^fi\n", QTEXT, re.M | re.S).group(0)
EXPECT = (HEAD + QTEXT[QTEXT.index("# --- What must come out"):QTEXT.index('\nmkdir -p "$W"\n')] + "\n"
          + re.search(r"^BS1=\$B/backshot1\n.*?^LUKS_FILES='[^']*'\n", QTEXT, re.M | re.S).group(0))


def bash(body, stdin=None, env=None, shell=None):
    r = subprocess.run([shell or BASH, "-c", body], capture_output=True, text=True, input=stdin, timeout=60, env=env)
    return r.returncode, r.stdout, r.stderr


def expect(body, guest=""):
    """BODY's output, with the rehearsal's expectations defined; GUEST's
    install's (its setup script is any file that isn't empty)."""
    mode = f"MX_GUEST={guest} MX_GUEST_SETUP={SCRIPT}\n" if guest else ""
    rc, out, err = bash("set -euo pipefail\n" + mode + EXPECT + body)
    assert rc == 0, err
    return out


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Tmp(unittest.TestCase):
    """A temporary directory, with a bin/ first on PATH for fake tools."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="mx-bootstrap-"))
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
        mode = f"MX_GUEST={guest} MX_GUEST_SETUP={SCRIPT}\n" if guest else ""
        rc, out, err = bash(f"set -euo pipefail\n{mode}{HEAD}W={self.t} OVMF=/o PORT=3035 INTERNAL=/i.qcow2\n"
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
        iso = "/mnt/bs1-backup/backshot1/mx/MX-25.4_Xfce_x64.iso"
        self.accepted("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOMXTEST", iso, "/mnt/bs1-backup/backshot1/keys", "mxtest")

    def test_bad_command_lines(self):
        iso, keys = "/x/m.iso", "/x/keys"
        self.refused("usage: mx-bootstrap.sh SERIAL ISO KEYS_DIR HOSTNAME")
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
        self.assertEqual(pinned("ISO_NAME"), "MX-25.4_Xfce_x64.iso")
        self.assertEqual(pinned("ISO_BYTES"), "2795870208")
        self.assertEqual(pinned("ISO_SHA256"), "578e63acfdc1a4bea1499bdc5188039a8fd7c9fc088c28cad72f26a9b142561f")
        self.assertEqual(quoted("ISO_VERSION"), "MX-25.4_Xfce_x64 Infinity December 20, 2026")
        self.assertEqual(pinned("KVER"), "6.12.122+deb13-amd64")

    def test_layout(self):
        self.assertEqual([pinned(n) for n in ("ROOT_PCT", "ZRAM_PCT", "SAFETY_MIB", "ESP_MIB", "BOOT_MIB", "ROOT_MIN_MIB")],
                         ["27", "100", "2", "256", "1024", "16384"])
        self.assertEqual([pinned(n) for n in ("ESP_LABEL", "BOOT_LABEL", "ROOT_LABEL", "HOME_LABEL", "EFI_ID")],
                         ["EFI-SYSTEM", "boot", "rootMX25", "homeMX", "MX"])
        self.assertEqual(quoted("NVRAM_LABEL"), "MX Linux")
        self.assertEqual([pinned(n) for n in ("USERNAME", "LIVE_USER", "DOMAIN", "TL", "W")],
                         ["tester", "demo", "example.dom", "/mnt/antiX", "/run/bko-mx"])

    def test_the_installers_commands(self):
        for want in ('live parted -s "$DISK" mklabel gpt',
                     'live parted -s --align optimal "$DISK" $p',
                     'live parted -s "$DISK" set 1 esp on',
                     'live partx -u "$DISK"',
                     'live cryptsetup --batch-mode --key-size=512 --hash=sha512 luksFormat "$p" <"$KEY"',
                     'open "$p" "luks-$u" --type luks <"$KEY"',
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

    def test_sysvinit_is_asserted(self):
        # As the live menu's default entry leaves it: linked again after
        # live-to-installed, which goes by PID 1 (the rescue's systemd), and
        # looked at once more at the end.
        link = 'live sh -c "rm $TL/sbin/init && ln -s --relative $TL/lib/sysvinit/init $TL/sbin/init"'
        self.assertLess(CODE.index("live-to-installed $TL\""), CODE.index(link))
        checks = [m.start() for m in re.finditer(re.escape('[[ $(readlink "$T/usr/sbin/init") == ../lib/sysvinit/init'), CODE)]
        self.assertEqual(len(checks), 2)
        self.assertLess(CODE.index(link), checks[0])
        self.assertLess(CODE.index("install openssh-server >\"$W/apt.log\" 2>&1 || { tail -n 20"), checks[1])

    def test_steps_in_the_installers_order(self):
        cmds = ['live parted -s "$DISK" mklabel gpt', "luksFormat", "live mkfs.msdos", 'mount_target "$ROOTDEV"', "live cp -av",
                'live-to-installed $TL"', 'fstab_text "$ROOT_LUKS"', 'crypttab_text "$CRYPT_OPTS"', "dbus-uuidgen --ensure=/etc/machine-id",
                "for s in $SERVICES", 'hosts_rewrite "$T/etc/hosts"', "in_root update-locale", "in_root passwd -l root",
                "in_root_stdin chpasswd", 'live cp -a "$TL/etc/skel"', "live mkswap", "set_service zramswap", "in_root grub-install",
                "in_root update-grub", "in_root update-initramfs", "--no-download install openssh-server",
                "PermitRootLogin prohibit-password", 'ufw_allow_ssh "$T/etc/ufw/$f"', "echo BKO-MX-INSTALL-OK"]
        start = CODE.index("[[ $# -eq 4 ]]")
        at = [CODE.index(c, start) for c in cmds]
        self.assertEqual(at, sorted(at), list(zip(at, cmds)))
        self.assertEqual(TEXT.rstrip().splitlines()[-1], "echo BKO-MX-INSTALL-OK")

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

    def test_the_a100(self):
        self.assertEqual(self.out(f"mkpart_args {A100}"),
                         "mkpart primary 1MiB 257MiB\nmkpart primary 257MiB 1281MiB\n"
                         "mkpart primary 1281MiB 132800MiB\nmkpart primary 132800MiB 488385MiB\n")

    def test_the_a100s_table_is_mx_253s(self):
        got = self.sectors(self.out(f"mkpart_args {A100}"))
        real = [(int(n), int(s), int(z)) for n, s, z in re.findall(r"^/dev/nvme0n1p(\d) : start= *(\d+), size= *(\d+),", SFDISK_253, re.M)]
        self.assertEqual(got, real)

    def test_the_rehearsal_expects_that_table(self):
        self.assertEqual(int(re.search(r"^SIZE=(\d+)", QTEXT, re.M).group(1)), A100)
        table = expect('printf %s "$TABLE"')
        rows = [tuple(int(x) for x in line.split()[:3]) for line in table.splitlines()]
        self.assertEqual(rows, self.sectors(self.out(f"mkpart_args {A100}")))
        rc, out, err = bash("set -euo pipefail\n" + EXPECT + "table_of", SFDISK_253)
        self.assertEqual((rc, out.rstrip("\n")), (0, table), err)
        self.assertNotEqual(bash(EXPECT + "table_of", SFDISK_253.replace('name="primary"', 'name="root"', 1))[1].rstrip("\n"), table)

    def test_portion(self):
        # autopart.h: the percentage left over, rounded down twice, taken off
        # and rounded up to a MiB; never more than there is.
        for size, pct, want in ((100 * MIB, 27, 27 * MIB), (100 * MIB + 1, 27, 28 * MIB), (1000 * MIB, 100, 1000 * MIB),
                                (10 * MIB + 5, 100, 10 * MIB + 5), (99, 50, 99), (1000 * MIB, 0, 0)):
            self.assertEqual(int(self.out(f"portion {size} {pct}")), want, (size, pct))

    def test_ends_inside_the_disk(self):
        for size in (A100, 64 << 30, 256060514304, 1000204886016, 100_000_000_001):
            parts = self.sectors(self.out(f"mkpart_args {size}"))
            self.assertEqual(len(parts), 4)
            for (_, s, z), (_, s2, _) in zip(parts, parts[1:]):
                self.assertEqual(s + z, s2)
            end = (parts[-1][1] + parts[-1][2]) * 512
            self.assertLessEqual(end, size - MIB, size)
            self.assertGreater(end, size - 4 * MIB, size)

    def test_a_small_disk_is_refused(self):
        # 27 % of a 40 GiB disk is less than MX wants: why the rehearsal's
        # disk is as large as the a100's.
        self.assertLess(int(self.out(f'portion "$(available {40 << 30})" 27')) // MIB, int(pinned("ROOT_MIN_MIB")))
        self.assertIn("(( root_mib >= ROOT_MIN_MIB )) || die", CODE)

    def test_blank_ranges(self):
        self.assertEqual(self.out(f"blank_args {A100} 512 512"), "-fv -l 4194304\n-fv -o 512105996288\n")
        self.assertEqual(self.out(f"blank_args {A100} 0 512"), "-fvz -l 4194304\n-fvz -o 512105996288\n")
        odd = 10_000_000_000
        self.assertEqual(self.out(f"blank_args {odd} 4096 512"), f"-fv -l {4 * MIB}\n-fv -o {(odd - 4 * MIB) // 4096 * 4096}\n")
        self.assertEqual(self.out(f"blank_args {odd} 0 4096"), f"-fvz -l {4 * MIB}\n-fvz -o {(odd - 4 * MIB) // 4096 * 4096}\n")

    def test_mount_options(self):
        self.assertEqual(self.out('mount_options "$EXT4_OPTS" ext4'), "noatime,lazytime,noinit_itable,async,noiversion\n")
        self.assertEqual(self.out('mount_options "$ESP_OPTS" vfat'),
                         "noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8,async,noiversion\n")


class Tabs(Tmp):
    def test_fstab(self):
        got = self.out(f"fstab_text {ROOT} {BOOT_UUID} {ESP_UUID} {HOME}; swap_line")
        self.assertEqual(got, textwrap.dedent(f"""\
            # Pluggable devices are handled by uDev, they are not in fstab
            /dev/mapper/luks-{ROOT} / ext4 noatime,lazytime 1 1
            UUID={BOOT_UUID} /boot ext4 noatime,lazytime 1 1
            UUID={ESP_UUID} /boot/efi vfat noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8 0 0
            /dev/mapper/luks-{HOME} /home ext4 noatime,lazytime 1 0
            /swap/swap swap swap defaults 0 0
            """))
        self.assertEqual(expect(f"want_fstab {ROOT} {BOOT_UUID} {ESP_UUID} {HOME}"), got, "the rehearsal expects another fstab")

    def test_crypttab_options(self):
        self.assertEqual(self.out("crypttab_options 0 512"), OPTIONS + "\n")
        self.assertEqual(self.out("crypttab_options 0 0"), OPTIONS.replace(",discard", "") + "\n")
        self.assertEqual(self.out("crypttab_options 1 0"), "luks,keyscript=decrypt_keyctl\n")

    def test_crypttab(self):
        got = self.out(f'crypttab_text "$(crypttab_options 0 512)" {ROOT} {HOME}')
        self.assertEqual(got, f"luks-{ROOT} UUID={ROOT} none {OPTIONS}\nluks-{HOME} UUID={HOME} none {OPTIONS}\n")
        self.assertEqual(expect(f"installer_crypttab {ROOT} {HOME}"), got, "the rehearsal expects another crypttab")


class Base(Tmp):
    def test_copy_sources(self):
        # 25.4's linuxfs: base.cpp's list has no srv, and run, sys, proc and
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
                ("passwd", "root:x:0:0:root:/root:/bin/bash\ndemo:x:1000:1000:demo:/home/demo:/bin/bash\n",
                 "root:x:0:0:root:/root:/bin/bash\ntester:x:1000:1000:tester:/home/tester:/bin/bash\n"),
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
    def test_clock(self):
        rel = "skel/.config/xfce4/xfconf/xfce-perchannel-xml/xfce4-panel.xml"
        f = self.file(rel, '<property name="digital-time-format" type="string" value="%H:%M"/>\n')
        self.out(f"clock_12h {self.t}/skel")
        self.assertEqual(f.read_text(), '<property name="digital-time-format" type="string" value="%l:%M"/>\n')
        # Both copies: skel (kept for later users) and tester's home.
        self.assertEqual(re.findall(r"^clock_12h .*$", CODE, re.M), ['clock_12h "$T/etc/skel"', 'clock_12h "$dpath"'])


class Swap(Tmp):
    def test_swap_file(self):
        # round(sqrt(GiB)) GiB: the a100's 16 GB, an 8 GiB guest.
        for ram, want in ((16484917248, 4096), (8327016448, 3072), (6 << 30, 2048), (1 << 30, 1024), (512 * MIB, 512)):
            self.assertEqual(int(self.out(f"swap_mib {ram}")), want, ram)
        size = re.search(r'"600 root (\d+)"', expect('printf %s "$SWAP"')).group(1)
        self.assertEqual(int(size), 3072 * MIB, "the rehearsal's 8 GiB guest gets another swap file")
        self.assertEqual(re.search(r"^MEMORY=(\d+)$", QTEXT, re.M).group(1), "8192")

    def test_zram_keeps_the_installers_default(self):
        f = self.file("zramswap", "# Compression algorithm selection\nALGO=lz4\n\n# Specifies the amount of RAM\nPERCENT=50\n\n"
                      "# static size\n#SIZE=256\nSIZE=512\nPRIORITY=100\n")
        self.assertEqual(self.out(f'zram_text {pinned("ZRAM_PCT")} {f}'), "ALGO=lz4\nPERCENT=100\nSIZE=512\nPRIORITY=100\n")


class Grub(Tmp):
    def test_cmdline(self):
        f = self.file("grub", 'GRUB_DEFAULT=0\n#GRUB_CMDLINE_LINUX_DEFAULT="x"\nGRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\nGRUB_CMDLINE_LINUX=""\n')
        self.assertEqual(self.out(f"grub_default_params {f}"), "quiet\nsplash\n")
        self.assertEqual(self.out("grub_cmdline quiet quiet splash"), "quiet splash\n")
        self.assertRegex("BOOT_IMAGE=/vmlinuz-6.12.122+deb13-amd64 root=UUID=" + ROOT + " ro quiet splash",
                         "^" + self.rehearsal_cmdline() + "$")

    @staticmethod
    def rehearsal_cmdline():
        """The rehearsal's pattern for /proc/cmdline, as grep gets it."""
        m = re.search(r"grep -qxE '(BOOT_IMAGE=[^']*)' /proc/cmdline", QTEXT)
        return bash(f'KVER={pinned("KVER")}; printf %s "{m.group(1)}"')[1]

    def test_cmdline_drops(self):
        self.assertEqual(self.out("grub_cmdline quiet '' resume=UUID=x RESUME_OFFSET=3 vga=ask toram=min toram=store nosplash "
                                  "BOOT_IMAGE=/antiX/vmlinuz splash quiet splash acpi=off"), "quiet splash acpi=off\n")
        self.assertEqual(self.out("grub_cmdline ''"), "\n")

    def test_nvram_entries(self):
        boot = ("BootCurrent: 0003\nBootOrder: 0003,0001,0002\n"
                "Boot0001* MX Linux\tHD(1,GPT,x)/\\EFI\\MX\\shimx64.efi\n"
                "Boot0002* MX Linux 23\tHD(1,GPT,x)/\\EFI\\MX\\grubx64.efi\n"
                "Boot0003* debian\tHD(1,GPT,x)/\\EFI\\debian\\shimx64.efi\n"
                "Boot000A  MX Linux\tVenHw(x)\n")
        self.assertEqual(self.out('nvram_entries "MX Linux"', boot).split(), ["0001"])
        self.assertEqual(self.out('nvram_entries "MX Linux"', boot.replace("000A  ", "000A ")).split(), ["0001", "000A"])
        self.assertEqual(self.out('nvram_entries "MX"', boot), "")


class Services(Tmp):
    def test_set_service(self):
        t, live = self.t / "target", self.t / "live"
        units, ours = t / "usr/lib/systemd/system", t / "etc/systemd/system"
        for d in (units, ours, live / "etc/init.d"):
            d.mkdir(parents=True)
        for s in ("cron", "saned", "bluetooth"):
            (live / "etc/init.d" / s).write_text("")
        (units / "cron.service").write_text("")
        (units / "saned.service").symlink_to("/dev/null")
        (units / "bluetooth.service").symlink_to("/usr/lib/systemd/system/bluez.service")
        (ours / "smbd.service").symlink_to("../x/samba.service")

        def calls(name):
            out = self.out(f'L={live} T={t}\nin_root() {{ echo "$*"; [[ $1 != systemctl ]]; }}\nset_service {name}\n')
            return out.splitlines()
        self.assertEqual(calls("cron"), ["update-rc.d -f cron defaults"])
        self.assertEqual(calls("saned"), ["update-rc.d -f saned defaults", "systemctl unmask saned.service", "systemctl enable saned.service"])
        self.assertEqual(calls("bluetooth"),
                         ["update-rc.d -f bluetooth defaults", "systemctl unmask bluez.service", "systemctl enable bluez.service"])
        self.assertEqual(calls("smbd"), ["systemctl unmask samba.service", "systemctl enable samba.service"])
        self.assertEqual(calls("hddtemp"), [])

    def test_the_list(self):
        s = quoted("SERVICES").split()
        self.assertEqual(len(s), len(set(s)))
        for want in ("ssh", "avahi-daemon", "network-manager", "cron", "smbd", "nmbd", "samba-ad-dc"):
            self.assertIn(want, s)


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
        # The rehearsal shows those lines.
        pat = re.search(r"grep -E '(\^image: [^']*)' \"\$W/bootstrap.log\"", QTEXT).group(1)
        for line in ("    new: openssh-server 1:10.0p1-7+deb13u1", "    upgraded: openssh-client 1 -> 2", "    removed: old 1"):
            self.assertRegex(line, pat)

    def test_ufw_rule(self):
        for name, before, v, any_ in (("user.rules", USER_RULES, "", "0.0.0.0/0"), ("user6.rules", USER6_RULES, "6", "::/0")):
            f = self.file(name, before)
            got = self.out(f"ufw_allow_ssh {f}")
            rule = (f"\n### tuple ### allow tcp 22 {any_} any {any_} in\n-A ufw{v}-user-input -p tcp --dport 22 -j ACCEPT\n\n")
            self.assertEqual(got, before.replace("### RULES ###\n", "### RULES ###\n" + rule))
            self.assertEqual(got.count("--dport 22 -j ACCEPT"), 1)

    def test_ufw_stays_on(self):
        self.assertIn("grep -qx 'ENABLED=yes' \"$T/etc/ufw/ufw.conf\" || die", CODE)
        self.assertNotRegex(CODE, r">+\"\$T/etc/ufw/ufw\.conf\"|>+\"\$T/etc/default/ufw\"|ufw disable")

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
            self.assertNotIn(p.decode("latin-1").strip(), out.replace("mx-bootstrap:", ""))


class Guards(Tmp):
    """The erase's and the writes' guards."""

    def test_checks_come_before_the_first_write(self):
        first = min(CODE.index(w, CODE.index("[[ $# -eq 4 ]]")) for w in ("wipefs -aq", 'live blkdiscard $', 'swapoff "$n"', 'cryptsetup close "$n"'))
        for want in ('[[ $EUID -eq 0 ]] || die', "wasn't booted by UEFI", '[[ $(stat -c %s "$ISO") -eq $ISO_BYTES ]] || die',
                     '[[ $sum == "$ISO_SHA256" ]] || die', "not exactly one disk has serial", "is a USB disk", 'on_disk "$src" "$p"',
                     'on_disk "$src" "the stick"', "is mounted\"; fi", '(( root_mib >= ROOT_MIN_MIB )) || die', "isn't MX Linux"):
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
        pat = bash(f'W=/run/bko-mx; printf %s "{m.group(1)}"')[1]
        self.assertRegex("/run/bko-mx", pat)
        self.assertRegex("/run/bko-mx/live/dev", pat)
        self.assertNotRegex("/run/bko-mx-other", pat)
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
        for f in ("etc/ufw/user.rules", "etc/ufw/user6.rules", "swap/swap", "etc/adjtime", "etc/default/rcS", "etc/default/grub",
                  "root/.ssh/authorized_keys", "etc/default/grub.d/zz-bko-build-no-os-prober.cfg",
                  "etc/skel/.config/xfce4/xfconf/xfce-perchannel-xml/xfce4-panel.xml") \
                + tuple(f"etc/{x}" for x in ("group", "gshadow", "passwd", "shadow", "subuid", "subgid", "lightdm/lightdm.conf")):
            self.assertIn(f, files)
        for f in ("etc/localtime", "usr/sbin/init", "etc/machine-id", "etc/ssh/ssh_host_ed25519_key"):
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
        rc, out = self.run_check({"etc/localtime": "/usr/share/zoneinfo/America/New_York", "usr/sbin/init": "../lib/sysvinit/init",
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


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), s.name)

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-S", "warning", str(SCRIPT), str(QEMU)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_qemu_usage(self):
        for args in ([], ["/a.img"], ["/a.img", "/m.iso", "/tools"]):
            r = subprocess.run([BASH, str(QEMU), *args], capture_output=True, text=True, timeout=30)
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("usage: mx-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]", r.stderr)

    def test_janitor_row(self):
        rows = [line.split("\t") for line in (TESTVM / "janitor-rules.tsv").read_text().splitlines() if not line.startswith("#")]
        ours = [r for r in rows if r[0] == "/mnt/bko-ram/mx-wt"]
        self.assertEqual(len(ours), 1)
        self.assertEqual(ours[0][1:6], ["record", "-", "report", "-", "*"])
        self.assertIn("mx-bootstrap-qemu.sh", ours[0][6])
        self.assertTrue(any(r[0] == "/bkoscratch/*-wt" for r in rows))


class Rehearsal(Tmp):
    def test_pins_come_from_the_script(self):
        for n in ("ISO_NAME", "ISO_BYTES", "KVER"):
            line = re.search(rf"^{n}=\$\(sed [^\n]*\)$", QTEXT, re.M).group(0)
            rc, out, err = bash(f'set -euo pipefail\nHERE={SCRIPT.parent}\n{line}\nprintf %s "${n}"')
            self.assertEqual((rc, out), (0, pinned(n)), err)

    def test_drive_layout(self):
        for want in ("P=$B/backshot1/mx\n", "KD=$B/backshot1/keys\n", 'put "$HERE/mx-bootstrap.sh" "$P/mx-bootstrap.sh" 755', 'put "$ISO" "$P/$ISO_NAME" 644',
                     "for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub disk-passphrase; do put",
                     "bash $P/mx-bootstrap.sh $SERIAL $P/$ISO_NAME $KD $HOST", "grep -qx BKO-MX-INSTALL-OK"):
            self.assertIn(want, QTEXT)
        # The rehearsal's own directory on the stick isn't in the script's way.
        self.assertIn("R=/run/mx-rehearse ", QTEXT)
        self.assertFalse("/run/mx-rehearse".startswith(pinned("W")))

    def test_boots(self):
        # ("mx", "-"): a guest's only (class Guest).
        self.assertEqual(re.findall(r"^\s*vm (\S+) (\S+)$", QCODE, re.M),
                         [("rescue", "rescue"), ("mx", "-"), ("mx", "drive"), ("mx-drive", "drive")])
        # The passphrase is typed at the first boot only.
        self.assertEqual(re.findall(r"^\s*typer (\S+)", QCODE, re.M), ["mx"])
        self.assertEqual(re.findall(r"^\s*booted (\S+) \"\$(\S+)\"", QCODE, re.M), [("mx", "UFW_INSTALLED"), ("mx-drive", "UFW_ADOPTED")])
        self.assertEqual(len(re.findall(r'^    on root "sh \$BS1/bs1-adopt" ', QCODE, re.M)), 2)
        self.assertEqual(expect('echo "$HOST $TDEV $TP $SIZE"'), f"mxtest /dev/nvme0n1 /dev/nvme0n1p {A100}\n")

    def test_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{5:-(\d+)\}$", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                for p in (int(port), int(port) + 1):
                    self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{p}\}}", other.name)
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
        for args, rescue in (("rescue rescue", True), ("mx drive", False), ("mx-drive drive", False)):
            argv = self.vm(args)
            text = " ".join(argv)
            self.assertIn("nvme,drive=internal,serial=BKOMXTEST", argv)
            self.assertIn("usb-storage,bus=usb.0,drive=drive,serial=BKOBACKUPA", argv)
            self.assertEqual("bootindex=1" in text, rescue)
            self.assertEqual([a for a in argv if a.startswith("virtio-blk-pci")],
                             ["virtio-blk-pci,drive=dup1,serial=BKODUPSERIAL", "virtio-blk-pci,drive=dup2,serial=BKODUPSERIAL",
                              "virtio-blk-pci,drive=holder,serial=BKOHOLDER"] if rescue else [])
            self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", argv)
            self.assertEqual([a for a in argv if a.startswith("q35")], ["q35,smm=on"])
            self.assertIn("driver=cfi.pflash01,property=secure,value=on", argv)
            self.assertIn("user,id=n,hostfwd=tcp:127.0.0.1:3035-:22", argv)
            self.assertEqual(argv[argv.index("-m") + 1], "8192")
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"', QTEXT)

    def test_refusals_match_the_scripts_words(self):
        """What the script says at each refusal, its own words with the
        rehearsal's names in, fits the pattern the rehearsal looks for."""
        names = ("ISO_BYTES=2795870208 ISO_NAME=x.iso ISO_SHA256=y R=/run/mx-rehearse DUP=BKODUPSERIAL drive_serial=BKOBACKUPA TDEV=/dev/nvme0n1\n"
                 "stat() { echo 2; }\n")
        want = dict(re.findall(r'^\s*refused "([^"]*)" "((?:[^"\\]|\\.)*)"', QTEXT, re.M))
        self.assertEqual(len(want), 7)
        for what, words, given in (
                ("an ISO of another size", r"\$ISO is \$\(stat [^\n]*?bytes, not [^\n]*?\)", "ISO=/run/mx-rehearse/short.iso"),
                ("an ISO of the right size with other bytes", r"\$ISO's sha256 is \$sum, not [^\"]*", f"ISO=/run/mx-rehearse/other.iso sum={'a' * 64}"),
                ("a serial no disk has", r"not exactly one disk has serial [^\n]*\)\)?", "SERIAL=NOSUCHSERIAL0 disks="),
                ("a serial two disks share", r"not exactly one disk has serial [^\n]*\)\)?", "SERIAL=BKODUPSERIAL disks=$'/dev/vda\\n/dev/vdb'"),
                ("a USB disk (the drive)", r"\$DISK \(serial \$SERIAL\) is a USB disk", "DISK=/dev/sdb SERIAL=BKOBACKUPA"),
                ("the disk holding KEYS_DIR", r"\$2 is on \$DISK", "DISK=/dev/vdc; set -- x /run/mx-rehearse/holder"),
                ("the target with its ESP mounted", r"something on \$DISK is mounted", "DISK=/dev/nvme0n1")):
            with self.subTest(what=what):
                line = next(x for x in TEXT.splitlines() if "die \"" in x and re.search(words, x))
                said = re.search(r'die "(.*)"(?:; (?:fi|continue; fi))?$', line).group(1)
                rc, out, err = bash(f'{names}{given}\nprintf "%s\\n" "mx-bootstrap: {said}"\nprintf "%s" "{want[what]}"')
                self.assertEqual(rc, 0, err)
                msg, pat = out.split("\n", 1)
                r = subprocess.run(["grep", "-qE", pat], input=msg + "\n", text=True)
                self.assertEqual(r.returncode, 0, (msg, pat))

    def test_nvram_first(self):
        good = ("BootCurrent: 0001\nTimeout: 0 seconds\nBootOrder: 0004,0001,0002\nBoot0001* UiApp\tFvVol(x)\n"
                "Boot0004* MX Linux\tHD(1,GPT,5,0x800,0x80000)/\\EFI\\MX\\shimx64.efi\n")
        fn = function("nvram_first", QTEXT)
        for text, want in ((good, 0), (good.replace("0004,0001", "0001,0004"), 1), (good.replace("shimx64", "grubx64"), 1),
                           (good + "Boot0005* MX Linux\tHD(1,GPT,6)/\\EFI\\MX\\shimx64.efi\n", 1), ("", 1),
                           (good.replace("/\\EFI\\MX\\shimx64.efi", "/File(\\EFI\\MX\\shimx64.efi)"), 0)):
            f = self.file("nvram", text)
            self.assertEqual(bash(f"{fn}nvram_first {f}")[0] != 0, bool(want), text)


class RehearsalBs1(Tmp):
    """The rehearsal's BackShot1 half, and what bs1-qemu.py is given."""

    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M).group(1).split()
        self.assertEqual(ours, m.group(1).split(","))
        for x in ours:
            self.assertTrue((BS1 / f"bs1-{x}").is_file(), x)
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
        self.assertEqual(QTEXT.count(".qcow2\" \"$G/") + QTEXT.count('"$G/mx.qcow2"'), 1)
        self.assertIn('echo "--uefi --guest-vars uefi-vars.fd --memory $MEMORY" >"$G/vm-run-options"', QTEXT)
        # The passphrase by a link that holds when WORK_DIR has been moved.
        self.assertIn('PASS=$K/disk-passphrase\n', QTEXT)
        self.assertIn('K=$W/keys\n', QTEXT)
        self.assertIn('G=$W/guest\n', QTEXT)
        self.assertIn('ln -s ../keys/disk-passphrase "$G/luks-passphrase"', QTEXT)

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

    def passes(self, fn, on="", *args):
        rc, out, err = bash(f"set -uo pipefail\nPASS={self.key}\n{on}\n{function(fn, QTEXT)}{fn} {' '.join(map(str, args))}\n", env=self.env())
        self.assertNotIn(self.KEY, out + err)
        return rc == 0

    def test_no_pass(self):
        clean, leak = self.file("a.log", "nothing\n"), self.file("b.log", b"\x00x " + self.KEY.encode() + b"\n")
        self.assertTrue(self.passes("no_pass", "", clean, clean))
        self.assertFalse(self.passes("no_pass", "", clean, leak))
        self.assertFalse(self.passes("no_pass", "", clean, self.t / "gone.log"), "a log that isn't there")
        self.key.write_text("")
        self.key.unlink()
        self.assertFalse(self.passes("no_pass", "", clean), "no passphrase to look for")

    def test_no_leak(self):
        # "on" runs the guest's command here, with /run in our directory.
        run = self.t / "run"
        run.mkdir()
        here = f'on() {{ shift; bash -c "${{1//\\/run\\/bko-pw/{run}/bko-pw}}"; }}'
        (self.t / "etc").mkdir()
        self.assertTrue(self.passes("no_leak", here, self.t / "etc"))
        self.file("etc/x/crypttab", f"a b {self.KEY} luks\n")
        self.assertFalse(self.passes("no_leak", here, self.t / "etc"))
        self.assertEqual(list(run.iterdir()), [], "the pattern's file is left on /run")
        (self.t / "clean").mkdir()
        self.assertTrue(self.passes("no_leak", here, self.t / "clean"))
        for broken in ("on() { return 255; }", "on() { :; }", here.replace("shift;", "shift; exec </dev/null;")):
            self.assertFalse(self.passes("no_leak", broken, self.t / "clean"), broken)

    def test_watch(self):
        sh = re.search(r"""^cat >"\$W/pw-watch\.sh" <<'SH'\n(.*?)^SH$""", QTEXT, re.M | re.S).group(1)
        watch, hits, stop = self.file("pw-watch.sh", sh), self.t / "hits", self.file("stop", "")
        # Nothing to look for is said as a hit; else, told to stop, none.
        subprocess.run(["sh", str(watch), str(self.t / "nokey"), str(hits), str(stop)], timeout=30)
        self.assertIn("no key", hits.read_text())
        self.assertIn('"the watch never ran" >>"$W/pw-hits.txt"', QTEXT)

    @unittest.skipUnless(os.path.isdir("/proc/self"), "needs Linux's /proc")
    def test_watch_sees_an_environment(self):
        sh = re.search(r"""^cat >"\$W/pw-watch\.sh" <<'SH'\n(.*?)^SH$""", QTEXT, re.M | re.S).group(1)
        watch, hits, stop = self.file("pw-watch.sh", sh), self.t / "hits", self.t / "stop"
        leaker = subprocess.Popen(["sleep", "60"], env={**os.environ, "SECRET": self.KEY})
        w = subprocess.Popen(["sh", str(watch), str(self.key), str(hits), str(stop)])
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

    NAMES = ("BOOT_DONE", "PID1", "MOUNTED", "UFW", "SWAP", "RUNNING", "TESTER", "FACTS", "REC_FIELDS", "MOUNT_DRIVE", "ADOPT_FILES", "LUKS_FILES")

    def guest(self, name):
        return expect(f'printf %s "${name}"')

    def run_check(self, text, *args, **paths):
        """TEXT as the guest's shell runs it, its $1.. ARGS, each path in
        PATHS' (old, new) pairs replaced."""
        for old, new in paths.get("paths", ()):
            self.assertIn(old, text)
            text = text.replace(old, str(new))
        quoted_args = " ".join("'" + a + "'" for a in args)
        rc, out, err = bash(f"set -- {quoted_args}\n{text}", env=self.env())
        return rc, out + err

    def test_syntax(self):
        for shell in {BASH, shutil.which("dash") or BASH}:
            for n in self.NAMES:
                r = subprocess.run([shell, "-n", "-c", self.guest(n)], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, f"{n} ({shell}): {r.stderr}")

    def test_boot_done(self):
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        # The names BackShot1 looks for, MX's own among them.
        names = re.search(r'^INITD_RC="(.*)"$', (BS1 / "bs1-common").read_text(), re.M).group(1).split()
        self.assertIn("/usr/lib/init/rc", names)
        getty = "/sbin/getty --noclear 38400 tty1"
        for what, init, children, want in (
                ("over", "init [5]", ["/usr/sbin/sshd", getty], 0), ("over, a padded title", "init [5]   ", [getty], 0),
                *((f"{n} runs", "init [5]", [f"/bin/sh {n} 5", "/usr/sbin/sshd"], 1) for n in names),
                *((f"{n} runs again", "init [5]", [getty, f"/bin/sh {n} 5"], 1) for n in names),
                ("an rc of another name", "init [5]", ["/bin/sh /opt/rc 5", "/usr/sbin/sshd"], 1),
                ("a getty on the serial line alone", "init [5]", ["/sbin/getty -L ttyS0 9600 vt100"], 1),
                ("another runlevel", "init [2]", [getty], 1), ("none yet", "init", [], 1), ("systemd", "/sbin/init", [getty], 1)):
            lines = {"-ww -p 1 -o args=": [init], "-ww --ppid 1 -o args=": children, "-ww -eo args=": [init, *children, "ps -ww -eo args="]}
            exe(self.bin / "ps", "#!/bin/sh\ncase \"$*\" in\n" + "".join(
                f"\"{k}\") cat <<'EOF'\n{''.join(x + chr(10) for x in v)}EOF\n;;\n" for k, v in lines.items()) + "*) exit 9 ;;\nesac\n")
            with self.subTest(what=what):
                self.assertEqual(self.run_check(self.guest("BOOT_DONE"))[0], want)

    def mounts(self, **change):
        src = {"/": f"/dev/mapper/luks-{ROOT}", "/home": f"/dev/mapper/luks-{HOME}", "/boot": "/dev/nvme0n1p2", "/boot/efi": "/dev/nvme0n1p1"}
        fs = {"/": "ext4", "/home": "ext4", "/boot": "ext4", "/boot/efi": "vfat"}
        under = {ROOT: "/dev/nvme0n1p3", HOME: "/dev/nvme0n1p4"}
        src.update(change.get("src", {}))
        fs.update(change.get("fs", {}))
        under.update(change.get("under", {}))
        case = "".join(f"'SOURCE {m}') echo '{s}' ;;\n'FSTYPE {m}') echo '{fs[m]}' ;;\n" for m, s in src.items())
        exe(self.bin / "findmnt", f"#!/bin/sh\ncase \"$2 $3\" in\n{case}esac\n")
        exe(self.bin / "readlink", "#!/bin/sh\necho \"$2\"\n")
        case = "".join(f"luks-{u}) printf '%s\\n' '/dev/mapper/luks-{u} is active and is in use.' '  type:    LUKS2' '  device:  {d}' ;;\n" for u, d in under.items())
        exe(self.bin / "cryptsetup", f"#!/bin/sh\ncase \"$2\" in\n{case}esac\n")
        return self.run_check(self.guest("MOUNTED"), ROOT, HOME)

    def test_mounted(self):
        rc, out = self.mounts()
        self.assertEqual(rc, 0, out)
        for change in ({"src": {"/home": f"/dev/mapper/luks-{ROOT}"}}, {"src": {"/boot": "/dev/nvme0n1p1"}}, {"fs": {"/": "btrfs"}},
                       {"under": {HOME: "/dev/nvme0n1p5"}}):
            self.assertNotEqual(self.mounts(**change)[0], 0, change)

    def ufw(self, rules, status="active", policy="DROP", policy6="DROP", v4=1, v6=1):
        rows = "".join(f"{r}\n" for r in rules)
        self.file("ufw.txt", f"Status: {status}\n\nTo                         Action      From\n--                         ------      ----\n{rows}\n")
        exe(self.bin / "ufw", f"#!/bin/sh\ncat {self.t}/ufw.txt\n")
        for tool, chain, n, pol in (("iptables", "ufw-user-input", v4, policy), ("ip6tables", "ufw6-user-input", v6, policy6)):
            rule = f"-A {chain} -p tcp -m tcp --dport 22 -j ACCEPT\\n" * n
            exe(self.bin / tool, f"#!/bin/sh\ncase \"$2\" in INPUT) printf -- '-P INPUT {pol}\\n' ;; {chain}) printf -- '-N {chain}\\n{rule}' ;; esac\n")

    def test_ufw(self):
        ssh = ["22/tcp                     ALLOW       Anywhere                  ", "22/tcp (v6)                ALLOW       Anywhere (v6)             "]
        mdns = ["5353/udp                   ALLOW       Anywhere                  ", "5353/udp (v6)              ALLOW       Anywhere (v6)             "]
        both = [ssh[0], mdns[0], ssh[1], mdns[1]]
        installed, adopted = (self.guest(n) for n in ("UFW_INSTALLED", "UFW_ADOPTED"))
        for rules, kw, want, ok in ((ssh, {}, installed, True), (both, {}, adopted, True), (both, {}, installed, False), (ssh, {}, adopted, False),
                                    (ssh, {"status": "inactive"}, installed, False), (ssh, {"policy": "ACCEPT"}, installed, False),
                                    (ssh, {"policy6": "ACCEPT"}, installed, False), (ssh, {"v4": 0}, installed, False), (ssh, {"v4": 2}, installed, False),
                                    (ssh, {"v6": 0}, installed, False), (ssh + ["80/tcp                     DENY        Anywhere"], {}, installed, False),
                                    ([], {}, installed, False)):
            self.ufw(rules, **kw)
            rc, out = self.run_check(self.guest("UFW"), want)
            self.assertEqual(rc == 0, ok, (rules, kw, want, out))

    def test_swap(self):
        kib = 8131852
        for zram, names, st, ok in ((kib * 1024, "/dev/zram0\\n/swap/swap\\n", "600 root 3221225472", True),
                                    (kib * 512, "/dev/zram0\\n/swap/swap\\n", "600 root 3221225472", False),
                                    (kib * 1024, "/swap/swap\\n", "600 root 3221225472", False),
                                    (kib * 1024, "/dev/zram0\\n/swap/swap\\n", "644 root 3221225472", False),
                                    (kib * 1024, "/dev/zram0\\n/swap/swap\\n", "600 root 4294967296", False)):
            mem, size = self.file("meminfo", f"MemTotal:        {kib} kB\nMemFree: 1 kB\n"), self.file("disksize", f"{zram}\n")
            exe(self.bin / "swapon", f"#!/bin/sh\nprintf '{names}'\n")
            exe(self.bin / "stat", f"#!/bin/sh\necho '{st}'\n")
            rc, out = self.run_check(self.guest("SWAP"), paths=(("/proc/meminfo", mem), ("/sys/block/zram0/disksize", size)))
            self.assertEqual(rc == 0, ok, (zram, names, st, out))

    def test_running(self):
        up = ["init", "sshd", "avahi-daemon", "NetworkManager", "lightdm", "cron"]
        for gone in (None, "sshd", "lightdm"):
            exe(self.bin / "ps", "#!/bin/sh\nprintf '%s\\n' " + " ".join(p for p in up if p != gone) + "\n")
            rc, out = self.run_check(self.guest("RUNNING"))
            self.assertEqual(rc == 0, gone is None, out)
            if gone:
                self.assertIn(f"not running: {gone}", out)

    def test_tester(self):
        perl = shutil.which("perl")
        if not perl:
            self.skipTest("no perl here")
        try:
            hashed = subprocess.run([perl, "-e", 'print crypt("Secret123", q($6$abcdefgh$))'], capture_output=True, text=True).stdout
        except OSError:
            hashed = ""
        if not hashed.startswith("$6$"):
            self.skipTest("perl's crypt has no SHA-512 here (a Mac's)")
        # getpwnam as the guest's: tester's hash, whoever runs this.
        (self.t / "hash").write_text(hashed)
        exe(self.bin / "perl", f"#!/bin/sh\nexec {perl} -e 'BEGIN {{ *CORE::GLOBAL::getpwnam = sub {{ open(H, \"<\", \"{self.t}/hash\"); ($_[0], scalar <H>) }} }}' \"$@\"\n")
        exe(self.bin / "id", "#!/bin/sh\ncase \"$*\" in '-u tester') echo 1000 ;; '-nG tester') echo 'tester lp sudo users' ;; *) exit 1 ;; esac\n")
        exe(self.bin / "stat", "#!/bin/sh\necho '600 root'\n")
        for pw, locked, ok in (("Secret123\n", "L", True), ("Secret124\n", "L", False), ("\n", "L", False), ("Secret123\n", "P", False)):
            exe(self.bin / "passwd", f"#!/bin/sh\necho 'root {locked} 2026-12-20 0 99999 7 -1'\n")
            f = self.file("tester-password", pw)
            rc, out = self.run_check(self.guest("TESTER"), paths=(("</root/tester-password", f"<{f}"),))
            self.assertEqual(rc == 0, ok, (pw, locked, out))

    def test_records(self):
        rec = self.file("luks-unlock", f"family=D\ngenerator=initramfs-tools\nvolumes='luks-{ROOT}:{ROOT}:D luks-{HOME}:{HOME}:D'\n"
                        "label=BKOBACKUPA\npath=/backshot1/keys/disk-passphrase\nfstype=ext4\n")
        rc, out = self.run_check(f". {rec} && {self.guest('REC_FIELDS')}")
        self.assertEqual((rc, out), (0, expect(f"want_record {ROOT} {HOME}")))


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class AdoptFamilyD(Tmp):
    """bs1-luks's luks_adopt on a fake MX 25.4 as mx-bootstrap.sh leaves it:
    sysvinit, initramfs-tools, its crypttab (no comment line, both volumes
    keyscript=decrypt_keyctl).  What comes out is what the rehearsal looks
    for.  The other cases of family D: test_bs1_luks.py, AdoptD."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive/backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-unlock-key", self.here / "bs1-unlock-key")
        (self.here / "keys/disk-passphrase").write_text("s3cretpassphrase")
        for d in ("boot", "etc/init.d", "etc/default", "etc/initramfs-tools/hooks"):
            (t / d).mkdir(parents=True)
        for f in ("cryptdisks-early", "cryptdisks"):
            exe(t / "etc/init.d" / f, "#!/bin/sh\n")
        (t / "etc/default/cryptdisks").write_text("# Run cryptdisks at startup?\nCRYPTDISKS_ENABLE=Yes\n")
        (t / "proc-cmdline").write_text(f"BOOT_IMAGE=/vmlinuz-{pinned('KVER')} root=UUID={ROOT} ro quiet splash\n")
        self.tab = self.out(f'crypttab_text "$(crypttab_options 0 512)" {ROOT} {HOME}')
        (t / "crypttab").write_text(self.tab)
        exe(self.bin / "findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            if [ "$3" = -T ]; then echo /; exit 0; fi
            case "$2" in TARGET) echo "{t}/drive" ;; SOURCE) echo /dev/sda1 ;; FSTYPE) echo ext4 ;; esac
            """))
        exe(self.bin / "blkid", "#!/bin/sh\necho BKOBACKUPA\n")
        exe(self.bin / "cryptsetup", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "modinfo", "#!/bin/sh\nexit 1\n")
        # Past the file clock's tick (test_bs1_luks.py's AdoptD says why).
        exe(self.bin / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.02\n")
        rel = str(t).lstrip("/")
        exe(self.bin / "lsinitramfs", textwrap.dedent(f"""\
            #!/bin/sh
            echo usr/lib/modules/{pinned('KVER')}/kernel/drivers/usb/storage/usb-storage.ko.xz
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
            LK_CRYPTDISKS="{t}/etc/init.d/cryptdisks-early {t}/etc/init.d/cryptdisks" LK_CRYPTDISKS_DEFAULT="{t}/etc/default/cryptdisks"
            here="{self.here}" init=sysv BACKUP_LABEL=BKOBACKUPA INTERNAL_SERIAL=BKOMXTEST
            internal_disk() {{ echo nvme0n1; }}
            is_abroot() {{ false; }}
            lk_generator() {{ echo initramfs-tools; }}
            lk_luks_volumes() {{ printf '%s\\n' "/dev/nvme0n1p3 {ROOT} luks-{ROOT}" "/dev/nvme0n1p4 {HOME} luks-{HOME}"; }}
            lk_early() {{ [[ $1 == luks-{ROOT} ]]; }}
            lk_remake() {{ echo "$1" >>"{t}/remakes"; date >"{t}/boot/initrd.img-{pinned('KVER')}"; }}
            {what}
            """), env=self.env(), shell=BASH4)
        self.assertEqual(rc, 0, out + err)
        self.assertNotIn("command not found", err)
        return out + err

    def test_what_the_rehearsal_looks_for(self):
        t = self.t
        out = self.adopt()
        self.assertIn("family D (initramfs: initramfs-tools)", out)
        ours = "/usr/local/lib/backshot1/unlock-key"
        self.assertEqual((t / "crypttab").read_text(), expect(f"want_crypttab {ROOT} {HOME}").replace(ours, f"{t}{ours}"))
        fields = expect('printf %s "$REC_FIELDS"')
        rec = t / "etc/backshot1/luks-unlock"
        rc, got, err = bash(f'. "{rec}" && {fields}', shell=BASH4)
        # The fake drive's mount point is the drive's root: the same path.
        self.assertEqual((rc, got), (0, expect(f"want_record {ROOT} {HOME}")), err)
        orig = [p for p in (t / "etc/backshot1/orig").iterdir() if p.name.endswith("crypttab")]
        self.assertEqual([p.read_text() for p in orig], [self.tab])

        out = self.adopt()
        self.assertIn("unchanged; the initramfs isn't remade", out)
        self.assertIn("unchanged; the initramfs isn'\\''t remade", QTEXT, "the rehearsal looks for other words")
        self.assertEqual(len((t / "remakes").read_text().splitlines()), 1)

        self.adopt("luks_off")
        self.assertEqual((t / "crypttab").read_text(), self.tab, "--luks-off brings the installer's crypttab back")


class Guest(Tmp):
    """The mx254luks test guest: the rehearsal's MX_GUEST mode (a virtio disk
    of 64 GiB that passes for one that doesn't rotate; the first boot on
    vm-run --no-secure-boot's firmware, of the disk alone, with a setup
    script in bs1-adopt's place), and make-mx.sh around it: the setup script,
    the check boot's checks, a whole build with stand-ins for the rehearsal
    and the VM.  Without MX_GUEST the rehearsal is as it was (Rehearsal), and
    mx-bootstrap.sh has no guest case."""

    NAME = "mx254luks"
    SIZE = 64 << 30
    MAKE = TESTVM / "make-mx.sh"
    KARGS = "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
    PASSPHRASE = "abcdefghij0123456789wxyz"

    @property
    def make(self):
        return self.MAKE.read_text()

    def test_target(self):
        self.assertEqual(expect('echo "$HOST $TDEV $TP $SIZE"', self.NAME), f"mx254luks /dev/vda /dev/vda {self.SIZE}\n")
        # No partition is named by hand.
        self.assertEqual(QCODE.count("nvme0n1"), 2)
        self.assertNotIn("vda1", QCODE)
        mounted = expect('printf %s "$MOUNTED"', self.NAME)
        self.assertEqual(sorted(re.findall(r"/dev/(?:vda|nvme)\w*", mounted)), ["/dev/vda1", "/dev/vda2", "/dev/vda3", "/dev/vda4"])

    def test_the_disks_table(self):
        parts = Layout.sectors(self.out(f"mkpart_args {self.SIZE}"))
        table = expect('printf %s "$TABLE"', self.NAME)
        self.assertEqual([tuple(int(x) for x in line.split()[:3]) for line in table.splitlines()], parts)
        a100 = expect('printf %s "$TABLE"')
        self.assertEqual([line.split()[3:] for line in table.splitlines()], [line.split()[3:] for line in a100.splitlines()])
        dump = "".join(f'/dev/vda{n} : start= {s}, size= {z}, type={line.split()[3]}, uuid=X, name="primary"\n'
                       for (n, s, z), line in zip(parts, table.splitlines()))
        rc, out, err = bash("set -euo pipefail\n" + EXPECT + "table_of", dump)
        self.assertEqual((rc, out.rstrip("\n")), (0, table), err)

    def test_why_64_gib(self):
        # 61 GiB is the least that gives / the installer's minimum; the
        # numbers are in both scripts' comments.
        def root_mib(gib):
            return Layout.sectors(self.out(f"mkpart_args {gib << 30}"))[2][2] // 2048
        least = int(pinned("ROOT_MIN_MIB"))
        self.assertLess(root_mib(60), least)
        self.assertGreaterEqual(root_mib(61), least)
        parts = Layout.sectors(self.out(f"mkpart_args {self.SIZE}"))
        self.assertEqual([z // 2048 for _, _, z in parts[2:]], [17349, 46905])
        for text in (QTEXT, self.make):
            words = re.sub(r"\n# *", " ", text)
            for number in (str(least) + " MiB", "61 GiB", "17349 MiB", "46905"):
                self.assertIn(number, words)

    def test_its_crypttab_is_the_a100s(self):
        # On a disk that rotates, as QEMU's virtio disk says, minstall leaves two options out.
        self.assertEqual(self.out("crypttab_options 1 512"), "luks,keyscript=decrypt_keyctl,discard\n")
        self.assertEqual(self.out("crypttab_options 0 512"), OPTIONS + "\n")
        flag = QCODE.index("queue/rotational; echo 0 >")
        self.assertLess(QCODE.index("vm rescue rescue"), flag)
        self.assertLess(flag, QCODE.index("bash $P/mx-bootstrap.sh $SERIAL $P/$ISO_NAME $KD $HOST"))
        line = next(x for x in QCODE.splitlines() if "the guest's disk passes for one" in x)
        self.assertTrue(line.startswith("[[ -z $GUEST ]] || check "), line)

    def test_hardware(self):
        store = f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd"
        secboot = "if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd"
        disk = "virtio-blk-pci,drive=internal,serial=BKOMXTEST"
        # The rescue boot: the rehearsal's, but for the disk, which stays the first virtio disk (vda).
        argv = self.vm("rescue rescue", self.NAME)
        self.assertEqual([a.replace(disk, "nvme,drive=internal,serial=BKOMXTEST") for a in argv], self.vm("rescue rescue"))
        self.assertEqual([a for a in argv if a.startswith("virtio-blk-pci")][0], disk)
        # The first boot: the disk alone, vm-run --no-secure-boot's firmware, the same store.
        argv = self.vm("mx -", self.NAME)
        self.assertEqual([a for a in argv if re.match(r"(virtio-blk-pci|nvme|usb-storage),", a)], [disk])
        self.assertEqual([a for a in argv if a.startswith("q35")], ["q35"])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", argv)
        self.assertIn(store, argv)
        for never in (secboot, "driver=cfi.pflash01,property=secure,value=on"):
            self.assertNotIn(never, argv)
        self.assertFalse([a for a in argv if "bootindex" in a], argv)
        # vm-run's own words for that firmware, and one store from the rescue boot on.
        self.assertRegex((TESTVM / "vm-run").read_text(), r"OVMF_CODE_4M\.fd, built without SMM, on a plain q35 machine")
        self.assertEqual(QTEXT.count('cp "$OVMF/OVMF_VARS_4M.fd"'), 1)

    def test_needs_its_setup_script(self):
        empty = self.file("empty", "")
        for setup in ("", f"MX_GUEST_SETUP={self.t}/none", f"MX_GUEST_SETUP={empty}"):
            rc, out, err = bash(f"set -euo pipefail\nunset MX_GUEST_SETUP\nMX_GUEST={self.NAME}\n{setup}\n{HEAD}echo went on")
            self.assertEqual((rc, out), (2, ""), setup)
            self.assertIn("MX_GUEST needs MX_GUEST_SETUP", err)

    def test_stops_before_backshot1s_half(self):
        setup = QCODE.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$MX_GUEST_SETUP\"")
        stop = QCODE.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QCODE.index("        vm mx -\n"), setup)
        self.assertLess(QCODE.index("        installed\n"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QCODE.index("vm mx-drive drive"))
        self.assertLess(stop, QCODE.index("backshot1/bs1-qemu.py\""))
        block = QCODE[QCODE.index('            if [[ -n $GUEST ]]; then\n                echo "== $GUEST'):stop]
        self.assertRegex(block, r"            else\n                echo \"== mx: BackShot1's bs1-adopt, twice\"\n                adopt\n")
        self.assertEqual(len(re.findall(r"^\s*adopt$", QCODE, re.M)), 1)
        self.assertIn('no_pass "$W/guest-setup.log"', block)
        self.assertTrue(block.endswith('if [[ -n $GUEST ]]; then\n    if ((${#fails[@]})); then echo "FAILED: ${fails[*]}"; exit 1; fi\n'))
        # TOOLS_DIR and PORT+1 are bs1-qemu.py's.
        self.assertIn("[[ -n $GUEST || ( -x $TOOLS/bko-holt && -x $TOOLS/rustic-bko ) ]] || die", QCODE)
        self.assertIn('[[ -n $GUEST ]] || port_free "$((PORT + 1))" || die', QCODE)

    def test_the_bootstrap_has_no_guest_case(self):
        for word in ("GUEST", "console=ttyS0", "plymouth.enable", "vda"):
            self.assertNotIn(word, CODE)

    def constants(self):
        return "".join(re.search(rf"^{n}=.*\n", self.make, re.M).group(0) for n in ("USERNAME", "KARGS"))

    @unittest.skipUnless(GNU_SED, "needs GNU sed (-i with no suffix)")
    def test_setup_script(self):
        rc, s, err = bash("set -euo pipefail\n" + self.constants() + function("setup_script", self.make) + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(rc, 0, err)
        self.assertTrue(s.startswith("HASH=") and "set -euo pipefail\n" in s)
        # As little as that: init, the desktop, Plymouth's packages and GRUB's own settings stay.
        for word in ("update-initramfs", "apt", "systemctl", "lightdm", "GRUB_TERMINAL", "grub-install", "ufw"):
            self.assertNotIn(word, s)
        installed = 'GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\nGRUB_CMDLINE_LINUX=""\nGRUB_DISABLE_OS_PROBER=false\n'
        gettys = "1:2345:respawn:/sbin/getty --noclear 38400 tty1\n#T0:23:respawn:/sbin/getty -L ttyS0 9600 vt100\n"
        grub, tab, cfg = self.file("grub", installed), self.file("inittab", gettys), self.t / "grub.cfg"
        password = self.file("tester-password", "x\n")
        for f in ("id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", f"#!/bin/sh\necho \"$*\" >{self.t}/chpasswd.args\ncat >{self.t}/chpasswd.in\n")
        exe(self.bin / "update-grub", f"#!/bin/bash\n. {grub}\necho \"  linux /vmlinuz ro $GRUB_CMDLINE_LINUX_DEFAULT\" >{cfg}\ncat {self.t}/more >>{cfg}\n")
        self.file("more", "")
        if GNU_SED and GNU_SED != shutil.which("sed"):
            os.symlink(GNU_SED, self.bin / "sed")
        body = s
        for old, new in (("/etc/default/grub", grub), ("/boot/grub/grub.cfg", cfg), ("/etc/inittab", tab), ("/root/tester-password", password)):
            self.assertIn(old, body)
            body = body.replace(old, str(new))
        # Twice: the farm's words and the getty once each, and nothing else moved.
        for _ in range(2):
            rc, out, err = bash(body, env=self.env())
            self.assertEqual(rc, 0, out + err)
            self.assertNotIn("$6$salt", out + err)
        self.assertEqual(grub.read_text(), installed.replace("quiet splash", f"quiet splash {self.KARGS}"))
        self.assertIn(f"ro quiet splash {self.KARGS}\n", cfg.read_text())
        self.assertEqual(tab.read_text(), gettys + "T0:2345:respawn:/sbin/getty -L ttyS0 115200 vt100\n")
        self.assertFalse(password.exists())
        self.assertEqual((self.t / "chpasswd.in").read_text(), "root:$6$salt$h4sh/x.y\ntester:$6$salt$h4sh/x.y\n")
        self.assertEqual((self.t / "chpasswd.args").read_text(), "-e\n")
        # What the installer didn't leave is refused.
        other = "menuentry 'Windows (on /dev/vdb1)' {\n"
        for what, text, more, why in (("two lines", installed + 'GRUB_CMDLINE_LINUX_DEFAULT="quiet"\n', "", "not one GRUB_CMDLINE_LINUX_DEFAULT line"),
                                      ("single quotes", installed.replace('"quiet splash"', "'quiet splash'"), "", "no GRUB_CMDLINE_LINUX_DEFAULT="),
                                      ("another system", installed, other, "names another system")):
            with self.subTest(what=what):
                grub.write_text(text)
                self.file("more", more)
                rc, out, err = bash(body, env=self.env())
                self.assertNotEqual(rc, 0)
                self.assertIn(why, out)
        self.file("more", "")
        grub.write_text(installed)
        tab.write_text(gettys + "T0:23:respawn:/sbin/getty -L ttyS1 9600 vt100\n")
        rc, out, err = bash(body, env=self.env())
        self.assertNotEqual(rc, 0)
        self.assertIn("not one getty on ttyS0", out)

    def check_boot(self, **change):
        """The check boot's script, run here as the guest's shell would, on a
        fake guest with CHANGE: its exit status and its lines."""
        t = self.t
        g = {"cmdline": f"BOOT_IMAGE=/vmlinuz-6.12.122+deb13-amd64 root=UUID={ROOT} ro quiet splash {self.KARGS}\n",
             "crypttab": f"luks-{ROOT} UUID={ROOT} none {OPTIONS}\nluks-{HOME} UUID={HOME} none {OPTIONS}\n",
             "lsb-release": "DISTRIB_ID=MX\nDISTRIB_RELEASE=25.4\n", "hostname": self.NAME, "boot_done": 0, "pid1": 0, "version": 2,
             "home": f"/dev/mapper/luks-{HOME}", "boot": "/dev/vda2", "swap": "/swap/swap\\n/dev/zram0", "current": "0004",
             "ps": ["init", "lightdm", "NetworkManager", "cron", "sshd"], "root": "$6$a$b", "tester": "$6$a$b", "password": False, "rc5": "S03ssh"}
        g.update(change)
        shutil.rmtree(t / "guest", True)
        for d in ("rcS.d", "rc5.d", "init.d"):
            (t / "guest" / d).mkdir(parents=True)
        for f in ("cmdline", "crypttab", "lsb-release"):
            self.file(f"guest/{f}", g[f])
        if g["password"]:
            self.file("guest/tester-password", "x\n")
        for n, rc in (("ssh", 0), ("ufw", 0), ("bootlogs", 3)):
            exe(t / "guest/init.d" / n, f"#!/bin/sh\n[ \"$1\" = status ] && exit {rc}\nexit 99\n")
        exe(t / "guest/rcS.d/S13ufw", "#!/bin/sh\n")
        exe(t / "guest/rc5.d/S07bootlogs", "#!/bin/sh\n")
        exe(t / "guest/rc5.d" / g["rc5"], "#!/bin/sh\n")
        efi = ("BootCurrent: %s\\nBootOrder: 0004,0001\\nBoot0001* UiApp\\tFvVol(x)\\n"
               "Boot0004* MX Linux\\tHD(1,GPT,5,0x800,0x80000)/\\\\EFI\\\\MX\\\\shimx64.efi\\n" % g["current"])
        for name, text in {
                "hostname": f"echo {g['hostname']}", "efibootmgr": f"printf '{efi}'", "runlevel": "echo N 5", "uname": "echo 6.12.122+deb13-amd64",
                "ps": "printf '%s\\n' " + " ".join(g["ps"]), "swapon": f"[ $# = 1 ] || printf '{g['swap']}\\n'",
                "readlink": 'echo "$2"', "lsblk": ":", "find": ":", "df": ":",
                "findmnt": f"case \"$2 $3\" in\n'SOURCE /') echo /dev/mapper/luks-{ROOT} ;;\n'SOURCE /home') echo {g['home']} ;;\n"
                           f"'SOURCE /boot') echo {g['boot']} ;;\n'SOURCE /boot/efi') echo /dev/vda1 ;;\n"
                           "'FSTYPE /'|'FSTYPE /home') echo ext4 ;;\nesac",
                "cryptsetup": f"case \"$1 $2\" in\n'luksUUID /dev/vda3') echo {ROOT} ;;\n'luksUUID /dev/vda4') echo {HOME} ;;\n"
                              f"'luksDump /dev/vda'*) printf 'LUKS header information\\nVersion:       \\t{g['version']}\\n' ;;\nesac",
                "getent": f"case \"$3$2\" in\nroot) echo 'root:{g['root']}:20000::::::' ;;\ntester) echo 'tester:{g['tester']}:20000::::::' ;;\nesac"}.items():
            exe(self.bin / name, f"#!/bin/sh\n{text}\n")
        # (function() would end at the first of the script's own functions.)
        fn = re.search(r"^check_script\(\) {\n.*?^SH\n}\n", self.make, re.M | re.S).group(0)
        rc, s, err = bash(f"set -euo pipefail\nREHEARSAL={QEMU} name={self.NAME}\n{self.constants()}{fn}check_script")
        self.assertEqual(rc, 0, err)
        # The rehearsal's own two checks, tried in GuestChecks; here they say what they are told.
        for n in ("BOOT_DONE", "PID1"):
            text = expect('printf %s "$' + n + '"')
            own = f"{n}='{text}'\n"
            self.assertIn(own, s)
            s = s.replace(own, f"{n}='exit {g[n.lower()]}'\n")
        for old, new in (("/proc/cmdline", "cmdline"), ("/etc/crypttab", "crypttab"), ("/etc/lsb-release", "lsb-release"), ("/etc/rcS.d", "rcS.d"),
                         ("/etc/rc5.d", "rc5.d"), ("/etc/init.d", "init.d"), ("/root/tester-password", "tester-password")):
            self.assertIn(old, s)
            s = re.sub(rf"(?<![\w]){re.escape(old)}", str(t / "guest" / new), s)
        r = subprocess.run([BASH, "-s"], input=s, capture_output=True, text=True, timeout=60, env=self.env())
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout.splitlines()

    def test_check_boot(self):
        rc, lines = self.check_boot()
        self.assertEqual((rc, [x for x in lines if x.startswith("FAIL")]), (0, []))
        self.assertEqual(len([x for x in lines if x.startswith("ok    ")]), 12)
        self.assertIn("ok    the firmware booted \\EFI\\MX\\shimx64.efi", lines)
        self.assertIn(f"root volume: luks-{ROOT}", lines)
        self.assertIn(f"home volume: luks-{HOME}", lines)
        # The scripts whose status isn't 0, as ht1.sh's boot state names them.
        self.assertEqual([x for x in lines if x.startswith("down ")], ["down bootlogs"])

    def test_check_boot_fails_one_by_one(self):
        cmdline = f"BOOT_IMAGE=/vmlinuz-6.12.122+deb13-amd64 root=UUID={ROOT} ro quiet splash {self.KARGS}\n"
        tab = f"luks-{ROOT} UUID={ROOT} none {OPTIONS}\nluks-{HOME} UUID={HOME} none {OPTIONS}\n"
        for change, what in (
                ({"boot_done": 1}, "rc has ended"), ({"pid1": 1}, "PID 1 is sysvinit"), ({"hostname": "mx1"}, "hostname"),
                ({"lsb-release": "DISTRIB_ID=MX\nDISTRIB_RELEASE=25.3\n"}, "lsb-release"),
                ({"cmdline": cmdline.replace(" plymouth.enable=0", "")}, "the command line"),
                ({"cmdline": cmdline.replace("ro quiet", "ro init=/lib/systemd/systemd quiet")}, "the command line"),
                ({"version": 1}, "/ and /home are ext4"), ({"home": f"/dev/mapper/luks-{ROOT}"}, "/ and /home are ext4"),
                ({"boot": "/dev/vda1"}, "/ and /home are ext4"),
                ({"crypttab": tab.replace(",no-read-workqueue,no-write-workqueue", "")}, "crypttab"),
                ({"crypttab": tab.replace("keyscript=decrypt_keyctl,", "", 1)}, "crypttab"),
                ({"crypttab": tab + "swap /dev/vda5 /dev/urandom swap\n"}, "crypttab"),
                ({"swap": "/swap/swap"}, "the swap file and zram"), ({"ps": ["init", "NetworkManager", "cron"]}, "LightDM"),
                ({"ps": ["init", "lightdm", "NetworkManager", "cron", "plymouthd"]}, "LightDM"), ({"current": "0001"}, "the firmware booted"),
                ({"tester": "$6$a$c"}, "rc5 starts sshd"), ({"root": "!", "tester": "!"}, "rc5 starts sshd"),
                ({"rc5": "K01ssh"}, "rc5 starts sshd"), ({"password": True}, "no ")):
            with self.subTest(change=change):
                rc, lines = self.check_boot(**change)
                failed = [x[6:] for x in lines if x.startswith("FAIL")]
                self.assertEqual((rc, len(failed)), (1, 1), failed)
                self.assertTrue(failed[0].startswith(what), failed)

    # A stand-in for the rehearsal's guest mode, and one for vm-run: the
    # serial console asks as decrypt_keyctl does, and SSH answers once the
    # passphrase came.
    REHEARSAL = r"""#!/bin/bash
BOOT_DONE='exit 0'
PID1='exit 0'
set -eu
[ "$MX_GUEST" = mx254luks ] && [ -s "$MX_GUEST_SETUP" ] && [ "$3" = - ]
mkdir -p "$4/keys"
printf '%s' "$KEY" >"$4/keys/disk-passphrase"; echo k >"$4/keys/id_ed25519"; echo p >"$4/keys/id_ed25519.pub"
echo vars >"$4/vars.fd"
for f in bootstrap console-rescue console-mx guest-setup; do echo "$f" >"$4/$f.log"; done
echo disk >"$DISK_DIR/internal.qcow2"
[ "$MODE" != install ] || { echo "FAILED: x"; exit 1; }
echo INSTALLED
"""
    VM_RUN = r"""#!/usr/bin/env python3
import os, select, sys, time
t, mode, key = os.environ["T"], os.environ["MODE"], os.environ["KEY"].encode()
open(t + "/vm-run.args", "w").write(" ".join(sys.argv[1:]))
def ask(prompt, wait=20):
    os.write(1, prompt)
    got = b""
    while not got.endswith(b"\r"):
        if not select.select([0], [], [], wait)[0]:
            sys.exit("nothing is typed")
        got += os.read(0, 1)
    assert got[:-1] == key, got
if mode == "words":
    ask(b"\nThe passphrase of luks-x, please: ", 1)
if mode == "grub":
    ask(b"Enter passphrase for hd0,gpt2 (x): ")
if mode != "silent":
    ask(b"\nCaching passphrase for luks-%s: " % os.environ["ROOT_U"].encode())
if mode == "home":
    ask(b"\nCaching passphrase for luks-%s: " % os.environ["HOME_U"].encode())
os.write(1, b"\nUsing cached passphrase for luks-%s.\n" % os.environ["HOME_U"].encode())
if mode == "leak":
    os.write(1, key + b"\n")
if mode != "nologin":
    os.write(1, b"\nmx254luks login: ")
open(t + "/up", "w").close()
end = time.time() + 60
while not os.path.exists(t + "/off") and time.time() < end:
    time.sleep(0.05)
"""
    SSH = r"""#!/bin/sh
for a; do cmd=$a; done
[ -e "$T/up" ] || exit 255
case $cmd in
true) ;;
"bash -s") cat >"$T/check-script"; echo "root volume: luks-$ROOT_U"; echo "home volume: luks-$HOME_U"; echo "ok    all"
    [ "$MODE" != check ] || { echo "FAIL  one"; exit 1; } ;;
"sync; poweroff") : >"$T/off" ;;
*) exit 9 ;;
esac
"""

    def build(self, mode="good"):
        """make-mx.sh with MODE's stand-ins, in a new WORK_DIR: its exit
        status, its output and that directory."""
        t = self.t / f"build-{mode}"
        tv, fakes, tmp = t / "testvm", t / "bin", t / "tmp"
        for d in (tv / "realworld", fakes, tmp):
            d.mkdir(parents=True)
        shutil.copy(self.MAKE, tv / "make-mx.sh")
        # The real one, its waits scaled down (as test_console_boot.py's).
        boot = (TESTVM / "console-boot.py").read_text()
        for name, short in (("GUARD_S", "1"), ("SETTLE_S", "0.2")):
            boot, n = re.subn(rf"(?m)^{name} = \d+", f"{name} = {short}", boot)
            self.assertEqual(n, 1, name)
        exe(tv / "console-boot.py", boot)
        exe(tv / "realworld/mx-bootstrap-qemu.sh", self.REHEARSAL)
        exe(tv / "vm-run", self.VM_RUN)
        exe(tv / "add-ssh-key.sh", "#!/bin/sh\n")
        exe(fakes / "ssh", self.SSH)
        exe(fakes / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.05\n")
        exe(fakes / "qemu-img", f"#!/bin/sh\necho \"$@\" >>{t}/qemu-img.args\n")
        exe(fakes / "virt-fw-vars", "#!/bin/sh\necho 'Boot0004 : attr=1 title=\"MX Linux\" devpath=Partition(1,x)/FilePath(x)'\n")
        for f in ("qemu-system-x86_64", "mkfs.ext4", "sfdisk", "ssh-keygen"):
            exe(fakes / f, "#!/bin/sh\n")
        if not shutil.which("setsid"):
            exe(fakes / "setsid", '#!/bin/sh\nexec "$@"\n')
        iso, img = self.file(f"build-{mode}/MX-25.4_Xfce_x64.iso", "x"), self.file(f"build-{mode}/rescue.img", "x")
        r = subprocess.run([BASH, str(tv / "make-mx.sh"), self.NAME, str(iso), str(img), str(t / "w")], capture_output=True, text=True, timeout=120,
                           env={**os.environ, "PATH": f"{fakes}{os.pathsep}{os.environ['PATH']}", "TMPDIR": str(tmp), "ADD_SSH_KEY": str(tv / "add-ssh-key.sh"),
                                "T": str(t), "MODE": mode, "KEY": self.PASSPHRASE, "ROOT_U": ROOT, "HOME_U": HOME})
        self.assertEqual(list(tmp.iterdir()), [], "the scratch is left")
        self.assertNotIn(self.PASSPHRASE, r.stdout + r.stderr)
        return r.returncode, r.stdout + r.stderr, t / "w"

    @unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
    @unittest.skipUnless(GNU_SED, "needs GNU sed (-i with no suffix)")
    def test_a_build(self):
        rc, out, w = self.build()
        self.assertEqual(rc, 0, out)
        self.assertIn('snapshot "fresh-install"', out.splitlines()[-1])
        self.assertIn("ok    the initramfs asked for the passphrase on the serial port, for /'s volume only", out)
        self.assertEqual(sorted(p.name for p in w.iterdir()), [
            "bootstrap.log", "check-boot-serial.log", "check-boot.txt", "console-passphrase", "first-boot-serial.log", "guest-setup.log", "id_ed25519",
            "id_ed25519.pub", "install-serial.log", "install.log", "mx254luks.qcow2", "root-password", "uefi-vars.fd", "vm-run-options"])
        # What the farm reads, as it reads it; the secrets are the owner's only.
        self.assertEqual((w / "console-passphrase").read_text(), self.PASSPHRASE)
        for f in ("console-passphrase", "id_ed25519", "root-password"):
            self.assertEqual((w / f).stat().st_mode & 0o777, 0o600, f)
        options = "--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOMXTEST --memory 4096"
        self.assertEqual((w / "vm-run-options").read_text(), options + "\n")
        self.assertEqual((w.parent / "vm-run.args").read_text(), f"{options} --snapshot mx254luks.qcow2")
        self.assertEqual((w.parent / "qemu-img.args").read_text(), "snapshot -c fresh-install mx254luks.qcow2\n")
        self.assertIn("checks </dev/null 2>&1; exit $fail\n", (w.parent / "check-script").read_text())
        # A built guest is never overwritten.
        before = {p.name: p.read_bytes() for p in w.iterdir()}
        r = subprocess.run([BASH, str(w.parent / "testvm/make-mx.sh"), self.NAME, str(w.parent / "MX-25.4_Xfce_x64.iso"), str(w.parent / "rescue.img"), str(w)],
                           capture_output=True, text=True, timeout=30, env={**os.environ, "PATH": f"{w.parent}/bin{os.pathsep}{os.environ['PATH']}",
                                                                            "ADD_SSH_KEY": str(w.parent / "testvm/add-ssh-key.sh")})
        self.assertEqual(r.returncode, 1)
        self.assertIn("already exists; move it away", r.stderr)
        self.assertEqual({p.name: p.read_bytes() for p in w.iterdir()}, before)

    @unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
    @unittest.skipUnless(GNU_SED, "needs GNU sed (-i with no suffix)")
    def test_builds_that_fail(self):
        for mode, why in (("install", "the install failed (exit 1)"), ("check", "the check boot isn't right"),
                          ("words", "the guest never answered on SSH"),
                          ("silent", "prompt never showed on the serial console"), ("home", "asked for /home's volume too"),
                          ("grub", "GRUB asked for a passphrase"), ("nologin", "no login prompt on ttyS0"),
                          ("leak", "the passphrase is in ./check-boot-serial.log")):
            with self.subTest(mode=mode):
                rc, out, w = self.build(mode)
                self.assertEqual(rc, 1, out)
                self.assertIn(why, out)
                self.assertFalse((w.parent / "qemu-img.args").exists(), "a snapshot of a guest that isn't right")
                # The evidence is kept, with the keys while the disk has no other copy of them.
                kept = [p for p in w.iterdir() if p.name.startswith("failed-")]
                self.assertEqual(len(kept), 1)
                names = sorted(p.name for p in kept[0].iterdir())
                if mode == "install":
                    self.assertTrue({"disk-passphrase", "id_ed25519", "vars.fd", "bootstrap.log"} <= set(names), names)
                    self.assertEqual((kept[0] / "disk-passphrase").stat().st_mode & 0o777, 0o600)
                else:
                    self.assertEqual(names, ["vm-run.log"])
                self.assertNotIn("setup.sh", names)

    def test_the_prompt_is_console_boots(self):
        # The words the builder counts are decrypt_keyctl's, which the VM's
        # console-boot.py answers (test_console_boot.py types at them).
        boot = (TESTVM / "console-boot.py").read_text()
        lines = re.findall(r"^PROMPT = .*$", boot, re.M)
        self.assertEqual(len(lines), 2)
        ns = {"re": re}
        exec("\n".join(lines), ns)      # our own file's two regular expressions
        self.assertTrue(ns["PROMPT"].search(f"\r\nCaching passphrase for luks-{ROOT}: ".encode()))
        self.assertIn('grep -aoE "Caching passphrase for $1" check-boot-serial.log', self.make)
        # In a block that keys no registered guest's cell.
        self.assertRegex(boot, r"(?s)\n# t2-only: mx254luks\n(?:# [^\n]*\n)+PROMPT = re\.compile\(PROMPT\.pattern [^\n]*\n# t2-only-end\n")
        for spec in (TESTVM / "test2/holt/spec.json", TESTVM / "test2/guest/spec.json", TESTVM / "test2/classes.json"):
            self.assertNotIn(self.NAME, spec.read_text(), "registered: console-boot.py's t2-only markers have to go")

    def test_builder_refuses(self):
        self.assertTrue(os.access(self.MAKE, os.X_OK))
        other, iso, img, w = self.file("other.iso", "x"), self.file("MX-25.4_Xfce_x64.iso", "x"), self.file("rescue.img", "x"), self.t / "w"
        for args, why in ((["mx25", "/x", "/y", "/z"], "NAME is mx254luks"), ([self.NAME], "usage:"),
                          ([self.NAME, "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          ([self.NAME, other, "/y", w], "the ISO should be MX-25.4_Xfce_x64.iso"),
                          ([self.NAME, iso, self.t / "none.img", w], "no such rescue image")):
            r = subprocess.run([BASH, str(self.MAKE), *map(str, args)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)
            self.assertFalse(w.exists())
        self.assertEqual(re.search(r"^ISO_NAME=(\S+)$", self.make, re.M).group(1), pinned("ISO_NAME"))
        self.assertRegex(QTEXT, r"(?m)^SERIAL=BKOMXTEST ")

    def test_what_ht1_reads(self):
        # ht1.sh types a guest's console-passphrase at every boot, boots it on
        # copies of uefi-vars.fd with --no-secure-boot (GVARS), and reads its
        # vm-run-options and id_ed25519 from ~/backotter-work/vms/GUEST.
        ht1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
        for f in ("console-passphrase", 'gkey=$GD/id_ed25519', '$GD/vm-run-options', "W=/home/m/backotter-work",
                  '--guest-vars) d=${o[++i]}', "devpath=Partition\\(", '" --no-secure-boot "'):
            self.assertIn(f, ht1)
        # Its words for a crypttab entry with a key file, which neither volume is.
        self.assertIn("grep -aq 'Please unlock disk'", ht1)

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-S", "warning", str(self.MAKE)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)


if __name__ == "__main__":
    unittest.main()
