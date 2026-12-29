"""OG2-6 (S3 `[bb]`): s3caps.py's units and generator, listings.py's oracles on sample outputs,
guestrt.py's job on a stand-in layer (no guest, no host: the layer renders listings from the tree
and runs the tools as stand-ins), the three S3 wrapper plants found, their fork items and PROMPT.md,
regress/replay routing, og2-plant's per-OS coverage, the shell scripts' syntax, `og2 dispatch --dry`."""

import io
import itertools
import json
import os
import re
import shlex
import subprocess
import sys
import unittest
from unittest import mock

import og2test
from og2lib import findings as F
from og2lib import forkitem as FI
from og2lib import guard as G
from og2lib import guestrt as GR
from og2lib import hostrun as HR
from og2lib import jobs as J
from og2lib import listings as LS
from og2lib import parity as P
from og2lib import plants as PL
from og2lib import props as PR
from og2lib import regress as RG
from og2lib import rm as RM
from og2lib import s3caps as C
from og2lib import sig as S
from og2lib import file_sha256, read_json, read_jsonl

OG2 = og2test.OG2_DIR
PLANTS = {"s3-freebsd-extattr": "freebsd15", "s3-omnios-acl": "omnios60", "s3-linux-acl": "linux-f2fs"}
FAKE_VERSIONS = "restic-bko.fake 0.0.0+og2fake\nrustic-bko.fake 0.0.0+og2fake\n"


def read(p):
    with open(p, encoding="utf-8") as f:
        return f.read()


# --- a stand-in guest: listings rendered from the tree ---------------------------------------------------

STAT_TYPE = {"dir": "directory", "file": "regular file", "symlink": "symbolic link", "fifo": "fifo",
             "chr": "character special file", "blk": "block special file"}


def render_listing(tree):
    """inner.sh's listing of TREE as planted (bytes), every value as asked."""
    es = tree["entries"]
    byp = {e["path"]: e for e in es}
    links = {}
    for e in es:
        if e["kind"] == "hardlink":
            links[e["to"]] = links.get(e["to"], 1) + 1
    os_ = tree.get("os")
    out = []
    for e in sorted(es, key=lambda e: b"./" + bytes.fromhex(e["path"])):
        m = byp[e["to"]] if e["kind"] == "hardlink" else e
        p = bytes.fromhex(e["path"])
        t = m["kind"]
        n = links.get(m["path"], 1) if t == "file" else 1
        rdev = ",".join(str(x) for x in m.get("rdev") or (0, 0))
        out.append(b"P ./" + p)
        out.append(f"S {STAT_TYPE[t]}|{m.get('uid', 0)}|{m.get('gid', 0)}|{m.get('mode', 0o777):o}|{n}|"
                   f"{m.get('size', 0)}|{rdev}|{m.get('atime_ns')}|{m.get('mtime_ns')}".encode())
        if t == "symlink":
            out.append(b"L " + bytes.fromhex(m["to"]))
        if t == "file":
            out.append(f"H {m.get('fill', 0):064x}".encode())
        if m.get("flags") and t != "symlink":
            if os_ == "illumos":
                out.append(("F {" + ",".join(m["flags"]) + "}").encode())
            elif m.get("flagbits") is not None:
                out.append(f"F 0x{m['flagbits']:x}".encode())
            else:
                out.append(("F " + "".join(m["flags"])).encode())
        for a in m.get("acl") or ():
            out.append(f"A {a}".encode())
        for a in m.get("dacl") or ():
            out.append((f"A default:{a}" if os_ == "linux" else f"D {a}").encode())
        for k, v in sorted((m.get("xattrs") or {}).items()):
            out.append(f"X {k}=0x{v}".encode("utf-8", "surrogateescape") if v else f"X {k}".encode())
    return b"\n".join(out) + b"\n"


def render_nodes(tree):
    out = []
    for e in sorted(tree["entries"], key=lambda e: e["path"]):
        p = bytes.fromhex(e["path"]).decode("utf-8", "surrogateescape")
        out.append(f"{p}\tgid={e.get('gid', 0)}\tmode={e.get('mode', 0)}\tmtime=\"{e.get('mtime_ns')}\"\t"
                   f"type=\"{e['kind']}\"\tuid={e.get('uid', 0)}")
    return "\n".join(out) + "\n"


UNREAD_NODES = 'a\ttype="file"\n"unread"\ttree=' + "c" * 64 + "\trepo=/root/og2/repos/r1\n"


