"""lmde-bootstrap.sh (testvm/realworld: LMDE 7 Cinnamon, Debian 13
underneath, from the rescue stick, laid out as its live-installer 2025.10.12
does "Automated Installation" with "Use LVM" and "Encrypt") and its QEMU
rehearsal: the arguments, and the installer's rules as the script's own
functions run them from its text: the swap volume's size, write_fstab's and
write_crypttab's texts to the byte, setup_hostname's /etc/hosts,
setup_keyboard's rewrites (XKBOPTIONS written without its newline),
61_live-installer.cfg, the boot loader's debs as the installer's three globs
pick them, do_check_grub's entry test, whether update-initramfs is
initramfs-tools' own or still live-tools' wrapper, and check_installer's
refusal of an installer that lacks a line it replays; that the live command
line and those checks come before what depends on them; the way down (the swap
off, the volume group deactivated, by dmsetup if lvm doesn't).  The
rehearsal's BackShot1 phase: what it stages and the record and crypttab line
it wants (family D: the installer's options with the keyscript added).  The
private test guest lmde7 (class Guest): the rehearsal's LMDE_GUEST mode, which
a rehearsal never enters, and make-lmde.sh around it.  No root, no disk, no ISO: the script stops at its root check.  Not run: the
replay itself (docs/design/lmde.md)."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("lmde-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "lmde-bootstrap.sh"
QEMU = TESTVM / "realworld" / "lmde-bootstrap-qemu.sh"
LINUXLITE_QEMU = TESTVM / "realworld" / "linuxlite-bootstrap-qemu.sh"
MAKE = TESTVM / "make-lmde.sh"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
VARS = ("LUKS_NAME=lvmlmde VG=lvmlmde LI_VERSION=2025.10.12\n"
        "LVROOT=/dev/mapper/lvmlmde-root LVSWAP=/dev/mapper/lvmlmde-swap\n")


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


FUNCTIONS = ["die", "check_passphrase", "swap_mb", "root_mb", "part_prefix", "fstab_text", "crypttab_line", "hosts_text",
             "keyboard_rewrite", "grub_61_text", "grub_has_entry", "efi_debs", "real_update_initramfs", "check_installer"]


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + VARS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out

    def tmpdir(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        return Path(d)


class Arguments(unittest.TestCase):
    """Everything before the root check."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def test_good_command_line_reaches_the_root_check(self):
        rc, out = self.run_script("214532A60C34", "/mnt/bs1-backup/backshot1/lmde/lmde-7-cinnamon-64bit.iso",
                                  "/mnt/bs1-backup/backshot1/keys", "x13")
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)

    def test_bad_command_lines(self):
        iso, keys = "/x/m.iso", "/x/keys"
        for want, args in (("usage:", ()), ("usage:", ("S", iso, keys)), ("usage:", ("S", iso, keys, "x13", "more")),
                           ("isn't a plain serial number", ("S N", iso, keys, "x13")),
                           ("isn't a plain host name", ("S", iso, keys, "X13")),
                           ("absolute paths", ("S", "m.iso", keys, "x13"))):
            with self.subTest(args=args):
                rc, out = self.run_script(*args)
                self.assertEqual(rc, 1, out)
                self.assertNotIn("run it as root", out)
                self.assertIn(want, out)

    def test_pins(self):
        self.assertIn("ISO_SHA256=520b9de3e06871d69292f0e82a5979b62088ad83fdf4dce1d19100118a7033e4\n", TEXT)
        self.assertIn("LI_VERSION=2025.10.12\n", TEXT)
        self.assertRegex(TEXT, r"(?m)^LUKS_NAME=lvmlmde ")
        self.assertRegex(TEXT, r"(?m)^VG=lvmlmde ")
        self.assertRegex(TEXT, r"(?m)^EFI_ID=debian ")
        self.assertRegex(TEXT, r'(?m)^LIVE_CMDLINE=".* boot=live .*"$')

    def test_syntax(self):
        for f in (SCRIPT, QEMU, MAKE):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_nothing_of_mint27_left(self):
        for text in (TEXT, QTEXT):
            self.assertNotRegex(text, r"(?i)mint27|mint 27|swapfile|/ubuntu\b|EFI.ubuntu")


class Sizes(Base):
    def test_swap_is_the_ram_rounded_as_python_rounds(self):
        # create_partitions: int(round(MemTotal_kB / 1024, 0)), half to even.
        for kb in (2_000_000, 7_779_328, 8_135_244, 8_135_680, 1024 * 7000 + 512, 1024 * 7001 + 512, 65_000_001):
            with self.subTest(kb=kb):
                self.assertEqual(int(self.out(f"swap_mb {kb}")), int(round(kb / 1024, 0)))

    def test_root_left_over(self):
        # 40 GiB and 8 GB of RAM (the rehearsal): room; 16 GiB: none.
        self.assertEqual(int(self.out("root_mb 42949672960 7944")), 40960 - 1267 - 17 - 7944 - 1024 + 0)
        self.assertLess(int(self.out("root_mb 17179869184 7944")), 12000)
        self.assertIn("MIN_ROOT_MB=12000 ", TEXT)
        self.assertLess(TEXT.index("(( ROOT_MB >= MIN_ROOT_MB ))"), TEXT.index('step "erasing $DISK'))


