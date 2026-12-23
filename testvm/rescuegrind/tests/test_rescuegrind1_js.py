"""rescuegrind1.js (RescueGrind1's loop script; build steps RG1-7 and RG1-8): `node --check` of
the script as the workflow runtime wraps it, and dry workflow runs on a fake world
(rg1-dryrun.mjs: agent() answers by label, nothing runs) for both branch settings, the short
run (RG1-8), plan_only, a refused claim and the refused L4."""
import json
import re
import os
import shutil
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "..", "rescuegrind1.js")
DRY = os.path.join(HERE, "rg1-dryrun.mjs")
NODE = shutil.which("node")
BASE = {"label": "t1", "claim_owner": "mac-main", "report_by": "2026-12-20T16:00:00Z"}


def dry(**kw):
    p = subprocess.run([NODE, DRY, SCRIPT, json.dumps(dict(BASE, **kw))], capture_output=True, text=True, timeout=60)
    assert p.returncode == 0, p.stderr
    return json.loads(p.stdout)


@unittest.skipUnless(NODE, "no node")
class Script(unittest.TestCase):
    def test_node_check(self):
        t = tempfile.mkdtemp(prefix="rg1-js-")
        try:
            out = os.path.join(t, "wrapped.mjs")
            subprocess.run([NODE, DRY, SCRIPT, "{}", "--wrap-only", out], check=True, timeout=60)
            p = subprocess.run([NODE, "--check", out], capture_output=True, text=True, timeout=60)
            self.assertEqual(p.returncode, 0, p.stderr)
        finally:
            shutil.rmtree(t)

    def test_main_branch_dry_run(self):
        d = dry()
        self.assertIsNone(d["error"])
        labels = [c["label"] for c in d["calls"]]
        self.assertEqual(labels[0], "claim:take")
        self.assertEqual(labels[-1], "claim:release")
        self.assertTrue(d["result"]["claim_released"])
        self.assertIn("freeze:start", labels)
        self.assertIn("report", labels)
        for c in d["calls"]:
            self.assertFalse(c["push"], c["label"])   # main: no push anywhere
            self.assertNotIn(c["effort"], ("max", "xhigh", "ultra"))
            if ":fix:" in c["label"] or ":review:" in c["label"] or c["label"] in ("freeze:start", "report"):
                self.assertEqual((c["model"], c["effort"]), ("opus", "high"), c["label"])
        start = next(c for c in d["calls"] if c["label"] == "c0:start")
        self.assertTrue(start["never_push"])
        self.assertFalse(start["merge"])
        calls = {c["label"]: c for c in d["calls"]}
        for x in ("c0:start", "c0:build", "freeze:start"):   # (what seeds or builds: FreeBSD's builder is on two hosts)
            self.assertTrue(calls[x]["fbsd"], x)
        # cycle 0: all seven built, the whole matrix due; L3 and L5 on Linux only
        self.assertEqual(len(json.loads(calls["c0:build"]["plats"])), 7)
        w0 = set(calls["c0:run"]["words"])
        self.assertIn("rg --host H l3 linux", w0)
        self.assertIn("rg --host H l5 linux", w0)
        self.assertNotIn("rg --host H l3 haiku", w0)
        self.assertIn("rg l2 run", w0)
        self.assertEqual(sum(1 for x in w0 if x.startswith("rg --host H l1 ")), 7)
        # cycle 1: the fixer touched linux (a refresh): only it is rebuilt, its smoke (L1, L6) due
        self.assertEqual(json.loads(calls["c1:build"]["plats"]), [{"platform": "linux", "mode": "refresh"}])
        self.assertEqual(set(calls["c1:run"]["words"]), {"rg --host H l1 linux", "rg --host H l6 linux"})

    def test_second_controller_branch(self):
        d = dry(branch="rg1/20261218", claim_owner="linux-og")
        self.assertIsNone(d["error"])
        start = next(c for c in d["calls"] if c["label"] == "c0:start")
        self.assertTrue(start["push"])
        self.assertTrue(start["merge"])
        self.assertFalse(start["never_push"])
        self.assertTrue(d["result"]["claim_released"])
        self.assertIn("branch feature/x", dry(branch="feature/x")["error"])

    def test_short_run(self):
        d = dry(short=True)
        self.assertIsNone(d["error"])
        cfg = d["result"]["config"]
        self.assertEqual((cfg["platforms"], cfg["layers"], cfg["max_cycles"]), (["linux", "haiku"], ["L1", "L2", "L6"], 2))
        words = set(w for c in d["calls"] for w in c["words"])
        self.assertFalse(any(" l3 " in w or " l5 " in w for w in words), words)
        self.assertLessEqual(sum(1 for c in d["calls"] if re.match(r"c\d+:start$", c["label"])), 2)

    def test_plan_only_runs_no_agent(self):
        d = dry(plan_only=True)
        self.assertEqual(d["calls"], [])
        self.assertTrue(d["result"]["plan_only"])
        self.assertEqual(d["result"]["config"]["cutoff"], "2026-12-20T06:00:00Z")   # report_by - 10 h (§7.4)

    def test_refused_claim_starts_nothing(self):
        d = dry(_dry={"claim_refused": True})
        self.assertEqual([c["label"] for c in d["calls"]], ["claim:take"])
        self.assertEqual(d["result"]["stopped"], "farm claim")

    def test_l4_and_bad_args_refused(self):
        self.assertIn("RT13", dry(layers="L1,L4")["error"])
        self.assertIn("platform", dry(platforms="linux,beos")["error"])
        self.assertIn("never used", dry(effort_fix="max")["error"])
        self.assertIn("cutoff", dry(cutoff="2026-12-21T00:00:00Z")["error"])


if __name__ == "__main__":
    unittest.main()
