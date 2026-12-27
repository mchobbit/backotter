"""gate:fork-root:* (GateTest2's layers that run the forks' root-only tests as root): the m run's skips as
gate/fork-root.sh lists them, and their judge (t2lib/gate_judge_fork.py); and the time limit of a gate:fork:*
job (testvm/audit/audit-lib.sh).  No host needed.

Fixtures: gate_fork/restic-m-test.json, the events of five tests from cage's go test -json of restic 1e849b32c as
m (2026-12-10; one TestRootDirectory subtest of nine); p3/forkroot/pass, fork-root.sh's output of a pass (its last
two tests cage's trial of 2026-12-23)."""

import fcntl
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import gate  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
FX = os.path.join(HERE, "fixtures")
GATE = os.path.join(REPO, "testvm", "test2", "gate")
COMMIT = "1e849b32cdd5" + "0" * 28
OUTSIDE, SECOND = "TestRestoreExactOutsideNameKeepsFlags", "TestRestoreDeleteNamesOfSecondPassReplaced"


def read(*p):
    with open(os.path.join(*p), encoding="utf-8") as f:
        return f.read()


def m_run(case, commit, **files):
    """A directory with an m run of COMMIT as audit-host.sh leaves it at its end, and FILES in it (test_json="...";
    None: not there)."""
    d = tempfile.mkdtemp(prefix="t2-mrun-")
    case.addCleanup(shutil.rmtree, d, True)
    has = dict({"info_txt": f"name=x\ncommit={commit}\n", "results_tsv": "x\ty\tpass\n", "exit": "0\n", ".lock": "",
                "steps_tsv": "go test\t0\t9\ncargo test\t0\t9\n"}, **files)
    put(d, **has)
    return d


def put(d, **files):
    for n, text in files.items():
        if text is not None:
            with open(os.path.join(d, re.sub("_([a-z]+)$", r".\1", n)), "w", encoding="utf-8") as f:
                f.write(text)


# util-linux's flock as the scripts use it (this Mac has none): -s FILE CMD, -u FD, FD; -w at most FLOCK_MAX seconds.
FLOCK = """#!%s
import fcntl, os, subprocess, sys, time
a, how, end = sys.argv[1:], fcntl.LOCK_EX, None
while a[0].startswith("-"):
    o = a.pop(0)
    if o == "-w":
        end = time.time() + min(int(a.pop(0)), float(os.environ["FLOCK_MAX"]))
    else:
        how = {"-s": fcntl.LOCK_SH, "-u": fcntl.LOCK_UN}[o]
fd = int(a[0]) if a[0].isdigit() else os.open(a[0], os.O_RDONLY | os.O_CREAT, 0o666)
while True:
    try:
        fcntl.flock(fd, how | fcntl.LOCK_NB)
        break
    except BlockingIOError:
        if end and time.time() > end:
            sys.exit(1)
        time.sleep(0.02)
sys.exit(subprocess.call(a[1:]) if a[1:] else 0)
""" % sys.executable
# GNU cp on a disk that fills up as it writes: its target stays, cut (CUT: the command that writes that much of $1).
FULL = """#!/bin/sh
CUT >"$2"
echo "cp: error writing '$2': No space left on device" >&2
exit 1
"""
WAITS = "the m run at %s hasn't ended well: waiting for it if it still runs\n"


