#!/usr/bin/env python3
"""stick-update-check.py: `bko-backup stick update` proved on virtual USB sticks (docs/design/stick-update.md, "Tests").

  stick-update-check.py build OUT
  stick-update-check.py run RUN GUEST BUNDLE OLD_IMG NEW_IMG [--source GUEST2] [CASE...]
  stick-update-check.py list GUEST

build makes BUNDLE, the folder OUT: this checkout's bko-backup, this host's bko-holt and rustic-bko
(BKO_WORK/backup-bin), and the root test backup/tests/stick_update_root.rs, static.

run: OLD_IMG and NEW_IMG are two different rescue images for Linux from "make-img.sh --test", which the stick
runs of the other tests use too; they are only read.  GUEST, in BKO_WORK/vms, is the PC that the command runs on.
GUEST2 (ubuntu26-uefi), a plain UEFI guest, is the computer that is backed up.  A CASE is a name that `list`
prints, or the first words of several (refuse, cut-pull); none: all of GUEST's.

  W=~/backotter-work; D=$W/NAME-wt/testvm       (full paths: cmp-run.sh starts it in ~/backotter-work)
  WEAR_TAG=bko-backup:RUN $W/cmp-run.sh --reserve 3 6 $D/stick-update-check.py build OUT
  WEAR_TAG=bko-backup:RUN $W/cmp-run.sh --reserve 14 8 $D/stick-update-check.py run RUN debian13 OUT OLD_IMG NEW_IMG

Each run first makes its stick: OLD_IMG, a real backup of GUEST2 on it by this checkout's bko-stick-backup, and
every kind of setting.  Each case gets a copy of that stick.  It is a sparse file in TMPDIR, given to GUEST as a
USB stick by stick-write-tool.py, which takes nothing but a plain file: no USB device of this host is ever named
or touched.  What a stick holds is read here, from its file, by this script and mtools, and not by bko-backup.

The report has a line for each case; a case that fails doesn't end the run.  Exit 0 all passed; 1 not; 2 bad
usage, or something is missing.  Logs, and what each command said: BKO_WORK/stick-check/RUN.
"""

from __future__ import annotations

import argparse
import contextlib
import fcntl
import glob
import hashlib
import importlib.util
import json
import mmap
import os
import re
import shlex
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import time
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
TOP = os.path.dirname(HERE)
WORK = os.environ.get("BKO_WORK") or os.path.expanduser("~/backotter-work")
CHUNK = 4 << 20
MIB, GIB, SECTOR = 1 << 20, 1 << 30, 512
SBIN = os.environ.get("PATH", "") + ":/usr/sbin:/sbin"
TARGET = "x86_64-unknown-linux-gnu"


def load(name: str, *path: str):
    spec = importlib.util.spec_from_file_location(name, os.path.join(*path))
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


TOOL = os.path.join(HERE, "stick-write-tool.py")
tool = load("stick_write_tool", TOOL)
sbq = load("stick_backup_qemu", HERE, "realworld", "stick-backup-qemu.py")
gpt = load("img_gpt", TOP, "stick", "img_gpt.py")
boot_test = load("stick_boot_test", TOP, "stick", "boot-test.py")

# ---- The cases -----------------------------------------------------------------

HOWS = {"pull": "pulled out", "int": "Ctrl-C", "kill": "kill -9", "power": "the PC's power cut"}
WHENS = {
    "save": "while the settings are saved",
    "close1": "after the first write (the end's table lists the backups alone)",
    "close2": "after the second write (both tables do)",
    "write5": "at 5% of the writing",
    "write50": "at 50% of the writing",
    "compare": "while it compares",
    "open1": "after the first write of the full table (at the end)",
    "open2": "after the second (at the start), before the boot sector",
    "proof": "while the backups are opened again",
}
WHAT = {
    "root": "backup/tests/stick_update_root.rs passes as root",
    "update": "updated: compared byte for byte, the settings and the stick's ID back, partition 4 untouched",
    "no-serial": "without --serial: the list, and what to type",
    "refuse-words": "refused: no terminal; a serial number that isn't there",
    "refuse-sum": "refused: a wrong --sha256",
    "refuse-altered": "refused: one byte of the image altered; a broken table with its own right sum",
    "refuse-big": "refused: an old-layout stick, and the image too big for it",
    "refuse-twins": "refused: two sticks with one serial number",
    "refuse-password": "refused: three wrong passwords",
    "refuse-answer": "refused: an answer that isn't UPDATE",
    "refuse-no-p4": "refused: a stick without partition 4",
    "refuse-foreign": "refused: a partition 4 that isn't bko-stick-backup's (ext4, ext4 named BKOBACKUP, btrfs)",
    "refuse-mounted": "refused: its backups mounted; its settings mounted",
    "old-layout": "an old-layout stick, partition 4 right after partition 3, with room enough: updated",
    "other-pc": "pulled out at 50%, then finished on another PC, which has no saved copy",
    "after": "the updated stick starts by BIOS and UEFI, takes another backup, and the older one restores and starts",
}
for _h, _hw in HOWS.items():
    for _w, _ww in WHENS.items():
        WHAT[f"cut-{_h}-{_w}"] = f"{_hw} {_ww}; then the same command again"
REFUSALS = [c for c in WHAT if c.startswith("refuse-")]
FEW = ["update", "no-serial", "cut-pull-write50", "cut-int-compare", "cut-kill-open1", "cut-power-write50"]
GUESTS = {
    "debian13": [c for c in WHAT if c not in ("other-pc", "after")] + ["other-pc", "after"],
    "alpine325": FEW,       # no udev, busybox
    "kubuntu2604": FEW,     # a desktop's udisks
}


def chosen(guest: str, words: list[str]) -> list[str]:
    """GUEST's cases that WORDS name, in its own order."""
    there = GUESTS[guest]
    for w in words:
        if not any(c == w or c.startswith(w + "-") for c in there):
            raise SystemExit(f"stick-update-check: no case {w} on {guest}: {' '.join(there)}")
    return [c for c in there if not words or any(c == w or c.startswith(w + "-") for w in words)]


PW = sbq.PW
PASSWORD = ["say:Backup password of ", f"secret:{PW}\\n"]
ASKED = "say:Type UPDATE to go on"
UPDATE = [*PASSWORD, ASKED, "type:UPDATE\\n"]
NO_LIMITS = "bps-total=0,iops-write=0,iops-read=0"
SLOW = 25_000_000


ALL4 = "1,2,3,4"
# The partitions that the two tables list, at the start and at the end, at the moments between their writes.
TABLES = {"close1": (ALL4, "4"), "close2": ("4", "4"), "open1": ("4", ALL4), "open2": (ALL4, ALL4), "proof": (ALL4, ALL4)}


def moment(name: str, when: str, system: int, stick: str) -> list[str]:
    """The steps from the password to the moment WHEN on stick NAME, the file STICK; SYSTEM: the rescue system's
    bytes.  Linux makes one to nine writes of a table.  They come one a second here, so the next table isn't
    there yet when the file shows that one is."""
    go = "type:UPDATE\\n"
    shows = shlex.join(["python3", "-I", os.path.abspath(__file__), "await", stick, *TABLES.get(when, ())])
    first = [*PASSWORD, ASKED]
    return first + {
        "save": [f"limit:{name}:bps-total=10000000", go, f"next-read:{name}:{20 * MIB}"],
        "close1": [f"limit:{name}:iops-write=1", go, f"run:{shows}"],
        "close2": [f"limit:{name}:iops-write=1", go, f"run:{shows}"],
        "write5": [f"limit:{name}:bps-total={SLOW}", go, f"next-wrote:{name}:{system // 20}"],
        "write50": [f"limit:{name}:bps-total={SLOW}", go, f"next-wrote:{name}:{system // 2}"],
        "compare": [go, "say:comparing: 10%", f"limit:{name}:bps-total={SLOW}", "say:comparing: 30%"],
        "open1": [go, "say:comparing: 80%", f"limit:{name}:iops-write=1", f"run:{shows}"],
        "open2": [go, "say:comparing: 80%", f"limit:{name}:iops-write=1", f"run:{shows}"],
        "proof": [go, "say:comparing: 80%", f"limit:{name}:iops-write=1", f"run:{shows}",
                  f"limit:{name}:iops-read=20", "say:opened once more", "sleep:1"],
    }[when]


