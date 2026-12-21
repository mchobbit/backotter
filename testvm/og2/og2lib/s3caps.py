"""S3 `[bb]`'s units, per-OS capability tables and seeded tree generator (ottergrind2.md §4.3).

A unit is one guest and one filesystem: the S3bb catalog's target is bb.tree.UNIT (jobs.S3_GUESTS
holds the unit names).  UNITS[UNIT]:
  vm      the guest (WORK/vms/VM), booted only `--snapshot` (writes thrown away, §2.31)
  os      linux, freebsd, netbsd, openbsd, dragonfly, illumos (og2-plant's GOOS; illumos is Go's)
  fs      the filesystem the tree is planted on
  bin     the round's bin dir for the guest's tools (bin/BIN/restic-bko, bin/BIN/rustic-bko)
  prep    inner.sh's preparation of the plant dir: none, noatime (remount the dir's fs noatime),
          ufs-md (a FreeBSD UFS2 md disk, tunefs -a enable, mounted noatime), netbsd-ea (an
          FFSv2ea vnd image mounted posix1eacls,noatime), zfs (a child dataset, atime=off; Linux: acltype=posixacl,
          xattr=sa), linux-disk (the extra disk og2-guest-rt.sh gives, made on the host by
          HOST_MKFS, mounted noatime)
  dir     where the plant dir lives (src/ and dst/ under it; prep's own mount point for
          ufs-md, netbsd-ea, zfs and linux-disk)
  acl     posix1e (setfacl -m / Linux's system.posix_acl_* xattrs), nfs4 (FreeBSD setfacl -a),
          nfs4-illumos (chmod A+), or None
  xattr   linux (user.*), extattr (BSD user and system namespaces), named (illumos attribute
          files), or None
  flags   linux (chattr letters), bsd (chflags bits), illumos (system attributes), or None
  devices whether mknod is asked for (device nodes on the plant fs)
  rawnames  non-UTF-8 bytes in names (not JFS: it keeps names as UTF-16)
  ids     the highest uid and gid the tree draws (illumos: 2^31-1, above it are ephemeral SIDs)
  fsmeta  fsmeta.py records both trees where the guest has python3 (Linux only: fsmeta.py
          reads Linux's xattr and inode-flag interfaces)

A value an OS or filesystem cannot take is not a finding: og2-plant records it `not-covered` (the
job's summary), and the listing of the planted source is the truth both sides are compared to.

The tree ({"v", "generator", "seed", "unit", "os", "fs", "entries"}) is trees.py's entry shape with
OS-specific metadata: an entry {"i", "kind": dir|file|hardlink|symlink|fifo|chr|blk, "path": hex
under the plant root} and "size", "holes", "fill" (files), "to" (links: hex), "rdev" [major,
minor], "mode", "uid", "gid", "mtime_ns", "atime_ns", "xattrs" {NAME: hex} (NAME "user.x",
"system.x" or illumos' "attr.x"), "acl" [entry text], "dacl" [default entries, posix1e dirs],
"flags" [names] and "flagbits" (bsd: their OR).  og2-plant plants it in a guest.

Stdlib only; imports trees.py's value classes (no og2lib import, so a fork item's files/ can
carry it).
"""

import random

try:
    from . import trees as T
except ImportError:                          # a script, or a fork item's files/
    import trees as T

GENERATOR = "og2-s3-tree-1"
NS = 10 ** 9
KIB, MIB = 1 << 10, 1 << 20
LINUX_VM = "debian13"           # the Linux units' guest (its kernel mounts bcachefs, f2fs, jfs, nilfs2)
LINUX_ZFS_VM = "debian13-zfs"
DISK_BYTES = 600 * MIB          # the Linux units' extra disk: a size inner.sh finds it by

_LINUX = {"os": "linux", "bin": "linux", "acl": "posix1e", "xattr": "linux", "flags": "linux", "devices": True,
          "rawnames": True, "ids": (1 << 32) - 2, "fsmeta": True, "prep": "linux-disk", "dir": "/og2s3"}
