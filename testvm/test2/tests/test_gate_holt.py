"""gate:holt beside its cargo steps (test_gate has those): what holt's tests left unchecked, read,
judged, kept and compared with the last PASS (t2lib/gate_judge_holt.py), and its two files of
docs/ put into the copy as a commit has them (gate.put_committed, for real, on this machine):
bko-holt's JSON protocol, so that the_spec_lists_every_code checks, and the audit ledger; and what
holt/tests/mondo_layouts.rs reads of mondo/.  No host needed.

Fixtures (tests/fixtures/holt_gate/): a cargo test's output on Cinqcent at ebffdefd2 (2026-12-23),
cut to its heads and results, every ignored test, every test that checked nothing, and a few more;
and the ignored tests that pin a bug, run there the same day, cut to their results.  How those are
judged is test_gate_holt_pins.py's."""

import hashlib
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

from t2lib import (AUDIT_LEDGER, COMMIT_SCOPE, HOLT_SPEC, MONDO_READ, RESCUE_SCAN, SCOPE, copies, gate, hostrun,  # noqa: E402
                   keys)
from t2lib import gate_judge_holt as judge  # noqa: E402
import test_gate as tg  # noqa: E402 - its fakes and facts
import test_gate_rescue as tgr  # noqa: E402 - its I/O that counts, on this machine
import world  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
FX = os.path.join(HERE, "fixtures", "holt_gate")
_saved, _tmp = {}, None


def setUpModule():
    global _tmp
    _tmp = tempfile.mkdtemp(prefix="t2-gate-holt-")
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


def resolve(src, cell="gate:holt"):
    return keys.resolve(cell, src, tg.facts(), keys.Specs(src), dict(tg.GIT, set="bko-bin"))


def marker(test, why):
    return f"BKO-HOLT-TEST-SKIPPED: {test}: {why}\n"


def holt_sources():
    """{path: text} of holt's Rust files in this checkout."""
    out = {}
    for top in ("src", "tests"):
        for d, ds, fs in os.walk(os.path.join(REPO, "holt", top)):
            ds[:] = [x for x in ds if x != "target"]
            for n in fs:
                if n.endswith(".rs"):
                    p = os.path.join(d, n)
                    out[os.path.relpath(p, REPO)] = tg.read_file(p)
    return out


# --- what holt's sources say of themselves ---------------------------------------------------

class Sources(unittest.TestCase):
    """The names and texts the judge and the script know holt's tests by, against the sources."""

    @classmethod
    def setUpClass(cls):
        cls.src = holt_sources()
        cls.all = "\n".join(cls.src.values())

    def test_the_marker_is_skip_rs(self):
        m = re.search(r'const MARKER: &str = "([^"]+)";', self.src["holt/tests/common/skip.rs"])
        self.assertTrue(judge.SKIPPED.pattern.startswith(m.group(1)), m.group(1))
        self.assertEqual(judge.skipped(m.group(1) + "a::b: not root\n"), {"a::b": "not root"})

    def test_every_test_that_may_check_nothing_is_one_that_says_so(self):
        for t in judge.SKIPS_OK["cargo-test.log"]:
            body = re.search(r"\n( *)fn %s\(\) \{\n(.*?)\n\1\}\n" % t.rsplit("::", 1)[-1], self.all, re.S)
            self.assertIsNotNone(body, t)
            self.assertRegex(body.group(2), r"\b(skip::skip|skip_unless)\(", t)

    def test_the_mondo_tests_read_what_is_keyed_and_put_there(self):
        """And say so where it isn't there, which fails the layer: none is in SKIPS_OK."""
        text = self.src["holt/tests/mondo_layouts.rs"]
        self.assertEqual(re.findall(r'"\.\./(mondo/[^"]+)"', text), [MONDO_READ[1], MONDO_READ[0]])
        self.assertEqual(text.count("is_dir() {\n        skip::skip("), 2)
        self.assertNotIn('println!("skipped', text)
        for t in re.findall(r"#\[test\]\nfn (\w+)", text):
            self.assertNotIn(t, judge.SKIPS_OK["cargo-test.log"])
        names = re.search(r"const NAMES: \[&str; \d+\] = \[(.*?)\];", text).group(1).replace('"', "").split(", ")
        files = {f"{MONDO_READ[1]}/{n}.{x}" for n in names for x in ("json", "plan")}
        pats = [p[len("tree:"):] for p in gate.layer_entry(gate.load_layers(REPO), "holt")["harness"] if p.startswith("tree:mondo/")]
        have = [p for p in tg.repo_source().files() if any(keys.glob_re(x).match(p) for x in pats)]
        self.assertEqual({p for p in have if not p.startswith(MONDO_READ[0] + "/")}, files)
        self.assertIn("mondo/src/lib.rs", have)
        self.assertIn("mondo/src/layout/fs.rs", have)      # (it takes a file of holt's)

    def test_the_spec_test_is_the_one_the_script_asks_for_or_leaves_out(self):
        name = judge.SPEC_TEST.rsplit("::", 1)[-1]
        codes = self.src[gate.HOLT_CODES]
        self.assertIn(f"fn {name}()", codes)
        self.assertIn("/../" + HOLT_SPEC, codes)                 # beside holt/, where the copy has it
        self.assertEqual(len(re.findall(r"\bfn %s\(" % name, self.all)), 1)
        self.assertNotRegex(self.all.replace(name, ""), r"\bfn \w*" + name)     # --skip NAME takes no other test
        text = tg.read_file(tg.HoltTestScript.SCRIPT)
        self.assertIn(f"left_out+=(--skip {name})", text)
        need = re.search(r'const NEED_SPEC: &str = "([^"]+)";', self.src["holt/tests/common/skip.rs"]).group(1)
        self.assertIn(f"env {need}=1 ", text)

    def test_the_step_backup_store_gives_its_tests_what_they_ask_for(self):
        """Its variables, and the layer's inputs, by the names the tests know them by."""
        text, rs = tg.read_file(tg.HoltTestScript.SCRIPT), self.src["holt/tests/backup_store.rs"]
        need = re.search(r'const NEED_STICK: &str = "([^"]+)";', self.src["holt/tests/common/skip.rs"]).group(1)
        call = re.search(r"step backup-store .*?--test backup_store\n", text, re.S).group(0)
        self.assertIn(f"{need}=1", call)
        self.assertIn(f"export CARGO_TARGET_DIR=$dir/target TMPDIR=$WARM_TMP {need}=1\n",
                      tg.read_file(os.path.join(REPO, "testvm", "holt-warm-host.sh")))
        for var in ("BKO_HOLT_TEST_RUSTIC", "BKO_HOLT_TEST_RESCUE"):
            self.assertIn(f'var_os("{var}")', rs)
            self.assertIn(f"{var}=", call)
        e = gate.layer_entry(gate.load_layers(REPO), "holt")
        self.assertIn({"path": "~/backotter-work/bko-bin/linux/rustic-bko", "need": True}, e["host_inputs"])
        self.assertIn("$HOME/backotter-work/bko-bin/linux/rustic-bko", call)
        sticks = [p for p in e["harness"] if p.startswith("stick/layer/")]
        self.assertEqual(sorted(sticks), sorted("stick/layer/usr/local/bin/" + n for n in set(re.findall(
            r'join\("(bko-(?!holt)[a-z-]+)"\)', rs))))
        warm = tg.read_file(os.path.join(REPO, "testvm", "holt-warm"))
        for p in sticks:
            self.assertIn("$STICK_BIN/" + os.path.basename(p), warm)
        self.assertIn(RESCUE_SCAN, e["harness"])


