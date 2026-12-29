"""gate:holt's need "pinned": each of holt's ignored tests that pins an open bug is run and must fail,
for a bug that docs/audit-ledger.md has open with that test, so that an ignored test can't hide a
new failure, nor a pin outlive its bug, and each open row must have its pin (gate/holt-test.sh,
t2lib/gate_judge_holt.py).  And that ledger against the ignored tests of this checkout, both ways,
which the layer sees in cargo test's output.  The helpers and fixtures are test_gate_holt.py's.
No host needed."""

import os
import re
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_gate_holt as tgh  # noqa: E402
from test_gate_holt import setUpModule, tearDownModule  # noqa: E402,F401
from t2lib import AUDIT_LEDGER  # noqa: E402
from t2lib import gate_judge_holt as judge  # noqa: E402

tg = tgh.tg
PIN, BUG = "scenarios::records::records_7a_latin1_ext_label", "records-7"
OG2 = "og2_322f48a8244e45ed"


class Ledger(unittest.TestCase):
    """docs/audit-ledger.md and holt/'s Rust files, as they are here."""

    @classmethod
    def setUpClass(cls):
        cls.text = tg.read_file(os.path.join(tgh.REPO, AUDIT_LEDGER))

    def test_every_row_is_read(self):
        """One that ROW doesn't match would be no row to the layer."""
        rows = [x for x in self.text.splitlines() if x.startswith("|") and not x.startswith(("| id |", "|---"))]
        self.assertGreater(len(rows), 10)
        self.assertEqual([x for x in rows if not judge.ROW.match(x)], [])

    def test_the_ignored_tests_and_the_open_rows_are_the_same(self):
        pins = set()
        for path, text in tgh.holt_sources().items():
            for why, name in re.findall(r'^ *#\[ignore = "(.*)"\]\n(?: *#\[.*\n)* *fn (\w+)\(', text, re.M):
                k, bug = judge.kind(why)
                if k == "pinned" and not bug.startswith("og2 "):
                    pins.add((bug, name))
        self.assertGreater(len(pins), 10)
        rows = judge.open_findings(self.text)
        self.assertEqual(sorted(pins - rows), [], f"ignored for a bug that {AUDIT_LEDGER} hasn't open with that test: "
                                                  "a new failure hidden, or a row to add")
        self.assertEqual(sorted(rows - pins), [], f"open in {AUDIT_LEDGER}, and no test of that name is ignored for it: "
                                                  "a row to close (\"fixed on ...\"), or a test to put back")


