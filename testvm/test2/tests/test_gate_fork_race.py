"""gate:fork-race:restic (the restic fork's tests under Go's race detector): gate/go-races.py, which reads go test's
output, the list gate/restic-race.txt, the judge (t2lib/gate_judge_fork.py) and the layer's run.  No host needed.

Fixtures (gate_fork/), from cage, restic 1e849b32c, 2026-12-23: races-pass.json, go-races.py's of the four packages'
pass; race-archiver.json, the one repeat of `go test -race -run AddFile -count=300 -json ./internal/archiver` that hit
upstream's race in file_saver.go."""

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

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
FX = os.path.join(HERE, "fixtures", "gate_fork")
GATE = os.path.join(REPO, "testvm", "test2", "gate")
ON_HOST = "/bkoscratch/bko-audit/src/restic-1e849b32cdd5"
COMMIT = "1e849b32cdd5f95f81139ec9cee4a17d3d00bda5"
PKGS = ["cmd/restic", "internal/archiver", "internal/fs", "internal/restorer"]
SAVER = "internal/archiver/file_saver.go"
RAN = "TestAddFileRefused/a_file_in_a_dir"

_tmp, _saved = None, {}


def setUpModule():
    global _tmp
    _tmp = tempfile.mkdtemp(prefix="t2-gate-fork-race-")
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


def listing():
    return read(GATE, "restic-race.txt")


def races(events=None, line300="fnr.node = node", files=None):
    """go-races.py's object for EVENTS (default race-archiver.json's), in a tree whose file_saver.go has the lines the
    race names, 300 as LINE300, and with FILES, {path: its text}."""
    src = tempfile.mkdtemp(prefix="restic-", dir=_tmp)
    os.makedirs(os.path.join(src, "internal", "archiver"))
    for path, text in (files or {}).items():
        os.makedirs(os.path.dirname(os.path.join(src, path)), exist_ok=True)
        with open(os.path.join(src, path), "w", encoding="utf-8") as f:
            f.write(text)
    text = {199: "\t\t\tfnr.node = nil", 300: "\t" + line300}
    with open(os.path.join(src, SAVER), "w", encoding="utf-8") as f:
        f.write("".join(text.get(n, "") + "\n" for n in range(1, 321)))
    text = events if events is not None else read(FX, "race-archiver.json")
    with open(os.path.join(src, "test.json"), "w", encoding="utf-8") as f:
        f.write(text.replace(ON_HOST, src))
    r = subprocess.run([sys.executable, "-I", os.path.join(GATE, "go-races.py"), src, os.path.join(src, "test.json")],
                       capture_output=True, text=True, timeout=60)
    assert (r.returncode, r.stderr) == (0, ""), r.stderr
    return json.loads(r.stdout)


def beside(got):
    """GOT (of some packages) beside the passes of the others."""
    base = json.loads(read(FX, "races-pass.json"))
    base["packages"].update(got["packages"])
    return {"packages": base["packages"], "failed": got["failed"], "races": got["races"]}


def judged(got):
    return judge.fork_race_outcome(listing(), {"races.json": json.dumps(got)})


def event(action, test=None, output=None, pkg="internal/fs", **k):
    e = dict({"Action": action, "Package": "github.com/restic/restic/" + pkg}, **k)
    if test:
        e["Test"] = test
    if output:
        e["Output"] = output
    return json.dumps(e) + "\n"


class GoRaces(unittest.TestCase):
    def test_the_real_race(self):
        got = races()
        self.assertEqual(len(got["races"]), 1)
        x = got["races"][0]
        self.assertEqual((x["pkg"], x["test"], x["n"]), ("internal/archiver", RAN, 1))
        self.assertEqual([(a["op"], a["func"], a["file"], a["line"], a["src"]) for a in x["at"]],
                         [("Write", "internal/archiver.(*fileSaver).saveFile", SAVER, 300, "fnr.node = node"),
                          ("Previous write", "internal/archiver.(*fileSaver).saveFile.func2", SAVER, 199, "fnr.node = nil")])
        self.assertEqual([(f["test"], f["raced"]) for f in got["failed"]], [(RAN, True)])    # not its parent
        self.assertEqual(got["packages"]["internal/archiver"]["result"], "fail")

    def test_a_later_pass_does_not_undo_a_failure(self):
        """-count=N runs a test N times under one name."""
        got = races(read(FX, "race-archiver.json") + event("pass", RAN, pkg="internal/archiver"))
        self.assertEqual([f["test"] for f in got["failed"]], [RAN])

    def test_a_build_that_fails(self):
        imp = "github.com/restic/restic/internal/fs [github.com/restic/restic/internal/fs.test]"
        got = races(json.dumps({"ImportPath": imp, "Action": "build-output", "Output": "internal/fs/node.go:7:2: undefined: x\n"}) +
                    "\n" + json.dumps({"ImportPath": imp, "Action": "build-fail"}) + "\n" + event("start") +
                    event("output", output="FAIL\tgithub.com/restic/restic/internal/fs [build failed]\n") +
                    event("fail", Elapsed=0, FailedBuild=imp))
        o = judged(beside(got))
        self.assertEqual(o.needs["internal/fs"], "FAIL")
        self.assertEqual(o.fails, ["internal/fs: failed: internal/fs/node.go:7:2: undefined: x"])

    def test_a_line_in_parts_is_one_line(self):
        got = races(event("run", "TestA") + event("output", "TestA", "    a_test.go:3: race detected du") +
                    event("output", "TestA", "ring execution of test\n") + event("fail", "TestA") + event("fail"))
        self.assertEqual([(f["test"], f["raced"]) for f in got["failed"]], [("TestA", True)])


