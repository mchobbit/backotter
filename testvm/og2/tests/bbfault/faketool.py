#!/usr/bin/env python3
"""A stand-in restic-bko / rustic-bko for og2's S4b unit tests (never a fork binary): a tiny content-
addressed repo with packs, indexes, snapshots and (restic) locks, enough of both tools' command lines
for og2lib/bbfault.py's runner on its FakeEnv's plain directories, and the faults the FakeEnv arms as
marker files (a mount's .og2-fake-room: ENOSPC past ROOM bytes; .og2-fake-fault: EIO on listed files,
dm-flakey error_writes or drop_writes).

  faketool.py --as restic|rustic -r REPO --password-file F [--no-cache] [--no-progress] [--no-lock] CMD ...
    version | --version, init, backup [--tag T] [-q] [--with-atime|--set-atime yes] SRC,
    snapshots --json, restore SNAP:PATH (--target DST | DST), check --read-data,
    forget --keep-last N [--prune], prune, unlock
FAKE_S_PER_MIB (env): seconds slept per MiB read or written (a kill lands mid-way).
"""

import hashlib
import json
import os
import stat
import sys
import time

BLOB = 1 << 20
PACK = 2 << 20
MiB = 1 << 20
CHUNK = 64 << 10                                 # a write's grain: a kill leaves partial files
SLOW = float(os.environ.get("FAKE_S_PER_MIB") or 0)
AS = "restic"
PASSWORD = b""


class Fail(Exception):
    def __init__(self, msg, code=1):
        super().__init__(msg)
        self.code = code


def say(msg):
    print(msg, file=sys.stderr, flush=True)


def marker(path, name):
    """The nearest .og2-fake-NAME at or above PATH's dir: (dir, doc) or (None, None)."""
    d = os.path.dirname(os.path.abspath(path))
    while True:
        p = os.path.join(d, f".og2-fake-{name}")
        if os.path.isfile(p):
            with open(p) as f:
                return d, json.load(f)
        up = os.path.dirname(d)
        if up == d:
            return None, None
        d = up


def used(d):
    n = 0
    for dp, dns, fns in os.walk(d):
        for x in fns:
            if not x.startswith(".og2-"):
                try:
                    n += os.lstat(os.path.join(dp, x)).st_size
                except OSError:
                    pass
    return n


def flakey(path, doc):
    return doc and doc.get("kind") == "flakey" and time.time() - doc.get("t", 0) >= float(doc.get("up", 0))


def wfile(path, data, mode="wb"):
    """Write DATA (bytes), honoring the room and fault markers, slowly under FAKE_S_PER_MIB."""
    d, room = marker(path, "room")
    fd_, fault = marker(path, "fault")
    if fault and flakey(path, fault):
        if fault.get("mode") == "error_writes":
            raise Fail(f"write {path}: input/output error")
        if fault.get("mode") == "drop_writes":
            data = b"\0" * len(data)
    if fault and fault.get("kind") == "error" and fault.get("writes") and \
            (fault.get("all") or os.path.relpath(path, fd_) in fault.get("files", ())):
        raise Fail(f"write {path}: input/output error")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, mode) as f:
        for i in range(0, max(1, len(data)), CHUNK):
            chunk = data[i:i + CHUNK]
            if room is not None and used(d) + len(chunk) - room["base"] > room["room"]:
                left = max(0, room["room"] - (used(d) - room["base"]))
                f.write(chunk[:left])
                raise Fail(f"write {path}: no space left on device")
            f.write(chunk)
            f.flush()
            if SLOW and chunk:
                time.sleep(SLOW * len(chunk) / MiB)


def rfile(path):
    d, fault = marker(path, "fault")
    if fault and fault.get("kind") == "error" and not fault.get("writes") and \
            os.path.relpath(path, d) in fault.get("files", ()):
        raise Fail(f"read {path}: input/output error")
    with open(path, "rb") as f:
        data = f.read()
    if SLOW:
        time.sleep(SLOW * len(data) / MiB)
    return data


def sha(b):
    return hashlib.sha256(b).hexdigest()


