"""BackShot2's tier 2 for illumos (docs/design/bs2-all.md, "illumos at tiers 1 and
2"): the PCI slot each of a source's disks has, off its dump, for
testvm/backshot2/ht1-bsd-bs2-illumos.sh, which puts each target of the rebuild's
rescuer, booted under OVMF with the case's own NVRAM, where its source disk is, so the
boot option OVMF makes for it is the restored disk's at its own slot (the restored
boot keeps the source's slots: ht1-bsd.sh's).  illumos names a disk by its PCI path
(c2t0d0 is pci1af4,2@3's blkdev), so the slot is the name, and the dump has it in
each pool's vdev phys_path.

Run as a module for the case mode: `python3 -m bs2lib.illumos_t1 slots DUMP` (its
slots, comma-separated, in the dump's disk order).
"""

import os
import re
import sys

# A virtio-blk disk on the root bus, SLOT in hex: /pci@0,0/pci1af4,2@SLOT/blkdev@0,0[:SLICE].
PHYS = re.compile(r"^/pci@0,0/pci1af4,2@([0-9a-f]+)/blkdev@0,0(:[a-z])?$")


def _vdevs(o):
    if isinstance(o, dict):
        if isinstance(o.get("path"), str) and isinstance(o.get("phys_path"), str):
            yield o["path"], o["phys_path"]
        for v in o.values():
            yield from _vdevs(v)
    elif isinstance(o, list):
        for v in o:
            yield from _vdevs(v)


def slots(dump):
    """The PCI slot (decimal) of each of DUMP's disks, in its order, from its pools' vdev
    phys_paths (/pci@0,0/pci1af4,2@SLOT/blkdev@0,0, SLOT in hex: a virtio-blk disk on the
    root bus): the on-disk labels' (zpool.cache's only when the dump read no label: an older
    cache may name another slot); raises ValueError when a disk has none, or two."""
    from . import dumpx
    z = (dump.get("storage") or {}).get("zfs") or {}
    seen = {}
    for path, phys in _vdevs(z.get("pools_from_labels") or z):
        m = PHYS.match(phys)
        disk = re.sub(r"(s[0-9]+|p[0-9]+)$", "", os.path.basename(path))
        if m:
            seen.setdefault(disk, set()).add(int(m.group(1), 16))
    out = []
    for dk in dumpx.disks(dump):
        s = seen.get(dk.get("name")) or set()
        if len(s) != 1:
            raise ValueError(f"{dk.get('name')}: {'no' if not s else len(s)} PCI slot{'s' if s else ''} in its pool's vdev phys_path")
        out.append(s.pop())
    if len(set(out)) != len(out):
        raise ValueError(f"two disks in one PCI slot: {out}")
    return out


def main(argv):
    if len(argv) == 3 and argv[1] == "slots":
        from . import dumpx
        try:
            print(",".join(str(s) for s in slots(dumpx.load(argv[2]))))
        except (ValueError, OSError) as e:
            print(f"illumos_t1 slots: {e}", file=sys.stderr)
            return 1
        return 0
    print("usage: python3 -m bs2lib.illumos_t1 slots DUMP", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
