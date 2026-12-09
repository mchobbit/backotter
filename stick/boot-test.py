#!/usr/bin/env python3
"""Boot a BackOtter image in QEMU and check the live system from inside.

Usage: boot-test.py IMG {uefi-secureboot,uefi,bios} [--media {usb,cdrom}]
                     [--log FILE] [--timeout S] [--manifest FILE] [--arch {amd64,arm64}]
                     [--other-stick IMG2 [--no-esp-menu] [--tmp-gib G]] [--zoo DIR]
                     [--toram [--repo-disk] | --low-memory] [--swap-disk]

Watches the first serial port (an image from "make-img.sh --test" boots with a
console there), picks "Shell" in BackOtter's console menu, runs the checks,
and powers off.  Exits 0 if the system came up and every check passed.  It
can also log in at a plain login prompt, for images without BackOtter's
layer, such as the stock Ubuntu ISO.

By default the image is a 16 GB USB stick, as if written to one raw: writes go
to a throwaway copy-on-write overlay, and the config partition checks run.
--media cdrom attaches it as a CD instead (as a BMC's virtual media may),
which has no partitions.

--other-stick IMG2 (Linux, USB) plugs a second stick in too: a copy of IMG2
in TMPDIR with its own GPT GUIDs (sgdisk -G, sector 0 kept), and
"hostname=bkoothers" for "hostname=backotter" in its boot menu, behind its own
overlay, on virtio-scsi in a PCI slot before the USB controller's: the
firmware boots IMG, but Linux (and casper's search) finds IMG2 first, every
time, and so does GRUB under UEFI, which lists disks by device path, so that
a search of the disks finds IMG2's menu.  Under UEFI IMG2 has boot index 1,
so that OVMF connects it, and no EFI/ on its EFI partition, so that OVMF
can't boot it and boots IMG (boot index 2).  Under BIOS it has boot index 2
(SeaBIOS would boot it), and GRUB's first disk is the one SeaBIOS booted.  Then
PLATFORM/two-stick-checks.sh checks that the system came up from IMG through
IMG's menu (docs/design/ro-boot.md, "Two sticks").  IMG2 may be IMG itself: the same build on a second stick, which
only GRUB's live-media= tells apart.  The disks' serials say which is which:
BKOBOOT the booted one, BKOOTHER the other.  --no-esp-menu removes
boot/grub from IMG's EFI partition (in a copy too), as on an image from
before ESP_CFG, so that its GRUB searches the disks itself and, under UEFI,
finds IMG2's menu: the system comes up from IMG2, by design.  So under UEFI
PLATFORM/oldmenu-checks.sh replaces two-stick-checks.sh and the hostname and
live-media checks: IMG2's menu (hostname=bkoothers) named no partition (no
live-media=), and bko-stick-backup --dry-run refuses.  Under BIOS GRUB doesn't
search, and the usual checks apply.

Each such copy is made only when it fits in its file system's free space and,
with --tmp-gib G (stick/boot-modes.sh gives it when TMPDIR is its reservation's
RAM directory), in what TMPDIR has left of G GiB; else the mode fails at once,
before QEMU starts, and says so, rather than fill a shared RAM disk.

--zoo DIR (stick/boot-modes.sh gives it to every mode: docs/design/ro-boot-other.md,
"Regression guard") attaches ro-boot-zoo's seeded disks from DIR, the folder
`vm-store ensure ro-boot-zoo@VID` prints: zoo.qcow2 on NVMe (serial BKOZOO) and
usbzoo.qcow2 as a removable USB stick (BKOUSBZOO; under --media cdrom on a USB
controller of its own, the CD still booting first), as testvm/realworld/ro-boot-zoo.py attached them, each
through its own writethrough overlay in TMPDIR (stick/zoo_guard.py).  Once QEMU
has exited, each written extent of an overlay is mapped to the partition (or the
GPT and gaps) it falls in: any fails the mode, one "ro-boot-zoo: FAIL pN (GPT
NAME) B blocks (...)" line each; else "ro-boot-zoo: ok".  The power-off: after
the checks the guest is told to power off and QEMU gets 60 s to end; only then,
or at once after a failed boot, a timeout or a stop, is QEMU killed.  Every
write QEMU was given is in the overlay by then (writethrough); a write the guest
still held in its own cache when QEMU was killed is not seen.

--toram (Linux, USB; docs/design/rescue-ram.md) boots the "run from RAM" serial
entry, bko-rescue-toram-serial: the menu's "set default=N" (make-img.sh --test's
serial entry) is made that entry's number in the stick's overlay, the image
untouched.  linux/toram-checks.sh then checks that casper copied only the
squashfs files and .disk/ into a tmpfs at /cdrom and let go of the stick, that
the stick tools still find it (bko-stick-lib's live_medium), and records the RAM
the copy takes.  Then the stick is unplugged (QMP device_del, on a socket in
TMPDIR) and linux/toram-pulled-checks.sh checks that the system and SSH go on,
and that the stick tools say the stick is gone.  The live-media, marker and
initrd checks, which read the stick's /cdrom, are left out (TORAM_DROPS).
--low-memory boots the same entry in a guest with less memory than casper's
copy needs (low_memory_mib: the squashfs files and .disk/, rounded up to 64
MiB, and 64 MiB more): casper must warn, stay on the stick and boot
(linux/lowmem-checks.sh, with all the usual checks).

--repo-disk (with --toram; docs/design/rescue-ram.md, R5) seeds the stick's
config partition, in its overlay, with machine REPO_ID, whose system.json names
a rustic-bko repository, and makes that repository: a small backup (a text file
and a 3 MiB blob) by the image's own rustic-bko (backotter/bin/ on its config
partition, read with mtools), in an ext4 file system (mkfs.ext4 -d) on a 256
MiB raw disk in TMPDIR.  Before the stick is pulled, linux/ramcopy-checks.sh
checks the copy key-access made of the partition at boot and that nothing of it
is mounted; after toram-pulled-checks.sh the repository disk is plugged in (QMP
blockdev-add and device_add, a USB disk, serial BKOREPO), and
linux/toram-repo-checks.sh checks that bko-holt stick reads the copy
(config_from ram_copy) with that machine, that nothing of the config partition
is mounted, and that the backup restores from that disk with no stick; then it
puts a restore log and a bug report to wait for the stick in
/run/backotter/pending, as bko-rescue leaves them.  Last, the stick is plugged
in again (QMP device_add, replug_stick) and linux/replug-checks.sh checks that
bko-rescue --save-pending writes them to the config partition and empties
pending/ (rescue-ram.md, L2).

--swap-disk (Linux) attaches a 64 MiB virtio disk (serial BKOSWAP) whose GPT
partition 1 is a Linux swap partition, and linux/swapdisk-checks.sh checks that
it is seen and left off (rescue-ram.md, R4; checks.sh asserts in every mode
that swapon lists only /dev/zram0).

--manifest FILE also types PLATFORM/manifest.sh after the checks, and writes
its "BKO-MF KEY VALUE" lines to FILE as a JSON object (ImgTest2's image
manifest: testvm/test2/t2lib/img.py compares them with the last one).

Needs: qemu-system-x86_64 and qemu-img, with KVM; for the UEFI modes, OVMF (Debian/Ubuntu
package "ovmf").  uefi-secureboot uses OVMF's Secure Boot build with
Microsoft's keys enrolled, so it boots the image's signed shim and kernel the
way a stock PC with Secure Boot on would.

--arch arm64 (the default on an aarch64 host) boots an arm64 image instead:
qemu-system-aarch64's virt machine with KVM, AAVMF (package "qemu-efi-aarch64";
uefi-secureboot is its build with Microsoft's keys), a USB stick on xHCI or a
SCSI CD, and the NIC without a boot ROM.  ARM64 has no BIOS mode.  On a
mixed-core host, run it where QEMU's CPUs are one core type (Bigfoot's
bko.slice): see docs/design/arm64.md.
"""

