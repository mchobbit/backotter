"""gate:selftest's key holds what the unit tests read (script audit issues 17 and 25): the Linux
stick's own files, HoltTest1's drivers, bko-holt's corpus and the rest.  Those tests run in that
layer alone, so an edit of one of these files makes it due.  No host."""

import ast
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))   # (test_plan.py says why)
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import SCOPE, excluded, keys   # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
LAYERS = "testvm/test2/gate/layers.json"


class Edited(keys.TreeSource):
    """The checkout with one file edited."""
    edited = None

    def read(self, path):
        data = super().read(path)
        return data + b"# edited\n" if path == self.edited else data


def harness(edited=None):
    src = Edited(REPO)
    src.edited = edited
    return keys.resolve("gate:selftest", src, {}, keys.Specs(src), {"set": None, "rustic_set": None}).groups["harness"]


class StickLayer(unittest.TestCase):
    def test_an_edit_of_each_file_moves_the_key(self):
        files = [p for p in keys.TreeSource(REPO).files() if p.startswith("stick/layer/")]
        self.assertIn("stick/layer/usr/local/bin/bko-stick-backup", files)
        now = harness()
        self.assertEqual(now, harness())
        for p in ("stick/layer/usr/local/bin/bko-stick-backup", "stick/layer/usr/local/bin/bko-store",
                  "stick/layer/usr/lib/backotter/lowmem-zram"):
            self.assertNotEqual(harness(p), now, p)
        self.assertEqual(sorted(files), [p for p in keyed() if p.startswith("stick/layer/")])


def git(root, *args):
    r = subprocess.run(["git", "-C", root, *args], capture_output=True, text=True)
    if r.returncode != 0:
        raise unittest.SkipTest(f"no git checkout here: {r.stderr.strip()[:200]}")
    return r.stdout


def kept(root):
    """The files of the checkout ROOT that git tracks, or would: not what a build leaves there and
    a .gitignore names, which is in no commit and no dirty map."""
    names = git(root, "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", *SCOPE).split("\0")
    return sorted({p for p in names if p and not excluded(p) and os.path.lexists(os.path.join(root, p))})


def keyed(root=REPO):
    """The files of the checkout ROOT in gate:selftest's key, sorted."""
    src = keys.TreeSource(root)
    e = keys.Specs(src).get("gate").entry("selftest")
    globs = [x.lstrip("?").removeprefix("tree:") for g in ("harness", "judge") for x in e[g]]
    rx = [keys.glob_re(g) for g in globs]
    return [p for p in src.files() if any(r.match(p) for r in rx)]


def named(path):
    """What the Python source PATH may name: its strings, and each join()'s constant parts."""
    with open(path, encoding="utf-8") as f:
        for n in ast.walk(ast.parse(f.read())):
            if isinstance(n, ast.Constant) and isinstance(n.value, str):
                yield n.value.strip("/")
            elif isinstance(n, ast.Call) and getattr(n.func, "attr", "") == "join":
                yield "/".join(a.value for a in n.args if isinstance(a, ast.Constant) and isinstance(a.value, str))


class WhatTheTestsRead(unittest.TestCase):
    def test_a_driver_a_dump_and_the_others_are_keyed(self):
        """One file of each kind the tests read."""
        now = harness()
        for p in ("testvm/holttest1d/ht1.sh", "testvm/holttest1d/ht1-bsd.sh", "testvm/holttest1d/ht1-tu.sh", "testvm/holttest1d/ht1-illumos-be.sh",
                  "holt/tests/corpus/oi2610-bios/src.json", "holt/src/load/jsonout.rs", "stick/boot-test.py", "testvm/realworld/backshot1/bs1-common",
                  "testvm/compare/boot-state.sh", "testvm/og2/og2-host", "testvm/test2/gate/loop.sh", "testvm/test2/guest/job.sh", "testvm/vm-update"):
            self.assertIsNotNone(keys.TreeSource(REPO).read(p), p)
            self.assertNotEqual(harness(p), now, p)

    def test_every_file_a_unit_test_names_is_keyed(self):
        """A repo file, or a directory with the files below it, that a unit test's source spells out."""
        have, files, dirs = set(keyed()), set(kept(REPO)), {}
        for p in files:
            for i in range(1, p.count("/") + 1):
                dirs.setdefault(p.rsplit("/", i)[0], []).append(p)
        gone = {}
        for d in ("test2", "backshot2", "og2"):
            d = os.path.join(REPO, "testvm", d, "tests")
            for t in sorted(x for x in os.listdir(d) if x.endswith(".py")):
                for n in named(os.path.join(d, t)):
                    for p in [n] if n in files else dirs.get(n, ()) if "/" in n and n != "testvm/test2" else ():
                        if p not in have:
                            gone.setdefault(p, set()).add(t)
        self.assertEqual([(p, sorted(gone[p])) for p in sorted(gone)[:9]], [], f"{len(gone)} files not in gate:selftest's harness (gate/layers.json)")

    def test_what_a_build_leaves_is_no_file_of_it(self):
        """og2 self-test and cargo leave these in a checkout, and git status shows nothing."""
        top = tempfile.mkdtemp(prefix="t2-selftest-key-")
        self.addCleanup(shutil.rmtree, top, True)
        for p in [LAYERS, ".gitignore", "holt/.gitignore", "holt/Cargo.toml"] + [p for p in kept(REPO) if p.startswith("testvm/og2/")]:
            os.makedirs(os.path.dirname(os.path.join(top, p)), exist_ok=True)
            shutil.copy(os.path.join(REPO, p), os.path.join(top, p))
        git(top, "init", "-q")
        before = kept(top)
        self.assertEqual(keyed(top), before)
        self.assertIn("testvm/og2/targets/Cargo.toml", before)
        left = ["testvm/og2/targets/Cargo.lock", "testvm/og2/targets/target/debug/x.json", "testvm/og2/targets/target/x.rs", "testvm/og2/fuzz/target/x.sh",
                "testvm/og2/fuzz/holt/target/x.rs", "testvm/og2/fuzz/holt/corpus/dump/x", "holt/target/debug/x.rs"]
        for p in left:
            os.makedirs(os.path.dirname(os.path.join(top, p)), exist_ok=True)
            with open(os.path.join(top, p), "w", encoding="utf-8") as f:
                f.write("x\n")
        self.assertIn(left[0], keys.TreeSource(top).files())     # (a source of keys has them)
        self.assertEqual((kept(top), keyed(top)), (before, before))
        with open(os.path.join(top, "testvm/og2/new-tool"), "w", encoding="utf-8") as f:
            f.write("x\n")
        self.assertEqual(kept(top), sorted(before + ["testvm/og2/new-tool"]))     # (not committed yet)


if __name__ == "__main__":
    unittest.main()
