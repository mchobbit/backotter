"""Redox (docs/design/bs2-all.md, A6): the guest redox, a system bko-holt
reads off its disks (os.read_offline), as Sculpt OS: GPT with a BIOS boot
partition (the bootloader's stage 2, which the MBR's code loads by LBA), an
ESP kept byte for byte, RedoxFS and swap.  load writes the table and the
boot code back as they were and makes RedoxFS anew (redoxfs-mkfs).
_other.py says what every family of a system other than Linux shares.

What the generator draws: gap_before, align and resize, on the swap and the
ESP's neighbours (RedoxFS's partition the edits refuse to resize).  Its own
rules, as Sculpt OS's: the BIOS boot partition stays where it is (the MBR
names its sectors by LBA) and the ESP keeps its size.  Not drawn: renumber
and swap_order (the bootloader looks for RedoxFS by the partition table's
order; fstab names /dev/vdb3).  Its tier 1 is bs2-offline.sh's to grow
(_other.TIER1_OFFLINE).
"""

from . import _other as O, sculpt
from .base import Family, Quirk


def is_redox(source, dump):
    o = dump.get("os") or {}
    return o.get("id") == "redox" or o.get("family") == "redox"


FAMILY = Family(
    name="redox",
    piece="A6",
    priority=10,
    matches=is_redox,
    quirks=[
        Quirk("redox-biosboot", "the MBR's code loads the BIOS boot partition by LBA, and it goes back byte for byte",
              sculpt.pinned_biosboot),
        Quirk("redox-esp", "the ESP goes back byte for byte", sculpt.esp_keeps_its_size),
    ],
    ops=O.drop("renumber", "swap_order"),
    content=O.no_content,
    grow_only=True,
    tier0="plan",
    tier1=None,
    tier1_why=O.TIER1_OFFLINE,
)