class Texts(Base):
    def test_fstab(self):
        got = self.out("fstab_text R-UUID S-UUID /dev/nvme0n1p2 B-UUID /dev/nvme0n1p1 E-UUID")
        self.assertEqual(got, "#### Static Filesystem Table File\nproc\t/proc\tproc\tdefaults\t0\t0\n"
                              "# /dev/mapper/lvmlmde-root\nUUID=R-UUID /  ext4 defaults 0 1\n"
                              "# /dev/mapper/lvmlmde-swap\nUUID=S-UUID none   swap sw 0 0\n"
                              "# /dev/nvme0n1p2\nUUID=B-UUID /boot  ext4 defaults 0 1\n"
                              "# /dev/nvme0n1p1\nUUID=E-UUID /boot/efi  vfat defaults 0 1\n")

    def test_crypttab_line_and_61(self):
        self.assertEqual(self.out(f"crypttab_line {UUID}"), f"lvmlmde   UUID={UUID}   none   luks,discard,tries=3\n")
        self.assertEqual(self.out(f"grub_61_text {UUID}"),
                         f'#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX="cryptdevice=UUID={UUID}:lvmlmde '
                         'root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap"\n')

    def test_hosts(self):
        self.assertEqual(self.out("hosts_text x13"),
                         "127.0.0.1\tlocalhost\n127.0.1.1\tx13\n# The following lines are desirable for IPv6 capable hosts\n"
                         "::1     localhost ip6-localhost ip6-loopback\nfe00::0 ip6-localnet\nff00::0 ip6-mcastprefix\n"
                         "ff02::1 ip6-allnodes\nff02::2 ip6-allrouters\nff02::3 ip6-allhosts\n")

    def test_keyboard_rewrite(self):
        d = self.tmpdir()
        # The image's /etc/default/keyboard and console-setup.
        (d / "keyboard").write_text('# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                                    'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=""\n\nBACKSPACE="guess"\n')
        (d / "console-setup").write_text('# CONFIGURATION FILE FOR SETUPCON\n\nACTIVE_CONSOLES="/dev/tty[1-6]"\n\nCHARMAP="UTF-8"\n')
        got = self.out(f"keyboard_rewrite {d}/keyboard pc105 us '' yes")
        self.assertEqual(got, '# KEYBOARD CONFIGURATION FILE\n\n# Consult the keyboard(5) manual page.\n\n'
                              'XKBMODEL="pc105"\nXKBLAYOUT="us"\nXKBVARIANT=""\nXKBOPTIONS=grp:win_space_toggle\nBACKSPACE="guess"\n')
        self.assertEqual(self.out(f"keyboard_rewrite {d}/console-setup pc105 us '' no"), (d / "console-setup").read_text())
        got = self.out(f"printf 'XKBVARIANT=\"\"\\r\\nXKBOPTIONS=x' >{d}/k2; keyboard_rewrite {d}/k2 m fr oss yes")
        self.assertEqual(got, 'XKBVARIANT="oss"\nXKBOPTIONS=grp:win_space_toggle')

    def test_efi_debs(self):
        # The pool's paths, as the ISO has them: the installer's three globs.
        d = self.tmpdir()
        want = ["g/grub2/grub-efi-amd64-bin_2.12-9_amd64.deb", "g/grub2/grub-efi-amd64_2.12-9_amd64.deb", "g/grub2/grub-efi_2.12-9_amd64.deb",
                "g/grub-efi-amd64-signed/grub-efi-amd64-signed_1+2.12+9_amd64.deb", "s/shim/shim-unsigned_15.8-1_amd64.deb",
                "s/shim-helpers-amd64-signed/shim-helpers-amd64-signed_1+15.8+1_amd64.deb", "s/shim-signed/shim-signed_1.47+15.8-1_amd64.deb"]
        for p in want + ["g/grub2/grub-common_2.12-9_amd64.deb", "g/grub2/grub2-common_2.12-9_amd64.deb", "s/systemd/systemd_257.8-1_amd64.deb"]:
            (d / "main" / p).parent.mkdir(parents=True, exist_ok=True)
            (d / "main" / p).write_text("")
        self.assertEqual(sorted(self.out(f"efi_debs {d}").splitlines()), sorted(f"{d}/main/{p}" for p in want))
        self.assertEqual(self.out(f"efi_debs {d}/none"), "")

    def test_grub_entry(self):
        cfg = self.tmpdir() / "grub.cfg"
        cfg.write_text("menuentry 'LMDE 7 Gigi' --class linuxmint --class gnu-linux {\n")
        self.assertEqual(self.sh(f"grub_has_entry {cfg}")[0], 0)
        cfg.write_text("menuentry 'Debian GNU/Linux' --class debian {\n")
        self.assertEqual(self.sh(f"grub_has_entry {cfg}")[0], 1)

    def test_part_prefix(self):
        self.assertEqual(self.out("part_prefix /dev/nvme0n1; part_prefix /dev/sda"), "p\n\n")

    def test_check_passphrase(self):
        d = self.tmpdir()
        for want, text in ((0, "correct horse"), (1, "short"), (1, "with newline\n"), (1, "accent\u00e9 here")):
            (d / "k").write_text(text)
            with self.subTest(text=text):
                self.assertEqual(self.sh(f"check_passphrase {d}/k")[0], want)


class Wrapper(Base):
    """live-tools' update-initramfs: before its purge, and after."""

    def image(self):
        sq = self.tmpdir()
        (sq / "usr/sbin").mkdir(parents=True)
        (sq / "usr/bin").mkdir()
        (sq / "usr/bin/live-update-initramfs").write_text("#!/bin/sh\n# wrapper\n")
        (sq / "usr/sbin/update-initramfs").symlink_to("../bin/live-update-initramfs")
        (sq / "usr/sbin/update-initramfs.orig.initramfs-tools").write_text("#!/bin/sh\n# the real one\n")
        return sq

    def test_real_update_initramfs(self):
        sq = self.image()
        t = self.tmpdir() / "t"
        shutil.copytree(sq, t, symlinks=True)
        real = lambda: self.sh(f"real_update_initramfs {t} {sq}")[0]
        self.assertEqual(real(), 1, "still diverted")
        (t / "usr/sbin/update-initramfs").unlink()
        self.assertEqual(real(), 1, "the wrapper gone, the real one not renamed back")
        (t / "usr/sbin/update-initramfs.orig.initramfs-tools").rename(t / "usr/sbin/update-initramfs")
        self.assertEqual(real(), 0)
        (t / "usr/sbin/update-initramfs").write_text("#!/bin/sh\nexit 0\n")
        self.assertEqual(real(), 1, "another file")


class Installer(Base):
    """check_installer, against files made of the lines it wants."""

    def wants(self):
        blocks = re.findall(r"<<'WANT'\n(.*?)^WANT$", function("check_installer"), re.M | re.S)
        self.assertEqual(len(blocks), 2)
        return [b.splitlines() for b in blocks]

    def make(self, inst, part, main="            # Force LVM for LUKs\n"):
        d = self.tmpdir()
        (d / "installer.py").write_text("\n".join(inst) + "\n")
        (d / "partitioning.py").write_text("\n".join(part) + "\n")
        (d / "main.py").write_text(main)
        return d

    def test_all_lines_there(self):
        self.out(f"check_installer {self.make(*self.wants())}")

    def test_any_line_missing_stops(self):
        inst, part = self.wants()
        self.assertGreater(len(inst), 30)
        self.assertGreater(len(part), 7)
        for i in range(len(inst)):
            with self.subTest(line=inst[i]):
                rc, _, err = self.sh(f"check_installer {self.make(inst[:i] + inst[i + 1:], part)}")
                self.assertEqual(rc, 1)
                self.assertIn(f'installer.py has no "{inst[i]}"', err)
        for i in range(len(part)):
            with self.subTest(line=part[i]):
                rc, _, err = self.sh(f"check_installer {self.make(inst, part[:i] + part[i + 1:])}")
                self.assertEqual(rc, 1)
                self.assertIn(f'partitioning.py has no "{part[i]}"', err)
        self.assertEqual(self.sh(f"check_installer {self.make(inst, part, 'x')}")[0], 1)


class Order(unittest.TestCase):
    """The replay's order where it matters."""

    def order(self, marks):
        for m in marks:
            self.assertEqual(TEXT.count(m), 1, m)
        idx = [TEXT.index(m) for m in marks]
        self.assertEqual(idx, sorted(idx))

    def test_nothing_erased_before_the_checks_and_the_debs(self):
        erase = TEXT.index('step "erasing $DISK')
        for before in ('die "mint-drivers wants broadcom-sta-dkms', 'die "another disk has a VG $VG', 'die "$DISK (serial $SERIAL) is a USB disk"',
                       'die "$p is on $DISK"', 'die "the stick is on $DISK"', 'sed \'s/^/  /\' "$DEBS/SHA256SUMS"', 'check_installer "$LI"'):
            self.assertLess(TEXT.index(before), erase, before)

    def test_installer_order(self):
        self.order(['lsh "parted -s $DISK mklabel gpt"', "mkpart 1 2MB 302MB 'mkfs.vfat %s -F 32 '", "mkpart 2 303MB 1327MB 'mkfs.ext4 -F %s'",
                    "mkpart 3 1328MB 100% 'mkfs.ext4 -F %s'", 'set 1 boot on ; sync"',
                    'live cryptsetup luksFormat -c aes-xts-plain64 -h sha256 -s 512 "$ROOTP" <"$KEY"', 'live cryptsetup luksOpen "$ROOTP" "$LUKS_NAME" <"$KEY"',
                    'lsh "pvcreate -y /dev/mapper/$LUKS_NAME"', 'lsh "vgcreate -y $VG /dev/mapper/$LUKS_NAME"',
                    'lsh "lvcreate -y -n root -L 1GB $VG"', 'lsh "lvcreate -y -n swap -L ${SWAP_MB}MB $VG"', 'lsh "lvextend -l 100%FREE /dev/$VG/root"',
                    'lsh "mkfs.ext4 $LVROOT -FF"', 'lsh "mkswap -f $LVSWAP"', 'lsh "swapon $LVSWAP"',
                    'lsh "rsync --verbose --archive --no-D --acls --hard-links --xattrs',
                    'apt-get remove --purge --yes grub-pc"', 'in_sh "dpkg -i /debs/*"', 'in_sh "apt-get remove --purge --yes --force-yes $remove"',
                    "in_root adduser --disabled-password", 'in_sh "passwd -dl root"', 'fstab_text "$ROOT_FS_UUID" "$SWAP_UUID"',
                    'crypttab_line "$LUKS_UUID"', 'hosts_text "$HOST"', 'grub_61_text "$LUKS_UUID"', 'in_sh "grub-install --force $DISK"',
                    'in_sh "/usr/sbin/update-initramfs -t -u -k all"', 'in_sh "dpkg --configure -a"', 'in_sh "dpkg -i /run/bko-debs/*.deb"',
                    "echo BKO-LMDE-INSTALL-OK"])

    def test_live_command_line_covers_the_installer_s_steps(self):
        # live-tools' wrapper does nothing only under boot=live: bound before
        # any package step, private to the chroot, gone after the last one.
        self.order(['mount --make-private "$T/proc"', 'mount --bind "$W/live-cmdline" "$T/proc/cmdline"',
                    '! cmp -s "$W/live-cmdline" /proc/cmdline', 'in_sh "dpkg -i /debs/*"', 'in_sh "apt-get remove --purge --yes --force-yes $remove"',
                    'real_update_initramfs "$T" "$SQ" ||', 'in_sh "/usr/sbin/update-initramfs -t -u -k all"', 'cmp -s "$LIVE_INITRD"',
                    "has no line for $LUKS_NAME: it couldn't unlock the root", 'umount "$T/proc/cmdline"'])

    def test_no_repair_the_installer_does_not_make(self):
        # One update-initramfs, the installer's; its diversion only looked at.
        self.assertEqual(len(re.findall(r'in_(?:sh|root) "?[^"\n]*update-initramfs -', TEXT)), 1)
        self.assertNotRegex(TEXT, r"dpkg-divert (?!--list)")

    def test_way_down(self):
        end = TEXT[TEXT.index('step "unmounting"'):]
        idx = [end.index(m) for m in ("\nswap_off || die ", "\nteardown\n", "\nvg_down ", '\ncryptsetup close "$LUKS_NAME"\n', "\nhost_swaps_back\n")]
        self.assertEqual(idx, sorted(idx))
        # The same on a failure: the swap off while the chroot's /dev is there.
        down = function("cleanup")
        idx = [down.index(m) for m in ("swap_off;", "    teardown\n", "vg_down;", 'cryptsetup close "$LUKS_NAME"', "    host_swaps_back\n")]
        self.assertEqual(idx, sorted(idx))
        self.assertLess(TEXT.index('\nhost_swaps_off "$PROC_SWAPS"'), TEXT.index('lsh "swapon $LVSWAP"'))


class WayDown(unittest.TestCase):
    """swap_off and vg_down with fake tools; the volumes are files."""

    # Never the volume's: another dm swap, names that only look like dm-2's,
    # and a swap file of that name.
    OTHERS = ("/dev/zram0 partition 1 0 100\n/dev/dm-5 partition 1 0 -3\n/dm-21 partition 1 0 -4\n"
              "/dev/xdm-2 partition 1 0 -5\n/srv/dm-2 file 1 0 -6\n")

    def run_down(self, body, lvm_works=True, shown="/dm-2", swapoff="works", others=OTHERS):
        """shown: the volume's (dm-2's) path in /proc/swaps, None if it's off;
        swapoff: works, fails, or lies (exits 0 and leaves it on)."""
        with tempfile.TemporaryDirectory() as d:
            for n, k in (("root", "dm-1"), ("swap", "dm-2")):
                Path(d, k).write_text("")
                Path(d, f"lvmlmde-{n}").symlink_to(k)
            on = f"{shown} partition 1 0 -2\n" if shown else ""
            Path(d, "swaps").write_text("Filename Type Size Used Priority\n" + others + on)
            Path(d, "swaps-after").write_text("Filename Type Size Used Priority\n" + others)
            act = {"works": f"cp {d}/swaps-after {d}/swaps", "fails": "return 255", "lies": ":"}[swapoff]
            stubs = f"""
VG=lvmlmde LVROOT={d}/lvmlmde-root LVSWAP={d}/lvmlmde-swap PROC_SWAPS={d}/swaps
udevadm() {{ :; }}
swapoff() {{ echo "swapoff ${{1##*/}}"; {act}; }}
vgchange() {{ echo "vgchange $*" >&2; {'rm -f "$LVROOT" "$LVSWAP"' if lvm_works else 'return 5'}; }}
dmsetup() {{ echo "dmsetup $*"; rm -f "{d}/$2"; }}
"""
            r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + stubs + function("swap_shown") + function("swap_off") + function("vg_down") + body],
                               capture_output=True, text=True, timeout=30)
            return r.returncode, r.stdout, sorted(p.name for p in Path(d).glob("lvmlmde-*"))

    def test_swap_off_only_if_on(self):
        self.assertEqual(self.run_down("swap_off")[:2], (0, "swapoff lvmlmde-swap\n"))
        self.assertEqual(self.run_down("swap_off", shown=None)[:2], (0, ""), "others' swaps are left alone")

    def test_swap_known_by_any_path(self):
        # /dm-2 is rehearsal run 1's: the live root's /dev mount was gone.
        for shown in ("/dm-2", "/dev/dm-2", "/run/bko-lmde/live/dev/dm-2", "/dev/mapper/lvmlmde-swap"):
            with self.subTest(shown=shown):
                self.assertEqual(self.run_down("swap_shown; swap_off; ! swap_shown", shown=shown)[:2],
                                 (0, f"{shown}\nswapoff lvmlmde-swap\n"))

    def test_swap_still_on_is_a_failure(self):
        for swapoff in ("fails", "lies"):
            with self.subTest(swapoff=swapoff):
                self.assertEqual(self.run_down("swap_off || exit 7", swapoff=swapoff)[0], 7)

    def test_vg_down(self):
        self.assertEqual(self.run_down("vg_down"), (0, "", []))

    def test_vg_down_by_dmsetup_if_lvm_does_not(self):
        self.assertEqual(self.run_down("vg_down", lvm_works=False), (0, "dmsetup remove lvmlmde-swap\ndmsetup remove lvmlmde-root\n", []))


