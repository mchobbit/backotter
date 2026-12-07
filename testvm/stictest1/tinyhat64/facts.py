#!/usr/bin/env python3
"""Facts for tinyhat64's check that fsmeta.py doesn't record:

  facts.py xfs INFO          xfs_info's (or xfs_db's "info") geometry and
                             features, one JSON object (the device's name
                             left out)
  facts.py mkxfs INFO DEV UUID LABEL [BYTES]
                             the mkfs.xfs command line (one word a line) that
                             makes an XFS like INFO's: its block, sector and
                             inode sizes, AG count, log size and every
                             feature, with UUID and LABEL, of INFO's size or
                             BYTES; under mkfs.xfs's minimums (a 300 MiB file
                             system, a 64 MiB log) with its test variables
                             (env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs), as
                             Tiny Hat's persist script makes THDATA and as
                             compare.py's tinyhat_xfs_cmd() and load make them
  facts.py fat ROOT          the FAT attributes (FAT_IOCTL_GET_ATTRIBUTES) of
                             every file and directory below ROOT, JSON
  facts.py fatgeom DEV       a FAT boot sector's geometry, one line
  facts.py view DIR          what an overlay mounted at DIR shows: type, mode,
                             owner, a hash of the contents or the link's
                             target, per path
"""
import fcntl, hashlib, json, os, re, struct, sys

XFS_MIN_FS = 300 << 20
XFS_MIN_LOG = 64 << 20


def geometry(info):
    """xfs_info's KEY=VALUE pairs by section, as "data.bsize", "meta-data.crc"..."""
    out, sec = {}, ""
    for line in info.splitlines():
        m = re.match(r"^([a-z-]+)\s*=", line)
        if m:
            sec, line = m.group(1), line[m.end():]
        for k, v in re.findall(r"([a-z0-9_-]+)=([^\s,]+)", line):
            out.setdefault(f"{sec}.{k}", v)
    out.pop("meta-data.meta-data", None)
    return {k: v for k, v in out.items() if not v.startswith("/dev/")}


def mkxfs(info, dev, uuid, label, size=None):
    g = geometry(info)
    bsize, lbsize = int(g["data.bsize"]), int(g["log.bsize"])
    size = int(size) if size else int(g["data.blocks"]) * bsize
    log = int(g["log.blocks"]) * lbsize
    m = [f"uuid={uuid}"] + [f"{k}={g['meta-data.' + k]}" for k in
                            ("crc", "finobt", "rmapbt", "reflink", "bigtime", "inobtcount", "metadir")
                            if "meta-data." + k in g]
    i = [f"size={g['meta-data.isize']}"] + [f"{k}={g['meta-data.' + k]}" for k in ("sparse", "nrext64", "exchange")
                                            if "meta-data." + k in g]
    n = [f"parent={g['naming.parent']}"] if "naming.parent" in g else []
    cmd = (["mkfs.xfs", "-q", "-f", "-m", ",".join(m), "-i", ",".join(i)] + (["-n", ",".join(n)] if n else [])
           + ["-b", f"size={bsize}", "-s", f"size={g['meta-data.sectsz']}",
              "-d", f"agcount={g['meta-data.agcount']},size={size}", "-l", f"size={log}", "-L", label, dev])
    if size < XFS_MIN_FS or log < XFS_MIN_LOG:
        cmd = ["env", "TEST_DIR=1", "TEST_DEV=1", "QA_CHECK_FS=xfs"] + cmd
    return cmd


def main(cmd, *a):
    if cmd == "xfs":
        print(json.dumps(geometry(open(a[0]).read()), sort_keys=True))
    elif cmd == "mkxfs":
        print("\n".join(mkxfs(open(a[0]).read(), *a[1:])))
    elif cmd == "fat":
        res = {}
        for dp, dns, fns in os.walk(a[0]):
            for p in [dp] + [os.path.join(dp, n) for n in fns]:
                fd = os.open(p, os.O_RDONLY | os.O_NOFOLLOW)
                res[os.path.relpath(p, a[0])] = struct.unpack("I", fcntl.ioctl(fd, 0x80047210, b"\0" * 4))[0]
                os.close(fd)
        print(json.dumps(res, sort_keys=True))
    elif cmd == "fatgeom":
        b = open(a[0], "rb").read(512)
        bps, spc, res, nf, roots = struct.unpack_from("<HBHBH", b, 11)
        fat16 = struct.unpack_from("<H", b, 22)[0] != 0
        print(f"FAT{'16' if fat16 else '32'} bps={bps} spc={spc} nfats={nf} reserved={res} rootents={roots}")
    elif cmd == "view":
        res = {}
        for dp, dns, fns in os.walk(a[0]):
            for n in dns + fns:
                p = os.path.join(dp, n)
                st = os.lstat(p)
                what = ""
                if os.path.islink(p): what = os.readlink(p)
                elif os.path.isfile(p):
                    with open(p, "rb") as f: what = hashlib.sha256(f.read()).hexdigest()
                res[os.path.relpath(p, a[0])] = [oct(st.st_mode), st.st_uid, st.st_gid, what]
        print(json.dumps(res, sort_keys=True))
    else:
        sys.exit(__doc__)


main(*sys.argv[1:]) if len(sys.argv) >= 3 else sys.exit(__doc__)
