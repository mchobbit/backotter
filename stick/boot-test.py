#!/usr/bin/env python3
"""Boot a BackOtter image in QEMU and check the live system from inside.

Usage: boot-test.py IMG {uefi-secureboot,uefi,bios} [--media {usb,cdrom}]
                     [--log FILE] [--timeout S] [--manifest FILE] [--arch {amd64,arm64}]
                     [--other-stick IMG2 [--no-esp-menu] [--tmp-gib G]] [--zoo DIR]
                     [--toram [--repo-disk] | --low-memory] [--swap-disk]
                     [--backup-ram | --restore-otherdisk GUEST_DIR | --boot-env | --default-restore MIB]
                     [--screen {splash,safe} [--esc | --emergency] [--test-args WORDS]]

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

The Linux menu (docs/design/boot-menu.md) has submenus, and GRUB names an entry
in one by its id path: other>bko-rescue-serial.  make-img.sh writes the
default as a fixed-width field, 'set default="..."' padded with spaces, and
boot-test makes another path the default by writing it into that field in the
stick's overlay, the image untouched (default_patches; an older image's
"set default=N" gets the entry's number, as before).  Every Linux boot also has
checks made here, printed beside the guest's: menu-top, menu-timeout,
menu-restore, menu-lowmem, menu-dry-run and menu-paths (the image's /boot/grub/grub.cfg, read with
xorriso: the top items Restore this PC and Back up this PC, both run from RAM, and
Other Options...; set timeout=-1 and no default on a release image, 3 and
other>bko-rescue-serial on a --test one, whose top two also put the console on the
serial line; the restore entries always shown, never behind restorable.json;
bko.lowmem=auto on the top two and on no other, bko.lowmem on none; every path the
harness boots), and
grub-serial: GRUB's menu text on the serial log before the kernel's first line
(GRUB's own serial terminal, or the firmware's copy of its console).

Every boot, on every platform, also has console-rescue (docs/design/rescue-tui.md,
"The test hooks"): since RT13 the console runs bko-rescue, and its own menu is only
the fallback for a bko-rescue that doesn't come up, which this harness drives as
well.  So a console that put that menu up and never showed bko-rescue's own first
screen (plain mode: its first question) is a FAIL.  The status line above the
console's menu says which console it is: an image from before RT13 isn't checked,
nor is --default-restore's boot, whose own restore comes first, and a "note:
console-rescue not checked" says so; a serial line with neither bko-rescue nor a
status line on it is a FAIL: can't tell.  A mode's second boot has the check under
its own name: setup-console-rescue, boot-env-ignored-console-rescue.

--toram (Linux, USB; docs/design/rescue-ram.md) boots the "run from RAM" serial
entry, other>bko-rescue-toram-serial, made the default in the stick's
overlay (above): its serial console is what boot-test reads; the top items run
from RAM through the same casper toram, on the screen.  linux/toram-checks.sh then checks that casper copied only the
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

--backup-ram (Linux, USB; boot-menu.md's uefi-backup-ram) boots the run from
RAM serial entry with a small internal disk (NVMe, serial BKOSRC, made here: a
GPT whose ext4 holds /etc/fstab, os-release, a hostname and an install-id,
what bko-stick-backup takes for an installed system), and after the usual and
the toram checks runs bko-stick-backup (a password file in RAM, YES on stdin):
the backup must PASS onto a new partition 4 of the stick while the system runs
from RAM.  The stick stays in.  The top item "Back up this PC" is the same toram
boot with bko.stick-backup, but on the screen only, so its command line is
checked in the menu (menu-top) and its run here.

--restore-otherdisk GUEST_DIR (Linux, USB; uefi-restore-ram-otherdisk) boots
twice.  First the --test default (serial, from the stick) with GUEST_DIR's
disks (each *.qcow2 behind an overlay in TMPDIR, NVMe, serials BKOSRC0 on), and
bko-stick-backup backs them up to the stick; that stick's overlay, its
partition 4 holding the backup, is kept.  Then a fresh stick boots the run from
RAM serial entry with blank disks of the same sizes and serials, the usual and
toram checks run, the stick is pulled (toram-pulled-checks.sh), and the
console's item 6, "Restore this PC" (bko-stick-restore --any-disk), must say
"No backups found ...".  The first boot's stick is plugged in (USB, serial
BKOBKDISK), Enter looks again, the chooser finds its backup, and the restore
(the password, ERASE) must PASS, its compare clean, onto the blank disks.
TMPDIR holds the guest's backup twice over (the stick, the restored disks):
about 5 GiB with ubuntu26-uefi.  The first boot's serial log is LOG with
".setup" before its suffix.

--boot-env (Linux, USB; boot-modes.sh's uefi-boot-env and bios-boot-env) boots twice with
/backotter/boot.env on the config partition (GRUB's 1024-byte environment block,
written in the stick's overlay).  First it names advanced>more>bko-rescue-serial, the oldest
path of other>bko-rescue-serial (an alias since Other Options), with
bko_timeout=5, over a default made other>bko-rescue (no serial console):
GRUB must take the alias, count down from 5 and the console come up on the serial
line, and the usual checks run.  On amd64 that boot also gets noise on the serial
line once GRUB's countdown shows there (SERIAL_NOISE: a NUL and a space, as a COM port
with nothing on it may bring), and host check boot-env-serial-noise wants the countdown
to go on (a tick of fewer seconds, or the kernel's start) and the system to come up by itself: a default taken
from boot.env reads no keys from the serial line (boot-menu.md, "Headless boxes"; the
A100, 2026-12-16).  On an image from before that, GRUB reads the space, its countdown
stops and the menu waits: the check FAILs NOISE_WAIT_S s after the noise, and the boot
ends there.  Under UEFI that boot's OVMF is kept off COM1 (QUIET_COM1_VARS in its
variables): as it ships, OVMF reads COM1 too and hands its keys to GRUB's console, so the
noise would stop any image's countdown.  Then it names bko-restore-ram, which
isn't harmless, with bko_timeout=1: GRUB must ignore both, count down from the menu's
own timeout and boot its own default (the serial entry), which starts no restore; no
noise there (a boot.env ignored keeps serial keys).  That boot's serial log is LOG
with ".ignored" before its suffix.

--default-restore MIB (Linux, USB; boot-menu.md, "Automatic low-RAM mode") boots the
top item "Restore this PC" (bko-restore-ram: toram bko.lowmem=auto bko.restore), made
the default in the stick's overlay, in a guest of MIB MiB.  A --test image's top items
put the console on the serial line too (a release image's don't: this needs a --test
image), so the console starts the any-disk restore there, which finds no backup:
boot-test reads what it printed before "No backups found ...", answers m (the menu) and
opens the shell.  With MIB under AUTO_EDGE_KIB's 3.0 GiB (MemTotal is a little less
than MIB) the initrd must have skipped the RAM copy: host checks auto-message (the
console's "This PC has N GiB of RAM: running from this stick in low-RAM mode; leave it
plugged in until the restore ends.") and auto-thread-cap (bko-stick-restore's low-RAM
log line: 2 threads), and linux/auto-lowmem-checks.sh (no RAM copy, the initrd's
/run/backotter-lowmem, lowmem_mode, lowmem_cap's 2 threads, zram0 all of RAM).  With a
MemTotal of 3.0 GiB or more (4096: a 4 GiB PC) the copy must happen as before: the RAM
line, no low-RAM line, and linux/toram-checks.sh and linux/auto-toram-checks.sh (no mark,
no cap, zram0 half of RAM), less TORAM_DROPS.  The stick stays in.

--screen (Linux, USB, amd64; docs/design/plymouth.md, "Tests") boots an entry whose console
is the screen: "splash" BackOtter menu, other>bko-rescue (with --toram its run from RAM twin,
other>bko-rescue-toram: the toram checks and the stick pulled, as above), "safe" BackOtter menu
(safe graphics), other>bko-rescue-nomodeset, the plain text boot.  The screen transport: the
entry made the default in the stick's overlay (above), and the menu's $bko_test_args set there to
systemd.wants=serial-getty@ttyS0.service (test_args_patches: over the comment line before
make-img.sh's "export bko_test_args", under BIOS and UEFI alike), so that ttyS0 is a getty, the
BackOtter console's as on a serial entry, but not a kernel console: the splash stays graphical,
and the harness takes the console's menu to the shell there as always.  Meanwhile QMP screendumps
(a socket in TMPDIR), one a second from QEMU's start to the console's menu on the serial line and
one each quarter second through the power-off, each classified by the theme's colours (frame_kind)
and listed in LOG's name less its suffix plus ".screens/frames.txt"; every frame whose kind
changes, and every frame taken by name, is kept there as a PNG.  Host checks for "splash":
grub-theme (a frame of GRUB's theme, one taken when GRUB's countdown shows on the serial line),
splash-shown (a frame of the splash after GRUB's last and before the console), with --esc
splash-esc (QMP send-key esc during the splash, after GRUB's last frame: the next frame shows
the boot messages, under half the theme's background and some text on it; then Esc again, and the
next frame the splash; the pair tried again, while the splash comes back, until the boot
messages show) and splash-shutdown (the power-off typed before the verdicts: QEMU gone within 90 s,
and a frame of the shutdown splash meanwhile); for "safe": safe-no-splash.  The guest's
linux/screen-checks.sh, its lines for the boot (screen_tags: splash-boot, splash-quit,
splash-watchdog, console-font; with --toram toram-progress, and shutdown-hold, which keeps the
shutdown splash up for splash-shutdown's screendumps; bios-simpledrm under BIOS;
safe-plain, and under BIOS safe-vgacon), and none of checks.sh's serial-plain and
no-splash-watchdog for "splash"; a frame "console" is taken before them, console-font's screen size (@SCREEN_PX@).  --test-args WORDS: more kernel
words after the transport's, for the by-hand modes (boot-modes.sh), as long as they fit that
comment line.  --emergency (with --screen splash; plymouth.md's uefi-splash-emergency, by hand)
adds the word emergency there, and checks the boot by its screendumps alone, since
emergency.target leaves the transport's serial getty out (PL10): grub-theme, splash-shown, and
emergency-screen (EMERGENCY_STABLE frames in a row after the splash's last show systemd's prompt,
a few lines of text at the top of a black tty1, by EMERGENCY_BY_S s), then QEMU is stopped.
The serial boots instead get host check serial-stream (amd64): GRUB's countdown and the
kernel's first line on the serial line, before the console, as the regexes above read them.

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
import base64
import gzip
import json
import mmap
import os
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib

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
# The console's menu: Linux's has [1-6] (item 5, the backup: stick-backup-boot.md; item 6,
# "Restore this PC", always shown since boot-menu.md's OQ3; [1-5] on an older stick with no
# backup); the others [1-4].
OLD_MENU = re.compile(rb"Choose \[1-[456]\]: ")
# Since RT13 the console runs bko-rescue (docs/design/rescue-tui.md, D7), and its menu is a
# command in bko-rescue's shell.  bko-rescue's first screen is told by its key line, which
# only a first screen ends with L, C and P, and which a new dialog writes whole, as one run in
# one attribute (a full frame): group 1 is the line up to its Shell key, back to the escape
# before it ("Arrows" in it: a list has the focus, so s is a key there, not typed).  Plain
# mode's first question offers s) shell.
RESCUE_FIRST = rb"([^\x1b\r\n]*)\| s: shell \|(?:[^\x1b\r\n]*\|)? L: lines \| C: colour \| P: plain"
PLAIN_FIRST = rb"Choose \[[^\]\r\n]*, s\]: "
# Either.  Console.expect takes a MENU on bko-rescue's screen on to the console's menu
# (Console.to_menu), so a caller sees the menu as before; img-boot.py and key-login-test.py
# take MENU from here.
MENU = re.compile(OLD_MENU.pattern + rb"|" + RESCUE_FIRST + rb"|" + PLAIN_FIRST)
# What bko-rescue's shell runs to show the console's menu (the console exports BKO_MENU,
# "console --menu"): exec, so that leaving the menu (Enter alone) goes back to bko-rescue.
TO_MENU = "exec $BKO_MENU"
# What is typed first at the BSD menu's Shell (to_sh): that is bash since 2027-01-01, where the
# image has it (rescue-tui.md, "The shell"), and the checks are for the system's own sh, which
# edits no long typed line once told not to.  So from a bash to what the item was before, and
# nothing in an sh (an older image).  exec: "exit" still goes to the menu.
TO_SH = {p: f'test -z "$BASH_VERSION" || exec /bin/sh {"-i" if p == "dragonfly" else "-l"}'
         for p in ("freebsd", "netbsd", "openbsd", "dragonfly")}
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
# to 600 characters: holt-features prints two whole feature lists
# (test_marker.py's test_holt_features_detail_is_kept_whole).
CHECK_FUNCTION = r"""
check() { n=$1; shift; if out=$(sh -c "$*" 2>&1); then r=ok; else r=FAIL; fi
          echo "BKO-CHECK $n $r $(echo "$out" | tr '\n' ' ' | cut -c1-600)"; }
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
TORAM_DROPS = {"ro-boot-initrd", "initrd-plymouth", "casper-identity", "marker", "live-media"}
# --default-restore's boot starts a restore (bko.restore): the checks that a normal boot
# starts none (no bko.restore, no /run/backotter/boot-backup, the mark of any run the boot
# starts) are left out; auto-*-checks.sh's auto-cmdline and auto-boot-run check that one.
AUTO_DROPS = {"no-boot-restore", "no-boot-backup"}
# The Linux menu (docs/design/boot-menu.md): entries by their id paths, as GRUB names an
# entry inside a submenu.  TORAM_PATH is TORAM_ENTRY's; TEST_DEFAULT the --test image's
# default; HARMLESS the ids a boot.env may name; BOOT_ENV_ALIASES the same entries' paths in
# the older menus, which a boot.env may name too: the menu before Other Options ("Other
# Options and the low-RAM entries") and the one with Advanced inside Other Options
# ("Automatic low-RAM mode"); AUTO_LOWMEM the top entries, the only ones with
# bko.lowmem=auto (and no entry has bko.lowmem); HARNESS_PATHS every path this harness and
# testvm/realworld/stick-backup-qemu.py boot (menu-paths).
TORAM_PATH = "other>bko-rescue-toram-serial"
TEST_DEFAULT = "other>bko-rescue-serial"
TOP_ITEMS = (("bko-restore-ram", "Restore this PC"), ("bko-backup-ram", "Back up this PC"),
             ("other", "Other Options..."))
HARMLESS = ("other>bko-rescue", "other>bko-rescue-nomodeset", "other>bko-rescue-serial",
            "other>bko-rescue-toram", "other>bko-rescue-toram-serial")
BOOT_ENV_ALIASES = {"advanced>bko-rescue": "other>bko-rescue",
                    "advanced>bko-rescue-nomodeset": "other>bko-rescue-nomodeset",
                    "advanced>more>bko-rescue-serial": "other>bko-rescue-serial",
                    "advanced>more>bko-rescue-toram": "other>bko-rescue-toram",
                    "advanced>more>bko-rescue-toram-serial": "other>bko-rescue-toram-serial",
                    "other>advanced>bko-rescue": "other>bko-rescue",
                    "other>advanced>bko-rescue-nomodeset": "other>bko-rescue-nomodeset",
                    "other>advanced>bko-rescue-serial": "other>bko-rescue-serial",
                    "other>advanced>bko-rescue-toram": "other>bko-rescue-toram",
                    "other>advanced>bko-rescue-toram-serial": "other>bko-rescue-toram-serial"}