class Judge(unittest.TestCase):
    def judge(self, dirty=False, step=None, **logs):
        s, l, d = tgh.passed()
        s["pinned"] = dict(s["pinned"], **(step or {}))
        for k, change in logs.items():
            k = {"cargo": "cargo-test.log", "pinned": "pinned.log", "ledger": "audit-ledger.md"}[k]
            l[k] = change(l[k])
            self.assertNotEqual(l[k], tgh.passed()[1][k])
        return judge.holt_outcome(s, l, d, None, {}, None, dirty)

    def fails(self, *want, **k):
        o = self.judge(**k)
        self.assertEqual((o.verdict, {n for n, v in o.needs.items() if v != "PASS"}), ("FAIL", {"pinned"}))
        self.assertEqual(o.fails, ["pinned: " + w for w in want])
        self.assertIsNone(o.invalid)

    def test_every_pinned_test_failed_again(self):
        o = self.judge()
        self.assertEqual((o.verdict, o.needs["pinned"], o.fails, o.invalid), ("PASS", "PASS", [], None))

    def test_one_that_passes_fails_the_layer(self):
        self.fails(f"records_7a_latin1_ext_label passes: {BUG} is fixed (drop its #[ignore], close its row in {AUDIT_LEDGER}), "
                   "or the test is too lax", pinned=lambda t: t.replace(f"test {PIN} ... FAILED", f"test {PIN} ... ok"))
        # in one of two test binaries that have it
        self.assertEqual(self.judge(pinned=lambda t: t + f"test {PIN} ... ok\n").needs["pinned"], "FAIL")
        self.assertEqual(self.judge(pinned=lambda t: f"test {PIN} ... ok\n" + t).needs["pinned"], "FAIL")

    def test_one_without_a_result_fails_the_layer(self):
        self.fails("1 of 69 have no result (exit 101): records_7a_latin1_ext_label",
                   pinned=lambda t: t.replace(f"test {PIN} ... FAILED\n", ""))
        o = self.judge(step={"rc": 124}, pinned=lambda t: t[:t.index("test result: ")].rsplit("test ", 1)[0])
        self.assertRegex(o.fails[0], r"^pinned: 4 of 69 have no result \(exit 124\): \w+, \w+, \w+ \.\.\.$")
        o = self.judge(step={"rc": "skip", "note": "no test pins a bug"}, pinned=lambda t: "")
        self.assertRegex(o.fails[0], r"^pinned: 69 of 69 have no result \(skipped: no test pins a bug\): ")
        s, l, d = tgh.passed()
        del s["pinned"], l["pinned.log"]
        o = judge.holt_outcome(s, l, d)
        self.assertRegex(o.fails[0], r"^pinned: 69 of 69 have no result \(didn't run\): ")
        self.assertEqual(o.verdict, "FAIL")

    def test_an_ignored_test_that_says_no_known_reason_fails_the_layer(self):
        was = f"test {PIN} ... ignored, "
        for why in ("", "flaky", "slow: a minute", "audit-records-7: two dashes", "Records-7: capitals"):
            o = self.judge(cargo=lambda t: re.sub(re.escape(was) + ".*", was[:-2] + (f", {why}" if why else ""), t))
            self.assertEqual(o.fails, ["pinned: records_7a_latin1_ext_label is ignored for no reason holt/tests/suite.rs knows: "
                                       + (why or "none"), f"pinned: {BUG} is open in {AUDIT_LEDGER}, and no ignored test "
                                       "records_7a_latin1_ext_label pins it (close its row, or put the test back)"])
            self.assertEqual(o.needs["pinned"], "FAIL")
        # one whose line isn't read (its name has a space: a #[should_panic] test)
        self.fails("cargo test counts 81 ignored tests and names 80",
                   cargo=lambda t: t.replace("test d9::record ... ignored", "test d9::record - should panic ... ignored"))

    def test_an_id_the_ledger_hasnt_open_fails_the_layer(self):
        """An invented one, a finding fixed since, or another test's: none is why this test fails."""
        lost = "records_7a_latin1_ext_label pins %s, no open finding of " + AUDIT_LEDGER + " with that test"
        none = f"{BUG} is open in {AUDIT_LEDGER}, and no ignored test %s pins it (close its row, or put the test back)"
        row = f"| {BUG} | `{PIN}` | minor | B1 | open |"
        self.fails(lost % "flaky-1", none % "records_7a_latin1_ext_label", cargo=lambda t: t.replace(f"test {PIN} ... ignored, {BUG}: ", f"test {PIN} ... ignored, flaky-1: "))
        self.fails(lost % BUG, ledger=lambda t: t.replace(row, row.replace("open", "fixed on main (6e2f3f0a)")))
        self.fails(lost % BUG, none % "another", ledger=lambda t: t.replace(f"`{PIN}`", "`scenarios::records::another`"))
        o = self.judge(ledger=lambda t: "")                      # no ledger: none of the 64 has a row (at most 20 are kept)
        self.assertEqual((o.verdict, len(o.fails)), ("FAIL", 20))
        # a row whose test has moved to another module since is still its row
        o = self.judge(ledger=lambda t: t.replace(f"`{PIN}`", "`scenarios::old::records_7a_latin1_ext_label`"))
        self.assertEqual(o.verdict, "PASS")

    def test_an_open_row_whose_test_isnt_ignored_fails_the_layer(self):
        """The bug was fixed and its row left open, or its test is gone."""
        want = (f"{BUG} is open in {AUDIT_LEDGER}, and no ignored test records_7a_latin1_ext_label pins it "
                "(close its row, or put the test back)")

        def fixed(t):       # (its #[ignore] dropped: its test binary has one ignored test fewer)
            head, line, rest = re.split(rf"(test {PIN} \.\.\. )ignored, .*", t)
            return head + line + "ok" + re.sub(r"(\d+) ignored;", lambda m: f"{int(m[1]) - 1} ignored;", rest, count=1)

        def not_run(t):
            return t.replace(f"test {PIN} ... FAILED\n", "")
        self.fails(want, cargo=fixed, pinned=not_run)
        closed = f"| {BUG} | `{PIN}` | minor | B1 | fixed on main (6e2f3f0a) |"
        o = self.judge(cargo=fixed, pinned=not_run, ledger=lambda t: t.replace(closed.replace("fixed on main (6e2f3f0a)", "open"), closed))
        self.assertEqual((o.verdict, o.fails), ("PASS", []))
        # the row's change may wait with the fix, uncommitted
        o = self.judge(dirty=True, cargo=fixed, pinned=not_run)
        self.assertEqual((o.verdict, o.fails, o.invalid), ("PASS", [], "holt/ has uncommitted files, and " + want))

    def test_an_uncommitted_pin_is_no_failure_and_no_pass_of_a_commit(self):
        """Its row, uncommitted too, isn't in the copy: docs/ is a commit's."""
        def new(t):
            return t.replace(f"test {PIN} ... ignored, {BUG}: ", f"test {PIN} ... ignored, newlist-1: ")
        o = self.judge(dirty=True, cargo=new)
        self.assertEqual((o.verdict, o.needs["pinned"], o.fails), ("PASS", "PASS", []))
        self.assertEqual(o.invalid, "holt/ has uncommitted files, and records_7a_latin1_ext_label pins newlist-1, no open finding "
                                    f"of {AUDIT_LEDGER} with that test; {BUG} is open in {AUDIT_LEDGER}, and no ignored test "
                                    "records_7a_latin1_ext_label pins it (close its row, or put the test back)")
        self.assertIsNone(self.judge(dirty=True).invalid)
        o = self.judge(dirty=True, pinned=lambda t: t.replace(f"test {OG2} ... FAILED", f"test {OG2} ... ok"))
        self.assertEqual((o.verdict, o.invalid), ("FAIL", None))

    def test_a_cargo_test_that_failed_judges_no_pin(self):
        s, l, d = tgh.passed()
        s["cargo-test"]["rc"], l["pinned.log"] = 101, ""
        o = judge.holt_outcome(s, l, d)
        self.assertEqual((o.needs["cargo-test"], o.needs["pinned"]), ("FAIL", "SKIP"))


