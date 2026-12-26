#!/usr/bin/env python3
"""Back up a test guest with several archivers, restore each backup onto
blank disks, and check what survived.

Usage: sudo compare.py GUEST [TOOL ...]
                                    tools: restic borg dar bsdtar (default), restic-bko,
                                    rustic-bko, restic-to-rustic and rustic-to-restic
       sudo compare.py --boot-only GUEST [TOOL ...]
                                    boot an earlier run's restores again

restic-bko is BackOtter's patched restic (branch "backotter" of
github.com/mchobbit/restic): $RESTIC_BKO, or else the newest Linux build in
~/backotter-work/restic/dist/.  rustic-bko is BackOtter's rustic (branch
"backotter" of github.com/mchobbit/rustic and rustic_core): $RUSTIC_BKO, or else
the newest Linux build in ~/backotter-work/rustic/dist/.  restic-to-rustic
backs up with restic-bko and restores with rustic-bko, rustic-to-restic the
other way round: the two read and write the same metadata.

For GUEST (a folder in ~/backotter-work/vms holding GUEST.qcow2 at its
fresh-install state, and any other disks its vm-run-options name with
--disk), in ~/backotter-work/compare/GUEST/:
  1. src.qcow2 (and src-1.qcow2... for the other disks), throwaway overlays
     on the guest's disks, get torture.sh's hard-to-preserve files; the
     guest's own images are never written.  Where this host can't mount the
     guest's file systems read-write (a ZFS pool with features this host's
     OpenZFS lacks, which it can import read-only only), the guest makes
     them itself: booted from src, with acl and attr installed where it has
     apt and lacks them.
  2. src, so changed, is booted (with its writes in RAM): what its init says
     of its services is what a restore's boot is held against.
  3. Each tool backs up / and everything mounted below it (e.g. /boot), from
     src mounted read-only, as a backup taken from a rescue system would.
     A mounted btrfs subvolume that shows up again nested in another one
     mounted (openSUSE's /, again at /.snapshots/1/snapshot) is backed up
     once, where it is mounted.
  4. Each backup is restored onto blank disks laid out like the original's:
     the same partition tables and boot code (the first MiB, which holds
     GRUB's core image on the BIOS + MBR guests, and a BIOS boot partition,
     which holds it on BIOS + GPT ones: rocky10-lvm), mdadm arrays, LUKS2
     volumes, LVM volume groups (their metadata restored as it was: linear
     and striped LVs) and filesystems recreated with the same UUIDs and
     labels, by
     the guest's own mkfs tools (so the guest's GRUB and kernel can read
     them), btrfs subvolumes and ZFS pools (mirrors too, with the original's
     feature flags as far as this host's OpenZFS has them, and its
     encryption, with the same key) included.  A btrfs gets the original's
     features, each asked for by name, on or off, whatever that mkfs's
     defaults are (btrfs_mkfs_cmd()), and is read back.
     A LUKS volume gets the key in vms/GUEST/console-passphrase,
     zfs-passphrase, luks-passphrase or luks-keyfile (the first there is),
     and the original's header geometry: data offset, metadata and keyslots
     area sizes, subsystem (luks_format()); a ZFS volume (zvol, such as
     Ubuntu's LUKS keystore) is copied as it is, since the archivers back
     up files only.
  5. fsmeta.py compares every file's metadata before and after, and the
     restored disks are booted to see whether they come up as the original
     did: boot-state.sh reports what the guest's init (systemd, OpenRC,
     runit, dinit, s6-rc or sysv-rc) says of its services, and what failed
     in a restore's boot but not in the original's is that restore's.
     Between the two, a ZFS root's restore gets what any restore of one
     must do, after the comparison so that this stays the archiver's
     alone: the new pool's cache file in /etc/zfs/zpool.cache, and the
     initramfs rebuilt with it (retarget_zfs_boot()).
That is the archiver's part of a bare-metal restore; recreating a layout
from a recorded description, as BackOtter must, is not tested here.

A boot types the guest's disk passphrase where it asks for one: on the
serial console, with vms/GUEST/zfs-passphrase (Ubuntu's ZFS keystore) or
console-passphrase (a LUKS root's initramfs: debian13-stack), or on its
keyboard (Omarchy's Plymouth), with vms/GUEST/luks-passphrase.  With
vms/GUEST/luks-keyfile (make-bootstrap.sh's LUKS guests) nothing is typed:
the initramfs unlocks / with its own copy of that key, restored with it.

A guest with bcachefs is refused (src must stay mounted for its own mkfs,
and the kernel mounts no two bcachefs with one UUID): bko-holt's HoltTest covers it.

The restores boot with the vm-run options the guest's builder left in
vms/GUEST/vm-run-options (e.g. --uefi, with Secure Boot), its --disk ones
replaced by the restored disks; without that file, by BIOS, or by UEFI
without Secure Boot if the guest has an EFI system partition.  Each boot
gets a fresh UEFI variable store, as a new machine's; the original's alone
boots on (a copy of) the guest's own when vm-run-options names one with
--guest-vars, as void-zbm's (ZFSBootMenu: no EFI/BOOT fallback), so a
restore that needs its NVRAM entries can't borrow the source's.

Ubuntu Core (uc24, uc24-fde; docs/design/ubuntu-core.md) has no root
filesystem: its tree is vm-mount's snapcore mode, a tmpfs holding the pc
gadget's four partitions at run/mnt/ubuntu-seed, ubuntu-boot, ubuntu-save
and data, and the restore's tree is the same (a tmpfs at the top, the four
filesystems made by the host's mkfs with the source's features, since there
is no root of the guest's to run its own from).  torture.sh writes into
ubuntu-data.  The GPT, BIOS Boot and MBR come over with the first MiB as
for any guest.  Its LUKS2 volumes keep their headers, as bko-holt load's
keep_header does (luksHeaderBackup of the source's, luksHeaderRestore onto
the restored partition), so the volume key, the keyslots and the keys
sealed to the TPM still open them; vm-mount and the restore open them with
vms/GUEST/recovery-key (the recovery key's file: a link to it), nothing
typed at boot.  So uc24-fde's restores boot as on the same machine, on
copies of the guest's own variables and TPM (--guest-vars, --guest-tpm), as
the original does: on a new machine's it would loop in run mode, which is
Ubuntu Core's own limit, not an archiver's.  uc24's boot as new machines.

KDE Linux (docs/design/kde-linux.md) has no root filesystem to run tools
from either: its tree is vm-mount's, the raw btrfs top level with the ESP at
@system/boot, and @system/usr in it is an empty mount point.  So the host's
mkfs makes the restore's filesystems (btrfs with the source's node size and
features, simple quotas among them) and the host's btrfs its subvolumes,
every nested one (/etc's layers, the homes, snapper's snapshots) as a plain
subvolume of its own, mounted with the guest's compression.  torture.sh
writes into @system.
GNOME OS (gnomeos51, gnomeos51-tpm; docs/design/gnome-os.md GN5): its tree
is vm-mount's without /usr (VM_MOUNT_GNOMEOS_USR=no), the root's btrfs top
level with the ESP at /boot, which the host's mkfs and btrfs make again as
for KDE Linux, and -tpm's LUKS2 root keeps its header as Ubuntu Core's
(opened with vms/GUEST/recovery-key; its restores boot on copies of the
guest's own variables and TPM).  Its /usr slots are raw GPT partitions (an
erofs and its dm-verity hash, raw_partitions(): any partition of a DPS usr
type, on any guest), which no archiver backs up as such: as bko-holt's
staging step has them, each is an image file .bko-holt/rawpart/PARTUUID.img
(sparse) bound into the read-only src tree for the backup, its mount point
made with torture.sh's files.  The restore puts them in a directory of the
run's own bound at the same place (not in the restored root: load leaves
them out of it), fsmeta.py compares them with the rest, and each is written
onto its restored partition, which is then read back: "same" as the
source's partition byte for byte, or for an empty slot (_empty,
gnomeos_usr_empty, gnomeos_usr_v_empty: nothing backed up) "zeros"
(results.json's tools.TOOL.rawpart).  The restored root then loses
.bko-holt, which load's restore never makes.
SteamOS 3 (steamos3; docs/design/steamos.md): its tree is vm-mount's eight
filesystems, one slot at / and the other at /var/mnt.  The restore's are
made with the source's features (the host's mkfs.ext4, for home's casefold;
the guest's mkfs.btrfs, for each slot's rootfs its own), both rootfs mounted
with zstd forced, as Valve's images are (5 GiB each, over that uncompressed),
and given their read-only property once restored.  torture.sh writes under
home's .steamos/offload, whose root/ is the running system's /root.
Tiny Hat (tinyhat64; docs/design/tinyhat.md) has no root filesystem either:
its tree is vm-mount's tinyhat mode, a tmpfs holding the disk's three
partitions at run/tinyhat/esp (the ESP), run/tinyhat/boot (TINYHAT: the
kernel, GRUB's configuration and the squashfs of /) and persist (THDATA: the
overlay upper of /, and the state bound over /home and the rest), and the
restore's is the same.  The host's mkfs makes them, with the source's
features: FAT16 with its volume ID, and each XFS with its UUID, label,
geometry and log size (TINYHAT's 4 MiB log and THDATA's 16 MiB one, under
what a plain mkfs.xfs makes: with mkfs.xfs's test variables, as Tiny Hat's
own persist script makes THDATA), mounted with XFS's reserved block pool
released (xfs_io resblks 0: TINYHAT's 25 MiB free are less than the 32 MiB
a read-write mount holds back).  The MBR's boot code and GRUB's core
image in the gap after it come over with the first MiB.  torture.sh writes
into THDATA's current upper (root-<the squashfs's mkfs time>/upper, the
running system's /).

COMPARE_SLOT=N (0-9, default 0) gives a run its own mount points, pool
name and SSH port (2230 + N), so that runs on different guests can go at
once on one host.  Runs of several sessions on one host, even of the same
guest, keep apart with:
  COMPARE_NAME=NAME  (a letter, then up to 15 letters, digits or _) the
                     prefix of everything the run names: mount points
                     /mnt/NAME-src, -dst, -btrfs-top
                     and -dst-keystore, the restored pool's temporary name
                     and its md arrays and LUKS volumes (NAME-dst...), and
                     the work directory, ~/backotter-work/compare/NAME/GUEST/
                     (instead of COMPARE_SLOT's names; its mount points are
                     removed again at the end)
  COMPARE_WORK=DIR   the work directories in DIR/GUEST/ instead
  COMPARE_PORT=PORT  the boots' SSH port instead of 2230 + COMPARE_SLOT
  COMPARE_NBD=LIST   the nbd devices it (and vm-mount for it) may take, e.g.
                     "40-47" or "nbd40 nbd41,nbd50" (default: any free one,
                     chosen when attaching, under the host's nbd lock)
Two runs of the same guest at once still give the host two file systems
with one UUID: btrfs and bcachefs may refuse to mount the second.
COMPARE_GROW_GIB=N makes each restored disk N GiB
bigger than the original, its last partition grown to the end, for a
guest whose files take more room restored one by one than they did
(Omarchy's: btrfs snapshots sharing their data, compressed).
Where /mnt/bko-ram (a tmpfs of its own) is mounted, a run works in RAM,
in /mnt/bko-ram/compare-NAME/GUEST/, sparing the host's disk, and copies
its results, diffs and logs to the work directory above when it ends,
however it ends; COMPARE_WORK, or COMPARE_RAM=0, keeps it on disk.
COMPARE_DISCARD=1 (the default in RAM) deletes each repository once
restored from and each restored disk once booted: one direction at a
time, at most one repository and one restored disk, where otherwise every
restored disk stays (to look at, or boot again with --boot-only, which
needs a run on disk).
COMPARE_DISKS_DIR=DIR puts the restored disks in DIR/compare-NAME/GUEST/
instead, for a guest too big to restore in RAM: its repositories stay in
RAM, its restored disks go to a disk that runs cool (/bkoscratch), and a
run in RAM deletes them with its RAM directory.

Results: results.json and a table on stdout.
"""

from __future__ import annotations

import json
import os
import re
import secrets
import shlex
import shutil
import signal
import string
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
WORK_BASE = HERE.parents[1]                       # ~/backotter-work
TESTVM = HERE.parent
VMS = WORK_BASE / "vms"
SLOT = os.environ.get("COMPARE_SLOT", "0")
if not re.fullmatch(r"[0-9]", SLOT):
    raise SystemExit("COMPARE_SLOT must be a digit")
NAME = os.environ.get("COMPARE_NAME", "")
if NAME and (not re.fullmatch(r"[a-z][a-z0-9_]{0,15}", NAME)
             or re.match(r"(mirror|raidz|draid|spare|c[0-9])", NAME)):
    # The restored pool is named NAME-dst: no vdev keyword, no Solaris disk name.
    raise SystemExit("COMPARE_NAME: a letter, then up to 15 letters, digits or _, "
                     "not starting with a ZFS vdev keyword or c+digit")
PREFIX = NAME or "cmp"
SUFFIX = "" if NAME or SLOT == "0" else f"-{SLOT}"
SRC_MP = Path(f"/mnt/{PREFIX}-src{SUFFIX}")
DST_MP = Path(f"/mnt/{PREFIX}-dst{SUFFIX}")
SSH_PORT = os.environ.get("COMPARE_PORT") or str(2230 + int(SLOT))
if not re.fullmatch(r"[0-9]{4,5}", SSH_PORT) or not 1024 <= int(SSH_PORT) <= 65535:
    raise SystemExit("COMPARE_PORT must be a port number from 1024 to 65535")
# QEMU's user network accepts the TCP connection at once, so ssh's
# ConnectTimeout bounds the wait for the guest sshd's banner: 30 s
# (VM_SSH_CONNECT_TIMEOUT, as vm-lib.sh's vm_ssh), since a FreeBSD-family sshd
# (UseDNS yes) looks up 10.0.2.2 first and one lost DNS answer costs it 5 s.
# VM.wait_ssh's tries in a boot's first minute keep 5 s.
SSH_CONNECT_TIMEOUT = os.environ.get("VM_SSH_CONNECT_TIMEOUT") or "30"
if not re.fullmatch(r"[1-9][0-9]{0,3}", SSH_CONNECT_TIMEOUT):
    raise SystemExit("VM_SSH_CONNECT_TIMEOUT must be a number of seconds")
PASSWORD = "backotter-compare"                    # for restic's and borg's encryption
DST_POOL_TEMP = f"{PREFIX}-dst{SUFFIX}"
DST_NAME = f"{PREFIX}-dst{SUFFIX}"                # the restored disks' LUKS, md and VG names start so
BIOS_BOOT = "21686148-6449-6e6f-744e-656564454649"   # GPT's BIOS boot partition type
# LVM sees only the devices each command names (--devices), never by this
# host's devices file: src's and dst's groups have the same UUIDs.
LVM_OPTS = ["--devicesfile", ""]
# The work directories' parent: COMPARE_WORK, else compare/ (compare/NAME/
# with COMPARE_NAME).
COMPARE_DIR = (Path(os.environ["COMPARE_WORK"]).resolve() if os.environ.get("COMPARE_WORK")
               else WORK_BASE / "compare" / NAME if NAME else WORK_BASE / "compare")
# A run writes gigabytes (repositories, restored disks, overlays), which the
# hosts' disks shouldn't take (Chopin's overheated): where /mnt/bko-ram, a
# tmpfs of its own, is mounted, a run works there, and its results, diffs
# and logs go to COMPARE_DIR at the end.  Not with COMPARE_WORK, nor with
# COMPARE_RAM=0.
RAM_BASE = Path("/mnt/bko-ram")
IN_RAM = (not os.environ.get("COMPARE_WORK") and os.environ.get("COMPARE_RAM", "1") != "0"
          and os.path.ismount(RAM_BASE))
RUN_DIR = RAM_BASE / f"compare-{PREFIX}{SUFFIX}" if IN_RAM else COMPARE_DIR


def nbd_allowed(spec: str) -> list[str] | None:
    """COMPARE_NBD's devices, as names (nbd40...), or None for any."""
    if not spec.strip():
        return None
    names: list[str] = []
    for item in re.split(r"[\s,]+", spec.strip()):
        m = re.fullmatch(r"(?:/dev/)?(?:nbd)?(\d+)(?:-(?:/dev/)?(?:nbd)?(\d+))?", item)
        if not m:
            raise SystemExit(f"COMPARE_NBD: can't read {item!r} (e.g. \"40-47\" or \"nbd40 nbd41\")")
        lo, hi = int(m[1]), int(m[2] if m[2] is not None else m[1])
        names += [f"nbd{i}" for i in range(lo, hi + 1)]
    return names


NBD_ALLOWED = nbd_allowed(os.environ.get("COMPARE_NBD", ""))
if NBD_ALLOWED is not None:
    # vm-mount, run from here, takes only these too.
    os.environ["VM_MOUNT_NBD"] = " ".join(NBD_ALLOWED)
BOOT_STATE = HERE / "boot-state.sh"
GROW_GIB = int(os.environ.get("COMPARE_GROW_GIB", "0"))
DISCARD = os.environ.get("COMPARE_DISCARD", "1" if IN_RAM else "") == "1"
DISKS_DIR = (Path(os.environ["COMPARE_DISKS_DIR"]).resolve() / f"compare-{PREFIX}{SUFFIX}"
             if os.environ.get("COMPARE_DISKS_DIR") else None)