ZRAM = "".join(function(f) for f in ("zram_set_up", "zram_in_use", "zram_reset", "zram_unset"))
START = "START_LIMIT=15\n" + "".join(function(f) for f in ("unit_start", "swap_unit_start", "host_swaps_back"))
# timeout(1) can't run a stand-in that is a shell function (and would run the real systemctl).
TIMEOUT = 'timeout() { echo "timeout $1" >>"$TLOG"; shift; "$@"; }\n'


class ZramReset(unittest.TestCase):
    """host_swaps_off, then host_swaps_back, on a fake /sys/block and
    /proc/swaps.  The stand-ins do what the kernel and systemd do: a reset is
    refused while something has zram0 open (BUSY more times) or it is a swap,
    and the setup service (swap unit's start) is refused on a zram that is set
    up already."""

    STUBS = r"""
set_up() { [[ $(cat "$D/sys/zram0/disksize") != 0 ]]; }
is_swap() { grep -q '^/dev/zram0 ' "$D/swaps"; }
reset() {       # the kernel's
    local n; n=$(cat "$D/busy")
    ! is_swap || { echo "RESET IN USE" >>"$D/log"; return 1; }
    if (( n > 0 )); then echo $(( n - 1 )) >"$D/busy"; return 1; fi
    echo 0 >"$D/sys/zram0/disksize"
}
swaps() { echo "Filename Type Size Used Priority" >"$D/swaps"; [[ -z ${1:-} ]] || echo "$1 partition 1 0 100" >>"$D/swaps"; }
systemctl() {
    echo "systemctl $*" >>"$D/log"
    case "$1 ${*: -1}" in
    "stop dev-zram0.swap") swaps; echo stopping >"$D/service" ;;
    "stop systemd-zram-setup@zram0.service") [[ $(cat "$D/service") != stopping ]] || { echo stopped >"$D/service"; reset || true; } ;;
    "start dev-zram0.swap") ! is_swap || return 0
        ! set_up || { echo "A dependency job for dev-zram0.swap failed." >&2; return 1; }
        echo 4096 >"$D/sys/zram0/disksize"; swaps /dev/zram0 ;;
    show*) [[ $* != *ActiveState* ]] || { is_swap && echo active || echo inactive; } ;;
    esac
}
systemd-escape() { echo dev-zram0.swap; }
zramctl() { echo "zramctl $*" >>"$D/log"; rm -r "$D/sys/zram0"; }      # the stick's: the device is gone too
findmnt() { [[ -e $D/mounted ]]; }
find() { echo "/proc/$$/fd/3"; }
[[ -e /proc/$$/comm ]] || cat() { if [[ ${1:-} == "/proc/$$/comm" ]]; then echo bash; else command cat "$@"; fi; }     # (macOS has no /proc)
udevadm() { :; }
journalctl() { echo "kernel: zram: Can't change algorithm for initialized device"; }
sleep() { :; }
swapoff() { swaps; }
swapon() { echo "swapon $*" >>"$D/log"; swaps "${*: -1}"; }
"""
    # In place of the write to the kernel's file (test_reset_is_the_kernels_file).
    RESET = 'zram_reset() { echo "reset $1" >>"$D/log"; reset || { echo "write error: Device or resource busy" >&2; return 1; }; }\n'

    def go(self, body, busy=0, unit=True, mounted=False):
        """BODY's status, output, the log of calls, and zram0's size and
        /proc/swaps after it."""
        with tempfile.TemporaryDirectory() as d:
            t = Path(d)
            (t / "sys/zram0").mkdir(parents=True)
            for f, x in (("sys/zram0/disksize", "4096"), ("busy", busy), ("service", "running"), ("log", None),
                         ("swaps", "Filename Type Size Used Priority\n/dev/zram0 partition 1 0 100")):
                (t / f).write_text("" if x is None else f"{x}\n")
            if mounted:
                (t / "mounted").touch()
            no_unit = "" if unit else "swap_unit() { return 1; }\n"
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nD={d} SYS_BLOCK={d}/sys PROC_SWAPS={d}/swaps HOST_SWAPS=() TLOG={d}/timeouts\n" + self.STUBS + TIMEOUT + ZRAM + self.RESET
                                + "".join(function(f) for f in ("die", "swap_unit", "host_swaps_off")) + START
                                + no_unit + body], capture_output=True, text=True, timeout=30)
            return (r.returncode, r.stdout + r.stderr, (t / "log").read_text().splitlines(),
                    (t / "sys/zram0/disksize").read_text().strip(), "/dev/zram0 " in (t / "swaps").read_text())

    OFF = 'cp "$D/swaps" "$D/before"; host_swaps_off "$D/before"\n'

    def test_not_needed(self):
        rc, out, log, size, on = self.go(self.OFF)
        self.assertEqual((rc, size, on), (0, "0", False), out)
        self.assertNotIn("zram-reset", out)
        self.assertNotIn("reset zram0", log)
        # The setup service's stop is waited for before the size is read.
        self.assertEqual([x for x in log if x.startswith("systemctl stop")], ["systemctl stop dev-zram0.swap", "systemctl stop systemd-zram-setup@zram0.service"])
        rc, out, log, size, on = self.go(self.OFF + "host_swaps_back\n")
        self.assertEqual((rc, size, on), (0, "4096", True), out)
        self.assertNotIn("zram-reset", out)

    def test_needed_as_it_goes_off(self):
        # The service's own reset is refused, and the first of ours.
        rc, out, log, size, on = self.go(self.OFF, busy=2)
        self.assertEqual((rc, size, on), (0, "0", False), out)
        self.assertIn("zram-reset: /dev/zram0 is still set up (disksize 4096) though its setup service has stopped\n", out)
        self.assertRegex(out, r"(?m)^  has it open: \d+ bash$")
        self.assertIn("  journal: kernel: zram: Can't change algorithm", out)
        self.assertIn("zram-reset: /dev/zram0 reset on try 2\n", out)
        self.assertEqual(log.count("reset zram0"), 2)

    def test_needed_as_it_comes_back(self):
        # Busy for all of host_swaps_off's tries (6 refusals): the way back resets it.
        rc, out, log, size, on = self.go(self.OFF + 'echo == back; host_swaps_back\n', busy=6)
        self.assertEqual((rc, size, on), (0, "4096", True), out)
        self.assertIn("couldn't reset /dev/zram0: write error: Device or resource busy", out)
        self.assertIn("zram-reset: /dev/zram0 reset on try 1\n", out)
        self.assertNotIn("isn't on again", out)
        self.assertEqual(log.count("systemctl start dev-zram0.swap"), 1)

    def test_reset_fails(self):
        rc, out, log, size, on = self.go(self.OFF + "host_swaps_back\n", busy=999)
        self.assertEqual((rc, size, on), (0, "4096", False), out)      # the install stays one
        self.assertEqual(log.count("systemctl start dev-zram0.swap"), 4)
        self.assertIn("the rescue's swap /dev/zram0 isn't on again", out)

    def test_reset_is_the_kernels_file(self):
        # zramctl --reset removes the device on the stick: guest build 2.
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "zram0").mkdir()
            subprocess.run([BASH, "-c", f"set -eu\nSYS_BLOCK={d}\n" + function("zram_reset") + "zram_reset zram0"], check=True, timeout=10)
            self.assertEqual((Path(d) / "zram0/reset").read_text(), "1\n")
        code = [x for x in SCRIPT.read_text().splitlines() if not x.lstrip().startswith("#")]
        self.assertNotIn("zramctl", "\n".join(code))

    def test_gone_is_not_waited_for(self):
        rc, out, log, *_ = self.go(self.OFF + 'zramctl --reset /dev/zram0\nhost_swaps_back\n'
                                   + 'mkdir "$D/sys/zram0"; echo 0 >"$D/sys/zram0/disksize"\n')
        self.assertEqual(rc, 0, out)
        self.assertIn("/dev/zram0 is gone: dev-zram0.swap can't start", out)
        self.assertNotIn("systemctl start dev-zram0.swap", log)

    def test_never_in_use(self):
        # On again meanwhile (something started its unit), or mounted: no reset, no stop.
        for body, mounted in (("HOST_SWAPS=('/dev/zram0 100 dev-zram0.swap')\nzram_unset /dev/zram0\n", False),
                              ("swaps; HOST_SWAPS=('/dev/zram0 100 dev-zram0.swap')\nzram_unset /dev/zram0\n", True)):
            rc, out, log, size, on = self.go(body, mounted=mounted)
            self.assertEqual((rc, out, log, size), (0, "", [], "4096"))

    def test_in_use_between_two_tries(self):
        body = "swaps; HOST_SWAPS=('/dev/zram0 100 dev-zram0.swap')\nudevadm() { swaps /dev/zram0; }\nzram_unset /dev/zram0\n"
        rc, out, log, size, on = self.go(body)
        self.assertEqual((rc, size, on), (0, "4096", True), out)
        self.assertIn("in use again: left alone", out)
        self.assertNotIn("reset zram0", log)

    def test_only_one_we_turned_off(self):
        for swaps, dev in (("", "/dev/zram0"), ("'/dev/zram1 100 dev-zram1.swap'", "/dev/zram0"), ("'/dev/sda2 -2 dev-sda2.swap'", "/dev/sda2")):
            rc, out, log, size, on = self.go(f"swaps; HOST_SWAPS=({swaps})\nzram_unset {dev}\n")
            self.assertEqual((rc, out, log, size), (0, "", [], "4096"), swaps)

    def test_a_bare_swap_keeps_its_header(self):
        # No unit: swapon, not a setup service, brings it back, from the header a reset would lose.
        rc, out, log, size, on = self.go(self.OFF + "host_swaps_back\n", unit=False)
        self.assertEqual((rc, size, on), (0, "4096", True), out)
        self.assertEqual([x for x in log if not x.startswith("systemctl show")], ["swapon -p 100 /dev/zram0"])


