"""S5 (og2lib/layouts.py, OG2-9): case generation, the rule-breaking edits, og2's plan-text checks
and the judge, shrinking, the job over a fake planner (tests/s5fakeplanner.py), the root children
by a fake runner, the class wiring, regress and replay.  No host, no root, no cargo (the real
planner and the plant copies: test_og2_layouts_cargo.py, OG2_CARGO=1)."""

import copy
import json
import os
import random
import unittest
from unittest import mock

import og2test
from og2lib import findings as F, hostrun as H, jobs as J, layouts as L, plansh as PSH, regress as RG, rm as RM
from og2lib import sig as S

FAKE = os.path.join(og2test.HERE, "s5fakeplanner.py")


def rj(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def wj(obj, path):
    with open(path, "w", encoding="utf-8") as f:
        json.dump(obj, f)


class FakeRunner:
    """Commands by rules; the planner runs for real (the fake script); spawn() stands in for sudo."""

    def __init__(self, child=None, sudo=True):
        self.calls, self.child, self.sudo = [], child, sudo

    def cmd(self, argv, cwd=None, env=None, timeout=None):
        self.calls.append(list(argv))
        if argv[:3] == ["sudo", "-n", "true"]:
            return (0, "") if self.sudo else (1, "sudo: a password is required")
        if argv[0] == FAKE:
            import subprocess
            r = subprocess.run(argv, env=dict(os.environ, **(env or {})), capture_output=True, text=True)
            return r.returncode, r.stdout + r.stderr
        return 127, f"{argv[0]}: not faked"

    def spawn(self, argv, keep, timeout):
        self.calls.append(list(argv))
        cmd, ap, op = argv[-3:]
        args = rj(ap)
        res = self.child(cmd, args)
        with open(op, "w") as f:
            json.dump(res, f)
        return 0, ""


class Base(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        p = mock.patch.dict(os.environ, {"OG2_BS2_PLANNER": FAKE, "OG2_LOCAL": os.path.join(self.tmp, "local"),
                                         "FAKE_PLAN_MODE": "clean", "BS2_ROOT": os.path.join(self.tmp, "bs2root")})
        p.start()
        self.addCleanup(p.stop)
        for k in ("FAKE_PANIC", "FAKE_PLAN_CODES", "FAKE_PLAN_LOG"):
            os.environ.pop(k, None)
        self.b = L.bs2()
        self.alp = self.b.sources.dump("alpine324")

    def mode(self, m, **more):
        p = mock.patch.dict(os.environ, dict({"FAKE_PLAN_MODE": m}, **more))
        p.start()
        self.addCleanup(p.stop)

    def judged(self, target, cases, dumps=None):
        prep, bad = L.prepare(self.b, cases, dumps or {"alpine324": self.alp})
        self.assertEqual(bad, [])
        return L.judge_all(self.b, target, prep, os.path.join(self.tmp, "w"), FAKE, FakeRunner())

    def aligned_case(self, sectors=8):
        e = self.b.edits.build(self.alp, "align", {"disk": "vda", "partition": 3, "sectors": sectors})
        return L.og2_case({"source": "alpine324", "seed": 1, "generator": "13", "edits": [e], "load_options": []},
                          "layout.tier0")

    def ext_bs_case(self):
        e = self.b.edits.build(self.alp, "ext4_geometry", {"fs": "vda1", "block_size": 1024})
        return L.og2_case({"source": "alpine324", "seed": 2, "generator": "13", "edits": [e], "load_options": []},
                          "layout.tier0")


class Cases(Base):
    def test_ledger_off_and_bs2lib_read_only(self):
        self.assertEqual(os.environ.get("BS2_NO_LEDGER"), "1")
        from bs2lib import ledger
        self.assertFalse(ledger.recording()[0])

    def test_draws_are_seeded_and_og2s(self):
        for t in ("layout.tier0", "layout.plan-only", "layout.outside-rules", "layout.tier1"):
            src = "alpine324" if t != "layout.plan-only" else "bs1-slackware-current"
            d = self.b.sources.dump(src)
            got = [L.draw_case(self.b, t, src, "corpus:x", d, s) for s in range(4)]
            again = [L.draw_case(self.b, t, src, "corpus:x", d, s) for s in range(4)]
            self.assertEqual(got, again, t)
            for c in got:
                if c is None:
                    continue
                self.assertEqual((c["generator"], c["og2"]["target"], c["og2"]["tier"]), ("og2-9", t, L.TARGETS[t]))
                self.assertTrue(c["source"].startswith(src + "@"))
                if t == "layout.outside-rules":
                    self.assertEqual(len(c["breaks"]), 1)
                    self.assertIn("break:" + c["breaks"][0]["op"], L.ops_of(c))

    def test_hash_and_name_cover_the_breaks(self):
        c = L.og2_case({"source": "a@g", "edits": [], "load_options": []}, "layout.outside-rules",
                       [{"op": "sector", "disk": "vda", "size": 520}])
        c2 = L.og2_case(dict(c, breaks=None), "layout.outside-rules", [{"op": "sector", "disk": "vda", "size": 1000}])
        self.assertNotEqual(L.case_hash(c), L.case_hash(c2))
        self.assertTrue(L.name_of(c).startswith("a-"))
        self.assertEqual(L.ops_of(c), ["break:sector"])

    def test_sources(self):
        t0, po = L.tier0_sources(self.b), L.plan_only_sources(self.b)
        self.assertIn("alpine324", t0)
        self.assertIn("freebsd15", t0)                  # bs2's tier-0 families (sources.tier0_only)
        self.assertFalse(set(t0) & set(po))
        self.assertIn("bs1-slackware-current", po)      # a real machine's dump: plan-only

    def test_tier1_ext4_block_size_steer(self):
        c = L.with_ext4_block_size(self.b, {"source": "alpine324", "edits": [], "load_options": []}, self.alp,
                                   random.Random(3))
        self.assertEqual(c["edits"][-1]["op"], "ext4_geometry")
        self.assertNotEqual(c["edits"][-1]["block_size"], 4096)


class Breaks(Base):
    def test_each_break_is_pure_and_breaks_its_rule(self):
        stack = self.b.sources.dump("debian13-stack")
        before = copy.deepcopy(self.alp)
        d = L.BREAKS["sector"].apply(self.b, self.alp, {"op": "sector", "disk": "vda", "size": 520})
        self.assertEqual(self.b.dumpx.disk(d)["logical_sector_size"], 520)
        d = L.BREAKS["name"].apply(self.b, self.alp, {"op": "name", "where": "label", "dev": "vda1", "value": "a'b"})
        self.assertEqual(self.b.dumpx.devices(d)["vda1"]["content"]["label"], "a'b")
        d = L.BREAKS["dupuuid"].apply(self.b, self.alp, {"op": "dupuuid", "from": "vda1", "to": "vda3"})
        dv = self.b.dumpx.devices(d)
        self.assertEqual(dv["vda1"]["content"]["uuid"], dv["vda3"]["content"]["uuid"])
        self.assertEqual(self.alp, before)
        got = L.BREAKS["lvbig"].draw(random.Random(1), self.b, stack, L.base_case("debian13-stack", None, 1))
        self.assertIsNotNone(got)
        br = got[1]
        d = L.BREAKS["lvbig"].apply(self.b, stack, br)
        v = self.b.dumpx.vg(d, br["vg"])
        pes = sum(p["pe_count"] for p in v["physical_volumes"])
        self.assertGreater(self.b.dumpx.lv(v, br["lv"])["size_bytes"], pes * v["extent_size_bytes"])

    def test_nofit_short_by_under_a_mib(self):
        for msize, shrink in ((13 * L.GIB, 2 * L.MIB), (900 * L.GIB, 64 * L.MIB)):
            for k in (4096, 512 * 1024, L.MIB - 4096):
                used, short = L.used_for_short(msize, shrink, k)
                self.assertTrue(k <= short < k + 64, (msize, k, short))
                self.assertEqual(L.fit_need(used, shrink) - (msize - used), short)
        self.assertEqual(L.used_for_short(L.GIB, 10 * L.GIB, 1)[0], 0)   # (short however little it holds)
        n = 0
        for seed in range(40):
            got = L.BREAKS["nofit"].draw(random.Random(seed), self.b, self.alp, L.base_case("alpine324", None, seed))
            if not got:
                continue
            c, br = got
            n += 1
            self.assertEqual(c["load_options"][0], "--fit-largest")
            self.assertEqual(c["edits"][0]["op"], "target_size")
            if br["variant"] == "under-1mib":
                self.assertTrue(0 < br["short_bytes"] < L.MIB)
            d = L.BREAKS["nofit"].apply(self.b, self.alp, br)
            m = [x for x in d["storage"]["mounts"] if x["device"] == br["dev"]][0]
            self.assertEqual(m["used_bytes"], br["used_bytes"])
        self.assertGreater(n, 30)

    def test_draw_break_only(self):
        c, br = L.draw_break(random.Random(2), self.b, self.alp, L.base_case("alpine324", None, 2), only=["dupuuid"])
        self.assertEqual(br["op"], "dupuuid")
        self.assertIsNone(L.draw_break(random.Random(2), self.b, self.alp, L.base_case("alpine324", None, 2),
                                       only=["lvbig"]))      # (alpine324 has no LVM)


class Judge(Base):
    def test_clean_plan_passes_its_checks(self):
        r = self.judged("layout.tier0", [self.aligned_case(), self.ext_bs_case()])
        self.assertEqual({v for v, *_ in r.values()}, {"PASS"})

    def test_unaligned_start_rounded_is_plan_start(self):
        self.mode("round")
        r = self.judged("layout.tier0", [self.aligned_case()])
        (v, chk, why, _), = r.values()
        self.assertEqual((v, chk), ("FINDING", "plan-start"))
        self.assertIn("partition 3 of vda", why)

    def test_dropped_b_is_plan_ext_bs(self):
        self.mode("nob")
        (v, chk, why, _), = self.judged("layout.tier0", [self.ext_bs_case()]).values()
        self.assertEqual((v, chk), ("FINDING", "plan-ext-bs"))

    def test_refusals_by_code(self):
        self.mode("refuse")
        c = self.aligned_case()
        (v, chk, _, _), = self.judged("layout.tier0", [c]).values()
        self.assertEqual((v, chk), ("FINDING", "refused:data_wont_fit"))
        po = dict(L.og2_case(L.base_case("alpine324", None, 1), "layout.plan-only"))
        self.assertEqual(list(self.judged("layout.plan-only", [po]).values())[0][0], "PASS")
        self.mode("refuse", FAKE_PLAN_CODES="other")
        (v, chk, _, _), = self.judged("layout.plan-only", [po]).values()
        self.assertEqual((v, chk), ("FINDING", "uncoded:4"))

    def test_outside_rules_accepted_is_a_finding(self):
        c = L.og2_case(L.base_case("alpine324", None, 1), "layout.outside-rules",
                       [{"op": "sector", "disk": "vda", "size": 520}])
        (v, chk, _, _), = self.judged("layout.outside-rules", [c]).values()
        self.assertEqual((v, chk), ("FINDING", "accepted:sector"))
        lv = L.og2_case(L.base_case("debian13-stack", None, 1), "layout.outside-rules",
                        [L.BREAKS["lvbig"].draw(random.Random(1), self.b, self.b.sources.dump("debian13-stack"),
                                                L.base_case("debian13-stack", None, 1))[1]])
        (v, chk, _, _), = self.judged("layout.outside-rules", [lv],
                                      {"debian13-stack": self.b.sources.dump("debian13-stack")}).values()
        self.assertEqual((v, chk), ("FINDING", "accepted:lvbig"))
        self.mode("refuse")
        self.assertEqual(list(self.judged("layout.outside-rules", [c]).values())[0][0], "PASS")

    def test_ruling_20261220(self):
        self.assertEqual(L.ACCEPTED, ("dupuuid", "name"))
        self.assertEqual(sorted(set(L.BREAKS) - set(L.ACCEPTED)), ["lvbig", "nofit", "sector"])

    def test_nofit_accepted_is_confirmed_by_the_plan(self):
        got = None
        for seed in range(40):
            got = L.BREAKS["nofit"].draw(random.Random(seed), self.b, self.alp, L.base_case("alpine324", None, seed))
            if got and got[1]["dev"] == "vda3" and got[1]["variant"] == "under-1mib":
                break
        c, br = got
        oc = L.og2_case(c, "layout.outside-rules", [br])
        d = L.replay(self.b, oc, self.alp)
        dev = self.b.dumpx.devices(d)[br["dev"]]
        cc = dev["content"]
        size = cc.get("size_bytes") or cc["blocks"] * cc["block_size"]
        uuid = cc["uuid"]
        plan_ok = f"# ---- format ----\nmkfs.xfs -f -m uuid={uuid} -d agsize=1,size={size - br['shrink_model']} /dev/x\n"
        ok, why = L.BREAKS["nofit"].confirm(self.b, br, d, plan_ok)
        self.assertTrue(ok, why)
        plan_small = f"# ---- format ----\nmkfs.xfs -f -m uuid={uuid} -d agsize=1,size={size - 1} /dev/x\n"
        ok, why = L.BREAKS["nofit"].confirm(self.b, br, d, plan_small)
        self.assertFalse(ok)
        self.assertIn("model miss", why)

    def test_problem_codes(self):
        self.assertEqual(L.problem_codes('{"problems": [{"code": "b"}, {"code": "a", "x": {"code": "no"}}]}\nzz'),
                         ["a", "b"])
        self.assertEqual(L.problem_codes('{"format": "bko-holt-error", "exit": 2, "code": "bad_args"}'), ["bad_args"])
        self.assertEqual(L.problem_codes("# text"), [])

    def test_a_panic_is_planned_alone_and_is_a_crash(self):
        cs = [self.aligned_case(s) for s in (8, 16, 24)]
        log = os.path.join(self.tmp, "calls")
        self.mode("clean", FAKE_PANIC=L.name_of(cs[1]), FAKE_PLAN_LOG=log)
        r = self.judged("layout.tier0", cs)
        self.assertEqual([r[L.name_of(c)][0] for c in cs], ["PASS", "CRASH", "PASS"])
        rep = r[L.name_of(cs[1])][2]
        k, f = S.parse(rep)
        self.assertEqual(k, "crash")
        with open(log, encoding="utf-8") as f:
            self.assertEqual(len(f.read().splitlines()), 4)         # the batch, then each alone

    def test_norm_check(self):
        self.assertEqual(L.norm_check("partition 3 of /dev/vdb: 2048 != 4096"), "partition N of DEV: N != N")


class Shrink(Base):
    def test_shrinks_to_the_edit_that_fails(self):
        self.mode("round")
        al = self.aligned_case()["edits"][0]
        ex = self.b.edits.build(self.b.edits.apply(self.alp, [al]), "ext4_geometry", {"fs": "vda1", "block_size": 2048})
        big = L.og2_case({"source": "alpine324", "seed": 5, "generator": "13", "edits": [ex, al],
                          "load_options": []}, "layout.tier0")
        (v, chk, _, _), = self.judged("layout.tier0", [big]).values()
        self.assertEqual(chk, "plan-start")
        small = L.shrink(self.b, big, self.alp, "layout.tier0", chk, os.path.join(self.tmp, "sh"), FAKE, FakeRunner())
        self.assertEqual(L.ops_of(small), ["align"])
        self.assertEqual(small["generator"], "og2-9")


class HostJob(Base):
    def job(self, target, **params):
        j = J.make_job("og2-t-c1", 1, "S5", "S5", J.unit("layout" if target != "layout.tier1" else "rescuer", target,
                                                          **params), 1, "cage", 600)
        keep = os.path.join(self.host_root, "runs", "og2-t-c1", j["job"])
        os.makedirs(keep, exist_ok=True)
        return j, keep

    def rows(self, keep):
        p = os.path.join(keep, "findings.jsonl")
        if not os.path.exists(p):
            return []
        with open(p, encoding="utf-8") as f:
            return [json.loads(x) for x in f]

    def test_tier0_clean_finds_nothing_and_writes_nothing_of_bs2s(self):
        j, keep = self.job("layout.tier0", sources=["alpine324", "arch"], batches=1, count=6)
        self.assertEqual(L.host_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner(sudo=False)), 0)
        self.assertEqual(self.rows(keep), [])
        self.assertFalse(os.path.exists(os.path.join(self.ram, "layouts")))

    def test_tier0_round_finds_and_shrinks(self):
        self.mode("round")
        j, keep = self.job("layout.tier0", sources=["alpine324"], batches=2, count=12, shrinks=2, shrink_budget=30)
        L.host_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner(sudo=False))
        rows = self.rows(keep)
        self.assertTrue(rows)
        for r in rows:
            raw, fields, s = S.of(r)
            self.assertEqual((raw["kind"], fields["tier"], fields["check"]), ("layout", 0, "plan-start"))
            doc = rj(os.path.join(keep, r["input"]))
            self.assertEqual((doc["target"], doc["dump"], doc["case"]["generator"]), ("layout.tier0", "corpus", "og2-9"))
        sigs = [S.of(r)[2] for r in rows]
        self.assertTrue(all(sigs.count(x) <= L.CASES_PER_SIG for x in sigs))
        self.assertIn(["align"], [S.of(r)[1]["ops"] for r in rows])     # a shrunk one

    def test_outside_rules_job(self):
        j, keep = self.job("layout.outside-rules", sources=["alpine324"], batches=1, count=8, breaks=["sector"])
        L.host_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner())
        rows = self.rows(keep)
        self.assertTrue(rows)
        self.assertEqual({S.of(r)[1]["check"] for r in rows}, {"accepted:sector"})
        self.assertEqual({tuple(S.of(r)[1]["ops"]) for r in rows}, {("break:sector",)})

    def test_outside_rules_job_accepted_classes(self):
        # dupuuid and name (accepted, 2026-12-20): a clean plan that gives the dump finds nothing.
        j, keep = self.job("layout.outside-rules", sources=["alpine324"], batches=1, count=8,
                           breaks=["dupuuid", "name"])
        L.host_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner())
        self.assertEqual(self.rows(keep), [])

    @unittest.skipUnless(PSH.find_bash(), "no bash 4 or newer here")
    def test_outside_rules_job_label_exec(self):
        self.mode("labelexec")
        j, keep = self.job("layout.outside-rules", sources=["alpine324"], batches=1, count=12, breaks=["name"])
        L.host_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner())
        checks = {S.of(r)[1]["check"] for r in self.rows(keep)}
        self.assertTrue(checks)
        self.assertTrue(all(c.startswith(("label-exec:", "label-changed:")) for c in checks), checks)
        self.assertTrue(any(c.startswith("label-exec:") for c in checks), checks)

    def test_crash_row(self):
        j, keep = self.job("layout.plan-only", sources=["bs1-slackware-current"], batches=1, count=3)
        self.mode("clean", FAKE_PANIC="bs1-slackware")
        L.host_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner())
        rows = self.rows(keep)
        self.assertTrue(rows)
        self.assertEqual({r["kind"] for r in rows}, {"crash"})
        self.assertEqual(S.of(rows[0])[1]["frames"][0], "holt/src/load/fit.rs::data_fits")

    def test_dry_runs_by_a_root_child(self):
        root = os.environ["BS2_ROOT"]
        sd = os.path.join(root, "sources", "alpine324")
        os.makedirs(os.path.join(sd, "tools", "usr", "bin"))
        with open(os.path.join(sd, "tools", "usr", "bin", "env"), "w") as f:
            f.write("")
        with open(os.path.join(sd, "gen"), "w") as f:
            f.write("gen:abc\n")
        wj(self.alp, os.path.join(sd, "src.json"))
        wj({"gen": "gen:abc", "version": 1}, os.path.join(sd, "tools.json"))
        seen = []

        def child(cmd, args):
            seen.append((cmd, args))
            g = args["groups"][0]
            return {"results": [[n, "FAIL", ["vda1 ext4: load's mke2fs: blocks 1 != 2"]] for n, _, _ in g["cases"]]}
        j, keep = self.job("layout.tier0", sources=["alpine324"], batches=1, count=3)
        L.host_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner(child=child))
        self.assertEqual(seen[0][0], "dry")
        self.assertEqual(seen[0][1]["groups"][0]["tools"], os.path.join(sd, "tools"))
        rows = self.rows(keep)
        self.assertTrue(rows)
        self.assertEqual({S.of(r)[1]["check"] for r in rows}, {"dry:DEV ext4: load's mke2fs: blocks N != N"})
        self.assertEqual(rj(os.path.join(keep, rows[0]["input"]))["dump"], "host:gen:abc")

    def test_root_child_argv(self):
        r = FakeRunner(child=lambda cmd, a: {"ok": 1})
        self.assertEqual(L._root_child(r, self.tmp, {"x": 1}, "dry", 10), {"ok": 1})
        argv = r.calls[-1]
        self.assertEqual(argv[:3], ["sudo", "-n", "/usr/bin/env"])
        for e in ("BS2_NO_LEDGER=1", f"BS2_PORTS={L.OG2_PORTS}", f"BS2_PORT_DIR={L.PORT_DIR}"):
            self.assertIn(e, argv)

    def test_tier1_finds_and_shrinks(self):
        calls = []

        def child(cmd, args):
            calls.append(args["case"])
            bad = any(e["op"] == "ext4_geometry" for e in args["case"]["edits"])
            return {"verdict": "FAIL" if bad else "PASS", "check": "readback_failed" if bad else None,
                    "fails": ["FAIL readback_failed: vda1"] if bad else [], "wall_s": 1}
        t = [0.0]

        def clock():
            t[0] += 1.0
            return t[0]
        j, keep = self.job("layout.tier1", sources=["alpine324"], ext4_bs_p=1.0, no_sudo_check=True, margin_s=0)
        j["wall_s"] = 400
        with mock.patch.dict(os.environ, {"OG2_WALL_S": "400"}):
            L.tier1_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner(child=child), planner=FAKE, holt="/x/bko-holt",
                        clock=clock)
        rows = self.rows(keep)
        t1 = [r for r in rows if S.of(r)[1]["tier"] == 1]
        self.assertTrue(t1)
        self.assertEqual(S.of(t1[0])[1]["check"], "t1:readback_failed")
        self.assertEqual(S.of(t1[0])[1]["ops"], ["ext4_geometry"])          # shrunk to the edit
        self.assertTrue(os.path.isfile(os.path.join(keep, "artifacts", "t1-shrink.case")))

    def test_tier1_refuses_without_sudo(self):
        j, keep = self.job("layout.tier1")
        with self.assertRaises(L.Og2Error):
            L.tier1_job(j, keep, self.ram, og2test.REPO, runner=FakeRunner(sudo=False), planner=FAKE, holt="/x")


