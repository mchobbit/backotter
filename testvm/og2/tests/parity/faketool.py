#!/usr/bin/env python3
"""A stand-in restic-bko / rustic-bko for og2's P8/P9 unit tests (never a fork binary): enough of
their command lines for og2lib/parity.py's runner, on parity.FakeLayer's stand-in filesystems.

  faketool.py --as restic|rustic [-r REPO] [--password-file F] [--no-cache ...] SUBCOMMAND ...
    version | --version          one line
    init                         REPO/{data,trees,snapshots}
    backup [flags] SRC           SRC copied into REPO/data/ID (modes, ns mtimes, links, FIFOs kept; its
                                 xattrs from trees.FakeXattrs' table), its tree blobs (restic's node
                                 JSON) in REPO/trees, the snapshot in REPO/snapshots
    snapshots --json latest      [{"tree": ROOT, ...}]
    cat blob ID                  the tree blob
    restore [flags] latest:PATH (--target DST | DST)
                                 the snapshot's PATH copied onto DST, its xattrs into DST's table
"""

import base64
import datetime
import hashlib
import json
import os
import stat
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), "og2lib"))
import trees as T  # noqa: E402

FLAGS_WITH_VALUE = ("-r", "--repo", "--password-file", "--set-atime", "--target")
GO_DIR, GO_LINK, GO_PIPE = 1 << 31, 1 << 27, 1 << 25


def rfc3339(ns):
    s, frac = divmod(ns, T.NS)
    dt = datetime.datetime(1970, 1, 1) + datetime.timedelta(seconds=s)
    return f"{dt:%Y-%m-%dT%H:%M:%S}.{frac:09d}Z"


def go_mode(st):
    m = stat.S_IMODE(st.st_mode) & 0o777
    m |= (1 << 23 if st.st_mode & 0o4000 else 0) | (1 << 22 if st.st_mode & 0o2000 else 0) \
        | (1 << 20 if st.st_mode & 0o1000 else 0)
    if stat.S_ISDIR(st.st_mode):
        m |= GO_DIR
    elif stat.S_ISLNK(st.st_mode):
        m |= GO_LINK
    elif stat.S_ISFIFO(st.st_mode):
        m |= GO_PIPE
    return m


def copy_tree(src, dst):
    """SRC's tree onto DST (made, or merged into): files, dirs, symlinks, FIFOs, hard links; then
    modes and ns times, deepest first, DST itself last."""
    os.makedirs(dst, exist_ok=True)
    seen, made = {}, []
    for dp, dns, fns in os.walk(src):
        rel = os.path.relpath(dp, src)
        for n in sorted(dns + fns):
            s = os.path.join(dp, n)
            d = os.path.normpath(os.path.join(dst, rel, n))
            st = os.lstat(s)
            if stat.S_ISDIR(st.st_mode):
                os.makedirs(d, exist_ok=True)
            elif stat.S_ISLNK(st.st_mode):
                os.symlink(os.readlink(s), d)
            elif stat.S_ISFIFO(st.st_mode):
                os.mkfifo(d)
            elif stat.S_ISREG(st.st_mode):
                if st.st_nlink > 1 and (st.st_dev, st.st_ino) in seen:
                    os.link(seen[(st.st_dev, st.st_ino)], d)
                    continue
                seen[(st.st_dev, st.st_ino)] = d
                with open(s, "rb") as fi, open(d, "wb") as fo:
                    while True:
                        c = fi.read(1 << 20)
                        if not c:
                            break
                        fo.write(c)
            made.append((d, st))
    made.append((dst, os.lstat(src)))
    for d, st in sorted(made, key=lambda x: -len(x[0])):
        if not stat.S_ISLNK(st.st_mode):
            os.chmod(d, stat.S_IMODE(st.st_mode))
        os.utime(d, ns=(st.st_atime_ns, st.st_mtime_ns), follow_symlinks=False)


def node(path, name, xattrs):
    st = os.lstat(path)
    kind = ("dir" if stat.S_ISDIR(st.st_mode) else "symlink" if stat.S_ISLNK(st.st_mode)
            else "fifo" if stat.S_ISFIFO(st.st_mode) else "file")
    n = {"name": name, "type": kind, "mode": go_mode(st), "mtime": rfc3339(st.st_mtime_ns),
         "atime": rfc3339(st.st_mtime_ns), "uid": st.st_uid, "gid": st.st_gid, "inode": st.st_ino,
         "links": st.st_nlink}
    if kind == "file":
        n["size"] = st.st_size
        with open(path, "rb") as f:
            n["content"] = [hashlib.sha256(f.read()).hexdigest()]
    if kind == "symlink":
        n["linktarget"] = os.readlink(path)
    if xattrs:
        n["extended_attributes"] = [{"name": k, "value": base64.b64encode(bytes.fromhex(v)).decode()}
                                    for k, v in sorted(xattrs.items())]
    return n


