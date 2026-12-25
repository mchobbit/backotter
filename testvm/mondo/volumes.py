#!/usr/bin/env python3
"""What fsmeta's record of a system's tree can't show of its disks: btrfs's subvolumes,
the files that no mount shows, what is compressed, what lies below the mount points, and
what GRUB noted for itself.

  volumes.py TREE OUT.json.gz     TREE is the system, mounted by `rescuer.sh mount`

Runs in the rescue system as root, beside fsmeta.py, and only reads.  OUT has

  mounts   place in the tree -> the file system's type, and the subvolume it shows
           ("" is the top of the file system, null that it isn't btrfs)
  btrfs    for each btrfs, by the first place in the tree where it is mounted:
             uuid         its id
             default      the path of its default subvolume, from the top
             subvolumes   path -> id, readonly, snapshot_of (the path of what it is a
                          snapshot of, "?" if that is gone, null if it is none), and
                          place: where the tree shows it, null if nowhere
             files        fsmeta's record of what the tree doesn't show, by the paths
                          from the top; "." is the top itself
  packed   the files of the tree that btrfs keeps compressed, or a part of them, by
           fsmeta's names.  (Their blocks don't show it: btrfs counts them unpacked)
  beneath  mount point -> the names that lie below it, in the file system above
  grubenv  files: the text of each boot/grub*/grubenv, by its name;  blocks: for each
           btrfs, by the same place as above, the text of the block that GRUB 2.14 keeps
           in its first MiB, where no file is, or null
"""
import fcntl
import gzip
import importlib.util
import json
import os
import re
import stat
import struct
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TOP, PLAIN = "/mnt/btrfs-top", "/mnt/plain"
ROOT_INODE = 256        # of every subvolume
# linux/fiemap.h: the request, how many pieces of a file are looked at, and the flag of
# one that is compressed.
FS_IOC_FIEMAP, PIECES, ENCODED = 0xC020660B, 64, 0x8
# GRUB's grubenv, and its block in a btrfs: sector 512, as grubenv's env_block=512+1 says.
GRUBENV = "boot/grub/grubenv", "boot/grub2/grubenv"
ENV_AT, ENV_SIZE, ENV_SIGN = 512 * 512, 512, b"# GRUB Environment Block\n"


def run(*cmd):
    return subprocess.run(cmd, check=True, stdout=subprocess.PIPE, text=True, errors="surrogateescape").stdout


def mounts(tree):
    """[place, device, type, what of it is shown], for TREE and what is mounted below it."""
    out = []
    for line in open("/proc/self/mountinfo", errors="surrogateescape"):
        left, _, right = line.rstrip("\n").partition(" - ")
        root, at = (re.sub(r"\\([0-7]{3})", lambda m: chr(int(m[1], 8)), x) for x in left.split()[3:5])
        if at == tree or at.startswith(tree + "/"):
            out.append([at[len(tree):] or "/", right.split()[1], right.split()[0], root.strip("/")])
    return sorted(out)


def subvolumes(top):
    """Path from the top -> what btrfs says of it; and the default one's path."""
    out, by_uuid = {}, {}
    readonly = {line.split()[1] for line in run("btrfs", "subvolume", "list", "-r", top).splitlines()}
    for line in run("btrfs", "subvolume", "list", "-qu", top).splitlines():
        m = re.fullmatch(r"ID (\d+) gen \d+ top level \d+ parent_uuid (\S+)\s+uuid (\S+)\s+path (.*)", line)
        if not m:
            sys.exit(f"btrfs subvolume list: {line!r}")
        out[m[4]] = {"id": int(m[1]), "readonly": m[1] in readonly, "snapshot_of": None if m[2] == "-" else m[2]}
        by_uuid[m[3]] = m[4]
    for v in out.values():
        if v["snapshot_of"]:
            v["snapshot_of"] = by_uuid.get(v["snapshot_of"], "?")
    n = run("btrfs", "subvolume", "get-default", top).split()[1]
    return out, "" if n == "5" else next(p for p, v in out.items() if str(v["id"]) == n)