class SwapBack(unittest.TestCase):
    """swap_unit_start and host_swaps_back with a fake systemctl."""

    def test_a_start_that_hangs_is_called_off(self):
        # The real timeout(1), and a systemctl on PATH that hangs in "start".
        with tempfile.TemporaryDirectory() as d:
            fake = Path(d) / "systemctl"
            fake.write_text(f'#!{BASH}\necho "$*" >>{d}/log\n[[ $1 != start ]] || exec sleep 20\n')
            fake.chmod(0o755)
            r = subprocess.run([BASH, "-c", f"set -eu\nPATH={d}:$PATH START_LIMIT=1\n" + function("unit_start") + "unit_start x.swap"],
                               capture_output=True, text=True, timeout=15)
            self.assertEqual((r.returncode, r.stderr), (124, "x.swap didn't start in 1 s: called off\n"))
            self.assertEqual((Path(d) / "log").read_text(), "start x.swap\nstop x.swap\n")

    def run_back(self, fails):
        with tempfile.TemporaryDirectory() as d:
            swaps = Path(d) / "swaps"
            swaps.write_text("Filename Type Size Used Priority\n/dev/zram0 partition 1 0 100\n")
            stubs = f"""
LOG={d}/log; TLOG={d}/timeouts; N={d}/n; echo 0 >"$N"
systemctl() {{
    echo "systemctl $*" >>"$LOG"
    case $1 in
    start) n=$(( $(cat "$N") + 1 )); echo $n >"$N"; (( n > {fails} )) && return 0
           echo "A dependency job for $2 failed." >&2; return 1 ;;
    show) printf '%s\n' "systemd-zram-setup@zram0.service system.slice" "dev-zram0.device"; return 0 ;;
    status) echo "x $5 - failed"; return 3 ;;
    *) return 0 ;;
    esac
}}
udevadm() {{ echo "udevadm $*" >>"$LOG"; }}
journalctl() {{ printf '%s\n' "systemd[1]: zram setup failed" "kernel: unrelated"; }}
sleep() {{ :; }}
"""
            # (zram0 is in PROC_SWAPS all along: zram_unset leaves it alone.)
            r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + stubs + TIMEOUT + ZRAM + START
                                + f"SYS_BLOCK={d}\nmkdir {d}/zram0\nPROC_SWAPS={swaps}\nHOST_SWAPS=('/dev/zram0 100 dev-zram0.swap')\nhost_swaps_back\n"
                                + "cat \"$LOG\""], capture_output=True, text=True)
            return r

    def test_first_try(self):
        r = self.run_back(0)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stderr, "")
        self.assertEqual(r.stdout, "systemctl start dev-zram0.swap\n")

    def test_retries_after_settle_and_reset_failed(self):
        r = self.run_back(2)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("couldn't start dev-zram0.swap; what systemd says:", r.stderr)
        self.assertIn("    x dev-zram0.swap - failed", r.stderr)
        self.assertIn("    systemd[1]: zram setup failed", r.stderr)
        self.assertNotIn("unrelated", r.stderr)
        self.assertIn("started dev-zram0.swap on try 3", r.stderr)
        self.assertNotIn("couldn't start dev-zram0.swap (/dev/zram0) again", r.stderr)
        self.assertIn("systemctl status --no-pager --full --lines=4 dev-zram0.swap systemd-zram-setup@zram0.service\n", r.stdout)
        self.assertIn("systemctl reset-failed dev-zram0.swap systemd-zram-setup@zram0.service\n", r.stdout)
        self.assertIn("udevadm settle --timeout=10\n", r.stdout)
        self.assertEqual(r.stdout.count("systemctl start "), 3)

    def test_gives_up_warning_only(self):
        r = self.run_back(99)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.count("systemctl start "), 4)
        self.assertIn("couldn't start dev-zram0.swap (/dev/zram0) again", r.stderr)