def m_skips(script, mrun, commit, meanwhile=None, flock_max=30, **stubs):
    """gate/SCRIPT's own lines that clear its out and list the skips of the m run at MRUN, run for COMMIT with their
    output in out/job.log, as hostjob.host_job starts it: (job.log, what else they left in out).  MEANWHILE(the
    target's lock file) is called once they run.  STUBS: commands that take the place of the real ones (cp="#!/bin/sh...")."""
    text = read(GATE, script)
    clear = re.search(r'^rm -f "\$\{?out\b.*\n', text, re.M).group(0)
    lines = re.search(r'^(?:flock -u 8\n)?ended\(\) .*?(?=^log "done; )', text, re.S | re.M).group(0)
    with tempfile.TemporaryDirectory(prefix="t2-forkroot-") as d:
        for x in ("out", "ram", "bin"):
            os.mkdir(os.path.join(d, x))
        for n, stub in dict(stubs, flock=FLOCK).items():
            with open(os.path.join(d, "bin", n), "w", encoding="utf-8") as f:
                f.write(stub)
            os.chmod(os.path.join(d, "bin", n), 0o755)
        put(d + "/out", skips_tsv="an earlier run's\n", skips_none="an earlier run's\n")
        env = dict(os.environ, out=d + "/out", ram=d + "/ram", mrun=mrun, commit=commit, target=d + "/target.lock",
                   PATH=d + "/bin:" + os.environ["PATH"], FLOCK_MAX=str(flock_max))
        held = 'exec 8>"$target"; flock 8 || exit\n' if re.search(r"^flock 8 ", text, re.M) else ""
        with open(d + "/out/job.log", "w", encoding="utf-8") as log:
            p = subprocess.Popen(["bash", "-c", 'set -u; log() { echo "$*"; }\n' + held + clear + lines],
                                 stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env)
        try:
            if meanwhile:
                meanwhile(d + "/target.lock", lambda: read(d, "out", "job.log"))
            p.wait(timeout=60)
        finally:
            if p.poll() is None:
                p.kill()
                p.wait()
        out = {n: read(d, "out", n) for n in os.listdir(d + "/out")}
        return out.pop("job.log", "(job.log is gone)"), out


def wait_for(what, max_s=20):
    end = time.time() + max_s
    while time.time() < end:
        if what():
            return True
        time.sleep(0.02)
    return False


