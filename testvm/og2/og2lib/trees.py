#!/usr/bin/env python3
"""The seeded tree generator of S2's `[bb]` P8 and P9 (ottergrind2.md §4.2), its planter and shrinker.

It generalizes BackShot2's content drift (testvm/backshot2/bs2lib/content.py: plan() and plant(),
re-implemented here so og2 does not lean on bs2lib's recipes or its /srv/bs2 root): the same entry
shape, the same planting order, and a per-entry draw of every P9 value the filesystem can hold
(FS_CAN).  A tree is

  {"v": 1, "generator": GENERATOR, "seed": N, "fs": FS, "boundary": bool, "entries": [ENTRY, ...]}

and is replayed from its entries alone (the seed only says where they came from).  An entry, as
content.plan()'s: {"i": INDEX, "kind": dir|file|hardlink|symlink|fifo|chr|blk, "path": hex of the
bytes under the tree's root}; files "size", "holes" ([[offset, length]]) and "fill" (the seed of
their bytes); links "to" (hex); devices "rdev" [major, minor]; any may have "mode", "uid", "gid",
"mtime_ns" (atime the same), "xattrs" ({name: VALUE}) and "flags" ("i" or "a").  VALUE is the
value's hex, or {"len": N, "fill": F} for a long one (xval()).

generate(seed, fs, boundary=False): P8 draws each entry's values at random from what FS holds,
boundaries among them; boundary=True is P9: every value drawn from the boundary sets (sizes 0, 1,
the chunker's and pack edges +-1; holes at 4 KiB and 1 MiB edges; mtimes 0, -1 s, -1 ns, 2^31-1,
2^31, 2^32, FS's max, nsec 999999999; uids and gids 0, 65534, 2^31-1, 2^32-2 and an unnamed one;
xattr names of 1 and 255 bytes, values of 0 bytes and FS's max (64 KiB where it holds it)), each
boundary value at least once a tree; the seed says which entries carry which.  Every P8 tree has an
empty-valued user.* xattr.  Nothing drawn is past what FS holds (FS_CAN, xattr_room()); an xattr
value cut shorter than its draw, because the inode's other xattrs share ext4's one block, is
counted in the tree's "cut" ({"xattr-value": N}), never dropped unsaid.

plant(root, tree): makes the entries under ROOT (as root on a grind host: `sudo -n python3
trees.py plant TREE.json ROOT`, which prints {"fails": [...], "refused": [...]} and exits 1 when
anything failed: the harness's own problem, HARNESS).  "refused" (not a failure, but counted by the
runner): an entry past FS's documented limit (a case written by hand or by an older generator) that
the filesystem refused with that limit's errno; the same errno for an entry within it is a
failure.  restrict() cuts a tree down to what an unprivileged planter and the tests' stand-in
filesystem hold (no owners, devices or flags; the Mac's limits).

Shrinker(still_fails).shrink(tree): bs2lib/shrink.py's shape for a minimize job: delta-debug the
entries (halves, then singles) while STILL_FAILS(tree) (the same SIG fails), then each number
halfway towards a plain default while it still fails.

Stdlib only, no og2lib import: it runs by itself under sudo and from a fork item's files/.
"""

import errno
import hashlib
import json
import os
import random
import stat
import struct
import sys

GENERATOR = "og2-trees-2"

KIB, MIB = 1 << 10, 1 << 20
CHUNK_MIN, CHUNK, CHUNK_MAX = 512 * KIB, 1 * MIB, 8 * MIB      # restic's and rustic's chunker
PACK = 16 * MIB                                                 # restic's default pack size
NS = 10 ** 9
NSEC_MAX = NS - 1
PLAIN_MTIME_NS = 1_700_000_000 * NS
UNNAMED_ID = 54321                                              # no farm host names it