class FakeLayer:
    """No guest, no port, no mkfs, no go: each direction's out/ made from the tree; the restore runs
    the restorer (a wrapper plant's wrapper, made back over for this machine, or the stand-in tool),
    which copies the source's listing to DEST.og2-fake.list (the wrapper then edits it)."""

    def __init__(self, status=0, inner_rc=0, mkfs_why=None, runner_rc=0, unread=()):
        self.status, self.inner_rc, self.mkfs_why, self.runner_rc = status, inner_rc, mkfs_why, runner_rc
        self.unread = unread                 # rt_nodes steps that fail, their listing cut after its first name
        self.runs, self.released = [], 0

    def claim_port(self):
        def rel():
            self.released += 1
        return 3601, rel

    def mkfs(self, fs, path, size):
        if not self.mkfs_why:
            with open(path, "wb") as f:
                f.truncate(1024)
        return self.mkfs_why

    def build_planter(self, out, goos):
        return "no go here"

    def tool(self, env, t, jobdir):
        p, real = env[t.upper()], env[f"{t.upper()}_REAL"]
        if not real:
            return p
        w = os.path.join(jobdir, f"{t}-bko")
        with open(w, "w") as f:
            f.write(read(p).replace(f"/root/og2/{t}-bko.real", shlex.quote(real)))
        os.chmod(w, 0o755)
        return w

    def run(self, guest, port, jobdir, keep, timeout):
        env = GR.read_env(os.path.join(jobdir, "rt.env"))
        tree = read_json(os.path.join(jobdir, "tree.json"))
        assert env["GUEST_VM"] == guest and 3600 <= port <= 3619
        for f in ("RESTIC", "RUSTIC", "PLANTER", "INNER", "RT_COMMON"):
            assert os.path.isabs(env[f]) and os.path.isfile(env[f]), (f, env[f])
        self.runs.append((guest, env["DIRECTIONS"], dict(env)))
        for d in env["DIRECTIONS"].split():
            b, r = d.split("-")
            dd = os.path.join(jobdir, d)
            od = os.path.join(dd, "out")
            os.makedirs(od, exist_ok=True)
            with open(os.path.join(dd, "status"), "w") as f:
                f.write(f"{self.status}\n")
            if self.status:
                continue
            with open(os.path.join(od, "inner.rc"), "w") as f:
                f.write(f"{self.inner_rc}\n")
            if self.inner_rc:
                with open(os.path.join(od, "inner.log"), "w") as f:
                    f.write("not-covered: mount -t f2fs /dev/vdb (no kernel support in this guest?)\n"
                            if self.inner_rc == 4 else "og2-s3: listing the source failed\n")
                continue
            with open(os.path.join(od, "versions.txt"), "w") as f:
                f.write(FAKE_VERSIONS)
            with open(os.path.join(od, "prep.txt"), "w") as f:
                f.write("BASE=/og2s3 ATIME=yes PREP=x FS=x\n")
            with open(os.path.join(od, "plant.json"), "w") as f:
                json.dump({"planted": len(tree["entries"]), "not_covered": [{"i": 0, "path": "", "what": "flags schg",
                                                                             "why": "EPERM"}], "fails": []}, f)
            src = os.path.join(od, "src.list")
            with open(src, "wb") as f:
                f.write(render_listing(tree))
            dst = os.path.join(dd, "dst")
            rr = subprocess.run(["sh", self.tool(env, r, dd), "--no-progress", "-r", "/root/og2/repos/r1", "restore",
                                 "latest:/og2s3/src", dst], env=dict(os.environ, OG2_FAKE_SRC_LIST=src),
                                capture_output=True)
            assert rr.returncode == 0, rr.stderr[-500:]
            with open(dst + ".og2-fake.list", "rb") as f, open(os.path.join(od, "dst.list"), "wb") as g:
                g.write(f.read())
            for n in ("src", "dst") + (("src2",) if b != r else ()):
                with open(os.path.join(od, f"{n}.nodes"), "w", encoding="utf-8", errors="surrogateescape") as f:
                    f.write(UNREAD_NODES if f"nodes-{n}" in self.unread else render_nodes(tree))
            nrc = {n: int(n in self.unread) for n in ("nodes-src", "nodes-src2", "nodes-dst")}
            with open(os.path.join(od, "nodes.err"), "w") as f:
                f.writelines(f"rt_nodes: can't read tree {n}\n" for n in nrc if nrc[n])
            with open(os.path.join(od, "rc.txt"), "w") as f:
                f.write(f"plant 0\nbackup 0\nnodes-src {nrc['nodes-src']}\n" +
                        (f"backup2 0\nnodes-src2 {nrc['nodes-src2']}\n" if b != r else "") +
                        f"restore {rr.returncode}\nbackup3 0\nnodes-dst {nrc['nodes-dst']}\n")
        return self.runner_rc


