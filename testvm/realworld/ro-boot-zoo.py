#!/usr/bin/env python3
"""Measure what booting each rescue image writes to a machine's internal disks.

Usage: ro-boot-zoo.py WORK_DIR --img PLATFORM=TEST_IMG ... [--seed-imgs PLATFORM=IMG ...]
                      [--modes bios,uefi] [--reuse-seed DIR] [--only PLATFORM,...]
                      [--jobs N] [--port N] [--hotplug-only]

The non-Linux sibling of ro-boot-qemu.py (docs/design/ro-boot.md, "Other
images").  Everything is written in WORK_DIR.

The zoo: one 4 GiB GPT disk, NVMe serial BKOZOO, partitioned on the host
(sfdisk) and never booted as a whole, plus "usbzoo", a 256 MiB GPT disk with
one BFS partition on the stick's USB controller.  LAYOUT says what each
partition holds and which OS seeds it:
  p1-p10   Linux, exactly ro-boot-qemu.py's (its STEPS, over SSH as root)
  p11-p18  FreeBSD: UFS2 SU+J dirty (GPT attributes bootme+bootonce),
           an exported and an imported pool, GELI (init -b), gmirror, graid
  p19-p21  Haiku: BFS dirty+recorded, dirty, clean+recorded (and usbzoo p1)
  p22-p23  NetBSD RAIDframe RAID1, autoconfig, parity DIRTY
  p24      OpenBSD disklabel: softraid RAID1 (a, b), CRYPTO (d) + keydisk (e)
Each seeder boots its own test image (a fresh overlay) with its own copy of the
blank disk attached, builds its items, prints BKO-V (verified), BKO-SKIP or
BKO-FAIL lines, and is killed (SIGKILL: a power cut; Linux: sysrq b under
-no-reboot).  seed.raw is the blank disk with each partition's bytes from its
owner's copy; any byte a seeder wrote outside its own partitions is reported.
--reuse-seed DIR takes seed.raw[.zst], usbzoo.raw[.zst], seed.json (and
graid-*.raw[.zst]) from DIR instead.

Haiku: mount_server's record of mounted volumes is on the stick, so each Haiku
image first gets a prep boot (throwaway zoo overlays) that mounts p19, p21 and
usbzoo, shows the record and shuts down cleanly; its stick overlay is the base
of that image's measurement boots.  Haiku also gets the hot-plug case
(docs/design/ro-boot-other.md, "Tests" 3), one boot in the first of --modes
("bios" when it is one), reported as platform "haiku-hotplug": a fresh stick
boots with the zoo but without usbzoo; at the shell usbzoo (its overlay) is
plugged in as a USB stick through QMP (drive_add, device_add), and 60 s later
the guest says whether it saw it and whether it is mounted.  A mounted usbzoo
or any write fails it, as a write does any other boot.  --hotplug-only runs
just that case for Haiku (no prep boot, no measured boots).

Each PLATFORM=TEST_IMG and mode (bios, uefi; Linux: uefi only, the positive
control) boots as stick/boot-test.py boots that platform, with the zoo on a
qcow2 overlay over seed.raw and usbzoo on one over usbzoo.raw, reaches the
Shell, types read-only state commands, and powers off 60 s after the shell.
Overlays are mapped (qemu-img map: written extents) at the shell, 60 s later
and after power-off; then exported and compared with the seed: sha256 per
partition and of the rest, 4 KiB blocks, superblock facts.  results.txt;
exits 0 only if nothing changed for any platform but the Linux control.

The regression guard (docs/design/ro-boot-other.md, "Regression guard";
stick/zoo_guard.py) attaches this seed to every image boot test: the disk set
ro-boot-zoo in the image store, pinned in stick/ro-boot-zoo.pin.  Only a
change to LAYOUT or to a seeder needs a new seed.  Then, on Chopin (the only
publisher), under cmp-run.sh --reserve:
  1. ro-boot-zoo.py WORK --seed-only --img ... (every seeder's test image);
     check seed-*.log, then keep seed.raw, usbzoo.raw and seed.json.
  2. sha256sum seed.raw usbzoo.raw (the pin's provenance lines).
  3. In a new dir outside vms/: qemu-img convert -f raw -O qcow2 -c -o
     compression_type=zstd seed.raw zoo.qcow2 (and usbzoo.raw to
     usbzoo.qcow2); qemu-img compare each raw with its qcow2; write
     vm-run-options "--disk usbzoo.qcow2"; copy seed.json beside them.
  4. testvm/vm-store publish --from DIR --diskset --no-relink ro-boot-zoo,
     then testvm/vm-store push (--now outside its window).  publish prints
     "ro-boot-zoo VID".  A new seed is an i VID of its own; latest doesn't
     move to it by itself: add --set-latest.
  5. In stick/ro-boot-zoo.pin: vid VID and the two sha256 lines; commit it.
     The pin is an img-inputs.tsv tests input, so the next round boots every
     image with the new seed; boot-modes.sh's ensure fetches it on each host.
The mirror keeps one version per name (VM_STORE_KEEP), so once Bigfoot holds
the new one the old VID is pruned on Chopin, and an old pin then fails ensure
on a host that doesn't hold it already.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import hashlib
import importlib.util
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import threading
import time
import traceback

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))


def _load(name: str, path: str):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


rq = _load("ro_boot_qemu", os.path.join(HERE, "ro-boot-qemu.py"))
bt = _load("boot_test", os.path.join(REPO, "stick", "boot-test.py"))

MIB = 1 << 20
DISK = 4 << 30
USB_DISK = 256 * MIB
GRAID_DISK = 64 * MIB
SFDISK = shutil.which("sfdisk") or "/usr/sbin/sfdisk"
SEEDERS = ("linux", "freebsd", "haiku", "netbsd", "openbsd")
PLATFORMS = ("freebsd", "haiku", "netbsd", "openbsd", "dragonfly", "illumos", "linux")
T_FBSD = "516E7CB4-6ECF-11D6-8FF8-00022D09712B"       # freebsd
T_UFS = "516E7CB6-6ECF-11D6-8FF8-00022D09712B"        # freebsd-ufs
T_FZFS = "516E7CBA-6ECF-11D6-8FF8-00022D09712B"       # freebsd-zfs
T_BFS = "42465331-3BA3-10F1-802A-4861696B7521"        # Haiku BFS
T_RAIDF = "49F48DAA-B10E-11DC-B99B-0019D1879648"      # NetBSD RAIDframe
T_OBSD = "824CC7A0-36A8-11E3-890A-952519AD3F61"       # OpenBSD data
# FreeBSD sys/disk/gpt.h: GPT_ENT_ATTR_BOOTME (1 << 59), BOOTONCE (1 << 58), BOOTFAILED (1 << 57).
BOOTME_BOOTONCE = 'attrs="GUID:58,59"'

# n, MiB, sfdisk type, name, owner, kind (for facts()), what it holds, extra sfdisk fields
LAYOUT = [(n, mib, t, name, "linux", "linux", holds, "") for n, mib, t, name, holds in rq.LAYOUT] + [
    (11, 128, T_UFS, "zoo-fb-ufs", "freebsd", "ufs", "UFS2 SU+J, rw at crash (GPT bootme,bootonce)", BOOTME_BOOTONCE),
    (12, 128, T_FZFS, "zoo-fb-zexp", "freebsd", "zfs", "FreeBSD ZFS pool bkofbexp, exported", ""),
    (13, 128, T_FZFS, "zoo-fb-zlive", "freebsd", "zfs", "FreeBSD ZFS pool bkofblive, imported at crash", ""),
    (14, 64, T_FBSD, "zoo-fb-geli", "freebsd", "geli", "GELI (init -b), attached, UFS rw at crash", ""),
    (15, 64, T_FBSD, "zoo-fb-gm-a", "freebsd", "gmirror", "gmirror zoomirror comp 1, UFS rw at crash", ""),
    (16, 64, T_FBSD, "zoo-fb-gm-b", "freebsd", "gmirror", "gmirror zoomirror comp 2", ""),
    (17, 64, T_FBSD, "zoo-fb-graid-a", "freebsd", "graid", "graid RAID1 comp 1, UFS rw at crash", ""),
    (18, 64, T_FBSD, "zoo-fb-graid-b", "freebsd", "graid", "graid RAID1 comp 2", ""),
    (19, 128, T_BFS, "zoo-bfs19", "haiku", "bfs", "BFS zoobfs19, journal dirty, recorded", ""),
    (20, 64, T_BFS, "zoo-bfs20", "haiku", "bfs", "BFS zoobfs20, journal dirty, not recorded", ""),
    (21, 64, T_BFS, "zoo-bfs21", "haiku", "bfs", "BFS zoobfs21, clean, recorded", ""),
    (22, 64, T_RAIDF, "zoo-raidf-a", "netbsd", "raidframe", "RAIDframe raid0 RAID1 comp 1, autoconfig, DIRTY", ""),
    (23, 64, T_RAIDF, "zoo-raidf-b", "netbsd", "raidframe", "RAIDframe raid0 RAID1 comp 2", ""),
    (24, 256, T_OBSD, "zoo-obsd", "openbsd", "softraid", "OpenBSD label: softraid RAID1 a+b, CRYPTO d + keydisk e", ""),
]
LOCK = threading.Lock()


def log(msg: str) -> None:
    with LOCK:
        print(time.strftime("%H:%M:%S ") + f"[{threading.current_thread().name}] " + msg, flush=True)


def run(*cmd: str, **kw) -> subprocess.CompletedProcess:
    return subprocess.run(list(cmd), check=True, capture_output=True, text=True, **kw)


def clean_text(b: bytes) -> str:
    t = b.decode("utf-8", "replace")
    t = re.sub(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)", "", t)      # OSC (Linux's 3008)
    t = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", t)
    return t.replace("\r", "")


# ---- Host-side facts --------------------------------------------------------------

def read_at(path: str, off: int, n: int) -> bytes:
    with open(path, "rb") as f:
        f.seek(off)
        return f.read(n)


def ufs_facts(path: str, off: int) -> str | None:
    sb = read_at(path, off + 65536, 1376)
    if len(sb) < 1376 or struct.unpack_from("<i", sb, 1372)[0] != 0x19540119:
        return None
    return (f"ufs2 fs_clean={sb[209]} fs_old_flags={sb[211]:#x} fs_flags={struct.unpack_from('<i', sb, 1312)[0]:#x} "
            f"fs_time={struct.unpack_from('<q', sb, 1072)[0]}")


def nv_u64(buf: bytes, key: bytes) -> int | None:
    pad = b"\0" * (-len(key) % 4)
    pat = struct.pack(">I", len(key)) + key + pad + struct.pack(">II", 8, 1)
    i = buf.find(pat)
    return None if i < 0 else struct.unpack_from(">Q", buf, i + len(pat))[0]


def nv_str(buf: bytes, key: bytes) -> str | None:
    pad = b"\0" * (-len(key) % 4)
    pat = struct.pack(">I", len(key)) + key + pad + struct.pack(">II", 9, 1)
    i = buf.find(pat)
    if i < 0:
        return None
    n = struct.unpack_from(">I", buf, i + len(pat))[0]
    return buf[i + len(pat) + 4:i + len(pat) + 4 + n].decode(errors="replace")


def zfs_facts(path: str, off: int) -> str:
    lab = read_at(path, off + 16384, 114688)
    name = nv_str(lab, b"name")
    if name is None:
        return "no ZFS label"
    state = nv_u64(lab, b"state")
    st = {0: "ACTIVE", 1: "EXPORTED", 2: "DESTROYED"}.get(state, str(state))
    ub = read_at(path, off + 131072, 131072)
    best = 0
    for i in range(0, len(ub), 1024):
        if struct.unpack_from("<Q", ub, i)[0] == 0x00bab10c:
            best = max(best, struct.unpack_from("<Q", ub, i + 16)[0])
    return f"zfs pool={name} state={st} label_txg={nv_u64(lab, b'txg')} max_uberblock_txg={best}"


def last_sector(path: str, part: dict, back: int = 1) -> bytes:
    return read_at(path, part["offset"] + part["length"] - 512 * back, 512)


def facts(path: str, part: dict) -> str:
    """What the on-disk metadata says, for the kinds we read cheaply."""
    off, kind, n = part["offset"], part["kind"], part["n"]
    try:
        if kind == "linux":
            return zfs_facts(path, off) if n == 10 else rq.facts(path, part)
        if kind == "ufs":
            return ufs_facts(path, off) or "no UFS2 superblock"
        if kind == "zfs":
            return zfs_facts(path, off)
        if kind == "geli":
            s = last_sector(path, part)
            if not s.startswith(b"GEOM::ELI"):
                return "no GELI metadata"
            return f"geli version={struct.unpack_from('<I', s, 16)[0]} flags={struct.unpack_from('<I', s, 20)[0]:#x}"
        if kind == "gmirror":
            s = last_sector(path, part)
            if not s.startswith(b"GEOM::MIRROR"):
                return "no gmirror metadata"
            genid, syncid = struct.unpack_from("<II", s, 45)
            dflags = struct.unpack_from("<Q", s, 87)[0]
            inner = ufs_facts(path, off) or "" if n == 15 else ""
            return (f"gmirror name={s[20:36].rstrip(bytes(1)).decode(errors='replace')} genid={genid} syncid={syncid} "
                    f"dflags={dflags:#x}{' (DIRTY)' if dflags & 1 else ''}" + (f"; inside: {inner}" if inner else ""))
        if kind == "graid":
            out = []
            s2 = last_sector(path, part, 2)
            if s2.startswith(b"Intel Raid ISM Cfg Sig. "):
                out.append(f"intel generation={struct.unpack_from('<I', s2, 44)[0]}")
            if last_sector(path, part)[:4] == bytes.fromhex("de11de11"):
                out.append("ddf anchor")
            inner = ufs_facts(path, off)
            if inner:
                out.append("inside: " + inner)
            return "; ".join(out) or "no graid metadata"
        if kind == "bfs":
            sb = read_at(path, off + 512, 112)
            if struct.unpack_from("<I", sb, 32)[0] != 0x42465331:
                return "no BFS superblock"
            fl = struct.unpack_from("<I", sb, 84)[0]
            ls, le = struct.unpack_from("<qq", sb, 96)
            fls = {0x434C454E: "CLEN", 0x44495254: "DIRT"}.get(fl, hex(fl))
            return (f"bfs name={sb[:32].rstrip(bytes(1)).decode(errors='replace')} flags={fls} log_start={ls} "
                    f"log_end={le}{' (journal dirty)' if ls != le else ''}")
        if kind == "raidframe":
            v = struct.unpack_from("<9i", read_at(path, off + 16384, 36))
            if v[0] not in (1, 2):
                return "no RAIDframe component label"
            return (f"raidframe version={v[0]} serial={v[1]} mod_counter={v[2]} row={v[3]} col={v[4]} "
                    f"clean={v[7]}{' (DIRTY)' if v[7] == 0 else ''} status={v[8]}")
        if kind == "softraid":
            data = read_at(path, off, part["length"])
            out = []
            i = data.find(b"marcCRAM")
            while i >= 0:
                if i % 512 == 0:
                    lvl = struct.unpack_from("<I", data, i + 52)[0]
                    cid = struct.unpack_from("<I", data, i + 36)[0]
                    ondisk = struct.unpack_from("<Q", data, i + 152)[0]
                    out.append(f"@{i >> 10}K level={lvl} chunk={cid} ondisk={ondisk}")
                i = data.find(b"marcCRAM", i + 8)
            return "softraid " + ("; ".join(out) if out else "none")
    except (struct.error, OSError, ValueError) as e:
        return f"unreadable: {e}"
    return ""


# ---- Disks ---------------------------------------------------------------------------

def make_blank(work: str) -> dict:
    """blank.raw (the zoo, GPT only), usbzoo-blank.raw, graid-[ab]-blank.raw; the layout."""
    path = f"{work}/blank.raw"
    with open(path, "wb") as f:
        f.truncate(DISK)
    script = "label: gpt\n" + "".join(
        f"size={mib}MiB, type={t}, name={name}" + (f", {extra}" if extra else "") + "\n"
        for _, mib, t, name, _, _, _, extra in LAYOUT)
    subprocess.run([SFDISK, "-q", path], input=script, text=True, check=True, capture_output=True)
    sf = json.loads(run(SFDISK, "-J", path).stdout)
    pt = sf["partitiontable"]
    ss = pt.get("sectorsize", 512)
    zoo = {"disk_bytes": DISK, "sfdisk": sf, "partitions": [], "seeds": {}}
    for (n, mib, t, name, owner, kind, holds, extra), p in zip(LAYOUT, pt["partitions"]):
        zoo["partitions"].append({"n": n, "name": name, "owner": owner, "kind": kind, "holds": holds,
                                  "offset": p["start"] * ss, "length": p["size"] * ss, "attrs": p.get("attrs", ""),
                                  "seeded": False, "note": ""})
    upath = f"{work}/usbzoo-blank.raw"
    with open(upath, "wb") as f:
        f.truncate(USB_DISK)
    subprocess.run([SFDISK, "-q", upath], input=f"label: gpt\ntype={T_BFS}, name=usbzoo\n", text=True,
                   check=True, capture_output=True)
    usf = json.loads(run(SFDISK, "-J", upath).stdout)["partitiontable"]
    up = usf["partitions"][0]
    zoo["usbzoo"] = {"disk_bytes": USB_DISK, "partitions": [
        {"n": 1, "name": "usbzoo", "owner": "haiku", "kind": "bfs", "holds": "BFS usbzoo on USB, clean, recorded",
         "offset": up["start"] * ss, "length": up["size"] * ss, "seeded": False, "note": ""}]}
    for x in ("a", "b"):
        with open(f"{work}/graid-{x}-blank.raw", "wb") as f:
            f.truncate(GRAID_DISK)
    zoo["graid_disks"] = False
    return zoo


def gdisk(x: str) -> dict:
    return {"disk_bytes": GRAID_DISK, "partitions": [
        {"n": 1, "name": f"graid-{x}", "owner": "freebsd", "kind": "graid", "holds": f"graid disk {x} (whole)",
         "offset": 0, "length": GRAID_DISK, "seeded": False, "note": ""}]}


def disks_of(zoo: dict) -> list[tuple[str, str, dict]]:
    """(label, base file name, layout) of every disk a measurement boot gets."""
    out = [("zoo", "seed.raw", zoo), ("usbzoo", "usbzoo.raw", zoo["usbzoo"])]
    if zoo.get("graid_disks"):
        out += [(f"graid-{x}", f"graid-{x}.raw", gdisk(x)) for x in ("a", "b")]
    return out


def dev_args(label: str, fmt: str, path: str) -> list[str]:
    # An overlay is writethrough: QEMU then writes its qcow2 tables at once, and qemu-img map
    # of the running guest's overlay sees every write so far (writeback keeps them in memory).
    c = ",cache=writethrough" if fmt == "qcow2" else ""
    if label == "zoo":
        return ["-drive", f"if=none,id=zoo,format={fmt},file={path}{c}", "-device", "nvme,drive=zoo,serial=BKOZOO"]
    if label == "usbzoo":
        # A real USB stick says it is removable; not bootable (no bootindex).
        return ["-drive", f"if=none,id=usbzoo,format={fmt},file={path}{c}",
                "-device", "usb-storage,bus=usb.0,drive=usbzoo,serial=BKOUSBZOO,removable=on"]
    x = label[-1]
    return ["-drive", f"if=none,id=gr{x},format={fmt},file={path}{c}", "-device", f"nvme,drive=gr{x},serial=BKOGR{x.upper()}"]


def gaps(layout: dict) -> list[tuple[str, int, int]]:
    out, pos = [], 0
    for p in sorted(layout["partitions"], key=lambda p: p["offset"]):
        if p["offset"] > pos:
            out.append(("rest", pos, p["offset"] - pos))
        pos = p["offset"] + p["length"]
    if layout["disk_bytes"] > pos:
        out.append(("rest", pos, layout["disk_bytes"] - pos))
    return out


def ranges(layout: dict) -> list[tuple[str, int, int]]:
    return [(f"p{p['n']}", p["offset"], p["length"]) for p in layout["partitions"]]


def hashes(path: str, layout: dict) -> dict[str, str]:
    h = {name: rq.sha256(path, off, length) for name, off, length in ranges(layout)}
    rest = hashlib.sha256()
    for _, off, length in gaps(layout):
        rest.update(read_at(path, off, length))
    h["rest"] = rest.hexdigest()
    h["disk"] = rq.sha256(path)
    return h


def blocks_by_range(a: str, b: str, layout: dict) -> dict[str, list[int]]:
    out = {name: rq.changed_blocks(a, b, off, length) for name, off, length in ranges(layout)}
    out["rest"] = [off + x for _, off, length in gaps(layout) for x in rq.changed_blocks(a, b, off, length)]
    return out


def map_written(ovl: str, layout: dict) -> dict[str, int]:
    """Bytes the overlay itself holds (depth 0: guest writes, even of identical bytes), by range."""
    r = subprocess.run(["qemu-img", "map", "-U", "--output=json", ovl], capture_output=True, text=True)
    if r.returncode != 0:
        return {"error": -1}
    out: dict[str, int] = {}
    rs = ranges(layout) + gaps(layout)
    for e in json.loads(r.stdout):
        if e.get("depth") != 0:
            continue
        s, l = e["start"], e["length"]
        for name, off, length in rs:
            o = max(0, min(s + l, off + length) - max(s, off))
            if o:
                out[name] = out.get(name, 0) + o
    out["disk"] = sum(v for k, v in out.items() if k != "disk")
    return out


def sparse_copy(src: str, dst: str) -> None:
    subprocess.run(["cp", "--sparse=always", src, dst], check=True)


def copy_range(src: str, dst: str, off: int, length: int) -> None:
    """src's bytes over dst's, skipping all-zero chunks (dst is zero there: the blank)."""
    with open(src, "rb") as fs, open(dst, "r+b") as fd:
        pos = 0
        while pos < length:
            n = min(4 * MIB, length - pos)
            fs.seek(off + pos)
            b = fs.read(n)
            if b.count(0) != len(b):
                fd.seek(off + pos)
                fd.write(b)
            pos += n


def fmt_bytes(n: int) -> str:
    return f"{n >> 10}K" if n < 10 * MIB else f"{n >> 20}M"


# ---- The serial console ----------------------------------------------------------------

GELI_PROMPT = re.compile(rb"Enter passphrase for [^\r\n]*: ?")
SH_LINE = {"linux": "set +H", "haiku": "set +H", "illumos": "set +H 2>/dev/null",
           "freebsd": "set +o emacs +o vi", "dragonfly": "set +o emacs +o vi"}


class Guest:
    """One QEMU booted as boot-test.py boots PLATFORM, driven over the serial console."""

    def __init__(self, work: str, name: str, plat: str, mode: str, img: str, extra: list[str],
                 stick_base: str | None = None):
        self.work, self.name, self.plat = work, name, plat
        self.tmp = f"{work}/{name}"
        os.makedirs(self.tmp, exist_ok=True)
        cmd = bt.qemu_command(img, plat, mode, "usb", self.tmp)
        self.stick = f"{self.tmp}/stick.qcow2"
        if stick_base:
            os.remove(self.stick)
            run("qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", stick_base, self.stick, "16G")
        cmd += extra
        self.log_path = f"{work}/console-{name}.log"
        self.log = open(self.log_path, "wb")
        with open(f"{self.tmp}/qemu-cmd.txt", "w") as f:
            f.write(" ".join(cmd) + "\n")
        self.err = open(f"{self.tmp}/qemu-stderr.txt", "wb")
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.err)
        Guest.running.append(self)
        self.con = bt.Console(self.proc, self.log, bt.TYPING_RATE.get(plat), bt.NUDGE.get(plat))
        self.notes: list[str] = []
        self.marks = 0

    running: list["Guest"] = []

    def pos(self) -> int:
        self.log.flush()
        return self.log.tell()

    def text(self, start: int = 0, end: int | None = None) -> str:
        self.log.flush()
        with open(self.log_path, "rb") as f:
            f.seek(start)
            return clean_text(f.read() if end is None else f.read(end - start))

    def shell(self, timeout: float = 480) -> float:
        """Up to a root shell at BackOtter's console; seconds it took.  Answers GELI's boot
        prompt (FreeBSD, init -b) with an empty line, as a user who doesn't know it would."""
        t0 = time.monotonic()
        con = self.con
        geli = 0
        while True:
            got = con.expect(bt.MENU, bt.LOGIN, bt.FAILURE, GELI_PROMPT,
                             timeout=max(10, timeout - (time.monotonic() - t0)), nudge="")
            if got == 3:
                geli += 1
                self.notes.append(f"GELI asked for a passphrase at boot ({geli}): answered with an empty line")
                if geli > 6:
                    raise TimeoutError("GELI keeps asking")
                time.sleep(0.5)
                con.send("\r")
                continue
            break
        if got == 2:
            raise RuntimeError("boot FAILED (panic or initramfs)")
        if got == 1:
            try:
                # (bko-rescue's first screen, since RT13, takes longer than the old menu did:
                # boot-test.py's wait.)
                got = con.expect(bt.MENU, bt.PROMPT, timeout=90, nudge="")
            except TimeoutError:
                raise RuntimeError("a login prompt, not BackOtter's console")
        if got == 0:
            con.send("1\n")
            con.expect(bt.PROMPT, timeout=30, nudge="\r")
            bt.to_sh(con, self.plat)
        took = time.monotonic() - t0
        # Alone, then the prompt: stty may flush what is typed after it (FreeBSD does).
        con.send("export TERM=dumb; stty -echo" + (f"; {SH_LINE[self.plat]}" if self.plat in SH_LINE else "") + "\n")
        con.expect(bt.PROMPT, timeout=30, nudge="\r")
        time.sleep(0.5)
        self.cmd("true")
        return took

    def cmd(self, line: str, timeout: float = 180) -> str:
        """Types one line and waits for its marker; what it printed."""
        self.marks += 1
        tag = f"BKO-M{self.marks}-"
        start = self.pos()
        self.con.send(f"{line}\necho {tag}$((6 * 7))-END\n")
        self.con.expect(re.compile(re.escape(tag.encode()) + rb"42-END\r?\n"), timeout=timeout)
        out = self.text(start)
        return out[:out.rfind(tag + "42-END")]

    def put(self, path: str, script: str) -> None:
        """A file in the guest, typed through a here-document a line at a time."""
        self.con.send(f"cat >{path} <<'BKOEOF'\n")
        time.sleep(0.2)
        for line in script.strip("\n").splitlines():
            self.con.send(line.replace("\t", "    ").rstrip() + "\n")
            time.sleep(0.12)
        self.con.send("BKOEOF\n")
        time.sleep(0.5)

    def poweroff(self, timeout: float = 150) -> bool:
        if self.proc.poll() is None:
            self.con.send(bt.POWEROFF.get(self.plat, "shutdown -p now") + "\n")
            # Drain the console meanwhile, so QEMU never blocks on a full pipe.
            end = time.monotonic() + timeout
            while self.proc.poll() is None and time.monotonic() < end:
                try:
                    self.con.expect(re.compile(rb"\A\Z(?!x)x"), timeout=min(5, end - time.monotonic()), nudge="")
                except (TimeoutError, EOFError):
                    pass
        clean = self.proc.poll() is not None
        self.kill()
        return clean

    def kill(self) -> None:
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()
        self.log.flush()