class Runner(tgh.Runner):
    """gate.run_holt gives the judge the step's log, the ledger, and whether holt/ is as committed."""

    test_the_spec_is_there_before_the_job = test_uncommitted_codes_are_not_compared_with_a_commits_spec = None
    test_without_the_spec_it_is_harness_and_starts_nothing = test_what_is_new_is_in_both_families_reports = None

    def run_with(self, files, **k):
        io = tgh.HoltIO(dict(tgh.run_files(), **files), **k)
        c = self.go(io)["cells"][0]
        return c["verdict"], io.rows[0]

    def test_the_row(self):
        v, row = self.run_with({})
        self.assertEqual((v, row["needs"]["pinned"], row["valid"]), ("PASS", "PASS", True))
        passes = {"pinned.log": tgh.fx("pinned.log").replace(f"test {OG2} ... FAILED", f"test {OG2} ... ok")}
        v, row = self.run_with(passes)
        self.assertEqual((v, row["needs"]["pinned"]), ("FAIL", "FAIL"))
        self.assertIn(f"pinned: {OG2} passes: og2 322f48a8244e45ed is fixed", row["fails"][0])

    def test_uncommitted_sources(self):
        no_row = {"audit-ledger.md": re.sub(r"(?m)^\| records-7 .*\n", "", tgh.ledger())}
        for dirty, want in ({"holt/src/load.rs": "ab" * 32}, ("PASS", False)), ({"testvm/x.sh": "ab" * 32}, ("FAIL", True)):
            v, row = self.run_with(no_row, dirty=dirty)
            self.assertEqual((v, row["valid"]), want)
            self.assertIn("pins records-7, no open finding of", row["note"] if want[0] == "PASS" else row["fails"][0])


