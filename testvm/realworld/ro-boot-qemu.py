#!/usr/bin/env python3
"""Measure what booting the Linux stick writes to a machine's internal disk.

Usage: ro-boot-qemu.py TEST_IMG WORK_DIR [--port N] [--modes uefi,bios] [--reuse-seed]

TEST_IMG is an image from "make-img.sh --test" (serial console by default); a
copy of it with an SSH key on it (stick/add-ssh-key.sh) is the stick, a USB
disk, each boot writing to a fresh overlay.  Everything is written in WORK_DIR.

Seed (skipped with --reuse-seed when WORK_DIR/seed.raw is there): a blank
2 GiB raw file is partitioned on the host and attached as an NVMe disk (serial
BKOZOO); the stick boots, and as root over SSH builds a "zoo" on it, every
member checked:
  p1 ext4, its journal needing recovery (shut down with FS_IOC_SHUTDOWN)
  p2 XFS, its log needing replay (the same)
  p3 swap
  p4+p5 md RAID1 (1.2, no bitmap), safe_mode_delay 0: "active" at the crash,
      an ext4 inside, mounted
  p6 LVM PV, VG bkozoo active, an ext4 LV shut down as p1
  p7 btrfs, commit=3600, a file fsync'ed: log_root set, mounted at the crash
  p8+p9 bcache backing + cache, writeback with dirty data (if make-bcache)
  p10 an exported ZFS pool (if zpool)
then crashes without syncing: sysrq "b" under -no-reboot (sysrq "o" would run
the kernel's reboot notifiers, and md's marks every array clean).  The disk is
kept as seed.raw, its partitions and what each holds in seed.json.

Each mode (uefi: OVMF; bios: SeaBIOS boots the USB stick by bootindex) boots
the stick with a copy of seed.raw, waits for SSH (the stick's shell is up),
saves the state of md/LVM/swap/bcache/ZFS and the kernel's lines in
state-MODE.txt, waits 60 s more, and powers off.  The copy is hashed (sha256,
whole disk and each partition's byte range, host side) before, at the shell,
60 s later and after the power-off, and compared 4 KiB block by block with
seed.raw.  Results in results.txt; exits 0 only if nothing changed in any mode.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
ADD_KEY = os.path.join(REPO, "stick", "add-ssh-key.sh")
OVMF = "/usr/share/OVMF"
CODE = "OVMF_CODE_4M.fd"
VARS = "OVMF_VARS_4M.fd"
SFDISK = shutil.which("sfdisk") or "/usr/sbin/sfdisk"
SSH_OPTS = ["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
            "-o", "ConnectTimeout=5", "-o", "LogLevel=ERROR"]
MIB = 1 << 20
DISK = 2 << 30
# The zoo's partitions: number, size in MiB, sfdisk type, name, what it holds.
LAYOUT = [
    (1, 128, "L", "zoo-ext4", "ext4, journal needing recovery"),
    (2, 320, "L", "zoo-xfs", "XFS, log needing replay"),
    (3, 64, "S", "zoo-swap", "swap"),
    (4, 128, "R", "zoo-md-a", "md RAID1 member 1 (active at crash, ext4 inside)"),
    (5, 128, "R", "zoo-md-b", "md RAID1 member 2"),
    (6, 160, "V", "zoo-lvm", "LVM PV, VG bkozoo, ext4 LV needing recovery"),
    (7, 256, "L", "zoo-btrfs", "btrfs, mounted at crash, log_root set"),
    (8, 192, "L", "zoo-bcache-b", "bcache backing (writeback, dirty)"),
    (9, 96, "L", "zoo-bcache-c", "bcache cache"),
    (10, 128, "L", "zoo-zfs", "ZFS pool bkozoopool, exported"),
]
# What every seed step runs first: the zoo disk by its serial, and helpers.
PRELUDE = r"""
set -Eeuo pipefail
export PATH=$PATH:/usr/sbin:/sbin
d=/dev/$(lsblk -dno NAME,SERIAL | awk '$2 == "BKOZOO" { print $1 }')
[ -b "$d" ] || { echo "no disk with serial BKOZOO"; exit 9; }
trap 'echo "--- failed at line $LINENO; dmesg:"; dmesg | tail -n 15; echo "--- /proc/filesystems:" $(cut -f2 /proc/filesystems)' ERR
P=${d}p
# Some files, synced, then more, not: there is something in the journal.
fill() { head -c 4M /dev/urandom >"$1/synced.bin"; sync -f "$1/synced.bin"
         mkdir -p "$1/dir"; for i in $(seq 1 200); do echo "$i" >"$1/dir/f$i"; done
         head -c 1M /dev/urandom >"$1/late.bin"; }
