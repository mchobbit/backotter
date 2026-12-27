"""gate:fork-root:rustic_core (rustic_core's root-only tests, run as root), and the printed skips of its ordinary run:
testvm/audit/results.py's rows, gate/rust-quiet-tests.py, gate/fork-root-core.sh's skips, the list, the judge
(t2lib/gate_judge_fork.py) and the layer's run (t2lib/gate.py).  No host needed.

Fixtures (gate_fork/): core-m-test.log, clementi's `cargo test -- --show-output` of rustic_core 3cece1b2f as m
(2026-12-23), cut to the 21 tests that said they were skipped and some that didn't; core/, fork-root-core.sh's
output for the same commit there (26 tests as root, all run); libtest-fail.txt, a small crate's with a failure."""

import errno
import fcntl
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)

from t2lib import gate  # noqa: E402
from t2lib import gate_judge_fork as judge  # noqa: E402
import test_gate as tg  # noqa: E402 - its fakes and facts
from test_gate_fork import FULL, MRunAgain, WAITS, m_run, m_skips, wait_for  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
FX = os.path.join(HERE, "fixtures", "gate_fork")
GATE = os.path.join(REPO, "testvm", "test2", "gate")
AUDIT = os.path.join(REPO, "testvm", "audit")
LIB, INTEGRATION = "src/lib.rs [rustic_core]", "tests/integration.rs [integration]"
VFAT = "backend::osattrs::linux::tests::fat_attrs_on_vfat"
BCACHEFS = "backend::osattrs::linux::tests::bcachefs_dir_options_inherited"
COMMIT = "3cece1b2f732aff9cca926012dec9eaf45bb5711"
# The list's run lines for tests the fork got after COMMIT: the fixtures have no output of them.
SINCE = ("commands::restore::exact::tests::part_names_a_temporary_file_left",
         "integration::restore::test_restore_files_with_the_same_inode_number_at_one_place",
         *("integration::restore::test_restore_" + t for t in (
             "replaces_anothers_file_in_a_sticky_directory::how_1___exact__",
             "replaces_anothers_file_in_a_sticky_directory::how_2___plain__",
             "replaces_anothers_file_in_a_sticky_directory::how_3___clone__",
             "not_root_leaves_anothers_file", "replaces_anothers_file_by_its_bare_name",
             "doesnt_make_a_replaced_file_later", "clone_from_other_contents", "clone_from_in_batches")))

_tmp, _saved = None, {}


def setUpModule():
    global _tmp
    _tmp = tempfile.mkdtemp(prefix="t2-gate-fork-core-")
    for k in tg.ENV:
        _saved[k] = os.environ.pop(k, None)
    os.environ.update(T2_MAC_ROOT=os.path.join(_tmp, "mac"), T2_HOST_ROOT=os.path.join(_tmp, "host"),
                      T2_COPY_ROOT=os.path.join(_tmp, "copy"), BKO_GIT=os.path.join(_tmp, "git"))


def tearDownModule():
    for k, v in _saved.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    shutil.rmtree(_tmp, ignore_errors=True)


def read(*p):
    with open(os.path.join(*p), encoding="utf-8") as f:
        return f.read()


def core_files(**changed):
    """fork-root-core.sh's output on clementi, with CHANGED files (skips_tsv="..."; None: not there)."""
    d = os.path.join(FX, "core")
    f = {n: read(d, n) for n in os.listdir(d)}
    f.update({re.sub(r"_(tsv|txt|log)$", r".\1", k): v for k, v in changed.items()})
    return {k: v for k, v in f.items() if v is not None}


def listing():
    return read(GATE, "rustic_core-root-tests.txt")


def trial_listing():
    """The list as the fixtures' run needs it: without SINCE's lines."""
    return "\n".join(line for line in listing().splitlines() if line.split()[2:3] not in [[t] for t in SINCE])


def parse(case, text, steps=""):
    """results.py cargo's rows {(suite, test): status} and details.json for a test.log of TEXT; and its directory."""
    d = tempfile.mkdtemp(prefix="t2-core-")
    case.addCleanup(shutil.rmtree, d, True)
    with open(os.path.join(d, "test.log"), "w", encoding="utf-8") as f:
        f.write(text)
    with open(os.path.join(d, "steps.tsv"), "w", encoding="utf-8") as f:
        f.write(steps)
    r = subprocess.run([sys.executable, "-B", os.path.join(AUDIT, "results.py"), "cargo", d], capture_output=True, text=True,
                       timeout=60)
    case.assertEqual(r.stderr, "")
    rows = [line.split("\t") for line in read(d, "results.tsv").splitlines()]
    return {(s, t): st for s, t, st in rows}, json.loads(read(d, "details.json")), d


