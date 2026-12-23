"""preflight's /bkoscratch check: each t2 host's free space against t2's own floor, so that a host t2 would
refuse is known before the claim is taken and the hosts are synced (OtterGrind2's smoke 0).  A stub ssh runs
the real probe here, with a stub df; no host is asked."""
import argparse
import importlib.machinery
import importlib.util
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
TESTVM = os.path.abspath(os.path.join(HERE, "..", ".."))
SSH = """#!/bin/bash
for a; do dest=$probe probe=$a; done
export FAKE_DEST=${dest#*@}
exec bash -c "$probe"
"""
DF = """#!/bin/bash
f="$FAKE_DF/${FAKE_DEST%%.*}"
[ -f "$f" ] || { echo "df: /bkoscratch: No such file or directory" >&2; exit 1; }
echo Avail; cat "$f"
"""


def load():
    p = os.path.join(HERE, "..", "preflight")
    loader = importlib.machinery.SourceFileLoader("og_preflight", p)
    m = importlib.util.module_from_spec(importlib.util.spec_from_loader("og_preflight", loader))
    loader.exec_module(m)
    return m


class Scratch(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="og-preflight-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        for d in ("bin", "home", "df"):
            os.makedirs(os.path.join(self.tmp, d))
        for n, text in (("ssh", SSH), ("df", DF)):
            p = os.path.join(self.tmp, "bin", n)
            with open(p, "w") as f:
                f.write(text)
            os.chmod(p, 0o755)
        env = {"PATH": os.path.join(self.tmp, "bin") + os.pathsep + os.environ["PATH"],
               "HOME": os.path.join(self.tmp, "home"), "FAKE_DF": os.path.join(self.tmp, "df")}
        e = mock.patch.dict(os.environ, env)
        e.start()
        self.addCleanup(e.stop)

    def check(self, avail, m=None):
        """{host: (status, detail)} of the scratch: checks, for {host: bytes free, None: no /bkoscratch}."""
        for h, n in avail.items():
            if n is not None:
                with open(os.path.join(self.tmp, "df", h), "w") as f:
                    f.write("%d\n" % n)
        m = m or load()
        rows = {h: {"name": h, "ssh": "m@" + h} for h in avail}
        with mock.patch.object(m, "host_rows", lambda: rows):
            m.check_hosts(argparse.Namespace(hosts=",".join(avail), round=None))
        return {r["check"].split(":", 1)[1]: (r["status"], r["detail"]) for r in m.results
                if r["check"].startswith("scratch:")}

    def floor(self):
        sys.path.insert(0, os.path.join(TESTVM, "test2"))
        self.addCleanup(sys.path.remove, os.path.join(TESTVM, "test2"))
        from t2lib import run
        return run

    def test_against_t2s_own_floor(self):
        run = self.floor()
        gb = run.PREFLIGHT["scratch_free_gb"]
        got = self.check({"chopin": 900 * 10**9, "cinqcent": int((gb - 6) * 1e9), "cage": int(gb * 1e9)})
        self.assertEqual({h: s for h, (s, _) in got.items()}, {"chopin": "PASS", "cinqcent": "FAIL", "cage": "PASS"})
        self.assertIn("/bkoscratch has %d GB free (< %d" % (gb - 6, gb), got["cinqcent"][1])
        # t2's preflight says the same of the same numbers
        facts = {h: {"preflight": {"scratch_free_gb": n, "ram": {"mounted": True}}}
                 for h, n in (("chopin", 900.0), ("cinqcent", gb - 6), ("cage", gb))}
        self.assertEqual([x.split(":")[0] for x in run.preflight(facts, list(facts))], ["cinqcent"])

    def test_the_floor_is_read_not_copied(self):
        run = self.floor()
        with mock.patch.dict(run.PREFLIGHT, scratch_free_gb=1000.0):
            self.assertEqual(self.check({"chopin": 900 * 10**9})["chopin"][0], "FAIL")

    def test_no_answer_is_a_warning(self):
        """t2 refuses nothing on a free space it can't read."""
        self.assertEqual(self.check({"czerny": None})["czerny"][0], "WARN")

    def test_a_t2_that_cannot_be_read_fails(self):
        m = load()
        with mock.patch.object(m, "t2_scratch_floor", side_effect=ImportError("no t2lib")):
            got = self.check({"chopin": 900 * 10**9}, m)
        self.assertEqual(got["chopin"][0], "FAIL")
        self.assertIn("no t2lib", got["chopin"][1])


if __name__ == "__main__":
    unittest.main()