# FS_IOC_SHUTDOWN with LOGFLUSH (ext4 and XFS share it): the journal is
# written, the fs stops, and umount leaves it dirty.
down() { xfs_io -x -c 'shutdown -f' "$1" 2>/dev/null ||
         python3 -c 'import fcntl,os,struct,sys; fcntl.ioctl(os.open(sys.argv[1], os.O_RDONLY), 0x8004587d, struct.pack("I", 1))' "$1"; }
"""
STEPS = [
    ("p1", False, r"""
mkfs.ext4 -q -F -L ZOOEXT4 ${P}1
mkdir -p /mnt/z1
mount ${P}1 /mnt/z1
fill /mnt/z1
down /mnt/z1
umount /mnt/z1
dumpe2fs -h ${P}1 2>/dev/null | grep -i '^Filesystem features'
dumpe2fs -h ${P}1 2>/dev/null | grep -q needs_recovery && echo VERIFIED needs_recovery
"""),
    ("p2", False, r"""
mkfs.xfs -q -f -L ZOOXFS ${P}2
# The live system's mount doesn't load xfs by itself (seen 2026-12-05).
modprobe xfs
mkdir -p /mnt/z2
mount ${P}2 /mnt/z2
fill /mnt/z2
down /mnt/z2
umount /mnt/z2
xfs_repair -n ${P}2 >/run/z2-repair 2>&1 || echo "xfs_repair -n exit $?"
cat /run/z2-repair
grep -q 'metadata changes in a log' /run/z2-repair && echo VERIFIED dirty log
"""),
    ("p3", False, r"""
mkswap -L ZOOSWAP ${P}3
blkid -o value -s TYPE ${P}3 | grep -qx swap && echo VERIFIED swap
"""),
    ("p6", False, r"""
pvcreate -ff -y ${P}6
vgcreate bkozoo ${P}6
lvcreate -y -n zoolv -l 100%FREE bkozoo
udevadm settle
mkfs.ext4 -q -F -L ZOOLVM /dev/bkozoo/zoolv
mkdir -p /mnt/z6
mount /dev/bkozoo/zoolv /mnt/z6
fill /mnt/z6
down /mnt/z6
umount /mnt/z6
vgs; lvs
dumpe2fs -h /dev/bkozoo/zoolv 2>/dev/null | grep -q needs_recovery && lvs --noheadings -o lv_active bkozoo/zoolv | grep -q active \
    && echo VERIFIED needs_recovery, VG active
"""),
    ("p4", False, r"""
mdadm --create /dev/md/zoo --run --assume-clean --metadata=1.2 --level=1 --raid-devices=2 --bitmap=none --name=zoo ${P}4 ${P}5 </dev/null
udevadm settle
md=$(basename "$(readlink -f /dev/md/zoo)")
echo 0 >/sys/block/$md/md/safe_mode_delay
mkfs.ext4 -q -F -L ZOOMD /dev/$md
mkdir -p /mnt/z4
mount /dev/$md /mnt/z4
fill /mnt/z4
cat /proc/mdstat; mdadm --detail /dev/$md
s=$(cat /sys/block/$md/md/array_state); echo "array_state $s"
[ "$s" = active ] && echo VERIFIED array active
"""),
    ("p8", True, r"""