class MRunAgain:
    """audit-host.sh as another run starts it again for the commit of the m run in D, whose FILES it leaves: begin() is
    its first lines (.lock for its whole run, no exit, no results), end() its last."""

    def __init__(self, case, d):
        self.d, self.files = d, {n: read(d, n) for n in os.listdir(d) if n != ".lock"}
        self.lock = open(os.path.join(d, ".lock"), "a")
        case.addCleanup(self.lock.close)

    def begin(self):
        fcntl.flock(self.lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        for n in ("exit", "steps.tsv", "info.txt", "results.tsv", "details.json"):
            if os.path.lexists(os.path.join(self.d, n)):
                os.unlink(os.path.join(self.d, n))
        put(self.d, info_txt=self.files["info.txt"])

    def end(self, exit="0\n"):
        for n, text in dict(self.files, exit=exit).items():     # exit last
            if n != "exit" and os.path.lexists(os.path.join(self.d, n)):
                os.unlink(os.path.join(self.d, n))
            put(self.d, **{n: text})
        fcntl.flock(self.lock, fcntl.LOCK_UN)


def restic_files():
    d = os.path.join(FX, "p3", "forkroot", "pass")
    return {n: read(d, n) for n in os.listdir(d)}


# On a Mac: no setsid, and no timeout but Homebrew's.
SETSID = """#!%s
import os, sys
if os.fork() == 0:
    os.setsid()
    os.execvp(sys.argv[2], sys.argv[2:])
""" % sys.executable
TIMEOUT = """#!%s
import subprocess, sys
k, _, limit, *cmd = sys.argv[1:]
try:
    sys.exit(subprocess.run(cmd, timeout=float(limit.rstrip("m"))).returncode if k == "-k" else 125)
except subprocess.TimeoutExpired:
    sys.exit(124)
""" % sys.executable


class ForkJobLimit(unittest.TestCase):
    """audit-lib.sh's launch and wait_tag, whole, on this machine as the host: a job has JOB_LIMIT from its start."""

    def job(self, body, limit=None, line=""):
        """audit-host.sh as BODY, under JOB_LIMIT LIMIT, with LINE as cmp-run.sh's wait: (wait_tag's exit, what it said,
        cmp-run.sh's arguments)."""
        d = tempfile.mkdtemp(prefix="t2-launch-")
        self.addCleanup(shutil.rmtree, d, True)
        for n, text in {"bin/setsid": SETSID, "bin/timeout": TIMEOUT, "bin/ssh": "#!/bin/bash\ncd ~ && exec bash -c \"${@: -1}\"\n",
                        "backotter-work/cmp-run.sh": f'#!/bin/bash\necho "$*" >~/args\n{line}\nshift 3\nexec "$@"\n',
                        "backotter-work/bko-audit/bin/audit-host.sh": f"#!/bin/bash\n{body}\n"}.items():
            p = os.path.join(d, n)
            if n in ("bin/setsid", "bin/timeout") and shutil.which(n[4:]):
                continue
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "w", encoding="utf-8") as f:
                f.write(text)
            os.chmod(p, 0o755)
        os.makedirs(d + "/backotter-work/bko-audit/logs")
        env = {k: v for k, v in os.environ.items() if not k.startswith(("BKO_", "RESERVE"))}
        r = subprocess.run(["bash", "-c", 'source "$1"; sleep() { command sleep 0.1; }; SSH=(ssh)\n' + (f"JOB_LIMIT={limit}\n" if limit else "")
                            + 'launch h TAG a:b:c && wait_tag h TAG; echo "rc=$?"', "fork-tests.sh",
                            os.path.join(REPO, "testvm", "audit", "audit-lib.sh")],
                           env=dict(env, HOME=d, PATH=d + "/bin:" + os.environ["PATH"]), capture_output=True, text=True, timeout=60)
        return r.stdout.splitlines()[-1], r.stderr, read(d, "args").strip()

    def test_a_job_that_hangs_is_ended_and_said(self):
        t = time.time()
        rc, said, _ = self.job("sleep 20", "1")
        self.assertEqual((rc, said), ("rc=124", "h: TAG was ended at its limit of 1\n"))
        self.assertLess(time.time() - t, 15)

    def test_the_wait_in_line_is_not_the_jobs(self):
        self.assertEqual(self.job("exit 3", "1", line="sleep 2")[:2], ("rc=3", ""))

    def test_the_limit_is_inside_the_reservation(self):
        rc, said, args = self.job("exit 0")
        self.assertEqual((rc, said), ("rc=0", ""))
        self.assertRegex(args, r"^--reserve 6 12 timeout -k 60 90m nice -n 10 \S+/bin/audit-host\.sh a:b:c$")