class MRun(unittest.TestCase):
    """The ordinary run: a test that printed why it returned early is a skip, not a pass."""

    def test_printed_skips_are_skips(self):
        rows, said, _ = parse(self, read(FX, "core-m-test.log"))
        skips = {k for k, st in rows.items() if st == "skip"}
        self.assertEqual(len(skips), 21)
        self.assertEqual({s for s, _ in skips}, {LIB, INTEGRATION})
        self.assertEqual(said[f"{LIB}\t{VFAT}"], "skipped: needs root, to mount a file system")
        self.assertEqual(said[f"{LIB}\tcommands::restore::fresh::tests::target_fresh_with_a_mount_in_it"], "not root: no mount")
        self.assertFalse([k for k, st in rows.items() if st == "fail"])
        # what else a passed test prints says nothing of the kind
        for t in ("commands::restore::files_writer::tests::interleaved_writes_with_evictions",
                  "commands::restore::budget::tests::byte_budget_waits_and_gives_back",
                  "backend::osattrs::sparse::tests::hole_block_size_at_least_512", BCACHEFS):
            self.assertEqual(rows[(LIB, t)], "pass", t)

    def test_a_failure_beside_them(self):
        rows, said, _ = parse(self, "     Running unittests src/lib.rs (target/debug/deps/x-0123456789abcdef)\n" +
                              read(FX, "libtest-fail.txt"))
        got = {t: st for (s, t), st in rows.items() if not s.startswith("#")}
        self.assertEqual(got, {"chatty": "pass", "fails_after_a_word": "fail", "left_out": "skip", "quiet": "pass",
                               "says_skipped": "skip"})
        why = next(v for k, v in said.items() if k.endswith("\tfails_after_a_word"))
        self.assertIn("one is not two", why)
        self.assertFalse([k for k in said if k.endswith("\tchatty")])

    def test_the_two_patterns_are_one(self):
        """results.py runs alone on the hosts, so the judge has a copy."""
        r = subprocess.run([sys.executable, "-B", "-c", "import results; print(results.SAID_SKIP.pattern)"], cwd=AUDIT,
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.stdout.rstrip("\n"), judge.SAID_SKIP.pattern)

    def test_cargos_runs_show_what_the_tests_print(self):
        body = read(AUDIT, "audit-host.sh").split("run_rustic_core() {\n")[1].split("\n}\n")[0].replace("\\\n", " ")
        steps = [line for line in body.splitlines() if re.match(r'\s*step "cargo test( walkdir)?" ', line)]
        self.assertEqual([line.endswith(" -- --show-output") for line in steps], [True, True], steps)

    def test_the_layers_skips_are_its(self):
        """fork-root-core.sh's skips.tsv, made by its own lines from results.py's files."""
        log = read(FX, "core-m-test.log")
        _, _, d = parse(self, log)
        whole = dict(test_log=log, results_tsv=read(d, "results.tsv"), details_json=read(d, "details.json"))

        def skips(commit=COMMIT, **files):
            d = m_run(self, COMMIT, **dict(whole, **files))
            said, out = m_skips("fork-root-core.sh", d, commit)
            return said.replace(d, "D"), {n: x.replace(d, "D") for n, x in out.items()}
        said, out = skips()
        self.assertEqual((said, list(out)), ("", ["skips.tsv"]))
        tests = [line.split("\t")[:2] for line in out["skips.tsv"].splitlines()]
        self.assertEqual(sorted(tests), sorted(line.split("\t")[:2] for line in core_files()["skips.tsv"].splitlines()))
        # what can't be read leaves no list (an empty one would say that m skipped nothing)
        for text, why in (('{"a', "JSONDecodeError: .*"), (None, "FileNotFoundError: .*details.json'")):
            said, out = skips(details_json=text)
            self.assertRegex(said, rf"^the m run's skips can't be read: \S*{why} \(D\)\n$")
            self.assertEqual(out, {})
        # nor does a run that was stopped: results.py writes details.json after results.tsv
        for kw, why in ((dict(exit=None, results_tsv=None, details_json=None), "was stopped and has no results.tsv"), (dict(exit=None), "was stopped"),
                        (dict(exit="1\n"), "ended with exit 1"), (dict(results_tsv=""), "ended with exit 0 and has no results.tsv")):
            self.assertEqual(skips(**kw), (WAITS % "D" + f"the m run's skips can't be read: the run at D {why}\n", {}), kw)
        # no run of the commit, or one from before audit-host.sh had cargo show what the tests print, says so
        self.assertEqual(skips("b" * 40), ("", {"skips.none": f"no m run of rustic_core {'b' * 40} here (D): root-list not checked\n"}))
        self.assertEqual(skips(test_log="test x ... ok\n"),
                         ("", {"skips.none": "the m run at D didn't show what its tests printed: root-list not checked\n"}))

    def test_a_test_program_that_ended_early_leaves_no_list(self):
        """It shows what its tests printed as it ends: one that was killed lost the skips of all its tests."""
        log = read(FX, "core-m-test.log")
        lib, integration = log[:log.index("     Running tests/")], log[log.index("     Running tests/"):]
        nested = lib.index("test result: ok. 1 passed; ")      # of a child process of a test
        failed = "     Running tests/x.rs (target/debug/deps/x-0123456789abcdef)\n" + read(FX, "libtest-fail.txt")
        nocompile = "error: could not compile `rustic_core` (lib test) due to 1 previous error\n"
        for text, rc, why in ((lib[:nested] + integration, 101, f"#bin {LIB}"),
                              (lib[:nested + 200] + integration, 101, "#build cargo test"),
                              (lib[:nested + 200] + integration + failed, 101, "one has no test result"),
                              (nocompile, 101, "#build cargo test"),
                              (lib + failed, 137, "cargo test 137")):
            steps = f"cargo test\t{rc}\t9\ncargo test --doc\t0\t9\n"
            _, _, d = parse(self, text, steps)
            d = m_run(self, COMMIT, test_log=text, results_tsv=read(d, "results.tsv"), details_json=read(d, "details.json"), steps_tsv=steps)
            self.assertEqual(m_skips("fork-root-core.sh", d, COMMIT),
                             (f"the m run's skips can't be read: not all test programs of {d} were built and got to their end: {why}\n", {}))
        # a test that failed, in a program that ran to its end
        steps = "cargo test\t101\t9\n"
        _, _, d = parse(self, log + failed, steps)
        d = m_run(self, COMMIT, test_log=log + failed, results_tsv=read(d, "results.tsv"), details_json=read(d, "details.json"), steps_tsv=steps)
        said, out = m_skips("fork-root-core.sh", d, COMMIT)
        self.assertEqual((said, list(out)), ("", ["skips.tsv"]))


