"""Haiku (docs/design/bs2-all.md, A6): haiku6, an MBR disk with one BFS
partition, /boot: os.family "haiku".  load writes the table, makes the BFS
anew (mkfs -t bfs) and runs makebootable, which writes the partition's own
offset into its boot block, so the partition may move.  _other.py says what
every family of a system other than Linux shares.

What the generator draws: the generic partition edits; BFS's partition
can't be resized or aligned (the edits refuse it), so gap_before (with the
room the target makes) and renumber (another MBR entry) are what's left.
fstab's /dev/disk/scsi/2/0/0/0 names the disk's first entry, so rule 3
keeps a renumber away from it while fstab names it so.  BFS's own geometry
(block size) and a BFS content recipe are A6's next step.

Tier 1 ("ht1-bsd", sources.no_prep()): ht1.sh hands a case to ht1-bsd.sh,
whose case mode for Haiku is testvm/backshot2/ht1-bsd-bs2-haiku.sh: the
drifted layout to load and the judge (--expect), the case's targets, load's
options and its snapshots (the other ones a seeded change apart, written
into the source's BFS by the rescuer).  Each case boots and backs up its own
source: bs2-host source prepares nothing and takes the corpus dump to draw
from.  Not built, so a FAIL or a refusal, never a PASS: content drift (none
is drawn: no_content), --reformat, and tier 2 (haiku6 is BIOS: none drawn).
"""

from . import _other as O
from .base import Family


def is_haiku(source, dump):
    return (dump.get("os") or {}).get("family") == "haiku"


def number_patterns(dump, dk, p):
    # /dev/disk/scsi/B/T/L/N: the disk's Nth partition, counted from 0.
    return [rf"/dev/disk/[a-z]+(?:/\d+)+/{p['number'] - 1}(?![0-9])"]


FAMILY = Family(
    name="haiku",
    piece="A6",
    priority=10,
    matches=is_haiku,
    number_patterns=number_patterns,
    content=O.no_content,
    grow_only=True,
    tier0="plan",
    tier1="ht1-bsd",
)