from __future__ import annotations

import argparse
import json
import mmap
import os
import re
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import zoo_guard  # noqa: E402  (stick/zoo_guard.py, beside this script)
PLATFORMS = ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku")
OVMF = "/usr/share/OVMF"
FIRMWARE = {
    "uefi-secureboot": ("OVMF_CODE_4M.secboot.fd", "OVMF_VARS_4M.ms.fd"),
    "uefi": ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd"),
}
# arm64's firmware, as testvm/vm-run takes it (docs/design/arm64.md, A0 and A1).
AAVMF = "/usr/share/AAVMF"
FIRMWARE_ARM64 = {
    "uefi-secureboot": ("AAVMF_CODE.ms.fd", "AAVMF_VARS.ms.fd"),
    "uefi": ("AAVMF_CODE.no-secboot.fd", "AAVMF_VARS.fd"),
}
ARCHES = ("amd64", "arm64")
# QEMU hardware for platforms that can't use the default, q35 with qemu-xhci:
# DragonFly 6.4's xhci enumerates no QEMU USB device (plain, behind a hub, or
# UAS), and on q35 its interrupts go astray (AHCI timeouts, then a hang just
# before it mounts root).  It boots on the older PC machine with EHCI.
# FreeBSD 15.1 reads QEMU's USB stick on xHCI garbled (umass: "bad CSW
# signature") unless kern.maxphys is cut to 64 KiB, and the root never
# mounts; on EHCI it boots as it would from a real stick.  illumos runs on
# the PC machine, as the omnios60 test guest does.
MACHINE = {"dragonfly": "pc", "illumos": "pc"}
USB_CONTROLLER = {"dragonfly": "usb-ehci", "freebsd": "usb-ehci"}
# Bytes a second to type at the serial console, for platforms that drop input
# coming faster than a real line would bring it: QEMU's serial port has no
# speed of its own, and DragonFly's sio buffers only a few dozen characters
# between interrupts.  960 is 9600 baud's pace, the line's speed on images
# before rescue-tui.md's open question 2 (115200 since): kept, as it is safe
# on both and the checks are typed short.
TYPING_RATE = {"dragonfly": 960}
# What wakes a console that went quiet.  NetBSD 11.1's com(4) on QEMU's 16550 now and then
# misses the port's interrupt (the netbsd-uefi flake, img-speed I4, 2026-11-27: about 1 boot
# in 125 with four guests on a busy host, BIOS and UEFI alike): the guest's output, or the
# rest of a line typed to it, then waits until another byte reaches the port, and the check
# timed out with the guest idle.  After QUIET_S seconds of silence the console gets ^T, the
# tty's status character: the kernel prints the foreground command (name, pid, wait channel:
# a real hang is then named in the log) and the shell reads nothing.  While waiting for a
# prompt it gets Enter instead: a fresh prompt, as when login's syslog line from ttyE1 lands
# just after the shell's and the prompt is no longer the last thing printed.  Never before
# BackOtter's menu: a key in the boot loader's countdown would stop it.
NUDGE = {"netbsd": "\x14"}
QUIET_S = 15
# Was a nudge's silence a stall?  "stall woken" when output other than ^T's own status line came
# within WOKEN_S s of a nudge (the held output let go), "slow, no stall" when only the status line
# did and the match came later (a check that was just slow).  An idle shell always answers Enter:
# with a prompt already heard (one a syslog line hid) that answer is no stall either.  t2's
# img.py counts the first kind.
WOKEN_S = 2.0
HIDDEN_PROMPT = re.compile(rb"[$#] ")
STATUS_LINE = re.compile(rb"(?:\^T)?\r?\n?load: [^\n]*(?:\n|$)")
# How the checks end, where "shutdown -p now" doesn't power off.
POWEROFF = {"linux": "poweroff", "illumos": "poweroff", "haiku": "shutdown -q"}
# Set by the casper.conf inside the server ISO's initrd (the installer layer's
# /etc/casper.conf says "ubuntu", but that copy isn't the one casper reads).
LIVE_USER = "ubuntu-server"
PROMPT = re.compile(rb"[$#] $")
# Linux's console has [1-5] since stick-backup-boot.md (item 5, the backup), and [1-6]
# when the stick holds a backup (stick-restore-boot.md, item 6, the restore); the others [1-4].
MENU = re.compile(rb"Choose \[1-[456]\]: ")
LOGIN = re.compile(rb"login: ")
# Linux, then the BSDs' panics (at a line's start, or after NetBSD's
# timestamp: not NetBSD's "ddb.onpanic: 1 -> 0"), debugger and root-device
# prompts.
FAILURE = re.compile(rb"Kernel panic|\(initramfs\) |BusyBox v[0-9]|(?:^|\] )panic: |^db> |mountroot> |root device: ", re.M)
# Computed by the guest, so the command's own echo can't match it.
DONE = re.compile(rb"BKO-42-DONE\r?\n")

# Each check prints one line: "BKO-CHECK <name> <ok|FAIL> <detail>".  The
# checks themselves are per platform: PLATFORM/checks.sh, then, on a USB
# stick, PLATFORM/config-checks.sh (the config partition).  The detail is cut
# to 400 characters: holt-features prints two whole feature lists
# (test_marker.py's test_holt_features_detail_is_kept_whole).
CHECK_FUNCTION = r"""
check() { n=$1; shift; if out=$(sh -c "$*" 2>&1); then r=ok; else r=FAIL; fi
          echo "BKO-CHECK $n $r $(echo "$out" | tr '\n' ' ' | cut -c1-400)"; }
"""
# The manifest's lines (--manifest): "BKO-MF <key> <value>", one per mf, "-" for
# what its command didn't print.  (Its stdin is /dev/null: a command that reads
# one mustn't eat what is typed next.)
MANIFEST_FUNCTION = r"""
mf() { n=$1; shift; out=$(sh -c "$*" 2>/dev/null </dev/null); echo "BKO-MF $n $(echo "${out:--}" | tr '\n' ' ' | cut -c1-200)"; }
"""
DONE_LINE = "echo BKO-$((6 * 7))-DONE"
# The menu entry --toram and --low-memory boot (make-img.sh), and the checks they leave
# out: these read the stick's own /cdrom, which run from RAM is a copy of only its
# squashfs files and .disk/ (docs/design/rescue-ram.md).
TORAM_ENTRY = b"bko-rescue-toram-serial"
TORAM_DROPS = {"ro-boot-initrd", "casper-identity", "marker", "live-media"}
# --repo-disk's machine (rescue-ram.md, R5d): its install ID, hostname, the
# repository's password, where the guest mounts the disk, and its file's text.
REPO_ID = "5d5d5d5d-0000-4000-8000-000000000005"
REPO_HOST = "r5d-repo"
REPO_PASSWORD = "bko-r5d-test"
REPO_URL = "/mnt/bko-repo/repo"
REPO_HELLO = "BackOtter R5d: restored with no stick"