# --- what it is keyed on ---------------------------------------------------------------------

class Inputs(unittest.TestCase):
    def test_the_docs_and_the_judge_are_this_layers_alone(self):
        """In another cell's inputs, an edit of one would re-key that cell."""
        src, docs, own = tg.repo_source(), (HOLT_SPEC, AUDIT_LEDGER), "testvm/test2/t2lib/gate_judge_holt.py"
        e = gate.layer_entry(gate.load_layers(REPO), "holt")
        self.assertEqual([p for p in e["harness"] if p.startswith("docs/")], list(docs))
        self.assertIn(own, e["judge"])
        for fam in ("gate", "stic", "holt", "guest", "img"):
            sf = keys.Specs(src).get(fam)
            for n in sf.names():
                if (fam, n) == ("gate", "holt"):
                    continue
                x = sf.entry(n)
                pats = [p.lstrip("?") for g in ("harness", "judge", "plumbing", "xguest") for p in x.get(g) or []
                        if isinstance(p, str)]
                pats = [p[len("tree:"):] if p.startswith("tree:") else p for p in pats]
                mine = docs if (fam, n) == ("gate", "selftest") else docs + (own,)    # (its unit tests read every module)
                self.assertEqual([p for p in pats for q in mine if keys.glob_re(p).match(q)], [], f"{fam}:{n}")


    def test_every_file_holts_tests_read_beside_holt_is_keyed(self):
        """The rescue images' checks.sh and Test2's sources (golden_plans.rs), and mondo/ (mondo_layouts.rs)."""
        src = tg.repo_source()
        key = lambda s: resolve(s).key  # noqa: E731
        was, holds = key(src), "testvm/test2/holds.json"

        class Edited:
            def __init__(self, path, data):
                self.path, self.data = path, data

            def __getattr__(self, name):
                return getattr(src, name)

            def read(self, path):
                return self.data if path == self.path else src.read(path)

            def sha256(self, path):
                return hashlib.sha256(self.data).hexdigest() if path == self.path else src.sha256(path)
        for p in ("stick/illumos/checks.sh", "stick/haiku/checks.sh", holds, "mondo/src/layout/fs.rs", MONDO_READ[1] + "/deb.json",
                  MONDO_READ[1] + "/rlvm.plan"):
            self.assertNotEqual(key(Edited(p, src.read(p) + b"\n")), was, p)
        for p in ("stick/linux/checks.sh", "mondo/README.md", MONDO_READ[1] + "/README", MONDO_READ[1] + "/deb/README"):
            self.assertEqual(key(Edited(p, b"x\n")), was, p)                           # none of them reads it
        classes = json.loads(src.read("testvm/test2/classes.json"))
        for part, same in (("holt", False), ("stic", True)):
            c = dict(classes, **{part: dict(classes[part], new=1)})
            self.assertEqual(key(Edited("testvm/test2/classes.json", json.dumps(c).encode())) == was, same, part)

    def test_the_file_systems_tools_are_keyed(self):
        h = gate.layer_entry(gate.load_layers(REPO), "holt")["host"]
        for p in ("f2fs-tools", "jfsutils", "nilfs-tools"):
            self.assertIn("pkg:" + p, h)


