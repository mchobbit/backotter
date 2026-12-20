"""zimaos-bootstrap.sh (testvm/realworld: ZimaOS 1.8.1 on the
A100, from the rescue stick, laid out as ZimaOS's own installer's
legacy-installer does in its backend mode) and its QEMU rehearsal: the
arguments, the pins, and the installer's rules as the script's own functions
run them from its text: genimage-efi.cfg read by the installer's get_size and
get_part_uuid, size_to_bytes, validate_install_capacity at 512- and 4096-byte
sectors, the one sgdisk call, the offsets from `sgdisk -p`; the refusal of a
second disk with ZimaOS's fixed partition GUIDs; the NVRAM entry
(find_uefi_boot_entry) and BootOrder; BackShot1's seed: sshd_config's three
lines changed in place, the first-boot hostname helper and its drop-in; the
installer root's unpacking (newc cpio, xz) and what it refuses.  No root, no
disk: the script stops at its root check.  Runs on bash 3.2."""

import io
import lzma
import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

# The scripts run on Linux with GNU's touch -h -d '... HH:MM:SS.NNNNNNNNN UTC' (BSD's
# takes neither that date nor its nanoseconds), find -printf and sha256sum.  On a Mac,
# Homebrew's gtouch, gfind (findutils) and gsha256sum first.
shtools.gnu_first("touch", "find", "sha256sum")

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("zimaos-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "zimaos-bootstrap.sh"
QEMU = TESTVM / "realworld" / "zimaos-bootstrap-qemu.sh"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()

# The 1.8.1 installer image's data/genimage-efi.cfg (installer-data, sha256
# c73ad268c8a2e06c947bd9414d88f196d9a06cf3a3f5fc4b7b8afe8090ccfa88): its
# partitions, as the installer's awk reads them.
GENIMAGE = """image overlay.ext4 {
\text4 {
\t\tlabel = "casaos-overlay"
\t\tuse-mke2fs = true
\t}
\tsize = 96M
}

image casaos-data.ext4 {
\text4 {
\t\tlabel = "casaos-data"
\t\tuse-mke2fs = true
\t\textraargs = "-m 0"
\t}
\tsize = 80M
}

image dummy.img {
\thdimage {
\t\tpartition-table-type = "gpt"
\t}
\t
\tpartition casaos-boot {
\t\timage = "boot.vfat"
\t\tpartition-type-uuid = U
\t\tpartition-uuid = b3dd0952-733c-4c88-8cba-cab9b8b4377f
\t\tsize = 128M
\t\toffset = 1M
\t\tbootable = true
\t}

\tpartition casaos-kernel0 {
\t\timage = "kernel.img"
\t\tpartition-type-uuid = L
\t\tpartition-uuid = 26700fc6-b0bc-4ccf-9837-ea1a4cba3e65
\t\tsize = 24M
\t}

\tpartition casaos-system0 {
\t\timage = "rootfs.squashfs"
\t\tpartition-type-uuid = L
\t\tpartition-uuid = 8d3d53e3-6d49-4c38-8349-aff6859e82fd
\t\tsize = 6144M
\t}

\tpartition casaos-kernel1 {
\t\tpartition-type-uuid = L
\t\tpartition-uuid = fc02a4f0-5350-406f-93a2-56cbed636b5f
\t\tsize = 24M
\t}

\tpartition casaos-system1 {
\t\tpartition-type-uuid = L
\t\tpartition-uuid = a3ec664e-32ce-4665-95ea-7ae90ce9aa20
\t\tsize = 6144M
\t}

\tpartition casaos-bootstate {
\t\tpartition-type-uuid = L
\t\tpartition-uuid = 33236519-7F32-4DFF-8002-3390B62C309D
\t\tsize = 8M
\t}

\tpartition casaos-overlay {
\t\timage = "overlay.ext4"
\t\tpartition-type-uuid = L
\t\tpartition-uuid = f1326040-5236-40eb-b683-aaa100a9afcf
\t\tsize = 96M
\t}

\tpartition casaos-data {
\t\tpartition-type-uuid = L
\t\tpartition-uuid = a52a4597-fa3a-4851-aefd-2fbe9f849079
\t\timage = "casaos-data.ext4"
\t}
}
"""

LAYOUT = [  # name, GUID, size (genimage-efi.cfg), sgdisk type code (legacy-installer 1103-1111)
    ("casaos-boot", "b3dd0952-733c-4c88-8cba-cab9b8b4377f", "128M", "EF00"),
    ("casaos-kernel0", "26700fc6-b0bc-4ccf-9837-ea1a4cba3e65", "24M", "8300"),
    ("casaos-system0", "8d3d53e3-6d49-4c38-8349-aff6859e82fd", "6144M", "8300"),
    ("casaos-kernel1", "fc02a4f0-5350-406f-93a2-56cbed636b5f", "24M", "8300"),
    ("casaos-system1", "a3ec664e-32ce-4665-95ea-7ae90ce9aa20", "6144M", "8300"),
    ("casaos-bootstate", "33236519-7F32-4DFF-8002-3390B62C309D", "8M", "8300"),
    ("casaos-overlay", "f1326040-5236-40eb-b683-aaa100a9afcf", "96M", "8300"),
    ("casaos-data", "a52a4597-fa3a-4851-aefd-2fbe9f849079", "", "8300"),
]


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)(?:\s+#.*)?$", TEXT, re.M)
    assert m, f"no {name}= in zimaos-bootstrap.sh"
    return m.group(1)


def arrays():
    """The layout's arrays (NAMES= .. TYPES=) and DATA_IMAGE_BYTES, as the
    script has them."""
    m = re.search(r"^NAMES=\(.*?^TYPES=\([^\n]*\)\n", TEXT, re.M | re.S)
    assert m, "no NAMES= .. TYPES= in zimaos-bootstrap.sh"
    return m.group(0) + f"DATA_IMAGE_BYTES={pinned('DATA_IMAGE_BYTES')}\n"


FUNCTIONS = ["die", "cfg_size", "cfg_part_uuid", "size_to_bytes", "capacity_ok", "sgdisk_layout", "table_start",
             "fixed_guid_disks", "zimaos_entry", "boot_entries", "order_first", "sshd_config_seed",
             "hostname_helper", "hostname_dropin", "cpio_extract"]


class Base(unittest.TestCase):
    def sh(self, body, stdin=None, args=()):
        script = "set -euo pipefail\n" + arrays() + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script, "t", *args], capture_output=True, text=True, input=stdin,
                           timeout=60)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None, args=()):
        rc, out, err = self.sh(body, stdin, args)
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
        img = "/mnt/bs1-backup/backshot1/zimaos/zimaos-x86_64-1.8.1_installer.img"
        self.accepted("S7XMNF0Y787118", img, "/mnt/bs1-backup/backshot1/keys", "a100")
        self.accepted("BKOZIMATEST", img, "/mnt/bs1-backup/backshot1/keys", "zimatest")
        self.accepted("--detach", "S7XMNF0Y787118", img, "/mnt/bs1-backup/backshot1/keys", "a100")

    def test_bad_command_lines(self):
        img, keys = "/x/z.img", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", img, keys)
        self.refused("usage:", "S7XMNF0Y787118", img, keys, "a100", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", img, keys, "a100")
        self.refused("isn't a plain serial number", "S7X;rm", img, keys, "a100")
        self.refused("isn't a plain serial number", "--bogus", img, keys, "a100")
        self.refused("usage:", "--detach", "S7XMNF0Y787118", img, keys)
        self.refused("usage:", "S7XMNF0Y787118", "--detach", img, keys, "a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "z.img", keys, "a100")
        self.refused("absolute paths", "S7XMNF0Y787118", img, "keys", "a100")


class Pins(unittest.TestCase):
    def test_image_and_payload_pins(self):
        self.assertEqual(pinned("IMAGE_SHA256"), "cac2fe96ef5207ee3af2cc3c947119cf4ce35356a980615e32e730c27b1b8ec8")
        self.assertEqual(pinned("IMAGE_BYTES"), "1833979904")
        self.assertEqual(pinned("INSTALLER_DATA_PARTUUID"), "3e73355f-35bd-c95c-ace5-d638f31072c2")
        self.assertEqual(pinned("LEGACY_SHA256"), "5a47c7b33a02ee796ac0c04c9c47552006a0669f630d1a407daee9f89f32af43")
        self.assertEqual((pinned("BOOT_VFAT_SHA256"), pinned("BOOT_VFAT_BYTES")),
                         ("3748db541482057576eea3376ebd3261cb698cd5cbecf2cf64654d6830feff8f", "134217728"))
        self.assertEqual((pinned("KERNEL_SHA256"), pinned("KERNEL_BYTES")),
                         ("6c00cb6efdf3efa3196d5af44991b80df6286a2d36f0db574ff0c8907c3ffed7", "14594048"))
        self.assertEqual((pinned("ROOTFS_SHA256"), pinned("ROOTFS_BYTES")),
                         ("8d4c4004e3f47e8daf3a2493812db082a32be939c5664420f93202eb905e8799", "1625579520"))
        self.assertEqual(pinned("DATA_IMAGE_BYTES"), "83886080")
        self.assertEqual((pinned("ESP_LABEL"), pinned("ESP_SERIAL")), ("casaos-boot", "5A49-4D41"))
        self.assertEqual(pinned("EFI_LOADER"), "'\\EFI\\BOOT\\BOOTX64.EFI'")

    def test_layout_arrays(self):
        rc = subprocess.run([BASH, "-c", arrays() + 'for i in 0 1 2 3 4 5 6 7; do '
                             'printf "%s|%s|%s|%s\\n" "${NAMES[$i]}" "${GUIDS[$i]}" "${SIZES[$i]}" "${TYPES[$i]}"; done'],
                            capture_output=True, text=True, timeout=30)
        self.assertEqual(rc.returncode, 0, rc.stderr)
        self.assertEqual(rc.stdout.splitlines(), ["|".join(r) for r in LAYOUT])

    def test_the_installer_commands(self):
        # legacy-installer's own commands, run in its root (inst).
        for want in ('inst wipefs --all --force "$DISK"',
                     'inst sgdisk --zap-all "$DISK"',
                     'inst sgdisk -o "$DISK"',
                     'inst sgdisk "${layout[@]}" "$DISK"',
                     'inst mkfs.ext4 -L casaos-overlay -I 256 -E lazy_itable_init=0,lazy_journal_init=0 "$(part 7)" </dev/null',
                     'inst mkfs.ext4 -L casaos-data -I 256 -E lazy_itable_init=0,lazy_journal_init=0 -m 0 "$(part 8)" </dev/null',
                     'inst gzip -dc /DATA/data/boot.vfat.gz',
                     'inst dd of="$byid" bs=4M iflag=fullblock oflag=seek_bytes seek=$((start[1] * lss)) conv=notrunc,fsync',
                     'inst dd if=/DATA/data/kernel.img of="$byid" bs=4M iflag=fullblock oflag=seek_bytes seek=$((start[2] * lss)) conv=notrunc,fsync',
                     'inst dd if=/DATA/data/rootfs.squashfs of="$byid" bs=4M iflag=fullblock oflag=seek_bytes seek=$((start[3] * lss)) conv=notrunc,fsync',
                     'inst sgdisk --verify "$DISK"',
                     'inst e2fsck -pf "$(part $i)"',
                     'inst efibootmgr -q -c -d "$DISK" -p 1 -L ZimaOS -l "$EFI_LOADER"'):
            self.assertIn(want, TEXT)
        # The image only ever read: a read-only loop, its partitions read-only.
        self.assertIn('losetup --find --show --read-only --partscan "$IMAGE"', TEXT)
        self.assertIn('mount -t ext4 -o ro,noload "${LOOP}p2"', TEXT)
        self.assertIn('mount -o remount,bind,ro "$I/DATA"', TEXT)
        self.assertNotRegex(TEXT, r'of="?\$IMAGE')

    def test_safety_checks(self):
        for want in ("isn't the BackOtter rescue stick", "Secure Boot is on", "not exactly one disk has serial",
                     "is a USB disk", "is removable", "is on $DISK", "the stick is on $DISK", "is mounted",
                     "no /dev/disk/by-id/*_$SERIAL", "already carries ZimaOS's fixed partition GUIDs",
                     "is too small for ZimaOS", "isn't the one this script replays"):
            self.assertIn(want, TEXT)
        # p4-p6 zeroed whole; the sentinel last.
        self.assertIn("for i in 4 5 6; do", TEXT)
        self.assertEqual(TEXT.rstrip().splitlines()[-1], "echo BKO-ZIMAOS-INSTALL-OK")
        # disk-passphrase isn't read: ZimaOS has no encryption here.
        self.assertNotIn("$KEYS/disk-passphrase", TEXT)

    def test_the_seed_paths(self):
        for want in ('U=$W/overlay/upper_etc', '"$U/ssh/sshd_config"', '"$U/ssh/ssh_host_ed25519_key"',
                     '"$U/ssh/ssh_host_ed25519_key.pub"', '"$U/hostname"',
                     '"$U/backshot1/zimaos-first-boot-hostname"',
                     '"$U/systemd/system/casaos-first-boot.service.d/50-bko-hostname.conf"',
                     'install -d -m 700 -o 0 -g 0 "$W/data/.ssh"',
                     'install -m 600 -o 0 -g 0 "$KEYS/authorized_keys" "$W/data/.ssh/authorized_keys"'):
            self.assertIn(want, TEXT)
        # Never the overlay's own state: the first boot adopts the upper.
        self.assertNotIn(".etc-state", TEXT.replace("no .etc-state", ""))
        self.assertNotRegex(TEXT, r"work_etc\b.*install|install.*work_etc")


class RunState(unittest.TestCase):
    """--detach and the run's state: the exit status written last, after the
    detached log is copied beside IMAGE; the pid file only ever ours."""

    def run_state(self, body, state, image_dir, env=None):
        script = ("set -euo pipefail\n" + function("die", TEXT) + function("running", TEXT)
                  + function("teardown", TEXT) + function("cleanup", TEXT) + function("finish", TEXT)
                  + f"STATE={state} IMAGE={image_dir}/z.img W={state}/w LOOP='' W_OWNED=no\n" + body)
        e = dict(os.environ)
        e.pop("BKO_ZIMAOS_DETACHED", None)
        e.update(env or {})
        return subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60, env=e)

    def test_finish_detached(self):
        with tempfile.TemporaryDirectory() as d:
            st, im = Path(d, "state"), Path(d, "drive")
            st.mkdir(); im.mkdir()
            (st / "install.log").write_text("the log\n")
            r = self.run_state('echo $$ >"$STATE/pid"; trap finish EXIT; exit 3', st, im,
                               {"BKO_ZIMAOS_DETACHED": "1"})
            self.assertEqual(r.returncode, 3, r.stderr)
            self.assertIn("FAILED (exit 3)", r.stderr)
            self.assertEqual((st / "exit").read_text(), "3\n")
            self.assertFalse((st / "pid").exists())
            logs = list(im.glob("install-*-exit3.log"))
            self.assertEqual(len(logs), 1)
            self.assertEqual(logs[0].read_text(), "the log\n")

    def test_finish_foreground(self):
        with tempfile.TemporaryDirectory() as d:
            st, im = Path(d, "state"), Path(d, "drive")
            st.mkdir(); im.mkdir()
            (st / "install.log").write_text("an old log\n")
            r = self.run_state('echo $$ >"$STATE/pid"; trap finish EXIT; true', st, im)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((st / "exit").read_text(), "0\n")
            self.assertEqual(list(im.iterdir()), [])
            # Another run's pid file is left alone.
            (st / "pid").write_text("12345\n")
            self.run_state('trap finish EXIT; true', st, im)
            self.assertEqual((st / "pid").read_text(), "12345\n")

    def test_running(self):
        with tempfile.TemporaryDirectory() as d:
            st = Path(d)
            (st / "pid").write_text(f"{os.getpid()}\n")
            self.assertEqual(self.run_state("running", st, st).returncode, 0)
            self.assertNotEqual(self.run_state('echo $$ >"$STATE/pid"; running', st, st).returncode, 0)
            dead = subprocess.Popen(["true"]); dead.wait()
            (st / "pid").write_text(f"{dead.pid}\n")
            self.assertNotEqual(self.run_state("running", st, st).returncode, 0)
            (st / "pid").unlink()
            self.assertNotEqual(self.run_state("running", st, st).returncode, 0)

    def test_detach_text(self):
        for want in ('STATE=/run/bko-zimaos-run',
                     'BKO_ZIMAOS_DETACHED=1 setsid nohup bash "$STATE/zimaos-bootstrap.sh" "$SERIAL" "$IMAGE" "$KEYS" "$HOST"',
                     '>"$STATE/install.log" 2>&1 </dev/null &',
                     'running && die "another zimaos-bootstrap.sh runs as pid'):
            self.assertIn(want, TEXT)
        # The detach comes after the cheap checks and before the image's sha256.
        self.assertLess(TEXT.index("python3 -c 'import lzma'"), TEXT.index('if [[ $detach == yes ]]; then'))
        self.assertLess(TEXT.index('if [[ $detach == yes ]]; then'), TEXT.index('sum=$(sha256sum "$IMAGE"'))
        # $W is cleanup's only once this run made it.
        self.assertLess(TEXT.index('die "$W is mounted: another run'), TEXT.index("W_OWNED=yes"))
        self.assertNotIn("trap cleanup", TEXT)

    def test_settle_not_fatal(self):
        # Every udevadm settle goes through settle(), whose timeout isn't fatal.
        # But for the seed's helper: a program of its own, on ZimaOS.
        code = [l for l in TEXT.splitlines() if not l.lstrip().startswith("#")]
        bare = [l for l in code if "udevadm settle" in l and not l.startswith("settle() {")]
        self.assertEqual(bare, ['    udevadm settle --timeout=20 || say "udevadm settle timed out; going on"'])
        self.assertIn('settle() { udevadm settle || echo', TEXT)


class Cfg(Base):
    def test_get_size_and_get_part_uuid(self):
        with tempfile.TemporaryDirectory() as d:
            cfg = Path(d, "genimage-efi.cfg")
            cfg.write_text(GENIMAGE)
            for name, guid, size, _ in LAYOUT:
                self.assertEqual(self.out(f'cfg_part_uuid {name} "$1"', args=(str(cfg),)).strip(), guid, name)
                self.assertEqual(self.out(f'cfg_size {name} "$1"', args=(str(cfg),)).strip(), size, name)

    def test_size_to_bytes(self):
        self.assertEqual(self.out("size_to_bytes 128M; size_to_bytes 6144M; size_to_bytes 4K; size_to_bytes 2G; "
                                  "size_to_bytes 512").split(),
                         [str(128 << 20), str(6144 << 20), "4096", str(2 << 30), "512"])
        rc, _, _ = self.sh("size_to_bytes 12X")
        self.assertNotEqual(rc, 0)
        rc, _, _ = self.sh("size_to_bytes ''")
        self.assertNotEqual(rc, 0)


def vendor_required(ss):
    """validate_install_capacity's fixed size (legacy-installer 756-795)."""
    align = 2048 * ss
    req = align
    for _, _, size, _ in LAYOUT[:7]:
        b = int(size[:-1]) << 20
        req = (req + b + align - 1) // align * align
    return req + 34 * ss


class Capacity(Base):
    def test_boundaries(self):
        for ss in (512, 4096):
            least = vendor_required(ss) + 83886080
            self.assertEqual(self.sh(f"capacity_ok {least} {ss}")[0], 0, ss)
            self.assertNotEqual(self.sh(f"capacity_ok {least - 1} {ss}")[0], 0, ss)
            self.assertEqual(self.sh(f"capacity_ok {512 << 30} {ss}")[0], 0, ss)
            self.assertNotEqual(self.sh(f"capacity_ok 0 {ss}")[0], 0, ss)
        self.assertEqual(vendor_required(512), (12569 << 20) + 34 * 512)
        self.assertEqual(vendor_required(4096), (12576 << 20) + 34 * 4096)


class Layout(Base):
    def test_one_sgdisk_call(self):
        want = ["-a", "2048"]
        for i, (name, guid, size, code) in enumerate(LAYOUT, 1):
            want += ["-n", f"{i}:0:+{size}" if i < 8 else "8:0:-0", "-c", f"{i}:{name}", "-t", f"{i}:{code}",
                     "-u", f"{i}:{guid}"]
        self.assertEqual(self.out("sgdisk_layout").splitlines(), want)

    def test_table_start(self):
        table = """Disk /dev/nvme0n1: 1000215216 sectors, 476.9 GiB
Sector size (logical/physical): 512/512 bytes
Number  Start (sector)    End (sector)  Size       Code  Name
   1            2048          264191   128.0 MiB   EF00  casaos-boot
   2          264192          313343   24.0 MiB    8300  casaos-kernel0
   3          313344        12896255   6.0 GiB     8300  casaos-system0
   7        25694208        25890815   96.0 MiB    8300  casaos-overlay
  10        99999999        99999999   1 MiB       8300  other
"""
        self.assertEqual([self.out(f"table_start {i}", stdin=table).strip() for i in (1, 2, 3, 7, 4)],
                         ["2048", "264192", "313344", "25694208", ""])


class FixedGuids(Base):
    LSBLK = """/dev/nvme0n1
/dev/nvme0n1p1 b3dd0952-733c-4c88-8cba-cab9b8b4377f /dev/nvme0n1
/dev/nvme0n1p3 8d3d53e3-6d49-4c38-8349-aff6859e82fd /dev/nvme0n1
/dev/sda
/dev/sda1 0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0 /dev/sda
/dev/sdb
/dev/sdb6 33236519-7f32-4dff-8002-3390b62c309d /dev/sdb
/dev/sdc
/dev/sdc8 A52A4597-FA3A-4851-AEFD-2FBE9F849079 /dev/sdc
"""

    def test_other_disks(self):
        self.assertEqual(self.out("fixed_guid_disks /dev/nvme0n1", stdin=self.LSBLK).split(), ["/dev/sdb", "/dev/sdc"])
        self.assertEqual(self.out("fixed_guid_disks /dev/sdb", stdin=self.LSBLK).split(),
                         ["/dev/nvme0n1", "/dev/sdc"])
        self.assertEqual(self.out("fixed_guid_disks /dev/nvme0n1", stdin="/dev/sda1 0f1e2d3c /dev/sda\n"), "")


class Nvram(Base):
    ESP = "b3dd0952-733c-4c88-8cba-cab9b8b4377f"
    EV = f"""BootCurrent: 0001
Timeout: 0 seconds
BootOrder: 0001,0000,0003
Boot0000* UiApp\tFvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)
Boot0001* UEFI QEMU USB HARDDRIVE\tPciRoot(0x0)/Pci(0x1d,0x0)/USB(0,0)
Boot0003* ZimaOS\tHD(1,GPT,{ESP.upper()},0x800,0x40000)/File(\\EFI\\BOOT\\BOOTX64.EFI)
Boot0004* ZimaOS\tHD(1,GPT,{ESP},0x800,0x40000)/\\EFI\\BOOT\\BOOTX64.EFI
"""

    def test_find_uefi_boot_entry(self):
        self.assertEqual(self.out(f"zimaos_entry {self.ESP}", stdin=self.EV).strip(), "0003")
        self.assertEqual(self.out(f"zimaos_entry {self.ESP}", stdin=self.EV.replace("Boot0003* ZimaOS", "Boot0003* Other")).strip(),
                         "0004")
        self.assertEqual(self.out("zimaos_entry 26700fc6-b0bc-4ccf-9837-ea1a4cba3e65", stdin=self.EV), "")

    def test_boot_entries(self):
        rows = [line.split("\t") for line in self.out("boot_entries", stdin=self.EV).splitlines()]
        self.assertEqual([(r[0], r[1]) for r in rows],
                         [("0000", "UiApp"), ("0001", "UEFI QEMU USB HARDDRIVE"), ("0003", "ZimaOS"), ("0004", "ZimaOS")])
        self.assertIn(self.ESP.upper(), rows[2][2])

    def test_order_first(self):
        self.assertEqual(self.out("order_first 0003 0001,0000,0003").strip(), "0003,0001,0000")
        self.assertEqual(self.out("order_first 000a 0001,000A").strip(), "000A,0001")
        self.assertEqual(self.out("order_first 0005 ''").strip(), "0005")


SSHD = """#\t$OpenBSD: sshd_config,v 1.105 2024/12/03 14:12:47 dtucker Exp $
#PermitRootLogin prohibit-password
Subsystem sftp /usr/libexec/sftp-server
LoginGraceTime 1m
PermitRootLogin no
MaxAuthTries 4
PasswordAuthentication yes
MaxStartups 10:30:20
PerSourceMaxStartups 3
PerSourcePenalties authfail:20s noauth:10s grace-exceeded:45s max:10m min:5s
AcceptEnv LANG LC_*
"""


class SshdSeed(Base):
    def seed(self, text):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d, "sshd_config")
            p.write_text(text)
            return self.sh('sshd_config_seed "$1"', args=(str(p),))

    def test_three_lines_in_place(self):
        rc, out, err = self.seed(SSHD)
        self.assertEqual(rc, 0, err)
        lines = out.splitlines()
        self.assertEqual(len(lines), len(SSHD.splitlines()) + 3)
        active = [l for l in lines if l and not l.startswith("#")]
        self.assertIn("PermitRootLogin prohibit-password", active)
        self.assertIn("PerSourceMaxStartups none", active)
        self.assertIn("PerSourcePenalties no", active)
        self.assertNotIn("PermitRootLogin no", active)
        self.assertFalse([l for l in active if l.startswith("PerSourcePenalties ") and ":" in l])
        # In place: each where the image had its line, the old one in a comment above it.
        i = lines.index("PerSourcePenalties no")
        self.assertEqual(lines[i - 1], "# BackShot1 (zimaos-bootstrap.sh), was: "
                         "PerSourcePenalties authfail:20s noauth:10s grace-exceeded:45s max:10m min:5s")
        self.assertEqual(lines[lines.index("PermitRootLogin prohibit-password") + 1], "MaxAuthTries 4")
        # The rest untouched.
        for keep in ("PasswordAuthentication yes", "MaxStartups 10:30:20", "#PermitRootLogin prohibit-password",
                     "Subsystem sftp /usr/libexec/sftp-server"):
            self.assertIn(keep, lines)

    def test_refusals(self):
        for bad in (SSHD.replace("PerSourceMaxStartups 3\n", ""),
                    SSHD + "PermitRootLogin yes\n",
                    "Include /etc/ssh/sshd_config.d/*.conf\n" + SSHD):
            rc, _, err = self.seed(bad)
            self.assertNotEqual(rc, 0, bad)
            self.assertTrue(err.strip())

    def test_match_blocks_left_alone(self):
        rc, out, err = self.seed(SSHD + "Match User backup\n\tPermitRootLogin no\n")
        self.assertEqual(rc, 0, err)
        self.assertIn("\tPermitRootLogin no", out.splitlines())