_BSD = {"bin": None, "xattr": "extattr", "flags": "bsd", "devices": True, "rawnames": True, "fsmeta": False}

UNITS = {
    "freebsd15": dict(_BSD, vm="freebsd15", os="freebsd", fs="zfs", bin="freebsd", acl="nfs4", prep="zfs",
                      dir="/og2s3", ids=(1 << 32) - 2),
    "freebsd15-ufs": dict(_BSD, vm="freebsd15-ufs", os="freebsd", fs="ufs", bin="freebsd", acl="posix1e",
                          prep="ufs-md", dir="/og2s3", ids=(1 << 32) - 2),
    "netbsd11": dict(_BSD, vm="netbsd11", os="netbsd", fs="ffs2ea", bin="netbsd", acl="posix1e", prep="netbsd-ea",
                     dir="/og2s3", ids=(1 << 31) - 1),
    "openbsd8": dict(_BSD, vm="openbsd8", os="openbsd", fs="ffs", bin="openbsd", acl=None, xattr=None,
                     prep="noatime", dir="/root/og2s3", ids=(1 << 31) - 1),
    "dragonfly6-hammer2": dict(_BSD, vm="dragonfly6", os="dragonfly", fs="hammer2", bin="dragonfly", acl=None,
                               xattr=None, prep="none", dir="/root/og2s3", ids=(1 << 31) - 1),
    "dragonfly6-ufs": dict(_BSD, vm="dragonfly6", os="dragonfly", fs="ufs", bin="dragonfly", acl=None, xattr=None,
                           prep="noatime", dir="/boot/og2s3", ids=(1 << 31) - 1),
    "omnios60": dict(_BSD, vm="omnios60", os="illumos", fs="zfs", bin="illumos", acl="nfs4-illumos", xattr="named",
                     flags="illumos", prep="zfs", dir="/og2s3", ids=(1 << 31) - 1),
    # AlpineBSD: NetBSD's kernel and tools (run-guest-rt.sh's netbsd-tools cache, when there), its
    # root FFS without extended attributes or ACLs: extattrs are asked for and recorded not-covered.
    "alpinebsd": dict(_BSD, vm="alpinebsd", os="netbsd", fs="ffs", bin="netbsd", acl=None, prep="noatime",
                      dir="/root/og2s3", ids=(1 << 31) - 1),
    "linux-bcachefs": dict(_LINUX, vm=LINUX_VM, fs="bcachefs"),
    "linux-f2fs": dict(_LINUX, vm=LINUX_VM, fs="f2fs"),
    "linux-jfs": dict(_LINUX, vm=LINUX_VM, fs="jfs", rawnames=False),
    "linux-nilfs2": dict(_LINUX, vm=LINUX_VM, fs="nilfs2", acl=None, xattr=None),
    "linux-zfs": dict(_LINUX, vm=LINUX_ZFS_VM, fs="zfs", prep="zfs"),
}
NAMES = tuple(UNITS)

# The Linux units' filesystem, made on the host (as m, on a plain file: no root) before the boot.
HOST_MKFS = {"bcachefs": ["mkfs.bcachefs", "-f"], "f2fs": ["mkfs.f2fs", "-q", "-f"], "jfs": ["mkfs.jfs", "-q"],
             "nilfs2": ["mkfs.nilfs2", "-q", "-f"]}

