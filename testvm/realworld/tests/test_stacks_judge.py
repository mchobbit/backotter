"""stacks-judge.py: the judge's own logic, no VM.

    python3 -m unittest discover -s testvm/realworld/tests
"""

import importlib.machinery
import importlib.util
import json
import os
import shutil
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stacks-judge.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stacks_judge_t", SCRIPT)
    spec = importlib.util.spec_from_loader("stacks_judge_t", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


sj = load()

# OLD's (0.2.6) refusal of ubuntu26-raid in 20261210b's judge (open-src-oldopen.json, cut).
UNCOVERED = {"ok": False, "refused": [{"code": "uncovered", "dev": None, "text": "the installed system doesn't "
                                       "mount /dev/nvme3n1p1 (vfat), ... (--allow-uncovered lists it instead)"}]}


class OldOpenUncoveredTest(unittest.TestCase):
    """F8 (2026-12-10): OLD's source open refused ubuntu26-raid on its ESP copies alone (S6's
    F1: its /run has contents), so boot O kept no dump of the source as OLD opened it and the
    "dump src oldopen newopen" check had nothing.  When every refusal is "uncovered", boot O
    opens again with --allow-uncovered (OLD lists the ESPs instead of refusing): the source's
    layout as OLD records it is the baseline for E1's map-back, the ESP copies (E2) have none."""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="sj-")
        self.addCleanup(shutil.rmtree, self.d, True)

    def only_uncovered(self, doc) -> int:
        p = os.path.join(self.d, "open.json")
        with open(p, "w") as f:
            f.write(doc if isinstance(doc, str) else json.dumps(doc))
        return subprocess.run(["python3", "-c", sj.ONLY_UNCOVERED_PY, p], capture_output=True).returncode

    def test_uncovered_only(self):
        self.assertEqual(self.only_uncovered(UNCOVERED), 0)

    def test_other_refusal_too(self):
        d = dict(UNCOVERED, refused=UNCOVERED["refused"] + [{"code": "unclean", "text": "x", "dev": None}])
        self.assertEqual(self.only_uncovered(d), 1)

    def test_no_refusal_or_not_json(self):
        self.assertEqual(self.only_uncovered({"ok": False, "refused": []}), 1)
        self.assertEqual(self.only_uncovered("not json"), 1)

    def test_oldopen_retries(self):
        s = sj.record_script("src-oldopen", fsmeta=False, uncovered_retry=True)
        self.assertIn("--allow-uncovered", s)
        self.assertIn("open-$L-refused.json", s)
        self.assertIn("&& [ 1 = 1 ] &&", s)
        self.assertIn(sj.ONLY_UNCOVERED_PY, s)
        for ph in ("LABEL", "FSMETA", "RETRY", "@ONLY_UNCOVERED@"):
            self.assertNotIn(ph, s)

    def test_new_records_never_retry(self):
        for label in ("src", "old", "new"):
            s = sj.record_script(label, fsmeta=True)
            self.assertIn("&& [ 0 = 1 ] &&", s)
            self.assertIn("if [ 1 = 1 ]", s)
            self.assertNotIn("FSMETA", s)


if __name__ == "__main__":
    unittest.main()
