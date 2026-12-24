"""ottergrind2.js (docs/design/ottergrind2.md §15, OG2-12): `node --check`, the OG2 RULES on both
branch settings, and dry workflow runs on a fake world (tests/og2-fixtures/harness.mjs): stub
farm-claim, preflight, og2 and t2 that only log their argv, canned agent answers.  A fork:rustic
FAIL goes to `og2 fork-item`, not a fixer; three small bundles go to one reviewer and a large one
to its own; the S1-only setting writes §17.1's budget; fork items carry --round; the freeze's VM
replay (vm-queue --freeze on, an RMvm grind) and the report's data (slot-hours, og2 fuzz-table);
the grind's flags (the cycles' and the freeze's) are checked against the real `og2 dispatch --dry`.  No host, claim, t2 run or ssh: every command runs against stubs in
a temp dir.  Needs node (skipped without it)."""
import copy
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
SCRIPT = os.path.join(REPO, "testvm", "ottergrind", "ottergrind2.js")
HARNESS = os.path.join(HERE, "og2-fixtures", "harness.mjs")
OG2 = os.path.join(REPO, "testvm", "og2", "og2")
GOLDEN = os.path.join(REPO, "testvm", "og2", "tests", "golden", "cutoff.json")
NODE = shutil.which("node")

STUB = r"""#!/bin/bash
# a fake-world stub (test_ottergrind2.py); preflight's knows --og2
echo "$(basename "$0") $*" >> "$FAKE_LOG"
case "$(basename "$0"):$1" in
  og2:replay) if [ -f "$FAKE_DIR/replay.json" ]; then cat "$FAKE_DIR/replay.json"; else echo '{"closed":[],"still_open":[]}'; fi ;;
  og2:fork-item) echo '{"sig":"0123456789abcdef","dir":"/fake/fork-items/0123456789abcdef"}' ;;
  og2:prove) if [ -n "$FAKE_PROVE_MISS" ]; then echo "og2 prove p1: MISSED"; exit 1; fi
             echo "og2 prove p1: found"; echo "og2 prove p2: found" ;;
  og2:dedup) mkdir -p "$OG2_ROOT/runs/$2" && printf 'sig\tverdict\n' > "$OG2_ROOT/runs/$2/findings.tsv" ;;
  og2:findings) echo "og2 findings: 1, 0 without a verdict" ;;
  og2:minimize) exit ${FAKE_MIN_RC:-0} ;;
  farm-claim:show) echo "farm-claim show: free" ;;
  farm-claim:release) echo "released" ;;
  og2:grind) echo $$ > "$FAKE_DIR/grind.pid" ;;
  og2:bundle) cat "$FAKE_DIR/bundles.json" ;;
  og2:fork-prompt) echo "PROMPT.md written" ;;
  og2-fault-guest:vm-queue) echo "${FAKE_VMQ:-0} VM case(s) (freeze)" ;;
  pick-host:*) echo cinqcent ;;
esac
exit 0
"""
STUBS = ("testvm/ottergrind/farm-claim", "testvm/ottergrind/preflight", "testvm/og2/og2",
         "testvm/og2/og2-fault-guest", "testvm/og2/preflight-og2", "testvm/pick-host", "testvm/test2/t2")

SMALL = {"fixed": True, "commits": ["aaa1"], "retest": "gate:holt", "summary": "Err for a short GPT entry",
         "touches_restore": True, "files": ["holt/src/parttable.rs"], "diff_lines": 20, "only_checks": True,
         "unsafe_code": False, "touches_load": False, "output_change": False}


def bundle(i, file, sigs, count, cls="panic"):
    return {"id": f"c1-{i}", "file": file, "files": [file], "sigs": sigs, "cks": [f"{cls}\t{file}::f"],
            "handoff": f"/fake/og2/findings/bundles/c1-{i}/HANDOFF.md", "kind": "bug", "class": cls,
            "regressed": False, "count": count, "deferred": False}


def world_answers(c1_now="2026-12-15T14:00:00Z", bundles=None):
    bundles = bundles if bundles is not None else [
        bundle(1, "holt/src/parttable.rs", ["sigA1", "sigA2"], 9),
        bundle(2, "holt/src/probe/xfs.rs", ["sigB1"], 8),
        bundle(3, "holt/src/lvmtext.rs", ["sigC1"], 7),
        bundle(4, "holt/src/load/mod.rs", ["sigD1"], 6),
        bundle(5, "holt/src/parttable.rs", ["sigE1"], 1),    # overflow on c1-1's file: swept closed
    ]
    fixes = []
    for i in (1, 2, 3):
        fixes.append({"label": f"^c1:fix:c1-{i}$", "value": dict(SMALL, id=f"c1-{i}", bundle=f"c1-{i}",
                                                                 commits=[f"aaa{i}"])})
    fixes.append({"label": "^c1:fix:c1-4$", "value": dict(SMALL, id="c1-4", bundle="c1-4", commits=["bbb4"],
                                                          files=["holt/src/load/mod.rs", "holt/src/plan.rs"],
                                                          diff_lines=150, only_checks=False, touches_load=True)})
    return [
        {"label": "^c1:start$", "value": {
            "stop": False, "reason": "net and grind started", "now_utc": c1_now, "commit": "f00d", "round": "rel17",
            "pidfile": "/fake/c1.pids", "og2_run": "og2-t1-c1",
            "runs": [{"family": "GateTest2", "run_id": "t2-run-1", "log": "/fake/c1-gate.log"},
                     {"family": "HoltTest2", "run_id": "t2-run-2", "log": "/fake/c1-holt.log"},
                     {"family": "og2", "run_id": "og2-t1-c1", "log": "/fake/c1-og2.log"}]}},
        {"label": r"^c\d+:start$", "value": {"stop": True, "reason": "fake world: no more cycles",
                                              "now_utc": "2026-12-16T02:00:00Z", "runs": [], "pidfile": "",
                                              "og2_run": ""}},
        {"label": "^c1:classify$", "value": {
            "now_utc": c1_now, "results": "GateTest2 1 FAIL, HoltTest2 1 FAIL; og2 7 SIGs", "auto_accepted": [],
            "failures": [
                {"id": "f1", "family": "GateTest2", "run_id": "t2-run-1", "cell": "fork:rustic", "kind": "user-fork",
                 "evidence": "rustic-bko restore exits 0, xattr user.x lost", "tool": "rustic",
                 "tool_version": "0.10.0+backotter.5", "records": "/fake/c1-explain-fork_rustic.txt"},
                {"id": "f2", "family": "HoltTest2", "run_id": "t2-run-2", "cell": "debian13-ht", "kind": "bug",
                 "evidence": "dump refused the md layout"}],
            "bundles": bundles,
            "moved": [{"sig": "forksig1", "kind": "user-fork", "summary": "P8 parity: rustic-bko drops an ACL",
                       "evidence": "/fake/evidence.txt"}],
            "notes": "fake"}},
        {"label": "^c1:fix:debian13-ht$", "value": {"id": "debian13-ht", "fixed": True, "commits": ["ccc1"],
                                                    "retest": "HoltTest2 debian13-ht", "summary": "harness",
                                                    "touches_restore": False}},
        *fixes,
        {"label": r"^c1:review:", "value": {"ok": True, "problems": [], "summary": "fine"}},
    ]


