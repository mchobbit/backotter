#!/usr/bin/env python3
"""Power cuts on UFS2, in numbers (docs/design/freebsd-stick-backup.md,
section 2).  Each cut: a fresh file system in slice 4 of the stick, files
written with fsync, each told to the console once fsync has ended, and QEMU
killed at a random moment.  A checker guest then runs `fsck_ffs -p` and lists
what is there.  A file that was told and is gone or wrong is LOST.

  fsb_cuts.py run IMG WORK VARIANT N [SEED]   N cuts, WORK/VARIANT/K/{told,look,slice}
  fsb_cuts.py check IMG WORK VARIANT          fsck and count; WORK/VARIANT/result.json

VARIANT: FS-SYNC-MKDIR.
  FS: none, su (soft updates), suj (with the journal), few (none, and so
      few inodes a cylinder group that newfs writes them all)
  SYNC: file (fsync the file, as a backup program does), chain (then the
        folders above it, up to the root)
  MKDIR: new (each file in a new folder of a new folder), old (all folders
        made, then unmounted and mounted, before the first file)
FS-rustic-real: backups with the stick's own rustic-bko, one after another,
  each told once it has ended; then `check --read-data` and the snapshots.
Run on a test host under cmp-run.sh --reserve 3 3, WORK in /mnt/bko-ram."""

from __future__ import annotations

import hashlib
import json
import os
import random
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fsb_vm  # noqa: E402
import ufs2_look  # noqa: E402

START = 4 << 30
STICK = 6 << 30
FEW = "-c 32768 -i 524288"   # slice4/tasks.rs's newfs has the same
OUT = 8 << 20         # the most one cut's check says
LAST_S = 25.0       # the latest cut, but for the late ones
LATE = (34.0, 40.0)  # one cut in five: after the syncer has gone round once