def both_scripts(case):
    """(script, commit, its m run's directory, which of its files is read, what the script lists)"""
    log = read(FX, "core-m-test.log")
    _, _, d = parse(case, log)
    core = m_run(case, COMMIT, test_log=log, results_tsv=read(d, "results.tsv"), details_json=read(d, "details.json"))
    restic = m_run(case, "a" * 40, test_json=read(FX, "restic-m-test.json"))
    for script, commit, d, name in (("fork-root.sh", "a" * 40, restic, "test.json"), ("fork-root-core.sh", COMMIT, core, "details.json")):
        said, out = m_skips(script, d, commit)
        case.assertEqual((said, list(out)), ("", ["skips.tsv"]))
        case.assertGreater(len(out["skips.tsv"].splitlines()), 5)
        yield script, commit, d, name, out


class FailedCopy(unittest.TestCase):
    """The lists are made in RAM; the disk that they are copied to is full: no list, and not the part that was written."""
    CUTS = ('head -n 1 "$1"', ":")

    def test_of_the_skips(self):
        for script, commit, d, _, _ in both_scripts(self):
            for cut in self.CUTS:
                said, out = m_skips(script, d, commit, cp=FULL.replace("CUT", cut))
                self.assertEqual(out, {}, (script, cut))
                self.assertRegex(said, r"^the m run's skips can't be read: cp: error writing '\S+/out/skips\.tsv': No space left on device.*\n$")
            # nor does a reader that was killed, which says nothing itself
            said, out = m_skips(script, d, commit, python3="#!/bin/sh\nkill -9 $$\n")
            self.assertEqual(out, {}, script)
            self.assertRegex(said, r"(?m)^the m run's skips can't be read: .*%s\)\n\Z" % re.escape(d), script)

    def test_of_the_quiet_tests(self):
        line, = re.findall(r'^python3 -I "\$here/rust-quiet-tests\.py" .*(?:\n    .*)*', read(GATE, "fork-root-core.sh"), re.M)
        for cut in (None, *self.CUTS):
            with tempfile.TemporaryDirectory(prefix="t2-quiet-") as d:
                for n in ("ram", "out", "bin"):
                    os.mkdir(os.path.join(d, n))
                tests = "".join(f"x\t{d}/lib.rs\ttests::{t}\n" for t in "ab")      # not in that source: both are listed
                for n, text in (("lib.rs", ""), ("ram/tests.tsv", tests), *([("bin/cp", FULL.replace("CUT", cut))] if cut else [])):
                    with open(os.path.join(d, n), "w", encoding="utf-8") as f:
                        f.write(text)
                    os.chmod(os.path.join(d, n), 0o755)
                r = subprocess.run(["bash", "-uc", line], capture_output=True, text=True, timeout=60, env=dict(
                    os.environ, here=GATE, ram=d + "/ram", out=d + "/out", PATH=d + "/bin:" + os.environ["PATH"]))
                self.assertEqual(len(read(d, "ram", "quiet.tsv").splitlines()), 2, r.stderr)
                self.assertEqual(os.listdir(d + "/out"), [] if cut else ["quiet.tsv"], cut)
                self.assertEqual("No space left" in r.stderr, bool(cut), r.stderr)


