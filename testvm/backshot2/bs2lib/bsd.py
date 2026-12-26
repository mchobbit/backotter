"""BackShot2's tiers 1 and 2 for the BSD families (docs/design/bs2-all.md, "A4: the
BSDs' tiers 1 and 2"): freebsd (FreeBSD, GhostBSD, HardenedBSD), netbsd (NetBSD,
AlpineBSD), openbsd and dragonfly.  Their tier 1 driver is HoltTest1's own,
testvm/holttest1d/ht1-bsd.sh, with HT_VARIANT=bs2 and the hooks of
testvm/backshot2/bs2-bsd.sh: the source booted and dumped as ever, the case's edits
applied to that dump (bs2-host apply), the content drift planted through the rescuer
(Linux can't write UFS, FFS or HAMMER2), N backups with the case's changes between,
targets of the case's sizes, its load options, and judge.py --expect against the
drifted layout.  Tier 2 (a UEFI source): the restored disk boots twice on one kept
NVRAM, each disk behind a PCIe root port of its own (bs2-bsd.sh, "Tier 2").

What differs from Linux's tier 1 (ht1.sh with ht1-bs2.sh), and why:
- the plumbing is Haiku's (tier1 "ht1-bsd": sources.no_prep(), sources.platform(),
  bs2-host holt_for() and bins(SOURCE)): bko-holt and rustic-bko are the platform's own
  (ht1-bsd.sh picks them: HT_HOLT_BIN's or holt-bin's PLATFORM/bko-holt), never
  bs2-host's Linux one; nothing is prepared (cases are drawn from the corpus dump) and
  nothing reused: each case boots its source and backs up its own tree, in the
  rescuer's disk as HoltTest1 does;
- the content drift is planted by a POSIX sh script and a payload of the files' bytes
  made here (plant_script(), change_script()), on a read-write mount of the source in the
  rescuer, only where /srv/bs2 is on UFS or FFS (content()); a --snapshot case elsewhere
  (ZFS, HAMMER2) backs up the same tree N times;
- the recipes (ufs-1, ffs-1) are the generic shape less the deep tree (BSD's PATH_MAX is
  1,024 bytes: no path past it can be made or listed by mtree), with names of any bytes
  and no xattrs, ACLs, capabilities, file flags, device nodes or times outside 1970-2038
  (none of those is planted or judged yet: FS_CAN);
- a GELI provider whose key slot 1 is in use (freebsd15-geli-ufs) takes slot 1's key
  file: at tier 0 a stand-in path (geli_slot1_key_files(): the plan never reads it), at
  tier 1 the guest's own console-passphrase-slot1 (ht1-bsd.sh's GELI_KEY1).

Pure but for the corpus reads (is_bsd() through sources.dump()).
"""

import random
import time

from . import content as C

FAMILIES = ("freebsd", "netbsd", "openbsd", "dragonfly")
TIER1 = "ht1-bsd"
TIER1_WHY = ("ht1-bsd.sh with bs2-bsd.sh's hooks (HT_VARIANT=bs2): the drifted layout, the case's targets "
             "and options, content planted through the rescuer")

# The BSDs' symlink(2) takes a target of up to PATH_MAX (1,024) bytes with its NUL, but the
# verify's listing caps a/long lower (plan()'s SYMLINK_MAX): mtree -c (FreeBSD, NetBSD,
# OpenBSD alike) formats each keyword in a 1,024-byte buffer, so "link=" and a target of
# more than 1,018 bytes come out cut short, and mtree -f then reports the restored link,
# whole, as differing (bs2a-20261221-1312: 1,019 bytes listed as 1,018).
SYMLINK_MAX = 1018
RECIPES = {
    "ufs-1": dict(C.SHAPE, deep=0, fs=["ufs"]),
    "ffs-1": dict(C.SHAPE, deep=0, fs=["ffs"]),
}
# What the plant script makes there beyond FIFOs, hard links, holes and 255-byte names:
# names of any bytes (UFS and FFS keep a name's bytes as they are).
FS_CAN = {"ufs": {"rawnames"}, "ffs": {"rawnames"}}
RECIPE_OF = {"ufs": "ufs-1", "ffs": "ffs-1"}

