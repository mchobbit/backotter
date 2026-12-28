"""openkylin-bootstrap.sh (testvm/realworld: openKylin 3.0 SP1 on the
Thinkpad, the Lenovo A100, from the rescue stick, by its own installer's
z.sh and scripts in a chroot of the ISO's live root, "Full install" with
"Full disk encryption") and its QEMU rehearsal: the arguments, the pins
(the ISO, its squashfs past ISO 9660's 4 GiB, the live command line), the
squashfs's extent read from ISO 9660 records and its superblock (not from a
mount's view), the EXIT trap's unmounts and loop-device detaches, and
the script's own functions run from its text: autopart-efi.sh's sizes and
the LVs lvcreate makes of them, 10partition-efi's partition table as parted
-m prints it, its crypttab line, 27generate-fstab's mounts, the GUI's edits
of the preseeded config (and the installer's get_value_bytearray reading the
secrets back), the passphrase's shape, the kernel command line's mode words, the SM4
checks (kernel_sm4 on /proc/crypto, sm4_use with cryptsetup stubbed),
the four jobs this run adds to the installer's and their places in its
glob order; the fstab a live session writes (UUIDs; rehearsal six's
refused), the disk's swaps found whatever path /proc/swaps gives and closed
before kylin-vg and the mapping, the rescue's own swaps off for z.sh and on
again, and z.sh's namespace (live_pivot, in an unprivileged user namespace
where the machine allows one).  The rehearsal: what it stages, its disk and drive sizes, and
bs1-luks's lk_tab_edit making the family D crypttab line it expects.  No
root, no disk: the script stops at its root check."""

import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

shtools.gnu_first("stat", "touch", "chown", "realpath", "readlink", "sort", "cut", "date", "cp", "sed", "find")

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("openkylin-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "openkylin-bootstrap.sh"
QEMU = TESTVM / "realworld" / "openkylin-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
ISO = "/mnt/bs1-backup/backshot1/openkylin/openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso"
KEYS = "/mnt/bs1-backup/backshot1/keys"
# The A100's Samsung PM9C1a 512 GB (1,000,215,216 sectors): fdisk -s / 1024.
A100_MIB = 512110190592 // 1048576
PARTUUID = "6a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name, text=TEXT):
    m = re.search(rf"^{name}=(\S+)$", text, re.M)
    assert m, f"no {name}= in {SCRIPT.name}"
    return m.group(1)


# --layout custom's pins (gui_cfg's and cfg_keys_ok's [custompartition] values).
CUSTOM_PINS = ("SRV_MIB", "CUSTOM_PARTS", "CUSTOM_EFI", "CUSTOM_BOOT", "CUSTOM_ROOT", "CUSTOM_BACKUP", "CUSTOM_DATA",
               "CUSTOM_SRV", "CUSTOM_SWAP")
CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("EFI_MIB", "BOOT_MIB", "EXTENT_MIB", "LUKS_HDR_MIB") + CUSTOM_PINS)
FUNCTIONS = ("die", "check_passphrase", "cmdline_ok", "layout_mib", "lv_mib", "swap_lv_mib", "table_ok",
             "map_name", "crypttab_line", "fstab_ok", "swaps_on", "job_placed", "gui_cfg", "cfg_keys_ok",
             "job_scrub_passphrase", "job_udev", "job_scrub_password", "job_backshot1",
             "custom_layout_mib", "table_ok_custom", "fstab_ok_custom", "job_srv")

# A preseeded ky-installer.cfg shaped as the ISO's (its sections and keys, in
# its order; its comments are left out).
SEED = """[Encrypty]
encrypty=false
encryptyPWD=@ByteArray(qwer1234)
lvm=false

[config]
autologin=0
automatic-installation=1
devpath=
enable-swapfile=false
factory-backup=0
hostname=kylin-pc
language=zh_CN
password=@ByteArray(qwer1234)
reboot=1
timezone=Asia/Shanghai
username=kylin
data-device=
oem-config=false
data-unformat=false
edition=default
security=false

[custompartition]
disk-custom=false

[setting]

[specialmodel]
"""

# kylin-os-installer's get_value_bytearray (scripts/utils), the way the
# installer reads encryptyPWD and password back.
GET_VALUE_BYTEARRAY = r'''
get_value_bytearray() {
    local key=$1 value value1
    value=$(grep "^$key=" "$CONFIGFILE")
    if ! grep -Eq "^$key=.?@ByteArray" $CONFIGFILE; then echo "${value#*=}"; return 0; fi
    value1=$(echo "${value#*\(}")
    echo "${value1%)*}"
}
'''


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out

    def ok(self, body, stdin=None):
        return self.sh(body, stdin)[0] == 0

    def tmp(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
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
        self.accepted("S7XMNF0Y787118", ISO, KEYS, "thinkpad")
        self.accepted("BKOOKYTEST", ISO, KEYS, "okytest")

    def test_bad_command_lines(self):
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", ISO, KEYS)
        self.refused("usage:", "S7XMNF0Y787118", ISO, KEYS, "thinkpad", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", ISO, KEYS, "thinkpad")
        self.refused("isn't a plain serial number", "S7X;rm", ISO, KEYS, "thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "Thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "-thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "o.iso", KEYS, "thinkpad")
        self.refused("absolute paths", "S7XMNF0Y787118", ISO, "keys", "thinkpad")
        self.refused("not openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso", "S7XMNF0Y787118", "/x/other.iso", KEYS, "thinkpad")

    def test_layout_option(self):
        # One optional leading --layout WORD or --layout=WORD, then the four.
        for opt in (("--layout", "custom"), ("--layout=custom",), ("--layout", "default"), ("--layout=default",)):
            self.accepted(*opt, "S7XMNF0Y787118", ISO, KEYS, "a100")
        self.assertIn('USAGE="usage: openkylin-bootstrap.sh [--layout default|custom] SERIAL ISO KEYS_DIR HOSTNAME"', TEXT)

    def test_layout_option_refused(self):
        for args in (("--layout", "bogus", "S7XMNF0Y787118", ISO, KEYS, "a100"),
                     ("--layout=bogus", "S7XMNF0Y787118", ISO, KEYS, "a100"),
                     ("--layout=", "S7XMNF0Y787118", ISO, KEYS, "a100"),
                     # No value: the serial taken for one, or nothing at all.
                     ("--layout",), ("--layout", "S7XMNF0Y787118", ISO, KEYS, "a100"),
                     ("--layout", "custom", "S7XMNF0Y787118", ISO, KEYS),
                     ("--layout", "custom", "S7XMNF0Y787118", ISO, KEYS, "a100", "extra"),
                     # Five positionals without the option; the option after them.
                     ("S7XMNF0Y787118", ISO, KEYS, "a100", "custom"),
                     ("S7XMNF0Y787118", ISO, KEYS, "a100", "--layout", "custom"),
                     ("--LAYOUT", "custom", "S7XMNF0Y787118", ISO, KEYS, "a100")):
            self.refused("usage: openkylin-bootstrap.sh [--layout default|custom]", *args)


class Pins(unittest.TestCase):
    def test_iso_and_squashfs(self):
        self.assertEqual(pinned("ISO_SHA256"), "637d7ea4755b8aaa9315ed6f0e1423e5635f3834971f1dc27c6d4e6b0e6015f0")
        self.assertEqual(int(pinned("ISO_BYTES")), 7640821760)
        size = int(pinned("SQUASH_BYTES"))
        self.assertGreater(size, 2**32)
        self.assertEqual(size % 4096, 0)
        # Block 22424 (the ISO's record) and 7475769344 bytes fit in the ISO.
        self.assertLessEqual(22424 * 2048 + size, int(pinned("ISO_BYTES")))
        self.assertEqual(pinned("SQUASH_PATH"), "/casper/filesystem.squashfs")
        self.assertEqual(pinned("SQUASH_SHA256"), "b4fef625579eb5e4334c977926f49b7e545629907fb9cef0675680e57f986b8a")

    def test_carved_from_the_iso_not_a_mounts_view(self):
        # Where it starts comes from the ISO's record, how long from the
        # superblock (must be the pin), and the carved bytes must have the
        # pinned SHA-256.  What a mount shows (udf: the whole size; isofs:
        # the size modulo 2^32) is only logged.
        self.assertNotIn("SQUASH_ISO_BYTES", TEXT)
        self.assertNotIn("SQUASH_BLOCK", TEXT)
        self.assertIn('ext=$(squash_extent "$ISO") || exit 1', TEXT)
        self.assertIn('[[ $sq_bytes == "$SQUASH_BYTES" ]] || die', TEXT)
        self.assertIn('iflag=skip_bytes,count_bytes skip="$sq_start" count="$SQUASH_BYTES"', TEXT)
        self.assertIn('$sum == "$SQUASH_SHA256" ]] ||', TEXT)
        self.assertNotRegex(TEXT, r'\[\[ \$\(stat -c %s "\$W/iso')
        self.assertIn('echo "the kernel shows the ISO as', TEXT)

    def test_installer_choices(self):
        # The ISO's "Install openKylin" GRUB entry; 10partition-efi's SM4
        # branch; the VG; the GUI's user, language and zone.
        self.assertIn('LIVE_CMDLINE="BOOT_IMAGE=/casper/vmlinuz boot=casper only-ubiquity locale=zh_CN quiet splash ignore_uuid"', TEXT)
        self.assertEqual(pinned("CIPHER"), "sm4-xts-plain64")
        self.assertEqual(int(pinned("KEY_BITS")), 256)
        self.assertEqual(pinned("VG"), "kylin-vg")
        self.assertEqual(pinned("LIVE_USER"), "openkylin")
        self.assertEqual((pinned("USERNAME"), pinned("LANGUAGE"), pinned("TZONE")), ("bko", "en_US", "Europe/Paris"))
        self.assertIn('live_pivot bash -c "cd $SCRIPTS && exec bash z.sh"', TEXT)
        self.assertNotIn("virtual-machine", function("gui_cfg"))

    def test_rescue_tools(self):
        # live_pivot's needs, named in the first checks after the arguments,
        # before anything is loaded, mounted or touched: unshare, and
        # busybox with its pivot_root applet (the rescue has no pivot_root
        # command: rehearsal seven stopped there).
        loop = re.search(r"^for t in ([^;]*); do\n    command -v \$t >/dev/null \|\| die \"this system has no \$t\"\ndone\n", TEXT, re.M)
        tools = loop.group(1).split()
        for t in ("unshare", "busybox", "chroot"):
            self.assertIn(t, tools)
        self.assertNotIn("pivot_root", tools)
        applet = re.search(r"^grep -qx pivot_root <<<\"\$\(busybox --list 2>/dev/null\)\" \|\| die .*\n", TEXT, re.M)
        between = TEXT[loop.end():applet.start()]
        self.assertTrue(all(x.startswith("#") for x in between.splitlines()), between)
        args = TEXT.index("# --- Arguments ---")
        self.assertLess(args, loop.start())
        first = min(i for i in (TEXT.find(x, args) for x in ("\nmodprobe", "\nfor m in", "\nmount ", "\nlosetup", "cmdline_ok </proc/cmdline")) if i >= 0)
        self.assertLessEqual(applet.end(), first)
        self.assertIn("busybox pivot_root . ", function("live_pivot"))
        self.assertNotRegex(function("live_pivot"), r"(?m)^\s*pivot_root ")
        for applets, ok in (("chroot\npivot_root\nswitch_root\n", True), ("chroot\nswitch_root\n", False),
                            ("pivot_root_x\n", False), ("", False)):
            r = subprocess.run([BASH, "-c", "die() { echo \"$*\" >&2; exit 1; }\n"
                                f"busybox() {{ [[ $1 == --list ]] && printf '{applets}'; }}\n" + applet.group(0)],
                               capture_output=True, text=True)
            self.assertEqual(r.returncode == 0, ok, applets)
            if not ok:
                self.assertIn("busybox has no pivot_root applet", r.stderr)

    def test_kubuntu_serial_checks(self):
        kub = (TESTVM / "realworld" / "kubuntu-bootstrap.sh").read_text()
        start = kub.index("holder() {")
        end = kub.index("part() {", start)
        self.assertIn(kub[start:end], TEXT)


def dir_record(name, lba, size, flags):
    """An ISO 9660 directory record (both-endian extent and size)."""
    n = len(name)
    r = bytearray(33 + n + (n + 1) % 2)
    r[0] = len(r)
    r[2:6], r[6:10] = lba.to_bytes(4, "little"), lba.to_bytes(4, "big")
    r[10:14], r[14:18] = size.to_bytes(4, "little"), size.to_bytes(4, "big")
    r[25] = flags
    r[28:30], r[30:32] = (1).to_bytes(2, "little"), (1).to_bytes(2, "big")
    r[32] = n
    r[33:33 + n] = name
    return bytes(r)


def directory(lba, parent, entries):
    """A directory's sectors: . and .., then ENTRIES, none across a sector."""
    def pack(size):
        out, cur = bytearray(), bytearray()
        for rec in [dir_record(b"\0", lba, size, 2), dir_record(b"\1", parent, 2048, 2)] + entries:
            if len(cur) + len(rec) > 2048:
                out += cur.ljust(2048, b"\0")
                cur = bytearray()
            cur += rec
        return bytes(out + cur.ljust(2048, b"\0"))
    return pack(len(pack(2048)))


class SquashExtent(Base):
    """iso_extent and squash_extent on ISOs made here: the squashfs's extent
    from the ISO 9660 records, its length from its superblock, whatever size
    its record says (and whatever a kernel's mount would show)."""
    ROOT, CASPER, SQ = 20, 22, 40

    def run_extent(self, iso, call='squash_extent "$ISO"'):
        script = ("set -euo pipefail\n" + f"SQUASH_PATH={pinned('SQUASH_PATH')}\nISO={iso}\n" + function("die")
                  + function("iso_dir_lookup") + function("iso_extent") + function("squash_extent") + call + "\n")
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout, r.stderr

    def make_iso(self, used, record, magic=b"hsqs", fillers=0, squash_name=b"FILESYSTEM.SQUASHFS;1", end=None):
        casper = directory(self.CASPER, self.ROOT, [dir_record(b"FILLER%03d.TXT;1" % i, 30, 0, 0) for i in range(fillers)]
                           + [dir_record(squash_name, self.SQ, record, 0)])
        root = directory(self.ROOT, self.ROOT, [dir_record(b"BOOT", 31, 2048, 2),
                                                dir_record(b"CASPER", self.CASPER, len(casper), 2)])
        pvd = bytearray(2048)
        pvd[0:7] = b"\x01CD001\x01"
        pvd[156:190] = dir_record(b"\0", self.ROOT, len(root), 2)
        sb = bytearray(96)
        sb[0:4] = magic
        sb[40:48] = used.to_bytes(8, "little")
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            for blk, data in ((16, bytes(pvd)), (17, b"\xffCD001\x01"), (self.ROOT, root), (self.CASPER, casper),
                              (self.SQ, bytes(sb))):
                f.seek(blk * 2048)
                f.write(data)
            # Sparse past the squashfs's end.
            f.truncate(end if end is not None else self.SQ * 2048 + (used + 4095) // 4096 * 4096 + 2048)
        self.addCleanup(os.unlink, f.name)
        return f.name

    def test_openkylin_wrapped_record(self):
        # The real ISO's numbers: the record says 3180802048 (modulo 2^32).
        rc, out, err = self.run_extent(self.make_iso(7475769344, 3180802048))
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, f"{self.SQ * 2048} 7475769344 3180802048\n")

    def test_whole_record_and_padding(self):
        # A record with the whole size, and bytes_used rounded up to 4096.
        rc, out, err = self.run_extent(self.make_iso(10000, 12288))
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, f"{self.SQ * 2048} 12288 12288\n")

    def test_directory_across_sectors(self):
        # Enough records before it that the squashfs's is in the casper
        # directory's second sector, after the first one's zero padding.
        iso = self.make_iso(4096, 4096, fillers=60)
        rc, out, err = self.run_extent(iso, 'iso_extent "$ISO" /casper/filesystem.squashfs; iso_extent "$ISO" /CASPER/FILLER059.TXT')
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, f"{self.SQ} 4096\n30 0\n")

    def test_names(self):
        # ISO 9660 identifiers in any case, ";1" and a final "." dropped.
        iso = self.make_iso(4096, 4096, squash_name=b"FILESYSTEM.SQUASHFS.;1")
        self.assertEqual(self.run_extent(iso)[1], f"{self.SQ * 2048} 4096 4096\n")

    def test_refusals(self):
        for iso, want in ((self.make_iso(4096, 4096, magic=b"hsqx"), "isn't a squashfs superblock"),
                          (self.make_iso(4096, 4096, squash_name=b"OTHER.SQUASHFS;1"),
                           "has no ISO 9660 directory record for /casper/filesystem.squashfs"),
                          (self.make_iso(7475769344, 3180802048, end=self.SQ * 2048 + 3180802048), "past the end of"),
                          (self.tmp(bytes(40960)), "has no ISO 9660 directory record")):
            rc, _, err = self.run_extent(iso)
            self.assertEqual(rc, 1, err)
            self.assertIn(want, err)
        # A file isn't a directory, nor a directory the file.
        iso = self.make_iso(4096, 4096)
        self.assertNotEqual(self.run_extent(iso, 'iso_extent "$ISO" /casper/filesystem.squashfs/x')[0], 0)
        self.assertNotEqual(self.run_extent(iso, 'iso_extent "$ISO" /casper')[0], 0)

    def test_mawk_and_gawk(self):
        # The rescue's awk is mawk (Ubuntu's), Bigfoot's and Chopin's gawk.
        iso = self.make_iso(7475769344, 3180802048, fillers=60)
        ran = 0
        for awk in ("mawk", "gawk"):
            path = shutil.which(awk)
            if not path:
                continue
            d = tempfile.mkdtemp()
            self.addCleanup(shutil.rmtree, d)
            os.symlink(path, os.path.join(d, "awk"))
            rc, out, err = self.run_extent(iso, f'PATH={d}:$PATH; squash_extent "$ISO"')
            self.assertEqual((rc, out), (0, f"{self.SQ * 2048} 7475769344 3180802048\n"), f"{awk}: {err}")
            ran += 1
        if not ran:
            self.skipTest("neither mawk nor gawk")

    @unittest.skipUnless(shutil.which("xorriso") and shutil.which("mksquashfs"), "no xorriso or mksquashfs")
    def test_xorriso_iso(self):
        # A real ISO 9660 (Rock Ridge, Joliet) and a real squashfs: the
        # extent xorriso reports, the squashfs's own size and bytes.
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        (d / "src").mkdir()
        (d / "src" / "f").write_bytes(os.urandom(50000))
        (d / "tree" / "casper").mkdir(parents=True)
        (d / "tree" / ".disk").mkdir()
        (d / "tree" / ".disk" / "info").write_text("x\n")
        sq = d / "tree" / "casper" / "filesystem.squashfs"
        subprocess.run(["mksquashfs", str(d / "src"), str(sq), "-quiet", "-noappend", "-no-progress"],
                       check=True, capture_output=True)
        iso = d / "t.iso"
        subprocess.run(["xorriso", "-as", "mkisofs", "-iso-level", "3", "-J", "-r", "-o", str(iso), str(d / "tree")],
                       check=True, capture_output=True)
        rep = subprocess.run(["xorriso", "-indev", str(iso), "-find", "/casper/filesystem.squashfs", "-exec", "report_lba"],
                             capture_output=True, text=True).stdout
        lba = int(re.search(r"File data lba:\s*0\s*,\s*(\d+)", rep).group(1))
        size = sq.stat().st_size
        self.assertEqual(size % 4096, 0)
        rc, out, err = self.run_extent(str(iso))
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, f"{lba * 2048} {size} {size}\n")
        with open(iso, "rb") as f:
            f.seek(lba * 2048)
            self.assertEqual(f.read(size), sq.read_bytes())


LOSETUP_STUB = """#!/bin/bash
echo "losetup $*" >>"$STUB_LOG"
case $* in
    "-lnO NAME -j $STUB_DIR/iso") echo /dev/loop7 ;;
    "-lnO NAME -j $STUB_DIR/sq") printf '/dev/loop8\\n/dev/loop9\\n' ;;
esac
"""


class Cleanup(Base):
    """Every exit after the first mount or loop device undoes them: the EXIT
    trap is set first, and teardown detaches the run's loop devices whether
    or not /run/bko-openkylin is still mounted."""

    def test_trap_before_mounts_and_loops(self):
        trap = TEXT.index("\ntrap cleanup EXIT\n")
        # (The jobs' texts, which the installer runs, come before the code.)
        code = TEXT.index("\n# --- Arguments")
        first = min(m.start() for m in re.finditer(r"^(mount |dev=\$\(losetup )", TEXT, re.M) if m.start() > code)
        self.assertLess(trap, first)
        # No loop device is on the ISO or the copy before the run's own.
        self.assertLess(TEXT.index('losetup -lnO NAME -j "$f" | paste'), trap)
        self.assertNotRegex(TEXT, r"-o (ro,)?loop")
        self.assertEqual(len(re.findall(r'^dev=\$\(losetup --find --show --read-only "\$(ISO|SQUASH)"\)$', TEXT, re.M)), 2)
        self.assertIn("    free_loops\n}\n", function("teardown"))
        self.assertIn("    teardown\n", function("cleanup"))

    def stubbed(self, body, mounted):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        (d / "bin").mkdir()
        for name, code in (("losetup", LOSETUP_STUB),
                           ("findmnt", f"#!/bin/bash\nexit {0 if mounted else 1}\n"),
                           ("umount", '#!/bin/bash\necho "umount $*" >>"$STUB_LOG"\n')):
            (d / "bin" / name).write_text(code)
            (d / "bin" / name).chmod(0o755)
        (d / "iso").write_text("")
        (d / "sq").write_text("")
        self.out(f"export STUB_DIR={d} STUB_LOG={d}/log\nPATH={d}/bin:$PATH W={d}/w ISO={d}/iso SQUASH={d}/sq\n"
                 + "in_chroot_procs() { :; }\n" + function("stop_procs") + function("free_loops") + function("teardown") + body)
        return (d / "log").read_text().splitlines(), d

    def detached(self, log):
        return [x for x in log if x.startswith("losetup -d ")]

    def test_teardown_unmounted(self):
        log, _ = self.stubbed("teardown\n", mounted=False)
        self.assertEqual(self.detached(log), ["losetup -d /dev/loop7", "losetup -d /dev/loop8", "losetup -d /dev/loop9"])
        self.assertFalse([x for x in log if x.startswith("umount")])

    def test_teardown_mounted_unmounts_first(self):
        log, d = self.stubbed("teardown\n", mounted=True)
        self.assertEqual(log[0], f"umount -R {d}/w")
        self.assertEqual(self.detached(log), ["losetup -d /dev/loop7", "losetup -d /dev/loop8", "losetup -d /dev/loop9"])

    def test_before_the_copy_exists(self):
        log, _ = self.stubbed("unset SQUASH\nfree_loops\n", mounted=False)
        self.assertEqual(self.detached(log), ["losetup -d /dev/loop7"])

    def test_rehearsal_loop_check(self):
        # The rescue's own live layers (ubuntu-server-minimal*.squashfs) are
        # on loop devices for good: the check names the bootstrap's files.
        line = next(x for x in QTEXT.splitlines() if x.startswith('check "no loop device is left'))
        self.assertIn("bs1-backup|bko-openkylin|filesystem.squashfs", line)
        self.assertNotIn('|squashfs\\"', line)


