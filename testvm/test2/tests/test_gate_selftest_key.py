"""gate:selftest's key holds the Linux stick's own files (script audit issue 25): their unit tests
(test_stick_backup_store.py and others) run in that layer alone, so an edit of one makes it due.
No host."""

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
        spec = keys.Specs(keys.TreeSource(REPO)).get("gate").entry("selftest")["harness"]
        (tree,) = [x[len("tree:"):] for x in spec if x.startswith("tree:stick/")]
        self.assertEqual(keys.expand_glob(tree, files), sorted(files))


if __name__ == "__main__":
    unittest.main()