AUTO_LOWMEM = {"bko-restore-ram": "bko.restore", "bko-backup-ram": "bko.stick-backup"}
# The dry run's entry (docs/design/rescue-tui.md, "Dry run", D14; RT13): the console runs
# bko-rescue --dry-run on DRY_RUN_ARG.
DRY_RUN_PATH = "other>bko-rescue-dry-run"
DRY_RUN_TITLE = "BackOtter rescue (dry run)"
DRY_RUN_ARG = "bko.dry-run"
# The status line of the console before RT13 (its old menu first, no bko-rescue): such an image
# has no dry run's entry, and still works (D7), so menu-dry-run doesn't want one there.
PRE_RT13_STATUS = b"BackOtter rescue stick (placeholder console) on "
# The status line of the console since RT13, above its menu each time it puts that up; and under
# it, why the menu is up: bko-rescue's failures in a row, or (Linux) a backup or restore, the
# boot's own or one on another console (console_rescue).
RT13_STATUS = b"BackOtter rescue stick: the menu, on "
RESCUE_ENDED = re.compile(rb"bko-rescue ended \(status [^)\r\n]*\) \d+ times in a row")
RUN_FIRST = re.compile(rb"  Enter: start bko-rescue(?:, once that run has ended)?\r?\n")
HARNESS_PATHS = ("bko-restore-ram", "bko-backup-ram", "other>bko-restore-serial",
                 "other>bko-backup-serial") + HARMLESS
# The automatic low-RAM mode's edge (boot-menu.md): MemTotal under 3.0 GiB, in KiB.
AUTO_EDGE_KIB = 3145728
# --screen (docs/design/plymouth.md, "Tests"): the entries whose console is the screen, booted
# with the screen transport: TRANSPORT_ARGS in $bko_test_args (test_args_patches), so that ttyS0
# is a getty (the BackOtter console's, as on a serial entry) but not a kernel console, and the
# splash stays graphical (/sys/class/tty/console/active stays tty0).  "splash" boots BackOtter
# menu (with --toram its run from RAM twin), "safe" the safe graphics entry, the plain text boot.
SCREEN_ENTRY = {"splash": "other>bko-rescue", "safe": "other>bko-rescue-nomodeset"}
SCREEN_TORAM_ENTRY = "other>bko-rescue-toram"
TRANSPORT_ARGS = "systemd.wants=serial-getty@ttyS0.service"
# make-img.sh's head exports bko_test_args after a comment line: test_args_patches writes
# 'set bko_test_args="WORDS"' over that comment, padded with spaces (GRUB ignores them), so the
# menu keeps its length, as default_patches keeps the default field's.
TEST_ARGS_EXPORT = b"export bko_test_args"
# The splash's colours, and those of GRUB's theme up to 2026-12 (plymouth.md, "The look"), whose
# images are still tested: the background #1F2937 and the logo's accent #2563EB, which that
# theme draws at the top of the screen, the splash a little above the middle (two-step's
# vertical .40).  GRUB_DESIGNS below has the designs since.  A screendump is "grub" or "splash" when
# SCREEN_BG_SHARE of it is the background (spec: "mostly #1F2937"); "grub" when LOGO_TOP_SHARE
# of its top band (TOP_BAND of its height) is the accent.  Else "grub" when it shows a design of
# GRUB_DESIGNS (grub_design).  Else "black" (nothing drawn), "text"
# (text on black: the console viewer, a text console) or "other" (bko-rescue's blue, a VT).
THEME_RGB = (0x1F, 0x29, 0x37)
LOGO_RGB = (0x25, 0x63, 0xEB)
SCREEN_BG_SHARE = 0.80
LOGO_TOP_SHARE = 0.005
TOP_BAND = 0.22
# GRUB's designs (stick/grub/themes/), each a full-screen picture: points of it with their
# colours, where neither a menu nor the key line comes.  "size": the picture's; "menu": points in
# its own pixels (GRUB scales it to fill the screen and cuts what is over, the same on both
# sides: desktop-image-scale-method "crop"), for the first screen and Other Options...; "text":
# points in thousandths of the screen, for terminal.jpg, which GRUB stretches to it (the frame
# after Enter, "c", "e"); "upright", if a design has it: the same, for the picture that the
# theme stretches over upright screens.  A frame shows the design when DESIGN_SHARE of the points on the
# screen, and DESIGN_POINTS of them at least, are within DESIGN_NEAR of their colour; and when the
# lighter half of these is lighter than the darker half on the screen too, by DESIGN_STEP of what it
# should be.  "text"'s points are all near one dark colour, and a flat screen of it, or the splash with
# a panel on it, is no design.  (On real frames the step is 0.95 and more.)  An entry
# is what "stick/art/make-grub-art.py --probes NAME" prints; test_grub_theme.py checks it.
DESIGN_SHARE = 0.8
DESIGN_POINTS = 8
DESIGN_NEAR = 16
DESIGN_STEP = 0.7
GRUB_DESIGNS = [
    {"name": "golden-river", "size": (2520, 1080),
     "menu": [
         (571, 7, "F49F52"), (931, 7, "F6A95E"), (1129, 7, "F7AD62"), (1375, 7, "F7AD63"),
         (1591, 7, "F6AA5E"), (1813, 7, "F5A357"), (655, 73, "F7AB5D"), (1153, 73, "F9B971"),
         (841, 79, "F7B164"), (1423, 91, "F9BB72"), (1663, 91, "F8B367"), (1927, 91, "F7AB5D"),
         (1279, 121, "FBC27B"), (943, 133, "FABC71"), (733, 145, "F9B769"), (1537, 175, "FBC47A"),
         (1699, 187, "F9BE71"), (1021, 199, "FBC981"), (1321, 199, "FCCF8B"), (1951, 199, "F9B969"),
         (571, 1015, "632E16"), (1903, 1021, "5E2A13"), (619, 1069, "54210E"), (1951, 1069, "53200D")],
     "text": [
         (4, 7, "4D271C"), (381, 7, "4F2B1F"), (904, 7, "4D271C"), (654, 148, "543024"),
         (112, 151, "512C21"), (433, 200, "553328"), (843, 244, "532F23"), (212, 311, "543226"),
         (483, 385, "5C3B32"), (993, 385, "573327"), (704, 407, "58362C"), (8, 511, "522D24"),
         (981, 540, "422119"), (379, 570, "5A382C"), (768, 596, "4F2D23"), (585, 622, "59372B"),
         (256, 629, "4D2B21"), (93, 662, "371A14"), (506, 685, "45211B"), (172, 762, "44231C"),
         (918, 766, "371B15"), (725, 807, "3D211B"), (306, 833, "5A3932"), (270, 862, "371D17")]},
    {"name": "hello", "size": (2520, 1080),
     "menu": [
         (1333, 145, "FDF3E7"), (1891, 145, "FDF4E8"), (1681, 205, "FDF5E8"), (1921, 277, "F7EDE1"),
         (1483, 289, "F7EDE1"), (1333, 367, "FAF0E4"), (1543, 511, "130A07"), (1927, 523, "150C08"),
         (1885, 529, "FAFAFA"), (1525, 535, "FAFAFA"), (1903, 559, "130A07"), (1537, 565, "140B07"),
         (1633, 637, "35231D"), (1807, 637, "35231D"), (1651, 661, "0D0705"), (1741, 661, "291A16"),
         (1783, 667, "0C0705"), (1741, 679, "251614"), (1693, 685, "231613"), (1735, 703, "1E1311"),
         (1927, 991, "FEFDF9"), (1519, 1003, "FDFBF5"), (1747, 1063, "F9F1E4"), (1393, 1069, "F4EBDD")],
     "upright": [
         (9, 572, "F7EDE1"), (985, 572, "F7EDE1"), (900, 660, "EFE5D9"), (87, 674, "F0E6DA"),
         (485, 738, "271815"), (493, 738, "271815"), (501, 738, "271815"), (509, 738, "271815"),
         (517, 738, "261814"), (485, 743, "251614"), (493, 743, "251714"), (501, 743, "251714"),
         (509, 743, "241713"), (517, 743, "241613"), (485, 748, "221512"), (509, 748, "221512"),
         (9, 777, "F2E8DC"), (985, 782, "F1E8DC"), (71, 826, "EAE0D4"), (985, 889, "EAE1D4"),
         (40, 918, "FDFDF8"), (314, 918, "FDFDF8"), (985, 918, "FDFDF8"), (509, 928, "FDFBF5")],
     "text": [
         (5, 9, "1B2433"), (372, 9, "1D2532"), (281, 74, "1C2531"), (195, 134, "1B2433"),
         (62, 245, "1B2433"), (708, 356, "41322D"), (820, 444, "46332C"), (127, 449, "1C2531"),
         (940, 518, "41322D"), (36, 550, "1B2333"), (619, 564, "47342D"), (773, 662, "4C362B"),
         (130, 712, "1D2532"), (895, 717, "46332C"), (669, 740, "49352C"), (5, 777, "1B2433"),
         (539, 777, "41322C"), (809, 814, "47342D"), (101, 888, "182130"), (611, 888, "3E2F2A"),
         (861, 893, "3E2F29"), (690, 935, "453631"), (33, 986, "1D2635"), (184, 986, "1F2734")]},
    {"name": "origami", "size": (1920, 3414),
     "menu": [
         (7, 1459, "2C2F39"), (1789, 1459, "2C2F39"), (133, 1537, "2C2F39"), (1909, 1633, "2C2F39"),
         (31, 1639, "2C2F39"), (1849, 1717, "2B2E38"), (133, 1741, "2C2F39"), (1909, 1747, "282B35"),
         (1789, 1807, "2C2F39"), (1897, 1807, "A62F77"), (7, 1825, "2C2F39"), (1807, 1831, "FB4CB2"),
         (85, 1861, "2B2E38"), (1789, 1951, "DB3E9A"), (169, 1975, "6B42BA"), (13, 1981, "2B2E38"),
         (247, 2047, "FB4CB2"), (1771, 2059, "F7AC2A"), (169, 2089, "BF7A17"), (1663, 2107, "583799"),
         (325, 2125, "DB3E9A"), (349, 2125, "A62F77"), (7, 2191, "FDBB2D"), (1855, 2221, "CA821A")],
     "text": [
         (3, 5, "242D3C"), (168, 5, "192231"), (553, 5, "2A3342"), (984, 5, "262F3E"),
         (993, 16, "1B2433"), (718, 194, "1B2534"), (25, 283, "17202F"), (537, 288, "1B2433"),
         (887, 300, "101928"), (331, 311, "2A3342"), (281, 355, "17202F"), (115, 466, "1C2533"),
         (865, 466, "2A3342"), (690, 488, "1A2332"), (478, 550, "222B39"), (184, 638, "161F2E"),
         (450, 677, "141D2C"), (800, 705, "151E2D"), (3, 744, "192231"), (59, 761, "333C4B"),
         (640, 811, "27303F"), (296, 977, "1A2332"), (300, 977, "1D2635"), (993, 988, "303948")]},
]
# A screendump every SCREEN_STEP s while the system comes up, every SHUTDOWN_STEP s while it
# powers off (plymouth's shutdown splash is up for a few seconds), and QEMU given SHUTDOWN_WAIT_S
# to end.  --esc: ESC_AFTER_S s into the splash QMP's send-key esc, then a screendump
# ESC_SETTLE_S s later, then esc again (two-step's second Esc goes back to the splash), and a
# screendump after it.  The viewer shows boot messages only once there are some: early in the
# initrd (quiet) it is black but for the splash's subtitle (PL10, F5), so a frame after Esc shows
# them when VIEWER_TEXT_SHARE of it is neither black nor the background; until one does, the pair
# is tried again ESC_RETRY_S after the splash is back, while ESC_TRY_S has not passed since the
# first Esc and the splash comes back each time.  pause() waits up to ESC_WAIT_S for a try.
SCREEN_STEP = 1.0
SHUTDOWN_STEP = 0.25
SHUTDOWN_WAIT_S = 90
ESC_AFTER_S = 2.0
ESC_SETTLE_S = 1.5
ESC_RETRY_S = 1.0
ESC_TRY_S = 20.0
ESC_WAIT_S = 10.0
VIEWER_TEXT_SHARE = 0.01
# --emergency (plymouth.md's uefi-splash-emergency, by hand): EMERGENCY_WORD after the transport's,
# and a pass by screendumps alone, since emergency.target's transaction leaves out the transport's
# serial getty (PL10).  systemd's emergency prompt is a few lines at the top of tty1, on black
# (PL10's PNG 29: 0.13% of the screen lit, nothing below 10% of its height): a frame shows it
# when under EMERGENCY_BG_SHARE of it is the theme's background, at least EMERGENCY_MIN_LIT of it
# is neither black nor background, and nothing lit lies below EMERGENCY_TOP of its height (the
# empty viewer's subtitle lies at .82, a console's text fills the screen).  EMERGENCY_STABLE such
# frames in a row, after the splash's last, by EMERGENCY_BY_S s after QEMU's start.
EMERGENCY_WORD = "emergency"
# --test-args words that boot emergency.target: --emergency's, refused there.
EMERGENCY_TEST_WORDS = {EMERGENCY_WORD, "systemd.unit=emergency.target"}
EMERGENCY_BG_SHARE = 0.05
EMERGENCY_MIN_LIT = 0.0005
EMERGENCY_TOP = 0.25
EMERGENCY_STABLE = 3
EMERGENCY_BY_S = 60.0
# A pattern that matches nothing: Console.expect with it reads the serial line for a while.
NEVER = re.compile(rb"(?!)")
# The tags of linux/screen-checks.sh's lines: each typed (without its tag) only on such a boot
# (screen_tags): [splash], [splash-toram] (with --toram), [splash-bios], [safe], [safe-bios].
SCREEN_TAG = re.compile(r"\[(splash|splash-toram|splash-bios|safe|safe-bios)\] ")
# checks.sh's checks a screen boot leaves out: these two are for the boots with no splash.
SCREEN_DROPS = {"splash": {"serial-plain", "no-splash-watchdog"}, "safe": set()}
# make-img.sh's default line: a fixed-width field, the value padded with spaces after its
# closing quote (GRUB ignores them); an older image's numbered default.
DEFAULT_FIELD = re.compile(rb'^set default="([^"$]*)"( *)$', re.M)
NUMBERED_DEFAULT = re.compile(rb"set timeout=-?\d+\nset default=(\d+)\n")
ENTRY_HEAD = re.compile(r"""^\s*(menuentry|submenu)\s+(?:"([^"]*)"|'([^']*)')(.*)$""")
ENTRY_ID = re.compile(r"""--id(?:=|\s+)(?:"([^"]*)"|'([^']*)'|([^\s{}]+))""")
# GRUB's part of the serial log: up to the kernel's first line (the EFI stub's, or Linux's
# once console= is the serial port), without terminal escapes; its countdown's seconds.
KERNEL_START = re.compile(rb"EFI stub: |Linux version \d|Decompressing Linux|Booting the kernel")
ESCAPES = re.compile(rb"\x1b(?:\[[0-?]*[ -/]*[@-~]|[()][0-9A-Za-z]|[=>78DEHMc])")
# The first screen of BackOtter's menu in FreeBSD's loader (stick/freebsd/loader/backotter.lua).
LOADER_ROWS = ("[B] Start BackOtter", "[O] Other Options...", "[R] Restart")
COUNTDOWN = re.compile(rb"executed automatically in (\d+) ?s")
# --boot-env's first boot, under BIOS and UEFI (NOISE_MODES; amd64): what a COM port with nothing
# on it may bring while GRUB counts down (a break read as a NUL, a stray space).  Never a key that
# does anything in GRUB's menu (e, c, Enter, digits, arrows), but a key all the same: any key stops
# a countdown that reads it (GRUB's NUL is no key, the space is).  SeaBIOS reads nothing there.
# OVMF does: it makes COM1 a console of its own (its PlatformBootManagerLib adds the ISA bridge's
# COM1 to ConIn, ConOut and ErrOut at every boot), and its TerminalDxe puts the port's keys on
# GRUB's console (testvm/holttest1d/ht1.sh, guix15), whatever terminal_input says, so the noise
# would stop any image's countdown.  A PC like the A100 has no such console, and UEFI's noise
# boot gets OVMF's variables made so (QUIET_COM1_VARS).  NOISE_WAIT_S: how long after the
# noise the countdown's next tick (or the kernel's start) may take.
SERIAL_NOISE = "\x00 "
NOISE_MODES = ("bios", "uefi")
NOISE_WAIT_S = 15
# UEFI's noise boot (quiet_com1): ConIn, ConOut and ErrOut written into the copy of OVMF's
# variables before it starts, with attributes OVMF never gives them (non-volatile and boot
# service, not runtime: NV_BS).  edk2's variable driver refuses to rewrite a variable with other
# attributes, so OVMF's own update at boot fails and they stay these: ConIn the PS/2 keyboard
# alone (q35's LPC at 00:1f.0), ConOut and ErrOut empty.  OVMF then never makes COM1 a console
# nor reads it, while GRUB's `serial --unit=0` still finds the UART at 0x3f8 and reads it when
# terminal_input says so.  ConIn alone isn't enough: OVMF's terminal on COM1 for ConOut still
# reads the port, and takes the noise before GRUB does on an image that reads serial keys
# (boot-menu.md, "Headless boxes": tried on Clementi, 2026-12-16).  virt-fw-vars
# (python3-virt-firmware, on every farm host: testvm/HOSTS.md) writes them.
GLOBAL_VARIABLE = "8be4df61-93ca-11d2-aa0d-00e098032b8c"
NV_BS = 0x3
DP_END = "7fff0400"
PS2_KEYBOARD = ("02010c00d041030a00000000"     # PciRoot(0x0): ACPI PNP0A03, UID 0
                "01010600" "00" "1f"           # Pci(0x1F,0x0): function 0, device 0x1f
                "02010c00d041030300000000"     # Acpi(PNP0303,0x0): the PS/2 keyboard
                + DP_END)