# What each filesystem holds, as parity.MKFS makes them (fs_roundtrip.py's table: ext4 with 256-byte
# inodes, xfs with bigtime, btrfs with 16 KiB nodes; and ext4's block size said, EXT4_BLOCK:
# mke2fs.conf's "small" type gives an image under 512 MiB, as image_bytes()'s are, 1 KiB blocks, and
# so symlinks of at most 1,023 bytes and 988 bytes of xattrs).  Probed on clementi (Linux 7.2.12,
# 2026-12-22): each limit below is the longest taken, one byte more is refused (REFUSALS' errno).
#   mtime_min_s/max_s  ext4's 34-bit seconds (-2^31 .. 2446-05-10); XFS bigtime (-2^31 ..
#                      2486-07-02T20:20:24Z; a later one is set to it, unsaid); btrfs's are signed 64-bit, past what a snapshot's RFC 3339 time
#                      says, so its max here is 9999-12-31T23:59:59Z (both tools' JSON limit).
#   xattr_value_max    the longest value under a name of 1 to 4 bytes after "user." (btrfs: 1);
#                      xattr_room() says it for any name.  ext4 keeps an inode's xattrs in the
#                      inode and one block (no ea_inode in the mkfs table; EXT4_XATTRS, below); btrfs
#                      in one leaf item (BTRFS_XATTR); xfs 64 KiB (the VFS's XATTR_SIZE_MAX).
#   xattr_total_max    what all of an inode's xattrs may take together, by xattr_cost(): ext4's one
#                      block; the others none.
#   symlink_max        the longest target: ext4 a block less the NUL (ext4_symlink(); PATH_MAX less
#                      its NUL is the same 4,095); xfs XFS_SYMLINK_MAXLEN less one (it refuses
#                      pathlen >= 1024); btrfs at a 16 KiB node PATH_MAX less the NUL (its inline
#                      item holds more).
EXT4_BLOCK = 4096
EXT4_XATTRS = EXT4_BLOCK - 32 - 4       # the block less ext4_xattr_header and the end mark (fs/ext4/xattr.c)
# BTRFS_MAX_XATTR_SIZE, name and value: a 16 KiB node less btrfs_header, btrfs_item and btrfs_dir_item.
BTRFS_XATTR = 16384 - 101 - 25 - 30
FEATURES = frozenset(("xattr", "acl", "caps", "chattr", "pre1970", "post2038", "nodes", "rawnames"))
FS_CAN = {
    "ext4": {"features": FEATURES, "mtime_min_s": -(1 << 31), "mtime_max_s": 15032385535, "nsec": True,
             "uid_max": (1 << 32) - 2, "name_max": 255, "xattr_name_max": 255, "xattr_value_max": EXT4_XATTRS - 20,
             "xattr_total_max": EXT4_XATTRS, "symlink_max": EXT4_BLOCK - 1},
    "xfs": {"features": FEATURES, "mtime_min_s": -(1 << 31), "mtime_max_s": 16299260424, "nsec": True,
            "uid_max": (1 << 32) - 2, "name_max": 255, "xattr_name_max": 255, "xattr_value_max": 65536,
            "xattr_total_max": None, "symlink_max": 1023},
    "btrfs": {"features": FEATURES, "mtime_min_s": -(1 << 31), "mtime_max_s": 253402300799, "nsec": True,
              "uid_max": (1 << 32) - 2, "name_max": 255, "xattr_name_max": 255, "xattr_value_max": BTRFS_XATTR - 6,
              "xattr_total_max": None, "symlink_max": 4095},
}
FSES = tuple(FS_CAN)
# The errnos a filesystem refuses an entry past those limits with.
REFUSALS = {"symlink": (errno.ENAMETOOLONG,), "xattr": (errno.ENOSPC, errno.E2BIG, errno.ERANGE)}


def _up4(n):
    return (n + 3) // 4 * 4


def xattr_cost(fs, name, n):
    """What an xattr NAME of N bytes takes of FS's xattr_total_max (ext4: a 16-byte entry, the name
    less its namespace, and the value, each padded to 4 bytes); 0 where there is none."""
    if not FS_CAN[fs]["xattr_total_max"]:
        return 0
    ns, _, rest = name.partition(".")
    b = rest if ns in ("user", "trusted", "security") else name
    return 16 + _up4(len(b.encode("utf-8", "surrogateescape"))) + _up4(n)


def xattr_room(fs, name):
    """The longest value FS holds under NAME on an inode with no other xattrs."""
    if fs == "ext4":
        return EXT4_XATTRS - xattr_cost(fs, name, 0)
    if fs == "btrfs":
        return BTRFS_XATTR - len(name.encode("utf-8", "surrogateescape"))
    return FS_CAN[fs]["xattr_value_max"]


def fit_xattrs(fs, want):
    """WANT ({name: value length}) cut to what one FS inode holds together, the longest cut first and no
    name dropped.  All are counted against ext4's block, though it puts what fits into the inode:
    which ones those are depends on the order they are set in, and a restore's order is its own."""
    out = {n: min(ln, xattr_room(fs, n)) for n, ln in want.items()}
    total = FS_CAN[fs]["xattr_total_max"]
    if total:
        free = total - sum(xattr_cost(fs, n, 0) for n in out)
        for n in sorted(out, key=lambda n: (out[n], n)):
            out[n] = max(0, min(out[n], free))
            free -= _up4(out[n])
    return out


def xattrs_fit(fs, xattrs):
    """Whether FS holds an entry's XATTRS ({name: VALUE}), in whichever order they are set."""
    can = FS_CAN[fs]
    lens = {n: xlen(v) for n, v in xattrs.items()}
    return (all(len(n.encode("utf-8", "surrogateescape")) <= can["xattr_name_max"] and ln <= xattr_room(fs, n)
                for n, ln in lens.items())
            and (not can["xattr_total_max"]
                 or sum(xattr_cost(fs, n, ln) for n, ln in lens.items()) <= can["xattr_total_max"]))


BOUNDARY_SIZES = (0, 1, CHUNK_MIN - 1, CHUNK_MIN, CHUNK_MIN + 1, CHUNK - 1, CHUNK, CHUNK + 1,
                  CHUNK_MAX - 1, CHUNK_MAX + 1, PACK - 1, PACK + 1)
# (size, holes): holes at 4 KiB and 1 MiB edges, leading, trailing, straddling, whole.
BOUNDARY_HOLES = ((3 * 4 * KIB, [[4 * KIB, 4 * KIB]]), (2 * 4 * KIB, [[0, 4 * KIB]]),
                  (2 * 4 * KIB, [[4 * KIB, 4 * KIB]]), (3 * CHUNK, [[CHUNK, CHUNK]]),
                  (2 * CHUNK + 4 * KIB, [[CHUNK - 4 * KIB, 8 * KIB]]), (CHUNK, [[0, CHUNK]]),
                  (CHUNK + 4 * KIB, [[0, CHUNK]]))
