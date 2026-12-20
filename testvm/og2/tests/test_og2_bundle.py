"""Bundles, regress, replay and the sweep, the replay and minimize host jobs (ottergrind2.md §5.3,
§5.4, §5.6, §15): one file a bundle, at most 8 SIGs, no CK split, no two live bundles on one file,
HANDOFF.md at most 6 KB with every listed path existing, max_bundles order, the sweep marks only
SIGs whose replay passes.  No cargo here: a fake runner stands in for og2-replay and cargo test
(test_og2_regress_cargo.py runs the real ones on plant copies, OG2_CARGO=1)."""

import json
import os
import unittest

import og2test
from og2lib import Og2Error, bundle as BU, dispatch as DP, findings as F, jobs as J, lanes as L, regress as RG
from og2lib import rm as RM, sig as S


class FakeRunner:
    """og2-replay run and cargo test, answered from RESULTS: {fixture basename or test name: "pass" |
    "fail"} (default "fail"); every call recorded."""

    def __init__(self, results=None, out=""):
        self.results = results if results is not None else {}
        self.calls = []
        self.out = out

    def cmd(self, argv, cwd=None, env=None, timeout=None):
        self.calls.append(list(argv))
        if argv[0] == "cargo" and argv[1] == "build":
            return 0, ""
        if argv[0] == "cargo" and argv[1] == "test":
            name = argv[argv.index("--exact") + 1] if "--exact" in argv else None
            r = self.results.get(name, "fail")
            if r == "pass":
                return 0, "running 1 test\ntest x ... ok\n\ntest result: ok. 1 passed; 0 failed"
            return 101, (f"running 1 test\ntest {name} ... FAILED\nthread panicked at src/x.rs:1:1:\nboom\n"
                         "\ntest result: FAILED. 0 passed; 1 failed")
        if argv[1] == "run":
            r = self.results.get(os.path.basename(argv[3]), "fail")
            return (0, "PASS") if r == "pass" else (101, self.out or "thread 'main' panicked at src/x.rs:1:1:\nboom\n")
        return 0, ""


def crash(fn, caller, msg="index out of bounds: the len is 3 but the index is 4", cls="panic", file="holt/src/mounts.rs"):
    return {"class": cls, "message": msg, "frames": [f"{file}::{fn}", f"{file}::{caller}"]}


class Store(og2test.Og2Case):
    def add(self, fields, target="holt.text", data=b"\x00/mnt/a\\040", kind="crash", count=1, status=None):
        raw = {"kind": kind, "fields": fields, "summary": f"{kind}: {fields.get('message') or fields.get('oracle')}"}
        s = S.make(kind, fields)
        evs = [F.new_event(s, raw, fields, {"run": "og2-t-c1", "job": "fuzz-x", "source": "S1", "target": target}, "cage")]
        evs += [F.seen_event(s, raw, {"run": "og2-t-c1", "job": "fuzz-x"}, "cage") for _ in range(count - 1)]
        if status:
            evs.append(F.status_event(s, status))
        F.add(evs)
        d = os.path.join(F.sig_dir(s), "input")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "crash-1"), "wb") as f:
            f.write(data)
        with open(os.path.join(F.sig_dir(s), "min.json"), "w") as f:
            f.write("{}")                           # minimized already (no wait for a minimizer)
        return s

    def tree(self):
        t = os.path.join(self.tmp, "tree")
        for p, text in (("holt/src/lib.rs", "pub mod mounts;\n"), ("holt/src/mounts.rs", "pub fn x() {}\n"),
                        ("holt/src/blockdev.rs", "pub(crate) fn parse_udev(_t: &str) {}\n\n#[cfg(test)]\nmod tests {\n}\n"),
                        ("rescue/src/lib.rs", ""), ("rescue/src/app/restore.rs", "fn scan_tail() {}\n"),
                        ("holt/Cargo.toml", "[package]\n"), ("rescue/Cargo.toml", "[package]\n")):
            self.write(os.path.join("tree", p), text)
        return t