@unittest.skipUnless(PSH.find_bash(), "no bash 4 or newer here")
class AcceptedClasses(Base):
    """The user's ruling of 2026-12-20: dupuuid and name are accepted; their exit 0 is held to the dump."""

    def name_case(self, variant, where="label", dev="vda1", source="alpine324"):
        br = {"op": "name", "variant": variant, "where": where, "dev": dev,
              "value": f"og2{L.Name.PIECES[variant]}x"}
        return L.og2_case(L.base_case(source, None, 1), "layout.outside-rules", [br])

    def test_name_given_byte_for_byte_passes(self):
        for v in L.Name.variants:
            (got, chk, why, _), = self.judged("layout.outside-rules", [self.name_case(v)]).values()
            self.assertEqual((got, chk), ("PASS", None), (v, why))
            self.assertIn("byte for byte", why)

    def test_canary_variants(self):
        for v in ("dquote", "squote", "cmdsub", "backquote", "newline"):
            self.assertIn(PSH.CANARY, L.Name.PIECES[v])
        for v in L.Name.variants:
            self.assertLessEqual(len(f"og2{L.Name.PIECES[v]}x".encode("utf-8", "surrogateescape")), 12, v)  # xfs's

    def test_label_text_run_is_label_exec(self):
        self.mode("labelexec")
        got = {v: self.judged("layout.outside-rules", [self.name_case(v)]) for v in ("cmdsub", "backquote", "dquote")}
        for v, r in got.items():
            (verdict, chk, why, _), = r.values()
            self.assertEqual((verdict, chk), ("FINDING", f"label-exec:{v}"), why)
        # In double quotes a ' or a newline is text: given as it is, no run.
        (verdict, chk, _, _), = self.judged("layout.outside-rules", [self.name_case("squote")]).values()
        self.assertEqual(verdict, "PASS")

    def test_label_changed(self):
        self.mode("labelmangle")
        (verdict, chk, why, _), = self.judged("layout.outside-rules", [self.name_case("squote")]).values()
        self.assertEqual((verdict, chk), ("FINDING", "label-changed:squote"))
        self.assertIn("og2_;og2c;_x", why)
        (verdict, _, _, _), = self.judged("layout.outside-rules", [self.name_case("xff")]).values()
        self.assertEqual(verdict, "PASS")                    # (the mangle leaves U+00FF alone)

    def test_gpt_name(self):
        st = self.b.sources.dump("debian13-stack")
        for v in ("dquote", "squote", "cmdsub"):            # dquote: sfdisk --part-label; others: the script
            c = self.name_case(v, where="partlabel", dev="vda2", source="debian13-stack")
            (verdict, chk, why, _), = self.judged("layout.outside-rules", [c], {"debian13-stack": st}).values()
            self.assertEqual((verdict, chk), ("PASS", None), (v, why))
            self.assertIn("byte for byte", why)

    def test_found_reads_changed_and_unseen(self):
        br = {"op": "name", "variant": "squote", "where": "label", "dev": "vda1", "value": "og2'x"}
        d = L.BREAKS["name"].apply(self.b, self.alp, br)
        N = L.BREAKS["name"]
        self.assertEqual(N.found(self.b, br, d, [["mke2fs", "-L", "og2'x", "/dev/vdb1"]], [b""]),
                         (True, True, ["og2'x"]))
        self.assertEqual(N.found(self.b, br, d, [["mke2fs", "-L", "og2x", "/dev/vdb1"]], [b""]),
                         (True, False, ["og2x"]))
        self.assertEqual(N.found(self.b, br, d, [["mke2fs", "-L", "og2'x", "/dev/vdb1"],
                                                 ["e2label", "/dev/vdb1", "-L", "og2"]], [b"", b""])[1], False)
        self.assertEqual(N.found(self.b, br, d, [["mount", "/dev/vdb1", "/mnt"]], [b""])[0], False)
        self.assertEqual(N.found(self.b, br, d, [["mke2fs", "-L", "og2'x", "/dev/vdb3"]], [b""])[0], False)

    def test_no_bash_is_harness(self):
        c = self.name_case("cmdsub")
        with mock.patch.object(PSH, "find_bash", return_value=None):
            (verdict, _, why, _), = self.judged("layout.outside-rules", [c]).values()
        self.assertEqual(verdict, "HARNESS")
        self.assertIn("bash 4", why)

    def test_dupuuid_accepted_held_to_the_dump(self):
        br = {"op": "dupuuid", "from": "vda1", "to": "vda3"}
        c = L.og2_case(L.base_case("alpine324", None, 1), "layout.outside-rules", [br])
        (verdict, chk, why, _), = self.judged("layout.outside-rules", [c]).values()
        self.assertEqual((verdict, chk), ("PASS", None), why)
        d = L.BREAKS["dupuuid"].apply(self.b, self.alp, br)
        u = self.b.dumpx.devices(d)["vda1"]["content"]["uuid"]
        good = (f"# ---- format ----\nmke2fs -F -U {u} -b 4096 /dev/vdb1 1k\n"
                f"mkfs.xfs -f -m crc=1,uuid={u} /dev/vdb3\n")
        self.assertEqual(L.BREAKS["dupuuid"].check(self.b, br, d, good), [])
        bad = good.replace(f"uuid={u}", "uuid=bc000000-0000-4000-8000-0000000000ff")
        got = L.BREAKS["dupuuid"].check(self.b, br, d, bad)
        self.assertEqual([k for k, _ in got], ["plan-uuid"])
        self.assertIn("vda3 xfs", got[0][1])

    def test_dupuuid_plan_checks_take_both(self):
        # Two ext filesystems, one UUID, two block sizes: each mke2fs is held to one of them, no false plan-ext-bs.
        e = self.b.edits.build(self.alp, "ext4_geometry", {"fs": "vda1", "block_size": 1024})
        d = self.b.edits.apply(self.alp, [e])
        u = self.b.dumpx.devices(d)["vda1"]["content"]["uuid"]
        dv = self.b.dumpx.devices(d)
        dv["vda3"]["content"] = dict(dv["vda1"]["content"], block_size=4096)
        case = {"source": "alpine324", "edits": [], "load_options": []}
        text = f"# ---- format ----\nmke2fs -U {u} -b 1024 /dev/vdb1\nmke2fs -U {u} -b 4096 /dev/vdb3\n"
        self.assertEqual([k for k, _ in L.plan_checks(self.b, text, d, {}, case)], [])
        text = f"# ---- format ----\nmke2fs -U {u} -b 2048 /dev/vdb1\n"
        self.assertEqual([k for k, _ in L.plan_checks(self.b, text, d, {}, case)], ["plan-ext-bs"])


