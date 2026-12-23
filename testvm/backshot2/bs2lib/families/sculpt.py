"""Sculpt OS (Genode; docs/design/bs2-all.md, A6): a system bko-holt reads
off its disks, the guest sculpt2610.

Its disk is Sculpt's own image, grown: BIOSBOOT (GRUB's core.img), GRUB2 (an
ESP: the BIOS GRUB's modules and grub.cfg, and the EFI GRUBs) and GENODE*
(ext2: /boot with the kernel and its grub.cfg, /depot, and what the user
keeps).  The dump holds the MBR's code, BIOSBOOT and the ESP byte for byte,
and load writes them back (holt/src/other/load.rs, load/writetable.rs), so
what those bytes name is what rule 3 pins; GENODE's ext2 is made new from
its geometry and its files restored.  Nothing regenerates a boot loader.

What the generator draws:
- gap_before: the ESP, or GENODE, and what follows, moved on;
- align: GENODE's start, off 1 MiB;
- renumber: BIOSBOOT or the ESP in another entry of the GPT;
- resize: GENODE, with its ext2 or leaving it smaller than the partition;
- ext4_geometry: GENODE's ext2 (block size, inode size, inodes per group,
  reserved GDT blocks), as mke2fs, which Sculpt's "Format" runs, makes it;
- disk_size (its own): the same image on a smaller or bigger disk, GENODE
  as big as the disk lets it be (Sculpt's "Expand") or as it was;
- target_size: a target disk bigger than the layout's, never smaller;
- content on GENODE's ext2 (ext-1-32bit), --snapshot.

Not drawn, and why:
- swap_order: BIOSBOOT is pinned and rule 3 refuses to reorder GENODE, which
  the ESP's grub.cfg names by number;
- a smaller target and --fit-largest: load refuses them for this layout
  (its table is write-table's, not the sfdisk script the fit rewrites);
  disk_size draws the smaller disk in the layout itself instead;
- --reformat: the family's load takes none (sweep.reformat_choices() has no
  choice on a layout of another OS); --no-nvram, --removable: BIOS;
- 128-byte inodes: what the disk and the recipe hold has nanoseconds, which
  they don't;
- tier 2: the guest boots by BIOS, with no NVRAM of its own to keep.  Tier
  1 boots the restored disk both ways, as HoltTest1's ht1-offline.sh: under
  SeaBIOS and under OVMF (sculpt-check.sh --uefi; the source by BIOS only).
  Tier 0 is the plan and its invariants ("plan"): the dry runs need the
  source's own tools in a chroot, and Sculpt has no Linux userland.
"""

from .. import dumpx, edits as E
from ..geometry import Invalid
from . import linux
from .base import Family, Quirk

BIOS_BOOT = "21686148-6449-6e6f-744e-656564454649"
DISK_MIN = 1 << 30      # (its used bytes are ~150 MiB, the content drift's bound as much again)
GROW_MAX = 1 << 34      # 16 GiB more at most: a sparse image, but mke2fs writes its inode tables


def is_sculpt(source, dump):
    o = dump.get("os") or {}
    return o.get("id") == "sculpt" or o.get("family") == "genode"


def bios_boot(d):
    """Every BIOS boot partition: {disk name: (start, sectors)}."""
    return {dk["name"]: (p["start_lba"], p["sectors"]) for dk in dumpx.disks(d) for p in dk.get("partitions") or []
            if str(p.get("type")).lower() == BIOS_BOOT}


def is_genode(p):
    return p.get("partlabel") in ("GENODE", "GENODE*")


def pinned_biosboot(source, drifted, edits):
    a, b = bios_boot(source), bios_boot(drifted)
    return [(3, f"BIOSBOOT on {n}: {a[n]} -> {b.get(n)}; the MBR's and core.img's own sectors name it by LBA")
            for n in sorted(a) if a[n] != b.get(n)]


def esp_keeps_its_size(source, drifted, edits):
    def sizes(d):
        return {p["uuid"]: p["sectors"] for dk in dumpx.disks(d) for p in dk.get("partitions") or [] if "esp_image" in p}
    a, b = sizes(source), sizes(drifted)
    return [(3, f"the ESP {u}: {a[u]} -> {b.get(u)} sectors; it is kept byte for byte") for u in sorted(a) if a[u] != b.get(u)]


def names_by_number(dump, dk, p):
    return [f"the ESP's grub.cfg boots ($disc,{p['number']})"] if is_genode(p) else []


