#!/usr/bin/env python3
"""Trial C (ordered 2026-11-28; README "The restore target in zram"): a case's
restore target as a raw zram device instead of dst-I.qcow2 in the RAM disk,
opt-in (BS2_DST_ZRAM=1, ht1-bs2.sh bs2_zram_target), default off.

A fresh zram device reads as zeros and has no backing file: a blank disk, as
the qcow2 was.  This module owns the devices' life, as root:

  zram.py add --size BYTES --limit BYTES --owner PID --dir R [--algo zstd]
                    hot_add a device (/sys/class/zram-control/hot_add), its
                    algorithm, mem_limit and disksize set; prints zramN.  Its
                    owner's record (RUN/zramN.json: the driver's pid and start
                    time, R) is written before anything else, so a driver
                    killed in between leaves something to reclaim.
  zram.py free DEV [--owner PID]
                    reset and hot_remove DEV: only a device with a record here
                    (never zram0, never a device another session made), and
                    with --owner only the owner's or a dead owner's.  A device
                    still open (EBUSY) is retried for 10 s, then refused.
  zram.py stat DEV [--json]
                    mm_stat, io_stat, disksize and mem_limit, one line
                    key=value (or JSON).
  zram.py full DEV  exit 0 when DEV refused writes (io_stat failed_writes: its
                    mem_limit hit), with a line saying so; else exit 1.
  zram.py limit --source S --size BYTES [--peaks FILE] [--explicit SIZE]
                    the mem_limit for a case of source S: BYTES WHY.
  zram.py reclaim   free every recorded device whose owner is dead (a SIGKILL'd
                    driver's); add does it first.
  zram.py list      the records.

Exit 0 done, 1 refused or failed (why on stderr), 2 usage.
"""

import argparse
import errno
import json
import os
import re
import sys
import time

SYS = os.environ.get("BS2_ZRAM_SYS", "/sys")
RUN = os.environ.get("BS2_ZRAM_RUN", "/run/bs2/zram")
PAGE = 4096
MIB = 1 << 20
MM_STAT = ("orig_data_size", "compr_data_size", "mem_used_total", "mem_limit", "mem_used_max",
           "same_pages", "pages_compacted", "huge_pages", "huge_pages_since")
IO_STAT = ("failed_reads", "failed_writes", "invalid_io", "notify_free")
# The limit's rule (farm speedups item 1's reservation margin): 1.1 x the largest
# RAM-disk peak of the source's last PEAK_ROWS passing cases, + 256 MiB.  That peak
# is the whole case's RAM disk (repository, overlays, dst-I.qcow2 itself), so it
# bounds the restored data the device will hold, compressed or not.
PEAK_ROWS = 20
PEAK_X = 1.1
PEAK_PLUS = 256 * MIB
BUSY_TRIES, BUSY_WAIT = 20, 0.5


class Refused(Exception):
    pass


def parse_size(s):
    """BYTES, or N with K, M, G or T (binary): bytes."""
    m = re.fullmatch(r"\s*(\d+)\s*([KMGT]?)i?B?\s*", str(s), re.I)
    if not m:
        raise Refused(f"not a size: {s!r}")
    return int(m.group(1)) << (10 * " KMGT".index((m.group(2) or " ").upper()))


def dev_id(dev):
    """zramN, /dev/zramN or N: N.  Never 0 (the host's swap device)."""
    m = re.fullmatch(r"(?:/dev/)?(?:zram)?(\d+)", str(dev))
    if not m:
        raise Refused(f"not a zram device: {dev!r}")
    n = int(m.group(1))
    if n == 0:
        raise Refused("zram0 is the host's swap device: never touched")
    return n


def block(n):
    return f"{SYS}/block/zram{n}"


def sysr(path):
    with open(path) as f:
        return f.read().strip()


def sysw(path, value):
    with open(path, "w") as f:
        f.write(str(value))


def proc_start(pid):
    """PID's start time (/proc/PID/stat field 22), None when it isn't running."""
    try:
        with open(f"/proc/{int(pid)}/stat") as f:
            s = f.read()
        return int(s[s.rindex(")") + 2:].split()[19])
    except (OSError, ValueError, IndexError):
        return None


def alive(rec):
    st = proc_start(rec.get("pid", 0))
    return st is not None and st == rec.get("start")


def rec_path(n):
    return f"{RUN}/zram{n}.json"


