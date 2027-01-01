#!/usr/bin/env python3
"""Record and compare file metadata, to check backup-and-restore round trips.

Usage:
  fsmeta.py record ROOT OUT.json[.zst|.gz] [--skip PATH]...
                                       record every file under ROOT (as root),
                                       but PATH (relative to ROOT) and below
  fsmeta.py compare BEFORE AFTER [--json OUT.json]

A record holds, per path: type, permission bits, owner, mtime and atime,
size and SHA-256 of regular files, symlink target, device number, hard-link
group, every extended attribute (SELinux labels, file capabilities, POSIX ACLs
and user/trusted attributes included), inode flags (immutable, append-only,
case-insensitive, ...), project ID, ZFS's DOS attributes (on ZFS only), and
whether a regular file has holes.
Record a restored tree on a file system mounted noatime: reading it would
change the atimes being recorded.  ROOT may span several filesystems
(e.g. / and /boot): the walk crosses into whatever is mounted below it.

A record OUT ending in .zst is written zstd-compressed (-3: the zstd command,
or Python 3.14's compression.zstd), .gz gzip-compressed, else plain JSON,
streamed to the compressor as it is encoded: kinoite44's 1.40 GB record
was 0.056 GB as .zst, microos's 87 MB 8.2 MB (BackShot2 RAM cut A,
2026-11-30, chopin and cage).  compare (and
load_record(), which judge.py's load_json mirrors) reads any of the three,
by the file's magic, whatever its name.

compare prints, per kind of metadata, how many paths differ, with examples.
An m (no-compress) that a restore onto Btrfs gains, and nothing else, isn't
a difference: Btrfs sets it itself (FS_NOCOMP_FL); --json names those paths.
"""

from __future__ import annotations

import argparse
import errno
import fcntl
import hashlib
import io
import itertools
import json
import os
import re
import stat
import struct
import subprocess
import sys

FS_IOC_GETFLAGS = 0x80086601
FS_IOC_FSGETXATTR = 0x801C581F
# FS_FL_USER_VISIBLE, plus three that chattr(1) sets but the kernel leaves
# out of it: FS_NOCOW_FL (btrfs's C), FS_PROJINHERIT_FL (P) and
# FS_CASEFOLD_FL (F).
FS_FL_USER_VISIBLE = 0x0003DFFF | 0x00800000 | 0x20000000 | 0x40000000
# Set by the filesystem itself, not restorable: ext4's hashed-directory index.
FLAGS_FS_INTERNAL = 0x00001000
# btrfs's m (no-compress).  Mounted compress= (not compress-force=), Btrfs
# sets it itself on a file a range of which doesn't compress as it is
# written back, so which restored files gain it depends on how writeback
# split each one (anduinos2's SticTest2 t2s-20261118T1651-0bf1: GRUB's
# hfsplus.mod, a node with no flags, came back with m on one host and not
# on the rerun).  differences() leaves out an m gained alone on a Btrfs
# restore (nocomp_gained()); an m lost, or gained anywhere else, still counts.
FS_NOCOMP_FL = 0x00000400
BTRFS_SUPER_MAGIC = 0x9123683E
FLAG_NAMES = {0x10: "immutable", 0x20: "append", 0x40: "nodump", 0x80: "noatime",
              0x00800000: "nocow", 0x40000000: "casefold"}
ZFS_IOC_GETDOSFLAGS = 0x80088301
# The DOS attributes BackOtter keeps (linux.zfs_dos_flags): readonly, hidden,
# system, archive, nounlink, offline, sparse.  Immutable, append-only and
# nodump are inode flags as well.
ZFS_DOS_KEPT = 0x0000302F00000000
ZFS_ARCHIVE = 0x0000000800000000
DOS_NAMES = {0x100000000: "dos readonly", 0x200000000: "dos hidden", 0x400000000: "dos system",
             0x2000000000: "dos nounlink", 0x100000000000: "dos offline", 0x200000000000: "dos sparse"}
