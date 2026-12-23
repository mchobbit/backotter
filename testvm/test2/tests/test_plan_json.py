"""The +json cells (docs/design/rescue-tui.md, "The +json cells"; script audit issue 25): what they key,
which changes make them due, their size, and that the queue, the row and the words know them.  The
rules over the synthetic world of tests/fixtures/p2/world.py, the rest over the repo's files.  No host."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import test_plan as T                              # noqa: E402  (its world and helpers; the farm table it models)
from t2lib import keys, plan, rows_holt, words     # noqa: E402

GUESTS = ("debian13-stack", "freebsd15-geli")
CELLS = {f"holt:{g}+json" for g in GUESTS}
OWN = ("testvm/holttest1d/ht1-json.sh", "testvm/holttest1d/ht1-json.py", "testvm/rescue/holt_schema.py")
HT = os.path.join(T.REPO, "testvm", "holttest1d")
BASH = shutil.which("bash")


def repo(rel):
    with open(os.path.join(T.REPO, rel), "rb") as f:
        return f.read()


HOLT = json.loads(repo("testvm/test2/classes.json"))["holt"]


def json_due(p):
    return {c.cell: c.rule for c in p.due() if c.cell.endswith("+json")}


class Rules(T.WorldCase):
    def edit(self, rel, text="// changed\n"):
        self.w.edit(rel, text, commit=True)
        return self.w.plan("HoltTest2 plan", self.r_holt)

    def test_a_change_of_load_jsons_own_code_makes_them_due(self):
        for rel in HOLT["json"]["protocol"]:
            p = self.edit(rel)
            self.assertEqual(json_due(p), dict.fromkeys(CELLS, "holt:protocol"), rel)
            self.assertEqual(p.cell("holt:debian13-stack+json").reasons[0], f"bko-holt's --json code changed: {rel}")
            # no more than the plain cells and, where bko-rescue reads it, the +rescue ones with them
            rescue = {c.cell for c in p.due() if c.cell.endswith("+rescue")}
            self.assertEqual(len(rescue), T.N_RESCUE if rel in HOLT["rescue"]["protocol"] else 0, rel)
            self.assertEqual({c.rule for c in p.due() if c.cell.endswith(("+bigger", "+oneshot", "+degraded"))}, {"stale:beside"})
            self.w.reset(self.base)

    def test_any_other_change_of_bko_holt_leaves_them_as_the_other_variants(self):
        p = self.edit("holt/src/load/restore.rs")
        self.assertEqual(T.st(p, "holt:debian13-stack"), ("due", "holt:code"))
        self.assertEqual({T.st(p, c) for c in CELLS}, {("soft-stale", None)})
        # a golden plan changed in partition, assemble or close: that guest's alone
        p = self.edit("holt/tests/corpus/debian13-stack/plan.txt", self.w.plan_text("debian13-stack", ["assemble"]))
        self.assertEqual(json_due(p), {"holt:debian13-stack+json": "holt:variants"})

    def test_a_change_that_cant_be_read_makes_them_due(self):
        self.w.edit("holt/src/load/restore.rs", "// changed\n", commit=True)
        rows = [dict(r, commit="1" * 40, meta={"holt": {"code": None, "commit": "1" * 40}}) for r in self.r_holt]
        p = self.w.plan("HoltTest2 plan", rows)
        self.assertEqual(json_due(p), dict.fromkeys(CELLS, "holt:protocol"))
        self.assertIn("whether bko-holt's --json code changed isn't known", p.cell("holt:freebsd15-geli+json").reasons[0])

    def test_their_own_files_make_them_due_and_no_other_cell(self):
        for rel in OWN:
            self.assertEqual({c.cell: c.rule for c in self.edit(rel, "# changed\n").due()}, dict.fromkeys(CELLS, "holt:harness"), rel)
            self.w.reset(self.base)

    def test_the_words(self):
        w = self.w
        self.assertEqual(json_due(w.plan("HoltTest2 freebsd15-geli+json plan", self.r_holt)), {"holt:freebsd15-geli+json": "fresh:names"})
        self.assertEqual(json_due(w.plan("HoltTest2 +json plan", self.r_holt)), dict.fromkeys(CELLS, "fresh:variant:json"))
        self.assertEqual(set(json_due(w.plan("HoltTest2All plan", self.r_holt))), CELLS)
        with self.assertRaises(words.Refused) as cm:
            w.plan("HoltTest2 debian13+json plan")
        self.assertIn("+json doesn't apply to debian13", str(cm.exception))
        # not SweepTest2's, until classes.json's holt.json.in_sweep says so
        cl = json.loads(w.read("testvm/test2/classes.json"))
        for want in (set(), CELLS):
            cl["holt"]["json"]["in_sweep"] = bool(want)
            ctx = w.ctx(classes=cl)
            word = w.word("HoltTest2All plan", ctx)
            word.sweep = True
            self.assertEqual({c.cell for c in plan.make(word, ctx).cells if c.cell.endswith("+json")}, want)


class Repo(unittest.TestCase):
    """The repo's own table, spec and drivers."""

    @classmethod
    def setUpClass(cls):
        cls.src = keys.TreeSource(T.REPO)
        cls.specs = keys.Specs(cls.src)

    def harness(self, cell):
        return keys.resolve(cell, self.src, {}, self.specs).inputs["harness"]

    def test_the_cells(self):
        """One source with a key file on Linux and on FreeBSD; files that moved would never make them due."""
        self.assertEqual(tuple(HOLT["variants"]["json"]), GUESTS)
        self.assertEqual([self.specs.get("holt").entry(g).get("plat") for g in GUESTS], ["linux", "freebsd"])
        for v in plan.PROTOCOL:
            self.assertTrue(HOLT[v]["protocol"], v)
            for p in HOLT[v]["protocol"]:
                self.assertTrue(os.path.isfile(os.path.join(T.REPO, p)), f"holt.{v}.protocol: no {p}")

    def test_no_other_cell_keys_theirs(self):
        """Their lines in ht1.sh and ht1-bsd.sh are '# t2-only: json' blocks, their files their own."""
        for g in GUESTS:
            mine = self.harness(f"holt:{g}+json")
            self.assertEqual(set(OWN) & set(mine), set(OWN))
            for v in ("", "+img", "+bigger", "+rescue"):
                other = self.harness(f"holt:{g}{v}")
                self.assertFalse(set(OWN) & set(other), (g, v))
                self.assertNotEqual(other["testvm/holttest1d/ht1.sh"], mine["testvm/holttest1d/ht1.sh"], (g, v))
        for p in ("ht1.sh", "ht1-bsd.sh"):
            whole = repo("testvm/holttest1d/" + p)
            self.assertIn(b"ht1-json.sh", keys.only_text(whole, "json"), p)
            for v in (None, "img", "rescue"):
                self.assertNotIn(b"ht1-json.sh", keys.only_text(whole, v), (p, v))

    def test_the_row(self):
        for g in GUESTS:
            self.assertEqual(rows_holt.cell_of(f"{g}-json"), f"holt:{g}+json")      # (a run with no manifest)
        for text, need in (("load restore (exit 0)", "stage:restore"), ("json: load restore (exit 0, --expect-plan 0123456789ab)", "json"),
                           ("json: judge.py's verdict is the text run's: 0 differences", "json")):
            self.assertEqual(rows_holt.need_of(text), need)

    @unittest.skipUnless(BASH, "no bash")
    def test_the_queue_takes_the_line(self):
        for name in ("ht1-queue.sh", "ht1-farm.sh"):
            rx = re.search(r"^LINE_RE='(.*)'$", repo("testvm/holttest1d/" + name).decode(), re.M).group(1)
            for line, ok in (("debian13-stack+json=7%4", True), ("debian13-stack+jsonx", False)):
                r = subprocess.run([BASH, "-c", '[[ $1 =~ $2 ]]', "x", line, rx])
                self.assertEqual(r.returncode == 0, ok, (name, line))
        # host_runs: a run's directory is its guest's (two of one guest don't share a host)
        rx = re.search(r"\$gv =~ (\^\(\.\*\)-\(\S+\)\$) \]\]", repo("testvm/holttest1d/ht1-queue.sh").decode()).group(1)
        r = subprocess.run([BASH, "-c", '[[ $1 =~ $2 ]] && echo "${BASH_REMATCH[1]}"', "x", "debian13-stack-json", rx],
                           capture_output=True, text=True)
        self.assertEqual(r.stdout.strip(), "debian13-stack")

    @unittest.skipUnless(BASH, "no bash")
    def test_the_size(self):
        """Both rebuilds' targets are kept: more of the RAM disk than the plain run, by the table
        before a host's first two passes and by its passes after them."""
        def size(peaks, *names):
            r = subprocess.run([BASH, os.path.join(HT, "ram-size.sh"), "--peaks", peaks, "--host", "cage", *names],
                               capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            return {n: (float(d), src) for n, d, m, src in (x.split() for x in r.stdout.splitlines())}
        names = [x for g in GUESTS for x in (g, g + "+json")]
        got = size("/dev/null", *names)
        self.assertEqual({src for _, src in got.values()}, {"table"})
        self.assertGreaterEqual(got["debian13-stack+json"][0], 1.1 * 5.68 + 0.25)
        self.assertGreater(got["debian13-stack+json"][0], got["debian13-stack"][0])
        self.assertGreaterEqual(got["freebsd15-geli+json"][0], 1.1 * 1.58 + 0.25)
        with tempfile.NamedTemporaryFile("w", suffix=".tsv") as f:
            for gv, kib in (("debian13-stack", 3 << 20), ("debian13-stack-json", 7 << 20)):
                for i in (1, 2):
                    f.write(f"2026-12-2{i}T00:00:00Z\tcage\tht1.sh\tr{i}\t{gv}\tsource,backup,rebuild,verify\t0\t0\tPASS\tram\t9\t{kib}\t2000000\t300\n")
            f.flush()
            got = size(f.name, "debian13-stack", "debian13-stack+json")
        self.assertEqual(got, {"debian13-stack": (4.0, "peaks:2"), "debian13-stack+json": (8.0, "peaks:2")})


if __name__ == "__main__":
    unittest.main()