BOUNDARY_IDS = (0, 65534, (1 << 31) - 1, (1 << 32) - 2, UNNAMED_ID)
BOUNDARY_MODES = (0o644, 0o4755, 0o2711, 0o1777, 0o777, 0o600, 0o000, 0o7777)


def boundary_mtimes(fs):
    """FS's boundary mtimes, in ns: 0, -1 s, -1 ns, 2^31-1, 2^31, 2^32, its max, nsec 999999999."""
    can = FS_CAN[fs]
    out = [0, -NS, -1, ((1 << 31) - 1) * NS, (1 << 31) * NS, (1 << 32) * NS, can["mtime_max_s"] * NS,
           PLAIN_MTIME_NS + NSEC_MAX, -NS - NSEC_MAX]
    return [m for m in out if can["mtime_min_s"] * NS <= m <= can["mtime_max_s"] * NS + NSEC_MAX]


def boundary_xattrs(fs):
    """[(name, VALUE)]: names of 1 and 255 bytes, values of 0 bytes and FS's max."""
    can = FS_CAN[fs]
    long_name = "user." + "n" * (can["xattr_name_max"] - 5)
    return [("user.x", ""), ("user.y", "a5"), (long_name, ""), (long_name, "5a" * 3),
            ("user.m", {"len": xattr_room(fs, "user.m"), "fill": 7})]


# --- values ---------------------------------------------------------------------------------------

def xval(v):
    """The bytes of an xattr VALUE: hex, or {"len": N, "fill": F}."""
    if isinstance(v, dict):
        return data(int(v.get("fill", 0)), int(v["len"]))
    return bytes.fromhex(v)


def xlen(v):
    return int(v["len"]) if isinstance(v, dict) else len(v) // 2


def data(fill, n):
    """N pseudo-random bytes from FILL: the same on every replay, incompressible (content.py's)."""
    out = bytearray()
    ctr = 0
    while len(out) < n:
        out += hashlib.sha256(f"{fill}:{ctr}".encode()).digest() * 64
        ctr += 1
    return bytes(out[:n])


def _acl(entries):
    """A POSIX ACL xattr value (hex): version 2, then (tag, perm, id) records."""
    out = struct.pack("<I", 2)
    for tag, perm, uid in entries:
        out += struct.pack("<HHI", tag, perm, uid)
    return out.hex()


ACL_USER_OBJ, ACL_USER, ACL_GROUP_OBJ, ACL_GROUP, ACL_MASK, ACL_OTHER = 1, 2, 4, 8, 0x10, 0x20
UNDEF = 0xFFFFFFFF
ACL_ACCESS = _acl([(ACL_USER_OBJ, 6, UNDEF), (ACL_USER, 4, 4242), (ACL_GROUP_OBJ, 4, UNDEF),
                   (ACL_MASK, 4, UNDEF), (ACL_OTHER, 0, UNDEF)])
ACL_DEFAULT = _acl([(ACL_USER_OBJ, 7, UNDEF), (ACL_GROUP_OBJ, 5, UNDEF), (ACL_OTHER, 5, UNDEF)])
CAPS = struct.pack("<IIIII", 0x02000001, 1 << 10, 0, 0, 0).hex()    # cap_net_bind_service


# --- value classes (the SIG's value_class, §5.2) ------------------------------------------------------

def mtime_class(ns, fs=None):
    if ns is None:
        return "none"
    s, frac = divmod(int(ns), NS)
    if ns == 0:
        return "zero"
    if ns < 0:
        return "negative-nsec" if frac else "negative"
    mx = FS_CAN.get(fs, {}).get("mtime_max_s")
    if mx is not None and s >= mx:
        return "fs-max"
    if s == (1 << 31) - 1:
        return "2^31-1"
    if s == 1 << 31:
        return "2^31"
    if s == 1 << 32:
        return "2^32"
    if frac == NSEC_MAX:
        return "nsec-max"
    return "post-2038" if s > 1 << 31 else "plain"


def id_class(v):
    return {None: "none", 0: "root", 65534: "nobody", 1000: "user", (1 << 31) - 1: "2^31-1",
            (1 << 32) - 2: "2^32-2"}.get(v, "unnamed")


def size_class(size, holes=False):
    if size is None:
        return "none"
    if holes:
        return "sparse"
    if size in (0, 1):
        return ("zero", "one")[size]
    for name, edge in (("chunk-min", CHUNK_MIN), ("chunk", CHUNK), ("chunk-max", CHUNK_MAX), ("pack", PACK)):
        if abs(size - edge) <= 1:
            return f"{name}-edge"
    return "plain"


def xattr_class(name, value_len):
    """An xattr's value class: empty, one byte, its fs's max (>= 3 KiB), a 255-byte or 1-byte name."""
    if value_len == 0:
        return "empty"
    if value_len is not None and value_len >= 3 * KIB:
        return "max"
    suffix = name.split(".", 1)[1] if "." in name else name
    if len(name.encode("utf-8", "surrogateescape")) >= 255:
        return "name-255"
    if value_len == 1:
        return "one"
    return "name-1" if len(suffix) == 1 else "plain"


def xattr_attr(name):
    """The SIG's attribute: a namespace for user.* and trusted.* (their names are random), the
    whole name for system.posix_acl_* and security.*."""
    for ns in ("user.", "trusted."):
        if name.startswith(ns):
            return ns + "*"
    return name


