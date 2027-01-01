"""S2 `[bb]` P8/P9 (ottergrind2.md §4.2, §10, §15): the tree generator, the parity runner on the
stand-in layer, the two wrapper plants, their fork items and replay.

Nothing here touches a host, sudo, a loop device or a real tool: parity.FakeLayer (plain
directories, xattrs in a table beside them) and tests/parity/faketool.py (a stand-in restic-bko and
rustic-bko pair) only; the RealLayer's command lines are checked with subprocess mocked.  The local
proof of "a wrapper plant's fork item complete, PROMPT.md passing §15's check" is
test_plant_fork_item_and_prompt.  The farm proof waits for Bigfoot (real loop images, sudo -n,
the round's tools).

    cd testvm/og2/tests && python3 -m unittest test_og2_parity
"""

import ast
import errno
import io
import json
import os
import shutil
import subprocess
import sys
import unittest
from unittest import mock

import og2test
from og2lib import forkitem as FI, guard as G, jobs as J, parity as P, plants as PL, sig as SIG, trees as T

FAKETOOL = os.path.join(og2test.HERE, "parity", "faketool.py")
PLANTS = os.path.join(og2test.OG2_DIR, "plants")
P8, P9 = "s2-p8-xattr-empty", "s2-p9-mtime-nsec"


def read(p):
    with open(p, encoding="utf-8") as f:
        return f.read()


def load(p):
    return json.loads(read(p))