@unittest.skipUnless(NODE, "node is not installed")
class OtterGrind2(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="og2-12-")
        self.fake = os.path.join(self.tmp, "repo")
        for p in STUBS:
            f = os.path.join(self.fake, p)
            os.makedirs(os.path.dirname(f), exist_ok=True)
            with open(f, "w") as fh:
                fh.write(STUB)
            os.chmod(f, 0o755)
        self.fdir = os.path.join(self.tmp, "fakedir")
        os.makedirs(self.fdir)
        self.log = os.path.join(self.tmp, "stub.log")
        self.work = os.path.join(self.tmp, "work")
        with open(os.path.join(self.fdir, "bundles.json"), "w") as f:
            json.dump({"bundles": [], "waiting": []}, f)
        with open(os.path.join(self.fdir, "replay.json"), "w") as f:
            json.dump({"closed": ["sigE1"], "still_open": [], "commit": "aaa1"}, f)

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def base_args(self, **kw):
        a = {"label": "t1", "claim_owner": "mac-main", "report_by": "2026-12-20T15:00:00Z",
             "handoff_ssh": "m@mac.local", "repo": self.fake, "work": self.work, "round": "rel17",
             "retry_pause_s": 0}
        a.update(kw)
        return a

    def run_world(self, args, answers=None, env=None):
        open(self.log, "w").close()
        lw = os.path.join(self.work, "loop-wt", "testvm", "og2")        # the Start agent's worktree
        os.makedirs(lw, exist_ok=True)
        shutil.copy(os.path.join(self.fake, "testvm", "og2", "og2"), lw)
        w = {"env": dict({"FAKE_LOG": self.log, "FAKE_DIR": self.fdir}, **(env or {})),
             "answers": world_answers() if answers is None else answers}
        ap, wp, op = (os.path.join(self.tmp, n) for n in ("args.json", "world.json", "out.json"))
        with open(ap, "w") as f:
            json.dump(args, f)
        with open(wp, "w") as f:
            json.dump(w, f)
        p = subprocess.run([NODE, HARNESS, SCRIPT, ap, wp, op], capture_output=True, text=True, timeout=300)
        self.assertEqual(p.returncode, 0, p.stderr[-2000:])
        with open(op) as f:
            out = json.load(f)
        with open(self.log) as f:
            out["stub"] = [l.rstrip("\n") for l in f]
        out["labels"] = [c["label"] for c in out["calls"]]
        for c in out["calls"]:       # in every dry run, each agent is Opus at High effort (user, 2026-12-22)
            self.assertEqual((c["model"], c["effort"]), ("opus", "high"), c["label"])
        return out

    def call(self, out, label):
        cs = [c for c in out["calls"] if c["label"] == label]
        self.assertTrue(cs, f"no agent {label}; labels: {out['labels']}")
        return cs[0]

    def grind_line(self, out):
        m = re.search(r"^GRIND: (.*)$", self.call(out, "c1:start")["prompt"], re.M)
        self.assertTrue(m)
        return m.group(1)

    # ---- the script itself --------------------------------------------------------------------
    def test_node_check(self):
        """`node --check`: a workflow body has top-level await and return, so it is checked wrapped in the
        async function the Workflow tool (and the harness) runs it as."""
        with open(SCRIPT) as f:
            src = f.read()
        self.assertTrue(src.startswith("export const meta = {"))
        body = src.replace("export const meta =", "const meta =", 1)
        wrapped = os.path.join(self.tmp, "wrapped.mjs")
        with open(wrapped, "w") as f:
            f.write("export default async function (args, agent, log, phase, parallel, pipeline, budget) {\n"
                    + body + "\n}\n")
        for p in (wrapped, HARNESS):
            r = subprocess.run([NODE, "--check", p], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
        meta = src.split("\n}\n", 1)[0]
        self.assertNotRegex(meta, r"\$\{|\.\.\.")          # meta is a pure literal
        for t in re.findall(r"phase\('([A-Za-z]+)'\)", src):
            self.assertIn(f"title: '{t}'", meta)

    def test_rules_both_branches(self):
        for args in (self.base_args(), self.base_args(claim_owner="linux-og", branch="og2/20261215",
                                                      handoff_ssh=None)):
            out = self.run_world({k: v for k, v in args.items() if v is not None})
            self.assertIsNone(out["error"])
            fixer = self.call(out, "c1:fix:debian13-ht")["prompt"]
            self.assertIn("No fork commits on either controller", fixer)
            self.assertIn("is Classify kind `user-fork` → `og2 fork-item`. No new guests, no vm-store publish.", fixer)
            for c in out["calls"]:
                for grant in ("A fork fix (", "Local vm-store publish", "may add guests"):
                    self.assertNotIn(grant, c["prompt"], c["label"])
            if args.get("branch"):
                self.assertIn("push origin og2/20261215:refs/heads/og2/20261215", fixer)
                self.assertIn("merge --no-edit origin/main", self.call(out, "c1:start")["prompt"])
                self.assertTrue(any("fork-prompt" in l and "--controller linux-og" in l for l in out["stub"]))
            else:
                self.assertIn("NEVER git push", fixer)
                self.assertNotIn("merge --no-edit origin/main", self.call(out, "c1:start")["prompt"])
                self.assertTrue(any("fork-prompt" in l and "--handoff-ssh m@mac.local" in l for l in out["stub"]))

    def test_bad_args(self):
        for kw, why in ((dict(branch="og1/20261215"), "branch"), (dict(claim_owner="linux-og"), "only the main machine"),
                        (dict(fork_fixes=True), "no fork_fixes"), (dict(handoff_ssh=""), "handoff_ssh"),
                        (dict(sources=["S1", "S9"]), "sources"), (dict(budgets={"S7": 1}), "budgets"),
                        (dict(effort_fix="max"), "effort_fix: never max"),
                        (dict(effort_light="max"), "effort_light: never max"),
                        (dict(effort_light="xhigh"), "effort_light: never max"),
                        (dict(effort_light="ultra"), "effort_light: never max"), (dict(canary_plants=3), "canary_plants")):
            out = self.run_world(self.base_args(**kw), answers=[])
            self.assertIsNotNone(out["error"], kw)
            self.assertIn(why, out["error"])
            self.assertEqual(out["stub"], [], "no command may run before the args are checked")

    def test_deadlines_golden(self):
        with open(GOLDEN) as f:
            g = json.load(f)
        out = self.run_world(self.base_args(report_by=g["report_by"], launch=g["launch"]), answers=[
            {"label": "^c1:start$", "value": {"stop": True, "reason": "x", "now_utc": g["launch"], "runs": [],
                                              "pidfile": "", "og2_run": ""}}])
        self.assertIsNone(out["error"])
        d = out["result"]["deadlines"]
        self.assertEqual((d["cutoff"], d["hard_stop"]), (g["cutoff"], g["hard_stop"]))
        self.assertEqual((d["grind_hours"], d["cycles"], d["slot_hours"]), (g["grind_hours"], g["cycles"], g["slot_hours"]))

    def test_window_wall(self):
        """The grind's window: min(grind_hours, cutoff - now - 30 min) (§8.4), the shell the Start agent runs."""
        with open(GOLDEN) as f:
            g = json.load(f)
        out = self.run_world(self.base_args(report_by=g["report_by"]))
        m = re.match(r"(WMIN=\$\(python3 .*?) \$\(date -u \+%s\)\)", self.grind_line(out))
        self.assertTrue(m)
        for now, want in (("2026-12-20T01:00:00Z", 30), ("2026-12-20T01:30:00Z", 0), ("2026-12-19T12:00:00Z", 600)):
            ep = subprocess.run(["python3", "-c", "import calendar,time,sys;print(calendar.timegm(time.strptime("
                                 "sys.argv[1],'%Y-%m-%dT%H:%M:%SZ')))", now], capture_output=True, text=True).stdout.strip()
            r = subprocess.run(["bash", "-c", m.group(1) + f" {ep}); echo $WMIN"], capture_output=True, text=True)
            self.assertEqual(r.stdout.strip(), str(want), now)

    def test_every_agent_opus_high(self):
        """No agent() call leaves out its model or effort (it would inherit the session's).  run_world checks
        the calls each dry run makes; this one also reaches the lines review, a refix and the stop agent."""
        with open(SCRIPT) as f:
            src = re.sub(r"^\s*//.*$", "", f.read(), flags=re.M)
        # ask() starts agents (and a dead one once more, with the same options); only it calls agent() with them
        self.assertEqual(sorted(re.findall(r"\bagent\([^)`]*", src)), ["agent(", "agent(how === 'same' ? prompt : AGAIN + prompt, "
                                                                       "{ ...opts, label: ", "agent(prompt, opts"])
        n = len(re.findall(r"\bask\((?!prompt,)", src)) + 1             # + its pause
        self.assertGreater(n, 0)
        self.assertEqual(len(re.findall(r"\bmodel: M_(?:LIGHT|WAIT), effort: E_LIGHT\b", src))
                         + len(re.findall(r"\bmodel: M_FIX, effort: E_FIX\b", src)), n)
        ans = [a for a in copy.deepcopy(world_answers()) if a["label"] != "^c1:review:"]
        for a in ans:
            if a["label"] == "^c1:classify$":
                a["value"]["failures"].append({"id": "f3", "family": "GuestTest2", "run_id": "t2-run-3",
                                               "cell": "debian14", "kind": "lines-only", "evidence": "2 new lines"})
        ans += [{"label": "^c1:lines:debian14$", "value": {"guest": "debian14", "verdict": "accepted", "reason": "churn"}},
                {"label": r"^c1:wait\d+$", "value": {"done": False, "exit_code": 4, "output": "guard passed"}},
                {"label": "^c1:stop$", "value": "stopped"},
                {"label": "^c1:review:c1-4$", "value": {"ok": False, "summary": "one S2", "problems": [
                    {"sev": "S2", "bundle": "c1-4", "where": "plan.rs:1", "what": "swallowed error"}]}},
                {"label": "^c1:refix:c1-4$", "value": dict(SMALL, id="c1-4", commits=["fix4"])},
                {"label": "^c1:review:", "value": {"ok": True, "problems": [], "summary": "fine"}}]
        out = self.run_world(self.base_args(), answers=ans)
        self.assertIsNone(out["error"])
        for l in ("preflight", "prove:canary", "c1:start", "c1:wait0", "c1:stop", "c1:classify", "c1:lines:debian14",
                  "c1:fix:debian13-ht", "c1:fix:c1-1", "c1:review:batch1", "c1:refix:c1-4", "close", "freeze:start",
                  "report"):
            self.assertIn(l, out["labels"])
        self.assertTrue(any(l.startswith("usage:") for l in out["labels"]))

    def test_new_log_lines_are_to_class_not_fail(self):
        """GuestTest2's rows with nothing but new log lines (farm audit 3, 2026-12-23): both OtterGrinds' Classify and
        lines review call them what t2's reports do, apart from FAIL, with no fixer for the row itself.  One with a fault
        that was there before the update too (LIMIT-NEW: guest:pearos2611 on 2026-12-14, a failed unit) is a bug, though
        its extra.to_class_only is true as well."""
        sys.path.insert(0, os.path.join(REPO, "testvm", "test2"))
        try:
            from t2lib.report import TO_CLASS
        finally:
            sys.path.pop(0)
        for name in ("ottergrind1.js", "ottergrind2.js"):
            with open(os.path.join(os.path.dirname(SCRIPT), name)) as f:
                src = f.read()
            classify = re.search(r"^const classifyPrompt = .*?Return the schema\.`", src, re.M | re.S).group(0)
            self.assertIn(f"For EVERY non-PASS row (FAIL, FLAKY-FAIL, {TO_CLASS}, HARNESS, LOST, invalid, stop)", classify, name)
            self.assertRegex(classify, rf"lines-only \({TO_CLASS} in the run's report and in t2 ledger show: [^)]*, logs its only unmet need; "
                                       r"no fixer unless the lines review finds a defect; count it apart from FAIL", name)
            self.assertRegex(classify, r"\nA guest row they show as FAIL is never lines-only and never auto-accepted, also with extra\.to_class_only "
                                       r"true: an after:\* need at LIMIT-NEW \(a failed unit, [^)]*\) is a fault .*? Kind bug: a fixer mends it, "
                                       r"or classes it in testvm/test2/guest/limits\.json with the reason\.", name)
            review = re.search(r"Guest-lines review.*?Return the schema\.`", src, re.S).group(0)
            self.assertIn(f": {TO_CLASS} (new log lines are all that is wrong", review, name)
            self.assertIn(f"counts per family ({TO_CLASS} apart from FAIL)", src, name)
        with open(os.path.join(REPO, "docs", "ottergrind1.md")) as f:
            doc = " ".join(f.read().split())
        self.assertRegex(doc, rf"lines-only is GuestTest2's {TO_CLASS}, .*? new log lines are all that is wrong\. .*? A guest row they print as FAIL is "
                              r"never lines-only, also with `extra\.to_class_only` true: a failed unit, [^)]* \(an `after:\*` need at LIMIT-NEW\) is a bug, "
                              r"for a fixer")

    # ---- the dry runs ---------------------------------------------------------------------------
    def test_fake_world_main(self):
        out = self.run_world(self.base_args())
        self.assertIsNone(out["error"])
        stub, labels = out["stub"], out["labels"]
        # Guard: preflight with --og2 and OG2-3's preflight-og2, then the claim; Prove before any start
        pre = [i for i, l in enumerate(stub) if l.startswith("preflight --owner mac-main")]
        self.assertTrue(pre and "--og2" in stub[pre[0]] and "--no-forks" in stub[pre[0]])
        self.assertIn("preflight-og2 --hosts chopin,cinqcent,copland,cage,czerny,clementi", stub)
        take = stub.index(next(l for l in stub if l.startswith("farm-claim take --owner mac-main")))
        self.assertLess(pre[0], take)
        # a fresh prove run per launch: --canary rotates by the number of distinct canary runs
        self.assertTrue(any(re.match(r"og2 prove --canary --host chopin,cinqcent,copland,cage,czerny,clementi --run og2-t1-prove-\d{8}T\d{6}Z$", l)
                            for l in stub), stub)
        self.assertLess(labels.index("prove:canary"), labels.index("c1:start"))
        # the grind: og2 grind with OtterGrind2's word, from loop-wt, after the t2 net
        g = self.grind_line(out)
        self.assertIn("OG2_WORD=OtterGrind2", g)
        self.assertIn("loop-wt/testvm/og2/og2 grind 1 --wall \"$WMIN\"m --run og2-t1-c1", g)
        self.assertIn("--after-net 20m --cutoff 2026-12-20T02:00:00Z --sources S1,S2,S3,S4,S5,S6,RM", g)
        self.assertNotIn("--budgets", g)
        # collect, then og2 bundle
        self.assertTrue(any(l.startswith("og2 dedup og2-t1-c1") for l in stub))
        # collect, then the minimize window, then og2 bundle: the fixers start from its inputs (spec §5.3)
        order = [next(i for i, l in enumerate(stub) if l.startswith(w)) for w in (
            "og2 dedup og2-t1-c1", "og2 minimize 1 --run og2-t1-c1 --hosts chopin,cinqcent,copland,cage,czerny,clementi --wall 40m",
            "og2 bundle 1 --run og2-t1-c1 --max-bundles 12 --fresh --json", "og2 findings --run og2-t1-c1")]
        self.assertEqual(order, sorted(order), stub)
        self.assertFalse([l for l in stub if l.startswith("og2 stop-test")])        # a smoke's
        self.assertLess(labels.index("c1:bundle"), labels.index("c1:classify"))
        # a fork:rustic FAIL goes to og2 fork-item, never a fixer; so does a moved fork SIG
        fi = [l for l in stub if l.startswith("og2 fork-item")]
        self.assertTrue(any("--t2-row GateTest2:t2-run-1:fork:rustic --tool rustic --tool-version "
                            "0.10.0+backotter.5 --round rel17 --summary" in l
                            and "--explain /fake/c1-explain-fork_rustic.txt" in l for l in fi), fi)
        self.assertTrue(any(l.startswith("og2 fork-item forksig1 --round rel17 --summary") for l in fi), fi)
        self.assertFalse([l for l in labels if "fix:fork" in l or "fix:forksig" in l])
        self.assertEqual(len(out["result"]["fork_items"]), 2)
        # bundles: fixers per bundle, the overflow on c1-1's file closed by c1-1's sweep before it starts
        for i in (1, 2, 3, 4):
            self.assertIn(f"c1:fix:c1-{i}", labels)
        self.assertNotIn("c1:fix:c1-5", labels)
        self.assertTrue(any("every SIG closed by an earlier sweep" in l for l in out["logs"]))
        self.assertTrue(any(l.startswith("og2 replay --open --file holt/src/parttable.rs --bundle c1-1 --commit aaa1 --json")
                            for l in stub))
        bp = self.call(out, "c1:fix:c1-1")["prompt"]
        self.assertIn("/fake/og2/findings/bundles/c1-1/HANDOFF.md", bp)
        self.assertIn("holt-warm test mac-main-og2-b", bp)
        # review: the three small bundles to one reviewer, the large one to its own
        reviews = [c for c in out["calls"] if c["label"].startswith("c1:review:")]
        self.assertEqual(sorted(c["label"] for c in reviews), ["c1:review:batch1", "c1:review:c1-4"])
        batch = self.call(out, "c1:review:batch1")["prompt"]
        for i in (1, 2, 3):
            self.assertIn(f"bundle c1-{i} ", batch)
        self.assertNotIn("bundle c1-4 ", batch)
        self.assertNotIn("c1:review:debian13-ht", labels)        # touches_restore false: no review
        # freeze with og2 replay --all and the VM replays, the report's data, the mark off, the claim released
        fz = self.call(out, "freeze:start")["prompt"]
        self.assertRegex(fz, r"--run \S+/freeze\.pids og2-replay \S+/freeze-og2-replay\.log \S+/og2 replay --all")
        self.assertIn("og2-fault-guest vm-queue --freeze on", fz)
        self.assertIn("og2 fuzz-table --json", stub)
        self.assertIn("og2-fault-guest vm-queue --freeze off", stub)
        self.assertLess(stub.index("og2-fault-guest vm-queue"), stub.index("og2-fault-guest vm-queue --freeze off"))
        rp = self.call(out, "report")["prompt"]
        self.assertIn("fuzz-table.json", rp)
        self.assertNotIn("og2 status", rp)
        self.assertIn("farm-claim release --owner mac-main", stub)
        self.assertTrue(out["result"]["claim_released"])

    def test_fake_world_s1_only_and_dispatch_dry(self):
        out = self.run_world(self.base_args(sources=["S1"]))
        self.assertIsNone(out["error"])
        with open(os.path.join(self.work, "og2-t1", "out", "budgets.json")) as f:
            self.assertEqual(json.load(f), {"S1": 130, "RM": 14, "RMvm": 0})
        g = self.grind_line(out)
        self.assertIn("--sources S1,RM", g)
        self.assertIn(f"--budgets {self.work}/og2-t1/out/budgets.json", g)
        self.assertIn("S1-only run (spec §17.1)", self.call(out, "report")["prompt"])
        items = self.dispatch_dry(g)
        self.assertLessEqual(set(items), {"S1", "RM", "RMvm"})
        self.assertEqual(items["S1"]["budget"], 130)

    def test_sources_items(self):
        """A budget item is a source word too (smoke 1: S4a without S4bbb); og2 dispatch takes it."""
        out = self.run_world(self.base_args(sources=["S1", "S2", "S4a"]))
        self.assertIsNone(out["error"])
        g = self.grind_line(out)
        self.assertIn("--sources S1,S2,S4a,RM", g)
        items = self.dispatch_dry(g)
        self.assertLessEqual(set(items), {"S1", "S2", "S2bb", "S4a", "RM", "RMvm"})
        self.assertIn("S4a", items)
        self.assertNotIn("S4bbb", items)
        for bad in (["S4b"], ["RM"], ["RMvm"]):
            self.assertIn("sources", self.run_world(self.base_args(sources=bad), answers=[])["error"])

    def test_a_host_the_net_is_refused_for(self):
        """t2's preflight refuses a whole run for one host (smoke 0): the net starts on the others, the
        dropped host is said, and nothing later names it to t2."""
        out = self.run_world(self.base_args())
        p = self.call(out, "c1:start")["prompt"]
        for t in ("t2: preflight refuses:", "never leave the net out", "NOTES.md", "in dropped", "less the hosts it named"):
            self.assertIn(t, p)
        self.assertNotIn("two of the grind hosts", p)
        self.assertIn("less the hosts it named", self.call(out, "freeze:start")["prompt"])
        self.assertIn("--hosts chopin,cinqcent,", self.call(out, "c1:classify")["prompt"])
        smoke = self.run_world(self.base_args(smoke=True, smoke_t2="GateTest2 stale"))
        self.assertIn("two of the grind hosts", self.call(smoke, "c1:start")["prompt"])
        ans = copy.deepcopy(world_answers())
        ans[0]["value"]["dropped"] = [{"host": "cinqcent", "family": "GateTest2", "why": "/bkoscratch has 74 GB free (< 80)"}]
        out = self.run_world(self.base_args(), answers=ans)
        self.assertIsNone(out["error"])
        m = re.search(r"rerun only its unfinished cells.*?--hosts (\S+)", self.call(out, "c1:classify")["prompt"])
        self.assertEqual(m.group(1), "chopin,cage,czerny,copland,clementi")
        self.assertTrue(any("cinqcent" in l and "74 GB" in l for l in out["logs"]), out["logs"])
        rp = self.call(out, "report")["prompt"]
        self.assertIn("/bkoscratch has 74 GB free (< 80)", rp)
        self.assertEqual(out["result"]["cycles"][0]["start"]["dropped"][0]["host"], "cinqcent")

    def test_report_net(self):
        """report:data: what each grind's --after-net saw, so the report claims no net that never ran."""
        runs = os.path.join(self.work, "og2", "runs")
        for run, d in (("og2-t1-c1", {"net": {"state": "part", "runs": [
                            {"family": "gate", "run": "t2g-1", "pid": 1, "state": "started"},
                            {"family": "holt", "run": None, "pid": 2, "state": "ended"}]}}),
                       ("og2-t1-c2", {"net": {"state": "none", "runs": []}}), ("og2-t1-freeze", {}), ("og2-x-c1", {})):
            os.makedirs(os.path.join(runs, run))
            with open(os.path.join(runs, run, "dispatch.json"), "w") as f:
                json.dump(dict(d, run=run), f)
        out = self.run_world(self.base_args())
        self.assertIsNone(out["error"])
        with open(os.path.join(self.work, "og2-t1", "out", "net.tsv")) as f:
            rows = [l.rstrip("\n").split("\t") for l in f]
        self.assertEqual(rows, [["og2-t1-c1", "part", "gate t2g-1 started; holt - ended"], ["og2-t1-c2", "none", "-"],
                                ["og2-t1-freeze", "no --after-net", "-"]])
        self.assertIn("net.tsv", self.call(out, "report")["prompt"])

    def test_the_pidfile_holds_the_runs_own_pid(self):
        """The GRIND line itself, from a shell with job control (smoke 0's `$!` was a wrapper's pid)."""
        out = self.run_world(self.base_args(report_by="2999-01-20T15:00:00Z"))
        shutil.copy(os.path.join(REPO, "testvm", "ottergrind", "t2-detached.py"),
                    os.path.join(self.fake, "testvm", "ottergrind"))
        r = subprocess.run(["bash", "-c", "set -m; " + self.grind_line(out)], capture_output=True, text=True,
                           env=dict(os.environ, FAKE_LOG=self.log, FAKE_DIR=self.fdir), timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        with open(os.path.join(self.work, "og2-t1", "out", "c1.pids")) as f:
            pid, fam, log = f.read().split()
        self.assertEqual((fam, log), ("og2", os.path.join(self.work, "og2-t1", "out", "c1-og2.log")))
        self.assertEqual(self.wait_file(os.path.join(self.fdir, "grind.pid")).strip(), pid)
        for l in ("c1:start", "freeze:start"):          # no other way to write a pidfile is left in the prompts
            self.assertNotIn('"$! ', self.call(out, l)["prompt"])
            self.assertNotIn("nohup", self.call(out, l)["prompt"])

    def wait_file(self, path):
        """What a run started detached wrote to PATH, once it did."""
        end = time.time() + 30
        while not (os.path.exists(path) and os.path.getsize(path)):
            self.assertLess(time.time(), end, path)
            time.sleep(0.02)
        with open(path) as f:
            return f.read()

    def test_report_slot_hours(self):
        """report:data: each og2 run's slot-hours per budget item from its dispatch.json."""
        runs = os.path.join(self.work, "og2", "runs")
        for run, used in (("og2-t1-c1", {"S1": 3.25, "RM": 1}), ("og2-t1-freeze", {"RMvm": 2}), ("og2-x-c1", {"S1": 9})):
            os.makedirs(os.path.join(runs, run))
            with open(os.path.join(runs, run, "dispatch.json"), "w") as f:
                json.dump({"run": run, "used": used}, f)
        out = self.run_world(self.base_args())
        self.assertIsNone(out["error"])
        with open(os.path.join(self.work, "og2-t1", "out", "slot-hours.tsv")) as f:
            rows = [l.rstrip("\n").split("\t") for l in f]
        self.assertEqual(rows, [["og2-t1-c1", "RM", "1"], ["og2-t1-c1", "S1", "3.25"], ["og2-t1-freeze", "RMvm", "2"]])

    def freeze_vm_line(self, out):
        m = re.search(r"^FREEZE_VM: (.*)$", self.call(out, "freeze:start")["prompt"], re.M)
        self.assertTrue(m)
        return m.group(1)

    def test_freeze_vm_replay(self):
        """The freeze's VM replays as built (OG2-7): vm-queue --freeze on, then an RMvm-only grind that
        og2 dispatch --dry accepts; its jobs end by report_by - 2 h; nothing started without a VM SIG."""
        out = self.run_world(self.base_args())
        line = self.freeze_vm_line(out)
        self.assertIn("og2-fault-guest vm-queue --freeze on", line)
        self.assertIn("grind 2 --wall \"$WMIN\"m --run og2-t1-freeze --hosts cinqcent --after-net 20m", line)
        self.assertIn("--cutoff 2026-12-20T13:30:00Z --sources RM --budgets", line)
        self.assertIn('{"RMvm": 20}', line)
        # the shell itself, against stubs: a fake loop-wt with a stub og2 and the real t2-detached.py
        shutil.copy(os.path.join(REPO, "testvm", "ottergrind", "t2-detached.py"),
                    os.path.join(self.fake, "testvm", "ottergrind"))
        od = os.path.join(self.work, "og2-t1", "out")
        now = "$(date -u +%s)"
        for vmq, at, started in (("3", "2026-12-20T03:00:00Z", True), ("0", "2026-12-20T03:00:00Z", False),
                                 ("3", "2026-12-20T13:10:00Z", False)):
            for f in (os.path.join(od, "freeze.pids"), os.path.join(od, "freeze-vm-budgets.json"),
                      os.path.join(self.fdir, "grind.pid")):
                if os.path.exists(f):
                    os.remove(f)
            open(self.log, "w").close()
            ep = subprocess.run(["python3", "-c", "import calendar,time,sys;print(calendar.timegm(time.strptime("
                                 "sys.argv[1],'%Y-%m-%dT%H:%M:%SZ')))", at], capture_output=True, text=True).stdout.strip()
            sh = line.replace(now, ep, 1)
            r = subprocess.run(["bash", "-c", f"cd {self.fake} && {sh}"], capture_output=True, text=True,
                               env=dict(os.environ, FAKE_LOG=self.log, FAKE_DIR=self.fdir, FAKE_VMQ=vmq), timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
            if started:
                self.wait_file(os.path.join(self.fdir, "grind.pid"))
            with open(self.log) as f:
                stub = [l.rstrip("\n") for l in f]
            self.assertIn("og2-fault-guest vm-queue --freeze on", stub)
            if not started:
                self.assertIn("no freeze VM replay", r.stdout)
                self.assertFalse(os.path.exists(os.path.join(od, "freeze.pids")))
                continue
            g = [l for l in stub if l.startswith("og2 grind 2 ")]
            self.assertEqual(len(g), 1, stub)
            self.assertIn("--wall 360m", g[0])                     # min(6 h, report_by - 2 h - now)
            with open(os.path.join(od, "freeze.pids")) as f:
                pid, fam, log = f.read().split()
            self.assertEqual((fam, log), ("og2", os.path.join(od, "freeze-og2-vm.log")))
            with open(os.path.join(od, "freeze-vm-budgets.json")) as f:
                self.assertEqual(json.load(f), {"RMvm": 20})
        # og2 dispatch --dry takes the grind's flags: RMvm only, on cinqcent; with the net live one VM job
        # at a time (its narrow lane), 6 jobs of 60 min in the 6 h wall: 12 slot-hours, 6 guest-hours (§8.4)
        d = self.dispatch_dry(line, budgets={"RMvm": 20}, wall="6h", whole=True)
        live = d["states"]["live"]
        self.assertEqual(set(live["items"]), {"RMvm"})
        self.assertEqual({j["host"] for j in live["starts"]}, {"cinqcent"})
        ats = sorted(j["at_s"] for j in live["starts"])
        self.assertEqual(ats, [3600 * i for i in range(6)])
        self.assertEqual(live["items"]["RMvm"]["used"], 12)
        # the live grind scales a budget by wall / 10 h: 20 at 6 h is 12 slot-hours (og2lib/budgets.py)
        scale = subprocess.run([sys.executable, "-c", "import sys;sys.path.insert(0,sys.argv[1]);"
                                "from og2lib import budgets as B;"
                                "print(B.scaled({'RMvm':20},B.PLAN_SLOT_HOURS*6/B.GRIND_HOURS)['RMvm'])",
                                os.path.dirname(OG2)], capture_output=True, text=True)
        self.assertEqual(scale.stdout.strip(), "12.0", scale.stderr)

    def test_dispatch_dry_all_sources(self):
        out = self.run_world(self.base_args())
        items = self.dispatch_dry(self.grind_line(out))
        self.assertIn("S1", items)
        self.assertIn("S4a", items)

    def dispatch_dry(self, grind, budgets=None, wall="10h", whole=False):
        """The grind's flags against the real `og2 dispatch --dry` (it asks no host)."""
        m = re.search(r'og2 grind (\d+) --wall "\$WMIN"m (.*?); else ', grind)
        self.assertTrue(m, grind)
        flags = re.sub(r"--tool-versions \S+", "", m.group(2)).split()
        if budgets is not None:
            bp = flags[flags.index("--budgets") + 1]
            os.makedirs(os.path.dirname(bp), exist_ok=True)
            with open(bp, "w") as f:
                json.dump(budgets, f)
        env = dict(os.environ, OG2_ROOT=os.path.join(self.tmp, "og2root"), T2_MAC_ROOT=os.path.join(self.tmp, "mac"))
        r = subprocess.run([sys.executable, OG2, "dispatch", m.group(1), "--dry", "--json", "--wall", wall,
                            "--start", "2026-12-15T14:00:00Z"] + flags, capture_output=True, text=True, env=env,
                           timeout=300)
        self.assertEqual(r.returncode, 0, r.stderr[-1500:])
        d = json.loads(r.stdout)
        if whole:
            return d
        items = {}
        for st in d["states"].values():
            items.update(st["items"])
        return items

    def test_smoke(self):
        out = self.run_world(self.base_args(smoke=True, smoke_t2="GateTest2 stale"))
        self.assertIsNone(out["error"])
        self.assertNotIn("freeze:start", out["labels"])
        self.assertIn("this is a smoke run", self.call(out, "c1:start")["prompt"])
        self.assertIn("GateTest2 stale", self.call(out, "c1:start")["prompt"])
        self.assertNotIn("c2:start", out["labels"])
        self.assertIn("exit criterion of spec §17", self.call(out, "report")["prompt"])
        # the smoke's only cycle is the last: og2 bundle starts every bundle
        self.assertTrue(any(l.startswith("og2 bundle 1 --run og2-t1-c1 --max-bundles 12 --last-cycle --fresh") for l in out["stub"]))
        stub = out["stub"]
        # §17's other proofs: the TERM in mid-run before the minimize window, both runs' verdicts, the release
        i = [next(i for i, l in enumerate(stub) if l.startswith(w)) for w in (
            "og2 stop-test 1 --run og2-t1-c1 --hosts chopin,", "og2 minimize 1 ", "og2 findings --run og2-t1-c1stop")]
        self.assertEqual(i, sorted(i))
        self.assertTrue(any(l.startswith("og2 minimize 1 ") and l.endswith("--last-cycle") for l in stub))
        for t in ("stop-test.json", "cN-stop-test.log", "swap rule", "see the last section"):
            self.assertIn(t, self.call(out, "report")["prompt"])

    def test_the_release_is_in_the_report(self):
        """REPORT.md is written before the claim's release (smoke 0 could not say that it was released)."""
        d = os.path.join(self.work, "og2-t1")
        os.makedirs(d)
        with open(os.path.join(d, "REPORT.md"), "w") as f:
            f.write("# the report\n")
        self.assertIsNone(self.run_world(self.base_args(smoke=True))["error"])
        for n in ("REPORT.md", "NOTES.md"):
            with open(os.path.join(d, n)) as f:
                self.assertRegex(f.read(), r"## The farm claim after the run \(\S+Z\)\n\nrelease: exit 0: released\n"
                                           r"show: farm-claim show: free\n$")

    def with_answers(self, *extra, bundles=None):
        ans = copy.deepcopy(world_answers(bundles=bundles))
        over = [e["label"] for e in extra]
        return list(extra) + [a for a in ans if a["label"] not in over]

    def test_a_dead_agent_is_started_once_more(self):
        """Smoke 0: both gate fixers died on a refused connection and nothing started them again."""
        fix = {"id": "debian13-ht", "fixed": True, "commits": ["ccc1"], "retest": "x", "summary": "harness",
               "touches_restore": False}
        out = self.run_world(self.base_args(retry_pause_s=1), answers=self.with_answers(
            {"label": "^c1:fix:debian13-ht$", "value": "$null"}, {"label": "^c1:fix:debian13-ht:again$", "value": fix},
            {"label": "^c1:fix:c1-2$", "value": "$null"}, {"label": "^c1:fix:c1-2:again$", "value": "$null"}))
        self.assertIsNone(out["error"])
        ls = out["labels"]
        self.assertLess(ls.index("c1:fix:debian13-ht:pause0"), ls.index("c1:fix:debian13-ht:again"))
        self.assertIn("nothing else: sleep 1\n", self.call(out, "c1:fix:debian13-ht:pause0")["prompt"])
        p, first = (self.call(out, l)["prompt"] for l in ("c1:fix:debian13-ht:again", "c1:fix:debian13-ht"))
        self.assertTrue(p.startswith("AN EARLIER AGENT HAD THIS SAME TASK AND DIED") and p.endswith(first))
        self.assertIn("status --short", p.split("Then do the task")[0])
        self.assertIn("status --short", first.split("TASK:")[0].split("Token")[-1])       # a resumed one looks too
        self.assertEqual({d["label"]: d["again"] for d in out["result"]["died"]},
                         {"c1:fix:debian13-ht": "the second one answered", "c1:fix:c1-2": "the second one died too"})
        for l in ("close", "report"):
            self.assertIn("c1:fix:c1-2 (the second one died too)", self.call(out, l)["prompt"])
        # a bundle whose fixer is dead is live no more: og2 bundle offers its SIGs again
        self.assertTrue(any(l.startswith("og2 bundle-done c1-2 --why") for l in out["stub"]), out["stub"])
        self.assertFalse(any(l.startswith("og2 bundle-done c1-1 ") for l in out["stub"]))

    def test_output_changes_are_marked_in_the_store(self):
        b = bundle(1, "holt/src/parttable.rs", ["sigA1", "sigA2", "sigA3"], 9)
        fx = dict(SMALL, id="c1-1", commits=["aaa1"], sigs=["sigA1"], output_change=True, user_item_sigs=["sigA2"],
                  user_item="/w/user-item-c1-1.patch", summary="checked sum")
        ans = self.with_answers({"label": "^c1:fix:c1-1$", "value": fx}, bundles=[b])
        next(a for a in ans if a["label"] == "^c1:classify$")["value"]["moved"].append(
            {"sig": "sigM", "kind": "output-change", "summary": "it's a clamp"})
        out = self.run_world(self.base_args(), answers=ans)
        self.assertIsNone(out["error"])
        ui = [l for l in out["stub"] if l.startswith("og2 user-item")]
        self.assertEqual(sorted(ui), ["og2 user-item sigA2 --why checked sum --patch /w/user-item-c1-1.patch",
                                      "og2 user-item sigM --why it's a clamp"])
        self.assertIn("out/user-item-c1-1.patch", self.call(out, "c1:fix:c1-1")["prompt"])
        # nothing committed, no SIGs named: every one of the bundle's, and the bundle is let go
        del fx["user_item_sigs"], fx["user_item"]
        fx.update(commits=[], sigs=[], fixed=False)
        out = self.run_world(self.base_args(), answers=self.with_answers({"label": "^c1:fix:c1-1$", "value": fx}, bundles=[b]))
        self.assertIn("og2 user-item sigA1 sigA2 sigA3 --why checked sum", out["stub"])
        self.assertIn("og2 bundle-done c1-1 --why the fixer committed nothing", out["stub"])

    def test_a_long_command_runs_once_a_launch(self):
        """A second agent (the first died, the workflow was resumed) waits for the command, starts none."""
        out = self.run_world(self.base_args())
        p = self.call(out, "c1:minimize")["prompt"]
        line = re.search(r"from \S+: (if \[ .*; fi)$", p, re.M).group(1)
        od = os.path.join(self.work, "og2-t1", "out")
        env = dict(os.environ, FAKE_LOG=self.log, FAKE_DIR=self.fdir)
        go = lambda: subprocess.run(["bash", "-c", line], capture_output=True, text=True, env=env, timeout=60).stdout  # noqa: E731
        self.assertEqual(go(), "")
        self.assertEqual(self.wait_file(os.path.join(od, "c1-minimize.exit")).strip(), "0")
        self.assertEqual(go(), "started already\n")
        os.utime(os.path.join(od, "c1-minimize.log"), (1, 1))              # an earlier launch's
        self.assertEqual(go(), "")

    def test_a_failed_minimize_window_is_said(self):
        out = self.run_world(self.base_args(), env={"FAKE_MIN_RC": "2"})
        self.assertIn("og2 minimize failed (exit 2", self.call(out, "c1:classify")["prompt"])
        self.assertTrue(any(l.startswith("og2 bundle 1") for l in out["stub"]))

    def test_max_bundles(self):
        out = self.run_world(self.base_args(max_bundles=2))
        self.assertIsNone(out["error"])
        fixed = sorted(l for l in out["labels"] if re.match(r"c1:fix:c1-\d$", l))
        self.assertEqual(fixed, ["c1:fix:c1-1", "c1:fix:c1-2"])      # the first two by count
        self.assertIn("c1:bundles-wait", out["labels"])
        with open(os.path.join(self.work, "og2-t1", "NOTES.md")) as f:
            notes = f.read()
        self.assertIn("bundles waiting (max_bundles 2)", notes)
        self.assertIn("c1-3 holt/src/lvmtext.rs sigC1", notes)

    def test_batch_limits(self):
        """At most 4 small bundles or 240 diff lines a reviewer (§5.6)."""
        bs = [bundle(i, f"holt/src/p{i}.rs", [f"s{i}"], 10 - i) for i in range(1, 7)]
        ans = world_answers(bundles=bs)
        ans = [a for a in ans if not a["label"].startswith("^c1:fix:c1-")]
        for i in range(1, 7):
            ans.insert(0, {"label": f"^c1:fix:c1-{i}$", "value": dict(SMALL, id=f"c1-{i}", commits=[f"a{i}"],
                                                                      files=[f"holt/src/p{i}.rs"], diff_lines=50)})
        out = self.run_world(self.base_args(), answers=ans)
        self.assertIsNone(out["error"])
        rv = sorted(l for l in out["labels"] if l.startswith("c1:review:"))
        self.assertEqual(rv, ["c1:review:batch1", "c1:review:batch2"])
        b1 = self.call(out, "c1:review:batch1")["prompt"]
        self.assertEqual(len(re.findall(r"^- bundle c1-\d ", b1, re.M)), 4)    # 4 x 50 = 200 lines

    def test_refix_then_user_item(self):
        ans = copy.deepcopy(world_answers())
        ans = [a for a in ans if a["label"] != r"^c1:review:"]
        bad = {"ok": False, "problems": [{"sev": "S2", "bundle": "c1-2", "where": "xfs.rs:10", "what": "bound too tight"}],
               "summary": "one S2"}
        ans += [{"label": "^c1:review:batch1$", "value": bad},
                {"label": "^c1:refix:c1-2$", "value": dict(SMALL, id="c1-2", commits=["fix2"])},
                {"label": "^c1:review:c1-2:2$", "value": bad},
                {"label": "^c1:review:", "value": {"ok": True, "problems": [], "summary": "fine"}}]
        out = self.run_world(self.base_args(), answers=ans)
        self.assertIsNone(out["error"])
        self.assertIn("c1:refix:c1-2", out["labels"])
        self.assertNotIn("c1:refix:c1-1", out["labels"])
        self.assertTrue(any(u["id"] == "c1-2" and "again after the refix" in u["why"] for u in out["result"]["user_items"]))

    def test_prove_miss_stops(self):
        out = self.run_world(self.base_args(), env={"FAKE_PROVE_MISS": "1"})
        self.assertIsNone(out["error"])
        self.assertEqual(out["result"]["stopped"], "prove")
        self.assertNotIn("c1:start", out["labels"])
        self.assertIn("farm-claim release --owner mac-main", out["stub"])


if __name__ == "__main__":
    unittest.main()
