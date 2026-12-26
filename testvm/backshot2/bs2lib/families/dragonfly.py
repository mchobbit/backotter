"""DragonFly BSD (docs/design/bs2-all.md, A4): dragonfly6, an MBR slice
(vbd0s1) holding a disklabel64: UFS /boot (s1a), swap (s1b), HAMMER2 /
(s1d, fstab's /dev/vbd0s1d@ROOT): os.family "dragonfly".  _other.py says
what every family of a system other than Linux shares; tiers 1 and 2 are
ht1-bsd.sh's case mode (bs2lib/bsd.py), with no content drift: / is
HAMMER2, which bsd.py's recipes don't plant on yet.

What the generator draws: no partition edit (the disklabel64's partitions
are offsets in the slice that the generic edits don't move with it, and
fstab names them by the slice's number); a bigger target and the options.
HAMMER2's drift (newfs_hammer2's geometry) is A4's next step.
"""

from .. import bsd as B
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
    content=B.content,
    grow_only=True,
    tier0="plan",
    tier1=B.TIER1,
    tier1_why=B.TIER1_WHY,
)
