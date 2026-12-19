"""FreeBSD and the systems built from it (docs/design/bs2-all.md, A4): the
guests freebsd14, freebsd15 (-mirror, -geli, -geli-bios, -geli-ufs),
ghostbsd26 (-zfs) and hardenedbsd15 (-zfs): os.family "freebsd".

GPT disks: freebsd-boot (gptboot or gptzfsboot, which the PMBR finds by
its type), swap, and a ZFS pool, a UFS root or GELI providers.  load writes
the source's table with write-table and remakes the rest (gpart, newfs,
zpool create, geli init); _other.py says what every family of a system
other than Linux shares (grow_only, tier 0 "plan", no tier 1 driver yet,
no content drift).

What the generator draws: the generic partition edits, gap_before, align,
renumber, resize and swap_order, on the first disk; what they can't follow
(a ZFS member, UFS, GELI) the generic edits refuse.  Rule 3 holds fstab's
/dev/vtbd0pN (and .eli) names, as for Linux, and loader.conf's text
(vfs.root.mountfrom) as well.  Its own rules:
- freebsd-boot keeps its size (_other.boot_code_keeps_its_size);
- a partition with a glabel keeps its size (the label is its last sector:
  ghostbsd26's /dev/label/rootfs0 and swap0).
"""

import json

from . import _other as O
from .base import Family, Quirk


def is_freebsd(source, dump):
    return (dump.get("os") or {}).get("family") == "freebsd"


def config_texts(dump):
    b = dump.get("boot") or {}
    return [json.dumps(b.get("loader_conf"))] if b.get("loader_conf") else []


FAMILY = Family(
    name="freebsd",
    piece="A4",
    priority=10,
    matches=is_freebsd,
    quirks=[
        Quirk("freebsd-boot", "freebsd-boot's gptboot or gptzfsboot goes back as it was", O.boot_code_keeps_its_size),
        Quirk("freebsd-glabel", "a glabel is the provider's last sector", O.glabel_keeps_its_size),
    ],
    config_texts=config_texts,
    content=O.no_content,
    grow_only=True,
    tier0="plan",
    tier1=None,
    tier1_why=O.TIER1_BSD,
)
