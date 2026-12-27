#!/usr/bin/env python3
"""Whether btrfs, on the kernel that restored a system, leaves a file unpacked by itself: a
proof for each file, for judge.py's `compression`.

  repack.py wanted DIR OUT.json         on the test host.  DIR has {src,dst}-{meta,volumes}.json.gz.
                                        Ends with 3 if no file needs a proof
  repack.py prove LIST.json TREE MOUNTED DEVICE OUT.json.gz
                                        in the rescue system that did the restore, as root, by
                                        `rescuer.sh prove`

btrfs had compressed some files on the source, and hasn't on the restored disk.  Is that the
restore's doing, or does this kernel leave such contents unpacked, whoever writes them?  A kernel
that tried and gave up marks the file (compare/fsmeta.py, FS_NOCOMP_FL), but 7.3 doesn't mark a
small one.  So nothing is taken from a file's size or a kernel's version: `prove` writes the
contents of each such file anew, with plain writes, onto a new and empty btrfs on DEVICE, made
and mounted as the restored one was, and asks btrfs what became of it.

TREE is the restored system, mounted read-only.  It is only read; DEVICE must be blank, and no
disk that TREE is on.  MOUNTED is what findmnt said of the target while the files were unpacked.
Beside the files in question, `prove` also writes all those of up to the same size that did come
back packed: if these didn't get packed, the scratch btrfs would prove nothing.

LIST has   lost, packed   paths, by fsmeta's names
OUT has    kernel         `uname -r` and `uname -v`
           uuid           of the restored btrfs
           made           how that was made: node size, sector size, checksum, features
           options        with which it was mounted when the files were written: but for those
                          that have no say in this (`options`)
           scratch        `made` and `options` of the scratch btrfs, as btrfs and the kernel say them
           files          path -> sha256 and size of what was read back from the scratch btrfs, and
                          packed: whether btrfs keeps it, or a part of it, compressed there
"""
import gzip
import hashlib
import json
import os
import re
import stat
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SCRATCH = "/mnt/scratch"
MADE = "nodesize", "sectorsize", "csum_type", "incompat_flags"
# Options that have no say in what gets packed: what each mount of a btrfs has for itself, and
# how it keeps the list of its free space (7.3 takes `space_cache` and then shows `nospace_cache`).
OF_MOUNT = {"ro", "rw", "relatime", "noatime", "nodiratime", "strictatime", "lazytime", "nodev", "nosuid", "noexec", "nosymfollow"}
FREE_SPACE = "space_cache", "nospace_cache"
# Flags in incompat_flags that come from use, and not from mkfs.btrfs (linux/btrfs.h): that
# `btrfs subvolume set-default` was run, and that something was packed with lzo or with zstd.
FROM_USE = 0x2 | 0x8 | 0x10
# The features that mkfs.btrfs can choose, as bko-holt has them (commands.rs, BTRFS_FEATURES),
# by their flags in incompat_flags and compat_ro_flags.
INCOMPAT = {"extref": 0x40, "skinny-metadata": 0x100, "no-holes": 0x200, "raid56": 0x80, "raid1c34": 0x800, "zoned": 0x1000, "squota": 0x10000}
COMPAT_RO = {"free-space-tree": 0x1, "block-group-tree": 0x8}
MIXED = 0x4


def load(path):
    with (gzip.open if path.endswith(".gz") else open)(path) as f:
        return json.load(f)


def wanted(d, out):
    (a, b), (was, now) = ([load(f"{d}/{w}-{x}.json.gz") for w in ("src", "dst")] for x in ("meta", "volumes"))
    packed = set(now["packed"])
    same = [p for p in was["packed"] if p in b and b[p].get("sha256") and b[p]["sha256"] == a[p].get("sha256")]
    lost = [p for p in same if p not in packed]
    if not lost:
        return 3
    most = max(b[p]["size"] for p in lost)
    with open(out, "w") as f:
        json.dump({"lost": lost, "packed": [p for p in same if p in packed and b[p]["size"] <= most]}, f)
    return 0


def run(*cmd):
    return subprocess.run(cmd, check=True, stdout=subprocess.PIPE, text=True, errors="surrogateescape").stdout


def options(text):
    """The options of a mount of a btrfs, but for its subvolume, OF_MOUNT and FREE_SPACE."""
    return sorted(x for x in text.split(",") if x and x not in OF_MOUNT and x.partition("=")[0] not in ("subvol", "subvolid", *FREE_SPACE))


def restored_with(mounted):
    """The options of each btrfs in what `findmnt` printed: its last two columns."""
    return [options(m[1]) for m in re.finditer(r"(?m) btrfs +(\S+)$", mounted)]


def superblock(dev):
    return dict(re.findall(r"(?m)^(\w+)\s+(\S+)", run("btrfs", "inspect-internal", "dump-super", dev)))