class ResticSkips(unittest.TestCase):
    """fork-root.sh's skips.tsv, made by its own lines from the m run's test.json."""

    def setUp(self):
        self.events = read(FX, "gate_fork", "restic-m-test.json")

    def skips(self, commit=COMMIT, **files):
        """(what fork-root.sh said, its files, the m run's directory), the m run COMMIT's, with FILES."""
        d = m_run(self, COMMIT, **files)
        said, out = m_skips("fork-root.sh", d, commit)
        return said, out, d

    def rows(self, events):
        said, out, _ = self.skips(test_json=events)
        self.assertEqual((said, list(out)), ("", ["skips.tsv"]))
        return [line.split("\t") for line in out["skips.tsv"].splitlines()]

    def test_an_m_run_that_was_stopped_leaves_no_list(self):
        """audit-host.sh deletes exit and results.tsv first, writes the commit into info.txt, and test.json grows
        in place: what is there is a part, or an older run's."""
        for kw, why in ((dict(exit=None), "was stopped"), (dict(exit=None, results_tsv=None), "was stopped and has no results.tsv"),
                        (dict(exit=None, results_tsv=None, test_json=None), "was stopped and has no results.tsv"),
                        (dict(exit="1\n"), "ended with exit 1"), (dict(exit="1\n", results_tsv=""), "ended with exit 1 and has no results.tsv"),
                        (dict(results_tsv=None), "ended with exit 0 and has no results.tsv")):
            said, out, d = self.skips(**dict(dict(test_json=self.events), **kw))
            self.assertEqual((said, out), (WAITS % d + f"the m run's skips can't be read: the run at {d} {why}\n", {}), kw)

    def test_no_m_run_of_the_commit(self):
        for commit, kw in ((COMMIT, dict(info_txt=None)), ("b" * 40, {})):
            said, out, d = self.skips(commit, test_json=self.events, **kw)
            self.assertEqual((said, out), ("", {"skips.none": f"no m run of restic {commit} here ({d}): root-list not checked\n"}))
        self.assertEqual(m_skips("fork-root.sh", d + "/none", COMMIT),
                         ("", {"skips.none": f"no m run of restic {COMMIT} here ({d}/none): root-list not checked\n"}))

    def test_a_test_json_that_is_cut_short_leaves_no_list(self):
        """A go test that was killed: the run goes on to its end after it.  An empty list, or a part of one, would
        say that m skipped nothing else."""
        lines = self.events.splitlines(True)
        start = '{"Action":"start","Package":"github.com/restic/restic/internal/fs"}\n'
        for text, what in (("".join(lines[:-1]), "internal/archiver TestRootDirectory"), (self.events[:-9], "internal/archiver TestRootDirectory"),
                           (self.events + start, "internal/fs"), ("", "any test"), ("go: no such tool\n", "any test")):
            said, out, d = self.skips(test_json=text)
            self.assertEqual((said, out), (f"the m run's skips can't be read: {d}/test.json is cut short: no result of {what}\n", {}))
        said, out, _ = self.skips()
        self.assertRegex(said, r"^the m run's skips can't be read: FileNotFoundError: .*/test\.json'\n$")
        self.assertEqual(out, {})
        # one that was killed between two packages: every package that had begun has a result
        said, out, d = self.skips(test_json=self.events, steps_tsv="go vet\t0\t1\ngo test\t137\t9\n")
        self.assertEqual((said, out), (f"the m run's skips can't be read: {d}: go test ended with exit 137\n", {}))

    def test_a_test_program_that_ended_early_leaves_no_list(self):
        """Every test of it that had begun has a result, and those after them never ran.  The lines are go1.26.10's: the
        testing package's own FAIL is missing from a program that panicked or exited, and from one that wasn't built."""
        pkg = "github.com/restic/restic/internal/x"

        def events(*lines):
            return "".join(json.dumps(dict({"Action": a, "Package": pkg}, **({"Test": t} if t else {}), **({"Output": o} if o else {}))) + "\n"
                           for a, t, o in (("start", "", ""), *lines, ("fail", "", "")))
        failed = [("run", "TestA", ""), ("output", "TestA", "--- FAIL: TestA (0.00s)\n"), ("fail", "TestA", "")]
        last = ("output", "", f"FAIL\t{pkg}\t0.042s\n")
        for lines in ([*failed[:2], ("output", "TestA", "panic: boom [recovered]\n"), failed[2], last],
                      [("output", "", f"FAIL\t{pkg} [build failed]\n")]):
            said, out, d = self.skips(test_json=self.events + events(*lines))
            self.assertEqual((said, out), (f"the m run's skips can't be read: {d}: the tests of internal/x weren't built, or ended early\n", {}))
        # a test that failed, in a program that ran to its end
        whole = self.rows(self.events + events(*failed, ("output", "", "FAIL\n"), last))
        self.assertEqual(whole, self.rows(self.events))

    def test_a_skipped_subtest_is_listed_under_its_test(self):
        rows = self.rows(self.events)
        self.assertEqual([(r[0], r[1], r[3]) for r in rows], [
            ("cmd/restic", "TestBackupVSS", ""), ("internal/archiver", "TestRootDirectory", "#06"),
            ("internal/fs", "TestFATAttributesOnVfat", ""), ("internal/fs", "TestZFSDosFlagsRoundTrip", ""),
            ("internal/restorer", OUTSIDE, "exact"), ("internal/restorer", OUTSIDE, "plain")])
        self.assertEqual(sorted({r[1] for r in rows if gate.ROOTISH.search(r[2])}), ["TestFATAttributesOnVfat", OUTSIDE])
        self.assertTrue(rows[-1][2].endswith("immutable: operation not permitted"), rows[-1])   # its result line isn't
        self.assertEqual(rows[1][2], "tree_test.go:137: skip test on unix")

    def test_the_reason_of_a_long_message_is_kept(self):
        ev = [{"Action": "output", "Output": f"    x_test.go:{i}: " + "logged before it " * 3 + "\n"} for i in range(9)]
        ev += [{"Action": "output", "Output": "    x_test.go:10: can't make /f immutable: operation not permitted\n"},
               {"Action": "skip"}]
        (pkg, test, msg, sub), = self.rows("".join(
            json.dumps(dict(e, Package="github.com/restic/restic/internal/fs", Test="TestX/a/b")) + "\n" for e in ev))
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

    def test_the_root_list_without_the_m_runs_skips(self):
        """No m run on the host is a SKIP; one that was stopped or can't be read isn't, and the line says why."""
        files = restic_files()
        del files["skips.tsv"]
        o = gate.fork_root_outcome(self.listing, dict(files, **{"skips.none": "no m run of restic here\n"}))
        self.assertEqual((o.verdict, o.needs["root-list"], o.extra["root_list"]), ("PASS", "SKIP", "no m run of restic here"))
        o = gate.fork_root_outcome(self.listing, files)
        self.assertEqual((o.verdict, [n for n, v in o.needs.items() if v == "FAIL"]), ("FAIL", ["root-list"]))
        self.assertEqual(o.fails, ["the m run's skips can't be read (job.log): a skip that nobody reviewed isn't noticed"])
        self.assertNotIn("root_list", o.extra)     # (it isn't "no m run")
        log, out, d = ResticSkips.skips(self, exit=None)
        o = gate.fork_root_outcome(self.listing, dict(files, **out, **{"job.log": f"07:59:41 fork-root: run\n{log}07:59:42 fork-root: done\n"}))
        self.assertEqual((o.verdict, o.needs["root-list"], o.fails),
                         ("FAIL", "FAIL", [f"the m run's skips can't be read: the run at {d} was stopped"]))

    def test_no_result_stays_no_result(self):
        self.assertEqual(gate.fork_root_outcome(self.listing, {}).verdict, "HARNESS")