class S3Case(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        for stream in ("stdout", "stderr"):
            q = mock.patch(f"sys.{stream}", new_callable=io.StringIO)
            q.start()
            self.addCleanup(q.stop)
        self.rb = os.path.join(self.tmp, "round9", "bin")
        sums = []
        for b in ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos"):
            for t in ("restic", "rustic"):
                p = os.path.join(self.rb, b, f"{t}-bko")
                os.makedirs(os.path.dirname(p), exist_ok=True)
                with open(p, "w") as f:
                    f.write(f'#!/bin/sh\n# {b} {t}\ncase "$1" in version|--version) echo "{t}-bko.fake 0.0.0+og2fake"; '
                            'exit 0 ;; esac\nrestore=0 last=""\nfor a in "$@"; do [ "$a" = restore ] && restore=1; '
                            'last=$a; done\n[ $restore = 1 ] && cp "$OG2_FAKE_SRC_LIST" "$last.og2-fake.list"\nexit 0\n')
                os.chmod(p, 0o755)
                sums.append(f"{file_sha256(p)}  {b}/{t}-bko\n")
        with open(os.path.join(self.rb, "SHA256SUMS"), "w") as f:
            f.writelines(sums)
        self.tools = {t: os.path.join(self.rb, "linux", f"{t}-bko") for t in ("restic", "rustic")}
        self.planters = os.path.join(self.tmp, "planter")
        for goos in ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos"):
            p = os.path.join(self.planters, goos, "og2-plant")
            os.makedirs(os.path.dirname(p))
            with open(p, "w") as f:
                f.write(f"#!/bin/sh\n# stand-in og2-plant ({goos})\n")

    def job(self, unit, **params):
        return {"target": f"bb.tree.{unit}", "cls": "guest", "tools": dict(self.tools), "wall_s": 3600, "run": "r1",
                "job": f"guest-{unit}-001",
                "params": dict({"seed": 3, "trees": 1, "planter_dir": self.planters, "keep_dirs": True}, **params)}

    def run_job(self, job, layer=None, keep=None, tree=""):
        keep = keep or os.path.join(self.tmp, "keep-" + job["job"])
        ram = os.path.join(self.tmp, "ram-" + job["job"])
        os.makedirs(keep, exist_ok=True)
        os.makedirs(ram, exist_ok=True)
        layer = layer or FakeLayer()
        rc = GR.Runner(job, keep, ram, tree, layer=layer).run()
        return rc, keep, read_jsonl(os.path.join(keep, "findings.jsonl")), read_json(os.path.join(keep, "guestrt.json"))

    def wrapped(self, name, keep):
        spec = PL.load(name)
        job = self.job(PLANTS[name])
        real = self.tools[spec["tool"]]
        job["tools"][spec["tool"]] = PL.install_wrap(spec, keep, real)
        job["plant_real"] = {spec["tool"]: real}
        job["plant"] = name
        return spec, job

    def found(self, name):
        keep = os.path.join(self.tmp, "keep-" + name)
        spec, job = self.wrapped(name, keep)
        rc, keep, raws, summ = self.run_job(job, keep=keep)
        self.assertEqual(rc, 0, summ)
        hits = PL.match(spec["expect"], raws)
        self.assertTrue(hits, [r["fields"] for r in raws][:4])
        return spec, keep, raws, hits


# --- units, caps, the generator ------------------------------------------------------------------------

class GeneratorTest(S3Case):
    def test_units_are_the_catalog(self):
        self.assertEqual(set(J.S3_GUESTS), set(C.NAMES))
        for u in J.CATALOG["S3bb"]:
            unit = C.unit_of(u["target"])
            self.assertEqual((u["cls"], u["guest"]), ("guest", C.UNITS[unit]["vm"]))
        self.assertIn("guest", J.BUILT)
        for unit, c in C.UNITS.items():
            self.assertIn(c["os"], ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos"), unit)
            self.assertIn(c["prep"], ("none", "noatime", "ufs-md", "netbsd-ea", "zfs", "linux-disk"), unit)
            if c["prep"] == "linux-disk":
                self.assertIn(c["fs"], C.HOST_MKFS)
        self.assertNotIn("haiku", " ".join(C.NAMES))

    def test_deterministic_and_bounded(self):
        for unit in C.NAMES:
            c = C.caps(unit)
            a, b = C.generate(5, unit), C.generate(5, unit)
            self.assertEqual(a, b)
            self.assertEqual(json.loads(json.dumps(a)), a)
            self.assertNotEqual(C.generate(6, unit)["entries"], a["entries"])
            es = a["entries"]
            paths = [bytes.fromhex(e["path"]) for e in es]
            self.assertEqual(len(paths), len(set(paths)), unit)
            for p in paths:
                self.assertFalse(p.startswith(b"/") or b"\0" in p or b"/../" in b"/" + p + b"/", p)
                self.assertTrue(all(len(x) <= 255 for x in p.split(b"/")))
            self.assertTrue(any(len(p.split(b"/")[-1]) >= 253 for p in paths), unit)
            if not c["rawnames"]:
                for p in paths:
                    p.decode("utf-8")
            known = {e["path"] for e in es}
            for e in es:
                if e["kind"] == "hardlink":
                    self.assertIn(e["to"], known)
                    self.assertNotIn("mode", e)
                if e.get("flags"):
                    self.assertNotEqual(e["kind"], "symlink")
                if c["flags"] == "bsd" and e.get("flags"):
                    self.assertEqual(e["flagbits"], C.flag_bits(c, e["flags"]))
                for n in e.get("xattrs") or {}:
                    ns = n.split(".", 1)[0] + "."
                    self.assertIn(ns, C.xattr_names(c)[0])
                    # Linux counts the namespace in XATTR_NAME_MAX; the BSDs and illumos do not
                    nb = n.encode("latin-1") if c["xattr"] == "linux" else n[len(ns):].encode("latin-1")
                    self.assertLessEqual(len(nb), 255)
            if not c["xattr"]:
                self.assertFalse(any(e.get("xattrs") for e in es), unit)
            if not c["acl"]:
                self.assertFalse(any(e.get("acl") for e in es), unit)
            mt = {e.get("mtime_ns") for e in es}
            for t in C.boundary_times():
                self.assertIn(t, mt, unit)
            ids = {e.get("uid") for e in es}
            for i in C.boundary_ids(c):
                self.assertIn(i, ids, unit)
            self.assertTrue(any(e.get("holes") for e in es))

    def test_xattrs_and_acls_reach_files(self):
        for unit in ("freebsd15", "linux-f2fs", "netbsd11"):
            t = C.generate(1, unit)
            self.assertTrue(any(e["kind"] == "file" and e.get("xattrs") for e in t["entries"]), unit)
        t = C.generate(1, "linux-f2fs")
        self.assertTrue(any(a.startswith("user:4") for e in t["entries"] for a in e.get("acl") or ()))

    def test_implicated_keeps_parents_and_link_targets(self):
        t = C.generate(2, "freebsd15")
        deep = [e for e in t["entries"] if b"/" in bytes.fromhex(e["path"])][0]
        p = bytes.fromhex(deep["path"]).decode("utf-8", "surrogateescape")
        small = C.implicated(t, [p])
        got = {bytes.fromhex(e["path"]).decode("utf-8", "surrogateescape") for e in small["entries"]}
        self.assertIn(p, got)
        self.assertIn(p.split("/")[0], got)
        self.assertEqual([e["i"] for e in small["entries"]], list(range(len(small["entries"]))))


# --- the listing oracles -------------------------------------------------------------------------------

LINUX_SAMPLE = b"""P ./a
S directory|0|0|755|2|4096|0,0|1700000000.000000000|1700000000.123456789
F ---------------------
A user::rwx
A group::r-x
A other::r-x
A default:user::rwx
A default:user:4242:r-x
P ./a/f\xff
S regular file|4242|4343|4755|2|4097|0,0|0.000000000|-1.000000000
H 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
F ----i---------e------
A user::rw-
A user:4242:rw-
A group::r--
A mask::rw-
A other::r--
X user.x
X user.og2=0x6869
X system.posix_acl_access=0x02000000
X security.selinux="system_u:object_r:x:s0"
P ./l
S symbolic link|0|0|777|1|3|0,0|1.000000000|2.000000000
L abc
P ./d
S character special file|0|0|644|1|0|7,3|1.000000000|2.000000000
"""

FREEBSD_SAMPLE = b"""P ./f
S Regular File|4242|0|0644|1|0||1700000000.000000001|1700000000.000000001
F 0x20002
A user:4242:r-------------:-------:allow
A             owner@:rw-p--aARWcCos:-------:allow
A everyone@:r-----a-R-c--s:-------:allow
X user.og2=6869
X system.posix1e.acl_access=00
X system.og2s=00ff
P ./dir
S Directory|0|0|0755|2|512||1.000000000|2.000000000
F 0x0
D user::rwx
D group::r-x
D other::r-x
"""

ILLUMOS_SAMPLE = b"""P ./f
S regular file|0|0|644|1|1|0,0|1.000000000|2.000000000
F {A------m-----,archive,nodump,av_modified}
A user:4242:read_data:allow
A owner@:read_data/write_data:allow
X attr.og2=6869
X attr.SUNWattr_ro=00
"""


class ListingTest(S3Case):
    def test_linux_listing(self):
        L = LS.parse_listing(LINUX_SAMPLE)
        self.assertEqual(set(L), {"a", "a/f\udcff", "l", "d"})
        f = L["a/f\udcff"]
        self.assertEqual((f["type"], f["uid"], f["gid"], f["mode"], f["links"], f["size"]),
                         ("file", 4242, 4343, 0o4755, 2, 4097))
        self.assertEqual(f["flags"], ["i"])                              # e: extents, internal
        self.assertEqual(f["acl"], ["user::rw-", "user:4242:rw-", "group::r--", "mask::rw-", "other::r--"])
        self.assertEqual(f["xattrs"], {"user.x": "", "user.og2": "6869",
                                       "security.selinux": "system_u:object_r:x:s0".encode().hex()})
        self.assertEqual(L["a"]["dacl"], ["user::rwx", "user:4242:r-x"])
        self.assertEqual(L["l"]["target"], "abc")
        self.assertEqual(L["d"]["rdev"], "7,3")
        self.assertEqual(LS.listing_diffs(L, LS.parse_listing(LINUX_SAMPLE)), [])

    def diff_after(self, sample, old, new, atime_ok=True):
        return LS.listing_diffs(LS.parse_listing(sample), LS.parse_listing(sample.replace(old, new, 1)), atime_ok)

    def test_linux_diffs(self):
        kinds = lambda ds: sorted({(d[1], d[2], d[3]) for d in ds})
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"A user:4242:rw-\n", b"")),
                         [("acl", "named-user", "file")])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"X user.x\n", b"")), [("user-xattr", "user.*", "file")])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"|-1.000000000", b"|0.000000000")),
                         [("mtime", "mtime", "file")])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"|1700000000.123456789", b"|1700000000.000000000")),
                         [("mtime (dirs)", "mtime", "dir")])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"|0.000000000|-1", b"|5.000000000|-1")),
                         [("atime", "atime", "file")])
        self.assertEqual(self.diff_after(LINUX_SAMPLE, b"|0.000000000|-1", b"|5.000000000|-1", atime_ok=False), [])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"----i---------e------", b"-------------e------")),
                         [("inode flags", "i", "file")])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"|7,3|", b"|7,4|")), [("device number", "rdev", "dev")])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"L abc", b"L abd")),
                         [("symlink target", "target", "link")])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"|4242|4343|", b"|4242|0|")), [("owner", "gid", "file")])
        self.assertEqual(kinds(self.diff_after(LINUX_SAMPLE, b"A default:user:4242:r-x\n", b"")),
                         [("acl", "default:named-user", "dir")])
        ds = LS.listing_diffs(LS.parse_listing(LINUX_SAMPLE), {})
        self.assertEqual({d[1] for d in ds}, {"missing"})

    def test_freebsd_listing(self):
        L = LS.parse_listing(FREEBSD_SAMPLE)
        f = L["f"]
        self.assertEqual((f["type"], f["mode"], f["flags"]), ("file", 0o644, 0x20002))
        self.assertEqual(f["acl"][1], "owner@:rw-p--aARWcCos:-------:allow")
        self.assertEqual(f["xattrs"], {"user.og2": "6869", "system.og2s": "00ff"})
        self.assertEqual(L["dir"]["type"], "dir")
        self.assertEqual(L["dir"]["dacl"], ["user::rwx", "group::r-x", "other::r-x"])
        ds = self.diff_after(FREEBSD_SAMPLE, b"F 0x20002", b"F 0x2")
        self.assertEqual([(d[1], d[2]) for d in ds], [("inode flags", "0x20000")])
        ds = self.diff_after(FREEBSD_SAMPLE, b"X user.og2=6869\n", b"")
        self.assertEqual([(d[1], d[2]) for d in ds], [("user-xattr", "user.*")])
        ds = self.diff_after(FREEBSD_SAMPLE, b"A user:4242:r-------------:-------:allow\n", b"")
        self.assertEqual([(d[1], d[2]) for d in ds], [("acl", "named-user")])
        ds = self.diff_after(FREEBSD_SAMPLE, b"X system.og2s=00ff\n", b"")
        self.assertEqual([(d[1], d[2]) for d in ds], [("other-xattr", "system.*")])

    def test_illumos_listing(self):
        L = LS.parse_listing(ILLUMOS_SAMPLE)
        f = L["f"]
        self.assertEqual(f["flags"], ["A------m-----", "archive", "nodump"])
        self.assertEqual(f["xattrs"], {"attr.og2": "6869"})
        ds = self.diff_after(ILLUMOS_SAMPLE, b"A user:4242:read_data:allow\n", b"")
        self.assertEqual([(d[1], d[2]) for d in ds], [("acl", "named-user")])
        ds = self.diff_after(ILLUMOS_SAMPLE, b",nodump", b"")
        self.assertEqual([(d[1], d[2]) for d in ds], [("inode flags", "nodump")])
        self.assertEqual(LS.acl_class("owner@:rw:deny"), "owner@:deny")

    def test_nodes(self):
        a = ('.\tmode=2147484141\n./f\textended_attributes=[{"name":"user.a","value":"aGk="}]\tmode=420\t'
             'mtime="2026-01-01T00:00:00Z"\ttype="file"\tuid=0\txattr_names=user.a\n')
        b = './f\textended_attributes=[]\tmode=420\tmtime="2026-01-01T00:00:01Z"\ttype="file"\tuid=7\n'
        A, B = LS.parse_nodes(a), LS.parse_nodes(b)
        self.assertEqual(set(A), {"f"})
        ds = LS.node_diffs(A, B)
        self.assertEqual(sorted((d[1], d[2]) for d in ds),
                         [("mtime", "mtime"), ("owner", "uid"), ("user-xattr", "user.*")])
        self.assertEqual(LS.node_diffs(A, LS.parse_nodes(a)), [])

    def test_fsmeta_records(self):
        acl = bytes.fromhex("02000000") + bytes([1, 0, 6, 0, 255, 255, 255, 255, 2, 0, 4, 0]) + \
            (4242).to_bytes(4, "little") + bytes([4, 0, 4, 0, 255, 255, 255, 255, 16, 0, 6, 0, 255, 255, 255, 255,
                                                   32, 0, 4, 0, 255, 255, 255, 255])
        self.assertEqual(LS.posix_acl_text(acl.hex()),
                         ["user::rw-", "user:4242:r--", "group::r--", "mask::rw-", "other::r--"])
        e = {"type": "file", "mode": 0o644, "uid": 0, "gid": 0, "mtime": 1, "atime": 1, "size": 3, "sha256": "x",
             "holes": [[0, 4096]], "xattrs": {"system.posix_acl_access": acl.hex(), "user.a": ""}, "flags": 0x10}
        b = {".": dict(e, type="dir"), "f": e}
        a = {".": dict(e, type="dir", mode=0o700),
             "f": dict(e, holes=[], xattrs={"system.posix_acl_access": acl[:-16].hex()}, flags=0x1010)}
        got = sorted((d[1], d[2]) for d in LS.fsmeta_diffs(b, a))
        self.assertEqual(got, [("acl", "mask"), ("holes lost", "holes"), ("user-xattr", "user.*")])

    # fsmeta.py's rules of 433282cf3, by both judges: fsmeta_diffs is og2's own copy of them.

    ACL = "02000000" "01000600ffffffff" "04000400ffffffff" "20000400ffffffff"
    KINDS = {"selinux": "other-xattr", "capability": "other-xattr", "trusted-xattr": "other-xattr"}

    def judged(self, b, a, kind="file"):
        """fsmeta_diffs of one KIND entry with B's fields and its restore with A's; fsmeta.differences
        must find the same kinds."""
        e = {"type": kind, "mode": 0o644, "uid": 0, "gid": 0, "mtime": 1, "atime": 1, "xattrs": {}, "flags": 0}
        if kind == "file":
            e.update(size=3, sha256="x", holes=False, hole_blocks=0)
        before, after = {"p": dict(e, **b)}, {"p": dict(e, **a)}
        ds = LS.fsmeta_diffs(before, after)
        self.assertEqual({d[1] for d in ds}, {self.KINDS.get(k, k) for k in P.fsmeta().differences(before, after)},
                         (b, a, kind))
        return ds

    def test_fsmeta_project_ids(self):
        for b, a, differs in ((0, 42, True), (42, 0, True), (42, None, True), (42, 43, True), (42, 42, False),
                              (0, 0, False), (0, None, False), (None, 0, False), (None, 42, False)):
            for kind, ek in (("file", "file"), ("dir", "dir")):
                ds = self.judged({"projid": b}, {"projid": a}, kind)
                self.assertEqual([d[:4] for d in ds], [("p", "project ID", "projid", ek)] if differs else [], (b, a, kind))
        self.assertEqual(self.judged({}, {"projid": 42}), [])                  # an older record: unknown
        self.assertEqual(len(self.judged({"projid": 42}, {})), 1)

    def test_fsmeta_other_type_is_only_that(self):
        f = {"type": "file", "holes": True, "hole_blocks": 1, "projid": 0}
        d = {"type": "dir", "projid": 42}
        self.assertEqual([x[1] for x in self.judged(f, d)], ["type"])

    def test_fsmeta_unreadable_xattrs(self):
        self.assertEqual(LS.UNREADABLE, P.fsmeta().UNREADABLE)
        eio, eperm = (LS.UNREADABLE + x.hex() for x in (b"EIO", b"EPERM"))
        for name, good, kind, attr in (("system.posix_acl_access", self.ACL, "acl", "system.posix_acl_access"),
                                       ("system.posix_acl_default", self.ACL, "acl", "system.posix_acl_default"),
                                       ("user.a", "31", "user-xattr", "user.*"),
                                       ("security.selinux", "6c", "other-xattr", "security.selinux"),
                                       ("(list)", None, "other-xattr", "(list)")):
            said = "absent" if good is None else f"{len(good) // 2} bytes"
            for b, a, text in ((eio, eio, "unreadable (EIO) -> unreadable (EIO)"),
                               (eio, eperm, "unreadable (EIO) -> unreadable (EPERM)"),
                               (eio, good, f"unreadable (EIO) -> {said}"), (good, eio, f"{said} -> unreadable (EIO)"),
                               (eio, None, "unreadable (EIO) -> absent"), (None, eio, "absent -> unreadable (EIO)")):
                ds = self.judged(*({"xattrs": {} if v is None else {name: v}} for v in (b, a)), kind="dir")
                self.assertEqual(ds, [("p", kind, attr, "dir", f"{kind}: p: {name} {text}")])

    def test_fsmeta_unreadable_beside_a_loss(self):
        # An unreadable ACL doesn't hide what else the restore lost, nor the other ACL's own class.
        b = {"system.posix_acl_access": LS.UNREADABLE + b"EIO".hex(), "system.posix_acl_default": self.ACL,
             "user.a": "31"}
        ds = self.judged({"xattrs": b}, {"xattrs": {"system.posix_acl_access": self.ACL}}, kind="dir")
        self.assertEqual(sorted(d[1:3] for d in ds), [("acl", "default:user-obj"), ("acl", "system.posix_acl_access"),
                                                      ("user-xattr", "user.*")])

    def test_bcachefs_project_id_0_is_none(self):
        # By fsmeta.py's records and by the guest's own listing (getfattr -m - names both as well).
        names = ("bcachefs.project", "bcachefs_effective.project")
        stat = "P ./p\nS regular file|0|0|644|1|3|0,0|1.0|1.0\n"
        for name, (b, a, differs) in itertools.product(names, (
                (None, "30", False), ("30", None, False), ("30", "300a", False), ("3432", "3432", False),
                (None, "3432", True), ("3432", None, True), ("30", "3432", True), ("3432", "30", True),
                ("3432", "3433", True))):
            want = [("p", "other-xattr", name, "file")] if differs else []
            ds = self.judged(*({"xattrs": {} if v is None else {name: v}} for v in (b, a)))
            self.assertEqual([d[:4] for d in ds], want, (name, b, a))
            src, dst = (LS.parse_listing(stat + (f"X {name}=0x{v}\n" if v else "")) for v in (b, a))
            self.assertEqual([d[:4] for d in LS.listing_diffs(src, dst)], want, (name, b, a))
        for v in (None, "", "30", "300a", "3000", "2030", "3030", "3432", "0a", "00", LS.UNREADABLE + b"EIO".hex()):
            for n in names + ("user.project",):
                xs = {} if v is None else {n: v}
                self.assertEqual(LS.xattr_value(xs, n), P.fsmeta().xattr_value(xs, n), (n, v))

    def test_fsmeta_only_diffs_make_sigs(self):
        tree = C.generate(1, "linux-f2fs")
        p = next(e["path"] for e in tree["entries"] if e["kind"] == "dir")
        path = bytes.fromhex(p).decode("utf-8", "surrogateescape")
        bad = {n: LS.UNREADABLE + b"EIO".hex() for n in ("(list)", "system.posix_acl_access")}
        e = {"type": "dir", "mode": 0o755, "uid": 0, "gid": 0, "mtime": 1, "xattrs": bad, "projid": 0}
        od = os.path.join(self.tmp, "od-fsmeta")
        os.makedirs(od)
        for x, rec in (("src", {path: e}), ("dst", {path: dict(e, projid=42)})):
            with open(os.path.join(od, f"{x}.fsmeta.json"), "w") as f:
                json.dump(rec, f)
        raws = GR.raw_findings(GR.diffs_of("rustic-rustic", od, tree), tree, C.caps("linux-f2fs"), {"rustic": "v"},
                               "artifacts/cases/1.case")
        self.assertEqual(sorted((r["fields"]["fsmeta_kind"], r["fields"]["attr"], r["fields"]["entry_kind"]) for r in raws),
                         [("acl", "system.posix_acl_access", "dir"), ("other-xattr", "(list)", "dir"),
                          ("project ID", "projid", "dir")])
        self.assertEqual(len({S.of(r)[2] for r in raws}), 3)