def load_rec(n):
    try:
        with open(rec_path(n)) as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def records():
    out = []
    try:
        names = sorted(os.listdir(RUN))
    except OSError:
        return out
    for x in names:
        m = re.fullmatch(r"zram(\d+)\.json", x)
        if m and int(m.group(1)) != 0:
            r = load_rec(int(m.group(1)))
            if r:
                out.append(r)
    return out


def _retry_busy(fn, what):
    for i in range(BUSY_TRIES):
        try:
            return fn()
        except OSError as e:
            if e.errno != errno.EBUSY:
                raise Refused(f"{what}: {e.strerror}")
            if i == BUSY_TRIES - 1:
                raise Refused(f"{what}: still open after {BUSY_TRIES * BUSY_WAIT:g} s (EBUSY)")
            time.sleep(BUSY_WAIT)


def add(size, limit, owner, rdir, algo="zstd"):
    if size <= 0 or size % PAGE:
        raise Refused(f"size {size}: not a positive multiple of {PAGE} (zram rounds a disksize up to a page)")
    if limit < PAGE:
        raise Refused(f"mem_limit {limit}: under a page")
    start = proc_start(owner)
    if start is None:
        raise Refused(f"owner {owner} isn't running")
    if not os.path.exists(f"{SYS}/class/zram-control/hot_add"):
        raise Refused(f"no {SYS}/class/zram-control (zram not loaded)")
    reclaim()
    os.makedirs(RUN, exist_ok=True)
    try:
        n = int(sysr(f"{SYS}/class/zram-control/hot_add"))
    except (OSError, ValueError) as e:
        raise Refused(f"hot_add: {e}")
    if n == 0:
        raise Refused("hot_add answered 0: refused (zram0 is the swap device)")
    rec = {"dev": f"zram{n}", "pid": int(owner), "start": start, "dir": rdir, "size": size, "limit": limit,
           "algo": algo, "t": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())}
    with open(rec_path(n) + ".part", "w") as f:
        json.dump(rec, f)
    os.replace(rec_path(n) + ".part", rec_path(n))
    try:
        b = block(n)
        sysw(f"{b}/comp_algorithm", algo)
        sysw(f"{b}/mem_limit", limit)
        sysw(f"{b}/disksize", size)
        got = int(sysr(f"{b}/disksize"))
        if got != size:
            raise Refused(f"disksize reads {got}, not {size}")
        if f"[{algo}]" not in sysr(f"{b}/comp_algorithm").split():
            raise Refused(f"comp_algorithm isn't {algo}: {sysr(f'{b}/comp_algorithm')}")
    except (OSError, ValueError, Refused) as e:
        try:
            free(n)
        except Refused as e2:
            raise Refused(f"zram{n}: setting it up: {e}; and freeing it: {e2}")
        raise Refused(f"zram{n}: setting it up: {e}")
    return f"zram{n}"


def free(dev, owner=None):
    n = dev_id(dev)
    rec = load_rec(n)
    if rec is None:
        raise Refused(f"zram{n} has no record in {RUN}: not this harness's device, left alone")
    if owner is not None and int(owner) != rec.get("pid") and alive(rec):
        raise Refused(f"zram{n} is pid {rec.get('pid')}'s, which runs: left alone")
    # (The record goes after the reset, before the hot_remove: a driver killed in
    # between leaves an empty device, never a record that a later device of the
    # same number, someone else's, would be reclaimed by.)
    there = os.path.isdir(block(n))
    if there:
        _retry_busy(lambda: sysw(f"{block(n)}/reset", "1"), f"zram{n} reset")
    try:
        os.remove(rec_path(n))
    except FileNotFoundError:
        pass
    if there:
        _retry_busy(lambda: sysw(f"{SYS}/class/zram-control/hot_remove", str(n)), f"zram{n} hot_remove")


def stat(dev):
    n = dev_id(dev)
    b = block(n)
    s = {"dev": f"zram{n}", "disksize": int(sysr(f"{b}/disksize"))}
    for names, f in ((MM_STAT, "mm_stat"), (IO_STAT, "io_stat")):
        w = sysr(f"{b}/{f}").split()
        s.update({k: int(v) for k, v in zip(names, w)})
    m = re.search(r"\[(\w+)\]", sysr(f"{b}/comp_algorithm"))
    s["algo"] = m.group(1) if m else "?"
    return s


