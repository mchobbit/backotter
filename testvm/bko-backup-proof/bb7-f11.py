#!/usr/bin/env python3
"""BB7 F11, run in the guest: every 0.1 s every process's cmdline and
environ (each distinct one kept in memory, never written), until
/run/bb7-f11-stop is there.  Then the secrets in /run/bb6-secrets (one a
line; by then they include what setup made: the recovery words, the
password they give) are looked for in all of them.  A hit is named by its
kind and the process's comm, never by the text.
Run: setsid -f python3 -I /run/bb7-f11.py > /run/bb7-f11.txt"""
import os
import time

me = str(os.getpid())
blobs = set()
procs = set()
n = 0
while not os.path.exists("/run/bb7-f11-stop"):
    for p in os.listdir("/proc"):
        if not p.isdigit() or p == me:
            continue
        try:
            with open(f"/proc/{p}/comm", "rb") as f:
                comm = f.read().strip().decode("utf-8", "replace")
            with open(f"/proc/{p}/stat", "rb") as f:
                st = f.read()
            start = st[st.rindex(b")") + 2:].split()[19]
        except (OSError, ValueError, IndexError):
            continue
        procs.add((p, start))
        for kind in ("cmdline", "environ"):
            try:
                with open(f"/proc/{p}/{kind}", "rb") as f:
                    blobs.add((kind, comm, f.read()))
            except OSError:
                pass
    n += 1
    time.sleep(0.1)
with open("/run/bb6-secrets", "rb") as f:
    secrets = [l.rstrip(b"\n") for l in f if l.strip()]
hits = set()
for kind, comm, b in blobs:
    for s in secrets:
        if s and s in b:
            hits.add((kind, comm))
for h in sorted(hits):
    print("HIT", *h)
print("samples", n, "processes", len(procs), "secrets", len(secrets))