# ---- Seed scripts (typed into each OS; POSIX sh, Haiku's bash) ------------------------------

COMMON = r"""
v() { echo "BKO-V $*"; }
sk() { echo "BKO-SKIP $*"; }
fl() { echo "BKO-FAIL $*"; }
"""
FREEBSD_SEED = COMMON + r"""
PATH=/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin
ident() { geom disk list | awk -v s="$1" '/^Geom name:/ {n=$3} $1 == "ident:" && $2 == s {print n}'; }
d=$(ident BKOZOO)
echo "BKO-INFO zoo=$d graid-a=$(ident BKOGRA) graid-b=$(ident BKOGRB)"
[ -n "$d" ] || { fl all "no disk with ident BKOZOO"; exit 1; }
gpart show -p $d
pp() { if [ -e /dev/${d}p$1 ]; then echo ${d}p$1; else echo ${d}s$1; fi; }
p14=$(pp 14); p15=$(pp 15); p16=$(pp 16); p17=$(pp 17); p18=$(pp 18)
echo "BKO-INFO providers: $p14 $p15 $p16 $p17 $p18 (GPT type freebsd is a slice, sN)"
echo "BKO-INFO p11: $(gpart show -p $d | grep " ${d}p11 ")"
grep -iE 'gptboot|boot from|bootonce' /var/log/messages 2>/dev/null | sed 's/^/BKO-INFO messages: /'
a11=$(gpart show -p $d | grep " ${d}p11 ")
if echo "$a11" | grep -q bootme && echo "$a11" | grep -q bootonce; then v attrs "gpart reads p11 as bootme,bootonce"; else fl attrs "gpart shows no bootme,bootonce on p11: $a11"; fi
mkdir -p /tmp/z11 /tmp/z14 /tmp/z15 /tmp/z17
fill() { dd if=/dev/random of=$1/synced.bin bs=1m count=4 2>/dev/null; sync; mkdir -p $1/dir; i=0; while [ $i -lt 200 ]; do echo $i >$1/dir/f$i; i=$((i + 1)); done; dd if=/dev/random of=$1/late.bin bs=1m count=1 2>/dev/null; }
uclean() { dumpfs $1 2>/dev/null | head -n 40 | grep -E '(^|[[:space:]])clean[[:space:]]' | sed 's/.*clean[[:space:]]*\([0-9]*\).*/\1/'; }
if newfs -U -j -L ZOOUFS /dev/${d}p11 >/tmp/n11 2>&1 && mount /dev/${d}p11 /tmp/z11; then
  fill /tmp/z11
  dumpfs /dev/${d}p11 | head -n 30 | grep -E 'magic|flags|clean|time' | sed 's/^/BKO-INFO dumpfs p11: /'
  if [ "$(uclean /dev/${d}p11)" = 0 ]; then v p11 "UFS2 SU+J mounted rw, written after a sync, clean 0"; else fl p11 "dumpfs clean is '$(uclean /dev/${d}p11)'"; fi
else tail -n 3 /tmp/n11; fl p11 "newfs -U -j or mount failed"; fi
kldload zfs 2>/dev/null
if zpool create -f -o ashift=12 -o cachefile=none -m /tmp/z12 bkofbexp /dev/${d}p12; then
  dd if=/dev/random of=/tmp/z12/data.bin bs=1m count=2 2>/dev/null
  zpool export bkofbexp
  zpool import -d /dev/${d}p12 2>&1 | grep -E 'pool:|state:|id:' | sed 's/^/BKO-INFO p12 import: /'
  if zpool import -d /dev/${d}p12 2>&1 | grep -q bkofbexp; then v p12 "pool bkofbexp made and exported"; else fl p12 "bkofbexp not listed by zpool import"; fi
else fl p12 "zpool create failed"; fi
if zpool create -f -o ashift=12 -o cachefile=none -m /tmp/z13 bkofblive /dev/${d}p13; then
  mkdir -p /tmp/z13/dir; dd if=/dev/random of=/tmp/z13/data.bin bs=1m count=2 2>/dev/null
  if zpool list -H -o name,health bkofblive | grep -q ONLINE; then v p13 "pool bkofblive imported, ONLINE"; else fl p13 "bkofblive not ONLINE"; fi
else fl p13 "zpool create failed"; fi
echo zoopass >/tmp/zoopass
if geli init -b -B none -J /tmp/zoopass -s 4096 /dev/$p14 && geli attach -j /tmp/zoopass /dev/$p14 && newfs -U /dev/$p14.eli >/dev/null && mount /dev/$p14.eli /tmp/z14; then
  fill /tmp/z14
  geli list $p14.eli | grep -E 'Flags|State' | sed 's/^/BKO-INFO geli: /'
  if geli list $p14.eli | grep -q 'Flags:.*BOOT'; then v p14 "GELI init -b (BOOT flag), attached, UFS inside mounted rw"; else fl p14 "no BOOT flag on $p14.eli"; fi
else fl p14 "geli init/attach, newfs or mount failed"; fi
gmirror load 2>/dev/null
sysctl kern.geom.mirror.idletime=3600
if gmirror label -v -b round-robin zoomirror $p15 $p16 && sleep 2 && newfs -U /dev/mirror/zoomirror >/dev/null && mount /dev/mirror/zoomirror /tmp/z15; then
  fill /tmp/z15; gmirror status zoomirror | sed 's/^/BKO-INFO gmirror: /'
  gm=ok
else fl p15 "gmirror label, newfs or mount failed"; gm=; fi
sysctl kern.geom.raid.enable kern.geom.raid.clean_time
sysctl kern.geom.raid.clean_time=3600
gr_try() {
  echo "BKO-INFO graid: trying $1 on $2 $3"
  if ! graid label -v $1 zooraid RAID1 $2 $3 >/tmp/gl 2>&1; then sed 's/^/BKO-INFO graid label: /' /tmp/gl; return 1; fi
  sed 's/^/BKO-INFO graid label: /' /tmp/gl
  sleep 2
  graid status | sed 's/^/BKO-INFO graid status: /'
  gr_g=$(graid list | awk '/^Geom name:/ {print $3; exit}')
  [ -n "$gr_g" ] || return 1
  # Stopping releases the providers, and GEOM retastes them; an open for writing and its
  # close would too.  (Not ":", a special builtin: its failed redirection ends sh.)
  graid stop $gr_g; sleep 1
  ( true >/dev/$2 ) 2>/dev/null; ( true >/dev/$3 ) 2>/dev/null
  sleep 4
  graid status | sed 's/^/BKO-INFO graid after stop and retaste: /'
  [ "$(graid status | grep -c '(ACTIVE (ACTIVE))')" = 2 ] && graid status | grep -q OPTIMAL
}
gr_undo() {
  gr_g=$(graid list | awk '/^Geom name:/ {print $3; exit}')
  [ -z "$gr_g" ] || graid stop -f $gr_g
  for p in "$@"; do dd if=/dev/zero of=/dev/$p bs=1m oseek=62 count=2 2>/dev/null; done
}
gra=$(ident BKOGRA); grb=$(ident BKOGRB); gr_where=
if gr_try Intel $p17 $p18; then gr_where="Intel on partitions"
else gr_undo $p17 $p18
  if gr_try DDF $p17 $p18; then gr_where="DDF on partitions"
  else gr_undo $p17 $p18
    if [ -n "$gra" ] && gr_try Intel $gra $grb; then gr_where="Intel on disks"
    else [ -z "$gra" ] || gr_undo $gra $grb
      if [ -n "$gra" ] && gr_try DDF $gra $grb; then gr_where="DDF on disks"; else [ -z "$gra" ] || gr_undo $gra $grb; fi
    fi
  fi
fi
echo "BKO-GRAID ${gr_where:-none}"
gr_v=$(graid status -s 2>/dev/null | awk 'NR == 1 {print $1}')
if [ -n "$gr_where" ] && [ -n "$gr_v" ] && newfs -U /dev/$gr_v >/dev/null && mount /dev/$gr_v /tmp/z17; then
  fill /tmp/z17; gr=ok
else fl p17 "graid made no working RAID1 (see the BKO-INFO graid lines)"; gr=; fi
( while :; do for m in /tmp/z11 /tmp/z13 /tmp/z14 /tmp/z15 /tmp/z17; do [ -d $m/dir ] && date >>$m/dir/tick; done; sleep 1; done ) >/dev/null 2>&1 &
sleep 5
if [ -n "$gm" ]; then
  gmirror list zoomirror | grep -E 'Name|Flags|GenID|SyncID' | sed 's/^/BKO-INFO gmirror list: /'
  if gmirror list zoomirror | grep -q 'Flags: DIRTY'; then v p15 "gmirror zoomirror, components DIRTY, UFS inside rw"; else fl p15 "gmirror components not DIRTY"; fi
fi
if [ -n "$gr" ]; then
  graid list | grep -iE 'name|state|dirty|label|metadata|generation' | sed 's/^/BKO-INFO graid list: /'
  if graid status | grep -q OPTIMAL; then v p17 "graid $gr_where RAID1 $gr_v OPTIMAL, UFS inside rw, dirty: $(graid list | grep -i dirty | tr -s ' ' | tr '\n' ' ')"; else fl p17 "graid volume not OPTIMAL"; fi
fi
[ "$(uclean /dev/${d}p11)" = 0 ] && v p11-final "p11 clean 0 at the end"
zpool list | sed 's/^/BKO-INFO zpool: /'
gpart show -p $d | grep " ${d}p11 " | sed 's/^/BKO-INFO p11 at the end: /'
"""
HAIKU_FIND = r"""
PATH=/bin:/boot/system/bin
nv=$(dirname "$(find /dev/disk/nvme -name raw 2>/dev/null | head -n 1)")
bootdir=$(dirname "$(df /boot | sed -n 's/^ *Device: *//p')")
ub=
for r in /dev/disk/usb/*/*/raw; do [ "$(dirname $r)" = "$bootdir" ] || ub=$(dirname $r); done
echo "BKO-INFO nvme=$nv usb-zoo=$ub boot=$bootdir"
ls $nv $ub | tr '\n' ' '; echo
"""
HAIKU_SEED = COMMON + HAIKU_FIND + r"""
[ -e "$nv/raw" ] || { fl all "no NVMe disk"; exit 1; }
sbf() { dd if=$1 bs=512 skip=1 count=1 2>/dev/null | od -An -t x4 -j 84 -N 4 | tr -d ' '; }
lg() { dd if=$1 bs=512 skip=1 count=1 2>/dev/null | od -An -t d8 -j 96 -N 16 | tr -s ' ' | sed 's/^ //'; }
mk() { mkfs -t bfs -q $1 $2 >/tmp/mk.out 2>&1 || { cat /tmp/mk.out; return 1; }; }
mk $nv/18 zoobfs19 || fl p19 "mkfs failed"
mk $nv/19 zoobfs20 || fl p20 "mkfs failed"
mk $nv/20 zoobfs21 || fl p21 "mkfs failed"
if [ -n "$ub" ]; then mk $ub/0 usbzoo || fl usbzoo "mkfs failed"; else fl usbzoo "no USB zoo disk"; fi
mkdir -p /tmp/z19 /tmp/z20 /tmp/z21 /tmp/zu
mount -t bfs $nv/18 /tmp/z19; mount -t bfs $nv/19 /tmp/z20; mount -t bfs $nv/20 /tmp/z21
[ -z "$ub" ] || mount -t bfs $ub/0 /tmp/zu
df | grep -E 'z19|z20|z21|zu' | sed 's/^/BKO-INFO df: /'
for m in /tmp/z19 /tmp/z20 /tmp/z21 /tmp/zu; do dd if=/dev/urandom of=$m/synced.bin bs=1M count=2 2>/dev/null; mkdir -p $m/dir; for i in $(seq 1 100); do echo $i >$m/dir/f$i; done; done
sync
unmount /tmp/z21; [ -z "$ub" ] || unmount /tmp/zu
sleep 1
for x in "p21 $nv/20" "usbzoo $ub/0"; do set -- $x; [ -e "$2" ] || continue; l=$(lg $2); f=$(sbf $2); echo "BKO-INFO $1 flags=$f log=$l"
  set -- $1 $l; if [ "$f" = 434c454e ] && [ "$2" = "$3" ]; then v $1 "BFS made, written, unmounted clean (log $2 = $3)"; else fl $1 "not clean after unmount: flags=$f log=$2 $3"; fi; done
churn() { k=0; while :; do k=$((k + 1)); mkdir -p $1/d$k; for i in $(seq 1 150); do echo $i >$1/d$k/f$i; addattr -t string zoo $k $1/d$k/f$i; done; [ $k -le 4 ] || rm -rf $1/d$((k - 4)); sleep 1; done; }
churn /tmp/z19 >/dev/null 2>&1 &
churn /tmp/z20 >/dev/null 2>&1 &
d19=; d20=; n=0
while [ $n -lt 300 ] && { [ -z "$d19" ] || [ -z "$d20" ]; }; do
  sleep 0.3; n=$((n + 1))
  set -- $(lg $nv/18); [ "$1" != "$2" ] && d19="log $1 != $2 flags $(sbf $nv/18)"
  set -- $(lg $nv/19); [ "$1" != "$2" ] && d20="log $1 != $2 flags $(sbf $nv/19)"
done
if [ -n "$d19" ]; then v p19 "BFS mounted, churning, journal dirty on disk: $d19"; else fl p19 "journal never dirty on disk"; fi
if [ -n "$d20" ]; then v p20 "BFS mounted, churning, journal dirty on disk: $d20"; else fl p20 "journal never dirty on disk"; fi
"""
HAIKU_PREP = HAIKU_FIND + r"""
mountvolume zoobfs19 zoobfs21 usbzoo 2>&1 | sed 's/^/BKO-INFO mountvolume: /'
sleep 2
for x in "zoobfs19 $nv/18" "zoobfs21 $nv/20" "usbzoo $ub/0"; do set -- $x; df | grep -q "/$1\b" || { mkdir -p /$1; mount -t bfs $2 /$1 && echo "BKO-INFO mounted $2 on /$1 by hand"; }; done
df | sed 's/^/BKO-INFO df: /'
f=/boot/home/config/settings/mount_server
echo "BKO-INFO before: $(ls -l $f)"
# mount_server writes its record (every mounted volume) only in QuitRequested: at a normal
# shutdown (Deskbar's), never at "shutdown -q" (the console's Power off), which kills it.
hey application/x-vnd.Haiku-mount_server quit 2>&1 | sed 's/^/BKO-INFO hey: /'
sleep 2
echo "BKO-INFO after quit: $(ls -l $f)"
message $f 2>&1 | sed 's/^/BKO-INFO record: /'
sync
"""
NETBSD_SEED = COMMON + r"""
PATH=/sbin:/bin:/usr/sbin:/usr/bin
dmesg | grep -iE 'nvme|^ld[0-9]' | head -n 8 | sed 's/^/BKO-INFO dmesg: /'
d=$(sysctl -n hw.disknames | tr ' ' '\n' | grep '^ld' | head -n 1)
echo "BKO-INFO zoo=$d"
dkctl $d listwedges | sed 's/^/BKO-INFO wedges: /'
wa=$(dkctl $d listwedges | awk -F: '/zoo-raidf-a/ {print $1}')
wb=$(dkctl $d listwedges | awk -F: '/zoo-raidf-b/ {print $1}')
if [ -z "$wa" ] || [ -z "$wb" ]; then fl p22 "no wedges zoo-raidf-a/b on $d"; exit 1; fi
cat >/tmp/raid0.conf <<EOF
START array
1 2 0
START disks
/dev/$wa
/dev/$wb
START layout
128 1 1 1
START queue
fifo 100
EOF
[ -c /dev/rraid0d ] || (cd /dev && sh MAKEDEV raid0)
if raidctl -v -C /tmp/raid0.conf raid0 && raidctl -v -I 20261205 raid0 && raidctl -A yes raid0; then
  dd if=/dev/urandom of=/dev/rraid0d bs=64k count=128 2>&1 | tail -n 1
  ( while :; do dd if=/dev/urandom of=/dev/rraid0d bs=64k count=8 2>/dev/null; sleep 1; done ) >/dev/null 2>&1 &
  sleep 2
  raidctl -s raid0 | sed 's/^/BKO-INFO raidctl: /'
  raidctl -g /dev/$wa raid0 | grep -iE 'clean|mod|autoconf|serial' | sed 's/^/BKO-INFO label: /'
  if raidctl -s raid0 | grep -q 'Parity status: DIRTY'; then v p22 "raid0 RAID1 on $wa $wb, autoconfig yes, written, parity DIRTY"; else fl p22 "parity not DIRTY"; fi
else fl p22 "raidctl -C/-I/-A failed"; fi
"""
OPENBSD_SEED = COMMON + r"""
PATH=/sbin:/bin:/usr/sbin:/usr/bin
d=
for x in $(sysctl -n hw.disknames | tr ',' '\n' | sed 's/:.*//'); do disklabel $x 2>/dev/null | grep -q '^total sectors: 8388608$' && d=$x; done
echo "BKO-INFO zoo=$d"
[ -n "$d" ] || { fl p24 "no 4 GiB disk"; exit 1; }
dmesg | grep -iE "nvme|^$d " | sed 's/^/BKO-INFO dmesg: /'
disklabel -E $d >/tmp/dl.out 2>&1 <<EOF
a a

131072
RAID
a b

131072
RAID
a d

131072
RAID
a e

2048
RAID
w
q
EOF
tail -n 5 /tmp/dl.out | sed 's/^/BKO-INFO disklabel -E: /'
disklabel $d | sed 's/^/BKO-INFO disklabel: /'
n=$(disklabel $d | grep -cE '^  [abde]: .*RAID')
[ "$n" = 4 ] || { fl p24 "disklabel has $n RAID partitions, not 4"; exit 1; }
v p24-label "OpenBSD disklabel inside p24: a b d e, RAID"
bioctl -c 1 -l /dev/${d}a,/dev/${d}b softraid0 >/tmp/b1 2>&1; cat /tmp/b1
v1=$(sed -n 's/.*attached as \(sd[0-9]*\).*/\1/p' /tmp/b1)
bioctl -c C -k /dev/${d}e -l /dev/${d}d softraid0 >/tmp/b2 2>&1; cat /tmp/b2
v2=$(sed -n 's/.*attached as \(sd[0-9]*\).*/\1/p' /tmp/b2)
echo "BKO-INFO raid1=$v1 crypto=$v2"
for x in $v1 $v2; do [ -c /dev/r${x}c ] || (cd /dev && sh MAKEDEV $x); dd if=/dev/random of=/dev/r${x}c bs=64k count=64 2>&1 | tail -n 1; done
( while :; do for x in $v1 $v2; do dd if=/dev/random of=/dev/r${x}c bs=64k count=4 2>/dev/null; done; sleep 1; done ) >/dev/null 2>&1 &
sleep 2
bioctl softraid0 | sed 's/^/BKO-INFO bioctl: /'
if [ -n "$v1" ] && bioctl $v1 | grep -q Online; then v p24 "softraid RAID1 $v1 on ${d}a ${d}b, Online, written"; else fl p24 "no RAID1 volume Online"; fi
if [ -n "$v2" ] && bioctl $v2 | grep -q Online; then v p24-crypto "softraid CRYPTO $v2 on ${d}d, keydisk ${d}e, Online, written"; else fl p24-crypto "no CRYPTO volume Online"; fi
"""
SEED_SCRIPT = {"freebsd": FREEBSD_SEED, "haiku": HAIKU_SEED, "netbsd": NETBSD_SEED, "openbsd": OPENBSD_SEED}
SEED_SHELL = {"haiku": "bash"}
# Items each seeder must verify; the partitions each one covers.
ITEMS = {"freebsd": {"attrs": [11], "p11": [11], "p12": [12], "p13": [13], "p14": [14], "p15": [15, 16], "p17": [17, 18]},
         "haiku": {"p19": [19], "p20": [20], "p21": [21], "usbzoo": ["u1"]},
         "netbsd": {"p22": [22, 23]},
         "openbsd": {"p24-label": [24], "p24": [24], "p24-crypto": [24]}}