class Repo:
    def __init__(self, path):
        self.p = path

    def sub(self, *a):
        return os.path.join(self.p, *a)

    def init(self):
        if os.path.exists(self.sub("config")):
            raise Fail(f"Fatal: create repository at {self.p} failed: config file already exists")
        for d in ("data", "index", "snapshots", "locks", "keys"):
            os.makedirs(self.sub(d), exist_ok=True)
        wfile(self.sub("config"), json.dumps({"id": sha(self.p.encode())}).encode())
        wfile(self.sub("keys", "key"), sha(PASSWORD).encode())

    def need(self):
        if not os.path.isfile(self.sub("config")):
            raise Fail(f"Fatal: repository does not exist: unable to open config file", 10 if AS == "restic" else 1)
        try:
            with open(self.sub("keys", "key")) as f:
                ok = f.read().strip() == sha(PASSWORD)
        except OSError:
            ok = True
        if not ok:
            raise Fail("Fatal: wrong password or no key found" if AS == "restic" else
                       "[ERROR] error opening repository: incorrect password!", 12 if AS == "restic" else 1)

    def lock(self, exclusive):
        if AS != "restic":
            return None
        held = [x for x in os.listdir(self.sub("locks"))] if os.path.isdir(self.sub("locks")) else []
        if held and exclusive:
            raise Fail(f"Fatal: unable to create lock in backend: repository is already locked by PID 4242 on fake "
                       f"by root (UID 0, GID 0)\nlock was created at 2026-12-17 00:00:00 (1m0s ago)\nstorage ID "
                       f"{held[0][:8]}\nthe `unlock` command can be used to remove stale locks", 11)
        lid = sha(f"{os.getpid()}{time.time()}".encode())
        wfile(self.sub("locks", lid), b"{}")
        return lid

    def unlock(self, lid):
        if lid:
            try:
                os.unlink(self.sub("locks", lid))
            except OSError:
                pass

    def index(self, errors=None):
        """{blob: (pack, off, len)}, {pack ids in an index}."""
        blobs, packs = {}, set()
        for n in sorted(os.listdir(self.sub("index"))):
            try:
                doc = json.loads(rfile(self.sub("index", n)))
            except (ValueError, UnicodeDecodeError):
                if errors is None:
                    raise Fail(f"Fatal: load index {n[:8]}: unexpected EOF")
                errors.append(f"error: load index {n[:8]}: unexpected EOF")
                continue
            for pk in doc["packs"]:
                packs.add(pk["id"])
                for b in pk["blobs"]:
                    blobs[b["id"]] = (pk["id"], b["offset"], b["length"])
        return blobs, packs

    def pack_path(self, pid):
        return self.sub("data", pid[:2], pid)

    def snaps(self, errors=None):
        out = []
        for n in sorted(os.listdir(self.sub("snapshots"))):
            try:
                doc = json.loads(rfile(self.sub("snapshots", n)))
                doc["id"] = n
                out.append(doc)
            except (ValueError, UnicodeDecodeError):
                msg = f"Ignoring \"{n}\", could not load snapshot: unexpected EOF"
                (errors.append(f"error: snapshot {n[:8]}: unexpected EOF") if errors is not None else say(msg))
        return sorted(out, key=lambda s: s["time"])

    def blob(self, bid, idx):
        if bid not in idx:
            raise Fail(f"blob {bid[:8]} not found in index")
        pid, off, ln = idx[bid]
        try:
            data = rfile(self.pack_path(pid))
        except FileNotFoundError:
            raise Fail(f"pack {pid[:8]} not found: no such file or directory")
        b = data[off:off + ln]
        if len(b) != ln:
            raise Fail(f"pack {pid[:8]}: unexpected EOF reading blob {bid[:8]}")
        if sha(b) != bid:
            raise Fail(f"blob {bid[:8]}: ciphertext verification failed")
        return b


