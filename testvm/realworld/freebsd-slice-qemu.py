#!/usr/bin/env python3
"""Partition 4 of the FreeBSD rescue stick in QEMU
(docs/design/freebsd-stick-backup.md, step 3): `bko-holt stick-slice` on a
real image, and the stick's bytes compared from the host.

  freebsd-slice-qemu.py IMG BKO_HOLT WORK cases [NAME...]
  freebsd-slice-qemu.py IMG BKO_HOLT WORK cuts N [SEED]
  freebsd-slice-qemu.py IMG BKO_HOLT WORK gaveup GEOMETRY [SEED]
  freebsd-slice-qemu.py IMG BKO_HOLT WORK speed

IMG: a --test image (its first console is the serial port).  BKO_HOLT: the
FreeBSD binary to test.  WORK: a directory in /mnt/bko-ram.
cases: first (then a second run, BIOS and UEFI), reflash, foreign, two, small,
superblock (the main one lost, with entry 4 and after a new image), wipe.
gaveup: power cuts while files are written, until `fsck_ffs -p` gives up; then
the deeper repair, refused and done.  GEOMETRY: ours, or newfs (its own
choice, where fsck gives up often and deletes files).
cuts: N power cuts while `open` works, each finished by the next run; one in
three over older backups.  speed: a stick held to 4 MB/s and few writes a
second.  Exit 1 when a case fails.  Run on a KVM host under cmp-run.sh
--reserve 6 3."""

from __future__ import annotations

import hashlib
import json
import os
import random
import re
import subprocess
import sys
import time
import traceback
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fsb_cuts  # noqa: E402
import fsb_vm  # noqa: E402
from fsb_vm import Vm, make_stick, sparse_copy, write_image  # noqa: E402

START = 4 << 30
OPEN = "/tmp/t/bko-holt stick-slice open --yes"
LOOK = "/tmp/t/bko-holt stick-slice look"
CLOSE = "/tmp/t/bko-holt stick-slice close"
AT = "/mnt/bko-stick"
PHASES = ("Saving the stick", "Adding partition 4", "Formatting partition 4", "Checking and mounting")


def check(ok: bool, what: str) -> None:
    if not ok:
        raise AssertionError(what)


def sector0(stick: Path) -> bytes:
    with stick.open("rb") as f:
        return f.read(512)


def head(stick: Path) -> str:
    """The first two slices: nothing of ours writes there."""
    h = hashlib.sha256()
    with stick.open("rb") as f:
        f.seek(512)
        left = 1855721 * 512 - 512
        while left:
            b = f.read(min(left, 4 << 20))
            h.update(b)
            left -= len(b)
    return h.hexdigest()


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Bench:
    def __init__(self, img: Path, holt: Path, work: Path) -> None:
        self.img, self.work = img, work
        work.mkdir(parents=True, exist_ok=True)
        d = work / "tools"
        d.mkdir(exist_ok=True)
        (d / "bko-holt").write_bytes(holt.read_bytes())
        (d / "bko-holt").chmod(0o755)
        (d / "tree.sh").write_text(TREE)
        (d / "w.sh").write_text(fsb_cuts.WORKLOAD.replace("/mnt/s4", AT))
        self.tar = work / "tools.tar"
        subprocess.run(["tar", "-C", str(d), "-b", "128", "-cf", str(self.tar), "."], check=True)
        self.image0 = sector0(img)

    def stick(self, name: str, gib: float) -> Path:
        p = self.work / f"{name}.raw"
        make_stick(self.img, p, gib)
        return p

    def vm(self, stick: Path, **kw) -> Vm:
        extra = [self.tar, *kw.pop("extra", [])]
        return Vm(stick, stick.with_suffix(".log"), extra=extra, **kw)

    def ready(self, v: Vm) -> Vm:
        v.shell()
        v.ok("mkdir -p /tmp/t && tar -xf /dev/vtbd0 -C /tmp/t")
        return v

    def look(self, v: Vm, state: str) -> dict:
        doc = json.loads(v.ok(f"{LOOK} --json"))
        check(doc["state"] == state, f"look says {doc['state']}, not {state}")
        return doc

    def table_ok(self, stick: Path, entry: bool = True) -> None:
        now = sector0(stick)
        check(now[:494] == self.image0[:494] and now[510:] == self.image0[510:],
              "bytes of sector 0 other than entry 4's have changed")
        check((now[494:510] != bytes(16)) == entry, f"entry 4 is {now[494:510].hex()}")