def host_checks(osname: str, path: str, layout: dict, upath: str | None) -> list[tuple[str, bool, str]]:
    """The seed's dirty states, read host side after the kill: (what, ok, facts)."""
    P = {p["n"]: p for p in layout["partitions"]}
    out = []
    if osname == "linux":
        f = {n: facts(path, P[n]) for n in (1, 4, 6, 7, 10)}
        out += [("p1 ext4 needs_recovery=1", "needs_recovery=1" in f[1], f[1]),
                ("p4 md resync_offset=0 (active)", "resync_offset=0 " in f[4], f[4]),
                ("p6 LV ext4 needs_recovery=1", "needs_recovery=1" in f[6], f[6]),
                ("p7 btrfs log_root set", re.search(r"log_root=[1-9]", f[7]) is not None, f[7]),
                ("p10 pool exported", "state=EXPORTED" in f[10], f[10])]
    elif osname == "freebsd":
        f = {n: facts(path, P[n]) for n in (11, 12, 13, 14, 15, 16, 17)}
        out += [("p11 UFS2 fs_clean=0", "fs_clean=0" in f[11], f[11]),
                ("p12 pool EXPORTED", "state=EXPORTED" in f[12], f[12]),
                ("p13 pool ACTIVE", "state=ACTIVE" in f[13], f[13]),
                ("p14 GELI metadata", "geli version" in f[14], f[14]),
                ("p15 gmirror DIRTY", "(DIRTY)" in f[15], f[15]),
                ("p16 gmirror DIRTY", "(DIRTY)" in f[16], f[16]),
                ("p17 graid metadata (if graid labelled the partitions)", True, f[17])]
    elif osname == "haiku":
        f = {n: facts(path, P[n]) for n in (19, 20, 21)}
        fu = facts(upath, layout["usbzoo"]["partitions"][0]) if upath else "-"
        out += [("p19 BFS journal dirty", "(journal dirty)" in f[19], f[19]),
                ("p20 BFS journal dirty", "(journal dirty)" in f[20], f[20]),
                ("p21 BFS clean", "flags=CLEN" in f[21] and "journal dirty" not in f[21], f[21]),
                ("usbzoo BFS clean", "flags=CLEN" in fu and "journal dirty" not in fu, fu)]
    elif osname == "netbsd":
        f = {n: facts(path, P[n]) for n in (22, 23)}
        out += [(f"p{n} RAIDframe label DIRTY", "(DIRTY)" in f[n], f[n]) for n in (22, 23)]
    elif osname == "openbsd":
        f = facts(path, P[24])
        out += [("p24 softraid metadata (>= 4 chunks)", f.count("level=") >= 4, f)]
    return out


