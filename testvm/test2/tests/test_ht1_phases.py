"""A shell error in a HoltTest phase is no PASS (2026-12-23).

An arithmetic or expansion error in a function ends, in a script, the whole command bash
runs at its top level: for ht1.sh, ht1-bsd.sh, ht1-offline.sh and BackShot2's
bs2-offline.sh their loop over the phases, and each went on after it to a RESULT: PASS
for phases that never ended.  ht1-lib.sh counts the phases that end (ht_phase_end), and
its ht_summary, which each driver calls before its RESULT line, says a harness failure
when none was said and phases are missing.

Each test runs a driver's own text, from its loop over the phases to its end, with its
own say, ok, bad and harness, ht1-lib.sh as it is and phases of its own, under the newest
bash here and the Mac's /bin/bash (3.2): no VM, no root, no host.  What reads the run
then (rows_holt.py, BackShot2's tier1.py) must see a harness failure too.

    python3 -m unittest discover -s testvm/test2/tests -p test_ht1_phases.py
"""

import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
sys.path[:0] = [str(TESTS), str(TESTS.parent), str(TESTVM / "backshot2")]
import shtools  # noqa: E402
from bs2lib import tier1  # noqa: E402
from t2lib import rows_holt  # noqa: E402

shtools.gnu_first("date")   # (ht1-lib.sh's date -d @N, on a Mac)

LIB = TESTVM / "holttest1d" / "ht1-lib.sh"
HT1, BSD, OFFLINE = "ht1.sh", "ht1-bsd.sh", "ht1-offline.sh"
BS2 = "bs2-offline.sh"   # (no harness() of its own, and no row by rows_holt)
DRIVERS = {n: TESTVM / "holttest1d" / n for n in (HT1, BSD, OFFLINE)}
DRIVERS[BS2] = TESTVM / "backshot2" / BS2
ALL = ("source", "backup", "rebuild", "verify")
BASH = shtools.bash(4, 2) or "/bin/bash"
BASHES = [BASH] + [b for b in ("/bin/bash",) if os.path.realpath(b) != os.path.realpath(BASH) and os.path.exists(b)]
KEPT = "fail: everything kept (exit 1), 2026-12-23T12:00:00Z"   # (ht_end's, for an exit of 1)

# The driver up to its loop: its settings, and phases that say what every phase does.  In
# the T_AT'th phase to run, T_HOW is what goes wrong.
HEAD = r"""set -uo pipefail
R=$1 K=$1 G=fake GV=fake RUN=r1; shift
PHASES=("$@") VARIANT=${T_VARIANT:-} RESCUE=${T_RESCUE:-} JSON_RUN="" IMG_HARNESS="" rows0=0
fails=0 hfails=0 HARNESS_WHY=""
@FUNCTIONS@
. "@LIB@"
HT_MODE=ram RESERVED=2
: "${BASHPID:=$$}"                # (bash 3.2 has none)
ht_measure() { echo "1024 -"; }   # (a Linux host's figures)
nth=0
nothing() { :; }   # a command that answers nothing
wrong() {  # HOW
    case $1 in
        arithmetic) echo "$(($(nothing) / 512)) sectors" ;;
        substitution) echo "${1!x}" ;;
        fail) bad "load restore: exit 1, want 0" ;;
    esac
}
phase() {
    nth=$((nth + 1))
    say "== $1"
    [[ $nth != "${T_AT:-}" ]] || wrong "$T_HOW"
    ok "the $1 phase's checks"
}
for p in source live backup rebuild verify; do eval "phase_$p() { phase $p; }"; done
bs2_phase_after() { [[ $nth != "${T_AFTER:-}" ]] || wrong arithmetic; }   # ht1-bs2.sh's, after each phase
say "HoltTest1 $G, run $RUN, $(date -u +%FT%TZ), phases: ${PHASES[*]}"
"""


def function(text, name):
    m = re.search(rf"^{name}\(\) *{{ .*; }}$", text, re.M)
    return m.group(0) if m else ""


def loop_on(text):
    """A driver's TEXT from its loop over the phases to its end."""
    at = [m.start() for m in re.finditer(r'^for p in "\$\{PHASES\[@\]\}"; do\s+ht_phase_start ', text, re.M)]
    assert len(at) == 1, at
    return text[at[0]:]


class Run:
    """One run of DRIVER's end: its exit, its log (stdout and stderr), report.txt and phases.tsv."""

    def __init__(self, test, driver, phases=ALL, bash=BASH, **env):
        t = tempfile.TemporaryDirectory(prefix="ht1-phases-")
        test.addCleanup(t.cleanup)
        d = Path(t.name)
        r = d / "r"
        (r / ".ht").mkdir(parents=True)
        (r / "logs").mkdir()
        text = DRIVERS[driver].read_text()
        head = HEAD.replace("@LIB@", str(LIB)).replace(
            "@FUNCTIONS@", "\n".join(function(text, n) for n in ("say", "ok", "bad", "harness")))
        script = d / driver
        script.write_text(head + loop_on(text))
        p = subprocess.run([bash, str(script), str(r), *phases], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                           text=True, timeout=60, env={"PATH": os.environ["PATH"], "HT_WORK": str(d / "w"),
                                                       "HT_RECORDS": str(d / "k"), **env})
        self.exit, self.log = p.returncode, p.stdout
        self.report = (r / "report.txt").read_text()
        self.tsv = (r / "logs" / "phases.tsv").read_text() if (r / "logs" / "phases.tsv").exists() else ""
        self.ended = [x.split("\t")[0] for x in self.tsv.splitlines()[1:]]
        self.fails = [x for x in self.report.splitlines() if x.startswith("FAIL ")]
        self.result = self.report.splitlines()[-1]

    def row(self):
        """rows_holt's (verdict, class, why) of it."""
        rep = rows_holt.parse_report(self.report)
        return rows_holt.classify(rep, KEPT if self.exit else "pass: records only", self.exit, self.exit,
                                  gaps=rows_holt.phase_gaps(rep, rows_holt.parse_phases(self.tsv)))