class Bundles(Store):
    def test_one_file_a_bundle_at_most_8_no_ck_split(self):
        # mounts.rs: CK A (unescape) x5, CK B (parse_crypttab) x4; blockdev.rs: 1
        a = [self.add(crash("unescape", f"caller{i}")) for i in range(5)]
        b = [self.add(crash("parse_crypttab", f"c{i}", msg=f"m{i}")) for i in range(4)]
        c = self.add(crash("parse_udev", "read_all", file="holt/src/blockdev.rs"))
        out = BU.make(1, do_regress=False)
        bs = out["bundles"]
        files = [x["file"] for x in bs]
        self.assertEqual(sorted(files), ["holt/src/blockdev.rs", "holt/src/mounts.rs", "holt/src/mounts.rs"])
        for x in bs:
            self.assertLessEqual(len(x["sigs"]), 8)
            for ck in x["cks"]:             # every SIG of a CK in this bundle
                members = [s for s in a + b + [c] if F.ck_of(F.state()[s])[0] == ck]
                self.assertTrue(set(members) <= set(x["sigs"]), ck)
        m = [x for x in bs if x["file"] == "holt/src/mounts.rs"]
        self.assertIsNone(m[0]["after"])
        self.assertEqual(m[1]["after"], m[0]["id"])          # the overflow starts after the first commits
        self.assertEqual(BU.index()[m[1]["id"]]["status"], "waiting")
        self.assertEqual(sorted(m[0]["sigs"] + m[1]["sigs"]), sorted(a + b))

    def test_a_ck_over_8_keeps_8_and_the_rest_ride(self):
        sigs = [self.add(crash("unescape", f"caller{i}")) for i in range(11)]
        out = BU.make(1, do_regress=False)
        self.assertEqual(len(out["bundles"]), 1)
        b = out["bundles"][0]
        self.assertEqual(len(b["sigs"]), 8)
        self.assertEqual(sorted(b["sigs"] + b["riders"]), sorted(sigs))

    def test_no_two_live_bundles_on_one_file(self):
        self.add(crash("unescape", "a"))
        b1 = BU.make(1, do_regress=False)["bundles"][0]
        self.add(crash("unescape", "b"))
        b2 = BU.make(2, do_regress=False)["bundles"]
        self.assertEqual(len(b2), 1)
        self.assertEqual(b2[0]["after"], b1["id"])           # waits for the live one
        self.assertEqual(BU.index()[b2[0]["id"]]["status"], "waiting")
        self.assertEqual(BU.make(3, do_regress=False)["bundles"], [])     # nothing twice
        BU.mark_done(b1["id"], "abc")
        self.assertEqual(BU.index()[b2[0]["id"]]["status"], "live")
        live = [v["file"] for v in BU.index().values() if v["status"] == "live"]
        self.assertEqual(len(live), len(set(live)))

    def test_max_bundles_order(self):
        files = [f"holt/src/f{i}.rs" for i in range(5)]
        s_timeout = self.add(crash("a", "b", cls="timeout", msg="", file=files[0]))
        s_panic3 = self.add(crash("a", "b", msg="x", file=files[1]), count=3)
        s_panic1 = self.add(crash("a", "b", msg="y", file=files[2]))
        s_asan = self.add(crash("a", "b", cls="asan-heap-buffer-overflow", msg="z", file=files[3]))
        s_reg = self.add(crash("a", "b", msg="w", file=files[4]), status="regressed")
        out = BU.make(1, max_bundles=2, do_regress=False)
        order = [b["sigs"][0] for b in out["bundles"]]
        self.assertEqual(order, [s_reg, s_asan, s_panic3, s_panic1, s_timeout])
        self.assertEqual([b["deferred"] for b in out["bundles"]], [False, False, True, True, True])
        self.assertEqual(len(out["waiting"]), 3)
        self.assertEqual(sorted(BU.index()), sorted(b["id"] for b in out["bundles"][:2]))
        out2 = BU.make(2, max_bundles=2, last_cycle=True, do_regress=False)       # the last cycle: all start
        self.assertEqual(len(out2["bundles"]), 3)
        self.assertFalse(any(b["deferred"] for b in out2["bundles"]))

    def test_left_out(self):
        fork = {"kind": "fault", "fork": {"tool": "rustic-bko", "version": "1"},
                "fields": {"fault": "kill", "program": "rustic-bko", "operation": "backup", "outcome": "repo-broken"}}
        s = S.make("fault", fork["fields"], fork["fork"])
        F.add([F.new_event(s, fork, fork["fields"], {"run": "r", "job": "j"}, "h")])
        k = self.add(crash("a", "b", msg="known"), status="known")
        w = self.add(crash("a", "b", msg="wait"))
        os.remove(os.path.join(F.sig_dir(w), "min.json"))          # its minimizer is queued
        out = BU.make(1, do_regress=False)
        self.assertEqual(out["bundles"], [])
        self.assertEqual((out["left_out"]["no_ck"], out["left_out"]["quiet"], out["left_out"]["waiting_min"]),
                         ([s], [k], [w]))
        self.assertEqual(len(BU.make(1, do_regress=False, last_cycle=True)["bundles"]), 1)

    def test_handoff_at_most_6k_every_path_there(self):
        tree = self.tree()
        sigs = [self.add(crash("unescape", f"caller_with_a_long_name_{i}" * 3, msg="m " * 140), data=bytes(range(256)) * 4)
                for i in range(8)]
        for s in sigs:
            with open(os.path.join(F.sig_dir(s), "regress.log"), "w") as f:
                f.write("\n".join(f"line {i} " + "x" * 150 for i in range(80)))
        out = BU.make(1, tree=tree, do_check=False, runner=FakeRunner(), binp="/bin/false")
        b = out["bundles"][0]
        self.assertEqual(len(b["sigs"]), 8)
        p = b["handoff"]
        self.assertEqual(BU.check_handoff(p), [])
        self.assertLessEqual(os.path.getsize(p), 6144)
        with open(p) as f:
            text = f.read()
        for s in sigs:
            self.assertIn(f"og2 replay --sig {s}", text)
            self.assertIn(f"store:{s}/input/crash-1", text)
            self.assertIn(f"tree:holt/tests/fixtures/og2/text/{s}.bin", text)
        self.assertIn("tree:holt/tests/og2_regress.rs", text)
        with open(p, "a") as f:
            f.write("input: store:nope/x\n")
        self.assertEqual(BU.check_handoff(p), ["store:nope/x: not there"])

    def test_bundle_runs_regress_first(self):
        tree = self.tree()
        s = self.add(crash("unescape", "parse_mountinfo"), data=b"\x00/mnt/a\\040")
        r = FakeRunner()
        out = BU.make(1, tree=tree, runner=r, binp="/x/og2-replay")
        reg = out["bundles"][0]["regress"][s]
        self.assertTrue(reg["fails"])
        self.assertEqual(reg["test"], f"holt --test og2_regress og2_{s}")
        self.assertTrue(os.path.isfile(os.path.join(tree, "holt", "tests", "og2_regress.rs")))
        self.assertTrue(any(c[:2] == ["cargo", "test"] for c in r.calls))

    def test_cli_json(self):
        self.add(crash("unescape", "a"))
        rc, out, err = og2test.run_cli(["bundle", "4", "--no-regress", "--json", "--max-bundles", "3"])
        self.assertEqual(rc, 0, err)
        o = json.loads(out)
        b = o["bundles"][0]
        for k in ("id", "file", "sigs", "cks", "handoff", "deferred", "after", "riders", "regress"):
            self.assertIn(k, b)
        self.assertEqual(b["id"], "c4-1")
        self.assertTrue(os.path.isabs(b["handoff"]))