# --- the job on a stand-in layer -----------------------------------------------------------------------

class RunnerTest(S3Case):
    def test_honest_tools_find_nothing(self):
        for unit in ("freebsd15", "omnios60", "linux-f2fs", "openbsd8"):
            lay = FakeLayer()
            rc, keep, raws, summ = self.run_job(self.job(unit), layer=lay)
            self.assertEqual((rc, raws), (0, []), summ)
            self.assertEqual((summ["verdict"], summ["trees"], summ["directions"]), ("ran", 1, 4))
            self.assertEqual(summ["not_covered_values"], 1)
            self.assertEqual(lay.released, 1)
            guest, dirs, env = lay.runs[0]
            self.assertEqual(guest, C.UNITS[unit]["vm"])
            self.assertEqual(sorted(dirs.split()), sorted(GR.DIRECTIONS))
            self.assertEqual(env["RESTIC"], os.path.join(self.rb, C.UNITS[unit]["bin"], "restic-bko"))
            self.assertEqual(env["RESTIC_REAL"], "")
            self.assertEqual(bool(env["DISK"]), unit == "linux-f2fs")
            self.assertEqual(bool(env["FSMETA"]), unit.startswith("linux-"))
            inner = GR.read_env(os.path.join(self.tmp, "ram-" + f"guest-{unit}-001", "t0", "inner.env"))
            self.assertEqual((inner["OG2_OS"], inner["OG2_FS"]), (C.UNITS[unit]["os"], C.UNITS[unit]["fs"]))

    def test_wrapper_plants_found(self):
        for name, unit in PLANTS.items():
            spec, keep, raws, hits = self.found(name)
            tool = "rustic-bko" if spec["tool"] == "rustic" else "restic-bko"
            for raw, s in hits:
                self.assertEqual(raw["fork"], {"tool": tool, "version": f"{tool}.fake 0.0.0+og2fake"})
                self.assertTrue(raw["fields"]["direction"].endswith("->" + tool))
                self.assertEqual(raw["fields"]["os"], C.UNITS[unit]["os"])
                case = read_json(os.path.join(keep, raw["input"]))
                self.assertTrue(case["s3"])
                self.assertEqual((case["unit"], case["direction"].split("-")[1]), (unit, spec["tool"]))
                self.assertTrue(raw["replay"].startswith("sh files/replay.sh input/"))
                self.assertIsNone(S.cause_key(raw["kind"], raw["fields"], raw["fork"]))
            other = "restic-bko" if tool == "rustic-bko" else "rustic-bko"
            self.assertFalse(any(r["fields"]["direction"].endswith("->" + other) for r in raws), name)
            w = read(os.path.join(self.tmp, f"ram-guest-{unit}-001", f"{spec['tool']}-bko.guest-wrapper"))
            self.assertIn(f"/root/og2/{spec['tool']}-bko.real", w)
            self.assertNotIn(self.tools[spec["tool"]], w)

    def test_plant_fork_item_and_prompt(self):
        for name in PLANTS:
            spec, keep, raws, hits = self.found(name)
            run = f"prove-{name}"
            store = PL.open_store(run, [name])
            out = {"plant": name, "run": run, "job": f"prove-{name}", "kind": "wrap", "harness": spec["harness"],
                   "target": spec["target"], "found": True, "sig": hits[0][1], "sigs": sorted({s for _, s in hits})}
            self.assertTrue(PL.record(store, "testhost", keep, out)["found"])
            sig = hits[0][1]
            d = FI.write(sig, {"round": "T1", "host": "testhost", "os": hits[0][0]["fields"]["os"],
                               "fs": hits[0][0]["fields"]["fs"], "versions": FAKE_VERSIONS.strip().replace("\n", ", ")},
                         replay_files=GR.replay_files(), root=store, plant=True)
            self.assertEqual(FI.check_item(d), [])
            for f in ("replay.sh", "inner.sh", "rt-common.sh", "fsmeta.py", "listings.py", "s3caps.py", "trees.py",
                      "main.go", "build.sh", "go.mod"):
                self.assertTrue(os.path.isfile(os.path.join(d, "files", f)), f)
            self.assertIn("sh files/replay.sh input/", read(os.path.join(d, "replay.sh")))
            p = FI.prompt(os.path.join(self.tmp, "notes-" + name), "L", "T1", {"restic": "r", "rustic": "u"},
                          "m@bigfoot.local", root=store)
            self.assertEqual(FI.check_prompt(p), [])
            self.assertIn(sig, read(p))

    def test_cli_fork_item_carries_the_files(self):
        name = "s3-linux-acl"
        spec, keep, raws, hits = self.found(name)
        run = f"prove-{name}"
        store = PL.open_store(run, [name])
        with open(os.path.join(keep, "job.json"), "w") as f:            # og2 prove's: the SIG's target
            json.dump({"job": f"prove-{name}", "run": run, "plant": name, "target": spec["target"],
                       "source": "S3bb", "cls": "guest"}, f)
        PL.record(store, "testhost", keep, {"plant": name, "run": run, "job": f"prove-{name}", "kind": "wrap",
                                            "harness": spec["harness"], "target": spec["target"], "found": True})
        rc, out, err = og2test.run_cli(["fork-item", hits[0][1], "--prove", run, "--json", "--round", "T1",
                                        "--host", "testhost", "--versions", "fake"])
        self.assertEqual(rc, 0, err)
        res = json.loads(out)
        self.assertEqual(res["problems"], [])
        for f in ("replay.sh", "inner.sh", "listings.py", "main.go"):
            self.assertTrue(os.path.isfile(os.path.join(res["dir"], "files", f)), f)

    def test_files_import_standalone(self):
        files = os.path.join(self.tmp, "files")
        os.makedirs(files)
        for p in GR.replay_files():
            subprocess.run(["cp", p, files], check=True)
        r = subprocess.run([sys.executable, "-I", "-c", "import sys; sys.path.insert(0, sys.argv[1]); import s3caps, "
                            "listings; print(len(s3caps.generate(1, 'freebsd15')['entries']) > 0)", files],
                           capture_output=True, text=True, cwd=self.tmp)
        self.assertEqual((r.returncode, r.stdout.strip()), (0, "True"), r.stderr)

    def test_blame(self):
        tree = C.generate(1, "freebsd15")
        od = os.path.join(self.tmp, "od")
        os.makedirs(od)
        with open(os.path.join(od, "rc.txt"), "w") as f:
            f.write("plant 0\nbackup 1\n")
        ds = GR.diffs_of("restic-rustic", od, tree)
        self.assertEqual([(d[0], d[1], d[2]) for d in ds], [("restic", "restic-bko->rustic-bko", "backup exit")])
        with open(os.path.join(od, "rc.txt"), "w") as f:
            f.write("plant 0\nbackup 0\nnodes-src 0\nbackup2 0\nnodes-src2 0\nrestore 2\n")
        with open(os.path.join(od, "src.nodes"), "w", errors="surrogateescape") as f:
            f.write(render_nodes(tree))
        with open(os.path.join(od, "src2.nodes"), "w", errors="surrogateescape") as f:
            f.write(render_nodes(tree).replace("\tuid=0", "\tuid=9", 1))
        ds = GR.diffs_of("restic-rustic", od, tree)
        self.assertEqual(sorted({(d[0], d[1], d[2]) for d in ds}),
                         [("rustic", "restic-bko->rustic-bko", "restore exit"), ("rustic", GR.PARITY, "owner")])
        self.assertFalse(any(d[1] == GR.PARITY for d in GR.diffs_of("rustic-restic", od, tree)))
        raws = GR.raw_findings(ds, tree, C.caps("freebsd15"), {"rustic": "v"}, "artifacts/cases/1.case")
        for r in raws:
            S.of(r)                                       # every raw makes a SIG
            self.assertEqual(r["fork"]["tool"], "rustic-bko")

    def test_not_covered(self):
        rc, keep, raws, summ = self.run_job(self.job("linux-jfs"), layer=FakeLayer(mkfs_why="no mkfs.jfs on this host"))
        self.assertEqual((rc, raws, summ["verdict"], summ["not_covered"]), (0, [], "not-covered", "no mkfs.jfs on this host"))
        rc, keep, raws, summ = self.run_job(self.job("linux-bcachefs"), layer=FakeLayer(inner_rc=4))
        self.assertEqual((rc, summ["verdict"]), (0, "not-covered"))
        self.assertIn("no kernel support", summ["not_covered"])

    def test_harness(self):
        for lay, want in ((FakeLayer(status=10), "did not boot"), (FakeLayer(inner_rc=3), "inner.sh exit 3"),
                          (FakeLayer(runner_rc=2), "og2-guest-rt.sh exit 2")):
            rc, keep, raws, summ = self.run_job(self.job("freebsd15", seed=len(want)), layer=lay)
            self.assertEqual((rc, summ["verdict"]), (3, "HARNESS"))
            self.assertIn(want, summ["why"])
            self.assertEqual(lay.released, 1)
        job = self.job("netbsd11")
        os.remove(os.path.join(self.rb, "netbsd", "restic-bko"))
        rc, keep, raws, summ = self.run_job(job)
        self.assertEqual(rc, 3)
        self.assertIn("is not there", summ["why"])
        rc, keep, raws, summ = self.run_job(dict(self.job("freebsd15"), target="bb.tree.haiku"))
        self.assertEqual(rc, 3)
        job = self.job("freebsd15")
        job["tools"]["restic"] = "/elsewhere/restic-bko"
        rc, keep, raws, summ = self.run_job(job)
        self.assertEqual(rc, 3)
        self.assertIn("round", summ["why"])

    def test_a_snapshot_not_listed_whole_is_harness(self):
        for step, dirs in (("nodes-src", GR.DIRECTIONS), ("nodes-dst", GR.DIRECTIONS),
                           ("nodes-src2", ("restic-rustic", "rustic-restic"))):
            job = dict(self.job("freebsd15"), job=f"guest-{step}")
            rc, keep, raws, summ = self.run_job(job, layer=FakeLayer(unread=(step,)))
            self.assertEqual((rc, summ["verdict"], raws), (3, "HARNESS", []))      # no diff of half a listing
            self.assertIn(f"{step} exit 1): rt_nodes: can't read tree {step}", summ["why"])
            for d in GR.DIRECTIONS:
                self.assertEqual(f"t0 {d}: " in summ["why"], d in dirs, (step, d))

    def test_a_snapshot_not_listed_whole_keeps_the_findings(self):
        name = "s3-freebsd-extattr"
        keep = os.path.join(self.tmp, "keep-unread")
        spec, job = self.wrapped(name, keep)
        rc, keep, raws, summ = self.run_job(job, layer=FakeLayer(unread=("nodes-dst",)), keep=keep)
        self.assertEqual((rc, summ["verdict"]), (3, "HARNESS"))
        hits = PL.match(spec["expect"], raws)
        self.assertTrue(hits)
        # Replayed: a listing that isn't whole is no "pass"; a difference seen is still a "fail".
        raw, sig = hits[0]
        tree = os.path.join(self.tmp, "tree")
        os.makedirs(os.path.join(tree, "testvm", "og2", "cases"))
        with open(os.path.join(tree, "testvm", "og2", "cases", f"{sig}.case"), "w") as f:
            json.dump(dict(read_json(os.path.join(keep, raw["input"])), sig=sig, expect="fail"), f)
        for j, want in ((dict(self.job("freebsd15"), job="guest-u1"), "error"), (dict(job, job="guest-u2"), "fail")):
            k = keep if want == "fail" else None
            _, k, _, _ = self.run_job(j, layer=FakeLayer(unread=("nodes-dst",)), keep=k, tree=tree)
            self.assertEqual([(r["sig"], r["result"]) for r in GR.replay_rows(k)], [(sig, want)])

    def test_planter_built_once_or_harness(self):
        job = self.job("freebsd15")
        del job["params"]["planter_dir"]
        rc, keep, raws, summ = self.run_job(job)
        self.assertEqual(rc, 3)
        self.assertIn("no go here", summ["why"])

    def test_committed_cases_replay_first(self):
        name = "s3-freebsd-extattr"
        spec, keep, raws, hits = self.found(name)
        raw, sig = hits[0]
        case = read_json(os.path.join(keep, raw["input"]))
        tree = os.path.join(self.tmp, "tree")
        os.makedirs(os.path.join(tree, "testvm", "og2", "cases"))
        with open(os.path.join(tree, "testvm", "og2", "cases", f"{sig}.case"), "w") as f:
            json.dump(dict(case, sig=sig, expect="fail"), f)
        k2 = os.path.join(self.tmp, "k2")
        _, job = self.wrapped(name, k2)
        lay = FakeLayer()
        rc, k2, _, summ = self.run_job(dict(job, job="guest-r2"), layer=lay, keep=k2, tree=tree)
        self.assertEqual(rc, 0)
        self.assertEqual(lay.runs[0][1], case["direction"])
        rows = GR.replay_rows(k2)
        self.assertEqual([(r["sig"], r["result"]) for r in rows], [(sig, "fail")])
        rc, k3, _, summ = self.run_job(dict(self.job("freebsd15"), job="guest-r3"), tree=tree)
        self.assertEqual([(r["sig"], r["result"]) for r in GR.replay_rows(k3)], [(sig, "pass")])

    def test_handler_and_dispatch(self):
        argv, why = HR.handler_argv({"cls": "guest", "target": "bb.tree.freebsd15"})
        self.assertIsNone(why)
        self.assertIn("guestrt", argv[-1])
        rc, out, err = og2test.run_cli(["dispatch", "1", "--dry"])
        self.assertEqual(rc, 0, err)
        self.assertRegex(out, r"guest-bb\.tree\.[a-z0-9-]+")