class Rehearsal(unittest.TestCase):
    def test_stages_what_backshot1_stage_does(self):
        want = re.search(r'^BS1_SCRIPTS="([^"]+)"$', LINUXLITE_QEMU.read_text(), re.M).group(1)
        self.assertIn(f'BS1_SCRIPTS="{want}"\n', QTEXT)

    def test_any_swap_but_the_stick_s_zram_is_seen(self):
        head = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n"
        zram = "/dev/zram0                              partition\t4014076\t\t0\t\t100\n"
        body = function("foreign_swaps", QTEXT) + function("no_foreign_swap", QTEXT)
        for want, text in ((0, head + zram), (0, head), (1, ""), (1, head + zram + "/dm-2 partition 1 0 -2\n"),
                           (1, head + "/dev/dm-2 partition 1 0 -2\n"), (1, head + zram + "/run/bko-lmde/live/dev/dm-2 partition 1 0 -2\n"),
                           (1, head + "/target/zram0 file 1 0 -2\n")):
            with self.subTest(text=text):
                r = subprocess.run([BASH, "-c", 'on() { printf "%s" "$TEXT"; }\n' + body + "no_foreign_swap"],
                                   env={**os.environ, "TEXT": text}, capture_output=True, text=True)
                self.assertEqual(r.returncode, want, r.stdout + r.stderr)
        self.assertRegex(QTEXT, r'(?m)^check "the installed system\'s swap is off[^"]*" no_foreign_swap$')

    def test_family_d_record_and_crypttab(self):
        r = subprocess.run([BASH, "-c", "MAP=lvmlmde BIG=mybig512\n" + function("want_record", QTEXT) + function("want_crypttab", QTEXT)
                            + f"want_record {UUID}; want_crypttab {UUID}"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"family=D generator=initramfs-tools volumes=lvmlmde:{UUID}:D label=mybig512 "
                                   f"path=/backshot1/keys/disk-passphrase fstype=xfs\n"
                                   f"lvmlmde\tUUID={UUID}\tnone\tluks,discard,tries=3,keyscript=/usr/local/lib/backshot1/unlock-key\n")

    def test_fstab_it_wants_is_the_one_written(self):
        want = re.search(r'printf "(#### Static.*?)" "\$\(u /dev/mapper/lvmlmde-root\)"', QTEXT).group(1)
        r = subprocess.run([BASH, "-c", f'printf "{want}\\n" R S nvme0n1p B nvme0n1p E; printf -- "--\\n"; {VARS}' + function("fstab_text")
                            + "fstab_text R S /dev/nvme0n1p2 B /dev/nvme0n1p1 E"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = r.stdout.split("--\n")
        self.assertEqual(got[0], got[1])
        self.assertIn('"$TP" "$(u "/dev/${TP}2")" "$TP" "$(u "/dev/${TP}1")")"\'', QTEXT)

    def test_runs_the_bootstrap_and_wants_its_line(self):
        self.assertIn("bash $P/lmde-bootstrap.sh $SERIAL $P/$(basename \"$ISO\") $KD $HOST", QTEXT)
        self.assertIn("grep -qx BKO-LMDE-INSTALL-OK", QTEXT)
        self.assertIn("SERIAL=BKOLMDETEST HOST=lmdetest\n", QTEXT)

    def test_port_is_no_other_rehearsal_s(self):
        self.assertIn("PORT=${4:-3059}\n", QTEXT)
        others = [f.name for f in (TESTVM / "realworld").glob("*-qemu.*") if f != QEMU and re.search(r"\b3059\b", f.read_text())]
        self.assertEqual(others, [])


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Guest(unittest.TestCase):
    """The lmde7 test guest: the rehearsal's LMDE_GUEST mode (a virtio disk of
    the rehearsal's size, vm-run --no-secure-boot's firmware, the first boot of
    the disk alone, a setup script in bs1-adopt's place), and make-lmde.sh
    around it: the setup script, the check boot's checks, a whole build with
    stand-ins for the rehearsal and the VM.  lmde-bootstrap.sh has no guest
    case."""

    NAME = "lmde7"
    HEAD = re.compile(r"^SERIAL=BKOLMDETEST.*?^fi\n", re.M | re.S)
    KARGS = "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
    PASSPHRASE = "abcdefghij0123456789wxyz"
    CMDLINE = (f"BOOT_IMAGE=/vmlinuz-6.12.48+deb13-amd64 root=/dev/mapper/lvmlmde-root ro cryptdevice=UUID={UUID}:lvmlmde "
               "root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap quiet splash")

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="lmde-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.make = MAKE.read_text()

    def bash(self, script, stdin=None, **env):
        r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=60, input=stdin,
                           env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C", "HOME": str(self.t), **env})
        return r.returncode, r.stdout, r.stderr

    def vm(self, args, guest=""):
        """What the rehearsal's head sets, and vm ARGS' QEMU command line."""
        log = self.t / "qemu-argv"
        exe(self.bin / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{log}\n")
        (self.t / "setup.sh").write_text("true\n")
        env = {"LMDE_GUEST": guest, "LMDE_GUEST_SETUP": str(self.t / "setup.sh")} if guest else {}
        rc, out, err = self.bash(f"python3() {{ :; }}\nW={self.t} OVMF=/o PORT=3059 INTERNAL=/i.qcow2 BIG=mybig512\n{self.HEAD.search(QTEXT).group(0)}"
                                 + function("vm", QTEXT) + f'vm {args}\nwait\necho "$HOST $TDEV $TP $SIZE"\n', **env)
        self.assertEqual(rc, 0, err)
        return out.strip(), log.read_text().splitlines()

    def test_the_rehearsal_is_unchanged(self):
        names, argv = self.vm("lmde drive")
        self.assertEqual(names, "lmdetest nvme0n1 nvme0n1p 40G")
        for want in ("nvme,drive=internal,serial=BKOLMDETEST", "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512", "q35,smm=on",
                     "driver=cfi.pflash01,property=secure,value=on", "if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd"):
            self.assertIn(want, argv)
        self.assertEqual(re.findall(r"^GUEST=.*", QTEXT, re.M), ["GUEST=${LMDE_GUEST:-}           # a guest's install (above)"])

    def test_the_guests_hardware(self):
        names, argv = self.vm("rescue rescue", self.NAME)
        self.assertEqual(names, "lmde7 vda vda 40G")
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", argv)
        # The first boot: the disk alone.
        names, argv = self.vm("lmde", self.NAME)
        self.assertEqual([a for a in argv if re.match(r"(virtio-blk-pci|nvme|usb-storage),", a)], ["virtio-blk-pci,drive=internal,serial=BKOLMDETEST"])
        self.assertEqual([a for a in argv if a.startswith("q35")], ["q35"])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", argv)
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", argv)
        self.assertFalse([a for a in argv if "secboot" in a or "property=secure" in a or "bootindex" in a], argv)
        # One store from the rescue boot on: grub-install's entry is in it.
        self.assertEqual(QTEXT.count('cp "$OVMF/OVMF_VARS_4M.fd"'), 1)

    def test_no_partition_is_named_by_hand(self):
        code = "\n".join(x for x in QTEXT.splitlines() if not x.lstrip().startswith("#"))
        self.assertEqual(re.findall(r"nvme0n1\w*|\bvda\w*", code), ["nvme0n1", "nvme0n1p", "vda", "vda"])
        # Each command that names one in single quotes is given TP.
        for quoted in re.findall(r"on root ('[^']*\$\{?TP\b[^']*')", code):
            self.fail(quoted)

    def test_needs_its_setup_script(self):
        (self.t / "empty").write_text("")
        for setup in ("", f"LMDE_GUEST_SETUP={self.t}/none", f"LMDE_GUEST_SETUP={self.t}/empty"):
            rc, out, err = self.bash(f"LMDE_GUEST={self.NAME}\n{setup}\n{self.HEAD.search(QTEXT).group(0)}echo went on")
            self.assertEqual((rc, out), (2, ""), setup)
            self.assertIn("LMDE_GUEST needs LMDE_GUEST_SETUP", err)

    def test_stops_before_adopt_and_the_later_boots(self):
        setup = QTEXT.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$LMDE_GUEST_SETUP\"")
        stop = QTEXT.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(QTEXT.index("        vm lmde\n"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, QTEXT.index("vm lmde-drive drive"))
        self.assertLess(stop, QTEXT.index("vm lmde-nodrive\n"))
        self.assertIn("        else\n            echo \"== lmde: BackShot1's bs1-adopt, twice\"\n            adopt lmde\n", QTEXT[setup:stop])
        self.assertEqual(len(re.findall(r"^\s*adopt lmde$", QTEXT, re.M)), 1)
        self.assertIn('check "the guest powered off by itself" test "$OFF" = yes', QTEXT[setup:stop])
        for word in ("GUEST", "ttyS0", "plymouth.enable"):
            self.assertNotIn(word, TEXT)

    def constants(self):
        return "".join(re.search(rf"^{n}=.*\n", self.make, re.M).group(0) for n in ("USERNAME", "KARGS"))

    def heredoc_function(self, name):
        """A function of make-lmde.sh whose heredoc has functions of its own."""
        return re.search(rf"^{name}\(\) {{\n.*?^SH\n}}\n", self.make, re.M | re.S).group(0)

    def test_setup_script(self):
        rc, s, err = self.bash(self.constants() + self.heredoc_function("setup_script") + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(rc, 0, err)
        self.assertTrue(s.startswith("HASH=") and "set -euo pipefail\n" in s)
        # As little as that: the desktop, Plymouth, the initramfs and the installer's GRUB files stay.
        for word in ("update-initramfs", "apt", "systemctl", "lightdm", "grub-install", "sed -i"):
            self.assertNotIn(word, s)
        d, cfg, grub = self.t / "grub.d", self.t / "grub.cfg", self.t / "grub"
        d.mkdir()
        grub.write_text('GRUB_DEFAULT=0\nGRUB_CMDLINE_LINUX_DEFAULT="quiet"\nGRUB_CMDLINE_LINUX=""\n')
        mint = '#! /bin/sh\nset -e\n\nGRUB_DISTRIBUTOR="Debian"\nGRUB_CMDLINE_LINUX_DEFAULT="quiet splash"\n'
        (d / "50_lmde.cfg").write_text(mint)
        (d / "61_live-installer.cfg").write_text(f'#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX="cryptdevice=UUID={UUID}:lvmlmde"\n')
        installed = {f.name: f.read_text() for f in d.iterdir()}
        password = self.t / "tester-password"
        password.write_text("x\n")
        for f in ("id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        exe(self.bin / "chpasswd", f"#!/bin/sh\necho \"$*\" >{self.t}/chpasswd.args\ncat >{self.t}/chpasswd.in\n")
        # Debian's title, as update-grub writes it, and another system's entry if there is one.
        exe(self.bin / "update-grub", f"#!/bin/bash\n. {grub}; for x in {d}/*.cfg; do . $x; done\n"
                                      f"{{ echo \"menuentry 'Debian GNU/Linux' {{\"; echo \"  linux /vmlinuz ro $GRUB_CMDLINE_LINUX $GRUB_CMDLINE_LINUX_DEFAULT\"; cat {self.t}/more; }} >{cfg}\n")
        exe(self.t / "adjust", f"#!/bin/sh\nsed \"s|Debian GNU/Linux|LMDE 7 Gigi|\" {cfg} >{cfg}.new && mv {cfg}.new {cfg}\n")
        (self.t / "more").write_text("")
        body = s
        for old, new in (("/etc/default/grub.d", d), ("/etc/default/grub;", f"{grub};"), ("/etc/default/grub $d", f"{grub} $d"), ("/boot/grub/grub.cfg", cfg),
                         ("/root/tester-password", password), ("/usr/share/debian-system-adjustments/systemd/adjust-grub-title", self.t / "adjust")):
            self.assertIn(old, body)
            body = body.replace(old, str(new))
        farm = d / "99-bko-test-guest.cfg"
        for _ in range(2):      # a second run changes nothing
            rc, out, err = self.bash(body)
            self.assertEqual(rc, 0, out + err)
            self.assertNotIn("$6$salt", out + err)
            self.assertEqual(farm.read_text().splitlines()[1:], [f'GRUB_CMDLINE_LINUX_DEFAULT="quiet splash {self.KARGS}"'])
        self.assertEqual({f.name: f.read_text() for f in d.iterdir() if f != farm}, installed)
        self.assertIn(f"lvmlmde quiet splash {self.KARGS}\n", cfg.read_text())
        self.assertFalse(password.exists())
        self.assertEqual((self.t / "chpasswd.in").read_text(), "root:$6$salt$h4sh/x.y\ntester:$6$salt$h4sh/x.y\n")
        self.assertEqual((self.t / "chpasswd.args").read_text(), "-e\n")
        # What the installer didn't leave is refused.
        (self.t / "more").write_text("menuentry 'Windows (on /dev/vdb1)' {\n")
        rc, out, err = self.bash(body)
        self.assertEqual((rc, "names another system" in out), (1, True), out)
        (self.t / "more").write_text("")
        (d / "50_lmde.cfg").write_text(mint.replace("quiet splash", "quiet"))
        rc, out, err = self.bash(body)
        self.assertEqual((rc, "not the installer's" in out), (1, True), out)
        (d / "50_lmde.cfg").write_text(mint)
        exe(self.t / "adjust", "#!/bin/sh\n")
        rc, out, err = self.bash(body)
        self.assertEqual((rc, "hasn't the title" in out), (1, True), out)

    def test_console_boot_types_at_cryptroots_prompt(self):
        """The prompt is cryptsetup-initramfs's own; console-boot.py's PROMPT
        takes it as it is, and the builder counts it."""
        cb = (TESTVM / "console-boot.py").read_text()
        prompt = re.compile(eval(re.search(r'^PROMPT = re\.compile\((rb".*")\)$', cb, re.M).group(1)))
        self.assertTrue(prompt.search(b"Begin: Running /scripts/local-top ... \nPlease unlock disk lvmlmde: "))
        self.assertIn("grep -aoE 'Please unlock disk lvmlmde' check-boot-serial.log", self.make)
        kargs = re.search(r'^KARGS="(.*)"$', self.make, re.M).group(1)
        self.assertEqual(kargs, self.KARGS)
        self.assertEqual([k for k in kargs.split() if k.startswith("console=")][-1], "console=ttyS0,115200n8")

    def check_boot(self, **change):
        """The check boot's script, run here on a fake guest with CHANGE: its
        exit status and its lines."""
        g = {"cmdline": f"{self.CMDLINE} {self.KARGS}\n", "crypttab": f"# <target name>\nlvmlmde   UUID={UUID}   none   luks,discard,tries=3\n",
             "os-release": 'ID=linuxmint\nID_LIKE=debian\nVERSION_ID="7"\n', "hostname": self.NAME, "state": "running", "failed": "", "version": 2,
             "root_on": "/dev/mapper/lvmlmde-root ext4", "boot": "/dev/vda2 ext4", "pv": "/dev/mapper/lvmlmde lvmlmde", "lv": "root\\n  swap",
             "swap": "/dev/dm-2", "ps": ["systemd", "lightdm"], "lightdm": 0, "current": "0002", "root": "$6$a$b", "tester": "$6$a$b",
             "ssh": 0, "password": False, "adopted": False}
        g.update(change)
        t = self.t / "guest"
        shutil.rmtree(t, True)
        t.mkdir()
        for f in ("cmdline", "crypttab", "os-release"):
            (t / f).write_text(g[f])
        (t / "fstab").write_text("")
        for f, on in (("tester-password", g["password"]), ("backshot1", g["adopted"])):
            if on:
                (t / f).write_text("x\n")
        efi = ("BootCurrent: %s\\nBootOrder: 0002,0000\\nBoot0000* UiApp\\tFvVol(x)\\n"
               "Boot0002* debian\\tHD(1,GPT,5,0x1000,0x8f000)/\\\\EFI\\\\debian\\\\shimx64.efi\\n" % g["current"])
        for name, text in {
                "hostname": f"echo {g['hostname']}", "efibootmgr": f"printf '{efi}'", "uname": "echo 6.12.48+deb13-amd64",
                "systemctl": f"case \"$1 $2 $3\" in\n'is-system-running --wait ') echo {g['state']} ;;\n'--failed '*) echo '{g['failed']}' ;;\n"
                             f"'is-active -q lightdm.service') exit {g['lightdm']} ;;\n'is-enabled -q ssh.service') exit {g['ssh']} ;;\n*) exit 9 ;;\nesac",
                "ps": "printf '%s\\n' " + " ".join(g["ps"]), "swapon": f"[ $# = 1 ] || echo {g['swap']}",
                "readlink": 'case $2 in /dev/mapper/lvmlmde-swap) echo /dev/dm-2 ;; *) echo "$2" ;; esac',
                "lsblk": ":", "find": ":", "df": ":", "vgs": ":", "pvs": f"[ $# = 0 ] || echo '  {g['pv']}'", "lvs": f"[ \"$1\" = --units ] || printf '  {g['lv']}\\n'",
                "findmnt": f"case \"$2 $3\" in\n'SOURCE,FSTYPE /') echo '{g['root_on']}' ;;\n'SOURCE,FSTYPE /boot') echo '{g['boot']}' ;;\n"
                           "'SOURCE,FSTYPE /boot/efi') echo /dev/vda1 vfat ;;\nesac",
                "cryptsetup": f"case \"$1 $2\" in\n'luksUUID /dev/vda3') echo {UUID} ;;\n"
                              f"'luksDump /dev/vda3') printf 'LUKS header information\\nVersion:       \\t{g['version']}\\n' ;;\nesac",
                "getent": f"case \"$3$2\" in\nroot) echo 'root:{g['root']}:20000::::::' ;;\ntester) echo 'tester:{g['tester']}:20000::::::' ;;\nesac"}.items():
            exe(self.bin / name, f"#!/bin/sh\n{text}\n")
        rc, s, err = self.bash(f"name={self.NAME}\n{self.constants()}{self.heredoc_function('check_script')}check_script")
        self.assertEqual(rc, 0, err)
        for old, new in (("/proc/cmdline", "cmdline"), ("/etc/crypttab", "crypttab"), ("/etc/fstab", "fstab"), ("/etc/os-release", "os-release"),
                         ("/root/tester-password", "tester-password"), ("/etc/backshot1", "backshot1"), ("/usr/local/lib/backshot1", "none")):
            self.assertIn(old, s)
            s = re.sub(rf"(?<!\w){re.escape(old)}", str(t / new), s)
        r = subprocess.run([BASH, "-s"], input=s, capture_output=True, text=True, timeout=60,
                           env={"PATH": f"{self.bin}:/usr/bin:/bin", "LC_ALL": "C"})
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout.splitlines()

    def test_check_boot(self):
        rc, lines = self.check_boot()
        self.assertEqual((rc, [x for x in lines if x.startswith("FAIL")]), (0, []))
        self.assertEqual(len([x for x in lines if x.startswith("ok    ")]), 12)
        self.assertIn("ok    the firmware booted \\EFI\\debian\\shimx64.efi", lines)

    def test_check_boot_fails_one_by_one(self):
        for change, what in (
                ({"state": "degraded"}, "the boot finished"), ({"failed": "x.service loaded failed failed x"}, "the boot finished"),
                ({"hostname": "lmdetest"}, "hostname"), ({"os-release": 'ID=linuxmint\nID_LIKE="ubuntu debian"\nVERSION_ID="7"\n'}, "os-release"),
                ({"cmdline": f"{self.CMDLINE} {self.KARGS}\n".replace(" plymouth.enable=0", "")}, "the command line"),
                ({"cmdline": f"{self.CMDLINE} {self.KARGS}\n".replace("resume=/dev/mapper/lvmlmde-swap ", "")}, "the command line"),
                ({"root_on": "/dev/vda3 ext4"}, "/ is ext4"), ({"boot": "/dev/vda1 vfat"}, "/ is ext4"),
                ({"version": 1}, "vda3 is LUKS2"), ({"pv": "/dev/vda3 lvmlmde"}, "vda3 is LUKS2"), ({"lv": "root"}, "vda3 is LUKS2"),
                ({"swap": "/dev/zram0"}, "the swap volume"),
                ({"crypttab": f"lvmlmde\tUUID={UUID}\tnone\tluks,discard,tries=3,keyscript=/x\n"}, "crypttab"),
                ({"lightdm": 3}, "LightDM"), ({"ps": ["lightdm", "plymouthd"]}, "LightDM"), ({"current": "0000"}, "the firmware booted"),
                ({"ssh": 1}, "sshd is enabled"), ({"tester": "$6$a$c"}, "sshd is enabled"), ({"root": "!", "tester": "!"}, "sshd is enabled"),
                ({"password": True}, "no /root"), ({"adopted": True}, "no /root")):
            with self.subTest(change=change):
                rc, lines = self.check_boot(**change)
                failed = [x[6:] for x in lines if x.startswith("FAIL")]
                self.assertEqual((rc, len(failed)), (1, 1), failed)
                # (The path of /root/tester-password is the fake one's here.)
                self.assertTrue(failed[0].startswith(what.split("/root")[0]), failed)

    # A stand-in for the rehearsal's guest mode, one for vm-run (the serial
    # console asks as cryptroot does, and SSH answers once the passphrase
    # came), and one for ssh.
    REHEARSAL = r"""#!/bin/bash
set -eu
[ "$LMDE_GUEST" = lmde7 ] && [ -s "$LMDE_GUEST_SETUP" ] && [ $# = 4 ]
mkdir -p "$3/keys"
printf '%s' "$KEY" >"$3/keys/disk-passphrase"; echo k >"$3/keys/id_ed25519"; echo p >"$3/keys/id_ed25519.pub"
echo vars >"$3/vars.fd"
for f in bootstrap console-rescue console-lmde guest-setup; do echo "$f" >"$3/$f.log"; done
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
    ask(b"\nThe passphrase of lvmlmde, please: ", 1)
if mode == "grub":
    ask(b"Enter passphrase for hd0,gpt2 (x): ")
if mode != "silent":
    ask(b"\nPlease unlock disk lvmlmde: ")
if mode == "leak":
    os.write(1, key + b"\n")
if mode != "nologin":
    os.write(1, b"\nlmde7 login: ")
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
"bash -s") cat >"$T/check-script"; echo "ok    all"; [ "$MODE" != check ] || { echo "FAIL  one"; exit 1; } ;;
"sync; systemctl poweroff") : >"$T/off" ;;
*) exit 9 ;;
esac
"""

    def build(self, mode="good"):
        """make-lmde.sh with MODE's stand-ins, in a new WORK_DIR: its exit
        status, its output and that directory."""
        t = self.t / f"build-{mode}"
        tv, fakes, tmp = t / "testvm", t / "bin", t / "tmp"
        for d in (tv / "realworld", fakes, tmp):
            d.mkdir(parents=True)
        shutil.copy(MAKE, tv / "make-lmde.sh")
        # The real one, its waits scaled down (as test_console_boot.py's).
        boot = (TESTVM / "console-boot.py").read_text()
        for name, short in (("GUARD_S", "1"), ("SETTLE_S", "0.2")):
            boot, n = re.subn(rf"(?m)^{name} = \d+", f"{name} = {short}", boot)
            self.assertEqual(n, 1, name)
        exe(tv / "console-boot.py", boot)
        exe(tv / "realworld/lmde-bootstrap-qemu.sh", self.REHEARSAL)
        exe(tv / "vm-run", self.VM_RUN)
        exe(tv / "add-ssh-key.sh", "#!/bin/sh\n")
        exe(fakes / "ssh", self.SSH)
        exe(fakes / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.05\n")
        exe(fakes / "qemu-img", f"#!/bin/sh\necho \"$@\" >>{t}/qemu-img.args\n")
        exe(fakes / "virt-fw-vars", "#!/bin/sh\necho 'Boot0002 : attr=1 title=\"debian\" devpath=Partition(1,x)/FilePath(x)'\n")
        for f in ("qemu-system-x86_64", "mkfs.xfs", "sfdisk", "ssh-keygen"):
            exe(fakes / f, "#!/bin/sh\n")
        if not shutil.which("setsid"):
            exe(fakes / "setsid", '#!/bin/sh\nexec "$@"\n')
        for f in ("lmde-7-cinnamon-64bit.iso", "rescue.img"):
            (t / f).write_text("x")
        r = self.run_make(t, {"TMPDIR": str(tmp), "T": str(t), "MODE": mode, "KEY": self.PASSPHRASE})
        self.assertEqual(list(tmp.iterdir()), [], "the scratch is left")
        self.assertNotIn(self.PASSPHRASE, r.stdout + r.stderr)
        return r.returncode, r.stdout + r.stderr, t / "w"

    def run_make(self, t, env):
        return subprocess.run([BASH, str(t / "testvm/make-lmde.sh"), self.NAME, str(t / "lmde-7-cinnamon-64bit.iso"), str(t / "rescue.img"), str(t / "w")],
                              capture_output=True, text=True, timeout=120,
                              env={**os.environ, "PATH": f"{t}/bin{os.pathsep}{os.environ['PATH']}", "ADD_SSH_KEY": str(t / "testvm/add-ssh-key.sh"), **env})

    @unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
    def test_a_build(self):
        rc, out, w = self.build()
        self.assertEqual(rc, 0, out)
        self.assertIn('snapshot "fresh-install"', out.splitlines()[-1])
        self.assertIn("ok    the initramfs asked for the passphrase on the serial port", out)
        self.assertEqual(sorted(p.name for p in w.iterdir()), [
            "bootstrap.log", "check-boot-serial.log", "check-boot.txt", "console-passphrase", "first-boot-serial.log", "guest-setup.log", "id_ed25519",
            "id_ed25519.pub", "install-serial.log", "install.log", "lmde7.qcow2", "root-password", "uefi-vars.fd", "vm-run-options"])
        # What ht1.sh reads, as it reads it; the secrets are the owner's only.
        self.assertEqual((w / "console-passphrase").read_text(), self.PASSPHRASE)
        for f in ("console-passphrase", "id_ed25519", "root-password"):
            self.assertEqual((w / f).stat().st_mode & 0o777, 0o600, f)
        options = "--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOLMDETEST --memory 4096"
        self.assertEqual((w / "vm-run-options").read_text(), options + "\n")
        self.assertEqual((w.parent / "vm-run.args").read_text(), f"{options} --snapshot lmde7.qcow2")
        self.assertEqual((w.parent / "qemu-img.args").read_text(), "snapshot -c fresh-install lmde7.qcow2\n")
        self.assertIn("checks </dev/null 2>&1; exit $fail\n", (w.parent / "check-script").read_text())
        # A built guest is never overwritten.
        before = {p.name: p.read_bytes() for p in w.iterdir()}
        r = self.run_make(w.parent, {})
        self.assertEqual(r.returncode, 1)
        self.assertIn("already exists; move it away", r.stderr)
        self.assertEqual({p.name: p.read_bytes() for p in w.iterdir()}, before)

    @unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
    def test_builds_that_fail(self):
        for mode, why in (("install", "the install failed (exit 1)"), ("check", "the check boot isn't right"),
                          ("words", "the guest never answered on SSH"), ("silent", "prompt never showed on the serial console"),
                          ("grub", "GRUB asked for a passphrase"), ("nologin", "no login prompt on ttyS0"),
                          ("leak", "the passphrase is in ./check-boot-serial.log")):
            with self.subTest(mode=mode):
                rc, out, w = self.build(mode)
                self.assertEqual(rc, 1, out)
                self.assertIn(why, out)
                self.assertFalse((w.parent / "qemu-img.args").exists(), "a snapshot of a guest that isn't right")
                kept = [p for p in w.iterdir() if p.name.startswith("failed-")]
                self.assertEqual(len(kept), 1)
                # The keys, while the disk has no other copy of them.
                if mode == "install":
                    self.assertEqual((kept[0] / "disk-passphrase").stat().st_mode & 0o777, 0o600)
                    self.assertTrue((kept[0] / "vars.fd").exists())
                else:
                    self.assertEqual([p.name for p in kept[0].iterdir()], ["vm-run.log"])

    def test_refusals(self):
        self.assertTrue(os.access(MAKE, os.X_OK))
        iso = self.t / "lmde-6-cinnamon-64bit.iso"
        iso.write_text("x")
        for args, why in (([self.NAME], "usage:"), (["lmde", "/x", "/y", "/z"], "NAME is lmde7"),
                          ([self.NAME, "/nonexistent.iso", "/y", "/z"], "no such ISO"), ([self.NAME, str(iso), "/y", "/z"], "the ISO should be")):
            r = subprocess.run([BASH, str(MAKE), *args], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-S", "warning", str(MAKE), str(QEMU), str(SCRIPT)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout)


if __name__ == "__main__":
    unittest.main()