class Regress(Store):
    def test_pub_test_and_fixture(self):
        tree = self.tree()
        s = self.add(crash("unescape", "parse_fstab"), data=bytes([1]) + b"/dev/a /mnt/a\\040 ext4\n")
        r = RG.regress(s, tree, runner=FakeRunner(), binp="/x/og2-replay")
        self.assertEqual(r["test"]["where"], "test")
        self.assertEqual(r["arm"], "mounts::parse_fstab")
        self.assertTrue(r["fails"])
        with open(os.path.join(tree, "holt/tests/og2_regress.rs")) as f:
            text = f.read()
        self.assertIn(f"fn og2_{s}()", text)
        self.assertIn("bko_holt::mounts::parse_fstab(&t)", text)
        self.assertIn(f'og2_fixture("text", "{s}")', text)
        RG.regress(s, tree, runner=FakeRunner(), binp="/x/og2-replay")       # again: one test
        with open(os.path.join(tree, "holt/tests/og2_regress.rs")) as f:
            self.assertEqual(f.read().count(f"fn og2_{s}()"), 1)
        self.assertTrue(os.path.isfile(os.path.join(tree, f"holt/tests/fixtures/og2/text/{s}.bin")))
        self.assertEqual(RG.record(s)["results"], {"fixture": "fail", "test": "fail"})

    def test_pub_crate_goes_into_the_module(self):
        tree = self.tree()
        arm = RG.text_arms().index("blockdev::parse_udev*")
        s1 = self.add(crash("parse_udev", "x", file="holt/src/blockdev.rs"), data=bytes([arm]) + b"S:\n")
        s2 = self.add(crash("parse_udev", "y", file="holt/src/blockdev.rs"), data=bytes([arm]) + b"S:\nS:\n")
        for s in (s1, s2):
            r = RG.regress(s, tree, do_check=False)
            self.assertEqual(r["test"], {"where": "lib", "file": "holt/src/blockdev.rs", "fn": f"og2_{s}",
                                         "name": f"blockdev::og2_regress::og2_{s}"})
        with open(os.path.join(tree, "holt/src/blockdev.rs")) as f:
            text = f.read()
        self.assertEqual(text.count("mod og2_regress {"), 1)
        self.assertTrue(text.rstrip().endswith("}"))
        self.assertLess(text.index(f"fn og2_{s1}"), text.index(f"fn og2_{s2}"))
        self.assertIn("crate::blockdev::parse_udev(&t)", text)

    def test_rescue_kinds(self):
        tree = self.tree()
        s = self.add({"oracle": "sanitise", "path": "text.Clean.text", "class": "control", "module": "text"},
                     target="rescue.text_secrets", kind="oracle", data=b"\x40a\x1b]0;t\x07b\n")
        r = RG.regress(s, tree, do_check=False)
        self.assertEqual((r["crate"], r["test"]["file"]), ("rescue", "rescue/tests/og2_regress.rs"))
        self.assertTrue(os.path.isfile(os.path.join(tree, f"rescue/tests/fixtures/og2/text_secrets/{s}.bin")))
        s2 = self.add(crash("scan_tail", "x", file="rescue/src/app/restore.rs"), target="rescue.repo_restore",
                      data=b"\x03\x00{}")
        r2 = RG.regress(s2, tree, do_check=False)
        self.assertEqual(r2["test"]["name"], f"app::restore::og2_regress::og2_{s2}")

    def test_fixture_only_and_refusals(self):
        tree = self.tree()
        s = self.add(crash("read_gpt", "read_table", file="holt/src/parttable.rs"), target="holt.parttable")
        r = RG.regress(s, tree, do_check=False)
        self.assertIsNone(r["test"])
        self.assertEqual(RG.test_name(r), f"fixture holt/tests/fixtures/og2/parttable/{s}.bin (og2-replay)")
        k = self.add(crash("a", "b", msg="k"), status="known")
        with self.assertRaises(Og2Error):
            RG.regress(k, tree, do_check=False)
        g = {"kind": "layout", "fields": {"tier": 0, "check": "readback", "ops": []}}
        sg = S.make("layout", g["fields"])
        F.add([F.new_event(sg, g, g["fields"], {"run": "r", "job": "j", "target": "layout.tier0"}, "h")])
        with self.assertRaises(Og2Error):
            RG.regress(sg, tree, do_check=False)
        from og2lib import plants as PL
        store = PL.open_store("prove-t1", ["p"])
        ev = F.new_event("1" * 16, {"kind": "crash", "summary": "x"}, crash("a", "b"), {"target": "holt.text"}, "h")
        ev["plant"] = "p"
        F.add([ev], store)
        with self.assertRaises(Og2Error) as cm:     # a plant's test never goes into the checkout (§10)
            RG.regress("1" * 16, None, root=store, do_check=False)
        self.assertIn("plant copy", str(cm.exception))