# geli_slot1_key_files()'s stand-in: tier 0's plan never opens a key file (bs2_plan).
TIER0_KEY = "/bs2-tier0/geli-slot1"


def content(dump, fstype):
    """A family's content hook: the recipe for /srv/bs2 on FSTYPE, or None (ZFS,
    HAMMER2: no planting there, as for Linux's ZFS)."""
    return RECIPE_OF.get(fstype)


def is_bsd(source, dump=None):
    """Whether SOURCE (its DUMP, else its corpus dump) is of a BSD family whose tier 1
    is ht1-bsd.sh's case mode."""
    from . import families as F, sources as SRC
    d = dump if dump is not None else SRC.dump(source)
    if d is None:
        return False
    fam = F.family_of(source, d)
    return bool(fam and fam.name in FAMILIES and fam.tier1 == TIER1)


def geli_slot1_key_files(layout):
    """Tier 0's load options for LAYOUT's GELI providers whose key slot 1 is in use:
    --key-file PART:1=TIER0_KEY each (load refuses the layout without slot 1's key:
    other/geli.rs), as tier 1's load gets the guest's own (ht1-bsd.sh's GELI_KEY1)."""
    out = []
    for dk in (layout.get("storage") or {}).get("disks") or []:
        for p in dk.get("partitions") or []:
            g = p.get("geli")
            if isinstance(g, dict) and 1 in (g.get("keys") or []) and p.get("name"):
                out += ["--key-file", f"{p['name']}:1={TIER0_KEY}"]
    return out


def writable(dump):
    """(fstype, whether the plant and change scripts write there) of the filesystem that
    holds /srv/bs2 in DUMP."""
    m = C.srv_mount(dump)
    fs = (m or {}).get("fstype")
    return fs, fs in RECIPE_OF


# ---- the plant and change scripts --------------------------------------------------------
#
# Each is a POSIX sh script (the rescuer's /bin/sh, through ht1-bsd.sh's shk) and a payload
# of the bytes its files hold, each piece at a BLOCK boundary of the payload: dd copies a
# piece to its offset in its file (a hole's start is a multiple of content.CHUNK, so every
# piece but a file's last starts and ends on a BLOCK), and a dd of /dev/null with seek= sets
# the file's size (BSD's dd truncates the output at the seek offset), leaving the holes.
# Names, link targets and paths go through printf %b with \0NNN for every byte that isn't
# plain, so a name of any bytes (a newline, 0xff) is the name planted.

