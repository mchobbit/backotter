#!/usr/bin/env python3
"""Facts for kdelinux's check that fsmeta.py doesn't record:

  facts.py super DEV         the btrfs superblock's features, checksum, node
                             and sector size (btrfs inspect-internal
                             dump-super), one JSON line
  facts.py subvols ROOT      every btrfs subvolume below ROOT: "PATH ro|rw",
                             sorted (its root is inode 256 on a btrfs;
                             BTRFS_IOC_SUBVOL_GETFLAGS's read-only bit)
  facts.py placeholders ROOT every directory below ROOT that is btrfs's
                             placeholder for a nested subvolume inside a
                             snapshot (inode 2): new_simple_dir() makes it in
                             memory with the current time, so its times are
                             when it was looked up
  facts.py fat ROOT          the FAT attributes (FAT_IOCTL_GET_ATTRIBUTES) of
                             every file and directory below ROOT, JSON
  facts.py view DIR          what an overlay mounted at DIR shows: type, mode,
                             owner, a hash of the contents or the link's
                             target, per path
"""
import ctypes, fcntl, hashlib, json, os, re, struct, subprocess, sys

libc = ctypes.CDLL(None, use_errno=True)


def on_btrfs(p):
    buf = ctypes.create_string_buffer(256)   # struct statfs; f_type (a long) first
    return libc.statfs(os.fsencode(p), buf) == 0 and struct.unpack_from("l", buf, 0)[0] & 0xffffffff == 0x9123683E


def dirs_by_inode(root, ino):
    for dp, dns, fns in os.walk(root):
        for n in dns:
            p = os.path.join(dp, n)
            st = os.lstat(p)
            if st.st_ino == ino and not os.path.islink(p) and on_btrfs(p):
                yield p


def main(cmd, arg):
    if cmd == "super":
        out = subprocess.run(["btrfs", "inspect-internal", "dump-super", arg], capture_output=True, text=True).stdout
        def num(k):
            m = re.search(r"^" + k + r"\s+(0x[0-9a-fA-F]+|[0-9]+)", out, re.M)
            return int(m[1], 0) if m else None
        m = re.search(r"^csum_type\s+\S+\s+\((\S+)\)", out, re.M)
        print(json.dumps({"incompat": num("incompat_flags"), "compat_ro": num("compat_ro_flags"), "csum": m and m[1],
                          "nodesize": num("nodesize"), "sectorsize": num("sectorsize")}))
    elif cmd == "subvols":
        for p in sorted(dirs_by_inode(arg, 256)):
            fd = os.open(p, os.O_RDONLY | os.O_DIRECTORY)
            f = struct.unpack("Q", fcntl.ioctl(fd, 0x80089419, b"\0" * 8))[0]
            os.close(fd)
            print(os.path.relpath(p, arg), "ro" if f & 2 else "rw")
    elif cmd == "placeholders":
        for p in sorted(dirs_by_inode(arg, 2)):
            print(os.path.relpath(p, arg))
    elif cmd == "fat":
        res = {}
        for dp, dns, fns in os.walk(arg):
            for p in [dp] + [os.path.join(dp, n) for n in fns]:
                fd = os.open(p, os.O_RDONLY | os.O_NOFOLLOW)
                res[os.path.relpath(p, arg)] = struct.unpack("I", fcntl.ioctl(fd, 0x80047210, b"\0" * 4))[0]
                os.close(fd)
        print(json.dumps(res, sort_keys=True))
    elif cmd == "view":
        res = {}
        for dp, dns, fns in os.walk(arg):
            for n in dns + fns:
                p = os.path.join(dp, n)
                st = os.lstat(p)
                what = ""
                if os.path.islink(p): what = os.readlink(p)
                elif os.path.isfile(p):
                    with open(p, "rb") as f: what = hashlib.sha256(f.read()).hexdigest()
                res[os.path.relpath(p, arg)] = [oct(st.st_mode), st.st_uid, st.st_gid, what]
        print(json.dumps(res, sort_keys=True))
    else:
        sys.exit(__doc__)


main(*sys.argv[1:3]) if len(sys.argv) == 3 else sys.exit(__doc__)