class Replay(Store):
    def test_sweep_marks_only_sigs_whose_replay_passes(self):
        tree = self.tree()
        a1 = self.add(crash("unescape", "parse_fstab"), data=b"\x01a")
        a2 = self.add(crash("unescape", "parse_swaps"), data=b"\x03b")
        b1 = self.add(crash("parse_crypttab", "x", msg="other"), data=b"\x02c")
        other = self.add(crash("f", "g", file="holt/src/json.rs"), target="holt.json", data=b"[")
        out = BU.make(1, tree=tree, runner=FakeRunner(), binp="/x/r")
        bid = out["bundles"][0]["id"] if out["bundles"][0]["file"] == "holt/src/mounts.rs" else out["bundles"][1]["id"]
        # the fix closes unescape's (a1 the bundle's, a2 too) but not parse_crypttab's
        passing = {f"{a1}.bin": "pass", f"og2_{a1}": "pass", f"{a2}.bin": "pass", f"og2_{a2}": "pass"}
        res = RM.sweep("holt/src/mounts.rs", tree, runner=FakeRunner(passing), commit="c0ffee", bundle=bid,
                       binp="/x/r")
        self.assertEqual(sorted(res["closed"]), sorted([a1, a2]))
        self.assertEqual(res["still_open"], [b1])
        st = F.state()
        self.assertEqual((st[a1]["status"], st[a1]["commit"]), ("fixed", "c0ffee"))
        self.assertIn(st[a1]["fixed_by"], (f"bundle {bid}", "sweep"))
        self.assertEqual(st[b1]["status"], "open")
        self.assertEqual(st[other]["status"], "open")            # not on the file: not replayed
        self.assertEqual(BU.index()[bid]["status"], "done")
        self.assertNotIn(other, res["results"])

    def test_sweep_through_the_stack(self):
        tree = self.tree()
        s = self.add({"class": "panic", "message": "x", "frames": ["holt/src/json.rs::parse",
                                                                    "holt/src/mounts.rs::parse_fstab"]},
                     target="holt.json", data=b"{")
        res = RM.sweep("holt/src/mounts.rs", tree, runner=FakeRunner({"crash-1": "pass"}), binp="/x/r")
        self.assertEqual(res["closed"], [s])
        self.assertEqual(F.state()[s]["fixed_by"], "sweep")

    def test_fixed_and_failing_is_regressed_errors_are_not_marked(self):
        tree = self.tree()
        s = self.add(crash("unescape", "x"), status="fixed")
        e = self.add(crash("unescape", "y"))
        RG.regress(e, tree, do_check=False)
        os.remove(os.path.join(tree, RG.record(e)["fixture"]))
        os.remove(RG.input_of(e))
        res = RM.replay(RM.select(all_=True), tree, runner=FakeRunner(), binp="/x/r")
        self.assertEqual(res[e]["result"], "error")
        _, reg = RM.fold(res)
        self.assertEqual(reg, [s])
        self.assertEqual(F.state()[s]["status"], "regressed")
        self.assertEqual(F.state()[e]["status"], "open")

    def test_fixed_seen(self):
        s = self.add(crash("unescape", "x"), status="fixed")
        t = self.add(crash("unescape", "z"), status="fixed")
        from og2lib import collect as C
        os.makedirs(C.run_dir("og2-t-c2"))
        with open(os.path.join(C.run_dir("og2-t-c2"), "findings.tsv"), "w") as f:
            f.write("sig\tverdict\n" + f"{s}\tfixed-seen\n{t}\tfixed-seen\n")
        out = RM.fixed_seen("og2-t-c2", self.tree(), runner=FakeRunner({"crash-1": "fail"}), binp="/x/r")
        self.assertEqual(out[s], s)
        self.assertEqual(F.state()[s]["status"], "regressed")

    def test_cli_replay_json(self):
        tree = self.tree()
        s = self.add(crash("unescape", "x"))
        from unittest import mock
        with mock.patch("og2lib.local.replay_bin", return_value=("/x/r", tree)), \
                mock.patch("og2lib.local.Runner", lambda *a, **k: FakeRunner({"crash-1": "pass"})):
            rc, out, err = og2test.run_cli(["replay", "--open", "--file", "holt/src/mounts.rs", "--tree", tree,
                                            "--json", "--commit", "abc"])
        self.assertEqual(rc, 0, err)
        o = json.loads(out)
        self.assertEqual((o["closed"], o["commit"]), ([s], "abc"))