class Console:
    """The guest's serial port, read through QEMU's stdout."""

    def __init__(self, proc: subprocess.Popen[bytes], log, rate: int | None = None,
                 nudge: str | None = None) -> None:
        self.proc = proc
        self.log = log
        self.buf = b""
        self.rate = rate
        self.nudge = nudge    # NUDGE's: sent after QUIET_S s of silence
        self.notes: list[str] = []

    def expect(self, *patterns: re.Pattern[bytes], timeout: float, nudge: str | None = None) -> int:
        """Wait until one of the patterns matches; return its index.  On a console with a
        nudge (NUDGE's), each QUIET_S s of silence sends it (or this wait's NUDGE; "" none),
        and self.notes says so: "stall woken" or "slow, no stall" (WOKEN_S)."""
        deadline = time.monotonic() + timeout
        assert self.proc.stdout is not None
        nudge = (self.nudge if nudge is None else nudge) if self.nudge else None
        last = time.monotonic()   # the last byte heard, or the last nudge
        nudged = 0
        answered = True           # something heard since the first nudge
        woken = False             # output besides the status line within WOKEN_S s of a nudge
        window: bytes | None = None   # what came since the last nudge, while within WOKEN_S
        window_end = 0.0

        def settle() -> None:
            nonlocal woken, window
            if window is not None and STATUS_LINE.sub(b"", window).strip():
                woken = True
            window = None
        while True:
            for i, pat in enumerate(patterns):
                m = pat.search(self.buf)
                if m:
                    self.buf = self.buf[m.end():]
                    settle()
                    if nudged:
                        what = (f"the console was quiet {QUIET_S:g} s waiting for {pat.pattern!r}: "
                                f"nudged {nudged} time(s) with {nudge!r}")
                        if woken:
                            self.notes.append(f"stall woken: {what}, and it answered within {WOKEN_S:g} s")
                        else:
                            self.notes.append(f"slow, no stall: {what}; nothing held back came at once")
                    return i
            now = time.monotonic()
            if window is not None and now > window_end:
                settle()
            left = deadline - now
            if left <= 0:
                why = f"no match for {[p.pattern for p in patterns]}"
                if nudged and not answered:
                    why += f"; the console stayed silent through {nudged} nudge(s) with {nudge!r}"
                    self.notes.append(why)
                raise TimeoutError(why)
            if nudge and now - last >= QUIET_S:
                settle()
                hidden = nudge == "\r" and HIDDEN_PROMPT.search(self.buf)
                self.send(nudge)
                if not nudged:
                    answered = False
                nudged += 1
                last = now
                if not hidden:
                    window, window_end = b"", now + WOKEN_S
            wait = min(left, 1.0, QUIET_S)
            if window is not None:
                wait = min(wait, max(0.0, window_end - now))
            ready, _, _ = select.select([self.proc.stdout], [], [], max(0.01, wait))
            if ready:
                chunk = os.read(self.proc.stdout.fileno(), 65536)
                if not chunk:
                    raise EOFError("QEMU exited")
                self.log.write(chunk)
                self.log.flush()
                self.buf = (self.buf + chunk)[-65536:]
                last = time.monotonic()
                answered = True
                if window is not None and last <= window_end:
                    window += chunk

    def send(self, text: str) -> None:
        assert self.proc.stdin is not None
        data = text.encode()
        step = 16 if self.rate else len(data)
        for i in range(0, len(data), step):
            self.proc.stdin.write(data[i:i + step])
            self.proc.stdin.flush()
            if self.rate:
                time.sleep(step / self.rate)


def host_arch() -> str:
    """The build host's architecture, in Debian's names: what --arch defaults to."""
    return "arm64" if os.uname().machine in ("aarch64", "arm64") else "amd64"


OTHER_HOSTNAME = b"hostname=bkoothers "    # as long as "hostname=backotter "


class NoRoom(Exception):
    """A copy for TMP that doesn't fit (room_for)."""


def tmp_used(top: str) -> int:
    """Bytes TOP holds, as du counts them: allocated blocks, a hard link once, this file
    system only.  Files that go while it looks (another mode's) are skipped."""
    seen, n = set(), 0
    dev = os.lstat(top).st_dev
    for root, dirs, files in os.walk(top):
        for name in dirs + files:
            try:
                st = os.lstat(os.path.join(root, name))
            except OSError:
                continue
            if st.st_dev != dev:
                if name in dirs:
                    dirs.remove(name)
                continue
            if (st.st_dev, st.st_ino) not in seen:
                seen.add((st.st_dev, st.st_ino))
                n += st.st_blocks * 512
    return n


def room_for(src: str, tmp: str, gib: float | None) -> None:
    """Raises NoRoom unless a copy of SRC fits in TMP: in its file system's free space, and
    with GIB, in what TMPDIR (TMP's parent: tempfile's directory) has left of GIB GiB."""
    size = os.stat(src).st_size
    st = os.statvfs(tmp)
    free = st.f_bavail * st.f_frsize
    if size > free:
        raise NoRoom(f"{src} is {size} bytes, and {tmp}'s file system has {free} free")
    if gib is not None:
        top = os.path.dirname(os.path.abspath(tmp))
        used = tmp_used(top)
        if used + size > gib * 1073741824:
            raise NoRoom(f"{src} is {size} bytes, and {top} holds {used} of its {gib:g} GiB")


def other_copy(img: str, tmp: str, uefi: bool, gib: float | None = None) -> str:
    """IMG as the other stick, a copy in TMP: its own GPT GUIDs (sgdisk -G; sector 0, the
    hybrid MBR, put back), and its menu's "hostname=backotter " made OTHER_HOSTNAME, so
    that /proc/cmdline says whose menu GRUB booted.  UEFI: no EFI/ on its EFI partition,
    so that the firmware can't boot it."""
    room_for(img, tmp, gib)
    o = os.path.join(tmp, "other.img")
    subprocess.run(["cp", "--sparse=always", img, o], check=True)
    with open(o, "r+b") as f:
        sector0 = f.read(512)
        n = patch_bytes(f, b"hostname=backotter ", OTHER_HOSTNAME)
        if n == 0:
            raise RuntimeError(f"{img}: no 'hostname=backotter ' in its menu")
    subprocess.run([shutil.which("sgdisk") or "/sbin/sgdisk", "-G", o], check=True, capture_output=True)
    with open(o, "r+b") as f:
        f.write(sector0)
    if uefi:
        delete_on_esp(o, "::/EFI")
    return o


def patch_bytes(f, old: bytes, new: bytes) -> int:
    """Replaces every OLD in the open file F with NEW, of the same length, in place;
    returns how many."""
    assert len(old) == len(new)
    n = 0
    with mmap.mmap(f.fileno(), 0) as m:
        i = m.find(old)
        while i >= 0:
            m[i:i + len(new)] = new
            n += 1
            i = m.find(old, i + len(new))
        m.flush()
    return n


def without_esp_menu(img: str, tmp: str, gib: float | None = None) -> str:
    """A copy of IMG in TMP whose EFI partition (GPT partition 2) has no boot/grub: its
    GRUB then finds no prefix there and searches every disk for /.disk/info."""
    room_for(img, tmp, gib)
    o = os.path.join(tmp, "booted.img")
    subprocess.run(["cp", "--sparse=always", img, o], check=True)
    delete_on_esp(o, "::/boot")
    return o