def store(repo, obj):
    text = json.dumps(obj, sort_keys=True)
    tid = hashlib.sha256(text.encode()).hexdigest()
    with open(os.path.join(repo, "trees", tid), "w", encoding="utf-8") as f:
        f.write(text)
    return tid


def build(repo, path, rel, table):
    """The tree blob of dir PATH (REL under the source): its ID."""
    nodes = []
    for n in sorted(os.listdir(path)):
        p = os.path.join(path, n)
        r = os.path.normpath(os.path.join(rel, n))
        nd = node(p, n, table.get(r))
        if nd["type"] == "dir":
            nd["subtree"] = build(repo, p, r, table)
        nodes.append(nd)
    return store(repo, {"nodes": nodes})


def parse(argv):
    opts, pos = {}, []
    i = 0
    while i < len(argv):
        a = argv[i]
        if a in FLAGS_WITH_VALUE:
            opts[a] = argv[i + 1]
            i += 2
            continue
        if a.startswith("-") and a not in ("--version",):
            opts[a] = True
        else:
            pos.append(a)
        i += 1
    return opts, pos


def main(argv):
    me = "restic-bko"
    if argv[:1] == ["--as"]:
        me = {"restic": "restic-bko", "rustic": "rustic-bko"}[argv[1]]
        argv = argv[2:]
    opts, pos = parse(argv)
    if "--version" in argv or pos[:1] == ["version"]:
        print(f"{me}.fake 0.0.0+og2fake")
        return 0
    repo = opts.get("-r") or opts.get("--repo")
    pw = opts.get("--password-file")
    if not repo or not pw or not os.path.isfile(pw):
        print(f"{me}.fake: -r REPO and --password-file FILE needed", file=sys.stderr)
        return 1
    cmd = pos[0] if pos else None
    if cmd == "init":
        for d in ("data", "trees", "snapshots"):
            os.makedirs(os.path.join(repo, d), exist_ok=True)
        return 0
    if not os.path.isdir(os.path.join(repo, "snapshots")):
        print(f"{me}.fake: {repo}: no repository", file=sys.stderr)
        return 1
    if cmd == "backup":
        src = os.path.abspath(pos[-1])
        sid = hashlib.sha256(f"{src}:{time.time_ns()}".encode()).hexdigest()[:16]
        copy_tree(src, os.path.join(repo, "data", sid))
        table = T.FakeXattrs(src).load()
        with open(os.path.join(repo, "data", sid + ".xattrs.json"), "w", encoding="utf-8") as f:
            json.dump(table, f)
        tid = build(repo, src, ".", table)
        me_node = node(src, os.path.basename(src), table.get("."))
        me_node["subtree"] = tid
        comps = [c for c in src.split("/") if c]
        cur = me_node
        for k in range(len(comps) - 1, 0, -1):          # the parents, bare as restic stores them
            parent = "/" + "/".join(comps[:k])
            pn = node(parent, comps[k - 1], None)
            pn["subtree"] = store(repo, {"nodes": [cur]})
            cur = pn
        root = store(repo, {"nodes": [cur]})
        with open(os.path.join(repo, "snapshots", sid), "w", encoding="utf-8") as f:
            json.dump({"id": sid, "tree": root, "paths": [src], "time": time.time_ns(), "data": sid}, f)
        return 0
    snaps = []
    for n in os.listdir(os.path.join(repo, "snapshots")):
        with open(os.path.join(repo, "snapshots", n), encoding="utf-8") as f:
            snaps.append(json.load(f))
    snaps.sort(key=lambda s: s["time"])
    if cmd == "snapshots":
        print(json.dumps(snaps[-1:]))
        return 0
    if cmd == "cat" and pos[1:2] == ["blob"]:
        try:
            with open(os.path.join(repo, "trees", pos[2]), encoding="utf-8") as f:
                sys.stdout.write(f.read())
            return 0
        except OSError:
            print(f"{me}.fake: no blob {pos[2]}", file=sys.stderr)
            return 1
    if cmd == "restore":
        spec = pos[1]
        dst = opts.get("--target") or pos[-1]
        snap = snaps[-1]
        sub = spec.split(":", 1)[1] if ":" in spec else snap["paths"][0]
        rel = os.path.relpath(sub, snap["paths"][0])
        data = os.path.normpath(os.path.join(repo, "data", snap["data"], rel))
        copy_tree(data, dst)
        with open(os.path.join(repo, "data", snap["data"] + ".xattrs.json"), encoding="utf-8") as f:
            table = json.load(f)
        out = {}
        for p, xs in table.items():
            r = os.path.normpath(os.path.relpath(p, rel)) if rel != "." else p
            if not r.startswith(".."):
                out[r] = xs
        T.FakeXattrs(dst).save(out)
        return 0
    print(f"{me}.fake: {cmd}: not faked", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