def run(cmd: list[str] | str, check: bool = True, quiet: bool = False, **kw) -> subprocess.CompletedProcess:
    if isinstance(cmd, str):
        cmd = ["bash", "-c", cmd]
    if not quiet:
        print("  $", " ".join(shlex.quote(c) for c in cmd), flush=True)
    # errors="replace": torture.sh's file names aren't all UTF-8, and bsdtar
    # quotes them as they are in its warnings.
    r = subprocess.run(cmd, text=True, errors="replace", capture_output=True, **kw)
    if check and r.returncode != 0:
        print(f"  failed ({r.returncode}): {(r.stderr or r.stdout).strip()[-2000:]}", flush=True)
        r.check_returncode()
    return r


def out(cmd: list[str] | str, **kw) -> str:
    return run(cmd, quiet=True, **kw).stdout.strip()


# --- The guest ----------------------------------------------------------------------

class GuestConfig:
    """What vms/GUEST says of how to boot the guest: vm-run's options for its
    hardware (vm-run-options without its --disk and --guest-vars ones, or
    None without that file), its other disks (those --disk ones), its own
    UEFI variable store (--guest-vars', for the original's boots: vars), and
    the file holding its disks' key, with how a boot is given it ("luks": typed on the keyboard,
    "zfs" or "console": typed on the serial console, "keyfile": not at all,
    as the guest's initramfs unlocks / with its own copy of it)."""

    def __init__(self, guest_dir: Path):
        self.dir = guest_dir
        self.base = guest_dir / f"{guest_dir.name}.qcow2"
        # A guest whose sshd serves no logins (Redox today): compare runs
        # everything in it over SSH.
        no_ssh = guest_dir / "no-ssh"
        if no_ssh.exists():
            raise SystemExit(f"compare.py: {guest_dir.name} has no SSH, which compare needs: "
                             f"{no_ssh.read_text().strip()}")
        f = guest_dir / "vm-run-options"
        opts = shlex.split(f.read_text()) if f.exists() else None
        self.options: list[str] | None = None if opts is None else []
        self.disks: list[Path] = []
        self.vars: Path | None = None
        # Its own TPM (--guest-tpm: aeon's), likewise the original's alone.
        self.tpm: Path | None = None
        while opts:
            o = opts.pop(0)
            if o == "--disk" and opts:
                self.disks.append(guest_dir / opts.pop(0))
            elif o == "--guest-vars" and opts:
                self.vars = guest_dir / opts.pop(0)
            elif o == "--guest-tpm" and opts:
                self.tpm = guest_dir / opts.pop(0)
            else:
                self.options.append(o)
        # In holttest1d/ht1.sh's and vm-update's order, should there be more
        # than one.  A luks-keyfile (make-bootstrap.sh's LUKS guests) has no
        # newline.  A recovery-key (uc24-fde's, a link to the host's copy;
        # aeon's) is vm-mount's alone: its TPM unlocks the disk at boot, so
        # nothing is typed.
        self.key = self.key_kind = None
        for name, kind in (("console-passphrase", "console"), ("zfs-passphrase", "zfs"),
                           ("luks-passphrase", "luks"), ("luks-keyfile", "keyfile"),
                           ("recovery-key", "recovery")):
            if (guest_dir / name).exists():
                self.key, self.key_kind = guest_dir / name, kind
                break

    def passphrase(self) -> bytes:
        """The key without the file's final newline, as typed at boot."""
        return self.key.read_bytes().rstrip(b"\n")

    def hardware(self, layout: dict) -> list[str]:
        """vm-run's options for the guest's hardware: vm-run-options' own, or
        else UEFI without Secure Boot (which Pop!_OS doesn't support) if it
        has an EFI system partition (FAT), BIOS if not."""
        if self.options is not None:
            return self.options
        return ["--uefi", "--no-secure-boot"] if "vfat" in layout.values() else []

    def source_hardware(self, hardware: list[str]) -> list[str]:
        """HARDWARE for a boot of the guest's own disks (an overlay on them): on
        its own variable store and TPM too, if it has them.  Never a restore's."""
        return (hardware + (["--guest-vars", str(self.vars)] if self.vars else [])
                + (["--guest-tpm", str(self.tpm)] if self.tpm else []))


def disk_images(stem: Path, n: int) -> list[Path]:
    """STEM.qcow2 and the n-1 more disks beside it, STEM-1.qcow2..."""
    return [stem.with_name(stem.name + (f"-{i}" if i else "") + ".qcow2") for i in range(n)]


# --- Disks ---------------------------------------------------------------------------

def free_nbd() -> str:
    # As vm-mount does: on a freshly booted host nothing has loaded nbd yet,
    # and /sys/block has no nbd devices to find.
    loaded = ""
    if not Path("/sys/module/nbd").is_dir():
        r = run(["modprobe", "nbd", "max_part=16"], check=False)
        if r.returncode != 0:
            loaded = f" (modprobe nbd failed: {(r.stderr or r.stdout).strip()[-500:]})"
    devs = sorted(Path("/sys/block").glob("nbd*"), key=lambda p: int(p.name[3:]))
    if not devs:
        raise SystemExit("no nbd devices in /sys/block" + loaded)
    for b in devs:
        if NBD_ALLOWED is not None and b.name not in NBD_ALLOWED:
            continue
        if not (b / "pid").exists():
            return f"/dev/{b.name}"
    raise SystemExit("no free nbd device" + (" in COMPARE_NBD" if NBD_ALLOWED is not None else ""))