command -v make-bcache >/dev/null || { echo "SKIP: no make-bcache on the stick"; exit 0; }
modprobe bcache
# 64 KiB buckets: the kernel wants >= 1024 of them, and p9 is 96 MiB.
make-bcache --writeback --bucket 64k -B ${P}8 -C ${P}9
udevadm settle; sleep 2
# udev may have registered either or neither: both by hand (EBUSY if done),
# then the backing device attached to the cache set.
echo ${P}9 >/sys/fs/bcache/register 2>/dev/null || true
echo ${P}8 >/sys/fs/bcache/register 2>/dev/null || true
udevadm settle; sleep 1
cset=$(ls /sys/fs/bcache | grep -E '^[0-9a-f-]{36}$' | head -n 1)
grep -qx 'no cache' /sys/block/bcache0/bcache/state && echo "$cset" >/sys/block/bcache0/bcache/attach
echo writeback >/sys/block/bcache0/bcache/cache_mode
echo 0 >/sys/block/bcache0/bcache/writeback_running
dd if=/dev/urandom of=/dev/bcache0 bs=1M count=16 oflag=direct status=none
cat /sys/block/bcache0/bcache/state /sys/block/bcache0/bcache/dirty_data
[ "$(cat /sys/block/bcache0/bcache/dirty_data)" != 0.0k ] && echo VERIFIED dirty data
"""),
    ("p10", True, r"""
command -v zpool >/dev/null || { echo "SKIP: no zpool on the stick"; exit 0; }
modprobe zfs
zpool create -f -o ashift=12 -O mountpoint=/mnt/z10 bkozoopool ${P}10
head -c 2M /dev/urandom >/mnt/z10/data.bin
zpool export bkozoopool
zpool import >/run/z10 2>&1 || true; cat /run/z10
grep -q bkozoopool /run/z10 && echo VERIFIED exported
"""),
    # Last: any sync after it would commit the transaction and clear log_root.
    ("p7", False, r"""
mkfs.btrfs -q -f -L ZOOBTRFS ${P}7
mkdir -p /mnt/z7
mount -o commit=3600 ${P}7 /mnt/z7
head -c 4M /dev/urandom >/mnt/z7/synced.bin; btrfs filesystem sync /mnt/z7
for i in $(seq 1 50); do echo "$i" >/mnt/z7/f$i; done
head -c 1M /dev/urandom >/mnt/z7/fsynced.bin
python3 -c 'import os,sys; os.fsync(os.open(sys.argv[1], os.O_RDWR))' /mnt/z7/fsynced.bin
lr=$(dd if=${P}7 bs=4096 skip=16 count=1 iflag=direct status=none | python3 -c 'import struct,sys; print(struct.unpack_from("<Q", sys.stdin.buffer.read(), 96)[0])')
echo "log_root $lr"
[ "$lr" != 0 ] && echo VERIFIED log_root set
"""),
]
STATE = r"""
export PATH=$PATH:/usr/sbin:/sbin
for c in 'cat /proc/mdstat' 'swapon --show' 'lsblk -o NAME,FSTYPE,MOUNTPOINTS,RO' 'dmsetup ls' 'ls /sys/fs/bcache' \
         'zpool list 2>&1' 'findmnt -l' \
         "journalctl -k -b | grep -iE 'EXT4-fs|XFS|BTRFS|md/raid|md[0-9]|bcache|recovery|resync'" \
         "systemctl list-units --all --state=active --no-legend | grep -iE 'swap|md|lvm|bcache|zfs|scrub|trim|pstore'" \
         'cat /sys/block/md*/md/array_state /sys/block/md*/md/sync_action 2>&1' 'mdadm --detail --scan 2>&1' \
         'cat /sys/block/bcache*/bcache/state /sys/block/bcache*/bcache/dirty_data 2>&1' 'vgs 2>&1; lvs 2>&1' \
         "journalctl -b --no-pager | grep -iE 'mdadm|lvm|vgchange|bcache|swap|e2scrub|fstrim|xfs_scrub|recovery|resync' | grep -v sshd" \
         'systemctl list-timers --all --no-pager' 'cat /proc/cmdline' 'uptime'; do
    echo "### $c"; bash -c "$c"; echo