def full(dev):
    """A line when DEV refused writes (its mem_limit hit), else None."""
    s = stat(dev)
    if s.get("failed_writes", 0) <= 0:
        return None
    return (f"zram{dev_id(dev)} refused {s['failed_writes']} writes: its mem_limit {s['mem_limit']} bytes was reached "
            f"(mem_used_max {s['mem_used_max']}, {s['orig_data_size']} bytes stored)")


def reclaim():
    """Free each recorded device whose owner is dead; a record whose device is gone goes too."""
    done = []
    for r in records():
        if alive(r):
            continue
        try:
            free(r["dev"])
            done.append(r["dev"])
        except Refused as e:
            print(f"zram.py: reclaim: {e}", file=sys.stderr)
    return done


def peaks(source, path):
    """The peak_disk_kib of SOURCE's last PEAK_ROWS passing RAM-disk cases in peaks.tsv (its case
    names are SOURCE-<16 hex>)."""
    pat = re.compile(re.escape(source) + r"-[0-9a-f]{16}")
    out = []
    try:
        with open(path) as f:
            head = f.readline().rstrip("\n").split("\t")
            ix = {k: i for i, k in enumerate(head)}
            for l in f:
                w = l.rstrip("\n").split("\t")
                try:
                    if (pat.fullmatch(w[ix["gv"]]) and w[ix["result"]] == "PASS" and w[ix["mode"]] == "ram"
                            and w[ix["peak_disk_kib"]].isdigit()):
                        out.append(int(w[ix["peak_disk_kib"]]))
                except (KeyError, IndexError):
                    continue
    except OSError:
        pass
    return out[-PEAK_ROWS:]


def limit(source, size, peaks_path=None, explicit=None):
    """(bytes, why): the mem_limit for a case of SOURCE whose target is SIZE bytes."""
    if explicit:
        b = parse_size(explicit)
        why = f"BS2_DST_ZRAM_LIMIT={explicit}"
    else:
        p = peaks(source, peaks_path) if peaks_path else []
        if p:
            b = int(PEAK_X * max(p) * 1024) + PEAK_PLUS
            why = f"1.1 x the largest RAM-disk peak of its last {len(p)} cases ({max(p)} KiB, peaks.tsv) + 256 MiB"
        else:
            b = size
            why = "no measured peak for it: the target's size"
        # (Never more than the device could ever take: every page stored whole, and its tables.)
        cap = size + size // 64 + 64 * MIB
        if b > cap:
            b, why = cap, why + f", capped at the target's size + 1/64 + 64 MiB"
    b = -(-b // PAGE) * PAGE
    return b, why


def main(argv):
    ap = argparse.ArgumentParser(prog="zram.py", description=__doc__.split("\n\n")[0])
    s = ap.add_subparsers(dest="cmd", required=True)
    x = s.add_parser("add")
    x.add_argument("--size", required=True)
    x.add_argument("--limit", required=True)
    x.add_argument("--owner", type=int, required=True)
    x.add_argument("--dir", default="")
    x.add_argument("--algo", default="zstd")
    x = s.add_parser("free")
    x.add_argument("dev")
    x.add_argument("--owner", type=int)
    x = s.add_parser("stat")
    x.add_argument("dev")
    x.add_argument("--json", action="store_true")
    x = s.add_parser("full")
    x.add_argument("dev")
    x = s.add_parser("limit")
    x.add_argument("--source", required=True)
    x.add_argument("--size", required=True)
    x.add_argument("--peaks")
    x.add_argument("--explicit", default="")
    s.add_parser("reclaim")
    s.add_parser("list")
    a = ap.parse_args(argv)
    try:
        if a.cmd == "add":
            print(add(parse_size(a.size), parse_size(a.limit), a.owner, a.dir, a.algo))
        elif a.cmd == "free":
            free(a.dev, a.owner)
        elif a.cmd == "stat":
            st = stat(a.dev)
            print(json.dumps(st) if a.json else " ".join(f"{k}={v}" for k, v in st.items()))
        elif a.cmd == "full":
            line = full(a.dev)
            if not line:
                return 1
            print(line)
        elif a.cmd == "limit":
            b, why = limit(a.source, parse_size(a.size), a.peaks, a.explicit or None)
            print(f"{b} {why}")
        elif a.cmd == "reclaim":
            for d in reclaim():
                print(d)
        elif a.cmd == "list":
            for r in records():
                print(json.dumps(r))
    except Refused as e:
        print(f"zram.py: {e}", file=sys.stderr)
        return 1
    except OSError as e:
        print(f"zram.py: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