# BSD file flags (sys/stat.h, the same bits on the four BSDs for these): name -> bit.  Which an OS
# and filesystem take is og2-plant's to find out (a refusal is not-covered).
BSD_FLAGS = {"nodump": 0x1, "uchg": 0x2, "uappnd": 0x4, "arch": 0x10000, "schg": 0x20000, "sappnd": 0x40000}
BSD_FLAGS_FREEBSD = dict(BSD_FLAGS, uunlnk=0x10, uhidden=0x8000, sunlnk=0x100000)
BSD_LEAF_ONLY = ("uchg", "uappnd", "schg", "sappnd", "uunlnk", "sunlnk")     # never on a dir: its children
LINUX_FLAGS = ("d", "A", "a", "i")           # chattr letters: nodump, noatime, append, immutable
LINUX_LEAF_ONLY = ("a", "i")
ILLUMOS_ATTRS = ("hidden", "system", "archive", "nodump", "appendonly", "nounlink", "immutable")
ILLUMOS_LEAF_ONLY = ("appendonly", "nounlink", "immutable")

ACL_IDS = (4242, 4343, 0, 65534)
POSIX_PERMS = ("r--", "rw-", "r-x", "rwx", "---", "-w-", "--x")
NFS4_PERMS = ("r-------------", "rw-p--aARWcCos", "r-x---a-R-c--s", "--------------", "-w-p----------")
NFS4_FLAGS = ("-------", "fd-----", "f------", "-d-----")
ILLUMOS_PERMS = ("read_data", "write_data", "read_data/execute", "write_data/append_data", "read_acl/write_acl")


def unit_of(target):
    """UNIT of a target bb.tree.UNIT (or UNIT itself); None when it is none of UNITS."""
    t = str(target or "")
    if t.startswith("bb.tree."):
        t = t[len("bb.tree."):]
    return t if t in UNITS else None


def caps(unit):
    c = dict(UNITS[unit])
    c["unit"] = unit
    return c


def flag_table(c):
    if c["flags"] == "bsd":
        return BSD_FLAGS_FREEBSD if c["os"] == "freebsd" else BSD_FLAGS
    return None


def flag_bits(c, names):
    t = flag_table(c)
    return sum(t[n] for n in names) if t else None


# --- boundaries --------------------------------------------------------------------------------------

def boundary_times():
    """mtime and atime boundaries (ns): 0, -1 s, -1 ns, 2^31-1, 2^31, 2^32, the last nanosecond, plain."""
    return (0, -NS, -1, ((1 << 31) - 1) * NS, (1 << 31) * NS, (1 << 32) * NS, T.PLAIN_MTIME_NS + T.NSEC_MAX,
            T.PLAIN_MTIME_NS + 123456789, -(1 << 31) * NS + 1)


def boundary_ids(c):
    return tuple(v for v in (0, 65534, (1 << 31) - 1, (1 << 32) - 2, T.UNNAMED_ID) if v <= c["ids"])


BOUNDARY_SIZES = (0, 1, 4095, 4096, 4097, 65537)
BOUNDARY_MODES = (0o644, 0o4755, 0o2711, 0o1777, 0o777, 0o600, 0o000, 0o7777)


def xattr_names(c):
    """(namespace prefixes, name max bytes) of C's xattrs."""
    if c["xattr"] == "linux":
        return ("user.",), 255
    if c["xattr"] == "extattr":
        return ("user.", "system."), 255
    if c["xattr"] == "named":
        return ("attr.",), 255
    return (), 0


# --- the generator ------------------------------------------------------------------------------------

BAD_NAME_BYTES = set(b"/\0\n\t \\")


class _Gen:
    def __init__(self, seed, c):
        self.r = random.Random(f"{GENERATOR}:{c['unit']}:{seed}")
        self.c = c
        self.entries = []
        self.dirs = [b""]
        self.files = []
        self.names = set()

    def name(self, long=False):
        r = self.r
        while True:
            n = r.choice((1, 3, 8, 16)) if not long else 255 - r.randrange(3)
            alphabet = b"abcdefghijklmnopqrstuvwxyz0123456789._-+=@~"
            raw = self.c["rawnames"] and r.random() < 0.15
            b = bytes(r.choice(alphabet) if not raw or r.random() < 0.6 else r.randrange(0x80, 0x100)
                      for _ in range(n))
            if b[:1] in (b"-", b".") or any(x in BAD_NAME_BYTES for x in b):
                continue
            if b not in self.names:
                self.names.add(b)
                return b

    def path(self, long=False):
        d = self.r.choice(self.dirs)
        return (d + b"/" if d else b"") + self.name(long)

    def add(self, kind, path, **kw):
        e = {"i": len(self.entries), "kind": kind, "path": path.hex()}
        e.update(kw)
        self.entries.append(e)
        return e


