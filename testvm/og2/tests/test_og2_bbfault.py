"""OG2-8: S4b `[bb]` (og2lib/bbtool.py, bbfault.py, bbguest.py): case generation, rules 1-6, the
fault-accept table, the exit tables, cleanup accounting, the §10 S4b plants, fork items, og2's hooks.

No real tool, loop device, sudo or guest: restic-bko and rustic-bko are tests/bbfault/faketool.py (a
stand-in repo format honoring marker files for the faults), the filesystems plain directories
(bbfault.FakeEnv), the guest a fake.  The farm proofs (OG2-8 in docs/design/ottergrind2.md §16) wait
for Bigfoot.
"""

import json
import os
import re
import subprocess
import sys
import unittest
from unittest import mock

import og2test
from og2lib import bbfault as BF
from og2lib import bbguest as BG
from og2lib import bbtool as B
from og2lib import faults as F
from og2lib import forkitem as FI
from og2lib import hostrun as HR
from og2lib import jobs as J
from og2lib import plants as PL
from og2lib import regress as RG
from og2lib import rm as RM
from og2lib import sig as SIG

FAKE = os.path.join(og2test.HERE, "bbfault", "faketool.py")
SLOW = 0.01                     # fake seconds a MiB: a kill lands mid-way, a case stays short
S4B_PLANTS = ("s4b-kill-pack-truncate", "s4b-torn-pack-truncate", "s4b-powercut-pack-truncate",
              "s4b-enospc-exit0", "s4b-eio-exit3", "s4b-flaky-errors-exit0", "s4b-flaky-drops-substitute",
              "s4b-rule5-leftover")


def load(p):
    with open(p, encoding="utf-8") as f:
        return json.load(f)


def jsonl(p):
    with open(p, encoding="utf-8") as f:
        return [json.loads(x) for x in f]


def shims(d):
    """restic-bko and rustic-bko in D: the stand-in tool, by absolute path."""
    os.makedirs(d, exist_ok=True)
    out = {}
    for t in B.TOOLS:
        p = os.path.join(d, f"{t}-bko")
        with open(p, "w") as f:
            f.write(f"#!/bin/sh\nexec {sys.executable} {FAKE} --as {t} \"$@\"\n")
        os.chmod(p, 0o755)
        out[t] = p
    return out


class SlowEnv(BF.FakeEnv):
    def __init__(self, work, keep, tools):
        super().__init__(work, keep, tools, slow=SLOW)


