"""What the families of systems other than Linux share (docs/design/bs2-all.md,
A4-A6): the BSDs, illumos, Haiku and Redox.  Not a family itself (a module
whose name starts with "_" isn't in the registry).

What all of them have in common, and why:
- grow_only: load writes their tables itself (write-table, gpart, fdisk,
  disklabel), not the sfdisk script --fit-largest rewrites, and refuses
  --fit-largest on such a layout ("--fit-largest changes the partition
  tables sfdisk writes; this dump is freebsd's, whose table load writes
  itself"), so a drawn target is never smaller than the layout's disk;
- tier0 "plan": the dry runs would need the source's own gpart, newfs,
  zpool or mkbfs in a booted source guest ("guest", not built); load's plan
  of the drifted layout and its invariants run on any Linux host;
- tier1 None: their HoltTest1 driver is testvm/holttest1d/ht1-bsd.sh (and
  Redox's ht1-offline.sh), neither of which takes BackShot2's case (the
  drifted layout, the case's targets and options, content planted in the
  source): the word runs their tier 0 and lists their tiers 1 and 2 as
  SKIPPED (Haiku's tier1 is "ht1-bsd" since ht1-bsd.sh's case mode for it:
  families/haiku.py);
- no content drift: their content recipes (UFS/FFS, HAMMER2, BFS, RedoxFS,
  ZFS) plant through the tier 1 driver, which isn't there yet (Haiku's is,
  but no BFS recipe yet).

What the generic draws already refuse here, so no family says it again:
resizing or aligning a partition whose filesystem or container the draws
can't follow (ZFS, UFS, GELI, BFS, RedoxFS: edits.propagate), and moving a
logical partition.
"""

from .. import dumpx

TIER1_BSD = ("ht1-bsd.sh, its HoltTest1 driver, takes no BackShot2 case of this OS (its HT_VARIANT=bs2 "
             "case mode is Haiku's only: the drifted layout, the case's targets and options, content "
             "planted through the rescuer)")
TIER1_OFFLINE = ("bs2-offline.sh takes Sculpt OS only: Redox's backup (redoxfs on a raw copy), its "
                 "serial-console boot check and a RedoxFS content recipe aren't built")
PARTITION_OPS = ("gap_before", "align", "renumber", "resize", "swap_order")


def drop(*names):
    """An ops hook: the generic weights without NAMES."""
    def ops(dump, weights):
        return {k: v for k, v in weights.items() if k not in names}
    return ops


def no_content(dump, fstype):
    return None


def _parts(d):
    return {(dk["name"], p["number"]): p for dk in dumpx.disks(d) for p in dk.get("partitions") or []}


def boot_code_keeps_its_size(source, drifted, edits):
    """A partition the dump holds boot code for (freebsd-boot's gptboot or
    gptzfsboot; Redox's BIOS boot) is written back as it was: shrunk, the code
    no longer fits; grown, nothing uses the rest.  It may move."""
    a, b = _parts(source), _parts(drifted)
    out = []
    for k, p in sorted(a.items()):
        if not p.get("boot_code"):
            continue
        q = next((x for x in b.values() if x.get("uuid") == p.get("uuid")), None) if p.get("uuid") else b.get(k)
        if q is not None and q["sectors"] != p["sectors"]:
            out.append((3, f"{p['name']}: {p['sectors']} -> {q['sectors']} sectors; its boot code goes back as it was"))
    return out


def glabel_keeps_its_size(source, drifted, edits):
    """A partition with a glabel (FreeBSD's GEOM label, in the provider's last
    sector; fstab names it /dev/label/NAME) keeps its size: the label is
    where the partition ends."""
    names = {g.get("device") for g in dumpx.storage(source).get("glabels") or [] if isinstance(g, dict)}
    a, b = _parts(source), _parts(drifted)
    out = []
    for k, p in sorted(a.items()):
        if p.get("name") not in names and not p.get("glabel"):
            continue
        q = next((x for x in b.values() if x.get("uuid") == p.get("uuid")), None) if p.get("uuid") else b.get(k)
        if q is not None and q["sectors"] != p["sectors"]:
            out.append((3, f"{p['name']}: {p['sectors']} -> {q['sectors']} sectors; its glabel is in its last sector"))
    return out
