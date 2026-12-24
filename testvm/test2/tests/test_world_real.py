"""The synthetic world of tests/fixtures/p2/world.py copies files of the real tree (REAL), for the
planner's tests to run on the real policy and estimates.  An edit of one moves no cell's key there:
test_report.py's goldens hold those keys, and gate-nothing-due.json was blessed again 26 times in
five weeks for an edit of classes.json and nothing else.  No host."""

import json
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
# (the farm these tests model, not the live table: test_plan.py says why)
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

import world                   # noqa: E402

CLASSES = "testvm/test2/classes.json"
WORDS = ("GateTest2 plan", "SticTest2 rel4 plan", "HoltTest2 plan", "GuestTest2 plan", "ImgTest2 plan")


class RealFiles(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-world-")
        cls.w = world.World(cls.tmp)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def keys(self):
        return {c.cell: dict(c.keys) for w in WORDS for c in self.w.plan(w).cells}

    def test_an_edit_of_one_moves_no_key(self):
        before = self.keys()
        self.assertIn("gate:selftest", before)
        for rel in world.REAL:
            text = self.w.read(rel)
            if rel == CLASSES:      # a script more that no cell's key needs, as commits add them
                doc = json.loads(text)
                doc["policy"]["unmapped_ignore"].append("testvm/make-another.sh")
                text = json.dumps(doc, indent=1)
            else:
                text += "\n" if rel.endswith(".json") else "\n# a line more\n"
            self.w.edit(rel, text)
        after = self.keys()
        self.assertEqual(sorted(c for c in before if after.get(c) != before[c]), [])
        self.assertEqual(sorted(after), sorted(before))


if __name__ == "__main__":
    unittest.main()
