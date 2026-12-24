"""`t2 ledger show` lists BackShot2's rows, which ledger.view() leaves out unless it is asked for
them (script audit issue 37), and calls a guest's result what t2's reports call it.  The real t2
over a Mac root of the test's own.  No host needed."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TEST2 = os.path.dirname(HERE)
sys.path.insert(0, TEST2)
sys.path.insert(0, HERE)

from t2lib import ledger  # noqa: E402
from test_ledger import bs2_row, run_row  # noqa: E402


class Show(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-ledger-show-")
        self.addCleanup(shutil.rmtree, self.d, True)
        os.makedirs(os.path.join(self.d, "ledger"))
        self.stic, self.bs2 = (ledger.complete(make(1, t=f"2026-12-23T00:0{i}:00Z"), host="chopin")
                               for i, make in enumerate((run_row, bs2_row)))
        with open(os.path.join(self.d, "ledger", "chopin.jsonl"), "wb") as f:
            f.write(ledger.encode(self.stic) + ledger.encode(self.bs2))

    def t2(self, *args):
        """The lines it prints."""
        r = subprocess.run([sys.executable, "-B", os.path.join(TEST2, "t2"), "ledger", "show", *args], capture_output=True, text=True,
                           env=dict(os.environ, T2_MAC_ROOT=self.d), timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def show(self, *args):
        """(the IDs it lists, its last line)."""
        lines = self.t2(*args)
        return [x.split()[1] for x in lines[:-1]], lines[-1]

    def test_the_rows_of_every_family(self):
        self.assertEqual(self.show(), ([self.stic["id"], self.bs2["id"]], "2 rows"))
        self.assertEqual(self.show("--last", "1"), ([self.bs2["id"]], "1 rows"))

    def test_one_cells(self):
        for r in (self.bs2, self.stic):
            self.assertEqual(self.show("--cell", r["cell"]), ([r["id"]], "1 rows"))

    def test_a_guests_result_in_the_reports_words(self):
        """OtterGrind's Classify reads these lines: TO-CLASS for new log lines alone; FAIL with a unit that failed before the
        update too, and for the rerun of a real FAIL.  --json prints the rows, which all say FAIL."""
        rows = [ledger.complete(run_row(i, t=f"2026-12-23T01:0{i}:00Z", family="guest", cell="guest:arch", origin=f"guest:t2v-x:arch:{i}", run="t2v-x",
                                        rule=rule, verdict="FAIL", needs=needs, extra={"to_class_only": True}, **{"class": "fail"}), host="chopin")
                for i, (needs, rule) in enumerate((({"logs": "DIFF"}, "fresh:All"), ({"after:failed-units": "LIMIT-NEW", "logs": "DIFF"}, "fresh:All"),
                                                   ({"logs": "DIFF"}, "rerun")))]
        with open(os.path.join(self.d, "ledger", "chopin.jsonl"), "ab") as f:
            f.write(b"".join(ledger.encode(r) for r in rows))
        self.assertEqual([x.split()[1:6] for x in self.t2("--cell", "guest:arch")[:-1]],
                         [[r["id"], "guest:arch", "run", word, r["rule"]] for r, word in zip(rows, ("TO-CLASS", "FAIL", "FAIL"))])
        self.assertEqual([json.loads(x)["verdict"] for x in self.t2("--cell", "guest:arch", "--json")], ["FAIL"] * 3)


if __name__ == "__main__":
    unittest.main()