WORKLOAD = r"""#!/bin/sh
# w.sh SYNC MKDIR: files under /mnt/s4/r, each told once it is on the disk.
cd /mnt/s4 || exit 1
i=0
# Noise: data nobody syncs, so that the cut finds writes under way.
( j=0; while :; do dd if=/dev/zero of=/mnt/s4/noise.$((j % 3)) bs=64k count=$((j % 40 + 1)) 2>/dev/null; j=$((j + 1)); sleep 0.1; done ) &
while :; do
    i=$((i + 1))
    if [ $2 = new ]; then d=r/a$((i % 7))/b$i; mkdir -p $d; else d=r/a$((i % 7)); fi
    n=1; [ $((i % 9)) = 0 ] && n=9000
    jot -b "file $i" $n >$d/tmp$i
    fsync $d/tmp$i || { echo "FSYNC FAILED $i"; exit 1; }
    f=$d/tmp$i
    if [ $((i % 3)) = 0 ]; then mv $d/tmp$i $d/f$i; f=$d/f$i; k=R; else k=F; fi
    if [ $1 = chain ]; then
        fsync $d
        while [ $d != . ]; do d=$(dirname $d); fsync $d; done
    fi
    echo "TOLD $k $i $n $f"
    sleep 0.0$((i % 5))
done
"""
RUSTIC = r"""#!/bin/sh
# r.sh: a repository on /mnt/s4, and backups of data that changes
export RUSTIC_REPOSITORY=/mnt/s4/repo RUSTIC_PASSWORD=x; i=0
mkdir -p /tmp/src; echo "TOLD START"
rustic-bko init >/dev/null 2>&1 || { echo INIT FAILED; exit 1; }
while :; do
    i=$((i + 1)); dd if=/dev/random of=/tmp/src/r$((i % 4)) bs=1m count=$((i % 5 + 1)) 2>/dev/null
    mkdir -p /tmp/src/d$i; jot 200 $i >/tmp/src/d$i/f
    rustic-bko backup /tmp/src >/dev/null 2>&1 || { echo "BACKUP FAILED"; exit 1; }
    echo "TOLD S $i 0 snap$i"
done
"""
RCHECK = r"""#!/bin/sh
# rcheck.sh DEV: fsck -p (and -y when it gives up), then the repository
fsck_ffs -p $1 >/tmp/fsck.out 2>&1; rc=$?; echo "FSCK $rc"
[ $rc = 0 ] || { fsck_ffs -y $1 >/tmp/fsck3.out 2>&1; fsck_ffs -y -f $1 >/tmp/fsck3.out 2>&1; }
mkdir -p /mnt/c /tmp/src; mount -t ufs -o noatime $1 /mnt/c || { echo "MOUNT failed"; exit 0; }
export RUSTIC_REPOSITORY=/mnt/c/repo RUSTIC_PASSWORD=x
snaps() { rustic-bko snapshots --json 2>/dev/null | grep -o '"id":' | wc -l; }
echo "SNAPS $(snaps)"
rustic-bko check --read-data >/tmp/ck 2>&1; echo "CHECK $?"; grep -iE 'error|warn' /tmp/ck | head -n 5 | sed 's/^/SAYS /'
jot 300 >/tmp/src/new; rustic-bko backup /tmp/src >/tmp/bk 2>&1; echo "NEXT $?"
rustic-bko check --read-data >/tmp/ck 2>&1; echo "CHECK2 $?"; grep -iE 'error|warn' /tmp/ck | head -n 5 | sed 's/^/SAYS2 /'
cd /; umount /mnt/c
"""
FILL = r"""#!/bin/sh
# prep.sh FS MKDIR: slice 4 and its file system, mounted
set -e
gpart add -t freebsd -a 1m -b 8388608 -i 4 da0
case $1 in
none) newfs -L BKOBACKUP /dev/da0s4 >/dev/null; tunefs -n disable /dev/da0s4 ;;
few) newfs -O 2 @FEW@ -L BKOBACKUP /dev/da0s4 >/dev/null; tunefs -n disable /dev/da0s4 ;;
su) newfs -U -L BKOBACKUP /dev/da0s4 >/dev/null ;;
suj) newfs -j -L BKOBACKUP /dev/da0s4 >/dev/null ;;
esac
mkdir -p /mnt/s4
mount -t ufs -o noatime /dev/da0s4 /mnt/s4
if [ $2 = old ]; then
    for a in 0 1 2 3 4 5 6; do mkdir -p /mnt/s4/r/a$a; done
    umount /mnt/s4
    mount -t ufs -o noatime /dev/da0s4 /mnt/s4
fi
tunefs -p /dev/da0s4 2>&1 | grep -e '(-n)' -e '(-j)'
"""
CHECK = r"""#!/bin/sh
# check.sh DEV: fsck -p, then every file's checksum
fsck_ffs -p $1 >/tmp/fsck.out 2>&1; echo "FSCK $?"
tail -n 3 /tmp/fsck.out | sed 's/^/FSCKSAYS /'
mkdir -p /mnt/c
mount -t ufs -o ro $1 /mnt/c || { echo "MOUNT failed"; exit 0; }
cd /mnt/c
[ -d r ] && find r -type f | xargs md5 -r | sed 's/^/HAVE /'
[ -d lost+found ] && find lost+found | sed 's/^/LOSTFOUND /'
cd /; umount /mnt/c
fsck_ffs -n -f $1 >/tmp/fsck2.out 2>&1; echo "AGAIN $? $(grep '? no' /tmp/fsck2.out | grep -vc 'TRACK DIRECTORY DEPTH')"
grep '? no' /tmp/fsck2.out | sed 's/[0-9][0-9]*/N/g' | sort | uniq -c | sort -rn | head -n 5 | sed 's/^/ASKS /'
head -n 60 /tmp/fsck2.out | sed 's/^/DETAIL /'
fsck_ffs -y $1 >/tmp/fsck3.out 2>&1; echo "REPAIR $?"
fsck_ffs -y -f $1 >/tmp/fsck3.out 2>&1; echo "REPAIR2 $?"
mount -t ufs -o ro $1 /mnt/c || { echo "MOUNT2 failed"; exit 0; }
cd /mnt/c
[ -d r ] && find r -type f | xargs md5 -r | sed 's/^/KEPT /'
[ -d lost+found ] && echo "LOSTFOUND2 $(ls lost+found | wc -l)"
cd /; umount /mnt/c
"""


def tools(work: Path) -> Path:
    """The guest's scripts, as a tar on a disk of their own."""
    d = work / "tools"
    d.mkdir(parents=True, exist_ok=True)
    for n, t in (("w.sh", WORKLOAD), ("prep.sh", FILL.replace("@FEW@", FEW)), ("check.sh", CHECK),
                 ("r.sh", RUSTIC), ("rcheck.sh", RCHECK)):
        (d / n).write_text(t)
    tar = work / "tools.tar"
    subprocess.run(["tar", "-C", str(d), "-b", "128", "-cf", str(tar), "."], check=True)
    return tar


def content(i: int, n: int) -> str:
    return hashlib.md5(f"file {i}\n".encode() * n).hexdigest()


