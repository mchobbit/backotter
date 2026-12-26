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
it wants (family D: the installer's options with the keyscript added).  No
root, no disk, no ISO: the script stops at its root check.  Not run: the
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
        for f in (SCRIPT, QEMU):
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


class SwapBack(unittest.TestCase):
    """swap_unit_start and host_swaps_back with a fake systemctl."""

    def run_back(self, fails):
        with tempfile.TemporaryDirectory() as d:
            swaps = Path(d) / "swaps"
            swaps.write_text("Filename Type Size Used Priority\n/dev/zram0 partition 1 0 100\n")
            stubs = f"""
LOG={d}/log; N={d}/n; echo 0 >"$N"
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
            r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + stubs + function("swap_unit_start") + function("host_swaps_back")
                                + f"PROC_SWAPS={swaps}\nHOST_SWAPS=('/dev/zram0 100 dev-zram0.swap')\nhost_swaps_back\n"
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
        r = subprocess.run([BASH, "-c", f'printf "{want}\\n" R S B E; printf -- "--\\n"; {VARS}' + function("fstab_text")
                            + "fstab_text R S /dev/nvme0n1p2 B /dev/nvme0n1p1 E"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = r.stdout.split("--\n")
        self.assertEqual(got[0], got[1])

    def test_runs_the_bootstrap_and_wants_its_line(self):
        self.assertIn("bash $P/lmde-bootstrap.sh $SERIAL $P/$(basename \"$ISO\") $KD $HOST", QTEXT)
        self.assertIn("grep -qx BKO-LMDE-INSTALL-OK", QTEXT)
        self.assertIn("SERIAL=BKOLMDETEST HOST=lmdetest\n", QTEXT)

    def test_port_is_no_other_rehearsal_s(self):
        self.assertIn("PORT=${4:-3059}\n", QTEXT)
        others = [f.name for f in (TESTVM / "realworld").glob("*-qemu.*") if f != QEMU and re.search(r"\b3059\b", f.read_text())]
        self.assertEqual(others, [])


if __name__ == "__main__":
    unittest.main()