class Layout(Base):
    def layout(self, mib, mem_kb):
        rc, out, _ = self.sh(f"layout_mib {mib} {mem_kb}")
        return rc, out.split()

    def test_a100(self):
        # 512,110,190,592 bytes, MemTotal of an 8 GiB machine (about 7.6 GiB).
        rc, got = self.layout(A100_MIB, 7950000)
        self.assertEqual(rc, 0)
        self.assertEqual(A100_MIB, 488386)
        self.assertEqual(got, ["512", "2048", "54265", "9316", "102400", "319845"])
        self.assertEqual(self.out("lv_mib 319845; lv_mib 54265; lv_mib 102400").split(), ["319848", "54268", "102400"])
        # p3: from 2561 MiB to the last usable sector, in whole MiB.
        p3 = (512110190592 - 34 * 512) // 1048576 - 2561
        self.assertEqual(self.out(f"swap_lv_mib {p3} 102400 319845 54265").strip(), "9292")

    def test_rehearsal_disk(self):
        # 96 GiB, 8 GiB of RAM in QEMU: the root LV takes the ostree repo
        # (14.2 GiB), the squashfs's copy (7 GiB) and the rest: > 26 GiB.
        rc, got = self.layout(96 * 1024, 8140000)
        self.assertEqual(rc, 0)
        efi, boot, backup, swap, root, data = map(int, got)
        self.assertEqual(backup, 16384)
        self.assertGreater(root, 26 * 1024)
        self.assertEqual(root + data + backup + swap + efi + boot, 96 * 1024)

    def test_rules(self):
        # Free under 200 GiB with 60% over 100 GiB: half.
        rc, got = self.layout(220000, 8000000)
        free = 220000 - 512 - 2048 - 24444 - 9375
        self.assertEqual(got, ["512", "2048", "24444", "9375", str(free // 2), str(free - free // 2)])
        # Backup and swap at their caps.
        rc, got = self.layout(2000000, 60000000)
        self.assertEqual(got[2:5], ["102400", "64000", "102400"])
        # Root at its 16 GiB floor; a disk too small for that.
        rc, got = self.layout(50000, 8000000)
        self.assertEqual(got[4], "16384")
        rc, _ = self.layout(60000, 8000000)
        self.assertEqual(rc, 0)
        rc, _ = self.layout(30000, 8000000)
        self.assertNotEqual(rc, 0)


def parted_m(sector, disk_sectors, rows):
    out = ["BYT;", f"/dev/nvme0n1:{disk_sectors}s:nvme:{sector}:{sector}:gpt:SAMSUNG MZ9L4512HBLU-00BMV:;"]
    out += [f"{n}:{s}s:{e}s:{e - s + 1}s:{fs}:{name}:{flags};" for n, s, e, fs, name, flags in rows]
    return "\n".join(out) + "\n"


# Rehearsal five's table (3c6d9633, chopin:/bkoscratch/openkylin-wt/reh5),
# parted -m's "unit s print" of the installer's real output, verbatim.
REH5_TABLE = """BYT;
/dev/nvme0n1:201326592s:nvme:512:512:gpt:QEMU NVMe Ctrl:;
1:2048s:1050623s:1048576s:fat32:EFI:boot, esp;
2:1050624s:5244927s:4194304s:ext4:boot:;
3:5244928s:201324543s:196079616s::SYSROOT:;
"""


class Table(Base):
    def rows(self, sector, disk):
        # p3's end as parted 3.6 makes "100%": the last sector before a MiB
        # boundary within GPT's usable area (disk - 2 - the backup entries'
        # sectors), checked against parted 3.6 on files of these sizes.
        m = 1048576 // sector
        last = disk - 2 - 16384 // sector
        end = (last + 1) // m * m - 1
        return [(1, m, 513 * m - 1, "fat32", "EFI", "boot, esp"), (2, 513 * m, 2561 * m - 1, "ext4", "boot", ""),
                (3, 2561 * m, end, "", "SYSROOT", "")]

    def test_rehearsal_five(self):
        # The 96 GiB disk is whole MiB, so p3 ends 1 MiB short of it.
        self.assertTrue(self.ok("table_ok 512", REH5_TABLE))
        self.assertEqual(parted_m(512, 201326592, self.rows(512, 201326592)).splitlines()[2:],
                         REH5_TABLE.splitlines()[2:])

    def test_a100(self):
        # The A100's 512 GB disk: 1000215216 sectors of 512, p3 to 1000214527
        # (485825 MiB, the design's table).
        disk = 1000215216
        rows = self.rows(512, disk)
        self.assertEqual(rows[2][2], 1000214527)
        self.assertEqual((rows[2][2] - rows[2][1] + 1) // 2048, 485825)
        self.assertTrue(self.ok("table_ok 512", parted_m(512, disk, rows)))

    def test_512(self):
        for disk in (201326592, 1000215216, 976773168, 250069680, 122880033):
            self.assertTrue(self.ok("table_ok 512", parted_m(512, disk, self.rows(512, disk))), disk)

    def test_4096(self):
        disk = 125026902
        self.assertTrue(self.ok("table_ok 4096", parted_m(4096, disk, self.rows(4096, disk))))

    def test_wrong(self):
        for disk in (1000215216, 201326592):
            rows = self.rows(512, disk)
            end = rows[2][2]
            for i, bad in ((0, (1, 2048, 1050623, "fat32", "EFI", "")), (1, (2, 1050624, 5244927, "ext4", "BOOT", "")),
                           (2, (3, 5244928, disk - 10000, "", "SYSROOT", "")), (0, (1, 4096, 1050623, "fat32", "EFI", "esp")),
                           # GPT's last usable sector, one MiB less, one sector either side, another name.
                           (2, (3, 5244928, disk - 34, "", "SYSROOT", "")), (2, (3, 5244928, end - 2048, "", "SYSROOT", "")),
                           (2, (3, 5244928, end - 1, "", "SYSROOT", "")), (2, (3, 5244928, end + 1, "", "SYSROOT", "")),
                           (2, (3, 5244928, end, "", "ROOT", "")), (2, (3, 5246976, end, "", "SYSROOT", ""))):
                r = list(rows)
                r[i] = bad
                self.assertFalse(self.ok("table_ok 512", parted_m(512, disk, r)), (disk, bad))
            self.assertFalse(self.ok("table_ok 512", parted_m(512, disk, rows[:2])))
            self.assertFalse(self.ok("table_ok 512", parted_m(512, disk, rows + [(4, end + 1, end + 2048, "", "x", "")])))
        # The 96 GiB table read against another disk size.
        self.assertFalse(self.ok("table_ok 512", REH5_TABLE.replace("201326592s", "201330688s")))


class Tabs(Base):
    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_line /dev/nvme0n1 {PARTUUID}"), f"nvme0n1p3_crypt PARTUUID={PARTUUID} none luks\n")
        self.assertEqual(self.out(f"crypttab_line /dev/sda {PARTUUID}"), f"sda3_crypt PARTUUID={PARTUUID} none luks\n")
        self.assertEqual(self.out("map_name /dev/nvme0n1; map_name /dev/sda; map_name /dev/mmcblk0"),
                         "nvme0n1p3_crypt\nsda3_crypt\nmmcblk0p3_crypt\n")

    # The UUIDs fstab_ok gets: the root LV, p2, p1, the backup, swap and data LVs.
    UUIDS = ("0f6c1f6e-6a0e-4c43-9d55-1d7b8a1c2e01", "5d2c7a8b-1e3f-4a5b-8c9d-0e1f2a3b4c02", "A1B2-C3D4",
             "7e8f9a0b-1c2d-4e3f-a4b5-c6d7e8f9a003", "3c4d5e6f-7a8b-4c9d-8e0f-1a2b3c4d5e04",
             "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c05")

    @classmethod
    def live_fstab(cls):
        """What 27generate-fstab writes in a live session: genfstab -p -U
        /sysroot (its header; for each mount and swap, write_source's
        "# <device> LABEL=<label>" comment and UUID=, printf's padding), the
        cdrom lines dropped, /backup's sed, the echo -e lines."""
        root, boot, esp, backup, swap, data = cls.UUIDS
        head = ("# /etc/fstab: static file system information.\n#\n"
                "# Use 'blkid' to print the universally unique identifier for a\n"
                "# device; this may be used with UUID= as a more robust way to name devices\n"
                "# that works even if disks are added and removed. See fstab(5).\n#\n"
                "%-15s %-15s %-7s %-15s %-7s %s\n" % ("# <file system>", "<mount point>", "<type>", "<options>", "<dump>", "<pass>"))

        def mnt(dev, label, uuid, target, fstype, opts, pas):
            return (f"# {dev} LABEL={label}\n" + "%-20s" % f"UUID={uuid}"
                    + "".join("\t%-10s" % x for x in (target, fstype, opts)) + f"\t0 {pas}\n\n")
        body = (mnt("/dev/mapper/kylin--vg-root", "SYSROOT", root, "/", "ext4", "rw,relatime", 1)
                + mnt("/dev/nvme0n1p2", "SYSBOOT", boot, "/boot", "ext4", "rw,relatime", 0)
                + mnt("/dev/nvme0n1p1", "ESP", esp, "/boot/efi", "vfat",
                      "rw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro", 0)
                # 27generate-fstab's sed on /backup's line.
                + f"# /dev/mapper/kylin--vg-backup LABEL=KYLIN-BACKUP\n" + "%-20s" % f"UUID={backup}"
                + "\t/backup     \text4     \tnoauto     \t0 0\n\n"
                # The swap: /dev/dm-4 in /proc/swaps, its /dev/mapper name, its UUID.
                + "# /dev/mapper/kylin--vg-swap LABEL=SWAP\n" + "%-20s" % f"UUID={swap}"
                + "\t%-10s\t%-10s\t%-10s\t0 0\n\n" % ("none", "swap", "defaults"))
        return (head + body + f"UUID={data}     \t/data     \tnone     \trw,relatime     \t0 0\n"
                "/data/home     \t/home     \tnone     \tdefaults,bind     \t0 0\n"
                "/data/root     \t/root     \tnone     \tdefaults,bind     \t0 0\n")

    # Rehearsal six's (84db6254): z.sh chrooted into the live root, lsblk
    # with no udev database in the new root (every source a device path,
    # /data's UUID= empty), the swap by its chroot path, the rescue's zram0.
    REHEARSAL6 = """/dev/mapper/kylin--vg-root / ext4 rw,relatime 0 1
/dev/nvme0n1p2 /boot ext4 rw,relatime 0 0
/dev/nvme0n1p1 /boot/efi vfat rw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro 0 0
/dev/mapper/kylin--vg-backup /backup ext4 noauto 0 0
/run/bko-openkylin/live/dev/dm-4 none swap defaults 0 0
/dev/zram0 none swap defaults,pri=100 0 0
UUID= /data none rw,relatime 0 0
/data/home /home none defaults,bind 0 0
/data/root /root none defaults,bind 0 0
"""

    def fstab_ok(self, text, uuids=None):
        return self.ok("fstab_ok " + " ".join(shlex.quote(u) for u in (self.UUIDS if uuids is None else uuids)), text)

    def test_fstab_live(self):
        good = self.live_fstab()
        self.assertTrue(self.fstab_ok(good))
        # Spaces for tabs, no comments: the same lines.
        flat = "".join(" ".join(l.split()) + "\n" for l in good.splitlines() if l and not l.startswith("#"))
        self.assertTrue(self.fstab_ok(flat))
        self.assertEqual(len(flat.splitlines()), 8)

    def test_fstab_rehearsal_six_refused(self):
        self.assertFalse(self.fstab_ok(self.REHEARSAL6))
        # Each of its three faults alone is enough.
        root, boot, esp, backup, swap, data = self.UUIDS
        good = self.live_fstab()
        for bad in (good + "/dev/zram0          \tnone      \tswap      \tdefaults,pri=100\t0 0\n",
                    good.replace(f"UUID={swap}", "/run/bko-openkylin/live/dev/dm-4"),
                    good.replace(f"UUID={swap}", "/dev/mapper/kylin--vg-swap"),
                    good.replace(f"UUID={data}     ", "UUID=     "),
                    good.replace(f"UUID={root}", "/dev/mapper/kylin--vg-root"),
                    good.replace(f"UUID={boot}", "/dev/nvme0n1p2"),
                    good.replace(f"UUID={esp}", "/dev/nvme0n1p1"),
                    good.replace(f"UUID={backup}", "/dev/mapper/kylin--vg-backup")):
            self.assertFalse(self.fstab_ok(bad), bad)

    def test_fstab_refusals(self):
        good = self.live_fstab()
        root, boot, esp, backup, swap, data = self.UUIDS
        for drop in ("/home", "\tswap", "/boot/efi", "/data     ", "/backup"):
            text = "".join(l + "\n" for l in good.splitlines() if drop not in l)
            self.assertFalse(self.fstab_ok(text), drop)
        self.assertFalse(self.fstab_ok(good.replace("noauto", "rw,relatime")))
        self.assertFalse(self.fstab_ok(good.replace("rw,relatime\t0 1", "rw,relatime\t0 0")))
        # Another file system's UUID, a line twice, a line it doesn't write.
        self.assertFalse(self.fstab_ok(good.replace(f"UUID={root}", f"UUID={data}")))
        self.assertFalse(self.fstab_ok(good + "/data/root     \t/root     \tnone     \tdefaults,bind     \t0 0\n"))
        self.assertFalse(self.fstab_ok(good + "tmpfs /tmp tmpfs defaults 0 0\n"))
        # An empty UUID given (blkid found none) or one missing: no match for "UUID=".
        self.assertFalse(self.fstab_ok(good.replace(f"UUID={data}", "UUID="), self.UUIDS[:5] + ("",)))
        self.assertFalse(self.fstab_ok(good, self.UUIDS[:5]))

    def test_fstab_call(self):
        # The UUIDs in fstab_ok's order, read by the rescue's blkid.
        self.assertIn('for dev in "$(lv root)" "$(part 2)" "$(part 1)" "$(lv backup)" "$(lv swap)" "$(lv data)"; do', TEXT)
        self.assertIn('fstab_ok "${uuids[@]}" <"$C/etc/fstab" ||', TEXT)


class Config(Base):
    def cfg(self, key=b"abcdefgh12", pw=b"pwpwpwpwpw1234", dev="/dev/nvme0n1"):
        k, p = self.tmp(key), self.tmp(pw)
        return self.out(f"gui_cfg {p} {k} {dev} thinkpad bko en_US Europe/Paris", SEED)

    def test_gui_edits(self):
        cfg = self.cfg()
        lines = cfg.splitlines()
        self.assertEqual(lines[:5], ["[Encrypty]", "TPMEncrypt=false", "encrypty=true", "encryptyPWD=@ByteArray(abcdefgh12)", "lvm=false"])
        for kv in ("automatic-installation=1", "devpath=/dev/nvme0n1", "factory-backup=0", "hostname=thinkpad", "username=bko",
                   "password=@ByteArray(pwpwpwpwpw1234)", "autologin=0", "language=en_US", "timezone=Europe/Paris",
                   "data-customize-size=false", "enable-swapfile=false", "data-device=", "reboot=1", "disk-custom=false"):
            self.assertEqual(lines.count(kv), 1, kv)
        self.assertEqual(lines.index("data-customize-size=false"), lines.index("[config]") + 1)
        self.assertNotIn("virtual-machine", cfg)
        self.assertEqual(self.sh("cfg_keys_ok /dev/nvme0n1 thinkpad bko en_US Europe/Paris", cfg)[0], 0)

    def test_keys_check_refuses(self):
        cfg = self.cfg()
        for old, new in (("encrypty=true", "encrypty=false"), ("devpath=/dev/nvme0n1", "devpath=/dev/sda"),
                         ("lvm=false", "lvm=true"), ("hostname=thinkpad", "hostname=thinkpad\nhostname=x"),
                         ("reboot=1", "reboot=1\nvirtual-machine=true"), ("encryptyPWD=@ByteArray(abcdefgh12)", "")):
            rc, _, err = self.sh("cfg_keys_ok /dev/nvme0n1 thinkpad bko en_US Europe/Paris", cfg.replace(old, new))
            self.assertNotEqual(rc, 0, new)
            self.assertIn("wrong or missing", err)

    def test_installer_reads_the_secrets_back(self):
        # Every passphrase check_passphrase lets through comes back from the
        # config as the installer's get_value_bytearray reads it.
        for key in (b"abcdefgh", b"pa(ss)wo;rd,=#x", b"a b c d e f", b"x" * 512, b"~!@$%^&*()_+{}|:<>?`'"):
            k = self.tmp(key)
            cfgfile = self.tmp(self.cfg(key=key).encode())
            rc, _, _ = self.sh(f"check_passphrase {k}")
            self.assertEqual(rc, 0, key)
            got = self.out(f'CONFIGFILE={cfgfile}\n{GET_VALUE_BYTEARRAY}\nprintf "%s" "$(get_value_bytearray encryptyPWD)" | od -An -tx1')
            want = subprocess.run(["od", "-An", "-tx1"], input=key, capture_output=True).stdout.decode()
            self.assertEqual(got, want, key)

    def test_secrets_not_on_awks_command_line(self):
        body = function("gui_cfg")
        self.assertNotRegex(body, r"-v (pw|key|secret)=")
        self.assertIn('"$1" "$2" -', body)


class Passphrase(Base):
    def check(self, data):
        rc, out, err = self.sh(f"check_passphrase {self.tmp(data)}; echo good")
        return rc, out + err

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 512, b"~!@#$%^&*()_+ {}"):
            rc, out = self.check(p)
            self.assertEqual((rc, out), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"short", "8 to 512"), (b"x" * 513, "8 to 512"), (b"abcdefgh\n", "ends with a newline"),
                        (b"abcd\nefgh", "newline or CR"), (b"abcd\refgh", "newline or CR"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII"),
                        (b"abcd\x00efgh", "printable ASCII"), (b"abcd\\efgh", "QSettings"), (b'abcd"efgh', "QSettings"),
                        (b"-nabcdefg", "starts with -")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("openkylin-bootstrap:", ""))


class Cmdline(Base):
    def test_rescue_lines(self):
        for line in ("BOOT_IMAGE=/casper/vmlinuz boot=casper quiet splash ---",
                     "BOOT_IMAGE=/vmlinuz root=UUID=1 ro console=ttyS0,115200",
                     "BOOT_IMAGE=/casper/vmlinuz boot=casper only-ubiquity locale=zh_CN quiet splash ignore_uuid"):
            self.assertTrue(self.ok("cmdline_ok", line + "\n"), line)

    def test_mode_words(self):
        for word in ("automatic", "ple-mode", "test-mode", "url=http://x/", "cfg=a.cfg", "factory-backup", "auti-mode",
                     "kyswapfile", "kylin-minimal", "oem-config/enable=true", "auditmode", "hooks=x"):
            self.assertFalse(self.ok("cmdline_ok", f"boot=casper {word} quiet\n"), word)


# /proc/crypto as kernel 7.3.0-11-generic (the rescue's) prints it, cut to
# the fields kernel_sm4 reads: sm4_generic's cipher, sm4-aesni-avx2's ecb,
# xts over both, and AES's xts.
CRYPTO_SM4_GENERIC = """name         : sm4
driver       : sm4-generic
module       : sm4_generic
priority     : 100
type         : cipher

name         : ecb(sm4)
driver       : ecb-sm4-aesni-avx2
module       : sm4_aesni_avx2_x86_64
priority     : 500
type         : skcipher

name         : xts(sm4)
driver       : xts(ecb-sm4-aesni-avx2,sm4-generic)
module       : kernel
priority     : 500
type         : skcipher

name         : xts(aes)
driver       : xts-aes-vaes-avx2
module       : aesni_intel
priority     : 600
type         : skcipher
"""
# Only the AVX drivers: a grep for sm4 matches, but xts(sm4) has no cipher
# for its tweak.
CRYPTO_SM4_AVX_ONLY = """name         : ecb(sm4)
driver       : ecb-sm4-aesni-avx
module       : sm4_aesni_avx_x86_64
type         : skcipher

name         : ctr(sm4)
driver       : ctr-sm4-aesni-avx
module       : sm4_aesni_avx_x86_64
type         : skcipher
"""

# cryptsetup 2.8's own output, from its format strings (src/cryptsetup.c
# action_status; lib/luks2's hdr_dump, luks2_keyslot_dump and the pbkdf2
# digest's dump), for a 32 MiB file formatted as sm4_use does.  status's
# "keysize: %d [bits]" is the line rehearsal three's check misread.
STATUS_28 = """/dev/mapper/{name} is active.
  type:    LUKS2
  cipher:  {cipher}
  keysize: {bits} [bits]
  key location: keyring
  device:  /dev/loop0
  loop:    /tmp/bko-openkylin-sm4/vol
  sector size:  512 [bytes]
  offset:  32768 [512-byte units] (16777216 [bytes])
  size:    32768 [512-byte units] (16777216 [bytes])
  mode:    read/write
"""
# cryptsetup 2.6 and older: "keysize: %d bits".
STATUS_26 = """/dev/mapper/{name} is active.
  type:    LUKS2
  cipher:  {cipher}
  keysize: {bits} bits
  key location: keyring
  device:  /dev/loop0
  sector size:  512
  offset:  32768 sectors
  size:    32768 sectors
  mode:    read/write
"""
LUKSDUMP_28 = """LUKS header information
Version:       \t2
Epoch:         \t3
Metadata area: \t16384 [bytes]
Keyslots area: \t16744448 [bytes]
UUID:          \t0f3c1e0a-5a7d-4f53-9d0e-3c3b1b6f8e21
Label:         \t(no label)
Subsystem:     \t(no subsystem)
Flags:       \t(no flags)

Data segments:
  0: crypt
\toffset: 16777216 [bytes]
\tlength: (whole device)
\tcipher: {cipher}
\tsector: 512 [bytes]

Keyslots:
  0: luks2
\tKey:        {bits} bits
\tPriority:   normal
\tCipher:     {cipher}
\tCipher key: {bits} bits
\tPBKDF:      pbkdf2
\tHash:       sha256
\tIterations: 1000
\tSalt:       5e 1f 0a 77 c2 93 4d 6b 8e 01 f4 3a 9c 2d 7b 60 
\t            a4 18 e3 5f 02 bb 71 c9 3e 8d 46 1a f0 95 27 dc 
\tAF stripes: 4000
\tAF hash:    sha256
\tArea offset:32768 [bytes]
\tArea length:131072 [bytes]
\tDigest ID:  0
Tokens:
Digests:
  0: pbkdf2
\tHash:       sha256
\tIterations: 1000
\tSalt:       c7 3b 90 1e 4f a2 68 d5 0c 77 e9 14 b3 5a 82 f6 
\t            19 6e d0 2b 85 c4 3f 7a e1 08 9b 56 2d f3 a0 4c 
\tDigest:     d2 49 0f 8a 63 b7 1c e5 30 9e 74 a8 05 dd 6b 12 
\t            8f 23 c6 59 ea 04 b1 7d 96 3a 5f c0 28 e7 41 bd 
"""
# Salt and Digest bytes above: what a failure must never echo.
DUMP_SECRETS = ("5e 1f 0a 77", "c7 3b 90 1e", "d2 49 0f 8a", "Salt", "Digest:")
# luksFormat --debug's lines that say which crypto did the keyslot:
# cryptsetup 2.8.7 with AF_ALG refused (its storage wrapper falls back to
# dm-crypt as root), and 2.8.4's format-time check falling back the same
# way before its keyslot, which has no fallback.
DEBUG_287_DMCRYPT = ("# Running command luksFormat.\n# Failed to initialize userspace block cipher.\n"
                     "# Using temporary dmcrypt to access data.\n# Failed to initialize userspace block cipher.\n"
                     "# Using temporary dmcrypt to access data.\n# Releasing crypt device vol context.\n")
DEBUG_284_REFUSED = ("# Running command luksFormat.\n# Checking if cipher sm4-xts-plain64 is usable.\n"
                     "# Userspace crypto wrapper cannot use sm4-xts-plain64 (-2).\n"
                     "# Updating keyslot area [0x8000].\n")

# cryptsetup and dd for sm4_use, unprivileged: cryptsetup logs its verb and
# prints luksDump's and status's lines (cryptsetup 2.8's, their ciphers and
# key sizes from STUB_DUMP_* / STUB_STATUS_*; STUB_STATUS_OLD: 2.6's
# status), with --debug its STUB_DEBUG lines (stderr), fails a verb in
# STUB_FAIL; dd keeps what is written to /dev/mapper/* in a file and reads
# it back (STUB_CORRUPT: not).
CRYPTSETUP_STUB = r"""#!/bin/bash
echo "cryptsetup $*" >>"$STUB_LOG"
v=$1
for a; do case $a in luksFormat|luksDump|open|status|close) v=$a ;; esac; done
for a; do [[ $a != --debug ]] || printf '%b' "${STUB_DEBUG:-# Running command $v.\n}" >&2; done
if [[ $v == "${STUB_FAIL:-}" ]]; then echo "Cannot use sm4-xts-plain64 cipher for keyslot encryption." >&2; exit 1; fi
case $v in
    luksDump) printf '%s' "$STUB_DUMP_TEXT" ;;
    status) if [[ -n ${STUB_STATUS_OLD:-} ]]; then t=$STUB_STATUS_26; else t=$STUB_STATUS_28; fi
            t=${t//\{name\}/${@: -1}}; t=${t//\{cipher\}/${STUB_STATUS_CIPHER:-sm4-xts-plain64}}
            printf '%s' "${t//\{bits\}/${STUB_STATUS_BITS:-256}}" ;;
esac
exit 0
"""
DD_STUB = r"""#!/bin/bash
for a; do case $a in if=*) i=${a#if=} ;; of=*) o=${a#of=} ;; esac; done
if [[ ${o:-} == /dev/mapper/* ]]; then cat "$i" >"$STUB_DIR/mapped"; exit 0; fi
if [[ ${i:-} == /dev/mapper/* ]]; then
    if [[ -n ${STUB_CORRUPT:-} ]]; then head -c 1048576 /dev/zero; else cat "$STUB_DIR/mapped"; fi
    exit 0
fi
exec /bin/dd "$@"
"""


class Sm4(Base):
    """The rescue kernel must give the cipher sm4_generic gives (xts(sm4)
    takes its tweak from it), and an sm4-xts-plain64 LUKS2 volume with a
    256-bit key must work for real, by the rescue's cryptsetup and by the
    live root's, before the disk is touched; nothing falls back to AES."""

    def kernel_sm4(self, crypto):
        rc, out, _ = self.sh(function("kernel_sm4") + "kernel_sm4", crypto)
        return rc, out.splitlines()

    def test_kernel_sm4(self):
        rc, lines = self.kernel_sm4(CRYPTO_SM4_GENERIC)
        self.assertEqual(rc, 0)
        self.assertEqual(lines, ["sm4 sm4-generic sm4_generic cipher",
                                 "ecb(sm4) ecb-sm4-aesni-avx2 sm4_aesni_avx2_x86_64 skcipher",
                                 "xts(sm4) xts(ecb-sm4-aesni-avx2,sm4-generic) kernel skcipher"])
        rc, lines = self.kernel_sm4(CRYPTO_SM4_AVX_ONLY)
        self.assertNotEqual(rc, 0)
        self.assertEqual(len(lines), 2)
        self.assertNotEqual(self.kernel_sm4(CRYPTO_SM4_GENERIC.split("\n\n", 1)[1])[0], 0)
        self.assertNotEqual(self.kernel_sm4("")[0], 0)

    def sm4_use(self, **env):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        (d / "bin").mkdir()
        (d / "scratch").mkdir()
        for name, code in (("cryptsetup", CRYPTSETUP_STUB), ("dd", DD_STUB)):
            (d / "bin" / name).write_text(code)
            (d / "bin" / name).chmod(0o755)
        (d / "log").write_text("")
        dump = LUKSDUMP_28.format(cipher=env.pop("STUB_DUMP_CIPHER", "sm4-xts-plain64"),
                                  bits=env.pop("STUB_DUMP_BITS", "256"))
        env = {"STUB_DUMP_TEXT": dump, "STUB_STATUS_28": STATUS_28, "STUB_STATUS_26": STATUS_26, **env}
        exports = "".join(f"export {k}={shlex.quote(v)}\n" for k, v in env.items())
        body = (f"export STUB_DIR={d} STUB_LOG={d}/log PATH={d}/bin:$PATH\n{exports}"
                f"CIPHER={pinned('CIPHER')} KEY_BITS={pinned('KEY_BITS')}\n"
                + function("sm4_use") + f"sm4_use {d}/scratch\n")
        rc, out, err = self.sh(body)
        return rc, out + err, (d / "log").read_text().splitlines()

    def test_works(self):
        rc, out, log = self.sm4_use()
        self.assertEqual(rc, 0, out)
        self.assertEqual([x.split()[1] for x in log], ["--debug", "luksDump", "open", "status", "close"])
        self.assertIn("cryptsetup --debug luksFormat -q --type luks2 -c sm4-xts-plain64 -h sha256 -s 256 ", log[0])
        self.assertIn("--key-file key vol", log[0])
        # Nothing to say when no fallback line was logged.
        self.assertEqual(out, "")

    def test_status_formats(self):
        # cryptsetup 2.8's "keysize: 256 [bits]" (rehearsal three's rescue,
        # 2.8.7, and the live root's 2.8.4) and 2.6's "keysize: 256 bits".
        for env in ({}, {"STUB_STATUS_OLD": "1"}):
            rc, out, _ = self.sm4_use(**env)
            self.assertEqual(rc, 0, (env, out))

    def test_keyslot_crypto_said(self):
        # Which crypto did the keyslot, from luksFormat's --debug, once each.
        rc, out, _ = self.sm4_use(STUB_DEBUG=DEBUG_287_DMCRYPT)
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines(), ["keyslot crypto: Failed to initialize userspace block cipher.",
                                            "keyslot crypto: Using temporary dmcrypt to access data."])
        rc, out, _ = self.sm4_use(STUB_DEBUG=DEBUG_284_REFUSED, STUB_FAIL="luksFormat")
        self.assertNotEqual(rc, 0)
        self.assertIn("Userspace crypto wrapper cannot use sm4-xts-plain64 (-2).", out)
        self.assertIn("Cannot use sm4-xts-plain64 cipher for keyslot encryption.", out)

    def test_keyslot_cipher_refused(self):
        # The rehearsal's failure: luksFormat can't encrypt its keyslot.
        rc, out, log = self.sm4_use(STUB_FAIL="luksFormat")
        self.assertNotEqual(rc, 0)
        self.assertIn("Cannot use sm4-xts-plain64 cipher for keyslot encryption.", out)
        # Run once, with --debug, which says which crypto it tried; nothing opened.
        self.assertEqual(len(log), 1)
        self.assertTrue(log[0].startswith("cryptsetup --debug luksFormat -q --type luks2 -c sm4-xts-plain64 "), log)
        self.assertIn("-- cryptsetup --debug luksFormat", out)

    def test_not_the_cipher(self):
        rc, out, log = self.sm4_use(STUB_DUMP_CIPHER="aes-xts-plain64")
        self.assertNotEqual(rc, 0)
        self.assertIn("luksDump: no cipher sm4-xts-plain64", out)
        # The cipher and key-size lines it read, nothing else of the header.
        self.assertIn("    | \tcipher: aes-xts-plain64", out)
        self.assertIn("    | \tCipher key: 256 bits", out)
        for s in DUMP_SECRETS + ("UUID", "Area offset"):
            self.assertNotIn(s, out)
        rc, out, _ = self.sm4_use(STUB_DUMP_BITS="512")
        self.assertIn("luksDump: no 256-bit key", out)
        self.assertIn("    | \tKey:        512 bits", out)
        for s in DUMP_SECRETS:
            self.assertNotIn(s, out)

    def test_mapping_closed_on_failure(self):
        for env, want in (({"STUB_STATUS_CIPHER": "aes-xts-plain64"}, "the mapping isn't sm4-xts-plain64"),
                          ({"STUB_STATUS_BITS": "512"}, "the mapping's key isn't 256 bits"),
                          ({"STUB_CORRUPT": "1"}, "doesn't read back"),
                          ({"STUB_FAIL": "status"}, "Cannot use")):
            rc, out, log = self.sm4_use(**env)
            self.assertNotEqual(rc, 0, env)
            self.assertIn(want, out)
            self.assertTrue(log[-1].startswith("cryptsetup close bko-okylin-sm4-"), (env, log))
        # A failed status check prints every status line it read.
        rc, out, _ = self.sm4_use(STUB_STATUS_BITS="512")
        self.assertIn("    |   keysize: 512 [bits]", out)
        self.assertIn("    |   key location: keyring", out)
        self.assertIn("    |   cipher:  sm4-xts-plain64", out)

    def test_af_alg_note(self):
        note = function("af_alg_note")
        for value, want in (("", "a kernel before 7.3"), ("0", "unrestricted"),
                            ("1", "no xts(sm4)"), ("2", "AF_ALG off")):
            rc, out, _ = self.sh(f"CIPHER={pinned('CIPHER')}\n" + note + f"af_alg_note '{value}'")
            self.assertEqual(rc, 0)
            self.assertIn(want, out, value)
        one = self.sh(f"CIPHER={pinned('CIPHER')}\n" + note + "af_alg_note 1")[1]
        self.assertIn("no dm-crypt fallback before 2.8.7", one)
        # What the script does about it, and whose decision it was.
        self.assertIn("set to 0 only for the live root's sm4_use and z.sh, and back to 1 after each", one)
        self.assertIn("the user's decision, 2026-12-12", one)
        self.assertNotIn("the user's call", TEXT)

    def test_preflight(self):
        pre = TEXT[TEXT.index("# --- Arguments ---"):TEXT.index('step "checking $(basename "$ISO")"')]
        self.assertRegex(pre, r"for m in [^;]*\baf_alg algif_skcipher sm4_generic; do modprobe")
        self.assertIn("sm4=$(kernel_sm4 </proc/crypto) ||", pre)
        self.assertIn('out=$(sm4_use "$sm4_dir") || rc=$?', pre)
        # af_alg_restrict is read and said here (the rescue's own sm4_use
        # runs with it as it is); written only by af_alg_relax and
        # af_alg_restore (AfAlg), never by sysctl or a literal path.
        self.assertIn('af_alg_note "$af_alg_restrict"', pre)
        self.assertNotRegex(pre, r"(?m)^\s*af_alg_relax ")
        self.assertNotRegex(TEXT, r">\s*/proc/sys/crypto/af_alg_restrict|\bsysctl -|\bsysctl crypto")
        self.assertNotIn("grep -qw sm4", TEXT)
        self.assertNotIn("modprobe sm4 ", TEXT)
        # The live root's cryptsetup too, before the erase.
        live = TEXT.index("out=$(sm4_use /tmp/bko-openkylin-sm4 live)")
        self.assertLess(TEXT.index("\nlive() {"), live)
        self.assertLess(live, TEXT.index('step "erasing $DISK'))
        # No AES cipher anywhere but the comments that say what the installer
        # would do without SM4.
        code = [x for x in TEXT.splitlines() if not x.lstrip().startswith("#")]
        self.assertFalse([x for x in code if re.search(r"aes-|\baes\b", x)])


def window(start):
    """The script's lines from the one that starts with START to the
    af_alg_restore line that ends its window, inclusive."""
    i = TEXT.index("\n" + start) + 1
    j = TEXT.index("\naf_alg_restore || die ", i) + 1
    return TEXT[i:TEXT.index("\n", j) + 1]


SM4_WINDOW = 'af_alg_relax "the live root\'s sm4_use"'
Z_WINDOW = 'af_alg_relax "z.sh'


class AfAlg(Base):
    """Kernel 7.3's af_alg_restrict is set to 0 only for the live root's
    sm4_use and z.sh (the user's decision, 2026-12-12), put back right after
    each and by the EXIT trap on every exit, and read back; a failed restore
    is loud and fails the run.  No file (before 7.3): nothing changes."""

    def run_af(self, body, value="1\n"):
        """BODY after the script's preflight read of af_alg_restrict and its
        EXIT trap, with a stand-in file for the sysctl (VALUE; None: no
        file), sm4_use and live stubbed to log the value they ran under."""
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        f = d / "af_alg_restrict"
        if value is not None:
            f.write_text(value)
        (d / "w").mkdir()
        read = re.search(r'^af_alg_relaxed=\n.*?^af_alg_note "\$af_alg_restrict"\n', TEXT, re.M | re.S).group(0)
        stubs = ('umount_checks() { :; }\nclose_disk() { :; }\nteardown() { :; }\nfindmnt() { return 1; }\n'
                 'stop_procs() { :; }\nhost_swaps_back() { :; }\n'
                 'saw() { echo "$* saw $(cat "$AF_ALG_SYSCTL" 2>/dev/null)" >>"$LOG"; }\n'
                 'sm4_use() { saw sm4_use "$@"; [[ -z ${SM4_FAIL:-} ]]; }\n'
                 'live() { saw live "$@"; [[ -z ${Z_FAIL:-} ]]; }\n'
                 'live_pivot() { saw live_pivot "$@"; [[ -z ${Z_FAIL:-} ]]; }\n'
                 'part() { echo "/dev/vda$1"; }\n'
                 'after() { saw after "$@"; }\n')
        script = (f"AF_ALG_SYSCTL={f} LOG={d}/log W={d}/w SCRIPTS=/s L={d}/w\n"
                  f"CIPHER={pinned('CIPHER')} KEY_BITS={pinned('KEY_BITS')}\n"
                  + "".join(function(n) for n in ("af_alg_note", "af_alg_relax", "af_alg_restore", "cleanup"))
                  + stubs + read + "trap cleanup EXIT\n" + body)
        rc, out, err = self.sh(script)
        log = (d / "log").read_text().splitlines() if (d / "log").exists() else []
        left = f.read_text() if f.is_file() else None
        return rc, out, err, log, left

    def test_pinned_path(self):
        self.assertEqual(pinned("AF_ALG_SYSCTL"), "/proc/sys/crypto/af_alg_restrict")

    def test_restored_on_success(self):
        for value in ("1", "2"):
            rc, out, err, log, left = self.run_af(
                window(SM4_WINDOW) + "after sm4\n" + window(Z_WINDOW) + "after z\n", value=value + "\n")
            self.assertEqual(rc, 0, err)
            self.assertEqual(left.strip(), value)
            self.assertEqual(log, ["sm4_use /tmp/bko-openkylin-sm4 live saw 0", f"after sm4 saw {value}",
                                   "live_pivot bash -c cd /s && exec bash z.sh saw 0", f"after z saw {value}"])
            self.assertIn(f"AF_ALG: af_alg_restrict {value} -> 0 for the live root's sm4_use (the user's decision, 2026-12-12)", out)
            self.assertIn(f"AF_ALG: af_alg_restrict {value} -> 0 for z.sh (its luksFormat and luksOpen of /dev/vda3)", out)
            # Back after each window; the trap's call at exit is a no-op.
            self.assertEqual(out.count(f"AF_ALG: af_alg_restrict back to {value} (read back)"), 2)

    def test_restored_right_after_a_failed_step(self):
        # z.sh failing: put back as soon as it returns, before the script
        # reports it; likewise the live root's sm4_use.
        for env in ("Z_FAIL=1", "SM4_FAIL=1"):
            w = window(Z_WINDOW if env.startswith("Z") else SM4_WINDOW)
            rc, out, err, log, left = self.run_af(f"{env}\nrc=0\n" + w + 'after\n[[ $rc == 0 ]] || die "it failed"\n')
            self.assertNotEqual(rc, 0)
            self.assertIn("it failed", err)
            self.assertEqual(log[0].rsplit(" ", 1)[1], "0")
            self.assertEqual(log[1], "after saw 1")
            self.assertEqual(left.strip(), "1")
            self.assertEqual(out.count("back to 1 (read back)"), 1)

    def test_restored_on_failure_by_the_trap(self):
        # A die, set -e, or a signal inside the window: the EXIT trap puts
        # it back.
        for fail in ('die "boom"', "false", "kill -TERM $$; sleep 5"):
            rc, out, err, log, left = self.run_af('af_alg_relax "z.sh"\nafter in\n' + fail + "\nafter not reached\n")
            self.assertNotEqual(rc, 0, fail)
            self.assertEqual(log, ["after in saw 0"], fail)
            self.assertEqual(left.strip(), "1", fail)
            self.assertIn("AF_ALG: af_alg_restrict back to 1 (read back)", out, fail)

    def test_absent_sysctl(self):
        rc, out, err, log, left = self.run_af(window(SM4_WINDOW) + window(Z_WINDOW), value=None)
        self.assertEqual(rc, 0, err)
        self.assertIsNone(left)
        self.assertIn("no /proc/sys/crypto/af_alg_restrict (a kernel before 7.3): unrestricted, left alone", out)
        self.assertNotIn("->", out)
        self.assertNotIn("back to", out)
        self.assertEqual([x.split(" saw")[0] for x in log], ["sm4_use /tmp/bko-openkylin-sm4 live", "live_pivot bash -c cd /s && exec bash z.sh"])

    def test_zero_left_alone(self):
        rc, out, err, log, left = self.run_af(window(SM4_WINDOW) + window(Z_WINDOW), value="0\n")
        self.assertEqual(rc, 0, err)
        self.assertEqual(left, "0\n")    # not even rewritten
        self.assertNotIn("->", out)
        self.assertNotIn("back to", out)

    def test_unreadable_value_refused(self):
        rc, out, err, log, left = self.run_af(window(SM4_WINDOW), value="x\n")
        self.assertNotEqual(rc, 0)
        self.assertIn("can't read a number from", err)
        self.assertEqual(log, [])
        self.assertEqual(left, "x\n")

    def test_failed_restore_reported(self):
        # The value can't be put back (the file turns into a directory: a
        # write and a read that both fail, even as root).
        brk = 'rm "$AF_ALG_SYSCTL"; mkdir "$AF_ALG_SYSCTL"\n'
        rc, out, err, log, left = self.run_af('af_alg_relax "z.sh"\n' + brk
                                              + 'af_alg_restore || die "AF_ALG: didn\'t go back"\necho not reached\n')
        self.assertNotEqual(rc, 0)
        self.assertNotIn("not reached", out)
        self.assertIn("didn't go back", err)
        # Said by the step and again by the trap's retry, with the way back.
        self.assertEqual(err.count("!!! AF_ALG:"), 2, err)
        self.assertIn("the rescue's AF_ALG hardening is still relaxed; put it back by hand (echo 1 >", err)
        self.assertNotIn("back to 1 (read back)", out)
        # Even an exit that would be clean fails when the trap can't put it back.
        rc, out, err, _, _ = self.run_af('af_alg_relax "z.sh"\n' + brk + "exit 0\n")
        self.assertEqual(rc, 1)
        self.assertEqual(err.count("!!! AF_ALG:"), 1, err)
        # A value read back wrong is no better than a failed write.
        rc, out, err, _, _ = self.run_af('af_alg_relax "z.sh"\n'
                                         'cat() { echo 0; }\naf_alg_restore || die "AF_ALG: no"\n')
        self.assertNotEqual(rc, 0)
        self.assertIn("reads 0, not 1 as before the install", err)

    def test_order(self):
        def at(s, after=0):
            return TEXT.index(s, after)
        trap = at("\ntrap cleanup EXIT\n")
        rescue = at('out=$(sm4_use "$sm4_dir") || rc=$?')
        relax1 = at("\n" + SM4_WINDOW)
        sm4 = at("\nout=$(sm4_use /tmp/bko-openkylin-sm4 live) || rc=$?\n")
        erase = at('step "erasing $DISK')
        relax2 = at("\n" + Z_WINDOW)
        z = at('\nlive_pivot bash -c "cd $SCRIPTS && exec bash z.sh" >"$W/z.log" 2>&1 || rc=$?\n')
        said = at('\necho "z.sh: exit $rc')
        checks = at('step "the installed system')
        # The rescue's own check runs under the value as it is; the trap is
        # set before the first relax; each relax right before its step, each
        # restore right after it.
        self.assertLess(rescue, trap)
        self.assertLess(trap, relax1)
        self.assertLess(relax1, sm4)
        self.assertLess(sm4, erase)
        self.assertLess(erase, relax2)
        self.assertLess(relax2, z)
        self.assertLess(z, said)
        self.assertLess(said, checks)
        for step in ("\nout=$(sm4_use /tmp/bko-openkylin-sm4 live) || rc=$?\n",
                     '\nlive_pivot bash -c "cd $SCRIPTS && exec bash z.sh" >"$W/z.log" 2>&1 || rc=$?\n'):
            i = at(step)
            before = TEXT[:i].rsplit("\n", 1)[1]
            nxt = TEXT[i + len(step):].split("\n", 1)[0]
            self.assertTrue(before.startswith("af_alg_relax "), before)
            self.assertTrue(nxt.startswith("af_alg_restore || die "), nxt)
        code = [x for x in TEXT.splitlines() if not x.lstrip().startswith("#")]
        self.assertEqual(len([x for x in code if x.startswith("af_alg_relax ")]), 2)
        # Written only by the two functions.
        writes = [x for x in code if '>"$AF_ALG_SYSCTL"' in x]
        self.assertEqual(len(writes), 2, writes)
        self.assertIn('echo 0 >"$AF_ALG_SYSCTL"', function("af_alg_relax"))
        self.assertIn('echo "$af_alg_restrict" >"$AF_ALG_SYSCTL"', function("af_alg_restore"))
        # The trap puts it back first, before the slower teardown.
        body = function("cleanup").splitlines()
        self.assertEqual(body[1:4], ["    local rc=$? af_alg_ok=1", "    set +e", "    af_alg_restore || af_alg_ok="])
        # Checked once more before the trap goes on a clean run.
        end = TEXT[at('step "closing:'):]
        self.assertLess(end.index("af_alg_restore || die "), end.index("\ntrap - EXIT\n"))

    def test_installed_system_checks(self):
        # luksDump's cipher and key size by the live root's cryptsetup as
        # before; the passphrase test by the rescue's (2.8.4 decrypts a
        # keyslot only by AF_ALG, restricted again by then).
        self.assertIn('live cryptsetup luksDump "$(part 3)" >"$W/luksdump"', TEXT)
        self.assertIn('grep -qE "^\\s+cipher:\\s+$CIPHER$" "$W/luksdump"', TEXT)
        self.assertIn('grep -qE "^\\s+Key:\\s+$KEY_BITS (\\[bits\\]|bits)$" "$W/luksdump"', TEXT)
        self.assertIn('\ncryptsetup open --test-passphrase --key-file=- "$(part 3)" <"$KEY"', TEXT)
        self.assertNotIn("live cryptsetup open --test-passphrase", TEXT)

    def test_rehearsal_teardown_check(self):
        read = QTEXT.index('af_alg0=$(on backotter "$AF_ALG_CMD")')
        run = QTEXT.index("bash $P/openkylin-bootstrap.sh $SERIAL")
        line = next(x for x in QTEXT.splitlines() if x.startswith('check "af_alg_restrict on the rescue is back'))
        self.assertLess(read, run)
        self.assertLess(run, QTEXT.index(line))
        # Read as the bootstrap reads it: as root, after modprobe af_alg (the
        # file comes with the module; rehearsal five read "absent" before).
        self.assertIn("""AF_ALG_CMD='sudo -n sh -c "modprobe af_alg 2>/dev/null; """
                      """cat /proc/sys/crypto/af_alg_restrict 2>/dev/null || echo absent"'""", QTEXT)
        self.assertIn("'$af_alg0'", line)
        # The bootstrap's own reading (af_alg_note's line) is the same value.
        logged = next(x.strip() for x in QTEXT.splitlines() if x.strip().startswith('check "the bootstrap read af_alg_restrict as'))
        self.assertIn('af_alg_logged "$af_alg0" "$W/bootstrap.log"', logged)
        # Only when the bootstrap got as far as saying it (any AF_ALG: line);
        # otherwise "not reached", not a FAIL (rehearsal seven stopped at
        # its tool check, before af_alg_note).
        guarded = ("if grep -q '^AF_ALG: ' \"$W/bootstrap.log\"; then\n    " + logged + "\nelse\n"
                   '    echo "  --    the bootstrap read af_alg_restrict as $af_alg0 too: not reached '
                   '(it stopped before its AF_ALG: line)"\nfi\n')
        self.assertIn(guarded, QTEXT)
        self.assertIn("AF_ALG: ", function("af_alg_note").split("\n", 1)[1])
        self.assertLess(run, QTEXT.index(logged))
        self.assertLess(QTEXT.index(logged), QTEXT.index(line))
        # Beside the other "nothing left" checks.
        loops = QTEXT.index('check "no loop device is left on the ISO or the squashfs"')
        self.assertLess(loops, QTEXT.index(line))
        self.assertLess(QTEXT.index(line), QTEXT.index("check \"the squashfs's whole copy is beside the ISO\""))
        # The check's remote command (without sudo and modprobe), run here:
        # equal only to what was read.
        cmd = "cat /proc/sys/crypto/af_alg_restrict 2>/dev/null || echo absent"
        now = subprocess.run([BASH, "-c", cmd], capture_output=True, text=True).stdout.strip()
        for want, ok in ((now, True), ("9", False)):
            r = subprocess.run([BASH, "-c", f'test "$({cmd})" = \'{want}\''])
            self.assertEqual(r.returncode == 0, ok)

    def test_rehearsal_af_alg_logged(self):
        fn = function("af_alg_logged", QTEXT)
        note = function("af_alg_note")
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "bootstrap.log"
            for value in ("1", "0", "2", ""):
                out = subprocess.run([BASH, "-c", f"CIPHER={pinned('CIPHER')}\n" + note + f"af_alg_note '{value}'"],
                                     capture_output=True, text=True).stdout
                # Rehearsal five's log: the note, then the windows' lines.
                log.write_text("== 15:37:55 checking\n" + out + "AF_ALG: af_alg_restrict 1 -> 0 for z.sh\n"
                               "AF_ALG: af_alg_restrict back to 1 (read back)\n")
                for want in ("1", "0", "2", "absent", "11", "x"):
                    r = subprocess.run([BASH, "-c", fn + f'af_alg_logged "{want}" "{log}"'])
                    self.assertEqual(r.returncode == 0, want == (value or "absent"), (value, want))


# The ISO's script directories (kylin-os-installer 0.2.2-0k1.19), names only.
PREPARE = ["00umount", "01set-dpms", "10partition", "10partition-custom", "10partition-efi", "10partition-efi-custom",
           "12mkfs-log", "13mount-target", "13mount-target-custom", "13mount-target-savedata", "15custom-parted-ui",
           "16copy-basic-filesystem", "18setup-swapfile", "20setup-chroot", "30mkfs-hw-sde", "32copy-kylin-os-installer"]
IN_CHROOT = ["00setup-timezone", "03setup-locale", "05setup-recovery-flag", "06setup-hostname", "15setup-sourceslist",
             "18setup-bootloader", "21setup-user", "27generate-fstab", "30update-initramfs", "321hw-next-boot", "32oem-test",
             "95install-extra-packages", "96-resetup-sourceslist", "97rsync-license", "99remove-packages", "99setup-edu",
             "99setup-oem-service", "genfstab"]


class Jobs(Base):
    def test_glob_order(self):
        # run_scripts_dir's ${dir}/* under the C.UTF-8 locale the script gives.
        jobs = (("prepare", PREPARE, "11zz-bko-scrub", "10partition-efi-custom", "12mkfs-log"),
                ("prepare", PREPARE, "20zz-bko-udev", "20setup-chroot", "30mkfs-hw-sde"),
                ("in_chroot", IN_CHROOT, "22zz-bko-scrub", "21setup-user", "27generate-fstab"),
                ("in_chroot", IN_CHROOT, "98zz-bko-backshot1", "97rsync-license", "99remove-packages"))
        for d, names, job, after, before in jobs:
            got = sorted(names + [j for dd, _, j, _, _ in jobs if dd == d], key=lambda s: s.encode())
            i = got.index(job)
            self.assertEqual((got[i - 1], got[i + 1]), (after, before), job)
            self.assertIn(f'"$L$SCRIPTS/{d}/{job}"', TEXT)
            # The script's own check names the same neighbours, and job_placed
            # passes on the ISO's listing with every job in, and only there.
            self.assertIn(f'"{d} {after} {job} {before}"', TEXT)
            listing = "".join(n + "\n" for n in got)
            self.assertTrue(self.ok(f"job_placed {after} {job} {before}", listing), job)
            for wrong in (sorted(names, key=lambda s: s.encode()), [job] + [n for n in got if n != job],
                          [n for n in got if n != after]):
                self.assertFalse(self.ok(f"job_placed {after} {job} {before}", "".join(n + "\n" for n in wrong)), (job, wrong))

    def test_udev_job(self):
        # Sourced by run_scripts_dir after 20setup-chroot, with the
        # installer's get_value: the live root's /run/udev bound on the new
        # root's, nothing left in z.sh's shell.
        job = self.tmp(self.out("job_udev").encode())
        for mounted, want_rc in ((0, 0), (1, 1)):
            with tempfile.TemporaryDirectory() as d:
                stubs = (f'get_value() {{ [ "$1" = new-root ] && echo {d}/kylin-sysroot; }}\n'
                         f'mountpoint() {{ echo "mountpoint $*" >>{d}/log; return {mounted}; }}\n'
                         f'mount() {{ echo "mount $*" >>{d}/log; }}\n')
                r = subprocess.run([BASH, "-c", f"set -e\n{stubs}. {job}\necho ${{bko_root-unset}}"],
                                   capture_output=True, text=True, timeout=30)
                self.assertEqual(r.returncode, want_rc, r.stderr)
                log = Path(f"{d}/log").read_text().splitlines()
                if mounted == 0:
                    self.assertEqual(r.stdout, "unset\n")
                    self.assertEqual(log, [f"mountpoint -q {d}/kylin-sysroot/run",
                                           f"mount --bind /run/udev {d}/kylin-sysroot/run/udev"])
                else:
                    # 20setup-chroot's /run bind isn't there: the install stops.
                    self.assertEqual(log, [f"mountpoint -q {d}/kylin-sysroot/run"])

    def run_job(self, fn, root):
        text = self.out(fn).replace("/tmp/", f"{root}/tmp/").replace("/var/log/", f"{root}/var/log/")
        job = self.tmp(text.encode())
        # Sourced, as run_scripts_dir does, under the installer's set -e.
        r = subprocess.run([BASH, "-c", f"set -e\nPASSWORD=x\n. {job}\necho ${{PASSWORD-unset}}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_scrubs(self):
        # The jobs run on the live root's GNU sed (sed -i without a suffix).
        if subprocess.run(["sed", "--version"], capture_output=True).returncode != 0:
            self.skipTest("no GNU sed")
        cfg = Config.cfg(self)
        with tempfile.TemporaryDirectory() as root:
            for d in ("tmp", "var/log/installer"):
                os.makedirs(f"{root}/{d}")
            for f in ("tmp", "var/log/installer"):
                Path(f"{root}/{f}/ky-installer.cfg").write_text(cfg)
            self.assertEqual(self.run_job("job_scrub_passphrase", root), "unset\n")
            for f in ("tmp", "var/log/installer"):
                left = Path(f"{root}/{f}/ky-installer.cfg").read_text().splitlines()
                self.assertEqual(left, [l for l in cfg.splitlines() if not l.startswith("encryptyPWD=")])
            self.assertEqual(self.run_job("job_scrub_password", root), "unset\n")
            left = Path(f"{root}/tmp/ky-installer.cfg").read_text()
            self.assertNotIn("password=", left)
            self.assertIn("username=bko", left)

    def test_backshot1_job(self):
        job = self.out("job_backshot1")
        r = subprocess.run([BASH, "-n"], input=job, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        for want in ("install -y openssh-server", "PermitRootLogin prohibit-password", "/root/.ssh/authorized_keys",
                     "ssh_host_ed25519_key", "systemctl enable ssh.service avahi-daemon.service", "rm -f /usr/sbin/policy-rc.d",
                     "Dir::State::Lists=$bko_d/apt/lists"):
            self.assertIn(want, job)
        self.assertNotIn("passphrase", job)
        self.assertNotRegex(job, r"\(\s*\n|\|\| *true")    # no subshell, no swallowed failure: set -e stops the install
        self.assertIn('echo "deb [signed-by=$KEYRING] $ARCHIVE $s main cross pty"', TEXT)


# /proc/swaps as rehearsal six's rescue showed it at genfstab's time: the
# swap LV by the path swapon opened in a chroot of the live root, the
# rescue's zram0.  Rehearsal eight's after the teardown: the swap LV by its
# path in z.sh's namespace, gone (its /dev detached), and zram0.
SWAPS_HEAD = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n"
ZRAM_LINE = "/dev/zram0                              partition\t4018552\t\t0\t\t100\n"
REH6_SWAPS = SWAPS_HEAD + "/run/bko-openkylin/live/dev/dm-4        partition\t9644028\t\t0\t\t-2\n" + ZRAM_LINE
REH8_SWAPS = SWAPS_HEAD + "/dm-4                                   partition\t9644028\t\t0\t\t-2\n" + ZRAM_LINE
# The rehearsal's disk as /sys/class/block shows it (KNAME, MAJ:MIN,
# holders): p3 holds the LUKS mapping dm-0, which holds kylin-vg's four LVs;
# zram0, another disk and a dm-40 that isn't dm-4 beside them.
SYS_TREE = {
    "nvme0n1": ("259:0", []), "nvme0n1p1": ("259:1", []), "nvme0n1p2": ("259:2", []),
    "nvme0n1p3": ("259:3", ["dm-0"]), "dm-0": ("252:0", ["dm-1", "dm-2", "dm-3", "dm-4"]),
    "dm-1": ("252:1", []), "dm-2": ("252:2", []), "dm-3": ("252:3", []), "dm-4": ("252:4", []),
    "zram0": ("251:0", []), "sdb": ("8:16", []), "sdb2": ("8:18", []), "dm-40": ("252:40", []),
}
REH_DEVS = ["nvme0n1 259:0 nvme0n1", "nvme0n1p1 259:1 nvme0n1p1", "nvme0n1p2 259:2 nvme0n1p2",
            "nvme0n1p3 259:3 nvme0n1p3", "dm-0 252:0 dm-0", "dm-1 252:1 dm-1", "dm-2 252:2 dm-2",
            "dm-3 252:3 dm-3", "dm-4 252:4 dm-4"]


def sys_tree(root, tree=SYS_TREE):
    """A /sys/class/block of TREE under ROOT: each device's dev and uevent,
    its holders as links, a disk's partitions as directories with a
    partition file (as the kernel lays them out)."""
    root = Path(root)
    for k, (mm, holders) in tree.items():
        (root / k / "holders").mkdir(parents=True)
        (root / k / "dev").write_text(mm + "\n")
        (root / k / "uevent").write_text(f"MAJOR={mm.split(':')[0]}\nMINOR={mm.split(':')[1]}\nDEVNAME={k}\nDEVTYPE=disk\n")
    for k, (_, holders) in tree.items():
        for h in holders:
            os.symlink(f"../../{h}", root / k / "holders" / h)
    for disk in ("nvme0n1", "sdb"):
        for k in tree:
            if k != disk and k.startswith(disk):
                (root / disk / k).mkdir()
                (root / disk / k / "partition").write_text("1\n")
    return root


class Swaps(Base):
    """The disk's swaps found by device (major:minor from /sys) whatever
    path /proc/swaps prints for them, and closed by the teardown and the
    EXIT trap; the rescue's own swaps left alone there."""

    def setUp(self):
        self.d = Path(tempfile.mkdtemp(prefix="oky-sys-"))
        self.addCleanup(shutil.rmtree, self.d)
        self.sys = sys_tree(self.d / "sys")

    def devs(self, disk="/dev/nvme0n1"):
        return self.out(f"SYS_BLOCK={self.sys}\nDISK={disk} MAP=none-such VG=none-such-vg\n"
                        + function("disk_devs") + "disk_devs\n").splitlines()

    def on(self, swaps, devs=None):
        devs = "\n".join(REH_DEVS if devs is None else devs)
        return self.out(f"SYS_BLOCK={self.sys}\nswaps_on {shlex.quote(devs)}", swaps).splitlines()

    def test_disk_devs_from_sys(self):
        # The disk, its partitions, down the holders: the mapping and the LVs;
        # nothing of zram0, sdb or dm-40.
        self.assertEqual(sorted(self.devs()), sorted(REH_DEVS))
        self.assertEqual(self.devs("/dev/sdb"), ["sdb 8:16 sdb", "sdb2 8:18 sdb2"])
        # /sys doesn't know it: nothing (close_swap refuses that).
        self.assertEqual(self.devs("/dev/nvme9n1"), [])
        self.assertIn("disk_devs", function("close_disk"))
        self.assertIn("disk_devs", function("close_swap"))
        self.assertIn('die "/sys ($SYS_BLOCK) doesn\'t know $DISK"', function("close_swap"))
        self.assertEqual(pinned("SYS_BLOCK"), "/sys/class/block")

    def test_disk_devs_names_the_node_by_devname(self):
        (self.sys / "dm-4" / "uevent").write_text("MAJOR=252\nMINOR=4\nDEVNAME=mapper/odd\n")
        self.assertIn("dm-4 252:4 mapper/odd", self.devs())
        self.assertEqual(self.on(REH8_SWAPS, [x.replace("dm-4 252:4 dm-4", "dm-4 252:4 mapper/odd") for x in REH_DEVS]),
                         ["/dev/mapper/odd"])

    def test_swaps_on_every_path_form(self):
        # Rehearsal eight's teardown: "/dm-4" (z.sh's namespace gone) and the
        # rescue's zram0.
        self.assertEqual(self.on(REH8_SWAPS), ["/dev/dm-4"])
        # A chroot of the live root (rehearsal six), a live session and z.sh's
        # own namespace.
        self.assertEqual(self.on(REH6_SWAPS), ["/dev/dm-4"])
        self.assertEqual(self.on(REH6_SWAPS.replace("/run/bko-openkylin/live/dev/dm-4", "/dev/dm-4")), ["/dev/dm-4"])
        # Each of the disk's devices, by any path ending in its kernel name.
        for k in ("nvme0n1", "nvme0n1p1", "nvme0n1p3", "dm-0", "dm-1"):
            self.assertEqual(self.on(SWAPS_HEAD + f"/gone/{k} partition 1 0 -2\n" + ZRAM_LINE), [f"/dev/{k}"], k)
        # Not on the disk: the rescue's zram0, another disk's partition, a
        # swap file, a name /sys doesn't know; dm-40 isn't dm-4.
        other = (SWAPS_HEAD + "/dev/zram0 partition 1 0 100\n/dev/sdb2 partition 1 0 -3\n"
                 "/dm-4 file 1 0 -4\n/dev/dm-40 partition 1 0 -5\n/dev/none-such partition 1 0 -6\n")
        self.assertEqual(self.on(other), [])
        self.assertEqual(self.on(SWAPS_HEAD), [])
        self.assertEqual(self.on(REH8_SWAPS, []), [])

    def test_swaps_on_resolves_links(self):
        # A path that is a link here: its target's kernel name counts, not the
        # link's name.
        nodes = self.d / "dev"
        (nodes / "mapper").mkdir(parents=True)
        (nodes / "dm-4").write_text("")
        os.symlink("../dm-4", nodes / "mapper" / "kylin--vg-swap")
        self.assertEqual(self.on(SWAPS_HEAD + f"{nodes}/mapper/kylin--vg-swap partition 1 0 -2\n"), ["/dev/dm-4"])
        os.symlink("../zram0", nodes / "mapper" / "zz")
        (nodes / "zram0").write_text("")
        self.assertEqual(self.on(SWAPS_HEAD + f"{nodes}/mapper/zz partition 1 0 -2\n"), [])

    def test_no_lsblk_list_and_raw(self):
        # Rehearsal eight: "lsblk -lnro KNAME" is refused by util-linux 2.41
        # and later (--list and --raw are mutually exclusive), and with its
        # error in /dev/null the teardown found no swap of the disk.
        for name, text in ((SCRIPT.name, TEXT), (QEMU.name, QTEXT)):
            for m in re.finditer(r"\blsblk((?:\s+-[A-Za-z]+)+)", text):
                flags = "".join(x.lstrip("-") for x in m.group(1).split())
                self.assertFalse("l" in flags and "r" in flags, f"{name}: lsblk{m.group(1)}")

    def stubbed(self, swaps, body, drop_on_swapoff=True):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        (d / "swaps").write_text(swaps)
        # swapoff of the disk's /dev/dm-4 takes its line out of /proc/swaps.
        stubs = (f"LOG={d}/log\nPROC_SWAPS={d}/swaps\nSYS_BLOCK={self.sys}\nDISK=/dev/nvme0n1\n"
                 "lsblk() { echo \"lsblk $*\" >>\"$LOG\"; return 1; }\n"
                 "findmnt() { return 1; }\n"
                 "swapoff() { echo \"swapoff $*\" >>\"$LOG\"; "
                 + ("[ \"$1\" != /dev/dm-4 ] || sed -i '/dm-4 /d' \"$PROC_SWAPS\"; " if drop_on_swapoff else "return 1; ")
                 + "}\n"
                 "vgchange() { echo \"vgchange $*\" >>\"$LOG\"; }\n"
                 "cryptsetup() { echo \"cryptsetup $*\" >>\"$LOG\"; }\n")
        rc, out, err = self.sh(stubs + function("disk_devs") + function("close_disk") + function("close_swap") + body)
        log = (d / "log").read_text().splitlines() if (d / "log").exists() else []
        return rc, out, err, log, (d / "swaps").read_text()

    def test_close_disk_swap_then_vg_then_mapping(self):
        # Rehearsal eight's teardown: the swap LV off by device (whatever its
        # path; "/dm-4" was left on), then kylin-vg, then the LUKS mapping;
        # zram0 stays.  (VG and MAP here name devices that exist, for
        # close_disk's -e tests.)
        if not (Path("/dev/null").exists() and Path("/dev/mapper/control").exists()):
            self.skipTest("no /dev/mapper/control")
        for swaps in (REH8_SWAPS, REH6_SWAPS, REH6_SWAPS.replace("/run/bko-openkylin/live/dev/dm-4", "/dev/dm-4")):
            rc, out, err, log, left = self.stubbed(swaps, "VG=null MAP=control\nclose_disk\n")
            self.assertEqual(rc, 0, err)
            self.assertEqual(out, "/dev/dm-4: swap off\n")
            self.assertEqual(log, ["swapoff /dev/dm-4", "vgchange -an null", "cryptsetup close control"], swaps)
            self.assertEqual(left, SWAPS_HEAD + ZRAM_LINE)

    def test_close_disk_never_fails(self):
        rc, out, err, log, _ = self.stubbed(REH8_SWAPS, "VG=none-such MAP=none-such\nclose_disk\necho past\n",
                                            drop_on_swapoff=False)
        self.assertEqual((rc, out), (0, "past\n"), err)
        self.assertEqual(log, ["swapoff /dev/dm-4"])
        self.assertIn("couldn't turn the disk's swap /dev/dm-4 off", err)
        self.assertIn("swaps on /dev/nvme0n1 still on: /dev/dm-4", err)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_close_swap_strict(self):
        rc, out, err, log, left = self.stubbed(REH8_SWAPS, "close_swap\n")
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, "/dev/dm-4: swap off\n")
        self.assertEqual(log, ["swapoff /dev/dm-4"])
        self.assertEqual(left, SWAPS_HEAD + ZRAM_LINE)
        rc, out, err, log, _ = self.stubbed(REH8_SWAPS, "close_swap\necho past\n", drop_on_swapoff=False)
        self.assertNotEqual(rc, 0)
        self.assertNotIn("past", out)
        self.assertIn("couldn't turn /dev/dm-4 off", err)
        rc, out, err, log, _ = self.stubbed(REH8_SWAPS, "DISK=/dev/nvme9n1\nclose_swap\necho past\n")
        self.assertNotEqual(rc, 0)
        self.assertIn("doesn't know /dev/nvme9n1", err)
        self.assertEqual(log, [])

    def test_teardown_order(self):
        # The trap: AF_ALG first; the live root's processes (z.sh's namespace
        # and its mounts) before the checks' mounts and the disk; the disk
        # again by the rescue's tools once the mounts are gone; the rescue's
        # swaps back last.
        body = [x.strip() for x in function("cleanup").splitlines()]
        order = ["af_alg_restore || af_alg_ok=", "stop_procs", "umount_checks", "close_disk", "teardown",
                 '[[ ! -e /dev/mapper/${MAP:-none} ]] || close_disk', "host_swaps_back"]
        self.assertEqual([x for x in body if x in order], order)
        # close_disk: the swaps off before the VG and the mapping.
        cd = function("close_disk")
        self.assertLess(cd.index('swapoff "$s"'), cd.index("vgchange -an"))
        self.assertLess(cd.index("vgchange -an"), cd.index("cryptsetup close"))
        # The checks' mounts all on a tmpfs of their own: umount -R takes a
        # mount point (rehearsal six's $C was a directory: its mounts stayed,
        # and kylin-vg with them: "3 open logical volume(s)").
        tmpfs = TEXT.index('\nmount -t tmpfs -o size=1M,mode=0700 bko-check "$C"\n')
        self.assertLess(TEXT.index("\nC=$W/check\n"), tmpfs)
        self.assertLess(tmpfs, TEXT.index('\nmount -o ro "$(lv root)" "$RT"\n'))
        self.assertIn('umount -R "$C"', function("umount_checks"))
        # The clean run's end: the checks' mounts, then the disk, then a
        # refusal if the mapping is still open.
        end = TEXT[TEXT.index('step "closing:'):]
        self.assertLess(end.index("\numount_checks\n"), end.index("\nclose_disk\n"))
        self.assertLess(end.index("\nclose_disk\n"), end.index('[[ ! -e /dev/mapper/$MAP ]] || die "$MAP is still open"'))

    def test_in_chroot_procs_without_zsh_namespace(self):
        # Before live_pivot (no $W/z-ns), only chroots under $W count.  (In a
        # /proc of its own where the machine allows one: OWN_PROC.  Where it
        # doesn't, the limit is long enough for hundreds of processes.)
        with tempfile.TemporaryDirectory() as d:
            script = f"set -euo pipefail\nW={d}\n" + function("in_chroot_procs") + "in_chroot_procs | wc -l\n"
            r = subprocess.run([*(OWN_PROC if userns_ok() else ()), BASH, "-c", script], capture_output=True, text=True, timeout=300)
            self.assertEqual((r.returncode, r.stdout.strip()), (0, "0"), r.stderr)


def awk_programs(text):
    """Every awk program in a bash text: single-quoted ones, and the
    double-quoted ones of an ssh command (their \\$ and \\" unescaped)."""
    progs = [m.group(1) for m in re.finditer(r"\bawk(?:\s+-v\s+\S+)*\s+'([^']*)'", text)]
    progs += [m.group(1).replace('\\$', '$').replace('\\"', '"')
              for m in re.finditer(r'\bawk(?:\s+-v\s+\S+)*\s+"((?:[^"\\]|\\.)*)"', text)]
    return progs


def top_level(stmt):
    """STMT with its string literals and parenthesized groups taken out."""
    stmt = re.sub(r'"(?:[^"\\]|\\.)*"', '""', stmt)
    while True:
        s = re.sub(r"\([^()]*\)", "", stmt)
        if s == stmt:
            return s
        stmt = s


class Awk(unittest.TestCase):
    """The awk programs, for the rescue's awk (rehearsal eight's said
    gawk's "awk: cmd. line:1: ... syntax error") and mawk, which takes a bare
    > in print's arguments as a redirection into a file in the cwd."""

    SWAPS_AFTER = re.search(r'echo "swaps after z\.sh: \$\(tail -n \+2 "\$PROC_SWAPS" \| awk \'([^\']*)\'\)"', TEXT)

    def test_swaps_after_zsh(self):
        self.assertTrue(self.SWAPS_AFTER, "no swaps-after-z.sh line")
        prog = self.SWAPS_AFTER.group(1)
        ran = 0
        for awk in ("mawk", "gawk"):
            path = shutil.which(awk)
            if not path:
                continue
            with tempfile.TemporaryDirectory() as cwd:
                for swaps, want in ((REH8_SWAPS, "/dm-4 (partition, priority -2); /dev/zram0 (partition, priority 100)"),
                                    (SWAPS_HEAD + ZRAM_LINE, "/dev/zram0 (partition, priority 100)"),
                                    (SWAPS_HEAD, "none")):
                    r = subprocess.run(f"tail -n +2 | {path} {shlex.quote(prog)}", shell=True, cwd=cwd,
                                       input=swaps, capture_output=True, text=True, timeout=30)
                    self.assertEqual((r.returncode, r.stdout, r.stderr), (0, want, ""), awk)
                self.assertEqual(os.listdir(cwd), [], f"{awk} wrote a file")
            ran += 1
        if not ran:
            self.skipTest("neither mawk nor gawk")

    def test_no_bare_redirect_or_ternary_in_print(self):
        # Every print and printf at its top level (strings and parenthesized
        # groups out) has no > or ?, but for an explicit "/dev/stderr".
        progs = awk_programs(TEXT) + awk_programs(QTEXT)
        self.assertGreater(len(progs), 10)
        for prog in progs:
            for m in re.finditer(r'\bprintf?\b((?:"(?:[^"\\]|\\.)*"|[^;{}\n"])*)', prog):
                args = m.group(1)
                if re.search(r'>\s*"/dev/stderr"\s*$', args):
                    continue
                self.assertNotRegex(top_level(args), r"[<>?|]", f"awk: {m.group(0)}")
        if not shutil.which("gawk"):
            return
        for prog in progs:
            r = subprocess.run(["gawk", "-o/dev/null", "--", prog], capture_output=True, text=True, timeout=30)
            self.assertEqual((r.returncode, r.stderr), (0, ""), prog)


# A stand-in for the rescue's systemd, zram-generator's units and the zram
# driver, as rehearsal nine's rescue has them (read from its squashfs
# layers; the generator run with ZRAM_GENERATOR_ROOT): dev-zram0.swap
# Requires= and After= systemd-zram-setup@zram0.service; the service
# BindsTo=dev-zram0.swap, its ExecStart sets zram0 up (refused, EBUSY, when
# zram0 is set up already: comp_algorithm and disksize can't change then),
# its ExecStop resets it (refused while zram0 is open: a swap on it, or
# udev's blkid right after a swapoff).  A swap unit goes inactive when its
# device leaves /proc/swaps, and the units BindsTo= it stop then.  systemctl
# mask and unmask reload systemd (unless NORELOAD), and a unit loaded masked
# takes no start job and has no dependencies of its own: its stop doesn't
# wait for its swapoff before the service's reset (rehearsal nine's lost
# race).  State in $ST: masks (unit files), loaded_masked (as loaded),
# active, failed, busy (zram0 held by udev); zram0's disksize in
# $SYS_BLOCK/zram0/disksize.
SYSTEMD_MODEL = r'''
inswaps() { awk -v d="$1" '$1 == d { f = 1 } END { exit !f }' "$PROC_SWAPS"; }
has() { grep -qxF -- "$2" "$ST/$1"; }
put() { has "$1" "$2" || echo "$2" >>"$ST/$1"; }
del() { grep -vxF -- "$2" "$ST/$1" >"$ST/tmp" || true; mv "$ST/tmp" "$ST/$1"; }
add() { printf '%s partition 1 0 %s\n' "$1" "$2" >>"$PROC_SWAPS"; }
dev_of() { local d=${1%.swap}; echo "/${d//-//}"; }
svc_of() { case $1 in dev-zram*.swap) local n=${1#dev-}; echo "systemd-zram-setup@${n%.swap}.service" ;; esac; }
size() { cat "$SYS_BLOCK/$1/disksize"; }
svc_stop() {
    has active "$1" || return 0
    del active "$1"
    local n=${1#systemd-zram-setup@}; n=${n%.service}
    if inswaps "/dev/$n" || [ -e "$ST/busy" ]; then echo "reset $n refused" >>"$LOG"; put failed "$1"
    else echo 0 >"$SYS_BLOCK/$n/disksize"; fi
}
svc_start() {
    local n=${1#systemd-zram-setup@}; n=${n%.service}
    if [ "$(size "$n")" != 0 ]; then echo "setup $n refused" >>"$LOG"; put failed "$1"; return 1; fi
    echo 4114612224 >"$SYS_BLOCK/$n/disksize"; del failed "$1"; put active "$1"
}
notice() {
    local u s
    for u in $(cat "$ST/active"); do
        case $u in *.swap) if ! inswaps "$(dev_of "$u")"; then del active "$u"; s=$(svc_of "$u"); [ -z "$s" ] || svc_stop "$s"; fi ;; esac
    done
}
kswapoff() { grep -v "^$1 " "$PROC_SWAPS" >"$ST/tmp" || true; mv "$ST/tmp" "$PROC_SWAPS"; [ -z "${UDEV_RACE-}" ] || : >"$ST/busy"; }
swapoff() { echo "swapoff $*" >>"$LOG"; [ -z "${SWAPOFF_FAIL-}" ] || return 1; kswapoff "$1"; notice; }
swapon() { echo "swapon $*" >>"$LOG"; if [ "$1" = -p ]; then add "$3" "$2"; else add "$1" -9; fi; }
reload() { cp "$ST/masks" "$ST/loaded_masked"; }
udevadm() { echo "udevadm $*" >>"$LOG"; [ -n "${ZRAM_HELD-}" ] || rm -f "$ST/busy"; }
zramctl() {
    echo "zramctl $*" >>"$LOG"
    [ "$1" = --reset ] || return 1
    if inswaps "$2" || [ -e "$ST/busy" ]; then echo "zramctl: $2: failed to reset: Device or resource busy" >&2; return 1; fi
    echo 0 >"$SYS_BLOCK/${2#/dev/}/disksize"
}
sleep() { echo "sleep $*" >>"$LOG"; }
systemd-escape() { [ "$1 $2" = '-p --suffix=swap' ] || return 1; local p=${3#/}; printf '%s.swap\n' "${p//\//-}"; }
systemctl() {
    [ "$1" = show ] || echo "systemctl $*" >>"$LOG"
    [ "$1" != "${FAIL-}" ] || return 1
    local s d p
    case $1 in
    show)
        [ "$3" = --value ] || return 1
        case $2 in
        --property=ActiveState) if has active "$4"; then echo active; elif has failed "$4"; then echo failed; else echo inactive; fi ;;
        --property=BoundBy) svc_of "$4"; [ -n "$(svc_of "$4")" ] || echo ;;
        --property=LoadState) if has loaded_masked "$4"; then echo masked; else echo loaded; fi ;;
        *) return 1 ;;
        esac ;;
    mask|unmask)
        [ "$2 $3" = '--runtime --quiet' ] || return 1
        if [ "$1" = mask ]; then put masks "$4"; else del masks "$4"; fi
        [ -n "${NORELOAD-}" ] || reload ;;
    daemon-reload) reload ;;
    reset-failed) del failed "$2" ;;
    stop)
        case $2 in
        *.swap)
            s=$(svc_of "$2")
            if has loaded_masked "$2" && [ -n "$s" ]; then svc_stop "$s"; fi
            kswapoff "$(dev_of "$2")"; notice ;;
        *) svc_stop "$2" ;;
        esac ;;
    start)
        if has loaded_masked "$2"; then echo "Failed to start $2: Unit $2 is masked." >&2; return 1; fi
        case $2 in
        *.swap)
            s=$(svc_of "$2"); d=$(dev_of "$2")
            if [ -n "$s" ] && ! has active "$s"; then
                svc_start "$s" || { echo "A dependency job for $2 failed. See 'journalctl -xe' for details." >&2; return 1; }
            fi
            if [ -n "$s" ] && [ "$(size "${d#/dev/}")" = 0 ]; then echo "Job for $2 failed: read swap header failed." >&2; return 1; fi
            p=${PRIO_ON_START:-$(awk -v d="$d" '$1 == d { print $5 }' "$BEFORE")}
            add "$d" "$p"; put active "$2" ;;
        *) svc_start "$2" ;;
        esac ;;
    *) return 1 ;;
    esac
}
'''
SVC = "systemd-zram-setup@zram0.service"


class HostSwaps(unittest.TestCase):
    """The rescue's own swaps, off while z.sh runs and on again after, as
    they were, against SYSTEMD_MODEL.  linuxlite-bootstrap.sh's first
    rehearsal found that a swapoff of zram-generator's zram0 makes systemd
    stop the setup service (BindsTo=), which resets the device.  Rehearsal
    six's fstab had "/dev/zram0 none swap defaults,pri=100": a live session
    has no swap of its own.  Rehearsal eight's had zram0 again: the rescue's
    systemd started the stopped unit during z.sh, so it is masked for the
    runtime until it comes back.  Rehearsal nine's systemctl stop of the
    masked unit left zram0 set up (the reset raced the swapoff), and its
    start failed ("A dependency job for dev-zram0.swap failed")."""

    def run_sh(self, before, body, units=(), now=None, env=""):
        """before: /proc/swaps when the swaps go off (and, unless NOW, the
        live one); UNITS: the active swap units (a dev-zram*.swap with its
        setup service active and zram set up).  Returns rc, stdout, stderr,
        the commands run, the state after (/proc/swaps's swaps and priorities, the active
        units, zram0's disksize)."""
        t = Path(tempfile.mkdtemp(prefix="oky-swaps-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "before").write_text(before)
        (t / "now").write_text(before if now is None else now)
        (t / "log").write_text("")
        st = t / "st"
        st.mkdir()
        for f in ("masks", "loaded_masked", "failed"):
            (st / f).write_text("")
        active = list(units) + [SVC for u in units if u.startswith("dev-zram")]
        (st / "active").write_text("".join(u + "\n" for u in active))
        (t / "sys" / "zram0").mkdir(parents=True)
        (t / "sys" / "zram0" / "disksize").write_text("4114612224\n" if "dev-zram0.swap" in units else "0\n")
        script = ("set -euo pipefail\nHOST_SWAPS=()\nHOST_SWAPS_FAILED=\n"
                  + "".join(function(f) for f in ("die", "swap_unit", "unit_active", "zram_set_up", "zram_reset",
                                                  "host_swaps_off", "host_swaps_back"))
                  + f"LOG={t}/log\nPROC_SWAPS={t}/now\nBEFORE={t}/before\nST={st}\nSYS_BLOCK={t}/sys\n{env}\n"
                  + SYSTEMD_MODEL + body.replace("BEFORE", f"{t}/before"))
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        state = ([f"{x.split()[0]} {x.split()[4]}" for x in (t / "now").read_text().splitlines()[1:]], sorted((st / "active").read_text().split()),
                 (t / "sys" / "zram0" / "disksize").read_text().strip())
        return r.returncode, r.stdout, r.stderr, (t / "log").read_text().splitlines(), state

    def swaps(self, *entries):
        return SWAPS_HEAD + "".join(f"{d:<40}partition\t4018552\t\t0\t\t{p}\n" for d, p in entries)

    ZRAM = SWAPS_HEAD + ZRAM_LINE
    MASK = "systemctl mask --runtime --quiet dev-zram0.swap"
    UNMASK = "systemctl unmask --runtime --quiet dev-zram0.swap"
    OFF = [MASK, "swapoff /dev/zram0", f"systemctl stop {SVC}"]
    BACK = [UNMASK, f"systemctl reset-failed {SVC}", "systemctl start dev-zram0.swap"]
    AS_BEFORE = (["/dev/zram0 100"], ["dev-zram0.swap", SVC], "4114612224")
    ON_AGAIN = f"the rescue's swap /dev/zram0 is on again (priority 100, dev-zram0.swap active, {SVC} active)"

    def test_model_fails_rehearsal_nines_order(self):
        # The stand-in does what rehearsal nine's rescue did with the old
        # order (mask, systemctl stop, unmask, systemctl start): the reset
        # refused, zram0 still set up, the setup refused, the start failed.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, (
            "systemctl mask --runtime --quiet dev-zram0.swap\nsystemctl stop dev-zram0.swap\n"
            "systemctl unmask --runtime --quiet dev-zram0.swap\nsystemctl start dev-zram0.swap || echo FAILED\n"),
            units=["dev-zram0.swap"])
        self.assertEqual((rc, out), (0, "FAILED\n"), err)
        self.assertIn("A dependency job for dev-zram0.swap failed.", err)
        self.assertIn("reset zram0 refused", cmds)
        self.assertIn("setup zram0 refused", cmds)
        self.assertEqual(state, ([], [], "4114612224"))
        # Unmasked, as rehearsal eight's: the swapoff first, then the reset.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, "systemctl stop dev-zram0.swap\nsystemctl start dev-zram0.swap\n",
                                                units=["dev-zram0.swap"])
        self.assertEqual((rc, err, state), (0, "", self.AS_BEFORE))

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_zram_off_and_back_as_before(self):
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, (
            'host_swaps_off BEFORE\nprintf "<%s>\\n" "${HOST_SWAPS[@]}"\n'
            'echo "during: $(tail -n +2 "$PROC_SWAPS" | wc -l) $(cat "$ST/active" | wc -l) $(cat "$SYS_BLOCK/zram0/disksize")"\n'
            'host_swaps_back\necho "left: ${#HOST_SWAPS[@]} failed: ${HOST_SWAPS_FAILED:-no}"\n'), units=["dev-zram0.swap"])
        self.assertEqual(rc, 0, err)
        self.assertEqual(err, "")
        # Masked first (nothing can start it after), the swap off by the
        # kernel's swapoff, then its setup service stopped (its reset after
        # the swapoff); unmasked, the service's state cleared, the unit
        # started (the service sets zram0 up anew, the unit's swapon).
        self.assertEqual(cmds, self.OFF + self.BACK)
        self.assertEqual(out.splitlines(), [
            f"the rescue's swap /dev/zram0 is off while z.sh runs (priority 100, dev-zram0.swap masked for the runtime, "
            f"{SVC} stopped): a live session has none",
            f"</dev/zram0 100 dev-zram0.swap {SVC}>", "during: 0 0 0", self.ON_AGAIN, "left: 0 failed: no"])
        self.assertEqual(state, self.AS_BEFORE)

    def test_a_reset_that_didnt_take_is_done_again(self):
        # udev's blkid holds zram0 for a moment after the swapoff: the
        # service's reset is refused, zram0 stays set up.  host_swaps_back
        # resets it (after udevadm settle) before the start.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, "host_swaps_off BEFORE\nhost_swaps_back\n",
                                                units=["dev-zram0.swap"], env="UDEV_RACE=1")
        self.assertEqual((rc, err), (0, ""))
        # (The refused reset is the BindsTo= stop's, as systemd sees the swapoff.)
        self.assertEqual(cmds, [self.MASK, "swapoff /dev/zram0", "reset zram0 refused", f"systemctl stop {SVC}",
                                self.UNMASK, f"systemctl reset-failed {SVC}",
                                           "udevadm settle --timeout=10", "zramctl --reset /dev/zram0",
                                           "systemctl start dev-zram0.swap"])
        self.assertIn("the rescue's /dev/zram0 was still set up", out)
        self.assertEqual(out.splitlines()[-1], self.ON_AGAIN)
        self.assertEqual(state, self.AS_BEFORE)

    def test_a_reset_refused_throughout_is_loud(self):
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, (
            "host_swaps_off BEFORE\nhost_swaps_back\necho \"done ${HOST_SWAPS_FAILED:-no}\"\n"),
            units=["dev-zram0.swap"], env="UDEV_RACE=1 ZRAM_HELD=1")
        self.assertEqual((rc, out.splitlines()[-1]), (0, "done 1"), err)
        self.assertEqual(cmds.count("zramctl --reset /dev/zram0"), 5)
        self.assertIn("!!! couldn't reset the rescue's /dev/zram0 (zramctl --reset)", err)
        self.assertIn("A dependency job for dev-zram0.swap failed.", err)
        self.assertIn(f"!!! the rescue's swap /dev/zram0 isn't on again, dev-zram0.swap isn't active, {SVC} isn't active",
                      err)

    def test_a_pull_during_zsh_is_refused(self):
        # What started it during rehearsal eight's z.sh (a start job reaching
        # dev-zram0.swap) gets "Unit is masked"; zram0 stays off until
        # host_swaps_back, and isn't reported as having come back.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, (
            "host_swaps_off BEFORE\nsystemctl start dev-zram0.swap 2>/dev/null && echo STARTED || echo REFUSED\n"
            'test "$(tail -n +2 "$PROC_SWAPS")" = "" && echo OFF\nhost_swaps_back\n'), units=["dev-zram0.swap"])
        self.assertEqual((rc, err), (0, ""))
        self.assertEqual(out.splitlines()[1:], ["REFUSED", "OFF", self.ON_AGAIN])
        self.assertEqual(cmds, self.OFF + ["systemctl start dev-zram0.swap"] + self.BACK)
        self.assertEqual(state, self.AS_BEFORE)

    def test_the_trap_brings_it_back(self):
        # A failure while z.sh runs: the EXIT trap (cleanup's host_swaps_back)
        # puts it back; a second host_swaps_back does nothing.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, "trap 'host_swaps_back; host_swaps_back' EXIT\n"
                                                "host_swaps_off BEFORE\nexit 3\n", units=["dev-zram0.swap"])
        self.assertEqual((rc, err), (3, ""))
        self.assertEqual(cmds, self.OFF + self.BACK)
        self.assertEqual(out.splitlines()[-1], self.ON_AGAIN)
        self.assertEqual(state, self.AS_BEFORE)

    def test_an_unmask_without_reload(self):
        # systemctl unmask reloads systemd; should it not have, the unit
        # still reads masked, and host_swaps_back reloads.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, "host_swaps_off BEFORE\nNORELOAD=1\nhost_swaps_back\n",
                                                units=["dev-zram0.swap"])
        self.assertEqual((rc, err), (0, ""))
        self.assertEqual(cmds, self.OFF + [self.UNMASK, "systemctl daemon-reload"] + self.BACK[1:])
        self.assertEqual(state, self.AS_BEFORE)

    def test_bare_swaps_by_swapoff_and_swapon(self):
        before = self.swaps(("/dev/sdb2", 5), ("/swapfile", -2))
        rc, out, err, cmds, state = self.run_sh(before, "host_swaps_off BEFORE\nhost_swaps_back\n")
        self.assertEqual((rc, err), (0, ""))
        self.assertEqual(cmds, ["swapoff /dev/sdb2", "swapoff /swapfile", "swapon -p 5 /dev/sdb2", "swapon /swapfile"])
        self.assertEqual(out.splitlines()[-2:], ["the rescue's swap /dev/sdb2 is on again (priority 5)",
                                                 "the rescue's swap /swapfile is on again (priority -9)"])

    def test_a_unit_with_nothing_bound(self):
        # An fstab swap's unit: off by swapoff, nothing else stopped; back by
        # its unit, no reset.
        rc, out, err, cmds, state = self.run_sh(self.swaps(("/dev/sdb2", 5)), "host_swaps_off BEFORE\nhost_swaps_back\n",
                                                units=["dev-sdb2.swap"])
        self.assertEqual((rc, err), (0, ""))
        self.assertEqual(cmds, ["systemctl mask --runtime --quiet dev-sdb2.swap", "swapoff /dev/sdb2",
                                "systemctl unmask --runtime --quiet dev-sdb2.swap", "systemctl start dev-sdb2.swap"])
        self.assertEqual(out.splitlines()[-1], "the rescue's swap /dev/sdb2 is on again (priority 5, dev-sdb2.swap active)")
        self.assertEqual(state[:2], (["/dev/sdb2 5"], ["dev-sdb2.swap"]))

    def test_none(self):
        rc, out, err, cmds, _ = self.run_sh(SWAPS_HEAD, "host_swaps_off BEFORE\nhost_swaps_back\necho done\n")
        self.assertEqual((rc, out, err, cmds), (0, "done\n", "", []))

    def test_came_back_during_zsh_is_said(self):
        # On again before host_swaps_back (its unit and service started by
        # something past the mask): said loudly, unmasked, not started twice.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, (
            "host_swaps_off BEFORE\nadd /dev/zram0 100; put active dev-zram0.swap; put active " + SVC + "\n"
            "host_swaps_back\necho \"failed: ${HOST_SWAPS_FAILED:-no}\"\n"), units=["dev-zram0.swap"])
        self.assertEqual(rc, 0, err)
        self.assertEqual(cmds, self.OFF + [self.UNMASK])
        self.assertIn("!!! the rescue's swap /dev/zram0 was on again before it was turned back on", err)
        self.assertEqual(out.splitlines()[-1], "failed: no")

    def test_back_is_loud_and_marks_the_run(self):
        body = "host_swaps_off BEFORE\nhost_swaps_back\necho \"done ${HOST_SWAPS_FAILED:-no}\"\n"
        rc, out, err, _, _ = self.run_sh(self.ZRAM, body, units=["dev-zram0.swap"], env="FAIL=start")
        self.assertEqual((rc, out.splitlines()[-1]), (0, "done 1"), err)
        self.assertIn("!!! couldn't start dev-zram0.swap (/dev/zram0) again", err)
        self.assertIn("!!! the rescue's swap /dev/zram0 isn't on again", err)
        rc, out, err, _, _ = self.run_sh(self.ZRAM, body, units=["dev-zram0.swap"], env="PRIO_ON_START=50")
        self.assertEqual((rc, out.splitlines()[-1]), (0, "done 1"), err)
        self.assertIn("!!! the rescue's swap /dev/zram0 is on again with priority 50, not 100", err)
        # An unmask that fails: said, the reload doesn't help, the start is
        # refused and said too.
        rc, out, err, cmds, _ = self.run_sh(self.ZRAM, body, units=["dev-zram0.swap"], env="FAIL=unmask")
        self.assertEqual((rc, out.splitlines()[-1]), (0, "done 1"), err)
        self.assertIn("!!! couldn't unmask dev-zram0.swap (/dev/zram0): masked until the rescue reboots", err)
        self.assertIn("systemctl daemon-reload", cmds)
        self.assertIn("!!! the rescue's swap /dev/zram0 isn't on again", err)

    def test_off_stops_when_a_swap_stays_on(self):
        # The swapoff fails: unmasked again, nothing else stopped, the
        # bootstrap stops.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, "host_swaps_off BEFORE\necho past\n",
                                                units=["dev-zram0.swap"], env="SWAPOFF_FAIL=1")
        self.assertEqual(rc, 1)
        self.assertNotIn("past", out)
        self.assertIn("couldn't turn the rescue's swap /dev/zram0 (dev-zram0.swap) off", err)
        self.assertEqual(cmds, [self.MASK, "swapoff /dev/zram0", self.UNMASK])
        self.assertEqual(state, self.AS_BEFORE)
        # The mask fails: nothing touched, the bootstrap stops.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, "host_swaps_off BEFORE\necho past\n",
                                                units=["dev-zram0.swap"], env="FAIL=mask")
        self.assertEqual(rc, 1)
        self.assertIn("couldn't mask the rescue's swap unit dev-zram0.swap (/dev/zram0) for z.sh", err)
        self.assertEqual(cmds, [self.MASK])
        self.assertEqual(state, self.AS_BEFORE)

    def test_a_failed_stop_of_the_service_only_warns(self):
        # The swap is off (what z.sh needs); the service's own stop, which
        # systemd's BindsTo= has done already, failing is said.
        rc, out, err, cmds, state = self.run_sh(self.ZRAM, "host_swaps_off BEFORE\nhost_swaps_back\n",
                                                units=["dev-zram0.swap"], env="FAIL=stop")
        self.assertEqual(rc, 0, err)
        self.assertIn(f"!!! couldn't stop {SVC}, bound to the rescue's swap /dev/zram0", err)
        self.assertEqual(state, self.AS_BEFORE)

    def test_around_zsh_and_by_the_trap(self):
        # Off after the erase, right before z.sh (the disk has no swap then);
        # back once z.sh's leftovers are stopped, before its exit is judged;
        # and by the EXIT trap.
        self.assertEqual(TEXT.count('host_swaps_off "$PROC_SWAPS"'), 1)
        off = TEXT.index('\nhost_swaps_off "$PROC_SWAPS"\n')
        z = TEXT.index('\nlive_pivot bash -c "cd $SCRIPTS && exec bash z.sh"')
        self.assertLess(TEXT.index('step "erasing $DISK'), off)
        self.assertLess(off, z)
        after = TEXT[z:]
        self.assertLess(after.index("\nstop_procs\n"), after.index("\nhost_swaps_back\n"))
        self.assertLess(after.index("\nhost_swaps_back\n"), after.index("if [[ $rc != 0 || ! -e $L/tmp/z-finished-install ]]"))
        self.assertLess(after.index("\nclose_swap\n"), after.index('step "facts"'))
        self.assertIn("host_swaps_back", function("cleanup"))
        self.assertEqual(pinned("PROC_SWAPS"), "/proc/swaps")
        # The mask for the runtime only (gone at the rescue's next boot); no
        # systemctl stop of a masked swap unit (rehearsal nine).
        off_fn = function("host_swaps_off")
        self.assertIn('systemctl mask --runtime --quiet "$u"', off_fn)
        self.assertNotIn('systemctl stop "$u"', off_fn)
        self.assertLess(off_fn.index('systemctl mask --runtime'), off_fn.index('swapoff "$s"'))
        self.assertLess(off_fn.index('swapoff "$s"'), off_fn.index('systemctl stop "$x"'))
        self.assertIn('systemctl unmask --runtime --quiet "$u"', function("host_swaps_back"))
        # zramctl is the rescue's (util-linux), udevadm a required tool.
        self.assertIn(" udevadm ", TEXT[TEXT.index("for t in lsblk"):].split("\n", 1)[0])

    def test_a_good_install_stays_one(self):
        # A swap not back as it was: the install's line is printed all the
        # same, then the exit is 3; the EXIT trap's run of host_swaps_back
        # makes a clean exit 3 too.
        end = TEXT[TEXT.index("\necho BKO-OPENKYLIN-INSTALL-OK\n"):]
        self.assertIn("if [[ -n $HOST_SWAPS_FAILED ]]; then", end)
        self.assertIn("    exit 3\n", end)
        self.assertEqual(TEXT.count("echo BKO-OPENKYLIN-INSTALL-OK"), 1)
        self.assertRegex(TEXT, r"(?m)^HOST_SWAPS_FAILED=$")
        cl = function("cleanup")
        self.assertLess(cl.index("host_swaps_back"), cl.index("[[ -z ${HOST_SWAPS_FAILED:-} || $rc != 0 ]] || exit 3"))

    def test_rehearsal_checks_them(self):
        # Read before the bootstrap and after it, compared: the rescue's
        # zram0 back with its priority, no swap of the disk left on.
        before = QTEXT.index('swaps >"$W/swaps-before.txt"')
        run = QTEXT.index("bash $P/openkylin-bootstrap.sh $SERIAL")
        after = QTEXT.index('swaps >"$W/swaps-after.txt"')
        line = next(x for x in QTEXT.splitlines() if x.startswith('check "the rescue\'s swaps are as before the bootstrap'))
        self.assertLess(before, run)
        self.assertLess(run, after)
        self.assertLess(after, QTEXT.index(line))
        self.assertIn("swaps-after.txt", QTEXT[QTEXT.index(line):].split("\n", 2)[1])