def cut_exit(how: str, when: str) -> str:
    """The exits that may follow (a pattern)."""
    if how == "power":
        return "0"          # (the tool's own: nobody is there to answer)
    if how == "kill":
        return "137"
    return "1|5" if (how, when) == ("pull", "proof") else "1"


def only_proof_left(how: str, when: str) -> bool:
    """Whether the rescue system is complete after the cut: Ctrl-C doesn't stop the last three writes."""
    return when == "proof" or how == "int" and when.startswith("open")


# ---- Sticks as files -----------------------------------------------------------

class Wrong(Exception):
    """A case doesn't hold: why."""


def next_data(fd: int, at: int, end: int) -> int:
    """The next byte from AT on that isn't in a hole of the file, at most END."""
    try:
        return min(os.lseek(fd, at, os.SEEK_DATA), end)
    except OSError:
        return end


@contextlib.contextmanager
def opened(*paths: str):
    fds = [os.open(p, os.O_RDONLY) for p in paths]
    try:
        yield fds
    finally:
        for fd in fds:
            os.close(fd)


def first_difference(a: str, a_at: int, b: str, b_at: int, n: int) -> int | None:
    """Where A's N bytes at A_AT first differ from B's at B_AT, counted from there; None: nowhere.  A byte past
    a file's end is a zero, as it is in a hole."""
    with opened(a, b) as (fa, fb):
        i = 0
        while i < n:
            i = min(next_data(fa, a_at + i, a_at + n) - a_at, next_data(fb, b_at + i, b_at + n) - b_at)
            k = min(CHUNK, n - i)
            if k <= 0:
                break
            x, y = os.pread(fa, k, a_at + i).ljust(k, b"\0"), os.pread(fb, k, b_at + i).ljust(k, b"\0")
            if x != y:
                return i + next(j for j in range(k) if x[j] != y[j])
            i += k
    return None