def delete_on_esp(img: str, path: str) -> None:
    """Deletes PATH (mtools' ::/...) from IMG's EFI partition, GPT partition 2."""
    r = subprocess.run([shutil.which("sgdisk") or "/sbin/sgdisk", "-i", "2", img], check=True,
                       capture_output=True, text=True)
    first = int(re.search(r"^First sector: (\d+)", r.stdout, re.M)[1])
    env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
    subprocess.run(["mdeltree", "-i", f"{img}@@{first * 512}", path], check=True, capture_output=True, env=env)


def usb_sticks(img: str, other: str | None, tmp: str, arch: str = "amd64", uefi: bool = True,
               patches: list[tuple[int, bytes]] = ()) -> list[str]:
    """IMG as a 16 GB USB stick on bus usb.0, writes to an overlay, the boot device.  With
    OTHER (other_copy's), that one too, as a SCSI disk on virtio-scsi in PCI slot 3,
    before the USB controller's (qemu_command puts it in slot 16 then): Linux names it
    sda, before IMG, every time, and GRUB's efidisk, which sorts disks by device path,
    lists it first.  Under UEFI OTHER has boot index 1 and IMG 2: OVMF connects only the
    disks with one; OTHER can't boot (other_copy), so IMG does.  Under BIOS IMG has 1,
    OTHER 2.  Two USB sticks race: usb-storage scans each a second after it
    enumerates, and either may come first; behind a hub, which would delay IMG, OVMF
    ignores IMG's boot index and boots OTHER.  Each stick bigger than its image, like a
    real one: the image's backup GPT header then isn't at the end of the disk.  PATCHES
    (--toram's: OFFSET, BYTES) are written into IMG's overlay, and the stick then has the
    device id stickdev, for QMP's device_del."""
    def overlay(name: str, path: str) -> str:
        o = os.path.join(tmp, name + ".qcow2")
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-F", "raw",
                        "-b", os.path.abspath(path), o, "16G"], check=True)
        return o
    cmd = []
    mine, its = (2, 1) if other is not None and uefi else (1, 2)
    if other is not None:
        cmd += ["-drive", f"if=none,id=other,format=qcow2,file={overlay('other', other)}"]
        cmd += ["-device", "virtio-scsi-pci,id=oscsi,addr=0x3",
                "-device", f"scsi-hd,bus=oscsi.0,drive=other,serial=BKOOTHER,bootindex={its}"]
    stick = overlay('stick', img)
    for off, data in patches:
        write_overlay(stick, img, off, data, tmp)
    return cmd + ["-drive", f"if=none,id=stick,format=qcow2,file={stick}",
                  "-device", f"usb-storage,bus=usb.0,drive=stick,bootindex={mine}"
                  + (",serial=BKOBOOT" if other is not None else "") + (",id=stickdev" if patches else "")]


def write_overlay(qcow: str, backing: str, off: int, data: bytes, tmp: str) -> None:
    """DATA at byte OFF of the new qcow2 QCOW, through qemu-io, in whole 512-byte sectors:
    read from BACKING, its raw backing file, and changed here."""
    first, end = off // 512 * 512, -(-(off + len(data)) // 512) * 512
    raw = os.path.join(tmp, "sectors.bin")
    with open(backing, "rb") as f:
        f.seek(first)
        sectors = bytearray(f.read(end - first))
    sectors[off - first:off - first + len(data)] = data
    with open(raw, "wb") as f:
        f.write(sectors)
    subprocess.run(["qemu-io", "-f", "qcow2", "-c", f"write -q -s {raw} {first} {end - first}", qcow],
                   check=True, capture_output=True)
    os.remove(raw)