def refused(v: Vm, cmd: str, words: str) -> str:
    rc, out = v.run(cmd)
    check(rc == 1 and words in out, f"{cmd}: status {rc}, {out!r}")
    return out


def case_first(b: Bench) -> None:
    s = b.stick("first", 10)
    before = head(s)
    other = b.work / "other.raw"
    other.write_bytes(b"\x5a" * (8 << 20))
    was = digest(other)
    with b.vm(s, extra=[other]) as v:
        b.ready(v)
        doc = b.look(v, "none")
        print("\n".join("    " + x for x in doc["says"]))
        check(sector0(s) == b.image0, "look changed sector 0")
        t = time.monotonic()
        out = v.ok(OPEN, 600)
        print(f"    open took {time.monotonic() - t:.1f} s")
        check(f"Mounted at {AT}." in out, out)
        check("soft-updates" not in v.ok("mount | grep bko-stick"), "mounted with soft updates")
        v.ok(f"echo precious >{AT}/precious && fsync {AT}/precious && {CLOSE}")
        # A second time in the same boot.
        b.look(v, "ours")
        v.ok(f"{OPEN} && cat {AT}/precious && {CLOSE}")
        v.poweroff()
    b.table_ok(s)
    after = sector0(s)
    for mode in ("bios", "uefi"):
        with b.vm(s, mode=mode, extra=[other]) as v:
            b.ready(v)
            b.look(v, "ours")
            out = v.ok(OPEN, 600)
            check("Formatting" not in out and "Adding" not in out, out)
            check(v.ok(f"cat {AT}/precious").strip() == "precious", "the file is gone")
            v.ok(CLOSE)
            # What the stick's own program sees still holds.
            v.ok("bko-holt stick --json >/dev/null")
            v.poweroff()
        print(f"    {mode}: boots, ours, the file is there")
    check(sector0(s) == after, "a second run changed sector 0")
    check(head(s) == before, "slices 1 and 2 have changed")
    check(digest(other) == was, "another disk has changed")


def case_reflash(b: Bench) -> None:
    s = b.stick("reflash", 10)
    with b.vm(s) as v:
        b.ready(v)
        v.ok(f"{OPEN} && echo precious >{AT}/precious && {CLOSE}", 600)
        v.poweroff()
    write_image(b.img, s)
    check(sector0(s) == b.image0, "the image wasn't written")
    with b.vm(s) as v:
        b.ready(v)
        doc = b.look(v, "older")
        check(any("They will be kept" in x for x in doc["says"]), str(doc["says"]))
        out = v.ok(f"{OPEN} --wipe-old-backups", 600)
        check("Formatting" not in out, out)
        check(v.ok(f"cat {AT}/precious").strip() == "precious", "the backups are gone")
        v.ok(CLOSE)
        b.look(v, "ours")
        v.poweroff()
    b.table_ok(s)


def case_foreign(b: Bench) -> None:
    s = b.stick("foreign", 10)
    fs = b.work / "ext4.raw"
    fs.write_bytes(b"")
    os.truncate(fs, 64 << 20)
    subprocess.run(["/usr/sbin/mke2fs", "-q", "-t", "ext4", "-L", "PHOTOS", str(fs)], check=True)
    subprocess.run(["dd", f"if={fs}", f"of={s}", "bs=1M", f"seek={START >> 20}", "conv=notrunc,sparse",
                    "status=none"], check=True)
    with b.vm(s) as v:
        b.ready(v)
        refused(v, LOOK, "ext4 labelled \"PHOTOS\"")
        refused(v, OPEN, "--wipe-old-backups")
        check(sector0(s) == b.image0, "a refusal changed sector 0")
        check("LOST" in v.ok(f"{LOOK} --wipe-old-backups"), "no warning")
        v.ok(f"{OPEN} --wipe-old-backups && {CLOSE}", 600)
        b.look(v, "ours")
        v.poweroff()
    b.table_ok(s)