# --- regress and replay routing -------------------------------------------------------------------------

class RoutingTest(S3Case):
    def s3_sig(self):
        raw = {"kind": "guest", "fields": {"os": "freebsd", "fs": "zfs", "direction": "restic-bko->rustic-bko",
                                           "fsmeta_kind": "user-xattr", "entry_kind": "file", "attr": "user.*",
                                           "value_class": "empty"},
               "fork": {"tool": "rustic-bko", "version": "0.9+backotter.5"}, "summary": "user extattr lost"}
        kind, fields = S.fields_of(raw)
        s = S.make(kind, fields, raw["fork"])
        F.add([F.new_event(s, raw, fields, {"run": "og2-t-c1", "job": "guest-x", "source": "S3bb",
                                            "target": "bb.tree.freebsd15"}, "cage")])
        d = os.path.join(F.sig_dir(s), "input")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "1.case"), "w") as f:
            json.dump({"v": 1, "s3": True, "unit": "freebsd15", "direction": "restic-rustic",
                       "tree": C.generate(1, "freebsd15"), "target": "bb.tree.freebsd15"}, f)
        return s

    def test_regress_then_replay(self):
        s = self.s3_sig()
        rec = F.state()[s]
        self.assertEqual(GR.kind_of(rec), "s3")
        self.assertEqual(PR.kind_of(rec), "bb")                  # why guestrt's hook goes first
        tree = os.path.join(self.tmp, "tree")
        os.makedirs(tree)
        r = RG.regress(s, tree)
        self.assertEqual((r["case"], r["vm"]), ("s3", "guest"))
        self.assertIn("fork item", r["note"])
        doc = read_json(os.path.join(tree, r["fixture"]))
        self.assertEqual((doc["expect"], doc["sig"], doc["s3"]), ("fail", s, True))
        res = RM.replay(RM.select(sigs=[s]), tree)[s]
        self.assertEqual((res["result"], res["vm"]), ("skip", "guest"))

    def test_other_kinds_untouched(self):
        self.assertIsNone(GR.kind_of({"kind": "guest", "targets": ["bb.P8.ext4"]}))
        self.assertIsNone(GR.kind_of({"kind": "crash", "targets": ["bb.tree.freebsd15"]}))
        self.assertIsNone(GR.regress_one("x", {"kind": "oracle", "targets": ["prop.P2-host"]}, self.tmp))
        self.assertIsNone(GR.replay_one({"kind": "fault", "targets": ["bb.kill"]}, self.tmp))


