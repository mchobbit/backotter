"""The synthetic world of tests/fixtures/p2/world.py copies files of the real tree (REAL), for the
planner's tests to run on the real policy.  An edit of one moves no cell's key there: test_report.py's
goldens hold those keys, and gate-nothing-due.json was blessed again 26 times in five weeks for an
edit of classes.json and nothing else.  Nor does another figure in the real tree (FIGURES) change a
golden: the world's estimates are its own, and the real ones are held here.  No host."""

import json
import os
import re
import shutil
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
# (the farm these tests model, not the live table: test_plan.py says why)
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

import test_report             # noqa: E402 - its goldens
import world                   # noqa: E402
from t2lib import estimates, plan   # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
CLASSES = "testvm/test2/classes.json"
FIGURES = {"testvm/test2/estimates.tsv": r"(?m)(?<=\t)[\d.]+(?=\t|$)", "testvm/holttest1d/ram-sizes.tsv": r"(?m)(?<=\t)[\d.]+(?=\t|$)",
           "testvm/stictest1/README.md": r"(?<=[a-z0-9] )\d+(?=[,.]\s)"}      # (its estimates: "arch 137, ...")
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

    def test_other_figures_change_no_golden(self):
        """test_report's goldens hold in a world made of a tree whose every estimate and RAM size is another."""
        d = tempfile.mkdtemp(prefix="t2-world-wt-")
        self.addCleanup(shutil.rmtree, d, True)
        for rel in sorted({*world.REAL, *FIGURES}):
            os.makedirs(os.path.dirname(os.path.join(d, rel)), exist_ok=True)
            shutil.copy(os.path.join(REPO, rel), os.path.join(d, rel))
        for rel, figure in FIGURES.items():
            with open(os.path.join(REPO, rel), encoding="utf-8") as f:
                text, n = re.subn(figure, lambda m: f"{float(m[0]) * 1.13 + 1:.{len(m[0].partition('.')[2])}f}", f.read())
            self.assertGreater(n, 80, rel)
            world.write(d, rel, text)
        for g in world.stic_guests():
            world.write(d, f"testvm/stictest1/{g}/check.sh", "")
        res = unittest.TestResult()
        with mock.patch.object(world, "WT", d), mock.patch.object(test_report, "BLESS", False):
            unittest.defaultTestLoader.loadTestsFromTestCase(test_report.Golden).run(res)
        self.assertGreater(res.testsRun, 5)
        self.assertEqual([str(t) for t, _ in res.failures + res.errors], [])


class RealEstimates(unittest.TestCase):
    def test_every_cell_has_one(self):
        """A row in the real estimates.tsv, or for a SticTest check the README's figure: else its estimate is
        the default, 5 gm.  The slow gate layers have rows for world.HOSTS only; bigfoot is there because
        the arm64 guests have cells only with an arm64 host.  And every row has its figures:
        what isn't a number ("-", "1,80") is read as 0, and the cell planned as the cheapest.  (The goldens showed
        both while the world had the real file.)"""
        ctx = plan.Ctx(REPO, hosts=[*world.HOSTS, "bigfoot"], facts={}, ledger=[], copy_preview={"id": "x", "dirty": {}, "commit": None}, options={})
        names = plan.known_names(ctx)
        cells = [f"{fam}:{n}" for fam in ("gate", "stic", "guest", "img") for n in names[fam] if n.partition("@")[2] in ("", *world.HOSTS)] \
            + [f"holt:{g}" for g in names["holt"]["sources"]] + [f"holt:{g}+{v}" for v, gs in names["holt"]["variants"].items() for g in gs]
        tsv = estimates.load_tsv(estimates.default_tsv_path(REPO))
        est = estimates.Estimator({}, tsv, ctx.drive.readme_estimates())
        self.assertGreater(len(cells), 350)
        self.assertGreater(len([c for c in cells if c.endswith("-arm64")]), 10)
        self.assertEqual([c for c in cells if est.cell(c)["src"] == "default"], [])
        self.assertEqual([c for c in sorted({*cells, *tsv}) if not est.cell(c)["wall_s"] > 0
                          or not (est.cell(c)["gm"] > 0 or c.startswith("gate:"))], [])      # (a gate layer runs no VM: 0 gm)


if __name__ == "__main__":
    unittest.main()