def case_two(b: Bench) -> None:
    s, t = b.stick("two", 10), b.stick("two-b", 9)
    with b.vm(s, usb=[t]) as v:
        b.ready(v)
        print("    " + refused(v, OPEN, "two BackOtter sticks").strip())
        v.poweroff()
    check(sector0(s) == b.image0 and sector0(t) == b.image0, "a refusal wrote")


def case_small(b: Bench) -> None:
    s = b.stick("small", 7.5)
    with b.vm(s) as v:
        b.ready(v)
        print("    " + refused(v, OPEN, "too small").strip())
        v.poweroff()
    check(sector0(s) == b.image0, "a refusal wrote")


def case_superblock(b: Bench) -> None:
    """The main superblock gone (8 KiB), or the whole start with the first
    copy too (40 KiB), then a new image over the stick or not."""
    for kib in (8, 40):
        for reflash in (False, True):
            s = b.stick("superblock", 10)
            with b.vm(s) as v:
                b.ready(v)
                v.ok(f"{OPEN} && mkdir -p {AT}/r/d && jot 9000 >{AT}/r/d/precious && {CLOSE}", 600)
                v.poweroff()
            # Where newfs put the copies: 192 and every 128 MiB.
            with s.open("r+b") as f:
                for at in (192, 262336, 524480):
                    f.seek(START + at * 512 + 1372)
                    check(f.read(4).hex() == "19015419", f"no copy at sector {at}")
                f.seek(START + 65536)
                f.write(bytes(kib << 10))
            if reflash:
                write_image(b.img, s)
            with b.vm(s) as v:
                b.ready(v)
                doc = b.look(v, "damaged")
                print(f"    {kib} KiB gone, new image {reflash}: " + doc["says"][1])
                out = refused(v, OPEN, "the deeper repair wasn't done")
                check("Formatting" not in out and "Mounted" not in out, out)
                b.look(v, "damaged")
                out = v.ok(f"{OPEN} --repair --json 2>/tmp/err", 600)
                done = json.loads(out)
                check(done["repaired"] and done["unreadable"] == [] and done["lost_found"] == 0, out)
                check(v.ok(f"jot 9000 | cmp - {AT}/r/d/precious && echo same").strip() == "same", "changed")
                v.ok(CLOSE)
                check("disabled" in v.ok("tunefs -p /dev/da0s4 2>&1 | grep -e '(-n)'"), "soft updates are on")
                b.look(v, "ours")
                v.ok("fsck_ffs -n -f /dev/da0s4")
                v.poweroff()
            b.table_ok(s)


def case_wipe(b: Bench) -> None:
    """Damaged backups go only with the flag."""
    s = b.stick("wipe", 10)
    with b.vm(s) as v:
        b.ready(v)
        v.ok(f"{OPEN} && echo precious >{AT}/precious && {CLOSE}", 600)
        v.ok("dd if=/dev/zero of=/dev/da0s4 bs=8k oseek=8 count=1")
        b.look(v, "damaged")
        check("LOST" in v.ok(f"{LOOK} --wipe-old-backups"), "no warning")
        out = v.ok(f"{OPEN} --wipe-old-backups", 600)
        check("Formatting" in out, out)
        check("precious" not in v.ok(f"ls {AT}"), "not wiped")
        v.ok(CLOSE)
        # Good ones don't go, whatever the flag.
        v.ok(f"{OPEN} --wipe-old-backups && echo b >{AT}/b && {CLOSE} && {OPEN} --wipe-old-backups && cat {AT}/b && {CLOSE}", 600)
        v.poweroff()
    b.table_ok(s)


CASES = {"first": case_first, "reflash": case_reflash, "foreign": case_foreign, "two": case_two,
         "small": case_small, "superblock": case_superblock, "wipe": case_wipe}