def toram_patches(img: str, tmp: str) -> list[tuple[int, bytes]]:
    """Where IMG's menu (/boot/grub/grub.cfg, read with xorriso) says "set default=N", and the
    bytes that make N the index of TORAM_ENTRY among its entries, as GRUB numbers them: in
    their order (the toram entries come before the restore entries' test)."""
    cfg = os.path.join(tmp, "grub.cfg")
    subprocess.run(["xorriso", "-osirrox", "on", "-indev", img, "-extract", "/boot/grub/grub.cfg", cfg],
                   check=True, capture_output=True)
    with open(cfg, "rb") as f:
        text = f.read()
    m = re.match(rb"set timeout=\d+\nset default=(\d+)\n", text)
    ids = re.findall(rb'^ *menuentry "[^"]*" --id (\S+) \{', text, re.M)
    if not m or TORAM_ENTRY not in ids:
        raise RuntimeError(f"{img}: its menu has no numbered default or no {TORAM_ENTRY.decode()} entry")
    want = str(ids.index(TORAM_ENTRY)).encode()
    if len(want) != len(m[1]):
        raise RuntimeError(f"{img}: default {m[1].decode()} and {TORAM_ENTRY.decode()}'s {want.decode()} differ in length")
    head = text[:min(len(text), 512)]
    at = m.start(1)
    found = []
    with open(img, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as mm:
        i = mm.find(head)
        while i >= 0:
            found.append((i + at, want))
            i = mm.find(head, i + 1)
    if not found:
        raise RuntimeError(f"{img}: can't find its menu's bytes")
    return found


def squashfs_bytes(img: str) -> int:
    """What casper's toram copies of IMG (make-img.sh's copy_live_to): /casper/*.squashfs
    and /.disk/, as xorriso lists them."""
    r = subprocess.run(["xorriso", "-indev", img, "-find", "/casper", "-type", "f", "-exec", "lsdl", "--",
                        "-find", "/.disk", "-type", "f", "-exec", "lsdl", "--"],
                       check=True, capture_output=True, text=True)
    n = 0
    for line in r.stdout.splitlines():
        f = line.split()
        if len(f) >= 9 and f[0].startswith("-") and (f[-1].endswith(".squashfs'") or "/.disk/" in f[-1]):
            n += int(f[4])
    return n


def low_memory_mib(img: str) -> int:
    """--low-memory's guest: casper's copy of IMG rounded up to 64 MiB, and 64 MiB more.
    casper copies when MemFree + Cached is at least the copy and 5%; with the kernel and the
    unpacked initrd in it, this guest is well short of that (docs/design/rescue-ram.md)."""
    return -(-squashfs_bytes(img) // (64 << 20)) * 64 + 64


def swap_disk(tmp: str) -> list[str]:
    """--swap-disk's: a 64 MiB raw disk in TMP, a GPT whose partition 1 is Linux swap with
    mkswap's signature, on virtio-blk with serial BKOSWAP."""
    d, p = os.path.join(tmp, "swap.raw"), os.path.join(tmp, "swap-part.raw")
    with open(d, "wb") as f:
        f.truncate(64 << 20)
    sgdisk = shutil.which("sgdisk") or "/sbin/sgdisk"
    subprocess.run([sgdisk, "-n", "1:2048:0", "-t", "1:8200", "-c", "1:bkoswap", d], check=True, capture_output=True)
    r = subprocess.run([sgdisk, "-i", "1", d], check=True, capture_output=True, text=True)
    first = int(re.search(r"^First sector: (\d+)", r.stdout, re.M)[1])
    last = int(re.search(r"^Last sector: (\d+)", r.stdout, re.M)[1])
    with open(p, "wb") as f:
        f.truncate((last - first + 1) * 512)
    subprocess.run([shutil.which("mkswap") or "/sbin/mkswap", "-L", "BKOSWAP", p], check=True, capture_output=True)
    with open(p, "rb") as src, open(d, "r+b") as dst:
        dst.seek(first * 512)
        shutil.copyfileobj(src, dst)
    os.remove(p)
    return ["-drive", f"if=none,id=swapdisk,format=raw,file={d}",
            "-device", "virtio-blk-pci,drive=swapdisk,serial=BKOSWAP"]


def partition_extent(img: str, n: int) -> tuple[int, int]:
    """IMG's partition N: its offset and size in bytes, as sgdisk reads its GPT."""
    sgdisk = shutil.which("sgdisk") or "/sbin/sgdisk"
    r = subprocess.run([sgdisk, "-i", str(n), img], check=True, capture_output=True, text=True)
    first = int(re.search(r"^First sector: (\d+)", r.stdout, re.M)[1])
    last = int(re.search(r"^Last sector: (\d+)", r.stdout, re.M)[1])
    return first * 512, (last - first + 1) * 512


def repo_system_json() -> str:
    """REPO_ID's system.json: no layout, its repository REPO_URL."""
    return json.dumps({
        "format": "backotter-system", "schema": 1, "sequence": 1, "written": "2026-12-07T09:00:00Z",
        "written_by": "boot-test.py --repo-disk",
        "machine": {"install_id": REPO_ID, "hostname": REPO_HOST, "dmi": {"system_uuid": None}},
        "os": {"id": "debian", "version_id": "13"},
        "backup": {"engine": "rustic", "repository": {"kind": "local", "url": REPO_URL},
                   "repository_id": None, "credential": {"kind": "prompt"}},
    }, indent=2) + "\n"


def repo_setup(img: str, tmp: str) -> tuple[list[tuple[int, bytes]], str, str]:
    """--repo-disk's: the patches that put REPO_ID's system.json and its .sha256 in IMG's
    config partition (partition 3: a sparse copy in TMP changed with mtools, compared 64 KiB
    at a time), the repository disk (a raw file in TMP) and its blob's SHA-256."""
    import hashlib
    off, size = partition_extent(img, 3)
    part, chunk = os.path.join(tmp, "config.raw"), 64 << 10
    with open(img, "rb") as src, open(part, "wb") as dst:
        src.seek(off)
        for _ in range(0, size, chunk):
            b = src.read(chunk)
            if b.count(0) == len(b):
                dst.seek(len(b), 1)
            else:
                dst.write(b)
        dst.truncate(size)
    body = repo_system_json()
    files = {"system.json": body,
             "system.json.sha256": hashlib.sha256(body.encode()).hexdigest() + "  system.json\n"}
    mdir = f"::/backotter/machines/{REPO_ID}"
    subprocess.run(["mmd", "-i", part, mdir], check=True, capture_output=True)
    for name, text in files.items():
        f = os.path.join(tmp, name)
        with open(f, "w", encoding="utf-8") as w:
            w.write(text)
        subprocess.run(["mcopy", "-i", part, f, f"{mdir}/{name}"], check=True, capture_output=True)
        os.remove(f)
    rustic = os.path.join(tmp, "rustic-bko")
    subprocess.run(["mcopy", "-i", part, "::/backotter/bin/rustic-bko", rustic], check=True, capture_output=True)
    os.chmod(rustic, 0o755)
    patches = []
    with open(img, "rb") as a, open(part, "rb") as b:
        a.seek(off)
        for i in range(0, size, chunk):
            x, y = a.read(chunk), b.read(chunk)
            if x != y:
                patches.append((off + i, y))
    os.remove(part)
    # The backup: hello.txt and a blob of 3 MiB, made the same every time.
    src, root = os.path.join(tmp, "repo-src"), os.path.join(tmp, "repo-root")
    os.makedirs(os.path.join(src, "data"))
    with open(os.path.join(src, "data", "hello.txt"), "w", encoding="utf-8") as f:
        f.write(REPO_HELLO + "\n")
    blob = b"".join(hashlib.sha256(b"r5d %d" % i).digest() for i in range((3 << 20) // 32))
    with open(os.path.join(src, "data", "blob"), "wb") as f:
        f.write(blob)
    pw = os.path.join(tmp, "repo.pw")
    with open(pw, "w", encoding="utf-8") as f:
        f.write(REPO_PASSWORD + "\n")
    r = [rustic, "-r", os.path.join(root, "repo"), "--password-file", pw, "--no-progress", "--no-cache"]
    subprocess.run(r + ["init"], check=True, capture_output=True)
    subprocess.run(r + ["backup", "data"], check=True, capture_output=True, cwd=src)
    disk = os.path.join(tmp, "repo.raw")
    with open(disk, "wb") as f:
        f.truncate(256 << 20)
    subprocess.run([shutil.which("mkfs.ext4") or "/sbin/mkfs.ext4", "-q", "-F", "-L", "BKOREPO",
                    "-E", "root_owner=0:0", "-d", root, disk], check=True, capture_output=True)
    for d in (src, root):
        shutil.rmtree(d)
    for f in (pw, rustic):
        os.remove(f)
    return patches, disk, hashlib.sha256(blob).hexdigest()


def qmp(sock: str, command: str, arguments: dict | None = None, timeout: float = 30) -> dict:
    """One QMP command on QEMU's socket SOCK, a connection of its own; its return."""
    import socket
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(timeout)
        s.connect(sock)
        f = s.makefile("rwb")
        json.loads(f.readline())   # the greeting
        r: dict = {}
        for c in ({"execute": "qmp_capabilities"},
                  {"execute": command, **({"arguments": arguments} if arguments else {})}):
            f.write(json.dumps(c).encode() + b"\n")
            f.flush()
            while True:
                line = f.readline()
                if not line:
                    raise EOFError(f"QMP {c['execute']}: QEMU closed the socket")
                r = json.loads(line)
                if "error" in r:
                    raise RuntimeError(f"QMP {c['execute']}: {r['error']}")
                if "return" in r:
                    break   # anything else is an event
        return r["return"]


def replug_stick(sock: str, tmp: str) -> str:
    """The stick plugged in again after its device_del (--repo-disk; rescue-ram.md, L2): its
    drive, if QEMU kept it, else its overlay in TMP (usb_sticks' stick.qcow2) opened again as
    node stick2; a USB disk on usb.0 with the device id stickdev2.  The drive's name."""
    names = {b.get("device") for b in qmp(sock, "query-block")}
    drive = "stick"
    if drive not in names:
        drive = "stick2"
        qmp(sock, "blockdev-add", {"driver": "qcow2", "node-name": drive,
                                   "file": {"driver": "file", "filename": os.path.join(tmp, "stick.qcow2")}})
    qmp(sock, "device_add", {"driver": "usb-storage", "id": "stickdev2", "bus": "usb.0", "drive": drive})
    return drive


def qemu_command_arm64(img: str, mode: str, media: str, tmp: str,
                       other: str | None = None, patches: list[tuple[int, bytes]] = ()) -> list[str]:
    """arm64's QEMU: the virt machine with the host's GIC and CPU, AAVMF in flash (its code
    read-only, a copy of its variables), as vm-run boots an arm64 guest."""
    if mode not in FIRMWARE_ARM64:
        raise ValueError(f"arm64 has no {mode} mode: uefi or uefi-secureboot")
    cmd = [
        "qemu-system-aarch64", "-enable-kvm", "-machine", "virt,gic-version=host", "-cpu", "host",
        "-smp", "2", "-m", "4096", "-display", "none", "-serial", "stdio", "-monitor", "none",
        # virt's default NIC wants iPXE's efi-virtio.rom; the image never network-boots.
        "-netdev", "user,id=net0", "-device", "virtio-net-pci,netdev=net0,romfile=",
    ]
    if media == "cdrom":
        # virt has no IDE: the CD is on virtio-scsi.
        cmd += [
            "-device", "virtio-scsi-pci,id=scsi0",
            "-drive", f"if=none,id=cd,file={img},format=raw,media=cdrom,readonly=on",
            "-device", "scsi-cd,bus=scsi0.0,drive=cd,bootindex=1",
        ]
    else:
        cmd += ["-device", "qemu-xhci,id=usb" + (",addr=0x10" if other else "")] + usb_sticks(img, other, tmp, "arm64",
                                                                                              patches=patches)
    code, vars_template = FIRMWARE_ARM64[mode]
    vars_copy = os.path.join(tmp, "AAVMF_VARS.fd")
    shutil.copy(os.path.join(AAVMF, vars_template), vars_copy)
    return cmd + [
        "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={os.path.join(AAVMF, code)}",
        "-drive", f"if=pflash,format=raw,unit=1,file={vars_copy}",
    ]


def qemu_command(img: str, platform: str, mode: str, media: str, tmp: str,
                 arch: str = "amd64", other: str | None = None, patches: list[tuple[int, bytes]] = ()) -> list[str]:
    if arch == "arm64":
        if platform != "linux":
            raise ValueError(f"arm64 has no {platform} image: linux only")
        return qemu_command_arm64(img, mode, media, tmp, other, patches)
    cmd = [
        "qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "4096",
        "-display", "none", "-serial", "stdio", "-monitor", "none",
    ]
    if media == "cdrom":
        # bootindex: the CD boots first, before any disk the caller adds (--zoo's NVMe disk
        # has a protective MBR, which SeaBIOS would boot ahead of a CD with no bootindex).
        cmd += ["-drive", f"if=none,id=cd,file={img},format=raw,media=cdrom,readonly=on",
                "-device", "ide-cd,drive=cd,bootindex=1"]
    else:
        cmd += ["-device", USB_CONTROLLER.get(platform, "qemu-xhci") + ",id=usb" + (",addr=0x10" if other else "")]
        cmd += usb_sticks(img, other, tmp, uefi=mode != "bios", patches=patches)
    machine = MACHINE.get(platform, "q35")
    if mode == "bios":
        return cmd + ["-machine", machine]
    code, vars_template = FIRMWARE[mode]
    vars_copy = os.path.join(tmp, "OVMF_VARS.fd")
    shutil.copy(os.path.join(OVMF, vars_template), vars_copy)
    # SMM, and flash only SMM may write, for Secure Boot's firmware alone:
    # OVMF_CODE_4M.fd has no SMM, and given them it keeps its variables in RAM.
    if mode == "uefi-secureboot":
        cmd += ["-machine", f"{machine},smm=on", "-global", "driver=cfi.pflash01,property=secure,value=on"]
    else:
        cmd += ["-machine", machine]
    cmd += [
        "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={os.path.join(OVMF, code)}",
        "-drive", f"if=pflash,format=raw,unit=1,file={vars_copy}",
    ]
    return cmd


def run(img: str, platform: str, mode: str, media: str, log_path: str, timeout: float,
        user: str, manifest: str | None = None, arch: str = "amd64",
        other: str | None = None, no_esp_menu: bool = False, tmp_gib: float | None = None,
        zoo: str | None = None, ram: str | None = None, swap: bool = False, repo: bool = False) -> bool:
    """boot(), with --zoo's disks (stick/zoo_guard.py) attached, each behind its own overlay
    in a TMPDIR folder of their own; once QEMU has exited, their verdict."""
    if not zoo:
        return boot(img, platform, mode, media, log_path, timeout, user, manifest, arch, other, no_esp_menu, tmp_gib,
                    ram=ram, swap=swap, repo=repo)
    with tempfile.TemporaryDirectory() as ztmp:
        try:
            extra, ovl = zoo_guard.overlays(zoo, ztmp)
        except (ValueError, OSError, subprocess.CalledProcessError) as e:
            print(f"{mode}: ro-boot-zoo: FAIL: can't attach {zoo}: {e}")
            return False
        if media == "cdrom":
            # No stick, so no USB controller: one for the zoo's USB stick.
            extra = ["-device", ("qemu-xhci" if arch == "arm64" else USB_CONTROLLER.get(platform, "qemu-xhci"))
                     + ",id=usb"] + extra
        ok = boot(img, platform, mode, media, log_path, timeout, user, manifest, arch, other, no_esp_menu, tmp_gib,
                  extra, ram=ram, swap=swap, repo=repo)
        # QEMU has exited (boot() kills it if it hasn't): the overlays hold all it was given.
        zoo_ok, lines = zoo_guard.verdict(ovl)
        for line in lines:
            print(line)
        return ok and zoo_ok


def boot(img: str, platform: str, mode: str, media: str, log_path: str, timeout: float,
         user: str, manifest: str | None = None, arch: str = "amd64",
         other: str | None = None, no_esp_menu: bool = False, tmp_gib: float | None = None,
         extra: list[str] = (), ram: str | None = None, swap: bool = False, repo: bool = False) -> bool:
    """One boot, its checks and its power-off; EXTRA goes on QEMU's command line.  QEMU has
    exited when it returns.  RAM: "toram" (--toram) or "lowmem" (--low-memory); SWAP:
    --swap-disk; REPO: --repo-disk (with "toram")."""
    with tempfile.TemporaryDirectory() as tmp, open(log_path, "wb") as log:
        booted_id = image_id(img, tmp) if other else None
        try:
            if other:
                other = other_copy(other, tmp, uefi=mode != "bios", gib=tmp_gib)
            if no_esp_menu:
                img = without_esp_menu(img, tmp, gib=tmp_gib)
        except NoRoom as e:
            print(f"{mode}: no room for the other stick's copy: {e} (see {log_path})")
            return False
        patches, sock, more = [], os.path.join(tmp, "qmp.sock"), list(extra)
        repo_disk, repo_sha = None, ""
        try:
            if ram:
                patches = toram_patches(img, tmp)
            if repo:
                seed, repo_disk, repo_sha = repo_setup(img, tmp)
                patches += seed
            if ram == "toram":
                more += ["-qmp", f"unix:{sock},server=on,wait=off"]
            if swap:
                more = swap_disk(tmp) + more
            cmd = qemu_command(img, platform, mode, media, tmp, arch, other, patches) + more
            if ram == "lowmem":
                mib = low_memory_mib(img)
                cmd[cmd.index("-m") + 1] = str(mib)
                print(f"{mode}: low memory: a {mib} MiB guest, casper's copy {squashfs_bytes(img) >> 20} MiB")
        except (RuntimeError, OSError, subprocess.CalledProcessError) as e:
            print(f"{mode}: can't set the guest up: {e} (see {log_path})")
            return False
        proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        con = Console(proc, log, TYPING_RATE.get(platform), NUDGE.get(platform))
        start = time.monotonic()
        try:
            got = con.expect(MENU, LOGIN, FAILURE, timeout=timeout, nudge="")
            if got == 2:
                print(f"{mode}: boot FAILED (see {log_path})")
                return False
            boot_s = time.monotonic() - start
            if got == 1:
                # Either agetty's "login: root (automatic login)" on the way
                # to BackOtter's menu or a root shell, or a real login prompt.
                try:
                    got = con.expect(MENU, PROMPT, timeout=20, nudge="")
                except TimeoutError:
                    got = None
            as_root = True
            if got == 0:
                con.send("1\n")   # BackOtter's console: "Shell"
                con.expect(PROMPT, timeout=30, nudge="\r")
            elif got is None:
                con.send(user + "\n")
                if con.expect(re.compile(rb"Password: $"), PROMPT, timeout=30) == 0:
                    con.send("\n")   # casper's live user has an empty password
                    con.expect(PROMPT, timeout=30)
                as_root = False
            con.send("export TERM=dumb; stty -echo" + ("" if as_root else "; sudo -i") + "\n")
            con.expect(PROMPT, timeout=30, nudge="\r")
            # A line at a time, and after a check only once it has printed its
            # result: the guest's tty buffers little input (4 KB on Linux, 1 KB
            # on NetBSD), and drops what's typed beyond that while a slow
            # check runs.
            def type_script(script: str) -> None:
                for line in script.strip().splitlines():
                    con.send(line + "\n")
                    m = re.match(r"check (\S+) ", line)
                    mf = re.match(r"mf (\S+) ", line)
                    if m:
                        con.expect(re.compile(rb"BKO-CHECK " + re.escape(m[1].encode()) + rb" .*\n"),
                                   timeout=120)
                    elif mf:
                        con.expect(re.compile(rb"BKO-MF " + re.escape(mf[1].encode()) + rb" .*\n"),
                                   timeout=120)
                    else:
                        time.sleep(0.1)
                con.expect(DONE, timeout=120)
            script = CHECK_FUNCTION + check_script(platform, media, arch, booted_id,
                                                   old_menu=no_esp_menu and mode != "bios", ram=ram,
                                                   swap=swap, repo=repo)
            if manifest:
                script += MANIFEST_FUNCTION + manifest_script(platform)
            type_script(script + DONE_LINE)
            if ram == "toram":
                # Pull the stick (rescue-ram.md): the system goes on from RAM.
                try:
                    qmp(sock, "device_del", {"id": "stickdev"})
                except (OSError, RuntimeError, ValueError) as e:
                    raise EOFError(f"can't unplug the stick: {e}") from e
                print(f"{mode}: the stick unplugged (QMP device_del stickdev)")
                type_script(named_script(platform, "toram-pulled-checks.sh") + DONE_LINE)
            if repo_disk:
                # Plug the repository disk in (rescue-ram.md, R5d): a USB disk, as a USB SSD
                # holding the backup would be.
                try:
                    qmp(sock, "blockdev-add", {"driver": "raw", "node-name": "repo",
                                               "file": {"driver": "file", "filename": repo_disk}})
                    qmp(sock, "device_add", {"driver": "usb-storage", "id": "repodev", "bus": "usb.0",
                                             "drive": "repo", "serial": "BKOREPO"})
                except (OSError, RuntimeError, ValueError) as e:
                    raise EOFError(f"can't plug the repository disk in: {e}") from e
                print(f"{mode}: the repository disk plugged in (QMP device_add repodev)")
                type_script(repo_vars(named_script(platform, "toram-repo-checks.sh"), repo_sha) + DONE_LINE)
                # Plug the stick in again (rescue-ram.md, L2): the files waiting for it go to it.
                try:
                    drive = replug_stick(sock, tmp)
                except (OSError, RuntimeError, ValueError) as e:
                    raise EOFError(f"can't plug the stick in again: {e}") from e
                print(f"{mode}: the stick plugged in again (QMP device_add stickdev2, drive {drive})")
                type_script(repo_vars(named_script(platform, "replug-checks.sh")) + DONE_LINE)
            results = re.findall(rb"BKO-CHECK (\S+) (ok|FAIL) ?(.*?)\r?\n",
                                 log_contents(log_path))
            print(f"{mode} ({media}): reached login in {boot_s:.0f} s")
            all_ok = bool(results)
            for name, status, detail in results:
                all_ok &= status == b"ok"
                print(f"  {status.decode():4} {name.decode():20} {detail.decode(errors='replace').strip()}")
            for note in con.notes:
                print(f"  note: {note}")
            if manifest:
                fields = manifest_fields(log_contents(log_path))
                write_manifest(manifest, fields)
                print(f"manifest: {len(fields)} fields in {manifest}")
            # OpenBSD has no poweroff; Linux's, illumos' and Haiku's shutdown
            # have no -p (Haiku's -q: without asking the desktop's applications).
            con.send(POWEROFF.get(platform, "shutdown -p now") + "\n")
            try:
                proc.wait(timeout=60)
            except subprocess.TimeoutExpired:
                pass
            return all_ok
        except (TimeoutError, EOFError) as e:
            for note in con.notes:
                if note != str(e):
                    print(f"  note: {note}")
            print(f"{mode}: {e} (see {log_path})")
            return False
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()


ARCH_LINE = re.compile(r"\[(amd64|arm64)\] ")


def image_id(img: str, tmp: str) -> str:
    """The Linux image's marker's image_id, read off IMG with xorriso."""
    out = os.path.join(tmp, "backotter.json")
    subprocess.run(["xorriso", "-osirrox", "on", "-indev", img, "-extract", "/.disk/backotter.json", out],
                   check=True, capture_output=True)
    with open(out, encoding="utf-8") as f:
        return json.load(f)["image_id"]


# The checks oldmenu-checks.sh replaces: an older stick's GRUB, booted under
# UEFI beside another stick, comes up through that one's menu by design.
OLD_MENU_DROPS = {"hostname", "live-media"}


def repo_vars(text: str, sha: str = "") -> str:
    """TEXT with --repo-disk's @REPO_ID@ and @REPO_SHA@ (the blob's SHA-256) filled in."""
    return text.replace("@REPO_ID@", REPO_ID).replace("@REPO_SHA@", sha)


def check_script(platform: str, media: str, arch: str = "amd64", booted_id: str | None = None,
                 old_menu: bool = False, ram: str | None = None, swap: bool = False, repo: bool = False) -> str:
    """PLATFORM/checks.sh, and PLATFORM/config-checks.sh on a USB stick,
    without their leading comments (not every shell takes typed comments).
    A line that starts "[ARCH] " is one architecture's: typed without that
    prefix for ARCH's image, and left out for the other's.  With BOOTED_ID
    (--other-stick: the booted image's image_id), PLATFORM/two-stick-checks.sh
    too, @BOOTED_ID@ in it replaced by it.  OLD_MENU (--no-esp-menu under
    UEFI): PLATFORM/oldmenu-checks.sh instead of two-stick-checks.sh, and
    none of OLD_MENU_DROPS.  RAM "toram": PLATFORM/toram-checks.sh too, and none of
    TORAM_DROPS; "lowmem": PLATFORM/lowmem-checks.sh too.  REPO (with "toram"):
    PLATFORM/ramcopy-checks.sh after toram-checks.sh.  SWAP: PLATFORM/swapdisk-checks.sh
    too."""
    names = ["checks.sh"] + (["config-checks.sh"] if media == "usb" else [])
    if old_menu:
        names += ["oldmenu-checks.sh"]
    elif booted_id:
        names += ["two-stick-checks.sh"]
    if ram:
        names += [{"toram": "toram-checks.sh", "lowmem": "lowmem-checks.sh"}[ram]]
    if repo:
        names += ["ramcopy-checks.sh"]
    if swap:
        names += ["swapdisk-checks.sh"]
    parts = []
    for name in names:
        with open(os.path.join(HERE, platform, name), encoding="utf-8") as f:
            lines = f.read().splitlines()
        while lines and (lines[0].startswith("#") or not lines[0].strip()):
            lines.pop(0)
        kept = []
        for line in lines:
            m = ARCH_LINE.match(line)
            if m and m[1] != arch:
                continue
            c = re.match(r"(?:\[\w+\] )?check (\S+) ", line)
            if old_menu and c and c[1] in OLD_MENU_DROPS and name != "oldmenu-checks.sh":
                continue
            if ram == "toram" and c and c[1] in TORAM_DROPS and name in ("checks.sh", "config-checks.sh"):
                continue
            kept.append(line[m.end():] if m else line)
        parts.append("\n".join(kept))
    return repo_vars("\n".join(parts).replace("@BOOTED_ID@", booted_id or "")) + "\n"


def manifest_script(platform: str) -> str:
    """PLATFORM/manifest.sh, without its leading comments."""
    return named_script(platform, "manifest.sh")


def named_script(platform: str, name: str) -> str:
    """PLATFORM/NAME, without its leading comments."""
    with open(os.path.join(HERE, platform, name), encoding="utf-8") as f:
        lines = f.read().splitlines()
    while lines and (lines[0].startswith("#") or not lines[0].strip()):
        lines.pop(0)
    return "\n".join(lines) + "\n"


def manifest_fields(log: bytes) -> dict[str, str]:
    """The serial log's "BKO-MF KEY VALUE" lines, as {KEY: VALUE}.  A prompt, and on Linux
    OSC 3008 sequences, come before the marker on its line; a KEY starting with $ is the
    function's own body, echoed while it was typed."""
    fields = {}
    for key, value in re.findall(rb"BKO-MF ([^\s$]\S*) ?(.*?)\r?$", log, re.M):
        fields[key.decode(errors="replace")] = value.decode(errors="replace").strip()
    return fields


def write_manifest(path: str, fields: dict[str, str]) -> None:
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(fields, f, indent=1, sort_keys=True)
        f.write("\n")
    os.replace(tmp, path)


def log_contents(path: str) -> bytes:
    with open(path, "rb") as f:
        return f.read()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("img", metavar="IMG")
    ap.add_argument("mode", choices=["uefi-secureboot", "uefi", "bios"])
    ap.add_argument("--platform", choices=PLATFORMS, default="linux",
                    help="which checks to run: PLATFORM/checks.sh (default: linux)")
    ap.add_argument("--media", choices=["usb", "cdrom"], default="usb",
                    help="attach the image as a USB stick (default) or a CD")
    ap.add_argument("--log", help="serial log file (default: boot-test-MODE-MEDIA.log)")
    ap.add_argument("--timeout", type=float, default=300, help="seconds to reach login")
    ap.add_argument("--user", default=LIVE_USER, help=f"live user (default: {LIVE_USER})")
    ap.add_argument("--manifest", metavar="FILE",
                    help="also type PLATFORM/manifest.sh and write its fields to FILE (JSON)")
    ap.add_argument("--arch", choices=ARCHES, default=host_arch(),
                    help="the image's architecture (default: this host's, %(default)s)")
    ap.add_argument("--other-stick", metavar="IMG2",
                    help="a second stick (a copy of IMG2 with its own GUIDs; may be IMG), which "
                         "Linux finds first; then check that the system came up from IMG (Linux, USB)")
    ap.add_argument("--no-esp-menu", action="store_true",
                    help="with --other-stick: boot a copy of IMG without boot/grub on its EFI partition")
    ap.add_argument("--zoo", metavar="DIR",
                    help="attach ro-boot-zoo's seeded disks (DIR: `vm-store ensure ro-boot-zoo@VID`'s folder) "
                         "through overlays, and fail the mode if the boot wrote to them (stick/zoo_guard.py)")
    ram = ap.add_mutually_exclusive_group()
    ram.add_argument("--toram", action="store_true",
                     help="boot the \"run from RAM\" serial entry, check the copy, then unplug the stick "
                          "and check again (Linux, USB)")
    ram.add_argument("--low-memory", action="store_true",
                     help="boot the \"run from RAM\" serial entry in a guest too small for the copy: casper "
                          "must stay on the stick (Linux, USB)")
    ap.add_argument("--repo-disk", action="store_true",
                    help="with --toram: seed a machine whose backup is on a disk plugged in after the stick "
                         "is pulled, and check that bko-holt stick reads the copy made at boot and that the "
                         "backup restores with no stick (Linux, USB)")
    ap.add_argument("--swap-disk", action="store_true",
                    help="attach a disk with a swap partition, and check that it is left off (Linux)")
    ap.add_argument("--tmp-gib", type=float, metavar="G",
                    help="with --other-stick: make its copies only when they fit in what TMPDIR has left "
                         "of G GiB, else fail the mode before QEMU starts")
    args = ap.parse_args()
    # A stop (stick/boot-modes.sh's, or a job's) unwinds run(): its finally kills QEMU.  Once:
    # a second signal (the group's TERM after boot-modes.sh's) must not cut that finally short.
    # A signal ignored on entry (nohup's HUP) stays ignored, as it was before these handlers.
    def stop(n, _f):
        for s in (signal.SIGTERM, signal.SIGHUP):
            signal.signal(s, signal.SIG_IGN)
        sys.exit(128 + n)
    for s in (signal.SIGTERM, signal.SIGHUP):
        if signal.getsignal(s) is not signal.SIG_IGN:
            signal.signal(s, stop)
    if args.arch == "arm64" and args.mode not in FIRMWARE_ARM64:
        ap.error(f"arm64 has no {args.mode} mode: uefi or uefi-secureboot")
    if args.arch == "arm64" and args.platform != "linux":
        ap.error(f"arm64 has no {args.platform} image: linux only")
    if args.other_stick and (args.platform != "linux" or args.media != "usb"):
        ap.error("--other-stick is for the Linux image as a USB stick")
    if args.no_esp_menu and not args.other_stick:
        ap.error("--no-esp-menu goes with --other-stick")
    if args.tmp_gib is not None and not args.other_stick:
        ap.error("--tmp-gib goes with --other-stick")
    if (args.toram or args.low_memory) and (args.platform != "linux" or args.media != "usb" or args.other_stick):
        ap.error("--toram and --low-memory are for the Linux image as one USB stick")
    if args.repo_disk and not args.toram:
        ap.error("--repo-disk goes with --toram")
    if args.repo_disk and args.arch != host_arch():
        # repo_setup runs the image's own rustic-bko here to make the backup
        # (docs/design/rescue-ram.md, L4).
        ap.error(f"--repo-disk makes its backup with the image's own rustic-bko, on this host: "
                 f"an {args.arch} image needs an {args.arch} host, and this one is {host_arch()}")
    if args.swap_disk and args.platform != "linux":
        ap.error("--swap-disk is for the Linux image")
    ok = run(args.img, args.platform, args.mode, args.media,
             args.log or f"boot-test-{args.mode}-{args.media}.log", args.timeout, args.user,
             args.manifest, args.arch, other=args.other_stick, no_esp_menu=args.no_esp_menu,
             tmp_gib=args.tmp_gib, zoo=args.zoo,
             ram="toram" if args.toram else "lowmem" if args.low_memory else None, swap=args.swap_disk,
             repo=args.repo_disk)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