class AnotherMRun(unittest.TestCase):
    """Another run starts the m run of the same commit again (fork-tests.sh --force) while fork-root.sh or fork-root-core.sh
    runs: its files are gone, or a part, until it ends."""

    def goes_on(self, target, said):
        """The script waits, and audit-host.sh gets the target's lock, which it takes after its own."""
        self.assertTrue(wait_for(lambda: "waiting for it" in said()), "it doesn't wait")

        def taken():
            try:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return True
            except BlockingIOError:
                return False
        with open(target, "a") as f:
            self.assertTrue(wait_for(taken, 5), "it waits for the m run and keeps the lock that this one waits for")

    def test_one_that_runs_is_waited_for(self):
        for script, commit, d, _, want in both_scripts(self):
            for rc, said, left in (("0\n", "", want), ("1\n", f"the m run's skips can't be read: the run at {d} ended with exit 1\n", {})):
                again = MRunAgain(self, d)
                again.begin()

                def meanwhile(target, log):
                    self.goes_on(target, log)
                    again.end(rc)
                self.assertEqual(m_skips(script, d, commit, meanwhile), (WAITS % d + said, left), script)

    def test_one_that_begins_while_its_files_are_read(self):
        for script, commit, d, name, want in both_scripts(self):
            again = MRunAgain(self, d)
            os.unlink(os.path.join(d, name))
            os.mkfifo(os.path.join(d, name))       # the script reads it, until this end is closed
            fds = []

            def read_now():
                try:
                    fds.append(os.open(os.path.join(d, name), os.O_WRONLY | os.O_NONBLOCK))
                except OSError as e:
                    self.assertEqual(e.errno, errno.ENXIO)
                return fds

            def meanwhile(target, log):
                self.assertTrue(wait_for(read_now), "it doesn't read the m run's files")
                again.begin()
                os.write(fds[0], b'{"Action": "start", "Pack')
                os.close(fds[0])
                self.goes_on(target, log)
                again.end()
            self.assertEqual(m_skips(script, d, commit, meanwhile), (WAITS % d, want), script)

    def test_the_wait_has_a_limit(self):
        for script, commit, d, _, _ in both_scripts(self):
            MRunAgain(self, d).begin()
            self.assertEqual(m_skips(script, d, commit, flock_max=0.2),
                             (WAITS % d + f"the m run's skips can't be read: the run at {d} still goes on\n", {}), script)
        for name, (_, script, *_) in gate.FORK_SCRIPTS.items():
            if name.startswith("fork-root:"):      # it ends before the layer's own time does
                limit, = re.findall(r"flock -s -w \$\(\(SECONDS < (\d+) \? \1 - SECONDS : 0\)\) ", read(GATE, script))
                self.assertLessEqual(int(limit) + 600, gate.layer_entry(gate.load_layers(REPO), name)["timeout_s"])