SEEK_DATA = 3
SEEK_HOLE = 4
# The smallest hole either BackOtter archiver restores (restic-bko's
# minHoleBlockSize, rustic-bko's MIN_HOLE_BLOCK: 512 since round 23, 4096
# before): a source whose holes are smaller can't get them back, whatever
# the tool.  A sector, so no file's holes are smaller now.
HOLE_BLOCK = 512
TYPES = {stat.S_IFREG: "file", stat.S_IFDIR: "dir", stat.S_IFLNK: "symlink",
         stat.S_IFCHR: "chardev", stat.S_IFBLK: "blockdev", stat.S_IFIFO: "fifo",
         stat.S_IFSOCK: "socket"}


def xattr_kind(name: str) -> str:
    if name == "security.selinux":
        return "selinux"
    if name == "security.capability":
        return "capability"
    if name.startswith("system.posix_acl_"):
        return "acl"
    if name.startswith("user."):
        return "user-xattr"
    if name.startswith("trusted."):
        return "trusted-xattr"
    return "other-xattr"


# Recorded for an extended attribute that is listed but can't be read, with the
# error's name behind it: hex like any value, as the records' readers expect.
UNREADABLE = b"\0fsmeta: unreadable: ".hex()


def xattrs(path: str) -> dict[str, str]:
    """Every extended attribute's value in hex, or its read error (UNREADABLE);
    a list that can't be read has its error under "(list)"."""
    out: dict[str, str] = {}

    def unreadable(name: str, err: OSError) -> None:
        out[name] = UNREADABLE + errno.errorcode.get(err.errno, str(err.errno)).encode().hex()

    try:
        for n in sorted(os.listxattr(path, follow_symlinks=False)):
            try:
                out[n] = os.getxattr(path, n, follow_symlinks=False).hex()
            except OSError as err:
                # Gone since it was listed: as if it had never been there.
                if err.errno != errno.ENODATA or n in os.listxattr(path, follow_symlinks=False):
                    unreadable(n, err)
    except OSError as err:
        if err.errno != errno.ENOTSUP:          # a file system without any
            unreadable("(list)", err)
    return out


def inode_flags(path: str, is_dir: bool) -> int | None:
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | (os.O_DIRECTORY if is_dir else 0)
    try:
        fd = os.open(path, flags)
    except OSError:
        return None
    try:
        buf = bytearray(8)
        fcntl.ioctl(fd, FS_IOC_GETFLAGS, buf)
        return int.from_bytes(buf[:4], "little") & FS_FL_USER_VISIBLE
    except OSError:
        return None
    finally:
        os.close(fd)


def project_id(path: str, is_dir: bool) -> int | None:
    """The project ID (FS_IOC_FSGETXATTR's fsx_projid), where there is one."""
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | (os.O_DIRECTORY if is_dir else 0)
    try:
        fd = os.open(path, flags)
    except OSError:
        return None
    try:
        buf = bytearray(28)
        fcntl.ioctl(fd, FS_IOC_FSGETXATTR, buf)
        return int.from_bytes(buf[12:16], "little")
    except OSError:
        return None
    finally:
        os.close(fd)


# File systems whose SEEK_HOLE is the kernel's generic one, which finds no
# holes, and which don't compress: there, fewer blocks than the size are
# holes.
NO_SEEK_HOLE = ("jfs", "nilfs2")


def devices(*fstypes: str) -> set[int]:
    """The st_dev of every mounted file system of these types: ZFS's own
    ioctl numbers, for one, may mean something else to another file
    system's driver."""
    devs = set()
    with open("/proc/self/mounts") as f:
        for line in f:
            _, mp, fstype = line.split()[:3]
            if fstype in fstypes:
                try:
                    devs.add(os.stat(re.sub(r"\\([0-7]{3})", lambda m: chr(int(m[1], 8)), mp)).st_dev)
                except OSError:
                    pass
    return devs


def zfs_devices() -> set[int]:
    return devices("zfs")


def statfs_type(path: str) -> int | None:
    """statfs(2)'s f_type of the file system path is on (Linux), else None.
    Asked per st_dev, not of /proc/self/mounts: a Btrfs subvolume that isn't
    mounted on its own has a st_dev of its own."""
    try:
        import ctypes
        libc = ctypes.CDLL(None, use_errno=True)
        buf = ctypes.create_string_buffer(256)          # struct statfs, f_type first
        if libc.statfs(os.fsencode(path), buf) != 0:
            return None
        return ctypes.c_ulong.from_buffer(buf).value & 0xFFFFFFFF
    except (OSError, AttributeError, ImportError):
        return None