class BbCase(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        self.tools = shims(os.path.join(self.tmp, "bin"))
        self.rows = B.load_accept()

    def env(self, name, tools=None):
        w = os.path.join(self.tmp, "w-" + name)
        return BF.FakeEnv(w, w, tools or self.tools, slow=SLOW)

    def run_one(self, target, seed, params, tools=None, name=None):
        e = self.env(name or f"{target}-{seed}", tools)
        case = BF.gen_case(target, seed, dict(params, bulk_mib=1))
        try:
            obs, found = BF.run_case(case, e, {"restic": "restic-bko.fake 0", "rustic": "rustic-bko.fake 0"},
                                     self.rows, lambda m: None)
        finally:
            e.reset()
        self.assertEqual(e.left(), [])
        return case, obs, found


class Cases(BbCase):
    def test_gen_case_is_deterministic_and_narrowed_by_params(self):
        for t in BF.TARGETS + BF.GUEST_TARGETS:
            for seed in range(6):
                a, b = BF.gen_case(t, seed), BF.gen_case(t, seed)
                self.assertEqual(a, b)
                self.assertEqual(json.loads(json.dumps(a)), a)
                self.assertTrue(a["s4b"])
                self.assertIn(a["op"], B.OPS[a["fault"]])
                self.assertIn(a["tool"], B.TOOLS)
                self.assertEqual(B.valid(a["tree"]), [])
        c = BF.gen_case("bb.kill", 3, {"tool": "rustic", "ops": ["restore"], "fs": "xfs", "frac": [0.4, 0.4]})
        self.assertEqual((c["tool"], c["op"], c["fs"], c["frac"]), ("rustic", "restore", "xfs", 0.4))
        c = BF.gen_case("bb.flaky-drops", 1, {"flakey": {"up": 100000, "down": 1}})
        self.assertEqual(c["flakey"], {"up": 100000, "down": 1})
        self.assertIn(BF.gen_case("bb.eio", 1, fs_ok=["ext4"])["fs"], ("ext4",))
        for bad in ("bb.nope", "prop.P1", None):
            with self.assertRaises(BF.Harness):
                BF.gen_case(bad, 1)
        with self.assertRaises(BF.Harness):
            BF.gen_case("bb.torn", 1, {"ops": ["restore"]})

    def test_load_tree_sizes(self):
        big = B.load_tree(1, "ext4", 48)
        self.assertGreaterEqual(B.tree_bytes(big), 24 << 20)
        small = B.load_tree(1, "ext4", 1)
        self.assertLess(B.tree_bytes(small), 16 << 20)
        self.assertTrue(small["late"])
        self.assertGreaterEqual(B.image_bytes(small), 320 << 20)


class ExitTables(BbCase):
    def test_rule4_codes_and_causes(self):
        self.assertEqual(B.rule4("restic", "enospc", 1, "Fatal: write x: no space left on device"), (True, ""))
        self.assertEqual(B.rule4("restic", "eio", 3, "read a/f: input/output error"), (True, ""))
        self.assertEqual(B.rule4("rustic", "enospc", 1, "[ERROR] No space left on device (os error 28)"), (True, ""))
        ok, err = B.rule4("restic", "enospc", 1, "Fatal: something odd")
        self.assertFalse(ok)
        self.assertTrue(err.startswith("uncoded"), err)
        ok, err = B.rule4("restic", "enospc", 1, "read a: input/output error")
        self.assertEqual((ok, err), (False, "misnamed:eio-for-enospc"))
        ok, err = B.rule4("restic", "kill", 2, "panic: runtime error: index out of range")
        self.assertFalse(ok)
        self.assertTrue(err.startswith("panic"), err)
        ok, err = B.rule4("rustic", "eio", 101, "thread 'main' panicked at src/x.rs:1:1")
        self.assertFalse(ok)
        ok, err = B.rule4("restic", "enospc", 42, "no space left on device")
        self.assertEqual((ok, err), (False, "exit-42-not-in-table"))
        self.assertEqual(B.rule4("restic", "kill", -9, ""), (True, ""))
        for code, cls in ((0, "ok"), (3, "source-incomplete"), (10, "no-repository"), (11, "lock-failed"),
                          (12, "wrong-password"), (130, "interrupted")):
            self.assertEqual(B.code_class("restic", code), cls)
        self.assertEqual(B.code_class("rustic", 1), B.EXIT["rustic"][1])
        self.assertIsNone(B.code_class("rustic", 7))

    def test_exit_probe_on_the_stand_in(self):
        rows = BF.exit_probe(self.tools, os.path.join(self.tmp, "probe"), env=self.env("probe"))
        self.assertEqual({r["situation"] for r in rows}, {"missing-repo", "init", "wrong-password", "missing-snapshot"})
        self.assertTrue(all(r["ok"] for r in rows), [r for r in rows if not r["ok"]])


class Accept(BbCase):
    def test_the_table_loads_and_every_row_has_its_doc(self):
        self.assertTrue(self.rows)
        for tool, op, rx, doc in self.rows:
            self.assertIn(tool, ("restic", "rustic", "*"))
            self.assertTrue(doc.startswith("https://"), doc)
        self.assertTrue(B.accepted("restic", "check", "3 additional files were found in the repo, which likely "
                                   "contain duplicate data.", self.rows))
        rw = ("[WARN] pack 0123456789abcdef not referenced in index. Can be a parallel backup job. To repair: "
              "'rustic repair index'.")
        self.assertTrue(B.accepted("rustic", "check", rw, self.rows))
        self.assertFalse(B.accepted("restic", "check", rw, self.rows))
        self.assertFalse(B.accepted("restic", "check", "3 additional files were found in the repo", self.rows))

    def test_bad_rows_are_refused(self):
        for line in ("restic\tcheck\tsome message\t\n", "restic\tcheck\tsome message\thttp://x\n",
                     "nope\tcheck\tm\thttps://x\n", "restic\tcheck\n", "restic\tcheck\t\thttps://x\n"):
            p = self.write("accept.tsv", "# c\n" + line)
            with self.assertRaises(ValueError, msg=line):
                B.load_accept(p)

    def test_matching_and_check_verdicts(self):
        rows = B.load_accept(self.write("accept.tsv", "restic\tcheck\tpack {id}: missing in index ({any})\t"
                                                      "https://restic.readthedocs.io/\n"))
        line = "pack abcdef12: missing in index (harmless)\n"
        self.assertEqual(B.check_verdict("restic", 0, line, rows), ("pass", []))
        self.assertEqual(B.check_verdict("restic", 1, line, rows), ("accepted", []))
        self.assertEqual(B.check_verdict("rustic", 0, line, rows)[0], "fail")
        self.assertEqual(B.check_verdict("restic", 0, "no errors were found\n", rows), ("pass", []))
        v, bad = B.check_verdict("restic", 1, "error: pack 1234abcd: not found\nFatal: repository contains errors\n",
                                 rows)
        self.assertEqual(v, "fail")
        self.assertTrue(bad)
        self.assertEqual(B.check_verdict("restic", 3, "", rows), ("fail", ["exit 3"]))
        # rustic: an error line under exit 0 still fails rule 1
        self.assertEqual(B.check_verdict("rustic", 0, "[ERROR] pack abcdef12: hash mismatch\n", rows)[0], "fail")


class Judge(BbCase):
    V = {"restic": "restic-bko 1", "rustic": "rustic-bko 2"}

    def case(self, fault, op="backup", tool="restic"):
        return {"fault": fault, "op": op, "tool": tool, "seed": 1, "fs": "ext4"}

    def outcomes(self, case, obs):
        found = B.judge(case, obs, self.V, self.rows)
        for r in found:
            SIG.of(json.loads(json.dumps(r)))             # every raw finding makes a SIG
            self.assertEqual(r["fork"]["tool"], B.TOOL[r["fields"]["program"].split("-")[0]])
            self.assertFalse(re.search(r"[0-9a-f]{8}", r["fields"]["error"]), r["fields"]["error"])
        return [(r["fields"]["outcome"], r["fields"]["error"], r["fields"]["program"]) for r in found]

    def test_rule1_check_fails(self):
        obs = {"op": {"rc": -9, "fired": True}, "checks": {
            "restic": {"rc": 1, "out": "error: pack 1234abcd: not found\nFatal: repository contains errors\n"},
            "rustic": {"rc": 0, "out": "[INFO] check ok\n"}}}
        got = self.outcomes(self.case("kill", tool="rustic"), obs)
        self.assertEqual(got, [("repo-broken", "check-by-restic-bko:damaged", "rustic-bko")])

    def test_rule1_torn_committed_and_writing(self):
        quiet = {"restic": {"rc": 0, "out": "no errors were found\n"}, "rustic": {"rc": 0, "out": ""}}
        obs = {"op": {"rc": -9, "fired": True}, "checks": quiet,
               "torn": {"file": "data/ab/abcd", "kind": "pack", "state": "committed", "mode": "truncate"}}
        got = self.outcomes(self.case("torn"), obs)
        self.assertEqual(sorted(got), [("silent-wrong", "torn-pack-passed", "restic-bko"),
                                       ("silent-wrong", "torn-pack-passed", "rustic-bko")])
        obs["torn"]["state"] = "writing"
        self.assertEqual(self.outcomes(self.case("torn"), obs), [])
        obs["torn"] = {"file": "snapshots/abcd", "kind": "snapshot", "state": "committed", "mode": "delete"}
        self.assertEqual(self.outcomes(self.case("torn"), obs), [])            # gone, not damaged
        obs["torn"]["mode"] = "truncate"
        self.assertEqual(len(self.outcomes(self.case("torn"), obs)), 2)
        loud = {t: {"rc": 1, "out": "Fatal: pack abcd: unexpected EOF\n"} for t in B.TOOLS}
        obs.update(checks=loud, torn=dict(obs["torn"], state="committed"))
        self.assertEqual(self.outcomes(self.case("torn"), obs), [])

    def test_rules_2_3_restore_differs_and_drops(self):
        obs = {"op": {"rc": 0}, "checks": {}, "restores": [
            {"tag": "og2-s0", "rc": 0, "diff": {"content": ["b/bulk0"]}, "kinds": {"b/bulk0": "file"}}]}
        got = self.outcomes(self.case("enospc"), obs)
        self.assertEqual(got, [("silent-wrong", "exit-0-differs", "restic-bko")])
        # flaky drops that fired: a failing check is detection, and the restores are not judged
        obs = {"op": {"rc": 0, "fired": True}, "checks": {"restic": {"rc": 1, "out": "Fatal: hash mismatch\n"}},
               "restores": obs["restores"]}
        self.assertEqual(self.outcomes(self.case("flaky-drops"), obs), [])
        obs["op"]["fired"] = False
        self.assertEqual([g[0] for g in self.outcomes(self.case("flaky-drops"), obs)],
                         ["repo-broken", "silent-wrong"])

    def test_rule4_and_restore_failing_with_checks_passing(self):
        obs = {"op": {"rc": 1, "out": "Fatal: oops"}, "checks": {}}
        self.assertEqual(self.outcomes(self.case("enospc"), obs), [("uncoded-failure", "uncoded:exit-1", "restic-bko")])
        obs = {"op": {"rc": -9, "fired": True}, "checks": {t: {"rc": 0, "out": ""} for t in B.TOOLS},
               "restores": [{"tag": "og2-s0", "rc": 1, "out": "Fatal: blob abc: not found\n"}]}
        self.assertEqual(self.outcomes(self.case("kill"), obs),
                         [("repo-broken", "restore-fails-check-passes", "restic-bko")])

    def test_rule5_and_rule6(self):
        obs = {"op": {"rc": -9, "fired": True}, "checks": {},
               "rerestore": {"rc": 0, "diff": {"content": ["b/bulk1"]}, "kinds": {"b/bulk1": "file"}}}
        self.assertEqual(self.outcomes(self.case("kill", "restore", "rustic"), obs),
                         [("rerestore-differs", "differs", "rustic-bko")])
        obs = {"op": {"rc": 0, "fired": True}, "checks": {}, "src": {"fault_list": ["a/f0"]},
               "restores": [{"tag": "og2-s1", "rc": 0, "diff": {"content": ["a/f0"]}, "kinds": {"a/f0": "file"}}]}
        self.assertEqual(self.outcomes(self.case("eio"), obs),
                         [("silent-wrong", "exit-0-with-unreadable-source", "restic-bko")])
        obs["op"]["rc"] = 3
        obs["op"]["out"] = "read a/f0: input/output error\n"
        self.assertEqual(self.outcomes(self.case("eio"), obs), [])           # named, listed: as rule 6 says
        obs["op"]["out"] = "read something: input/output error\n"
        self.assertEqual(self.outcomes(self.case("eio"), obs),
                         [("silent-wrong", "unreadable-file-stored-wrong", "restic-bko")])
        obs = {"op": {"rc": 0, "fired": True}, "checks": {}, "new_snapshot": False}
        self.assertEqual(self.outcomes(self.case("flaky-errors"), obs),
                         [("silent-wrong", "exit-0-no-snapshot", "restic-bko")])


class StandIn(BbCase):
    """Every fault and operation on the stand-in tools: no finding (no false alarm)."""

    SWEEP = (("kill", "restore", "rustic"), ("kill", "prune", "restic"), ("enospc", "restore", "restic"),
             ("enospc", "backup", "rustic"), ("torn", "backup", "restic"), ("eio", "backup", "rustic"),
             ("eio", "restore-target", "restic"), ("flaky-errors", "backup", "rustic"),
             ("flaky-drops", "backup", "restic"), ("power-cut", "forget", "rustic"))

    def test_no_finding_without_a_plant(self):
        self.assertEqual({f for f, _, _ in self.SWEEP}, set(B.HOST_FAULTS + B.GUEST_FAULTS))
        for fault, op, tool in self.SWEEP:
            case, obs, found = self.run_one(f"bb.{fault}", 5, {"ops": [op], "tool": tool}, name=f"{fault}-{op}")
            self.assertEqual(found, [], (fault, op, tool, [f["summary"] for f in found]))
            self.assertIn("checks", obs)
            if op.startswith("restore") and fault != "eio":
                self.assertIn("rerestore", obs)

    def test_a_tool_that_ends_just_before_its_kill(self):
        """No group left to kill, as on a busy Mac now and then (2026-12-23): not fired, its own exit."""
        for err in (PermissionError, ProcessLookupError):
            with mock.patch.object(BF.os, "killpg", side_effect=err):
                r = self.env("ends").run("restic", ["version"], kill_at=0)
            self.assertEqual((r["rc"], r["fired"]), (0, False), r["out"])


class HostJob(BbCase):
    def job(self, target="bb.kill", **params):
        return {"run": "og2-t-c1", "job": f"fault-{target}-1", "cls": "fault", "target": target,
                "tools": self.tools, "params": dict({"cases_n": 1, "bulk_mib": 1, "seed": 2}, **params),
                "wall_s": 3600}

    def test_a_host_job_writes_cases_and_its_summary(self):
        keep = os.path.join(self.tmp, "keep")
        os.makedirs(keep)
        rc = BF.host_job(self.job("bb.enospc", tool="restic", ops=["restore"]), keep, self.ram, env=SlowEnv,
                         log=lambda m: None)
        self.assertEqual(rc, 0)
        s = load(os.path.join(keep, "artifacts", "bbfault.json"))
        self.assertEqual((len(s["cases"]), s["left"], s["harness"]), (1, [], None))
        self.assertEqual(s["cases"][0]["verdict"], "ok")
        self.assertTrue(os.path.isfile(os.path.join(keep, "artifacts", "cases", "1.case")))
        self.assertFalse(os.path.exists(os.path.join(keep, "findings.jsonl")))

    def test_cleanup_accounting(self):
        """"No loop device or mount left after 100 jobs", with the fake env: every job's left() empty;
        one that leaks is HARNESS (exit 2)."""
        made = []

        def quick(case, env, versions, rows, log=None):
            for role in ("repo", "src", "tgt"):
                made.append(env.mkfs(role, case["fs"], 1))
            return {"op": {"rc": 0}}, []
        with mock.patch.object(BF, "run_case", quick):
            res = BF.soak(100, self.tools, os.path.join(self.tmp, "soak"), env=SlowEnv, log=lambda m: None)
        self.assertEqual(res["jobs"], 100)
        self.assertEqual(set(res["exits"]), {0})
        self.assertFalse(res["left"], res)
        self.assertEqual(len(made), 300)
        self.assertFalse(any(os.path.exists(p) for p in made))

        class Leaky(SlowEnv):
            def left(self):
                return [["loop", "/dev/loop7", "x.img"]]
        keep = os.path.join(self.tmp, "keep-leak")
        os.makedirs(keep)
        with mock.patch.object(BF, "run_case", quick):
            rc = BF.host_job(self.job(), keep, self.ram, env=Leaky, log=lambda m: None)
        self.assertEqual(rc, 2)
        self.assertIn("cleanup left", load(os.path.join(keep, "artifacts", "bbfault.json"))["harness"])

    def test_harness_exits(self):
        keep = os.path.join(self.tmp, "k")
        os.makedirs(keep)
        self.assertEqual(BF.host_job(dict(self.job(), target="bb.eio"), keep, self.ram, env=SlowEnv), 2)
        self.assertEqual(BF.host_job(dict(self.job(), tools={"restic": "rel/restic"}), keep, self.ram, env=SlowEnv), 2)

        def nosetup(case, env, versions, rows, log=None):
            raise BF.SetupFailed("init: exit 1")
        with mock.patch.object(BF, "run_case", nosetup):
            self.assertEqual(BF.host_job(self.job(), keep, self.ram, env=SlowEnv, log=lambda m: None), 2)

    def test_host_env_needs_sudo(self):
        """HostEnv refuses without `sudo -n` (exit 3), never prompting."""
        keep = os.path.join(self.tmp, "k3")
        os.makedirs(keep)

        def nosudo(self_):
            raise BF.NoSudo("sudo -n: a password is required")
        with mock.patch.object(BF.HostEnv, "check", nosudo), \
                mock.patch.object(BF.HostEnv, "cleanup", lambda self_: None), \
                mock.patch.object(BF.HostEnv, "left", lambda self_: []), \
                mock.patch.object(BF.subprocess, "Popen", side_effect=AssertionError("no sudo in a unit test")):
            self.assertEqual(BF.host_job(self.job(), keep, self.ram), 3)

    def test_host_env_commands(self):
        """HostEnv's tool line: sudo -n, setsid, the pid file, the tool by absolute path."""
        e = BF.HostEnv(os.path.join(self.tmp, "hw"), os.path.join(self.tmp, "hk"), self.tools)
        calls = []

        class P_:
            pid, returncode = 4242, 0

            def __init__(self, argv, **kw):
                calls.append(argv)

            def poll(self):
                return 0

            def communicate(self, timeout=None):
                return b"done\n", None
        with mock.patch.object(BF.subprocess, "Popen", P_):
            r = e.run("restic", ["version"])
        self.assertEqual(r["rc"], 0)
        argv = calls[0]
        self.assertEqual(argv[:3], ["sudo", "-n", "setsid"])
        self.assertIn(self.tools["restic"], argv)
        self.assertTrue(any(x.endswith("tool.pid") for x in argv), argv)


class DmCommands(BbCase):
    def test_dm_env_names_mounts_and_faults(self):
        cmds = []

        def sh(cmd, stdin=None, timeout=600):
            cmds.append(cmd + (stdin or ""))
            if cmd.startswith("blockdev --getsz"):
                return 0, "1572864\n", ""
            if "g-plant" in cmd:
                return 0, '{"fails": []}\n', ""
            return 0, "", ""
        devs = {r: F.scratch_dev(i) for i, r in enumerate(BF.ROLES)}
        e = BF.DmEnv(sh, devs, "og2-t-c1", "faultguest-bb.eio-1", {"restic": "/root/og2/tools/restic"})
        mp = e.mkfs("src", "ext4")
        self.assertEqual(mp, "/root/og2/mnt/src")
        nm = F.dm_name("og2-t-c1", "faultguest-bb.eio-1", "src")
        self.assertTrue(nm.startswith("og2-"))
        self.assertIn(f"dmsetup create {nm}", cmds[-1])
        self.assertIn(f"mount -o noatime /dev/mapper/{nm} /root/og2/mnt/src", cmds[-1])
        e.arm("src", {"kind": "error", "start": 2048, "len": 8})
        self.assertTrue(any(f"dmsetup load {nm}" in c and " error" in c for c in cmds), cmds[-2:])
        e.disarm("src")
        self.assertIn("linear", cmds[-1])
        e.reset()
        self.assertIn(f"dmsetup remove --retry {nm}", cmds[-1])
        self.assertTrue(F.cleanup_script("og2-t-c1", "faultguest-bb.eio-1"))


class Plants(BbCase):
    def wrapped(self, name, keep):
        spec = PL.load(name)
        tools = dict(self.tools)
        tools[spec["tool"]] = PL.install_wrap(spec, keep, self.tools[spec["tool"]])
        return spec, tools

    def found(self, name, seeds=None):
        spec, tools = self.wrapped(name, os.path.join(self.tmp, "keep-" + name))
        raws = []
        n = int(spec["params"].get("cases_n", 2))
        for seed in seeds or range(n):
            raws += self.run_one(spec["target"], seed, spec["params"], tools=tools, name=f"{name}-{seed}")[2]
            if PL.match(spec["expect"], raws):
                break
        hits = PL.match(spec["expect"], raws)
        self.assertTrue(hits, (name, [r["fields"] for r in raws]))
        return spec, raws, hits

    def test_s4b_plants_load_and_route(self):
        for n in S4B_PLANTS:
            spec = PL.load(n)
            u = PL.unit_of(spec)
            self.assertEqual(spec["kind"], "wrap")
            self.assertEqual(spec["harness"], "S4bbb")
            self.assertIn(u["cls"], ("fault", "faultguest"))
            self.assertIn(spec["target"], BF.TARGETS + BF.GUEST_TARGETS)
            r = subprocess.run(["sh", "-n", spec["file"]], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(sorted(n for n in PL.names() if n.startswith("s4b-") and PL.load(n)["target"].startswith("bb.")),
                         sorted(S4B_PLANTS))

    def test_host_plants_found(self):
        for n in ("s4b-kill-pack-truncate", "s4b-enospc-exit0", "s4b-rule5-leftover", "s4b-torn-pack-truncate"):
            self.found(n)

    def test_guest_plants_found_on_the_stand_in_env(self):
        for n in ("s4b-eio-exit3", "s4b-flaky-errors-exit0", "s4b-flaky-drops-substitute", "s4b-powercut-pack-truncate"):
            self.found(n)

    def test_plant_fork_item_and_prompt(self):
        """§15's local proof: an S4b plant's fork item in a prove store is complete and PROMPT.md passes."""
        name = "s4b-enospc-exit0"
        spec = PL.load(name)
        keep = os.path.join(self.tmp, "keep-item")
        os.makedirs(keep)
        tools = dict(self.tools)
        tools[spec["tool"]] = PL.install_wrap(spec, keep, self.tools[spec["tool"]])
        job = {"run": "prove-x", "job": f"prove-{name}", "cls": "fault", "target": spec["target"], "plant": name,
               "tools": tools, "params": dict(spec["params"], bulk_mib=1, cases_n=1), "wall_s": 3600}
        with open(os.path.join(keep, "job.json"), "w") as f:
            json.dump(job, f)
        self.assertEqual(BF.host_job(job, keep, self.ram, env=SlowEnv, log=lambda m: None), 0)
        raws = jsonl(os.path.join(keep, "findings.jsonl"))
        hits = PL.match(spec["expect"], raws)
        self.assertTrue(hits)
        raw, sig = hits[0]
        self.assertTrue(raw["replay"].startswith("python3 files/bbfault.py replay input/"))
        store = PL.open_store("prove-x", [name])
        PL.record(store, "testhost", keep, {"plant": name, "run": "prove-x", "job": job["job"], "kind": "wrap",
                                            "harness": "S4bbb", "target": spec["target"], "found": True, "sig": sig,
                                            "sigs": [sig]})
        import og2lib.findings as FN
        rec = FN.state(store, known={})[sig]
        self.assertEqual(BF.kind_of(rec), "host")
        d = FI.write(sig, {"round": "T1", "host": "testhost", "os": "linux-host", "fs": "ext4",
                           "versions": "restic-bko.fake 0, rustic-bko.fake 0"},
                     replay_files=BF.replay_files(), root=store, plant=True)
        self.assertEqual(FI.check_item(d), [])
        for f in ("bbfault.py", "bbtool.py", "faults.py", "parity.py", "trees.py", "fsmeta.py", "fault-accept.tsv"):
            self.assertTrue(os.path.isfile(os.path.join(d, "files", f)), f)
        self.assertTrue(os.listdir(os.path.join(d, "input"))[0].endswith(".case"))
        notes = os.path.join(self.tmp, "notes")
        p = FI.prompt(notes, "L", "T1", {"restic": "r", "rustic": "u"}, "m@bigfoot.local", root=store)
        self.assertEqual(FI.check_prompt(p), [])
        # the item's files/ run on their own (no og2lib): bbfault.py imports its siblings
        r = subprocess.run([sys.executable, "-c", "import sys; sys.path.insert(0, sys.argv[1]); import bbfault; "
                            "print(bbfault.B.accept_path()); print(bbfault.P.fsmeta_path())", os.path.join(d, "files")],
                           capture_output=True, text=True, cwd=self.tmp)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split(), [os.path.join(d, "files", "fault-accept.tsv"),
                                            os.path.join(d, "files", "fsmeta.py")])
        # replay: the case with the plant fails, the stand-in tools alone pass
        case = load(os.path.join(keep, raw["input"]))
        res = BF.replay_case(case, self.env("rp1", tools))
        self.assertEqual(res["result"], "fail", res["tail"])
        res = BF.replay_case(case, self.env("rp2"))
        self.assertEqual(res["result"], "pass", res["tail"])


class Hooks(BbCase):
    def rec(self, target="bb.kill"):
        return {"sig": "ab" * 8, "kind": "fault", "fork": {"tool": "restic-bko", "version": "x"}, "targets": [target]}

    def test_kind_of(self):
        self.assertEqual(BF.kind_of(self.rec()), "host")
        self.assertEqual(BF.kind_of(self.rec("bb.eio")), "guest")
        self.assertIsNone(BF.kind_of(dict(self.rec(), fork=None)))
        self.assertIsNone(BF.kind_of(dict(self.rec(), kind="oracle")))
        self.assertIsNone(BF.kind_of(self.rec("bb.P8.ext4")))

    def test_regress_and_replay_hooks(self):
        tree = os.path.join(self.tmp, "tree")
        os.makedirs(tree)
        sig = "ab" * 8
        case = BF.gen_case("bb.kill", 4, {"bulk_mib": 1, "tool": "restic", "ops": ["backup"]})
        inp = os.path.join(self.root, "findings", sig, "input", "1.case")
        os.makedirs(os.path.dirname(inp))
        with open(inp, "w") as f:
            json.dump(case, f)
        with mock.patch.object(RG, "input_of", lambda s, root=None: inp):
            res = BF.regress_one(sig, self.rec(), tree)
        self.assertEqual(res["case"], "s4b-host")
        with open(os.path.join(tree, res["fixture"])) as f:
            doc = json.load(f)
        self.assertEqual((doc["sig"], doc["expect"]), (sig, "fail"))
        self.assertIsNone(BF.regress_one(sig, dict(self.rec(), kind="crash"), tree))
        self.assertEqual([d["sig"] for d in BF.committed_cases(tree, "host")], [sig])
        self.assertEqual(BF.committed_cases(tree, "guest"), [])
        # replay: a guest case waits for a fault-guest job; a host case without the tools skips
        self.assertEqual(BF.replay_one(dict(self.rec("bb.eio"), sig=sig), tree)["result"], "skip")
        self.assertEqual(BF.replay_one(dict(self.rec("bb.eio"), sig="cd" * 8), tree)["result"], "error")
        with mock.patch.dict(os.environ, {"OG2_TOOLS": ""}):
            self.assertEqual(BF.replay_one(self.rec(), tree)["result"], "skip")
        r = BF.replay_one(self.rec(), tree, env=self.env("hook"))
        self.assertEqual(r["result"], "pass", r)                  # the stand-in tools do not fail it
        self.assertIsNone(BF.replay_one(dict(self.rec(), fork=None), tree))
        # rm.WorkHook: the first bb.* host unit of a window carries the committed cases
        hook = RM.WorkHook()
        with mock.patch("og2lib.wt_dir", lambda: tree):
            p = hook(None, {"cls": "fault", "target": "bb.torn"}, 3600)
            self.assertEqual([d["sig"] for d in p["replay_cases"]], [sig])
            self.assertEqual(hook(None, {"cls": "fault", "target": "bb.kill"}, 3600), {})
            self.assertEqual(hook(None, {"cls": "faultguest", "target": "bb.eio"}, 3600), {})

    def test_hostrun_routes_and_jobs(self):
        argv, why = HR.handler_argv({"cls": "fault", "target": "bb.kill"})
        self.assertIsNone(why)
        self.assertIn("from og2lib import bbfault", argv[-1])
        argv, why = HR.handler_argv({"cls": "faultguest", "target": "bb.power-cut"})
        self.assertIn("from og2lib import bbguest", argv[-1])
        argv, why = HR.handler_argv({"cls": "faultguest", "target": "dump.failing-disk"})
        self.assertIn("from og2lib import faultguest", argv[-1])
        self.assertIn("fault", J.BUILT)
        units = J.CATALOG["S4bbb"]
        host = sum(1 for u in units if u["cls"] == "fault")
        guest = sum(J.CLASSES[u["cls"]][2] for u in units if u["cls"] == "faultguest")
        self.assertEqual((host, guest), (6, 8))
        self.assertEqual({u["target"] for u in units}, set(BF.TARGETS + BF.GUEST_TARGETS))

    def test_dispatch_dry_plans_s4b(self):
        rc, out, err = og2test.run_cli(["dispatch", "1", "--dry", "--net", "idle", "--json"])
        self.assertEqual(rc, 0, err)
        js = json.loads(out)["states"]["idle"]["starts"]
        names = {re.sub(r"-\d+$", "", j["job"]) for j in js if j["item"] == "S4bbb"}
        self.assertTrue({"fault-bb.kill", "fault-bb.enospc", "fault-bb.torn"} <= names, names)
        self.assertTrue(any(n.startswith("faultguest-bb.") for n in names), names)


class Guest(BbCase):
    """bbguest.Runner on the fault guest's fake (test_og2_faults.FakeGuest): the boot, the copy, the
    cases on a stand-in env, the end."""

    def setUp(self):
        super().setUp()
        vms = os.path.join(self.tmp, "vms")
        g = os.path.join(vms, "debian13-stack")
        os.makedirs(os.path.join(self.tmp, "store", "objects"))
        for n in ("aaa", "bbb"):
            open(os.path.join(self.tmp, "store", "objects", n), "w").close()
        os.makedirs(g)
        os.symlink(os.path.join(self.tmp, "store", "objects", "aaa"), os.path.join(g, "debian13-stack.qcow2"))
        os.symlink(os.path.join(self.tmp, "store", "objects", "bbb"), os.path.join(g, "debian13-stack-b.qcow2"))
        with open(os.path.join(g, "vm-run-options"), "w") as f:
            f.write("--uefi --disk debian13-stack-b.qcow2\n")
        p = mock.patch.dict(os.environ, {"OG2_VMS": vms, "OG2_WALL_S": "3600"})
        p.start()
        self.addCleanup(p.stop)
        self.keep = os.path.join(self.tmp, "keep")
        os.makedirs(self.keep)

    def fake(self, flakey=True):
        from test_og2_faults import FakeGuest

        class G(FakeGuest):
            def ssh(self_, cmd, stdin=None, timeout=600):
                if cmd.startswith("modprobe"):
                    t = "linear v1\nerror v1\n" + ("flakey v1\n" if flakey else "") + "HAVE mkfs.ext4\nHAVE mkfs.xfs\n"
                    self_.cmds.append((cmd, stdin))
                    return 0, t, ""
                if "cat >" in cmd:
                    self_.cmds.append((cmd, stdin))
                    return 0, "", ""
                return FakeGuest.ssh(self_, cmd, stdin, timeout)

            def scp(self_, src, dst, timeout=300):
                from og2lib import file_sha256
                rel = os.path.relpath(dst, "/root/og2")
                self_.files[rel] = file_sha256(src)
                with open(src, "rb") as f:
                    self_.content[rel] = f.read()
                return 0
        g = G()
        g.content = {}
        return g

    def runner(self, layer, target, tools=None, **params):
        p = dict({"cases_n": 1, "bulk_mib": 1, "watch_s": 0.01, "scratch_bytes": 1 << 20, "seed": 3}, **params)
        job = {"run": "og2-t-c1", "job": f"faultguest-{target}-1", "cls": "faultguest", "target": target,
               "tools": tools or self.tools, "params": p}
        jr = os.path.join(self.ram, "job")
        os.makedirs(jr, exist_ok=True)
        tst = self

        class R(BG.Runner):
            def make_env(self_):
                return tst.env("guest-" + target, tools)
        return R(job, self.keep, jr, og2test.REPO, layer=layer)

    def test_cases_run_and_nothing_is_left(self):
        g = self.fake()
        r = self.runner(g, "bb.eio", tool="restic", ops=["backup"])
        self.assertEqual(r.run(), 0, r.summary.get("harness"))
        self.assertEqual(len(r.summary["bb"]["cases"]), 1)
        self.assertEqual(r.summary["left"], [])
        self.assertTrue(g.quits)
        self.assertIn("/root/og2/bbtool.py", r.summary["copied"])
        self.assertIn("/root/og2/tools/restic", r.summary["copied"])
        self.assertTrue(any("cat >/root/og2/key" in c for c, _ in g.cmds))

    def test_no_flakey_drops_the_flaky_cases(self):
        g = self.fake(flakey=False)
        r = self.runner(g, "bb.flaky-drops")
        self.assertEqual(r.run(), 0, r.summary.get("harness"))
        self.assertIn("dm-flakey", r.summary["bb"]["dropped"])
        self.assertEqual(r.summary["bb"]["cases"], [])

    def test_a_wrapper_plant_runs_the_guest_copy(self):
        spec = PL.load("s4b-eio-exit3")
        tools = dict(self.tools)
        tools["restic"] = PL.install_wrap(spec, os.path.join(self.tmp, "pk"), self.tools["restic"])
        g = self.fake()
        r = self.runner(g, "bb.eio", tools=tools, tool="restic", ops=["backup"])
        r.job["plant_real"] = {"restic": self.tools["restic"]}
        r.boot()
        try:
            r.copy_in()
        finally:
            r.finish()
        self.assertIn("/root/og2/tools/real-restic", r.summary["copied"])
        w = g.content["tools/restic"].decode()
        self.assertIn("OG2-PLANT", w)
        self.assertIn("/root/og2/tools/real-restic", w)
        self.assertNotIn(self.tools["restic"], w)
        with open(self.tools["restic"], "rb") as f:
            self.assertEqual(g.content["tools/real-restic"], f.read())
        self.assertFalse([f for f in os.listdir(r.ram) if f.startswith("guest-")])

    def test_bad_target_is_harness(self):
        r = self.runner(self.fake(), "bb.kill")
        self.assertEqual(r.run(), 3)


if __name__ == "__main__":
    unittest.main()