# ---- Seeding --------------------------------------------------------------------------

class Run:
    def __init__(self, a: argparse.Namespace):
        self.a = a
        self.lines: list[str] = []
        self.fails: list[str] = []

    def line(self, text: str = "") -> None:
        with LOCK:
            self.lines.append(text)
            with open(f"{self.a.work}/results.txt", "a") as f:
                f.write(text + "\n")

    def check(self, what: str, ok: bool) -> bool:
        self.line(f"{'ok  ' if ok else 'FAIL'} {what}")
        if not ok:
            self.fails.append(what)
        return ok


def parse_seed_output(text: str) -> dict:
    out = {"V": [], "SKIP": [], "FAIL": [], "INFO": [], "GRAID": []}
    for l in text.splitlines():
        # At a line's start or after a prompt: not the script's own lines, which some
        # consoles echo late ("> fl() { echo "BKO-FAIL $*"; }").
        m = re.search(r"(?:^|[#$] )BKO-(V|SKIP|FAIL|INFO|GRAID) (.*)$", l)
        if m:
            out[m[1]].append(m[2].strip())
    return out


def seed_serial(a, osname: str, img: str, attempt: int) -> dict:
    w = a.work
    disk = f"{w}/seed-{osname}.raw"
    sparse_copy(f"{w}/blank.raw", disk)
    extra = dev_args("zoo", "raw", disk)
    upath = None
    if osname == "haiku":
        upath = f"{w}/seed-haiku-usbzoo.raw"
        sparse_copy(f"{w}/usbzoo-blank.raw", upath)
        extra += dev_args("usbzoo", "raw", upath)
    if osname == "freebsd":
        for x in ("a", "b"):
            sparse_copy(f"{w}/graid-{x}-blank.raw", f"{w}/seed-graid-{x}.raw")
            extra += dev_args(f"graid-{x}", "raw", f"{w}/seed-graid-{x}.raw")
    name = f"seed-{osname}-{attempt}"
    g = Guest(w, name, osname, "uefi", img, extra)
    res = {"attempt": attempt, "disk": disk, "usb": upath, "error": None,
           "V": [], "SKIP": [], "FAIL": [], "INFO": [], "GRAID": []}
    try:
        g.shell()
        g.cmd("uname -a; date")
        g.put("/tmp/bko-seed.sh", SEED_SCRIPT[osname])
        start = g.pos()
        g.cmd(f"{SEED_SHELL.get(osname, 'sh')} /tmp/bko-seed.sh 2>&1", timeout=1200)
        text = g.text(start)
        with open(f"{w}/seed-{osname}.log", "a") as f:
            f.write(f"#### attempt {attempt}\n{text}\n")
        res.update(parse_seed_output(text))
    except Exception as e:     # noqa: BLE001 - recorded, the attempt counts as failed
        res["error"] = f"{type(e).__name__}: {e}"
        log(f"{name}: {res['error']}")
    finally:
        log(f"{name}: power cut (SIGKILL)")
        g.kill()
        g.log.close()
    return res


