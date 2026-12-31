"""gate:rescue (GateTest2's layer of bko-rescue's own tests): what it is keyed on, that rescue/
is always a commit's and touches no other cell, its judge, its runner and put_rescue (for real,
on this machine), gate/rescue-test.sh end to end with a faked rustup and faked tests, and the
PASS that stick/img-refresh-rescue.sh asks for (gate/rescue-pass).  No host needed.

Fixtures (tests/fixtures/rescue_gate/): the logs of a run on the Mac at eceb04ea8 (2026-12-23),
cut to their heads, ends and one test binary's lines."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import COMMIT_SCOPE, SCOPE, canonical, copies, gate, hostjob, hostrun, keys, ledger, words  # noqa: E402
from t2lib import gate_judge_rescue as judge  # noqa: E402
import shtools  # noqa: E402
import test_gate as tg  # noqa: E402 - its fakes and facts
import world  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
FX = os.path.join(HERE, "fixtures", "rescue_gate")
_saved, _tmp = {}, None


def setUpModule():
    global _tmp
    _tmp = tempfile.mkdtemp(prefix="t2-gate-rescue-")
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


def fx(name):
    with open(os.path.join(FX, name), encoding="utf-8") as f:
        return f.read()


def resolve(src, cell="gate:rescue"):
    return keys.resolve(cell, src, tg.facts(), keys.Specs(src), dict(tg.GIT, set="bko-bin"))


# --- what it is keyed on -------------------------------------------------------------------

class Inputs(unittest.TestCase):
    """The layer's entry in this checkout's layers.json against what the checkout holds."""

    # rescue/'s files no step of rescue-test.sh reads: its manual, the header test's (build-holt.sh
    # runs it on each platform), the commit git archive writes for build-holt.sh's record, and git's.
    NOT_READ = re.compile(r"rescue/(README\.md|COMMIT|\.gitignore|abi/.*)\Z")

    @classmethod
    def setUpClass(cls):
        cls.src = tg.repo_source()
        cls.entry = gate.layer_entry(gate.load_layers(REPO), "rescue")
        cls.globs = [keys.glob_re(p[len("tree:"):] if p.startswith("tree:") else p) for p in cls.entry["harness"]]

    def keyed(self, path):
        return any(g.match(path) for g in self.globs)

    def test_the_layer(self):
        self.assertEqual((self.entry["part"], self.entry["families"]), ("fast", ["gate"]))
        self.assertEqual(self.entry["needs"], list(judge.STEPS))
        # every terminal test can run to its own limit within the layer's, the cargo steps beside them
        step_s = int(re.search(r"RESCUE_STEP_S:-(\d+)\}", tg.read_file(Script.SCRIPT)).group(1))
        self.assertGreaterEqual(self.entry["timeout_s"], len(judge.TERMINAL) * step_s + 900)
        self.assertEqual(gate.needed_inputs(self.entry), [tg.HOLT_TC_RUSTC, tg.HAIKU_TC_RUSTC])
        self.assertIn("rescue", gate.FAST_ORDER)
        # GateTest2's alone (and SweepTest2's, whose gate part is GateTest2's layers)
        self.assertIn("rescue", gate.family_layers("gate")["fast"])
        for fam in ("holt", "stic"):
            self.assertNotIn("rescue", sum(gate.family_layers(fam).values(), []), fam)

    def test_every_file_of_rescue_is_keyed_or_known_as_not_read(self):
        """A new file of rescue/ is an input of the layer, or this test's list says no step reads it."""
        files = [p for p in self.src.files() if p.startswith("rescue/")]
        self.assertGreater(len(files), 150)
        self.assertEqual([p for p in files if not self.keyed(p) and not self.NOT_READ.match(p)], [])
        self.assertEqual([p for p in files if self.keyed(p) and self.NOT_READ.match(p)], [])

    def test_every_path_the_sources_compile_in_or_read_is_keyed(self):
        """rescue/'s Rust files: #[path] and include!, include_str!, include_bytes!, relative to the
        file; and what a test reads at run time, "../X" beside the crate's directory."""
        compiled, read, files = [], [], self.src.files()
        for p in files:
            if not (p.startswith("rescue/") and p.endswith(".rs")):
                continue
            text = self.src.read(p).decode("utf-8")
            for m in re.finditer(r'#\[path\s*=\s*"([^"]+)"\]|include(?:_str|_bytes)?!\(\s*"([^"]+)"\s*\)', text):
                q = os.path.normpath(os.path.join(os.path.dirname(p), m.group(1) or m.group(2)))
                compiled.append(q)
                self.assertTrue(self.keyed(q), f"{p} compiles in {q}")
            for m in re.finditer(r'"(?:\{\})?/?(\.\./[A-Za-z][^"{]*)["{]', text):
                q = os.path.normpath(os.path.join("rescue", m.group(1)))
                for q in self.asked_for(p, text, m, q) or [q]:
                    hits = [f for f in files if f == q or f.startswith(q + "/")]
                    self.assertTrue(hits or not os.path.exists(os.path.join(REPO, q)), f"{p} reads {q}, in no private copy")
                    read.append(q)
                    self.assertEqual([f for f in hits if not self.keyed(f)], [], f"{p} reads {q}")
        self.assertIn("holt/src/json.rs", compiled)
        for q in ("holt/src/bip39-english.txt", "holt/src/stick.rs", "holt/src/report/zfs.rs", "testvm/rescue", "testvm/rescue/scenarios"):
            self.assertIn(q, read)
        self.assertNotIn("holt/src", read)

    def asked_for(self, p, text, m, q):
        """The files that P's helper reads, where M, a path of its TEXT, is Q and then the helper's
        only argument (report.rs's holt_source: "../holt/src/{rel}"): Q/X for each call of it, which
        must give X as a literal.  None: M is no such path, and all of Q counts."""
        rest = re.match(r'(\w+)\}"', text[m.end():])
        fns = rest and re.findall(r"\bfn (\w+)\((\w+): &str\)", text[:m.start()])
        if not fns or fns[-1][1] != rest.group(1):
            return None
        name = fns[-1][0]
        calls = re.findall(r"(?<!fn )\b%s\(([^)]*)\)" % name, text)
        self.assertTrue(calls, f"{p}: nothing calls {name}")
        for c in calls:
            self.assertRegex(c, r'\A"[^"{}]+"\Z', f"{p}: {name}'s argument isn't a literal, so what it reads isn't known")
        return [os.path.normpath(os.path.join(q, c.strip('"'))) for c in calls]

    def test_every_file_the_schema_check_reads_is_keyed(self):
        """demo-test.py's holt_schema.py: every document of holt/tests it knows the name of, and
        the sources whose lists of codes it compares."""
        r = subprocess.run([sys.executable, "-B", "-c",
                            "import json, sys; sys.path.insert(0, sys.argv[1]); import holt_schema as h; "
                            "print(json.dumps([[p for d in sys.argv[2:] for _, p in h.walk(d)], [f for f, _ in h.CODE_LISTS]]))",
                            os.path.join(REPO, "testvm", "rescue"), os.path.join(REPO, "holt", "tests", "corpus"),
                            os.path.join(REPO, "holt", "tests", "fixtures")], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr[-600:])
        docs, lists = json.loads(r.stdout)
        docs = [os.path.relpath(p, REPO) for p in docs]
        self.assertGreater(len(docs), 100)
        self.assertIn("holt/src/stick.rs", lists)
        self.assertEqual([p for p in docs + lists if not self.keyed(p)], [])

    def test_no_other_cell_names_rescue(self):
        """rescue/ in another cell's inputs would make its edits re-key that cell."""
        for fam in ("gate", "stic", "holt", "guest", "img"):
            sf = keys.Specs(self.src).get(fam)
            for n in sf.names():
                if (fam, n) == ("gate", "rescue"):
                    continue
                e = sf.entry(n)
                bad = [x for g in ("harness", "judge", "plumbing", "xguest") for x in e.get(g) or []
                       if isinstance(x, str) and x.lstrip("?").split(":")[-1].startswith("rescue/")]
                self.assertEqual(bad, [], f"{fam}:{n}")


