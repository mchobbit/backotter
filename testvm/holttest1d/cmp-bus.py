#!/usr/bin/env python3
"""The dump of a system restored from a virtio disk onto an NVMe disk, as it
would name that disk on virtio: ht1.sh's HT_TARGET_BUS=nvme, for judge.py,
which compares a restored dump's every field with the source's.

Usage: cmp-bus.py SRC.json DST.json > OUT.json

SRC is the source's dump, of one virtio disk; DST the restored system's, of one
NVMe disk with the same serial and size.  OUT is DST, changed only so: the
disk's and its partitions' names (nvme0n1p2 is vda2), and the fields that say
what the disk is attached as (HARDWARE, and the links by ID, path and sequence
number), which are SRC's, and the "ssd" that btrfs itself adds to a mount's
options on a disk that doesn't rotate, where SRC's same mount has none.  Every field that describes what load wrote is DST's
own.  What was changed is listed on stderr.  Exit 1, and nothing on stdout,
when the two aren't such a pair.
"""
import json
import re
import sys

HARDWARE = ("devno", "model", "vendor", "wwid", "firmware_revision", "transport", "rotational")
BY_HARDWARE = re.compile(r"^/dev/disk/by-(id|path|diskseq)/")
# btrfs adds "ssd" to the options of a mount whose disk doesn't rotate, which
# QEMU's virtio disk says it does and its NVMe disk doesn't.  (fstab's own "ssd"
# is in the dump of fstab, which judge.py compares.)
SSD = re.compile(r",ssd(?=,|$)")


def one_disk(dump, transport, which):
    found = [d for d in dump["storage"]["disks"] if d.get("transport") == transport]
    if len(found) != 1:
        sys.exit(f"cmp-bus: {which} has {len(found)} {transport} disks, not one")
    return found[0]


def links(src, dst):
    """DST's links, with SRC's for those by ID, path and sequence number."""
    return sorted([x for x in dst.get("links") or [] if not BY_HARDWARE.match(x)]
                  + [x for x in src.get("links") or [] if BY_HARDWARE.match(x)])


def view(src, dst):
    """DST as on SRC's disk, and what was changed."""
    a, b = one_disk(src, "virtio", "the source"), one_disk(dst, "nvme", "the restored system")
    for k in ("serial", "size_bytes"):
        if not a.get(k) or a.get(k) != b.get(k):
            sys.exit(f"cmp-bus: the two disks' {k} differ: {a.get(k)} and {b.get(k)}")
    old, new = b["name"], a["name"]
    name = re.compile(rf"(?<![\w-]){re.escape(old)}(?:p(\d+))?(?![\w-])")

    def renamed(v):
        if isinstance(v, dict):
            return {renamed(k): renamed(x) for k, x in v.items()}
        if isinstance(v, list):
            return [renamed(x) for x in v]
        return name.sub(lambda m: new + (m.group(1) or ""), v) if isinstance(v, str) else v

    notes = [f"{old} named {new}"]
    out = renamed(dst)
    d = one_disk(out, "nvme", "the restored system")
    for k in HARDWARE:
        if k in d and d[k] != a.get(k):
            notes.append(f"{new} {k}: {d[k]} taken for {a.get(k)}")
            d[k] = a.get(k)
    parts = {p.get("number"): p for p in a.get("partitions") or []}
    d["links"] = links(a, d)
    for p in d.get("partitions") or []:
        if p.get("number") in parts:
            q = parts[p["number"]]
            p["links"], p["devno"] = links(q, p), q.get("devno")
    mounts = {m.get("target"): m for m in src["storage"].get("mounts") or []}
    for m in out["storage"].get("mounts") or []:
        was, now = (mounts.get(m.get("target")) or {}).get("super_options"), m.get("super_options")
        if m.get("fstype") == "btrfs" and was and now and not SSD.search(was) and SSD.search(now):
            notes.append(f"{m['target']}: btrfs's own ssd left out of its options")
            m["super_options"] = SSD.sub("", now)
    return out, notes


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__.split("\n\n")[1])
    with open(sys.argv[1]) as f, open(sys.argv[2]) as g:
        out, notes = view(json.load(f), json.load(g))
    print("\n".join(notes), file=sys.stderr)
    json.dump(out, sys.stdout, indent=1)


if __name__ == "__main__":
    main()