# A user, mount and PID namespace with a /proc of its own.  in_chroot_procs
# runs readlink once or twice for every process in /proc: with the 600 of
# Bigfoot, a scan took 6 to 8 s at load 28, and test_leftovers' four, with
# the rest of the self-test beside them, more than its 60 s (2026-12-27).
# Here /proc has the test's own processes only, whatever else runs.  And
# all of them end with it, at the time limit too (--kill-child).
OWN_PROC = ("unshare", "-rm", "--propagation", "private", "--pid", "--fork", "--kill-child", "--mount-proc")


def userns_ok():
    """Whether an unprivileged user may make OWN_PROC's namespaces and
    pivot_root in them here (Linux with unprivileged user namespaces), by
    busybox's applet as live_pivot does."""
    sbin = os.environ.get("PATH", "") + ":/usr/sbin:/sbin"
    if not (shutil.which("unshare", path=sbin) and shutil.which("busybox", path=sbin) and shutil.which("chroot", path=sbin)):
        return False
    applets = subprocess.run([shutil.which("busybox", path=sbin), "--list"], capture_output=True, text=True).stdout
    if "pivot_root" not in applets.split():
        return False
    # An overlay too (the live root is one): Linux 5.11 and later.
    probe = ('d=$(mktemp -d) && mkdir "$d/l" "$d/u" "$d/w" "$d/m" && '
             'mount -t overlay o -o "lowerdir=$d/l,upperdir=$d/u,workdir=$d/w" "$d/m"; r=$?; umount "$d/m" 2>/dev/null; '
             'rm -rf "$d"; exit $r')
    return subprocess.run([*OWN_PROC, "sh", "-c", probe], capture_output=True, timeout=30).returncode == 0


