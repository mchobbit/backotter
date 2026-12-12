"""zimaos-bootstrap.sh (testvm/realworld: ZimaOS 1.8.1 on the Thinkpad, the
Lenovo A100, from the rescue stick, laid out as ZimaOS's own installer's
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
from pathlib import Path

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
        self.accepted("S7XMNF0Y787118", img, "/mnt/bs1-backup/backshot1/keys", "thinkpad")
        self.accepted("BKOZIMATEST", img, "/mnt/bs1-backup/backshot1/keys", "zimatest")
        self.accepted("--detach", "S7XMNF0Y787118", img, "/mnt/bs1-backup/backshot1/keys", "thinkpad")

    def test_bad_command_lines(self):
        img, keys = "/x/z.img", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", img, keys)
        self.refused("usage:", "S7XMNF0Y787118", img, keys, "thinkpad", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", img, keys, "thinkpad")
        self.refused("isn't a plain serial number", "S7X;rm", img, keys, "thinkpad")
        self.refused("isn't a plain serial number", "--bogus", img, keys, "thinkpad")
        self.refused("usage:", "--detach", "S7XMNF0Y787118", img, keys)
        self.refused("usage:", "S7XMNF0Y787118", "--detach", img, keys, "thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "Thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "-thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", img, keys, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "z.img", keys, "thinkpad")
        self.refused("absolute paths", "S7XMNF0Y787118", img, "keys", "thinkpad")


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
        code = [l for l in TEXT.splitlines() if not l.lstrip().startswith("#")]
        bare = [l for l in code if "udevadm settle" in l and not l.startswith("settle() {")]
        self.assertEqual(bare, [])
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
        text = self.out("hostname_helper thinkpad")
        self.assertTrue(text.startswith("#!/bin/bash\n"))
        self.assertIn("\nHOSTNAME=thinkpad\n", text)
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


if __name__ == "__main__":
    unittest.main()