def gaveup(b: Bench, geometry: str, seed: int) -> int:
    """Cuts, each finished by the next `open`, until one needs the repair."""
    rnd = random.Random(f"{geometry}{seed}")
    s = b.stick(f"gaveup-{geometry}{seed}", 8)
    with b.vm(s) as v:
        b.ready(v)
        v.ok(f"{OPEN} && {CLOSE}", 600)
        if geometry == "newfs":
            v.ok(f"{OPEN} && cp {AT}/backotter-backup.json /tmp/m && {CLOSE}")
            v.ok("newfs -L BKOBACKUP /dev/da0s4 >/dev/null && tunefs -n disable /dev/da0s4")
            v.ok(f"mount -o noatime /dev/da0s4 {AT} && cp /tmp/m {AT}/backotter-backup.json && umount {AT}")
        v.poweroff()
    told: dict[str, tuple[int, int]] = {}
    for k in range(40):
        with b.vm(s) as v:
            b.ready(v)
            rc, out = v.run(OPEN, 600)
            if rc == 1:
                break
            check(rc == 0, out)
            v.ok(f"rm -rf {AT}/r {AT}/noise.*", 300)
            told = {}
            v.con.buf = b""
            v.con.send("sh /tmp/t/w.sh file new\n")
            end = time.monotonic() + rnd.uniform(2, 20)
            text = b""
            while time.monotonic() < end:
                text = fsb_cuts.pump(v, text, end)
            v.proc.kill()
            text = fsb_cuts.drain(v, text)
            v.cut()
        for m in re.finditer(rb"TOLD ([FR]) (\d+) (\d+) (\S+)\r?\n", text):
            told[m[4].decode()] = (int(m[2]), int(m[3]))
    else:
        print("fsck_ffs -p never gave up")
        return 1
    with b.vm(s) as v:
        b.ready(v)
        out = refused(v, OPEN, "the deeper repair wasn't done")
        print("\n".join("    " + x for x in out.strip().splitlines()))
        check("gave up" in out and "lost+found" in out, out)
        rc, p = v.run("fsck_ffs -p /dev/da0s4")
        check(rc == 8 and "MANUALLY" in p, f"without a YES it was repaired: {rc} {p}")
        doc = json.loads(v.ok(f"{OPEN} --repair --json 2>/tmp/err", 1200))
        said = v.ok("cat /tmp/err")
        have = dict(re.findall(r"^(\w{32}) (\S+)$", v.ok(f"cd {AT} && find r -type f | xargs md5 -r; cd /", 300)
                               .replace("\r", ""), re.M))
        names = {p: h for h, p in have.items()}
        lost = 0
        for f, (i, n) in told.items():
            want = fsb_cuts.content(i, n)
            old = re.sub(r"/f(\d+)$", r"/tmp\1", f)
            lost += want not in (names.get(f), names.get(old))
        v.ok(CLOSE)
        b.look(v, "ours")
        v.ok("fsck_ffs -n -f /dev/da0s4")
        v.poweroff()
    b.table_ok(s)
    print(json.dumps({"geometry": geometry, "seed": seed, "cuts": k, "told": len(told), "lost": lost,
                      "repaired": doc["repaired"], "lost_found": doc["lost_found"], "unreadable": doc["unreadable"]}))
    print("    " + said.strip().replace("\n", "\n    ")[-700:])
    check(geometry != "ours" or lost == 0, "the repair lost files that were saved")
    s.unlink()
    return 0


def one_cut(b: Bench, base: Path, k: int, rnd: random.Random, older: bool) -> dict:
    """`open` on a copy of BASE, the power cut in phase K, then the next run."""
    s = b.work / f"cut{os.getpid()}.raw"
    sparse_copy(base, s)
    phases = [p for p in PHASES if not (older and p.startswith("Formatting"))]
    phase = phases[k % len(phases)]
    wait = rnd.uniform(0, 6.0 if phase.startswith(("Saving", "Formatting")) else 2.0)
    log = s.with_suffix(".log")
    with Vm(s, log, extra=[b.tar], bps=4_000_000, iops=60) as v:
        b.ready(v)
        v.con.send(f"{OPEN}; echo OPEN''ED\n")
        v.con.expect(re.compile(re.escape(phase).encode()), timeout=300)
        time.sleep(wait)
        ended = b"OPENED" in v.con.buf
        v.cut()
    b_now = sector0(s)
    entry = b_now[494:510] != bytes(16)
    b.table_ok(s, entry)
    with b.vm(s) as v:
        b.ready(v)
        state = json.loads(v.ok(f"{LOOK} --json"))["state"]
        v.ok(OPEN, 600)
        if older:
            check(v.ok(f"cat {AT}/precious").strip() == "precious", "the older backups are gone")
        v.ok(f"echo a >{AT}/a && {CLOSE}")
        b.look(v, "ours")
        check(v.run("fsck_ffs -n -f /dev/da0s4 | grep -c '? no'")[1].strip() in ("0", "1"), "not clean")
        v.poweroff()
    b.table_ok(s)
    s.unlink()
    return {"phase": phase, "after_s": round(wait, 2), "older": older, "entry": entry, "state": state, "ended": ended}


