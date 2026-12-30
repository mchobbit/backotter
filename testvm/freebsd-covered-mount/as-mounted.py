#!/usr/bin/env python3
"""The dump FILE with fstab's line for A (/link/data) turned into one for what was seen there.

    as-mounted.py FILE >NEW

ht1-bsd.sh mounts a source's disks by the dump's fstab, but B isn't in it.  NEW is only for that;
bko-holt and the judge get the dump as it is.  Exit 1 when the dump doesn't have the case: A, then
B, mounted at /data.
"""
import json
import sys

d = json.load(open(sys.argv[1]))
s = d["storage"]
at = [m.get("device") for m in s["mounts"] if m.get("target") == "/data"]
lines = [e for e in s["fstab"] if e.get("file") == "/link/data"]
if at != ["vtbd1p1", "vtbd1p2"] or len(lines) != 1 or lines[0].get("resolves_to") != "vtbd1p1":
    sys.exit(f"as-mounted: not the case: at /data {at}, fstab's /link/data {[e.get('resolves_to') for e in lines]}")
lines[0].update(spec="/dev/vtbd1p2", file="/data", resolves_to="vtbd1p2")
json.dump(d, sys.stdout)