def seed_linux(a, img: str, attempt: int) -> dict:
    w = a.work
    disk = f"{w}/seed-linux.raw"
    sparse_copy(f"{w}/blank.raw", disk)
    ns = argparse.Namespace(img=img, work=f"{w}/seed-linux-ssh", port=a.port, key=f"{w}/seed-linux-ssh/stick_key")
    os.makedirs(ns.work, exist_ok=True)
    rq.make_stick(ns)
    res = {"attempt": attempt, "disk": disk, "usb": None, "error": None, "V": [], "SKIP": [], "FAIL": [], "INFO": [], "GRAID": []}
    vm = rq.VM(ns, f"seed-{attempt}", [rq.usb(rq.overlay(f"{ns.work}/stick-seed.qcow2", f"{ns.work}/stick-base.qcow2")),
                                       rq.zoo_disk(disk)], vars_file=rq.fresh_vars(ns, f"seed-{attempt}"), extra=["-no-reboot"])
    try:
        if not vm.wait_ssh():
            res["error"] = "the Linux stick never answered over SSH"
            return res
        for key, optional, body in rq.STEPS:
            r = vm.root(rq.PRELUDE + body, 600)
            out = (r.stdout + r.stderr).strip()
            with open(f"{w}/seed-linux.log", "a") as f:
                f.write(f"### attempt {attempt} {key} (exit {r.returncode})\n{out}\n\n")
            ver = [l for l in out.splitlines() if l.startswith("VERIFIED")]
            skip = [l for l in out.splitlines() if l.startswith("SKIP")]
            if skip and optional:
                res["SKIP"].append(f"{key} {skip[0][6:]}")
            elif r.returncode == 0 and ver:
                res["V"].append(f"{key} {'; '.join(ver)}")
            else:
                res["FAIL"].append(f"{key} exit {r.returncode}: {out[-300:]!r}")
        log("seed-linux: crash (sysrq b under -no-reboot)")
        vm.root("echo 1 >/proc/sys/kernel/sysrq; echo b >/proc/sysrq-trigger", 15)
        if not vm.wait_exit(60):
            res["error"] = "QEMU did not exit after sysrq b"
    finally:
        vm.kill()
        vm.console.close()
        shutil.copy(f"{ns.work}/console-seed-{attempt}.log", f"{w}/console-seed-linux-{attempt}.log")
    return res