def made(dev):
    said = superblock(dev)
    return {k: said[k] for k in MADE}


def alike(a, b):
    """Whether two of `made` are of btrfs's made in the same way."""
    a, b = ({**x, "incompat_flags": int(x["incompat_flags"], 0) & ~FROM_USE} if set(x) == set(MADE) else None for x in (a, b))
    return a is not None and a == b


def features(said):
    """The options with which mkfs.btrfs gives a btrfs the features of the one whose superblock
    SAID that.  Each is named, on or off: what it does without a word goes by its version."""
    flags = [(name, int(said[key], 0) & bit) for key, some in (("incompat_flags", INCOMPAT), ("compat_ro_flags", COMPAT_RO)) for name, bit in some.items()]
    return ["-O", ",".join(name if on else f"^{name}" for name, on in flags), *(["--mixed"] if int(said["incompat_flags"], 0) & MIXED else [])]


def disks(dev):
    """The whole disks below a device."""
    return {x.split()[0] for x in run("lsblk", "-nsro", "PATH,TYPE", dev).splitlines() if x.split()[1] == "disk"}


def prove(want, tree, mounted, dev, out):
    sys.path.insert(0, HERE)
    import volumes
    all_ = volumes.mounts(tree)
    trees = {d for _, d, t, _ in all_ if t == "btrfs"}
    if len(trees) != 1:
        sys.exit(f"{len(trees)} btrfs in {tree}: made for one")
    of = trees.pop()
    for line in open("/proc/self/mounts", errors="surrogateescape"):
        at, _, opts = line.split()[1:4]
        if (at == tree or at.startswith(tree + "/")) and "ro" not in opts.split(","):
            sys.exit(f"{at} can be written to")
    if disks(dev) & {x for _, d, _, _ in all_ for x in disks(d)}:
        sys.exit(f"{dev} is a disk of the restored system")
    with open(dev, "rb") as f:
        if f.read(1 << 20).strip(b"\0"):
            sys.exit(f"{dev} isn't blank")
    with open(mounted, errors="surrogateescape") as f:
        opts = restored_with(f.read())
    if not opts or any(x != opts[0] for x in opts):
        sys.exit("the restored btrfs was mounted with several kinds of options, or none are known")
    how = made(of)
    run("mkfs.btrfs", "-q", "-n", how["nodesize"], "-s", how["sectorsize"], "--csum", csum(of), *features(superblock(of)), dev)
    os.makedirs(SCRATCH, exist_ok=True)
    run("mount", "-t", "btrfs", "-o", ",".join(["rw", *opts[0]]), dev, SCRATCH)
    files = {}
    try:
        names = [*want["lost"], *want["packed"]]
        for i, p in enumerate(names):
            fd = os.open(os.path.join(os.fsencode(tree), os.fsencode(p)), os.O_RDONLY | os.O_NOFOLLOW)
            with open(fd, "rb") as f:
                if not stat.S_ISREG(os.fstat(fd).st_mode):
                    sys.exit(f"{p!r} is no file")
                data = f.read()
            with open(f"{SCRATCH}/{i}", "wb") as f:
                f.write(data)
        now = next(line.split()[3] for line in open("/proc/self/mounts") if line.split()[1] == SCRATCH)
        run("sync", "-f", SCRATCH)
        # Mounted anew, so that what is read comes from the disk.
        run("umount", SCRATCH)
        run("mount", "-t", "btrfs", "-o", "ro", dev, SCRATCH)
        for i, p in enumerate(names):
            with open(f"{SCRATCH}/{i}", "rb") as f:
                data = f.read()
            files[p] = {"sha256": hashlib.sha256(data).hexdigest(), "size": len(data), "packed": volumes.compressed(f"{SCRATCH}/{i}")}
    finally:
        subprocess.run(["umount", SCRATCH])
    r = {"kernel": [os.uname().release, os.uname().version], "uuid": run("blkid", "-o", "value", "-s", "UUID", of).strip(), "made": how,
         "options": opts[0], "scratch": {"made": made(dev), "options": options(now)}, "files": files}
    with gzip.open(out, "wt", encoding="ascii") as f:
        json.dump(r, f)
    return 0


def csum(dev):
    """The name of a btrfs's checksum, as mkfs.btrfs takes it."""
    return re.search(r"(?m)^csum_type\s+\d+ \((\w+)\)", run("btrfs", "inspect-internal", "dump-super", dev))[1]


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "wanted":
        sys.exit(wanted(*sys.argv[2:]))
    if len(sys.argv) == 7 and sys.argv[1] == "prove":
        sys.exit(prove(load(sys.argv[2]), os.path.normpath(sys.argv[3]), *sys.argv[4:]))
    sys.exit(__doc__)
