#!/usr/bin/env python3
"""restmem.sh's sampler: one restore scope's memory, sampled.

Usage: sampler.py CGROUP_DIR [--zram-probe]

Waits (up to 10 s) for CGROUP_DIR to appear, then reads its memory.stat and
memory.current every 0.2 s until it is gone, and prints the largest anon,
file, shmem, kernel and current seen, as one JSON object.

--zram-probe (as root) also estimates what zram would make of the scope's
anonymous memory: at most every 3 s, whenever anon has grown 5 % past the
last probe's, it reads every resident page of the scope's processes'
private writable anonymous mappings (/proc/PID/pagemap, then /proc/PID/mem)
and compresses each 4 KiB page on its own, as zram does: a page of one
repeated byte costs nothing (zram's same-filled pages), the others zlib
level 1 (a stand-in for the kernel's zstd, which does a little better), a
page that won't shrink below 3/4 kept whole (zram's huge pages).  The probe
taken at the largest anon is printed under "zram": the bytes read, the
bytes zram would hold, and their ratio.
"""

import json
import os
import struct
import sys
import time
import zlib

PAGE = 4096


def anon_regions(pid):
    """The private writable anonymous mappings of PID: (start, end)."""
    out = []
    with open(f"/proc/{pid}/maps") as f:
        for line in f:
            parts = line.split(None, 5)
            perms = parts[1]
            path = parts[5].strip() if len(parts) > 5 else ""
            if perms[0] != "r" or perms[1] != "w" or perms[3] != "p":
                continue
            if path and not (path in ("[heap]", "[stack]") or path.startswith("[anon")):
                continue
            a, b = (int(x, 16) for x in parts[0].split("-"))
            out.append((a, b))
    return out


def probe(cg):
    """Pages read and the bytes zram would hold for them, over CG's processes."""
    read = held = 0
    try:
        pids = [int(p) for p in open(os.path.join(cg, "cgroup.procs")).read().split()]
    except OSError:
        return None
    for pid in pids:
        try:
            regions = anon_regions(pid)
            pm = open(f"/proc/{pid}/pagemap", "rb")
            mem = open(f"/proc/{pid}/mem", "rb")
        except OSError:
            continue
        with pm, mem:
            for a, b in regions:
                n = (b - a) // PAGE
                try:
                    pm.seek(a // PAGE * 8)
                    entries = pm.read(n * 8)
                except OSError:
                    continue
                for i in range(len(entries) // 8):
                    (e,) = struct.unpack_from("<Q", entries, i * 8)
                    if not e >> 63 & 1:      # not resident
                        continue
                    try:
                        mem.seek(a + i * PAGE)
                        page = mem.read(PAGE)
                    except OSError:
                        continue
                    if len(page) != PAGE:
                        continue
                    read += PAGE
                    if page.count(page[:1]) == PAGE:
                        held += 0             # same-filled: no room taken
                        continue
                    c = len(zlib.compress(page, 1))
                    held += c if c < PAGE * 3 // 4 else PAGE
    return {"read": read, "held": held, "ratio": round(read / held, 2) if held else None}


def main():
    cg = sys.argv[1]
    zram = "--zram-probe" in sys.argv[2:]
    t0 = time.time()
    while not os.path.isdir(cg):
        if time.time() - t0 > 10:
            print(json.dumps({"error": "no scope"}))
            return
        time.sleep(0.05)
    mx = {"anon": 0, "file": 0, "shmem": 0, "current": 0, "kernel": 0}
    n = 0
    best = None
    last_probe_t = 0.0
    last_probe_anon = 0
    while True:
        try:
            st = {}
            with open(os.path.join(cg, "memory.stat")) as f:
                for line in f:
                    k, v = line.split()
                    st[k] = int(v)
            with open(os.path.join(cg, "memory.current")) as f:
                cur = int(f.read())
        except (OSError, ValueError):
            break
        n += 1
        for k in ("anon", "file", "shmem", "kernel"):
            mx[k] = max(mx[k], st.get(k, 0))
        mx["current"] = max(mx["current"], cur)
        anon = st.get("anon", 0)
        if zram and time.time() - last_probe_t >= 3 and anon > last_probe_anon * 1.05:
            p = probe(cg)
            last_probe_t = time.time()
            if p and p["read"]:
                last_probe_anon = anon
                if best is None or p["read"] > best["read"]:
                    best = dict(p, anon=anon, at_s=round(last_probe_t - t0, 1))
        time.sleep(0.2)
    mx["samples"] = n
    if zram:
        mx["zram"] = best
    print(json.dumps(mx))


if __name__ == "__main__":
    main()
