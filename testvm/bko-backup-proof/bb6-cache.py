#!/usr/bin/env python3
"""bb6-cache.py COMPARE_DIR RECORD [SNAPLIST]

BB6: bko-backup leaves the contents of its rustic cache out of every backup
(docs/design/bko-backup.md, Targets: /var/cache/backotter/rustic, the folder
kept).  RECORD (the source's fsmeta record, rewritten in place) loses every
path under that folder; SNAPLIST (rustic-bko ls of the snapshot), when
given, must hold none of them and must hold the folder itself.  Prints a
summary line.
"""
import sys

sys.path.insert(0, sys.argv[1])
import fsmeta  # noqa: E402

CACHE = "var/cache/backotter/rustic"
rec_p = sys.argv[2]
src = fsmeta.load_record(rec_p)
gone = [p for p in src if p.startswith(CACHE + "/")]
for p in gone:
    del src[p]
if len(sys.argv) > 3:
    snap = set()
    with open(sys.argv[3]) as f:
        for line in f:
            snap.add(line.rstrip("\n").lstrip("/"))
    inside = [p for p in snap if p.startswith(CACHE + "/")]
    if inside:
        sys.exit(f"the snapshot holds {len(inside)} paths in the cache, e.g. {inside[0]}")
    if CACHE not in snap:
        sys.exit("the snapshot hasn't the cache folder itself")
fsmeta.write_record(src, rec_p)
print(f"{len(gone)} paths under /{CACHE} left out of the source's record (the backup leaves them out; the folder itself kept, in the snapshot)")