def one_cut(img: Path, d: Path, tar: Path, variant: str, rnd: random.Random, late: bool) -> None:
    fs, sync, mk = variant.split("-")
    stick = d / "stick.raw"
    fsb_vm.make_stick(img, stick, STICK / (1 << 30))
    after = rnd.uniform(*LATE) if late else rnd.uniform(0.2, LAST_S)
    v = fsb_vm.Vm(stick, d / "serial.log", "bios", extra=[tar])
    try:
        v.shell()
        v.ok("mkdir -p /tmp/t && tar -xf /dev/vtbd0 -C /tmp/t")
        flags = v.ok(f"sh /tmp/t/prep.sh {fs} {mk}", 180)
        v.con.buf = b""
        v.con.send("sh /tmp/t/r.sh\n" if sync == "rustic" else f"sh /tmp/t/w.sh {sync} {mk}\n")
        v.con.expect(re.compile(rb"TOLD "), timeout=60)
        end = time.monotonic() + after
        text, v.con.buf = b"TOLD " + v.con.buf, b""
        while time.monotonic() < end:
            text = pump(v, text, end)
        v.proc.kill()
        text = drain(v, text)
    finally:
        v.cut()
    told = [m.groups() for m in re.finditer(rb"TOLD ([FRS]) (\d+) (\d+) (\S+)\r?\n", text)]
    (d / "told.json").write_text(json.dumps(
        {"after_s": round(after, 2), "late": late, "flags": flags,
         "told": [[k.decode(), int(i), int(n), f.decode()] for k, i, n, f in told]}))
    look = ufs2_look.Ufs2(str(stick), START)
    (d / "look.txt").write_text("".join(f"{p}\n" for p, _ in look.walk()))
    # What slice 4 holds, as a disk of its own for the checker.
    subprocess.run(["dd", f"if={stick}", f"of={d / 'slice'}", "bs=1M", f"skip={START >> 20}", "conv=sparse",
                    "status=none"], check=True)
    os.truncate(d / "slice", STICK - START)
    stick.unlink()


def pump(v: fsb_vm.Vm, text: bytes, end: float) -> bytes:
    import select
    assert v.proc.stdout is not None
    r, _, _ = select.select([v.proc.stdout], [], [], max(0.0, min(0.5, end - time.monotonic())))
    if r:
        c = os.read(v.proc.stdout.fileno(), 65536)
        v.log.write(c)
        return text + c
    return text


def drain(v: fsb_vm.Vm, text: bytes) -> bytes:
    """What the guest had told before the kill and the pipe still holds."""
    assert v.proc.stdout is not None
    while c := os.read(v.proc.stdout.fileno(), 65536):
        text += c
    return text


def run(img: Path, work: Path, variant: str, n: int, seed: int) -> None:
    tar = tools(work / variant)
    rnd = random.Random(f"{variant}{seed}")
    for k in range(n):
        d = work / variant / f"{k:02d}"
        if (d / "slice").exists():
            continue
        d.mkdir(exist_ok=True)
        one_cut(img, d, tar, variant, rnd, k % 5 == 4)
        t = json.loads((d / "told.json").read_text())
        print(f"{variant} {k:02d}: cut {t['after_s']} s, {len(t['told'])} told", flush=True)