def backup(repo, src, tag):
    repo.need()
    lid = repo.lock(False)
    idx, _ = repo.index()
    entries, pending, packed, errors = [], [], [], []
    links = {}

    def flush():
        if not pending:
            return
        data = b"".join(b for _, b in pending)
        pid = sha(data + str(time.time()).encode())
        wfile(repo.pack_path(pid), data)
        off = 0
        blobs = []
        for bid, b in pending:
            blobs.append({"id": bid, "offset": off, "length": len(b)})
            idx[bid] = (pid, off, len(b))
            off += len(b)
        packed.append({"id": pid, "blobs": blobs})
        pending.clear()

    for dp, dns, fns in os.walk(src):
        dns[:] = sorted(d for d in dns if not d.startswith(".og2-"))
        for n in sorted(dns) + sorted(x for x in fns if not x.startswith(".og2-")):
            p = os.path.join(dp, n)
            rel = os.path.relpath(p, src)
            st = os.lstat(p)
            e = {"path": rel, "mode": stat.S_IMODE(st.st_mode), "mtime_ns": st.st_mtime_ns}
            if stat.S_ISDIR(st.st_mode):
                e["type"] = "dir"
            elif stat.S_ISLNK(st.st_mode):
                e.update(type="symlink", target=os.readlink(p))
            elif stat.S_ISREG(st.st_mode):
                e["type"] = "file"
                if st.st_nlink > 1 and (st.st_dev, st.st_ino) in links:
                    e["link"] = links[(st.st_dev, st.st_ino)]
                    entries.append(e)
                    continue
                links[(st.st_dev, st.st_ino)] = rel
                try:
                    data = rfile(p)
                except Fail as x:
                    errors.append(f"error: {x}")
                    say(f"error: {x}")
                    continue
                e["size"], e["blobs"] = len(data), []
                for i in range(0, len(data), BLOB):
                    b = data[i:i + BLOB]
                    bid = sha(b)
                    e["blobs"].append(bid)
                    if bid not in idx and bid not in {x for x, _ in pending}:
                        pending.append((bid, b))
                        if sum(len(x) for _, x in pending) >= PACK:
                            flush()
            else:
                continue
            entries.append(e)
    flush()
    if packed:
        wfile(repo.sub("index", sha(json.dumps(packed).encode())), json.dumps({"packs": packed}).encode())
    st = os.lstat(src)
    snap = {"time": time.time(), "tags": [tag] if tag else [], "paths": [src],
            "root": {"mode": stat.S_IMODE(st.st_mode), "mtime_ns": st.st_mtime_ns}, "entries": entries}
    if errors and AS == "rustic":
        repo.unlock(lid)
        raise Fail(f"backup: {len(errors)} source file(s) unreadable")
    wfile(repo.sub("snapshots", sha(json.dumps(snap).encode())), json.dumps(snap).encode())
    repo.unlock(lid)
    if errors:
        raise Fail("Warning: at least one source file could not be read", 3)


def find_snap(repo, spec):
    snaps = repo.snaps()
    if spec == "latest":
        if not snaps:
            raise Fail("Fatal: no snapshot found")
        return snaps[-1]
    for s in snaps:
        if s["id"].startswith(spec):
            return s
    raise Fail(f"Fatal: no matching ID found for prefix \"{spec}\"")


def restore(repo, spec, dst):
    repo.need()
    snapspec = spec.split(":", 1)[0]
    s = find_snap(repo, snapspec)
    idx, _ = repo.index()
    os.makedirs(dst, exist_ok=True)
    dirs = []
    for e in s["entries"]:
        p = os.path.join(dst, e["path"])
        if e["type"] == "dir":
            os.makedirs(p, exist_ok=True)
            dirs.append((p, e))
            continue
        if os.path.lexists(p) and not os.path.isdir(p):
            os.unlink(p)
        if e["type"] == "symlink":
            os.symlink(e["target"], p)
            os.utime(p, ns=(e["mtime_ns"], e["mtime_ns"]), follow_symlinks=False)
            continue
        if e.get("link"):
            os.link(os.path.join(dst, e["link"]), p)
            continue
        wfile(p, b"")
        for b in e["blobs"]:                         # blob by blob: a kill leaves a partial file
            wfile(p, repo.blob(b, idx), "ab")
        os.chmod(p, e["mode"])
        os.utime(p, ns=(e["mtime_ns"], e["mtime_ns"]))
    for p, e in sorted(dirs, key=lambda x: -len(x[0])) + [(dst, s["root"])]:
        os.chmod(p, e["mode"])
        os.utime(p, ns=(e["mtime_ns"], e["mtime_ns"]))