# --- scripts, plants, og2-plant's sources -------------------------------------------------------------

class ScriptTest(S3Case):
    def test_shell_syntax(self):
        for p in (GR.INNER, GR.REPLAY_SH, os.path.join(GR.PLANT_SRC, "build.sh")) + \
                tuple(os.path.join(OG2, "plants", f"{n}.wrap") for n in PLANTS):
            r = subprocess.run(["sh", "-n", p], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{p}: {r.stderr}")
        r = subprocess.run(["bash", "-n", GR.RUNNER], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.access(GR.RUNNER, os.X_OK))

    def test_runner_refuses_bad_usage(self):
        jd = os.path.join(self.tmp, "jd")
        os.makedirs(jd)
        for argv in ([], ["freebsd15", "2222", jd], ["freebsd15", "3601", jd]):
            r = subprocess.run(["bash", GR.RUNNER, *argv], capture_output=True, text=True,
                               env=dict(os.environ, PATH="/usr/bin:/bin"))
            self.assertEqual(r.returncode, 2, r.stderr)

    def test_inner_sh_is_posix_and_writes_only_its_dirs(self):
        text = read(GR.INNER)
        bad = re.findall(r"\[\[|^\s*function\b|^\s*local\s|\$\{[A-Za-z_]+//", text, re.M)
        self.assertEqual(bad, [])
        self.assertNotIn("pkill", text)
        self.assertNotIn("killall", text)

    def test_plants_load_and_are_wrappers(self):
        for n, unit in PLANTS.items():
            spec = PL.load(n)
            self.assertEqual((spec["kind"], spec["harness"], spec["target"]), ("wrap", "S3bb", f"bb.tree.{unit}"))
            self.assertIsNone(G.wrap_refusal(spec["file"]))
            u = PL.unit_of(spec)
            self.assertEqual((u["cls"], u["guest"]), ("guest", C.UNITS[unit]["vm"]))
        self.assertEqual(G.plant_files(os.path.join(OG2, "plants")), [])

    def test_go_sources_cover_every_goos(self):
        """No Go on the Mac (go build/vet wait for a build host): each GOOS gets exactly one file
        defining the per-OS functions, and main.go names only them."""
        src = GR.PLANT_SRC
        defs = {}
        for n in sorted(os.listdir(src)):
            if not n.startswith("sys_") or not n.endswith(".go"):
                continue
            text = read(os.path.join(src, n))
            m = re.search(r"^//go:build (.+)$", text, re.M)
            self.assertTrue(m, n)
            for goos in m.group(1).split("||"):
                defs.setdefault(goos.strip(), []).append(n)
            for fn in ("setXattr", "setACL", "setFlags"):
                self.assertRegex(text, rf"\nfunc {fn}\(", n)
            self.assertRegex(text, r"\n(const|var) osName\b", n)
            self.assertEqual(text.count("{"), text.count("}"), n)
        oses = {C.UNITS[u]["os"] for u in C.NAMES}
        self.assertEqual({k: len(v) for k, v in defs.items() if k in oses}, {k: 1 for k in oses})
        main = read(os.path.join(src, "main.go"))
        self.assertEqual(main.count("{"), main.count("}"))
        self.assertIn('"golang.org/x/sys/unix"', main)
        self.assertIn("golang.org/x/sys", read(os.path.join(src, "go.mod")))
        for k in ("i", "kind", "path", "size", "holes", "fill", "to", "rdev", "mode", "uid", "gid", "mtime_ns",
                  "atime_ns", "xattrs", "acl", "dacl", "flags", "flagbits"):
            self.assertIn(f'`json:"{k}"`', main)
        keys = set()
        for unit in C.NAMES:
            for e in C.generate(4, unit)["entries"]:
                keys |= set(e)
        self.assertLessEqual(keys, {"i", "kind", "path", "size", "holes", "fill", "to", "rdev", "mode", "uid", "gid",
                                    "mtime_ns", "atime_ns", "xattrs", "acl", "dacl", "flags", "flagbits"})


if __name__ == "__main__":
    unittest.main()