class FailedByItselfToo(unittest.TestCase):
    """A test that the known race failed, and whose own check failed as well: `testing.go:1712: race detected ...` says
    the one, a line as any log's the other."""

    FILES = {"internal/archiver/add_files_test.go": "\n" * 97 + "\tt.Logf(\"saved as %v\", id)\n\trtest.OK(t, err)\n\tt.Errorf(msg)\n",
             "internal/archiver/archiver.go": 'package archiver\n', "internal/test/helpers.go": 'import (\n\t"testing"\n)\n'}

    def judge(self, *lines, test=RAN, more=""):
        """The recorded race with LINES in the output of TEST, and the events MORE after it."""
        said = "".join(event("output", test, x + "\n", pkg="internal/archiver") for x in lines)
        return judged(beside(races(said + read(FX, "race-archiver.json") + more, files=self.FILES)))

    def fails(self, want, *lines, **k):
        o = self.judge(*lines, **k)
        self.assertEqual((o.verdict, o.needs["internal/archiver"], o.fails), ("FAIL", "FAIL", ["internal/archiver: " + want]))
        self.assertEqual(o.extra["known_races"], {SAVER + ": fnr.node = node": 1})

    def test_a_check_of_its_own(self):
        by = f"{RAN} failed by itself too, beside a data race: "
        self.fails(by + "archiver_test.go:99: wrong node: want 3 extents, got 1", "    archiver_test.go:99: wrong node: want 3 extents, got 1")
        self.fails(by + "add_files_test.go:100: saved as 1; helpers.go:9: no", "    add_files_test.go:100: saved as 1", "    helpers.go:9: no")
        # where a helper logs in tests that pass, its error
        self.fails(by + "add_files_test.go:233: chdir /mnt/x: no such file", "    add_files_test.go:233: chdir /mnt/x: no such file")
        self.fails(by + "panic: runtime error: index out of range [3]", "panic: runtime error: index out of range [3]")

    def test_logs_are_no_failure(self):
        """The recorded ones among them: `add_files_test.go:233: chdir to ...` is rtest.Chdir's, in tests that passed too."""
        o = self.judge("    add_files_test.go:98: saved as 0123abcd", "    add_files_test.go:71: chdir to /another/place",
                       "    archiver.go:7: a message of the backup's own", "        its second line")
        self.assertEqual((o.verdict, o.fails, o.extra["failed_by_them_alone"]), ("PASS", [], ["internal/archiver " + RAN]))

    def test_the_test_around_it(self):
        self.fails("TestAddFileRefused failed: add_files_test.go:100: 3 cases, want 4", "    add_files_test.go:100: 3 cases, want 4",
                   test="TestAddFileRefused")

    def test_one_that_never_ended(self):
        """The test binary died in it: go test has no result for it, and what came after it didn't run."""
        died = event("run", "TestLast", pkg="internal/archiver") + event("output", "TestLast", "fatal error: all goroutines are asleep\n",
                                                                         pkg="internal/archiver")
        self.fails("TestLast failed: fatal error: all goroutines are asleep", more=died)