class FromACommit(unittest.TestCase):
    """rescue/ is planned, shipped and measured as a commit has it (a repo of our own)."""

    LAYERS = {"v": 1, "layers": {
        "rescue": {"part": "fast", "families": ["gate"], "harness": ["rescue/Cargo.toml", "tree:rescue/src/**",
                                                                     "holt/src/json.rs"], "judge": []},
        "bin:abi": {"part": "fast", "families": ["gate"], "harness": ["testvm/**"], "judge": []}}}

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="commit-", dir=_tmp)
        self.repo = os.path.join(self.d, "repo")
        os.makedirs(self.repo)
        for p, t in {"testvm/test2/gate/layers.json": json.dumps(self.LAYERS), "testvm/x.sh": "x\n",
                     "stick/y": "y\n", "holt/src/json.rs": "// json\n", "rescue/Cargo.toml": "[package]\n",
                     "rescue/src/main.rs": "fn main() {}\n", "rescue/.gitignore": "/target\n"}.items():
            world.write(self.repo, p, t)
        world.git(self.repo, "init", "-q", "-b", "main")
        self.commit = self.commit_all("one")

    def commit_all(self, msg):
        world.git(self.repo, "add", "-A")
        world.git(self.repo, "commit", "-qm", msg)
        return world.git(self.repo, "rev-parse", "HEAD")

    def key(self, cell="gate:rescue"):
        return resolve(keys.CheckoutSource(self.repo), cell).key

    def test_an_uncommitted_edit_changes_nothing_and_a_commit_the_layer_alone(self):
        k, other, pv = self.key(), self.key("gate:bin:abi"), copies.preview(self.repo)
        self.assertEqual(resolve(keys.CheckoutSource(self.repo)).unknown, [])
        world.write(self.repo, "rescue/src/main.rs", "fn main() { edited() }\n")
        world.write(self.repo, "rescue/src/new.rs", "// untracked\n")
        world.write(self.repo, "rescue/target/debug/bko-rescue", "a build\n")
        now = copies.preview(self.repo)
        self.assertEqual((now.id, now.dirty, now.hashes), (pv.id, {}, pv.hashes))   # no copy, no dirty row
        self.assertEqual((self.key(), self.key("gate:bin:abi")), (k, other))
        self.commit_all("two")
        self.assertNotEqual(self.key(), k)
        self.assertEqual(self.key("gate:bin:abi"), other)
        # what the layer reads of holt/ is the working tree's, as every layer's
        k = self.key()
        world.write(self.repo, "holt/src/json.rs", "// json, edited\n")
        self.assertNotEqual(self.key(), k)
        self.assertEqual(list(copies.preview(self.repo).dirty), ["holt/src/json.rs"])

    def test_no_commit_no_inputs(self):
        """A tree that is no git checkout: rescue/'s inputs are missing, everything else is read."""
        bare = os.path.join(self.d, "bare")
        shutil.copytree(self.repo, bare, ignore=shutil.ignore_patterns(".git"))
        env = dict(os.environ, GIT_CEILING_DIRECTORIES=self.d)
        with mock.patch.dict(os.environ, env):
            r = resolve(keys.CheckoutSource(bare))
        self.assertEqual(r.inputs["harness"]["tree:rescue/src/**"], "missing")
        self.assertTrue(r.unknown)
        self.assertTrue(r.inputs["harness"]["holt/src/json.rs"].startswith("sha256:"))

    def local_env(self):
        """A RunEnv whose one host, "local", is this machine, with a private copy of the commit."""
        copy = os.path.join(self.d, "copy", self.commit[:7])
        os.makedirs(os.path.join(copy, "testvm", "test2"))
        shutil.copytree(os.path.join(REPO, "testvm", "test2", "t2lib"), os.path.join(copy, "testvm", "test2", "t2lib"),
                        ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copy(os.path.join(REPO, "testvm", "hosts.json"), os.path.join(copy, "testvm", "hosts.json"))
        for p in ("testvm/x.sh", "testvm/test2/gate/layers.json", "holt/src/json.rs"):
            os.makedirs(os.path.dirname(os.path.join(copy, p)), exist_ok=True)
            shutil.copy(os.path.join(self.repo, p), os.path.join(copy, p))
        with open(os.path.join(copy, "T2-COPY.json"), "w") as f:
            json.dump({"id": self.commit[:7], "commit": self.commit, "dirty": {}}, f)
        ctx = tg.Ctx()
        ctx.checkout, ctx.hosts, ctx.facts = self.repo, ["local"], {"local": tg.facts("local")}
        ctx.run = tg.RS()
        ctx.run.copy = {"local": {"id": self.commit[:7], "path": copy}}
        ctx.run.host_root = os.path.join(self.d, "host")
        with mock.patch.object(gate, "BASELINE_PATH", "none"):
            return gate.RunEnv(ctx, None, io=CountingIO()), copy

    def test_put_rescue_ships_the_copys_commit_once(self):
        world.write(self.repo, "rescue/src/main.rs", "fn main() { edited() }\n")
        world.write(self.repo, "rescue/target/debug/bko-rescue", "a build\n")
        env, copy = self.local_env()
        self.assertEqual(gate.put_rescue(env, "local"), (self.commit, None))
        got = {p: t for p, t in copies.tree_hashes(copy, ("rescue",)).items()}
        self.assertEqual(sorted(got), ["rescue/.gitignore", "rescue/Cargo.toml", "rescue/T2-COMMIT", "rescue/src/main.rs"])
        self.assertEqual(tg.read_file(os.path.join(copy, "rescue/src/main.rs")), "fn main() {}\n")   # not the edit
        self.assertEqual(tg.read_file(os.path.join(copy, "rescue/T2-COMMIT")), self.commit + "\n")
        self.assertEqual([n for n in os.listdir(copy) if n.startswith(".rescue")], [])               # no part left
        self.assertEqual(os.listdir(os.path.join(env.mac_root, "runs", env.run, "gate", "rescue")), [])
        n = len(env.io.sent)
        self.assertEqual(gate.put_rescue(env, "local"), (self.commit, None))     # there: nothing is sent again
        self.assertEqual((n, len(env.io.sent)), (1, 1))
        # the copy's own check doesn't see it, and the key measured from the copy is the plan's
        self.assertEqual([p for p in copies.tree_hashes(copy, SCOPE) if p.startswith("rescue")], [])
        there = resolve(keys.TreeSource(copy, scope=SCOPE + COMMIT_SCOPE))
        self.assertEqual((there.unknown, there.key), ([], self.key()))
        self.assertNotEqual(resolve(keys.TreeSource(copy)).key, there.key)

    def test_the_host_measures_the_shipped_rescue(self):
        """hostrun.HostCtx (HOST_SCRIPT's, from the copy's own t2lib) reads COPY/rescue."""
        env, copy = self.local_env()
        self.assertEqual(gate.put_rescue(env, "local")[1], None)
        ctx = hostrun.HostCtx(tool=os.path.join(copy, "testvm", "test2", "t2-host"))
        self.assertEqual(resolve(ctx.source()).key, self.key())

    def test_put_rescue_says_why_it_cant(self):
        env, copy = self.local_env()
        os.makedirs(os.path.join(copy, "rescue", "src"))                 # one no put_rescue made
        commit, why = gate.put_rescue(env, "local")
        self.assertIsNone(commit)
        self.assertIn(f"can't put {self.commit[:12]}'s rescue/ on local", why)
        os.unlink(os.path.join(copy, "T2-COPY.json"))
        self.assertIn("doesn't say what commit it is of", gate.put_rescue(env, "local")[1])


class CountingIO(hostjob.HostIO):
    """The real host I/O; .sent: the bytes of each sh() that sent some."""

    def __init__(self):
        super().__init__()
        self.sent = []

    def sh(self, host, cmd, timeout=60, input=None):
        if input is not None:
            self.sent.append(len(input))
        return super().sh(host, cmd, timeout=timeout, input=input)


class Planned(unittest.TestCase):
    """The planner's word on uncommitted files of rescue/."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="plan-", dir=_tmp)
        cls.w = world.World(cls.tmp)
        spec = json.loads(cls.w.read("testvm/test2/gate/layers.json"))
        spec["entries"]["rescue"] = {"part": "fast", "harness": ["tree:rescue/src/**"]}
        cls.w.edit("rescue/src/main.rs", "fn main() {}\n")
        cls.w.edit("testvm/test2/gate/layers.json", json.dumps(spec), commit=True)

    def cell(self, *rows):
        p = self.w.plan("GateTest2 plan", rows)
        return p, p.cell("gate:rescue")

    def test_a_pass_stands_and_the_plan_says_what_it_doesnt_test(self):
        p, c = self.cell()
        self.assertEqual((c.status, c.rule), ("due", "new"))
        self.assertFalse([n for n in p.notes if "rescue/" in n])
        row = self.w.row(c, c.placed, plan_=p)
        self.assertEqual(self.cell(row)[1].status, "current")
        self.w.edit("rescue/src/main.rs", "fn main() { edited() }\n")
        self.w.edit("rescue/src/more.rs", "// untracked\n")
        p, c = self.cell(row)
        self.assertEqual(c.status, "current")
        self.assertIn("2 uncommitted file(s) in rescue/ are not tested: gate:rescue takes it from a commit", p.notes)
        self.assertIn(f"tests rescue/ at {self.w.head()[:7]}: 2 uncommitted file(s) there are not tested", c.reasons)
        self.w.edit("rescue/src/main.rs", "fn main() { edited() }\n", commit=True)
        p, c = self.cell(row)
        self.assertEqual((c.status, c.rule), ("due", "changed:harness"))
        self.assertFalse([n for n in p.notes if "rescue/" in n])


# --- the judge -----------------------------------------------------------------------------

def passed():
    """(steps, logs, info) of a run whose every step passed."""
    logs = {n + ".log": fx(n + ".log") for n in ("cargo-test",) + judge.TERMINAL}
    logs.update({"msrv.log": "    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.42s\n", "build.log": ""})
    info = {"toolchain": "1.94.1", "msrv_toolchain": "1.85.1", "msrv_rustc": "rustc 1.85.1 (4eb161250 2025-03-15)",
            "rust_version": "1.85", "haiku_rustc": "rustc 1.94.1 (e408947bf 2026-03-25)", "ram_peak_kib": "345678"}
    return {s: {"rc": 0, "secs": 9, "note": ""} for s in judge.STEPS}, logs, info


class Judge(unittest.TestCase):
    def judge(self, steps=None, logs=None, **info):
        s, l, i = passed()
        for k, v in (steps or {}).items():
            if v is None:
                del s[k]
            else:
                s[k] = dict(s[k], **v)
        return judge.rescue_outcome(s, dict(l, **(logs or {})), dict(i, **info))

    def failed(self, o, need, text):
        self.assertEqual(o.verdict, "FAIL")
        self.assertEqual({n for n, v in o.needs.items() if v != "PASS"}, {need})
        self.assertEqual(len(o.fails), 1, o.fails)
        self.assertIn(text, o.fails[0])
        self.assertTrue(o.fails[0].startswith(need + ": "), o.fails[0])

    def test_a_pass(self):
        o = self.judge()
        self.assertEqual((o.verdict, o.needs, o.fails, o.note), ("PASS", {s: "PASS" for s in judge.STEPS}, [], None))
        self.assertEqual(o.extra["cargo"], {"results": 3, "passed": 501, "failed": 0, "ignored": 0, "filtered": 0})
        self.assertEqual(o.extra["terminal"]["pty-test"], {"ok": 4, "failed": 0, "skipped": 0})
        self.assertEqual(o.extra["toolchains"]["msrv_toolchain"], "1.85.1")
        self.assertEqual(o.ram_peak_kib, 345678)

    def test_a_missing_or_skipped_step_is_a_fail(self):
        for s in judge.STEPS:
            self.failed(self.judge({s: None}), s, "didn't run")
            self.failed(self.judge({s: {"rc": "skip", "note": "no bko-rescue was built"}}), s,
                        "skipped: no bko-rescue was built")

    def test_each_step_by_its_own_exit(self):
        for s in judge.STEPS:
            self.assertEqual(self.judge({s: {"rc": 1}}).needs[s], "FAIL", s)

    def test_msrv_and_build(self):
        err = "error[E0658]: `let` expressions in this position are unstable\n --> src/lib.rs:3:8\n"
        o = self.judge({"msrv": {"rc": 101}}, {"msrv.log": err})
        self.failed(o, "msrv", "bko-rescue no longer builds on its rust-version 1.85 (rustc 1.85.1 (4eb161250 2025-03-15)): "
                               "`let` expressions in this position are unstable")
        o = self.judge({"haiku": {"rc": 101}}, {"haiku.log": err})
        self.failed(o, "haiku", "bko-rescue no longer builds with Haiku's own Rust (rustc 1.94.1 (e408947bf 2026-03-25)): "
                                "`let` expressions in this position are unstable")
        self.failed(self.judge({"build": {"rc": 101}}, {"build.log": "error: linking with `cc` failed\n"}), "build",
                    "linking with `cc` failed")

    def test_cargo_test(self):
        log = fx("cargo-test.log")
        bad = log.replace("test tests::options ... ok", "test tests::options ... FAILED").replace(
            "ok. 3 passed; 0 failed", "FAILED. 2 passed; 1 failed") + "error: 1 target failed:\n    `--bin bko-rescue`\n"
        self.failed(self.judge({"cargo-test": {"rc": 101}}, {"cargo-test.log": bad}), "cargo-test",
                    "1 failed: tests::options")
        # a FAILED line counts whatever cargo's exit says
        self.failed(self.judge(logs={"cargo-test.log": bad}), "cargo-test", "1 failed: tests::options")
        died = "\n".join(log.splitlines()[:12]) + "\nerror: test failed, to rerun pass `--lib`\n\nCaused by:\n  " \
            "process didn't exit successfully: `/mnt/bko-ram/x/bko_rescue-d1a2` (signal: 6, SIGABRT: process abort signal)\n"
        self.failed(self.judge({"cargo-test": {"rc": 101}}, {"cargo-test.log": died}), "cargo-test",
                    "a test binary died (signal: 6, SIGABRT: process abort signal)")
        self.failed(self.judge(logs={"cargo-test.log": ""}), "cargo-test", "exit 0, 0 passed in 0 test binaries")
        none = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
        self.failed(self.judge(logs={"cargo-test.log": none}), "cargo-test", "exit 0, 0 passed in 1 test binaries")

    def test_a_terminal_test(self):
        log = fx("pty-test.log")
        bad = log.replace("ok   --check-tty leaves the settings as they were",
                          "FAIL --check-tty leaves the settings as they were").replace("0 failed", "1 failed")
        self.failed(self.judge({"pty-test": {"rc": 1}}, {"pty-test.log": bad}), "pty-test",
                    "1 failed: --check-tty leaves the settings as they were")
        self.failed(self.judge(logs={"pty-test.log": bad}), "pty-test", "1 failed")      # whatever its exit says
        cut = "\n".join(log.splitlines()[:3]) + "\nTraceback (most recent call last):\nOSError: out of pty devices\n"
        self.failed(self.judge({"pty-test": {"rc": 1}}, {"pty-test.log": cut}), "pty-test", "OSError: out of pty devices")
        self.failed(self.judge(logs={"pty-test.log": cut}), "pty-test", 'exit 0, 2 checks ok, no "0 failed" at its end')
        self.failed(self.judge(logs={"pty-test.log": "0 failed\n"}), "pty-test", "0 checks ok")   # it checked nothing
        self.failed(self.judge({"pty-test": {"rc": 124, "secs": 900}}, {"pty-test.log": cut}), "pty-test",
                    "ended at its time limit after 900 s, 2 checks ok")

    def test_what_the_tests_left_out_is_counted_and_shown(self):
        cargo = fx("cargo-test.log").replace("test tests::bad_options ... ok", "test tests::bad_options ... ignored, needs a tty")
        cargo = cargo.replace("ok. 3 passed; 0 failed; 0 ignored", "ok. 2 passed; 0 failed; 1 ignored")
        app = "skip network: nas.local answers here\n" + fx("app-test.log")
        o = self.judge(logs={"cargo-test.log": cargo, "app-test.log": app})
        self.assertEqual(o.verdict, "PASS")
        self.assertEqual((o.extra["cargo"]["ignored"], o.extra["terminal"]["app-test"]["skipped"]), (1, 1))
        self.assertEqual(o.note, "2 ignored or skipped in its tests: cargo test tests::bad_options (needs a tty); "
                                 "app-test network: nas.local answers here")


# --- the runner ----------------------------------------------------------------------------

class RescueIO(tg.FakeIO):
    """A host whose copy is of commit c..., with a rescue-test.sh run's files."""

    COMMIT = "c" * 40

    def __init__(self, files=None, there=False, **k):
        super().__init__(**k)
        self.files, self.there, self.put = files or {}, there, []

    def sh(self, host, cmd, timeout=60, input=None):
        if "T2-COMMIT" in cmd and input is None:
            return (0 if self.there else 1), "", ""
        if input is not None:
            self.put.append((host, cmd, input))
            self.there = True
            return 0, "", ""
        return super().sh(host, cmd, timeout, input)

    def script(self, host, script, data, timeout=120):
        if not data.get("measure") and not data.get("append"):
            return {"tree": {"commit": self.COMMIT, "dirty": {}}}
        return super().script(host, script, data, timeout)

    def local(self, argv, cwd=None, env=None, timeout=None):
        self.calls.append(("local", argv))
        with open(argv[argv.index("-o") + 1], "wb") as f:
            f.write(b"a tar")
        return 0, ""

    def fetch(self, host, d, names):
        got = super().fetch(host, d, names)
        return got if got else {n: self.files[n] for n in names if n in self.files}


def run_files(**steps):
    s, logs, info = passed()
    tsv = "".join(f"{n}\t{steps.get(n.replace('-', '_'), 0)}\t9\t\n" for n in judge.STEPS)
    return dict(logs, **{"steps.tsv": tsv, "info.txt": "".join(f"{k}={v}\n" for k, v in info.items())})


class Runner(unittest.TestCase):
    def test_a_run(self):
        io = RescueIO(run_files())
        env, _ = tg.env_with(io, ["gate:rescue"])
        r = gate.run_layers(None, ["rescue"], "fast", env=env)
        self.assertEqual((r["exit"], [c["verdict"] for c in r["cells"]]), (0, ["PASS"]))
        host = r["cells"][0]["host"]
        start = next(c[2] for c in io.calls if c[0] == "start")
        self.assertIn("~/backotter-work/cmp-run.sh --reserve 1 4", start)
        self.assertIn("/home/m/c/6fff54b/testvm/test2/gate/rescue-test.sh --out ", start)
        self.assertIn("WEAR_TAG=gate:t2g-20261108T0500-4f2a:rescue ", start)
        self.assertIn("--ram /mnt/bko-ram/t2g-20261108T0500-4f2a-rescue", start)
        git = next(c[1] for c in io.calls if c[0] == "local")
        self.assertEqual((git[:4], git[-2:]), (["git", "-C", REPO, "archive"], [io.COMMIT, "rescue"]))
        self.assertEqual([(h, b) for h, _, b in io.put], [(host, b"a tar")])
        row = io.rows[0]
        self.assertEqual((row["cell"], row["verdict"], row["meta"]["rescue"]["commit"]), ("gate:rescue", "PASS", io.COMMIT))
        self.assertEqual(row["needs"], {s: "PASS" for s in judge.STEPS})

    def test_a_failed_step_fails_the_layer_and_the_run(self):
        env, _ = tg.env_with(RescueIO(run_files(demo_test=1)), ["gate:rescue"])
        r = gate.run_layers(None, ["rescue"], "fast", env=env)
        self.assertEqual((r["exit"], r["cells"][0]["verdict"], r["cells"][0]["needs"]["demo-test"]), (1, "FAIL", "FAIL"))
        self.assertEqual(len(r["cells"][0]["rows"]), 2)     # a FAIL runs once more

    def test_no_rescue_on_the_host_is_harness_and_starts_nothing(self):
        io = RescueIO(run_files())
        io.local = lambda argv, **k: (128, "fatal: not a valid object name")
        env, _ = tg.env_with(io, ["gate:rescue"])
        r = gate.run_layers(None, ["rescue"], "fast", env=env)
        self.assertEqual(r["cells"][0]["verdict"], "HARNESS")
        self.assertIn("git archive cccccccccccc rescue: fatal", r["cells"][0]["fails"][0])
        self.assertFalse([c for c in io.calls if c[0] == "start"])

    def test_a_refusal_is_harness(self):
        env, _ = tg.env_with(RescueIO({"job.log": "rescue-test: no Rust 1.95.0\n"}), ["gate:rescue"])
        r = gate.run_layers(None, ["rescue"], "fast", env=env)
        self.assertEqual(r["cells"][0]["verdict"], "HARNESS")
        self.assertIn("no Rust 1.95.0", r["cells"][0]["fails"][0])

    def test_the_report_shows_what_was_left_out(self):
        f = run_files()
        f["app-test.log"] = "skip network: nas.local answers here\n" + f["app-test.log"]
        ctx = tg.Ctx()
        ctx.run = tg.RS()
        r = gate.run(ctx, tg.Plan([tg.PC("gate:rescue")]), io=RescueIO(f))
        self.assertEqual(r["notes"], ["gate:rescue: 1 ignored or skipped in its tests: app-test network: nas.local answers here"])


# --- gate/rescue-test.sh -------------------------------------------------------------------

FAKE_CARGO = r"""#!/bin/bash
# rustup's proxy, faked: +TOOLCHAIN first; then what cargo (or rustc) would do here.
me=$(basename "$0")
tc=$FAKE_DEFAULT
case ${1:-} in +*) tc=${1#+}; shift ;; esac
case " $FAKE_TCS " in *" $tc "*) ;; *) echo "error: toolchain '$tc' is not installed" >&2; exit 1 ;; esac
[[ ${1:-} == -V ]] && { echo "$me $tc.0 (fake 2026-01-01)" | sed 's/\([0-9]*\.[0-9]*\.[0-9]*\)\.0/\1/'; exit 0; }
echo "$tc $* in $(basename "$PWD") GOLDEN=${BKO_RESCUE_GOLDEN-unset} FUZZ=${BKO_RESCUE_FUZZ-unset} TMPDIR=$TMPDIR -> $(readlink "$TMPDIR")" >>"$FAKE_LOG"
case $1 in
    test) cat "$FAKE_TEST_LOG"; exit "${FAKE_TEST_RC:-0}" ;;
    build) [[ -n ${FAKE_NO_BIN:-} ]] && { echo "error[E0308]: mismatched types"; exit 101; }
           mkdir -p "$CARGO_TARGET_DIR/debug" && printf '#!/bin/sh\n' >"$CARGO_TARGET_DIR/debug/bko-rescue" &&
               chmod 755 "$CARGO_TARGET_DIR/debug/bko-rescue" ;;
esac
exit 0
"""

FAKE_TERMINAL = """import os, sys
print("== %s" % os.path.basename(sys.argv[0]))
print("ok   it runs %s" % os.path.basename(sys.argv[1]))
print("%d failed" % 0)
"""


class Script(unittest.TestCase):
    """rescue-test.sh: --check as test_gate's HoltTestScript, and whole runs, with /mnt/bko-ram and
    /tmp directories of the test's own (in the script's text: it takes no others), a faked rustup
    and faked terminal tests."""

    SCRIPT = os.path.join(REPO, "testvm", "test2", "gate", "rescue-test.sh")

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2rs")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.bin = os.path.join(self.d, "bin")
        self.ram = os.path.join(self.d, "ram")
        os.makedirs(self.ram)
        for n in ("cargo", "rustc"):
            world.write(self.bin, n, FAKE_CARGO, 0o755)
        world.write(self.bin, "rustup", "#!/bin/bash\nexit 0\n", 0o755)
        world.write(self.bin, "mountpoint", "#!/bin/bash\nexit 0\n", 0o755)
        world.write(self.bin, "timeout", "#!/bin/bash\n[[ $1 == -k ]] && shift 2\nshift\nexec \"$@\"\n", 0o755)
        self.top = os.path.join(self.d, "copy")
        world.write(self.top, "rescue/Cargo.toml", tg.HOLT_TOML % "1.95")
        world.write(self.top, "rescue/T2-COMMIT", "c" * 40 + "\n")
        for t in judge.TERMINAL:
            world.write(self.top, f"testvm/rescue/{t}.py", FAKE_TERMINAL)
        text = tg.read_file(self.SCRIPT)
        for was, now in (("/mnt/bko-ram", self.ram), ("mktemp -u /tmp/rXXX", f"mktemp -u {self.d}/rXXX")):
            self.assertIn(was, text)
            text = text.replace(was, now)
        world.write(self.top, "testvm/test2/gate/rescue-test.sh", text, 0o755)
        self.log, self.out = os.path.join(self.d, "calls.log"), os.path.join(self.d, "out")

    def sh(self, *args, script=None, tcs="1.95.0 1.94.1", **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("HOLT_", "RUSTUP_", "CARGO", "BKO_RESCUE", "RESCUE_"))}
        e.update(CARGO=os.path.join(self.bin, "cargo"), PATH=self.bin + os.pathsep + os.environ["PATH"], FAKE_TCS=tcs,
                 FAKE_LOG=self.log, FAKE_DEFAULT="1.85.1", FAKE_TEST_LOG=os.path.join(FX, "cargo-test.log"), **env)
        return subprocess.run(["bash", script or os.path.join(self.top, "testvm/test2/gate/rescue-test.sh"), *args],
                              capture_output=True, text=True, env=e, timeout=120)

    def run_it(self, **env):
        r = self.sh("--out", self.out, "--ram", os.path.join(self.ram, "run-rescue"), **env)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(os.listdir(self.ram), [])                    # the RAM directory is gone
        f = {n: tg.read_file(os.path.join(self.out, n)) for n in os.listdir(self.out)}
        return judge.rescue_outcome(gate.parse_steps(f["steps.tsv"]), f, gate.parse_kv(f["info.txt"])), f

    def test_a_whole_run(self):
        # A pin newer than the rust-version, so that each step's toolchain shows.
        o, f = self.run_it(BKO_RESCUE_GOLDEN="bless", BKO_RESCUE_FUZZ="1", tcs="1.96.0 1.95.0 1.94.1", HOLT_RUST_TOOLCHAIN="1.96.0")
        self.assertEqual((o.verdict, o.fails), ("PASS", []))
        self.assertEqual([l.split("\t")[0] for l in f["steps.tsv"].splitlines()], list(judge.STEPS))
        calls = tg.read_file(self.log).splitlines()
        want = ["1.95.0 check --locked --offline --lib --bins",
                "1.94.1 check --ignore-rust-version --locked --offline --lib --bins", "1.96.0 test --locked --offline --no-fail-fast",
                "1.96.0 build --locked --offline"]
        self.assertEqual([c.split(" in ")[0] for c in calls], want)
        # the caller's golden mode and fuzz count reach no step; TMPDIR is a short link into the RAM
        # directory (at most 10 characters, which a screen of the app's tests has room for), gone since
        for c in calls:
            self.assertRegex(c, r" in rescue GOLDEN=unset FUZZ=unset TMPDIR=" + re.escape(self.d) + r"/r\w{3} -> " +
                             re.escape(self.ram) + r"/run-rescue/tmp\Z")
        self.assertLessEqual(len(re.search(r"mktemp -u (/tmp/r\w+)\)", tg.read_file(self.SCRIPT)).group(1)), 10)
        self.assertEqual([n for n in os.listdir(self.d) if re.fullmatch(r"r\w{3}", n)], [])
        info = gate.parse_kv(f["info.txt"])
        self.assertEqual((info["commit"], info["toolchain"], info["msrv_toolchain"]), ("c" * 40, "1.96.0", "1.95.0"))
        self.assertGreater(o.ram_peak_kib, 0)

    def test_every_step_runs_whatever_the_ones_before_did(self):
        world.write(self.top, "testvm/rescue/pty-test.py", "import sys\nprint('FAIL raw mode')\nprint('1 failed')\nsys.exit(1)\n")
        o, _ = self.run_it(FAKE_TEST_RC="101")
        self.assertEqual({n for n, v in o.needs.items() if v == "FAIL"}, {"cargo-test", "pty-test"})
        self.assertIn("pty-test: 1 failed: raw mode", o.fails)

    def test_no_binary_or_no_test_is_a_fail(self):
        o, _ = self.run_it(FAKE_NO_BIN="1")
        self.assertEqual({n for n, v in o.needs.items() if v == "FAIL"}, {"build", *judge.TERMINAL})
        self.assertIn("app-test: skipped: no bko-rescue was built", o.fails)
        os.unlink(os.path.join(self.top, "testvm/rescue/demo-test.py"))
        o, _ = self.run_it()
        self.assertEqual({n for n, v in o.needs.items() if v == "FAIL"}, {"demo-test"})
        self.assertIn("no testvm/rescue/demo-test.py in this tree", o.fails[0])

    def test_refusals(self):
        for args, env, want in (
                ((), {}, "no --out DIR"),
                (("--check", "--rescue", self.d), {}, "no rescue tree at"),
                (("--check",), {"tcs": "1.85.1"}, "no Rust 1.95.0 (HOLT_RUST_TOOLCHAIN)"),
                (("--check",), {"tcs": "1.96.0", "HOLT_RUST_TOOLCHAIN": "1.96.0"}, "no Rust 1.95.0 (HOLT_MSRV_TOOLCHAIN)"),
                (("--check",), {"tcs": "1.95.0"}, "no Rust 1.94.1 (HOLT_HAIKU_TOOLCHAIN)"),
                (("--out", self.out, "--ram", self.ram + "/a/b"), {}, "--ram must be one directory name under"),
                (("--out", self.out, "--ram", "/tmp/x"), {}, "--ram must be one directory name under")):
            r = self.sh(*args, **env)
            self.assertEqual(r.returncode, 2, (args, r.stdout))
            self.assertIn(want, r.stderr)
        world.write(self.top, "rescue/Cargo.toml", tg.HOLT_TOML % "1.96")
        r = self.sh("--check")
        self.assertEqual(r.returncode, 2)
        self.assertIn("the MSRV toolchain 1.95.0 is Rust 1.95, rescue/Cargo.toml's rust-version is 1.96", r.stderr)

    def test_this_trees_rust_version_is_the_default_msrv(self):
        """rescue/Cargo.toml against the script's default MSRV toolchain, and the script's toolchain
        against holt-test.sh's: a bump of either alone fails here before it reaches a host."""
        toml = os.path.join(REPO, "rescue", "Cargo.toml")
        if not os.path.exists(toml):
            self.skipTest("no rescue/ here")
        r = self.sh("--check", "--rescue", os.path.dirname(toml), script=self.SCRIPT)
        self.assertEqual(r.returncode, 0, r.stderr)
        text, holt = tg.read_file(self.SCRIPT), tg.read_file(tg.HoltTestScript.SCRIPT)
        for line in ("tc=${HOLT_RUST_TOOLCHAIN:-1.95.0}", "msrv_tc=${HOLT_MSRV_TOOLCHAIN:-1.95.0}",
                     "haiku_tc=${HOLT_HAIKU_TOOLCHAIN:-1.94.1}"):
            self.assertIn(line, text)
            self.assertIn(line, holt)