def cuts(b: Bench, n: int, seed: int) -> int:
    rnd = random.Random(seed)
    new = b.stick(f"base{seed}", 9)
    old = b.stick(f"old{seed}", 9)
    with b.vm(old) as v:
        b.ready(v)
        v.ok(f"{OPEN} && echo precious >{AT}/precious && {CLOSE}", 600)
        v.poweroff()
    write_image(b.img, old)
    bad = 0
    with (b.work / f"cuts{seed}.jsonl").open("a") as out:
        for k in range(n):
            older = k % 3 == 2
            try:
                r = one_cut(b, old if older else new, k // 3 if older else k - k // 3, rnd, older)
            except (AssertionError, RuntimeError, TimeoutError) as e:
                bad += 1
                r = {"cut": k, "older": older, "FAILED": str(e)[-1500:]}
            print(json.dumps(r), flush=True)
            out.write(json.dumps(r) + "\n")
            out.flush()
    print(f"cuts: {n}, failed: {bad}")
    return bad


TREE = r"""#!/bin/sh
# tree.sh DIR: a repository's 256 data folders, as rustic makes them at init
mkdir -p $1/repo/data; i=0
while [ $i -lt 256 ]; do mkdir $1/repo/data/$(printf %02x $i); i=$((i + 1)); done
sync
"""


def speed(b: Bench) -> int:
    """Seconds for each step on a stick of 4 MB/s, at three rates of small writes."""
    for iops in (30, 100, 0):
        s = b.stick("speed", 32)
        with b.vm(s, bps=4_000_000, iops=iops) as v:
            b.ready(v)

            def took(cmd: str) -> float:
                out = v.ok(f"/usr/bin/time -p sh -c '{cmd}' 2>&1 | grep -E '^real|rror'", 3600)
                m = re.search(r"real\s+([\d.]+)", out)
                check(m is not None, out)
                assert m
                return float(m[1])
            r = {"iops": iops or "no limit", "open_s": took(OPEN)}
            r["folders_none_s"] = took(f"sh /tmp/t/tree.sh {AT}")
            r["write_40MB_s"] = took(f"dd if=/dev/zero of={AT}/z bs=1m count=40 && fsync {AT}/z")
            r["close_s"] = took(CLOSE)
            r["fsck_p_clean_s"] = took("fsck_ffs -p /dev/da0s4")
            r["fsck_full_s"] = took("fsck_ffs -f -n /dev/da0s4")
            r["newfs_s"] = took("newfs -U -L BKOBACKUP /dev/da0s4")
            v.ok(f"mount -o noatime /dev/da0s4 {AT}")
            r["folders_soft_updates_s"] = took(f"sh /tmp/t/tree.sh {AT}")
            v.ok(f"umount {AT}", 3600)
            v.poweroff()
        print(json.dumps(r), flush=True)
        s.unlink()
    return 0


def main() -> int:
    if len(sys.argv) < 5 or sys.argv[4] not in ("cases", "cuts", "gaveup", "speed"):
        sys.exit(__doc__)
    b = Bench(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve())
    if sys.argv[4] == "cuts":
        return int(cuts(b, int(sys.argv[5]), int(sys.argv[6]) if len(sys.argv) > 6 else 1) > 0)
    if sys.argv[4] == "gaveup":
        return gaveup(b, sys.argv[5], int(sys.argv[6]) if len(sys.argv) > 6 else 1)
    if sys.argv[4] == "speed":
        return speed(b)
    bad = 0
    for name in sys.argv[5:] or CASES:
        print(f"{name}:", flush=True)
        try:
            CASES[name](b)
            print(f"  PASS {name}", flush=True)
            for p in b.work.glob(f"{name}*.raw"):
                p.unlink()
        except (AssertionError, RuntimeError, TimeoutError):
            bad += 1
            print(traceback.format_exc()[-2500:])
            print(f"  FAIL {name}", flush=True)
    print(f"cases: {len(sys.argv[5:] or CASES)}, failed: {bad}")
    return int(bad > 0)


if __name__ == "__main__":
    sys.exit(main())