def check(repo):
    repo.need()
    lid = repo.lock(True)
    errors = []
    idx, inidx = repo.index(errors)
    referenced = set()
    for s in repo.snaps(errors):
        for e in s["entries"]:
            for b in e.get("blobs") or ():
                try:
                    repo.blob(b, idx)
                    referenced.add(idx[b][0])
                except Fail as x:
                    errors.append(f"error: snapshot {s['id'][:8]}: {e['path']}: {x}")
    for pid in sorted(inidx):
        if not os.path.isfile(repo.pack_path(pid)):
            errors.append(f"error: pack {pid[:8]}: does not exist")
    orphans = 0
    for dp, dns, fns in os.walk(repo.sub("data")):
        orphans += sum(1 for n in fns if n not in inidx)
    repo.unlock(lid)
    if orphans:
        if AS == "restic":
            print(f"{orphans} additional files were found in the repo, which likely contain duplicate data.")
            print("This is non-critical, you can run `restic prune` to correct this.")
        else:
            print(f"[WARN] {orphans} pack(s) not referenced in index. Can be a parallel backup job. To repair: "
                  f"'rustic repair index'.")
    for x in errors:
        print(x)
    if errors:
        raise Fail("Fatal: repository contains errors")
    print("no errors were found")


def forget(repo, keep, prune_too):
    repo.need()
    lid = repo.lock(True)
    snaps = repo.snaps()
    for s in snaps[:-keep] if keep else snaps:
        os.unlink(repo.sub("snapshots", s["id"]))
    repo.unlock(lid)
    if prune_too:
        prune(repo)


def prune(repo):
    repo.need()
    lid = repo.lock(True)
    idx, _ = repo.index()
    live = {b for s in repo.snaps() for e in s["entries"] for b in e.get("blobs") or ()}
    packs = {}
    for b, (pid, off, ln) in idx.items():
        packs.setdefault(pid, []).append((b, off, ln))
    keep = []
    for pid, bs in sorted(packs.items()):
        if any(b in live for b, _, _ in bs):
            keep.append({"id": pid, "blobs": [{"id": b, "offset": o, "length": n} for b, o, n in bs if b in live]})
    old = sorted(os.listdir(repo.sub("index")))
    wfile(repo.sub("index", sha(json.dumps(keep).encode() + b"p")), json.dumps({"packs": keep}).encode())
    for n in old:
        os.unlink(repo.sub("index", n))
    kept = {k["id"] for k in keep}
    for dp, dns, fns in os.walk(repo.sub("data")):
        for n in fns:
            if n not in kept:
                os.unlink(os.path.join(dp, n))
    repo.unlock(lid)


def main(argv):
    global AS, PASSWORD
    a = list(argv)
    if a[:1] == ["--as"]:
        AS, a = a[1], a[2:]
    repo, rest = None, []
    i = 0
    while i < len(a):
        if a[i] in ("-r", "--repo", "--password-file"):
            if a[i] != "--password-file":
                repo = a[i + 1]
            else:
                with open(a[i + 1], "rb") as f:
                    PASSWORD = f.read()
            i += 2
            continue
        if a[i] in ("--no-cache", "--no-progress", "--no-lock", "-q"):
            i += 1
            continue
        rest.append(a[i])
        i += 1
    if not rest or rest[0] in ("version", "--version"):
        print(f"restic 0.18.1+backotter.2 (fake)" if AS == "restic" else "rustic v0.10.0+backotter.5 (fake)")
        return 0
    cmd, r = rest[0], rest[1:]
    R = Repo(repo)
    try:
        if cmd == "init":
            R.init()
        elif cmd == "backup":
            tag, src, j = None, None, 0
            while j < len(r):
                if r[j] in ("--tag",):
                    tag = r[j + 1]
                    j += 2
                    continue
                if r[j] in ("--set-atime",):
                    j += 2
                    continue
                if not r[j].startswith("-"):
                    src = r[j]
                j += 1
            backup(R, src, tag)
        elif cmd == "snapshots":
            R.need()
            print(json.dumps([{"id": s["id"], "short_id": s["id"][:8], "time": s["time"], "tags": s["tags"],
                               "paths": s["paths"], "tree": s["id"]} for s in R.snaps()]))
        elif cmd == "restore":
            pos = [x for x in r if not x.startswith("-")]
            dst = r[r.index("--target") + 1] if "--target" in r else pos[-1]
            spec = pos[0]
            restore(R, spec, dst)
        elif cmd == "check":
            check(R)
        elif cmd == "forget":
            keep = int(r[r.index("--keep-last") + 1]) if "--keep-last" in r else 0
            forget(R, keep, "--prune" in r)
        elif cmd == "prune":
            prune(R)
        elif cmd == "unlock":
            for n in os.listdir(R.sub("locks")):
                os.unlink(R.sub("locks", n))
        else:
            say(f"unknown command {cmd}")
            return 1
    except Fail as x:
        print(str(x), file=sys.stderr, flush=True)
        return x.code
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