class JobLog(unittest.TestCase):
    def test_no_script_deletes_it(self):
        """hostjob.host_job sends a script's output to OUT/job.log before it runs: the judges read it."""
        ran = []
        for script in sorted(n for n in os.listdir(GATE) if n.endswith(".sh")):
            for line in re.findall(r"^rm -r?f .*", read(GATE, script), re.M):
                if set(re.findall(r"\$\{?(\w+)", line)) != {"out"}:
                    continue
                with tempfile.TemporaryDirectory(prefix="t2-joblog-") as d:
                    put(d, **{"job.log": "said\n", "info.txt": "x"})
                    subprocess.run(["bash", "-c", line], env=dict(os.environ, out=d), check=True, timeout=60)
                    self.assertIn("job.log", os.listdir(d), f"{script}: {line}")
                    ran.append(script)
        self.assertLessEqual({"fork-race.sh", "fork-root.sh", "fork-root-core.sh", "holt-root.sh", "holt-test.sh", "loop.sh", "rescue-test.sh"},
                             set(ran))


class Keys(unittest.TestCase):
    def test_only_the_layers_it_judges_are_keyed_on_it(self):
        """Why it is a file of its own: a change to it makes no loop, holt or image layer due."""
        judge = "testvm/test2/t2lib/gate_judge_fork.py"
        named = [n for n, e in gate.layer_entries(gate.load_layers(REPO)) if judge in e.get("judge", []) + e.get("harness", [])]
        self.assertEqual(sorted(named), sorted(gate.FORK_SCRIPTS))


if __name__ == "__main__":
    unittest.main()