done
"""


def log(msg: str) -> None:
    print(time.strftime("%H:%M:%S ") + msg, flush=True)


class VM:
    running: list["VM"] = []

    def __init__(self, a: argparse.Namespace, name: str, disks: list[list[str]], uefi: bool = True,
                 vars_file: str | None = None, extra: list[str] | None = None):
        self.a, self.name, self.port = a, name, a.port
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", "4096",
               "-display", "none", "-serial", "stdio", "-monitor", "none", "-machine", "q35"]
        if uefi:
            cmd += ["-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={OVMF}/{CODE}",
                    "-drive", f"if=pflash,format=raw,unit=1,file={vars_file}"]
        cmd += ["-device", "qemu-xhci,id=usb"]
        for d in disks:
            cmd += d
        cmd += extra or []
        cmd += ["-netdev", f"user,id=n,hostfwd=tcp:127.0.0.1:{self.port}-:22", "-device", "virtio-net-pci,netdev=n"]
        log(f"== boot {name}: {' '.join(cmd)}")
        self.console = open(f"{a.work}/console-{name}.log", "ab")
        self.proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        VM.running.append(self)
        threading.Thread(target=self._drain, daemon=True).start()

    def _drain(self) -> None:
        while chunk := os.read(self.proc.stdout.fileno(), 65536):
            self.console.write(chunk)
            self.console.flush()

    def ssh(self, command: str, timeout: int = 300, check: bool = False) -> subprocess.CompletedProcess:
        # QEMU's user networking accepts before sshd is up: timeout matters.
        r = subprocess.run(["timeout", str(timeout), "ssh", *SSH_OPTS, "-i", self.a.key, "-p", str(self.port),
                            "backotter@127.0.0.1", command], capture_output=True, text=True, input="")
        with open(f"{self.a.work}/ssh-{self.name}.log", "a") as f:
            f.write(f"$ {command}\n{r.stdout}{r.stderr}[exit {r.returncode}]\n")
        if check and r.returncode != 0:
            raise RuntimeError(f"{self.name}: {command}: exit {r.returncode}\n{r.stdout[-2000:]}{r.stderr[-2000:]}")
        return r

    def root(self, command: str, timeout: int = 300, check: bool = False) -> subprocess.CompletedProcess:
        return self.ssh("sudo bash -c " + sh_quote(command), timeout, check=check)

    def wait_ssh(self, timeout: int = 420) -> bool:
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if self.proc.poll() is not None:
                return False
            if self.ssh("true", 15).returncode == 0:
                return True
            time.sleep(5)
        return False

    def wait_exit(self, timeout: int) -> bool:
        try:
            self.proc.wait(timeout=timeout)
            return True
        except subprocess.TimeoutExpired:
            return False

    def stop(self, timeout: int = 180) -> bool:
        """Powers off; True if the guest went by itself."""
        clean = True
        if self.proc.poll() is None:
            self.root("systemctl poweroff", 20)
            clean = self.wait_exit(timeout)
            self.kill()
        self.console.close()
        return clean

    def kill(self) -> None:
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()


def sh_quote(s: str) -> str:
    return "'" + s.replace("'", "'\\''") + "'"


def qimg(*args: str) -> None:
    subprocess.run(["qemu-img", *args], check=True, capture_output=True)


def overlay(path: str, backing: str) -> str:
    if os.path.exists(path):
        os.remove(path)
    qimg("create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", os.path.abspath(backing), path)
    return path


def usb(path: str) -> list[str]:
    return ["-drive", f"if=none,id=stick,format=qcow2,file={path}",
            "-device", "usb-storage,bus=usb.0,drive=stick,serial=BKOSTICK,bootindex=1"]


def zoo_disk(path: str) -> list[str]:
    return ["-drive", f"if=none,id=zoo,format=raw,file={path}", "-device", "nvme,drive=zoo,serial=BKOZOO"]


class Results:
    def __init__(self, work: str):
        self.path = f"{work}/results.txt"
        self.fails: list[str] = []

    def line(self, text: str = "") -> None:
        log("  " + text)
        with open(self.path, "a") as f:
            f.write(text + "\n")

    def check(self, what: str, ok: bool) -> bool:
        self.line(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok:
            self.fails.append(what)
        return ok


# ---- Host-side reading of the raw file ----------------------------------------

def ranges(zoo: dict) -> list[tuple[str, int, int]]:
    """(name, offset, length) of every partition."""
    return [(f"p{p['n']}", p["offset"], p["length"]) for p in zoo["partitions"]]


def sha256(path: str, off: int = 0, length: int | None = None) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        f.seek(off)
        left = os.path.getsize(path) - off if length is None else length
        while left > 0:
            b = f.read(min(left, 4 * MIB))
            if not b:
                break
            h.update(b)
            left -= len(b)
    return h.hexdigest()


def rest_sha(path: str, zoo: dict) -> str:
    """The bytes outside every partition: GPTs and gaps."""
    h = hashlib.sha256()
    pos = 0
    with open(path, "rb") as f:
        for _, off, length in sorted(ranges(zoo), key=lambda r: r[1]) + [("end", os.path.getsize(path), 0)]:
            f.seek(pos)
            h.update(f.read(off - pos))
            pos = off + length
    return h.hexdigest()


def hashes(path: str, zoo: dict) -> dict[str, str]:
    h = {name: sha256(path, off, length) for name, off, length in ranges(zoo)}
    h["rest"] = rest_sha(path, zoo)
    h["disk"] = sha256(path)
    return h


def changed_blocks(a_path: str, b_path: str, off: int, length: int) -> list[int]:
    """Offsets (from off) of the 4 KiB blocks that differ."""
    out = []
    with open(a_path, "rb") as fa, open(b_path, "rb") as fb:
        fa.seek(off)
        fb.seek(off)
        pos = 0
        while pos < length:
            n = min(MIB, length - pos)
            x, y = fa.read(n), fb.read(n)
            if x != y:
                out += [pos + i for i in range(0, n, 4096) if x[i:i + 4096] != y[i:i + 4096]]
            pos += n
    return out


def spans(blocks: list[int]) -> str:
    """4 KiB blocks as byte ranges in KiB, the first few."""
    runs: list[list[int]] = []
    for b in blocks:
        if runs and runs[-1][1] == b:
            runs[-1][1] = b + 4096
        else:
            runs.append([b, b + 4096])
    s = ", ".join(f"{r[0] >> 10}-{r[1] >> 10}K" for r in runs[:6])
    return s + (f", ... ({len(runs)} runs)" if len(runs) > 6 else "")


def read_at(path: str, off: int, n: int) -> bytes:
    with open(path, "rb") as f:
        f.seek(off)
        return f.read(n)


def ext4_facts(path: str, off: int) -> str | None:
    sb = read_at(path, off + 1024, 1024)
    if struct.unpack_from("<H", sb, 0x38)[0] != 0xEF53:
        return None
    incompat = struct.unpack_from("<I", sb, 0x60)[0]
    mtime, wtime, mnt_count = struct.unpack_from("<IIH", sb, 0x2C)
    state = struct.unpack_from("<H", sb, 0x3A)[0]
    return (f"ext4 needs_recovery={int(bool(incompat & 4))} mnt_count={mnt_count} "
            f"mtime={mtime} wtime={wtime} state={state:#x}")


def facts(path: str, part: dict) -> str:
    """What the on-disk superblocks say, for the ones we can read here."""
    off = part["offset"]
    n = part["n"]
    try:
        if n in (1, 6):
            # p6: the LV starts at LVM's default 1 MiB pe_start.
            return ext4_facts(path, off + (MIB if n == 6 else 0)) or "no ext4 superblock"
        if n in (4, 5):
            sb = read_at(path, off + 4096, 256)
            if struct.unpack_from("<I", sb, 0)[0] != 0xA92B4EFC:
                return "no md superblock"
            data_off = struct.unpack_from("<Q", sb, 128)[0]
            events, resync = struct.unpack_from("<QQ", sb, 200)
            utime = struct.unpack_from("<Q", sb, 192)[0] & 0xFFFFFFFFFF
            inner = ext4_facts(path, off + data_off * 512) or "no ext4"
            return (f"md events={events} resync_offset={'clean(max)' if resync == 2 ** 64 - 1 else resync} "
                    f"utime={utime}; inside: {inner}")
        if n == 7:
            sb = read_at(path, off + 65536, 4096)
            if sb[64:72] != b"_BHRfS_M":
                return "no btrfs superblock"
            gen, = struct.unpack_from("<Q", sb, 72)
            log_root, = struct.unpack_from("<Q", sb, 96)
            return f"btrfs generation={gen} log_root={log_root}"
        if n == 2:
            sb = read_at(path, off, 512)
            return "xfs superblock" if sb[:4] == b"XFSB" else "no xfs superblock"
        if n == 3:
            sig = read_at(path, off + 4086, 10)
            return f"swap signature {sig!r}"
        if n == 8:
            sb = read_at(path, off + 4096 + 24, 16)
            return "bcache superblock" if sb == bytes.fromhex("c68573f64e1a45ca8265f57f48ba6d81") else "no bcache superblock"
    except (struct.error, OSError) as e:
        return f"unreadable: {e}"
    return ""


# ---- The seed -------------------------------------------------------------------

def make_stick(a: argparse.Namespace) -> None:
    w = a.work
    if os.path.exists(f"{w}/stick-base.qcow2"):
        return
    log("== making the stick")
    if not os.path.exists(a.key):
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", a.key], check=True)
    raw = f"{w}/stick.raw"
    subprocess.run(["cp", "--sparse=always", a.img, raw], check=True)
    subprocess.run([ADD_KEY, raw, a.key + ".pub"], check=True, capture_output=True)
    qimg("convert", "-O", "qcow2", raw, f"{w}/stick-base.qcow2")
    os.remove(raw)


def seed(a: argparse.Namespace, res: Results) -> bool:
    w = a.work
    raw = f"{w}/seed.raw"
    tmp = f"{w}/seed-making.raw"
    if os.path.exists(tmp):
        os.remove(tmp)
    with open(tmp, "wb") as f:
        f.truncate(DISK)
    # Partitioned on the host: the guest finds the partitions at boot.
    script = "label: gpt\n" + "".join(f"size={mib}MiB, type={t}, name={name}\n" for _, mib, t, name, _ in LAYOUT)
    subprocess.run([SFDISK, "-q", tmp], input=script, text=True, check=True, capture_output=True)
    sf = json.loads(subprocess.run([SFDISK, "-J", tmp], capture_output=True, text=True, check=True).stdout)
    pt = sf["partitiontable"]
    ss = pt.get("sectorsize", 512)
    zoo = {"disk_bytes": DISK, "sfdisk": sf, "partitions": []}
    for (n, mib, _, name, holds), p in zip(LAYOUT, pt["partitions"]):
        zoo["partitions"].append({"n": n, "name": name, "holds": holds, "offset": p["start"] * ss,
                                  "length": p["size"] * ss, "seeded": False, "note": ""})

    vm = VM(a, "seed", [usb(overlay(f"{w}/stick-seed.qcow2", f"{w}/stick-base.qcow2")), zoo_disk(tmp)],
            vars_file=fresh_vars(a, "seed"), extra=["-no-reboot"])
    ok = True
    try:
        if not res.check("seed: the stick boots and answers over SSH", vm.wait_ssh()):
            return False
        for key, optional, body in STEPS:
            r = vm.root(PRELUDE + body, 600)
            out = (r.stdout + r.stderr).strip()
            with open(f"{w}/seed.log", "a") as f:
                f.write(f"### {key} (exit {r.returncode})\n{out}\n\n")
            verified = [l for l in out.splitlines() if l.startswith("VERIFIED")]
            skipped = [l for l in out.splitlines() if l.startswith("SKIP")]
            members = [p for p in zoo["partitions"] if f"p{p['n']}" == key
                       or (key == "p4" and p["n"] == 5) or (key == "p8" and p["n"] == 9)]
            if skipped and optional:
                res.line(f"skip {key}: {skipped[0]}")
                for p in members:
                    p["holds"] = "nothing (seed skipped: " + skipped[0][6:] + ")"
                    p["note"] = skipped[0]
                continue
            good = r.returncode == 0 and bool(verified)
            res.check(f"seed {key}: {members[0]['holds']} ({'; '.join(verified) or 'exit ' + str(r.returncode)})", good)
            if not good:
                log(out[-3000:])
                if optional:
                    for p in members:
                        p["holds"] = "nothing usable (seed failed, see seed.log)"
                    continue
                ok = False
                break
            for p in members:
                p["seeded"] = True
                p["note"] = "; ".join(verified)
        if ok:
            # The crash: no sync, no reboot notifiers; -no-reboot makes QEMU exit.
            log("== crash (sysrq b)")
            vm.root("echo 1 >/proc/sys/kernel/sysrq; echo b >/proc/sysrq-trigger", 15)
            ok = res.check("seed: the guest was crashed and QEMU exited", vm.wait_exit(60))
    finally:
        vm.kill()
        vm.console.close()
    if not ok:
        return False
    for p in zoo["partitions"]:
        p["facts"] = facts(tmp, p)
        res.line(f"seed p{p['n']}: {p['facts']}")
    ok = all(c for c in (
        res.check("seed on disk: p1 ext4 needs_recovery=1", "needs_recovery=1" in zoo["partitions"][0]["facts"]),
        res.check("seed on disk: p4 md resync_offset=0 (active)", "resync_offset=0 " in zoo["partitions"][3]["facts"]),
        res.check("seed on disk: p6 LV ext4 needs_recovery=1", "needs_recovery=1" in zoo["partitions"][5]["facts"]),
        res.check("seed on disk: p7 btrfs log_root set", re.search(r"log_root=[1-9]", zoo["partitions"][6]["facts"]) is not None),
    ))
    os.rename(tmp, raw)
    with open(f"{w}/seed.json", "w") as f:
        json.dump(zoo, f, indent=2)
    os.remove(f"{w}/stick-seed.qcow2")
    return ok


def fresh_vars(a: argparse.Namespace, name: str) -> str:
    path = f"{a.work}/vars-{name}.fd"
    shutil.copy(f"{OVMF}/{VARS}", path)
    return path


# ---- A mode ---------------------------------------------------------------------

def run_mode(a: argparse.Namespace, res: Results, zoo: dict, mode: str) -> None:
    w = a.work
    seed_raw = f"{w}/seed.raw"
    disk = f"{w}/boot-{mode}.raw"
    subprocess.run(["cp", "--sparse=always", seed_raw, disk], check=True)
    h = {"before": hashes(disk, zoo)}
    seed_h = hashes(seed_raw, zoo)
    res.check(f"{mode}: the copy is the seed (sha256 {h['before']['disk'][:16]})", h["before"] == seed_h)
    uefi = mode == "uefi"
    vm = VM(a, mode, [usb(overlay(f"{w}/stick-{mode}.qcow2", f"{w}/stick-base.qcow2")), zoo_disk(disk)],
            uefi=uefi, vars_file=fresh_vars(a, mode) if uefi else None)
    clean = False
    try:
        t0 = time.monotonic()
        up = res.check(f"{mode}: the stick boots and answers over SSH", vm.wait_ssh())
        log(f"{mode}: SSH after {time.monotonic() - t0:.0f} s")
        if up:
            r = vm.root("test -d /sys/firmware/efi && echo firmware=EFI || echo firmware=BIOS", 30)
            res.check(f"{mode}: booted under {'EFI' if uefi else 'BIOS'}",
                      ("firmware=EFI" if uefi else "firmware=BIOS") in r.stdout)
            state = vm.root(STATE, 120)
            with open(f"{w}/state-{mode}.txt", "w") as f:
                f.write(f"#### at the shell (SSH up)\n{state.stdout}{state.stderr}\n")
            h["shell"] = hashes(disk, zoo)
            time.sleep(60)
            state = vm.root(STATE, 120)
            with open(f"{w}/state-{mode}.txt", "a") as f:
                f.write(f"#### 60 s later\n{state.stdout}{state.stderr}\n")
            h["shell+60s"] = hashes(disk, zoo)
        clean = vm.stop()
    finally:
        vm.kill()
    res.check(f"{mode}: powered off by itself", clean)
    h["off"] = hashes(disk, zoo)
    blocks = {name: changed_blocks(seed_raw, disk, off, length) for name, off, length in ranges(zoo)}
    after = {p["n"]: facts(disk, p) for p in zoo["partitions"]}
    os.remove(disk)
    os.remove(f"{w}/stick-{mode}.qcow2")

    res.line()
    res.line(f"== {mode}: sha256 before vs at the shell / 60 s later / after power-off; 4 KiB blocks changed at the end")
    points = [p for p in ("shell", "shell+60s", "off") if p in h]
    res.line(f"{'part':5} {'holds':52} " + " ".join(f"{p:>9}" for p in points) + "  changed")
    for p in zoo["partitions"]:
        name = f"p{p['n']}"
        cells = " ".join(f"{'same' if h[t][name] == h['before'][name] else 'CHANGED':>9}" for t in points)
        b = blocks[name]
        res.line(f"{name:5} {p['holds'][:52]:52} {cells}  {len(b)} ({spans(b)})" if b else
                 f"{name:5} {p['holds'][:52]:52} {cells}  0")
    for name, what in (("rest", "GPTs and gaps"), ("disk", "the whole disk")):
        cells = " ".join(f"{'same' if h[t][name] == h['before'][name] else 'CHANGED':>9}" for t in points)
        res.line(f"{name:5} {what:52} {cells}")
    res.line(f"-- {mode}: superblocks, seed -> after power-off")
    for p in zoo["partitions"]:
        if p.get("facts") or after[p["n"]]:
            res.line(f"p{p['n']}: {p.get('facts', '')}  ->  {after[p['n']]}")
    res.line(f"-- {mode}: console lines with recovery/replay/resync")
    with open(f"{w}/console-{mode}.log", "rb") as f:
        text = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", f.read().decode("utf-8", "replace")).replace("\r", "")
    for l in text.splitlines():
        if re.search(r"recover|replay|resync", l, re.I):
            res.line("   " + l.strip())
    res.line()
    for name in [f"p{p['n']}" for p in zoo["partitions"]] + ["rest", "disk"]:
        res.check(f"{mode}: {name} unchanged (sha256, every point)", all(h[t][name] == h["before"][name] for t in points))
    res.line()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("img")
    ap.add_argument("work")
    ap.add_argument("--port", type=int, default=2696)
    ap.add_argument("--modes", default="uefi,bios")
    ap.add_argument("--reuse-seed", action="store_true")
    a = ap.parse_args()
    a.img = os.path.abspath(a.img)
    a.work = os.path.abspath(a.work)
    os.makedirs(a.work, exist_ok=True)
    a.key = f"{a.work}/stick_key"
    modes = a.modes.split(",")
    if any(m not in ("uefi", "bios") for m in modes):
        sys.exit("--modes: uefi, bios")
    res = Results(a.work)
    res.line(f"#### ro-boot-qemu.py {time.strftime('%Y-%m-%d %H:%M:%S')} {os.path.basename(a.img)}")

    make_stick(a)
    if not (a.reuse_seed and os.path.exists(f"{a.work}/seed.raw") and os.path.exists(f"{a.work}/seed.json")):
        log("== seeding the zoo")
        if not seed(a, res):
            res.line("SEED FAILED: see seed.log and console-seed.log")
            return 2
    else:
        res.line("seed: reused")
    with open(f"{a.work}/seed.json") as f:
        zoo = json.load(f)
    for m in modes:
        run_mode(a, res, zoo, m)

    res.line("== result: " + ("nothing changed in any mode" if not res.fails else
                              f"{len(res.fails)} failures: " + "; ".join(res.fails)))
    return 1 if res.fails else 0


if __name__ == "__main__":
    # Started in the background, SIGINT is ignored: SIGTERM stops it, guests too.
    import signal
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        sys.exit(main())
    finally:
        # A crash mustn't leave a guest running.
        for v in VM.running:
            if v.proc.poll() is None:
                v.proc.kill()