def seed_one(a, zoo: dict, osname: str, img: str) -> dict:
    tries = []
    # BFS's journal is dirty on disk only between a log write and the blocks' write-back.
    for attempt in range(1, (max(a.seed_tries, 6) if osname == "haiku" else a.seed_tries) + 1):
        threading.current_thread().name = f"seed-{osname}"
        r = seed_linux(a, img, attempt) if osname == "linux" else seed_serial(a, osname, img, attempt)
        r["checks"] = host_checks(osname, r["disk"], zoo, r["usb"]) if not r["error"] else []
        tries.append(r)
        bad = [c for c in r["checks"] if not c[1]]
        log(f"{osname} attempt {attempt}: {len(r['V'])} verified, {len(r['FAIL'])} failed, "
            f"host checks {'all ok' if r['checks'] and not bad else 'failing: ' + '; '.join(c[0] for c in bad)}"
            + (f", error {r['error']}" if r["error"] else ""))
        if not r["error"] and not bad:
            break
    return {"tries": tries, "final": tries[-1]}


def seed(a, run_: Run, zoo: dict) -> bool:
    w = a.work
    imgs = {o: a.seed_imgs[o] for o in SEEDERS if o in a.seed_imgs and (not a.seeders or o in a.seeders.split(","))}
    missing = [o for o in SEEDERS if o not in imgs]
    run_.line(f"== seed: {', '.join(f'{o}={os.path.basename(i)}' for o, i in imgs.items())}")
    for o in missing:
        run_.line(f"skip seed {o}: no image given (--seed-imgs {o}=IMG); its partitions stay blank")
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(imgs) or 1) as ex:
        futs = {o: ex.submit(seed_one, a, zoo, o, i) for o, i in imgs.items()}
        out = {o: f.result() for o, f in futs.items()}
    P = {p["n"]: p for p in zoo["partitions"]}
    blank = f"{w}/blank.raw"
    sparse_copy(blank, f"{w}/seed.raw")
    sparse_copy(f"{w}/usbzoo-blank.raw", f"{w}/usbzoo.raw")
    ok_all = True
    for o in SEEDERS:
        if o not in out:
            continue
        fin = out[o]["final"]
        run_.line(f"-- seed {o}: {len(out[o]['tries'])} attempt(s)" + (f"; error: {fin['error']}" if fin["error"] else ""))
        for t in out[o]["tries"][:-1]:
            bad = [c[0] for c in t["checks"] if not c[1]]
            run_.line(f"   earlier attempt {t['attempt']}: " + (t["error"] or "host checks failed: " + "; ".join(bad)))
        for l in fin["V"]:
            run_.line(f"   VERIFIED {l}")
        for l in fin["SKIP"]:
            run_.line(f"   SKIPPED  {l}")
        for l in fin["FAIL"]:
            run_.line(f"   FAILED   {l}")
        for l in fin["GRAID"]:
            run_.line(f"   graid: {l}")
        for what, ok, fct in fin["checks"]:
            run_.line(f"   host {'ok  ' if ok else 'FAIL'} {what}: {fct}")
        if fin["error"]:
            ok_all = False
            continue
        # Its partitions into seed.raw; what it wrote elsewhere, reported.
        mine = [p for p in zoo["partitions"] if p["owner"] == o]
        for p in mine:
            copy_range(fin["disk"], f"{w}/seed.raw", p["offset"], p["length"])
            p["seeded"] = True
        verified = {l.split()[0] for l in fin["V"]}
        for item, parts in ITEMS.get(o, {}).items():
            for n in parts:
                if n == "u1":
                    zoo["usbzoo"]["partitions"][0]["note"] = "verified" if item in verified else "NOT verified"
                else:
                    P[n]["note"] = (P[n]["note"] + "; " if P[n]["note"] else "") + \
                        f"{item} {'verified' if item in verified else 'NOT verified'}"
        diffs = blocks_by_range(blank, fin["disk"], zoo)
        others = {k: v for k, v in diffs.items() if v and (k == "rest" or P[int(k[1:])]["owner"] != o)}
        run_.line(f"   writes outside its own partitions: " + (
            "none" if not others else ", ".join(f"{k} {len(v)} blocks ({rq.spans(v) if k != 'rest' else spans_abs(v)})"
                                                for k, v in others.items())))
        zoo["seeds"][o] = {"attempts": len(out[o]["tries"]), "verified": fin["V"], "skipped": fin["SKIP"],
                           "failed": fin["FAIL"], "graid": fin["GRAID"], "host_checks": fin["checks"],
                           "outside_writes": {k: len(v) for k, v in others.items()},
                           "info": fin["INFO"][:400]}
        if o == "haiku" and fin["usb"]:
            up = zoo["usbzoo"]["partitions"][0]
            copy_range(fin["usb"], f"{w}/usbzoo.raw", up["offset"], up["length"])
            up["seeded"] = True
            ud = blocks_by_range(f"{w}/usbzoo-blank.raw", fin["usb"], zoo["usbzoo"])
            run_.line(f"   usbzoo writes outside p1: {len(ud['rest'])} blocks")
        if o == "freebsd":
            where = (fin["GRAID"] or ["none"])[-1]
            zoo["graid_where"] = where
            if "on disks" in where:
                zoo["graid_disks"] = True
                for x in ("a", "b"):
                    shutil.move(f"{w}/seed-graid-{x}.raw", f"{w}/graid-{x}.raw")
    for p in zoo["partitions"]:
        p["facts"] = facts(f"{w}/seed.raw", p)
    zoo["usbzoo"]["partitions"][0]["facts"] = facts(f"{w}/usbzoo.raw", zoo["usbzoo"]["partitions"][0])
    if zoo.get("graid_disks"):
        zoo["graid_facts"] = {x: facts(f"{w}/graid-{x}.raw", gdisk(x)["partitions"][0]) for x in ("a", "b")}
    run_.line("-- seed.raw, merged (facts from the merged disk):")
    for p in zoo["partitions"]:
        run_.line(f"   p{p['n']:<3} {p['owner']:8} {p['holds'][:58]:58} {p['note'][:60]}")
        run_.line(f"        {p['facts']}")
    up = zoo["usbzoo"]["partitions"][0]
    run_.line(f"   usbzoo p1 {up['holds']}: {up['note']}; {up['facts']}")
    run_.line(f"   graid: {zoo.get('graid_where', 'not seeded')}" +
              (f"; whole disks: {zoo.get('graid_facts')}" if zoo.get("graid_disks") else ""))
    with open(f"{w}/seed.json", "w") as f:
        json.dump(zoo, f, indent=2)
    for o in out:
        for fn in (f"{w}/seed-{o}.raw", f"{w}/seed-haiku-usbzoo.raw"):
            if os.path.exists(fn):
                os.remove(fn)
    for x in ("a", "b"):
        if os.path.exists(f"{w}/seed-graid-{x}.raw"):
            os.remove(f"{w}/seed-graid-{x}.raw")
    return ok_all


def spans_abs(blocks: list[int]) -> str:
    return rq.spans(blocks)


def reuse_seed(a, run_: Run) -> dict:
    src, w = os.path.abspath(a.reuse_seed), a.work
    for base in ("seed.raw", "usbzoo.raw", "graid-a.raw", "graid-b.raw"):
        if os.path.exists(f"{src}/{base}.zst"):
            subprocess.run(["zstd", "-q", "-d", "-f", "--sparse", f"{src}/{base}.zst", "-o", f"{w}/{base}"], check=True)
        elif os.path.exists(f"{src}/{base}") and os.path.abspath(src) != w:
            sparse_copy(f"{src}/{base}", f"{w}/{base}")
    if os.path.abspath(src) != w:
        shutil.copy(f"{src}/seed.json", f"{w}/seed.json")
    with open(f"{w}/seed.json") as f:
        zoo = json.load(f)
    run_.line(f"seed: reused from {src}")
    for p in zoo["partitions"]:
        run_.line(f"   p{p['n']:<3} {p['owner']:8} {p['holds'][:58]:58} {p['note'][:60]}")
    return zoo


# ---- Measuring ----------------------------------------------------------------------------

STATE = {
    "freebsd": [
        "d=$(geom disk list | awk '/^Geom name:/ {n=$3} $1 == \"ident:\" && $2 == \"BKOZOO\" {print n}'); echo zoo=$d",
        "echo BKO-SEES disk=$d parts=$(ls /dev | grep -cE \"^${d}[ps][0-9]+$\")",
        "sysctl kern.geom.raid.enable",
        "graid status; graid list | grep -iE 'name|state|dirty|label|metadata|generation'",
        "kldstat -q -m g_mirror && { gmirror status; gmirror list | grep -E 'Name|Flags|GenID|SyncID|State'; } || echo 'geom_mirror not loaded'",
        "kldstat -q -m g_eli && geli status || echo 'geom_eli not loaded'",
        "kldstat -q -m zfs && zpool list || echo 'zfs not loaded'",
        "kldstat",
        "gpart show -p",
        "gpart list $d | grep -E 'Name:|attrib|label:'",
        "sysctl -n kern.geom.conftxt | grep -vE ' (DEV|DISK)' | head -n 80",
        "mount",
        "grep -iE 'gptboot|boot from|bootonce|geom|geli|raid|mirror|zfs' /var/log/messages | tail -n 40",
        "dmesg | grep -iE 'nda|nvme|raid|mirror|eli|gpt|ufs|zfs|BKOZOO|umass|da[0-9]' | tail -n 80",
    ],
    "netbsd": [
        "d=$(sysctl -n hw.disknames | tr ' ' '\\n' | grep '^ld' | head -n 1); echo zoo=$d; sysctl hw.disknames",
        "echo BKO-SEES disk=$d parts=$(dkctl $d listwedges 2>/dev/null | grep -c '^dk')",
        "dkctl $d listwedges",
        "raidctl -s raid0",
        "mount",
        "dmesg | grep -iE 'raid|ld[0-9]|nvme|dk[0-9]|parity|wd|sd[0-9]' | tail -n 80",
        "grep -iE 'raid|parity' /var/log/messages 2>/dev/null | tail -n 20",
    ],
    "openbsd": [
        "d=; for x in $(sysctl -n hw.disknames | tr ',' '\\n' | sed 's/:.*//'); do disklabel $x 2>/dev/null | grep -q '^total sectors: 8388608$' && d=$x; done; echo zoo=$d; sysctl hw.disknames",
        "echo BKO-SEES disk=$d parts=$(disklabel $d 2>/dev/null | grep -cE '^  [a-zA-Z]:')",
        "bioctl softraid0",
        "disklabel $d",
        "mount",
        "dmesg | grep -iE 'softraid|sd[0-9]|nvme|raid|crypto|scsibus' | tail -n 60",
    ],
    "haiku": [
        HAIKU_FIND.strip().replace("\n", "; ").replace("PATH=/bin:/boot/system/bin; ", "") + "",
        "echo BKO-SEES disk=$nv parts=$(ls $nv 2>/dev/null | grep -vc raw)",
        "df",
        "ps | grep -iE 'mount_server|Tracker|registrar|launch_daemon' | grep -v grep",
        "for f in $(find /boot/home/config/settings /boot/system/settings -iname '*mount*' 2>/dev/null); do echo \"== $f\"; ls -l \"$f\"; message \"$f\" 2>&1 | head -n 60; od -c \"$f\" | head -n 40; done",
        "awk '/Welcome to syslog debug output/ {n = NR} {l[NR] = $0} END {for (i = n; i <= NR; i++) print l[i]}' /boot/system/var/log/syslog | grep -iE 'bfs|journal|replay|mount|nvme|usb_disk|volume|partition' | tail -n 80",
    ],
    "illumos": [
        "d=$(diskinfo -Hp 2>/dev/null | awk '/NVMe/ {print $2; exit}'); echo zoo=$d; diskinfo",
        "echo BKO-SEES disk=$d parts=$(prtvtoc -h /dev/rdsk/$d 2>/dev/null | wc -l | tr -d ' ')",
        "prtvtoc /dev/rdsk/$d",
        "zpool list",
        "zpool import",
        "echo | format",
        "dmesg | grep -iE 'nvme|blkdev|zfs|scsi' | tail -n 40",
    ],
    "dragonfly": [
        "d=$(ls /dev | grep -E '^nvme[0-9]+$' | head -n 1); echo zoo=$d",
        "echo BKO-SEES disk=$d parts=$(ls /dev | grep -cE \"^${d}s[0-9]+$\")",
        "ls /dev | grep -E 'nvme|serno|da[0-9]'",
        "gpt show $d",
        "mount",
        "dmesg | grep -iE 'nvme|raid|da[0-9]|serno|gpt|hammer' | tail -n 60",
    ],
    "linux": [
        "d=/dev/$(lsblk -dno NAME,SERIAL | awk '$2 == \"BKOZOO\" { print $1 }'); echo zoo=$d",
        "echo BKO-SEES disk=$d parts=$(lsblk -no NAME $d | tail -n +2 | wc -l)",
        "cat /proc/mdstat; swapon --show; ls /sys/fs/bcache; dmsetup ls",
        "lsblk -o NAME,FSTYPE,SIZE,MOUNTPOINTS,SERIAL",
        "dmesg | grep -iE 'EXT4-fs|XFS|BTRFS|md/raid|md[0-9]|bcache|recovery|resync|zfs|ufs|befs' | tail -n 60",
    ],
}
# Typed 60 s after the shell (also read-only).
STATE_LATE = {"haiku": ["df", "ps | grep -iE 'mount_server|Tracker' | grep -v grep"], "freebsd": ["mount", "graid status"],
              "netbsd": ["mount", "raidctl -s raid0"], "openbsd": ["mount", "bioctl softraid0"],
              "illumos": ["zpool list"], "dragonfly": ["mount"], "linux": ["cat /proc/mdstat; findmnt -l | grep -v -E 'proc|sys|cgroup'"]}