class HostJobs(Store):
    def test_dispatch_plans_replay_and_minimize_dry_and_live(self):
        self.assertIn("replay", J.BUILT)
        self.assertIn("minimize", J.BUILT)
        sim = DP.simulate(L.Table(), ["cage", "copland"], {"RM": 10.0}, "og2-dry-c1", 1, 0.0, 36000.0,
                          lambda t: {"cage": False, "copland": False})
        self.assertEqual({j["cls"] for j in sim["starts"]}, {"replay", "minimize"})
        hook = RM.WorkHook(["a" * 16, "b" * 16, "c" * 16, "d" * 16])
        p = DP.Planner(L.Table(), ["cage"], {"RM": 10.0}, "og2-t-c1", 1, 1e9, 36000.0, classes=("replay", "minimize"),
                       work=hook)
        jobs = p.fill(0.0, {"cage": False}, {"cage": []})
        cls = [j["cls"] for j in jobs]
        self.assertEqual(cls.count("replay"), 1)                 # one replay job a window
        mins = [j for j in jobs if j["cls"] == "minimize"]
        self.assertEqual(sorted(s for j in mins for s in j["params"]["sigs"]), ["a" * 16, "b" * 16, "c" * 16, "d" * 16])
        self.assertTrue(all(len(j["params"]["sigs"]) <= 3 for j in mins))
        self.assertEqual(p.fill(100.0, {"cage": False}, {"cage": []}), [])   # nothing more to do

    def test_stage_and_queue(self):
        s = self.add(crash("unescape", "x"))
        os.remove(os.path.join(F.sig_dir(s), "min.json"))
        wt = os.path.join(self.tmp, "og2-wt")
        self.assertEqual(RM.stage(wt), [s])
        with open(os.path.join(wt, "og2-work", "minimize", s, "meta.json")) as f:
            meta = json.load(f)
        self.assertEqual((meta["crate"], meta["target"]), ("holt", "text"))
        hook = RM.WorkHook([s])
        hook("RM", {"cls": "minimize"}, 3600)
        hook2 = RM.WorkHook([s])
        hook2("RM", {"cls": "minimize"}, 3600)
        self.assertEqual(RM.queue(), [])                 # two windows, no result: unminimized
        self.assertEqual(F.state()[s]["status"], "unminimized")

    def test_host_minimize(self):
        tree = os.path.join(self.tmp, "wt")
        sigs = []
        for i, verdict in enumerate(("minimized", "flaky", "unminimized")):
            f = crash("unescape", f"c{i}", msg="boom")
            out = f"thread 'main' panicked at holt/src/mounts.rs:1:1:\nboom\nstack backtrace:\n" \
                  f"   1: bko_holt::mounts::unescape\n             at ./src/mounts.rs:1:1\n" \
                  f"   2: bko_holt::mounts::c{i}\n             at ./src/mounts.rs:2:1\n"
            s = S.make("crash", f)
            sigs.append((s, verdict, out))
            d = os.path.join(tree, "og2-work", "minimize", s)
            os.makedirs(d)
            self.write(os.path.join(d, "meta.json"), {"sig": s, "target": "text"})
            self.write(os.path.join(d, "input.bin"), "x" * 100)

        class R(FakeRunner):
            def __init__(self):
                super().__init__()
                self.n = {}

            def cmd(self, argv, cwd=None, env=None, timeout=None):
                self.calls.append(argv)
                if argv[1] == "tmin":
                    s = os.path.basename(os.path.dirname(argv[3]))
                    v = next(v for x, v, _ in sigs if x == s)
                    if v == "unminimized":
                        return 1, "tmin failed"
                    with open(argv[3] + ".min", "wb") as f:
                        f.write(b"x")
                    return 0, ""
                s = os.path.basename(os.path.dirname(argv[3]))
                v, out = next((v, o) for x, v, o in sigs if x == s)
                k = self.n[s] = self.n.get(s, 0) + 1
                if v == "flaky" and k == 2:
                    return 0, "PASS"
                return 101, out
        keep = os.path.join(self.tmp, "keep")
        rows = RM.host_minimize(tree, keep, os.path.join(self.tmp, "ram"), [s for s, _, _ in sigs], 3600, runner=R(),
                                binp="/x/r", fuzz="/x/og2-fuzz")
        self.assertEqual([r["verdict"] for r in rows], ["minimized", "flaky", "unminimized"])
        self.assertEqual(rows[0]["bytes"], 1)
        for r in rows:
            self.assertTrue(os.path.isfile(os.path.join(keep, r["min"])))
        # collected, they fold into the store
        from og2lib import collect as C
        for s, v, _ in sigs:
            self.add(crash("unescape", f"c{[x for x, _, _ in sigs].index(s)}", msg="boom"))
        hd = os.path.join(C.run_dir("og2-t-c1"), "hosts", "cage", "minimize-1")
        import shutil
        shutil.copytree(keep, hd)
        ab = RM.absorb("og2-t-c1")
        self.assertEqual((ab["minimized"], ab["flaky"], ab["unminimized"]), (1, [sigs[1][0]], [sigs[2][0]]))
        self.assertTrue(os.path.isfile(os.path.join(F.sig_dir(sigs[0][0]), "min", f"{sigs[0][0]}.bin")))
        self.assertEqual(RG.input_of(sigs[0][0]), os.path.join(F.sig_dir(sigs[0][0]), "min", f"{sigs[0][0]}.bin"))
        self.assertEqual(F.state()[sigs[1][0]]["status"], "flaky")

    def test_host_replay(self):
        tree = self.tree()
        sa, sb = "a" * 16, "b" * 16
        for s in (sa, sb):
            self.write(f"tree/holt/tests/fixtures/og2/text/{s}.bin", "x")
        self.write("tree/holt/tests/og2_regress.rs", f"fn og2_{sa}() {{}}\n")

        class R(FakeRunner):
            def cmd(self, argv, cwd=None, env=None, timeout=None):
                self.calls.append(argv)
                if argv[0] == "cargo":
                    return 101, (f"test og2_{sa} ... FAILED\ntest og2_{sb} ... ok\n\ntest result: FAILED. 1 passed; "
                                 "1 failed")
                return super().cmd(argv, cwd, env, timeout)
        keep = os.path.join(self.tmp, "keep")
        os.makedirs(keep)
        rows = RM.host_replay(tree, keep, runner=R({f"{sb}.bin": "pass"}), binp="/x/r", base=self.tmp)
        got = {(r["sig"], r["kind"]): r["result"] for r in rows}
        self.assertEqual(got, {(sa, "fixture"): "fail", (sb, "fixture"): "pass", (sa, "test"): "fail",
                               (sb, "test"): "pass"})
        with open(os.path.join(keep, "replay.jsonl")) as f:
            self.assertEqual(len(f.readlines()), 4)

    def test_hostrun_has_handlers(self):
        from og2lib import hostrun as H
        for c in ("replay", "minimize"):
            argv, why = H.handler_argv({"cls": c})
            self.assertIsNone(why)
            self.assertIn("rm.handler_main", argv[-1])


if __name__ == "__main__":
    unittest.main()
