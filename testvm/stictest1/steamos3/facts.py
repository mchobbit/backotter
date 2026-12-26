#!/usr/bin/env python3
"""Facts for steamos3's check that fsmeta.py doesn't record:

  facts.py super DEV     the btrfs superblock's features, checksum, node and
                         sector size (btrfs inspect-internal dump-super), one
                         JSON line
  facts.py ext DEV       an ext4's features, inode and block size, hash and
                         character encoding (tune2fs -l), one JSON line
  facts.py casefold DIR  every directory below DIR: whether it has +F, and
                         for each name in it with letters whether the name in
                         the other case is found there too, JSON
  facts.py used DIR      the bytes a btrfs's data takes on disk (btrfs
                         filesystem df) and the sizes its files add up to
  facts.py view DIR      what an overlay mounted at DIR shows: type, mode,
                         owner, a hash of the contents or the link's target,
                         per path
"""
import fcntl, hashlib, json, os, re, stat, struct, subprocess, sys

FS_IOC_GETFLAGS, FS_CASEFOLD_FL = 0x80086601, 0x40000000


def run(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True, errors="replace").stdout


def casefolded(d):
    fd = os.open(d, os.O_RDONLY | os.O_DIRECTORY | os.O_NOATIME)
    try:
        return bool(struct.unpack("I", fcntl.ioctl(fd, FS_IOC_GETFLAGS, b"\0" * 8)[:4])[0] & FS_CASEFOLD_FL)
    finally:
        os.close(fd)


def main(cmd, arg):
    if cmd == "super":
        out = run("btrfs", "inspect-internal", "dump-super", arg)
        def num(k):
            m = re.search(r"^" + k + r"\s+(0x[0-9a-fA-F]+|[0-9]+)", out, re.M)
            return int(m[1], 0) if m else None
        m = re.search(r"^csum_type\s+\S+\s+\((\S+)\)", out, re.M)
        res = {"incompat": num("incompat_flags"), "compat_ro": num("compat_ro_flags"), "csum": m and m[1],
               "nodesize": num("nodesize"), "sectorsize": num("sectorsize")}
    elif cmd == "ext":
        kv = dict(re.findall(r"^([^:\n]+):\s+(.*?)\s*$", run("tune2fs", "-l", arg), re.M))
        # (needs_recovery and orphan_present: it is mounted.)
        res = {"features": sorted(set(kv.get("Filesystem features", "").split()) - {"needs_recovery", "orphan_present"})}
        for k in ("Inode size", "Block size", "Default directory hash", "Character encoding", "Default mount options"):
            res[k] = kv.get(k)
    elif cmd == "casefold":
        res = {}
        for dp, dns, fns in os.walk(arg):
            names = {}
            for n in sorted(dns + fns):
                other = n.swapcase()
                if other != n and other not in dns + fns:
                    names[n] = os.path.lexists(os.path.join(dp, other))
            res[os.path.relpath(dp, arg)] = [casefolded(dp), names]
    elif cmd == "used":
        m = re.search(r"^Data, \S+: total=(\d+), used=(\d+)", run("btrfs", "filesystem", "df", "-b", arg), re.M)
        dev, size = os.lstat(arg).st_dev, 0
        for dp, dns, fns in os.walk(arg):
            dns[:] = [d for d in dns if os.lstat(os.path.join(dp, d)).st_dev == dev]
            for n in fns:
                st = os.lstat(os.path.join(dp, n))
                if stat.S_ISREG(st.st_mode) and st.st_dev == dev:
                    size += min(st.st_size, st.st_blocks * 512)     # (a hole takes nothing)
        res = {"data": m and int(m[2]), "apparent": size}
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
    else:
        sys.exit(__doc__)
    print(json.dumps(res, sort_keys=True))


main(*sys.argv[1:3]) if len(sys.argv) == 3 else sys.exit(__doc__)
