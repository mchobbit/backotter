"""og2's janitor rows and `fails` verdict (ottergrind2.md §5.1), pending in testvm/og2/phase2/ until
Phase 2: they load with the janitor's own parser, take og2's paths above the general rules and steal
no other rule's, and the proposed janitor diff applies and agrees with og2lib/janitor.py."""

import fnmatch
import importlib.machinery
import importlib.util
import os
import re
import shutil
import subprocess
import time
import unittest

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

    def merged(self):
        with open(LIVE) as f:
            text = f.read()
        self.assertIn(ANCHOR + "\n", text)
        p = os.path.join(self.tmp, "rules.tsv")
        with open(p, "w") as f:
            f.write(text.replace(ANCHOR + "\n", ANCHOR + "\n" + "\n".join(J.lines()) + "\n", 1))
        return self.jan.load_rules(p)

    def test_pending_file_is_the_rows_and_loads(self):
        p = os.path.join(PHASE2, "janitor-rules.og2.tsv")
        with open(p) as f:
            self.assertEqual(f.read(), "\n".join(J.lines()) + "\n")
        rules = self.jan.load_rules(p)
        self.assertEqual(len(rules), 7)
        with open(os.path.join(PHASE2, "README.md")) as f:
            readme = f.read()
        for line in J.lines():
            self.assertIn("    " + line + "\n", readme)

    def test_spec_row_as_written_is_refused(self):
        p = self.write("bad.tsv", "/bkoscratch/og2/plant-*\tleftover\thours=12\tdelete\t-\t*\tx\n")
        with self.assertRaises(self.jan.Usage):
            self.jan.load_rules(p)

    def test_og2_paths_go_to_og2_rows(self):
        rules = self.merged()
        og2 = {self.jan.expand(r[0]) for r in J.ROWS}
        for path in ("/bkoscratch/og2/corpus", "/bkoscratch/og2/runs/og2-20261215-c1/fuzz-holt.json-001",
                     "/bkoscratch/og2/plant-gpt", "/bkoscratch/og2/warm/fuzz-nightly", "/bkoscratch/og2/vendor/fuzz-ab",
                     "/bkoscratch/og2/cache/gomod", self.jan.expand("{HOME}/backotter-work/og2-wt")):
            r = first(rules, path)
            self.assertIsNotNone(r, path)
            self.assertIn(r["glob"], og2, path)

    def test_og2_rows_steal_nothing(self):
        live = self.jan.load_rules(LIVE)
        merged = self.merged()
        for r in live:
            s = sample(r["glob"])
            self.assertEqual(first(merged, s)["glob"], first(live, s)["glob"], s)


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

    def test_proposed_janitor_diff_applies_and_agrees(self):
        work = os.path.join(self.tmp, "repo")
        os.makedirs(os.path.join(work, "testvm"))
        shutil.copy2(os.path.join(og2test.TESTVM, "janitor"), os.path.join(work, "testvm", "janitor"))
        r = subprocess.run(["patch", "-p1", "--quiet", "-i", os.path.join(PHASE2, "janitor-fails.diff")], cwd=work,
                           capture_output=True, text=True)
        if r.returncode == 127 or (r.returncode and "not found" in r.stderr):
            self.skipTest("no patch(1)")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        jan = load_janitor(os.path.join(work, "testvm", "janitor"), "janitor_patched")
        self.assertEqual(jan.OG2_RUNS, J.OG2_RUNS)
        for d, want in self.cases():
            self.assertEqual(jan.og2_verdict(d), want, d)
        with open(os.path.join(work, "testvm", "janitor")) as f:
            self.assertIn('elif v not in ("PASS", "FIXED", "EXPIRED"):', f.read())


if __name__ == "__main__":
    unittest.main()