class FromACommit(unittest.TestCase):
    """docs/design/holt-json.md, docs/audit-ledger.md and what the tests read of mondo/ are planned,
    shipped and measured as a commit has them."""

    LIB, DEB = MONDO_READ[0] + "/lib.rs", MONDO_READ[1] + "/deb.json"

    LAYERS = {"v": 1, "layers": {
        "holt": {"part": "fast", "families": ["gate", "holt"], "judge": [], "harness": [
            "holt/**", HOLT_SPEC, AUDIT_LEDGER, "tree:mondo/src/**/*.rs", f"tree:{MONDO_READ[1]}/*.json"]},
        "bin:abi": {"part": "fast", "families": ["gate"], "harness": ["testvm/**", "holt/**"], "judge": []}}}

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="commit-", dir=_tmp)
        self.repo = os.path.join(self.d, "repo")
        os.makedirs(self.repo)
        for p, t in {"testvm/test2/gate/layers.json": json.dumps(self.LAYERS), "testvm/x.sh": "x\n",
                     "stick/y": "y\n", "holt/src/lib.rs": "// lib\n", "rescue/src/main.rs": "fn main() {}\n",
                     HOLT_SPEC: "# spec\n", AUDIT_LEDGER: "# ledger\n", "docs/design/other.md": "# other\n",
                     self.LIB: "pub mod json;\n", self.DEB: "{}\n", "mondo/README.md": "# mondo\n",
                     "docs/README.md": "# docs\n"}.items():
            world.write(self.repo, p, t)
        world.git(self.repo, "init", "-q", "-b", "main")
        self.commit = self.commit_all("one")

    def commit_all(self, msg):
        world.git(self.repo, "add", "-A")
        world.git(self.repo, "commit", "-qm", msg)
        return world.git(self.repo, "rev-parse", "HEAD")

    def key(self, cell="gate:holt"):
        return resolve(keys.CheckoutSource(self.repo), cell).key

    def test_an_uncommitted_edit_changes_nothing_and_a_commit_the_layer_alone(self):
        k, other, pv = self.key(), self.key("gate:bin:abi"), copies.preview(self.repo)
        self.assertEqual(resolve(keys.CheckoutSource(self.repo)).unknown, [])
        world.write(self.repo, HOLT_SPEC, "# spec, edited\n")
        world.write(self.repo, AUDIT_LEDGER, "# ledger, edited\n")
        world.write(self.repo, self.LIB, "pub mod edited;\n")
        world.write(self.repo, "docs/design/new.md", "# untracked\n")
        now = copies.preview(self.repo)
        self.assertEqual((now.id, now.dirty, now.hashes), (pv.id, {}, pv.hashes))   # no copy, no dirty row
        self.assertEqual((self.key(), self.key("gate:bin:abi")), (k, other))
        self.commit_all("two")
        two = self.key()
        self.assertNotEqual(two, k)
        self.assertEqual(self.key("gate:bin:abi"), other)
        world.write(self.repo, "docs/design/other.md", "# other, edited\n")      # no input of any cell
        world.write(self.repo, "mondo/README.md", "# mondo, edited\n")
        self.commit_all("three")
        self.assertEqual((self.key(), self.key("gate:bin:abi")), (two, other))

    def local_env(self):
        """A RunEnv whose one host, "local", is this machine, with a private copy of the commit."""
        copy = os.path.join(self.d, "copy", self.commit[:7])
        os.makedirs(os.path.join(copy, "testvm", "test2"))
        shutil.copytree(os.path.join(REPO, "testvm", "test2", "t2lib"), os.path.join(copy, "testvm", "test2", "t2lib"),
                        ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copy(os.path.join(REPO, "testvm", "hosts.json"), os.path.join(copy, "testvm", "hosts.json"))
        for p in ("testvm/x.sh", "testvm/test2/gate/layers.json", "holt/src/lib.rs"):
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
            return gate.RunEnv(ctx, None, io=tgr.CountingIO()), copy

    def test_the_copys_commits_two_are_put_into_the_copy_once(self):
        world.write(self.repo, HOLT_SPEC, "# spec, edited\n")
        env, copy = self.local_env()
        self.assertEqual(gate.put_committed(env, "local", HOLT_SPEC, AUDIT_LEDGER), (self.commit, None))
        self.assertEqual(sorted(copies.tree_hashes(copy, ("docs",))),
                         ["docs/T2-COMMIT", AUDIT_LEDGER, HOLT_SPEC])                                    # no other document
        self.assertEqual(tg.read_file(os.path.join(copy, HOLT_SPEC)), "# spec\n")                        # not the edit
        self.assertEqual(tg.read_file(os.path.join(copy, "docs/T2-COMMIT")), self.commit + "\n")
        self.assertEqual([n for n in os.listdir(copy) if n.startswith(".docs")], [])
        self.assertEqual(gate.put_committed(env, "local", HOLT_SPEC, AUDIT_LEDGER), (self.commit, None))
        self.assertEqual(len(env.io.sent), 1)                                  # there: nothing is sent again
        self.assertEqual(gate.put_committed(env, "local", *MONDO_READ), (self.commit, None))
        self.assertEqual(sorted(copies.tree_hashes(copy, ("mondo",))), ["mondo/T2-COMMIT", self.LIB, self.DEB])
        self.assertEqual(gate.put_rescue(env, "local"), (self.commit, None))   # beside it
        self.assertEqual([p for p in copies.tree_hashes(copy, SCOPE) if p.startswith(("docs", "rescue", "mondo"))], [])
        # measured from the copy, here and by the copy's own t2lib on a host, the key is the plan's
        self.assertEqual(resolve(keys.TreeSource(copy, scope=SCOPE + COMMIT_SCOPE)).key, self.key())
        ctx = hostrun.HostCtx(tool=os.path.join(copy, "testvm", "test2", "t2-host"))
        self.assertEqual(resolve(ctx.source()).key, self.key())
        self.assertIn(HOLT_SPEC, resolve(keys.TreeSource(copy)).unknown[0])    # none but gate:holt's names it

    def test_why_it_cant(self):
        env, copy = self.local_env()
        os.makedirs(os.path.join(copy, "docs", "design"))                      # none put_committed made
        commit, why = gate.put_committed(env, "local", HOLT_SPEC, AUDIT_LEDGER)
        self.assertIsNone(commit)
        self.assertIn(f"can't put {self.commit[:12]}'s {HOLT_SPEC} and {AUDIT_LEDGER} on local", why)
        os.unlink(os.path.join(copy, "T2-COPY.json"))
        self.assertIn("doesn't say what commit it is of", gate.put_committed(env, "local", HOLT_SPEC)[1])


class Planned(unittest.TestCase):
    """The planner's word on an uncommitted edit of any."""

    @classmethod
    def setUpClass(cls):
        cls.w = world.World(tempfile.mkdtemp(prefix="plan-", dir=_tmp))
        spec = json.loads(cls.w.read("testvm/test2/gate/layers.json"))
        spec["entries"]["holt"] = {"part": "fast", "harness": [HOLT_SPEC, AUDIT_LEDGER]}
        for x in MONDO_READ:
            cls.w.edit(x + "/lib.rs", "// x\n")
        cls.w.edit(HOLT_SPEC, "# spec\n")
        cls.w.edit(AUDIT_LEDGER, "# ledger\n")
        cls.w.edit("testvm/test2/gate/layers.json", json.dumps(spec), commit=True)

    def test_a_pass_stands_and_the_plan_says_what_it_doesnt_test(self):
        p = self.w.plan("GateTest2 plan", ())
        c = p.cell("gate:holt")
        self.assertFalse([n for n in p.notes if "docs/" in n])
        row = self.w.row(c, c.placed, plan_=p)
        for i, path in enumerate((HOLT_SPEC, AUDIT_LEDGER)):
            self.w.edit(path, "# edited\n")
            p = self.w.plan("GateTest2 plan", (row,))
            c = p.cell("gate:holt")
            self.assertEqual((c.status, len([n for n in p.notes if "docs/" in n])), ("current", i + 1))
            self.assertIn(f"the uncommitted edit of {path} is not tested: gate:holt takes it from a commit", p.notes)
            self.assertIn(f"reads {path} at {self.w.head()[:7]}: its uncommitted edit is not tested", c.reasons)
        for x in MONDO_READ:
            self.w.edit(x + "/lib.rs", "// edited\n")
            c = self.w.plan("GateTest2 plan", (row,)).cell("gate:holt")
            self.assertIn(f"reads {x} at {self.w.head()[:7]}: its uncommitted edit is not tested", c.reasons)
        self.w.edit(HOLT_SPEC, "# edited\n", commit=True)
        p = self.w.plan("GateTest2 plan", (row,))
        self.assertEqual((p.cell("gate:holt").status, p.cell("gate:holt").rule), ("due", "changed:harness"))
        self.assertFalse([n for n in p.notes if HOLT_SPEC in n])


# --- the judge -------------------------------------------------------------------------------

def ledger():
    """An audit ledger with a row for each bug that the cargo test's ignored tests pin."""
    return "| id | test | severity | cluster | status | what unblocks it |\n|---|---|---|---|---|---|\n" + "".join(
        f"| {judge.kind(why)[1]} | `{t}` | minor | B1 | open | approval |\n" for t, why in judge.ignored(fx("cargo-test.log"))
        if judge.kind(why)[0] == "pinned" and not why.startswith("og2 "))


def passed():
    """(steps, logs, diff) of a run whose every step passed."""
    logs = {"cargo-test.log": fx("cargo-test.log"), "golden.log": "test result: ok. 18 passed; 0 failed; 0 ignored; "
            "0 measured; 0 filtered out; finished in 6.2s\n", "backup-store.log": tg.STORE_LOG, "redact-corpus.log": tg.fx("holt", "redact-corpus-pass.log"),
            "pinned.log": fx("pinned.log"), "audit-ledger.md": ledger()}
    steps = {s: {"rc": 0, "secs": 9, "note": ""} for s in ("msrv", "cargo-test", "backup-store", "golden-plans", "redact-corpus")}
    return dict(steps, pinned={"rc": 101, "secs": 13, "note": ""}), logs, tg.fx_json("holt", "diff-clean.json")


def last(**extra):
    return {"id": "copland-20261222T162613Z-e4bd272a", "t": "2026-12-22T16:26:13Z", "host": "copland", "extra": extra}


class Judge(unittest.TestCase):
    ROOT = "load::unflag::tests::kernel_flags_cleared_as_root"
    FOUR = ["bs2_plan_jobs", ROOT, "redacted_dumps_plan_the_same", "redacted_plan_documents_leave_nothing"]

    def judge(self, more=None, rows=None, info=None, **steps):
        s, l, d = passed()
        for k, rc in steps.items():
            s[k.replace("_", "-")]["rc"] = rc
        for k, v in (more or {}).items():
            l[k] += v
        return judge.holt_outcome(s, l, d, None, info or {}, rows)

    def test_what_a_run_left_unchecked_is_kept_and_said(self):
        o = self.judge()
        self.assertEqual((o.verdict, set(o.needs.values()), o.fails), ("PASS", {"PASS"}, []))
        self.assertEqual(list(o.extra["skipped"]), self.FOUR)
        self.assertEqual(o.extra["skipped"][self.ROOT], "not root")
        ig = o.extra["ignored"]
        self.assertEqual({k: len(v) for k, v in ig.items()}, {"pinned": 69, "root": 7, "by-hand": 5})
        self.assertEqual(sum(map(len, ig.values())), o.extra["cargo"]["ignored"])      # each is of a kind
        self.assertIn("og2 2c5b84305ce2573f", ig["pinned"])
        self.assertIn("mdsb::tests::superblock_read_past_the_cache", ig["root"])
        self.assertIn("d9::record", ig["by-hand"])
        self.assertEqual(o.note, "holt's tests: 81 ignored (69 pin an open bug, 7 need root, 5 are run by hand), 4 checked "
                                 "nothing (bs2_plan_jobs, kernel_flags_cleared_as_root, redacted_dumps_plan_the_same, "
                                 "redacted_plan_documents_leave_nothing)")
        self.assertIsNone(o.say)

    def test_the_backup_stores_tests_check_something_in_their_own_step(self):
        """cargo-test may skip the two that need a rustic-bko and bko-rescue: the step backup-store has both."""
        two = ("a_real_repository_from_backup_to_scan", "bko_rescue_reads_the_scan")
        said = "".join(marker(t, "names none") for t in two)
        o = self.judge({"cargo-test.log": said})
        self.assertEqual((o.verdict, o.needs["backup-store"], o.fails), ("PASS", "PASS", []))
        self.assertEqual([t for t in two if t not in o.extra["skipped"]], [])
        for t in two:
            self.assertIn("backup-store step", judge.SKIPS_OK["cargo-test.log"][t])
        o = self.judge({"cargo-test.log": said, "backup-store.log": marker(two[0], "names none")})
        self.assertEqual((o.verdict, o.needs["skips"], o.fails), ("FAIL", "FAIL", [f"skips: {two[0]} checked nothing: names none"]))
        failed = tg.STORE_LOG.replace("scan ... ok\n\n", "scan ... FAILED\n\n").replace("ok. 2 passed; 0", "FAILED. 1 passed; 1")
        for step, log, why in ((None, "", "didn't run"),
                               ({"rc": "skip", "secs": 0, "note": "no such file"}, "", "skipped: no such file"),
                               ({"rc": 101, "secs": 3, "note": ""}, failed, "1 failed: " + two[1]),
                               ({"rc": 0, "secs": 3, "note": ""}, "", "exit 0, 0 test binaries reported")):
            s, logs, d = passed()
            s.pop("backup-store")
            if step:
                s["backup-store"] = step
            o = judge.holt_outcome(s, dict(logs, **{"backup-store.log": log}), d)
            self.assertEqual((o.verdict, o.needs["backup-store"], o.fails), ("FAIL", "FAIL", ["backup-store: " + why]))

    def test_a_test_that_should_have_checked_fails_the_layer(self):
        o = self.judge({"cargo-test.log": marker("lukscopy::tests::real_header", "no cryptsetup here")})
        self.assertEqual((o.verdict, {n for n, v in o.needs.items() if v != "PASS"}), ("FAIL", {"skips"}))
        self.assertEqual(o.fails, ["skips: lukscopy::tests::real_header checked nothing: no cryptsetup here"])
        self.assertIn("lukscopy::tests::real_header", o.extra["skipped"])
        # the marker after the test's name, as one test thread prints it, or in another line
        o = self.judge({"cargo-test.log": "test sys::tests::opaque ... " + marker("sys::tests::opaque", "no setfattr")})
        self.assertEqual(o.fails, ["skips: sys::tests::opaque checked nothing: no setfattr"])

    def test_the_steps_that_have_what_the_two_redaction_tests_need(self):
        """redact-corpus runs them with the dumps: there they check, or the layer fails."""
        for t in ("redacted_dumps_plan_the_same", "redacted_plan_documents_leave_nothing"):
            for log in ("redact-corpus.log", "golden.log"):
                o = self.judge({log: marker(t, "BKO_HOLT_DUMPS isn't set")})
                self.assertEqual((o.verdict, o.needs["skips"]), ("FAIL", "FAIL"), (t, log))

    def test_a_cargo_test_that_failed_is_not_compared(self):
        """A test binary that crashed gave only part of its own lists."""
        o = self.judge(cargo_test=101, rows=last(cargo={"ignored": 76}))
        self.assertEqual((o.verdict, o.needs["cargo-test"], o.needs["skips"]), ("FAIL", "FAIL", "SKIP"))
        self.assertNotIn("skipped", o.extra)
        self.assertNotIn("ignored", o.extra)
        self.assertFalse(getattr(o, "say", None))
        o = self.judge({"cargo-test.log": marker("a::b", "no tool")}, cargo_test=101)
        self.assertEqual((o.needs["skips"], o.needs["pinned"]), ("FAIL", "SKIP"))      # what it says is no less wrong

    def test_the_codes_not_compared_are_said(self):
        o = self.judge(info={"no_spec": "holt/src/load/codes.rs has uncommitted edits"})
        self.assertEqual((o.verdict, o.needs["skips"]), ("PASS", "PASS"))
        self.assertEqual(o.extra["skipped"][judge.SPEC_TEST], "holt/src/load/codes.rs has uncommitted edits")
        self.assertIn("5 checked nothing (bs2_plan_jobs, the_spec_lists_every_code, ", o.note)
        self.assertEqual(o.invalid, "holt's codes weren't compared with the protocol: holt/src/load/codes.rs has uncommitted edits")
        self.assertIsNone(self.judge().invalid)

    def test_what_is_new_since_the_last_pass(self):
        base = self.judge().extra
        self.assertNotIn("since", self.judge(rows=last(**base)).note)
        self.assertIsNone(self.judge(rows=last(**base)).say)
        # a row from before the lists were kept has the ignored tests' number only
        o = self.judge(rows=last(cargo={"ignored": 76}))
        self.assertTrue(o.note.endswith("; since its PASS of 2026-12-22 on copland: ignored 76 -> 81"), o.note)
        self.assertEqual(o.say, "ignored 76 -> 81 since its last PASS")
        self.assertIsNone(self.judge(rows=last(cargo={"ignored": 81})).say)
        self.assertIsNone(self.judge(rows=last()).say)
        # two bugs pinned since (one by a second test: records-7 has two), one fixed, and one more
        # test that checks nothing
        was = json.loads(json.dumps(base))
        self.assertEqual(was["ignored"]["pinned"].count("records-7"), 2)
        for x in ("fit-3", "records-7"):
            was["ignored"]["pinned"].remove(x)
        was["ignored"]["pinned"].append("fit-99")
        del was["skipped"]["bs2_plan_jobs"]
        o = self.judge(rows=last(**was))
        self.assertTrue(o.note.endswith("; since its PASS of 2026-12-22 on copland: ignored 80 -> 81 (new fit-3, records-7; "
                                        "gone fit-99); skipped 3 -> 4 (new bs2_plan_jobs)"), o.note)
        self.assertEqual(o.say, "ignored 80 -> 81, skipped 3 -> 4 since its last PASS")
        same = json.loads(json.dumps(base))
        same["ignored"]["root"][0] = "a::root_test_gone_since"
        self.assertEqual(self.judge(rows=last(**same)).say, "ignored 81, not the same ones since its last PASS")

    def test_a_long_list_is_cut(self):
        o = self.judge(rows=last(ignored={}, skipped={}))
        self.assertRegex(o.note, r"ignored 0 -> 81 \(new [^;()]* and 69 more\); skipped 0 -> 4 \(new ")
        self.assertLessEqual(len(o.note), 1000)
        many = "".join(marker(f"a::t{i}", "x" * 300) for i in range(30))
        o = self.judge({"cargo-test.log": many})
        self.assertEqual((o.needs["skips"], len(o.fails)), ("FAIL", 20))
        self.assertLessEqual(max(map(len, list(o.extra["skipped"].values()) + o.fails)), 200)

    def test_the_reasons_kinds(self):
        """holt/tests/suite.rs's rule, on the cases its own test has."""
        cases = re.findall(r'\n        \("([^"]*)", (None|Some\("([a-z-]+)"\))\),', holt_sources()["holt/tests/suite.rs"])
        self.assertGreater(len(cases), 10)
        for why, _, want in cases:
            self.assertEqual(judge.kind(why)[0], want or None, why)


# --- the runner ------------------------------------------------------------------------------

class HoltIO(tgr.RescueIO):
    """A host whose copy is of commit c... (DIRTY: its dirty map), with a holt-test.sh run's files."""

    def __init__(self, files=None, dirty=None, **k):
        super().__init__(files, **k)
        self.dirty = dirty or {}

    def sh(self, host, cmd, timeout=60, input=None):
        """docs/ and mondo/ are each there once they were put."""
        if "T2-COMMIT" in cmd and input is None:
            top = re.search(r"/(\w+)/T2-COMMIT", cmd).group(1)
            return (0 if any(f"t=.{top}.part" in c for _, c, _ in self.put) else 1), "", ""
        return super().sh(host, cmd, timeout, input)

    def script(self, host, script, data, timeout=120):
        got = super().script(host, script, data, timeout)
        if "tree" in got:
            got["tree"]["dirty"] = self.dirty
        return got


def run_files(**info):
    s, logs, _ = passed()
    return dict(logs, **{"steps.tsv": "".join(f"{n}\t{x['rc']}\t{x['secs']}\t\n" for n, x in s.items()),
                         "plans/diff.json": tg.fx("holt", "diff-clean.json"),
                         "info.txt": "".join(f"{k}={v}\n" for k, v in dict({"commit": "c" * 40}, **info).items())})


class Runner(unittest.TestCase):
    def go(self, io, rows=()):
        env, _ = tg.env_with(io, ["gate:holt"])
        env.rows = list(rows)
        return gate.run_layers(None, ["holt"], "fast", env=env)

    def test_the_spec_is_there_before_the_job(self):
        io = HoltIO(run_files())
        r = self.go(io)
        self.assertEqual((r["exit"], [c["verdict"] for c in r["cells"]]), (0, ["PASS"]))
        git = [c[1] for c in io.calls if c[0] == "local"]
        self.assertEqual([(g[:4], g[g.index(io.COMMIT):]) for g in git],
                         [(["git", "-C", REPO, "archive"], [io.COMMIT, *p])
                          for p in ((HOLT_SPEC, AUDIT_LEDGER), ("rescue",), MONDO_READ)])
        self.assertEqual([(h, b) for h, _, b in io.put], [(r["cells"][0]["host"], b"a tar")] * 3)
        start = next(c[2] for c in io.calls if c[0] == "start")
        self.assertIn("/testvm/test2/gate/holt-test.sh --out ", start)
        self.assertNotIn("--no-spec", start)
        row = io.rows[0]
        self.assertEqual((row["needs"]["skips"], len(row["extra"]["skipped"]), len(row["extra"]["ignored"]["pinned"])),
                         ("PASS", 4, 69))
        self.assertTrue(row["note"].startswith("holt's tests: 81 ignored ("), row["note"])

    def test_uncommitted_codes_are_not_compared_with_a_commits_spec(self):
        why = f"{gate.HOLT_CODES} has uncommitted edits, and {HOLT_SPEC} is the commit's"
        io = HoltIO(run_files(no_spec=why), dirty={gate.HOLT_CODES: "ab" * 32})
        r = self.go(io)
        self.assertEqual((r["exit"], r["cells"][0]["verdict"]), (0, "PASS"))
        start = next(c[2] for c in io.calls if c[0] == "start")
        self.assertIn(f"{gate.HOLT_CODES} has uncommitted edits, and {HOLT_SPEC} is the commit", start)
        self.assertIn("--no-spec ", start)
        # no PASS for the commit with the same codes, which a clean copy's comparison may refuse
        self.assertEqual(([x["valid"] for x in io.rows], r["cells"][0]["valid"]), ([False], False))
        self.assertIn("holt's codes weren't compared with the protocol: ", io.rows[0]["note"])
        io = HoltIO(run_files(), dirty={"holt/src/load.rs": "ab" * 32})
        self.go(io)
        self.assertNotIn("--no-spec", next(c[2] for c in io.calls if c[0] == "start"))

    def test_without_the_spec_it_is_harness_and_starts_nothing(self):
        io = HoltIO(run_files())
        io.local = lambda argv, **k: (128, "fatal: not a valid object name")
        r = self.go(io)
        self.assertEqual(r["cells"][0]["verdict"], "HARNESS")
        self.assertIn(f"git archive cccccccccccc {HOLT_SPEC} {AUDIT_LEDGER}: fatal", r["cells"][0]["fails"][0])
        self.assertFalse([c for c in io.calls if c[0] == "start"])

    def test_what_is_new_is_in_both_families_reports(self):
        """In full in GateTest2's notes, and first in the cell's reasons, which HoltTest2's shows too."""
        old = dict(last(cargo={"ignored": 76}), cell="gate:holt", kind="run", valid=True, verdict="PASS")
        rows = [dict(old, id="a", t="2026-12-20T00:00:00Z", extra={"cargo": {"ignored": 1}}), old,
                dict(old, id="b", t="2026-12-23T00:00:00Z", verdict="FAIL", extra={"cargo": {"ignored": 2}}),
                dict(old, id="c", t="2026-12-23T00:00:01Z", valid=False, extra={"cargo": {"ignored": 3}}),
                dict(old, id="d", t="2026-12-23T00:00:02Z", cell="gate:rescue", extra={"cargo": {"ignored": 4}})]
        io = HoltIO(run_files())
        c = self.go(io, rows)["cells"][0]
        self.assertEqual(c["reasons"][0], "ignored 76 -> 81 since its last PASS")
        self.assertEqual(io.rows[0]["extra"]["say"], c["reasons"][0])       # (for a run that takes it: gate.adopted)
        ctx = tg.Ctx()
        ctx.run, ctx.ledger = tg.RS(), rows
        r = gate.run(ctx, tg.Plan([tg.PC("gate:holt")]), io=HoltIO(run_files()))
        self.assertEqual(len(r["notes"]), 1)
        self.assertTrue(r["notes"][0].startswith("holt's tests: 81 ignored ("), r["notes"])
        self.assertTrue(r["notes"][0].endswith("since its PASS of 2026-12-22 on copland: ignored 76 -> 81"), r["notes"])


# --- gate/holt-test.sh -----------------------------------------------------------------------

FAKE_CARGO = r"""#!/bin/bash
# rustup's proxy, faked: +TOOLCHAIN first; then what cargo (or rustc) would do here.
me=$(basename "$0")
tc=${1#+}; shift
[[ ${1:-} == -V ]] && { echo "$me $tc (fake 2026-01-01)"; exit 0; }
echo "$* SPEC=${BKO_HOLT_NEED_SPEC-unset} ROOT=${BKO_HOLT_NEED_ROOT-unset} DUMPS=${BKO_HOLT_DUMPS:+set}" >>"$FAKE_LOG"
case "$*" in
    *golden_plans*) cp "$FAKE_FX/../p3/holt/diff-clean.json" "$BKO_HOLT_PLANS_OUT/diff.json"; cat "$FAKE_FX/../p3/holt/golden-pass.log" ;;
    *backup_store*) echo "store RUSTIC=${BKO_HOLT_TEST_RUSTIC-} RESCUE=${BKO_HOLT_TEST_RESCUE-}" >>"$FAKE_LOG"
        cat "$FAKE_STORE" ;;
    *redact_dumps*) cat "$FAKE_FX/../p3/holt/redact-corpus-pass.log" ;;
    *--exact*) cat "$FAKE_FX/pinned.log"; exit 101 ;;
    test*) cat "$FAKE_FX/cargo-test.log" ;;
esac
exit 0
"""


class Script(unittest.TestCase):
    """holt-test.sh, whole, with a /mnt/bko-ram of the test's own (in the script's text: it takes
    no other) and a faked rustup."""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2hs", dir=_tmp)
        self.bin, self.ram, self.top = (os.path.join(self.d, n) for n in ("bin", "ram", "copy"))
        os.makedirs(self.ram)
        for n in ("cargo", "rustc"):
            world.write(self.bin, n, FAKE_CARGO, 0o755)
        world.write(self.bin, "rustup", "#!/bin/bash\nexit 0\n", 0o755)
        world.write(self.bin, "mountpoint", "#!/bin/bash\nexit 0\n", 0o755)
        for p, t in {"holt/Cargo.toml": tg.HOLT_TOML % "1.85", "holt/tests/golden_plans.rs": "", "holt/tests/backup_store.rs": "",
                     "holt/tests/corpus/debian12/src.json": "{}", AUDIT_LEDGER: ledger()}.items():
            world.write(self.top, p, t)
        text = tg.read_file(tg.HoltTestScript.SCRIPT)
        self.assertIn("/mnt/bko-ram", text)
        world.write(self.top, "testvm/test2/gate/holt-test.sh", text.replace("/mnt/bko-ram", self.ram), 0o755)
        self.log, self.out = os.path.join(self.d, "calls.log"), os.path.join(self.d, "out")
        self.store = os.path.join(self.d, "store.log")
        world.write(self.d, "store.log", tg.STORE_LOG)

    def sh(self, *args, **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("HOLT_", "RUSTUP_", "CARGO", "BKO_HOLT"))}
        e.update(CARGO=os.path.join(self.bin, "cargo"), PATH=self.bin + os.pathsep + os.environ["PATH"], FAKE_LOG=self.log,
                 FAKE_FX=FX, FAKE_STORE=self.store, **env)
        return subprocess.run(["bash", os.path.join(self.top, "testvm/test2/gate/holt-test.sh"), *args],
                              capture_output=True, text=True, env=e, timeout=120)

    def run_it(self, *args, **env):
        r = self.sh("--out", self.out, "--ram", os.path.join(self.ram, "run-holt"), *args, **env)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        f = {n: tg.read_file(os.path.join(self.out, n)) for n in os.listdir(self.out)
             if os.path.isfile(os.path.join(self.out, n))}
        diff = json.loads(tg.read_file(os.path.join(self.out, "plans", "diff.json")))
        info = gate.parse_kv(f["info.txt"])
        calls = tg.read_file(self.log).splitlines()
        os.unlink(self.log)
        return judge.holt_outcome(gate.parse_steps(f["steps.tsv"]), f, diff, None, info), info, calls

    def test_cargo_test_asks_for_the_spec(self):
        # none of the caller's settings reaches a step
        o, info, calls = self.run_it(BKO_HOLT_NEED_ROOT="1", BKO_HOLT_NEED_SPEC="", BKO_HOLT_DUMPS="/x", BS2_PLAN_JOBS="/x",
                                     BKO_HOLT_TEST_RUSTIC="/x", BKO_HOLT_TEST_RESCUE="/x")
        self.assertEqual((o.verdict, o.fails), ("PASS", []))
        self.assertEqual([c for c in calls if c.startswith("store")],
                         [f"store RUSTIC={os.path.expanduser('~')}/backotter-work/bko-bin/linux/rustic-bko "
                          f"RESCUE={self.top}/holt/../rescue"])
        self.assertNotIn("no_spec", info)
        self.assertEqual([c for c in calls if c.startswith("test") and "--test" not in c and "--exact" not in c],
                         ["test --locked --offline --no-fail-fast -- --skip golden_ SPEC=1 ROOT=unset DUMPS="])
        self.assertEqual({c.split(" SPEC=")[1] for c in calls if "--test" in c or "--exact" in c or c.startswith("check")},
                         {"unset ROOT=unset DUMPS=", "unset ROOT=unset DUMPS=set"})

    def test_no_spec(self):
        o, info, calls = self.run_it("--no-spec", "its codes have uncommitted edits")
        self.assertEqual((o.verdict, info["no_spec"]), ("PASS", "its codes have uncommitted edits"))
        self.assertIn("test --locked --offline --no-fail-fast -- --skip golden_ --skip the_spec_lists_every_code SPEC=1 ROOT=unset DUMPS=", calls)
        self.assertEqual(o.extra["skipped"][judge.SPEC_TEST], "its codes have uncommitted edits")
        r = self.sh("--check", "--no-spec", "x")
        self.assertIn("cargo-test: " + os.path.join(self.bin, "cargo") + " +1.94.1 test --locked --offline --no-fail-fast -- --skip golden_ "
                      "--skip the_spec_lists_every_code\n", r.stdout)
        r = self.sh("--check", "--no-spec")
        self.assertEqual((r.returncode, r.stderr), (2, "holt-test: --no-spec says why\n"))


if __name__ == "__main__":
    unittest.main()
