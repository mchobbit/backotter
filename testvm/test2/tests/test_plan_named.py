"""R5's changed:unmapped: a new script that no cell's spec names makes the cells that watch its
directory due, though gate:selftest's key takes in nearly every script (script audit issue 17);
over the synthetic world of tests/fixtures/p2/world.py and the checkout's own specs.  No host."""

import json
import os
import shutil
import sys
import tempfile
import types
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
# (the farm these tests model, not the live table: test_plan.py says why)
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import keys, plan   # noqa: E402
import world                   # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
LAYERS = "testvm/test2/gate/layers.json"


def rules(p):
    return {(c.status, c.rule) for c in p.cells}


class NewScript(unittest.TestCase):
    """The world's checkout, with gate:selftest's inputs as the real gate/layers.json has them."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-named-")
        cls.w = world.World(cls.tmp)
        with open(os.path.join(REPO, LAYERS)) as f:
            real = json.load(f)["layers"]["selftest"]
        spec = json.loads(cls.w.read(LAYERS))
        spec["entries"]["selftest"]["harness"] = real["harness"]
        cls.w.edit(LAYERS, json.dumps(spec, indent=1), commit=True)
        cls.base = cls.w.head()
        cls.rows = {w: cls.w.seed(cls.w.plan(w)) for w in ("SticTest2 rel4 plan", "HoltTest2 plan")}

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def tearDown(self):
        self.w.reset(self.base)

    def due_by(self, path, word, other):
        """A new script PATH, on no list, makes every cell of WORD due, and none of OTHER."""
        for w in (word, other):
            self.assertEqual(rules(self.w.plan(w, self.rows[w])), {("current", None)}, w)
        self.w.edit(path, "#!/bin/bash\n# on no list\n", commit=True)
        p = self.w.plan(word, self.rows[word])
        self.assertEqual(rules(p), {("due", "changed:unmapped")})
        self.assertEqual(p.unmapped, [path])
        self.assertEqual(rules(self.w.plan(other, self.rows[other])), {("current", None)})

    def test_in_compare(self):
        self.due_by("testvm/compare/new-helper.sh", "SticTest2 rel4 plan", "HoltTest2 plan")

    def test_in_holttest1d(self):
        self.due_by("testvm/holttest1d/new-helper.sh", "HoltTest2 plan", "SticTest2 rel4 plan")


class RealSpecs(unittest.TestCase):
    def test_no_spec_names_a_new_script(self):
        """The checkout's own specs, and one more file in each directory the policy watches: a layer or
        a cell that takes a whole one of them in would hide it from the cells it may matter to."""
        new = ["testvm/compare/new-helper.sh", "testvm/holttest1d/new-helper.sh", "testvm/stictest1/new-helper.sh",
               "testvm/audit/new-helper.sh", "testvm/vm-new-helper", "testvm/make-new-guest.sh"]

        class More(keys.TreeSource):
            def files(self):
                return super().files() + new

            def read(self, path):
                return b"# on no list\n" if path in new else super().read(path)

        ctx = plan.Ctx(REPO, options={"heads": {}, "src": More(REPO)})
        policy = ctx.classes["policy"]
        for p in new:
            self.assertTrue(any(plan.globmatch(p, w) for w in policy["watch"].values()), p)
            self.assertFalse(plan.globmatch(p, policy["unmapped_ignore"]), p)
        with mock.patch.object(keys, "python_code", lambda data: data):     # (the names only: 20 s less)
            named = plan.Planner(types.SimpleNamespace(family="stic", variants=(), names=()), ctx).named_paths()
        self.assertEqual([p for p in new if p in named], [])
        self.assertIn("testvm/holttest1d/ht1.sh", named)
        self.assertIn("testvm/compare/fs_roundtrip.py", named)


if __name__ == "__main__":
    unittest.main()
