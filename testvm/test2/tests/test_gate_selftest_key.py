"""gate:selftest's key holds what the unit tests read (script audit issues 17 and 25): the Linux
stick's own files, HoltTest1's drivers, bko-holt's corpus and the rest.  Those tests run in that
layer alone, so an edit of one of these files makes it due.  No host."""

import ast
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))   # (test_plan.py says why)
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import keys   # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))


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


def keyed():
    """The repo files in gate:selftest's key, sorted."""
    src = keys.TreeSource(REPO)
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
        have, files, dirs = set(keyed()), set(keys.TreeSource(REPO).files()), {}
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


if __name__ == "__main__":
    unittest.main()