@unittest.skipUnless(shtools.gnu("date"), "needs GNU date (ht1-lib.sh's date -d @N): Homebrew's coreutils on a Mac")
class ShellErrors(unittest.TestCase):
    def harness_failure(self, run, driver, asked, ended):
        """RUN asked for the phases ASKED, and the one after the first ENDED broke off: no PASS anywhere."""
        why = (f"the run ended after {ended} of its {len(asked)} phases ({' '.join(asked)}), with no FAIL said: "
               f"a shell error in the {asked[ended]} phase (the run's log)")
        self.assertRegex(run.log, "syntax error|bad substitution")   # (bash's own words, in the run's log)
        self.assertEqual(run.fails, ["FAIL " + why], run.log)
        self.assertEqual(run.result, "RESULT: FAIL (1)" if driver == BS2 else f"RESULT: FAIL (1; harness: {why})")
        self.assertEqual(run.exit, 1)
        self.assertEqual(run.ended, list(asked[:ended]))
        if driver != BS2:
            v = run.row()
            self.assertEqual(v[:2], ("HARNESS", "harness"))
            self.assertIn(f"a shell error in the {asked[ended]} phase", v[2])

    def test_a_shell_error_is_a_harness_failure(self):
        for bash in BASHES:
            for driver in DRIVERS:
                for how in ("arithmetic", "substitution"):
                    with self.subTest(bash=bash, driver=driver, how=how):
                        self.harness_failure(Run(self, driver, bash=bash, T_AT="3", T_HOW=how), driver, ALL, 2)
                with self.subTest(bash=bash, driver=driver, how="nothing"):
                    run = Run(self, driver, bash=bash)
                    self.assertEqual((run.result, run.exit, run.fails), ("RESULT: PASS", 0, []), run.log)
                    self.assertEqual(run.ended, list(ALL))
                    self.assertEqual(run.row(), ("PASS", "pass", None))

    def test_any_phases_asked_for_and_an_error_in_any(self):
        # The first of four (no phases.tsv then) and the last, the refusal variants' two, a
        # rerun's one, phases asked for twice; each a PASS when nothing goes wrong.  (The two
        # drivers whose loops differ: ht1.sh stops at a FAIL, ht1-bsd.sh goes on.)
        twice = ("rebuild", "verify", "rebuild", "verify")
        for driver in (HT1, BSD):
            for asked, at in ((ALL, 1), (ALL, 4), (("source", "rebuild"), 2), (("verify",), 1), (twice, 3)):
                with self.subTest(driver=driver, asked=asked, at=at):
                    self.harness_failure(Run(self, driver, asked, T_AT=str(at), T_HOW="arithmetic"), driver, asked, at - 1)
                    run = Run(self, driver, asked)
                    self.assertEqual((run.result, run.exit, run.ended), ("RESULT: PASS", 0, list(asked)), run.log)
                    self.assertEqual(run.row(), ("PASS", "pass", None))

    def test_a_check_that_failed_is_still_a_fail(self):
        for driver in DRIVERS:
            with self.subTest(driver=driver):
                run = Run(self, driver, T_AT="2", T_HOW="fail")
                self.assertEqual(run.fails, ["FAIL load restore: exit 1, want 0"], run.log)
                self.assertEqual((run.result, run.exit), ("RESULT: FAIL (1)", 1))
                # (ht1-bsd.sh goes on after a FAIL; the others stop, with phases left on purpose.)
                self.assertEqual(run.ended, list(ALL if driver == BSD else ALL[:2]))
                self.assertEqual(run.row()[:2], ("FAIL", "fail"))

    def test_the_rescue_variants_own_guard_says_it_once(self):
        for driver in (HT1, BSD):
            with self.subTest(driver=driver):
                self.harness_failure(Run(self, driver, T_AT="3", T_HOW="substitution", T_RESCUE="1"), driver, ALL, 2)
                run = Run(self, driver, T_RESCUE="1")
                self.assertEqual((run.result, run.exit), ("RESULT: PASS", 0), run.log)

    def test_backshot2s_tier_1(self):
        # ht1.sh's bs2 variant, an error in a phase or in the hook after it, and bs2-offline.sh.
        for driver, env in ((HT1, {"T_AT": "3", "T_HOW": "arithmetic"}), (HT1, {"T_AFTER": "3"}),
                            (BS2, {"T_AT": "3", "T_HOW": "arithmetic"})):
            with self.subTest(driver=driver, env=env):
                run = Run(self, driver, T_VARIANT="bs2", **env)
                self.harness_failure(run, driver, ALL, 2)
                v, check, why = tier1.verdict_of(run.report, run.tsv, run.log)
                self.assertEqual(v, "HARNESS")
                self.assertTrue(check.startswith("phase rebuild never ended; phase verify never ran (log ends: "), check)
                self.assertRegex(check, "syntax error")
                self.assertEqual(why, [check])


if __name__ == "__main__":
    unittest.main()