class QuietTests(unittest.TestCase):
    SRC = '''
#[cfg(test)]
mod tests {
    #[test]
    fn says_so() {
        if !root() {
            eprintln!("skipped: needs root");
            return;
        }
        check();
    }

    #[test]
    fn silent() {
        let Some(base) = std::env::var_os("BKO_X_DIR") else {
            return;
        };
        check(base);
    }

    struct Counted;
    impl Index for Counted {}

    proptest! {
        #[test]
        fn any_bytes(bytes in ANY) {
            check(&bytes);
    }
    }

    #[test]
    fn runs_on() {
        check();
    }
}
'''

    def rows(self, *tests):
        d = tempfile.mkdtemp(prefix="t2-quiet-")
        self.addCleanup(shutil.rmtree, d, True)
        root = os.path.join(d, "lib.rs")
        for p, text in ((root, self.SRC), (os.path.join(d, "tests.tsv"), "".join(f"x\t{root}\ttests::{t}\n" for t in tests))):
            with open(p, "w", encoding="utf-8") as f:
                f.write(text)
        r = subprocess.run([sys.executable, "-I", os.path.join(GATE, "rust-quiet-tests.py"), os.path.join(d, "tests.tsv")],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return [line.split("\t") for line in r.stdout.splitlines()]

    def test_a_silent_early_return_is_listed(self):
        self.assertEqual(self.rows("says_so", "silent", "any_bytes", "runs_on"),
                         [["x", "tests::silent", "lib.rs:16", 'let Some(base) = std::env::var_os("BKO_X_DIR") else {']])

    def test_a_test_it_cannot_find_is_listed(self):
        self.assertEqual(self.rows("runs_on", "made_by_a_macro"),
                         [["x", "tests::made_by_a_macro", "lib.rs", "its function isn't found in the source"]])


class RootList(unittest.TestCase):
    def test_every_line_is_reviewed(self):
        runs, outs = tg.gate.parse_root_list(listing())
        self.assertEqual((len(runs), len(outs), len(set(runs + outs))), (36, 25, 61))
        self.assertIn("36 tests, 25 left out", listing())
        self.assertLessEqual(set(SINCE), {t for _, t in runs})
        for line in listing().splitlines():
            if line.startswith("run "):
                words, _, why = line.partition(" # ")
                self.assertTrue(why.strip(), line)
                self.assertIn(words.split()[3:], [[], ["ext4"], ["btrfs"], ["jfs"], ["bcachefs"], ["zfs"]], line)

    def test_a_test_with_a_directory_of_its_own_names_its_file_system(self):
        """Without it, a test that says nothing (bcachefs_dir_options_inherited) would pass where there is none."""
        script = read(GATE, "fork-root-core.sh")
        var = dict(re.findall(r'^mkfs_on (\w+) .*env\+=\((BKO_\w+)=', script, re.M))
        var["zfs"] = re.search(r'env\+=\((BKO_\w+)="\$ram/zfs/d"\)', script).group(1)
        self.assertEqual(set(var), {"ext4", "btrfs", "jfs", "bcachefs", "zfs"})
        for fs, v in var.items():
            named = [line for line in listing().splitlines() if line.startswith("run ") and v in line]
            self.assertTrue(named, v)
            for line in named:
                self.assertEqual(line.partition(" # ")[0].split()[3:], [fs], line)


class Judge(unittest.TestCase):
    def outcome(self, text=None, **changed):
        return judge.fork_root_core_outcome(text or trial_listing(), core_files(**changed))

    def log(self, test, lines, b="rustic_core"):
        """run-B.log with TEST's block replaced."""
        text = core_files()[f"run-{b}.log"]
        new, n = re.subn(r"(?ms)^=== " + re.escape(test) + r"\n.*?(?=^=== |\Z)", lambda _: f"=== {test}\n{lines}\n", text)
        self.assertEqual(n, 1)
        return new

    def test_the_trial_passes(self):
        o = self.outcome()
        self.assertEqual((o.verdict, o.fails), ("PASS", []))
        self.assertEqual(len(o.needs), 27)
        self.assertEqual(set(o.needs.values()), {"PASS"})
        self.assertIn("root-list", o.needs)

    def test_a_listed_test_that_says_it_was_skipped_fails(self):
        block = core_files()["run-rustic_core.log"].split(f"=== {VFAT}\n")[1].split("=== ")[0].rstrip("\n")
        self.assertIn("test result: ok. 1 passed", block)
        said = f"successes:\n\n---- {VFAT} stdout ----\nskipped: no mkfs.vfat\n\n\nsuccesses:"
        o = self.outcome(**{"run-rustic_core.log": self.log(VFAT, block.replace("successes:\n\nsuccesses:", said))})
        self.assertEqual((o.verdict, o.needs["fat_attrs_on_vfat"]), ("FAIL", "FAIL"))
        self.assertEqual(o.fails, ["fat_attrs_on_vfat: skipped, though run as root: skipped: no mkfs.vfat"])

    def test_a_file_system_that_was_not_made(self):
        o = self.outcome(**{"run-rustic_core.log": self.log(BCACHEFS, "not run: no bcachefs here (dirs.tsv)"),
                            "dirs.tsv": "ext4\t0\t \nbcachefs\t32\tmount: unknown filesystem type 'bcachefs'.\n"})
        self.assertEqual(o.needs["bcachefs_dir_options_inherited"], "FAIL")
        self.assertEqual(o.fails, ["bcachefs_dir_options_inherited: not run: no bcachefs here (dirs.tsv): mount: unknown "
                                   "filesystem type 'bcachefs'."])

    def test_failures(self):
        gone = "\nrunning 0 tests\n\nsuccesses:\n\nsuccesses:\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; " \
               "480 filtered out; finished in 0.00s"
        bad = f"\nrunning 1 test\ntest {VFAT} ... FAILED\n\nfailures:\n\n---- {VFAT} stdout ----\n\nthread '{VFAT}' (7) " \
              "panicked at crates/core/src/backend/osattrs/linux.rs:1500:9:\nassertion failed: hidden\n\nfailures:\n" \
              f"    {VFAT}\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 479 filtered out"
        rc = core_files()["run.tsv"].replace(f"{VFAT}\t0\t", f"{VFAT}\t101\t")
        for text, run, want in ((gone, None, "listed, but the test binary has no such test (review the list)"),
                                (bad, rc, "exit 101: thread '"), ("sudo: a password is required", rc.replace("\t101\t", "\t1\t"),
                                                                  "no result (exit 1): sudo: a password is required")):
            o = self.outcome(**{"run-rustic_core.log": self.log(VFAT, text), "run.tsv": run or core_files()["run.tsv"]})
            self.assertEqual((o.verdict, o.needs["fat_attrs_on_vfat"], len(o.fails)), ("FAIL", "FAIL", 1), text)
            self.assertIn(want, o.fails[0])
        o = self.outcome(build_tsv="integration\t101\nrustic_core\t101\n")
        self.assertEqual({v for k, v in o.needs.items() if k != "root-list"}, {"FAIL"})
        self.assertIn("rustic_core's tests didn't compile (cargo test --no-run exit 101)", o.fails[0])

    def test_a_skip_nobody_reviewed(self):
        text = "\n".join(line for line in trial_listing().splitlines() if VFAT not in line)
        o = self.outcome(text)
        self.assertEqual((o.verdict, o.needs["root-list"]), ("FAIL", "FAIL"))
        self.assertEqual(o.fails, ["not reviewed (a run or out line in rustic_core-root-tests.txt): fat_attrs_on_vfat"])
        self.assertEqual(o.extra["unreviewed"], {f"rustic_core {VFAT}": "skipped: needs root, to mount a file system"})

    def test_a_silent_early_return_nobody_reviewed(self):
        """bcachefs_dir_options_inherited is in no skip of the m run: only its source tells."""
        self.assertNotIn(BCACHEFS, core_files()["skips.tsv"])
        for name in (BCACHEFS, "backend::osattrs::sparse::tests::has_holes_finds_holes"):    # a run and an out line
            text = "\n".join(line for line in trial_listing().splitlines() if name not in line)
            o = self.outcome(text)
            self.assertEqual((o.verdict, o.needs["root-list"]), ("FAIL", "FAIL"), name)
            self.assertIn("may return early and say nothing", o.extra["unreviewed"][f"rustic_core {name}"])

    def test_root_list_without_its_sources(self):
        o = self.outcome(skips_tsv=None, **{"skips.none": "no m run of rustic_core here: root-list not checked\n"})
        self.assertEqual((o.verdict, o.needs["root-list"]), ("PASS", "SKIP"))
        self.assertIn("no m run", o.extra["root_list"])
        o = self.outcome(skips_tsv=None)        # there is one, and it couldn't be read
        self.assertEqual((o.verdict, o.needs["root-list"]), ("FAIL", "FAIL"))
        self.assertEqual(o.fails, ["the m run's skips can't be read (job.log): a skip that nobody reviewed isn't noticed"])
        why = "the m run's skips can't be read: the run at /x was stopped"
        o = self.outcome(skips_tsv=None, job_log=f"07:59:42 fork-root-core: {why}\n07:59:42 fork-root-core: done; results in /y\n")
        self.assertEqual((o.verdict, o.needs["root-list"], o.fails), ("FAIL", "FAIL", [why]))
        o = self.outcome(quiet_tsv=None)
        self.assertEqual((o.verdict, o.needs["root-list"]), ("FAIL", "FAIL"))

    def test_what_was_left(self):
        left = "left by a test: /mnt/bko-ram/t2g-x/tmp/.tmpA/mnt\n"
        o = self.outcome(cleanup_txt=left)
        self.assertEqual(o.verdict, "PASS")
        self.assertIn("/mnt/bko-ram/t2g-x/tmp/.tmpA/mnt", o.note)
        o = self.outcome(cleanup_txt=left + "left by a test: the pool bkofr77 is still there\n")
        self.assertEqual(o.verdict, "HARNESS")
        self.assertIn("bkofr77", o.fails[0])

    def test_no_output(self):
        self.assertEqual(judge.fork_root_core_outcome(listing(), {"job.log": "boom"}).verdict, "HARNESS")
        self.assertEqual(judge.fork_root_core_outcome("# nothing\n", core_files()).verdict, "HARNESS")


class Run(unittest.TestCase):
    def test_the_layer_runs_its_script_and_judge(self):
        case = self

        class IO(tg.FakeIO):
            def fetch(self, host, d, names):
                if ".submitted" in names:
                    return super().fetch(host, d, names)
                case.assertLessEqual({"dirs.tsv", "quiet.tsv", "run-rustic_core.log", "run-integration.log"}, set(names))
                return {n: v for n, v in dict(core_files(), **{"info.txt": "rustc=rustc 1.94.1 (e408947bf 2026-03-25)\n"}).items()
                        if n in names}
        io = IO()
        env, _ = tg.env_with(io, ["gate:fork-root:rustic_core"])
        o = gate.run_fork_script(env, "cinqcent", 1, COMMIT, "fork-root:rustic_core")
        # It judges by the list as it is: SINCE's tests, which the fixtures' run didn't have, are all that fails.
        since = [t.rsplit("::", 1)[-1] for t in SINCE]
        self.assertEqual(o.fails, [f"{t}: fork-root-core.sh ended before it ran" for t in since])
        self.assertEqual({t for t, st in o.needs.items() if st != "PASS"}, set(since))
        self.assertEqual(o.meta["commits"], {"rustic_core": COMMIT})
        self.assertEqual(o.meta["rustc"], "rustc 1.94.1 (e408947bf 2026-03-25)")
        start = next(c[2] for c in io.calls if c[0] == "start").replace("'\"'\"'", "'")
        self.assertIn("cmp-run.sh --reserve 2 4", start)
        self.assertIn(f"testvm/test2/gate/fork-root-core.sh --commit {COMMIT} ", start)
        self.assertIn("--ram /mnt/bko-ram/t2g-20261108T0500-4f2a-fork-root-rustic_core", start)
        self.assertTrue(any(f"src/rustic_core-{COMMIT[:12]}/.bko-src" in c[2] for c in io.calls if c[0] == "sh"))

    def test_the_spec(self):
        e = gate.layer_entry(gate.load_layers(REPO), "fork-root:rustic_core")
        self.assertEqual((e["place_with"], e["part"], e["gitrepos"]), ("fork:rustic_core", "fast", ["rustic_core"]))
        self.assertLess(gate.FAST_ORDER.index("fork:rustic_core"), gate.FAST_ORDER.index("fork-root:rustic_core"))
        for name, (fork, script, path, _, _, _) in gate.FORK_SCRIPTS.items():
            e = gate.layer_entry(gate.load_layers(REPO), name)
            self.assertLessEqual({f"testvm/test2/gate/{script}", path}, set(e["harness"]))
            self.assertEqual(e["gitrepos"], [fork])


if __name__ == "__main__":
    unittest.main()
