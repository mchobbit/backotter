"""merge-controller-state: baselines are unioned per guest, ledger rows appended once."""
import fcntl
import importlib.machinery
import importlib.util
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "..", "merge-controller-state")
TEST2 = os.path.join(HERE, "..", "..", "test2")
sys.path.insert(0, TEST2)
sys.path.insert(0, os.path.join(TEST2, "tests"))
from t2lib import ledger  # noqa: E402
from test_ledger import run_row  # noqa: E402

_loader = importlib.machinery.SourceFileLoader("merge_controller_state", TOOL)
_spec = importlib.util.spec_from_loader("merge_controller_state", _loader)
mcs = importlib.util.module_from_spec(_spec)
_loader.exec_module(mcs)


def put(p, obj):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        json.dump(obj, f)


class Merge(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.a = os.path.join(self.tmp.name, "a")
        self.b = os.path.join(self.tmp.name, "b")

    def tearDown(self):
        self.tmp.cleanup()

    def test_baselines_union(self):
        put(os.path.join(self.a, "guest-baselines", "g1.json"), {"v": 1, "guest": "g1", "builder": "x", "lines": ["l1", "l2"]})
        put(os.path.join(self.a, "guest-baselines", "g2.json"), {"v": 1, "guest": "g2", "builder": "y", "lines": ["m"]})
        put(os.path.join(self.b, "guest-baselines", "g1.json"), {"v": 1, "guest": "g1", "builder": "x", "lines": ["l2", "l3"]})
        self.assertEqual(mcs.main([self.a, "--into", self.b]), 0)
        with open(os.path.join(self.b, "guest-baselines", "g1.json")) as f:
            self.assertEqual(json.load(f)["lines"], ["l1", "l2", "l3"])
        self.assertTrue(os.path.exists(os.path.join(self.b, "guest-baselines", "g2.json")))
        self.assertEqual(mcs.merge_baselines(os.path.join(self.a, "guest-baselines"),
                                             os.path.join(self.b, "guest-baselines"), True), (0, 0, 0))

    def test_ledger_rows_once(self):
        r1 = ledger.complete(run_row(1), host="mac")
        r2 = ledger.complete(run_row(2), host="mac")
        os.makedirs(os.path.join(self.a, "ledger"))
        os.makedirs(os.path.join(self.b, "ledger"))
        ledger.Ledger(os.path.join(self.a, "ledger", "mac.jsonl")).append_rows([r1, r2])
        ledger.Ledger(os.path.join(self.b, "ledger", "mac.jsonl")).append_rows([r1])
        self.assertEqual(mcs.main([self.a, "--into", self.b]), 0)
        self.assertEqual(len(ledger.read(os.path.join(self.b, "ledger", "mac.jsonl")).rows), 2)
        self.assertEqual(mcs.main([self.a, "--into", self.b]), 0)
        self.assertEqual(len(ledger.read(os.path.join(self.b, "ledger", "mac.jsonl")).rows), 2)

    def test_refused_while_a_run_is_live(self):
        os.makedirs(os.path.join(self.a, "guest-baselines"))
        lock = os.path.join(self.b, "runs", ".lock-guest")
        os.makedirs(os.path.dirname(lock))
        fd = os.open(lock, os.O_RDWR | os.O_CREAT)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX)
            import subprocess
            p = subprocess.run([sys.executable, "-B", TOOL, self.a, "--into", self.b], stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, timeout=60)
            self.assertEqual(p.returncode, 2)
            self.assertIn(b".lock-guest", p.stderr)
        finally:
            os.close(fd)


if __name__ == "__main__":
    unittest.main()