class ParityCase(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        for stream in ("stdout", "stderr"):                    # the runner's progress lines
            q = mock.patch(f"sys.{stream}", new_callable=io.StringIO)
            q.start()
            self.addCleanup(q.stop)
        self.bin = os.path.join(self.tmp, "bin")
        os.makedirs(self.bin)
        self.tools = {}
        for t in ("restic", "rustic"):
            p = os.path.join(self.bin, f"{t}-bko")
            with open(p, "w") as f:
                f.write(f'#!/bin/sh\nexec "{sys.executable}" "{FAKETOOL}" --as {t} "$@"\n')
            os.chmod(p, 0o755)
            self.tools[t] = p
        self.keep = os.path.join(self.tmp, "keep")
        self.ramdir = os.path.join(self.tmp, "ramjob")

    def job(self, target, **params):
        return {"target": target, "params": dict({"seed": 5, "trees": 1}, **params), "tools": dict(self.tools),
                "wall_s": 900, "run": "r1", "job": "prop-x-001"}

    def run_job(self, target, tools=None, keep=None, **params):
        j = self.job(target, **params)
        if tools:
            j["tools"] = tools
        keep = keep or self.keep
        rc = P.host_job(j, keep, self.ramdir, layer=P.FakeLayer)
        raws = [json.loads(ln) for ln in read(os.path.join(keep, "findings.jsonl")).splitlines()] \
            if os.path.exists(os.path.join(keep, "findings.jsonl")) else []
        return rc, raws

    def wrapped(self, name, keep):
        spec = PL.load(name)
        tools = dict(self.tools)
        tools[spec["tool"]] = PL.install_wrap(spec, keep, self.tools[spec["tool"]])
        return spec, tools


class TreeTest(ParityCase):
    def test_generator_is_deterministic_and_replays_from_entries(self):
        for fs in T.FSES:
            for b in (False, True):
                a, c = T.generate(11, fs, b), T.generate(11, fs, b)
                self.assertEqual(a, c)
                self.assertEqual(json.loads(json.dumps(a)), a)
                self.assertEqual(T.valid(a), [])
                self.assertNotEqual(T.generate(12, fs, b)["entries"], a["entries"])
        tree = T.generate(7, "xfs")
        only = {"entries": tree["entries"]}                    # no seed, no generator: entries alone
        recs = []
        for k, t in enumerate((tree, only)):
            root = os.path.join(self.tmp, f"plant{k}")
            os.makedirs(root)
            lay = P.FakeLayer(self.tmp)
            self.assertEqual(T.plant(root, lay.restricted(t, root), fake_xattrs=True), [])
            recs.append(P.fake_record(root))
        a, b = recs
        self.assertEqual(sorted(a), sorted(b))
        self.assertEqual({k: (v["mode"], v.get("sha256"), v["xattrs"], v.get("target")) for k, v in a.items()},
                         {k: (v["mode"], v.get("sha256"), v["xattrs"], v.get("target")) for k, v in b.items()})
        self.assertEqual({k: v["mtime"] for k, v in a.items() if k != "."},
                         {k: v["mtime"] for k, v in b.items() if k != "."})

    def test_p9_draws_hit_every_boundary_per_fs_can(self):
        for fs in T.FSES:
            can = T.FS_CAN[fs]
            for seed in (0, 1, 2):
                es = T.generate(seed, fs, True)["entries"]
                files = [e for e in es if e["kind"] == "file"]
                self.assertLessEqual(set(T.BOUNDARY_SIZES) | {0, 1}, {e["size"] for e in files})
                for edge in (T.CHUNK_MIN, T.CHUNK, T.CHUNK_MAX, T.PACK):
                    self.assertIn(edge - 1, {e["size"] for e in files})
                    self.assertIn(edge + 1, {e["size"] for e in files})
                holes = {(e["size"], json.dumps(e["holes"])) for e in files if e["holes"]}
                self.assertEqual(holes, {(s, json.dumps(h)) for s, h in T.BOUNDARY_HOLES})
                mt = {e["mtime_ns"] for e in es if "mtime_ns" in e}
                want = {0, -T.NS, -1, ((1 << 31) - 1) * T.NS, (1 << 31) * T.NS, (1 << 32) * T.NS,
                        can["mtime_max_s"] * T.NS, T.PLAIN_MTIME_NS + T.NSEC_MAX}
                self.assertLessEqual(want, mt, fs)
                self.assertTrue(all(can["mtime_min_s"] * T.NS <= m <= can["mtime_max_s"] * T.NS + T.NSEC_MAX for m in mt))
                ids = {e["uid"] for e in es if "uid" in e}, {e["gid"] for e in es if "gid" in e}
                for got in ids:
                    self.assertLessEqual(set(T.BOUNDARY_IDS), got)
                    self.assertTrue(all(0 <= v <= can["uid_max"] for v in got))
                xs = [(n, T.xlen(v)) for e in es for n, v in (e.get("xattrs") or {}).items() if n.startswith("user.")]
                self.assertIn(("user.x", 0), xs)
                self.assertTrue(any(len(n) == 255 and ln == 0 for n, ln in xs))
                self.assertTrue(any(len(n) == 255 for n, _ in xs))
                self.assertEqual(max(ln for _, ln in xs), {"ext4": 4040, "xfs": 65536, "btrfs": 16222}[fs])
                self.assertTrue(all(len(n) <= can["xattr_name_max"] for n, _ in xs))
                links = [e for e in es if e["kind"] == "symlink"]
                self.assertEqual(max(len(e["to"]) // 2 for e in links), can["symlink_max"])
        self.assertEqual(T.FS_CAN["xfs"]["xattr_value_max"], 64 * 1024)

    def test_p8_draws_stay_inside_fs_can_and_reach_boundaries(self):
        for fs in T.FSES:
            can = T.FS_CAN[fs]
            seen_mt, seen_x = set(), set()
            for seed in range(50):
                es = T.generate(seed, fs)["entries"]
                self.assertTrue(any(n.startswith("user.") and T.xlen(v) == 0 for e in es
                                    for n, v in (e.get("xattrs") or {}).items()), (fs, seed))
                self.assertEqual(max(len(e["to"]) // 2 for e in es if e["kind"] == "symlink"), can["symlink_max"])
                for e in es:
                    m = e.get("mtime_ns")
                    if m is not None:
                        self.assertTrue(can["mtime_min_s"] * T.NS <= m <= can["mtime_max_s"] * T.NS + T.NSEC_MAX)
                        seen_mt.add(T.mtime_class(m, fs))
                    for n, v in (e.get("xattrs") or {}).items():
                        self.assertLessEqual(len(n), can["xattr_name_max"])
                        seen_x.add(T.xattr_class(n, T.xlen(v)))
                    self.assertTrue(T.xattrs_fit(fs, e.get("xattrs") or {}), (fs, seed, e["i"]))
            self.assertLessEqual({"negative", "negative-nsec", "plain", "post-2038"}, seen_mt)
            self.assertLessEqual({"empty", "max"}, seen_x)

    def test_limits_are_the_kernels(self):
        """The longest value a real filesystem of parity.MKFS's took (probed on clementi, Linux 7.2.12: one
        byte more is ENOSPC, on xfs E2BIG from the VFS), by the name's length."""
        names = ("user.x", "user.abcd", "user.abcde", "user." + "n" * 250, "trusted.x", "security.zz")
        for fs, want in (("ext4", (4040, 4040, 4036, 3792, 4040, 4040)), ("xfs", (65536,) * 6),
                         ("btrfs", (16222, 16219, 16218, 15973, 16219, 16217))):
            self.assertEqual(tuple(T.xattr_room(fs, n) for n in names), want)
            self.assertEqual(max(T.xattr_room(fs, n) for n in names), T.FS_CAN[fs]["xattr_value_max"])
            for n, ln in zip(names, want):
                self.assertTrue(T.xattrs_fit(fs, {n: {"len": ln, "fill": 1}}))
                self.assertFalse(T.xattrs_fit(fs, {n: {"len": ln + 1, "fill": 1}}))
        self.assertEqual({fs: T.FS_CAN[fs]["mtime_max_s"] for fs in ("ext4", "xfs")},
                         {"ext4": 15032385535, "xfs": 16299260424})
        self.assertEqual({fs: T.FS_CAN[fs]["symlink_max"] for fs in T.FSES}, {"ext4": 4095, "xfs": 1023, "btrfs": 4095})
        self.assertIn(["-b", "4096"], [P.MKFS["ext4"][i:i + 2] for i in range(len(P.MKFS["ext4"]))])

    def test_fit_cuts_the_longest_and_drops_no_name(self):
        want = {"user.big": 4040, "user.a": 0, "user." + "n" * 250: 150, "user.c": 4040}
        got = T.fit_xattrs("ext4", want)
        self.assertEqual(list(got), list(want))
        self.assertEqual((got["user.a"], got["user." + "n" * 250]), (0, 150))
        self.assertTrue(got["user.big"] > 3000 and got["user.c"] == 0)
        self.assertEqual(sum(T.xattr_cost("ext4", n, ln) for n, ln in got.items()), T.EXT4_XATTRS)   # full
        for fs in ("xfs", "btrfs"):                            # no shared block: nothing cut
            w = {n: T.xattr_room(fs, n) for n in want}
            self.assertEqual(T.fit_xattrs(fs, w), w)

    def test_cuts_are_counted_in_the_tree(self):
        cuts = {fs: [T.generate(s, fs)["cut"].get("xattr-value", 0) for s in range(50)] for fs in T.FSES}
        self.assertTrue(any(cuts["ext4"]))
        self.assertFalse(any(cuts["xfs"] + cuts["btrfs"]))
        self.assertEqual([T.generate(s, "ext4", True)["cut"] for s in range(5)], [{}] * 5)

    def test_short_writes_are_finished_or_fail(self):
        tree = {"fs": "ext4", "entries": [{"i": 0, "kind": "file", "path": b"f".hex(), "size": 5000, "fill": 9}]}
        real, left = os.pwrite, [10 ** 9]

        def pwrite(fd, b, pos):
            if not left[0]:
                raise OSError(errno.ENOSPC, "No space left on device")
            n = real(fd, bytes(b[:min(1000, left[0])]), pos)
            left[0] -= n
            return n
        with mock.patch.object(T.os, "pwrite", pwrite):
            self.assertEqual(T.plant(self.tmp, tree), [])
            with open(os.path.join(self.tmp, "f"), "rb") as f:
                self.assertEqual(f.read(), T.data(9, 5000))
            left[0], refused = 1500, []
            self.assertEqual([i for i, _ in T.plant(self.tmp, tree, refused=refused)], [0])    # a full disk
            self.assertEqual(refused, [])

    def test_planter_tells_a_documented_refusal_from_a_failure(self):
        ino = {"mode": 0o600, "mtime_ns": T.PLAIN_MTIME_NS}
        big, ok = {"user.a": "", "user.m": {"len": 4044, "fill": 1}, "user.z": "01"}, {"user.m": {"len": 4040, "fill": 1}}
        tree = {"fs": "ext4", "entries": [
            {"i": 0, "kind": "symlink", "path": b"over".hex(), "to": (b"x" * 4096).hex()},
            {"i": 1, "kind": "symlink", "path": b"within".hex(), "to": (b"x" * 4095).hex()},
            dict(ino, i=2, kind="file", path=b"f2".hex(), size=0, fill=1, xattrs=big),
            dict(ino, i=3, kind="file", path=b"f3".hex(), size=0, fill=1, xattrs=ok)]}
        took = []

        def symlink(to, name, dir_fd=None):
            raise OSError(errno.ENAMETOOLONG, "File name too long")

        def setxattr(o, n, v):
            if len(v) > 1000:
                raise OSError(err[0], "refused")
            took.append((n, len(v)))
        err = [errno.ENOSPC]
        for k, (tr, wfails, wrefused) in enumerate((
                (tree, [1, 3], [(0, "symlink"), (2, "xattr")]),
                ({"entries": tree["entries"]}, [0, 1, 2, 3], []))):      # no fs said: no limit known
            root = os.path.join(self.tmp, f"refuse{k}")
            os.makedirs(root)
            refused = []
            del took[:]
            with mock.patch.object(T.os, "symlink", symlink), \
                    mock.patch.object(T.os, "setxattr", setxattr, create=True):
                fails = T.plant(root, tr, refused=refused)
            self.assertEqual([i for i, _ in fails], wfails)
            self.assertEqual([r[:2] for r in refused], wrefused)
            self.assertEqual(took, [("user.a", 0)] + [("user.z", 1)] * (k == 0))     # the others still set
        err[0] = errno.EIO                                     # another errno: a failure, past the limit or not
        root = os.path.join(self.tmp, "refuse-eio")
        os.makedirs(root)
        refused = []
        with mock.patch.object(T.os, "setxattr", setxattr, create=True):
            fails = T.plant(root, dict(tree, entries=tree["entries"][2:]), refused=refused)
        self.assertEqual(([i for i, _ in fails], refused), ([2, 3], []))

    def test_value_classes(self):
        self.assertEqual(T.mtime_class(-1), "negative-nsec")
        self.assertEqual(T.mtime_class(-T.NS), "negative")
        self.assertEqual(T.mtime_class(15032385535 * T.NS, "ext4"), "fs-max")
        self.assertEqual(T.mtime_class((1 << 31) * T.NS, "xfs"), "2^31")
        self.assertEqual(T.xattr_class("user.x", 0), "empty")
        self.assertEqual(T.xattr_class("user." + "n" * 250, 3), "name-255")
        self.assertEqual(T.xattr_attr("user.abc"), "user.*")
        self.assertEqual(T.xattr_attr("system.posix_acl_access"), "system.posix_acl_access")
        self.assertEqual(T.size_class(T.PACK + 1), "pack-edge")
        self.assertEqual(T.id_class(UNNAMED := T.UNNAMED_ID), "unnamed")
        self.assertEqual(UNNAMED, 54321)

    def test_shrinker_drops_entries_then_halves_numbers(self):
        tree = T.generate(3, "ext4")

        def has_empty(t):
            return any(T.xlen(v) == 0 for e in t["entries"] for n, v in (e.get("xattrs") or {}).items()
                       if n.startswith("user."))
        self.assertTrue(has_empty(tree))
        sh = T.Shrinker(has_empty, budget=400)
        small = sh.shrink(tree)
        self.assertTrue(has_empty(small))
        self.assertEqual(len(small["entries"]), 1)
        e = small["entries"][0]
        self.assertEqual(e.get("mtime_ns", T.PLAIN_MTIME_NS), T.PLAIN_MTIME_NS)
        self.assertIn(e.get("size", 0), (0,))
        self.assertLessEqual(sh.runs, 400)

        def big_mtime(t):
            return any((x.get("mtime_ns") or 0) > (1 << 32) * T.NS for x in t["entries"])
        t2 = {"entries": [{"i": 0, "kind": "file", "path": b"f".hex(), "size": 5, "holes": [], "fill": 1,
                           "mtime_ns": 15032385535 * T.NS}, {"i": 1, "kind": "dir", "path": b"d".hex()}]}
        s2 = T.Shrinker(big_mtime, budget=200).shrink(t2)
        self.assertEqual(len(s2["entries"]), 1)
        self.assertGreater(s2["entries"][0]["mtime_ns"], (1 << 32) * T.NS)
        self.assertLess(s2["entries"][0]["mtime_ns"], 15032385535 * T.NS)
        self.assertEqual(s2["entries"][0]["size"], 0)

    def test_planter_cli(self):
        tf = os.path.join(self.tmp, "t.json")
        root = os.path.join(self.tmp, "r")
        os.makedirs(root)
        tree = P.FakeLayer(self.tmp).restricted(T.generate(1, "btrfs"), root)
        with open(tf, "w") as f:
            json.dump(tree, f)
        r = subprocess.run([sys.executable, os.path.join(og2test.OG2_DIR, "og2lib", "trees.py"), "plant", tf, root,
                            "--fake-xattrs"], capture_output=True, text=True)
        self.assertEqual((r.returncode, json.loads(r.stdout)), (0, {"fails": [], "refused": []}), r.stderr)
        bad = dict(tree, entries=[{"i": 0, "kind": "file", "path": b"../x".hex(), "size": 0}])
        with open(tf, "w") as f:
            json.dump(bad, f)
        r = subprocess.run([sys.executable, os.path.join(og2test.OG2_DIR, "og2lib", "trees.py"), "plant", tf, root],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)
        self.assertFalse(os.path.exists(os.path.join(self.tmp, "x")))


class RunnerTest(ParityCase):
    def test_mkfs_table_is_fs_roundtrips(self):
        with open(os.path.join(og2test.TESTVM, "compare", "fs_roundtrip.py")) as f:
            mod = ast.parse(f.read())
        table = next(ast.literal_eval(n.value) for n in mod.body if isinstance(n, ast.Assign)
                     and any(getattr(t, "id", None) == "MKFS" for t in n.targets))
        pinned = {"ext4": ["-b", "4096"]}                      # what its 4 GiB images get unasked
        for fs, argv in P.MKFS.items():
            self.assertEqual(argv, table[fs] + pinned.get(fs, []))

    @unittest.skipUnless(sys.platform == "linux", "paths past PATH_MAX, os.listxattr")
    def test_record_tree_reads_past_path_max(self):
        root = os.path.join(self.tmp, "deep")
        os.makedirs(root)
        self.assertNotIn("deep", P.record_tree(root))
        deep = [b"deep/" + b"/".join([b"d%02d" % k + b"x" * 57 for k in range(n)]) for n in range(1, 72)]
        ino = {"kind": "file", "size": 3, "fill": 1}
        entries = [dict(ino, path=b"top"), {"kind": "hardlink", "path": b"top2", "to": b"top".hex()},
                   {"kind": "dir", "path": b"deep"}] + [{"kind": "dir", "path": p} for p in deep]
        entries += [dict(ino, path=deep[-1] + b"/leaf"),
                    {"kind": "hardlink", "path": deep[-1] + b"/leaf2", "to": (deep[-1] + b"/leaf").hex()}]
        entries = [dict(e, i=i, path=e["path"].hex()) for i, e in enumerate(entries)]
        self.assertGreater(len(deep[-1]), 4096)
        self.assertEqual(T.plant(root, {"entries": entries}), [])
        with self.assertRaises(OSError):
            P.fsmeta().record(root)
        cwd = os.getcwd()
        rec = P.record_tree(root)
        self.assertEqual(os.getcwd(), cwd)
        self.assertEqual(set(rec), {"."} | {os.fsdecode(bytes.fromhex(e["path"])) for e in entries})
        leaf = os.fsdecode(deep[-1] + b"/leaf")
        self.assertEqual((rec[leaf]["type"], rec[leaf]["size"], rec[leaf]["mtime"]),
                         ("file", 3, T.PLAIN_MTIME_NS + entries[-2]["i"]))
        self.assertEqual((rec[leaf]["links"], rec["top"]["links"]), ([leaf, leaf + "2"], ["top", "top2"]))
        for e in rec.values():
            e.pop("atime")
        plain = os.path.join(root, "deep", os.fsdecode(deep[0][5:]))
        shutil.rmtree(plain)
        short, want = P.record_tree(root), P.fsmeta().record(root)      # a shallow tree: fsmeta's own
        self.assertEqual({k: dict(v, atime=0) for k, v in short.items()}, {k: dict(v, atime=0) for k, v in want.items()})

    def xattr_findings(self, b, a):
        """restore_findings of one directory with xattrs B and its restore with A: [(kind, attr, class, evidence)]."""
        e = {"type": "dir", "mode": 0o755, "uid": 0, "gid": 0, "mtime": 1, "atime": 1, "flags": 0}
        raws = P.restore_findings("btrfs", "restic->rustic", "rustic", 0, "", {"d": dict(e, xattrs=b)},
                                  {"d": dict(e, xattrs=a)}, {"rustic": "v"})
        self.assertEqual(len({SIG.of(r)[2] for r in raws}), len(raws))
        return [tuple(r["fields"][k] for k in ("fsmeta_kind", "attr", "value_class")) + (r["evidence"],) for r in raws]

    def test_unreadable_xattrs_are_named(self):
        eio, eperm = (P.fsmeta().UNREADABLE + x.hex() for x in (b"EIO", b"EPERM"))
        acl = "system.posix_acl_access"
        for b, a, vc, text in ((eio, eio, "plain", "source unreadable (EIO), restored unreadable (EIO)"),
                               (eio, eperm, "plain", "source unreadable (EIO), restored unreadable (EPERM)"),
                               (eio, "31", "plain", "source unreadable (EIO), restored 1 bytes"),
                               (eio, None, "plain", "source unreadable (EIO), restored absent"),
                               ("", eio, "empty", "source 0 bytes, restored unreadable (EIO)"),       # the source's class
                               (None, eio, "extra", "source absent, restored unreadable (EIO)")):
            got = self.xattr_findings(*({} if v is None else {acl: v} for v in (b, a)))
            self.assertEqual(got, [("acl", acl, vc, [f"acl: d: {acl}: {text}"])])

    def test_unreadable_xattr_beside_another_of_its_kind(self):
        eio, dacl = P.fsmeta().UNREADABLE + b"EIO".hex(), "system.posix_acl_default"
        acl = "system.posix_acl_access"
        got = self.xattr_findings({acl: eio, dacl: "3132", "user.a": "31"}, {acl: eio, "user.a": "31"})
        self.assertEqual([g[:3] + (set(g[3]),) for g in got],
                         [("acl", acl, "plain", {f"acl: d: {acl}: source unreadable (EIO), restored unreadable (EIO)"}),
                          ("acl", dacl, "plain", {f"acl: d: {dacl}: source 2 bytes, restored absent"})])

    def test_unreadable_xattrs_class_is_not_the_markers_length(self):
        # An unknown length (None), whatever the marker's: xattr_class then goes by the name alone.
        long = "user." + "n" * 250
        eio = P.fsmeta().UNREADABLE + b"EIO".hex()
        with mock.patch.object(P.T, "xattr_class", wraps=T.xattr_class) as xc:
            got = self.xattr_findings({"user.x": eio, long: eio}, {"user.x": eio, long: eio})
        self.assertEqual([g[:3] for g in got], [("user-xattr", "user.*", "name-1"), ("user-xattr", "user.*", "name-255")])
        self.assertEqual({c.args[1] for c in xc.call_args_list}, {None})

    def test_honest_pair_finds_nothing(self):
        for target in ("bb.P8.ext4", "bb.P9.btrfs"):
            keep = os.path.join(self.tmp, "k-" + target)
            rc, raws = self.run_job(target, keep=keep)
            self.assertEqual((rc, raws), (0, []), target)
            s = load(os.path.join(keep, "artifacts", "parity.json"))
            self.assertEqual((s["trees"], s["findings"], s["cases"]), (1, 0, 0))
            self.assertFalse(os.path.exists(os.path.join(self.ramdir, "parity", "mnt")))   # cleaned up

    def test_four_directions_parity_and_tools_by_path(self):
        lay = P.FakeLayer(os.path.join(self.tmp, "w"))
        os.makedirs(lay.work)
        P.write_key(os.path.join(lay.work, "key"))
        res = P.run_tree(T.generate(2, "xfs"), list(P.ALL), self.tools, {"restic": "r", "rustic": "u"}, lay,
                         lay.work, log=lambda s: None)
        self.assertEqual(res, {})
        tools = [c for c in lay.calls if c[0] == "tool"]
        restores = [(c[1], [a for a in c[2] if a.startswith("latest:")]) for c in tools if "restore" in c[2]]
        self.assertEqual(sorted(c[0] for c in restores), ["restic-bko", "restic-bko", "rustic-bko", "rustic-bko"])
        repos = [c[2][c[2].index("-r") + 1].rsplit("/", 1)[1] for c in tools if "restore" in c[2]]
        self.assertEqual(sorted(zip([c[0] for c in restores], repos)),
                         [("restic-bko", "restic"), ("restic-bko", "rustic"), ("rustic-bko", "restic"),
                          ("rustic-bko", "rustic")])
        self.assertTrue(all("--password-file" in c[2] for c in tools))
        self.assertEqual(sum(1 for c in lay.calls if c[0] == "make_fs" and c[1] == "dst"), 4)

    def test_harness_on_bad_target_tools_or_plant_failure(self):
        self.assertEqual(P.host_job(self.job("bb.P8.zfs"), self.keep, self.ramdir, layer=P.FakeLayer), 2)
        j = self.job("bb.P8.ext4")
        j["tools"] = {"restic": "restic-bko", "rustic": self.tools["rustic"]}
        self.assertEqual(P.host_job(j, self.keep, self.ramdir, layer=P.FakeLayer), 2)

        class Broken(P.FakeLayer):
            def plant(self, tree, mp):
                return [(3, "symlink: ENAMETOOLONG")]
        self.assertEqual(P.host_job(self.job("bb.P8.ext4"), self.keep, self.ramdir, layer=Broken), 2)
        self.assertFalse(os.path.exists(os.path.join(self.keep, "findings.jsonl")))   # og2's own: no finding

    def test_limits_are_reported(self):
        class Refusing(P.FakeLayer):
            def plant(self, tree, mp):
                fails = super().plant(tree, mp)
                self.refused = [(3, "symlink", "symlink b'a/long': ENAMETOOLONG")]
                return fails
        with mock.patch.object(P.T, "generate", lambda *a, _g=T.generate: dict(_g(*a), cut={"xattr-value": 2})):
            self.assertEqual(P.host_job(self.job("bb.P8.ext4", trees=2, directions=[P.PARITY]), self.keep, self.ramdir,
                                        layer=Refusing), 0)
        out = sys.stdout.getvalue()
        self.assertIn("  ext4 refused #3 symlink b'a/long': ENAMETOOLONG", out)
        self.assertIn("tree 1 (seed 6): 0 finding(s), 2 xattr-value cut, 1 symlink refused", out)
        self.assertEqual(load(os.path.join(self.keep, "artifacts", "parity.json"))["limits"],
                         {"cut": {"xattr-value": 4}, "refused": {"symlink": 2}})

    def test_no_sudo_is_harness_and_runs_nothing(self):
        calls = []

        def run(argv, **kw):
            calls.append(argv)
            return subprocess.CompletedProcess(argv, 1, "", "sudo: a password is required")
        with mock.patch.object(P.subprocess, "run", run), \
                mock.patch.object(P.subprocess, "Popen", side_effect=AssertionError("no root child")):
            self.assertEqual(P.host_job(self.job("bb.P8.ext4"), self.keep, self.ramdir), 3)
        self.assertEqual(calls, [["sudo", "-n", "true"]])

    def test_wall_stops_starting_trees(self):
        t = [1000.0]

        def clock():
            t[0] += 400
            return t[0]
        j = self.job("bb.P8.xfs", trees=None)
        j["wall_s"] = 1200
        self.assertEqual(P.host_job(j, self.keep, self.ramdir, layer=P.FakeLayer, clock=clock), 0)
        self.assertEqual(load(os.path.join(self.keep, "artifacts", "parity.json"))["trees"], 1)

    def test_real_layer_command_lines(self):
        """The RealLayer's argv (subprocess mocked: nothing runs): sudo -n everywhere, loops found by
        backing file and only this job's detached, tools by absolute path through sh -c."""
        work = os.path.join(self.tmp, "w")
        os.makedirs(os.path.join(work, "repos"))
        os.makedirs(self.keep)
        calls = []

        class Popen:
            pid = 4242
            n = 0

            def __init__(self, argv, **kw):
                calls.append(argv)
                Popen.n += 1
                self.pid = 4000 + Popen.n
                self.returncode = 0
                self.out = b""
                if argv[2:5] == ["losetup", "-f", "--show"]:
                    self.out = b"/dev/loop7\n"
                elif argv[2:4] == ["losetup", "-j"]:
                    self.out = f"/dev/loop7: [2049]:12 ({argv[4]})\n".encode()

            def communicate(self, timeout=None):
                return self.out, b""
        lay = P.RealLayer(work, self.keep, python="/usr/bin/python3")
        with mock.patch.object(P.subprocess, "Popen", Popen), \
                mock.patch.object(P.os.path, "ismount", lambda p: p.endswith("/mnt/src")):
            mp = lay.make_fs("src", "xfs", 320 << 20)
            self.assertEqual(mp, os.path.join(work, "mnt", "src"))
            lay.tool(self.tools["restic"], ["version"])
            with self.assertRaises(P.Harness):
                lay.tool("restic-bko", ["version"])
            lay.cleanup()
        self.assertTrue(all(c[:2] == ["sudo", "-n"] for c in calls))
        img = os.path.join(work, "img", "src.img")
        self.assertIn(["sudo", "-n", "losetup", "-f", "--show", img], calls)
        self.assertIn(["sudo", "-n", "mkfs.xfs", "-q", "-f", "/dev/loop7"], calls)
        self.assertIn(["sudo", "-n", "mount", "-o", "noatime", "/dev/loop7", mp], calls)
        self.assertIn(["sudo", "-n", "sh", "-c", 'exec "$0" "$@"', self.tools["restic"], "version"], calls)
        self.assertIn(["sudo", "-n", "umount", mp], calls)
        self.assertIn(["sudo", "-n", "losetup", "-j", img], calls)
        self.assertIn(["sudo", "-n", "losetup", "-d", "/dev/loop7"], calls)
        self.assertIn(["sudo", "-n", "rm", "-rf", "--one-file-system", "--", os.path.join(work, "repos")], calls)
        with open(os.path.join(self.keep, "loops")) as f:
            self.assertEqual(f.read(), f"{img}\t{mp}\n")
        with open(os.path.join(self.keep, "pids")) as f:
            pids = f.read().splitlines()
        self.assertTrue(pids and all(ln.endswith(" root") for ln in pids))
        self.assertFalse(os.path.exists(img))
        with self.assertRaises(P.Harness):
            lay.remove("/etc")


class PlantTest(ParityCase):
    def test_wrappers_pass_the_guard(self):
        for name in (P8, P9):
            self.assertIsNone(G.wrap_refusal(os.path.join(PLANTS, f"{name}.wrap")))
            spec = PL.load(name)
            self.assertEqual(PL.unit_of(spec)["cls"], "prop")
            self.assertIn(spec["target"], {u["target"] for u in J.CATALOG["S2bb"]})

    def found(self, name, target):
        keep = os.path.join(self.tmp, "keep-" + name)
        spec, tools = self.wrapped(name, keep)
        rc, raws = self.run_job(target, tools=tools, keep=keep)
        self.assertEqual(rc, 0)
        hits = PL.match(spec["expect"], raws)
        self.assertTrue(hits, raws[:2])
        return spec, keep, raws, hits

    def test_p8_plant_found_with_fork_and_case(self):
        spec, keep, raws, hits = self.found(P8, "bb.P8.ext4")
        for raw, s in hits:
            self.assertEqual(raw["fork"]["tool"], "rustic-bko")
            self.assertEqual(raw["fork"]["version"], "rustic-bko.fake 0.0.0+og2fake")
            self.assertTrue(raw["fields"]["direction"].endswith("->rustic-bko"))
            self.assertEqual(raw["fields"]["os"], "linux-host")
            case = load(os.path.join(keep, raw["input"]))
            self.assertEqual(set(case), {"v", "prop", "fs", "direction", "tree", "tools_versions", "seed", "target"})
            self.assertEqual((case["prop"], case["fs"], case["direction"]), ("P8", "ext4", raw["fields"]["direction"]))
            self.assertTrue(raw["evidence"] and raw["replay"].startswith("python3 files/parity.py replay input/"))
        self.assertFalse(any(r["fields"]["direction"].endswith("->restic-bko") for r in raws))

    def test_p9_plant_found(self):
        spec, keep, raws, hits = self.found(P9, "bb.P9.ext4")
        self.assertTrue(all(r["fork"]["tool"] == "restic-bko" for r, _ in hits))
        self.assertTrue(all(r["fields"]["attr"] == "mtime" for r in raws))

    def test_plant_fork_item_and_prompt(self):
        """The local proof of §15: a wrapper plant's fork item, written into a prove store, is
        complete (check_item) and its PROMPT.md passes check_prompt."""
        for name, target in ((P8, "bb.P8.ext4"), (P9, "bb.P9.ext4")):
            spec, keep, raws, hits = self.found(name, target)
            run = f"prove-{name}"
            store = PL.open_store(run, [name])
            out = {"plant": name, "run": run, "job": f"prove-{name}", "kind": "wrap", "harness": spec["harness"],
                   "target": spec["target"], "found": True, "sig": hits[0][1], "sigs": sorted({s for _, s in hits})}
            proof = PL.record(store, "testhost", keep, out)
            self.assertTrue(proof["found"])
            sig = hits[0][1]
            d = FI.write(sig, {"round": "T1", "host": "testhost", "os": "linux-host", "fs": "ext4",
                               "versions": "restic-bko.fake 0.0.0+og2fake, rustic-bko.fake 0.0.0+og2fake"},
                         replay_files=P.replay_files(), root=store, plant=True)
            self.assertEqual(FI.check_item(d), [])
            for f in ("parity.py", "trees.py", "fsmeta.py"):
                self.assertTrue(os.path.isfile(os.path.join(d, "files", f)))
            self.assertTrue(os.listdir(os.path.join(d, "input"))[0].endswith(".case"))
            notes = os.path.join(self.tmp, "notes-" + name)
            p = FI.prompt(notes, "L", "T1", {"restic": "r", "rustic": "u"}, "m@bigfoot.local", root=store)
            self.assertEqual(FI.check_prompt(p), [])
            self.assertIn(sig, read(p))
            self.assertFalse(os.path.exists(FI.items_dir()))                     # never OG2_ROOT's

    def test_fork_item_files_run_standalone(self):
        files = os.path.join(self.tmp, "item", "files")
        os.makedirs(files)
        for f in P.replay_files():
            shutil.copy2(f, files)
        r = subprocess.run([sys.executable, "-c", "import sys; sys.path.insert(0, sys.argv[1]); import parity; "
                            "print(parity.fsmeta_path()); print(parity.T.__file__)", files],
                           capture_output=True, text=True, cwd=self.tmp)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split(), [os.path.join(files, "fsmeta.py"), os.path.join(files, "trees.py")])

    def test_replay_case_fails_with_the_plant_and_passes_without(self):
        for name, target in ((P8, "bb.P8.ext4"), (P9, "bb.P9.ext4")):
            spec, keep, raws, hits = self.found(name, target)
            raw, sig = hits[0]
            case = load(os.path.join(keep, raw["input"]))
            _, tools = self.wrapped(name, os.path.join(self.tmp, "rk-" + name))
            res = P.replay_case(case, tools, os.path.join(self.tmp, "rw1-" + name), layer=P.FakeLayer)
            self.assertEqual(res["result"], "fail", res["tail"])
            self.assertIn(sig, res["sigs"])
            self.assertTrue(all(r["fields"]["direction"] == case["direction"] for r in res["findings"]))
            res = P.replay_case(case, self.tools, os.path.join(self.tmp, "rw2-" + name), layer=P.FakeLayer)
            self.assertEqual((res["result"], res["findings"]), ("pass", []), res["tail"])
        self.assertEqual(P.replay_case({"x": 1}, self.tools, os.path.join(self.tmp, "rw3"),
                                       layer=P.FakeLayer)["result"], "error")

    def test_minimize_case_keeps_the_sig(self):
        spec, keep, raws, hits = self.found(P8, "bb.P8.ext4")
        raw, sig = hits[0]
        case = load(os.path.join(keep, raw["input"]))
        _, tools = self.wrapped(P8, os.path.join(self.tmp, "mk"))
        small, tries = P.minimize_case(case, sig, tools, os.path.join(self.tmp, "mw"), layer=P.FakeLayer, budget=8)
        self.assertLessEqual(tries, 8)
        self.assertLess(len(small["tree"]["entries"]), len(case["tree"]["entries"]))
        res = P.replay_case(small, tools, os.path.join(self.tmp, "mw-check"), layer=P.FakeLayer)
        self.assertIn(sig, res["sigs"])

    def test_raw_findings_make_guest_fork_sigs(self):
        spec, keep, raws, hits = self.found(P8, "bb.P8.ext4")
        for raw in raws:
            r, fields, s = SIG.of(raw)
            self.assertEqual(set(fields), set(SIG.FIELDS["guest"]))
            self.assertEqual(s, SIG.make("guest", fields, raw["fork"]))
            self.assertIsNone(SIG.cause_key("guest", fields, raw["fork"]))        # a fork item, no fixer
