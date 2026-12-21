"""illumos (docs/design/bs2-all.md, A5): OmniOS (omnios58, omnios60, their
-mirror) and OpenIndiana (oi2610, oi2610-bios): os.family "illumos".  An
EFI label: the ESP (s0, kept byte for byte), the ZFS root pool rpool (s1)
and the reserved partition (s8, entry 9).  load writes the label with
write-table and makes the pool anew; the boot environments, inactive ones
too (OpenIndiana's, FO3), come back as full copies, so a target is never
smaller (grow_only).  _other.py says what every family of a system other
than Linux shares.

Tiers 1 and 2 ("ht1-bsd", sources.no_prep()): ht1.sh hands a case to
ht1-bsd.sh, whose case mode for illumos is testvm/backshot2/ht1-bsd-bs2-illumos.sh
(docs/design/bs2-all.md, "illumos at tiers 1 and 2"): the drifted layout to
load and the judge (--expect), each target the case's size, load's options and
its snapshots (the other ones a seeded change apart, written into the source's
pool by the rescuer); tier 2 (oi2610, UEFI) with one NVRAM over the rebuild's
rescuer and the restored boot, the targets in their source disks' PCI slots
(bs2lib/illumos_t1.py).  Each case boots and backs up its own source.  Only
HoltTest2's illumos guests take it (sources.py: omnios58's two stay tier 0).

What the generator draws: gap_before, align and resize (the pool's
partition the edits refuse), on the first disk.  Not drawn:
- renumber and swap_order: illumos names a partition by its number (cXtYdZsN
  is entry N+1), and the pool's vdevs, bootadm and the loader's
  currdev name the slice;
- a reserved partition (entry 9) of another size: illumos's efi_write makes
  it 16,384 sectors.
"""

from .. import dumpx
from . import _other as O, sculpt
from .base import Family, Quirk

RESERVED = "6a945a3b-1dd2-11b2-99a6-080020736631"


def is_illumos(source, dump):
    return (dump.get("os") or {}).get("family") == "illumos"


def reserved_keeps_its_size(source, drifted, edits):
    def sizes(d):
        return {p["uuid"]: p["sectors"] for dk in dumpx.disks(d) for p in dk.get("partitions") or []
                if str(p.get("type")).lower() == RESERVED}
    a, b = sizes(source), sizes(drifted)
    return [(3, f"the reserved partition {u}: {a[u]} -> {b.get(u)} sectors; efi_write makes it {a[u]}")
            for u in sorted(a) if a[u] != b.get(u)]


FAMILY = Family(
    name="illumos",
    piece="A5",
    priority=10,
    matches=is_illumos,
    quirks=[
        Quirk("illumos-esp", "the ESP goes back byte for byte", sculpt.esp_keeps_its_size),
        Quirk("illumos-reserved", "the EFI label's reserved partition is efi_write's size", reserved_keeps_its_size),
    ],
    ops=O.drop("renumber", "swap_order"),
    content=O.no_content,
    grow_only=True,
    tier0="plan",
    tier1="ht1-bsd",
)
