"""gate:fork-root:* (GateTest2's layers that run the forks' root-only tests as root): the m run's skips as
gate/fork-root.sh lists them, and their judge (t2lib/gate_judge_fork.py).  No host needed.

Fixtures: gate_fork/restic-m-test.json, the events of five tests from cage's go test -json of restic 1e849b32c as
m (2026-12-10; one TestRootDirectory subtest of nine); p3/forkroot/pass, fork-root.sh's output of a pass (its last
two tests cage's trial of 2026-12-23)."""

import os
import re
import subprocess
import sys
import unittest

FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import gate  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
FX = os.path.join(HERE, "fixtures")
GATE = os.path.join(REPO, "testvm", "test2", "gate")
OUTSIDE, SECOND = "TestRestoreExactOutsideNameKeepsFlags", "TestRestoreDeleteNamesOfSecondPassReplaced"


def read(*p):
    with open(os.path.join(*p), encoding="utf-8") as f:
        return f.read()


def heredoc(script, command):
    """The Python SCRIPT feeds COMMAND (its line's start) from a here-document."""
    m = re.search(r"^ *" + re.escape(command) + r"[^\n]*<<'EOF'\n(.*?\n)EOF\n", script, re.S | re.M)
    return m.group(1)


def restic_files():
    d = os.path.join(FX, "p3", "forkroot", "pass")
    return {n: read(d, n) for n in os.listdir(d)}


class ResticSkips(unittest.TestCase):
    """fork-root.sh's skips.tsv, made by its own lines from the m run's test.json."""

    def rows(self, path):
        code = heredoc(read(GATE, "fork-root.sh"), 'python3 -I - "$tj"')
        r = subprocess.run([sys.executable, "-I", "-", path], input=code, capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return [line.split("\t") for line in r.stdout.splitlines()]

    def test_a_skipped_subtest_is_listed_under_its_test(self):
        rows = self.rows(os.path.join(FX, "gate_fork", "restic-m-test.json"))
        self.assertEqual([(r[0], r[1], r[3]) for r in rows], [
            ("cmd/restic", "TestBackupVSS", ""), ("internal/archiver", "TestRootDirectory", "#06"),
            ("internal/fs", "TestFATAttributesOnVfat", ""), ("internal/fs", "TestZFSDosFlagsRoundTrip", ""),
            ("internal/restorer", OUTSIDE, "exact"), ("internal/restorer", OUTSIDE, "plain")])
        self.assertEqual(sorted({r[1] for r in rows if gate.ROOTISH.search(r[2])}), ["TestFATAttributesOnVfat", OUTSIDE])
        self.assertTrue(rows[-1][2].endswith("immutable: operation not permitted"), rows[-1])   # its result line isn't
        self.assertEqual(rows[1][2], "tree_test.go:137: skip test on unix")

    def test_the_reason_of_a_long_message_is_kept(self):
        import json
        import tempfile
        ev = [{"Action": "output", "Output": f"    x_test.go:{i}: " + "logged before it " * 3 + "\n"} for i in range(9)]
        ev += [{"Action": "output", "Output": "    x_test.go:10: can't make /f immutable: operation not permitted\n"},
               {"Action": "skip"}]
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as f:
            f.writelines(json.dumps(dict(e, Package="github.com/restic/restic/internal/fs", Test="TestX/a/b")) + "\n"
                         for e in ev)
        self.addCleanup(os.unlink, f.name)
        (pkg, test, msg, sub), = self.rows(f.name)
        self.assertEqual((pkg, test, sub, len(msg)), ("internal/fs", "TestX", "a/b", 300))
        self.assertTrue(gate.ROOTISH.search(msg), msg)


class ResticJudge(unittest.TestCase):
    def setUp(self):
        self.listing = read(GATE, "restic-root-tests.txt")

    def test_a_listed_test_with_a_skipped_subtest_fails(self):
        """go test passes a test whose subtests skipped: gate_judge's rules alone saw a PASS."""
        files = restic_files()
        self.assertEqual(gate.fork_root_outcome(self.listing, files).verdict, "PASS")
        log, said = "run-internal_restorer.log", ("    exact_flags_test.go:469: can't make /mnt/bko-ram/bko-audit/restic-"
                                                  "1e849b32cdd5/restic-test-2406433652/%s immutable: operation not permitted\n")
        for sub in ("symlink/delete", "hardlink/dry-run"):
            files[log] = files[log].replace(f"=== RUN   {SECOND}/{sub}\n", f"=== RUN   {SECOND}/{sub}\n" + said % sub)
            files[log] = files[log].replace(f"        --- PASS: {SECOND}/{sub} (", f"        --- SKIP: {SECOND}/{sub} (")
        o = gate.fork_root_outcome(self.listing, files)
        self.assertEqual((o.verdict, o.needs[SECOND], o.needs[OUTSIDE], o.needs["root-list"]), ("FAIL", "FAIL", "PASS", "PASS"))
        self.assertEqual([n for n, v in o.needs.items() if v == "FAIL"], [SECOND])
        line, = o.fails       # which subtests, and why, within the 200 characters a fail line keeps
        self.assertTrue(line.startswith(f"{SECOND}: 2 subtests skipped (symlink/delete, hardlink/dry-run): .."), line)
        self.assertTrue(line.endswith("/symlink/delete immutable: operation not permitted"), line)

    def test_an_unlisted_test_whose_subtests_need_root_fails_the_root_list(self):
        files = dict(restic_files(), **{"skips.tsv": "internal/restorer\t%s\tx_test.go:1: can't make /t/x immutable: "
                                                     "operation not permitted\texact\n" % OUTSIDE})
        self.assertEqual(gate.fork_root_outcome(self.listing, files).needs["root-list"], "PASS")   # reviewed, and run
        listing = "".join(line for line in self.listing.splitlines(True) if OUTSIDE not in line)
        o = gate.fork_root_outcome(listing, files)
        self.assertEqual((o.needs["root-list"], o.verdict), ("FAIL", "FAIL"))
        self.assertIn(OUTSIDE, o.fails[0])

    def test_no_result_stays_no_result(self):
        self.assertEqual(gate.fork_root_outcome(self.listing, {}).verdict, "HARNESS")


class Keys(unittest.TestCase):
    def test_only_the_fork_root_layers_are_keyed_on_their_judge(self):
        """Why it is a file of its own: a change to it makes no loop, holt or image layer due."""
        judge = "testvm/test2/t2lib/gate_judge_fork.py"
        named = [n for n, e in gate.layer_entries(gate.load_layers(REPO)) if judge in e.get("judge", []) + e.get("harness", [])]
        self.assertEqual([n for n in named if not n.startswith("fork-root:")], [])
        self.assertIn("fork-root:restic", named)


if __name__ == "__main__":
    unittest.main()