@unittest.skipUnless(PSH.find_bash(), "no bash 4 or newer here")
class PlanSh(og2test.Og2Case):
    def test_chunks(self):
        text = ("# ---- format ----\n# vda1: ext4 \"$(og2c)\"\nmke2fs -L 'og2\nog2c\nx' /dev/vdb1\n"
                "sfdisk /dev/vdb <<'EOF'\nlabel: gpt\n/dev/vdb1 : name=\"a'b\"\nEOF\n"
                "a \\\n  b\nfind / | \n sort\necho \"x $(echo ')') y\"\n")
        self.assertEqual(PSH.chunks(text), ["mke2fs -L 'og2\nog2c\nx' /dev/vdb1",
                                            "sfdisk /dev/vdb <<'EOF'\nlabel: gpt\n/dev/vdb1 : name=\"a'b\"\nEOF",
                                            "a \\\n  b", "find / | \n sort", "echo \"x $(echo ')') y\""])

    def test_shell_script(self):
        self.assertEqual(PSH.shell_script(["sh", "-c", "x"]), "x")
        self.assertEqual(PSH.shell_script(["chroot", "/mnt", "/bin/bash", "-o", "pipefail", "-ec", "y"]), "y")
        self.assertIsNone(PSH.shell_script(["mke2fs", "-c", "x"]))

    def test_run_records_and_runs_nothing(self):
        mark = os.path.join(self.tmp, "should-not-exist")
        text = (f"mke2fs -F -L 'og2$(og2c)x' /dev/vdb1\n"
                f"sh -c 'e2label /dev/vdb1 \"og2'\\''x\"; echo hi > {mark}'\n"
                f"echo hi > {mark}\n/usr/bin/touch {mark}\ntouch {mark}\nPATH=/bin touch {mark}\n"
                "sfdisk /dev/vdb <<'EOF'\n/dev/vdb1 : name=\"q\"\nEOF\n")
        r = PSH.run(text, os.path.join(self.tmp, "w"))
        self.assertIsNone(r["error"])
        self.assertEqual(r["canary"], 0)
        self.assertFalse(os.path.exists(mark))
        self.assertFalse(os.path.exists(os.path.join(self.tmp, "w")))
        self.assertIn(["mke2fs", "-F", "-L", "og2$(og2c)x", "/dev/vdb1"], r["calls"])
        self.assertIn(["e2label", "/dev/vdb1", "og2'x"], r["calls"])          # the sh -c script, round 2
        self.assertIn(["touch", mark], r["calls"])                            # recorded, never run
        k = r["calls"].index(["sfdisk", "/dev/vdb"])
        self.assertEqual(r["stdin"][k], b'/dev/vdb1 : name="q"\n')

    def test_canary(self):
        for text in ('e2label /dev/vdb1 "og2$(og2c)x"', "e2label /dev/vdb1 og2`og2c`x",
                     "sh -c 'e2label /dev/vdb1 og2;og2c;x'", "e2label /dev/vdb1 og2\nog2c\nx"):
            r = PSH.run(text, os.path.join(self.tmp, "w"))
            self.assertGreaterEqual(r["canary"], 1, text)

    def test_raw_byte(self):
        r = PSH.run("e2label /dev/vdb1 'og2\udcffx'", os.path.join(self.tmp, "w"))
        self.assertIn(["e2label", "/dev/vdb1", "og2\udcffx"], r["calls"])

    def test_timeout(self):
        r = PSH.run("while og2loop; do :; done\n", os.path.join(self.tmp, "w"), timeout=2)
        self.assertTrue(r["timeout"])
        self.assertEqual(r["canary"], 0)