LIVE_SETUP = r'''
set -euo pipefail
B=$1; W=$B/w; L=$W/live; PIVOT_OLD=/run/bko-pivot
mkdir -p "$W"; mount -t tmpfs w "$W"; mkdir -p "$W"/{lower,upper,work,live}
mount -t overlay overlay -o "lowerdir=$W/lower,upperdir=$W/upper,workdir=$W/work" "$L"
mkdir -p "$L"/{usr,dev,proc,run,tmp,new/usr,new/dev,new/proc}
for d in bin lib lib64 sbin; do ln -s usr/$d "$L/$d"; ln -s usr/$d "$L/new/$d"; done
mount --rbind /usr "$L/usr"; mount --rbind /dev "$L/dev"; mount --rbind /proc "$L/proc"
mount -t tmpfs run "$L/run"
echo live-root >"$L/marker"
# The installer's chroot of its new root, /dev and /proc bound in; an fd
# opened on the live root's /dev, read from there.
NEW='mount --rbind /usr /new/usr; mount --rbind /dev /new/dev; mount --rbind /proc /new/proc; exec 5</dev/null; chroot /new /bin/sh -c "echo fd \$(readlink /proc/self/fd/5)"'
'''


class LivePivot(unittest.TestCase):
    """z.sh runs in a mount namespace whose root is the live root
    (live_pivot), not in a chroot of it.  The kernel prints a path outside
    the reader's root from its namespace's root (d_path, as much for an
    fd's /proc/PID/fd link as for a swap's /proc/swaps line): an fd opened
    on the live root's /dev and read from a chroot below it (genfstab in the
    new root) says /dev/null after live_pivot, and the rescue's long path
    after a chroot (rehearsal six: /run/bko-openkylin/live/dev/dm-4 in
    fstab) or unshare --root (a chroot too).  In an unprivileged user
    namespace, with a tmpfs live root.  The pivot is busybox's applet, as on
    the rescue, which has no pivot_root command (rehearsal seven): a
    pivot_root first on PATH fails if anything calls it."""

    def run_ns(self, body):
        if not userns_ok():
            self.skipTest("no unprivileged user and mount namespaces, or no busybox pivot_root, here")
        with tempfile.TemporaryDirectory() as d, tempfile.TemporaryDirectory() as shim:
            fake = Path(shim) / "pivot_root"
            fake.write_text("#!/bin/sh\necho 'pivot_root command called: the rescue has none' >&2\nexit 127\n")
            fake.chmod(0o755)
            script = LIVE_SETUP + function("live_pivot") + body
            r = subprocess.run([*OWN_PROC, "env",
                                f"PATH={shim}:/usr/sbin:/usr/bin:/sbin:/bin", BASH, "-c", script, "bash", d],
                               capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.splitlines()

    def test_root_is_the_live_root(self):
        out = self.run_ns('live_pivot bash -c \'cat /marker; readlink /proc/self/ns/mnt; '
                          'cut -d " " -f 2 /proc/self/mounts | grep -c "^$0" || true; ls -A /run; echo "pwd $PWD"; env | sort; '
                          'sed -n "s/^[^ ]* [^ ]* [^ ]* \\([^ ]*\\) \\/ .* - \\([^ ]*\\) .*/root-mount \\1 \\2/p" /proc/self/mountinfo; '
                          'echo "self-root $(readlink /proc/self/root)"\' "$W"\n'
                          'cat "$W/z-ns"\n')
        self.assertEqual(out[0], "live-root")
        # The namespace's real root: the mount at its "/" is the live root's
        # overlay, whole (its own root, not a subtree as a bind or chroot
        # would show), and a process's root reads "/" (not the rescue's
        # path to it).
        self.assertIn("root-mount / overlay", out)
        self.assertEqual([x for x in out if x.startswith("root-mount ")], ["root-mount / overlay"])
        self.assertIn("self-root /", out)
        # Its namespace's id, where in_chroot_procs reads it.
        self.assertRegex(out[1], r"^mnt:\[\d+\]$")
        self.assertEqual(out[1], out[-1])
        # Nothing of the rescue's tree mounted (not even /run/bko-openkylin),
        # the rescue's root gone from the live /run.
        self.assertEqual(out[2], "0")
        self.assertNotIn("bko-pivot", out)
        self.assertIn("pwd /", out)
        # The environment live gives.
        self.assertIn("LC_ALL=C.UTF-8", out)
        self.assertIn("HOME=/root", out)

    def test_paths_the_kernel_prints(self):
        out = self.run_ns('live_pivot sh -c "$NEW"\nchroot "$L" /bin/sh -c "$NEW"\n'
                          'unshare --mount --propagation private --root "$L" /bin/sh -c "$NEW"\n')
        self.assertEqual(out[0], "fd /dev/null")
        # A chroot, and unshare --root (a chroot in a new namespace): the
        # rescue's long path, as rehearsal six's fstab had.
        for line in out[1:]:
            self.assertTrue(line.startswith("fd /") and line.endswith("/w/live/dev/null"), line)
        self.assertEqual(len(out), 3)

    def test_exit_status(self):
        self.assertEqual(self.run_ns('rc=0; live_pivot sh -c "exit 7" || rc=$?; echo "rc $rc"\n'), ["rc 7"])

    def test_leftovers_found_and_stopped(self):
        # What z.sh leaves running is in its namespace, whose root reads "/"
        # from outside: found by the namespace's id and its overlay root,
        # stopped; nothing else is: not this shell, nor a process in another
        # mount namespace, nor one whose root can't be read (a zombie, as
        # others' processes are to m), which mustn't end the scan either.
        # (The sleeps never end by themselves: only stop_procs, or the end of
        # the PID namespace, ends them.)
        out = self.run_ns(function("in_chroot_procs") + function("stop_procs")
                          + 'unshare --mount sleep infinity >/dev/null 2>&1 &\nother=$!\n'
                            '(sh -c \'until [ "$(cat /proc/$PPID/comm)" = sleep ]; do sleep 0.05; done\' & echo $! >"$W/zombie"\n'
                            ' exec sleep infinity) >/dev/null 2>&1 &\nparent=$!\n'
                            'until [[ -s $W/zombie ]] && z=$(cat "$W/zombie") && [[ $(cut -d " " -f 3 "/proc/$z/stat") == Z ]]; do sleep 0.05; done\n'
                            'live_pivot sh -c "sleep infinity >/dev/null 2>&1 & echo \\$! >/tmp/pid"\n'
                            'pid=$(cat "$L/tmp/pid")\necho "found $(in_chroot_procs | paste -sd " " -) want $pid"\n'
                            'readlink /proc/$pid/root\nstop_procs\n'
                            # A signal sent is not yet a process gone, on a busy machine.
                            'for _ in $(seq 200); do kill -0 $pid 2>/dev/null || break; sleep 0.1; done\n'
                            'if kill -0 $pid 2>/dev/null; then echo alive; else echo gone; fi\n'
                            'echo "left $(in_chroot_procs | wc -l)"\n'
                            'kill -0 $other $parent $z && echo "others alive"\n')
        found, want = out[0].split(" want ")
        self.assertEqual(found, f"found {want}")
        self.assertEqual(out[1], "/")
        self.assertEqual(out[2], "stopping 1 processes left in the live root: sleep")
        self.assertEqual(out[3:], ["gone", "left 0", "others alive"])


# --- --layout custom (docs/design/openkylin-custom.md) -------------------------------

class CustomPins(unittest.TestCase):
    def test_constants(self):
        self.assertEqual(int(pinned("SRV_MIB")), 8192)
        self.assertEqual(pinned("CUSTOM_PARTS"), """'"efi;boot;root;backup;data;srv;swap;"'""")
        self.assertEqual(pinned("CUSTOM_EFI"), """'"fs=fat32;mount=/boot/efi;size=default;"'""")
        self.assertEqual(pinned("CUSTOM_BOOT"), """'"fs=ext4;mount=/boot;size=default;"'""")
        self.assertEqual(pinned("CUSTOM_ROOT"), """'"fs=xfs;mount=/;size=default;"'""")
        self.assertEqual(pinned("CUSTOM_BACKUP"), """'"fs=ext4;mount=/backup;size=default;"'""")
        self.assertEqual(pinned("CUSTOM_DATA"), """'"fs=btrfs;mount=/data;size=default;"'""")
        self.assertEqual(pinned("CUSTOM_SRV"), """'"fs=ext4;mount=/srv;size=8192;"'""")
        self.assertEqual(pinned("CUSTOM_SWAP"), """'"fs=linux-swap;mount=[swap];size=default;"'""")
        self.assertIn(f"size={pinned('SRV_MIB')};", pinned("CUSTOM_SRV"))
        self.assertEqual((pinned("PT_ESP"), pinned("PT_LINUX"), pinned("PT_SWAP")),
                         ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "0fc63daf-8483-4772-8e79-3d69d8477de4",
                          "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f"))

    def test_installer_reads_them(self):
        # The custom scripts' own parsing (autopart-efi-custom.sh,
        # 10partition-efi-custom, 13mount-target-custom): get_value's value,
        # quotes dropped, ; made |, then fs=, mount= and size= cut out.  The
        # list names the entries in order, swap last (parted's 100%).
        parse = r'''
v=$(echo "$1" | sed 's/\"//g'); v=${v//;/|}
fs=$(echo ${v#*fs=}); fs=$(echo ${fs%%|*})
mount=$(echo ${v#*mount=}); mount=$(echo ${mount%%|*})
size=$(echo ${v#*size=}); size=$(echo ${size%%|*})
echo "$fs $mount $size"
'''
        want = {"EFI": "fat32 /boot/efi default", "BOOT": "ext4 /boot default", "ROOT": "xfs / default",
                "BACKUP": "ext4 /backup default", "DATA": "btrfs /data default", "SRV": "ext4 /srv 8192",
                "SWAP": "linux-swap [swap] default"}
        for name, got in want.items():
            value = pinned(f"CUSTOM_{name}")[1:-1]
            # In an empty directory: the unquoted [swap] is also a glob, and a
            # file named s, w, a or p where the tests run would match it.
            with tempfile.TemporaryDirectory() as d:
                r = subprocess.run([BASH, "-c", parse, "parse", value], cwd=d, capture_output=True, text=True,
                                   timeout=30)
            self.assertEqual(r.stdout, got + "\n", name)
        parts = pinned("CUSTOM_PARTS")[2:-2].rstrip(";").split(";")
        self.assertEqual(parts, ["efi", "boot", "root", "backup", "data", "srv", "swap"])
        # Each a name 13mount-target-custom greps (^custom-NAME=) and a label
        # ext4 takes (16 bytes).
        for p in parts:
            self.assertRegex(p, r"^[a-z0-9]{1,16}$")


