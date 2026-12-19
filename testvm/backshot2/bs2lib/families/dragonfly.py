"""DragonFly BSD (docs/design/bs2-all.md, A4): dragonfly6, an MBR slice
(vbd0s1) holding a disklabel64: UFS /boot (s1a), swap (s1b), HAMMER2 /
(s1d, fstab's /dev/vbd0s1d@ROOT): os.family "dragonfly".  _other.py says
what every family of a system other than Linux shares.

What the generator draws: no partition edit (the disklabel64's partitions
are offsets in the slice that the generic edits don't move with it, and
fstab names them by the slice's number); a bigger target and the options.
HAMMER2's drift (newfs_hammer2's geometry) is A4's next step.
"""

from . import _other as O
from .base import Family


def is_dragonfly(source, dump):
    return (dump.get("os") or {}).get("family") == "dragonfly"


FAMILY = Family(
    name="dragonfly",
    piece="A4",
    priority=10,
    matches=is_dragonfly,
    ops=O.drop(*O.PARTITION_OPS),
    content=O.no_content,
    grow_only=True,
    tier0="plan",
    tier1=None,
    tier1_why=O.TIER1_BSD,
)