def attach(image: Path) -> str:
    # A disk off tmpfs (a "!" guest's, in COMPARE_DISKS_DIR) is served through
    # that filesystem's page cache, so its qemu-nbd gets a scope of its own.
    # In cmp-run.sh's MemoryHigh scope, with the guest filesystem whose
    # writeback it serves, it is throttled at the cap (memory.high reclaim,
    # the scope's dirty limit) on pages only it can clean, and the restore
    # stops: nbd stuck, dm-crypt in wbt_wait (omarchy, 2026-11-04). PartOf:
    # it still goes when this run's scope is stopped, but not when the scope
    # just empties (BindsTo would): a pool left imported when its export
    # failed must keep its disks. Only a system scope: PID 1 has no user
    # manager's (tmux panes). On tmpfs it stays: its pages are RAM-disk room,
    # and the cap must see them.
    wrap = []
    if out(["stat", "-f", "-c", "%T", str(image)]) != "tmpfs":
        cg = Path("/proc/self/cgroup").read_text().strip().split("::", 1)[-1]
        wrap = ["systemd-run", "--quiet", "--scope", "--collect", "--property=IOAccounting=yes",
                f"--unit=bko-nbd-{os.getpid()}-{time.monotonic_ns()}"]
        if re.fullmatch(r"/system\.slice/[^/]+\.scope", cg):
            wrap.append(f"--property=PartOf={cg.rsplit('/', 1)[-1]}")
    # The same lock vm-mount and make-from-live.sh take: finding a free device
    # and attaching it must be one step.
    import fcntl
    with open("/run/lock/backotter-nbd.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        dev = free_nbd()
        run(wrap + ["qemu-nbd", "--connect", dev, "--format", "qcow2", str(image)])
    run(["udevadm", "settle"], quiet=True)
    for _ in range(10):
        if Path(f"{dev}p1").exists():
            break
        time.sleep(0.5)
    return dev


def detach(dev: str) -> None:
    # Disconnecting returns before the qemu-nbd server has exited; the next
    # user of the device would get its late replies, or find the image still
    # locked, so wait for it.  The device's pid is the thread serving it,
    # which ends first: wait for the process, its thread group.
    pid_file = Path("/sys/block") / Path(dev).name / "pid"
    pid = None
    try:
        tid = pid_file.read_text().strip()
        pid = int(next(l.split()[1] for l in Path(f"/proc/{tid}/status").read_text().splitlines()
                       if l.startswith("Tgid:")))
    except (OSError, StopIteration, ValueError):
        pass
    # The wear log: what a qemu-nbd scope of its own (attach()) wrote to disk,
    # read before it goes, as its job's (iolog.sh syncs first).
    if pid is not None:
        try:
            cg = Path(f"/proc/{pid}/cgroup").read_text().strip().split("::", 1)[-1]
            mine = Path("/proc/self/cgroup").read_text().strip().split("::", 1)[-1]
            if re.fullmatch(r"/system\.slice/bko-nbd-[^/]+\.scope", cg):
                run([str(Path(__file__).resolve().parent / "iolog.sh"), "--cgroup", f"/sys/fs/cgroup{cg}",
                     f"nbd for {mine.rsplit('/', 1)[-1]}"], check=False, quiet=True)
        except OSError:
            pass
    run(["qemu-nbd", "--disconnect", dev], check=False, quiet=True)
    while pid is not None and Path(f"/proc/{pid}").exists():
        time.sleep(0.2)


def vm_mount(images: list[Path], mp: Path, ro: bool, key: Path | None) -> list[str]:
    """vm-mount the guest's disks at mp; returns vm-mount's record of what it
    set up: the first disk's nbd device, then lines such as "nbd DEVICE"
    (another disk), "md DEVICE", "loop DEVICE" (a RAID 1 read through one
    member, with --ro), "luks NAME" and "pool NAME"."""
    # (GNOME OS: no /usr, the tree bko-holt dump backs up as files; its /usr slots are raw
    # partitions, backed up as images: raw_partitions().)
    run([str(TESTVM / "vm-mount")] + (["--ro"] if ro else [])
        + [a for d in images[1:] for a in ("--disk", str(d))]
        + (["--key", str(key)] if key else []) + [str(images[0]), str(mp)],
        env=dict(os.environ, VM_MOUNT_GNOMEOS_USR="no"))
    state = Path("/run/vm-mount") / out(["systemd-escape", "--path", str(mp)])
    return [line for line in state.read_text().splitlines() if line.strip()]


def state_disks(state: list[str]) -> list[str]:
    """The disks in vm-mount's record (vm_mount()): the first's device, then the others'."""
    return [state[0]] + [line.split()[1] for line in state[1:] if line.startswith("nbd ")]


def vm_umount(mp: Path) -> None:
    run([str(TESTVM / "vm-umount"), str(mp)], check=False)


def blkid(dev: str) -> dict[str, str]:
    r = run(["blkid", "-o", "export", dev], check=False, quiet=True)
    return dict(line.split("=", 1) for line in r.stdout.splitlines() if "=" in line)


def bcachefs_version(dev: str) -> str:
    """The on-disk format version in dev's bcachefs superblock, as "MAJOR.MINOR"."""
    with open(dev, "rb") as f:
        f.seek(8 * 512 + 16)        # struct bch_sb, at sector 8: le16 version after the checksum
        v = int.from_bytes(f.read(2), "little")
    return f"{v >> 10}.{v & 0x3ff}"


def bcachefs_block_size(dev: str) -> int:
    """The block size in dev's bcachefs superblock, in bytes."""
    with open(dev, "rb") as f:
        f.seek(8 * 512 + 120)       # struct bch_sb: le16 block_size, in sectors, after offset and seq
        return int.from_bytes(f.read(2), "little") * 512


def mounts_below(mp: Path) -> list[dict[str, str]]:
    """findmnt's view of mp and everything mounted below it, parents first."""
    rows = json.loads(out(["findmnt", "-J", "-R", "-o", "TARGET,SOURCE,FSTYPE,OPTIONS", str(mp)]))
    flat: list[dict[str, str]] = []

    def walk(nodes):
        for n in nodes:
            # findmnt -J names its fields in lower case.
            flat.append({k.upper(): v for k, v in n.items() if k != "children"})
            walk(n.get("children", []))
    walk(rows["filesystems"])
    return flat


def remount_noatime(mp: Path) -> None:
    """Remount mp and everything below it noatime: fsmeta.py reads the
    restored tree, which would change the atimes it records."""
    for m in mounts_below(mp):
        if m["TARGET"].endswith("/" + RAWPART_DIR):
            continue            # (bind_rawpart()'s, noatime already: a plain remount would be the host's tmpfs's)
        run(["mount", "-o", "remount,noatime", m["TARGET"]], check=False)


def partitions(disk: str) -> list[str]:
    """disk's partitions, in order."""
    return [str(p) for p in sorted(Path("/dev").glob(Path(disk).name + "p*"),
                                   key=lambda p: int(p.name.rsplit("p", 1)[1]))]


def guest_path(root: Path, path: str) -> Path | None:
    """path inside the guest mounted at root, its symlinks followed as the
    guest would follow them (an absolute link means root/...): NixOS's
    /etc/fstab, for one, is a link into /nix/store.  None if there is no
    such file."""
    parts, done = path.strip("/").split("/"), []
    for _ in range(100):
        if not parts:
            p = root.joinpath(*done)
            return p if p.is_file() else None
        name = parts.pop(0)
        if name in ("", "."):
            continue
        if name == "..":
            done = done[:-1]
            continue
        host = root.joinpath(*done, name)
        if host.is_symlink():
            target = os.readlink(host)
            if target.startswith("/"):
                done = []
            parts = target.strip("/").split("/") + parts
            continue
        done.append(name)
    return None


def ostree_paths():
    """testvm/ostree_paths.py."""
    if str(TESTVM) not in sys.path:
        sys.path.insert(0, str(TESTVM))
    import ostree_paths as m
    return m


def deepin(root: Path) -> bool:
    """Whether vm-mount mounted an immutable deepin 25 at root (docs/design/deepin.md): Roota, its
    raw /etc only fstab and its /usr empty, with _dde_data at /persistent."""
    return (root / "persistent/ostree/data/status.list").is_file() and (root / "ostree/deploy/deepin/deploy").is_dir()


def tools_root(root: Path) -> Path:
    """The system mounted at root, as a root to chroot into: root itself, or
    on ostree, where vm-mount mounted the physical root (ostree/repo and the
    deployments, but no /etc, /usr or /bin) at root, its default deployment
    (testvm/ostree_paths.py), whose /etc is the system's.  On deepin the base
    deployment under the default one: a whole system by itself, with
    mkfs.ext4 (not mkfs.vfat, which is in a layer over it), and nothing needs
    to be mounted over the tree that is compared."""
    if deepin(root):
        try:
            return root / ostree_paths().deepin_layers(str(root))["base"]
        except ValueError as e:
            raise SystemExit(f"{root} is deepin, but {e}")
    if (root / "etc").exists() or not (root / "ostree" / "deploy").is_dir():
        return root
    d = ostree_paths().default_deployment(str(root))
    if d is None:
        raise SystemExit(f"{root} holds ostree deployments, but no default one")
    return root / d


def bind_point(root: Path) -> str:
    """A directory in the system at root to bind something at for a command
    run there: /mnt, or where /mnt is a link (ostree's, to var/mnt, empty
    in a deployment) /sysroot, which a deployment has empty."""
    for d in ("mnt", "sysroot"):
        if (root / d).is_dir() and not (root / d).is_symlink():
            return d
    raise SystemExit(f"no /mnt or /sysroot directory in {root}")


def abroot_upper(root: Path) -> Path | None:
    """On ABRoot (Vanilla OS), where vm-mount mounted the present root at
    root with its raw lower /etc: that root's /etc overlay upper on /var,
    var/lib/abroot/etc/LABEL, which holds the live fstab (mount-sys's)."""
    if not (root / "usr/share/abroot/abroot.json").is_file():
        return None
    src = out(["findmnt", "-n", "-o", "SOURCE", "--mountpoint", str(root)]).strip()
    label = blkid(src).get("LABEL") if src else None
    up = root / "var/lib/abroot/etc" / label if label else None
    return up if up and up.is_dir() else None


# Ubuntu Core (docs/design/ubuntu-core.md): snap-bootstrap's mount points, as vm-mount's
# snapcore mode has them under its tmpfs, and the file that tells.
SNAPCORE_DIRS = ("run/mnt/ubuntu-seed", "run/mnt/ubuntu-boot", "run/mnt/ubuntu-save", "run/mnt/data")
SNAPCORE_MODEENV = "run/mnt/data/system-data/var/lib/snapd/modeenv"


def snapcore(root: Path) -> bool:
    """Whether vm-mount mounted Ubuntu Core at root: no root filesystem (no etc/), the four
    partitions under run/mnt on a tmpfs."""
    return not (root / "etc").exists() and (root / SNAPCORE_MODEENV).is_file()


def snapcore_key(cfg: GuestConfig) -> bytes:
    """The recovery key in cfg.key as its LUKS2 keyslot holds it, 16 bytes
    (ubuntu-core/recovery-key-bytes.py's convert()), or a file of the 16 bytes as it is.
    Never printed."""
    import importlib.util
    if cfg.key is None:
        raise SystemExit(f"{cfg.dir.name} is Ubuntu Core with LUKS2 volumes, and has no recovery-key file")
    data = cfg.key.read_bytes()
    if len(data) == 16:
        return data
    spec = importlib.util.spec_from_file_location("recovery_key_bytes", TESTVM / "ubuntu-core/recovery-key-bytes.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    try:
        return m.convert(data.decode("ascii"))
    except (UnicodeDecodeError, ValueError) as e:
        raise SystemExit(f"{cfg.key} is not an Ubuntu Core recovery key ({e})")


def snapcore_luks(luks: dict, dev: str, name: str, cfg: GuestConfig) -> None:
    """Ubuntu Core's LUKS2 volume on dev: kept_header_luks(), opened with the recovery key's 16 bytes."""
    kept_header_luks(luks, dev, name, snapcore_key(cfg), "the recovery key's 16 bytes")


def kept_header_luks(luks: dict, dev: str, name: str, key: bytes, what: str) -> None:
    """A LUKS2 volume on dev as bko-holt load's keep_header makes it (Ubuntu Core, GNOME OS): the
    source's own header (luksHeaderBackup, luksHeaderRestore: its UUID, label, volume key, every
    keyslot and token), so the keys sealed to the TPM open it as before, and opened as name with
    key (WHAT, never printed).  The header goes through a file in /run (RAM), gone at once."""
    import tempfile
    d = Path(tempfile.mkdtemp(prefix="compare-luks-header.", dir="/run"))
    hdr = d / "header"
    try:
        run(["cryptsetup", "luksHeaderBackup", luks["on"], "--header-backup-file", str(hdr)])
        run(["cryptsetup", "luksHeaderRestore", "--batch-mode", dev, "--header-backup-file", str(hdr)])
    finally:
        shutil.rmtree(d, ignore_errors=True)
    print(f"  $ cryptsetup open --key-file - {dev} {name}  ({what})", flush=True)
    r = subprocess.run(["cryptsetup", "open", "--key-file", "-", dev, name], input=key, capture_output=True)
    if r.returncode:
        raise SystemExit(f"cryptsetup open {dev} with {what} failed ({r.returncode}): "
                         f"{r.stderr.decode(errors='replace').strip()[-500:]}")


def gnomeos_key(cfg: GuestConfig) -> bytes:
    """GNOME OS's recovery key (vms/GUEST/recovery-key: eight dashed groups of modhex, no newline),
    as its keyslot takes it: the text itself."""
    if cfg.key is None:
        raise SystemExit(f"{cfg.dir.name} is GNOME OS with a LUKS2 root, and has no recovery-key file")
    return cfg.passphrase()


def snapcore_mkfs_cmd(src: str, f: dict[str, str], dev: str) -> list[str] | None:
    """The host's mkfs for one of Ubuntu Core's filesystems (there is no root of the guest's to
    run its own from): ext4 with src's UUID, label, block and inode size and exactly its
    features (-O none,...: none of the host's defaults that core24's kernel or GRUB may lack),
    vfat (ubuntu-seed) with its volume ID, label and FAT size.  None for anything else."""
    fs = f.get("TYPE")
    if fs == "ext4":
        h = out(["dumpe2fs", "-h", src])
        get = lambda k: next((l.split(":", 1)[1].strip() for l in h.splitlines() if l.startswith(k + ":")), "")
        feats = [x for x in get("Filesystem features").split() if x not in ("needs_recovery", "orphan_present")]
        if not feats or not get("Block size") or not get("Inode size"):
            raise SystemExit(f"dumpe2fs -h {src} gave no features, block or inode size")
        return (["mkfs.ext4", "-q", "-F", "-U", f["UUID"]] + (["-L", f["LABEL"]] if f.get("LABEL") else [])
                + ["-b", get("Block size"), "-I", get("Inode size"), "-O", "none," + ",".join(feats), dev])
    if fs == "vfat":
        bits = {"FAT12": "12", "FAT16": "16", "FAT32": "32"}.get(f.get("VERSION", ""))
        return (["mkfs.vfat", "-i", f["UUID"].replace("-", "")] + (["-F", bits] if bits else [])
                + (["-n", f["LABEL"]] if f.get("LABEL") else []) + [dev])
    return None


# KDE Linux (docs/design/kde-linux.md): its mount options, the generator's (there is no fstab).
KDELINUX_COMPRESS = "compress=zstd:-4"


def kdelinux(root: Path) -> bool:
    """Whether vm-mount mounted KDE Linux at root: the raw btrfs top level (no etc/), which holds
    @system and the /etc layers."""
    return not (root / "etc").exists() and (root / "@system").is_dir() and (root / "etc.mstack.v").is_dir()


def gnomeos(root: Path) -> bool:
    """Whether vm-mount mounted GNOME OS at root: the root's btrfs top level, /etc its overlay's
    upper (no fstab), shim's directory on the ESP at /boot; no /usr (VM_MOUNT_GNOMEOS_USR=no)."""
    return ((root / "etc").is_dir() and not os.path.lexists(root / "etc/fstab")
            and (root / "boot/EFI/org.gnome.os").is_dir())


def rootless(root: Path) -> bool:
    """Whether the tree at root has no system to run tools from (tools_root() of no use): the
    host's are run instead."""
    return snapcore(root) or kdelinux(root) or tinyhat(root) or gnomeos(root)


# Raw GPT partitions (docs/design/gnome-os.md GN3, GN5): those of a DPS usr, usr-verity or
# usr-verity-sig type, of any architecture (holt/src/rawpart.rs's list), GNOME OS's /usr slots (an
# erofs, its dm-verity hash).  No archiver backs up a block device, so each is backed up as
# bko-holt's staging step has it, an image file RAWPART_DIR/PARTUUID.img in the tree (sparse:
# 4 KiB zero blocks are holes), and its restored image written back to the restored partition, as
# load's raw-write does.  An empty slot (RAW_EMPTY, by GPT name) is neither: its old bytes aren't
# kept, and the restored partition must be zeros.  A partition sysupdate is still writing (its
# partial or pending types, RAW_BUSY) is refused, as bko-holt dump refuses it.
RAW_TYPES = frozenset((
    "8484680c-9521-48c6-9c11-b0720656f69e", "77ff5f63-e7b6-4633-acf4-1565b864c0e6", "e7bb33fb-06cf-4e81-8273-e543b413e2e2",
    "75250d76-8cc6-458e-bd66-bd47cc81a812", "8f461b0d-14ee-4e81-9aa9-049b6fb97abd", "974a71c0-de41-43c3-be5d-5c5ccd1ad2c0",
    "b0e01050-ee5f-4390-949a-9101b17104e9", "6e11a4e7-fbca-4ded-b9e9-e1a512bb664e", "c23ce4ff-44bd-4b00-b2d4-b41b3419e02a",
    "7d0359a3-02b3-4f0a-865c-654403e70625", "c215d751-7bcd-4649-be90-6627490a4c05", "d7ff812f-37d1-4902-a810-d76ba57b975a",
    "beaec34b-8442-439b-a40b-984381ed097d", "8f1056be-9b05-47c4-81d6-be53128e5b54", "d2f9000a-7a18-453f-b5cd-4d32f77a7b32",
    "e611c702-575c-4cbe-9a46-434fa0bf7e3f", "f46b2c26-59ae-48f0-9106-c50ed47f673d", "b024f315-d330-444c-8461-44bbde524e99",
    "15bb03af-77e7-4d4a-b12b-c0d084f7491c", "ee2b9983-21e8-4153-86d9-b6901a54d1ce", "c8bfbd1e-268e-4521-8bba-bf314c399557",
    "8a4f5770-50aa-4ed3-874a-99b710db6fea", "31741cc4-1a2a-4111-a581-e00b447d2d06", "3f324816-667b-46ae-86ee-9b0c0c6c11b4"))
RAW_BUSY = frozenset(("cbd16ce6-c684-4b88-a682-abc55864d645", "f7362106-3756-44ad-8e7a-24edb3468ad1",
                      "dc0226f3-2b45-4572-844b-c7575b748b24", "ac8558b5-455e-4869-8c5e-d8272455c06a"))
RAW_EMPTY = ("_empty", "gnomeos_usr_empty", "gnomeos_usr_v_empty")
RAWPART_DIR = ".bko-holt/rawpart"
RAW_CHUNK = 1 << 20
ZERO_BLOCK = bytes(4096)


def raw_partitions(parts: list[str]) -> dict[str, dict]:
    """The raw ones of parts (above): partition -> its PARTUUID (lower case), GPT name, size in
    bytes, and whether it is an empty slot."""
    raw = {}
    for p in parts:
        r = run(["blkid", "-p", "-o", "export", p], check=False, quiet=True)
        f = dict(line.split("=", 1) for line in r.stdout.splitlines() if "=" in line)
        t, name = f.get("PART_ENTRY_TYPE", "").lower(), f.get("PART_ENTRY_NAME", "")
        if t in RAW_BUSY:
            raise SystemExit(f"{p} ({name}) is of a type systemd-sysupdate gives a partition it is still "
                             f"writing ({t}): an update cut off; bko-holt dump refuses it too")
        if t not in RAW_TYPES:
            continue
        uuid = f.get("PART_ENTRY_UUID", "").lower()
        if not re.fullmatch(r"[0-9a-f-]{36}", uuid):
            raise SystemExit(f"{p} ({name}) has no PARTUUID blkid can read")
        raw[p] = {"partuuid": uuid, "name": name, "size": int(out(["blockdev", "--getsize64", p])),
                  "empty": name in RAW_EMPTY}
    return raw


def stage_raw(dev: str, image: Path) -> str:
    """dev's bytes into image, made anew (0600), its 4 KiB zero blocks holes: their SHA-256."""
    import hashlib
    h = hashlib.sha256()
    image.unlink(missing_ok=True)
    with open(dev, "rb") as src, open(os.open(image, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as dst:
        while chunk := src.read(RAW_CHUNK):
            h.update(chunk)
            if chunk.count(0) == len(chunk):
                dst.seek(len(chunk), os.SEEK_CUR)
                continue
            for i in range(0, len(chunk), len(ZERO_BLOCK)):
                block = chunk[i:i + len(ZERO_BLOCK)]
                if block == ZERO_BLOCK[:len(block)]:
                    dst.seek(len(block), os.SEEK_CUR)
                else:
                    dst.write(block)
        dst.truncate()          # (a hole at the end has no write to give the file its size)
    return h.hexdigest()


def write_raw(image: Path | None, dev: str, size: int) -> str:
    """image onto dev, a partition of a new (zeroed) disk, its zero chunks not written (load's
    raw-write writes only what differs), then dev read back: its SHA-256; None for image means an
    empty slot, nothing written.  The SHA-256 is of dev's first size bytes: the partition's."""
    import hashlib
    if image is not None:
        with open(image, "rb") as src, open(dev, "r+b") as dst:
            while chunk := src.read(RAW_CHUNK):
                if chunk.count(0) == len(chunk):
                    dst.seek(len(chunk), os.SEEK_CUR)
                else:
                    dst.write(chunk)
            dst.flush()
            os.fsync(dst.fileno())
    h = hashlib.sha256()
    with open(dev, "rb") as f:
        left = size
        while left > 0 and (chunk := f.read(min(RAW_CHUNK, left))):
            h.update(chunk)
            left -= len(chunk)
    return h.hexdigest()


def zeros_sha256(size: int) -> str:
    """The SHA-256 of size zero bytes (an empty slot's restored partition)."""
    import hashlib
    h, chunk = hashlib.sha256(), bytes(RAW_CHUNK)
    while size > 0:
        h.update(chunk[:min(size, RAW_CHUNK)])
        size -= RAW_CHUNK
    return h.hexdigest()


def raw_verdict(raw: dict[str, dict], src_sha: dict[str, str], dst_sha: dict[str, str | None]) -> dict[str, str]:
    """Each raw partition's outcome, by "NAME PARTUUID": "same" (the restored partition is the
    source's, byte for byte), "zeros" (an empty slot, zeros as it must be), or what went wrong:
    "differs", "not zeros", "no image" (the restore gave none)."""
    v = {}
    for p, r in raw.items():
        key, got = f"{r['name']} {r['partuuid']}", dst_sha.get(p)
        if r["empty"]:
            v[key] = "zeros" if got == zeros_sha256(r["size"]) else "not zeros"
        elif got is None:
            v[key] = "no image"
        else:
            v[key] = "same" if got == src_sha.get(r["partuuid"]) else "differs"
    return v


def bind_rawpart(stage: Path, root: Path, ro: bool) -> Path:
    """stage bound at root/RAWPART_DIR (which must be there), noatime (fsmeta.py reads it), and
    read-only on the source: where bko-holt's staging step binds its images for the backup."""
    at = root / RAWPART_DIR
    run(["mount", "--bind", str(stage), str(at)])
    run(["mount", "-o", f"remount,bind,noatime{',ro' if ro else ''}", str(at)])
    return at


def stage_rawparts(layout: Layout, stage: Path) -> dict[str, dict]:
    """layout's raw partitions that aren't an empty slot, as images in stage (made anew, 0700),
    each PARTUUID.img: what bko-holt rawpart-stage makes.  Returns, by PARTUUID, each raw
    partition's GPT name, size, whether it is an empty slot and its SHA-256 (None for one)."""
    if not (SRC_MP / RAWPART_DIR).is_dir():
        raise SystemExit(f"{SRC_MP} has no {RAWPART_DIR} to bind the raw partitions' images at (made with "
                         "torture.sh, which ran in the guest?)")
    shutil.rmtree(stage, ignore_errors=True)
    stage.mkdir(mode=0o700, parents=True)
    info = {}
    for p, r in layout.raw.items():
        sha = None if r["empty"] else stage_raw(p, stage / f"{r['partuuid']}.img")
        info[r["partuuid"]] = {"name": r["name"], "size": r["size"], "empty": r["empty"], "sha256": sha}
        print(f"   raw partition {r['name']} ({p}, {r['size']} bytes): "
              + ("an empty slot, not backed up" if r["empty"] else f"its image staged, SHA-256 {sha}"), flush=True)
    return info


def restore_rawparts(layout: Layout, dst: Dst, stage: Path, src: dict[str, dict]) -> dict[str, str]:
    """Each restored image in stage written onto its partition of dst (and deleted), an empty
    slot's left zero, and each restored partition read back: raw_verdict()'s outcomes."""
    got, bad = {}, {}
    for p, r in layout.raw.items():
        img = stage / f"{r['partuuid']}.img"
        if r["empty"]:
            got[p] = write_raw(None, dst.dev[p], r["size"])
        elif not img.is_file():
            got[p] = None
        elif img.stat().st_size != r["size"]:
            bad[f"{r['name']} {r['partuuid']}"] = f"an image of {img.stat().st_size} bytes, not {r['size']}"
        else:
            got[p] = write_raw(img, dst.dev[p], r["size"])
            img.unlink()        # (fsmeta.py has it: no need to hold it beside its partition's copy)
    return raw_verdict({p: r for p, r in layout.raw.items() if p in got},
                       {u: v["sha256"] for u, v in src.items()}, got) | bad


# btrfs's superblock feature bits that mkfs.btrfs chooses, with its names for them (bko-holt
# load's BTRFS_FEATURES; the last two only in experimental builds).
BTRFS_FEATURES = [("incompat_flags", 0x40, "extref"), ("incompat_flags", 0x80, "raid56"),
                  ("incompat_flags", 0x100, "skinny-metadata"), ("incompat_flags", 0x200, "no-holes"),
                  ("incompat_flags", 0x800, "raid1c34"), ("incompat_flags", 0x1000, "zoned"),
                  ("incompat_flags", 0x10000, "squota"),
                  ("compat_ro_flags", 0x1, "free-space-tree"), ("compat_ro_flags", 0x8, "block-group-tree"),
                  ("incompat_flags", 0x2000, "extent-tree-v2"), ("incompat_flags", 0x4000, "raid-stripe-tree")]
# The bits left out on purpose: not chosen by mkfs's -O, but by the node size (big_metadata), always
# (mixed_backref), or by what is done to the filesystem later (default_subvol, compress_lzo,
# compress_zstd, metadata_uuid; free_space_tree_valid, verity).  And mixed_groups: a restore's
# block groups aren't mixed, whatever the source's are.
BTRFS_IGNORED = {"incompat_flags": 0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0x400, "compat_ro_flags": 0x2 | 0x4}


def btrfs_features(dev: str) -> set[str]:
    """The features of the btrfs on dev, from its superblock's flags (the bits, not the names that
    dump-super wraps), by mkfs.btrfs's names; a bit without one as "incompat_flags 0x20000"."""
    sb, got = out(["btrfs", "inspect-internal", "dump-super", dev]), set()
    for word, ignored in BTRFS_IGNORED.items():
        m = re.search(rf"^{word}\s+0x([0-9a-f]+)", sb, re.M)
        if not m:
            raise SystemExit(f"btrfs inspect-internal dump-super {dev} gave no {word}")
        bits = int(m[1], 16) & ~ignored
        names = {bit: name for w, bit, name in BTRFS_FEATURES if w == word}
        got |= {names.get(1 << i, f"{word} {1 << i:#x}") for i in range(bits.bit_length()) if bits >> i & 1}
    return got


def btrfs_mkfs_cmd(src: str, f: dict[str, str], dev: str, chroot: list[str] = []) -> list[str]:
    """The mkfs.btrfs (the host's, or the one that the command prefix chroot runs) for a btrfs with
    src's UUID, label and features, each stated, on or off, as bko-holt load does: a default isn't
    the source's (block-group-tree became one in btrfs-progs 6.19).  A name this mkfs.btrfs
    doesn't list is left out when src lacks the feature, and stops the run when src has it.
    Before 6.1 it took free-space-tree with -R only."""
    want, known = btrfs_features(src), {}
    for opt in ("-O", "-R"):
        r = run(chroot + ["mkfs.btrfs", opt, "list-all"], check=False, quiet=True)      # (it lists on stderr)
        known[opt] = re.findall(r"^([a-z0-9-]+)\s+- ", r.stdout + r.stderr, re.M)
        if opt == "-O" and not known[opt]:
            raise SystemExit(f"mkfs.btrfs -O list-all listed no features: {(r.stderr or r.stdout).strip()[-500:]}")
    if lost := want - set(known["-O"] + known["-R"]):
        raise SystemExit(f"{src}'s btrfs has {', '.join(sorted(lost))}, which "
                         f"{'the guest' if chroot else 'this host'}'s mkfs.btrfs can't make")
    opts, left = [], [name for _, _, name in BTRFS_FEATURES]
    for opt, names in known.items():
        if feats := [name if name in want else f"^{name}" for name in left if name in names]:
            opts += [opt, ",".join(feats)]
        left = [name for name in left if name not in names]
    return (["mkfs.btrfs", "-q", "-f", "-U", f["UUID"]] + (["-L", f["LABEL"]] if f.get("LABEL") else [])
            + opts + [dev])


def btrfs_check(src: str, dev: str) -> None:
    """Stop unless the btrfs just made on dev has src's features (mkfs.btrfs drops some
    combinations with a warning only), as bko-holt load's read-back does."""
    want, got = btrfs_features(src), btrfs_features(dev)
    if got != want:
        raise SystemExit(f"mkfs.btrfs made {dev} unlike {src}: "
                         + "; ".join(f"{what} {', '.join(sorted(s))}" for what, s in
                                     (("without", want - got), ("with", got - want)) if s))


def kdelinux_mkfs_cmd(src: str, f: dict[str, str], dev: str) -> list[str] | None:
    """The host's mkfs for KDE Linux's filesystems: btrfs with src's UUID, label, features (simple
    quotas among them, before anything is written) and node size; vfat as on Ubuntu Core.  None for
    anything else."""
    if f.get("TYPE") != "btrfs":
        return snapcore_mkfs_cmd(src, f, dev) if f.get("TYPE") == "vfat" else None
    sb = out(["btrfs", "inspect-internal", "dump-super", src])
    node = next((l.split()[1] for l in sb.splitlines() if l.startswith("nodesize")), None)
    if node is None:
        raise SystemExit(f"btrfs inspect-internal dump-super {src} gave no nodesize")
    cmd = btrfs_mkfs_cmd(src, f, dev)
    cmd[-1:-1] = ["-n", node]
    return cmd


# Tiny Hat (docs/design/tinyhat.md): vm-mount's tinyhat mode, its tmpfs's three mount points
# (the ESP, TINYHAT, THDATA), and the squashfs that tells.
TINYHAT_DIRS = ("run/tinyhat/esp", "run/tinyhat/boot", "persist")
TINYHAT_SFS = "run/tinyhat/boot/tinyhat/root.sfs"
# Under these mkfs.xfs makes nothing without its test variables (xfsprogs' minimums: a 300 MiB
# filesystem, a 64 MiB log), which Tiny Hat's own persist script sets for THDATA's 16 MiB log.
XFS_MIN_FS = 300 << 20
XFS_MIN_LOG = 64 << 20
XFS_TEST_ENV = ["env", "TEST_DIR=1", "TEST_DEV=1", "QA_CHECK_FS=xfs"]


def tinyhat(root: Path) -> bool:
    """Whether vm-mount mounted Tiny Hat at root: no root filesystem (no etc/), its three
    partitions on a tmpfs, TINYHAT holding the squashfs."""
    return not (root / "etc").exists() and (root / TINYHAT_SFS).is_file()


def tinyhat_upper(root: Path) -> Path:
    """THDATA's current overlay upper: root-<the squashfs's mkfs time>/upper, as the initramfs
    names it (the squashfs superblock's mkfs_time, bytes 8-11, little-endian)."""
    with open(root / TINYHAT_SFS, "rb") as f:
        sb = f.read(12)
    if len(sb) < 12 or sb[:4] != b"hsqs":
        raise SystemExit(f"{root / TINYHAT_SFS} is no squashfs")
    up = root / "persist" / f"root-{int.from_bytes(sb[8:12], 'little')}" / "upper"
    if not up.is_dir():
        raise SystemExit(f"Tiny Hat: no {up.relative_to(root)} (THDATA's upper for this squashfs)")
    return up


def xfs_geometry(info: str) -> dict[str, str]:
    """xfs_info's KEY=VALUE pairs by section (meta-data's, data's, naming's, log's), as
    "data.bsize", "meta-data.crc", "log.blocks"...  A section's later lines (no name before
    their "=") are its own."""
    out, sec = {}, ""
    for line in info.splitlines():
        m = re.match(r"^([a-z-]+)\s*=", line)
        if m:
            sec, line = m.group(1), line[m.end():]
        for k, v in re.findall(r"([a-z0-9_-]+)=([^\s,]+)", line):
            out.setdefault(f"{sec}.{k}", v)
    return out


def tinyhat_xfs_cmd(info: str, f: dict[str, str], dev: str) -> list[str]:
    """The host's mkfs.xfs for one of Tiny Hat's XFS, from xfs_info's INFO of the source: its
    UUID, label, block, sector and inode sizes, AG count, size, log size and every feature
    xfs_info names (the host's defaults may differ: TINYHAT has finobt, rmapbt and reflink off),
    under the test variables when it is under mkfs.xfs's minimums (XFS_MIN_FS, XFS_MIN_LOG)."""
    g = xfs_geometry(info)
    need = ("data.bsize", "data.blocks", "meta-data.agcount", "meta-data.isize", "meta-data.sectsz",
            "log.blocks", "log.bsize")
    if any(k not in g for k in need):
        raise SystemExit(f"xfs_info gave no {', '.join(k for k in need if k not in g)}")
    bsize, lbsize = int(g["data.bsize"]), int(g["log.bsize"])
    size, log = int(g["data.blocks"]) * bsize, int(g["log.blocks"]) * lbsize
    m = [f"uuid={f['UUID']}"] + [f"{k}={g['meta-data.' + k]}" for k in
                                 ("crc", "finobt", "rmapbt", "reflink", "bigtime", "inobtcount", "metadir")
                                 if "meta-data." + k in g]
    i = [f"size={g['meta-data.isize']}"] + [f"{k}={g['meta-data.' + k]}" for k in ("sparse", "nrext64", "exchange")
                                            if "meta-data." + k in g]
    n = [f"parent={g['naming.parent']}"] if "naming.parent" in g else []
    cmd = (["mkfs.xfs", "-q", "-f", "-m", ",".join(m), "-i", ",".join(i)] + (["-n", ",".join(n)] if n else [])
           + ["-b", f"size={bsize}", "-s", f"size={g['meta-data.sectsz']}",
              "-d", f"agcount={g['meta-data.agcount']},size={size}", "-l", f"size={log}"]
           + (["-L", f["LABEL"]] if f.get("LABEL") else []) + [dev])
    return (XFS_TEST_ENV + cmd) if size < XFS_MIN_FS or log < XFS_MIN_LOG else cmd


def tinyhat_mkfs_cmd(src: str, f: dict[str, str], dev: str) -> list[str] | None:
    """The host's mkfs for Tiny Hat's filesystems: the ESP's FAT as Ubuntu Core's
    (snapcore_mkfs_cmd: its FAT size, FAT16, which blkid tells only when probing, and its volume
    ID), each XFS by tinyhat_xfs_cmd() from xfs_info of the source (mounted read-only below
    SRC_MP).  None for anything else."""
    if f.get("TYPE") == "vfat":
        ver = out(["blkid", "-p", "-o", "value", "-s", "VERSION", src], check=False).strip()
        return snapcore_mkfs_cmd(src, dict(f, VERSION=ver or f.get("VERSION", "")), dev)
    if f.get("TYPE") == "xfs":
        return tinyhat_xfs_cmd(out(["xfs_info", src]), f, dev)
    return None


# SteamOS 3 (docs/design/steamos.md): where vm-mount puts the other slot's rootfs.
STEAMOS_OTHER = "var/mnt"


def steamos(root: Path) -> bool:
    """Whether vm-mount mounted SteamOS at root: a slot's rootfs, its efi and the other slot's."""
    return (root / "usr/lib/steamos-atomupd/client.conf").is_file() and (root / "efi/SteamOS/partsets").is_dir() \
        and (root / STEAMOS_OTHER / "efi/SteamOS/partsets").is_dir()


def steamos_mkfs_cmd(src: str, f: dict[str, str], dev: str) -> list[str] | None:
    """The host's mkfs for SteamOS's ext4 (var, home) and vfat: snapcore_mkfs_cmd's, with home's
    case-folding's encoding, which -O casefold needs.  None for anything else."""
    cmd = snapcore_mkfs_cmd(src, f, dev)
    if cmd and f.get("TYPE") == "ext4" and "casefold" in cmd[cmd.index("-O") + 1].split(","):
        cmd[-1:-1] = ["-E", "encoding=utf8"]
    return cmd


def steamos_read_only(root: Path) -> None:
    """Both rootfs's top levels read-only, as the images have them: after a restore."""
    for d in (root / STEAMOS_OTHER, root):
        run(["btrfs", "property", "set", "-ts", str(d), "ro", "true"])


def torture_root(root: Path) -> Path:
    """Where torture.sh writes: on Ubuntu Core ubuntu-data (the top is vm-mount's read-only tmpfs),
    on SteamOS home's offload (/ is read-only), on KDE Linux @system (the running system's /), on
    Tiny Hat THDATA's current upper (the running system's /, over the squashfs), else /."""
    return (root / "run/mnt/data" if snapcore(root) else root / "home/.steamos/offload" if steamos(root) else
            root / "@system" if kdelinux(root) else tinyhat_upper(root) if tinyhat(root) else root)


def fstab_options(root: Path) -> dict[str, list[str]]:
    """The guest's fstab: each mount point's options (on ABRoot the live
    one, in the present root's /etc upper: the lower lists both roots at /)."""
    # (deepin's is Roota's own: a deployment has none.)
    f = guest_path(root if deepin(root) else tools_root(root), "/etc/fstab")
    up = abroot_upper(root)
    if up is not None and (up / "fstab").is_file():
        f = up / "fstab"
    opts = {}
    for line in f.read_text().splitlines() if f else []:
        fields = line.split()
        if len(fields) >= 4 and not fields[0].startswith("#"):
            opts[fields[1]] = fields[3].split(",")
    return opts


def wait_for(path: str) -> None:
    run(["udevadm", "settle"], quiet=True)
    for _ in range(20):
        if Path(path).exists():
            return
        time.sleep(0.5)
    raise SystemExit(f"{path} never appeared")


# --- Recreating the layout ----------------------------------------------------------

class Layout:
    """What src looks like: its disks' partitions, the mdadm arrays and LUKS
    volumes on them, what each holds, and how it is all mounted.  Block
    devices go by src's device names, as vm-mount set them up."""

    def __init__(self, state: list[str], key: Path | None, work: Path):
        self.disks = state_disks(state)
        self.fields: dict[str, dict[str, str]] = {}      # every block device -> blkid's fields
        self.parts: dict[str, int] = {}                  # partition -> its disk's index
        for i, disk in enumerate(self.disks):
            for p in partitions(disk):
                self.parts[p] = i
                self.fields[p] = blkid(p)
        # Raw GPT partitions (raw_partitions()): backed up as image files, never made by mkfs.
        self.raw = raw_partitions(list(self.parts))
        # mdadm arrays: the device vm-mount reads each through (md, or with
        # --ro a loop device over one member) -> its members, in role order,
        # and their superblock's version, level, UUID and name.
        self.md: dict[str, dict] = {}
        # LUKS volumes: the opened device -> the device it is on, and what
        # luksDump says of it.
        self.luks: dict[str, dict] = {}
        # LVM volume groups: name -> their PVs (src's devices) and each's
        # UUID, the metadata backup (vgcfgbackup) and each LV's device.
        self.lvm: dict[str, dict] = {}
        for line in state[1:]:
            kind, _, what = line.partition(" ")
            if kind in ("md", "loop"):
                dev = os.path.realpath(what)
                if kind == "md":
                    members = [f"/dev/{s.name}" for s in Path(f"/sys/block/{Path(dev).name}/slaves").iterdir()]
                else:
                    back = out(["losetup", "-n", "-O", "BACK-FILE", dev])
                    uuid = blkid(back).get("UUID")
                    members = [p for p in self.parts if self.fields[p].get("TYPE") == "linux_raid_member"
                               and self.fields[p].get("UUID") == uuid]
                self.md[dev] = self.md_layout(members)
                self.fields[dev] = blkid(dev)
            elif kind == "luks":
                # By its dm-N name, as findmnt's /dev/mapper/NAME resolves.
                dev = os.path.realpath(f"/dev/mapper/{what}")
                on = os.path.realpath("/dev/" + what.split("-", 3)[3])     # vm-mount-PID-DEVICE
                dump = json.loads(out(["cryptsetup", "luksDump", "--dump-json-metadata", on]))
                # The binary header, which the JSON leaves out: its size (the
                # metadata area's, JSON included) and subsystem, as
                # bko-holt's probe reads them.
                with open(on, "rb") as f:
                    hdr = f.read(4096)
                self.luks[dev] = {"on": on, "dump": dump, "uuid": blkid(on).get("UUID"),
                                  "label": blkid(on).get("LABEL"),
                                  "header_size": int.from_bytes(hdr[8:16], "big"),
                                  "subsystem": hdr[208:256].split(b"\0")[0].decode().rstrip(" ")}
                self.fields[dev] = blkid(dev)
            elif kind in ("vg", "lvm"):
                # "lvm": vm-mount set the LVs up by hand, under names of its
                # own ("lv VG LV DMNAME" lines); "vg": LVM activated them.
                vg, pvlist = what.split()
                names = {l.split()[2]: l.split()[3] for l in state[1:]
                         if kind == "lvm" and l.startswith("lv ") and l.split()[1] == vg}
                self.lvm[vg] = self.lvm_layout(vg, pvlist, work, names)
                for dev in self.lvm[vg]["lvs"].values():
                    self.fields[dev] = blkid(dev)
        # What vm-mount left closed (a RAID it can't read with --ro, LUKS
        # without a key) would come back as blank partitions.
        in_md = {m for md in self.md.values() for m in md["members"]}
        for p, f in list(self.fields.items()):
            if f.get("TYPE") == "linux_raid_member" and p not in in_md:
                raise SystemExit(f"{p} is in a RAID that vm-mount didn't set up")
            if f.get("TYPE") == "crypto_LUKS" and p not in {l["on"] for l in self.luks.values()}:
                raise SystemExit(f"{p} is LUKS-encrypted, and vm-mount didn't open it (no passphrase file?)")
            if f.get("TYPE") == "LVM2_member" and p not in {pv for v in self.lvm.values() for pv in v["pvs"]}:
                raise SystemExit(f"{p} is an LVM PV in no volume group vm-mount activated")
        for dev, f in self.fields.items():
            if f.get("TYPE") == "bcachefs":
                f["BCACHEFS_VERSION"] = bcachefs_version(dev)
                f["BCACHEFS_BLOCK_SIZE"] = str(bcachefs_block_size(dev))
        self.mounts = mounts_below(SRC_MP)
        self.aliases = self.btrfs_aliases()
        self.fstab = fstab_options(SRC_MP)
        self.zfs = None
        pool = next((line.split()[1] for line in state[1:] if line.startswith("pool ")), None)
        if pool:
            self.zfs = self.zfs_layout(pool, key, work)

    @staticmethod
    def lvm_layout(vg: str, pvlist: str, work: Path, names: dict[str, str] | None = None) -> dict:
        """Volume group vg, on src's devices pvlist (vm-mount's record): its
        PVs (by src's device names) with their UUIDs, the metadata
        (vgcfgbackup: every UUID, extent and segment) and each logical
        volume's device: /dev/mapper/NAME for NAMES (LV -> the dm name
        vm-mount gave it), else the one LVM activated."""
        opts = LVM_OPTS + ["--devices", pvlist]
        backup = work / f"lvm-{vg}.vg"
        run(["vgcfgbackup"] + opts + ["-f", str(backup), vg], quiet=True)
        pvs = {}
        for line in out(["pvs"] + opts + ["--noheadings", "--separator", "|", "-o", "pv_name,pv_uuid,vg_name"]).splitlines():
            name, uuid, in_vg = (x.strip() for x in line.split("|"))
            if in_vg == vg:
                pvs[os.path.realpath(name)] = uuid
        lvs = {}
        for line in out(["lvs"] + opts + ["--noheadings", "--separator", "|", "-o", "lv_name,lv_dm_path,segtype",
                                          vg]).splitlines():
            name, path, segtype = (x.strip() for x in line.split("|"))
            if segtype not in ("linear", "striped"):
                raise SystemExit(f"{vg}/{name} is a {segtype} LV; recreate() makes linear and striped LVs only")
            lvs[name] = os.path.realpath(f"/dev/mapper/{names[name]}" if names else path)
        return {"pvs": pvs, "backup": backup, "lvs": lvs}

    @staticmethod
    def md_layout(members: list[str]) -> dict:
        def examine(m: str) -> dict[str, str]:
            return dict(line.strip().split(" : ", 1) for line in out(["mdadm", "--examine", m]).splitlines()
                        if " : " in line)
        info = examine(members[0])
        if not info.get("Version", "").startswith("1.") or "Array UUID" not in info:
            raise SystemExit(f"{members[0]}: recreate() makes md arrays with 1.x superblocks only")
        # "Active device 1": the member's place in the array; spares aren't
        # made, and a missing member stays missing.
        role = {}
        for m in members:
            r = re.fullmatch(r"Active device (\d+)", examine(m).get("Device Role", ""))
            if r:
                role[int(r[1])] = m
        n = int(info["Raid Devices"])
        return {"members": [role.get(i, "missing") for i in range(n)], "version": info["Version"],
                "level": info["Raid Level"], "devices": info["Raid Devices"],
                "uuid": info["Array UUID"], "name": info.get("Name", "").split(" ")[0]}

    def zfs_layout(self, temp: str, key: Path | None, work: Path) -> dict:
        label = out(["zdb", "-l", next(p for p, f in self.fields.items() if f.get("TYPE") == "zfs_member")])
        name = next(line.split("'")[1] for line in label.splitlines() if line.strip().startswith("name:"))
        features = [line.split("\t")[0] for line in out(["zpool", "get", "-H", "-o", "property,value", "all", temp]).splitlines()
                    if line.startswith("feature@") and line.split("\t")[1] in ("enabled", "active")]
        pool_props = {}
        for line in out(["zpool", "get", "-H", "-o", "property,value,source", "ashift,autotrim,compatibility", temp]).splitlines():
            prop, value, source = line.split("\t")
            if source == "local" or prop == "ashift":
                pool_props[prop] = value
        # Its top-level vdevs, from zpool status -P: a device, or "mirror-0"
        # (raidz1-0...) and the devices indented below it.
        vdevs: list[list[str]] = []
        config = out(["zpool", "status", "-P", temp]).split("config:", 1)[1].splitlines()
        depth = None
        for line in config:
            if not line.strip() or line.strip().startswith(("NAME", "errors:")):
                continue
            indent, word = len(line) - len(line.lstrip()), line.split()[0]
            if word == temp:
                depth = indent
            elif depth is not None and word in ("logs", "cache", "spares", "special", "dedup"):
                raise SystemExit(f"{temp} has {word} vdevs, which recreate() doesn't make")
            elif depth is not None and indent == depth + 2:
                vdevs.append([re.sub(r"-[0-9]+$", "", word)] if not word.startswith("/") else [os.path.realpath(word)])
            elif depth is not None and indent > depth + 2:
                vdevs[-1].append(os.path.realpath(word))
        datasets = out(["zfs", "list", "-H", "-o", "name", "-t", "filesystem,volume", "-r", temp]).splitlines()
        props: dict[str, dict[str, str]] = {d: {} for d in datasets}
        # -r: without it, zfs get reports only the pool's top dataset.
        for line in out(["zfs", "get", "-r", "-t", "filesystem,volume", "-H", "-o", "name,property,value", "-s", "local",
                         "all", temp]).splitlines():
            ds, prop, value = line.split("\t")
            if prop == "mountpoint" and value.startswith(str(SRC_MP)):
                value = "/" + value[len(str(SRC_MP)):].lstrip("/")   # undo the altroot
            if prop not in ("keylocation", "volsize"):              # made below
                props[ds][prop] = value
        info: dict[str, dict[str, str]] = {d: {} for d in datasets}
        # Those set at creation only (normalization...) are no "local" ones.
        for line in out(["zfs", "get", "-r", "-t", "filesystem,volume", "-H", "-p", "-o", "name,property,value",
                         "type,volsize,volblocksize,encryption,encryptionroot,keyformat,keylocation,pbkdf2iters,"
                         "canmount,mountpoint,normalization,utf8only,casesensitivity", temp]).splitlines():
            ds, prop, value = line.split("\t")
            if ds in info:
                info[ds][prop] = value
        z = {"name": name, "temp": temp, "features": features, "pool_props": pool_props, "vdevs": vdevs,
             "datasets": datasets, "props": props, "info": info, "key": None}
        if any(i["encryption"] != "off" for i in info.values()):
            z["key"] = self.zfs_key(temp, info, key, work)
        return z

    @staticmethod
    def zfs_key(temp: str, info: dict, key: Path | None, work: Path) -> Path:
        """A file holding the key of the pool's encrypted datasets: the key
        file inside Ubuntu's LUKS keystore volume, POOL/keystore, if there is
        one (as vm-mount loads it), else the passphrase."""
        formats = {i["keyformat"] for i in info.values() if i["encryption"] != "off"}
        # (A luks-keyfile is a LUKS key only.)
        if not key or key.name == "luks-keyfile":
            raise SystemExit(f"{temp} is encrypted: the guest needs a zfs-passphrase file")
        if f"{temp}/keystore" not in info:
            if formats != {"passphrase"}:
                raise SystemExit(f"{temp}'s keys are {formats}, with no keystore volume to read them from")
            return key
        dst = work / "zfs-key"
        ks, name, mp = f"/dev/zvol/{temp}/keystore", f"{DST_NAME}-src-keystore", Path(f"/mnt/{DST_NAME}-keystore")
        wait_for(ks)
        run(["cryptsetup", "open", "--readonly", "--key-file", "-", ks, name], input=key.read_text().rstrip("\n"))
        try:
            mp.mkdir(exist_ok=True)
            run(["mount", "-o", "ro", f"/dev/mapper/{name}", str(mp)])
            try:
                keyfile = next(mp.glob("*.key"))
                dst.write_bytes(keyfile.read_bytes())
                dst.chmod(0o600)
            finally:
                run(["umount", str(mp)], check=False)
        finally:
            run(["cryptsetup", "close", name], check=False)
        return dst

    def btrfs_aliases(self) -> list[str]:
        """Where a mounted btrfs subvolume shows up a second time, as a
        subvolume nested in another one mounted: openSUSE's / is
        @/.snapshots/1/snapshot, which /.snapshots (@/.snapshots) shows
        again at /.snapshots/1/snapshot.  The backups leave those out:
        backed up twice, the two copies would be restored onto the same
        files (in the archivers' eyes hard links, inode for inode), which
        breaks the restores.  The restored layout shows the subvolume there
        again; fsmeta.py leaves it out too (see skip_aliases()).  Absolute
        paths below SRC_MP."""
        btrfs = []
        for m in self.mounts:
            if m["FSTYPE"] == "btrfs":
                sub = next((o[len("subvol="):] for o in m["OPTIONS"].split(",") if o.startswith("subvol=")), None)
                if sub is None:
                    raise SystemExit(f"findmnt names no subvol= for the btrfs at {m['TARGET']}")
                btrfs.append((os.path.realpath(m["SOURCE"].split("[")[0]), sub.strip("/"), m["TARGET"]))
        targets = [m["TARGET"] for m in self.mounts]
        aliases = []
        for dev, outer, at in btrfs:
            for dev2, inner, _ in btrfs:
                if dev2 != dev or inner == outer or not (outer == "" or inner.startswith(outer + "/")):
                    continue
                alias = os.path.join(at, inner[len(outer):].strip("/"))
                # Not where a mount below at's covers it (or a directory above it).
                if any(t != at and t.startswith(at.rstrip("/") + "/") and (alias == t or alias.startswith(t + "/"))
                       for t in targets):
                    continue
                aliases.append(alias)
        return sorted(set(aliases))

    def btrfs_subvolumes(self) -> tuple[list[str], str | None]:
        """The subvolumes of the btrfs at / and its default one (openSUSE's
        snapper boots from @/.snapshots/1/snapshot, which fstab doesn't
        name); a btrfs elsewhere isn't handled."""
        btrfs = {m["SOURCE"].split("[")[0] for m in self.mounts if m["FSTYPE"] == "btrfs"}
        if not btrfs or steamos(SRC_MP):
            return [], None             # (SteamOS: two, each its top level alone)
        if self.mounts[0]["FSTYPE"] != "btrfs" or len(btrfs) > 1:
            raise SystemExit("recreate() handles btrfs only as the one file system at /")
        if kdelinux(SRC_MP) or gnomeos(SRC_MP):
            # The top level is mounted: every subvolume by its path from there, parents first.
            listing = out(["btrfs", "subvolume", "list", str(SRC_MP)])
            return sorted(line.split(" path ", 1)[1] for line in listing.splitlines()), None
        with src_api():
            listing = out(["chroot", str(tools_root(SRC_MP)), "btrfs", "subvolume", "list", "-a", "/"])
            default = out(["chroot", str(tools_root(SRC_MP)), "btrfs", "subvolume", "get-default", "/"])
        path = default.split(" path ", 1)[1].replace("<FS_TREE>/", "") if " path " in default else None
        return [line.split(" path ")[-1].replace("<FS_TREE>/", "") for line in listing.splitlines()], path


def in_src(cmd: list[str], root: Path = SRC_MP) -> None:
    """Run a tool from the original system (its mkfs etc.), or from the
    system at root (on ostree, its default deployment: tools_root()); see
    src_api()."""
    run(["chroot", str(tools_root(root))] + cmd)


class src_api:
    """The host's /dev, /proc and /sys bound into the (read-only) src tree,
    or the tree at root, so that tools run there with in_src() see the disks.
    Nothing on Ubuntu Core or KDE Linux, which have no root to run tools in (rootless())."""

    def __init__(self, root: Path = SRC_MP):
        self.root = tools_root(root)
        self.none = rootless(self.root)

    def __enter__(self):
        for d in () if self.none else ("dev", "proc", "sys"):
            run(["mount", "--bind", f"/{d}", str(self.root / d)], quiet=True)

    def __exit__(self, *exc):
        for d in () if self.none else ("sys", "proc", "dev"):
            run(["umount", str(self.root / d)], check=False, quiet=True)


class Dst:
    """The restored disks, attached, and what recreate() set up on them, for
    unmount_dst() to undo: src's block devices -> theirs, and the LUKS
    volumes opened, md arrays made and pool imported."""

    def __init__(self, images: list[Path]):
        self.disks: list[str] = []
        self.dev: dict[str, str] = {}
        self.luks: list[str] = []
        self.md: list[str] = []
        self.vgs: list[tuple[str, str, str, Path]] = []    # (its name here, the guest's, its PVs, src's metadata)
        self.pool = False
        try:
            for image in images:
                self.disks.append(attach(image))
        except BaseException:
            for d in self.disks:
                detach(d)
            raise


def mkfs_cmd(src: str, f: dict[str, str], dev: str) -> list[str] | None:
    """The mkfs command (the guest's) that remakes the filesystem (or swap)
    on src, which blkid's fields f describe, on dev, with its UUID and label;
    None for what isn't one."""
    fs, uuid, label = f.get("TYPE"), f.get("UUID"), f.get("LABEL")
    lab = ["-L", label] if label else []
    if fs in ("ext4", "ext3", "ext2"):
        return [f"mkfs.{fs}", "-q", "-F", "-U", uuid] + lab + [dev]
    if fs == "vfat":
        # An EFI system partition; FAT's "UUID" is its volume id.
        return ["mkfs.vfat", "-i", uuid.replace("-", "")] + (["-n", label] if label else []) + [dev]
    if fs == "f2fs":
        return ["mkfs.f2fs", "-q", "-f", "-U", uuid] + (["-l", label] if label else []) + [dev]
    if fs == "xfs":
        return ["mkfs.xfs", "-q", "-f", "-m", f"uuid={uuid}"] + lab + [dev]
    if fs == "btrfs":
        return btrfs_mkfs_cmd(src, f, dev, ["chroot", str(tools_root(SRC_MP))])
    if fs == "bcachefs":
        # In the original's on-disk version, which the guest keeps
        # (version_upgrade=none), not the tools' newest or the running
        # kernel's; and with its block size (mkfs.bcachefs picks 4096 on an
        # nbd device, where the original may have 512: its holes then
        # can't come back).
        return ["mkfs.bcachefs", "-f", "-U", uuid, f"--version={f['BCACHEFS_VERSION']}",
                f"--block_size={f['BCACHEFS_BLOCK_SIZE']}"] + lab + [dev]
    return None


def lvm_metadata_as(text: str, vg: str, name: str) -> str:
    """vgcfgbackup's text for vg, as volume group name with new VG and LV
    UUIDs (its PVs keep theirs)."""
    chars = string.ascii_letters + string.digits

    def new_id() -> str:
        u = "".join(secrets.choice(chars) for _ in range(32))
        return "-".join(u[a:b] for a, b in ((0, 6), (6, 10), (10, 14), (14, 18), (18, 22), (22, 26), (26, 32)))
    lines, stack, renamed = [], [], False
    for line in text.splitlines():
        if m := re.fullmatch(r"(\s*)(\S+) \{", line):
            if not stack and m[2] == vg:
                line, renamed = f"{m[1]}{name} {{", True
            stack.append(m[2])
        elif line.strip() == "}":
            stack.pop()
        elif stack and "physical_volumes" not in stack and (m := re.fullmatch(r'(\s*)id = "[^"]+"', line)):
            line = f'{m[1]}id = "{new_id()}"'
        lines.append(line)
    if not renamed:
        raise SystemExit(f"vgcfgbackup's text has no section for volume group {vg}")
    return "\n".join(lines) + "\n"


def luks_format(luks: dict, dev: str, passphrase: bytes) -> None:
    """A LUKS2 volume on dev like the original, as bko-holt load makes one:
    its UUID, label, cipher, key size, sector size, data offset, metadata
    and keyslots area sizes, subsystem, and key derivation (its memory cost
    matters: the guest's initramfs must afford it at boot), in one keyslot
    with the first one's.  Persistent flags (allow-discards) are left out,
    as load leaves them."""
    dump = luks["dump"]
    segment = dump["segments"]["0"]
    slot = dump["keyslots"][min(dump["keyslots"], key=int)]
    kdf = slot["kdf"]
    cmd = ["cryptsetup", "luksFormat", "--batch-mode", "--type", "luks2", "--uuid", luks["uuid"],
           "--cipher", segment["encryption"], "--key-size", str(slot["key_size"] * 8),
           "--sector-size", str(segment["sector_size"]), "--pbkdf", kdf["type"], "--key-file", "-"]
    # The data's offset (bytes, in 512-byte sectors), the metadata area's
    # size (the binary header's 4 KiB and the JSON area) and the keyslots
    # area's, so the data starts where the original's did.
    cmd += ["--offset", str(int(segment["offset"]) // 512)]
    if luks.get("header_size"):
        cmd += ["--luks2-metadata-size", str(luks["header_size"])]
    if dump.get("config", {}).get("keyslots_size"):
        cmd += ["--luks2-keyslots-size", str(dump["config"]["keyslots_size"])]
    if luks.get("subsystem"):
        cmd += ["--subsystem", luks["subsystem"]]
    if luks["label"]:
        cmd += ["--label", luks["label"]]
    if kdf["type"] == "pbkdf2":
        cmd += ["--hash", kdf["hash"], "--pbkdf-force-iterations", str(kdf["iterations"])]
    else:
        cmd += ["--pbkdf-memory", str(kdf["memory"]), "--pbkdf-parallel", str(kdf["cpus"]),
                "--pbkdf-force-iterations", str(kdf["time"])]
        # Argon2 has no hash of its own: --hash sets the volume key digest's.
        digests = dump.get("digests", {})
        if digests:
            cmd += ["--hash", digests[min(digests, key=int)]["hash"]]
    run(cmd + [dev], input=passphrase.decode())


def recreate(layout: Layout, dst: Dst, cfg: GuestConfig) -> None:
    """Lay out dst's disks like src's and mount them at DST_MP.  The
    filesystems are made by src's own mkfs tools."""
    for src_disk, dst_disk in zip(layout.disks, dst.disks):
        run(f"dd if={src_disk} of={dst_disk} bs=1M count=1 status=none conv=fsync")
        if out(["blkid", "-p", "-o", "value", "-s", "PTTYPE", src_disk], check=False) == "gpt":
            # The first MiB has GPT's primary header and table; its backup copy
            # belongs in the disk's last sectors, which firmware may check.
            run(["sfdisk", "-q", "--relocate", "gpt-bak-std", dst_disk])
        if GROW_GIB:
            last = max(int(p.rsplit("p", 1)[1]) for p, i in layout.parts.items() if layout.disks[i] == src_disk)
            run(["sfdisk", "-q", "--no-reread", "-N", str(last), dst_disk], input=", +\n")
        run(["partprobe", dst_disk], check=False)
    run(["udevadm", "settle"], quiet=True)
    for p, i in layout.parts.items():
        dst.dev[p] = dst.disks[i] + p[len(layout.disks[i]):]
        # GRUB's core image, on BIOS + GPT: no file system, so no backup has it.
        if out(["blkid", "-p", "-o", "value", "-s", "PART_ENTRY_TYPE", p], check=False).lower() == BIOS_BOOT:
            run(["dd", f"if={p}", f"of={dst.dev[p]}", "bs=1M", "status=none", "conv=fsync"])
    # Arrays on partitions, then LUKS volumes on either.
    for n, (src, md) in enumerate(layout.md.items()):
        dev = f"/dev/md/{DST_NAME}-{n}"
        host, _, name = md["name"].rpartition(":")
        # A name without a host part stays without one (not this host's).
        run(["mdadm", "--create", dev, "--run", "--assume-clean", f"--metadata={md['version']}",
             f"--level={md['level']}", f"--raid-devices={md['devices']}", f"--uuid={md['uuid']}",
             f"--name={name}", f"--homehost={host or '<none>'}"]
            + [dst.dev.get(m, m) for m in md["members"]])
        # The array by its kernel name, found through a member: the
        # /dev/md/NAME link needn't appear (an array of the same UUID this
        # host's udev assembled from someone else's disks takes it), and
        # unmount_dst() must stop the array either way.
        member = next(dst.dev[m] for m in md["members"] if m != "missing")
        run(["udevadm", "settle"], quiet=True)
        holders = sorted(Path(f"/sys/class/block/{Path(member).name}/holders").glob("md*"))
        if not holders:
            raise SystemExit(f"mdadm --create {dev} made no array on {member}")
        kdev = f"/dev/{holders[0].name}"
        dst.md.append(kdev)
        dst.dev[src] = kdev
    sc = snapcore(SRC_MP)       # Ubuntu Core: kept LUKS2 headers, the host's mkfs, a tmpfs at /
    kde = kdelinux(SRC_MP)      # KDE Linux: the host's mkfs and btrfs
    gn = gnomeos(SRC_MP)        # GNOME OS: the host's mkfs and btrfs (the top level at /), kept LUKS2 headers
    th = tinyhat(SRC_MP)        # Tiny Hat: the host's mkfs, with the source's XFS geometry; a tmpfs at /
    for n, (src, luks) in enumerate(layout.luks.items()):
        name = f"{DST_NAME}-luks{n}"
        if sc:
            snapcore_luks(luks, dst.dev[luks["on"]], name, cfg)
        elif gn:
            kept_header_luks(luks, dst.dev[luks["on"]], name, gnomeos_key(cfg), "the recovery key")
        else:
            luks_format(luks, dst.dev[luks["on"]], cfg.passphrase())
            run(["cryptsetup", "open", "--key-file", "-", dst.dev[luks["on"]], name], input=cfg.passphrase().decode())
        dst.luks.append(name)
        dst.dev[src] = f"/dev/mapper/{name}"
    run(["udevadm", "settle"], quiet=True)
    # Volume groups on any of those: src's metadata restored (the same PVs
    # with their UUIDs, the same extents), but while src's group is active
    # here, under a name and VG and LV UUIDs of their own: device-mapper
    # knows an active LV by its UUIDs, and would hand over src's.
    # unmount_dst() writes src's metadata back once dst's is inactive.
    for n, (vg, lv) in enumerate(layout.lvm.items()):
        temp = f"{DST_NAME}-vg{n}"
        backup = lv["backup"].with_suffix(".dst.vg")
        backup.write_text(lvm_metadata_as(lv["backup"].read_text(), vg, temp))
        pvs = {os.path.realpath(dst.dev[p]): u for p, u in lv["pvs"].items()}
        opts = LVM_OPTS + ["--devices", ",".join(pvs)]
        for dev, uuid in pvs.items():
            run(["pvcreate", "-q", "-y"] + opts + ["--uuid", uuid, "--restorefile", str(backup), dev])
        run(["vgcfgrestore", "-q"] + opts + ["-f", str(backup), temp])
        run(["vgchange", "-q"] + opts + ["-a", "y", temp])
        dst.vgs.append((temp, vg, ",".join(pvs), lv["backup"]))
        for name, src in lv["lvs"].items():
            path = f"/dev/mapper/{temp.replace('-', '--')}-{name.replace('-', '--')}"
            wait_for(path)
            dst.dev[src] = os.path.realpath(path)
    run(["udevadm", "settle"], quiet=True)
    with src_api():
        def mkfs(cmd: list[str]) -> None:
            if run(["chroot", str(tools_root(SRC_MP)), "sh", "-c", f"command -v {cmd[0]}"], check=False, quiet=True).returncode:
                raise SystemExit(f"no {cmd[0]} in {SRC_MP}")
            in_src(cmd)
        for src, f in layout.fields.items():
            fs, dev = f.get("TYPE"), dst.dev[src]
            if fs in (None, "linux_raid_member", "crypto_LUKS", "LVM2_member", "zfs_member") or src in layout.raw:
                continue                    # nothing, or the arrays, volumes, groups and pool above and below, or raw
            if fs == "nilfs2":
                mkfs(["mkfs.nilfs2", "-q", "-f"] + (["-L", f["LABEL"]] if f.get("LABEL") else []) + [dev])
                mkfs(["nilfs-tune", "-U", f["UUID"], dev])
            elif fs == "swap":
                # The host's: swap's format is the same everywhere, and
                # busybox's mkswap (Alpine's) can't set the UUID.
                run(["mkswap", "-U", f["UUID"]] + (["-L", f["LABEL"]] if f.get("LABEL") else []) + [dev])
            elif fs == "jfs":
                mkfs(["mkfs.jfs", "-q"] + (["-L", f["LABEL"]] if f.get("LABEL") else []) + [dev])
                mkfs(["jfs_tune", "-U", f["UUID"], dev])
            elif sc and (cmd := snapcore_mkfs_cmd(src, f, dev)):
                run(cmd)
            elif (kde or gn) and (cmd := kdelinux_mkfs_cmd(src, f, dev)):
                run(cmd)
            elif th and (cmd := tinyhat_mkfs_cmd(src, f, dev)):
                run(cmd)
            elif steamos(SRC_MP) and (cmd := steamos_mkfs_cmd(src, f, dev)):
                run(cmd)
            elif deepin(SRC_MP) and (cmd := snapcore_mkfs_cmd(src, f, dev)):
                run(cmd)                # mkfs.vfat isn't in the base deployment; ext4 with src's features
            elif cmd := mkfs_cmd(src, f, dev):
                mkfs(cmd)
            else:
                raise SystemExit(f"don't know how to recreate {fs}")
            if fs == "btrfs":
                btrfs_check(src, dev)
    if layout.zfs:
        recreate_pool(layout.zfs, dst)
    subvols, default_subvol = layout.btrfs_subvolumes()

    # Mount like src: each mount's device carries over.  A ZFS root first
    # (Ubuntu's is canmount=noauto), then the datasets that mount by
    # themselves, parents first.
    if layout.zfs:
        z = layout.zfs
        root_ds = next(m["SOURCE"] for m in layout.mounts if Path(m["TARGET"]) == SRC_MP)
        # check=False: zpool create mounted the pool's own dataset already,
        # where it is canmount=on.
        run(["zfs", "mount", DST_POOL_TEMP + root_ds[len(z["temp"]):]], check=False)
        for ds in sorted(z["datasets"], key=lambda d: z["info"][d].get("mountpoint", "")):
            i = z["info"][ds]
            if ds != root_ds and i["type"] == "filesystem" and i.get("canmount") == "on" \
                    and i.get("mountpoint", "none").startswith("/"):
                run(["zfs", "mount", DST_POOL_TEMP + ds[len(z["temp"]):]], check=False)
    for m in layout.mounts:
        target = DST_MP / os.path.relpath(m["TARGET"], SRC_MP)
        if m["FSTYPE"] == "zfs":
            continue
        if (sc or th) and m["FSTYPE"] == "tmpfs" and Path(m["TARGET"]) == SRC_MP:
            # Ubuntu Core, Tiny Hat: vm-mount's tmpfs at the top, a tmpfs here too, with the mount
            # points (the restore gives them src's metadata).
            DST_MP.mkdir(parents=True, exist_ok=True)
            run(["mount", "-t", "tmpfs", "-o", "mode=0755,size=1m", f"{DST_NAME}-{'snapcore' if sc else 'tinyhat'}",
                 str(DST_MP)])
            for d in SNAPCORE_DIRS if sc else TINYHAT_DIRS:
                (DST_MP / d).mkdir(parents=True)
            continue
        dev = dst.dev[os.path.realpath(m["SOURCE"].split("[")[0])]
        if m["FSTYPE"] == "btrfs" and subvols and not (kde or gn):
            top = Path(f"/mnt/{PREFIX}-btrfs-top{SUFFIX}")
            top.mkdir(exist_ok=True)
            run(["mount", "-t", "btrfs", "-o", "subvolid=5", dev, str(top)])
            try:
                at = bind_point(tools_root(SRC_MP))
                run(["mount", "--bind", str(top), str(tools_root(SRC_MP) / at)])
                try:
                    with src_api():
                        for sv in subvols:
                            # A subvolume inside another (Fedora's root/var/
                            # lib/portables) needs the directories above it;
                            # the restore gives them their metadata.
                            (top / sv).parent.mkdir(parents=True, exist_ok=True)
                            in_src(["btrfs", "subvolume", "create", f"/{at}/{sv}"])
                        if default_subvol:
                            in_src(["btrfs", "subvolume", "set-default", f"/{at}/{default_subvol}"])
                finally:
                    run(["umount", str(tools_root(SRC_MP) / at)], check=False)
            finally:
                run(["umount", str(top)], check=False)
            subvols = []
        opts = [o for o in m["OPTIONS"].split(",") if o.startswith("subvol=")]
        # btrfs's compression, as the guest mounts it (vm-mount didn't):
        # a restore without it may not fit.
        if m["FSTYPE"] == "btrfs":
            rel = os.path.relpath(m["TARGET"], SRC_MP)
            opts += [o for o in layout.fstab.get("/" if rel == "." else "/" + rel, []) if o.startswith("compress")]
            if steamos(SRC_MP):
                opts.append("compress-force=zstd")
        if kde and m["FSTYPE"] == "btrfs":
            opts.append(KDELINUX_COMPRESS)
        if m["FSTYPE"] == "xfs":
            opts.append("nouuid")    # src, with the same UUID, is mounted too
        target.mkdir(parents=True, exist_ok=True)
        # The type explicitly: right after mkfs, mount can't always probe it.
        run(["mount", "-t", m["FSTYPE"]] + (["-o", ",".join(opts)] if opts else []) + [dev, str(target)])
        if th and m["FSTYPE"] == "xfs":
            # Tiny Hat: TINYHAT has 25 MiB free, under the 32 MiB (8192 blocks) XFS holds back on a
            # read-write mount (its reserved block pool), so not even a cp of its files fits a
            # remade one: the pool goes for this mount (it isn't kept on disk; the guest mounts
            # TINYHAT read-only, where XFS holds none back).
            run(["xfs_io", "-x", "-c", "resblks 0", str(target)])
        if (kde or gn) and m["FSTYPE"] == "btrfs":
            for sv in subvols:                  # the top level is what is mounted
                (target / sv).parent.mkdir(parents=True, exist_ok=True)
                run(["btrfs", "subvolume", "create", str(target / sv)])
            subvols = []
        # Some guests' mkfs.nilfs2 (Zorin's) leaves an empty /.nilfs in the
        # new file system, which the original, made by another one, hasn't:
        # not the restore's, so not in the comparison.
        stray = target / ".nilfs"
        if m["FSTYPE"] == "nilfs2" and not os.path.lexists(Path(m["TARGET"]) / ".nilfs") \
                and stray.is_file() and not stray.is_symlink() and stray.stat().st_size == 0:
            stray.unlink()


def recreate_pool(z: dict, dst: Dst) -> None:
    """The pool, its vdevs on dst's devices, and its datasets: their local
    properties, their encryption (with the key src's were unlocked with,
    their keylocation as the original's once made), and its volumes' data,
    copied."""
    info = z["info"]

    def enc(ds: str, flag: str = "-o") -> list[str]:
        """Options for creating ds: its encryption, if it is an encryption
        root, or off, where its parent's is on and its own isn't."""
        i, o = info[ds], {}
        if i["encryption"] != "off" and i["encryptionroot"] == ds:
            o = {"encryption": i["encryption"], "keyformat": i["keyformat"], "keylocation": f"file://{z['key']}"}
            if i["keyformat"] == "passphrase":
                o["pbkdf2iters"] = i["pbkdf2iters"]
        elif i["encryption"] == "off" and info.get(ds.rsplit("/", 1)[0], i)["encryption"] != "off":
            o = {"encryption": "off"}
        return [a for k, v in o.items() for a in (flag, f"{k}={v}")]

    def name(ds: str) -> str:
        return DST_POOL_TEMP + ds[len(z["temp"]):]

    def created(ds: str, flag: str = "-o") -> list[str]:
        """normalization, utf8only and casesensitivity, which only creation
        sets, where ds's differ from its parent's (all of them, for the
        pool's own)."""
        parent = info.get(ds.rsplit("/", 1)[0]) if "/" in ds else None
        return [a for k in ("normalization", "utf8only", "casesensitivity")
                if info[ds]["type"] == "filesystem" and info[ds].get(k, "-") != "-"
                and (parent is None or parent.get(k) != info[ds][k])
                for a in (flag, f"{k}={info[ds][k]}")]

    cmd = ["zpool", "create", "-f", "-d", "-R", str(DST_MP), "-t", DST_POOL_TEMP]
    cmd += [a for feat in z["features"] for a in ("-o", f"{feat}=enabled")]
    cmd += [a for k, v in z["pool_props"].items() for a in ("-o", f"{k}={v}")]
    cmd += [a for k, v in z["props"][z["temp"]].items() for a in ("-O", f"{k}={v}")]
    cmd += enc(z["temp"], "-O") + created(z["temp"], "-O")
    vdevs = [a if a.startswith(("mirror", "raidz", "draid")) else dst.dev[a] for v in z["vdevs"] for a in v]
    run(cmd + [z["name"]] + vdevs)
    dst.pool = True
    for ds in z["datasets"][1:]:
        props = [a for k, v in z["props"][ds].items() for a in ("-o", f"{k}={v}")]
        if info[ds]["type"] == "volume":
            props = ["-V", info[ds]["volsize"], "-b", info[ds]["volblocksize"]] + props
        else:
            # Mounted below, parents first, once all are made.
            props = ["-u"] + props
        run(["zfs", "create"] + enc(ds) + created(ds) + props + [name(ds)])
    for ds in z["datasets"]:
        if info[ds]["type"] == "volume":
            wait_for(f"/dev/zvol/{name(ds)}")
            run(["dd", f"if=/dev/zvol/{ds}", f"of=/dev/zvol/{name(ds)}", "bs=1M", "status=none", "conv=fsync"])
        if info[ds]["encryption"] != "off" and info[ds]["encryptionroot"] == ds:
            run(["zfs", "set", f"keylocation={info[ds]['keylocation']}", name(ds)])


def retarget_zfs_boot(layout: Layout) -> None:
    """What a ZFS root's restore must do once its files are back: the
    restored /etc/zfs/zpool.cache, and the initramfs's copy of it, name the
    original pool's GUID, which the new pool hasn't, so dracut's
    zfs-import-cache.service imports nothing ("Cannot get properties of
    rpool: no such pool available"), and zfs-import-scan.service runs only
    without a cache file.  So: the new pool's cache file, and the initramfs
    rebuilt with it, by the restored system's own tool."""
    cache = DST_MP / "etc/zfs/zpool.cache"
    if not layout.zfs or not cache.is_file():
        return
    tmp = Path(f"/run/{DST_NAME}-zpool.cache")
    tmp.unlink(missing_ok=True)
    run(["zpool", "set", f"cachefile={tmp}", DST_POOL_TEMP])
    for _ in range(10):                        # ZFS writes it a moment later
        if tmp.exists() and tmp.stat().st_size:
            break
        time.sleep(1)
    else:
        raise SystemExit(f"ZFS wrote no {tmp} for {DST_POOL_TEMP}")
    shutil.copyfile(tmp, cache)
    run(["zpool", "set", "cachefile=none", DST_POOL_TEMP])
    tmp.unlink()
    with src_api(DST_MP):
        for cmd in (["update-initramfs", "-u", "-k", "all"], ["dracut", "--force", "--regenerate-all"],
                    ["mkinitcpio", "-P"]):
            if run(["chroot", str(DST_MP), "sh", "-c", f"command -v {cmd[0]}"], check=False, quiet=True).returncode == 0:
                in_src(cmd, DST_MP)
                break
        else:
            raise SystemExit("no initramfs tool in the restored system")


def unmount_dst(dst: Dst) -> None:
    run(["umount", "-R", str(DST_MP)], check=False)
    if dst.pool:
        # Never detach the disks under a pool still imported: its next I/O
        # fails, the pool suspends, and everything touching ZFS on the host
        # hangs with it.  A busy export gets a few more tries, then -f; if
        # the pool is still there, the disks stay attached and the run ends.
        for attempt in range(4):
            if run(["zpool", "list", "-H", "-o", "name", DST_POOL_TEMP], check=False, quiet=True).returncode:
                break                       # exported (or never imported)
            if attempt:
                time.sleep(5)
                run(["umount", "-R", str(DST_MP)], check=False, quiet=True)
            run(["zpool", "export"] + (["-f"] if attempt == 3 else []) + [DST_POOL_TEMP], check=False)
        else:
            if run(["zpool", "list", "-H", "-o", "name", DST_POOL_TEMP], check=False, quiet=True).returncode == 0:
                raise SystemExit(f"zpool export {DST_POOL_TEMP} failed: its disks ({', '.join(dst.disks)}) "
                                 "are left attached; export the pool, then qemu-nbd -d them")
    # The volume groups get src's metadata back, names and UUIDs, which the
    # guest's fstab and initramfs know them by; src's own are seen by none
    # of these commands.  vgcfgrestore finds src's LVs, active by those
    # UUIDs, and asks whether to go on: --force --yes, as it writes dst's
    # metadata only, and src's devices stay as they are.
    for temp, vg, pvs, backup in reversed(dst.vgs):
        opts = LVM_OPTS + ["--devices", pvs]
        for cmd in (["vgchange", "-q"] + opts + ["-a", "n", temp],
                    ["vgcfgrestore", "-q", "--force", "--yes"] + opts + ["-f", str(backup), vg]):
            r = run(cmd, check=False, stdin=subprocess.DEVNULL)
            if r.returncode:
                print(f"  failed ({r.returncode}): {(r.stderr or r.stdout).strip()[-2000:]}", flush=True)
                break
    for name in reversed(dst.luks):
        run(["cryptsetup", "close", name], check=False)
    for md in reversed(dst.md):
        run(["mdadm", "--stop", md], check=False)
    for d in dst.disks:
        detach(d)


# --- The archivers ------------------------------------------------------------------

def restic_exe(tool: str) -> str:
    if tool == "restic":
        return "restic"
    if "RESTIC_BKO" in os.environ:
        return os.environ["RESTIC_BKO"]
    builds = sorted((WORK_BASE / "restic" / "dist").glob("restic-backotter-*-linux-amd64"),
                    key=lambda p: p.stat().st_mtime)
    if not builds:
        raise SystemExit("no restic-bko build: set RESTIC_BKO, or run build-backotter.sh")
    return str(builds[-1])


def rustic_exe() -> str:
    if "RUSTIC_BKO" in os.environ:
        return os.environ["RUSTIC_BKO"]
    # musl since 2026-11-02 (a static glibc build dies dlopening NSS for an
    # owner with no name); the newest of either.
    dist = WORK_BASE / "rustic" / "dist"
    builds = sorted([*dist.glob("rustic-backotter-*-x86_64-unknown-linux-musl"),
                     *dist.glob("rustic-backotter-*-x86_64-unknown-linux-gnu")],
                    key=lambda p: p.stat().st_mtime)
    if not builds:
        raise SystemExit("no rustic-bko build: set RUSTIC_BKO, or run build-backotter.sh")
    return str(builds[-1])


# Back up with one of BackOtter's two programs, restore with the other.
CROSS = {"restic-to-rustic": ("restic-bko", "rustic-bko"),
         "rustic-to-restic": ("rustic-bko", "restic-bko")}


def glob_escape(path: str) -> str:
    """path as a glob pattern matching itself (restic's, rustic's)."""
    return re.sub(r"([][*?\\])", r"\\\1", path)


def backup(tool: str, work: Path, excludes: list[str]) -> None:
    """tool's backup of SRC_MP into work/tool, without excludes (absolute
    paths below SRC_MP, and what is below them)."""
    repo = work / tool
    tool = CROSS.get(tool, (tool, tool))[0]
    rel = [os.path.relpath(e, SRC_MP) for e in excludes]
    shutil.rmtree(repo, ignore_errors=True)
    env = dict(os.environ, RESTIC_PASSWORD=PASSWORD, RUSTIC_PASSWORD=PASSWORD, BORG_PASSPHRASE=PASSWORD)
    if tool in ("restic", "restic-bko"):
        run([restic_exe(tool), "-r", str(repo), "init", "-q"], env=env)
        # BackOtter's flags: the real atime (--with-atime; the forks keep
        # stock's default, the mtime as the atime).  Stock restic as stock.
        run([restic_exe(tool), "-r", str(repo), "backup", "-q"]
            + (["--with-atime"] if tool == "restic-bko" else [])
            + [a for e in excludes for a in ("--exclude", glob_escape(e))] + [str(SRC_MP)], env=env)
    elif tool == "rustic-bko":
        # BackOtter's flags: the real atime (rustic-bko keeps stock rustic's
        # default, the mtime as the atime).
        rustic = [rustic_exe(), "-r", str(repo), "--no-progress", "--no-cache"]
        run(rustic + ["init"], env=env)
        run(rustic + ["backup", "--set-atime", "yes"]
            + [a for e in excludes for a in ("--glob", "!" + glob_escape(e))]
            + [str(SRC_MP)], env=env)
    elif tool == "borg":
        run(["borg", "init", "-e", "repokey-blake2", str(repo)], env=env)
        run(["borg", "create", "--numeric-ids", "-C", "zstd,3"]
            + [a for r in rel for a in ("--exclude", f"pp:{r}")] + [f"{repo}::backup", "."], env=env, cwd=SRC_MP)
    elif tool == "dar":
        repo.mkdir()
        run(["dar", "-c", str(repo / "backup"), "-R", str(SRC_MP), "-zgzip:6", "-Q", "-q", "-w"]
            + [a for r in rel for a in ("-P", r)])
    elif tool == "bsdtar":
        # pax format, with ACLs, every xattr and the inode flags (bsdtar's
        # "fflags"); it crosses into /boot and the other mounts, as borg does.
        repo.mkdir()
        run(["bsdtar", "-c", "-f", str(repo / "backup.tar.zst"), "--zstd", "--format", "pax",
             "--numeric-owner", "--acls", "--xattrs", "--fflags"]
            # ^: anchored, or it would leave out each path ending so.
            + [a for r in rel for a in ("--exclude", glob_escape(f"^./{r}"))] + ["-C", str(SRC_MP), "."])


def restore(tool: str, work: Path) -> None:
    repo = work / tool
    tool = CROSS.get(tool, (tool, tool))[1]
    env = dict(os.environ, RESTIC_PASSWORD=PASSWORD, RUSTIC_PASSWORD=PASSWORD, BORG_PASSPHRASE=PASSWORD)
    if tool == "restic":
        run([restic_exe(tool), "-r", str(repo), "restore", "-q", "--sparse",
             f"latest:{SRC_MP}", "--target", str(DST_MP)], env=env)
    elif tool == "restic-bko":
        # No --sparse: BackOtter's restic makes holes in the files that had
        # them, and allocates the rest (swap files, preallocated files).
        run([restic_exe(tool), "-r", str(repo), "restore", "-q",
             f"latest:{SRC_MP}", "--target", str(DST_MP)], env=env)
    elif tool == "rustic-bko":
        # BackOtter's defaults: holes where there were holes.  Its flags:
        # numeric ids (--numeric-id; rustic-bko maps names by default, as
        # stock rustic does).
        run([rustic_exe(), "-r", str(repo), "--no-progress", "--no-cache", "restore", "--numeric-id",
             f"latest:{SRC_MP}", str(DST_MP)], env=env)
    elif tool == "borg":
        run(["borg", "extract", "--numeric-ids", "--sparse", f"{repo}::backup"], env=env, cwd=DST_MP)
    elif tool == "dar":
        run(["dar", "-x", str(repo / "backup"), "-R", str(DST_MP), "-Q", "-q", "-w"])
    elif tool == "bsdtar":
        # -S makes holes of runs of zeros, as restic's and borg's --sparse do.
        run(["bsdtar", "-x", "-f", str(repo / "backup.tar.zst"), "-p", "--same-owner",
             "--numeric-owner", "--acls", "--xattrs", "--fflags", "-S", "-C", str(DST_MP)])


def size(path: Path) -> int:
    return int(out(["du", "-sb", str(path)]).split()[0])


# --- Booting -------------------------------------------------------------------------

def port_free(port: str) -> bool:
    import socket
    with socket.socket() as s:
        # As QEMU binds its forwarded port: the last boot test's closed SSH
        # connections linger in TIME_WAIT for a minute, but don't stop QEMU.
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind(("127.0.0.1", int(port)))
            return True
        except OSError:
            return False


def io_stall_s() -> float:
    """How long, in all, the host's tasks have all been stalled on I/O at
    once (PSI's io "full" total), in seconds; 0 without PSI."""
    try:
        for line in Path("/proc/pressure/io").read_text().splitlines():
            if line.startswith("full "):
                return int(line.rpartition("total=")[2]) / 1e6
    except (OSError, ValueError):
        pass
    return 0.0


# What the guest booted with: bios, uefi, or uefi+secure-boot.
FIRMWARE_PROBE = ("if [ -d /sys/firmware/efi ]; then "
                  "sb=$(od -An -tu1 /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c"
                  " 2>/dev/null | awk '{print $NF}'); "
                  "if [ \"$sb\" = 1 ]; then echo uefi+secure-boot; else echo uefi; fi; "
                  "else echo bios; fi")
ANSI = re.compile(rb"\x1b\[[0-9;?]*[A-Za-z]")
# A passphrase prompt on the serial console: Ubuntu's ZFS keystore's, or
# cryptsetup-initramfs's.
PROMPT = re.compile(rb"(?i)enter passphrase|please unlock disk [^\n]*:\s*$|geli passphrase for \S+\s*$")


class VM:
    """A guest booted from images by vm-run (with its writes in RAM, unless
    ram is False), its serial console logged to log, its disk passphrase
    typed where it asks for one; stopped on leaving the with block."""

    def __init__(self, images: list[Path], cfg: GuestConfig, hardware: list[str], log: Path, ram: bool = True):
        self.images, self.cfg, self.log = images, cfg, log
        self.cmd = [str(TESTVM / "vm-run")] + (["--ram"] if ram else []) + hardware
        self.cmd += [a for d in images[1:] for a in ("--disk", str(d))]
        self.monitor = log.with_name(log.name + ".monitor")
        self.ssh_cmd = self.ssh_with(SSH_CONNECT_TIMEOUT)
        self.up = False
        self.typer = None

    def __enter__(self) -> VM:
        if not port_free(SSH_PORT):
            raise SystemExit(f"port {SSH_PORT} is taken (a test VM left running?)")
        # A restored disk's qemu-nbd may still be letting go of it (after
        # JFS, for one); vm-run can't open a locked image, and would quietly
        # give up.
        for image in self.images:
            for _ in range(30):
                if run(["qemu-img", "info", str(image)], check=False, quiet=True).returncode == 0:
                    break
                time.sleep(1)
        # A "keyfile" guest boots as an unencrypted one would: nothing to type.
        cmd, console = list(self.cmd), self.cfg.key_kind in ("zfs", "console")
        if not console:
            cmd += ["--serial-log", str(self.log)]
        cmd.append(str(self.images[0]))
        if self.cfg.key_kind == "luks":
            self.monitor.unlink(missing_ok=True)
            cmd += ["--", "-monitor", f"unix:{self.monitor},server,nowait"]
        # Its own process group, so that stopping it stops QEMU too, and a VM
        # left running can't hold SSH_PORT against the next boot test.  Its
        # overlays (--ram) beside the log, on disk: in /dev/shm, the host's
        # other VMs' overlays can leave no room.
        ram_dir = self.log.parent
        self.overlays = lambda: set(ram_dir.glob("vm-run.*.qcow2"))
        self.overlays_before = self.overlays()
        self.proc = subprocess.Popen(cmd, env=dict(os.environ, SSH_PORT=SSH_PORT, RAM_DIR=str(ram_dir)),
                                     start_new_session=True,
                                     stdin=subprocess.PIPE if console else subprocess.DEVNULL,
                                     stdout=subprocess.PIPE if console else subprocess.DEVNULL,
                                     stderr=open(self.log.with_name(self.log.stem + ".vm-run.log"), "w"))
        if console:
            threading.Thread(target=self._console, daemon=True).start()
        if self.cfg.key_kind == "luks":
            # Nothing tells when Plymouth's prompt is up: typed every 30 s
            # until SSH answers (at a login prompt, it does no harm).
            self.typer = subprocess.Popen(["python3", str(TESTVM / "omarchy/type-luks-passphrase.py"),
                                           str(self.monitor), str(self.cfg.key),
                                           *[str(d) for d in range(25, 300, 30)]],
                                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return self

    def _console(self) -> None:
        """The serial console, into the log, with the passphrase typed at
        each prompt for it."""
        buf, last = b"", 0.0
        with open(self.log, "wb") as log:
            while chunk := self.proc.stdout.read1(4096):
                log.write(chunk)
                log.flush()
                buf = (buf + ANSI.sub(b"", chunk))[-4096:]
                if PROMPT.search(buf) and time.monotonic() - last > 5:
                    time.sleep(1)
                    try:
                        self.proc.stdin.write(self.cfg.passphrase() + b"\r")
                        self.proc.stdin.flush()
                    except OSError:
                        return
                    buf, last = b"", time.monotonic()

    def wait_ssh(self, timeout: float) -> bool:
        """Whether SSH answers within timeout seconds, plus the time the
        host spent stalled on I/O meanwhile (a loaded host's guest gets
        nowhere then), up to 3 x timeout in all."""
        start, stall0 = time.monotonic(), io_stall_s()
        self.io_stall = 0.0
        while self.proc.poll() is None:
            self.io_stall = io_stall_s() - stall0
            if time.monotonic() >= start + min(timeout + self.io_stall, 3 * timeout):
                break
            # 5 s tries while it boots (a try made before the guest's network
            # is up waits out its whole ConnectTimeout), the full one after
            # the first minute (SSH_CONNECT_TIMEOUT).
            cmd = self.ssh_with("5") if time.monotonic() < start + 60 else self.ssh_cmd
            if run(cmd + ["true"], check=False, quiet=True).returncode == 0:
                self.up = True
                break
            time.sleep(3)
        if self.typer and self.typer.poll() is None:
            self.typer.terminate()
        return self.up

    def ssh_with(self, connect_timeout: str) -> list[str]:
        """ssh to the guest as root, waiting CONNECT_TIMEOUT seconds for its banner."""
        return ["ssh", "-q", "-i", str(self.cfg.dir / "id_ed25519"), "-p", SSH_PORT, "-o", "BatchMode=yes",
                "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
                "-o", f"ConnectTimeout={connect_timeout}", "root@127.0.0.1"]

    def ssh(self, command: str, input: str | None = None, timeout: float = 600) -> subprocess.CompletedProcess:
        return run(self.ssh_cmd + [command], check=False, quiet=True, input=input, timeout=timeout)

    def put(self, path: Path, dest: str) -> None:
        """Copy path to dest in the guest (over ssh with cat: no scp needed)."""
        r = run(self.ssh_cmd + [f"cat >{shlex.quote(dest)} && chmod +x {shlex.quote(dest)}"],
                check=False, quiet=True, input=path.read_text())
        if r.returncode:
            raise SystemExit(f"copying {path} into the guest failed: {r.stderr.strip()}")

    def __exit__(self, *exc):
        try:
            if self.up and self.proc.poll() is None:
                self.ssh("sync; poweroff", timeout=60)
                self.proc.wait(timeout=120)
        except subprocess.TimeoutExpired:
            pass
        finally:
            if self.typer and self.typer.poll() is None:
                self.typer.terminate()
            if self.proc.poll() is None:
                os.killpg(self.proc.pid, signal.SIGTERM)
                try:
                    self.proc.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    os.killpg(self.proc.pid, signal.SIGKILL)
                    self.proc.wait()
            # Killed, vm-run can't remove its overlays (QEMU blocked on a
            # stalled disk outlasts the 20 s); this run's only.
            for o in self.overlays() - self.overlays_before:
                o.unlink(missing_ok=True)


def boot_state(text: str) -> dict:
    """boot-state.sh's report, as a dict."""
    st: dict = {"init": "?", "state": "?", "failed_units": [], "services": {}}
    for line in text.splitlines():
        key, _, rest = line.partition(" ")
        if key in ("init", "state"):
            st[key] = rest
        elif key == "failed":
            st["failed_units"].append(rest)
        elif key == "service":
            name, _, s = rest.rpartition(" ")
            st["services"][name] = s
    return st


def restore_hardware(cfg: GuestConfig, hardware: list[str], results: dict) -> list[str]:
    """HARDWARE for a restore's boot: a new machine's, but Ubuntu Core's with LUKS2 volumes
    (uc24-fde), whose kept headers boot only on the same machine (its own variables and TPM,
    copies of them): on a new one run mode loops, by design (docs/design/ubuntu-core.md).  GNOME
    OS's sealed root (gnomeos51-tpm) likewise: on a new machine's TPM it asks for the recovery
    key, which nothing types (docs/design/gnome-os.md)."""
    if (results.get("snapcore") or {}).get("same_machine") or (results.get("gnomeos") or {}).get("same_machine"):
        return cfg.source_hardware(hardware)
    return hardware


def boot(images: list[Path], cfg: GuestConfig, hardware: list[str], log: Path) -> dict:
    """Boot images (writes in RAM) and say how they came up: whether SSH
    answered, boot-state.sh's report, and the firmware.  Without SSH, a
    second boot, from the same disks (their writes were in RAM): a host
    stalled on its disk can hold a guest up for minutes.  "attempts" says
    how many it took, "io_stall_s" how long the host was stalled meanwhile;
    the first attempt's console is kept in LOG.try1."""
    for attempt in (1, 2):
        result = {"ssh": False, "attempts": attempt}
        try:
            with VM(images, cfg, hardware, log) as vm:
                if vm.wait_ssh(420 if cfg.key else 240):
                    result["ssh"] = True
                    r = vm.ssh("sh -s", input=BOOT_STATE.read_text(), timeout=400)
                    result.update(boot_state(r.stdout))
                    # On sh's stdin too: DragonFly root's login shell, csh, can't parse it.
                    result["firmware"] = vm.ssh("sh -s", input=FIRMWARE_PROBE, timeout=30).stdout.strip()
                result["io_stall_s"] = round(vm.io_stall)
        except subprocess.TimeoutExpired:
            pass
        if result["ssh"] or attempt == 2:
            return result
        print(f"   no ssh (host stalled on I/O {result.get('io_stall_s', '?')} s); booting again", flush=True)
        for f in (log, log.with_name(log.stem + ".vm-run.log")):
            if f.exists():
                f.replace(f.with_name(f.name + ".try1"))
    return result


def new_failures(b: dict, original: dict) -> list[str] | None:
    """What went wrong in a restore's boot b and not in the original's: its
    failed units that the original's aren't, its services in another state
    than the original's, and its still starting.  None if it didn't boot."""
    if not b.get("ssh"):
        return None
    new = [u for u in b.get("failed_units", []) if u not in original.get("failed_units", [])]
    for name, s in original.get("services", {}).items():
        mine = b.get("services", {}).get(name, "absent")
        if mine != s and name not in new:
            new.append(f"{name} ({s}, now {mine})")
    if b.get("state") == "starting" and original.get("state") != "starting":
        new.append("still starting")
    return new


def torture_in_guest(images: list[Path], cfg: GuestConfig, hardware: list[str], log: Path) -> dict:
    """torture.sh run by the guest itself, booted from images (src: its
    writes kept there), for a guest whose file systems this host can't
    mount read-write; acl and attr installed first where it has apt and
    lacks them.  Returns torture.sh's skips, and the guest's own view of its
    ZFS pools' features (this host may not know them all)."""
    with VM(images, cfg, hardware, log, ram=False) as vm:
        if not vm.wait_ssh(420 if cfg.key else 240):
            raise SystemExit(f"src didn't come up for torture.sh in the guest (console: {log})")
        r = vm.ssh("command -v apt-get >/dev/null || exit 0; command -v setfacl >/dev/null && "
                   "command -v setfattr >/dev/null && exit 0; "
                   "DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends acl attr")
        if r.returncode:
            print(f"  installing acl and attr in the guest failed: {r.stderr.strip()[-500:]}", flush=True)
        vm.put(HERE / "torture.sh", "/root/torture.sh")
        r = vm.ssh("bash /root/torture.sh / && rm /root/torture.sh && sync")
        if r.returncode:
            raise SystemExit(f"torture.sh in the guest failed: {r.stderr.strip()[-1500:]}")
        features = vm.ssh("command -v zpool >/dev/null && zpool get -H -o name,property,value all", timeout=60).stdout
    return {"skipped": [line for line in r.stderr.splitlines() if "skipped" in line],
            "zfs_features": sorted({line.split("\t")[1] for line in features.splitlines()
                                    if "\tfeature@" in line and line.split("\t")[2] in ("enabled", "active")})}


# --- One guest ----------------------------------------------------------------------

def skip_aliases(layout: Layout) -> list[str]:
    """fsmeta.py's options leaving out what the backups leave out (the
    second view of a btrfs subvolume, see btrfs_aliases()): below its
    mounts' directories, which the mounts hide where they are mounted, it
    shows the ones only mkdir made in a restore."""
    return [a for p in layout.aliases for a in ("--skip", os.path.relpath(p, SRC_MP))]


def work_dir(guest: str, parent: Path = COMPARE_DIR) -> Path:
    return parent / guest


def restored_stem(work: Path, tool: str) -> Path:
    """Where TOOL's restored disks go: the work directory, or COMPARE_DISKS_DIR's."""
    return (DISKS_DIR / work.name if DISKS_DIR else work) / f"restored-{tool}"


def save_from_ram(guest: str) -> None:
    """A run in RAM_DIR: its results, diffs and logs to COMPARE_DIR, whatever
    the run's outcome, and the rest (disks, repositories) dropped."""
    ram, disk = work_dir(guest, RUN_DIR), work_dir(guest)
    if not IN_RAM or not ram.is_dir():
        return
    disk.mkdir(parents=True, exist_ok=True)
    for f in ram.iterdir():
        if f.is_file() and f.suffix != ".qcow2":
            shutil.copy2(f, disk / f.name)
    for d in (ram, DISKS_DIR / ram.name) if DISKS_DIR else (ram,):
        shutil.rmtree(d, ignore_errors=True)
        try:
            d.parent.rmdir()                    # the run's own, once empty
        except OSError:
            pass


def compare_guest(guest: str, tools: list[str]) -> dict:
    cfg = GuestConfig(VMS / guest)
    bases = [cfg.base] + cfg.disks
    work = work_dir(guest, RUN_DIR)
    if IN_RAM:
        shutil.rmtree(work, ignore_errors=True)    # a dead run's
        if DISKS_DIR:
            shutil.rmtree(DISKS_DIR / work.name, ignore_errors=True)
    work.mkdir(parents=True, exist_ok=True)
    if DISKS_DIR:
        (DISKS_DIR / work.name).mkdir(parents=True, exist_ok=True)
    fsmeta = [sys.executable, "-I", str(HERE / "fsmeta.py")]
    results = {"guest": guest, "tools": {},
               "started": time.strftime("%Y-%m-%d %H:%M:%S"),
               # Which disks this run tested: an earlier run's results are
               # kept below only if it tested the same ones.
               "base": [{"path": str(b), "size": b.stat().st_size, "mtime": int(b.stat().st_mtime)}
                        for b in bases]}
    if GROW_GIB:
        results["grown_gib"] = GROW_GIB

    print(f"== {guest}: test files", flush=True)
    srcs = disk_images(work / "src", len(bases))
    for src, base in zip(srcs, bases):
        src.unlink(missing_ok=True)
        run(["qemu-img", "create", "-q", "-f", "qcow2", "-b", str(base), "-F", "qcow2", str(src)])
    try:
        state = vm_mount(srcs, SRC_MP, ro=False, key=cfg.key)
    except subprocess.CalledProcessError:
        # Only where a read-only mount works (a pool with features this
        # host's OpenZFS lacks, an md superblock it can't assemble): any
        # other failure stays one.
        vm_umount(SRC_MP)
        vm_mount(srcs, SRC_MP, ro=True, key=cfg.key)
        vm_umount(SRC_MP)
        print(f"== {guest}: this host can't mount it read-write; torture.sh in the guest", flush=True)
        # Without vm-run-options, by BIOS: the layout isn't known yet.
        t = torture_in_guest(srcs, cfg, cfg.source_hardware(cfg.hardware({})), work / "torture-serial.log")
        results["torture_skipped"], results["torture_in_guest"] = t["skipped"], True
        guest_features = t["zfs_features"]
    else:
        try:
            r = run([str(HERE / "torture.sh"), str(torture_root(SRC_MP))])
            results["torture_skipped"] = [l for l in r.stderr.splitlines() if "skipped" in l]
            if raw_partitions([p for d in state_disks(state) for p in partitions(d)]):
                # Where the raw images are bound for the backup, as bko-holt's staging step
                # makes it on the running system (mkdir -p): src is read-only then.
                (SRC_MP / RAWPART_DIR).mkdir(parents=True, exist_ok=True)
        finally:
            vm_umount(SRC_MP)
        guest_features = []
    # Let the nbd devices from that mount be released before attaching again.
    run(["udevadm", "settle"], quiet=True)
    time.sleep(2)

    state = vm_mount(srcs, SRC_MP, ro=True, key=cfg.key)
    try:
        layout = Layout(state, cfg.key, work)
        if any(f.get("TYPE") == "bcachefs" for f in layout.fields.values()):
            raise SystemExit(f"{guest} has bcachefs, which compare.py can't recreate: src must stay "
                             "mounted for its own mkfs, and the kernel mounts no two bcachefs with "
                             "one UUID; bko-holt's HoltTest covers it")
        results["layout"] = {p: f.get("TYPE") for p, f in layout.fields.items()}
        if snapcore(SRC_MP):
            # Ubuntu Core; with LUKS2 volumes (kept headers), its restores boot as the same machine.
            results["snapcore"] = {"same_machine": bool(layout.luks)}
        if gnomeos(SRC_MP):
            # GNOME OS; with its LUKS2 root (kept header, sealed to the TPM), likewise.
            results["gnomeos"] = {"same_machine": bool(layout.luks)}
        if layout.raw:
            results["rawpart"] = stage_rawparts(layout, work / "rawpart-src")
        if layout.aliases:
            results["not_backed_up"] = [os.path.relpath(a, SRC_MP) for a in layout.aliases]
        if layout.zfs and guest_features:
            results["zfs_features_not_recreated"] = sorted(set(guest_features) - set(layout.zfs["features"]))
        hardware = cfg.hardware(results["layout"])
        if layout.raw:
            bind_rawpart(work / "rawpart-src", SRC_MP, ro=True)
        run(fsmeta + ["record", str(SRC_MP), str(work / "before.json")] + skip_aliases(layout))
        # (KDE Linux's and GNOME OS's nested subvolumes are under the one mount, so not -x there:
        # the raw images' bind is counted then.)
        top = kdelinux(SRC_MP) or gnomeos(SRC_MP)
        results["source_bytes"] = int(out(["du", "-sb" if top else "-sbx", str(SRC_MP)]).split()[0]) + sum(
            0 if top else
            int(out(["du", "-sbx", m["TARGET"]]).split()[0]) for m in layout.mounts[1:])
    finally:
        vm_umount(SRC_MP)
    run(["udevadm", "settle"], quiet=True)
    time.sleep(2)
    print(f"== {guest}: booting the original (src)", flush=True)
    results["original_boot"] = boot(srcs, cfg, cfg.source_hardware(hardware), work / "boot-original.log")
    print(f"   {results['original_boot']}", flush=True)

    state = vm_mount(srcs, SRC_MP, ro=True, key=cfg.key)
    try:
        layout = Layout(state, cfg.key, work)
        if layout.raw:
            bind_rawpart(work / "rawpart-src", SRC_MP, ro=True)
        def backup_one(tool: str) -> None:
            print(f"== {guest}: {tool} backup", flush=True)
            t = time.monotonic()
            backup(tool, work, layout.aliases)
            results["tools"][tool] = {"backup_s": round(time.monotonic() - t, 1),
                                      "backup_bytes": size(work / tool), "run": results["started"]}
        def restore_and_boot(tool: str) -> None:
            print(f"== {guest}: {tool} restore", flush=True)
            res = results["tools"][tool]
            dsts = disk_images(restored_stem(work, tool), len(srcs))
            for d, src in zip(dsts, srcs):
                d.unlink(missing_ok=True)
                vsize = json.loads(out(["qemu-img", "info", "--output=json", str(src)]))["virtual-size"] + (GROW_GIB << 30)
                run(["qemu-img", "create", "-q", "-f", "qcow2", str(d), str(vsize)])
            dst = Dst(dsts)
            try:
                recreate(layout, dst, cfg)
                # Restoring into a DST_MP that isn't the new disk would write
                # onto the host's own filesystem.
                if run(["mountpoint", "-q", str(DST_MP)], check=False, quiet=True).returncode != 0:
                    raise SystemExit(f"{DST_MP} is not mounted after recreating the layout")
                # The raw images are restored into a directory of the run's own bound there, not
                # into the restored root (which bko-holt load's restore leaves them out of).
                raw_stage = work / f"rawpart-{tool}"
                if layout.raw:
                    shutil.rmtree(raw_stage, ignore_errors=True)
                    raw_stage.mkdir(mode=0o700)
                    (DST_MP / RAWPART_DIR).mkdir(parents=True, exist_ok=True)
                    bind_rawpart(raw_stage, DST_MP, ro=False)
                t = time.monotonic()
                try:
                    restore(tool, work)
                    res["restore_ok"] = True
                except subprocess.CalledProcessError as e:
                    res["restore_ok"] = False
                    res["restore_error"] = (e.stderr or e.stdout or "")[-1500:]
                res["restore_s"] = round(time.monotonic() - t, 1)
                remount_noatime(DST_MP)
                run(fsmeta + ["record", str(DST_MP), str(work / f"after-{tool}.json")] + skip_aliases(layout))
                r = run(fsmeta + ["compare", str(work / "before.json"), str(work / f"after-{tool}.json"),
                                  "--json", str(work / f"diff-{tool}.json")], check=False)
                print(r.stdout, flush=True)
                res["diff"] = json.loads((work / f"diff-{tool}.json").read_text())["differences"]
                if layout.raw:
                    res["rawpart"] = restore_rawparts(layout, dst, raw_stage, results["rawpart"])
                    print(f"   raw partitions: {', '.join(f'{k}: {v}' for k, v in res['rawpart'].items())}", flush=True)
                    run(["umount", str(DST_MP / RAWPART_DIR)])
                    shutil.rmtree(DST_MP / RAWPART_DIR.split("/")[0])
                    shutil.rmtree(raw_stage, ignore_errors=True)
                # Its failure is this restore's boot's, not the run's.
                try:
                    retarget_zfs_boot(layout)
                except (subprocess.CalledProcessError, SystemExit) as e:
                    res["retarget_error"] = str(e)[-1500:]
                    print(f"   retarget_zfs_boot failed: {res['retarget_error']}", flush=True)
                if steamos(DST_MP):
                    steamos_read_only(DST_MP)
            finally:
                unmount_dst(dst)
            if DISCARD:
                shutil.rmtree(work / tool, ignore_errors=True)
            print(f"== {guest}: booting the {tool} restore", flush=True)
            res["boot"] = boot(dsts, cfg, restore_hardware(cfg, hardware, results), work / f"boot-{tool}.log")
            res["boot"]["new_failures"] = new_failures(res["boot"], results["original_boot"])
            print(f"   {res['boot']}", flush=True)
            if DISCARD:
                for d in dsts:
                    d.unlink(missing_ok=True)
        # One direction at a time, backed up, restored and booted: one
        # repository at once (and, with COMPARE_DISCARD, one restored
        # disk), where all four backups first would hold four.
        for tool in tools:
            backup_one(tool)
            restore_and_boot(tool)
        results["coverage"] = json.loads((work / f"diff-{tools[0]}.json").read_text())["coverage"]
    finally:
        vm_umount(SRC_MP)
    # Keep an earlier run's results for the tools this run left out, so one
    # tool can be rerun alone (torture.sh makes the same files each time) --
    # if that run tested the same disks: a rebuilt guest's are another test.
    old = work_dir(guest) / "results.json"
    if old.exists():
        prev = json.loads(old.read_text())
        earlier = {t: v for t, v in prev.get("tools", {}).items() if t not in tools}
        if earlier and prev.get("base") == results["base"]:
            for v in earlier.values():
                v.setdefault("run", prev.get("started", "?"))
            results["tools"] = earlier | results["tools"]
        elif earlier:
            print(f"== {guest}: dropping an earlier run's results for {', '.join(earlier)}: "
                  "it tested other disks (or didn't say which)", flush=True)
    (work / "results.json").write_text(json.dumps(results, indent=1))
    return results


def boot_only(guest: str, tools: list[str]) -> dict:
    """Boot the disks a previous run restored, and update its results; the
    original too, if that run didn't (or src is all that is asked for)."""
    cfg = GuestConfig(VMS / guest)
    work = work_dir(guest)
    r = json.loads((work / "results.json").read_text())
    n = 1 + len(cfg.disks)
    hardware = cfg.hardware(r["layout"])
    tools = tools or list(r["tools"])
    if "original_boot" not in r or "src" in tools:
        print(f"== {guest}: booting the original (src)", flush=True)
        r["original_boot"] = boot(disk_images(work / "src", n), cfg, cfg.source_hardware(hardware),
                                  work / "boot-original.log")
        print(f"   {r['original_boot']}", flush=True)
    for tool in tools:
        if tool == "src":
            continue
        if tool not in r["tools"]:
            raise SystemExit(f"the earlier run of {guest} restored no {tool}")
        print(f"== {guest}: booting the {tool} restore", flush=True)
        b = r["tools"][tool]["boot"] = boot(disk_images(restored_stem(work, tool), n), cfg,
                                             restore_hardware(cfg, hardware, r), work / f"boot-{tool}.log")
        b["new_failures"] = new_failures(b, r["original_boot"])
        print(f"   {b}", flush=True)
    (work / "results.json").write_text(json.dumps(r, indent=1))
    return r


def remove_mount_points() -> None:
    """COMPARE_NAME's mount points, where nothing is mounted on them any
    more (rmdir removes only empty directories)."""
    for d in (SRC_MP, DST_MP,
              Path(f"/mnt/{PREFIX}-btrfs-top{SUFFIX}"), Path(f"/mnt/{DST_NAME}-keystore")):
        if d.is_dir() and not os.path.ismount(d):
            try:
                d.rmdir()
            except OSError:
                pass


def main() -> int:
    if os.geteuid() != 0:
        raise SystemExit("must run as root")
    args = sys.argv[1:]
    only_boot = False
    while args and args[0].startswith("--"):
        if args[0] == "--boot-only":
            only_boot, args = True, args[1:]
        else:
            raise SystemExit(__doc__)
    if not args:
        raise SystemExit(__doc__)
    guest, tools = args[0], args[1:] or ([] if only_boot else ["restic", "borg", "dar", "bsdtar"])
    for m in (SRC_MP, DST_MP):
        m.mkdir(parents=True, exist_ok=True)
    try:
        r = boot_only(guest, tools) if only_boot else compare_guest(guest, tools)
    finally:
        if not only_boot:
            save_from_ram(guest)
        if NAME:
            remove_mount_points()
    o = r.get("original_boot", {})
    print(f"\noriginal boot: {o.get('state', 'no ssh') if o.get('ssh') else 'no ssh'} ({o.get('init', '?')})"
          + (f", failed: {', '.join(o['failed_units'])}" if o.get("failed_units") else ""))
    if r.get("zfs_features_not_recreated"):
        print(f"ZFS features this host couldn't give the restored pool: {', '.join(r['zfs_features_not_recreated'])}")
    print(f"\n{'tool':16} {'backup':>8} {'size':>9} {'restore':>8}  {'boot':9} {'new in boot':24} differences")
    notes = []
    for tool, t in r["tools"].items():
        diffs = ", ".join(f"{k} {v['count']}" for k, v in t.get("diff", {}).items()) or "none"
        b = t.get("boot", {})
        new = b.get("new_failures")
        new = "-" if new is None else ", ".join(new) or "none"
        name = tool
        if t.get("run") != r.get("started"):
            name += "*"
            notes.append(f"{tool}: from an earlier run ({t.get('run', '?')})")
        if b.get("attempts", 1) > 1:
            notes.append(f"{tool}: booted again after no ssh (host stalled on I/O {b.get('io_stall_s', '?')} s)")
        if t.get("rawpart"):
            wrong = {k: v for k, v in t["rawpart"].items() if v not in ("same", "zeros")}
            notes.append(f"{tool}: raw partitions " + (", ".join(f"{k}: {v}" for k, v in wrong.items()) if wrong
                                                        else f"all {len(t['rawpart'])} as the source's (empty slots zeros)"))
        print(f"{name:16} {t['backup_s']:7}s {t['backup_bytes'] / 2**20:7.0f}MB {t.get('restore_s', 0):7}s  "
              f"{b.get('state', '?') if b.get('ssh') else 'no ssh':9} {new:24} {diffs}")
    if o.get("attempts", 1) > 1:
        notes.append(f"original: booted again after no ssh (host stalled on I/O {o.get('io_stall_s', '?')} s)")
    for n in notes:
        print(f"  {n}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
