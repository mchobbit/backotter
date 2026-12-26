#!/usr/bin/env python3
"""bb5-churn.py COMPARE_DIR SRC DST CHURN T0 OUT SNAPLIST

BB5's live backup: the source was recorded offline after the backup, so
what the running system changed after the backup began (T0, the guest's
clock) can't match the restore.  OUT is SRC with, for each path CHURN lists
(ctime at or after T0 - 2 s, found on the offline source):

  - present in DST: DST's entry (changed after the backup began);
  - absent from DST: dropped (made after the backup took its directory);

for each path in DST and not in SRC whose parent CHURN lists: DST's entry
(removed after the backup took it, with what was under it); and for each other path whose atime in
SRC is at or after T0 - 2 s and differs from DST's: DST's atime (read after
the backup began).  SNAPLIST (rustic-bko ls of the snapshot) bounds the
first two: a path is "made after" only if the snapshot hasn't it, and
"removed after" only if the snapshot has it (else the restore lost it, or
made it: judge.py's to judge).  Prints a summary line, then every path so
taken.
"""
import sys

sys.path.insert(0, sys.argv[1])
import fsmeta  # noqa: E402

src_p, dst_p, churn_p, t0, out, snap_p = sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5]), sys.argv[6], sys.argv[7]
snap = set()
with open(snap_p) as f:
    for line in f:
        q = line.rstrip("\n").lstrip("/")
        if q.startswith("./"):
            q = q[2:]
        snap.add(q or ".")
if len(snap) < 10:
    sys.exit(f"the snapshot's list ({snap_p}) has {len(snap)} paths")
src = fsmeta.load_record(src_p)
dst = fsmeta.load_record(dst_p)
churn = set()
with open(churn_p) as f:
    for line in f:
        p = line.rstrip("\n")
        churn.add(p if p else ".")
edge = (t0 - 2) * 1_000_000_000
changed, made, removed, atimes = [], [], [], []
for p in sorted(churn):
    if p in dst:
        if src.get(p) != dst[p]:
            src[p] = dst[p]
            changed.append(p)
    elif p in src and p not in snap:
        del src[p]
        made.append(p)
orig = set(src)
for p in sorted(dst):
    if p in orig:
        continue
    # Its nearest ancestor the offline source still has: changed after T0
    # (a directory whose entry, and so the whole subtree, went away).
    a = p
    while a != ".":
        a = a.rsplit("/", 1)[0] if "/" in a else "."
        if a in orig:
            break
    if a in churn and p in snap:
        src[p] = dst[p]
        removed.append(p)
for p, e in src.items():
    if p in churn or p not in dst:
        continue
    a = e.get("atime")
    if isinstance(a, int) and a >= edge and a != dst[p].get("atime"):
        e["atime"] = dst[p].get("atime")
        atimes.append(p)
fsmeta.write_record(src, out)
print(f"{len(changed)} changed, {len(made)} made, {len(removed)} removed after T0; {len(atimes)} atimes read after T0 ({len(churn)} paths with ctime after T0)")
for kind, ps in (("changed", changed), ("made", made), ("removed", removed), ("atime", atimes)):
    for p in ps:
        print(f"{kind}\t{p}")