BLOCK = 4096
SAFE = frozenset(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789/._-+,=:@")


def _q(b):
    """B (bytes) as printf %b's argument, single-quoted: \\0NNN for every byte not in SAFE."""
    return "'" + "".join(chr(c) if c in SAFE else "\\0%03o" % c for c in b) + "'"


def _path(var, rel):
    """The sh lines that set VAR to $D/REL (REL's bytes exactly, a trailing newline too)."""
    return f"{var}=$(printf %b {_q(rel)}; echo x); {var}=$D/${{{var}%x}}"


def _stamp(ns):
    """touch -t's [[CC]YY]MMDDhhmm.SS of NS (UTC: the script runs with TZ=UTC0)."""
    return time.strftime("%Y%m%d%H%M.%S", time.gmtime(ns // 10**9))


class _Payload:
    def __init__(self):
        self.data = bytearray()

    def piece(self, b):
        """B's first block in the payload (B padded to BLOCK)."""
        at = len(self.data) // BLOCK
        self.data += b
        self.data += b"\0" * (-len(b) % BLOCK)
        return at


def _write(lines, payload, var, size, pieces):
    """The lines that make $VAR a file of SIZE bytes holding PIECES ([(offset, bytes)])."""
    lines.append(f': > "${var}" || fail "can\'t create" "${var}"')
    for off, b in pieces:
        if not b:
            continue
        at = payload.piece(b)
        lines.append(f'dd if="$P" of="${var}" bs={BLOCK} skip={at} seek={off // BLOCK} count={-(-len(b) // BLOCK)} '
                     f'conv=notrunc 2>/dev/null || fail "data at {off}" "${var}"')
    lines.append(f'dd if=/dev/null of="${var}" bs=1 seek={size} count=0 2>/dev/null || fail "size {size}" "${var}"')


HEAD = """\
# {what} (bs2lib/bsd.py, for bs2-bsd.sh): the case's content drift under {dir},
# made through the rescuer.  The source's root is mounted read-write at {root}; the
# payload, {payload}, holds the files' bytes and goes at the end.
PATH=/sbin:/bin:/usr/sbin:/usr/bin; export PATH
TZ=UTC0; export TZ
umask 022
R={root} P={payload} D={root}{dir} f=0
fail() {{ echo "could not plant: $1: $2"; f=$((f + 1)); }}
for x in "$R{top}" "$D"; do
    [ ! -L "$x" ] || {{ echo "could not plant: $x is a symlink (never followed)"; rm -f "$P"; exit 1; }}
done
mkdir -p "$D" || {{ echo "could not plant: no $D"; rm -f "$P"; exit 1; }}
"""


def _head(what, root, payload, srv_dir):
    top = "/" + srv_dir.strip("/").split("/")[0]
    return HEAD.format(what=what, dir=srv_dir, root=root, payload=payload, top=top).splitlines()


def plant_script(content, fs_type, root, payload, srv_dir=C.DIR, symlink_max=SYMLINK_MAX):
    """(the sh script, its payload's bytes, how many entries) that plant CONTENT's plan
    on FS_TYPE under ROOT + SRV_DIR, as content.plant() does on a mounted Linux tree:
    each entry made, its owner and mode, then the times, deepest first (a child made
    moves its directory's mtime).  A symlink's time is the one its making gives it
    (touch -h isn't on every BSD); a time is to the second (touch -t)."""
    entries = C.plan(content, fs_type, symlink_max=symlink_max)
    payload_b = _Payload()
    lines = _head("bs2-host bsd-scripts: plant", root, payload, srv_dir)
    for e in entries:
        rel = bytes.fromhex(e["path"])
        k = e["kind"]
        lines.append(f"# {e['i']}: {k}")
        lines.append(_path("t", rel))
        if k == "dir":
            lines.append('mkdir "$t" || fail dir "$t"')
        elif k == "file":
            pieces, pos = [], 0
            for off, ln in sorted(e.get("holes") or []) + [[e["size"], 0]]:
                if off > pos:
                    pieces.append((pos, C._data(e["fill"] + pos, off - pos)))
                pos = max(pos, off + ln)
            _write(lines, payload_b, "t", e["size"], pieces)
        elif k == "hardlink":
            lines.append(_path("s", bytes.fromhex(e["to"])))
            lines.append('ln "$s" "$t" || fail "hard link" "$t"')
            continue
        elif k == "symlink":
            to = bytes.fromhex(e["to"])
            lines.append(f"s=$(printf %b {_q(to)}; echo x)")
            lines.append('ln -s "${s%x}" "$t" || fail symlink "$t"')
            continue
        elif k == "fifo":
            lines.append('mkfifo "$t" || fail fifo "$t"')
        elif k in ("chr", "blk"):
            lines.append(f'mknod "$t" {"c" if k == "chr" else "b"} {e["rdev"][0]} {e["rdev"][1]} || fail node "$t"')
        else:
            raise ValueError(f"entry {e['i']}: a {k} isn't planted on a BSD")
        if "uid" in e or "gid" in e:
            lines.append(f'chown {e.get("uid", 0)}:{e.get("gid", 0)} "$t" || fail chown "$t"')
        if "mode" in e:
            lines.append(f'chmod {e["mode"]:o} "$t" || fail chmod "$t"')
        if e.get("xattrs") or e.get("flags"):
            raise ValueError(f"entry {e['i']}: xattrs and flags aren't planted on a BSD (FS_CAN)")
    lines.append("# The times, deepest first.")
    for e in sorted(entries, key=lambda e: -len(e["path"])):
        if e["kind"] in ("hardlink", "symlink"):
            continue
        mt = e.get("mtime_ns", 1_700_000_000 * 10**9 + e["i"])
        lines.append(_path("t", bytes.fromhex(e["path"])))
        lines.append(f'touch -t {_stamp(mt)} "$t" || fail time "$t"')
    lines += ['rm -f "$P"', 'sync',
              f'echo "{len(entries)} entries under $D, $f not made"', '[ "$f" = 0 ]']
    return "\n".join(lines) + "\n", bytes(payload_b.data), len(entries)


def change_script(content, round_no, root, payload, srv_dir=C.DIR):
    """(the sh script, its payload) of ROUND_NO's seeded changes between two snapshots,
    as content.change() makes them: rounds/rROUND written, rounds/changing rewritten,
    rounds/r(ROUND-2) removed.  CONTENT: the case's, or {"seed": its seed}."""
    rng = random.Random(f"bs2-change:{content['seed']}:{round_no}")
    fill = rng.randrange(1 << 30)
    one = C._data(fill, rng.randrange(1, 300000))
    two = C._data(round_no, 1000 + round_no)
    payload_b = _Payload()
    lines = _head(f"bs2-host bsd-scripts: change {round_no}", root, payload, srv_dir)
    lines.append('[ -d "$D/rounds" ] || mkdir "$D/rounds" || fail dir "$D/rounds"')
    for name, b in ((f"r{round_no}", one), ("changing", two)):
        lines.append(f"t=$D/rounds/{name}")
        _write(lines, payload_b, "t", len(b), [(0, b)])
    lines += [f'rm -f "$D/rounds/r{round_no - 2}"', 'rm -f "$P"', 'sync',
              f'echo "change {round_no}: rounds/r{round_no} and rounds/changing written, $f not made"', '[ "$f" = 0 ]']
    return "\n".join(lines) + "\n", bytes(payload_b.data)


def scripts(case, layout, out_dir, root, payload_dir):
    """Writes OUT_DIR/plant.sh and plant.bin (the case has content) and change-N.sh and
    change-N.bin (N = 1.. of a --snapshot case's backups) for the source's /srv/bs2 in
    LAYOUT (the source's dump), when it is on a filesystem they write (writable());
    returns bs2-bsd.sh's settings as shell lines.  The payloads go in the rescuer
    at PAYLOAD_DIR/bs2-plant.bin and bs2-change.bin; ROOT is the source's mount there."""
    import os
    import shlex
    fs, ok = writable(layout)
    snaps = int((case.get("snapshots") or {}).get("count", 1) or 1)
    c = case.get("content")
    out = [f"BS2_BSD_FS={shlex.quote(str(fs))}", f"BS2_BSD_WRITABLE={1 if ok else 0}"]
    if c and not ok:
        raise ValueError(f"the case plants content, and /srv/bs2 is on {fs}, which no BSD recipe plants on")
    if not ok:
        return out
    from . import families as F
    srv = F.hooks(None, layout).srv_dir(layout)
    os.makedirs(out_dir, exist_ok=True)

    def put(name, text, data):
        with open(os.path.join(out_dir, f"{name}.sh"), "w") as f:
            f.write(text)
        with open(os.path.join(out_dir, f"{name}.bin"), "wb") as f:
            f.write(data)

    if c:
        text, data, n = plant_script(c, fs, root, f"{payload_dir}/bs2-plant.bin", srv)
        put("plant", text, data)
        out.append(f"BS2_BSD_PLANTED={n}")
    for r in range(1, snaps):
        text, data = change_script(c or {"seed": case.get("seed", 0)}, r, root, f"{payload_dir}/bs2-change.bin", srv)
        put(f"change-{r}", text, data)
    return out