class Script(tgh.Script):
    """holt-test.sh's step, with the fakes of test_gate_holt."""

    test_cargo_test_asks_for_the_spec = test_no_spec = None
    test_the_sampler_leaves_a_directorys_atime = test_the_peak_is_what_du_counts = None
    test_every_cargo_step_builds_with_the_same_settings = None

    def test_the_pinned_ones_alone_are_run(self):
        o, info, calls = self.run_it()
        self.assertEqual((o.verdict, o.needs["pinned"], o.fails), ("PASS", "PASS", []))
        call, = [c for c in calls if "--exact" in c]
        args, env = call.split(" SPEC=")
        self.assertEqual(env, "unset ROOT=unset DUMPS=")
        head, names = args.split(" --exact ")
        self.assertEqual(head, "test --locked --offline --no-fail-fast -- --ignored")
        # the judge's own list of them, each once
        want = sorted(t for t, why in judge.ignored(tgh.fx("cargo-test.log")) if judge.kind(why)[0] == "pinned")
        self.assertEqual((sorted(names.split()), len(want)), (want, 69))
        self.assertIn("1.95.0", info["step.pinned"])
        self.assertEqual(tg.read_file(os.path.join(self.out, "audit-ledger.md")), tgh.ledger())

    def test_its_ids_are_the_judges(self):
        """The script takes the same reasons for a bug's as judge.kind does, whatever they say."""
        whys = ["cmds-7: x", "r2fields-1: x", "og2 2c5b84305ce2573f: x", "Cmds-7: x", "audit-cmds-7: x", "r2_fields-1: x",
                "og2 2C5B84305CE2573F: x", "og2 2c5b: x", "cmds-7", "cmds-7:x", "too-slow: x", "root only: a-1: x",
                "needs BKO_X", "run by x-1: y", "7-7: x", ""]
        text = "".join(f"test a::t{i} ... ignored" + (f", {w}" if w else "") + "\n" for i, w in enumerate(whys))
        script = tg.read_file(tg.HoltTestScript.SCRIPT)
        sed, = re.findall(r"sed -nE '(s/\^test .*)' \"\$out/cargo-test\.log\"", script)
        r = tgh.subprocess.run(["sed", "-nE", sed], input=text, capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout.split()),
                         (0, [f"a::t{i}" for i, w in enumerate(whys) if judge.kind(w)[0] == "pinned"]))
        self.assertEqual(r.stdout.split(), ["a::t0", "a::t1", "a::t2"])

    def test_with_no_pin_and_no_ledger(self):
        """As once every bug is fixed: nothing is run, and nothing is wrong."""
        fx = os.path.join(self.d, "fx")
        tgh.shutil.copytree(os.path.join(tgh.FX, "..", "p3"), os.path.join(self.d, "p3"))
        tgh.world.write(fx, "cargo-test.log", "test a::b ... ok\ntest a::root ... ignored, root only: a loop device\n"
                                              "test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out\n")
        os.unlink(os.path.join(self.top, AUDIT_LEDGER))
        with tgh.mock.patch.object(tgh, "FX", fx):
            o, _, calls = self.run_it()
        self.assertEqual((o.verdict, o.needs["pinned"], o.fails), ("PASS", "PASS", []))
        self.assertEqual([c for c in calls if "--exact" in c], [])
        self.assertIn("pinned\tskip\t0\tcargo-test.log names no test that pins a bug\n",
                      tg.read_file(os.path.join(self.out, "steps.tsv")))

    def test_a_check_names_the_step(self):
        self.assertIn("\npinned: " + os.path.join(self.bin, "cargo")
                      + " +1.95.0 test --locked --offline --no-fail-fast -- --ignored --exact NAME...\n", self.sh("--check").stdout)


if __name__ == "__main__":
    unittest.main()
