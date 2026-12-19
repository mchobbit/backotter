"""OpenBSD (docs/design/bs2-all.md, A4): openbsd8, an MBR slice (entry 4,
type 0xa6) holding a disklabel whose partitions fstab names by the disk's
DUID (bc00000000000001.a): os.family "openbsd".  _other.py says what every
family of a system other than Linux shares.

What the generator draws: no partition edit (the disklabel's partitions
are absolute sectors, which no generic edit moves with the slice); a
bigger target and the options.  Its own drift (the disklabel's partitions,
FFS's newfs geometry) is A4's next step, after a tier 1 driver.
"""

from . import _other as O
from .base import Family


def is_openbsd(source, dump):
    return (dump.get("os") or {}).get("family") == "openbsd"


FAMILY = Family(
    name="openbsd",
    piece="A4",
    priority=10,
    matches=is_openbsd,
    ops=O.drop(*O.PARTITION_OPS),
    content=O.no_content,
    grow_only=True,
    tier0="plan",
    tier1=None,
    tier1_why=O.TIER1_BSD,
)
