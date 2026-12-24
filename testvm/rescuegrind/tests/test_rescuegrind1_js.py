"""rescuegrind1.js (RescueGrind1's loop script; build steps RG1-7 and RG1-8): `node --check` of
the script as the workflow runtime wraps it, and dry workflow runs on a fake world
(rg1-dryrun.mjs: agent() answers by label, nothing runs) for both branch settings, the short
run (RG1-8), plan_only, a refused claim and the refused L4; and the figures its prompts pick a
build's host with, against what `rg build` reserves and the hosts' ceilings."""
import importlib.machinery
import importlib.util
import json
import math
import re
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
import test_rg   # noqa: E402 (its rg module)

REPO, rg = test_rg.REPO, test_rg.rg
_loader = importlib.machinery.SourceFileLoader("pick_host_for_rg1", os.path.join(REPO, "testvm", "pick-host"))
_spec = importlib.util.spec_from_loader("pick_host_for_rg1", _loader)
pick_host = importlib.util.module_from_spec(_spec)
_loader.exec_module(pick_host)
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
            self.assertTrue(calls[x]["big"], x)              # (and linux fits the big hosts only)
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


def ceilings():
    """{host: (D, M)}, cmp-run.sh's ceilings, from the design's facts (docs/design/rescuegrind1.md, 2.31)."""
    with open(os.path.join(REPO, "docs", "design", "rescuegrind1.md"), encoding="utf-8") as f:
        row = next(ln for ln in f if ln.startswith("| 2.31 |"))
    return {h: (float(d), float(m)) for hosts, d, m in re.findall(r"((?:\w+, )*\w+) ([\d.]+)/([\d.]+)", row)
            for h in hosts.split(", ")}


@unittest.skipUnless(NODE, "no node")
class BuildPicks(unittest.TestCase):
    """A build's host is picked for what `rg build P` reserves there.  Until 2026-12-23 the build prompt said
    `pick-host --reserve 30 10`, over every host's ceiling, so no build ever got a host from it."""
    VM = [p for p in rg.PLATS if p != "linux"]
    # What each reservation in the prompts is for, by the words after its figures.
    FOR = {"": ["linux"], "for linux": ["linux"], "for any other platform": VM,
           "--guest freebsd15-builder": ["freebsd"]}

    @classmethod
    def setUpClass(cls):
        d = dry()
        cls.calls = d["calls"]
        c = ceilings()
        cls.hosts = {h: {"ok": True, "ceiling": c[h]} for h in d["result"]["config"]["hosts"].split(",")}

    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="rg1-js-")   # a host with no set of any platform yet
        self.addCleanup(shutil.rmtree, self.t, True)

    def picked(self, d, m):
        """The hosts `pick-host --all --reserve D M` prints on an idle farm."""
        return sorted(r["host"] for r in pick_host.rank(self.hosts, (d, m))[0])

    def reserved(self, plat, *refresh):
        """(D, M): the cmp-run.sh --reserve of the prompt's `rg build P [--refresh]`, with the repository's stick/."""
        a = rg.parser().parse_args(["build", plat, *refresh])
        w = rg.World("t", env={"RG_WORK_ROOT": self.t, "RG_REAL_WORK": self.t}, tree=REPO)
        argv = rg.build_plan(w, a.platform, "r", a.mem, a.refresh, a.parent, base_env={})["argv"]
        i = argv.index("--reserve")
        return float(argv[i + 1]), float(argv[i + 2])

    def check(self, exact):
        """Every reservation in every prompt fits a host, and the same hosts as what the build then reserves,
        which is no more (EXACT: its D rounded up)."""
        for c in self.calls:
            for d, m, words in c["reserve"]:
                self.assertTrue(self.picked(d, m), f"{c['label']}: --reserve {d} {m} is over every host's ceiling")
                self.assertIn(words, self.FOR, f"{c['label']}: --reserve {d} {m}: say here what it is for")
                for plat in self.FOR[words]:
                    for refresh in ([], ["--refresh", "--parent", "a" * 64]):
                        rd, rm = self.reserved(plat, *refresh)
                        what = (f"{c['label']}: --reserve {d} {m} {words}; "
                                f"rg build {' '.join([plat] + refresh[:1])} reserves {rd} {rm}")
                        self.assertEqual(m, rm, what)
                        self.assertLessEqual(rd, d, what)
                        if exact:
                            self.assertEqual(math.ceil(rd), d, what)
                        self.assertEqual(self.picked(rd, rm), self.picked(d, m), what)

    def test_each_pick_is_what_the_build_reserves(self):
        self.check(exact=True)
        build = next(c for c in self.calls if c["label"] == "c0:build")
        self.assertEqual({w for _, _, w in build["reserve"]}, set(self.FOR))   # (a figure for each platform)

    def test_each_pick_holds_the_farms_builds(self):
        test_rg.farm_sets(os.path.join(self.t, "images"))   # (peaks and image sizes of 2026-12-23)
        self.assertEqual(self.reserved("linux"), (10.8, 10.0))
        self.check(exact=False)

    def test_linux_builds_on_the_big_hosts_only(self):   # (as the rules and docs/rescuegrind1.md say)
        self.assertEqual(self.picked(*self.reserved("linux")), ["chopin", "cinqcent"])
        for p in self.VM:
            self.assertEqual(self.picked(*self.reserved(p)), sorted(self.hosts), p)


if __name__ == "__main__":
    unittest.main()