def mode_class(mode):
    if mode is None:
        return "none"
    m = mode & 0o7777
    if m & 0o4000:
        return "suid"
    if m & 0o2000:
        return "sgid"
    if m & 0o1000:
        return "sticky"
    return {0: "zero", 0o777: "all"}.get(m, "plain")


def target_class(target, fs=None):
    if target is None:
        return "none"
    b = target.encode("utf-8", "surrogateescape") if isinstance(target, str) else target
    if len(b) <= 1:
        return "one"
    mx = FS_CAN.get(fs, {}).get("symlink_max")
    if mx and len(b) >= mx - 3:
        return "max"
    try:
        b.decode("utf-8")
    except UnicodeDecodeError:
        return "raw"
    return "plain"


# --- the generator ---------------------------------------------------------------------------------

class _Gen:
    def __init__(self, seed, fs, boundary):
        if fs not in FS_CAN:
            raise ValueError(f"fs {fs!r}: one of {', '.join(FSES)}")
        self.fs, self.can = fs, FS_CAN[fs]
        self.boundary = bool(boundary)
        self.rng = random.Random(f"og2-trees:{GENERATOR}:{fs}:{int(self.boundary)}:{seed}")
        self.out = []
        self.paths = set()
        self.cut = {}

    def add(self, kind, path, **kw):
        if path in self.paths:
            path += b"." + str(len(self.out)).encode()
        self.paths.add(path)
        e = {"i": len(self.out), "kind": kind, "path": path.hex()}
        e.update(kw)
        self.out.append(e)
        return e

    def name(self, n=8):
        return "".join(self.rng.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(n)).encode()

    def mtime(self):
        r, can = self.rng, self.can
        if self.boundary or r.random() < 0.15:
            return r.choice(boundary_mtimes(self.fs))
        frac = r.choice([0, NSEC_MAX] + [r.randrange(NS)] * 8)
        x = r.random()
        if x < 0.55:
            s = r.randrange(1_000_000_000, 1_800_000_000)
        elif x < 0.8:
            s = r.randrange(can["mtime_min_s"], 0)
        else:
            s = r.randrange(1 << 31, can["mtime_max_s"])
        return s * NS + frac

    def ident(self):
        r = self.rng
        if self.boundary:
            return r.choice(BOUNDARY_IDS)
        return r.choice([0, 0, 0, 1000, 65534, 4242, UNNAMED_ID, (1 << 31) - 1, (1 << 32) - 2,
                         r.randrange(1, self.can["uid_max"])])

    def mode(self, kind):
        r = self.rng
        if kind == "dir":
            return r.choice([0o755, 0o700, 0o1777, 0o2775, 0o555, 0o711] if not self.boundary else
                            [0o755, 0o1777, 0o2775, 0o000, 0o7777])
        return r.choice(BOUNDARY_MODES if self.boundary else
                        [0o644, 0o600, 0o755, 0o4755, 0o2711, 0o777, 0o640, 0o444])

    def xattrs(self):
        """1-3 user.* xattrs: names of 1..250 bytes after the namespace, values 0..FS's max."""
        r, can = self.rng, self.can
        want = {}
        for _ in range(r.randrange(1, 4)):
            n = "user." + self.name(r.choice([1, 1, r.randrange(2, 30), r.randrange(30, can["xattr_name_max"] - 4)])).decode()
            n = n[:can["xattr_name_max"]]
            x = r.random()
            want[n] = 0 if x < 0.3 else 1 if x < 0.4 else r.randrange(2, 200) if x < 0.9 else xattr_room(self.fs, n)
        got = fit_xattrs(self.fs, want)
        cut = sum(1 for n in want if got[n] < want[n])
        if cut:
            self.cut["xattr-value"] = self.cut.get("xattr-value", 0) + cut
        return {n: {"len": ln, "fill": r.randrange(1 << 30)} if ln > 256 else data(r.randrange(1 << 30), ln).hex()
                for n, ln in got.items()}