class Wiring(og2test.Og2Case):
    def test_class_built_and_routed(self):
        self.assertIn("layout", J.BUILT)
        for cls, t in (("layout", "layout.tier0"), ("rescuer", "layout.tier1")):
            j = J.make_job("og2-t-c1", 1, "S5", "S5", J.unit(cls, t), 1, "cage", 600)
            argv, why = H.handler_argv(j)
            self.assertIsNotNone(argv, why)
            self.assertIn("layouts.handler_main", argv[-1])
        j = J.make_job("og2-t-c1", 1, "S4a", "S4a", J.unit("rescuer", "load.power-cut"), 1, "cage", 600)
        argv, _ = H.handler_argv(j)
        self.assertFalse(argv and "layouts" in argv[-1])

    def test_catalog_split(self):
        us = J.CATALOG["S5"]
        sh = {}
        for u in us:
            sh[u["target"]] = sh.get(u["target"], 0) + J.slots_of(u)
        self.assertEqual(sum(v for k, v in sh.items() if k != "layout.tier1") * 14 / 7, 6)
        self.assertEqual(sh["layout.tier1"] * 14 / 7, 8)

    def test_plants(self):
        from og2lib import plants as PL
        for n, (cls, target) in {"s5-unaligned-start": ("layout", "layout.tier0"),
                                 "s5-fit-under-1mib": ("layout", "layout.outside-rules"),
                                 "s5-label-exec": ("layout", "layout.outside-rules"),
                                 "s5-label-changed": ("layout", "layout.outside-rules"),
                                 "s5-ext4-b-dropped": ("rescuer", "layout.tier1")}.items():
            spec = PL.load(n)
            u = PL.unit_of(spec)
            self.assertEqual((u["cls"], u["target"]), (cls, target))
            with open(os.path.join(og2test.OG2_DIR, "plants", n + ".diff")) as f:
                self.assertIn("OG2-PLANT", f.read())


