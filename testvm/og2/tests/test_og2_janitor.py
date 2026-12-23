"""og2's janitor rows and `fails` verdict (ottergrind2.md §5.1), applied in Phase 2 (testvm/og2/phase2/):
the live testvm/janitor-rules.tsv holds og2lib/janitor.py's ROWS right after the top infra block, they
load with the janitor's own parser, take og2's paths above the general rules and steal no other rule's,
and the live janitor's og2_verdict() agrees with og2lib/janitor.py's."""

import fnmatch
import importlib.machinery
import importlib.util
import os
import re
import shutil
import subprocess
import time
import unittest
from unittest import mock

import og2test
from og2lib import janitor as J, write_json

PHASE2 = os.path.join(og2test.OG2_DIR, "phase2")
LIVE = os.path.join(og2test.TESTVM, "janitor-rules.tsv")
ANCHOR = "{HOME}/backotter-work/tmp\tinfra\t-\tkeep\t-"


def load_janitor(path, name):
    loader = importlib.machinery.SourceFileLoader(name, path)
    spec = importlib.util.spec_from_loader(name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


def sample(glob_):
    """A path GLOB matches: * -> zz, ? -> z, [..] -> its first character."""
    s = re.sub(r"\[!?([^\]])[^\]]*\]", r"\1", glob_)
    return s.replace("*", "zz").replace("?", "z")


def first(rules, path):
    for r in rules:
        if fnmatch.fnmatch(path, r["glob"]):
            return r
    return None


class Rows(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        self.jan = load_janitor(os.path.join(og2test.TESTVM, "janitor"), "janitor_live")

    def block(self):
        return ANCHOR + "\n" + "\n".join(J.lines()) + "\n"

    def live(self):
        return self.jan.load_rules(LIVE)

    def without_og2(self):
        """The live rules as they were before Phase 2: og2's block taken out."""
        with open(LIVE) as f:
            text = f.read()
        self.assertIn(self.block(), text)
        p = os.path.join(self.tmp, "rules.tsv")
        with open(p, "w") as f:
            f.write(text.replace(self.block(), ANCHOR + "\n", 1))
        return self.jan.load_rules(p)

    def test_live_rules_hold_the_rows_after_the_anchor(self):
        with open(LIVE) as f:
            text = f.read()
        self.assertEqual(text.count(ANCHOR + "\n"), 1)
        self.assertIn(self.block(), text)
        for line in J.lines():
            self.assertEqual(text.count(line + "\n"), 1, line)
        live = self.live()
        og2 = {self.jan.expand(r[0]) for r in J.ROWS}
        i = [n for n, r in enumerate(live) if r["glob"] in og2]
        self.assertEqual(len(i), len(J.ROWS))
        self.assertEqual(i, list(range(i[0], i[0] + len(J.ROWS))))   # one block
        general = [n for n, r in enumerate(live) if r["kind"] != "infra" and r["glob"] not in og2]
        self.assertLess(i[-1], min(general))                     # above every general rule

    def test_pending_file_is_the_rows_and_loads(self):
        p = os.path.join(PHASE2, "janitor-rules.og2.tsv")
        with open(p) as f:
            self.assertEqual(f.read(), "\n".join(J.lines()) + "\n")
        rules = self.jan.load_rules(p)
        self.assertEqual(len(rules), len(J.ROWS))
        with open(os.path.join(PHASE2, "README.md")) as f:
            readme = f.read()
        for line in J.lines():
            self.assertIn("    " + line + "\n", readme)

    def test_design_doc_shows_the_rows(self):   # (ottergrind2.md §5.1's copy)
        with open(os.path.join(og2test.REPO, "docs", "design", "ottergrind2.md")) as f:
            spec = f.read()
        self.assertIn("janitor rows (OG2-2, Phase 2), above the general rules:\n\n```\n" + "\n".join(J.lines()) + "\n```\n",
                      spec)

    def test_spec_row_as_written_is_refused(self):
        p = self.write("bad.tsv", "/bkoscratch/og2/plant-*\tleftover\thours=12\tdelete\t-\t*\tx\n")
        with self.assertRaises(self.jan.Usage):
            self.jan.load_rules(p)

    def test_og2_paths_go_to_og2_rows(self):
        rules = self.live()
        og2 = {self.jan.expand(r[0]) for r in J.ROWS}
        for path in ("/bkoscratch/og2/corpus", "/bkoscratch/og2/runs/og2-20261215-c1/fuzz-holt.json-001",
                     "/bkoscratch/og2/plant-gpt", "/bkoscratch/og2/warm/fuzz-nightly", "/bkoscratch/og2/vendor/fuzz-ab",
                     "/bkoscratch/og2/cache/gomod", "/bkoscratch/og2/host-check/fault-guest-20261221T1700Z",
                     self.jan.expand("{HOME}/backotter-work/og2-wt"),
                     self.jan.expand("{HOME}/backotter-work/og2-local/target-0123456789")):
            r = first(rules, path)
            self.assertIsNotNone(r, path)
            self.assertIn(r["glob"], og2, path)
        for row in J.ROWS:   # each row takes its own paths: none shadowed by an earlier rule, og2's or not
            g = self.jan.expand(row[0])
            r = first(rules, sample(g))
            self.assertIsNotNone(r, g)
            self.assertEqual(r["glob"], g)

    def test_og2_writers_dirs_have_rows(self):
        """Dirs og2's own code writes on a host, by its constants, are units of og2 rows (the janitor
        reports no un-ruled dir under /bkoscratch/og2: unclassified() looks at top-level dirs alone)."""
        from og2lib import collect as CO, dispatch as DP, hostcheck as HC, local as LC
        rules = self.live()
        og2 = {self.jan.expand(r[0]) for r in J.ROWS}
        fg = os.path.dirname(HC.start_line("20261221T1700Z")[1])   # (a fault-guest run's log)
        with mock.patch.dict(os.environ, {"HOME": self.jan.HOME}):
            os.environ.pop("OG2_LOCAL", None)
            local = os.path.join(LC.local_dir(), "target-0123456789")
        for path in (fg, local, HC.GOMODCACHE, f"{DP.HOST_ROOT_REMOTE}/runs/r/j", f"{CO.HOST_RUNS}/r/j"):
            r = first(rules, path)
            self.assertIsNotNone(r, path)
            self.assertIn(r["glob"], og2, path)
            # the janitor's own unit (glob.glob's * stays in one name, fnmatch's crosses "/"): not a dir below one
            self.assertEqual(path.count("/"), r["glob"].count("/"), (path, r["glob"]))

    def test_og2_rows_steal_nothing(self):
        before = self.without_og2()
        live = self.live()
        for r in before:
            s = sample(r["glob"])
            self.assertEqual(first(live, s)["glob"], first(before, s)["glob"], s)


class Fails(og2test.Og2Case):
    def unit(self, verdict, age_days=0):
        d = os.path.join(self.tmp, "runs", "og2-x", f"job-{verdict}-{age_days}")
        if verdict:
            write_json(os.path.join(d, "verdict.json"), {"case": "x", "verdict": verdict})
            t = time.time() - age_days * 86400
            os.utime(os.path.join(d, "verdict.json"), (t, t))
        else:
            os.makedirs(d)
        return d

    def cases(self):
        return [(self.unit("PASS"), "PASS"), (self.unit("HARNESS"), "PASS"), (self.unit("STOPPED"), "PASS"),
                (self.unit("FAIL", 3), "FAIL"), (self.unit("FAIL", 15), "EXPIRED"), (self.unit(None), None)]

    def test_og2_verdict(self):
        for d, want in self.cases():
            self.assertEqual(J.og2_verdict(d), want, d)

    def test_live_janitor_agrees(self):
        """Phase 2's janitor-fails.diff is in testvm/janitor: its og2_verdict() is og2lib/janitor.py's
        rule, and `fails` asks it for a unit under OG2_RUNS and releases EXPIRED."""
        jan = load_janitor(os.path.join(og2test.TESTVM, "janitor"), "janitor_live_fails")
        self.assertEqual(jan.OG2_RUNS, J.OG2_RUNS)
        self.assertEqual(jan.OG2_FINDING_DAYS, J.FINDING_DAYS)
        for d, want in self.cases():
            self.assertEqual(jan.og2_verdict(d), want, d)
        with open(os.path.join(og2test.TESTVM, "janitor")) as f:
            text = f.read()
        self.assertIn("v = og2_verdict(p, now) if p.startswith(OG2_RUNS) else bs2_verdict(p)", text)
        self.assertIn('elif v not in ("PASS", "FIXED", "EXPIRED"):', text)

    def test_phase2_diff_is_applied(self):
        """janitor-fails.diff, reversed, still applies to the live janitor: what Phase 2 applied is
        the reviewed diff (patch's fuzz allowed: the faildays branch came in beside its hunk)."""
        work = os.path.join(self.tmp, "repo")
        os.makedirs(os.path.join(work, "testvm"))
        shutil.copy2(os.path.join(og2test.TESTVM, "janitor"), os.path.join(work, "testvm", "janitor"))
        r = subprocess.run(["patch", "-p1", "-R", "--dry-run", "-i", os.path.join(PHASE2, "janitor-fails.diff")],
                           cwd=work, capture_output=True, text=True)
        if r.returncode == 127 or (r.returncode and "not found" in r.stderr):
            self.skipTest("no patch(1)")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

if __name__ == "__main__":
    unittest.main()