def _posix_acl(r, isdir):
    named = [f"user:{r.choice(ACL_IDS[:2])}:{r.choice(POSIX_PERMS)}"]
    if r.random() < 0.5:
        named.append(f"group:{r.choice(ACL_IDS[1:])}:{r.choice(POSIX_PERMS)}")
    acl = ["user::rw-"] + sorted(set(named)) + ["group::r--", f"mask::{r.choice(POSIX_PERMS[:4])}", "other::r--"]
    dacl = None
    if isdir and r.random() < 0.5:
        dacl = ["user::rwx", f"user:{ACL_IDS[0]}:r-x", "group::r-x", "mask::r-x", "other::---"]
    return acl, dacl


def _nfs4_acl(r):
    out = []
    for _ in range(r.choice((1, 2))):
        who = r.choice((f"user:{ACL_IDS[0]}", f"group:{ACL_IDS[1]}", f"user:{ACL_IDS[3]}"))
        out.append(f"{who}:{r.choice(NFS4_PERMS[:3])}:{r.choice(NFS4_FLAGS[:1])}:{r.choice(('allow', 'deny'))}")
    return out


def _illumos_acl(r, isdir):
    out = []
    for _ in range(r.choice((1, 2))):
        who = r.choice((f"user:{ACL_IDS[0]}", f"group:{ACL_IDS[1]}", "user:nobody"))
        inh = ":file_inherit/dir_inherit" if isdir and r.random() < 0.3 else ""
        out.append(f"{who}:{r.choice(ILLUMOS_PERMS)}{inh}:{r.choice(('allow', 'deny'))}")
    return out