class Hostname(Base):
    def test_helper(self):
        text = self.out("hostname_helper a100")
        self.assertTrue(text.startswith("#!/bin/bash\n"))
        self.assertIn("\nHOSTNAME=a100\n", text)
        self.assertIn(". /usr/libexec/every-boot.d/06-generate-device-info || exit 1\n", text)
        self.assertIn("update_hostname --force || exit 1\n", text)
        self.assertIn('_tmp=$(mktemp /tmp/zimaos-release.XXXXXX)', text)
        r = subprocess.run([BASH, "-n"], input=text, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_dropin(self):
        text = self.out("hostname_dropin")
        self.assertIn("\n[Service]\nExecStartPost=/bin/bash /etc/backshot1/zimaos-first-boot-hostname\n", text)
        # The helper's path in the seed is the one the drop-in runs.
        self.assertIn('"$U/backshot1/zimaos-first-boot-hostname"', TEXT)


def newc(entries):
    """A newc cpio: (name, mode, body, nlink, ino) each, then the trailer."""
    out = io.BytesIO()

    def pad():
        out.write(b"\0" * ((-out.tell()) % 4))
    for name, mode, body, nlink, ino in entries + [("TRAILER!!!", 0, b"", 1, 0)]:
        nb = name.encode() + b"\0"
        fields = [ino, mode, 0, 0, nlink, 0, len(body), 0, 0, 0, 0, len(nb), 0]
        out.write(b"070701" + b"".join(b"%08X" % f for f in fields))
        out.write(nb)
        pad()
        out.write(body)
        pad()
    return lzma.compress(out.getvalue(), format=lzma.FORMAT_XZ, check=lzma.CHECK_CRC32)


class CpioExtract(Base):
    def extract(self, entries):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        arc = Path(d, "rootfs.cpio.xz")
        arc.write_bytes(newc(entries))
        root = Path(d, "root")
        root.mkdir()
        rc, out, err = self.sh('cpio_extract "$1" "$2"', args=(str(arc), str(root)))
        return rc, out, err, root

    def test_tree(self):
        rc, out, err, root = self.extract([
            (".", 0o040755, b"", 2, 1),
            ("usr", 0o040755, b"", 2, 2),
            ("usr/bin", 0o040755, b"", 2, 3),
            ("usr/bin/coreutils", 0o100755, b"\x7fELF", 1, 4),
            ("bin", 0o040755, b"", 2, 5),
            ("bin/dd", 0o120777, b"../usr/bin/coreutils", 1, 6),
            ("dev", 0o040755, b"", 2, 7),
            ("dev/console", 0o020600, b"", 1, 8),
            ("etc", 0o040755, b"", 2, 9),
            ("etc/a", 0o100644, b"", 2, 10),
            ("etc/b", 0o100644, b"shared", 2, 10),
            ("etc/mke2fs.conf", 0o100600, b"[defaults]\n", 1, 11),
        ])
        self.assertEqual(rc, 0, err)
        self.assertEqual(out.strip(), "10")
        self.assertEqual(os.readlink(root / "bin/dd"), "../usr/bin/coreutils")
        self.assertEqual(stat.S_IMODE((root / "usr/bin/coreutils").stat().st_mode), 0o755)
        self.assertEqual(stat.S_IMODE((root / "etc/mke2fs.conf").stat().st_mode), 0o600)
        self.assertFalse((root / "dev/console").exists())
        self.assertEqual((root / "etc/a").read_bytes(), b"shared")
        self.assertEqual((root / "etc/a").stat().st_ino, (root / "etc/b").stat().st_ino)

    def test_refusals(self):
        for bad in ([("/etc/passwd", 0o100644, b"x", 1, 1)],
                    [("../escape", 0o100644, b"x", 1, 1)],
                    [("a/../../escape", 0o100644, b"x", 1, 1)],
                    [("link", 0o120777, b"/tmp", 1, 1), ("link/x", 0o100644, b"x", 1, 2)],
                    [("etc", 0o040755, b"", 2, 1), ("etc/a", 0o100644, b"x", 1, 2), ("etc/a", 0o100644, b"y", 1, 3)],
                    [("a", 0o100644, b"", 2, 1)]):
            rc, _, err, root = self.extract(bad)
            self.assertNotEqual(rc, 0, bad)
            self.assertFalse(Path("/tmp/x").exists() and Path("/tmp/x").read_bytes() == b"x")
            self.assertFalse((root.parent / "escape").exists(), bad)

    def test_not_newc(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        Path(d, "a.xz").write_bytes(lzma.compress(b"070707" + b"0" * 200))
        Path(d, "r").mkdir()
        rc, _, err = self.sh('cpio_extract "$1" "$2"', args=(str(Path(d, "a.xz")), str(Path(d, "r"))))
        self.assertNotEqual(rc, 0)
        self.assertIn("not a newc archive", err)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for p in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(p)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: zimaos-bootstrap-qemu.sh TEST_IMG IMAGE WORK_DIR [PORT]", r.stderr)

    def test_qemu_rehearsal(self):
        # One ZimaOS-layout disk only, Secure Boot supported but off, the serial
        # the bootstrap is given, the drive staged as mybig512 is.
        self.assertIn("SERIAL=BKOZIMATEST HOST=zimatest", QTEXT)
        self.assertIn("OVMF_CODE_4M.secboot.fd", QTEXT)
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"', QTEXT)
        self.assertIn('P=$B/backshot1/zimaos', QTEXT)
        self.assertIn("bash $P/zimaos-bootstrap.sh $SERIAL $P/$(basename \"$IMAGE\") $KD $HOST", QTEXT)
        self.assertIn("bash $P/zimaos-bootstrap.sh --detach $SERIAL $P/$(basename \"$IMAGE\") $KD $HOST", QTEXT)
        self.assertIn("/run/bko-zimaos-run/exit", QTEXT)
        # The old disk: LUKS left open, stale ext4 where p4-p6 start, old NVRAM
        # entries; the decoy with a fixed GUID refused first.
        for want in ("cryptsetup open", "STALE_MIB=(6297 6321 12465)", "-L OldOS", "uuid=$SYSTEM1",
                     "already carries ZimaOS's fixed partition GUIDs", "the old LUKS mapping is closed",
                     "the old NVRAM entries are gone", "p4, p5 and p6 carry no signature"):
            self.assertIn(want, QTEXT)
        self.assertNotIn("swapon", QTEXT)
        # Startup done before every boot's checks.
        self.assertEqual(re.findall(r"^\s*(wait_boot|zimaos_checks) (\S+)$", QTEXT, re.M),
                         [("wait_boot", "zimaos"), ("zimaos_checks", "zimaos"),
                          ("wait_boot", "zimaos-again"), ("zimaos_checks", "zimaos-again")])
        self.assertIn("systemctl is-system-running --wait", QTEXT)
        self.assertEqual(re.findall(r"^\s*vm (\S+)(?: (\S+))?$", QTEXT, re.M),
                         [("rescue", "rescue"), ("zimaos", ""), ("zimaos-again", "")])
        self.assertIn("grep -qx BKO-ZIMAOS-INSTALL-OK", QTEXT)
        self.assertIn("no loop device is left on the image", QTEXT)
        self.assertEqual(QTEXT.rstrip().splitlines()[-1], "echo PASS")
        self.assertIn("PORT=${4:-2985}", QTEXT)
        # Each ssh to the slirp guest under timeout.
        for line in QTEXT.splitlines():
            if re.search(r"\bssh \"\$\{OPTS", line):
                self.assertIn("timeout --foreground", line)


SFDISK = shutil.which("sfdisk") or next((p for p in ("/usr/sbin/sfdisk", "/sbin/sfdisk") if os.path.exists(p)), None)


class Space(unittest.TestCase):
    """What keeps the rehearsal small: zeroes allocate nothing, no copy of
    TEST_IMG (the stick is an overlay over it), an early check of the space."""

    def test_zeroes_allocate_nothing(self):
        self.assertIn("local z=discard=unmap,detect-zeroes=unmap", QTEXT)
        for f in ("$INTERNAL", "$W/$BIG.raw", "$W/stick.qcow2"):
            self.assertIn(f"file={f},$z\"", QTEXT)
        # The 64 MiB decoy as it was.
        self.assertIn('file=$W/decoy.raw" -device', QTEXT)
        # The bootstrap itself zeroes p4-p6 with dd of /dev/zero, which QEMU
        # turns into unallocated zero clusters; its script is the Thinkpad's.
        self.assertIn('dd if=/dev/zero of="$(part $i)" bs=1M', SCRIPT.read_text())
        self.assertIn("p4, p5 and p6 carry no signature (zeroed)", QTEXT)

    def test_no_copy_of_test_img(self):
        self.assertNotRegex(QTEXT, r'cp "\$IMG"')
        self.assertIn('qemu-img create -q -f qcow2 -F raw -b "$IMG" "$W/stick-key.qcow2"', QTEXT)
        self.assertIn('qemu-img create -q -f qcow2 -F qcow2 -b "$W/stick-key.qcow2" "$W/stick.qcow2" 16G', QTEXT)
        head = QTEXT.split("\nset -euo pipefail\n", 1)[0]
        self.assertIn("--reserve 8 10", head)
        self.assertIn("(read, never\n# written", head)

    @unittest.skipUnless(SFDISK and shutil.which("qemu-img"), "no sfdisk or qemu-img")
    def test_stick_overlay(self):
        # The stick block on a small GPT image, add-ssh-key.sh replaced by one
        # that writes a marker into partition 3 (as its mcopy does): the
        # overlay reads as TEST_IMG with that partition keyed, TEST_IMG unchanged.
        block = QTEXT[QTEXT.index("# The stick, with no copy of TEST_IMG"):QTEXT.index("INTERNAL=$D/internal.qcow2")]
        with tempfile.TemporaryDirectory() as d:
            img, w = Path(d, "test.img"), Path(d, "w")
            w.mkdir()
            with open(img, "wb") as f:
                f.write(os.urandom(12 * 1048576))
            subprocess.run([SFDISK, "-q", "--label", "gpt", str(img)], input="start=2048,size=4096\nsize=4096\nsize=6144\n",
                           text=True, check=True, capture_output=True)
            orig = img.read_bytes()
            fake = Path(d, "add-ssh-key.sh")
            fake.write_text("#!/bin/bash\nset -e\n[[ $1 == --host-key ]] && shift 2\n"
                            f"s=$({SFDISK} -J \"$1\" | python3 -I -c 'import json,sys; print(json.load(sys.stdin)[\"partitiontable\"][\"partitions\"][2][\"start\"])')\n"
                            "printf KEYED | dd of=\"$1\" bs=512 seek=$((s + 3)) conv=notrunc status=none\n")
            fake.chmod(0o755)
            script = ('set -euo pipefail\ndie() { echo "die: $*" >&2; exit 1; }\n' + block +
                      'qemu-img convert -f qcow2 -O raw "$W/stick-key.qcow2" "$W/out.raw"\n')
            env = dict(os.environ, IMG=str(img), W=str(w), K=d, HERE=d, ADD_SSH_KEY=str(fake),
                       PATH=os.environ["PATH"] + os.pathsep + "/usr/sbin:/sbin")
            r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=120, env=env)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(img.read_bytes(), orig)
            out = Path(w, "out.raw").read_bytes()
            at = (10240 + 3) * 512     # partition 3's start, and the marker's sectors in
            self.assertEqual(out, orig[:at] + b"KEYED" + orig[at + 5:])
            self.assertFalse(Path(w, "stick-keys.raw").exists())
            info = subprocess.run(["qemu-img", "info", "-U", "--backing-chain", str(Path(w, "stick.qcow2"))],
                                  capture_output=True, text=True, check=True).stdout
            self.assertIn(str(img), info)
            self.assertIn("stick-key.qcow2", info)
            self.assertRegex(info, r"virtual size: 16 GiB")
            # The overlay holds only partition 3's bytes, not a copy.
            self.assertLess(Path(w, "stick-key.qcow2").stat().st_blocks * 512, 4 * 1048576)


def qfn(name):
    """A function of the rehearsal script, from `NAME() {` to its closing brace."""
    return re.search(rf"(?ms)^{re.escape(name)}\(\) \{{.*?^\}}$", QTEXT).group(0)


def heredoc(var):
    """VAR=$(cat <<'EOS' ... EOS)'s body."""
    return re.search(rf"(?ms)^{var}=\$\(cat <<'EOS'\n(.*?)\nEOS\n\)$", QTEXT).group(1)


CHECK = 'fails=()\ncheck() { if "${@:2}"; then echo "ok $1"; else echo "FAIL $1"; fi; }\n'


@unittest.skipUnless(BASH, "needs bash")
class G3(unittest.TestCase):
    """G3=1: the testbed g3's layout (SATA, the drive on the stick, the stick first)."""

    def sh(self, script, *args, env=None, cwd=None):
        e = {**os.environ, **(env or {})}
        e["PATH"] += os.pathsep + "/usr/sbin:/sbin"
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + script, "x", *args], capture_output=True, text=True,
                              timeout=120, env=e, cwd=cwd)

    def vm_args(self, g3, *args):
        """What vm() gives QEMU."""
        with tempfile.TemporaryDirectory() as d:
            q = Path(d, "qemu-system-x86_64")
            q.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
            q.chmod(0o755)
            r = self.sh(qfn("vm") + '\nvm "$@"; wait; cat "$W/qemu-$1.log"', *args,
                        env=dict(PATH=d + os.pathsep + os.environ["PATH"], W=d, INTERNAL="/d/internal.qcow2", G3=g3, OVMF="/ovmf", PORT="1",
                                 SERIAL="BKOZIMATEST", STICK_SERIAL="BKOSTICK", BIG="bs1-g3test" if g3 else "mybig512"))
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.replace(d, "W")

    def test_vm_unset_is_the_a100s(self):
        a = self.vm_args("", "rescue", "rescue")
        z = "discard=unmap,detect-zeroes=unmap"
        devs = [x for x in a.splitlines() if x.startswith(("if=none", "nvme", "usb-storage", "ide-hd"))]
        self.assertEqual(devs, [
            f"if=none,id=internal,format=qcow2,file=/d/internal.qcow2,{z}", "nvme,drive=internal,serial=BKOZIMATEST",
            f"if=none,id=stick,format=qcow2,file=W/stick.qcow2,{z}", "usb-storage,bus=usb.0,drive=stick,bootindex=1",
            f"if=none,id=big,format=raw,file=W/mybig512.raw,{z}", "usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512",
            "if=none,id=decoy,format=raw,file=W/decoy.raw", "usb-storage,bus=usb.0,drive=decoy,serial=BKODECOY"])
        a = self.vm_args("", "zimaos")
        self.assertIn("nvme,drive=internal", a)
        self.assertNotIn("usb-storage", a)

    def test_vm_g3(self):
        a = self.vm_args("1", "rescue", "rescue")
        self.assertIn("\nide-hd,bus=ide.0,drive=internal,serial=BKOZIMATEST\n", a)
        self.assertIn("\nusb-storage,bus=usb.0,drive=stick,serial=BKOSTICK,bootindex=1\n", a)
        self.assertIn("drive=decoy", a)
        self.assertNotRegex(a, "nvme|id=big")
        # ZimaOS boots with the stick plugged in, and with no bootindex: it
        # would take ZimaOS's own entry from BootOrder.
        a = self.vm_args("1", "zimaos")
        self.assertIn("\nusb-storage,bus=usb.0,drive=stick,serial=BKOSTICK\n", a)
        self.assertNotRegex(a, "nvme|id=big|bootindex|decoy")

    def test_bad_g3(self):
        r = subprocess.run([BASH, str(QEMU), "a", "b", "c"], capture_output=True, text=True, timeout=30, env=dict(os.environ, G3="yes"))
        self.assertEqual(r.returncode, 2)
        self.assertIn("HARNESS: G3 is 1 or unset", r.stderr)

    def test_default_has_no_g3_step(self):
        # Each call of a g3_ function outside them is behind G3.
        body = re.sub(r"(?ms)^g3_\w+\(\) \{.*?^\}$", "", QTEXT.split("\nset -euo pipefail\n", 1)[1])
        for line in body.splitlines():
            if re.search(r"\bg3_\w+", line) and not line.lstrip().startswith(("#", "g3_zimaos ")):
                self.assertRegex(line, r"^\s*(\[\[ -z \$G3 \]\] \|\||if \[\[ -n \$G3 \]\]; then) ", line)
        self.assertIn("[[ -n $G3 ]] || return 0", qfn("g3_zimaos"))

    def test_partition_names(self):
        # The old disk's partitions, and TP: p before the number only after a digit.
        line = re.search(r"(?m)^case \$d in .*?esac", QTEXT).group(0)
        for d, p in (("/dev/nvme0n1", "/dev/nvme0n1p"), ("/dev/sda", "/dev/sda")):
            self.assertEqual(self.sh(f"d={d}\n{line}\necho $p").stdout.strip(), p)
        self.assertNotIn("${TDEV}p1", QTEXT)
        on = "harness() { echo \"H $*\"; exit 2; }\non() { printf '%s\\n' \"$OUT\"; }\nSERIAL=BKOZIMATEST\n"
        r = self.sh(on + qfn("g3_disk") + '\ng3_disk; echo "$TDEV $TP"', env={"OUT": "sda BKOSTICK usb\nsdb BKOZIMATEST sata\nsr0  sata"})
        self.assertEqual(r.stdout.splitlines()[-1], "sdb sdb", r.stderr)
        for out in ("sda BKOSTICK usb", "nvme0n1 BKOZIMATEST nvme", "sdb BKOZIMATEST usb"):
            self.assertEqual(self.sh(on + qfn("g3_disk") + "\ng3_disk", env={"OUT": out}).returncode, 2, out)

    def test_the_stick_first(self):
        f = qfn("g3_firmware")
        self.assertIn('bash "$t/bs1-stick-switch" internal', f)
        self.assertIn('efi.write("SysPrep0000", option)', f)
        self.assertIn('efi.write("SysPrepOrder", struct.pack("<H", 0))', f)
        self.assertIn(r'"\\EFI\\BOOT\\BOOTX64.EFI"', f)
        for n in ("bs1-common", "bs1-efi", "bs1-stick-switch"):
            self.assertTrue((QEMU.parent / "backshot1" / n).is_file())
        efi = (QEMU.parent / "backshot1" / "bs1-efi").read_text()
        for fn in ("ensure_mounted", "load_option", "write", "show_path", "parse_option"):
            self.assertIn(f"\ndef {fn}(", efi)
        # Set once the drive is unmounted, before the stick goes off.
        self.assertLess(QTEXT.index('"the drive unmounts (the image isn\'t busy)"'), QTEXT.index("[[ -z $G3 ]] || g3_firmware"))
        self.assertLess(QTEXT.index("[[ -z $G3 ]] || g3_firmware"), QTEXT.index("\nvm_off backotter"))

    @unittest.skipUnless(SFDISK and shutil.which("qemu-img"), "no sfdisk or qemu-img")
    def test_stick_partition_4(self):
        with tempfile.TemporaryDirectory() as d:
            img = Path(d, "test.img")
            with open(img, "wb") as f:
                f.write(os.urandom(12 * 1048576))
            subprocess.run([SFDISK, "-q", "--label", "gpt", str(img)], input="start=2048,size=4096\nsize=4096\nsize=6144\n",
                           text=True, check=True, capture_output=True)
            orig = img.read_bytes()
            r = self.sh('qemu-img create -q -f qcow2 -F raw -b "$IMG" "$W/stick.qcow2"\nbytes=$(stat -c %s "$IMG")\n' + qfn("g3_stick") +
                        '\ng3_stick\nqemu-img convert -O raw "$W/stick.qcow2" "$W/out.raw"', env=dict(W=d, IMG=str(img), G3_STICK_GIB="1"))
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(img.read_bytes(), orig)
            self.assertFalse(Path(d, "g3-table.raw").exists())
            out = Path(d, "out.raw")
            self.assertEqual(out.stat().st_size, 1 << 30)
            self.assertIn("No errors", subprocess.run([SFDISK, "--verify", str(out)], capture_output=True, text=True).stdout)
            parts = re.findall(r"start= *(\d+), size= *(\d+)", subprocess.run([SFDISK, "-d", str(out)], capture_output=True, text=True).stdout)
            self.assertEqual(parts[:3], [("2048", "4096"), ("6144", "4096"), ("10240", "6144")])
            self.assertEqual(len(parts), 4)
            self.assertGreater(int(parts[3][1]) * 512, (1 << 30) - 20 * 1048576)
            with open(out, "rb") as f:      # the three partitions as they were
                f.seek(2048 * 512)
                self.assertEqual(f.read(14336 * 512), orig[2048 * 512:16384 * 512])

    @unittest.skipUnless(shtools.gnu("find"), "no GNU find here (G3_SENTINEL's find -printf)")
    def test_sentinel(self):
        plant = re.search(r"(?s)<<'EOS' \|\| harness \"can't plant.*?\n(.*?)\nEOS\n", qfn("g3_plant")).group(1)
        with tempfile.TemporaryDirectory() as d:
            run = Path(d, "runs", "sentinel-1.0-20260101-000000")
            r = self.sh(plant, str(run))
            self.assertEqual(r.returncode, 0, r.stderr)

            def record():
                return self.sh(heredoc("G3_SENTINEL"), str(run)).stdout
            a = record()
            self.assertEqual(len(a.splitlines()), 19)
            self.assertIn('== 19 ]] || harness "the sentinel run\'s record isn\'t whole', qfn("g3_plant"))
            self.assertNotIn((run / "repo-password").read_text(), a)
            (run / "layout.json").read_text()
            self.assertEqual(record(), a)    # reading changes nothing
            for change in (lambda: (run / "baseline/unlock.txt").chmod(0o600), lambda: (run / "new").write_text("x"),
                           lambda: (run / "PHASE1_OK").write_text("y"), lambda: (run / "baseline/link").unlink()):
                before = record()
                change()
                self.assertNotEqual(record(), before)

    UUID = "275ad422-e7df-4e8c-a8f7-54ebd4523eae"

    def verdict(self, f):
        v = self.sh(CHECK + "STICK_SERIAL=BKOSTICK BIG=bs1-g3test\n" + qfn("g3_verdict") + '\ng3_verdict boot "$1"', str(f))
        self.assertEqual(v.returncode, 0, v.stderr)
        return [l for l in v.stdout.splitlines() if l.startswith("FAIL")], v.stdout

    @unittest.skipUnless(os.path.exists("/proc/self/mountinfo"), "G3_MOUNTS reads Linux's /proc (none here)")
    def test_mounts_seen(self):
        # G3_MOUNTS against this machine's own mount table: / as if it were the stick's.
        dev = next((l.split()[2] for l in open("/proc/self/mountinfo") if l.split()[4] == "/"), None)
        if dev is None:
            self.skipTest("no / in mountinfo")
        with tempfile.TemporaryDirectory() as d:
            # As util-linux's: -l and -r exclude each other.
            Path(d, "lsblk").write_text(f"""#!/bin/sh
case $1 in -*l*r*|-*r*l*) echo "lsblk: mutually exclusive arguments" >&2; exit 1 ;; esac
case "$*" in
*NAME,SERIAL*) printf 'sda BKOZIMATEST\\nsdb BKOSTICK\\n' ;;
"-lno NAME /dev/sdb") printf 'sdb\\nsdb1\\nsdb2\\nsdb3\\n'; [ -z "${{DEV4:-}}" ] || echo sdb4 ;;
*MAJ:MIN,NAME*) printf '250:1 sdb\\n%s sdb2\\n' "${{DEV2:-250:3}}"; [ -z "${{DEV4:-}}" ] || echo "$DEV4 sdb4" ;;
esac
""")
            Path(d, "sfdisk").write_text("""#!/bin/sh
[ "$*" = "--dump /dev/sdb" ] || exit 1
printf 'label: gpt\\nsector-size: 512\\n\\n/dev/sdb1 : start=          64, size=     1964056, type=E, attrs="GUID:60"\\n'
printf '/dev/sdb4 : start=     2500608, size=    81383424, type=0, name="bs1"\\n'
""")
            Path(d, "blkid").write_text(f"""#!/bin/sh
[ "$*" = "-p -n ext4 -O $((2500608 * 512)) -S $((81383424 * 512)) -o export /dev/sdb" ] || exit 2
printf 'DEVNAME=/dev/sdb\\nLABEL=%s\\nUUID={self.UUID}\\nTYPE=ext4\\n' "${{LABEL4:-bs1-g3test}}"
""")
            log = "[ -n \"${NOLOG:-}\" ] || echo '%sEXT4-fs (sda7): mounted filesystem x'\n[ \"${WAS:-}\" != %s ] || echo \"%sEXT4-fs (${AS:-sdb4}): mounted filesystem " + self.UUID + " r/w\"\n"
            Path(d, "journalctl").write_text("#!/bin/sh\n" + log % ("", "journal", ""))
            Path(d, "dmesg").write_text("#!/bin/sh\n" + log % ("[    1.5] ", "dmesg", "[   12.25] "))
            for n in ("lsblk", "sfdisk", "blkid", "journalctl", "dmesg"):
                Path(d, n).chmod(0o755)
            f = Path(d, "m.txt")
            sees, kernel, never = "ZimaOS sees the stick", "isn't in ZimaOS's kernel", "nothing on ZimaOS has it mounted"
            for env, serial, bad in (({}, "BKOSTICK", []),
                                     # Another partition of the stick mounted: only listed.
                                     ({"DEV2": dev}, "BKOSTICK", []),
                                     ({"DEV4": "250:5"}, "BKOSTICK", [kernel]), ({"DEV4": dev}, "BKOSTICK", [kernel, never]),
                                     ({"WAS": "journal"}, "BKOSTICK", [never]), ({"WAS": "dmesg"}, "BKOSTICK", [never]),
                                     # Under another name: by its UUID.
                                     ({"WAS": "dmesg", "AS": "sdc4"}, "BKOSTICK", [never]),
                                     # Not on the stick, no kernel log, or no look: nothing is known.
                                     ({"LABEL4": "other"}, "BKOSTICK", [sees, never]),
                                     ({"NOLOG": "1"}, "BKOSTICK", [never]), ({}, "OTHER", [sees, kernel, never])):
                e = dict(os.environ, PATH=d + os.pathsep + os.environ["PATH"], **env)
                r = subprocess.run(["sh", "-s", "--", serial, "bs1-g3test"], input=heredoc("G3_MOUNTS"), capture_output=True, text=True, timeout=60, env=e)
                f.write_text(r.stdout + r.stdout)      # two looks
                self.assertNotIn("sda7", r.stdout)
                fails, out = self.verdict(f)
                self.assertEqual(len(fails), len(bad), (env, r.stdout, out))
                for want, got in zip(bad, fails):
                    self.assertIn(want, got)
                if env.get("DEV2"):
                    self.assertRegex(out, r"(?m)^    sdb2 / ")
            # Nothing read (no SSH): no pass.
            f.write_text("")
            self.assertEqual(len(self.verdict(f)[0]), 3)
            good = f"UPTIME 130\nSTICK sdb\nPARTS sdb1 sdb2 sdb3\nONDISK 4 {self.UUID}\nSCANNED 900 4\nKLOG 2\n"
            f.write_text(good)
            self.assertEqual(self.verdict(f)[0], [])
            # Any look of several counts, not the last alone.
            for a, b, bad in (("SCANNED 900 4", "SCANNED 0 4", [never]), ("SCANNED 900 4", "SCANNED 900 0", [never]), ("SCANNED 900 4\n", "", [never]),
                              ("PARTS sdb1 sdb2 sdb3\n", "", [sees, kernel]), ("sdb2 sdb3\n", "sdb2 sdb3 sdb4\n", [kernel]),
                              ("SCANNED", "MOUNTED loop0 /DATA/.media/bs1-g3test ext4 rw\nSCANNED", [never]),
                              ("SCANNED", "MOUNTED /dev/sdb4 /mnt/a ext4 rw\nSCANNED", [never])):
                self.assertIn(a, good)
                # A look that failed shows only as the last one where it is a number.
                f.write_text(good.replace(a, b) + (good if a == "SCANNED" or "sdb4" in b else ""))
                fails, out = self.verdict(f)
                self.assertEqual(len(fails), len(bad), (a, b, out))
                for want, got in zip(bad, fails):
                    self.assertIn(want, got)

    def test_seed_seen(self):
        fn = (CHECK + 'on() { cat "$D/said"; }\n' + qfn("g3_seed") + '\ng3_seed boot "$D/g3-hide-boot.txt"')
        unit = "UNIT zimaos-local-storage{} {} /etc/systemd/system/zimaos-local-storage{}.service.d/50-bs1-hide-drive.conf\n"
        good = "## /run/bs1-drive-hidden\nsdb4 partition 4 of sdb\n## journal\n" + unit.format("-first", "active", "-first") + unit.format("", "active", "")
        for text, n in ((good, 0), (good.replace("sdb4 partition 4 of sdb\n", "cat: no such file\n"), 1), (good.replace("first active", "first failed"), 1),
                        (good.replace("/etc/systemd/system/zimaos-local-storage.service.d/50-bs1-hide-drive.conf", ""), 1), ("", 2)):
            with tempfile.TemporaryDirectory() as d:
                Path(d, "said").write_text(text)
                r = self.sh(fn, env=dict(D=d))
                self.assertEqual((r.returncode, r.stdout.count("FAIL")), (0, n), (text, r.stdout, r.stderr))
        # The words are the helper's, the paths the seed's.
        boot = (QEMU.parent / "zimaos-bootstrap.sh").read_text()
        self.assertIn('echo "$1 partition $n of $disk" >>"$SEEN"', boot)
        for want in ("SEEN=/run/bs1-drive-hidden ", "logger -t bs1-hide-drive ", '/50-bs1-hide-drive.conf"'):
            self.assertIn(want, boot)
        self.assertIn('g3_seed "$1" "$W/g3-hide-$1.txt"', qfn("g3_zimaos"))

    def test_lsblk_options(self):
        # util-linux's lsblk refuses -l with -r; so does the real one here.
        for text in (QTEXT, (QEMU.parent / "zimaos-restore-qemu.sh").read_text(), (QEMU.parent / "zimaos-bootstrap.sh").read_text()):
            words = re.findall(r"\blsblk((?: -[A-Za-z]+)+)", text)
            self.assertTrue(words)
            for w in words:
                self.assertFalse("l" in w and "r" in w, w)
        if shutil.which("lsblk"):
            for opts in set(re.findall(r"lsblk (-ln?p?o) ", QTEXT)):
                r = subprocess.run(["lsblk", opts, "NAME"], capture_output=True, text=True, timeout=30)
                self.assertNotIn("mutually exclusive", r.stderr)

    def test_grub_seen_leaving(self):
        msg = b"BackShot1: leaving the stick for the internal disk. Press Esc for the rescue\r\n system."
        self.assertIn(msg[:50].decode(), (QEMU.parent / "backshot1" / "bs1-stick-switch").read_text())
        with tempfile.TemporaryDirectory() as d:
            f = Path(d, "c.log")
            for data, n in ((b"GNU GRUB\r\n\0BackOtter", 0), (b"\x1b[2J\x1b[01;01H" + msg + b"\r\n5 seconds\xff", 1),
                            (b"a\r\n".join([msg, msg]), 2), (b"BackShot1: leaving \x1b[0mthe sti\r\nck for the internal disk", 1)):
                f.write_bytes(data)
                self.assertEqual(self.sh(qfn("g3_left") + '\ng3_left "$1"', str(f)).stdout.strip(), str(n), data)


class SecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """The Secure Boot refusal (secure_boot_on, run on the rescue stick, whose
    od is uutils'): fails closed, as ZimaOS's GRUB isn't signed; checked once
    efivarfs is mounted, before the disk is erased."""
    SB_TEXT = TEXT
    SB_ASSIGN = "SB_VAR="
    SB_CALL = 'if secure_boot_on "$SB_VAR"; then\n    die "Secure Boot is on'
    SB_AFTER = ("findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs",)
    SB_BEFORE = ('step "erasing $DISK',)

    def sb_body(self):
        return function("secure_boot_on")

    def sb_run(self, v, first):
        return shtools.sb_check(function("die") + self.sb_body(), v, first, bash=BASH)


if __name__ == "__main__":
    unittest.main()
