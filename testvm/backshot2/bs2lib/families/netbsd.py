"""NetBSD (docs/design/bs2-all.md, A4): netbsd11 (an MBR slice holding a
disklabel: ld0a /, ld0b swap) and alpinebsd (GPT with wedges: dk0 the ESP,
dk1 swap, dk2 /): os.family "netbsd".  _other.py says what every family of
a system other than Linux shares; tiers 1 and 2 are ht1-bsd.sh's case mode
(bs2lib/bsd.py), with content drift (ffs-1, its recipe here; OpenBSD's too)
on FFS.

What the generator draws:
- on an MBR disk, no partition edit: the disklabel's partitions inside the
  slice are absolute sectors, which none of the generic edits moves with
  it, so a slice moved, aligned or resized would leave the label pointing
  elsewhere; only a bigger target and the options;
- on a GPT disk: gap_before, align and resize (UFS's partition the edits
  refuse); no renumber or swap_order: the kernel numbers its wedges (dkN)
  in the table's order, and the source mounts / as dk2;
- the ESP goes back byte for byte (its esp_image), so it keeps its size.
"""

from .. import bsd as B, dumpx
from . import _other as O, sculpt
from .base import Family, Quirk


def is_netbsd(source, dump):
    return (dump.get("os") or {}).get("family") == "netbsd"


def ops(dump, weights):
    if any(dumpx.table(dk).get("type") != "gpt" for dk in dumpx.disks(dump)):
        return O.drop(*O.PARTITION_OPS)(dump, weights)
    return O.drop("renumber", "swap_order")(dump, weights)


FAMILY = Family(
    name="netbsd",
    piece="A4",
    priority=10,
    matches=is_netbsd,
    quirks=[Quirk("netbsd-esp", "the ESP goes back byte for byte", sculpt.esp_keeps_its_size)],
    ops=ops,
    recipes={"ffs-1": B.RECIPES["ffs-1"]},
    fs_can={"ffs": B.FS_CAN["ffs"]},
    content=B.content,
    grow_only=True,
    tier0="plan",
    tier1=B.TIER1,
    tier1_why=B.TIER1_WHY,
)