# --- the PASS an image set asks for --------------------------------------------------------

class RescuePass(unittest.TestCase):
    """gate.rescue_proven and gate/rescue-pass: what the layer tests of a commit against the ledger."""

    TOOL = os.path.join(REPO, "testvm", "test2", "gate", "rescue-pass")
    LAYERS = {"v": 1, "layers": {"rescue": {
        "harness": ["testvm/test2/gate/rescue-test.sh", "rescue/Cargo.toml", "rescue/Cargo.lock", "tree:rescue/src/**",
                    "tree:rescue/tests/**", "holt/src/json.rs", "holt/src/stick.rs", "tree:testvm/rescue/**"],
        "judge": ["testvm/test2/t2lib/gate_judge_rescue.py"], "host_inputs": [{"path": "~/rustc", "need": True}]}}}

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="pass-", dir=_tmp)
        self.repo = os.path.join(self.d, "repo")
        os.makedirs(self.repo)
        for p, t in {"testvm/x.sh": "x\n", "testvm/test2/gate/layers.json": json.dumps(self.LAYERS),
                     "testvm/test2/gate/rescue-test.sh": "# steps\n", "testvm/test2/t2lib/gate_judge_rescue.py": "# judge\n",
                     "testvm/rescue/pty-test.py": "# pty\n", "holt/src/json.rs": "// json\n", "holt/src/stick.rs": "// codes\n",
                     "holt/src/main.rs": "// holt\n",
                     "rescue/Cargo.toml": "[package]\n", "rescue/Cargo.lock": "version = 4\n",
                     "rescue/src/main.rs": "fn main() {}\n", "rescue/tests/t.rs": "// t\n"}.items():
            world.write(self.repo, p, t)
        world.git(self.repo, "init", "-q", "-b", "main")
        self.a = self.commit()
        self.rows = []

    def commit(self, rel=None, text=None):
        if rel:
            world.write(self.repo, rel, text)
        world.git(self.repo, "add", "-A")
        world.git(self.repo, "commit", "-qm", "x")
        return world.git(self.repo, "rev-parse", "HEAD")

    def src(self, commit):
        return keys.GitSource(self.repo, commit, scope=SCOPE + COMMIT_SCOPE)

    def row(self, commit, verdict="PASS", **k):
        """A gate:rescue row of a run at COMMIT, on a host whose rustc is any."""
        n = len(self.rows)
        inputs = keys.resolve("gate:rescue", self.src(commit), {"host_inputs": {"~/rustc": "sha256:" + keys.sha256_hex(str(n))}}).inputs
        row = {"v": 1, "id": f"cage-20261223T1700{n:02d}Z-0000000{n}", "t": f"2026-12-23T17:00:{n:02d}Z", "host": "cage",
               "cell": "gate:rescue", "kind": "run", "valid": True, "verdict": verdict, "committed": True, "dirty": {},
               "commit": commit, "inputs": inputs}
        row.update(k)
        self.rows.append(row)
        return row

    def ask(self, commit):
        got, why = gate.rescue_proven(self.rows, self.src(commit))
        return got["id"] if got else why

    def test_a_pass_counts_for_every_commit_where_the_layer_is_not_due(self):
        none = "gate:rescue has not run on that commit's files"
        self.assertEqual(self.ask(self.a), none)
        ok = self.row(self.a)
        b = self.commit("holt/src/main.rs", "// holt, changed\n")        # none of the layer's
        self.assertEqual([self.ask(x) for x in (self.a, b)], [ok["id"]] * 2)
        # bko-rescue's sources; its tests; holt's side of what they compare; the layer's script and judge
        for rel in ("rescue/src/main.rs", "rescue/src/new.rs", "rescue/Cargo.toml", "rescue/Cargo.lock", "holt/src/json.rs",
                    "rescue/tests/t.rs", "testvm/rescue/pty-test.py", "holt/src/stick.rs", "testvm/test2/gate/rescue-test.sh",
                    "testvm/test2/t2lib/gate_judge_rescue.py"):
            at = self.commit(rel, "changed\n")
            self.assertEqual(self.ask(at), none, rel)
            self.assertEqual(self.row(at)["id"], self.ask(at), rel)
        self.assertEqual(self.ask(self.a), ok["id"])        # (what ran since at other commits says nothing of this one)

    def test_an_input_the_commits_layer_has_and_the_rows_lacks(self):
        self.row(self.a)
        more = json.loads(json.dumps(self.LAYERS))
        more["layers"]["rescue"]["harness"].append("testvm/x.sh")
        self.assertIn("has not run", self.ask(self.commit("testvm/test2/gate/layers.json", json.dumps(more))))
        more["layers"]["rescue"]["harness"].append("holt/src/gone.rs")
        self.assertEqual(self.ask(self.commit("testvm/test2/gate/layers.json", json.dumps(more))), "it has no holt/src/gone.rs")
        self.assertEqual(self.ask(self.commit("testvm/test2/gate/layers.json", '{"v": 1, "layers": {}}')),
                         "its testvm/test2/gate/layers.json has no gate:rescue")

    def test_the_newest_failure_keeps_its_force(self):
        self.row(self.a)
        for v in ("FAIL", "FLAKY-FAIL"):
            bad = self.row(self.a, v)
            self.assertEqual(self.ask(self.a), f"gate:rescue {v} on that commit's files at {bad['t']} on cage ({bad['id']})")
        self.row(self.a, "HARNESS")          # says nothing of the sources
        self.assertIn("FLAKY-FAIL", self.ask(self.a))
        self.assertEqual(self.ask(self.a), self.ask(self.a))
        self.assertEqual(self.row(self.a)["id"], self.ask(self.a))      # until a PASS follows it

    def test_only_a_valid_committed_pass_counts(self):
        self.row(self.a, valid=False)
        self.row(self.a, kind="seed")
        self.assertIn("has not run", self.ask(self.a))
        x = self.row(self.a, committed=False, dirty={"testvm/x.sh": keys.sha256_hex("edited\n")})
        self.assertIn(f"its PASS at {x['t']} on cage ({x['id']}) ran from an uncommitted copy", self.ask(self.a))
        # the committed rule: what was dirty then is what COMMIT has
        self.assertEqual(self.ask(self.commit("testvm/x.sh", "edited\n")), x["id"])
        ok = self.row(self.a)
        self.row(self.a, committed=False, dirty=None)          # a later uncommitted one takes nothing away
        self.assertEqual(self.ask(self.a), ok["id"])

    def tool(self, *args, **env):
        e = dict(os.environ, T2_MAC_ROOT=os.path.join(self.d, "mac"), **env)
        return subprocess.run([sys.executable, "-B", self.TOOL, *args], capture_output=True, text=True, env=e, timeout=120)

    def test_the_command(self):
        r = self.tool(self.a, "--repo", self.repo)
        self.assertEqual((r.returncode, r.stdout), (2, ""))
        self.assertIn("no ledger in", r.stderr)
        self.row(self.a, "FAIL")
        ok = self.row(self.a)
        for host, rows in (("cage", self.rows), ("mac", [dict(ok, cell="gate:holt", id="mac-20261223T170000Z-00000009")])):
            for x in rows:
                x["c"] = ledger.row_c(x)
            world.write(os.path.join(self.d, "mac", "ledger"), host + ".jsonl", "".join(canonical(x) + "\n" for x in rows))
        r = self.tool("HEAD", "--repo", self.repo)
        code = keys.rescue_code(keys.GitSource(self.repo, self.a, scope=("rescue", "holt")))      # (what the build must have)
        self.assertEqual((r.returncode, r.stdout), (0, f"{self.a}:{ok['id']}:{code}\n"), r.stderr)
        self.assertIn(f"gate:rescue PASS {ok['t']} on cage (tested at {self.a[:7]})", r.stderr)
        b = self.commit("rescue/src/main.rs", "fn main() { new() }\n")
        r = self.tool(b, "--repo", self.repo)
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        self.assertIn(f"no PASS for {b[:7]}'s bko-rescue: gate:rescue has not run on that commit's files", r.stderr)
        said = re.findall(r"t2 (GateTest2\w*(?: rescue)?)", r.stderr)
        self.assertEqual([words.parse(w.split(), {"gate": ["rescue"]}).names for w in said], [[], ["gate:rescue"]])   # words t2 takes
        for args in ((), ("nosuch", "--repo", self.repo), (self.a, "--repo"), (self.a, "--repo", os.path.join(self.d, "mac"))):
            self.assertEqual(self.tool(*args).returncode, 2, args)