def dos_flags(path: str, is_dir: bool) -> int | None:
    """ZFS's DOS attributes (ZFS_IOC_GETDOSFLAGS), the ones BackOtter keeps."""
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | (os.O_DIRECTORY if is_dir else 0)
    try:
        fd = os.open(path, flags)
    except OSError:
        return None
    try:
        buf = bytearray(8)
        fcntl.ioctl(fd, ZFS_IOC_GETDOSFLAGS, buf)
        return int.from_bytes(buf, "little") & ZFS_DOS_KEPT
    except OSError:
        return None
    finally:
        os.close(fd)


def hole_blocks(fd: int, size: int, seek_hole: bool, blocks: int) -> int:
    """How many HOLE_BLOCK-sized, aligned blocks of the file open as fd lie
    wholly in its holes (the last one may reach past the size, as a restore
    leaves it).  Without seek_hole, what st_blocks leaves unallocated."""
    end = -(-size // HOLE_BLOCK) * HOLE_BLOCK
    if not seek_hole:
        return max(0, end - blocks * 512) // HOLE_BLOCK
    n, off = 0, 0
    while off < size:
        hole = os.lseek(fd, off, SEEK_HOLE)
        if hole >= size:
            break
        try:
            data = os.lseek(fd, hole, SEEK_DATA)
        except OSError:         # ENXIO: a hole to the end
            data = end
        n += max(0, data // HOLE_BLOCK - -(-hole // HOLE_BLOCK))
        off = data
    return n


FS_IOC_FIEMAP = 0xC020660B
FIEMAP_FLAG_SYNC = 0x1
FIEMAP_EXTENT_LAST = 0x1
FIEMAP_BATCH = 256


def mapped(fd: int, size: int) -> list[tuple[int, int]] | None:
    """The byte ranges of the file open as fd that blocks are allocated to
    (FS_IOC_FIEMAP), preallocated (unwritten) extents and inline data
    included, in order; None where the file system has no FIEMAP (tmpfs,
    ZFS)."""
    out: list[tuple[int, int]] = []
    start = 0
    while start < size:
        buf = bytearray(struct.pack("=QQIIII", start, size - start, FIEMAP_FLAG_SYNC, 0, FIEMAP_BATCH, 0)
                        + bytes(56 * FIEMAP_BATCH))
        try:
            fcntl.ioctl(fd, FS_IOC_FIEMAP, buf)
        except OSError:
            return None
        count = struct.unpack_from("=I", buf, 20)[0]
        last = count == 0
        for k in range(count):
            logical, _, length, _, _, flags = struct.unpack_from("=QQQQQI", buf, 32 + 56 * k)
            out.append((logical, logical + length))
            last = bool(flags & FIEMAP_EXTENT_LAST)
        if last:
            break
        start = out[-1][1]
    return out


def fiemap_holes(ranges: list[tuple[int, int]], size: int) -> tuple[bool, int]:
    """Whether the file of SIZE bytes whose allocated ranges are RANGES has
    holes, and how many HOLE_BLOCK-sized, aligned blocks they cover wholly
    (the last may reach past the size, as hole_blocks())."""
    end = -(-size // HOLE_BLOCK) * HOLE_BLOCK
    holes, n, off = False, 0, 0
    for lo, hi in [*ranges, (size, size)]:
        if lo > off and off < size:
            holes = True
            gap_end = end if lo >= size else lo
            n += max(0, gap_end // HOLE_BLOCK - -(-off // HOLE_BLOCK))
        off = max(off, hi)
    return holes, n


def content(path: str, st: os.stat_result, seek_hole: bool = True) -> tuple[str, bool, int]:
    """SHA-256 of the file, whether it has holes, and how many aligned
    HOLE_BLOCKs its holes cover (hole_blocks).  Holes are the ranges no
    block is allocated to, as FIEMAP maps the file: a preallocated file's
    unwritten extents are allocated (SEEK_HOLE takes them for holes), and
    st_blocks can't tell either, since it counts the file system's own
    blocks for the file too (ext4's extent-tree block, once a file has
    more than 4 extents: a fragmented restore of a file with one 4 KiB hole
    has as many blocks as a whole one).  FIEMAP is asked only when SEEK_HOLE
    finds a hole (its holes include FIEMAP's).  Where there is no FIEMAP:
    SEEK_HOLE, and only when st_blocks leaves room for holes; without
    seek_hole (a file system whose SEEK_HOLE finds none), st_blocks alone."""
    h = hashlib.sha256()
    size = st.st_size
    with open(path, "rb", buffering=0) as f:
        try:
            ranges = None
            if seek_hole and size > 0 and os.lseek(f.fileno(), 0, SEEK_HOLE) < size:
                ranges = mapped(f.fileno(), size)
            if ranges is not None:
                holes, nblocks = fiemap_holes(ranges, size)
            else:
                holes = (size > 0 and st.st_blocks * 512 < size
                         and (not seek_hole or os.lseek(f.fileno(), 0, SEEK_HOLE) < size))
                nblocks = hole_blocks(f.fileno(), size, seek_hole, st.st_blocks) if holes else 0
        except OSError:
            holes, nblocks = False, 0
        os.lseek(f.fileno(), 0, os.SEEK_SET)
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest(), holes, nblocks


def record(root: str, skip: list[str] = ()) -> dict[str, dict]:
    entries: dict[str, dict] = {}
    inodes: dict[tuple[int, int], list[str]] = {}
    zfs = devices("zfs")
    no_seek_hole = devices(*NO_SEEK_HOLE)
    bcachefs = devices("bcachefs")
    btrfs: dict[int, bool] = {}                 # st_dev -> on Btrfs
    # "." is ROOT itself: its owner, mode and labels matter as much as any
    # file's (an unlabeled / stops an SELinux system from booting), and a
    # restore into an existing mount point easily misses them.
    walk = itertools.chain([(root, [], ["."])], os.walk(root))
    skip = {os.path.normpath(s) for s in skip}
    for dirpath, dirnames, filenames in walk:
        # In place: os.walk doesn't descend into what it leaves out.
        dirnames[:] = [n for n in dirnames if os.path.relpath(os.path.join(dirpath, n), root) not in skip]
        for name in dirnames + filenames:
            path = os.path.normpath(os.path.join(dirpath, name))
            rel = os.path.relpath(path, root)
            st = os.lstat(path)
            kind = TYPES.get(stat.S_IFMT(st.st_mode), "unknown")
            e = {"type": kind, "mode": stat.S_IMODE(st.st_mode),
                 "uid": st.st_uid, "gid": st.st_gid, "mtime": st.st_mtime_ns,
                 "atime": st.st_atime_ns}
            if kind == "file":
                e["size"] = st.st_size
                e["blocks"] = st.st_blocks
                if st.st_dev in zfs:
                    e["zfs"] = True             # its st_blocks isn't its allocation
                e["sha256"], e["holes"], e["hole_blocks"] = content(path, st, st.st_dev not in no_seek_hole)
            elif kind == "symlink":
                e["target"] = os.readlink(path)
            elif kind in ("chardev", "blockdev"):
                e["rdev"] = [os.major(st.st_rdev), os.minor(st.st_rdev)]
            e["xattrs"] = xattrs(path)
            if kind in ("file", "dir"):
                e["flags"] = inode_flags(path, kind == "dir")
                if st.st_dev not in btrfs:
                    btrfs[st.st_dev] = statfs_type(path) == BTRFS_SUPER_MAGIC
                if btrfs[st.st_dev]:
                    e["btrfs"] = True           # m may be Btrfs's own (FS_NOCOMP_FL)
                e["projid"] = project_id(path, kind == "dir")
                if st.st_dev in bcachefs:
                    # bcachefs (Linux 6.12) answers FS_IOC_FSGETXATTR with
                    # the ID the inode had when it was read in, so 0 for one
                    # set since (a restore's), until it's read in again; its
                    # bcachefs_effective.project xattr is the ID it has now.
                    v = e["xattrs"].get("bcachefs_effective.project")
                    try:
                        e["projid"] = int(bytes.fromhex(v).decode()) if v else 0
                    except ValueError:
                        pass                    # not a number: the ioctl's, then
                e["dosflags"] = dos_flags(path, kind == "dir") if st.st_dev in zfs else None
            if kind != "dir" and st.st_nlink > 1:
                inodes.setdefault((st.st_dev, st.st_ino), []).append(rel)
            entries[rel] = e
    for group in inodes.values():
        for rel in group:
            entries[rel]["links"] = sorted(group)
    return entries


def xattr_value(xattrs: dict[str, str], name: str) -> str | None:
    """The hex value of xattr name, as compared: bcachefs_effective.project (the
    ID an entry has) and bcachefs.project (one set on it, not inherited) appear
    once a project ID has been set at all, so a value of 0 (no project ID:
    listed on a file given ID 0) is the same as none; the project ID itself is
    compared as "project ID", so a 0 set below a directory with an ID still
    differs from that ID inherited.  (An entry's own 0 stays when it is moved
    into such a directory, where none takes the directory's ID; the tools
    don't keep which it was, an accepted difference in their BACKOTTER.md.)"""
    v = xattrs.get(name)
    if (name in ("bcachefs.project", "bcachefs_effective.project") and v is not None
            and bytes.fromhex(v).strip(b"\0 \n") == b"0"):
        return None
    return v


def btrfs_nocomp(b: dict, a: dict) -> bool:
    """Whether the restored entry a differs from b in its inode flags only by
    an m (FS_NOCOMP_FL) it gained on Btrfs, which may be Btrfs's own (see
    FS_NOCOMP_FL).  An m lost, any other flag, or an m on another file
    system: no."""
    bf, af = b.get("flags"), a.get("flags")
    return (bool(a.get("btrfs")) and bf is not None and af is not None
            and (bf ^ af) & ~FLAGS_FS_INTERNAL == FS_NOCOMP_FL and bool(af & FS_NOCOMP_FL))


def nocomp_gained(before: dict[str, dict], after: dict[str, dict]) -> list[str]:
    """The paths differences() leaves out for an m gained on Btrfs alone
    (btrfs_nocomp), for a judge to name."""
    return [p for p in sorted(before.keys() & after.keys())
            if before[p]["type"] == after[p]["type"] and btrfs_nocomp(before[p], after[p])]


def differences(before: dict[str, dict], after: dict[str, dict]) -> dict[str, list[str]]:
    diff: dict[str, list[str]] = {}

    def note(kind: str, path: str) -> None:
        diff.setdefault(kind, []).append(path)

    for path in sorted(before.keys() - after.keys()):
        note("missing", path)
    for path in sorted(after.keys() - before.keys()):
        note("extra", path)
    for path in sorted(before.keys() & after.keys()):
        b, a = before[path], after[path]
        if b["type"] != a["type"]:
            note("type", path)
            continue
        kind = b["type"]
        if b["mode"] != a["mode"]:
            note("mode", path)
        if (b["uid"], b["gid"]) != (a["uid"], a["gid"]):
            note("owner", path)
        if b["mtime"] != a["mtime"]:
            note({"dir": "mtime (dirs)", "symlink": "mtime (symlinks)"}.get(kind, "mtime"), path)
        if "atime" in b and "atime" in a and b["atime"] != a["atime"]:
            note({"dir": "atime (dirs)", "symlink": "atime (symlinks)"}.get(kind, "atime"), path)
        if kind == "file":
            if (b["size"], b["sha256"]) != (a["size"], a["sha256"]):
                note("content", path)
            if b["holes"] and not a["holes"]:
                # Holes all smaller than HOLE_BLOCK (or not aligned to it)
                # no restore can keep: the source's file system has smaller
                # blocks than any hole an archiver makes.
                note("holes lost" if b.get("hole_blocks", 1) else "holes lost (sub-block)", path)
            if a["holes"] and not b["holes"]:
                note("holes gained", path)
            # Fully allocated before (a swap file, a preallocated file), not
            # after: swapon refuses such a file even where SEEK_HOLE finds no
            # hole. Not on ZFS, where st_blocks counts what compression left
            # and is a guess until the write is committed (debian13-zfs's
            # restores gave one 1274-byte file 10 blocks, or 2); Linux takes
            # no swap file there anyway. Nor for a source with holes (its own
            # FIEMAP/SEEK_HOLE answer): ext4 and XFS count a file's extent-tree
            # or mapping blocks in st_blocks, which can hide real holes behind
            # blocks*512 >= size (mx25's locale-archive: 9 holes of 4 KiB), and
            # the archivers keep those holes (their S3 rule 3, restic-bko
            # 0.20.0+backotter.4, rustic-bko 0.12.0+backotter.7).
            if ("blocks" in b and "blocks" in a and b["size"] > 0 and not a.get("zfs")
                    and not b["holes"]
                    and b["blocks"] * 512 >= b["size"] and a["blocks"] * 512 < a["size"]):
                note("allocation lost", path)
        if b.get("target") != a.get("target"):
            note("symlink target", path)
        if b.get("rdev") != a.get("rdev"):
            note("device number", path)
        if b.get("links") != a.get("links"):
            note("hard links", path)
        bx, ax = b["xattrs"], a["xattrs"]
        for name in sorted(bx.keys() | ax.keys()):
            v = xattr_value(bx, name)
            # Unreadable on both sides differs too: nothing shows the values agree.
            if v != xattr_value(ax, name) or (v or "").startswith(UNREADABLE):
                note(xattr_kind(name), path)
        bf, af = b.get("flags"), a.get("flags")
        if bf is not None and af is not None and (bf ^ af) & ~FLAGS_FS_INTERNAL and not btrfs_nocomp(b, a):
            note("inode flags", path)
        # An ID gained counts too, but where the source's is unknown (None: its
        # file system has none, or an older record); 0 and none are the same.
        bp, ap = b.get("projid"), a.get("projid")
        if bp is not None and bp != (ap or 0):
            note("project ID", path)
        # Like the inode flags: only where both sides have them (a restore
        # onto another file system than ZFS warns that it can't set them).
        bd, ad = b.get("dosflags"), a.get("dosflags")
        if bd is not None and ad is not None and bd != ad:
            note("ZFS DOS flags", path)
    return diff


# Shown in this order; anything else after.
ORDER = ["missing", "extra", "type", "content", "mode", "owner", "mtime", "mtime (dirs)",
         "mtime (symlinks)", "atime", "atime (dirs)", "atime (symlinks)", "symlink target",
         "device number", "hard links", "selinux", "capability", "acl", "user-xattr",
         "trusted-xattr", "other-xattr", "inode flags", "project ID", "ZFS DOS flags",
         "holes lost", "holes lost (sub-block)", "holes gained", "allocation lost"]


def coverage(before: dict[str, dict]) -> dict[str, int]:
    """How many paths in the original carry each kind of interesting metadata."""
    c: dict[str, int] = {}
    for e in before.values():
        c[e["type"]] = c.get(e["type"], 0) + 1
        for name in e["xattrs"]:
            c[xattr_kind(name)] = c.get(xattr_kind(name), 0) + 1
        if "links" in e:
            c["hard-linked"] = c.get("hard-linked", 0) + 1
        if e.get("holes"):
            c["with holes"] = c.get("with holes", 0) + 1
        if e.get("projid"):
            c["project ID"] = c.get("project ID", 0) + 1
        if e.get("atime") is not None and e["atime"] != e["mtime"]:
            c["atime != mtime"] = c.get("atime != mtime", 0) + 1
        for bit, name in FLAG_NAMES.items():
            if e.get("flags") and e["flags"] & bit:
                c[name] = c.get(name, 0) + 1
        for bit, name in DOS_NAMES.items():
            if e.get("dosflags") and e["dosflags"] & bit:
                c[name] = c.get(name, 0) + 1
        if e.get("dosflags") is not None and not e["dosflags"] & ZFS_ARCHIVE:
            c["dos noarchive"] = c.get("dos noarchive", 0) + 1
        if e["mode"] & 0o7000:
            c["setuid/setgid/sticky"] = c.get("setuid/setgid/sticky", 0) + 1
    return c


ZSTD_MAGIC = b"\x28\xb5\x2f\xfd"
GZIP_MAGIC = b"\x1f\x8b"


def load_record(path: str) -> dict:
    """A record, plain JSON or zstd- or gzip-compressed, by its magic (a
    record written .zst, or one a pass kept compressed, or a plain one)."""
    with open(path, "rb") as f:
        magic = f.read(4)
        f.seek(0)
        if magic[:2] == GZIP_MAGIC:
            import gzip
            with gzip.open(f) as g:
                return json.load(g)
        if magic != ZSTD_MAGIC:
            return json.load(f)
    try:
        from compression import zstd    # Python 3.14
    except ImportError:                 # the hosts' 3.13: the zstd command
        p = subprocess.Popen(["zstd", "-dcq", "--", path], stdout=subprocess.PIPE)
        try:
            data = json.load(p.stdout)
        finally:
            p.stdout.close()
            rc = p.wait()
        if rc != 0:
            raise OSError(f"zstd -d {path}: exit {rc}")
        return data
    with zstd.open(path) as z:
        return json.load(z)


def write_record(entries: dict, out: str) -> None:
    """ENTRIES as JSON into OUT, compressed by its name (.zst, .gz), encoded
    in chunks straight into the compressor: never the whole text in memory."""
    try:
        if out.endswith(".gz"):
            import gzip
            with gzip.open(out, "wt", compresslevel=6, encoding="ascii") as f:
                json.dump(entries, f)
            return
        if not out.endswith(".zst"):
            with open(out, "w") as f:
                json.dump(entries, f)
            return
        try:
            from compression import zstd    # Python 3.14
        except ImportError:
            zstd = None
        if zstd is not None:
            with zstd.open(out, "wt", level=3, encoding="ascii") as f:
                json.dump(entries, f)
            return
        p = subprocess.Popen(["zstd", "-q", "-f", "-3", "-T2", "-o", out], stdin=subprocess.PIPE)
        try:
            with io.TextIOWrapper(p.stdin, encoding="ascii") as f:
                json.dump(entries, f)
        finally:
            rc = p.wait()
        if rc != 0:
            raise OSError(f"zstd -o {out}: exit {rc}")
    except BaseException:
        try:
            os.unlink(out)              # no half a record left for a reader
        except OSError:
            pass
        raise


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("record")
    r.add_argument("root")
    r.add_argument("out")
    r.add_argument("--skip", action="append", default=[])
    c = sub.add_parser("compare")
    c.add_argument("before")
    c.add_argument("after")
    c.add_argument("--json")
    args = ap.parse_args()

    if args.cmd == "record":
        import time
        t0 = time.monotonic()
        entries = record(args.root, args.skip)
        t1 = time.monotonic()
        write_record(entries, args.out)
        t2 = time.monotonic()
        # (The harness's logs/fsmeta-*.log: what the record cost, walk and write.)
        print(f"fsmeta.py record: {len(entries)} paths, walk {t1 - t0:.1f} s, write {t2 - t1:.1f} s, "
              f"{os.path.getsize(args.out)} bytes in {args.out}", file=sys.stderr)
        return 0

    before = load_record(args.before)
    after = load_record(args.after)
    diff = differences(before, after)
    if args.json:
        out = {"paths": len(before), "coverage": coverage(before),
               "differences": {k: {"count": len(v), "examples": v[:5]} for k, v in diff.items()}}
        gained = nocomp_gained(before, after)
        if gained:                      # not a difference (btrfs_nocomp), named
            out["btrfs m gained"] = {"count": len(gained), "examples": gained[:5]}
        with open(args.json, "w") as f:
            json.dump(out, f, indent=1)
    if not diff:
        print(f"identical: {len(before)} paths")
    for kind in sorted(diff, key=lambda k: (ORDER.index(k) if k in ORDER else 99, k)):
        paths = diff[kind]
        print(f"{kind:18} {len(paths):6}  e.g. {', '.join(repr(p) for p in paths[:3])}")
    return 1 if diff else 0


if __name__ == "__main__":
    sys.exit(main())