class Judge(unittest.TestCase):
    def test_the_list(self):
        pkgs, known = judge.race_list(listing())
        self.assertEqual((pkgs, known), (PKGS, [(SAVER, "fnr.node = node")]))

    def test_the_trial_passes(self):
        o = judged(json.loads(read(FX, "races-pass.json")))
        self.assertEqual((o.verdict, o.needs, o.fails, o.note), ("PASS", {p: "PASS" for p in PKGS}, [], None))
        self.assertEqual(o.extra["packages"]["internal/restorer"]["tests"], 90)

    def test_upstreams_race_is_known(self):
        o = judged(beside(races()))
        self.assertEqual((o.verdict, o.fails), ("PASS", []))
        self.assertEqual(o.extra["known_races"], {SAVER + ": fnr.node = node": 1})
        self.assertEqual(o.extra["failed_by_them_alone"], ["internal/archiver " + RAN])
        self.assertIn("(1 times)", o.note)
        self.assertNotIn("new_races", o.extra)

    def test_any_other_race_fails(self):
        """Another statement of the same functions, and the known one against another file."""
        o = judged(beside(races(line300="fnr.stats = stats")))
        self.assertEqual((o.verdict, o.needs["internal/archiver"], o.needs["internal/fs"]), ("FAIL", "FAIL", "PASS"))
        self.assertEqual(o.fails, ["internal/archiver: data race: write at file_saver.go:300 (fnr.stats = stats), previous "
                                   f"write at file_saver.go:199 (fnr.node = nil), in {RAN}"])
        self.assertIn("Write at 0x00c000130800 by goroutine 248:", o.extra["new_races"][0]["text"])
        got = beside(races())
        got["races"][0]["at"][1].update(file="internal/fs/node.go", src="res.node = nil")
        o = judged(got)
        self.assertEqual(o.needs["internal/archiver"], "FAIL")
        self.assertIn("previous write at internal/fs/node.go:199 (res.node = nil)", o.fails[0])

    def test_the_known_race_hides_nothing_else(self):
        got = beside(races())
        got["races"].append(dict(races(line300="fnr.stats = stats")["races"][0]))
        o = judged(got)
        self.assertEqual((o.verdict, len(o.fails)), ("FAIL", 1))
        got = beside(races())
        got["failed"].append({"pkg": "internal/archiver", "test": "TestOther", "raced": False, "tail": "other_test.go:9: wrong"})
        self.assertEqual(judged(got).fails, ["internal/archiver: TestOther failed: other_test.go:9: wrong"])

    def test_a_lost_stack(self):
        """Go doesn't always have the stack of the earlier access."""
        got = beside(races())
        got["races"][0]["at"][1] = {"op": "Previous write", "func": "", "file": "", "line": 0, "src": ""}
        self.assertEqual(judged(got).verdict, "PASS")
        got["races"][0]["at"][0]["src"] = "x++"
        o = judged(got)
        self.assertEqual(o.verdict, "FAIL")
        self.assertIn("previous write in a lost stack", o.fails[0])

    def test_no_result_is_no_pass(self):
        got = json.loads(read(FX, "races-pass.json"))
        del got["packages"]["internal/restorer"]
        got["packages"]["internal/fs"].update(result=None, tail="panic: test timed out after 20m0s")
        got["packages"]["cmd/restic"].update(tests=0)
        got["failed"] = [{"pkg": "internal/archiver", "test": "TestX", "raced": True, "tail": ""}]
        o = judged(got)
        self.assertEqual(set(o.needs.values()), {"FAIL"})
        text = "\n".join(o.fails)
        for want in ("internal/restorer: go test gave no result for it", "timed out after 20m0s", "cmd/restic: no test ran",
                     "TestX failed by a data race whose report isn't in the output"):
            self.assertIn(want, text)
        self.assertEqual(judge.fork_race_outcome(listing(), {"job.log": "boom"}).verdict, "HARNESS")
        self.assertEqual(judge.fork_race_outcome("# nothing\n", {}).verdict, "HARNESS")


class Run(unittest.TestCase):
    def test_the_layer_runs_its_script_and_judge(self):
        class IO(tg.FakeIO):
            def fetch(self, host, d, names):
                if ".submitted" in names:
                    return super().fetch(host, d, names)
                return {n: v for n, v in {"races.json": read(FX, "races-pass.json"),
                                          "info.txt": "go=go version go1.26.10 linux/amd64\n"}.items() if n in names}
        io = IO()
        env, _ = tg.env_with(io, ["gate:fork-race:restic"])
        o = gate.run_fork_script(env, "cinqcent", 1, COMMIT, "fork-race:restic")
        self.assertEqual((o.verdict, set(o.needs)), ("PASS", set(PKGS)))
        self.assertEqual((o.meta["commits"], o.meta["go"]), ({"restic": COMMIT}, "go version go1.26.10 linux/amd64"))
        start = next(c[2] for c in io.calls if c[0] == "start").replace("'\"'\"'", "'")
        self.assertIn("cmp-run.sh --reserve 2 6", start)
        self.assertIn(f"testvm/test2/gate/fork-race.sh --commit {COMMIT} ", start)

    def test_it_is_the_gates_alone(self):
        """The guests of SticTest2 and HoltTest2 don't wait for it."""
        layers = gate.load_layers(REPO)
        self.assertIn("fork-race:restic", gate.family_layers("gate", layers)["fast"])
        for f in ("stic", "holt"):
            self.assertNotIn("fork-race:restic", gate.family_layers(f, layers)["fast"])

    def test_the_script(self):
        text = read(GATE, "fork-race.sh")
        self.assertIn("CGO_ENABLED=1", text)
        self.assertRegex(text, r'"\$go" test -race -count=1 -json .* \$pkgs >"\$out/test\.json"')
        e = gate.layer_entry(gate.load_layers(REPO), "fork-race:restic")
        # go's own limit ends a test that hangs before the layer's does
        self.assertLess(int(re.search(r"-timeout (\d+)m", text).group(1)) * 60, e["timeout_s"])
        self.assertIn("--reserve %d %d;" % tuple(e["reserve"]), text)


if __name__ == "__main__":
    unittest.main()