EXPLAIN = re.compile(r"recover|replay|resync|rebuild|raid|mirror|softraid|journal|\blog\b|mount|gptboot|bootonce|"
                     r"bootme|geli|GEOM|parity|dirty|clean|zpool|bfs|crypto|passphrase|wrong key", re.I)


def attach_overlays(a, zoo: dict, tmp: str, hold: tuple[str, ...] = ()) -> tuple[list[str], dict]:
    """An overlay per disk, and QEMU's arguments attaching them; those in HOLD get an overlay
    but no arguments (the hot-plug case plugs them in later)."""
    args, ovl = [], {}
    for label, base, layout in disks_of(zoo):
        o = f"{tmp}/{label}.qcow2"
        if os.path.exists(o):
            os.remove(o)
        run("qemu-img", "create", "-q", "-f", "qcow2", "-F", "raw", "-b", f"{a.work}/{base}", o)
        if label not in hold:
            args += dev_args(label, "qcow2", o)
        ovl[label] = (o, f"{a.work}/{base}", layout)
    return args, ovl


def qmp(sock: str, *cmds: dict) -> list[dict]:
    """Each command over one QMP connection (after qmp_capabilities); their replies."""
    import socket
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(30)
    s.connect(sock)
    f = s.makefile("rwb")

    def reply() -> dict:
        while True:
            line = f.readline()
            if not line:
                raise EOFError("QMP closed")
            m = json.loads(line)
            if "event" not in m:
                return m
    try:
        reply()     # the greeting
        out = []
        for c in ({"execute": "qmp_capabilities"},) + cmds:
            f.write(json.dumps(c).encode() + b"\n")
            f.flush()
            r = reply()
            if "error" in r:
                raise RuntimeError(f"QMP {c['execute']}: {r['error']}")
            out.append(r)
        return out[1:]
    finally:
        s.close()


# The hot-plug case (docs/design/ro-boot-other.md, "Tests" 3): mount_server's autoMountAll
# mounts a volume that appears after boot.  Typed 60 s after usbzoo is plugged in, at the
# shell; $ub is the USB disk that is not the stick, as HAIKU_FIND finds it.
HOTPLUG_LATE = [
    STATE["haiku"][0],
    r'm=$(df | grep -c "/usbzoo\b"); [ -z "$ub" ] || m=$((m + $(df | grep -c "$ub/"))); '
    r'echo BKO-HOTPLUG seen=$([ -n "$ub" ] && echo yes || echo no) mounted=$m',
    "df",
    STATE["haiku"][-1],
]


def haiku_prep(a, zoo: dict, img: str) -> dict:
    """mount_server's record on a fresh stick: p19, p21 and usbzoo mounted, clean shutdown."""
    w = a.work
    tag = os.path.basename(img)
    name = f"prep-haiku-{len([x for x in os.listdir(w) if x.startswith('prep-haiku-')])}"
    tmp = f"{w}/{name}"
    os.makedirs(tmp, exist_ok=True)
    extra, _ = attach_overlays(a, zoo, tmp)
    g = Guest(w, name, "haiku", "uefi", img, extra)
    out = {"img": tag, "stick": None, "error": None, "names_in_overlay": {}, "clean_shutdown": False}
    try:
        g.shell()
        g.put("/tmp/bko-prep.sh", HAIKU_PREP)
        start = g.pos()
        g.cmd("bash /tmp/bko-prep.sh 2>&1", timeout=300)
        with open(f"{w}/{name}.txt", "w") as f:
            f.write(g.text(start))
        out["clean_shutdown"] = g.poweroff(180)
    except Exception as e:      # noqa: BLE001
        out["error"] = f"{type(e).__name__}: {e}"
    finally:
        g.kill()
        g.log.close()
    with open(g.stick, "rb") as f:
        data = f.read()
    out["names_in_overlay"] = {n: data.count(n.encode()) for n in ("zoobfs19", "zoobfs20", "zoobfs21", "usbzoo")}
    try:
        with open(f"{w}/{name}.txt") as f:
            rec = [l for l in f.read().splitlines() if "BKO-INFO record:" in l]
        out["record_names"] = sorted({n for n in ("zoobfs19", "zoobfs20", "zoobfs21", "usbzoo") if any(n in l for l in rec)})
    except OSError:
        out["record_names"] = []
    keep = f"{w}/{name}-stick.qcow2"
    shutil.move(g.stick, keep)
    out["stick"] = keep
    for label in ("zoo", "usbzoo", "graid-a", "graid-b"):
        if os.path.exists(f"{tmp}/{label}.qcow2"):
            os.remove(f"{tmp}/{label}.qcow2")
    return out


def measure(a, zoo: dict, plat: str, mode: str, img: str, prep: dict | None, hotplug: bool = False) -> dict:
    """One measured boot.  HOTPLUG (Haiku): a fresh stick, usbzoo not attached at boot but
    plugged in at the shell (QMP device_add), and the 60 s counted from then."""
    w = a.work
    name = f"{plat}-hotplug-{mode}" if hotplug else f"{plat}-{mode}"
    threading.current_thread().name = name
    tmp = f"{w}/m-{name}"
    os.makedirs(tmp, exist_ok=True)
    extra, ovl = attach_overlays(a, zoo, tmp, ("usbzoo",) if hotplug else ())
    if hotplug:
        extra += ["-qmp", f"unix:{tmp}/qmp.sock,server=on,wait=off"]
    r = {"plat": f"{plat}-hotplug" if hotplug else plat, "mode": mode, "img": os.path.basename(img), "error": None, "notes": [], "maps": {},
         "sees": None, "clean_off": None, "parts": {}}
    if prep is not None:
        r["prep"] = {k: v for k, v in prep.items() if k != "stick"}
        if not prep.get("stick"):
            r["error"] = "no Haiku prep stick"
            return r
    log(f"boot {name}")
    g = Guest(w, f"m-{name}", plat, mode, img, extra, prep["stick"] if prep else None)
    # Guest names its log console-m-NAME.log; the state segment goes to state-NAME.txt.
    try:
        r["boot_s"] = round(g.shell(a.boot_timeout))
        t_shell = time.monotonic()
        r["maps"]["shell"] = {k: map_written(o, lay) for k, (o, _, lay) in ovl.items()}
        if hotplug:
            hp = r["hotplug"] = {"plugged": False, "seen": None, "mounted": None}
            rep = qmp(f"{tmp}/qmp.sock",
                      {"execute": "human-monitor-command", "arguments": {"command-line":
                       f"drive_add 0 if=none,id=usbzoo,format=qcow2,file={ovl['usbzoo'][0]},cache=writethrough"}},
                      {"execute": "device_add", "arguments": {"driver": "usb-storage", "bus": "usb.0", "drive": "usbzoo",
                                                              "serial": "BKOUSBZOO", "removable": True, "id": "usbzoo-dev"}})
            if "OK" not in str(rep[0].get("return", "")):
                raise RuntimeError(f"drive_add: {rep[0]}")
            hp["plugged"] = True
            t_shell = time.monotonic()
            log(f"{name}: usbzoo plugged in")
        start = g.pos()
        for c in STATE[plat]:
            try:
                g.cmd(c, timeout=240)
            except TimeoutError as e:
                r["notes"].append(f"state command timed out: {c[:60]}: {e}")
                g.con.send("\x03\n")
        state = g.text(start)
        with open(f"{w}/state-{name}.txt", "w") as f:
            f.write(state)
        m = re.findall(r"BKO-SEES disk=(\S*) parts=(\d+)", state)
        if m:
            r["sees"] = {"disk": m[-1][0], "parts": int(m[-1][1])}
        left = 60 - (time.monotonic() - t_shell)
        if left > 0:
            try:
                g.con.expect(re.compile(rb"\A\Z(?!x)x"), timeout=left, nudge="")
            except TimeoutError:
                pass
        r["maps"]["shell+60s"] = {k: map_written(o, lay) for k, (o, _, lay) in ovl.items()}
        start = g.pos()
        for c in (HOTPLUG_LATE if hotplug else STATE_LATE.get(plat, [])):
            g.cmd(c, timeout=120)
        late = g.text(start)
        with open(f"{w}/state-{name}.txt", "a") as f:
            f.write(f"\n#### 60 s after {'usbzoo was plugged in' if hotplug else 'the shell'}\n" + late)
        if hotplug:
            m = re.findall(r"BKO-HOTPLUG seen=(\S+) mounted=(\d+)", late)
            if m:
                r["hotplug"]["seen"], r["hotplug"]["mounted"] = m[-1][0] == "yes", int(m[-1][1]) > 0
        r["clean_off"] = g.poweroff(150)
    except Exception as e:      # noqa: BLE001
        r["error"] = f"{type(e).__name__}: {e}"
        log(f"{name}: {r['error']}")
    finally:
        g.kill()
        g.log.close()
    r["notes"] += g.notes + g.con.notes
    r["maps"]["off"] = {k: map_written(o, lay) for k, (o, _, lay) in ovl.items()}
    # Export, hash, compare.
    for label, (o, base, layout) in ovl.items():
        raw = f"{tmp}/{label}.raw"
        run("qemu-img", "convert", "-O", "raw", o, raw)
        hb, ha = hashes(base, layout), hashes(raw, layout)
        blocks = blocks_by_range(base, raw, layout)
        for p in layout["partitions"] + [{"n": None}]:
            key = f"p{p['n']}" if p["n"] is not None else "rest"
            pk = f"{label}:{key}"
            r["parts"][pk] = {"changed": hb[key] != ha[key], "blocks": len(blocks[key]),
                              "spans": rq.spans(blocks[key]) if blocks[key] else "",
                              "overlay": r["maps"]["off"].get(label, {}).get(key, 0)}
            if p["n"] is not None:
                r["parts"][pk]["before"] = facts(base, p)
                r["parts"][pk]["after"] = facts(raw, p)
        r["parts"][f"{label}:disk"] = {"changed": hb["disk"] != ha["disk"], "blocks": 0, "spans": "",
                                       "overlay": r["maps"]["off"].get(label, {}).get("disk", 0)}
        os.remove(raw)
        if r["maps"]["off"].get(label, {}).get("disk", 0) == 0:
            os.remove(o)
    with open(f"{w}/console-m-{name}.log", "rb") as f:
        whole = clean_text(f.read())
    r["explain"] = [l.strip() for l in whole.splitlines() if EXPLAIN.search(l) and "BKO-M" not in l][:150]
    log(f"done {name}: " + (r["error"] or "ok"))
    return r