QUIET_COM1_VARS = (("ConIn", PS2_KEYBOARD), ("ConOut", DP_END), ("ErrOut", DP_END))
# --backup-ram's internal disk and --restore-otherdisk's run (boot-menu.md): the
# machine's install-id and hostname, the backup's password, and the console's screens.
SRC_SERIAL = "BKOSRC"
SRC_ID = "6e6e6e6e-0000-4000-8000-000000000006"
SRC_FS_UUID = "6e6e6e6e-1111-4000-8000-000000000006"
SRC_HOST = "bm-source"
BACKUP_PW = "bko-boot-menu-7"
BKDISK_SERIAL = "BKOBKDISK"
NO_BACKUPS = re.compile(rb"No backups found on this stick or any other disk\.")
CHOOSER = re.compile(rb"Choose 1-\d+(?: \[\d+\])?: ")
RESTORE_PASSWORD = re.compile(rb"The backup's password: ")
ERASE_PROMPT = re.compile(rb"Type ERASE to go on: ")
RESTORE_PASS_SCREEN = re.compile(rb"p: power off   m: menu ")
RESTORE_FAIL_SCREEN = re.compile(rb"Enter: menu   r: reboot   p: power off ")
COMPARED = re.compile(rb"compared (\d+) entries: (\d+) unexpected differences")
# Checks whose command runs long (a whole backup), and how long type_script waits for them.
CHECK_TIMEOUT = {"backup-ram-run": 1800, "setup-backup-run": 3600}


def backup_script(prefix: str, src_id: str | None) -> str:
    """bko-stick-backup run as checks PREFIX-run, -done, -p4 (and -from-ram, when PREFIX is
    backup-ram): a password file in RAM, YES on stdin; SRC_ID: the machine folder it must
    have made (None: any)."""
    folder = f"backotter/machines/{src_id}/repo" if src_id else "backotter/machines/*/repo"
    lines = [
        f"check {prefix}-run 'printf \"%s\\n\" {BACKUP_PW} >/run/bko-bt-pw; printf \"YES\\n\" | "
        f"bko-stick-backup --password-file /run/bko-bt-pw >/run/bko-bt-backup.out 2>&1; r=$?; "
        f"grep -E \"RESULT|^Done\" /run/bko-bt-backup.out | tail -n 3; echo \"exit $r\"; "
        f"test $r = 0 || grep -hv unmounting /run/backotter/stick-backup/*/run.log | grep -B8 -m 1 \"^[0-9:]*   exit [1-9]\"; "
        f"test $r = 0'",
        f"check {prefix}-done 'grep -F \"Done: the backup is checked.\" /run/bko-bt-backup.out'",
        f"check {prefix}-p4 'mkdir -p /mnt/bko-bt && mount -o ro LABEL=BKOBACKUP /mnt/bko-bt && "
        f"ls -d /mnt/bko-bt/backotter-backup.json /mnt/bko-bt/restorable.json /mnt/bko-bt/{folder}; "
        f"r=$?; umount /mnt/bko-bt; exit $r'",
    ]
    if prefix == "backup-ram":
        lines.append(f"check {prefix}-from-ram 'f=$(findmnt -no FSTYPE /cdrom); echo \"/cdrom: $f\"; "
                     f"test \"$f\" = tmpfs'")
    return "\n".join(lines) + "\n"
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
        self.rescue_screens = 0   # bko-rescue's first screens taken on to the menu (to_menu)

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
                    if pat is MENU and not OLD_MENU.fullmatch(m[0]):
                        self.to_menu(m)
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

    def to_menu(self, m: re.Match[bytes]) -> None:
        """MENU matched bko-rescue's first screen, M: its shell, then there TO_MENU, so that the
        console's menu is up, as on an image before RT13.  Full screen: s, after a Tab when no
        list has the focus (a text field's, such as Type a location's, would take the s as
        typed: Tab moves it to a button); plain mode: s and Enter."""
        self.rescue_screens += 1
        if m[1] is not None:
            self.send("s" if b"Arrows" in m[1] else "\ts")
        else:
            self.send("s\n")
        self.expect(PROMPT, timeout=60, nudge="\r")
        self.send(TO_MENU + "\n")
        self.expect(OLD_MENU, timeout=60, nudge="")

    def send(self, text: str) -> None:
        assert self.proc.stdin is not None
        data = text.encode()
        step = 16 if self.rate else len(data)
        for i in range(0, len(data), step):
            self.proc.stdin.write(data[i:i + step])
            self.proc.stdin.flush()
            if self.rate:
                time.sleep(step / self.rate)


def to_sh(con: Console, platform: str) -> None:
    """At the menu's Shell, its prompt just matched: the system's own sh (TO_SH)."""
    if platform in TO_SH:
        con.send(TO_SH[platform] + "\n")
        con.expect(PROMPT, timeout=30, nudge="\r")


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
    for off, data in sector_runs(img, patches):
        write_overlay(stick, img, off, data, tmp)
    return cmd + ["-drive", f"if=none,id=stick,format=qcow2,file={stick}",
                  "-device", f"usb-storage,bus=usb.0,drive=stick,bootindex={mine}"
                  + (",serial=BKOBOOT" if other is not None else "") + (",id=stickdev" if patches else "")]