def check(img: Path, work: Path, variant: str) -> None:
    top = work / variant
    tar = tools(top)
    cuts = sorted(p.parent for p in top.glob("*/slice"))
    rows = []
    for at in range(0, len(cuts), 12):
        batch = cuts[at:at + 12]
        stick = top / "checker.raw"
        fsb_vm.sparse_copy(img, stick)
        # What the checks say comes back on a disk: too much for the console.
        said = top / "said.raw"
        said.write_bytes(b"")
        os.truncate(said, OUT * len(batch))
        extra = [tar, *(c / "slice" for c in batch), said]
        with fsb_vm.Vm(stick, top / "checker.log", extra=extra) as v:
            v.shell()
            v.ok("mkdir -p /tmp/t && tar -xf /dev/vtbd0 -C /tmp/t")
            for i, c in enumerate(batch):
                sh = "rcheck" if "rustic" in variant else "check"
                v.ok(f"sh /tmp/t/{sh}.sh /dev/vtbd{i + 1} >/tmp/out{i} 2>&1", 600)
                v.ok(f"dd if=/tmp/out{i} of=/dev/vtbd{len(batch) + 1} bs=1m conv=sync oseek={i * OUT >> 20}")
            v.poweroff()
        with said.open("rb") as f:
            for i, c in enumerate(batch):
                f.seek(i * OUT)
                (c / "check.txt").write_bytes(f.read(OUT).rstrip(b"\0"))
        said.unlink()
        stick.unlink()
    if "rustic" in variant:
        repositories(top, variant, cuts)
        return
    for c in cuts:
        rows.append(count(c))
    done = {"variant": variant, "cuts": len(rows), "told": sum(r["told"] for r in rows),
            "lost": sum(r["lost"] for r in rows), "cuts_with_loss": sum(r["lost"] > 0 for r in rows),
            "cuts_all_lost": sum(r["told"] > 0 and r["lost"] == r["told"] for r in rows),
            "renames_told": sum(r["renames"] for r in rows), "renames_lost": sum(r["renames_lost"] for r in rows),
            "gone_before_fsck": sum(r["gone_before_fsck"] for r in rows),
            "wrong_content": sum(r["wrong"] for r in rows),
            "lost_after_repair": sum(r["lost_repair"] for r in rows), "cuts_repair_lost": sum(r["lost_repair"] > 0 for r in rows),
            "fsck_p_failed": sum(r["fsck"] != 0 for r in rows), "not_clean_after": sum(r["again"] != "0 0" for r in rows),
            "rows": rows}
    (top / "result.json").write_text(json.dumps(done, indent=1))
    print(json.dumps({k: v for k, v in done.items() if k != "rows"}))


def repositories(top: Path, variant: str, cuts: list[Path]) -> None:
    """The sums for FS-rustic-real."""
    rows = []
    for c in cuts:
        t = json.loads((c / "told.json").read_text())
        got = dict(re.findall(r"^(FSCK|SNAPS|CHECK|NEXT|CHECK2) +(\d+)$", (c / "check.txt").read_text(), re.M))
        rows.append({"cut": c.name, "after_s": t["after_s"], "told": len(t["told"]),
                     **{k.lower(): int(v) for k, v in got.items()}})
    done = {"variant": variant, "cuts": len(rows), "backups_told": sum(r["told"] for r in rows),
            "cuts_with_fewer_snapshots": sum(r.get("snaps", 0) < r["told"] for r in rows)}
    for k in ("fsck", "check", "next", "check2"):
        done[f"{k}_failed"] = sum(r.get(k, 1) != 0 for r in rows)
    (top / "result.json").write_text(json.dumps({**done, "rows": rows}, indent=1))
    print(json.dumps(done))


def count(d: Path) -> dict:
    told = json.loads((d / "told.json").read_text())
    text = (d / "check.txt").read_text()
    have = {p: h for h, p in re.findall(r"^HAVE (\w+) (\S+)$", text, re.M)}
    kept = {p: h for h, p in re.findall(r"^KEPT (\w+) (\S+)$", text, re.M)}
    look = set((d / "look.txt").read_text().split("\n"))
    lost = wrong = rl = gone = repair = 0
    for k, i, n, f in told["told"]:
        # A rename that isn't on the disk yet leaves the old name: the data is
        # there, the new name isn't.
        old = re.sub(r"/f(\d+)$", r"/tmp\1", f)
        repair += content(i, n) not in (kept.get(f), kept.get(old) if k == "R" else None)
        h = have.get(f)
        if h is None and k == "R" and old in have:
            rl += 1
            h = have[old]
        if "/" + f not in look and "/" + old not in look:
            gone += 1
        if h is None:
            lost += 1
        elif h != content(i, n):
            wrong += 1
    m = re.search(r"^FSCK (\d+)$", text, re.M)
    a = re.search(r"^AGAIN (.*)$", text, re.M)
    return {"cut": d.name, "after_s": told["after_s"], "told": len(told["told"]),
            "renames": sum(t[0] == "R" for t in told["told"]), "lost": lost + wrong, "wrong": wrong,
            "renames_lost": rl, "lost_repair": repair, "gone_before_fsck": gone, "fsck": int(m[1]) if m else -1,
            "again": a[1].strip() if a else "?"}


if __name__ == "__main__":
    if len(sys.argv) < 5 or sys.argv[1] not in ("run", "check"):
        sys.exit(__doc__)
    image, w, var = Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve(), sys.argv[4]
    if sys.argv[1] == "run":
        run(image, w, var, int(sys.argv[5]), int(sys.argv[6]) if len(sys.argv) > 6 else 1)
    else:
        check(image, w, var)
