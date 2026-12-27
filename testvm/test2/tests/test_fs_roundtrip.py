"""testvm/compare/fs_roundtrip.py's four directions from two backups, and its reading of the
snapshots' trees without a restic start a directory (script audit issue 34).

main() itself runs, on a model: a file system is a dict of fsmeta.py's record entries, a
repository a file of tree blobs named by their SHA-256, and the two archivers, torture.sh and the
mounts are functions here, so it needs no root, no Linux and no binaries.  The comparisons
(fsmeta.py's, the checks, verdict.py's rows) are the real ones."""

import collections
import contextlib
import copy
import datetime
import hashlib
import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
import warnings
from pathlib import Path
from unittest import mock

COMPARE = Path(__file__).resolve().parents[2] / "compare"
FOUR = ["restic-bko", "rustic-bko", "restic-to-rustic", "rustic-to-restic"]
LEVELS = 12   # of the deep path: a tree each
MASTER = '{\n  "mac": {"k": "aa", "r": "bb"},\n  "encrypt": "cc"\n}'


def load(name):
    spec = importlib.util.spec_from_file_location(f"{name}_under_test", COMPARE / f"{name}.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


FSMETA, FSRT, VERDICT = load("fsmeta"), load("fs_roundtrip"), load("verdict")
T = FSRT.TORTURE


def entry(kind="file", **kw):
    e = {"type": kind, "mode": 0o755 if kind == "dir" else 0o644, "uid": 0, "gid": 0,
         "mtime": 1_700_000_000_000_000_001, "atime": 1_600_000_000_000_000_000, "xattrs": {}}
    if kind == "file":
        e.update(size=3, blocks=8, sha256="ab" * 32, holes=False, hole_blocks=0)
    return {**e, **kw}


def source():
    """A small torture.sh tree (with EXTRAS' xattr-order)."""
    fs = {p: entry("dir") for p in ("root", T)}
    deep = f"{T}/deep"
    for i in range(LEVELS):
        fs[deep] = entry("dir")
        deep += f"/level{i}"
    fs.update({f"{T}/plain": entry(), f"{T}/no-mode": entry(mode=0),
               f"{T}/xattr-file": entry(xattrs={"user.large": "78" * 9}),
               f"{T}/xattr-order": entry(xattrs={f"user.{a}": "00" for a in ("zz-first", "aa", "mm")}),
               f"{T}/sparse": entry(size=1 << 20, blocks=8, holes=True, hole_blocks=255),
               f"{T}/symlink": entry("symlink", target="plain"), f"{T}/socket": entry("socket")})
    return fs


class World:
    """What main() starts, as models; fault(NAME, VERB, REPO, FS) may change FS, the file system
    that archiver NAME is about to back up (VERB backup) or has just restored (restore)."""

    def __init__(self, tmp, fault=lambda *a: None, tree_blob=lambda tree, blob: blob):
        self.tmp, self.fault, self.tree_blob = Path(tmp), fault, tree_blob
        self.src, self.dst = self.tmp / "mnt/src", self.tmp / "mnt/dst"
        self.fs = {}
        self.starts = collections.Counter()   # (archiver, verb)
        self.backups, self.restores, self.clock = [], [], 0
        bin_ = self.tmp / "bin"
        bin_.mkdir()
        for n in ("restic-bko", "rustic-bko", "restic-old"):
            (bin_ / n).write_text("")
            (bin_ / n).chmod(0o755)
        self.env = {"RESTIC_BKO": f"{bin_}/restic-bko", "RUSTIC_BKO": f"{bin_}/rustic-bko"}

    # --- subprocess.run
    def run(self, cmd, **kw):
        name = os.path.basename(cmd[0])
        if name in ("restic-bko", "rustic-bko", "restic-old"):
            rc, out = 0, ""
            try:
                out = self.archiver(name, cmd[1:], kw["env"])
            except KeyError as ex:
                rc, out = 1, f"Fatal: {ex}"
            if not kw.get("text"):
                out = out.encode()
            return subprocess.CompletedProcess(cmd, rc, out, type(out)())
        rc, out = 0, io.StringIO()
        if name == "torture.sh":
            self.fs[cmd[1]] = {p: {**e, "ctime": 0} for p, e in source().items()}
        elif cmd[3:4] == ["record"]:   # fsmeta.py's: it records no ctime
            Path(cmd[5]).write_text(json.dumps({p: {k: v for k, v in e.items() if k != "ctime"}
                                                for p, e in self.fs[cmd[4]].items()}))
        elif cmd[3:4] == ["compare"]:
            with mock.patch.object(sys, "argv", cmd[2:]), contextlib.redirect_stdout(out):
                rc = FSMETA.main()
        else:                          # EXTRAS and OVER change nothing here
            assert cmd[:2] == ["bash", "-c"], cmd
        return subprocess.CompletedProcess(cmd, rc, out.getvalue(), "")

    # --- the archivers
    def archiver(self, name, args, env):
        repo = Path(args[args.index("-r") + 1])
        verb = next(a for a in args if a in ("init", "backup", "restore", "snapshots", "cat"))
        self.starts[name, " ".join(args[args.index("cat"):][:2]) if verb == "cat" else verb] += 1
        if name == "rustic-bko" and "tree-blob" in args:   # else it derives the key at every start too
            assert json.loads(env["RUSTIC_KEY"]) == json.loads(MASTER)
        else:
            assert env["RUSTIC_PASSWORD" if name == "rustic-bko" else "RESTIC_PASSWORD"] == FSRT.compare.PASSWORD
        if verb == "init":
            repo.mkdir()
            (repo / "repo").write_text(json.dumps({"by": name, "trees": {}, "snapshots": []}))
            return ""
        r = json.loads((repo / "repo").read_text())
        if verb == "backup":
            fs = copy.deepcopy(self.fs[args[-1]])
            self.fault(name, verb, repo, fs)
            if "--tag" not in args:
                self.backups.append((name, repo.name))
            tag = [args[args.index("--tag") + 1]] if "--tag" in args else None
            r["snapshots"].append({"tree": self.store(r, name, args[-1], fs), **({"tags": tag} if tag else {})})
            (repo / "repo").write_text(json.dumps(r))
            if "--tag" not in args:              # mounted strictatime: reading a symlink moves its atime
                for e in self.fs[args[-1]].values():
                    if e["type"] == "symlink":
                        e["atime"] += 10**9
        elif verb == "restore":
            self.restores.append((name, r["by"]))
            dst = args[-1]
            self.fs[dst] = self.fetch(r, args[-3 if name == "restic-bko" else -2].split(":", 1)[1])
            self.fault(name, verb, repo, self.fs[dst])
        elif verb == "snapshots":
            return json.dumps(r["snapshots"][-1:] if "latest" in args else r["snapshots"])
        elif args[-1] == "masterkey":
            return MASTER
        else:
            blob = r["trees"][args[-1]]
            return blob if name == "restic-bko" else self.tree_blob(args[-1], blob) + "\n"
        return ""

    def store(self, r, name, src, fs):
        """The snapshot's root tree: src's parents, then fs, as NAME writes them."""
        top = src.lstrip("/")
        parts = top.split("/")
        every = {"/".join(parts[:i + 1]): entry("dir", ctime=0) for i in range(len(parts))}
        every.update({f"{top}/{p}": e for p, e in fs.items() if e["type"] != "socket" or e.get("kept")})
        below = collections.defaultdict(list)
        for p in sorted(every):
            below[os.path.dirname(p)].append(p)

        def time(ns):   # restic's Z, rustic's +00:00
            t = datetime.datetime.fromtimestamp(ns // 10**9, datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
            return f"{t}.{ns % 10**9:09d}" + ("+00:00" if name == "rustic-bko" else "Z")

        def tree(d):
            nodes = []
            for p in below[d]:
                e = every[p]
                n = {"name": os.path.basename(p), "type": e["type"], "uid": e["uid"], "gid": e["gid"],
                     **{k: time(e[k]) for k in ("mtime", "atime", "ctime")}}
                if e["mode"] or name == "rustic-bko":   # restic leaves a mode of 0 out
                    n["mode"] = e["mode"]
                if e["xattrs"]:
                    n["extended_attributes"] = [{"name": k, "value": v} for k, v in sorted(e["xattrs"].items())]
                if e["type"] == "file":
                    # Each repository's chunker cuts elsewhere; a copy's as the first one's.
                    blob = hashlib.sha256(f"{r['by']} {e['sha256']}".encode()).hexdigest()
                    n.update(size=e["size"], content=[blob], blocks=e["blocks"], sha256=e["sha256"])
                    if e["holes"]:
                        n["generic_attributes"] = {"unix.sparse": True}
                if e["type"] == "symlink":
                    n["linktarget"] = e["target"]
                if e["type"] == "dir":
                    n["subtree"] = tree(p)
                nodes.append(n)
            blob = json.dumps({"nodes": nodes}) + "\n"
            i = hashlib.sha256(blob.encode()).hexdigest()
            r["trees"][i] = blob
            return i

        return tree("")

    def fetch(self, r, src):
        """fsmeta.py's record of what a restore of the latest snapshot's src makes."""
        def nodes(tree):
            return {n["name"]: n for n in json.loads(r["trees"][tree])["nodes"]}

        at = r["snapshots"][-1]["tree"]
        for c in src.strip("/").split("/"):
            at = nodes(at)[c]["subtree"]
        fs = {}

        def walk(tree, pre):
            for name, n in nodes(tree).items():
                if n["type"] == "socket":
                    continue
                sec, off = FSRT.norm_time(n["mtime"]), FSRT.norm_time(n["atime"])
                kw = {"mode": n.get("mode", 0), "uid": n["uid"], "gid": n["gid"], "mtime": sec[0] * 10**9 + sec[1],
                      "atime": off[0] * 10**9 + off[1],
                      "xattrs": {x["name"]: x["value"] for x in n.get("extended_attributes", [])}}
                if n["type"] == "file":
                    sparse = "generic_attributes" in n
                    kw.update(size=n["size"], blocks=n["blocks"], sha256=n["sha256"],
                              holes=sparse, hole_blocks=255 * sparse)
                if n["type"] == "symlink":
                    kw["target"] = n["linktarget"]
                fs[pre + name] = entry(n["type"], **kw)
                if "subtree" in n:
                    walk(n["subtree"], f"{pre}{name}/")

        walk(at, "")
        return fs

    # --- main()'s mounts
    def make_fs(self, fs, image, mp):
        mp.mkdir(parents=True, exist_ok=True)
        self.fs[str(mp)] = {}

    def reset_atimes(self, before, paths):
        self.clock += 1
        for p in paths:
            self.fs[str(self.src)][p].update(atime=before[p]["atime"], ctime=self.clock)


class Main(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="fsrt-")
        self.addCleanup(t.cleanup)
        self.tmp = os.path.realpath(t.name)
        self.addCleanup(os.chdir, os.getcwd())

    def main(self, *args, env=None, **world):
        """fs_roundtrip.py ARGS' results.json, and verdict.py's rows for it without the coverage."""
        w = self.w = World(self.tmp, **world)
        m = FSRT

        def set_run(name):
            m.SRC, m.DST = w.src, w.dst

        def listxattr(p, *, follow_symlinks=True):   # (shutil's copytree asks it too, on Linux: no other file has any)
            return ["user.zz-first", "user.aa", "user.mm"] if os.path.basename(p) == "xattr-order" else []

        patches = [mock.patch.object(m, k, v) for k, v in
                   {"WORK": w.tmp / "work", "PREFIX": "t", "IN_RAM": False, "RAM_DIR": None, "DISK_WORK": None,
                    "IMAGES": w.tmp, "SRC": m.SRC, "DST": m.DST, "set_run": set_run, "make_fs": w.make_fs,
                    "unsupported": lambda fs: None, "remount": lambda *a: None, "unmount": lambda mp: None,
                    "reset_atimes": w.reset_atimes, "data_map": lambda p: [(0, 4096)]}.items()]
        patches += [mock.patch.object(m.compare, k, getattr(m.compare, k)) for k in ("SRC_MP", "DST_MP")]
        patches += [mock.patch.object(subprocess, "run", w.run), mock.patch.object(os, "geteuid", lambda: 0),
                    mock.patch.object(os, "listxattr", listxattr, create=True),
                    mock.patch.object(sys, "argv", ["fs_roundtrip.py", "ext4", *args]),
                    mock.patch.dict(os.environ, {**w.env, **(env or {})})]
        self.out = io.StringIO()
        with contextlib.ExitStack() as st, contextlib.redirect_stdout(self.out):
            for p in patches + [warnings.catch_warnings()]:
                st.enter_context(p)
            warnings.simplefilter("ignore", ResourceWarning)   # main()'s lock, held until it ends
            self.assertEqual(m.main(), 0)
        work = w.tmp / "work/t/ext4"
        rows = VERDICT.fsrt_results({"log": os.devnull, "identity": "BKO_OLD_RESTIC" in (env or {})}, work, "ext4")
        self.rows = {r["direction"]: [c for c in r["checks"] if not c.startswith("coverage lost: ")] for r in rows}
        return json.loads((work / "results.json").read_text())

    def failing(self):
        return {d: c for d, c in self.rows.items() if c}


class Directions(Main):
    def test_two_backups_and_every_direction_restored_from_its_archivers(self):
        res = self.main()
        self.assertEqual(self.failing(), {})
        self.assertEqual(self.w.backups, [("restic-bko", "restic-bko"), ("rustic-bko", "rustic-bko")])
        # (restorer, the archiver that made the repository), three restores each
        self.assertEqual(self.w.restores,
                         [("restic-bko", "restic-bko")] * 3 + [("rustic-bko", "rustic-bko")] * 3
                         + [("rustic-bko", "restic-bko")] * 3 + [("restic-bko", "rustic-bko")] * 3)
        # What results.json had when each direction had a backup of its own.
        self.assertEqual(list(res["tools"]), FOUR)
        moved = {"atime (symlinks)": [f"{T}/symlink"]}
        for d in FOUR:
            self.assertEqual(res["tools"][d]["source_changed_by_backup"], moved, d)
            self.assertEqual(sorted(res["tools"][d]), sorted((
                "backup_messages", "source_changed_by_backup", "restore", "dst_bsize", "diff", "diff_all", "over_skipped",
                "over_restore", "over_diff_all", "rerun_restore", "rerun_diff_all", "sockets_restored")), d)
        self.assertEqual({d: [f["blobs"] for f in s["files"].values()] for d, s in res["sparse_blocks"].items()},
                         {d: [1] for d in FOUR})
        self.assertEqual(sorted(res["xattr_order"]), sorted(["listed in the source", "failures", "ok", *FOUR]))
        self.assertEqual(list(res["blocks_mismatch"]), [f"restic-bko vs {d}" for d in FOUR[1:]])
        self.assertEqual(res["atimes_reset"], [f"{T}/symlink"])
        self.assertEqual(res["snapshot_node_diff (restic-bko vs rustic-bko)"], {})

    def test_restic_starts_do_not_grow_with_the_tree(self):
        self.main()
        s = self.w.starts
        self.assertEqual({v: n for (a, v), n in s.items() if a == "restic-bko"},
                         {"init": 1, "backup": 1, "restore": 6, "snapshots": 2, "cat masterkey": 2})
        self.assertGreater(s["rustic-bko", "cat tree-blob"], 2 * LEVELS)

    def test_a_crossed_direction_alone_backs_up_and_reports_itself_only(self):
        # A repository an earlier run left (on disk, RT_RAM=0) isn't this run's backup.
        stale = Path(self.tmp, "work/t/ext4/restic-bko")
        stale.mkdir(parents=True)
        (stale / "repo").write_text("an earlier run's")
        res = self.main("restic-to-rustic")
        self.assertEqual(self.w.backups, [("restic-bko", "restic-bko")])
        self.assertEqual(set(self.w.restores), {("rustic-bko", "restic-bko")})
        self.assertEqual(self.rows.pop("restic-to-rustic"), [])
        self.assertEqual((list(res["tools"]), list(res["sparse_blocks"])), (["restic-to-rustic"], ["restic-to-rustic"]))
        self.assertNotIn("restic-bko", res["xattr_order"])
        self.assertNotIn("snapshot_node_diff (restic-bko vs rustic-bko)", res)


class Faults(Main):
    """Each planted fault is still reported, by the rows it was reported by before."""

    def test_a_mode_a_crossed_restore_changes(self):
        def fault(name, verb, repo, fs):
            made = json.loads((repo / "repo").read_text())["by"]
            if (name, verb, made) == ("rustic-bko", "restore", "restic-bko"):
                fs[f"{T}/plain"]["mode"] = 0o600

        self.main(fault=fault)
        self.assertEqual(self.failing(), {"restic-to-rustic": [f"{w}diff mode 1: {T}/plain"
                                                               for w in ("", "over-existing ", "rerun ")]})

    def test_an_xattr_a_restore_loses(self):
        def fault(name, verb, repo, fs):
            if (name, verb) == ("restic-bko", "restore"):
                del fs[f"{T}/xattr-file"]["xattrs"]["user.large"]

        self.main(fault=fault)
        self.assertEqual(self.failing(), {d: [f"{w}diff user-xattr 1: {T}/xattr-file" for w in ("", "over-existing ", "rerun ")]
                                          for d in ("restic-bko", "rustic-to-restic")})

    def test_a_node_that_differs_between_the_two_snapshots(self):
        def fault(name, verb, repo, fs):
            if (name, verb) == ("rustic-bko", "backup"):
                fs[f"{T}/deep/level0/level1/level2"]["ctime"] = 7

        self.main(fault=fault)
        self.assertEqual(list(self.failing()), ["tools"])
        (check,) = self.rows["tools"]
        self.assertRegex(check, r'^snapshot nodes differ: ctime 1: \S+/deep/level0/level1/level2: '
                                r'"1970-\S+Z" != "1970-\S+\+00:00"$')

    def test_a_backup_that_stores_the_wrong_mode(self):
        """Both directions that restore it say so, and the snapshots differ."""
        def fault(name, verb, repo, fs):
            if (name, verb) == ("restic-bko", "backup"):
                fs[f"{T}/plain"]["mode"] = 0o600

        self.main(fault=fault)
        self.assertEqual(sorted(self.failing()), ["restic-bko", "restic-to-rustic", "tools"])
        self.assertIn("snapshot nodes differ: mode 1", self.rows["tools"][0])

    def test_a_socket_in_a_snapshot(self):
        def fault(name, verb, repo, fs):
            if (name, verb) == ("restic-bko", "backup"):
                fs[f"{T}/socket"]["kept"] = True

        self.main(fault=fault)
        self.assertEqual(sorted(self.failing()), ["tools"])
        for d in ("restic-bko", "restic-to-rustic"):
            self.assertIn(f"sockets: {d}: socket node in snapshot: ", "; ".join(self.rows["tools"]))


class Trees(Main):
    """tree_reader(): rustic-bko's bytes only where they have the blob's ID."""

    def nodes(self, w, repo):
        contents = {}
        self.out = io.StringIO()
        with mock.patch.object(subprocess, "run", w.run), mock.patch.dict(os.environ, w.env), \
                contextlib.redirect_stdout(self.out):
            return list(FSRT.snapshot_nodes(repo, contents).items()), contents

    def repository(self, by, **world):
        w = World(tempfile.mkdtemp(dir=self.tmp), **world)
        repo = w.tmp / "repo"
        w.fs["/s/src"] = {p: {**e, "ctime": 0} for p, e in source().items()}
        for args in (["init"], ["backup", "/s/src"]):
            w.archiver(by, ["-r", str(repo), *args], FSRT.env())
        r = json.loads((repo / "repo").read_text())
        want, contents = [], {}

        def walk(tree, pre):   # every node as its tree blob has it, parents before children
            for n in json.loads(r["trees"][tree])["nodes"]:
                sub, content = n.pop("subtree", None), n.pop("content", None)
                want.append((pre + n["name"], n))
                if n["type"] == "file":
                    contents[pre + n["name"]] = content
                if sub:
                    walk(sub, f"{pre}{n['name']}/")

        walk(r["snapshots"][0]["tree"], "")
        w.starts.clear()
        return w, repo, (want, contents), len(r["trees"])

    def test_every_node_of_either_archivers_snapshot(self):
        for by in ("restic-bko", "rustic-bko"):
            w, repo, want, trees = self.repository(by)
            self.assertEqual(self.nodes(w, repo), want, by)
            self.assertEqual(w.starts, {("restic-bko", "cat masterkey"): 1, ("restic-bko", "snapshots"): 1,
                                        ("rustic-bko", "cat tree-blob"): trees}, by)
            self.assertEqual(self.out.getvalue(), "")

    def test_other_bytes_than_the_ids_are_read_with_restic(self):
        seen = []

        def spoiled(tree, blob):   # the fourth tree read comes back with a mode changed
            seen.append(tree)
            return blob.replace('"mode": ', '"mode": 1', 1) if len(seen) == 4 else blob

        w, repo, want, trees = self.repository("rustic-bko", tree_blob=spoiled)
        self.assertEqual(self.nodes(w, repo), want)
        self.assertEqual((w.starts["rustic-bko", "cat tree-blob"], w.starts["restic-bko", "cat blob"]), (4, trees - 3))
        self.assertEqual(self.out.getvalue(), f"  repo: rustic-bko didn't give tree {seen[3]} (exit 0: ): "
                                              "restic-bko reads the trees\n")

    def test_no_rustic_or_one_that_can_not(self):
        for none in ({"return_value": "/nonexistent/rustic-bko"}, {"side_effect": SystemExit("no rustic-bko build")}):
            w, repo, want, trees = self.repository("restic-bko")
            with mock.patch.object(FSRT.compare, "rustic_exe", **none):
                self.assertEqual(self.nodes(w, repo), want)
            self.assertEqual(w.starts, {("restic-bko", "snapshots"): 1, ("restic-bko", "cat blob"): trees})
        w, repo, want, trees = self.repository("restic-bko", tree_blob=lambda tree, blob: {}[tree])
        self.assertEqual(self.nodes(w, repo), want)
        self.assertEqual((w.starts["rustic-bko", "cat tree-blob"], w.starts["restic-bko", "cat blob"]), (1, trees))
        self.assertIn("(exit 1: ", self.out.getvalue())


class Identity(Main):
    """SPEC3 2 ($BKO_OLD_RESTIC): three snapshots of one repository, one more start for its key."""

    def old(self, **kw):
        return self.main(env={"BKO_OLD_RESTIC": f"{self.tmp}/bin/restic-old"}, **kw)

    def test_the_three_snapshots_read_with_one_key(self):
        res = self.old()
        self.assertEqual(self.failing(), {})
        self.assertEqual((res["identity"]["files"], res["identity"]["failures"]), (5, []))
        self.assertEqual((self.w.starts["restic-bko", "cat masterkey"], self.w.starts["restic-bko", "cat blob"]), (3, 0))

    def test_with_no_old_build_rustic_is_compared_all_the_same(self):
        res = self.main(env={"BKO_OLD_RESTIC": "none"})
        self.assertEqual({k: res["identity"][k] for k in ("old_restic", "files", "failures", "bko-rustic exit")},
                         {"old_restic": None, "files": 5, "failures": [], "bko-rustic exit": 0})
        self.assertEqual((self.w.starts["rustic-bko", "backup"], self.w.starts["restic-old", "backup"]), (2, 0))
        self.assertIn("5 files, 5 blobs: rustic-bko gives (no old restic-bko) restic-bko's\n", self.out.getvalue())
        self.assertEqual(self.failing(), {})        # (run-all.sh has the SKIP row for the old build)

        def fault(name, verb, repo, fs):
            if (name, verb, repo.name) == ("rustic-bko", "backup", "identity"):
                fs[f"{T}/plain"]["sha256"] = "cd" * 32

        with tempfile.TemporaryDirectory(prefix="fsrt-") as t:
            self.tmp = os.path.realpath(t)
            res = self.main(env={"BKO_OLD_RESTIC": "none"}, fault=fault)
            self.assertRegex(res["identity"]["failures"][0], rf"^bko-rustic: \S+/{T}/plain: 1 blobs, not restic-bko's 1$")
            self.assertEqual(list(self.failing()), ["tools"])
            os.chdir("/")

    def test_a_file_the_old_build_stored_otherwise(self):
        def fault(name, verb, repo, fs):
            if (name, verb) == ("restic-old", "backup"):
                fs[f"{T}/plain"]["sha256"] = "cd" * 32

        self.old(fault=fault)
        self.assertEqual(list(self.failing()), ["tools"])
        (check,) = self.rows["tools"]
        self.assertRegex(check, rf"^snapshot identity: bko-old: \S+/{T}/plain: 1 blobs, not restic-bko's 1$")


if __name__ == "__main__":
    unittest.main()