def sector_runs(backing: str, patches) -> list[tuple[int, bytes]]:
    """PATCHES ((OFFSET, BYTES)) as whole 512-byte sectors of BACKING, with every patch in it:
    the patches of one menu copy (the default's field, --screen's bko_test_args line) share
    a sector, and write_overlay, writing one, would put the backing's bytes back over the
    other.  In offset order, runs of touching sectors joined."""
    sectors: dict[int, bytearray] = {}
    if not patches:
        return []
    with open(backing, "rb") as f:
        for off, data in patches:
            for first in range(off // 512 * 512, off + len(data), 512):
                if first not in sectors:
                    f.seek(first)
                    sectors[first] = bytearray(f.read(512).ljust(512, b"\0"))
            for i, b in enumerate(data):
                sectors[(off + i) // 512 * 512][(off + i) % 512] = b
    runs: list[tuple[int, bytes]] = []
    for first in sorted(sectors):
        if runs and runs[-1][0] + len(runs[-1][1]) == first:
            runs[-1] = (runs[-1][0], runs[-1][1] + bytes(sectors[first]))
        else:
            runs.append((first, bytes(sectors[first])))
    return runs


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


def menu_items(text: str) -> list[dict]:
    """GRUB menu TEXT's entries and submenus, in order, each {"kind": menuentry or submenu,
    "title", "id" (its --id, or None), "path" (the ids, or titles where there is none, from
    the top, joined by ">": how GRUB names an entry inside a submenu), "depth", "linux" (an
    entry's linux line's words, or None), "body" (an entry's lines)}.  Comment lines are
    skipped; a block opens with "{" ending its line (or holds its body between "{" and "}"
    on that line) and closes at a line of "}"."""
    items: list[dict] = []
    stack: list[dict] = []
    for line in text.splitlines():
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        m = ENTRY_HEAD.match(line)
        if m and not (stack and stack[-1]["kind"] == "menuentry"):
            title = m[2] if m[2] is not None else m[3]
            i = ENTRY_ID.search(m[4])
            eid = next(g for g in i.groups() if g is not None) if i else None
            key = eid or title
            item = {"kind": m[1], "title": title, "id": eid, "depth": len(stack),
                    "path": ">".join([x["key"] for x in stack] + [key]), "key": key, "linux": None, "body": []}
            items.append(item)
            rest = m[4].rstrip()
            if rest.endswith("{"):
                stack.append(item)
            elif "{" in rest and rest.endswith("}"):
                item["body"].append(rest[rest.index("{") + 1:-1].strip())
            continue
        if s == "}" and stack:
            stack.pop()
            continue
        if stack and stack[-1]["kind"] == "menuentry":
            entry = stack[-1]
            entry["body"].append(s)
            words = s.split()
            if words[0] in ("linux", "linuxefi") and entry["linux"] is None:
                entry["linux"] = words[1:]
    for item in items:
        del item["key"]
    return items


def menu_cfg(img: str, tmp: str) -> bytes:
    """IMG's menu, /boot/grub/grub.cfg, read with xorriso."""
    cfg = os.path.join(tmp, "grub.cfg")
    subprocess.run(["xorriso", "-osirrox", "on", "-indev", img, "-extract", "/boot/grub/grub.cfg", cfg],
                   check=True, capture_output=True)
    with open(cfg, "rb") as f:
        text = f.read()
    os.remove(cfg)
    return text


def default_patches(img: str, tmp: str, path: str, text: bytes | None = None) -> list[tuple[int, bytes]]:
    """Where IMG's menu (TEXT, else menu_cfg's) holds its default, and the bytes that make
    PATH, an entry's id path (docs/design/boot-menu.md), the default: make-img.sh's fixed
    field, 'set default="PATH"' padded with spaces to its width.  An older image's menu,
    flat, with "set default=N": N made the number of PATH's last id among its entries, as
    GRUB numbers them, in their order.  Each copy of the menu's bytes in IMG gets them."""
    if text is None:
        text = menu_cfg(img, tmp)
    m = DEFAULT_FIELD.search(text)
    if m:
        paths = [i["path"] for i in menu_items(text.decode(errors="replace"))]
        if path not in paths:
            raise RuntimeError(f"{img}: its menu has no entry {path}")
        at, width = m.start(), m.end() - m.start()
        new = f'set default="{path}"'.encode()
        if len(new) > width:
            raise RuntimeError(f"{img}: its default field ({width} bytes) is too short for {path}")
        new = new.ljust(width)
    else:
        old = NUMBERED_DEFAULT.match(text)
        ids = re.findall(rb'^ *menuentry "[^"]*" --id (\S+) [^\n]*\{$', text, re.M)
        last = path.rsplit(">", 1)[-1].encode()
        if not old or last not in ids:
            raise RuntimeError(f"{img}: its menu has no default field, nor a numbered default and a "
                               f"{last.decode()} entry")
        new = str(ids.index(last)).encode()
        if len(new) != len(old[1]):
            raise RuntimeError(f"{img}: default {old[1].decode()} and {last.decode()}'s {new.decode()} differ in length")
        at = old.start(1)
    return menu_copies(img, text, at, new)


def menu_copies(img: str, text: bytes, at: int, new: bytes) -> list[tuple[int, bytes]]:
    """(offset, NEW) for byte AT of the menu TEXT in each copy of its bytes in IMG: a copy is
    found by the menu's text up to the end of AT's line (at least its first 512 bytes)."""
    end = text.find(b"\n", at)
    head = text[:max(min(len(text), 512), len(text) if end < 0 else end)]
    found = []
    with open(img, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as mm:
        i = mm.find(head)
        while i >= 0:
            found.append((i + at, new))
            i = mm.find(head, i + 1)
    if not found:
        raise RuntimeError(f"{img}: can't find its menu's bytes")
    return found


def test_args_patches(img: str, tmp: str, words: str, text: bytes | None = None) -> list[tuple[int, bytes]]:
    """The bytes that set $bko_test_args to WORDS in IMG's menu (TEXT, else menu_cfg's): make-img.sh
    exports it in the menu's head, empty, after a comment line (docs/design/plymouth.md, "Kernel line
    per entry"), and that comment line becomes 'set bko_test_args="WORDS"', padded with spaces to
    its length, in each copy of the menu's bytes.  An image whose menu has no such export (before
    the plymouth branch) or whose comment is too short for WORDS: RuntimeError."""
    if text is None:
        text = menu_cfg(img, tmp)
    if '"' in words or "$" in words or "\n" in words:
        raise ValueError(f"bko_test_args: no quote, $ or new line in {words!r}")
    m = re.search(rb"^([^\n]*)\n" + re.escape(TEST_ARGS_EXPORT) + rb"[ \t]*$", text, re.M)
    if not m:
        raise RuntimeError(f"{img}: its menu exports no bko_test_args (an image from before the screen tests)")
    comment = m[1]
    if not comment.lstrip().startswith(b"#"):
        raise RuntimeError(f"{img}: the line before its 'export bko_test_args' is no comment: {comment!r}")
    new = f'set bko_test_args="{words}"'.encode()
    if len(new) > len(comment):
        raise RuntimeError(f"{img}: the comment before its 'export bko_test_args' ({len(comment)} bytes) is too "
                           f"short for {new.decode()!r}")
    return menu_copies(img, text, m.start(1), new.ljust(len(comment)))


def toram_patches(img: str, tmp: str) -> list[tuple[int, bytes]]:
    """default_patches for TORAM_PATH, the run from RAM serial entry."""
    return default_patches(img, tmp, TORAM_PATH)


def menu_timeout(text: str) -> str | None:
    """The menu's own "set timeout=" (the first at a line's start), or None."""
    for line in text.splitlines():
        if line.startswith("set timeout="):
            return line.split("=", 1)[1].strip().strip('"')
    return None


def menu_shape_checks(text: bytes) -> list[tuple[str, bool, str]]:
    """The Linux menu's shape (docs/design/boot-menu.md), as (name, ok, detail): menu-top (Restore
    this PC, Back up this PC, both toram, and the Other Options... submenu, first; on a --test
    image the top two's console on the serial line too, on a release image no console=),
    menu-timeout (-1 and no default on a release image; 3 and TEST_DEFAULT on a --test one, its
    field wide enough for any of HARNESS_PATHS), menu-restore (the restore entries bko.restore,
    never inside a restorable.json test), menu-lowmem (AUTO_LOWMEM's entries toram,
    bko.lowmem=auto and their own word; no other entry bko.lowmem=auto, and none bko.lowmem),
    menu-dry-run (DRY_RUN_PATH, titled DRY_RUN_TITLE, the one entry with DRY_RUN_ARG:
    docs/design/rescue-tui.md, D14) and menu-paths (every one of HARNESS_PATHS there)."""
    t = text.decode(errors="replace")
    items = menu_items(t)
    by = {i["path"]: i for i in items}
    out = []
    top = [i for i in items if i["depth"] == 0]
    words = lambda p: (by.get(p) or {}).get("linux") or []
    timeout = menu_timeout(t)
    consoles = lambda p: [w for w in words(p) if w.startswith("console=")]
    if timeout == "3":
        cons_ok = all(len(consoles(p)) == 2 and consoles(p)[0] == "console=tty0"
                      and re.fullmatch(r"console=tty(S0|AMA0),115200n8", consoles(p)[1]) for p in AUTO_LOWMEM)
    else:
        cons_ok = not any(consoles(p) for p in AUTO_LOWMEM)
    ok = (tuple((i["id"], i["title"]) for i in top[:3]) == TOP_ITEMS and top[2]["kind"] == "submenu"
          and {"toram", "bko.restore"} <= set(words("bko-restore-ram"))
          and {"toram", "bko.stick-backup"} <= set(words("bko-backup-ram")) and cons_ok)
    out.append(("menu-top", ok, "top: " + "; ".join(f"{i['title']} ({i['id']})" for i in top)
                + f"; bko-restore-ram: {' '.join(words('bko-restore-ram')[-3:])}"
                + f"; bko-backup-ram: {' '.join(words('bko-backup-ram')[-3:])}"
                + f"; their consoles: {' '.join(consoles('bko-restore-ram')) or 'none'}"))
    m = DEFAULT_FIELD.search(text)
    default = m[1].decode() if m else None
    width = len(m[0]) if m else 0
    need = len('set default=""') + max(len(p) for p in HARNESS_PATHS)
    if timeout == "-1":
        kind, ok = "release", not default
    elif timeout == "3":
        kind, ok = "--test", default == TEST_DEFAULT and width >= need
    else:
        kind, ok = "neither", False
    out.append(("menu-timeout", ok, f"{kind}: timeout={timeout}, default {default!r}, "
                                    f"its field {width} bytes (needs {need})"))
    live = [ln.strip() for ln in t.splitlines() if not ln.strip().startswith("#")]
    hidden = [ln for ln in live if "restorable.json" in ln]
    restores = ("bko-restore-ram", "other>bko-restore-serial")
    bad = [p for p in restores if "bko.restore" not in words(p) or "bko.stick-restore" in words(p)]
    out.append(("menu-restore", not hidden and not bad,
                f"restore entries {', '.join(restores)}: "
                + (f"not bko.restore: {', '.join(bad)}; " if bad else "bko.restore; ")
                + (f"behind {hidden[0]}" if hidden else "no restorable.json test")))
    low = [p for p, w in AUTO_LOWMEM.items()
           if not {"toram", "bko.lowmem=auto", w} <= set(words(p))]
    others = [i["path"] for i in items if i["path"] not in AUTO_LOWMEM and "bko.lowmem=auto" in (i["linux"] or [])]
    forced = [i["path"] for i in items if "bko.lowmem" in (i["linux"] or [])]
    out.append(("menu-lowmem", not low and not others and not forced,
                f"automatic low-RAM entries {', '.join(AUTO_LOWMEM)}: "
                + (f"not toram, bko.lowmem=auto and their own word: {', '.join(low)}" if low
                   else "toram bko.lowmem=auto")
                + (f"; bko.lowmem=auto on others too: {', '.join(others)}" if others else "; on no other entry")
                + (f"; bko.lowmem on {', '.join(forced)}" if forced else "; bko.lowmem on none")))
    dry = [i["path"] for i in items if DRY_RUN_ARG in (i["linux"] or [])]
    out.append(("menu-dry-run", dry == [DRY_RUN_PATH] and by[DRY_RUN_PATH]["title"] == DRY_RUN_TITLE,
                f"{DRY_RUN_ARG} on: {', '.join(dry) or 'none'}"
                + (f"; {DRY_RUN_PATH}: {by[DRY_RUN_PATH]['title']!r}" if DRY_RUN_PATH in by else f"; no {DRY_RUN_PATH}")))
    missing = [p for p in HARNESS_PATHS if p not in by]
    out.append(("menu-paths", not missing, "missing: " + ", ".join(missing) if missing
                else f"all {len(HARNESS_PATHS)} the harness boots"))
    return out


def dry_run_gate(checks: list[tuple[str, bool, str]], log: bytes) -> list[tuple[str, bool, str]]:
    """CHECKS with menu-dry-run passed, saying why, when LOG (the serial line's) shows the
    console from before RT13: its status line, and neither bko-rescue's first screen nor plain
    mode's first question.  An image built before RT13 has no dry run's entry (D7: older images
    still work); an image since has one, and its console shows bko-rescue first."""
    if PRE_RT13_STATUS not in log or re.search(RESCUE_FIRST, log) or re.search(PLAIN_FIRST, log):
        return checks
    return [(n, True, d + "; not wanted: the console is from before RT13 (its old menu, no bko-rescue)")
            if n == "menu-dry-run" and not ok else (n, ok, d) for n, ok, d in checks]


def console_rescue(log: bytes, own_run: bool = False) -> tuple[bool | None, str]:
    """console-rescue: did bko-rescue come up on the console?  LOG: all the serial line has had,
    up to a console's menu at least (MENU).  True: bko-rescue's own first screen, or plain mode's
    first question.  None, left out: the console is from before RT13 (the last status line is
    its), or, with OWN_RUN (the boot was to start a backup or restore itself), that run came
    first.  False: the console since RT13 put its menu up and bko-rescue never came (D7's
    fallback, whatever bko-rescue's exit status was), or can't tell: no status line either, so no
    BackOtter console on that line."""
    if re.search(RESCUE_FIRST, log) or re.search(PLAIN_FIRST, log):
        return True, "bko-rescue's own first screen came up"
    old, new = log.rfind(PRE_RT13_STATUS), log.rfind(RT13_STATUS)
    if old > new:
        return None, "the console is from before RT13 (its old menu, no bko-rescue)"
    if new < 0:
        return False, "can't tell: neither bko-rescue nor the status line of a BackOtter console on the serial line"
    menu = log[new:]
    ended = RESCUE_ENDED.search(menu)
    if ended:
        why = ended[0].decode(errors="replace")
    elif RUN_FIRST.search(menu):
        if own_run:
            return None, "this boot's own backup or restore came before bko-rescue"
        why = "it says a backup or restore came first, and this boot starts none"
    elif b"  Enter: " in menu:
        why = "bko-rescue ended with 0"
    else:
        why = "it has no bko-rescue to run"
    return False, f"bko-rescue never showed its own screen, and the console put its fallback menu up: {why}"


def grub_text(log: bytes) -> bytes:
    """GRUB's part of a serial LOG: up to the kernel's first line (or the console's menu, or a
    login prompt), its terminal escapes taken out."""
    m = KERNEL_START.search(log) or MENU.search(log) or LOGIN.search(log)
    return ESCAPES.sub(b"", log[:m.start()] if m else log)


def grub_serial_check(log: bytes) -> tuple[str, bool, str]:
    """grub-serial: the menu's three top items on the serial line before the kernel's first line."""
    g = grub_text(log)
    missing = [title for _, title in TOP_ITEMS if title.encode() not in g]
    return ("grub-serial", not missing,
            "GRUB's menu on the serial line before the kernel" if not missing
            else "not on the serial line before the kernel: " + ", ".join(missing))


def serial_stream_check(log: bytes) -> tuple[str, bool, str]:
    """serial-stream (docs/design/plymouth.md, "Tests": the serial entries stay plain): GRUB's
    countdown (COUNTDOWN) and then the kernel's first line (KERNEL_START) on the serial line, before
    the console's menu or a login (MENU, LOGIN): the stream the harness's regexes read, as before
    the splash."""
    k = KERNEL_START.search(log)
    m = MENU.search(log) or LOGIN.search(log)
    n = grub_countdown(log)
    ok = n is not None and k is not None and (m is None or k.start() < m.start())
    return ("serial-stream", ok,
            f"GRUB's countdown from {n if n is not None else '(none seen)'} s; the kernel's first line "
            + ("not seen" if k is None else repr(k[0].decode(errors="replace")))
            + ("" if m is None or k is None or k.start() < m.start() else ", after the console"))


def is_test_copy(img: str, platform: str) -> bool:
    """Whether IMG ends its loader.conf as the test copy does (boot-tail.test, stick/img_pair.py)."""
    with open(os.path.join(HERE, platform, "boot-tail.test"), "rb") as f:
        tail = f.read()
    with open(img, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
        return m.find(tail) >= 0


def loader_test() -> str:
    """freebsd/loader-test.lua as lines that can be typed: gzip, base64."""
    with open(os.path.join(HERE, "freebsd", "loader-test.lua"), "rb") as f:
        text = base64.b64encode(gzip.compress(f.read(), mtime=0)).decode()
    return "\n".join(text[i:i + 240] for i in range(0, len(text), 240))


def loader_menu_check(log: bytes, test_copy: bool) -> tuple[str, bool, str]:
    """loader-menu (docs/design/freebsd-boot-screen.md): FreeBSD's loader shows BackOtter's menu on the
    serial line, not its own.  A BIOS boot of a release image writes neither there: the loader's
    own lines tell.  The TEST_COPY's loader always writes there."""
    m = KERNEL_START.search(log) or MENU.search(log) or LOGIN.search(log)
    g = ESCAPES.sub(b"", log[:m.start()] if m else log)
    if b"Welcome to FreeBSD" in g or b"BackOtter's boot screen" in g:
        return "loader-menu", False, "FreeBSD's own menu on the serial line, not BackOtter's"
    if not re.search(rb"Loading /boot/|/boot/kernel/kernel text=", g):
        if test_copy:
            return "loader-menu", False, "the test copy's loader wrote nothing on the serial line"
        return "loader-menu", True, "the loader isn't on the serial line: its menu isn't looked at"
    missing = [t for t in LOADER_ROWS if t.encode() not in g]
    return ("loader-menu", not missing, "not on the serial line: " + ", ".join(missing) if missing
            else "BackOtter's menu on the serial line, in the place of FreeBSD's")


def splash_shutdown(con: "Console", proc: subprocess.Popen, screens: "Screens", platform: str) -> tuple[str, bool, str]:
    """splash-shutdown (docs/design/plymouth.md, "Shutdown and reboot"): the power-off typed, a
    screendump every SHUTDOWN_STEP s; QEMU must be gone within SHUTDOWN_WAIT_S s, and a frame taken
    meanwhile be the splash (plymouth's shutdown splash).  After a run from RAM's checks, which
    drop the page cache, screen-checks.sh's shutdown-hold keeps it up for some 2 s."""
    screens.resume(SHUTDOWN_STEP)
    off = screens.now()
    con.send(POWEROFF.get(platform, "shutdown -p now") + "\n")
    try:
        proc.wait(timeout=SHUTDOWN_WAIT_S)
        gone: float | None = screens.now() - off
    except subprocess.TimeoutExpired:
        gone = None
    screens.stop()
    s = screens.kinds("splash", after=off)
    return ("splash-shutdown", gone is not None and bool(s),
            (f"QEMU gone {gone:.1f} s after the power-off" if gone is not None
             else f"QEMU still up {SHUTDOWN_WAIT_S} s after the power-off")
            + (f"; the shutdown splash at {s[0]['t']:.1f} s, {len(s)} frame(s) ({s[0]['png'] or 'no png'})" if s
               else f"; no frame of the splash after the power-off at {off:.1f} s"))


def grub_countdown(log: bytes) -> int | None:
    """The seconds GRUB's countdown started from, as the serial LOG shows it, or None."""
    m = COUNTDOWN.search(grub_text(log))
    return int(m[1]) if m else None


def countdown_tick(below: int | None = None) -> re.Pattern[bytes]:
    """COUNTDOWN on the raw serial stream (terminal escapes allowed between its words); BELOW:
    only a tick of fewer seconds."""
    gap = rb"(?:\s|" + ESCAPES.pattern + rb")+"
    secs = rb"(\d+)" if below is None else rb"(" + b"|".join(str(i).encode() for i in range(below)) + rb")"
    return re.compile(gap.join((rb"executed", rb"automatically", rb"in")) + gap + secs + rb" ?s")


def serial_noise(con: "Console", log_path: str, host: list[tuple[str, bool, str]], name: str,
                 timeout: float) -> tuple[str | None, int | None]:
    """Once GRUB's countdown shows on the serial line, SERIAL_NOISE on it; then the countdown must
    go on: a tick of fewer seconds than the last one read before the noise, or the kernel's start
    (GRUB prints no 0 s tick), within NOISE_WAIT_S s.  Only output read after the noise counts:
    whatever the console held then was printed before GRUB could read it.  Returns what the
    check NAME says so far (None: no countdown came, and HOST has NAME's FAIL) and, when the
    console's menu, a login or a failure came instead of a countdown, its index in (MENU, LOGIN,
    FAILURE), which this wait took.  The countdown stopped: HOST gets NAME's FAIL, and
    TimeoutError."""
    got = con.expect(countdown_tick(), MENU, LOGIN, FAILURE, timeout=timeout, nudge="")
    if got:
        host.append((name, False, "no countdown on the serial line before the system: no noise sent"))
        return None, got - 1
    # The last tick read so far: two may have come in one read, the later one still in con.buf.
    n = int(list(countdown_tick().finditer(log_contents(log_path)))[-1][1])
    con.buf = b""
    con.send(SERIAL_NOISE)
    try:
        how = con.expect(countdown_tick(n), KERNEL_START, timeout=NOISE_WAIT_S, nudge="")
    except TimeoutError:
        host.append((name, False, f"sent {SERIAL_NOISE!r} to the serial line at {n} s of GRUB's countdown, "
                                  f"which stopped: no tick and no kernel in {NOISE_WAIT_S} s "
                                  "(keys read from the serial line)"))
        raise TimeoutError(f"GRUB's countdown stopped at {n} s after the serial noise") from None
    return (f"sent {SERIAL_NOISE!r} to the serial line at {n} s of GRUB's countdown, which went on"
            + (" (the kernel started)" if how else "")), None


def grub_env_block(values: dict[str, str]) -> bytes:
    """GRUB's 1024-byte environment block (grub-editenv's format) holding VALUES."""
    body = ("# GRUB Environment Block\n" + "".join(f"{k}={v}\n" for k, v in values.items())).encode()
    if len(body) > 1024:
        raise ValueError("more than GRUB's 1024-byte environment block holds")
    return body + b"#" * (1024 - len(body))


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


CHUNK = 64 << 10


def config_copy(img: str, tmp: str) -> tuple[str, int, int]:
    """A sparse copy of IMG's config partition (partition 3) in TMP, for mtools: its file,
    the partition's offset and size."""
    off, size = partition_extent(img, 3)
    part = os.path.join(tmp, "config.raw")
    with open(img, "rb") as src, open(part, "wb") as dst:
        src.seek(off)
        for _ in range(0, size, CHUNK):
            b = src.read(CHUNK)
            if b.count(0) == len(b):
                dst.seek(len(b), 1)
            else:
                dst.write(b)
        dst.truncate(size)
    return part, off, size


def config_diff(img: str, part: str, off: int, size: int) -> list[tuple[int, bytes]]:
    """The patches (OFFSET in IMG, BYTES) that make IMG's config partition PART, compared 64
    KiB at a time."""
    patches = []
    with open(img, "rb") as a, open(part, "rb") as b:
        a.seek(off)
        for i in range(0, size, CHUNK):
            x, y = a.read(CHUNK), b.read(CHUNK)
            if x != y:
                patches.append((off + i, y))
    return patches


def config_patches(img: str, tmp: str, files: dict[str, bytes]) -> list[tuple[int, bytes]]:
    """The patches that put FILES ({path on the config partition: bytes}, their folders there
    already) on IMG's config partition, as mcopy writes them into a copy in TMP."""
    part, off, size = config_copy(img, tmp)
    try:
        for name, data in files.items():
            f = os.path.join(tmp, "config-file")
            with open(f, "wb") as w:
                w.write(data)
            subprocess.run(["mcopy", "-o", "-i", part, f, "::/" + name.lstrip("/")], check=True,
                           capture_output=True, env=dict(os.environ, MTOOLS_SKIP_CHECK="1"))
            os.remove(f)
        return config_diff(img, part, off, size)
    finally:
        os.remove(part)


def source_disk(tmp: str) -> str:
    """--backup-ram's internal disk: a 256 MiB raw file in TMP, a GPT whose partition 1 is an
    ext4 (made with mkfs.ext4 -d) holding /etc/fstab (it, by UUID), /etc/os-release,
    /etc/hostname, /var/lib/backotter/install-id (SRC_ID) and a few files: what
    bko-stick-backup takes for an installed system (bko-stick-lib's find_roots)."""
    root = os.path.join(tmp, "src-root")
    files = {
        "etc/fstab": f"UUID={SRC_FS_UUID} / ext4 defaults 0 1\n",
        # A release bko-holt dump supports (osrel.rs; it refuses any other ID), named as the test's.
        "etc/os-release": 'NAME="Debian GNU/Linux"\nID=debian\nVERSION_ID="13"\n'
                          'PRETTY_NAME="Debian GNU/Linux 13 (BackOtter boot-menu test)"\n',
        "etc/hostname": SRC_HOST + "\n",
        "var/lib/backotter/install-id": SRC_ID + "\n",
        "home/user/notes.txt": "BackOtter boot-menu: backed up from RAM\n",
    }
    for rel, text in files.items():
        os.makedirs(os.path.dirname(os.path.join(root, rel)), exist_ok=True)
        with open(os.path.join(root, rel), "w", encoding="utf-8") as f:
            f.write(text)
    # The mount points bko-stick-lib's chroot_dump binds the stick's own onto (an installed
    # system always has them; mount --rbind fails without them).
    for d in ("dev", "proc", "sys", "run", "tmp"):
        os.makedirs(os.path.join(root, d), exist_ok=True)
    fs, disk = os.path.join(tmp, "src-root.ext4"), os.path.join(tmp, "src.raw")
    with open(fs, "wb") as f:
        f.truncate(250 << 20)
    subprocess.run([shutil.which("mkfs.ext4") or "/sbin/mkfs.ext4", "-q", "-F", "-L", "bkosrc", "-U", SRC_FS_UUID,
                    "-E", "root_owner=0:0", "-d", root, fs], check=True, capture_output=True)
    with open(disk, "wb") as f:
        f.truncate(256 << 20)
    sgdisk = shutil.which("sgdisk") or "/sbin/sgdisk"
    subprocess.run([sgdisk, "-n", "1:2048:+250M", "-t", "1:8300", "-c", "1:root", disk], check=True,
                   capture_output=True)
    with open(fs, "rb") as src, open(disk, "r+b") as dst:
        dst.seek(1 << 20)
        while True:
            b = src.read(CHUNK)
            if not b:
                break
            if b.count(0) == len(b):
                dst.seek(len(b), 1)
            else:
                dst.write(b)
    os.remove(fs)
    shutil.rmtree(root)
    return disk


def repo_setup(img: str, tmp: str) -> tuple[list[tuple[int, bytes]], str, str]:
    """--repo-disk's: the patches that put REPO_ID's system.json and its .sha256 in IMG's
    config partition (partition 3: a sparse copy in TMP changed with mtools, compared 64 KiB
    at a time), the repository disk (a raw file in TMP) and its blob's SHA-256."""
    import hashlib
    part, off, size = config_copy(img, tmp)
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
    patches = config_diff(img, part, off, size)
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


# QEMU's QMP socket takes one client at a time: --screen's screendumps (a thread) and the
# boot's own commands take turns.
QMP_LOCK = threading.Lock()


def qmp(sock: str, command: str, arguments: dict | None = None, timeout: float = 30) -> dict:
    """One QMP command on QEMU's socket SOCK, a connection of its own; its return."""
    with QMP_LOCK:
        return _qmp(sock, command, arguments, timeout)


def _qmp(sock: str, command: str, arguments: dict | None, timeout: float) -> dict:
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


def read_ppm(path: str) -> tuple[int, int, bytes]:
    """A binary PPM (P6, 8 bits), as QEMU's screendump writes one: width, height, RGB bytes."""
    with open(path, "rb") as f:
        data = f.read()
    m = re.match(rb"P6\s+(?:#[^\n]*\n\s*)*(\d+)\s+(\d+)\s+(\d+)\s", data)
    if not m or m[3] != b"255":
        raise ValueError(f"{path}: not an 8-bit P6 PPM")
    w, h = int(m[1]), int(m[2])
    px = data[m.end():m.end() + w * h * 3]
    if len(px) != w * h * 3:
        raise ValueError(f"{path}: {len(px)} bytes of pixels, not {w}x{h}x3")
    return w, h, px


def write_png(path: str, w: int, h: int, px: bytes) -> None:
    """RGB bytes PX (W x H) as a PNG (8-bit RGB, no filter), with zlib alone."""
    def chunk(kind: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)
    rows = b"".join(b"\0" + px[y * w * 3:(y + 1) * w * 3] for y in range(h))
    with open(path + ".part", "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b""))
    os.replace(path + ".part", path)


def grub_design(w: int, h: int, px: bytes) -> str:
    """The name of the design in GRUB_DESIGNS that a screendump shows, "" when it shows none."""
    def shows(points: list[tuple[int, int, str]], place) -> bool:
        seen, near = 0, []                          # near: (what the point's colour adds up to, what it should)
        for x, y, colour in points:
            sx, sy = place(x, y)
            if 0 <= sx < w and 0 <= sy < h:
                at, want = (sy * w + sx) * 3, bytes.fromhex(colour)
                seen += 1
                if all(abs(a - b) <= DESIGN_NEAR for a, b in zip(px[at:at + 3], want)):
                    near.append((sum(px[at:at + 3]), sum(want)))
        if seen < DESIGN_POINTS or len(near) < DESIGN_SHARE * seen:
            return False
        near.sort(key=lambda n: n[1])
        half = len(near) // 2
        step, wanted = (sum(n[i] for n in near[-half:]) - sum(n[i] for n in near[:half]) for i in (0, 1))
        return step >= DESIGN_STEP * wanted

    for d in GRUB_DESIGNS:
        pw, ph = d["size"]
        scale = max(w / pw, h / ph)
        if (shows(d["menu"], lambda x, y: (int((x - pw / 2) * scale + w / 2), int((y - ph / 2) * scale + h / 2)))
                or any(shows(d.get(k, []), lambda x, y: (x * w // 1000, y * h // 1000)) for k in ("upright", "text"))):
            return d["name"]
    return ""


def frame_kind(w: int, h: int, px: bytes) -> dict:
    """What a screendump shows (THEME_RGB and LOGO_RGB's comment): {"kind", "bg" (the share of
    THEME_RGB), "black", "logo_top" (the share of LOGO_RGB in the top band), "lit" (the share
    neither THEME_RGB nor black), "lit_end" (the lowest lit point's row as a share of the height,
    0.0 when none is lit)}, from a grid of about 200 points on the short side; and "design", the
    name of GRUB's design it shows (grub_design), "" when it shows none."""
    step = max(1, min(w, h) // 200)
    top_end = int(h * TOP_BAND)
    n = bg = black = top = logo = 0
    lit_y = -1
    tr, tg, tb = THEME_RGB
    lr, lg, lb = LOGO_RGB
    for y in range(0, h, step):
        row = px[y * w * 3:(y + 1) * w * 3]
        in_top = y < top_end
        for x in range(0, w * 3, step * 3):
            r, g, b = row[x], row[x + 1], row[x + 2]
            n += 1
            if abs(r - tr) <= 4 and abs(g - tg) <= 4 and abs(b - tb) <= 4:
                bg += 1
            elif r <= 16 and g <= 16 and b <= 16:
                black += 1
            else:
                lit_y = y
            if in_top:
                top += 1
                if abs(r - lr) <= 24 and abs(g - lg) <= 24 and abs(b - lb) <= 24:
                    logo += 1
    share = lambda k, of: k / of if of else 0.0
    out = {"bg": share(bg, n), "black": share(black, n), "logo_top": share(logo, top),
           "lit": share(n - bg - black, n), "lit_end": share(lit_y + 1, h) if lit_y >= 0 else 0.0}
    out["design"] = "" if out["bg"] >= SCREEN_BG_SHARE else grub_design(w, h, px)
    if out["design"]:
        out["kind"] = "grub"
    elif out["bg"] >= SCREEN_BG_SHARE:
        out["kind"] = "grub" if out["logo_top"] >= LOGO_TOP_SHARE else "splash"
    elif out["black"] >= 0.9:
        out["kind"] = "black"
    elif out["black"] >= 0.4:
        out["kind"] = "text"
    else:
        out["kind"] = "other"
    return out


def viewer_text(f: dict) -> bool:
    """Frame F (frame_kind's) shows text: under half THEME_RGB, and VIEWER_TEXT_SHARE of it neither
    black nor THEME_RGB (the console viewer with the boot messages, not one that is empty)."""
    return f["bg"] < 0.5 and 1.0 - f["bg"] - f.get("black", 1.0) >= VIEWER_TEXT_SHARE


class Screens:
    """--screen's screendumps (docs/design/plymouth.md, "Tests"): QMP screendump into a PPM in
    TMP every SCREEN_STEP s from a thread, each classified (frame_kind) and listed in OUT/frames.txt
    (seconds since QEMU started at START); a frame whose kind differs from the one before, and every
    frame taken by name (shoot's TAG), is kept as OUT/NNN-SECONDSs-KIND[-TAG].png for the user to
    look at.  ESC: once the splash has been up ESC_AFTER_S s, QMP send-key esc, a frame named "esc"
    ESC_SETTLE_S s later, then esc again and a frame "esc-back"; tried again until a frame "esc"
    shows the boot messages (ESC_TRY_S's comment), and the last pair kept (self.esc_frames, with
    self.esc_tries)."""

    def __init__(self, sock: str, tmp: str, out: str, start: float, esc: bool = False) -> None:
        self.sock, self.ppm, self.out, self.start = sock, os.path.join(tmp, "screen.ppm"), out, start
        self.want_esc = esc
        self.esc_frames: dict[str, dict] = {}
        self.esc_error = ""
        self.esc_tries = 0
        self.esc_idle = threading.Event()
        self.esc_idle.set()
        self.frames: list[dict] = []
        self.errors = 0        # failed screendumps once QMP has answered one (not_up: those before)
        self.not_up = 0
        self.qmp_up = False
        self.step = SCREEN_STEP
        self.shot_lock = threading.Lock()
        self.paused = threading.Event()
        self.stopped = threading.Event()
        os.makedirs(out, exist_ok=True)
        for f in os.listdir(out):
            if f.endswith(".png") or f == "frames.txt":
                os.remove(os.path.join(out, f))
        self.thread = threading.Thread(target=self._loop, name="screens", daemon=True)
        self.thread.start()

    def now(self) -> float:
        return time.monotonic() - self.start

    def _loop(self) -> None:
        while not self.stopped.is_set():
            if not self.paused.is_set():
                f = self.shoot()
                if f and self.want_esc and not self.esc_tries and f["kind"] == "splash":
                    first = self.splash_since()
                    if first is not None and f["t"] - first >= ESC_AFTER_S:
                        self._esc()
            self.stopped.wait(self.step)

    def _esc(self) -> None:
        """Esc and Esc again, each with a frame after it, until the first's frame shows the boot
        messages (viewer_text), or the splash doesn't come back, or ESC_TRY_S is up; the last pair
        in self.esc_frames once done."""
        key = {"keys": [{"type": "qcode", "data": "esc"}]}
        self.esc_idle.clear()
        pair: dict[str, dict] = {}
        try:
            first = self.now()
            while not self.stopped.is_set():
                self.esc_tries += 1
                pair = {}
                for name in ("esc", "esc-back"):
                    t = self.now()
                    qmp(self.sock, "send-key", key)
                    if self.stopped.wait(ESC_SETTLE_S):
                        raise RuntimeError("stopped meanwhile")
                    f = self.shoot(name)
                    if f is None:
                        raise RuntimeError("no screendump after it")
                    pair[name] = dict(f, sent=t)
                if (viewer_text(pair["esc"]) or pair["esc-back"]["kind"] != "splash"
                        or self.now() - first + ESC_RETRY_S >= ESC_TRY_S):
                    break
                if self.stopped.wait(ESC_RETRY_S):
                    break
        except (OSError, RuntimeError, ValueError, EOFError) as e:
            self.esc_error = f"send-key esc (try {self.esc_tries}): {e}"
        finally:
            self.esc_frames = pair
            self.esc_idle.set()

    def shoot(self, tag: str | None = None) -> dict | None:
        """One screendump, classified and listed (a PNG kept as the class says); None when QEMU
        gave none (not up yet, or gone)."""
        with self.shot_lock:
            t = self.now()
            try:
                qmp(self.sock, "screendump", {"filename": self.ppm}, timeout=10)
                self.qmp_up = True
                w, h, px = read_ppm(self.ppm)
            except (OSError, RuntimeError, ValueError, EOFError):
                # the first shot is taken as QEMU starts, before its QMP socket is up: not an error
                if self.qmp_up:
                    self.errors += 1
                else:
                    self.not_up += 1
                return None
            f = dict(frame_kind(w, h, px), t=t, size=f"{w}x{h}", tag=tag or "", png="")
            if tag or not self.frames or self.frames[-1]["kind"] != f["kind"]:
                f["png"] = f"{len(self.frames):03d}-{t:06.2f}s-{f['kind']}{'-' + tag if tag else ''}.png"
                try:
                    write_png(os.path.join(self.out, f["png"]), w, h, px)
                except OSError:
                    f["png"] = ""
            self.frames.append(f)
            with open(os.path.join(self.out, "frames.txt"), "a", encoding="utf-8") as lst:
                lst.write(f"{t:8.2f} {f['size']:>9} {f['kind']:6} bg={f['bg']:.3f} black={f['black']:.3f} "
                          f"logo_top={f['logo_top']:.3f} lit={f['lit']:.4f} lit_end={f['lit_end']:.3f} "
                          f"{f['tag'] or '-'} {f['png'] or '-'}\n")
            return f

    def pause(self) -> None:
        """No more screendumps from the thread; an Esc's try under way is given ESC_WAIT_S to end."""
        self.paused.set()
        self.esc_idle.wait(ESC_WAIT_S)

    def resume(self, step: float) -> None:
        self.step = step
        self.paused.clear()

    def stop(self) -> None:
        self.stopped.set()
        self.thread.join(timeout=30)

    def kinds(self, kind: str, after: float = -1.0, before: float = float("inf")) -> list[dict]:
        """The frames of KIND taken after AFTER and before BEFORE (seconds since QEMU started)."""
        return [f for f in self.frames if f["kind"] == kind and after < f["t"] < before]

    def last_grub(self, before: float = float("inf")) -> float:
        """When the last frame of GRUB's theme before BEFORE was taken, -1.0 when none was: a
        "splash" frame counts only after it (a frame of GRUB's whose logo the top band misses
        classes "splash" too)."""
        g = self.kinds("grub", before=before)
        return g[-1]["t"] if g else -1.0

    def splash_since(self) -> float | None:
        """When the splash came up after GRUB's last frame so far (its first "splash" frame
        since), None when it hasn't."""
        s = self.kinds("splash", after=self.last_grub())
        return s[0]["t"] if s else None


def screen_checks(screens: Screens, screen: str, menu_t: float, grub_t: float | None,
                  esc: bool, end: str = "the console's menu on the serial line") -> list[tuple[str, bool, str]]:
    """The host's checks of a --screen boot, from its screendumps, up to the console's menu on the
    serial line (MENU_T s after QEMU started, what END names; GRUB_T: GRUB's countdown on it, or
    None).  "splash":
    grub-theme (a frame of GRUB's theme), splash-shown (a frame of the splash after GRUB's last
    and before the console), with ESC splash-esc (the frame after Esc shows the boot messages,
    viewer_text, the one after the second Esc the splash again).  "safe": safe-no-splash (no frame
    of the splash after GRUB's last and before the console)."""
    g = screens.kinds("grub", before=menu_t)
    s = screens.kinds("splash", after=screens.last_grub(menu_t), before=menu_t)
    at = f"; {end} at {menu_t:.1f} s ({len(screens.frames)} screendumps)"
    if screen == "safe":
        return [("safe-no-splash", not s, ("no frame of the splash" if not s else
                                           f"the splash at {s[0]['t']:.1f} s ({s[0]['png'] or 'no png'})") + at)]
    named = [f for f in g if f["tag"] == "grub"]
    out = [("grub-theme", bool(g),
            (f"GRUB's theme at {g[0]['t']:.1f} s ({(named or g)[0]['png'] or 'no png'}, "
             + (f"design {(named or g)[0]['design']})" if (named or g)[0].get("design")
                else f"its background {(named or g)[0]['bg']:.0%})") if g else "no frame of GRUB's theme")
            + (f"; GRUB's countdown on the serial line at {grub_t:.1f} s" if grub_t is not None
               else "; no countdown on the serial line")),
           ("splash-shown", bool(s),
            (f"the splash from {s[0]['t']:.1f} to {s[-1]['t']:.1f} s ({s[0]['png'] or 'no png'})" if s
             else "no frame of the splash") + at)]
    if esc:
        e, b = screens.esc_frames.get("esc"), screens.esc_frames.get("esc-back")
        if e is None:
            out.append(("splash-esc", False, screens.esc_error or "no Esc sent: the splash wasn't up long enough"))
        else:
            text = viewer_text(e)
            lit = 1.0 - e["bg"] - e.get("black", 1.0)
            out.append(("splash-esc", text and b is not None and b["kind"] == "splash",
                        f"Esc at {e['sent']:.1f} s (try {screens.esc_tries}): then {e['kind']}, background "
                        f"{e['bg']:.0%}, {lit:.1%} text ({'the boot messages' if text else 'no boot messages'}"
                        f", {e['png']})"
                        + (f"; a second Esc: {b['kind']}, background {b['bg']:.0%} ({b['png']})" if b
                           else "; no frame after a second Esc")
                        + (f"; {screens.esc_error}" if screens.esc_error else "")))
    return out


def emergency_screen(f: dict) -> bool:
    """Frame F (frame_kind's) shows systemd's emergency prompt (EMERGENCY_WORD's comment): text at
    the top of a black screen, not the theme's background."""
    return (f["bg"] < EMERGENCY_BG_SHARE and f.get("lit", 0.0) >= EMERGENCY_MIN_LIT
            and f.get("lit_end", 1.0) <= EMERGENCY_TOP)


def emergency_run(frames: list[dict]) -> list[dict]:
    """The frames at the end of FRAMES that show the emergency prompt (emergency_screen), all after
    the last frame of the splash, in order; none when no frame is the splash (OVMF's lines at the
    top of a black screen, before GRUB, are no emergency prompt)."""
    last = max((i for i, f in enumerate(frames) if f["kind"] == "splash"), default=None)
    if last is None:
        return []
    run: list[dict] = []
    for f in reversed(frames[last + 1:]):
        if not emergency_screen(f):
            break
        run.append(f)
    return run[::-1]


def emergency_wait(con: "Console", screens: "Screens") -> float | None:
    """--emergency's boot up to its verdict: GRUB's countdown on the serial line (a frame "grub"
    then, as on the other screen boots), then screendumps until EMERGENCY_STABLE frames in a row
    show the emergency prompt (emergency_run) or EMERGENCY_BY_S s have passed since QEMU's start,
    the serial line read meanwhile (no login comes on it: emergency.target leaves the transport's
    getty out); then a frame "emergency".  GRUB's countdown's time, None when it never showed."""
    grub_t = None
    try:
        con.expect(countdown_tick(), timeout=max(1.0, EMERGENCY_BY_S - screens.now()), nudge="")
        grub_t = screens.now()
        screens.shoot("grub")
    except TimeoutError:
        pass
    while screens.now() < EMERGENCY_BY_S and len(emergency_run(screens.frames)) < EMERGENCY_STABLE:
        try:
            con.expect(NEVER, timeout=max(0.05, min(SCREEN_STEP, EMERGENCY_BY_S - screens.now())), nudge="")
        except TimeoutError:
            pass
    screens.pause()
    screens.shoot("emergency")
    return grub_t


def emergency_checks(screens: "Screens", grub_t: float | None) -> list[tuple[str, bool, str]]:
    """--emergency's host checks, from its screendumps alone (plymouth.md's uefi-splash-emergency):
    grub-theme and splash-shown as screen_checks has them, up to the frame "emergency", and
    emergency-screen: the last EMERGENCY_STABLE frames or more show the emergency prompt
    (emergency_run), the first of them by EMERGENCY_BY_S s, and the splash before them, gone."""
    end_t = screens.frames[-1]["t"] if screens.frames else screens.now()
    out = screen_checks(screens, "splash", end_t + 0.001, grub_t, False, end="the end of the emergency pass")
    run = emergency_run(screens.frames)
    s = screens.kinds("splash", after=screens.last_grub())
    gone = f"the splash's last frame at {s[-1]['t']:.1f} s" if s else "no frame of the splash"
    ok = len(run) >= EMERGENCY_STABLE and run[0]["t"] <= EMERGENCY_BY_S and bool(s)
    if run:
        detail = (f"the emergency prompt from {run[0]['t']:.1f} s ({run[0]['png'] or 'no png'}) to "
                  f"{run[-1]['t']:.1f} s ({run[-1]['png'] or 'no png'}), {len(run)} frames, "
                  f"{run[-1]['lit']:.2%} lit, down to {run[-1]['lit_end']:.0%} of the screen; {gone}")
    elif screens.frames:
        f = screens.frames[-1]
        detail = (f"no emergency prompt by {f['t']:.1f} s: the last frame {f['kind']}, background {f['bg']:.0%}, "
                  f"{f.get('lit', 0.0):.2%} lit down to {f.get('lit_end', 0.0):.0%} of the screen "
                  f"({f['png'] or 'no png'}); {gone}")
    else:
        detail = "no screendump"
    if run and len(run) < EMERGENCY_STABLE:
        detail += f"; {EMERGENCY_STABLE} frames in a row wanted"
    elif run and run[0]["t"] > EMERGENCY_BY_S:
        detail += f"; wanted by {EMERGENCY_BY_S:g} s"
    out.append(("emergency-screen", ok, detail))
    return out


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


def quiet_com1(vars_copy: str, tmp: str) -> None:
    """QUIET_COM1_VARS into VARS_COPY, a copy of OVMF's variables (virt-fw-vars --set-json)."""
    if not shutil.which("virt-fw-vars"):
        raise RuntimeError("no virt-fw-vars (python3-virt-firmware) to keep OVMF off COM1")
    spec = os.path.join(tmp, "quiet-com1.json")
    with open(spec, "w", encoding="utf-8") as f:
        json.dump({"version": 2, "variables": [{"name": n, "guid": GLOBAL_VARIABLE, "attr": NV_BS, "data": d}
                                               for n, d in QUIET_COM1_VARS]}, f)
    subprocess.run(["virt-fw-vars", "--inplace", vars_copy, "--set-json", spec], check=True, capture_output=True)


def qemu_command(img: str, platform: str, mode: str, media: str, tmp: str,
                 arch: str = "amd64", other: str | None = None, patches: list[tuple[int, bytes]] = (),
                 quiet: bool = False) -> list[str]:
    """QUIET (amd64 UEFI only): OVMF keeps off COM1 (quiet_com1), as --boot-env's noise boot wants."""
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
    if quiet:
        quiet_com1(vars_copy, tmp)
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


# The guest's checks of --boot-env's two boots and of --restore-otherdisk's restored disks.
ENV_APPLIED = r"""check boot-env-entry 'grep -o "console=[^ ]*" /proc/cmdline | tr "\n" " "; grep -q "console=tty[SA]" /proc/cmdline'""" + "\n"
ENV_IGNORED = (r"""check boot-env-ignored 'grep -o "toram\|bko\.[a-z.-]*\|console=[^ ]*" /proc/cmdline | tr "\n" " "; """
               r"""! grep -qw toram /proc/cmdline && ! grep -q "bko\.restore" /proc/cmdline'""" + "\n")
RESTORED_TARGET = (r"""check restored-target 'lsblk -nro NAME,SERIAL,FSTYPE | tr "\n" ";"; """
                   r"""d=$(lsblk -dnpro NAME,SERIAL | awk "\$2 ~ /^BKOSRC/ {print \$1}"); test -n "$d" && """
                   r"""test "$(lsblk -nro FSTYPE $d | grep -c .)" -gt 0'""" + "\n")
LOOK_AGAIN = re.compile(rb"look again   m: menu ")


def side_log(log_path: str, tag: str) -> str:
    """LOG_PATH with ".TAG" before its suffix: another boot's serial log."""
    root, ext = os.path.splitext(log_path)
    return f"{root}.{tag}{ext}"


def nvme_args(path: str, fmt: str, serial: str, n: int) -> list[str]:
    """QEMU's arguments for PATH (FMT) as an NVMe disk with SERIAL, drive bkod<N>."""
    return ["-drive", f"if=none,id=bkod{n},format={fmt},file={path}", "-device", f"nvme,drive=bkod{n},serial={serial}"]


def run(img: str, platform: str, mode: str, media: str, log_path: str, timeout: float,
        user: str, manifest: str | None = None, arch: str = "amd64",
        other: str | None = None, no_esp_menu: bool = False, tmp_gib: float | None = None,
        zoo: str | None = None, ram: str | None = None, swap: bool = False, repo: bool = False,
        job: str | None = None, guest: str | None = None, auto_mib: int | None = None,
        screen: str | None = None, esc: bool = False, test_args: str | None = None,
        emergency: bool = False) -> bool:
    """boot(), with --zoo's disks (stick/zoo_guard.py) attached, each behind its own overlay
    in a TMPDIR folder of their own; once QEMU has exited, their verdict.  JOB: "backup"
    (--backup-ram), "restore" (--restore-otherdisk, GUEST its folder) or "boot-env"
    (--boot-env): run_job's boots instead.  AUTO_MIB: --default-restore's guest, booting
    bko-restore-ram.  SCREEN, ESC, TEST_ARGS, EMERGENCY: --screen's boot (boot()'s)."""
    def boots(extra: list[str]) -> bool:
        if job:
            return run_job(img, platform, mode, media, log_path, timeout, user, manifest, arch, extra, job, guest)
        return boot(img, platform, mode, media, log_path, timeout, user, manifest, arch, other, no_esp_menu, tmp_gib,
                    extra, ram=ram, swap=swap, repo=repo, auto_mib=auto_mib,
                    default="bko-restore-ram" if auto_mib else None, screen=screen, esc=esc, test_args=test_args,
                    emergency=emergency)
    if not zoo:
        return boots([])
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
        ok = boots(extra)
        # QEMU has exited (boot() kills it if it hasn't): the overlays hold all it was given.
        zoo_ok, lines = zoo_guard.verdict(ovl)
        for line in lines:
            print(line)
        return ok and zoo_ok


def run_job(img: str, platform: str, mode: str, media: str, log_path: str, timeout: float, user: str,
            manifest: str | None, arch: str, extra: list[str], job: str, guest: str | None) -> bool:
    """The boots of boot-menu.md's new modes (the module's doc: --backup-ram, --restore-otherdisk,
    --boot-env), their disks and files in a TMPDIR folder of their own."""
    with tempfile.TemporaryDirectory() as jtmp:
        try:
            if job == "backup":
                src = source_disk(jtmp)
                return boot(img, platform, mode, media, log_path, timeout, user, manifest, arch,
                            extra=list(extra) + nvme_args(src, "raw", SRC_SERIAL, 0), ram="toram", job="backup")
            if job == "boot-env":
                own = menu_timeout(menu_cfg(img, jtmp).decode(errors="replace"))
                env = "backotter/boot.env"
                # The old path of TEST_DEFAULT: the alias must boot the same entry.
                alias = next(a for a, p in BOOT_ENV_ALIASES.items() if p == TEST_DEFAULT)
                # Noise on the serial line during the countdown (SERIAL_NOISE; under UEFI, OVMF
                # kept off COM1): the default must boot all the same.
                ok = boot(img, platform, mode, media, log_path, timeout, user, manifest, arch, extra=extra,
                          default="other>bko-rescue", job="env-applied", countdown=("boot-env-countdown", 5),
                          files={env: grub_env_block({"bko_default": alias, "bko_timeout": "5"})},
                          noise="boot-env-serial-noise" if mode in NOISE_MODES and arch == "amd64" else None)
                print(f"{mode}: boot.env naming bko-restore-ram, a second boot "
                      f"(serial log {side_log(log_path, 'ignored')})")
                ignored = boot(img, platform, mode, media, side_log(log_path, "ignored"), timeout, user, None, arch,
                               extra=extra, job="env-ignored",
                               countdown=("boot-env-ignored-countdown", int(own) if own and own.isdigit() else -1),
                               files={env: grub_env_block({"bko_default": "bko-restore-ram", "bko_timeout": "1"})})
                return ok and ignored
            # restore: GUEST's disks backed up to a stick by a first boot, then restored from that
            # stick, plugged in as another disk, by a second.
            disks = sorted(os.path.join(guest, f) for f in os.listdir(guest) if f.endswith(".qcow2"))
            if not disks:
                print(f"{mode}: no *.qcow2 in {guest}")
                return False
            srcs, blanks = [], []
            for n, d in enumerate(disks):
                o, b = os.path.join(jtmp, f"src{n}.qcow2"), os.path.join(jtmp, f"target{n}.qcow2")
                subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", os.path.abspath(d), o],
                               check=True, capture_output=True)
                size = json.loads(subprocess.run(["qemu-img", "info", "--output=json", o], check=True,
                                                 capture_output=True, text=True).stdout)["virtual-size"]
                subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", b, str(size)], check=True, capture_output=True)
                srcs += nvme_args(o, "qcow2", f"{SRC_SERIAL}{n}", n)
                blanks += nvme_args(b, "qcow2", f"{SRC_SERIAL}{n}", n)
        except (RuntimeError, OSError, ValueError, KeyError, subprocess.CalledProcessError) as e:
            print(f"{mode}: can't set the guest up: {e} (see {log_path})")
            return False
        saved = os.path.join(jtmp, "backup-stick.qcow2")
        print(f"{mode}: {guest}'s disks backed up to a first stick (serial log {side_log(log_path, 'setup')})")
        ok = boot(img, platform, mode, media, side_log(log_path, "setup"), timeout, user, None, arch,
                  extra=list(extra) + srcs, job="setup", keep_stick=saved)
        if not ok or not os.path.exists(saved):
            print(f"{mode}: the first boot's backup failed: no restore (see {side_log(log_path, 'setup')})")
            return False
        for n in range(len(disks)):
            os.remove(os.path.join(jtmp, f"src{n}.qcow2"))
        return boot(img, platform, mode, media, log_path, timeout, user, manifest, arch,
                    extra=list(extra) + blanks, ram="toram", job="restore", other_disk=saved)


def restore_any_disk(con: Console, sock: str, disk: str) -> tuple[list[tuple[str, bool, str]], bool]:
    """--restore-otherdisk's restore, the stick pulled, from the console's menu: item 6 says no
    backup is found; DISK (the first boot's stick, a qcow2) plugged in (QMP, USB, serial
    BKDISK_SERIAL) and Enter: the chooser finds it, then the password and ERASE.  The checks
    restore-none-yet, restore-found, restore-pass and restore-compare, and whether it ended at
    the shell (after a PASS or a FAIL screen: the menu, then item 1)."""
    checks: list[tuple[str, bool, str]] = []
    start = con.log.tell()

    def seen(n: int = 300) -> str:
        con.log.flush()
        with open(con.log.name, "rb") as f:
            f.seek(start)
            text = ESCAPES.sub(b"", f.read()).decode(errors="replace")
        return " / ".join(ln.strip() for ln in text.splitlines() if ln.strip())[-n:]
    con.send("exit\n")    # the shell ends: the console's menu again
    con.expect(MENU, timeout=60, nudge="")
    con.send("6\n")       # "Restore this PC" (boot-menu.md, OQ3)
    i = con.expect(NO_BACKUPS, CHOOSER, RESTORE_PASSWORD, RESTORE_FAIL_SCREEN, timeout=600, nudge="")
    checks.append(("restore-none-yet", i == 0, "item 6, the stick out and no disk: \"No backups found on this "
                   "stick or any other disk.\"" if i == 0 else f"not \"No backups found\": {seen()}"))
    if i != 0:
        return checks, False
    con.expect(LOOK_AGAIN, timeout=60, nudge="")
    try:
        qmp(sock, "blockdev-add", {"driver": "qcow2", "node-name": "bkdisk",
                                   "file": {"driver": "file", "filename": disk}})
        qmp(sock, "device_add", {"driver": "usb-storage", "id": "bkdev", "bus": "usb.0", "drive": "bkdisk",
                                 "serial": BKDISK_SERIAL})
    except (OSError, RuntimeError, ValueError) as e:
        raise EOFError(f"can't plug the disk with the backup in: {e}") from e
    print(f"the disk with the backup plugged in (QMP device_add bkdev, serial {BKDISK_SERIAL})")
    for _ in range(8):
        time.sleep(5)     # usb-storage's scan, udev
        con.send("\n")    # "Enter: look again"
        i = con.expect(NO_BACKUPS, CHOOSER, RESTORE_PASSWORD, RESTORE_FAIL_SCREEN, timeout=600, nudge="")
        if i != 0:
            break
        con.expect(LOOK_AGAIN, timeout=60, nudge="")
    if i == 1:
        con.send("1\n")   # the one found: the stick is out
        # 2 the password, 3 the fail screen: their places in the expect above.
        i = 2 + con.expect(RESTORE_PASSWORD, RESTORE_FAIL_SCREEN, timeout=600, nudge="")
    checks.append(("restore-found", i == 2, "the chooser found the backup on the disk plugged in" if i == 2
                   else f"no password prompt: {seen()}"))
    if i != 2:
        if i == 0:
            # Still "No backups found": what the system sees of the disk, into the serial
            # log (BKO-DIAG lines), from the shell (m: the menu, 1: the shell).
            try:
                con.send("m\n")    # the loop above saw "look again" already
                con.expect(MENU, timeout=60, nudge="")
                con.send("1\n")
                con.expect(PROMPT, timeout=30, nudge="\r")
                con.send("for d in $(lsblk -lnpo NAME); do echo \"BKO-DIAG $d $(lsblk -dno TYPE,TRAN,RO,SIZE $d)"
                         " blkid-p=$(blkid -p -o export $d 2>&1 | tr '\\n' ' ') rc=$?\"; done; "
                         "mkdir -p /mnt/bko-diag; for p in $(blkid -t TYPE=btrfs -o device); do "
                         "mount -o ro $p /mnt/bko-diag && { echo \"BKO-DIAG $p: $(ls -A /mnt/bko-diag | tr '\\n' ' ')\"; "
                         "ls -d /mnt/bko-diag/backotter/machines/*/* | sed 's/^/BKO-DIAG /'; umount /mnt/bko-diag; }; done; "
                         "echo m | bash -x /usr/local/bin/bko-stick-restore --any-disk 2>&1 | "
                         "grep -E 'blkid|mount|fs_opts|MARK|README|machine_layout|real_disk|lsblk' | head -n 60 | "
                         "sed 's/^/BKO-DIAG x /'; "
                         "echo BKO-DIAG-END\n")
                con.expect(re.compile(rb"BKO-DIAG-END\r?\n"), timeout=60, nudge="")
            except (EOFError, TimeoutError, OSError) as e:
                print(f"restore-found: no diagnostics: {e}")
        return checks, False
    con.send(BACKUP_PW + "\n")
    if con.expect(ERASE_PROMPT, RESTORE_FAIL_SCREEN, timeout=1800, nudge="") != 0:
        checks.append(("restore-pass", False, f"no ERASE prompt: {seen()}"))
        return checks, False
    con.send("ERASE\n")
    i = con.expect(RESTORE_PASS_SCREEN, RESTORE_FAIL_SCREEN, timeout=7200, nudge="")
    con.log.flush()
    with open(con.log.name, "rb") as f:
        f.seek(start)
        out = f.read()
    m = re.search(rb"RESULT: ?(\S+)", out)
    checks.append(("restore-pass", i == 0 and m is not None and m[1] == b"PASS",
                   f"RESULT: {m[1].decode(errors='replace') if m else 'none'}" if i == 0 else f"failed: {seen()}"))
    c = COMPARED.search(out)
    checks.append(("restore-compare", c is not None and c[2] == b"0",
                   c[0].decode(errors="replace") if c else "no compare line"))
    con.send("m\n" if i == 0 else "\n")   # the result screen: the menu
    con.expect(MENU, timeout=120, nudge="")
    con.send("1\n")       # the shell again
    con.expect(PROMPT, timeout=30, nudge="\r")
    con.send("export TERM=dumb; stty -echo\n")
    con.expect(PROMPT, timeout=30, nudge="\r")
    return checks, True


# --default-restore's screens (boot-menu.md, "Automatic low-RAM mode"): the console's line
# before the boot's restore, and bko-stick-restore's low-RAM log line (bko-stick-lib's
# lowmem_cap, its say: a time first).
AUTO_LOW_LINE = re.compile(r"This PC has (\d+)\.(\d) GiB of RAM: running from this stick in low-RAM mode; "
                           r"leave it plugged in until the restore ends\.")
AUTO_RAM_LINE = "Running from RAM: you may unplug the stick once it says so"
AUTO_CAP_LINE = re.compile(r"low-RAM mode \(automatic: under 3\.0 GiB of RAM\): the archiver runs with 2 thread\(s\)")


def auto_kind(mib: int) -> str:
    """What --default-restore's guest of MIB MiB must do: "lowmem" (from the stick, the
    automatic low-RAM mode) under 3.0 GiB, else "toram".  A guest's MemTotal is a little
    under its MiB (the kernel's own), so a guest of 3.0 GiB or a little more is neither:
    refused (main)."""
    return "lowmem" if mib * 1024 < AUTO_EDGE_KIB else "toram"


def default_restore_screen(con: "Console", log_path: str, kind: str) -> list[tuple[str, bool, str]]:
    """--default-restore's boot run: the any-disk restore the console started on the serial
    line must find no backup ("No backups found ..."); what the console and the restore
    printed before it is checked (auto-message, auto-thread-cap: KIND's, auto_kind's), then
    m goes to the console's menu, which this leaves on screen.  Raises EOFError when it
    can't get there."""
    i = con.expect(NO_BACKUPS, RESTORE_FAIL_SCREEN, MENU, timeout=900, nudge="")
    con.log.flush()
    text = ESCAPES.sub(b"", log_contents(log_path)).decode(errors="replace")
    checks: list[tuple[str, bool, str]] = []
    checks.append(("auto-restore-ran", i == 0,
                   "the boot's restore ran on the serial line: \"No backups found ...\"" if i == 0 else
                   "the boot's restore " + ("failed" if i == 1 else "never ran: the console's menu came first")))
    low = AUTO_LOW_LINE.search(text)
    cap = AUTO_CAP_LINE.search(text)
    if kind == "lowmem":
        n = int(low[1]) * 10 + int(low[2]) if low else None
        checks.append(("auto-message", low is not None and n < 25 and AUTO_RAM_LINE not in text,
                       low[0] if low else "no \"This PC has N GiB of RAM: running from this stick in low-RAM mode ...\" line"
                       + ("; the RAM line instead" if AUTO_RAM_LINE in text else "")))
        checks.append(("auto-thread-cap", cap is not None,
                       cap[0] if cap else "bko-stick-restore printed no low-RAM line (lowmem_cap)"))
    else:
        checks.append(("auto-message", AUTO_RAM_LINE in text and low is None and "low-RAM mode" not in text,
                       AUTO_RAM_LINE if AUTO_RAM_LINE in text and low is None else
                       f"not the RAM line alone: {low[0] if low else 'no RAM line'}"))
        checks.append(("auto-thread-cap", cap is None and "low-RAM mode (" not in text,
                       "no low-RAM line: no cap" if cap is None and "low-RAM mode (" not in text else
                       "bko-stick-restore capped its threads on a run from RAM"))
    if i == 0:
        con.expect(LOOK_AGAIN, timeout=60, nudge="")
        con.send("m\n")      # back to the console's menu (bko-stick-restore exits 4)
        con.expect(MENU, timeout=120, nudge="")
    elif i == 1:
        con.send("\n")       # the fail screen's Enter: the menu
        con.expect(MENU, timeout=120, nudge="")
    return checks


def boot(img: str, platform: str, mode: str, media: str, log_path: str, timeout: float,
         user: str, manifest: str | None = None, arch: str = "amd64",
         other: str | None = None, no_esp_menu: bool = False, tmp_gib: float | None = None,
         extra: list[str] = (), ram: str | None = None, swap: bool = False, repo: bool = False,
         default: str | None = None, files: dict[str, bytes] | None = None, job: str | None = None,
         keep_stick: str | None = None, other_disk: str | None = None,
         countdown: tuple[str, int] | None = None, auto_mib: int | None = None,
         noise: str | None = None, screen: str | None = None, esc: bool = False,
         test_args: str | None = None, emergency: bool = False) -> bool:
    """One boot, its checks and its power-off; EXTRA goes on QEMU's command line.  QEMU has
    exited when it returns.  RAM: "toram" (--toram) or "lowmem" (--low-memory); SWAP:
    --swap-disk; REPO: --repo-disk (with "toram").  DEFAULT: an id path made the menu's
    default (RAM makes it TORAM_PATH); FILES: {path: bytes} put on the config partition.
    JOB (run_job's): "backup" (after the toram checks, backup_script; the stick stays in),
    "setup" (only backup_script, and the stick's overlay moved to KEEP_STICK once QEMU has
    exited), "restore" (after the pulled checks, restore_any_disk with OTHER_DISK, then
    RESTORED_TARGET), "env-applied" (ENV_APPLIED after the checks) or "env-ignored" (only
    ENV_IGNORED).  COUNTDOWN: (check name, the seconds GRUB's countdown must start from).
    NOISE: a check name: SERIAL_NOISE on the serial line during GRUB's countdown, which must go
    on (serial_noise), and the system come up.
    AUTO_MIB (--default-restore): the guest's MiB; DEFAULT is then bko-restore-ram, whose
    restore the console starts at boot (default_restore_screen), and the checks are
    auto_kind's.  A Linux boot also gets menu_shape_checks and grub_serial_check, but
    "setup" and "env-ignored", which are a mode's second boots; on amd64 also serial_stream_check,
    but a SCREEN boot (no kernel on the serial line).
    SCREEN (docs/design/plymouth.md, "Tests"): "splash" or "safe", SCREEN_ENTRY's entry made the
    default (with RAM "toram", SCREEN_TORAM_ENTRY), booted with the screen transport (TRANSPORT_ARGS
    in $bko_test_args, TEST_ARGS after it), QMP screendumps (Screens) from QEMU's start to the
    console's menu on the serial line and again through the power-off; screen_checks, and
    linux/screen-checks.sh's lines for the boot (screen_tags).  ESC (with "splash"): splash-esc.
    A "splash" boot powers off before its verdicts are printed: splash-shutdown is one.
    EMERGENCY (with "splash"): EMERGENCY_WORD after the transport's, and the screendumps alone
    (emergency_wait, emergency_checks), no shell; QEMU is stopped, not powered off."""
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
        host: list[tuple[str, bool, str]] = []
        shape = platform == "linux" and job not in ("setup", "env-ignored")
        try:
            if screen:
                want = SCREEN_TORAM_ENTRY if ram == "toram" else SCREEN_ENTRY[screen]
            else:
                want = TORAM_PATH if ram else default
            cfg = None
            if platform == "linux" and (shape or want):
                try:
                    cfg = menu_cfg(img, tmp)
                except (OSError, subprocess.CalledProcessError) as e:
                    if want:
                        raise
                    # The shape checks fail, and the boot goes on.
                    host.append(("menu-top", False, f"can't read the image's /boot/grub/grub.cfg: {e}"))
            if shape and cfg is not None:
                host += menu_shape_checks(cfg)
            if want:
                patches = default_patches(img, tmp, want, cfg)
            if screen:
                words = (TRANSPORT_ARGS, EMERGENCY_WORD if emergency else None, test_args)
                patches += test_args_patches(img, tmp, " ".join(w for w in words if w), cfg)
            if files:
                patches += config_patches(img, tmp, files)
            if repo:
                seed, repo_disk, repo_sha = repo_setup(img, tmp)
                patches += seed
            if ram == "toram" or screen:
                more += ["-qmp", f"unix:{sock},server=on,wait=off"]
            if swap:
                more = swap_disk(tmp) + more
            cmd = qemu_command(img, platform, mode, media, tmp, arch, other, patches,
                               quiet=bool(noise) and mode != "bios") + more
            if ram == "lowmem":
                mib = low_memory_mib(img)
                cmd[cmd.index("-m") + 1] = str(mib)
                print(f"{mode}: low memory: a {mib} MiB guest, casper's copy {squashfs_bytes(img) >> 20} MiB")
            if auto_mib:
                cmd[cmd.index("-m") + 1] = str(auto_mib)
                print(f"{mode}: Restore this PC (bko-restore-ram) in a {auto_mib} MiB guest: "
                      f"{'low-RAM mode, from the stick' if auto_kind(auto_mib) == 'lowmem' else 'run from RAM'} expected")
        except (RuntimeError, OSError, ValueError, subprocess.CalledProcessError) as e:
            print(f"{mode}: can't set the guest up: {e} (see {log_path})")
            return False
        proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        con = Console(proc, log, TYPING_RATE.get(platform), NUDGE.get(platform))
        start = time.monotonic()
        screens = None
        try:
            if screen:
                screens = Screens(sock, tmp, os.path.splitext(log_path)[0] + ".screens", start, esc)
            if screens and emergency:
                grub_t = emergency_wait(con, screens)
                results = host + ([grub_serial_check(log_contents(log_path))] if shape else [])
                results += emergency_checks(screens, grub_t)
                print(f"{mode} ({media}): emergency mode, by screendumps alone ({EMERGENCY_BY_S:g} s at most)")
                all_ok = bool(results)
                for name, ok, detail in results:
                    all_ok &= ok
                    print(f"  {'ok' if ok else 'FAIL':4} {name:20} {detail}")
                for note in con.notes:
                    print(f"  note: {note}")
                print(f"  screens: {len(screens.frames)} screendumps, "
                      f"{sum(1 for f in screens.frames if f['png'])} kept as PNGs in {screens.out}")
                print("  note: QEMU stopped, not powered off: emergency mode has no shell on the serial line")
                return all_ok
            noisy, got, grub_t = None, None, None
            if noise:
                noisy, got = serial_noise(con, log_path, host, noise, timeout)
            elif screens:
                # GRUB waits while its countdown shows on the serial line: a screendump then.
                got = con.expect(countdown_tick(), MENU, LOGIN, FAILURE, timeout=timeout, nudge="")
                if got == 0:
                    grub_t, got = screens.now(), None
                    screens.shoot("grub")
                else:
                    got -= 1
            if got is None:
                got = con.expect(MENU, LOGIN, FAILURE, timeout=max(1.0, timeout - (time.monotonic() - start)),
                                 nudge="")
            if noisy and got != 2:
                host.append((noise, True, noisy + ", and the system came up"))
            if got == 2:
                print(f"{mode}: boot FAILED (see {log_path})")
                return False
            boot_s = time.monotonic() - start
            if screens:
                # The console is up on the serial line, so plymouth has quit: no more screendumps
                # until the power-off.
                screens.pause()
                host += screen_checks(screens, screen, boot_s, grub_t, esc)
            # GRUB's part of the log is in by now: the console's menu or a login prompt is the
            # live system's.
            if shape:
                host.append(grub_serial_check(log_contents(log_path)))
            if platform == "freebsd":
                host.append(loader_menu_check(log_contents(log_path), is_test_copy(img, platform)))
            if shape and not screen and arch == "amd64":
                host.append(serial_stream_check(log_contents(log_path)))
            if countdown:
                n = grub_countdown(log_contents(log_path))
                host.append((countdown[0], n == countdown[1],
                             f"GRUB counted down from {n if n is not None else '(none seen)'} s, "
                             f"{'as' if n == countdown[1] else 'not'} {countdown[1]}"))
            if auto_mib:
                # The boot's restore, on the serial line: what it said, then the menu.
                host += default_restore_screen(con, log_path, auto_kind(auto_mib))
                got = 0
            if got == 1:
                # Either agetty's "login: root (automatic login)" on the way
                # to BackOtter's menu or a root shell, or a real login prompt.
                # (bko-rescue's first screen, since RT13, comes once it has asked bko-holt about
                # the stick and looked at the disks: longer than the old menu took.)
                try:
                    got = con.expect(MENU, PROMPT, timeout=90, nudge="")
                except TimeoutError:
                    got = None
            # (A mode's second boot under a name of its own: t2 keeps one result a name.)
            name = {"setup": "setup-", "env-ignored": "boot-env-ignored-"}.get(job, "") + "console-rescue"
            up, detail = console_rescue(log_contents(log_path), own_run=bool(auto_mib))
            if up is None:
                con.notes.append(f"{name} not checked: {detail}")
            else:
                host.append((name, up, detail))
            as_root = True
            if got == 0:
                con.send("1\n")   # BackOtter's console: "Shell"
                con.expect(PROMPT, timeout=30, nudge="\r")
                to_sh(con, platform)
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
                                   timeout=CHECK_TIMEOUT.get(m[1], 120))
                    elif mf:
                        con.expect(re.compile(rb"BKO-MF " + re.escape(mf[1].encode()) + rb" .*\n"),
                                   timeout=120)
                    else:
                        time.sleep(0.1)
                con.expect(DONE, timeout=120)
            if job == "setup":
                script = CHECK_FUNCTION + backup_script("setup-backup", None)
            elif job == "env-ignored":
                script = CHECK_FUNCTION + ENV_IGNORED
            else:
                # The console on the screen, for the user and for console-font's screen size.
                shot = screens.shoot("console") if screens else None
                script = CHECK_FUNCTION + check_script(platform, media, arch, booted_id,
                                                       old_menu=no_esp_menu and mode != "bios", ram=ram,
                                                       swap=swap, repo=repo,
                                                       auto=auto_kind(auto_mib) if auto_mib else None,
                                                       screen=screen, firmware=mode,
                                                       screen_px=shot["size"] if shot else "")
                if job == "env-applied":
                    script += ENV_APPLIED
                if manifest:
                    script += MANIFEST_FUNCTION + manifest_script(platform)
            type_script(script + DONE_LINE)
            if job == "backup":
                # boot-menu.md's uefi-backup-ram: the backup while the system runs from RAM.
                type_script(backup_script("backup-ram", SRC_ID) + DONE_LINE)
            elif ram == "toram":
                # Pull the stick (rescue-ram.md): the system goes on from RAM.
                try:
                    qmp(sock, "device_del", {"id": "stickdev"})
                except (OSError, RuntimeError, ValueError) as e:
                    raise EOFError(f"can't unplug the stick: {e}") from e
                print(f"{mode}: the stick unplugged (QMP device_del stickdev)")
                type_script(named_script(platform, "toram-pulled-checks.sh") + DONE_LINE)
            if job == "restore":
                got_restore, at_shell = restore_any_disk(con, sock, other_disk)
                host += got_restore
                if at_shell:
                    # A new shell (the console's item 1): check() again.
                    type_script(CHECK_FUNCTION + RESTORED_TARGET + DONE_LINE)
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
            results = [(n.decode(), s == b"ok", d.decode(errors="replace").strip()) for n, s, d in
                       re.findall(rb"BKO-CHECK (\S+) (ok|FAIL) ?(.*?)\r?\n", log_contents(log_path))]
            results += dry_run_gate(host, log_contents(log_path))
            off = False
            if screens and screen == "splash":
                # The shutdown splash (plymouth.md, "Shutdown and reboot"): powered off first.
                results.append(splash_shutdown(con, proc, screens, platform))
                off = True
            print(f"{mode} ({media}): reached login in {boot_s:.0f} s")
            all_ok = bool(results)
            for name, ok, detail in results:
                all_ok &= ok
                print(f"  {'ok' if ok else 'FAIL':4} {name:20} {detail}")
            for note in con.notes:
                print(f"  note: {note}")
            if screens:
                print(f"  screens: {len(screens.frames)} screendumps, "
                      f"{sum(1 for f in screens.frames if f['png'])} kept as PNGs in {screens.out}")
            if manifest:
                fields = manifest_fields(log_contents(log_path))
                write_manifest(manifest, fields)
                print(f"manifest: {len(fields)} fields in {manifest}")
            if not off:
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
            for name, ok, detail in host:
                print(f"  note: {name} {'ok' if ok else 'FAIL'}: {detail}")
            if screens:
                print(f"  note: screens: {len(screens.frames)} screendumps, last "
                      f"{screens.frames[-1]['kind'] + ' at ' + format(screens.frames[-1]['t'], '.1f') + ' s' if screens.frames else 'none'}, "
                      f"in {screens.out}")
            print(f"{mode}: {e} (see {log_path})")
            return False
        finally:
            if screens:
                screens.stop()
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            if keep_stick and os.path.exists(os.path.join(tmp, "stick.qcow2")):
                shutil.move(os.path.join(tmp, "stick.qcow2"), keep_stick)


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


def screen_tags(screen: str | None, ram: str | None = None, firmware: str = "") -> set[str]:
    """The tags of linux/screen-checks.sh's lines a --screen boot types (SCREEN_TAG): "splash"
    (and "splash-toram" with RAM "toram", "splash-bios" under BIOS), or "safe" (and "safe-bios")."""
    if not screen:
        return set()
    tags = {screen}
    if screen == "splash" and ram == "toram":
        tags.add("splash-toram")
    if firmware == "bios":
        tags.add(f"{screen}-bios")
    return tags


def check_script(platform: str, media: str, arch: str = "amd64", booted_id: str | None = None,
                 old_menu: bool = False, ram: str | None = None, swap: bool = False, repo: bool = False,
                 auto: str | None = None, screen: str | None = None, firmware: str = "",
                 screen_px: str = "") -> str:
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
    too.  AUTO (--default-restore, auto_kind's): "lowmem", PLATFORM/auto-lowmem-checks.sh
    too; "toram", PLATFORM/toram-checks.sh and auto-toram-checks.sh too, and none of
    TORAM_DROPS; either, none of AUTO_DROPS.  SCREEN (--screen, "splash" or "safe"; FIRMWARE the
    mode, bios, uefi or uefi-secureboot): PLATFORM/screen-checks.sh too, its lines whose tag is one
    of screen_tags' (typed without it) and no other, and none of SCREEN_DROPS[SCREEN]; @SCREEN_PX@
    in them replaced by SCREEN_PX (the console's screendump, WIDTHxHEIGHT; empty when none came)."""
    names = ["checks.sh"] + (["config-checks.sh"] if media == "usb" else [])
    if old_menu:
        names += ["oldmenu-checks.sh"]
    elif booted_id:
        names += ["two-stick-checks.sh"]
    if ram:
        names += [{"toram": "toram-checks.sh", "lowmem": "lowmem-checks.sh"}[ram]]
    if auto:
        names += {"lowmem": ["auto-lowmem-checks.sh"], "toram": ["toram-checks.sh", "auto-toram-checks.sh"]}[auto]
    if repo:
        names += ["ramcopy-checks.sh"]
    if swap:
        names += ["swapdisk-checks.sh"]
    if screen:
        names += ["screen-checks.sh"]
    tags = screen_tags(screen, ram, firmware)
    parts = []
    for name in names:
        with open(os.path.join(HERE, platform, name), encoding="utf-8") as f:
            lines = f.read().splitlines()
        while lines and (lines[0].startswith("#") or not lines[0].strip()):
            lines.pop(0)
        kept = []
        for line in lines:
            if name == "screen-checks.sh":
                t = SCREEN_TAG.match(line)
                if not t or t[1] not in tags:
                    continue
                line = line[t.end():]
            m = ARCH_LINE.match(line)
            if m and m[1] != arch:
                continue
            c = re.match(r"(?:\[\w+\] )?check (\S+) ", line)
            if old_menu and c and c[1] in OLD_MENU_DROPS and name != "oldmenu-checks.sh":
                continue
            if (ram == "toram" or auto == "toram") and c and c[1] in TORAM_DROPS and name in ("checks.sh", "config-checks.sh"):
                continue
            if auto and c and c[1] in AUTO_DROPS and name == "checks.sh":
                continue
            if screen and c and c[1] in SCREEN_DROPS[screen] and name == "checks.sh":
                continue
            kept.append(line[m.end():] if m else line)
        parts.append("\n".join(kept))
    text = "\n".join(parts).replace("@BOOTED_ID@", booted_id or "").replace("@SCREEN_PX@", screen_px)
    if "@LOADER_TEST@" in text:
        text = text.replace("@LOADER_TEST@", loader_test())
    return repo_vars(text) + "\n"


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
    job = ap.add_mutually_exclusive_group()
    job.add_argument("--backup-ram", action="store_true",
                     help="boot the \"run from RAM\" serial entry with a small internal disk, and back it up to "
                          "the stick with bko-stick-backup while the system runs from RAM (Linux, USB)")
    job.add_argument("--restore-otherdisk", metavar="GUEST_DIR",
                     help="back GUEST_DIR's disks up to a first stick, then boot a second from RAM, pull it, plug "
                          "the first in as another disk and restore from it with the console's item 6 (Linux, USB)")
    job.add_argument("--boot-env", action="store_true",
                     help="boot with a boot.env naming a harmless entry (it boots after its timeout), then one "
                          "naming bko-restore-ram (ignored) (Linux, USB)")
    job.add_argument("--default-restore", type=int, metavar="MIB",
                     help="boot the top \"Restore this PC\" (a --test image's: its console on the serial line) in "
                          "a guest of MIB MiB, and check the automatic low-RAM mode (under 3.0 GiB: from the stick, "
                          "the thread cap, zram, the console's line) or the run from RAM (Linux, USB)")
    ap.add_argument("--screen", choices=sorted(SCREEN_ENTRY),
                    help="boot an entry whose console is the screen (splash: BackOtter menu, with --toram its "
                         "run from RAM twin; safe: safe graphics) with a getty on the serial line, screendumps "
                         "and the splash's checks (Linux, USB, amd64)")
    ap.add_argument("--esc", action="store_true",
                    help="with --screen splash: press Esc during the splash, which must then show the boot messages")
    ap.add_argument("--test-args", metavar="WORDS",
                    help="with --screen: more kernel words after the transport's (by-hand modes: a second "
                         "layerfs-path=; emergency mode is --emergency), as long as they fit the menu's comment "
                         "line (test_args_patches)")
    ap.add_argument("--emergency", action="store_true",
                    help="with --screen splash: boot to emergency mode (the kernel word emergency after the "
                         "transport's) and check it by screendumps alone: GRUB's theme, the splash, then "
                         f"systemd's emergency prompt on tty1 by {EMERGENCY_BY_S:g} s (no login on the serial line)")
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
    job = "backup" if args.backup_ram else "restore" if args.restore_otherdisk else "boot-env" if args.boot_env else None
    if job and (args.platform != "linux" or args.media != "usb" or args.other_stick or args.toram
                or args.low_memory or args.swap_disk):
        ap.error("--backup-ram, --restore-otherdisk and --boot-env are for the Linux image as one USB stick, "
                 "without --toram, --low-memory or --swap-disk")
    if job in ("backup", "restore") and args.zoo:
        # bko-stick-backup stops at more than one installed system: the zoo's would be more.
        ap.error("--backup-ram and --restore-otherdisk boot without --zoo (its disks would be more installed systems)")
    if args.default_restore is not None:
        if (args.platform != "linux" or args.media != "usb" or args.other_stick or args.toram
                or args.low_memory or args.swap_disk or job):
            ap.error("--default-restore is for the Linux image as one USB stick, without --toram, --low-memory, "
                     "--swap-disk, --backup-ram, --restore-otherdisk or --boot-env")
        # MemTotal is under the guest's memory by the kernel's own: a guest just over the edge
        # could land on either side of it.
        if not (512 <= args.default_restore <= 2816 or args.default_restore >= 3584):
            ap.error(f"--default-restore {args.default_restore}: 512 to 2816 MiB (low-RAM mode) or 3584 and more "
                     f"(run from RAM), not near the 3.0 GiB edge")
    if args.screen and (args.platform != "linux" or args.media != "usb" or args.arch != "amd64" or args.other_stick
                        or args.low_memory or args.repo_disk or job or args.default_restore is not None):
        ap.error("--screen is for the amd64 Linux image as one USB stick, without --other-stick, --low-memory, "
                 "--repo-disk, --backup-ram, --restore-otherdisk, --boot-env or --default-restore")
    if args.screen == "safe" and args.toram:
        ap.error("--screen safe boots safe graphics, which has no run from RAM twin")
    if args.esc and args.screen != "splash":
        ap.error("--esc goes with --screen splash")
    if args.test_args is not None and not args.screen:
        ap.error("--test-args goes with --screen")
    if args.emergency and (args.screen != "splash" or args.esc or args.toram or args.manifest):
        ap.error("--emergency goes with --screen splash, without --esc, --toram or --manifest")
    if args.test_args is not None and EMERGENCY_TEST_WORDS & set(args.test_args.split()):
        # The boot would wait for a serial login that emergency.target never starts (PL10).
        ap.error("--test-args: emergency mode is --emergency, checked by its screendumps alone")
    if job == "restore" and not os.path.isdir(args.restore_otherdisk):
        ap.error(f"--restore-otherdisk: no folder {args.restore_otherdisk}")
    ok = run(args.img, args.platform, args.mode, args.media,
             args.log or f"boot-test-{args.mode}-{args.media}.log", args.timeout, args.user,
             args.manifest, args.arch, other=args.other_stick, no_esp_menu=args.no_esp_menu,
             tmp_gib=args.tmp_gib, zoo=args.zoo,
             ram="toram" if args.toram else "lowmem" if args.low_memory else None, swap=args.swap_disk,
             repo=args.repo_disk, job=job, guest=args.restore_otherdisk, auto_mib=args.default_restore,
             screen=args.screen, esc=args.esc, test_args=args.test_args, emergency=args.emergency)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
