#!/usr/bin/env python3
"""bb6-cache.py COMPARE_DIR RECORD [SNAPLIST]

BB6: bko-backup leaves the contents of its rustic cache, and of the folder
of rescue images that backotter-get keeps, out of every backup
(docs/design/bko-backup.md, "Cache": /var/cache/backotter/rustic and
/var/cache/backotter/images, the folders kept).  RECORD (the source's fsmeta
record, rewritten in place) loses every path under each folder; SNAPLIST
(rustic-bko ls of the snapshot), when given, must hold none of them and must
hold each folder itself (the images' one only where the source has it).
Prints a summary line for each.
"""
import sys

sys.path.insert(0, sys.argv[1])
import fsmeta  # noqa: E402

CACHE, IMAGES = "var/cache/backotter/rustic", "var/cache/backotter/images"
rec_p = sys.argv[2]
src = fsmeta.load_record(rec_p)
snap = None
if len(sys.argv) > 3:
    snap = set()
    with open(sys.argv[3]) as f:
        for line in f:
            snap.add(line.rstrip("\n").lstrip("/"))
said = []
for top in (CACHE, IMAGES):
    gone = [p for p in src if p.startswith(top + "/")]
    for p in gone:
        del src[p]
    if snap is not None:
        inside = [p for p in snap if p.startswith(top + "/")]
        if inside:
            sys.exit(f"the snapshot holds {len(inside)} paths in /{top}, e.g. {inside[0]}")
        if top not in snap and (top == CACHE or top in src):
            sys.exit(f"the snapshot hasn't the folder /{top} itself")
    if top == CACHE or top in src:
        said.append(f"{len(gone)} paths under /{top} left out of the source's record (the backup leaves them out; the folder itself kept, in the snapshot)")
fsmeta.write_record(src, rec_p)
print("\n".join(said))