def fingerprint(path: str) -> str:
    """The sum of all of PATH's bytes, and its size; holes are passed over as the zeros they are."""
    h = hashlib.sha256()
    size = os.path.getsize(path)
    with opened(path) as (fd,):
        at = 0
        while (at := next_data(fd, at, size) // CHUNK * CHUNK) < size:
            b = os.pread(fd, CHUNK, at)
            if b.count(0) != len(b):
                h.update(struct.pack("<Q", at) + b)
            at += CHUNK
            if at >= size:
                break
    return f"{h.hexdigest()} {size}"


def copy_range(a: str, a_at: int, b: str, b_at: int, n: int) -> None:
    """A's N bytes at A_AT to B_AT of B, which has a hole there."""
    with open(a, "rb", buffering=0) as fa, open(plain(b), "r+b", buffering=0) as fb:
        i = 0
        while i < n:
            i = next_data(fa.fileno(), a_at + i, a_at + n) - a_at
            k = min(CHUNK, n - i)
            if k <= 0:
                break
            data = os.pread(fa.fileno(), k, a_at + i)
            if data.count(0) != len(data):
                os.pwrite(fb.fileno(), data, b_at + i)
            i += k


def plain(path: str) -> str:
    return tool.plain(path)


def copied(src: str, dst: str) -> str:
    subprocess.run(["cp", "--sparse=always", "--", src, dst], check=True)
    os.chmod(dst, 0o644)
    return dst


def tables(path: str) -> dict:
    """PATH's two partition tables, "start" and "end": each as img_gpt reads it, its sums checked, else None."""
    out = {}
    with open(path, "rb") as f:
        for name, lba in (("start", 1), ("end", os.path.getsize(path) // SECTOR - 1)):
            try:
                out[name] = gpt._header(f, lba)
            except gpt.Refused:
                out[name] = None
    return out


def awaited(path: str, start: str, end: str, seconds: int = 100) -> int:
    """Waits until PATH's two tables list START and END."""
    last = time.monotonic() + seconds
    while time.monotonic() < last:
        t = tables(path)
        if (listed(t["start"]), listed(t["end"])) == (start, end):
            return 0
        time.sleep(0.05)
    return 1


def entry(table: dict, n: int) -> bytes:
    """Partition N's entry; all zeros: there is none."""
    return bytes(table["entries"][(n - 1) * table["esize"]:n * table["esize"]])


def span(e: bytes) -> tuple[int, int]:
    """An entry's first byte, and the byte after its last."""
    first, last = struct.unpack_from("<QQ", e, 32)
    return first * SECTOR, (last + 1) * SECTOR


def listed(table: dict | None) -> str:
    """The partitions that TABLE lists, in a word."""
    return "bad" if table is None else ",".join(str(p[0]) for p in gpt.parts(table)) or "none"


def relaid(src: str, dst: str, start: int) -> str:
    """DST: the stick SRC with partition 4 moved to byte START, and as much smaller: a stick from when
    partition 4 began right after partition 3.  (A btrfs names no place outside its partition.)"""
    size = os.path.getsize(src)
    t = tables(src)
    first, end = span(entry(t["start"], 4))
    image_end = span(entry(t["start"], 3))[1]
    if not image_end <= start < first or start % MIB:
        raise Wrong(f"partition 4 can't be moved from byte {first} to {start}")
    less = (first - start) // SECTOR
    with open(dst, "wb") as f:
        f.truncate(size - less * SECTOR)
    copy_range(src, 0, dst, 0, image_end)
    copy_range(src, first, dst, start, end - first)
    last = os.path.getsize(dst) // SECTOR - 1
    with open(plain(dst), "r+b") as f:
        for name, me in (("start", 1), ("end", last)):
            h = t[name]
            at = 3 * h["esize"] + 32
            a, z = struct.unpack_from("<QQ", h["entries"], at)
            struct.pack_into("<QQ", h["entries"], at, a - less, z - less)
            usable = struct.unpack_from("<Q", h["raw"], 48)[0] - less
            entries = h["entries_lba"] - (less if name == "end" else 0)
            struct.pack_into("<QQ", h["raw"], 24, me, last if name == "start" else 1)
            struct.pack_into("<Q", h["raw"], 48, usable)
            struct.pack_into("<Q", h["raw"], 72, entries)
            head = gpt._finish(h, h["entries"])
            f.seek(entries * SECTOR)
            f.write(h["entries"])
            f.seek(me * SECTOR)
            f.write(head)
    if first_difference(src, first, dst, start, end - first) is not None or None in tables(dst).values():
        raise Wrong("the moved stick isn't right")
    return dst


# ---- Partition 3 ---------------------------------------------------------------

MTOOLS = dict(os.environ, MTOOLS_SKIP_CHECK="1", PATH=SBIN)
# What is the image's own in the folder backotter, and isn't kept.
SHIPPED = ("backotter/bin/", "backotter/README.txt", "backotter/stick.json", "backotter/stick-backup/")


def p3(img: str) -> str:
    return f"{img}@@{gpt.part(img, 3)[0] * SECTOR}"


def put_in(img: str, folder: str) -> None:
    """The files in FOLDER put into partition 3 of IMG."""
    names = sorted(os.path.join(folder, n) for n in os.listdir(folder))
    subprocess.run(["mcopy", "-s", "-o", "-i", p3(img), *names, "::/"], check=True, env=MTOOLS)


def tree(img: str, scratch: str) -> dict[str, bytes]:
    """Every file on IMG's partition 3, by its path."""
    shutil.rmtree(scratch, ignore_errors=True)
    os.makedirs(scratch)
    subprocess.run(["mcopy", "-s", "-n", "-i", p3(img), "::*", scratch + "/"], check=True, env=MTOOLS)
    out = {}
    for d, _, files in os.walk(scratch):
        for n in files:
            path = os.path.join(d, n)
            with open(path, "rb") as f:
                out[os.path.relpath(path, scratch)] = f.read()
    shutil.rmtree(scratch)
    return out


def kept(files: dict[str, bytes]) -> dict[str, bytes]:
    """Those of FILES, a stick's, that an update must keep."""
    return {p: b for p, b in files.items() if p.startswith("backotter/") and not p.startswith(SHIPPED)}


def settings_wrong(got: dict[str, bytes], image: dict[str, bytes], own: dict[str, bytes], stick_id: str) -> list[str]:
    """What is wrong with GOT, an updated stick's files: they must be IMAGE's and OWN, with that STICK_ID."""
    want = {**image, **own}
    bad = []
    for p in sorted(set(got) | set(want)):
        if p == "backotter/stick.json":
            continue
        if p not in got:
            bad.append(f"{p} is missing")
        elif p not in want:
            bad.append(f"{p} shouldn't be there")
        elif got[p] != want[p]:
            bad.append(f"{p} has other bytes")
    try:
        doc, shipped = (json.loads(f["backotter/stick.json"]) for f in (got, image))
    except (KeyError, ValueError) as e:
        return [*bad, f"stick.json: {e!r}"]
    if doc != {**shipped, "stick_id": stick_id}:
        bad.append(f"stick.json is {doc}, and the image's {shipped}, with the stick_id {stick_id}")
    return bad


def update_wrong(stick: str, before: str, image: str, own: dict[str, bytes], stick_id: str, scratch: str,
                 new_guids: bool = False) -> list[str]:
    """What is wrong with STICK, a file that held what BEFORE holds and was updated to IMAGE.  NEW_GUIDS: the old
    ones of partitions 1 to 3 were lost (finished on another PC), so they have new ones."""
    bad = []
    size = os.path.getsize(before)
    if os.path.getsize(stick) != size:
        return ["the stick's file has another size"]
    now, was = tables(stick), tables(before)
    new = tables(image)["start"]
    if None in now.values():
        return [f"its tables: start {listed(now['start'])}, end {listed(now['end'])}"]
    if now["start"]["entries"] != now["end"]["entries"]:
        bad.append("its two tables differ")
    for name, t in now.items():
        old = was[name] or was["end" if name == "start" else "start"]
        if t["raw"][56:72] != old["raw"][56:72]:
            bad.append(f"the disk's GUID is another ({name})")
        if was[name] and (t["entries_lba"], t["n"], t["raw"][24:56]) != (old["entries_lba"], old["n"], old["raw"][24:56]):
            bad.append(f"the table at the {name} has another place or size")
        if listed(t) != "1,2,3,4":
            bad.append(f"the table at the {name} lists {listed(t)}")
        if entry(t, 4) != entry(old, 4):
            bad.append(f"partition 4's entry changed ({name})")
        for n in (1, 2, 3):
            e, want, mine = entry(t, n), entry(new, n), entry(old, n)
            if e[:16] + e[32:] != want[:16] + want[32:]:
                bad.append(f"partition {n}'s entry isn't the image's ({name})")
            if new_guids and e[16:32] in (bytes(16), want[16:32], mine[16:32]):
                bad.append(f"partition {n}'s GUID isn't a new one ({name})")
            elif not new_guids and e[16:32] != mine[16:32]:
                bad.append(f"partition {n}'s GUID is another ({name})")
    start, config = span(entry(new, 1))[0], span(entry(new, 3))
    backups = span(entry(was["start"] or was["end"], 4))
    end_table = (was["end"] or now["end"])["entries_lba"] * SECTOR
    for what, a, at, n in (
        ("the boot sector isn't the image's", image, 0, SECTOR),
        ("partitions 1 and 2 aren't the image's", image, start, config[0] - start),
        ("something was written between partitions 3 and 4", before, config[1], backups[0] - config[1]),
        ("PARTITION 4 CHANGED", before, backups[0], backups[1] - backups[0]),
        ("something was written after partition 4", before, backups[1], end_table - backups[1]),
    ):
        where = first_difference(stick, at, a, at, n)
        if where is not None:
            bad.append(f"{what} (byte {at + where})")
    return bad + settings_wrong(tree(stick, scratch), tree(image, scratch), own, stick_id)


def cut_wrong(stick: str, before: str) -> list[str]:
    """What is wrong with STICK, a file, after a cut: its backups must be as BEFORE has them, and named."""
    was = tables(before)["start"]
    backups = span(entry(was, 4))
    bad = []
    where = first_difference(stick, backups[0], before, backups[0], backups[1] - backups[0])
    if where is not None:
        bad.append(f"PARTITION 4 CHANGED (byte {backups[0] + where})")
    now = tables(stick)
    if not any(t and entry(t, 4) == entry(was, 4) for t in now.values()):
        bad.append(f"NO GOOD TABLE NAMES PARTITION 4: start {listed(now['start'])}, end {listed(now['end'])}")
    return bad


def settings_gone(stick: str) -> bool:
    """Whether the table in force lists no partition 3."""
    now = tables(stick)
    return not any(entry(now["start"] or now["end"], 3))


def starts_nothing(stick: str) -> bool:
    with open(stick, "rb") as f:
        return f.read(440).count(0) == 440 and settings_gone(stick)


# ---- The PC that the command runs on -------------------------------------------

class Pc:
    """GUEST on an overlay in the scratch folder, with sticks plugged in and out."""

    def __init__(self, check: Check):
        self.c, self.pid, self.qemu, self.boots, self.ready = check, 0, "", 0, False
        self.sock, self.plugged = f"{check.t}/qmp", set()
        self.guest = check.a.guest
        self.home = f"{check.t}/work/vms/{self.guest}"
        src = f"{WORK}/vms/{self.guest}"
        os.makedirs(self.home)
        for f in ("id_ed25519", "vm-run-options", "console-passphrase", "uefi-vars.fd"):
            if os.path.exists(f"{src}/{f}"):
                shutil.copy2(f"{src}/{f}", self.home)
        self.key = f"{self.home}/id_ed25519"
        # (addr: near the end of the bus, as stick-write-check.sh has it, so the guest's own devices keep their places.)
        with open(f"{check.t}/usb.opt", "w") as f:
            f.write(f"-qmp unix:{self.sock},server=on,wait=off -device qemu-xhci,id=usb,addr=0x1c\n")
        self.ssh_words = ["ssh", *sbq.SSH_OPTS, "-o", "ServerAliveInterval=30", "-i", self.key, "-p", str(check.port)]
        with open(f"{check.t}/kill9", "w") as f:
            f.write(shlex.join([*self.ssh_words, "root@127.0.0.1",
                                ". /root/sw-lib.sh; kill -KILL $(stick_update)"]) + "\n")

    def lib(self, script: str, log: str, *args: str) -> tuple[int, str]:
        """SCRIPT by bash after vm-lib.sh.  (Its output goes to a file: the guest's QEMU may keep it open.)"""
        env = dict(os.environ, WORK=f"{self.c.t}/work", PATH=SBIN)
        with open(log, "ab+") as f:
            f.seek(0, os.SEEK_END)
            at = f.tell()
            r = subprocess.run(["bash", "-c", f'. "$1/vm-lib.sh"; shift; {script}', "vm-lib", HERE, *args],
                               stdin=subprocess.DEVNULL, stdout=f, stderr=f, env=env)
            f.seek(at)
            return r.returncode, f.read().decode(errors="replace")

    def boot(self, fresh: bool = False) -> None:
        disk = f"{self.home}/{self.guest}.qcow2"
        if fresh or not os.path.exists(disk):
            with contextlib.suppress(FileNotFoundError):
                os.remove(disk)
            self.ready = False
            subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b",
                            os.path.realpath(f"{WORK}/vms/{self.guest}/{self.guest}.qcow2"), disk], check=True)
        self.boots += 1
        self.plugged.clear()
        logs = f"{self.c.logs}/boot{self.boots}"
        rc, out = self.lib('vm_boot "$@" || exit 1; echo "PIDS $VM_PID $(vm_qemu_below "$VM_PID")"', logs + ".txt",
                           self.guest, str(self.c.port), logs, "--qemu-options", f"{self.c.t}/usb.opt")
        m = re.search(r"^PIDS (\d+) (\d+)$", out, re.M)
        if rc or not m:
            raise Wrong(f"{self.guest} doesn't start: {out.strip()[-300:]}")
        self.pid, self.qemu = int(m[1]), m[2]
        if not self.ready:
            self.install()
            self.ready = True

    def running(self) -> bool:
        with contextlib.suppress(OSError):
            os.kill(self.pid or -1 << 30, 0)
            return True
        return False

    def halt(self) -> None:
        if self.pid and self.running():
            self.lib("VM_PID=$1 VM_GUEST=$2 VM_PORT=$3 VM_KEY=$4; vm_halt", f"{self.c.logs}/halt.txt",
                     str(self.pid), self.guest, str(self.c.port), self.key)
        self.pid = 0
        self.plugged.clear()

    def run(self, script: str, timeout: int = 900, stdin: bytes = b"") -> subprocess.CompletedProcess:
        """SCRIPT in the guest, by sh, after sw-lib.sh."""
        words = [*self.ssh_words, "root@127.0.0.1", "sh -c " + shlex.quote(". /root/sw-lib.sh; " + script)]
        r = subprocess.run(words, input=stdin, capture_output=True, timeout=timeout)
        self.c.note_log(f"+ {script}\n{r.stdout.decode(errors='replace')}{r.stderr.decode(errors='replace')}[{r.returncode}]\n")
        return r

    def sh(self, script: str, timeout: int = 900) -> str:
        """As run; the case ends when it fails."""
        r = self.run(script, timeout)
        out = r.stdout.decode(errors="replace").strip()
        if r.returncode:
            why = (out or r.stderr.decode(errors="replace").strip()).splitlines()[-1:]
            raise Wrong(f"in the guest: {' '.join(why)} ({script.splitlines()[0][:100]})")
        return out

    def put(self, path: str, to: str, mode: str = "644") -> None:
        with open(path, "rb") as f:
            subprocess.run([*self.ssh_words, "root@127.0.0.1", f"cat >{shlex.quote(to)} && chmod {mode} {shlex.quote(to)}"],
                           stdin=f, check=True, timeout=900)

    def install(self) -> None:
        """BackOtter from BUNDLE, as its own `install` puts it there, and the new image."""
        b = self.c.a.bundle
        self.put(f"{HERE}/stick-guest-lib.sh", "/root/sw-lib.sh")       # (first: run and sh need it)
        self.sh("umask 077; mkdir -p /root/sw-new/linux-amd64 /root/i")
        self.put(f"{b}/SHA256SUMS", "/root/sw-new/SHA256SUMS")
        for n in ("bko-backup", "bko-holt", "rustic-bko"):
            self.put(f"{b}/linux-amd64/{n}", f"/root/sw-new/linux-amd64/{n}", "755")
        self.sh("/root/sw-new/linux-amd64/bko-backup install && rm -r /root/sw-new && echo /usr/local/lib/backotter >/root/sw-folder")
        script = '. /root/sw-lib.sh\ntrap : INT\n"$F/bko-backup" stick update "$@"\ns=$?; echo "SW-EXIT $s"; exit $s\n'
        self.run("cat >/root/su-run.sh", stdin=script.encode())
        self.put(self.c.a.new, self.c.img)

    def plug(self, name: str, serial: str = "") -> str:
        """Stick NAME's file plugged in; its kernel name."""
        was = set(self.sh("usb_disks").split())
        args = argparse.Namespace(speed=0, block=512, read_only=False, fixed=False, serial=serial or f"SU-{name.upper()}")
        path = plain(self.c.stick(name))
        tool.ask(self.sock, lambda q: tool.plug(q, name, path, args))
        self.plugged.add(name)
        for _ in range(60):
            if new := set(self.sh("usb_disks").split()) - was:
                self.sh("settle")
                return new.pop()
            time.sleep(0.5)
        raise Wrong(f"the guest doesn't see stick {name}")

    def unplug(self, name: str) -> None:
        if name in self.plugged:
            self.plugged.discard(name)
            with contextlib.redirect_stdout(sys.stderr):
                tool.ask(self.sock, lambda q: tool.unplug(q, name))
            time.sleep(1)


# ---- The run -------------------------------------------------------------------

class Check:
    def __init__(self, a: argparse.Namespace, cases: list[str]):
        self.a, self.cases, self.fails, self.step = a, cases, 0, 0
        self.case, self.notes, self.out = "", [], ""
        self.logs = f"{WORK}/stick-check/{a.run}"
        os.makedirs(self.logs)
        top = os.environ.get("TMPDIR") or ("/mnt/bko-ram" if os.path.isdir("/mnt/bko-ram") else "/bkoscratch/tmp")
        self.t = tempfile.mkdtemp(prefix=f"stick-check.{a.run}.", dir=top)
        self.img = f"/root/i/{os.path.basename(a.new)}"
        self.port = self.free_port()
        with open(f"{a.bundle}/COMMIT") as f:
            self.built = f.read().strip()
        with open(a.new, "rb") as f:
            self.sum = hashlib.file_digest(f, "sha256").hexdigest()
        new = tables(a.new)["start"]
        self.system = span(entry(new, 3))[1] - span(entry(new, 1))[0]
        self.base, self.own, self.stick_id = f"{self.t}/base.img", {}, ""
        self.pc: Pc | None = None
        src = f"{WORK}/vms/{a.source}"
        self.vm = argparse.Namespace(work=self.t, port=self.port, key=f"{self.t}/stick_key", vars=f"{self.t}/vars.fd", holt=None,
                                     holt_only_disk=False, guest=f"{src}/{a.source}.qcow2", guest_key=f"{src}/id_ed25519",
                                     work_max=None, keep_failed=False)
        self.res = sbq.Results(self.t)
        sbq.JANITOR = self.janitor = sbq.Janitor(self.vm, self.res)

    def free_port(self) -> int:
        for port in range(2720, 2730):
            # (stick-write-check.sh's locks: held to the end, as a run beside this one may not listen yet.)
            self.lock = open(f"/run/lock/stick-check.{port}", "a")
            try:
                fcntl.flock(self.lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                continue
            if not subprocess.run(["ss", "-Hltn", f"sport = :{port}"], capture_output=True, text=True).stdout.strip():
                return port
        raise SystemExit("stick-update-check: no free port of 2720-2729")

    # -- What is said

    def say(self, line: str) -> None:
        print(line, flush=True)
        with open(f"{self.logs}/report.txt", "a") as f:
            f.write(line + "\n")

    def note(self, text: str) -> None:
        self.notes.append(text)
        self.note_log(f"NOTE {text}\n")

    def note_log(self, text: str) -> None:
        with open(f"{self.logs}/{self.case or 'setup'}.log", "a") as f:
            f.write(time.strftime("%H:%M:%S ") + text)

    def need(self, bad: list[str]) -> None:
        if bad:
            raise Wrong("; ".join(bad[:8]) + (f"; and {len(bad) - 8} more" if len(bad) > 8 else ""))

    # -- Sticks

    def stick(self, name: str) -> str:
        return f"{self.t}/{name}.img"

    def fresh(self, name: str) -> str:
        return copied(self.base, self.stick(name))

    def make_base(self) -> None:
        """The stick that every case starts from: the old image, a real backup, and every kind of setting."""
        a, v = self.a, self.vm
        for key in (v.key, f"{self.t}/host_key"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "stick-update-check", "-f", key], check=True)
        shutil.copy(f"{sbq.OVMF}/{sbq.VARS}", v.vars)
        copied(a.old, self.base)
        subprocess.run([sbq.ADD_KEY, "--host-key", f"{self.t}/host_key", self.base, v.key + ".pub"], check=True, capture_output=True)
        os.truncate(self.base, 16 * GIB)
        internal = sbq.overlay(f"{self.t}/base-internal.qcow2", v.guest)
        vm = sbq.VM(v, "base", [raw_usb(self.base), sbq.nvme(internal)])
        try:
            self.need([] if vm.wait_ssh() else ["the old image doesn't start"])
            vm.inject()
            rc, out = vm.tool("base", "--password-file /run/sbk-pw")
            self.need([] if rc == 0 and "RESULT: PASS" in out else [f"bko-stick-backup: exit {rc}: {out.strip()[-400:]}"])
        finally:
            vm.stop()
        os.remove(internal)
        folder = f"{self.t}/settings"
        write_settings(folder)
        put_in(self.base, folder)
        shutil.rmtree(folder)
        files = tree(self.base, f"{self.t}/tree")
        self.own = kept(files)
        self.stick_id = json.loads(files["backotter/stick.json"])["stick_id"]
        uuid.UUID(self.stick_id)
        t = tables(self.base)
        self.need([] if None not in t.values() and listed(t["start"]) == "1,2,3,4" else ["the base stick's tables are bad"])
        at, end = span(entry(t["start"], 4))
        self.need([] if at == sbq.P4_START else [f"partition 4 starts at byte {at}, not 5 GiB in"])
        self.say(f"ok    the stick: {os.path.basename(a.old)}, a backup of {a.source} by bko-stick-backup, {len(self.own)} files of its "
                 f"own; partition 4 at {at // MIB} MiB, {(end - at) // MIB} MiB; {os.stat(self.base).st_blocks * 512 / GIB:.1f} GiB of bytes")

    def checked(self, name: str, before: str = "", settings: bool = True) -> None:
        """Stick NAME, pulled out, is the updated stick that BEFORE was.  Not SETTINGS: they were lost."""
        self.pc.unplug(name)
        own = self.own if settings else {}
        self.need(update_wrong(self.stick(name), before or self.base, self.a.new, own, self.stick_id, f"{self.t}/tree", not settings))

    def nothing_left(self) -> None:
        self.pc.sh('for d in "$PENDING"/*; do [ ! -e "$d" ] || fail "left on the PC: $d"; done; '
                   '! grep -s stick-update /sys/block/loop*/loop/backing_file || fail "a loop device is left"')

    # -- The command

    def update(self, want: str, steps: list[str], *words: str, seconds: int = 900) -> None:
        """`stick update WORDS` at a terminal, with the tool's STEPS.  WANT: a pattern for its exit."""
        self.step += 1
        self.out = f"{self.logs}/{self.case}.{self.step}.txt"
        self.note_log(f"+ stick update {shlex.join(words)} (want {want}; {self.out})\n")
        with open(self.out, "ab") as log:
            try:
                rc = tool.typed(self.pc.sock, log, seconds, steps,
                                [*self.pc.ssh_words, "-tt", "root@127.0.0.1", f"sh /root/su-run.sh {shlex.join(words)}"])
            except SystemExit as e:
                rc = e.code
        if PW in self.text():
            raise Wrong("THE PASSWORD IS IN ITS OUTPUT")
        if not re.fullmatch(want, str(rc)):
            raise Wrong(f"exit {rc}, want {want}: {' '.join(self.text().split())[-500:]}")

    def words(self, serial: str = "SU-A", **other: str) -> list[str]:
        return ["--sha256", other.get("sum", self.sum), "--serial", serial, other.get("img", self.img)]

    def text(self) -> str:
        with open(self.out, errors="replace") as f:
            return f.read()

    def said(self, *texts: str) -> None:
        self.need([f"it didn't say: {t}" for t in texts if t not in self.text()])

    def unsaid(self, *texts: str) -> None:
        self.need([f"it said: {t}" for t in texts if t in self.text()])

    def refused(self, want: str, texts: list[str], names: str, steps: list[str], *words: str, asks: bool = False) -> None:
        """Refused: exit WANT, TEXTS said, and not a byte of the sticks NAMES changed."""
        before = {n: fingerprint(self.stick(n)) for n in names.split()}
        self.update(want, steps, *words, seconds=300)
        self.said(*texts)
        if not asks:
            self.unsaid("Type UPDATE")
        self.pc.sh("sync")
        self.need([f"STICK {n} CHANGED" for n, s in before.items() if fingerprint(self.stick(n)) != s])
        self.nothing_left()

    def finished(self, name: str, before: str = "", settings: bool = True) -> None:
        """What a whole update says and leaves."""
        self.said("The stick is updated: ", ": proven. Its 1 backup opened with the password.", "You can take the stick out.")
        self.nothing_left()
        self.checked(name, before, settings)

    # -- The cases

    def case_root(self) -> None:
        self.pc.put(f"{self.a.bundle}/stick_update_root", "/root/stick_update_root", "755")
        self.pc.sh("tool mkfs.btrfs btrfs-progs; tool losetup util-linux")
        out = self.pc.sh("/root/stick_update_root 2>&1")
        m = re.search(r"^stick_update_root: ok \((\d+) checks\)$", out, re.M)
        self.need([] if m and "skipped" not in out else [out[-400:]])
        self.note(f"{m[1]} checks")

    def case_update(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        self.update("0", UPDATE, *self.words())
        self.said("This stick's rescue system will be replaced: ", "Its backups are kept, and not written to:", "NOT signed",
                  "LOST from its settings partition: backotter/stick-backup", "Its settings and its ID are on it, as before.")
        self.pc.sh("n=$(cat /sys/block/$(usb_disks)/*/partition | wc -l); [ $n = 4 ] || fail \"Linux shows $n partitions\"")
        self.finished("a")

    def case_no_serial(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        type_this = f"To update it: sudo bko-backup stick update --sha256 {self.sum} --serial SU-A {self.img}"
        self.refused("0", ["a BackOtter stick with backups", 'named "drawer stick"', type_this], "a", [], "--sha256", self.sum, self.img)
        self.refused("0", ["To update it: sudo bko-backup stick update --serial SU-A IMAGE"], "a", [])

    def case_refuse_words(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        self.refused("4", ["no disk with the serial number NOT-THERE is plugged in"], "a", [], *self.words("NOT-THERE"))
        before = fingerprint(self.stick("a"))
        r = self.pc.run(f"sh /root/su-run.sh {shlex.join(self.words())} 2>&1 </dev/null")
        self.need([] if r.returncode == 2 and b"at a terminal, and there is none" in r.stdout else [f"no terminal: exit {r.returncode}"])
        self.need([] if fingerprint(self.stick("a")) == before else ["STICK a CHANGED"])

    def case_refuse_sum(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        wrong = ("0" if self.sum[0] != "0" else "1") + self.sum[1:]
        self.refused("1", [f"its SHA-256 sum is {self.sum}, not {wrong}", "Nothing was written to the stick"], "a", [], *self.words(sum=wrong))

    def case_refuse_altered(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        # (In place, and put back: the guest needs no second copy.  600: in the first table's header.)
        for at in (40_000_000, 600):
            put = f"dd of={self.img} bs=1 seek={at} conv=notrunc 2>/dev/null"
            self.pc.sh(f"dd if={self.img} bs=1 skip={at} count=1 of=/root/byte 2>/dev/null; "
                       f"if [ \"$(od -An -tx1 /root/byte)\" = ' 78' ]; then printf y; else printf x; fi | {put}")
            altered = self.pc.sh(f"sha256sum {self.img}").split()[0]
            try:
                self.need([] if altered != self.sum else ["the image wasn't altered"])
                self.refused("1", [f"its SHA-256 sum is {altered}, not {self.sum}"], "a", [], *self.words())
                if at == 600:
                    self.refused("3", ["can't be put on the stick: "], "a", [], *self.words(sum=altered))
            finally:
                self.pc.sh(f"{put} </root/byte")
        self.need([] if self.pc.sh(f"sha256sum {self.img}").split()[0] == self.sum else ["the image isn't back"])

    def old_start(self, room: bool) -> int:
        """Where partition 4 is right after partition 3: of the old image, or (ROOM) of the bigger one."""
        old, new = (span(entry(tables(i)["start"], 3))[1] for i in (self.a.old, self.a.new))
        end = max(old, new) if room else old
        return -(-end // MIB) * MIB

    def case_refuse_big(self) -> None:
        start = self.old_start(room=False)
        over = span(entry(tables(self.a.new)["start"], 3))[1] - start
        if over <= 0:
            raise Wrong("NEW_IMG fits right after OLD_IMG's partition 3: this proves nothing. Take a smaller OLD_IMG")
        relaid(self.base, self.stick("a"), start)
        self.pc.plug("a")
        self.refused("3", [f"{-(-over // MIB)} MiB are missing", "it still restores them"], "a", [], *self.words())
        self.note(f"partition 4 at {start // MIB} MiB")

    def case_refuse_twins(self) -> None:
        self.fresh("a")
        self.fresh("b")
        self.pc.plug("a", "TWIN")
        self.pc.plug("b", "TWIN")
        text = "2 disks have the serial number TWIN: "
        self.refused("3", [text, "Take all but the right one out"], "a b", [], *self.words("TWIN"))
        self.refused("3", [text], "a b", [], "--sha256", self.sum, self.img)

    def case_refuse_password(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        wrong = ["say:Backup password of ", "type:not the password\\n"] * 3
        self.refused("3", ["3 passwords were tried, and none opens the backups of ", "Nothing was written"], "a", wrong, *self.words())

    def case_refuse_answer(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        for answer in ("update\\n", "\\n", "yes\\n"):
            self.refused("3", ["UPDATE wasn't typed. Nothing was written to the stick"], "a", [*PASSWORD, ASKED, f"type:{answer}"],
                         *self.words(), asks=True)

    def case_refuse_no_p4(self) -> None:
        os.truncate(copied(self.a.old, self.stick("a")), 4 * GIB)
        self.pc.plug("a")
        self.refused("3", ["it has no partition 4 with backups", "Use bko-backup stick write"], "a", [], *self.words())

    def case_refuse_foreign(self) -> None:
        for kind, name in (("ext4", "DATA"), ("ext4", "BKOBACKUP"), ("btrfs", "BKOBACKUP")):
            stick = copied(self.a.old, self.stick("a"))
            os.truncate(stick, 4 * GIB)
            subprocess.run(["sfdisk", "-q", "--append", stick], input=f"size=400MiB, type=L, name={name}\n", text=True, check=True,
                           env=dict(os.environ, PATH=SBIN))
            at, end = span(entry(tables(stick)["start"], 4))
            fs = f"{self.t}/foreign"
            with open(fs, "wb") as f:
                f.truncate(end - at)
            subprocess.run([f"mkfs.{kind}", "-q", *(["-F"] if kind == "ext4" else []), "-L", name, fs], check=True,
                           env=dict(os.environ, PATH=SBIN))
            copy_range(fs, 0, stick, at, end - at)
            os.remove(fs)
            self.pc.plug("a")
            self.refused("3", ["its partition 4 wasn't made by bko-stick-backup"], "a", [], *self.words())
            self.pc.unplug("a")

    def case_refuse_mounted(self) -> None:
        self.fresh("a")
        dev = self.pc.plug("a")
        for what, n in (("-t btrfs -o ro,nologreplay", 4), ("-t vfat -o ro", 3)):
            self.pc.sh(f"mkdir -p /mnt/su; mount {what} /dev/{dev}{n} /mnt/su")
            try:
                self.refused("3", [f"it is in use (/dev/{dev}{n} ", "Nothing was written to the stick"], "a", [], *self.words())
                self.pc.sh("grep -q ' /mnt/su ' /proc/mounts || fail 'it was unmounted'")
            finally:
                self.pc.sh("umount /mnt/su")

    def case_old_layout(self) -> None:
        start = self.old_start(room=True)
        relaid(self.base, self.stick("old"), start)
        copied(self.stick("old"), self.stick("a"))
        self.pc.plug("a")
        self.update("0", UPDATE, *self.words())
        self.finished("a", self.stick("old"))
        free = start - span(entry(tables(self.a.new)["start"], 3))[1]
        self.note(f"partition 4 at {start // MIB} MiB, {free // 1024} KiB after the new partition 3")

    def cut(self, how: str, when: str) -> None:
        """The command cut, and what it leaves looked at.  The stick is plugged in still after Ctrl-C and kill."""
        pc, stick = self.pc, self.stick("a")
        end = {"pull": [f"run:python3 -I {shlex.quote(TOOL)} unplug {shlex.quote(pc.sock)} a"], "int": ["type:\\3"],
               "kill": [f"run:sh {self.t}/kill9"], "power": [f"run:kill -KILL {pc.qemu}", "end:"]}[how]
        if how in ("int", "kill"):
            end += ["say:SW-EXIT", f"limit:a:{NO_LIMITS}"]
        self.update(cut_exit(how, when), [*moment("a", when, self.system, stick), *end], *self.words())
        if how == "pull":
            pc.plugged.discard("a")
        elif how == "power":
            for _ in range(30):
                if not pc.running():
                    break
                time.sleep(1)
            pc.boot()
        else:
            pc.sh("sync")
        now = tables(stick)
        self.note(f"after the cut its tables list: start {listed(now['start'])}, end {listed(now['end'])}"
                  + ("; no boot code" if starts_nothing(stick) else ""))
        last = [x for x in self.text().splitlines() if x.startswith("bko-backup: ")]
        if last and how != "power":
            self.note(f"it said: {last[-1][:300]}")
        self.need(cut_wrong(stick, self.base))
        if how in ("pull", "power") and when in TABLES:
            # (At the first of two writes the other table may be half written.)
            # (Not asked of Ctrl-C and kill: a write that Linux has already lands all the same.)
            got = listed(now["start"]), listed(now["end"])
            self.need([] if got == TABLES[when] or when.endswith("1") and got[1] == TABLES[when][1] else ["the cut wasn't at that moment"])
        if when == "save":
            self.need([] if fingerprint(stick) == fingerprint(self.base) else ["THE STICK CHANGED before anything was to be written"])
            pc.sh('for f in "$PENDING"/*/started; do [ ! -e "$f" ] || fail "$f is there"; done')
            return
        pc.sh('for f in "$PENDING"/*/started; do [ -e "$f" ] || fail "no saved copy on the PC"; done; ls -lR "$PENDING"')
        if when.startswith("write") or when == "compare":
            self.need([] if starts_nothing(stick) else ["the half-written stick may start a computer"])
        if only_proof_left(how, when):
            self.need(update_wrong(stick, self.base, self.a.new, self.own, self.stick_id, f"{self.t}/tree"))

    def case_cut(self, how: str, when: str) -> None:
        self.fresh("a")
        self.pc.plug("a")
        self.cut(how, when)
        gone = settings_gone(self.stick("a"))
        if how in ("pull", "power"):
            self.pc.plug("a")
        proof = only_proof_left(how, when)
        began = time.monotonic()
        self.update("0", PASSWORD if proof else UPDATE, *self.words())
        if proof:
            self.said("The rescue system on the stick is complete already. Only the proof of its backups was missing.")
            self.unsaid("Type UPDATE")
        elif gone:
            self.said("An update of it was stopped. Its settings, saved here on ")
        self.finished("a")
        self.note(f"the second run took {time.monotonic() - began:.0f} s")

    def case_other_pc(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        self.cut("pull", "write50")
        self.pc.halt()
        self.pc.boot(fresh=True)
        self.pc.plug("a")
        asked = [*PASSWORD, "say:type NOSETTINGS"]
        before = fingerprint(self.stick("a"))
        self.update("3", [*asked, "type:UPDATE\\n"], *self.words())
        self.said("This stick's settings are missing", "If it was started on another computer, finish it there", "NOSETTINGS wasn't typed")
        self.need([] if fingerprint(self.stick("a")) == before else ["THE STICK CHANGED"])
        self.update("0", [*asked, "type:NOSETTINGS\\n", ASKED, "type:UPDATE\\n"], *self.words())
        self.said("Its settings were lost, and it has new ones.")
        self.finished("a", settings=False)

    def case_after(self) -> None:
        self.fresh("a")
        self.pc.plug("a")
        self.update("0", UPDATE, *self.words())
        self.finished("a")
        self.pc.halt()
        os.remove(f"{self.pc.home}/{self.pc.guest}.qcow2")      # (room; a later boot makes it anew)
        v, res, stick = self.vm, self.res, raw_usb(self.stick("a"))
        built = built_of(self.a.new)
        internal = sbq.overlay(f"{self.t}/after-internal.qcow2", v.guest)
        sbq.seed_guest(v, res, "after", internal, "echo newer >/root/su-marker")
        for name, uefi in (("BIOS", False), ("UEFI", True)):
            vm = sbq.VM(v, f"after-{name}", [stick, sbq.nvme(internal)], uefi=uefi)
            try:
                up = res.check("after", vm.wait_ssh(), f"the updated stick starts by {name}, and lets its saved key in")
                if not up:
                    continue
                here = vm.root("cat /cdrom/.disk/backotter.json; cat /proc/cmdline").stdout
                res.check("after", f'"{built}"' in here, f"{name}: it is the new rescue system, built {built}")
                res.check("after", "console=ttyS0" not in here, f"{name}: its saved boot.env chose the entry")
                scan = subprocess.run(["ssh-keyscan", "-t", "ed25519", "-p", str(self.port), "127.0.0.1"], capture_output=True, text=True)
                with open(f"{self.t}/host_key.pub") as f:
                    res.check("after", f.read().split()[1] in scan.stdout, f"{name}: it has its saved host key")
                if uefi:
                    vm.inject()
                    older = snapshot_ids(vm)
                    rc, out = vm.tool("after", "--password-file /run/sbk-pw")
                    res.check("after", rc == 0 and "RESULT: PASS" in out, f"bko-stick-backup adds a backup, exit {rc}")
                    both = snapshot_ids(vm)
                    res.check("after", len(older) == 1 and len(both) == 2 and older < both, f"{len(older)} backup before, {len(both)} now")
            finally:
                vm.stop()
        self.need(res.fails.get("after", []))
        os.remove(internal)
        blank = f"{self.t}/after-blank.qcow2"
        sbq.qimg("create", "-q", "-f", "qcow2", blank, str(sbq.virtual_size(v.guest)))
        vm = sbq.VM(v, "after-restore", [stick, sbq.nvme(blank)])
        try:
            res.check("after", vm.wait_ssh(), "the stick starts beside a blank disk")
            vm.inject()
            sbq.restore(vm, res, "after", snapshot=older.pop())
        finally:
            vm.stop()
        out = sbq.restored_boot(v, res, "after", blank, "test -e /root/su-marker && echo MARKER || echo NO-MARKER")
        res.check("after", "NO-MARKER" in out, "it is the older backup: the newer one's file isn't there")
        self.need(res.fails.get("after", []))
        self.note("; ".join(x[11:].strip() for x in open(res.path).read().splitlines() if x.startswith("after ok")))

    # -- All of it

    def one(self, case: str) -> None:
        self.case, self.step, self.notes = case, 0, []
        began = time.monotonic()
        why = ""
        try:
            if self.pc is None:
                self.pc = Pc(self)
            if not self.pc.running():
                self.pc.boot()
            if case.startswith("cut-"):
                self.case_cut(*case.split("-")[1:])
            else:
                getattr(self, "case_" + case.replace("-", "_"))()
        except (Wrong, tool.qmp.Fail, subprocess.SubprocessError, OSError, sbq.WorkFull, RuntimeError, ValueError, KeyError) as e:
            why = str(e) if isinstance(e, Wrong) else repr(e)
        took = time.monotonic() - began
        extra = " ".join(f"({n})" for n in self.notes)
        if why:
            self.fails += 1
            self.say(f"FAIL  {case}: {WHAT[case]}: {why} {extra} [{took:.0f} s]")
        else:
            self.say(f"ok    {case}: {WHAT[case]} {extra} [{took:.0f} s]")
        self.clean(bool(why))

    def clean(self, failed: bool) -> None:
        """After a case, whatever became of it."""
        pc = self.pc
        try:
            if pc and pc.running():
                if failed:
                    pc.run("dmesg | tail -n 60")
                for name in sorted(pc.plugged):
                    pc.unplug(name)
                pc.sh("umount /mnt/su 2>/dev/null; clean", 120)
        except (Wrong, tool.qmp.Fail, subprocess.SubprocessError, OSError) as e:
            self.say(f"note  the PC is started again after {self.case}: {e!r}"[:300])
            pc.halt()
        for f in [*glob.glob(f"{self.t}/[a-z].img"), self.stick("old"), *glob.glob(f"{self.t}/after-*.qcow2")]:
            with contextlib.suppress(FileNotFoundError):
                os.remove(f)

    def all(self) -> int:
        a = self.a
        self.say(f"stick-update-check {a.run}: {a.guest}, {os.uname().nodename}, {time.strftime('%FT%TZ', time.gmtime())}: {' '.join(self.cases)}")
        self.say(f"      bko-backup {file_sum(a.bundle + '/linux-amd64/bko-backup')[:16]}, built from {self.built}; "
                 f"{os.path.basename(a.old)} to {os.path.basename(a.new)}")
        began = time.monotonic()
        try:
            self.make_base()
            self.say(f"      [{time.monotonic() - began:.0f} s]")
        except (Wrong, subprocess.SubprocessError, OSError, RuntimeError, ValueError, KeyError) as e:
            self.say(f"FAIL  the stick to start from: {e}"[:900])
            self.fails += 1
        else:
            for case in self.cases:
                self.one(case)
        self.say(f"      most of the scratch folder in use: {self.janitor.peak / GIB:.1f} GiB")
        self.say("RESULT: PASS" if not self.fails else f"RESULT: FAIL ({self.fails}; logs in {self.logs})")
        return 1 if self.fails else 0

    def end(self) -> None:
        self.janitor.stop.set()
        for vm in list(sbq.VM.running):
            vm.kill()
        if self.pc:
            self.pc.halt()
        for f in [*glob.glob(f"{self.t}/*.log"), *glob.glob(f"{self.t}/*.out"), f"{self.t}/results.txt"]:
            with contextlib.suppress(FileNotFoundError):
                shutil.copy(f, self.logs)
        shutil.rmtree(self.t, ignore_errors=True)


def raw_usb(path: str) -> list[str]:
    """The stick PATH, a plain file, for a VM that starts from it."""
    words = sbq.usb("stick", plain(path))
    words[1] = words[1].replace("format=qcow2", "format=raw")
    return words


def snapshot_ids(vm) -> set[str]:
    r = vm.root("mkdir -p /mnt/sc && mount -o ro LABEL=BKOBACKUP /mnt/sc && ls /mnt/sc/backotter/machines/*/repo/snapshots; umount /mnt/sc")
    return set(re.findall(r"^[0-9a-f]{64}$", r.stdout, re.M))


def built_of(img: str) -> str:
    """When IMG was built, as its marker says."""
    with open(img, "rb") as f, mmap.mmap(f.fileno(), 0, prot=mmap.PROT_READ) as m:
        found = re.search(rb'"built": *"([^"]+)"', m)
        if not found:
            raise Wrong(f"{img} has no marker with a time")
        return found[1].decode()


def write_settings(folder: str) -> None:
    """One of everything that a stick can have of its own (the keys are on it already), and 60 MiB of a report,
    so that saving takes a while."""
    top = f"{folder}/backotter"
    for d in ("machines", "reports", "realworld/20261230-101500"):
        os.makedirs(f"{top}/{d}")
    with open(f"{top}/boot.env", "wb") as f:
        f.write(boot_test.grub_env_block({"bko_default": "other>bko-rescue", "bko_timeout": "5"}))
    with open(f"{top}/settings.json", "w") as f:
        json.dump({"format": "backotter-settings", "schema": 1, "name": "drawer stick", "machines": {}}, f, indent=2)
    for n in range(2):
        m = f"{top}/machines/{uuid.uuid5(uuid.NAMESPACE_DNS, f'stick-update-check {n}')}"
        os.makedirs(f"{m}/restore-logs")
        text = json.dumps({"of": n}) + "\n"
        for path, what in (("system.json", text), ("system.json.sha256", f"{hashlib.sha256(text.encode()).hexdigest()}  system.json\n"),
                           ("restore-logs/2026-12-01.log", f"a log of {n}\n")):
            with open(f"{m}/{path}", "w") as f:
                f.write(what)
    with open(f"{top}/reports/a long report.txt", "wb") as f:
        f.write(os.urandom(60 * MIB))
    for path, text in (("realworld/20261230-101500/log.txt", "a log\n"), ("my own notes.txt", "a person's file\n"), (".hidden", "hidden\n")):
        with open(f"{top}/{path}", "w") as f:
            f.write(text)


def file_sum(path: str) -> str:
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def commit() -> str:
    """This checkout's commit, and whether backup/ has changes: git's word, or the file COMMIT that came with a copy."""
    with contextlib.suppress(OSError), open(f"{TOP}/COMMIT") as f:
        return f.read().strip()
    r, d = (subprocess.run(["git", "-C", TOP, *w], capture_output=True, text=True)
            for w in (["rev-parse", "HEAD"], ["status", "--porcelain", "--", "backup"]))
    return (r.stdout.strip() or "a tree without a commit") + (", with uncommitted changes" if d.stdout.strip() else "")


def build(out: str) -> int:
    """BUNDLE (the header)."""
    out = os.path.abspath(out)
    have = f"{WORK}/backup-bin/linux-amd64"
    if os.path.exists(out):
        raise SystemExit(f"stick-update-check: {out} is there")
    top = os.environ.get("TMPDIR") or "/mnt/bko-ram"
    t = tempfile.mkdtemp(prefix="stick-update-build.", dir=top)
    script = f"{HERE}/holttest1d/build-holt.sh"
    with open(script) as f:
        flag = re.search(r"^UNROLL_FIX='(.*)'$", f.read(), re.M)[1]
    try:
        env = dict(os.environ, TMPDIR=t, HOLT_CRATE="backup", HOLT_SRC=TOP, HOLT_OUT=f"{t}/out", HOLT_LOGS=f"{t}/logs")
        if subprocess.run([script, "linux"], env=env).returncode:
            return 1
        # The root test, from the same copy of the sources, with the same Rust and flags.
        env = dict(os.environ, RUSTUP_TOOLCHAIN=os.environ.get("HOLT_RUST_TOOLCHAIN", "1.95.0"), CARGO_TARGET_DIR=f"{t}/backup-target",
                   RUSTFLAGS=f"-C target-feature=+crt-static {flag}")
        r = subprocess.run([os.path.expanduser("~/.cargo/bin/cargo"), "test", "--release", "--offline", "--target", TARGET, "--test",
                            "stick_update_root", "--no-run", "--message-format=json"], cwd=f"{t}/backup-src/backup", env=env,
                           stdout=subprocess.PIPE, text=True)
        exe = [m["executable"] for m in map(json.loads, filter(lambda x: x.startswith("{"), r.stdout.splitlines()))
               if m.get("executable") and m["target"]["name"] == "stick_update_root"]
        if r.returncode or not exe:
            return 1
        part = f"{out}.part"
        os.makedirs(f"{part}/linux-amd64")
        for path in (f"{t}/out/bko-backup", f"{have}/bko-holt", f"{have}/rustic-bko"):
            shutil.copy2(path, f"{part}/linux-amd64/")
        shutil.copy2(exe[0], f"{part}/stick_update_root")
        names = ("bko-backup", "bko-holt", "rustic-bko")
        with open(f"{part}/COMMIT", "w") as f:
            f.write(commit() + "\n")
        with open(f"{part}/SHA256SUMS", "w") as f:
            f.writelines(f"{file_sum(f'{part}/linux-amd64/{n}')}  linux-amd64/{n}\n" for n in names)
        os.rename(part, out)
    finally:
        shutil.rmtree(t, ignore_errors=True)
    print(f"stick-update-check: {out}")
    return 0


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="word", required=True)
    sub.add_parser("build").add_argument("out")
    sub.add_parser("list").add_argument("guest", choices=GUESTS)
    p = sub.add_parser("run")
    p.add_argument("run")
    p.add_argument("guest", choices=GUESTS)
    for n in ("bundle", "old", "new"):
        p.add_argument(n, type=os.path.abspath)
    p.add_argument("case", nargs="*")
    p.add_argument("--source", default="ubuntu26-uefi")
    p = sub.add_parser("await", help="(the driver's own)")
    for n in ("stick", "start", "end"):
        p.add_argument(n)
    a = ap.parse_args(argv)
    if a.word == "await":
        return awaited(a.stick, a.start, a.end)
    if a.word == "build":
        return build(a.out)
    if a.word == "list":
        for c in GUESTS[a.guest]:
            print(f"{c}: {WHAT[c]}")
        return 0
    try:
        cases = chosen(a.guest, a.case)
    except SystemExit as e:
        print(e, file=sys.stderr)
        return 2
    missing = [f for f in (f"{a.bundle}/SHA256SUMS", f"{a.bundle}/COMMIT", f"{a.bundle}/stick_update_root", a.old, a.new, f"{WORK}/vms/{a.source}/{a.source}.qcow2",
                           f"{WORK}/vms/{a.guest}/{a.guest}.qcow2", f"{sbq.OVMF}/{sbq.VARS}") if not os.path.isfile(f)]
    missing += [p for p in ("mcopy", "sfdisk", "mkfs.ext4", "mkfs.btrfs", "qemu-img", "qemu-system-x86_64", "ssh-keyscan", "ss")
                if not shutil.which(p, path=SBIN)]
    wrong = ("RUN: letters, digits, dots and dashes" if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", a.run) else
             f"missing here: {' '.join(missing)}" if missing else
             f"{WORK}/stick-check/{a.run} is there: another RUN" if os.path.exists(f"{WORK}/stick-check/{a.run}") else
             "OLD_IMG and NEW_IMG are one image" if built_of(a.old) == built_of(a.new) else "")
    if wrong:
        print(f"stick-update-check: {wrong}", file=sys.stderr)
        return 2
    for s in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, signal.default_int_handler)   # (KeyboardInterrupt: no case takes it for a failure)
    c = Check(a, cases)
    try:
        return c.all()
    finally:
        c.end()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