def generate(seed, unit, entries=None):
    """The seeded tree of UNIT: every boundary value C can hold at least once (sizes, modes, ids,
    times, xattr names and values, ACL kinds, flags), the rest drawn at random."""
    c = caps(unit)
    g = _Gen(seed, c)
    r = g.r
    n = entries or r.randrange(24, 40)
    # the skeleton: dirs first (depth <= 3), then the rest under them
    for _ in range(max(3, n // 6)):
        p = g.path()
        g.add("dir", p)
        if p.count(b"/") < 2:
            g.dirs.append(p)
    kinds = ["file"] * 6 + ["symlink"] * 2 + ["fifo"] + (["chr", "blk"] if c["devices"] else []) + ["hardlink"]
    first = True
    while len(g.entries) < n:
        k = "file" if first else r.choice(kinds)
        if k == "hardlink" and not g.files:
            k = "file"
        p = g.path(long=first)                # one name of 253-255 bytes a tree
        first = False
        if k == "file":
            e = g.add("file", p, size=r.choice(BOUNDARY_SIZES), fill=r.randrange(1 << 30))
            g.files.append(e)
        elif k == "hardlink":
            g.add("hardlink", p, to=r.choice(g.files)["path"])
        elif k == "symlink":
            ln = r.choice((1, 12, 200, 1000))
            to = bytes(r.choice(b"abc/.-_") for _ in range(ln))
            if c["rawnames"] and r.random() < 0.3:
                to = to[:-1] + b"\xff"
            g.add("symlink", p, to=to.replace(b"\0", b"x").hex())
        elif k == "fifo":
            g.add("fifo", p)
        else:
            g.add(k, p, rdev=[r.choice((1, 4, 7, 250)), r.choice((0, 3, 65535, 1 << 19))])
    # one sparse file: a hole in the middle, at 4 KiB edges
    g.files.append(g.add("file", g.path(), size=3 * MIB, holes=[[1 * MIB, 1 * MIB]], fill=r.randrange(1 << 30)))
    _draw_meta(g, r, c)
    return {"v": 1, "generator": GENERATOR, "seed": seed, "unit": unit, "os": c["os"], "fs": c["fs"],
            "entries": g.entries}


def _draw_meta(g, r, c):
    es = [e for e in g.entries if e["kind"] != "hardlink"]
    own = [e for e in es]                                 # owners: every kind (lchown)
    perm = [e for e in es if e["kind"] != "symlink"]
    times = boundary_times()
    ids = boundary_ids(c)

    def spread(values, pool, set_one):
        """Each of VALUES on one entry of POOL at least (where there are enough), the rest at random."""
        order = list(pool)
        r.shuffle(order)
        for i, e in enumerate(order):
            set_one(e, values[i] if i < len(values) else r.choice(values))

    spread(list(BOUNDARY_MODES), [e for e in perm if e["kind"] in ("file", "dir")],
           lambda e, v: e.__setitem__("mode", v if e["kind"] == "file" else (v | 0o700)))
    for e in perm:
        e.setdefault("mode", r.choice((0o644, 0o600, 0o755)) if e["kind"] != "dir" else 0o755)
    spread(list(ids), own, lambda e, v: e.__setitem__("uid", v))
    spread(list(ids), own, lambda e, v: e.__setitem__("gid", v))
    spread(list(times), es, lambda e, v: e.__setitem__("mtime_ns", v))
    spread(list(times), es, lambda e, v: e.__setitem__("atime_ns", v))
    # xattrs: names of 1 and 255 bytes, values of 0, 1 and 1024 bytes and binary, per namespace
    nss, nmax = xattr_names(c)
    holders = [e for e in es if e["kind"] in ("file", "dir")]     # (Linux takes no user.* on a symlink)
    r.shuffle(holders)
    hf, hd = [e for e in holders if e["kind"] == "file"], [e for e in holders if e["kind"] == "dir"]
    holders = [e for pair in zip(hf, hd) for e in pair] + hf[len(hd):] + hd[len(hf):]   # a file, a dir, ...
    if nss and holders:
        cases = []
        for ns in nss:
            # the longest name: Linux counts its namespace in XATTR_NAME_MAX, BSD and illumos do not
            longest = nmax - len(ns) if c["xattr"] == "linux" else nmax
            cases += [(ns, b"x", b""), (ns, b"y" * longest, b"v"),
                      (ns, b"og2", bytes(range(256)) * 4), (ns, b"bin", b"\0\xff\x10")]
        for i, (ns, nm, val) in enumerate(cases):
            e = holders[i % len(holders)] if i < len(holders) else r.choice(holders)
            if ns == "system." and e["kind"] != "file":
                e = r.choice([h for h in holders if h["kind"] == "file"] or holders)
            e.setdefault("xattrs", {})[ns + nm.decode("latin-1")] = val.hex()
    # ACLs
    acl_holders = [e for e in es if e["kind"] in ("file", "dir")]
    if c["acl"] and acl_holders:
        for e in r.sample(acl_holders, min(len(acl_holders), max(3, len(acl_holders) // 3))):
            d = e["kind"] == "dir"
            if c["acl"] == "posix1e":
                e["acl"], dacl = _posix_acl(r, d)
                if dacl:
                    e["dacl"] = dacl
            elif c["acl"] == "nfs4":
                e["acl"] = _nfs4_acl(r)
            else:
                e["acl"] = _illumos_acl(r, d)
    # flags: each flag once at least, leaf-only ones on files
    names = {"bsd": tuple(flag_table(c) or ()), "linux": LINUX_FLAGS, "illumos": ILLUMOS_ATTRS}.get(c["flags"], ())
    leaf = {"bsd": BSD_LEAF_ONLY, "linux": LINUX_LEAF_ONLY, "illumos": ILLUMOS_LEAF_ONLY}.get(c["flags"], ())
    files = [e for e in es if e["kind"] == "file"]
    dirs = [e for e in es if e["kind"] == "dir"]
    for f in names:
        pool = files if f in leaf else (files + dirs)
        if pool:
            e = r.choice(pool)
            e.setdefault("flags", [])
            if f not in e["flags"]:
                e["flags"].append(f)
    for e in es:
        if e.get("flags"):
            e["flags"] = sorted(e["flags"])
            if c["flags"] == "bsd":
                e["flagbits"] = flag_bits(c, e["flags"])


# --- value classes (the SIG's, from the planned value) -------------------------------------------------

def entry_kind(kind):
    return {"symlink": "link", "chr": "dev", "blk": "dev", "hardlink": "file"}.get(kind, kind or "")


def by_path(tree):
    """{relative path (str, surrogateescape): entry} of TREE (a hardlink: its own entry)."""
    out = {}
    for e in tree.get("entries") or ():
        p = bytes.fromhex(e["path"]).decode("utf-8", "surrogateescape")
        out[p] = e
    return out


def value_class(kind, attr, e, fs=None):
    """The SIG's value class of a difference KIND (attr ATTR) on planted entry E (None: not planted)."""
    if e is None:
        return "plain"
    if kind.startswith("mtime"):
        return T.mtime_class(e.get("mtime_ns"))
    if kind.startswith("atime"):
        return T.mtime_class(e.get("atime_ns"))
    if kind == "owner":
        return T.id_class(e.get("gid" if attr == "gid" else "uid"))
    if kind == "mode":
        return T.mode_class(e.get("mode"))
    if kind in ("content", "holes lost", "holes gained", "size"):
        return T.size_class(e.get("size"), bool(e.get("holes")))
    if kind == "symlink target":
        to = bytes.fromhex(e.get("to") or "")
        return T.target_class(to)
    if kind in ("user-xattr", "other-xattr"):
        xs = e.get("xattrs") or {}
        for n, v in sorted(xs.items()):
            if attr in (n, n.split(".", 1)[0] + ".*"):
                return T.xattr_class(n, len(v) // 2)
        return "extra"
    if kind == "acl":
        return "default" if attr.startswith("default:") else ("acl" if e.get("acl") else "trivial")
    if kind == "inode flags":
        return ",".join(e.get("flags") or ()) or "none"
    if kind in ("missing", "extra", "type"):
        return entry_kind(e.get("kind"))
    if kind == "device number":
        return "dev"
    if kind == "hard links":
        return "hardlink"
    return "plain"


def with_entries(tree, entries):
    """TREE with only ENTRIES (renumbered), and the hardlinks whose target went dropped as files."""
    keep = {e["path"] for e in entries}
    out = []
    for e in entries:
        e = dict(e)
        if e["kind"] == "hardlink" and e["to"] not in keep:
            continue
        out.append(e)
    for i, e in enumerate(out):
        e["i"] = i
    return dict(tree, entries=out)


def implicated(tree, paths):
    """TREE cut to the entries at PATHS, their parent dirs and hardlink targets (a smaller case a
    fork item can start from; og2 replay checks it still fails)."""
    want = set()
    bp = by_path(tree)
    for p in paths:
        p = p[2:] if p.startswith("./") else p
        parts = p.split("/")
        for k in range(1, len(parts) + 1):
            want.add("/".join(parts[:k]))
        e = bp.get(p)
        if e and e["kind"] == "hardlink":
            want.add(bytes.fromhex(e["to"]).decode("utf-8", "surrogateescape"))
    es = [e for e in tree.get("entries") or () if bytes.fromhex(e["path"]).decode("utf-8", "surrogateescape") in want]
    return with_entries(tree, es)