def generate(seed, fs, boundary=False):
    """A tree: P8's (random draws of every value FS holds) or, BOUNDARY, P9's."""
    g = _Gen(seed, fs, boundary)
    r, can, feats = g.rng, g.can, g.can["features"]
    dirs = [b"a", b"b", b"c/d", b"e"]
    for d in (b"a", b"b", b"c", b"c/d", b"e"):
        g.add("dir", d)
    files = []

    def f(path, size, holes=()):
        e = g.add("file", path, size=size, holes=[list(h) for h in holes], fill=r.randrange(1 << 30))
        files.append(e)
        return e

    if boundary:
        for k, size in enumerate(BOUNDARY_SIZES):
            f(r.choice(dirs) + b"/s" + str(k).encode(), size)
        for k, (size, holes) in enumerate(BOUNDARY_HOLES):
            f(r.choice(dirs) + b"/h" + str(k).encode(), size, holes)
    else:
        for k, size in enumerate((0, 1, CHUNK_MIN - 1, CHUNK + 1)):
            f(r.choice(dirs) + b"/f" + str(k).encode(), size)
        for k in range(4, 4 + r.randrange(14, 26)):
            f(r.choice(dirs) + b"/f" + str(k).encode(),
              r.choice([r.randrange(0, 70000)] * 4 + [r.randrange(0, 3 * CHUNK)]))
        for k, (size, holes) in enumerate(r.sample(BOUNDARY_HOLES, 2)):
            f(r.choice(dirs) + b"/sparse" + str(k).encode(), size, holes)
    small = [e for e in files if e["size"] < 2 * CHUNK]
    # Hard links across directories.
    for k in range(2 if boundary else r.randrange(1, 4)):
        g.add("hardlink", r.choice(dirs) + b"/hl" + str(k).encode(), to=r.choice(small)["path"])
    # Symlinks: 1-byte, longest, dangling, absolute, not UTF-8.
    smax = can["symlink_max"]
    g.add("symlink", b"a/one", to=b"x".hex())
    g.add("symlink", b"a/long", to=((b"x/" * smax)[:smax - 3] + b"end").hex())
    g.add("symlink", b"a/dangling", to=b"nowhere/at/all".hex())
    g.add("symlink", b"b/abs", to=b"/etc/os-release".hex())
    if "rawnames" in feats:
        g.add("symlink", b"b/raw", to=b"\xff\xfe".hex())
    # Names: the fs's longest, not UTF-8, a newline.
    f(b"c/" + b"n" * can["name_max"], 3)
    if "rawnames" in feats:
        f(b"c/\xff\xfe\xfdnot-utf8", 5)
    f(b"c/new\nline", 7)
    if not boundary:
        for k in range(r.randrange(0, 4)):
            f(b"c/" + bytes(r.choice([0x20, 0x2a, 0x3f, 0x5c, 0xe2, 0x80, 0x99, 0x41]) for _ in range(r.randrange(1, 40)))
              + str(k).encode(), r.randrange(0, 100))
        if r.random() < 0.25:                       # past PATH_MAX
            p = b"deep"
            g.add("dir", p)
            while len(p) < 4300 - 61:
                p += b"/" + g.name(60)
                g.add("dir", p)
            f(p + b"/leaf", 11)
    # FIFOs and device nodes.
    g.add("fifo", b"b/fifo")
    if "nodes" in feats:
        g.add("chr", b"b/null-like", rdev=[1, 3])
        g.add("blk", b"b/loop-like", rdev=[7, 200])
    # Every entry's modes, owners and times (hard links are their files').
    timed = [e for e in g.out if e["kind"] != "hardlink"]
    for e in timed:
        if e["kind"] != "symlink":
            e["mode"] = g.mode(e["kind"])
        e["uid"], e["gid"] = g.ident(), g.ident()
        e["mtime_ns"] = g.mtime()
    if boundary:                                   # each boundary value at least once a tree
        order = r.sample(timed, len(timed))
        for k, m in enumerate(boundary_mtimes(fs)):
            order[k % len(order)]["mtime_ns"] = m
        order = r.sample(timed, len(timed))
        for k, v in enumerate(BOUNDARY_IDS):
            order[k % len(order)]["uid"] = v
            order[-1 - k % len(order)]["gid"] = v
        modes = [e for e in timed if e["kind"] == "file"]
        for k, m in enumerate(r.sample(BOUNDARY_MODES, len(BOUNDARY_MODES))):
            modes[k % len(modes)]["mode"] = m
    # Attributes (on files and dirs: Linux takes no user.* on a link, FIFO or device).
    xs = [e for e in g.out if e["kind"] == "dir" or (e["kind"] == "file" and e["size"] < 2 * CHUNK)]
    if "xattr" in feats:
        if boundary:
            for (n, v), e in zip(boundary_xattrs(fs), r.sample(xs, len(boundary_xattrs(fs)))):
                e["xattrs"] = {n: v}
        else:
            for e in r.sample(xs, min(len(xs), r.randrange(4, 9))):
                e["xattrs"] = g.xattrs()
            named = [e for e in xs if e.get("xattrs")]
            if not any(xlen(v) == 0 for e in named for v in e["xattrs"].values()):
                e = r.choice(named)
                e["xattrs"][r.choice(sorted(e["xattrs"]))] = ""
    plain = [e for e in xs if e["kind"] == "file" and not e.get("xattrs")]
    if "acl" in feats and plain:
        for e in r.sample(plain, min(2, len(plain))):
            e.setdefault("xattrs", {})["system.posix_acl_access"] = ACL_ACCESS
        d = r.choice([e for e in g.out if e["kind"] == "dir" and not e.get("xattrs")] or [g.out[1]])
        d.setdefault("xattrs", {})["system.posix_acl_default"] = ACL_DEFAULT
    plain = [e for e in plain if not e.get("xattrs")]
    if "caps" in feats and plain:
        e = r.choice(plain)
        e.setdefault("xattrs", {})["security.capability"] = CAPS
        e["mode"] = 0o755
    if "chattr" in feats:
        cand = [e for e in files if e["size"] < CHUNK and not e.get("xattrs")]
        for e, fl in zip(r.sample(cand, min(2, len(cand))), ("i", "a")):
            e["flags"] = fl
    return {"v": 1, "generator": GENERATOR, "seed": seed, "fs": fs, "boundary": bool(boundary),
            "prop": "P9" if boundary else "P8", "cut": g.cut, "entries": g.out}


def sizes(tree):
    """(bytes the entries take on a disk, roughly; inodes)."""
    n = 0
    for e in tree["entries"]:
        if e["kind"] == "file":
            n += max(0, e["size"] - sum(h[1] for h in e.get("holes") or [])) + 4096
        elif e["kind"] in ("dir", "symlink"):
            n += 4096
        n += sum(xlen(v) for v in (e.get("xattrs") or {}).values())
    return n, sum(1 for e in tree["entries"] if e["kind"] != "hardlink")


