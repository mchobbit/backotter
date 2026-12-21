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
order; fstab names /dev/vdb3).

Tier 1 (2026-12-20) runs through bs2-offline.sh, as Sculpt OS's: HoltTest1's
ht1-offline.sh round trip for Redox on a case.  The case backs up its own
tree, RedoxFS mounted by redoxfs (FUSE, ~/backotter-work/tools/redox/bin)
from a raw throwaway copy; load runs in the rescuer with redoxfs and
redoxfs-mkfs installed; the restored disk is judged by fsmeta (no atimes:
the FUSE driver sets them on every read), by a boot to root's login on its
serial console (redox/console.py, under SeaBIOS: the guest's firmware) and
by its dump against the drifted layout.
- No tier 2: the guest boots by BIOS (its corpus dump's firmware), with no
  NVRAM to keep.  Nothing boots the restored disk under OVMF either:
  HoltTest1 never has (ht1-offline.sh boots Redox one way), so a Redox UEFI
  boot is unproven, not a check to add here.
- No content drift: content.plan() plants owners, modes (set-uid ones too),
  hard links, a FIFO and holes on every filesystem, and redoxfs's FUSE side
  lets no chmod through and writes uid 0 (make-redox.sh, "What was
  installed"), so a RedoxFS recipe needs what that driver keeps found out on
  a farm host first.  A --snapshot case's changes between its backups
  (content.change(): two files and a directory) are made, under umask 022.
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
    tier1="offline",
)