class RegressReplay(Base):
    def add(self, doc, kind="layout", fields=None, target="layout.tier0"):
        raw = {"kind": kind, "fields": fields or {"tier": 0, "check": doc["check"], "ops": L.ops_of(doc["case"])},
               "summary": "x"}
        s = S.make(kind, raw["fields"])
        F.add([F.new_event(s, raw, raw["fields"], {"run": "og2-t-c1", "job": "layout-x", "source": "S5",
                                                    "target": target}, "cage")])
        d = os.path.join(F.sig_dir(s), "input")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "1.case"), "w") as f:
            json.dump(doc, f)
        return s

    def test_regress_then_replay_then_host_rows(self):
        c = self.aligned_case()
        s = self.add({"v": 1, "target": "layout.tier0", "tier": 0, "check": "plan-start", "kind": "layout", "case": c,
                      "dump": "corpus"})
        tree = os.path.join(self.tmp, "tree")
        os.makedirs(tree)
        r = RG.regress(s, tree)
        self.assertEqual((r["case"], r["fixture"]), ("layout", f"testvm/og2/cases/{s}.case"))
        self.assertIn("og2 replay", RG.test_name(r))
        self.mode("round")
        self.assertEqual(RM.replay(RM.select(sigs=[s]), tree)[s]["result"], "fail")
        rows = L.host_replay_rows(tree, base=os.path.join(self.tmp, "local"))
        self.assertEqual([(x["sig"], x["result"]) for x in rows], [(s, "fail")])
        self.mode("clean")                                    # the fix
        self.assertEqual(RM.replay(RM.select(sigs=[s]), tree)[s]["result"], "pass")

    def test_tier1_case_skips_on_the_controller(self):
        c = L.og2_case(self.ext_bs_case(), "layout.tier1")
        s = self.add({"v": 1, "target": "layout.tier1", "tier": 1, "check": "t1:readback_failed", "kind": "layout",
                      "case": c, "dump": "corpus"}, fields={"tier": 1, "check": "t1:readback_failed",
                                                            "ops": ["ext4_geometry"]}, target="layout.tier1")
        self.assertEqual(RM.replay(RM.select(sigs=[s]), os.path.join(self.tmp, "t"))[s]["result"], "skip")

    def test_other_kinds_untouched(self):
        self.assertIsNone(L.kind_of({"kind": "crash", "targets": ["holt.json"]}))
        self.assertEqual(L.kind_of({"kind": "crash", "targets": ["layout.plan-only"]}), "crash")
        self.assertIsNone(L.kind_of({"kind": "layout", "fork": {"tool": "x"}}))