def image_bytes(tree):
    """A loop image's size for TREE: its data twice over and 128 MiB, at least 320 MiB (mkfs.xfs
    takes no less than 300 MiB)."""
    return max(320 * MIB, (2 * sizes(tree)[0] + 128 * MIB + MIB - 1) // MIB * MIB)


def valid(tree):
    """[problems] of a tree's shape (og2's own: a bad tree is HARNESS)."""
    probs = []
    if not isinstance(tree, dict) or not isinstance(tree.get("entries"), list):
        return ["not a tree (no entries)"]
    seen = set()
    for e in tree["entries"]:
        if e.get("kind") not in ("dir", "file", "hardlink", "symlink", "fifo", "chr", "blk"):
            probs.append(f"entry {e.get('i')}: kind {e.get('kind')!r}")
            continue
        try:
            p = bytes.fromhex(e["path"])
        except (KeyError, ValueError, TypeError):
            probs.append(f"entry {e.get('i')}: path")
            continue
        if not p or p.startswith(b"/") or b"\0" in p or any(c in (b"", b".", b"..") for c in p.split(b"/")):
            probs.append(f"entry {e.get('i')}: path {p[:60]!r} leaves the tree")
        if p in seen:
            probs.append(f"entry {e.get('i')}: path {p[:60]!r} twice")
        seen.add(p)
        if e["kind"] == "hardlink" and e.get("to") not in {x["path"] for x in tree["entries"]}:
            probs.append(f"entry {e.get('i')}: a hard link to nothing in the tree")
    return probs


# --- restrict: what an unprivileged planter and the tests' stand-in filesystem hold ----------------

def restrict(tree, root=False, mtime_max_ns=None, path_max=None, utf8_names=False, casefold=False, symlink_max=None):
    """TREE without what a planter that is not root can't make (owners, devices, inode flags,
    capabilities; modes keep the owner's rwx on dirs and r on files) and past the given limits
    (the Mac's: mtimes in a signed 64-bit ns, paths and symlinks under 1,024 bytes, UTF-8,
    case-folded names).  The entries keep their indexes."""
    out, seen, gone = [], set(), set()
    for e in tree["entries"]:
        e = json.loads(json.dumps(e))
        p = bytes.fromhex(e["path"])
        parent = p.rpartition(b"/")[0]
        if parent in gone:
            gone.add(p)
            continue
        if path_max and len(p) + 64 > path_max:
            gone.add(p)
            continue
        if utf8_names:
            try:
                p.decode("utf-8")
            except UnicodeDecodeError:
                gone.add(p)
                continue
        key = p.decode("utf-8", "surrogateescape").casefold() if casefold else p
        if key in seen:
            gone.add(p)
            continue
        seen.add(key)
        if e["kind"] == "hardlink" and bytes.fromhex(e["to"]) in gone:
            continue
        if not root:
            if e["kind"] in ("chr", "blk"):
                gone.add(p)
                continue
            e.pop("uid", None)
            e.pop("gid", None)
            e.pop("flags", None)
            xs = {n: v for n, v in (e.get("xattrs") or {}).items() if n.startswith("user.")}
            if "xattrs" in e:
                e["xattrs"] = xs
            if "mode" in e:
                e["mode"] = (e["mode"] & 0o777) | (0o700 if e["kind"] == "dir" else 0o600)
        if mtime_max_ns is not None and abs(e.get("mtime_ns") or 0) > mtime_max_ns:
            e["mtime_ns"] = PLAIN_MTIME_NS
        if e["kind"] == "symlink" and symlink_max and len(e["to"]) // 2 > symlink_max:
            e["to"] = e["to"][:2 * symlink_max]
        if e["kind"] == "symlink" and utf8_names:
            try:
                bytes.fromhex(e["to"]).decode("utf-8")
            except UnicodeDecodeError:
                e["to"] = b"raw".hex()
        out.append(e)
    return dict(tree, entries=out)


# --- the planter ------------------------------------------------------------------------------------

FS_IOC_GETFLAGS, FS_IOC_SETFLAGS = 0x80086601, 0x40086602
FLAG_BITS = {"i": 0x10, "a": 0x20}
FAKE_XATTRS = ".og2-fake-xattrs.json"


class FakeXattrs:
    """The tests' stand-in for a filesystem's xattrs (the Mac's Python has none): a table beside
    the stand-in mount point MP, MP + FAKE_XATTRS, {relative path: {name: hex}}.  The fake tools,
    the fake record and the wrapper plants read and write the same table."""

    def __init__(self, mp):
        self.mp = os.path.abspath(mp).rstrip("/")
        self.path = self.mp + FAKE_XATTRS

    def load(self):
        try:
            with open(self.path, encoding="utf-8") as f:
                return json.load(f)
        except (OSError, ValueError):
            return {}

    def save(self, table):
        with open(self.path, "w", encoding="utf-8") as f:
            json.dump(table, f, sort_keys=True)


class _Dirs:
    """Directory fds under BASE, opened component by component (content.py's), so paths past
    PATH_MAX are made with the *at calls and no link is followed."""

    def __init__(self, base):
        self.base = os.open(base, os.O_RDONLY | os.O_DIRECTORY)
        self.fds = {b"": self.base}

    def dir(self, rel, make=False):
        if rel in self.fds:
            return self.fds[rel]
        parent, _, name = rel.rpartition(b"/")
        pfd = self.dir(parent, make)
        if make:
            try:
                os.mkdir(name, 0o700, dir_fd=pfd)
            except FileExistsError:
                pass
        fd = os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=pfd)
        self.fds[rel] = fd
        return fd

    def at(self, rel, make=False):
        parent, _, name = rel.rpartition(b"/")
        return self.dir(parent, make), name

    def close(self):
        for fd in self.fds.values():
            os.close(fd)