def shown(tree, places, path, number):
    """Where the tree shows the subvolume PATH, whose id is NUMBER, or None.  PLACES are
    the mounts of its file system.  Another mount can hide it: so the id is asked for."""
    for at, _, _, root in places:
        if path == root or not root or path.startswith(root + "/"):
            place = "/" + f"{at}/{path[len(root):].lstrip('/')}".strip("/")
            real = os.path.normpath(tree + place)
            if os.path.isdir(real) and not os.path.islink(real) and os.stat(real).st_ino == ROOT_INODE and \
                    run("btrfs", "inspect-internal", "rootid", real).strip() == str(number):
                return place
    return None


def compressed(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    try:
        got = bytearray(struct.pack("=QQLLLL", 0, 2**64 - 1, 0, 0, PIECES, 0) + bytes(56 * PIECES))
        fcntl.ioctl(fd, FS_IOC_FIEMAP, got)
        return any(struct.unpack_from("=L", got, 32 + 56 * i + 40)[0] & ENCODED for i in range(struct.unpack_from("=L", got, 20)[0]))
    finally:
        os.close(fd)


def packed(tree, on):
    """The compressed files of the tree; ON tells whether a directory is on btrfs."""
    out = []
    for d, _, names in os.walk(os.fsencode(tree)):
        if not on(d):
            continue
        for n in names:
            p = os.path.join(d, n)
            if stat.S_ISREG(os.lstat(p).st_mode) and compressed(p):
                out.append(os.fsdecode(os.path.relpath(p, os.fsencode(tree))))
    return sorted(out)


def env_block(dev):
    with open(dev, "rb") as f:
        f.seek(ENV_AT)
        text = f.read(ENV_SIZE)
    return text.decode("latin-1") if text.startswith(ENV_SIGN) else None


def env_files(tree):
    out = {}
    for name in GRUBENV:
        p = os.path.join(tree, name)
        if os.path.islink(p):
            out[name] = "a link to " + os.readlink(p)
        elif os.path.exists(p):
            with open(p, "rb") as f:
                out[name] = f.read(1 << 16).decode("latin-1")
    return out


def main(tree, out):
    spec = importlib.util.spec_from_file_location("fsmeta", f"{HERE}/fsmeta.py")
    fsmeta = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(fsmeta)
    all_ = mounts(tree)
    r = {"mounts": {at: {"type": t, "subvolume": root if t == "btrfs" else None} for at, _, t, root in all_}, "btrfs": {}, "beneath": {},
         "grubenv": {"files": env_files(tree), "blocks": {}}}
    kinds = {}      # a directory's device number -> whether it is on btrfs

    def on(d):
        n = os.lstat(d).st_dev
        if n not in kinds:
            kinds[n] = fsmeta.statfs_type(d) == fsmeta.BTRFS_SUPER_MAGIC
        return kinds[n]
    r["packed"] = packed(tree, on) if any(t == "btrfs" for _, _, t, _ in all_) else []
    os.makedirs(TOP, exist_ok=True)
    os.makedirs(PLAIN, exist_ok=True)
    for dev in dict.fromkeys(d for _, d, t, _ in all_ if t == "btrfs"):
        places = [m for m in all_ if m[1] == dev]
        r["grubenv"]["blocks"][places[0][0]] = env_block(dev)
        run("mount", "-o", "ro,subvolid=5", dev, TOP)
        try:
            subs, default = subvolumes(TOP)
            for path, v in subs.items():
                v["place"] = shown(tree, places, path, v["id"])
            files = {}
            if all(root for *_, root in places):      # else the tree shows all there is
                files = fsmeta.record(TOP, [p for p, v in subs.items() if v["place"]])
            r["btrfs"][places[0][0]] = {"uuid": run("blkid", "-o", "value", "-s", "UUID", dev).strip(), "default": default, "subvolumes": subs, "files": files}
        finally:
            run("umount", TOP)
    for at, *_ in all_:
        above = max((m[0] for m in all_ if m[0] != at and at.startswith(m[0].rstrip("/") + "/")), key=len, default=None)
        if above:
            run("mount", "--bind", os.path.normpath(tree + above), PLAIN)       # without what is mounted below
            try:
                below = PLAIN + "/" + at[len(above):].lstrip("/")
                r["beneath"][at] = sorted(os.path.relpath(os.path.join(d, n), below) for d, dirs, names in os.walk(below) for n in dirs + names)
            finally:
                run("umount", PLAIN)
    with gzip.open(out, "wt", encoding="ascii") as f:
        json.dump(r, f)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(os.path.normpath(sys.argv[1]), sys.argv[2])