class DiskSize(E.Op):
    """disk_size DISK: the layout's own disk is BY_SECTORS longer or shorter,
    its GPT's end with it (the last usable sector, the backup header, the
    protective MBR), and its last partition then ends at the last usable
    sector (EXPAND, or when the disk got too short for it) or where it did."""
    name = "disk_size"
    numeric = ("by_sectors",)

    @staticmethod
    def _last(dk):
        return max(dk["partitions"], key=dumpx.end)

    def apply(self, d, e):
        dk = dumpx.disk(d, e["disk"])
        ss, by, t = dumpx.sector(dk), e["by_sectors"], dumpx.table(dk)
        dk["size_bytes"] += by * ss
        E._words(dk)
        t["last_usable_lba"] += by
        t["backup_lba"] += by
        for x in (t.get("protective_mbr") or {}).get("entries") or []:
            if x.get("type") == "0xee":
                x["sectors"] += by
                x["size_bytes"] = x["sectors"] * ss
        if e.get("last_sectors"):
            p = dumpx.part(dk, e["partition"])
            E.set_part(dk, p, p["start_lba"], e["last_sectors"])

    def build(self, d, params):
        dk = dumpx.disk(d, params.get("disk"))
        by, expand = params["by_sectors"], bool(params.get("expand"))
        t, ss = dumpx.table(dk), dumpx.sector(dk)
        if by == 0:
            raise Invalid("no change")
        if t.get("type") != "gpt" or not t.get("backup_at_end") or not t.get("last_usable_lba") or not t.get("backup_lba"):
            raise Invalid("not a GPT that ends with its disk")
        for x in (t.get("protective_mbr") or {}).get("entries") or []:
            if x.get("type") == "0xee" and x["start_lba"] + x["sectors"] != t["backup_lba"] + 1:
                raise Invalid("a protective MBR that doesn't end with its disk")
        if dk["size_bytes"] + by * ss < DISK_MIN:
            raise Invalid("too small a disk")
        last = self._last(dk)
        hi = t["last_usable_lba"] + by
        e = {"op": self.name, "disk": dk["name"], "by_sectors": by, "expand": expand}
        n = hi + 1 - last["start_lba"]
        if (expand or n < last["sectors"]) and n != last["sectors"]:
            if n < E.MIB_SECTORS:
                raise Invalid("too small")
            c = last.get("content") or {}
            if c.get("type") == "vfat" or last.get("boot_code"):
                raise Invalid("the last partition can't change its size")
            tmp = dumpx.clone(d)
            tdk = dumpx.disk(tmp, dk["name"])
            tp = dumpx.part(tdk, last["number"])
            E.set_part(tdk, tp, tp["start_lba"], n)
            sets = E.propagate(tmp, tp, n * ss, grow_fs=True)
            e.update(partition=last["number"], last_sectors=n)
            if sets:
                e["sets"] = sets
        return e


def draw_disk_size(rng, d, h=None):
    from ..generate import MIB, logu
    dk = dumpx.disk(d)
    ss = dumpx.sector(dk)
    if rng.random() < 0.6:
        by = -logu(rng, 1, max(1, (dk["size_bytes"] - DISK_MIN) // ss))
    else:
        by = logu(rng, 1, GROW_MAX // ss)
    if rng.random() < 0.5 and abs(by) * ss >= MIB:
        by = int(by / (MIB // ss)) * (MIB // ss)   # (whole MiB, as most disks: towards zero)
    return [("disk_size", {"disk": dk["name"], "by_sectors": by, "expand": rng.random() < 0.7})]


def ops(dump, weights):
    return {k: v for k, v in weights.items() if k != "swap_order"}


FAMILY = Family(
    name="sculpt",
    piece="A6",
    priority=10,
    matches=is_sculpt,
    tables=[("e2fsprogs", "1.42", {"block_size": [1024, 2048, 4096], "inode_size": [256, 512, 1024]})],
    quirks=[
        Quirk("sculpt-biosboot", "the MBR's boot.img and core.img's first sector name core.img's sectors by LBA, and go back byte for byte",
              pinned_biosboot),
        Quirk("sculpt-esp", "the ESP goes back byte for byte", esp_keeps_its_size),
    ],
    ops=ops,
    draws={"disk_size": (draw_disk_size, 3, "partition")},
    edits={"disk_size": DiskSize()},
    names_by_number=names_by_number,
    content=linux.content,
    grow_only=True,
    tier0="plan",
    tier1="offline",
)