def _err(x):
    return f"{errno.errorcode.get(x.errno, x.errno)} {x.strerror}"


def _pwrite(fd, b, pos):
    """All of B at POS: a disk that fills up takes a part and says ENOSPC only at the next write."""
    v = memoryview(b)
    while v:
        n = os.pwrite(fd, v, pos)
        v, pos = v[n:], pos + n


def _refusal(fs, what, e, x):
    """Whether FS's documented limit explains X, the OSError of making E's symlink or an xattr of it."""
    if fs not in FS_CAN or x.errno not in REFUSALS[what]:
        return False
    if what == "symlink":
        return len(e["to"]) // 2 > FS_CAN[fs]["symlink_max"]
    return not xattrs_fit(fs, e["xattrs"])


def plant(root, tree, fake_xattrs=False, refused=None):
    """Makes TREE's entries under ROOT: [(index, why)] of what it couldn't (the harness's own
    problem).  REFUSED: a list for the [(index, "symlink" or "xattr", why)] of what is past the
    documented limits of the tree's fs and it refused (without the list, failures too).  Order as
    content.plant(): make, chown, chmod, xattrs, times deepest first (making a child moves its
    directory's mtime), inode flags last.  FAKE_XATTRS: the tests' table."""
    import fcntl
    entries = tree["entries"] if isinstance(tree, dict) else tree
    fs = tree.get("fs") if isinstance(tree, dict) and refused is not None else None
    dirs = _Dirs(root)
    fails, made = [], []
    fx = FakeXattrs(root) if fake_xattrs else None
    table = fx.load() if fx else None
    for e in entries:
        rel = bytes.fromhex(e["path"])
        k = e["kind"]
        try:
            if k == "dir":
                dirs.dir(rel, make=True)
            else:
                fd, name = dirs.at(rel, make=True)
                if k == "file":
                    f = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600, dir_fd=fd)
                    try:
                        os.ftruncate(f, e["size"])
                        pos = 0
                        for off, ln in sorted(e.get("holes") or []) + [[e["size"], 0]]:
                            if off > pos:
                                _pwrite(f, data(e["fill"] + pos, off - pos), pos)
                            pos = max(pos, off + ln)
                    finally:
                        os.close(f)
                elif k == "hardlink":
                    sfd, sname = dirs.at(bytes.fromhex(e["to"]))
                    os.link(sname, name, src_dir_fd=sfd, dst_dir_fd=fd, follow_symlinks=False)
                    continue
                elif k == "symlink":
                    os.symlink(bytes.fromhex(e["to"]), name, dir_fd=fd)
                elif k == "fifo":
                    os.mkfifo(name, 0o600, dir_fd=fd)
                elif k in ("chr", "blk"):
                    os.mknod(name, (stat.S_IFCHR if k == "chr" else stat.S_IFBLK) | 0o600,
                             os.makedev(*e["rdev"]), dir_fd=fd)
            made.append(e)
        except OSError as x:
            why = f"{k} {rel[:60]!r}: {_err(x)}"
            if k == "symlink" and _refusal(fs, "symlink", e, x):
                refused.append((e["i"], "symlink", f"{why} ({len(e['to']) // 2} bytes, {fs} holds "
                                                   f"{FS_CAN[fs]['symlink_max']})"))
            else:
                fails.append((e["i"], why))
    for e in made:
        rel = bytes.fromhex(e["path"])
        k = e["kind"]
        try:
            fd, name = dirs.at(rel)
            if "uid" in e or "gid" in e:
                os.chown(name, e.get("uid", 0), e.get("gid", 0), dir_fd=fd, follow_symlinks=False)
            if "mode" in e and k != "symlink":
                os.chmod(name, e["mode"], dir_fd=fd)
            xs = e.get("xattrs") or {}
            if xs and fx:
                table.setdefault(rel.decode("utf-8", "surrogateescape"), {}).update(
                    {n: xval(v).hex() for n, v in xs.items()})
            elif xs:
                o = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
                            | (os.O_DIRECTORY if k == "dir" else 0), dir_fd=fd)
                try:
                    for n, v in xs.items():
                        try:
                            os.setxattr(o, n, xval(v))
                        except OSError as x:
                            if not _refusal(fs, "xattr", e, x):
                                raise
                            refused.append((e["i"], "xattr", f"{n[:40]} ({xlen(v)} bytes) of {k} {rel[:60]!r}: {_err(x)}"))
                finally:
                    os.close(o)
        except OSError as x:
            fails.append((e["i"], f"attributes of {k} {rel[:60]!r}: {_err(x)}"))
    if fx:
        fx.save(table)
    for e in sorted(made, key=lambda e: -len(e["path"])):
        rel = bytes.fromhex(e["path"])
        mt = e.get("mtime_ns", PLAIN_MTIME_NS + e["i"])
        try:
            fd, name = dirs.at(rel)
            os.utime(name, ns=(mt, mt), dir_fd=fd, follow_symlinks=False)
        except OSError as x:
            fails.append((e["i"], f"utime {rel[:60]!r}: {_err(x)}"))
        except OverflowError as x:
            fails.append((e["i"], f"utime {rel[:60]!r}: {x}"))
    for e in made:
        if not e.get("flags"):
            continue
        rel = bytes.fromhex(e["path"])
        try:
            fd, name = dirs.at(rel)
            o = os.open(name, os.O_RDONLY | os.O_NOFOLLOW, dir_fd=fd)
            try:
                cur = struct.unpack("l", fcntl.ioctl(o, FS_IOC_GETFLAGS, struct.pack("l", 0)))[0]
                fcntl.ioctl(o, FS_IOC_SETFLAGS, struct.pack("l", cur | FLAG_BITS[e["flags"]]))
            finally:
                os.close(o)
        except OSError as x:
            fails.append((e["i"], f"chattr +{e['flags']} {rel[:60]!r}: {_err(x)}"))
    dirs.close()
    return fails