class RefreshAsks(unittest.TestCase):
    """stick/img-refresh-rescue.sh writes production's set only with gate:rescue's PASS and builds of
    COMMIT's sources: a copy of the script whose production is a directory of the test's own."""

    C, CODE = "c" * 40, "e" * 64
    ROW = C + ":clementi-20261223T163222Z-0a1b2c3d"
    PASS = ROW + ":" + CODE

    def setUp(self):
        self.bash = shtools.bash()
        self.d = os.path.realpath(tempfile.mkdtemp(prefix="refresh-", dir=_tmp))
        self.bin, self.prod = os.path.join(self.d, "bin"), os.path.join(self.d, "prod")
        os.makedirs(self.bin)
        if not self.bash or not shtools.gnu_bin(self.bin, "stat", "realpath", "sha256sum"):
            self.skipTest("needs bash 4.4 and GNU stat, realpath and sha256sum")
        if not shutil.which("flock"):
            world.write(self.bin, "flock", "#!/bin/sh\nexit 0\n", 0o755)
        text = tg.read_file(os.path.join(REPO, "stick", "img-refresh-rescue.sh"))
        self.assertGreaterEqual(text.count("/home/m/backotter-work"), 2)
        self.sh = os.path.join(self.d, "tree", "stick", "img-refresh-rescue.sh")
        world.write(os.path.dirname(self.sh), "img-refresh-rescue.sh", text.replace("/home/m/backotter-work", self.prod), 0o755)
        self.src = os.path.join(self.d, "build")
        world.write(self.src, "linux/bko-rescue", "a build\n", 0o755)
        world.write(self.src, "linux/bko-rescue.abi.txt", "abi: ok: 40 facts and 12 symbols agree (X 1)\n")
        # its build's records: of C, its own tests passed there; of C's sources
        self.built()
        self.record(self.CODE)
        os.makedirs(os.path.join(self.prod, "images"))

    def built(self, commit=C, tests="ok 486", binary="a build\n"):
        """build-holt.sh's .built record: the commit its tree names, its own tests' result and the BINARY it built."""
        world.write(self.src, "linux/bko-rescue.built",
                    f"commit={commit}\nsha256={keys.sha256_hex(binary)}\ntests={tests}\n"
                    "rust=rustc 1.95.0 (x) -C llvm-args=-unroll-runtime=false\n")   # (Rust issue 164297)

    def record(self, code, binary="a build\n"):
        """build-holt.sh's .code record: the BINARY it built from the sources of digest CODE."""
        world.write(self.src, "linux/bko-rescue.code", f"{code} {keys.sha256_hex(binary)}\n")

    def controller(self, out="", rc=0):
        """rescue-pass beside the script, as in a checkout: it prints OUT and its reason."""
        world.write(os.path.join(self.d, "tree", "testvm", "test2", "gate"), "rescue-pass",
                    f"#!/bin/sh\necho \"asked $*\" >&2\n[ -z '{out}' ] || echo '{out}'\nexit {rc}\n", 0o755)

    def run_it(self, **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("BKO_", "RESCUE_", "T2_"))}
        e.update(PATH=self.bin + os.pathsep + os.environ["PATH"], RESCUE_BUILD=self.src, **env)
        return subprocess.run([self.bash, self.sh, self.C, "linux"], capture_output=True, text=True, env=e, timeout=60)

    def there(self, d=None):
        return os.path.exists(os.path.join(d or os.path.join(self.prod, "rescue-bin"), "linux", "bko-rescue"))

    def refused(self, r, text):
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn(text, r.stderr)
        self.assertFalse(self.there())

    def test_no_pass_no_refresh(self):
        self.refused(self.run_it(), "no gate:rescue PASS for ccccccc's bko-rescue")           # a build host
        self.controller(rc=1)
        r = self.run_it()
        self.refused(r, f"asked {self.C}")                                # the reason rescue-pass gives, too
        self.assertIn("RESCUE_PASS", r.stderr)

    def test_the_controllers_answer_or_the_word_given(self):
        self.controller(out=self.PASS)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("gate:rescue: PASS for ccccccc's bko-rescue, row clementi-20261223T163222Z-0a1b2c3d", r.stdout)
        self.assertTrue(self.there())
        shutil.rmtree(os.path.join(self.prod, "rescue-bin"))
        self.controller(rc=1)
        r = self.run_it(RESCUE_PASS=self.PASS)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("asked", r.stderr)
        self.assertTrue(self.there())

    def test_a_word_for_another_commit_or_none_at_all_is_refused(self):
        for w in ("d" * 40 + self.PASS[40:], self.C, "yes", self.PASS + " x", self.C + ":PASS", self.ROW, self.ROW + ":" + self.C):
            self.refused(self.run_it(RESCUE_PASS=w), "RESCUE_PASS is no PASS for ccccccc")
        self.controller(out="d" * 40 + self.PASS[40:])
        self.refused(self.run_it(), "RESCUE_PASS is no PASS for ccccccc")

    def test_a_build_whose_own_tests_failed_has_no_override(self):
        """RESCUE_UNTESTED waives gate:rescue's PASS and the sources' digest, never the tests of the build itself."""
        f = os.path.join(self.src, "linux", "bko-rescue.built")
        good = tg.read_file(f)
        for t, say in (("FAIL", "own tests failed at"), ("none", "own tests have not passed at")):
            world.write(self.src, "linux/bko-rescue.built", good.replace("tests=ok 486", f"tests={t}"))
            self.refused(self.run_it(RESCUE_UNTESTED="1", RESCUE_PASS=self.PASS), say)

    def test_a_build_of_other_sources_is_refused(self):
        """The builds of 2026-12-16 still lay on every host: COMMIT is the caller's word for what lies there."""
        self.controller(out=self.PASS)
        self.record("a" * 64)
        r = self.run_it()
        self.refused(r, "was built from other sources than ccccccc's (digest aaaaaaaaaaaa, not eeeeeeeeeeee)")
        self.assertIn(f"git archive {self.C} rescue holt/src/json.rs", r.stderr)          # what to run
        self.assertIn("HOLT_CRATE=rescue build-holt.sh --reserved RUN linux", r.stderr)
        self.record(self.CODE, "the build before\n")       # a binary put there without this record
        self.refused(self.run_it(), "linux/bko-rescue.code is another binary's than")
        for text in ("", "\n", self.CODE + "\n"):
            world.write(self.src, "linux/bko-rescue.code", text)
            self.refused(self.run_it(), "nothing says that this one is from ccccccc's sources")
        os.remove(os.path.join(self.src, "linux", "bko-rescue.code"))
        self.refused(self.run_it(RESCUE_PASS=self.PASS), "no " + os.path.join(self.src, "linux/bko-rescue.code"))
        self.record(self.CODE)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("built from ccccccc's sources, eeeeeeeeeeee: linux", r.stdout)

    def test_another_commits_build_of_the_same_sources_counts(self):
        """The .built record names the commit it was built at, the .code record its sources: with the PASS's
        digest the second decides, for the build's own tests too.  Without the PASS the commit does."""
        self.built(commit="d" * 40)
        r = self.run_it(RESCUE_PASS=self.PASS)
        self.assertEqual(r.returncode, 0, r.stderr)
        with open(os.path.join(self.prod, "rescue-bin", "linux", "COMMIT"), encoding="utf-8") as f:
            self.assertEqual(f.read(), self.C + "\n")
        shutil.rmtree(os.path.join(self.prod, "rescue-bin"))
        self.refused(self.run_it(RESCUE_UNTESTED="1"), f"was built from commit {'d' * 40}, not {self.C}")
        self.built(commit="d" * 40, tests="none")
        self.refused(self.run_it(RESCUE_PASS=self.PASS), "own tests have not passed at")
        self.built(commit=self.C)                                 # (its own commit's, but an edited tree)
        self.record("a" * 64)
        self.refused(self.run_it(RESCUE_PASS=self.PASS), "was built from other sources than ccccccc's")

    def test_a_build_that_lands_after_the_checks_isnt_taken(self):
        """While this refresh waits for another's lock: with a record as good as the one before it."""
        flock, late = shutil.which("flock") or "true", os.path.join(self.d, "late")
        world.write(self.bin, "flock", f"""#!/bin/sh
[ "$1" != -w ] || [ ! -d "{late}" ] || cp "{late}"/bko-rescue* "{self.src}/linux/"
exec {flock} "$@"
""", 0o755)
        self.assertEqual(self.run_it(RESCUE_PASS=self.PASS).returncode, 0)
        d = os.path.join(self.prod, "rescue-bin")
        was = {f: tg.read_file(os.path.join(d, f)) for f in ("linux/bko-rescue", "linux/COMMIT", "SHA256SUMS")}
        other = "another commit's\n"
        world.write(late, "bko-rescue", other, 0o755)
        world.write(late, "bko-rescue.code", f"{'a' * 64} {keys.sha256_hex(other)}\n")
        for env in ({"RESCUE_PASS": self.PASS}, {"RESCUE_UNTESTED": "1"}):
            world.write(self.src, "linux/bko-rescue", "a newer build\n", 0o755)
            self.built(binary="a newer build\n")
            self.record(self.CODE, "a newer build\n")
            r = self.run_it(**env)
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            self.assertIn("linux/bko-rescue isn't the build that was checked any more: run this again", r.stderr)
            self.assertEqual({f: tg.read_file(os.path.join(d, f)) for f in was}, was)       # (the set is as it was)
            self.assertEqual(sorted(os.listdir(os.path.join(d, "linux"))), ["COMMIT", "bko-rescue"])

    def test_the_override_is_said(self):
        for v in ("", "0", "yes"):
            self.refused(self.run_it(RESCUE_UNTESTED=v), "no gate:rescue PASS")
        r = self.run_it(RESCUE_UNTESTED="1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("RESCUE_UNTESTED=1: ccccccc's bko-rescue goes on the next images without gate:rescue's PASS", r.stderr)
        self.assertTrue(self.there())
        os.remove(os.path.join(self.src, "linux", "bko-rescue.code"))      # the sources' digest isn't asked for either
        r = self.run_it(RESCUE_UNTESTED="1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("these builds' sources unchecked: only their own records say that they are ccccccc's", r.stderr)

    def test_a_staging_set_and_a_world_need_none(self):
        stage, w = os.path.join(self.d, "stage"), os.path.join(self.d, "rg-1")
        os.makedirs(os.path.join(w, "images"))
        os.remove(os.path.join(self.src, "linux", "bko-rescue.code"))
        for env, d in (({"RESCUE_BIN": stage}, stage), ({"BKO_WORK": w}, os.path.join(w, "rescue-bin"))):
            r = self.run_it(**env)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertTrue(self.there(d))
        self.assertFalse(self.there())
        # production's set by another name still asks
        os.symlink(self.prod, os.path.join(self.d, "alias"))
        self.refused(self.run_it(BKO_WORK=w, RESCUE_BIN=os.path.join(self.d, "alias", "rescue-bin")), "no gate:rescue PASS")


if __name__ == "__main__":
    unittest.main()