# ---- Results -----------------------------------------------------------------------------

def write_job(run_: Run, r: dict, control: bool) -> None:
    name = f"{r['plat']} {r['mode']}"
    run_.line()
    run_.line(f"== {name} ({r['img']})" + (" -- the positive control: must show writes" if control else ""))
    if r.get("prep"):
        p = r["prep"]
        run_.line(f"   Haiku prep: clean shutdown={p['clean_shutdown']}, mount_server's record names {p.get('record_names')}"
                  + (f", error {p['error']}" if p["error"] else ""))
    if r.get("hotplug") is not None:
        h = r["hotplug"]
        run_.line(f"   hot plug: usbzoo plugged in at the shell: {h['plugged']}; Haiku saw it 60 s later: {h['seen']}; "
                  f"mounted: {h['mounted']}")
    if r["error"]:
        run_.line(f"   ERROR: {r['error']}")
    run_.line(f"   reached the shell in {r.get('boot_s', '?')} s; powered off by itself: {r['clean_off']}")
    s = r["sees"]
    run_.line(f"   sees the zoo: " + (f"disk {s['disk'] or '-'}, {s['parts']} partitions" if s else "UNKNOWN (no BKO-SEES line)"))
    for n in r["notes"]:
        run_.line(f"   note: {n}")
    run_.line(f"   {'range':18} {'shell':>8} {'+60s':>8} {'off':>8}  sha256   blocks  facts")
    for pk, v in r["parts"].items():
        label, key = pk.split(":")
        ms = [r["maps"].get(t, {}).get(label, {}).get(key, 0) for t in ("shell", "shell+60s", "off")]
        if not v["changed"] and not any(ms):
            continue
        cells = " ".join(f"{fmt_bytes(x) if x else '-':>8}" for x in ms)
        run_.line(f"   {pk:18} {cells}  {'CHANGED' if v['changed'] else 'same':8} {v['blocks']:>5}  {v['spans']}")
        if v.get("before") is not None and v["before"] != v.get("after"):
            run_.line(f"      facts: {v['before']}")
            run_.line(f"          -> {v['after']}")
    if not any(v["changed"] for v in r["parts"].values()) and not any(
            r["maps"].get("off", {}).get(l, {}).get("disk", 0) for l in r["maps"].get("off", {})):
        run_.line("   every range unchanged, no overlay writes")
    run_.line(f"   console lines (boot and state) that may explain writes:")
    for l in r["explain"][:80]:
        run_.line(f"      {l[:200]}")


def summary(run_: Run, results: list[dict], zoo: dict) -> None:
    run_.line()
    run_.line("== summary: platform x mode x range (unchanged, or CHANGED blocks/overlay bytes)")
    for r in results:
        changed = []
        for pk, v in r["parts"].items():
            if pk.endswith(":disk"):
                continue
            if v["changed"] or v["overlay"]:
                changed.append(f"{pk[4:] if pk.startswith('zoo:') else pk} {'CHANGED' if v['changed'] else 'written-same'} "
                               f"{v['blocks']}b/{fmt_bytes(v['overlay'])}")
        s = r["sees"]
        sees = f"sees {s['parts']}p" if s else "sees ?"
        head = f"{r['plat']:9} {r['mode']:5} {sees:9} "
        if r.get("hotplug") is not None:
            h = r["hotplug"]
            head += f"usbzoo {'NOT SEEN' if not h['seen'] else 'MOUNTED' if h['mounted'] else 'not mounted'}; "
        run_.line(head + (r["error"] + "; " if r["error"] else "") + ("unchanged" if not changed else ", ".join(changed)))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("work")
    ap.add_argument("--img", action="append", default=[], metavar="PLATFORM=TEST_IMG")
    ap.add_argument("--seed-imgs", action="append", default=[], metavar="PLATFORM=IMG",
                    help="seeder images (default: --img's for linux, freebsd, haiku, netbsd, openbsd)")
    ap.add_argument("--modes", default="bios,uefi")
    ap.add_argument("--reuse-seed", metavar="DIR")
    ap.add_argument("--only", help="measure only these platforms")
    ap.add_argument("--jobs", type=int, default=4, help="boots at once (default 4)")
    ap.add_argument("--port", type=int, default=2731, help="the Linux seed's SSH port")
    ap.add_argument("--seed-tries", type=int, default=3)
    ap.add_argument("--boot-timeout", type=float, default=480)
    ap.add_argument("--seed-only", action="store_true", help="seed, then stop")
    ap.add_argument("--seeders", help="seed only these OSes' partitions (a trial: the rest stay blank)")
    ap.add_argument("--hotplug-only", action="store_true",
                    help="Haiku: only the hot-plug case (no prep boot, no measured boots)")
    a = ap.parse_args()

    def pairs(xs: list[str]) -> dict[str, str]:
        out = {}
        for x in xs:
            k, _, v = x.partition("=")
            if k not in PLATFORMS or not v:
                sys.exit(f"bad PLATFORM=IMG: {x}")
            out[k] = os.path.abspath(v)
        return out
    a.imgs = pairs(a.img)
    a.seed_imgs = {**{k: v for k, v in a.imgs.items() if k in SEEDERS}, **pairs(a.seed_imgs)}
    a.work = os.path.abspath(a.work)
    os.makedirs(a.work, exist_ok=True)
    modes = a.modes.split(",")
    if any(m not in ("bios", "uefi") for m in modes):
        sys.exit("--modes: bios, uefi")
    only = set(a.only.split(",")) if a.only else set(PLATFORMS)
    run_ = Run(a)
    run_.line(f"#### ro-boot-zoo.py {time.strftime('%Y-%m-%d %H:%M:%S')} on {os.uname().nodename}")
    for k, v in a.imgs.items():
        run_.line(f"image {k}: {v}")

    if a.reuse_seed:
        zoo = reuse_seed(a, run_)
    else:
        zoo = make_blank(a.work)
        if not seed(a, run_, zoo):
            run_.line("SEED INCOMPLETE: a seeder failed (see seed-*.log and console-seed-*.log); measuring anyway")
            run_.fails.append("seed incomplete")
        with open(f"{a.work}/seed.json") as f:
            zoo = json.load(f)
    if a.seed_only:
        return 0 if not run_.fails else 2

    jobs = []
    for plat in PLATFORMS:
        if plat not in a.imgs or plat not in only:
            continue
        if not (a.hotplug_only and plat == "haiku"):
            for m in (["uefi"] if plat == "linux" else modes):
                jobs.append((plat, m, False))
        if plat == "haiku":
            # The hot-plug case: one boot, firmware plays no part in it.
            jobs.append((plat, "bios" if "bios" in modes else modes[0], True))
    preps: dict[str, dict] = {}
    if any(p == "haiku" and not h for p, _, h in jobs):
        threading.current_thread().name = "prep-haiku"
        log("Haiku prep boot")
        preps["haiku"] = haiku_prep(a, zoo, a.imgs["haiku"])
        p = preps["haiku"]
        run_.line()
        run_.line(f"== Haiku prep ({p['img']}): clean shutdown {p['clean_shutdown']}, error {p['error']}; "
                  f"mount_server's record names {p.get('record_names')} (prep-haiku-*.txt shows it)")
        threading.current_thread().name = "main"
    results: list[dict] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=a.jobs) as ex:
        futs = [ex.submit(measure, a, zoo, p, m, a.imgs[p], None if h else preps.get(p), h) for p, m, h in jobs]
        for f, (p, m, h) in zip(futs, jobs):
            try:
                results.append(f.result())
            except Exception:       # noqa: BLE001
                results.append({"plat": f"{p}-hotplug" if h else p, "mode": m, "img": "", "error": traceback.format_exc()[-800:],
                                "notes": [], "maps": {}, "sees": None, "clean_off": None, "parts": {}, "explain": []}
                               | ({"hotplug": {"plugged": False, "seen": None, "mounted": None}} if h else {}))
    with open(f"{a.work}/results.json", "w") as f:
        json.dump(results, f, indent=1)
    for r in results:
        write_job(run_, r, r["plat"] == "linux")
    summary(run_, results, zoo)
    run_.line()
    bad = []
    for r in results:
        changed = [pk for pk, v in r["parts"].items() if (v["changed"] or v["overlay"]) and not pk.endswith(":disk")]
        if r["plat"] == "linux":
            run_.check(f"control linux {r['mode']}: the pre-fix Linux image wrote ({len(changed)} ranges)", bool(changed))
            continue
        if r["error"] or not r["sees"] or r["sees"]["parts"] == 0:
            bad.append(f"{r['plat']} {r['mode']}: " + (r["error"] or "did not see the zoo"))
        if changed:
            bad.append(f"{r['plat']} {r['mode']}: " + ", ".join(changed))
        h = r.get("hotplug")
        if h is not None and (not h["plugged"] or not h["seen"] or h["mounted"] is not False):
            bad.append(f"{r['plat']} {r['mode']}: usbzoo " + ("MOUNTED" if h["mounted"] else
                                                             "not plugged in or not seen: the case is not valid"))
    run_.line("== result: " + ("nothing changed on any non-control platform" if not bad else
                              f"{len(bad)} platform/mode(s) wrote or are not valid: " + "; ".join(bad)))
    return 1 if bad or run_.fails else 0


if __name__ == "__main__":
    import signal
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        sys.exit(main())
    finally:
        for g in Guest.running:
            if g.proc.poll() is None:
                g.proc.kill()
        for v in rq.VM.running:
            if v.proc.poll() is None:
                v.proc.kill()