# --- the shrinker (bs2lib/shrink.py's shape) -----------------------------------------------------

def ddmin(items, test):
    """The smallest sublist of ITEMS for which TEST(sublist) holds (TEST(items) does)."""
    n = 2
    while len(items) >= 2:
        chunk = max(1, len(items) // n)
        subsets = [items[i:i + chunk] for i in range(0, len(items), chunk)]
        progress = False
        for i in range(len(subsets)):
            rest = [x for j, s in enumerate(subsets) if j != i for x in s]
            if rest and test(rest):
                items, n, progress = rest, max(2, n - 1), True
                break
        if not progress:
            if n >= len(items):
                break
            n = min(len(items), n * 2)
    if len(items) == 1 and test([]):
        return []
    return items


def with_entries(tree, entries):
    """TREE with ENTRIES only: a hard link whose file is gone goes too (a dropped dir is made again
    as a plain parent by the planter)."""
    paths = {e["path"] for e in entries}
    return dict(tree, entries=[e for e in entries if e["kind"] != "hardlink" or e["to"] in paths])


# The plain defaults numbers shrink towards.
PLAIN = {"size": 0, "mtime_ns": PLAIN_MTIME_NS, "uid": 0, "gid": 0}


class Shrinker:
    """STILL_FAILS(tree) -> bool runs TREE and says whether the same SIG still fails."""

    def __init__(self, still_fails, budget=40, log=None):
        self.still_fails, self.budget, self.log = still_fails, budget, log or (lambda s: None)
        self.runs = 0
        self.seen = {}

    def test(self, tree):
        h = hashlib.sha256(json.dumps(tree["entries"], sort_keys=True).encode()).hexdigest()
        if h in self.seen:
            return self.seen[h]
        if self.runs >= self.budget:
            return False
        self.runs += 1
        r = bool(self.still_fails(tree))
        self.seen[h] = r
        self.log(f"  try {self.runs}: {len(tree['entries'])} entries: {'still fails' if r else 'passes'}")
        return r

    def shrink(self, tree):
        best = tree
        # 1. the entries: halves, then singles
        keep = ddmin(list(tree["entries"]), lambda es: self.test(with_entries(tree, es)))
        cand = with_entries(tree, keep)
        if cand["entries"] != tree["entries"] and self.test(cand):
            best = cand
        # 2. numbers halfway towards the plain defaults; holes and xattr values too
        changed = True
        while changed and self.runs < self.budget:
            changed = False
            for i, e in enumerate(best["entries"]):
                for k, target in PLAIN.items():
                    v = e.get(k)
                    if not isinstance(v, int) or v == target:
                        continue
                    d = v - target
                    half = target + (d // 2 if d > 0 else -((-d) // 2))      # towards it, never past
                    if half == v:
                        continue
                    ne = dict(e, **{k: half})
                    if k == "size":
                        ne["holes"] = [h for h in e.get("holes") or [] if h[0] + h[1] <= half]
                    if self._try(best, i, ne):
                        best, changed = self._last, True
                        break
                if changed:
                    break
                for n, v in (e.get("xattrs") or {}).items():
                    ln = xlen(v)
                    if ln > 1:
                        ne = dict(e, xattrs=dict(e["xattrs"], **{n: xval(v)[:ln // 2].hex()}))
                        if self._try(best, i, ne):
                            best, changed = self._last, True
                            break
                if changed:
                    break
        return best

    def _try(self, best, i, ne):
        es = list(best["entries"])
        es[i] = ne
        self._last = dict(best, entries=es)
        return self.test(self._last)


# --- the command line (the planter under sudo) ---------------------------------------------------

def main(argv):
    if len(argv) >= 3 and argv[0] == "plant":
        with open(argv[1], encoding="utf-8") as f:
            tree = json.load(f)
        probs = valid(tree)
        if probs:
            print(json.dumps({"fails": [[-1, p] for p in probs]}))
            return 2
        refused = []
        fails = plant(argv[2], tree, fake_xattrs="--fake-xattrs" in argv[3:], refused=refused)
        print(json.dumps({"fails": fails, "refused": refused}))
        return 1 if fails else 0
    if len(argv) >= 3 and argv[0] == "generate":
        print(json.dumps(generate(int(argv[1]), argv[2], "--boundary" in argv[3:]), indent=1))
        return 0
    print("usage: trees.py plant TREE.json ROOT [--fake-xattrs] | generate SEED FS [--boundary]", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