class CustomLayout(Base):
    def layout(self, mib, mem_kb, srv=8192):
        rc, out, _ = self.sh(f"custom_layout_mib {mib} {mem_kb} {srv}")
        return rc, [int(x) for x in out.split()]

    @staticmethod
    def reference(real, ram, srv):
        """autopart-efi-custom.sh's arithmetic, in Python."""
        backup = min(max(real // 9, 16384), 102400)
        swap = min(ram * 12 // 1024 // 10, 64000)
        free = real - 512 - 2048 - backup - srv - swap
        root = free * 6 // 10
        if root < 16384:
            root = 16384
        elif root > 102400:
            root = 102400 if free >= 204800 else free * 5 // 10
        else:
            root = free * 5 // 10
        if free - root < 0:
            return None
        return [512, 2048, root, backup, free - root, srv, swap]

    def test_a100(self):
        rc, got = self.layout(A100_MIB, 15900000)
        self.assertEqual(rc, 0)
        self.assertEqual(got, [512, 2048, 102400, 54265, 302337, 8192, 18632])

    def test_rehearsal_256g(self):
        # The QEMU rehearsal's disk: root in the A100's capped branch.
        rc, got = self.layout(256 * 1024, 8140000)
        self.assertEqual(rc, 0)
        self.assertEqual(got, [512, 2048, 102400, 29127, 110326, 8192, 9539])

    def test_96g_middle_range_half(self):
        # 60% of 61629 is in the middle range: the custom script gives half.
        rc, got = self.layout(96 * 1024, 8140000)
        self.assertEqual(rc, 0)
        self.assertEqual(got[2], 30814)
        self.assertEqual(got[4], 30815)

    def test_rules(self):
        # The 16384 floor.
        rc, got = self.layout(61511, 8000000)
        self.assertEqual((rc, got[2], got[4]), (0, 16384, 61511 - 512 - 2048 - 16384 - 8192 - 9375 - 16384))
        # Free under 204800 with 60% over 102400: half.
        rc, got = self.layout(230000, 8000000)
        free = 230000 - 512 - 2048 - 25555 - 8192 - 9375
        self.assertEqual((rc, got[2], got[4]), (0, free // 2, free - free // 2))
        # A disk too small: less than nothing after root.
        self.assertNotEqual(self.layout(30000, 8000000)[0], 0)
        self.assertNotEqual(self.layout(50000, 8000000)[0], 0)
        # Backup and swap at their caps.
        rc, got = self.layout(2000000, 60000000)
        self.assertEqual((got[3], got[6]), (102400, 64000))

    def test_against_the_reference(self):
        cases = [(A100_MIB, 15900000), (262144, 8140000), (98304, 8140000), (61511, 8000000), (230000, 8000000),
                 (60000, 4000000), (500000, 32000000), (1000000, 8000000), (153000, 16000000)]
        for real, ram in cases:
            rc, got = self.layout(real, ram)
            want = self.reference(real, ram, 8192)
            if want is None:
                self.assertNotEqual(rc, 0, (real, ram))
                continue
            self.assertEqual(got, want, (real, ram))
            # Every MiB of the disk is given out (laid out, the ESP's extra
            # MiB and the 1 MiB start come off the swap partition at the end).
            self.assertEqual(sum(got), real, (real, ram))


def custom_rows(sector, disk, sizes, flags="boot, esp"):
    """10partition-efi-custom's table as parted -m prints it: SIZES the
    requested MiB (efi boot root backup data srv), the ESP one more, the
    swap partition to parted's 100%."""
    m = 1048576 // sector
    last = disk - 2 - 16384 // sector
    end = (last + 1) // m * m - 1
    efi, boot, root, backup, data, srv = sizes
    rows, at = [], m
    for i, (z, nm, fs) in enumerate(zip((efi + 1, boot, root, backup, data, srv),
                                        ("EFI", "boot", "SYSROOT", "backup", "data", "srv"),
                                        ("fat32", "ext4", "xfs", "ext4", "btrfs", "ext4")), 1):
        rows.append((i, at, at + z * m - 1, fs, nm, flags if i == 1 else ""))
        at += z * m
    rows.append((7, at, end, "linux-swap(v1)", "logical", "swap"))
    return rows


A100_CUSTOM = (512, 2048, 102400, 54265, 302337, 8192)
REH_CUSTOM = (512, 2048, 102400, 29127, 110326, 8192)


class TableCustom(Base):
    def ok_table(self, sector, sizes, text):
        return self.ok(f"table_ok_custom {sector} " + " ".join(map(str, sizes)), text)

    def test_a100(self):
        disk = 1000215216
        rows = custom_rows(512, disk, A100_CUSTOM)
        # The design's table: p1 2048-1052671, p6 to 962060287, p7 to 1000214527.
        self.assertEqual(rows[0][1:3], (2048, 1052671))
        self.assertEqual(rows[2][1:3], (5246976, 214962175))
        self.assertEqual(rows[5][2], 962060287)
        self.assertEqual(rows[6][1:3], (962060288, 1000214527))
        self.assertEqual((rows[6][2] - rows[6][1] + 1) // 2048, 18630)
        self.assertTrue(self.ok_table(512, A100_CUSTOM, parted_m(512, disk, rows)))
        # The flags as parted may print them.
        for flags in ("esp", "boot, esp", "esp, boot"):
            self.assertTrue(self.ok_table(512, A100_CUSTOM, parted_m(512, disk, custom_rows(512, disk, A100_CUSTOM, flags))), flags)

    def test_rehearsal_disks(self):
        # 256 GiB at 512 and 4096-byte sectors: p7 9536 MiB.
        for sector, disk in ((512, 536870912), (4096, 67108864)):
            rows = custom_rows(sector, disk, REH_CUSTOM)
            m = 1048576 // sector
            self.assertEqual((rows[6][2] - rows[6][1] + 1) // m, 9536)
            self.assertTrue(self.ok_table(sector, REH_CUSTOM, parted_m(sector, disk, rows)), sector)
        for disk in (976773168, 250069680, 122880033):
            sizes = (512, 2048, 16384, 16384, 10000, 8192)
            self.assertTrue(self.ok_table(512, sizes, parted_m(512, disk, custom_rows(512, disk, sizes))), disk)

    def test_wrong(self):
        for sector, disk, sizes in ((512, 1000215216, A100_CUSTOM), (512, 536870912, REH_CUSTOM), (4096, 67108864, REH_CUSTOM)):
            rows = custom_rows(sector, disk, sizes)
            m = 1048576 // sector

            def changed(i, **kw):
                r = list(rows)
                n, st, en, fs, nm, fl = r[i]
                r[i] = (n, kw.get("st", st), kw.get("en", en), fs, kw.get("nm", nm), kw.get("fl", fl))
                return parted_m(sector, disk, r)
            bad = [changed(2, st=rows[2][1] + 1), changed(2, st=rows[2][1] - 1), changed(3, en=rows[3][2] - m),
                   changed(3, en=rows[3][2] + 1), changed(0, st=2 * m), changed(0, en=513 * m - 1),
                   changed(6, en=rows[6][2] + 1), changed(6, en=rows[6][2] - 1), changed(6, en=rows[6][2] - m),
                   changed(6, nm="swap"), changed(2, nm="ROOT"), changed(5, nm="SRV"), changed(0, fl=""),
                   changed(0, fl="boot"), changed(0, fl="no_esp"),
                   parted_m(sector, disk, rows[:6]),
                   parted_m(sector, disk, rows + [(8, rows[6][2] + 1, rows[6][2] + m, "", "x", "")]),
                   # The default layout's three partitions.
                   parted_m(sector, disk, Table.rows(self, sector, disk))]
            for text in bad:
                self.assertFalse(self.ok_table(sector, sizes, text), text)
        # Another layout's sizes read against the A100's table.
        rows = custom_rows(512, 1000215216, A100_CUSTOM)
        self.assertFalse(self.ok_table(512, REH_CUSTOM, parted_m(512, 1000215216, rows)))
        # And the default layout's check refuses the custom table.
        self.assertFalse(self.ok("table_ok 512", parted_m(512, 1000215216, rows)))


SEED_CUSTOM = SEED.replace("[custompartition]\ndisk-custom=false\n", """[custompartition]

# a comment the seed has
disk-custom=false
format-disk=true
kos-start=1
kos-end=0
custom-partitions="efi;boot;root;backup;data;swap;"
custom-XXX="fs=***;mount=***;size=***;"
custom-efi="fs=fat32;mount=/boot/efi;size=default;"
custom-boot="fs=ext4;mount=/boot;size=default;"
custom-root="fs=ext4;mount=/;size=default;"
custom-backup="fs=ext4;mount=/backup;size=default;"
custom-data="fs=ext4;mount=/data;size=default;"
custom-swap="fs=linux-swap;mount=[swap];size=default;"
bootloader=/dev/sda ATA ST1000DM003-1SB1
partitions="/boot/efi:/dev/sda1;/:/dev/sda7;linux-swap:/dev/sda5;"
""")


class ConfigCustom(Base):
    ARGS = "/dev/nvme0n1 a100 bko en_US Europe/Paris"

    def cfg(self, pw=b"pwpwpwpwpw1234", key=None, layout="custom", seed=SEED_CUSTOM):
        p = self.tmp(pw)
        k = key or "/nonexistent/disk-passphrase"
        return self.out(f"gui_cfg {p} {k} {self.ARGS.split()[0]} a100 bko en_US Europe/Paris {layout}", seed)

    def keys_ok(self, cfg, layout="custom"):
        return self.sh(f"cfg_keys_ok {self.ARGS} {layout}", cfg)

    def test_gui_edits(self):
        self.assertIn("[custompartition]\ndisk-custom=false\n", SEED)
        cfg = self.cfg()
        lines = cfg.splitlines()
        # [Encrypty]: no encryption, the seed's placeholder left; TPMEncrypt added.
        self.assertEqual(lines[:5], ["[Encrypty]", "TPMEncrypt=false", "encrypty=false", "encryptyPWD=@ByteArray(qwer1234)", "lvm=false"])
        want = ["automatic-installation=1", "devpath=/dev/nvme0n1", "factory-backup=0", "hostname=a100", "username=bko",
                "password=@ByteArray(pwpwpwpwpw1234)", "autologin=0", "language=en_US", "timezone=Europe/Paris",
                "data-customize-size=false", "enable-swapfile=false", "data-device=", "data-unformat=false", "oem-config=false",
                "disk-custom=true", "format-disk=true", "kos-start=1", "kos-end=0",
                'custom-partitions="efi;boot;root;backup;data;srv;swap;"',
                'custom-efi="fs=fat32;mount=/boot/efi;size=default;"', 'custom-boot="fs=ext4;mount=/boot;size=default;"',
                'custom-root="fs=xfs;mount=/;size=default;"', 'custom-backup="fs=ext4;mount=/backup;size=default;"',
                'custom-data="fs=btrfs;mount=/data;size=default;"', 'custom-srv="fs=ext4;mount=/srv;size=8192;"',
                'custom-swap="fs=linux-swap;mount=[swap];size=default;"']
        for kv in want:
            self.assertEqual(lines.count(kv), 1, kv)
        for k in ("encrypty", "encryptyPWD", "TPMEncrypt", "disk-custom", "custom-root", "custom-srv", "password", "kos-end"):
            self.assertEqual(len([l for l in lines if l.startswith(k + "=")]), 1, k)
        # custom-srv (not in the seed) right after the section's header; the
        # others in place; what the GUI doesn't write, and comments, kept.
        self.assertEqual(lines.index('custom-srv="fs=ext4;mount=/srv;size=8192;"'), lines.index("[custompartition]") + 1)
        self.assertLess(lines.index("disk-custom=true"), lines.index('custom-root="fs=xfs;mount=/;size=default;"'))
        for kv in ('custom-XXX="fs=***;mount=***;size=***;"', "# a comment the seed has", "bootloader=/dev/sda ATA ST1000DM003-1SB1"):
            self.assertIn(kv, lines)
        self.assertNotIn("virtual-machine", cfg)
        self.assertNotIn("disk-root", cfg)
        rc, _, err = self.keys_ok(cfg)
        self.assertEqual(rc, 0, err)

    def test_key_file_never_read(self):
        # A missing key file is no matter; a real one's bytes go nowhere.
        k = self.tmp(b"secretpassphrase1")
        cfg = self.cfg(key=k)
        self.assertNotIn("secretpassphrase1", cfg)
        self.assertEqual(cfg, self.cfg())
        self.assertIn('[[ $lay != custom ]] || set -- "$1" /dev/null "${@:3}"', function("gui_cfg"))

    def test_keys_check_refuses(self):
        cfg = self.cfg()
        for old, new in (("kos-end=0", "kos-end=0\ndisk-root=102400"), ("kos-end=0", "kos-end=0\ndisk-root="),
                         ("data-device=", "data-device=/dev/sdb"), ("kos-end=0", "kos-end=1024"),
                         ('custom-srv="fs=ext4;mount=/srv;size=8192;"\n', ""),
                         ('custom-root="fs=xfs;', 'custom-root="fs=ext4;'), ("encrypty=false", "encrypty=true"),
                         ("kos-end=0", "kos-end=0\nparted-num=3"), ("reboot=1", "reboot=1\nvirtual-machine=true"),
                         ("encryptyPWD=@ByteArray(qwer1234)", "encryptyPWD=@ByteArray(abcdefgh12)"),
                         ("encryptyPWD=@ByteArray(qwer1234)", "encryptyPWD=@ByteArray(qwer1234)\nencryptyPWD=@ByteArray(qwer1234)"),
                         ("kos-end=0", "kos-end=0\nparted-efi=1"), ("kos-end=0", "kos-end=0\nparted-boot=2"),
                         ("kos-end=0", "kos-end=0\ndisk-data=1"), ("kos-end=0", "kos-end=0\ndisk-swap=1"),
                         ("disk-custom=true", "disk-custom=false"), ("format-disk=true", "format-disk=false"),
                         ("kos-start=1", "kos-start=100"), ("lvm=false", "lvm=true"), ("data-unformat=false", "data-unformat=true"),
                         ("enable-swapfile=false", "enable-swapfile=true"), ("oem-config=false", "oem-config=true"),
                         ("password=@ByteArray(pwpwpwpwpw1234)", "password=@ByteArray()"),
                         ("password=@ByteArray(pwpwpwpwpw1234)", "password=pwpwpwpwpw1234"),
                         ("hostname=a100", "hostname=a100\nhostname=x")):
            self.assertIn(old, cfg, old)
            rc, _, err = self.keys_ok(cfg.replace(old, new, 1))
            self.assertNotEqual(rc, 0, new)
            self.assertIn("wrong or missing", err)
        # The seed's placeholder may go (11zz-bko-scrub deletes it).
        rc, _, err = self.keys_ok(cfg.replace("encryptyPWD=@ByteArray(qwer1234)\n", ""))
        self.assertEqual(rc, 0, err)

    def test_default_layout_unchanged(self):
        # The default layout on the full seed: [custompartition] as the seed
        # has it, and its check refuses disk-custom=true (the custom config).
        k = self.tmp(b"abcdefgh12")
        cfg = self.cfg(key=k, layout="default")
        self.assertIn("encryptyPWD=@ByteArray(abcdefgh12)", cfg)
        self.assertIn("disk-custom=false", cfg)
        self.assertIn('custom-root="fs=ext4;mount=/;size=default;"', cfg)
        self.assertNotIn("custom-srv", cfg)
        self.assertEqual(self.keys_ok(cfg, "default")[0], 0)
        self.assertEqual(self.sh(f"cfg_keys_ok {self.ARGS}", cfg)[0], 0)
        rc, _, err = self.keys_ok(self.cfg(), "default")
        self.assertNotEqual(rc, 0)
        rc, _, err = self.keys_ok(cfg.replace("disk-custom=false", "disk-custom=true"), "default")
        self.assertNotEqual(rc, 0)
        self.assertIn("disk-custom", err)
        # Without the argument, as before --layout came: default.
        self.assertEqual(self.out(f"gui_cfg {self.tmp(b'pwpwpwpwpw1234')} {k} /dev/nvme0n1 a100 bko en_US Europe/Paris", SEED_CUSTOM), cfg)
        # A custom config's check needs the custom pins (none empty).
        rc, _, err = self.sh("unset CUSTOM_SRV\n" + f"cfg_keys_ok {self.ARGS} custom", self.cfg())
        self.assertNotEqual(rc, 0)


XFS_OPTS = "rw,relatime,attr2,inode64,logbufs=8,logbsize=32k,noquota"
VFAT_OPTS = "rw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro"


class FstabCustom(Base):
    # p3, p2, p1, p4, p6, p7, p5's UUIDs (fstab_ok_custom's order).
    UUIDS = ("0f6c1f6e-6a0e-4c43-9d55-1d7b8a1c2e01", "5d2c7a8b-1e3f-4a5b-8c9d-0e1f2a3b4c02", "A1B2-C3D4",
             "7e8f9a0b-1c2d-4e3f-a4b5-c6d7e8f9a003", "2b3c4d5e-6f70-4a81-92a3-b4c5d6e7f806",
             "3c4d5e6f-7a8b-4c9d-8e0f-1a2b3c4d5e04", "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c05")

    def fstab(self, drop=(), **over):
        """27generate-fstab's file as a live session writes it for the custom
        layout (genfstab -p -U /sysroot's lines, 26zz-bko-srv's /srv among
        them, then the /data line and the binds).  OVER: a target's line
        (source, type, options, pass) changed; DROP: targets left out."""
        root, boot, esp, backup, srv, swap, data = self.UUIDS
        head = ("# /etc/fstab: static file system information.\n#\n"
                "%-15s %-15s %-7s %-15s %-7s %s\n" % ("# <file system>", "<mount point>", "<type>", "<options>", "<dump>", "<pass>"))
        mounts = {"/": ("/dev/nvme0n1p3 LABEL=SYSROOT", f"UUID={root}", "xfs", XFS_OPTS, "0 1"),
                  "/boot": ("/dev/nvme0n1p2 LABEL=SYSBOOT", f"UUID={boot}", "ext4", "rw,relatime", "0 0"),
                  "/boot/efi": ("/dev/nvme0n1p1 LABEL=ESP", f"UUID={esp}", "vfat", VFAT_OPTS, "0 0"),
                  "/backup": ("/dev/nvme0n1p4 LABEL=KYLIN-BACKUP", f"UUID={backup}", "ext4", "noauto", "0 0"),
                  "/srv": ("/dev/nvme0n1p6 LABEL=srv", f"UUID={srv}", "ext4", "rw,relatime", "0 0"),
                  "none": ("/dev/nvme0n1p7 LABEL=SWAP", f"UUID={swap}", "swap", "defaults", "0 0"),
                  "/data": (None, f"UUID={data}", "none", "rw,relatime", "0 0"),
                  "/home": (None, "/data/home", "none", "defaults,bind", "0 0"),
                  "/root": (None, "/data/root", "none", "defaults,bind", "0 0")}
        body = ""
        for target, (comment, src, fs, opts, pas) in mounts.items():
            if target in drop:
                continue
            src, fs, opts, pas = over.get(target, (src, fs, opts, pas))
            if comment:
                body += f"# {comment}\n" + "%-20s" % src + "".join("\t%-10s" % x for x in (target, fs, opts)) + f"\t{pas}\n\n"
            else:
                body += f"{src}     \t{target}     \t{fs}     \t{opts}     \t{pas}\n"
        return head + body

    def ok_fstab(self, text, uuids=None):
        return self.ok("fstab_ok_custom " + " ".join(shlex.quote(u) for u in (self.UUIDS if uuids is None else uuids)), text)

    def test_good(self):
        good = self.fstab()
        self.assertTrue(self.ok_fstab(good))
        flat = "".join(" ".join(l.split()) + "\n" for l in good.splitlines() if l and not l.startswith("#"))
        self.assertEqual(len(flat.splitlines()), 9)
        self.assertTrue(self.ok_fstab(flat))
        # XFS's options as the kernel shows them aren't pinned.
        self.assertTrue(self.ok_fstab(self.fstab(**{"/": (f"UUID={self.UUIDS[0]}", "xfs", "rw,relatime", "0 1")})))

    def test_refused(self):
        root, boot, esp, backup, srv, swap, data = self.UUIDS
        bad = [self.fstab(drop=("/srv",)), self.fstab(drop=("/home",)), self.fstab(drop=("/root",)),
               self.fstab(drop=("none",)), self.fstab(drop=("/backup",)), self.fstab(drop=("/data",)),
               self.fstab(**{"/srv": ("/dev/nvme0n1p6", "ext4", "rw,relatime", "0 0")}),
               self.fstab(**{"/srv": (f"UUID={srv}", "ext4", "rw,relatime", "0 2")}),
               self.fstab(**{"/srv": (f"UUID={srv}", "ext4", "defaults", "0 0")}),
               self.fstab(**{"/data": ("UUID=", "none", "rw,relatime", "0 0")}),
               self.fstab() + "/dev/zram0          \tnone      \tswap      \tdefaults,pri=100\t0 0\n",
               self.fstab(**{"none": ("/dev/nvme0n1p7", "swap", "defaults", "0 0")}),
               self.fstab(**{"/backup": (f"UUID={backup}", "ext4", "rw,relatime", "0 0")}),
               self.fstab(**{"/": (f"UUID={root}", "xfs", XFS_OPTS, "0 0")}),
               self.fstab(**{"/": (f"UUID={root}", "ext4", "rw,relatime", "0 1")}),
               self.fstab(**{"/data": (f"UUID={data}", "btrfs", "rw,relatime", "0 0")}),
               self.fstab(**{"/": ("/dev/nvme0n1p3", "xfs", XFS_OPTS, "0 1")}),
               self.fstab(**{"/boot": (f"UUID={root}", "ext4", "rw,relatime", "0 0")}),
               self.fstab() + "tmpfs /tmp tmpfs defaults 0 0\n",
               self.fstab() + "/data/root     \t/root     \tnone     \tdefaults,bind     \t0 0\n"]
        for text in bad:
            self.assertFalse(self.ok_fstab(text), text)
        # An empty UUID given (blkid found none), or one missing.
        self.assertFalse(self.ok_fstab(self.fstab(**{"/data": ("UUID=", "none", "rw,relatime", "0 0")}), self.UUIDS[:6] + ("",)))
        self.assertFalse(self.ok_fstab(self.fstab(), self.UUIDS[:6]))
        # The default layout's check refuses it, and this one the default's.
        self.assertFalse(self.ok("fstab_ok " + " ".join(Tabs.UUIDS), self.fstab()))
        self.assertFalse(self.ok("fstab_ok_custom " + " ".join(Tabs.UUIDS + ("x",)), Tabs.live_fstab()))

    def test_call(self):
        # The UUIDs in fstab_ok_custom's order: p3 p2 p1 p4 p6 p7 p5.
        self.assertIn('    for n in 3 2 1 4 6 7 5; do\n        uuids+=("$(blkid -o value -s UUID "$(part "$n")" || true)")', TEXT)
        self.assertIn('    fstab_ok_custom "${uuids[@]}" <"$C/etc/fstab" ||', TEXT)


SRV_PARTS = ("/dev/nvme0n1 \n/dev/nvme0n1p1 EFI\n/dev/nvme0n1p2 boot\n/dev/nvme0n1p3 SYSROOT\n/dev/nvme0n1p4 backup\n"
             "/dev/nvme0n1p5 data\n/dev/nvme0n1p6 srv\n/dev/nvme0n1p7 logical\n")
LSBLK_SRV_STUB = """#!/bin/bash
echo "lsblk $*" >>"$STUB_LOG"
case "$1 $2" in
    "-rno PATH,PARTLABEL") [ "$3" = /dev/nvme0n1 ] && cat "$STUB_PARTS" ;;
    "-dno FSTYPE") echo "$STUB_FSTYPE" ;;
    "-dno LABEL") echo "$STUB_LABEL" ;;
    *) exit 9 ;;
esac
"""
MOUNTPOINT_STUB = """#!/bin/bash
echo "mountpoint $*" >>"$STUB_LOG"
[ "$1" = -q ] || exit 9
case " $STUB_MOUNTED " in *" $2 "*) exit 0 ;; esac
exit 1
"""


class JobSrv(Base):
    """in_chroot/26zz-bko-srv, sourced as run_scripts_dir does under the
    installer's set -e, with lsblk, mountpoint and mount stubbed and
    /sysroot a directory here."""

    def run_srv(self, parts=SRV_PARTS, fstype="ext4", label="srv", mounted=("sysroot",), srv_dir=True):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        (d / "bin").mkdir()
        for name, code in (("lsblk", LSBLK_SRV_STUB), ("mountpoint", MOUNTPOINT_STUB),
                           ("mount", '#!/bin/bash\necho "mount $*" >>"$STUB_LOG"\n')):
            (d / "bin" / name).write_text(code)
            (d / "bin" / name).chmod(0o755)
        (d / "sysroot").mkdir()
        if srv_dir:
            (d / "sysroot" / "srv").mkdir()
        (d / "parts").write_text(parts)
        (d / "log").write_text("")
        job = d / "26zz-bko-srv"
        job.write_text(self.out("job_srv").replace("/sysroot", f"{d}/sysroot"))
        env = {**os.environ, "PATH": f"{d}/bin:{os.environ['PATH']}", "STUB_LOG": str(d / "log"),
               "STUB_PARTS": str(d / "parts"), "STUB_FSTYPE": fstype, "STUB_LABEL": label,
               "STUB_MOUNTED": " ".join(f"{d}/{m}" for m in mounted)}
        r = subprocess.run([BASH, "-c", 'set -e\nget_value() { [ "$1" = devpath ] && echo /dev/nvme0n1; }\n'
                            f". {job}\necho ${{bko_dev-unset}}"], capture_output=True, text=True, timeout=30, env=env)
        return r.returncode, r.stdout, (d / "log").read_text().splitlines(), d

    def test_mounts_p6(self):
        rc, out, log, d = self.run_srv()
        self.assertEqual(rc, 0, log)
        self.assertEqual(out, "unset\n")
        self.assertEqual(log[0], "lsblk -rno PATH,PARTLABEL /dev/nvme0n1")
        self.assertEqual(log[-1], f"mount /dev/nvme0n1p6 {d}/sysroot/srv")
        self.assertEqual([x for x in log if x.startswith("mount ")], [f"mount /dev/nvme0n1p6 {d}/sysroot/srv"])

    def test_refusals_before_the_mount(self):
        for kw in ({"parts": SRV_PARTS.replace(" srv\n", " other\n")},
                   {"parts": SRV_PARTS + "/dev/nvme0n1p8 srv\n"},
                   {"parts": ""},
                   {"label": "data"}, {"label": ""}, {"fstype": "xfs"}, {"fstype": ""},
                   {"mounted": ("sysroot", "sysroot/srv")}, {"mounted": ()}, {"srv_dir": False}):
            rc, out, log, _ = self.run_srv(**kw)
            self.assertNotEqual(rc, 0, kw)
            self.assertNotIn("unset", out, kw)
            self.assertFalse([x for x in log if x.startswith("mount ")], kw)

    def test_text(self):
        job = self.out("job_srv")
        self.assertEqual(subprocess.run([BASH, "-n"], input=job, capture_output=True, text=True).returncode, 0)
        self.assertIn('lsblk -rno PATH,PARTLABEL "$(get_value devpath)"', job)
        self.assertIn('mount "$bko_dev" /sysroot/srv', job)
        # set -e stops at a failed test only when it is a command of its own:
        # never inside an && list but last, nor negated.
        code = [l for l in job.splitlines() if l and not l.startswith("#")]
        self.assertFalse([l for l in code if "&&" in l or l.startswith("!") or " ! " in l], code)
        self.assertNotRegex(job, r"\|\| *true|\(\s*\n")
        self.assertNotIn("passphrase", job)

    def test_placement(self):
        jobs = ["22zz-bko-scrub", "26zz-bko-srv", "98zz-bko-backshot1"]
        got = sorted(IN_CHROOT + jobs, key=lambda s: s.encode())
        listing = "".join(n + "\n" for n in got)
        i = got.index("26zz-bko-srv")
        self.assertEqual(got[i - 2:i + 2], ["21setup-user", "22zz-bko-scrub", "26zz-bko-srv", "27generate-fstab"])
        self.assertTrue(self.ok("job_placed 21setup-user 22zz-bko-scrub 26zz-bko-srv", listing))
        self.assertTrue(self.ok("job_placed 22zz-bko-scrub 26zz-bko-srv 27generate-fstab", listing))
        self.assertFalse(self.ok("job_placed 21setup-user 22zz-bko-scrub 27generate-fstab", listing))
        self.assertIn('job_srv >"$L$SCRIPTS/in_chroot/26zz-bko-srv"', TEXT)
        # The script's own checks, by layout.
        block = TEXT[TEXT.index("\nplaced=(") + 1:TEXT.index('\nfor x in "${placed[@]}"; do\n')]
        for layout, want in (("default", ["in_chroot 21setup-user 22zz-bko-scrub 27generate-fstab"]),
                             ("custom", ["in_chroot 21setup-user 22zz-bko-scrub 26zz-bko-srv",
                                         "in_chroot 22zz-bko-scrub 26zz-bko-srv 27generate-fstab"])):
            r = subprocess.run([BASH, "-c", f"LAYOUT={layout}\n{block}\nprintf '%s\\n' \"${{placed[@]}}\""],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stdout.splitlines(),
                             ["prepare 10partition-efi-custom 11zz-bko-scrub 12mkfs-log", "prepare 20setup-chroot 20zz-bko-udev 30mkfs-hw-sde"]
                             + want + ["in_chroot 97rsync-license 98zz-bko-backshot1 99remove-packages"], layout)


class CustomHelpers(Base):
    def test_size_keys(self):
        fn = function("size_keys")
        cfg = "devpath=/dev/nvme0n1\nefi-size=512\nboot-size=2048\nroot-size=102400\nbackup-size=54265\ndata-size=302337\nswap-size=18632\n"
        r = subprocess.run([BASH, "-c", fn + "size_keys"], input=cfg, capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "512 2048 102400 54265 302337 18632\n"))
        for bad in (cfg.replace("swap-size=18632\n", ""), cfg + "root-size=1\n", cfg.replace("data-size=302337", "data-size="),
                    cfg.replace("efi-size=512", "efi-size=default")):
            r = subprocess.run([BASH, "-c", fn + "size_keys"], input=bad, capture_output=True, text=True, timeout=30)
            self.assertNotEqual(r.returncode, 0, bad)
        self.assertIn('[[ $got == "$efi $boot $root $backup $data $swap" ]] ||', TEXT)

    def test_bls_initrd(self):
        fn = function("bls_initrd")
        with tempfile.TemporaryDirectory() as d:
            e = Path(d)
            csum = "0c11" + "a" * 60
            # Rehearsal twelve's entries: version 2 is the first deployment's.
            (e / "ostree-1-openkylin.conf").write_text(f"title openkylin\nversion 1\noptions ostree=/ostree/boot.0/openkylin/{csum}/1\n"
                                                       f"initrd /ostree/openkylin-{csum}/initramfs-old.img\n")
            (e / "ostree-2-openkylin.conf").write_text(f"title openkylin\nversion 2\noptions ostree=/ostree/boot.0/openkylin/{csum}/0\n"
                                                       f"initrd /ostree/openkylin-{csum}/initramfs-7.0.0-4-generic.img\n")
            r = subprocess.run([BASH, "-c", fn + f"bls_initrd {d}"], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stdout, f"/ostree/openkylin-{csum}/initramfs-7.0.0-4-generic.img\n")
            for f in e.iterdir():
                f.write_text(f.read_text().replace("version ", "x "))
            r = subprocess.run([BASH, "-c", fn + f"bls_initrd {d}"], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stdout, f"/ostree/openkylin-{csum}/initramfs-old.img\n")
            for f in e.iterdir():
                f.unlink()
            r = subprocess.run([BASH, "-c", "set -e\n" + fn + f"bls_initrd {d}"], capture_output=True, text=True, timeout=30)
            self.assertNotEqual(r.returncode, 0)

    @unittest.skipUnless(shutil.which("gawk"), "no gawk")
    def test_config_awk_programs_parse(self):
        # (Their -v lines run over two, which Awk's finder doesn't follow.)
        for name in ("gui_cfg", "cfg_keys_ok", "table_ok_custom", "fstab_ok_custom", "size_keys"):
            prog = re.search(r"'(.*)'", function(name), re.S).group(1)
            r = subprocess.run(["gawk", "-o/dev/null", "--", prog], capture_output=True, text=True, timeout=30)
            self.assertEqual((r.returncode, r.stderr), (0, ""), name)

    def test_af_alg_note(self):
        note = function("af_alg_note")
        for value, want in (("", "AF_ALG: no /proc/sys/crypto/af_alg_restrict "), ("1", "AF_ALG: af_alg_restrict 1: left alone"),
                            ("0", "AF_ALG: af_alg_restrict 0: left alone")):
            out = self.out(f"CIPHER={pinned('CIPHER')} LAYOUT=custom\n" + note + f"af_alg_note '{value}'")
            self.assertTrue(out.startswith(want), out)
            self.assertNotIn("set to 0", out)
            # The rehearsal's af_alg_logged reads it as the value it is.
            fn = function("af_alg_logged", QTEXT)
            with tempfile.NamedTemporaryFile("w", delete=False) as f:
                f.write(out)
            self.addCleanup(os.unlink, f.name)
            r = subprocess.run([BASH, "-c", fn + f'af_alg_logged "{value or "absent"}" {f.name}'])
            self.assertEqual(r.returncode, 0, out)


def layout_regions(text=TEXT):
    """The script's lines from "# --- Arguments" on, each with the layout
    whose run alone reaches it: "default" (in an "if [[ $LAYOUT == default
    ]]" or the col-0 else of a custom one), "custom", or "both"."""
    out, mode, depth = [], None, 0
    flip = {"default": "custom", "custom": "default"}
    for line in text[text.index("# --- Arguments"):].splitlines():
        if mode is None:
            m = re.fullmatch(r"if \[\[ \$LAYOUT == (default|custom) \]\]; then", line)
            if m:
                mode, depth = m.group(1), 0
                continue
            out.append((line, "both"))
            continue
        if line == "fi":
            if depth:
                depth -= 1
            else:
                mode = None
                continue
        elif line == "else" and depth == 0:
            mode = flip[mode]
            continue
        elif line.startswith("if ") and not re.search(r"\bfi$", line):
            depth += 1
        out.append((line, mode))
    return out


class LayoutStatic(unittest.TestCase):
    """Which layout's run reaches what: the custom one never relaxes
    AF_ALG, runs no SM4 check, and never reads the disk passphrase."""

    def code(self):
        return [(l, r) for l, r in layout_regions() if l.strip() and not l.lstrip().startswith("#")]

    def test_regions(self):
        regions = layout_regions()
        self.assertTrue([l for l, r in regions if r == "custom"])
        self.assertTrue([l for l, r in regions if r == "default"])
        # A custom part is indented, a default one at the column it had.
        for line, r in regions:
            if r == "custom" and line.strip():
                self.assertTrue(line.startswith("    "), line)

    def test_custom_never_relaxes_af_alg_nor_runs_sm4(self):
        for line, r in self.code():
            if re.search(r"^\s*af_alg_relax |\bsm4_use\b|\bkernel_sm4\b|\bsm4_generic\b|\balgif_skcipher\b|--test-passphrase", line):
                self.assertEqual(r, "default", line)
        self.assertEqual(len([l for l, r in self.code() if re.match(r"af_alg_relax ", l)]), 2)
        # z.sh runs in both, the custom run with nothing around it.
        z = [(l, r) for l, r in self.code() if 'exec bash z.sh"' in l and l.lstrip().startswith("live_pivot ")]
        self.assertEqual(sorted(r for _, r in z), ["custom", "default"])

    def test_custom_never_reads_the_disk_passphrase(self):
        for line, r in self.code():
            if "disk-passphrase" in line or 'check_passphrase "$KEY"' in line:
                self.assertEqual(r, "default", line)
        # $KEY: set only in the default run, empty in the custom one; read
        # in both only by the config (gui_cfg puts /dev/null in its place
        # for custom) and the secrets (only when set).
        self.assertIn(("    KEY=", "custom"), self.code())
        self.assertIn(("KEY=$KEYS/disk-passphrase", "default"), self.code())
        both = [l for l, r in self.code() if r == "both" and re.search(r'\$KEY\b|\$\{KEY', l)]
        self.assertEqual(both, ['(umask 077; gui_cfg "$PWFILE" "$KEY" "$DISK" "$HOST" "$USERNAME" "$LANGUAGE" "$TZONE" "$LAYOUT" \\',
                                '(umask 077; { [[ -z $KEY ]] || { cat "$KEY"; echo; }; cat "$PWFILE"; echo; } >"$W/secrets")'])

    def test_custom_preflight(self):
        custom = "\n".join(l for l, r in layout_regions() if r == "custom")
        self.assertIn("for m in loop squashfs overlay dm_mod xfs btrfs; do modprobe", custom)
        self.assertIn("for t in mkfs.xfs mkfs.btrfs lsinitramfs; do", custom)
        self.assertIn('job_srv >"$L$SCRIPTS/in_chroot/26zz-bko-srv"', custom)
        self.assertIn("table_ok_custom ", custom)
        self.assertIn('mount -t xfs -o ro "$(part 3)" "$RT"', custom)
        self.assertIn('mount -t btrfs -o ro "$(part 5)" "$C/data"', custom)
        self.assertIn('mount -o ro "$(part 6)" "$C/srv"', custom)
        self.assertIn("kernel/fs/xfs/xfs", custom)
        self.assertNotIn("af_alg", custom)
        # af_alg_restrict is read in both and checked unchanged at the end.
        both = "\n".join(l for l, r in layout_regions() if r == "both")
        self.assertIn('af_alg_note "$af_alg_restrict"', both)
        self.assertIn('[[ -z $af_alg_restrict || $(cat "$AF_ALG_SYSCTL") == "$af_alg_restrict" ]] ||', both)


class QemuCustom(unittest.TestCase):
    def tmpdir(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        return Path(d)

    def test_refused_before_anything_is_made(self):
        """LAYOUT=custom with GUEST_OUT (the openkylin-custom guest; the
        user's request, 2026-12-20) is no longer refused as such: it is
        held to GUEST_OUT's own refusals, before anything is made."""
        d = self.tmpdir()
        img = d / "img"
        img.write_bytes(b"x")
        (d / "vms" / "openkylin-custom").mkdir(parents=True)
        for env, want in (({"LAYOUT": "custom", "GUEST_OUT": f"{d}/vms/openkylin-custom"}, "exists already"),
                          ({"LAYOUT": "custom", "GUEST_OUT": f"{d}/vms/new", "TARGET_BUS": "nvme"}, "GUEST_OUT needs TARGET_BUS=virtio"),
                          ({"LAYOUT": "bogus"}, "LAYOUT=bogus: default or custom")):
            work = d / "work"
            r = subprocess.run([BASH, str(QEMU), str(img), str(img), str(work)], capture_output=True, text=True, timeout=30,
                               env={**os.environ, **env})
            self.assertNotEqual(r.returncode, 0, env)
            self.assertIn(want, r.stderr, env)
            self.assertFalse(work.exists(), env)
            self.assertFalse((d / "vms" / "new").exists(), env)
        self.assertNotIn("GUEST_OUT with LAYOUT=custom", QTEXT)

    def test_guest_out_custom_gets_past_the_refusals(self):
        """LAYOUT=custom GUEST_OUT=NEW on virtio (its default then) passes the
        refusals: the run goes on to WORK_DIR (here it stops at the missing
        inputs, after making WORK_DIR, never NEW)."""
        d = self.tmpdir()
        work = d / "work"
        r = subprocess.run([BASH, str(QEMU), str(d / "no-img"), str(d / "no-iso"), str(work)], capture_output=True,
                           text=True, timeout=30,
                           env={**os.environ, "LAYOUT": "custom", "GUEST_OUT": f"{d}/vms/openkylin-custom"})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"no {d}/no-img or {d}/no-iso", r.stderr)
        self.assertTrue(work.is_dir())
        self.assertFalse((d / "vms").exists())

    def test_guest_out_custom_flow(self):
        """With GUEST_OUT the custom run boots the disk alone with nothing
        typed, skips bs1-adopt, and ends in the guest's folder, not the
        custom rehearsal's early PASS."""
        self.assertIn('if [[ -n $GUEST_OUT && $LAYOUT == custom ]]; then\n'
                      '        echo "== openkylin: the disk alone (HoltTest\'s guest, ${GUEST_MEM} MiB), from NVRAM, nothing typed (no LUKS volume)"\n'
                      '        vm openkylin\n', QTEXT)
        self.assertIn("[[ $LAYOUT == custom ]] || typer openkylin 30 ", QTEXT)
        end = QTEXT.index("if [[ $LAYOUT == custom && -z $GUEST_OUT ]]; then\n    if ((${#fails[@]})); then")
        guest = QTEXT.index("if ((${#fails[@]} == 0)) && [[ -n $GUEST_OUT ]]; then\n    # HoltTest's guest")
        self.assertLess(end, guest)
        self.assertIn('guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"', QTEXT[guest:])
        # The custom checks of the installed system run for the guest too.
        self.assertIn("        if [[ $LAYOUT == custom ]]; then\n            custom_booted openkylin\n", QTEXT)
        cb = function("custom_booted", QTEXT)
        self.assertIn("if [[ $TARGET_BUS == virtio ]]; then", cb)
        self.assertIn("virtio_blk is in that initramfs (MODULES=dep took the disk's) or built into the kernel", cb)

    def test_virtio_blk_check(self):
        """custom_booted's virtio_blk check: in the booted initramfs's
        listing, or in modules.builtin; neither fails."""
        cb = function("custom_booted", QTEXT)
        line = cb[cb.index('sh -c "grep -qE'):]
        line = line[:line.index("\n")]
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        for initrd, builtin, want in (("usr/lib/modules/7.0.0-1-generic/kernel/drivers/block/virtio_blk.ko.zst\n", "", 0),
                                      ("lib/modules/k/kernel/drivers/block/virtio_blk.ko\n", "", 0),
                                      ("kernel/fs/xfs/xfs.ko.zst\n", "kernel/drivers/block/virtio_blk.ko\n", 0),
                                      ("kernel/fs/xfs/xfs.ko.zst\n", "", 1),
                                      ("kernel/drivers/block/virtio_blk_extra.ko\n", "", 1)):
            (d / "n-initrd-list.txt").write_text(initrd)
            (d / "n-builtin-virtio.txt").write_text(builtin)
            r = subprocess.run([BASH, "-c", f"W={d} n=n\n{line}"], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, want, (initrd, builtin, r.stderr))

    def test_size(self):
        block = QTEXT[QTEXT.index("LAYOUT=${LAYOUT:-default}"):QTEXT.index("[[ $LAYOUT != custom ]] || SIZE=256G\n")]
        self.assertIn("\nSIZE=96G ", QTEXT)
        for layout, want in (("default", "96G"), ("custom", "256G"), ("", "96G")):
            r = subprocess.run([BASH, "-c", 'die() { echo "$*" >&2; exit 1; }\nSIZE=96G\n' + block
                                + "[[ $LAYOUT != custom ]] || SIZE=256G\necho $SIZE"],
                               capture_output=True, text=True, timeout=30, env={**os.environ, "LAYOUT": layout})
            self.assertEqual(r.stdout, want + "\n", layout)

    def test_bootstrap_command_line(self):
        start = QTEXT.index("if [[ $LAYOUT == custom ]]; then\n    ON_TIMEOUT=7200 on backotter")
        block = QTEXT[start:QTEXT.index("\nfi\n", start) + 4]
        for layout in ("default", "custom"):
            r = subprocess.run([BASH, "-c", 'on() { echo "$@"; }\nP=/p ISO=/x/o.iso SERIAL=BKOOKYTEST KD=/k HOST=okytest W=/tmp\n'
                                f"LAYOUT={layout}\n" + block.replace('>"$W/bootstrap.log" 2>&1', "")],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            line = r.stdout.strip()
            if layout == "custom":
                self.assertIn("bash /p/openkylin-bootstrap.sh --layout custom BKOOKYTEST /p/o.iso /k okytest", line)
            else:
                self.assertIn("bash /p/openkylin-bootstrap.sh BKOOKYTEST /p/o.iso /k okytest", line)
                self.assertNotIn("--layout", line)
        self.assertEqual(QTEXT.count("--layout custom $SERIAL"), 1)

    def test_no_passphrase_typer_or_luks_boots(self):
        self.assertIn("if [[ $LAYOUT == default ]]; then\nPASS=$K/disk-passphrase\n", QTEXT)
        self.assertIn('KEYFILES+=" disk-passphrase"\nfi\n', QTEXT)
        self.assertIn("for f in $KEYFILES; do put", QTEXT)
        self.assertIn("[[ $LAYOUT == custom ]] || typer openkylin 30 ", QTEXT)
        # The custom run ends after the openkylin boot: no drive, nodrive or guest.
        end = QTEXT.index("if [[ $LAYOUT == custom && -z $GUEST_OUT ]]; then\n    if ((${#fails[@]})); then")
        self.assertLess(QTEXT.index("vm openkylin drive\n"), end)
        for later in ("== openkylin-drive", "== openkylin-nodrive", "== guest: $GUEST_OUT"):
            self.assertLess(end, QTEXT.index(later))
        self.assertIn("if [[ $LAYOUT == custom ]]; then adopt_custom; else adopt; fi", QTEXT)
        self.assertIn("            custom_booted openkylin\n", QTEXT)
        self.assertIn('check "no dm device on the disk (nothing but the disk and its partitions)"', QTEXT)
        self.assertIn("'^AF_ALG: af_alg_restrict [0-9]+ -> 0 '", QTEXT)

    def test_want_parts_and_checks(self):
        r = subprocess.run([BASH, "-c", function("want_parts", QTEXT) + "want_parts nvme0n1p; want_parts vda"],
                           capture_output=True, text=True, timeout=30)
        lines = r.stdout.splitlines()
        self.assertEqual(lines[:7], ["nvme0n1p1 EFI vfat ESP c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
                                     "nvme0n1p2 boot ext4 SYSBOOT 0fc63daf-8483-4772-8e79-3d69d8477de4",
                                     "nvme0n1p3 SYSROOT xfs SYSROOT 0fc63daf-8483-4772-8e79-3d69d8477de4",
                                     "nvme0n1p4 backup ext4 KYLIN-BACKUP 0fc63daf-8483-4772-8e79-3d69d8477de4",
                                     "nvme0n1p5 data btrfs DATA 0fc63daf-8483-4772-8e79-3d69d8477de4",
                                     "nvme0n1p6 srv ext4 srv 0fc63daf-8483-4772-8e79-3d69d8477de4",
                                     "nvme0n1p7 logical swap SWAP 0657fd6d-a4ab-43c4-84e5-0933c84b4f4f"])
        self.assertEqual(lines[7], "vda1 EFI vfat ESP c12a7328-f81f-11d2-ba4b-00a0c93ec93b")
        # The same types the bootstrap checks.
        for want in (pinned("PT_ESP"), pinned("PT_LINUX"), pinned("PT_SWAP")):
            self.assertIn(want, r.stdout)
        checks = re.search(r"^CUSTOM_CHECKS=\$\(cat <<'EOF'\n(.*?)\nEOF\n\)$", QTEXT, re.M | re.S).group(1)
        self.assertEqual(subprocess.run([BASH, "-n"], input=checks, capture_output=True, text=True).returncode, 0)
        names = re.findall(r'echo "ok (\w+)', checks)
        self.assertEqual(names, ["root", "mounts", "srv", "backup", "swap", "nodm"])
        cb = function("custom_booted", QTEXT)
        for n in names:
            self.assertIn(f"'ok {n}", cb)
        self.assertIn("systemctl status --no-pager -l data.mount var-srv.mount srv.mount", cb)
        self.assertIn("kernel/fs/xfs/xfs", cb)
        ad = function("adopt_custom", QTEXT)
        self.assertIn("'^luks: no LUKS volume on [^ ]+: nothing to do$'", ad)
        self.assertIn("! test -e /etc/backshot1/luks-unlock", ad)
        self.assertIn("a second bs1-adopt changes nothing", ad)
        # bs1-luks says it so.
        self.assertIn('lk_say "no LUKS volume on $disk: nothing to do"', (BS1 / "bs1-luks").read_text())
        self.assertIn('lk_say() { echo "luks: $*"; }', (BS1 / "bs1-luks").read_text())



class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_shellcheck(self):
        sc = shutil.which("shellcheck")
        if not sc:
            self.skipTest("no shellcheck")
        r = subprocess.run([sc, "-S", "error", str(SCRIPT), str(QEMU)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: openkylin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_staging(self):
        for want in ("backshot1/openkylin", "backshot1/keys", "openkylin-bootstrap.sh $SERIAL", "BKO-OPENKYLIN-INSTALL-OK",
                     "SERIAL=BKOOKYTEST HOST=okytest", "SIZE=96G", "local mem=8192", '-m "$mem"',
                     "nvme,drive=internal,serial=$SERIAL", "OVMF_CODE_4M.secboot.fd"):
            self.assertIn(want, QTEXT)
        self.assertIn("BKO-OPENKYLIN-INSTALL-OK", TEXT)

    def test_drive_holds_iso_and_squashfs(self):
        gib = int(re.search(r"^BIG_GIB=(\d+) ", QTEXT, re.M).group(1))
        self.assertGreater(gib * 2**30, (int(pinned("ISO_BYTES")) + int(pinned("SQUASH_BYTES"))) * 1.1)


class GuestOut(unittest.TestCase):
    """openkylin-bootstrap-qemu.sh's TARGET_BUS=virtio and GUEST_OUT=DIR
    (HoltTest1's openkylin guest, docs/design/openkylin.md "HoltTest
    guest"), with the rehearsal's NVMe path as it was; openkylin-bootstrap.sh
    on a virtio disk (vda, vda3_crypt, an empty TRAN)."""

    QFUNCS = ("die", "target_dev", "guest_out_ok", "guest_dir")

    def qsh(self, body, env=None):
        script = ("set -euo pipefail\nGUEST_MEM=8192\n"
                  + "".join(function(f, QTEXT) for f in self.QFUNCS) + body)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={**os.environ, **(env or {})})
        return r.returncode, r.stdout, r.stderr

    def tmpdir(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        return Path(d)

    def test_target_dev(self):
        rc, out, _ = self.qsh("target_dev nvme; target_dev virtio")
        self.assertEqual((rc, out), (0, "nvme0n1 /dev/nvme0n1p nvme0n1p3_crypt\nvda /dev/vda vda3_crypt\n"))
        self.assertNotEqual(self.qsh("target_dev sata")[0], 0)

    def test_names_as_the_bootstrap_gives_them(self):
        """The mapping target_dev gives is 10partition-efi's for that disk
        (openkylin-bootstrap.sh's map_name), and PP3 its part 3."""
        r = subprocess.run([BASH, "-c", function("map_name") + function("part")
                            + "for DISK in /dev/nvme0n1 /dev/vda; do map_name $DISK; part 3; done"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, "nvme0n1p3_crypt\n/dev/nvme0n1p3\nvda3_crypt\n/dev/vda3\n", r.stderr)

    def test_bootstrap_takes_a_virtio_disk(self):
        """The bootstrap's USB check: a virtio disk's TRAN is empty, not usb."""
        line = next(x for x in TEXT.splitlines() if "lsblk -dno TRAN" in x)
        d = self.tmpdir()
        (d / "lsblk").write_text("#!/bin/sh\necho \"$LSBLK_TRAN\"\n")
        (d / "lsblk").chmod(0o755)
        for tran, rc in (("", 0), ("  ", 0), ("nvme", 0), ("usb", 1)):
            r = subprocess.run([BASH, "-c", 'die() { echo "$*" >&2; exit 1; }\nDISK=/dev/vda SERIAL=BKOOKYTEST\n' + line],
                               capture_output=True, text=True, timeout=30,
                               env={**os.environ, "PATH": f"{d}:{os.environ['PATH']}", "LSBLK_TRAN": tran})
            self.assertEqual(r.returncode, rc, (tran, r.stderr))
        crypt = subprocess.run([BASH, "-c", function("map_name") + function("crypttab_line") + f"crypttab_line /dev/vda {PARTUUID}"],
                               capture_output=True, text=True, timeout=30)
        self.assertEqual(crypt.stdout, f"vda3_crypt PARTUUID={PARTUUID} none luks\n")

    def test_guest_out_ok(self):
        d = self.tmpdir()
        self.assertEqual(self.qsh(f"guest_out_ok {d}/vms/openkylin")[0], 0)
        rc, _, err = self.qsh(f"guest_out_ok {d}/vms/Open Kylin")
        self.assertNotEqual(rc, 0)
        (d / "vms").mkdir()
        (d / "vms" / "openkylin.part").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/vms/openkylin")
        self.assertNotEqual(rc, 0)
        self.assertIn("left from an earlier run", err)
        (d / "vms" / "openkylin").symlink_to("nowhere")
        rc, _, err = self.qsh(f"guest_out_ok {d}/vms/openkylin")
        self.assertIn("exists already", err)

    def test_guest_dir(self):
        d = self.tmpdir()
        stub = d / "bin"
        stub.mkdir()
        (stub / "qemu-img").write_text('#!/bin/sh\n[ "$1 $2 $3" = "convert -O qcow2" ] || exit 9\ncp "$4" "$5"\n')
        (stub / "qemu-img").chmod(0o755)
        keys = d / "keys"
        keys.mkdir()
        (keys / "id_ed25519").write_text("private\n")
        (keys / "id_ed25519.pub").write_text("ssh-ed25519 AAAA test\n")
        (keys / "disk-passphrase").write_text("abcdefghijklmnopqrstuvwx")
        (d / "internal.qcow2").write_text("disk")
        (d / "vars.fd").write_text("vars")
        out = d / "vms" / "openkylin"
        rc, _, err = self.qsh(f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} {keys}/disk-passphrase {out}",
                              {"PATH": f"{stub}:{os.environ['PATH']}"})
        self.assertEqual(rc, 0, err)
        self.assertEqual(sorted(p.name for p in out.iterdir()),
                         ["id_ed25519", "id_ed25519.pub", "luks-passphrase", "openkylin.qcow2", "uefi-vars.fd", "vm-run-options"])
        self.assertEqual((out / "vm-run-options").read_text(), "--uefi --no-secure-boot --memory 8192\n")
        self.assertEqual((out / "luks-passphrase").read_text(), "abcdefghijklmnopqrstuvwx")
        self.assertEqual((out / "openkylin.qcow2").read_text(), "disk")
        for f, mode in (("id_ed25519", 0o600), ("luks-passphrase", 0o600), ("uefi-vars.fd", 0o644), ("id_ed25519.pub", 0o644)):
            self.assertEqual((out / f).stat().st_mode & 0o777, mode, f)
        self.assertFalse((d / "vms" / "openkylin.part").exists())
        # A second time: refused, the folder left alone.
        rc, _, err = self.qsh(f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} {keys}/disk-passphrase {out}",
                              {"PATH": f"{stub}:{os.environ['PATH']}"})
        self.assertNotEqual(rc, 0)
        self.assertIn("exists already", err)
        # A failed convert leaves DIR.part, never DIR.
        (stub / "qemu-img").write_text("#!/bin/sh\nexit 1\n")
        out2 = d / "vms" / "openkylin2"
        rc, _, _ = self.qsh(f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} {keys}/disk-passphrase {out2}",
                            {"PATH": f"{stub}:{os.environ['PATH']}"})
        self.assertNotEqual(rc, 0)
        self.assertFalse(out2.exists())
        self.assertTrue((d / "vms" / "openkylin2.part").exists())

    def test_guest_dir_without_a_passphrase(self):
        """LAYOUT=custom's guest (openkylin-custom): PASS empty, so no
        luks-passphrase (ht1.sh then types nothing and gives vm-mount no key)."""
        d = self.tmpdir()
        stub = d / "bin"
        stub.mkdir()
        (stub / "qemu-img").write_text('#!/bin/sh\n[ "$1 $2 $3" = "convert -O qcow2" ] || exit 9\ncp "$4" "$5"\n')
        (stub / "qemu-img").chmod(0o755)
        keys = d / "keys"
        keys.mkdir()
        (keys / "id_ed25519").write_text("private\n")
        (keys / "id_ed25519.pub").write_text("ssh-ed25519 AAAA test\n")
        (d / "internal.qcow2").write_text("disk")
        (d / "vars.fd").write_text("vars")
        out = d / "vms" / "openkylin-custom"
        rc, _, err = self.qsh(f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} '' {out}",
                              {"PATH": f"{stub}:{os.environ['PATH']}"})
        self.assertEqual(rc, 0, err)
        self.assertEqual(sorted(p.name for p in out.iterdir()),
                         ["id_ed25519", "id_ed25519.pub", "openkylin-custom.qcow2", "uefi-vars.fd", "vm-run-options"])
        self.assertEqual((out / "vm-run-options").read_text(), "--uefi --no-secure-boot --memory 8192\n")
        self.assertFalse((d / "vms" / "openkylin-custom.part").exists())
        # ht1.sh's lookup of a guest's passphrase finds none there.
        ht1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
        look = next(l for l in ht1.splitlines() if l.startswith("gpass=\"\"; for f in "))
        r = subprocess.run([BASH, "-c", f"W={d} G=openkylin-custom\n{look}\necho \"gpass=$gpass\""],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, "gpass=\n", r.stderr)

    def run_qemu(self, env, work):
        """The script up to its refusals (nothing is made before them)."""
        img = self.tmp_file()
        return subprocess.run([BASH, str(QEMU), img, img, str(work)], capture_output=True, text=True, timeout=30,
                              env={**os.environ, **env})

    def tmp_file(self):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(b"x")
        self.addCleanup(os.unlink, f.name)
        return f.name

    def test_refused_before_anything_is_made(self):
        d = self.tmpdir()
        (d / "vms" / "openkylin").mkdir(parents=True)
        cases = (({"GUEST_OUT": f"{d}/vms/openkylin"}, "exists already"),
                 ({"GUEST_OUT": f"{d}/vms/new", "TARGET_BUS": "nvme"}, "GUEST_OUT needs TARGET_BUS=virtio"),
                 ({"TARGET_BUS": "scsi"}, "TARGET_BUS=scsi: nvme or virtio"))
        for env, want in cases:
            work = d / "work"
            r = self.run_qemu(env, work)
            self.assertNotEqual(r.returncode, 0, env)
            self.assertIn(want, r.stderr, env)
            self.assertFalse(work.exists(), env)
            self.assertFalse((d / "vms" / "new").exists())

    def test_the_rehearsal_is_nvme_as_ever(self):
        """Without GUEST_OUT: TARGET_BUS nvme, the Secure Boot firmware with
        SMM, 8 GiB, the drive's boots and bs1-adopt."""
        self.assertIn('TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}', QTEXT)
        vm = function("vm", QTEXT)
        self.assertIn('nvme) d+=(-device "nvme,drive=internal,serial=$SERIAL") ;;', vm)
        self.assertIn('virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;', vm)
        self.assertIn("-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on", vm)
        self.assertIn('fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")', vm)
        self.assertIn("[[ ${2:-} == rescue ]] || mem=$GUEST_MEM", vm)
        self.assertNotIn("${TDEV}p3", QTEXT)
        self.assertGreaterEqual(QTEXT.count("$LUKSP"), 5)
        self.assertIn('if [[ -z $GUEST_OUT ]]; then\n            echo "== openkylin: BackShot1\'s bs1-adopt, twice"', QTEXT)
        self.assertIn('elif ((${#fails[@]} == 0)) && [[ $family == D ]]; then\n    echo "== openkylin-drive', QTEXT)
        self.assertIn('if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then\n    echo "== openkylin-nodrive', QTEXT)

    def test_guest_checks(self):
        """GUEST_OUT's end: a clean power-off, the store's entry ht1.sh's
        GV_ENTRY reads, the folder only when every check passed."""
        self.assertIn("for _ in $(seq 120); do kill -0 \"$qemu_pid\" 2>/dev/null || { off_clean=1; break; }; sleep 1; done",
                      QTEXT)
        self.assertIn('check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1', QTEXT)
        self.assertIn("devpath=Partition(.*EFI.openkylin.grubx64.efi", QTEXT)
        self.assertIn('guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"', QTEXT)
        self.assertIn('echo "== openkylin: the disk alone (HoltTest\'s guest, ${GUEST_MEM} MiB), from NVRAM, the passphrase typed"\n        vm openkylin\n',
                      QTEXT)
        self.assertIn('the guest\'s folder is made (NAME.qcow2, uefi-vars.fd, vm-run-options, id_ed25519${PASS:+, luks-passphrase})', QTEXT)


class RehearsalBs1(unittest.TestCase):
    def test_stages_what_backshot1_stage_does(self):
        kub = (TESTVM / "realworld" / "kubuntu-bootstrap-qemu.sh").read_text()
        self.assertEqual(re.search(r'^BS1_SCRIPTS="[^"]*"', QTEXT, re.M).group(0),
                         re.search(r'^BS1_SCRIPTS="[^"]*"', kub, re.M).group(0))

    def bash(self, body):
        script = "MAP=nvme0n1p3_crypt BIG=mybig512\n" + function("want_record", QTEXT) + function("want_crypttab", QTEXT) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_record_fields(self):
        # Family D (the user's approval of "Rehearsal ten"'s proposal,
        # 2026-12-13): no longer rehearsal ten's family A record.
        self.assertEqual(self.bash("want_record 0f1e"),
                         "family=D generator=initramfs-tools volumes=nvme0n1p3_crypt:0f1e:D label=mybig512 "
                         "path=/backshot1/keys/disk-passphrase fstype=xfs\n")
        self.assertNotIn("OSTREE_REASON", QTEXT)
        self.assertNotIn("generator=prebuilt", QTEXT)

    def test_bs1_luks_gives_openkylins_ostree_initramfs_tools(self):
        # What want_record's generator and OSTREE_INITRD rest on: bs1-luks's
        # own lk_generator and lk_ostree_initrd on a fake of rehearsal ten's
        # boot (ostree-booted, kylin's ostree-release and ostree-aware
        # update-initramfs, the booted BLS entry's initramfs in the bootcsum
        # dir of the separate /boot).
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        csum = "0c11" + "a" * 60
        kv = "7.0.0-4-generic"
        (d / "bin").mkdir()
        (d / f"boot/ostree/openkylin-{csum}").mkdir(parents=True)
        (d / f"boot/ostree/openkylin-{csum}/initramfs-{kv}.img").write_text("x")
        (d / "boot/loader/entries").mkdir(parents=True)
        (d / "boot/loader/entries/ostree-1.conf").write_text(
            f"title openKylin\nlinux /ostree/openkylin-{csum}/vmlinuz-{kv}\ninitrd /ostree/openkylin-{csum}/initramfs-{kv}.img\n"
            f"options root=/dev/mapper/kylin--vg-root quiet splash ostree=/ostree/boot.1/openkylin/{csum}/0\n")
        (d / "cmdline").write_text(f"BOOT_IMAGE=/ostree/openkylin-{csum}/vmlinuz-{kv} quiet ostree=/ostree/boot.1/openkylin/{csum}/0\n")
        (d / "ostree-booted").write_text("")
        (d / "ostree-release").write_text("[info]\nversion=openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n")
        u = d / "bin/update-initramfs"
        u.write_text('#!/bin/sh\nBOOTDIR="/boot/ostree/$OSTREE_NAME-$BOOTCSUM"\n')
        u.chmod(0o755)
        script = (f'. "{BS1}/bs1-luks"; LK_OSTREE_BOOTED={d}/ostree-booted LK_OSTREE_RELEASE={d}/ostree-release '
                  f'LK_CMDLINE={d}/cmdline LK_GB_ENTRIES={d}/boot/loader/entries LK_BOOT={d}/boot\n'
                  f'lk_generator; i=$(lk_ostree_initrd) && echo "/boot${{i#{d}/boot}}"')
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "PATH": f"{d}/bin:/usr/bin:/bin"})
        self.assertEqual(r.returncode, 0, r.stderr)
        gen, initrd = r.stdout.split()
        self.assertIn(f"generator={gen} ", self.bash("want_record u"))
        glob = re.search(r"^OSTREE_INITRD='([^']*)'$", QTEXT, re.M).group(1)
        self.assertTrue(Path(initrd).match(glob), (initrd, glob))

    def known(self, failed, units):
        """unknown_failed's output for FAILED (systemctl --failed's text) and
        UNITS (FAILED_UNITS's), with the rehearsal's KNOWN_FAILED."""
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d)
        (d / "f").write_text(failed)
        (d / "u").write_text(units)
        known = re.search(r"^KNOWN_FAILED=\(.*\)$", QTEXT, re.M).group(0)
        return self.bash(f"{known}\n{function('unknown_failed', QTEXT)}unknown_failed {d}/f {d}/u\n")

    DNSMASQ = "dnsmasq.service loaded failed failed dnsmasq - A lightweight DHCP and caching DNS server\n"
    DNSMASQ_JOURNAL = ("==== dnsmasq.service\n"
                       "x dnsmasq.service - dnsmasq - A lightweight DHCP and caching DNS server\n"
                       "[   12.345678] okytest dnsmasq[812]: dnsmasq: failed to create listening socket for port 53: "
                       "Address already in use\n"
                       "[   12.346000] okytest systemd[1]: dnsmasq.service: Failed with result 'exit-code'.\n")

    def test_dnsmasq_known_for_port_53_only(self):
        # Rehearsal ten's failed unit, for its known cause: known.
        self.assertEqual(self.known(self.DNSMASQ, self.DNSMASQ_JOURNAL + "==== port 53\nudp UNCONN 127.0.0.53%lo:53\n"), "")
        # The same unit for another cause, or with no journal: a FAIL.
        self.assertEqual(self.known(self.DNSMASQ, "==== dnsmasq.service\ndnsmasq: bad option at line 3 of /etc/dnsmasq.conf\n"),
                         "dnsmasq.service\n")
        self.assertEqual(self.known(self.DNSMASQ, ""), "dnsmasq.service\n")
        # The line in another unit's part doesn't count for dnsmasq.
        self.assertEqual(self.known(self.DNSMASQ, self.DNSMASQ_JOURNAL.replace("==== dnsmasq.service", "==== other.service")),
                         "dnsmasq.service\n")

    def test_other_failed_units_are_unknown(self):
        failed = self.DNSMASQ + "kylin-foo.service loaded failed failed Foo\n"
        self.assertEqual(self.known(failed, self.DNSMASQ_JOURNAL + "==== kylin-foo.service\nAddress already in use\n"),
                         "kylin-foo.service\n")
        self.assertEqual(self.known("", ""), "")

    def test_failed_units_captured(self):
        for want in ('on root "$FAILED_UNITS" >"$W/$n-failed-units.txt"', "systemctl status --no-pager -l", "journalctl -b -u",
                     'check "no unit failed but the known stock ones: $unknown" test -z "$unknown"'):
            self.assertIn(want, QTEXT)
        self.assertNotIn('test ! -s "$W/$n-failed.txt"', QTEXT)

    def test_family_d_crypttab_as_lk_tab_edit_writes_it(self):
        luks = (BS1 / "bs1-luks").read_text()
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(f"nvme0n1p3_crypt PARTUUID={PARTUUID} none luks\n")
        self.addCleanup(os.unlink, f.name)
        got = self.bash("LK_KEYSPEC=x LUKS_WAIT=30 UNLOCK_KEY=/usr/local/lib/backshot1/unlock-key\n"
                        + function("lk_tab_edit", luks) + f"lk_tab_edit {f.name} 'nvme0n1p3_crypt|D|u|0|0'\n")
        self.assertEqual(got, self.bash(f"want_crypttab {PARTUUID}"))

    def test_ostree_is_family_a_but_initramfs_tools_in_bs1_luks(self):
        # bs1-luks gives an ostree-booted system family A (bko-holt load
        # refuses LUKS there) unless lk_generator said initramfs-tools
        # (openKylin's), which falls to family D; the rehearsal reads the
        # family from the record, and boots with the drive only on D.
        luks = (BS1 / "bs1-luks").read_text()
        # deepin (ostree-booted too) is told apart first (main's deepin support).
        self.assertIn('elif lk_ostree && ! lk_deepin && [[ $gen != initramfs-tools ]]; then family=A reason="ostree (bko-holt load refuses LUKS there)"', luks)
        self.assertIn("initramfs-tools) family=D ;;", luks)
        self.assertIn('[[ $family == D ]]', QTEXT)


if __name__ == "__main__":
    unittest.main()
