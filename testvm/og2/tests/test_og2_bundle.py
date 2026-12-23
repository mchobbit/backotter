"""Bundles, regress, replay and the sweep, the replay and minimize host jobs (ottergrind2.md §5.3,
§5.4, §5.6, §15): one file a bundle, at most 8 SIGs, no CK split, no two live bundles on one file,
HANDOFF.md at most 6 KB with every listed path existing, max_bundles order, the sweep marks only
SIGs whose replay passes.  No cargo here: a fake runner stands in for og2-replay and cargo test
(test_og2_regress_cargo.py runs the real ones on plant copies, OG2_CARGO=1)."""

import json
import os
import select
import shutil
import subprocess
import sys
import unittest
from unittest import mock

import og2test
from og2lib import Og2Error, bundle as BU, dedup as D, dispatch as DP, findings as F, jobs as J, lanes as L, regress as RG
from og2lib import fuzz as FZ, layouts as LAY, rm as RM, sig as S

ASAN = "asan-heap-buffer-overflow"
ASAN_LOG = ("==9==ERROR: AddressSanitizer: heap-buffer-overflow on address 0x602 at pc 0x55 bp 0x7f sp 0x7f\n"
            "    #0 0x55 in unescape /w/holt/src/mounts.rs:200:9\n    #1 0x56 in parse_swaps /w/holt/src/mounts.rs:9:1\n")
FUZZ_ONLY = (ASAN, "asan-heap-use-after-free", "leak", "oom", "timeout")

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

    def test_a_fixture_git_has_is_left_as_it_is(self):
        """Smoke 0: `og2 bundle` wrote a later, smaller input over a committed fixture, and its test failed."""
        tree = self.tree()
        s = self.add(crash("unescape", "parse_fstab"), data=b"\x01short")
        rel = f"holt/tests/fixtures/og2/text/{s}.bin"
        self.write(os.path.join("tree", rel), "the committed one")
        git = ["git", "-C", tree, "-c", "user.name=t", "-c", "user.email=t@t"]
        for a in (["init", "-q"], ["add", rel], ["commit", "-qm", "x"]):
            subprocess.run(git + a, check=True, capture_output=True)
        r = RG.regress(s, tree, runner=FakeRunner(), binp="/x/r")
        with open(os.path.join(tree, rel)) as f:
            self.assertEqual(f.read(), "the committed one")
        self.assertTrue(r["fixture_kept"])
        o = self.add(crash("unescape", "parse_swaps"), data=b"\x03new")      # git has none: written, and again
        for _ in range(2):
            RG.regress(o, tree, runner=FakeRunner(), binp="/x/r")
            with open(os.path.join(tree, f"holt/tests/fixtures/og2/text/{o}.bin"), "rb") as f:
                self.assertEqual(f.read(), b"\x03new")
        self.assertNotIn("fixture_kept", RG.record(o))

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

    def test_only_the_fuzz_build_shows_it(self):
        tree = self.tree()
        s = self.add(crash("unescape", "x", cls=ASAN))
        r = FakeRunner({f"{s}.bin": "pass"})
        with mock.patch.object(FZ, "lacks", return_value="no nightly here"):
            res = RG.regress(s, tree, runner=r)
            b = BU.make(1, tree=tree, runner=r)["bundles"][0]
        self.assertEqual((res["test"], res["checked"], res["needs"]), (None, False, "fuzz"))      # no toothless test
        self.assertFalse(os.path.exists(os.path.join(tree, "holt/tests/og2_regress.rs")))
        self.assertIn("(og2-fuzz rerun)", RG.test_name(res))
        with open(b["handoff"]) as f:
            text = f.read()
        self.assertIn("only a fuzz build", text)
        self.assertNotIn("did not fail on the head", text)
        self.assertEqual(BU.check_handoff(b["handoff"]), [])
        with mock.patch.object(FZ, "lacks", return_value=None), \
                mock.patch.object(FZ, "run_input", return_value=("fail", ASAN_LOG)):
            res = RG.regress(s, tree, runner=r)
        self.assertEqual((res["checked"], res["fails"]), (True, True))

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

    def test_a_stable_pass_closes_nothing_only_a_fuzz_build_shows(self):
        tree = self.tree()
        sigs = [self.add(crash("unescape", f"c{i}", cls=c)) for i, c in enumerate(FUZZ_ONLY)]
        p = self.add(crash("unescape", "p"))
        with open(os.path.join(F.sig_dir(p), "min.json"), "w") as f:
            json.dump({"stable": "pass"}, f)                 # a panic, but stable never showed it
        fx = self.add(crash("unescape", "x", cls=ASAN), status="fixed")
        r = FakeRunner({"crash-1": "pass"})
        with mock.patch.object(FZ, "lacks", return_value="no nightly here"):
            res = RM.replay(RM.select(all_=True), tree, runner=r)
            self.assertEqual({x["result"] for x in res.values()}, {"skip"}, res)
            self.assertFalse([c for c in r.calls if c[1] == "run"])       # an OOM's input least of all
            self.assertEqual(RM.fold(res, mark_fixed=res), ([], []))
            from og2lib import collect as C
            os.makedirs(C.run_dir("og2-t-c2"))
            with open(os.path.join(C.run_dir("og2-t-c2"), "findings.tsv"), "w") as f:
                f.write(f"sig\tverdict\n{fx}\tfixed-seen\n")
            self.assertEqual(RM.fixed_seen("og2-t-c2", tree, runner=r), {fx: fx})
        st = F.state()
        self.assertEqual({st[s]["status"] for s in sigs + [p]}, {"open"})
        self.assertEqual(st[fx]["status"], "regressed")       # seen again, not shown gone: in sight
        with mock.patch.object(FZ, "lacks", return_value=None), \
                mock.patch.object(FZ, "run_input", return_value=("fail", ASAN_LOG)):
            res = RM.replay(RM.select(all_=True), tree, runner=r)     # a nightly here: its build says
        self.assertEqual({x["result"] for x in res.values()}, {"fail"})

    def test_another_toolchains_words_close_no_layout_crash(self):
        """The standard library words one panic differently from one Rust to the next."""
        def log(msg, fn):
            return (f"thread 'main' panicked at holt/src/mounts.rs:1:1:\n{msg}\nstack backtrace:\n"
                    f"   1: bko_holt::mounts::{fn}\n             at ./src/mounts.rs:1:1\n")
        rec = {"sig": S.make(*S.parse(log("end byte index 8 is out of bounds for string of length 0", "unescape"))),
               "kind": "crash", "targets": ["layout.tier0"],
               "fields": S.parse(log("end byte index 8 is out of bounds for string of length 0", "unescape"))[1]}
        p = self.write("x.case", {"case": {}, "kind": "crash"})
        for msg, fn, want in (("byte index 8 is out of bounds of ``", "unescape", "fail"), ("boom", "other", "pass")):
            with mock.patch.object(LAY, "case_file", return_value=p), \
                    mock.patch.object(LAY, "replay_doc", return_value={"result": "fail", "tail": log(msg, fn)}):
                self.assertEqual(LAY.replay_one(rec, "/t")["result"], want)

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


class OneCopyAtATime(Store):
    """Two fixers replaying one tree share OG2_LOCAL/copy-KEY: the second waits for the first (smoke 0: it
    removed the copy the first was building in)."""

    def test_the_second_process_waits(self):
        tree, base = self.tree(), os.path.join(self.tmp, "local")
        code = ("import sys, time; sys.path.insert(0, sys.argv[1])\n"
                "from og2lib import local as LC\n"
                "class R:\n"
                "    def cmd(self, argv, **k):\n"
                "        import os; os.makedirs(argv[-1]); return 0, ''\n"
                "LC.copy_of(sys.argv[2], R(), sys.argv[3]); LC.copy_of(sys.argv[2], R(), sys.argv[3])\n"
                "print('has it', flush=True); sys.stdin.readline()\n")
        argv = [sys.executable, "-c", code, og2test.OG2_DIR, tree, base]
        kw = {"stdin": subprocess.PIPE, "stdout": subprocess.PIPE, "stderr": subprocess.PIPE, "text": True}

        def line(f, secs=30):
            self.assertTrue(select.select([f], [], [], secs)[0], "nothing said")
            return f.readline()
        a, b = subprocess.Popen(argv, **kw), None
        self.addCleanup(lambda: [(p.kill(), p.communicate()) for p in (a, b) if p and p.returncode is None])
        self.assertEqual(line(a.stdout), "has it\n")
        b = subprocess.Popen(argv, **kw)
        self.assertIn("waiting", line(b.stderr))
        self.assertEqual(len(os.listdir(base)), 2)                # the copy and its lock: a's is still there
        self.assertIsNone(b.poll())
        a.communicate("\n", timeout=30)
        self.assertEqual(line(b.stdout), "has it\n")
        b.communicate("\n", timeout=30)
        self.assertEqual(b.returncode, 0)

    def test_the_stable_builds_are_lean(self):
        """og2-replay's debug build wrote 1.1 GB a copy, most of it incremental state and full debuginfo."""
        seen = {}

        class R(FakeRunner):
            def cmd(self, argv, cwd=None, env=None, timeout=None):
                if argv[:2] == ["cargo", "build"]:
                    seen.update(env)
                return super().cmd(argv, cwd, env, timeout)
        with mock.patch("og2lib.local.copy_of", lambda t, *a: t):
            RM.LC.replay_bin(self.tree(), R(), self.tmp)
        self.assertEqual((seen["CARGO_INCREMENTAL"], seen["CARGO_PROFILE_DEV_DEBUG"]), ("0", "line-tables-only"))


class NotOfferedAgain(Store):
    """What a fixer can do nothing about stays out of the bundles (smoke 0, before a rerun)."""

    def files(self, out):
        return [(b["file"], b["sigs"]) for b in out["bundles"]]

    def test_a_user_item_is_never_bundled_and_closes_when_fixed(self):
        tree = self.tree()
        s = self.add(crash("unescape", "x"))
        o = self.add(crash("f", "g", file="holt/src/json.rs"), target="holt.json", data=b"[")
        patch = self.write("fix.patch", "diff\n")
        rc, out, err = og2test.run_cli(["user-item", s, "--why", "changes release output", "--patch", patch])
        self.assertEqual(rc, 0, err)
        self.assertEqual(F.state()[s]["status"], "user-item")
        self.assertTrue(os.path.isfile(os.path.join(F.sig_dir(s), "user-item.patch")))
        for c in (1, 2):
            out = BU.make(c, tree=tree, last_cycle=True, runner=FakeRunner(), binp="/x/r")
            self.assertEqual(out["left_out"]["user_items"], [s])
            self.assertNotIn(s, [x for b in out["bundles"] for x in b["sigs"]])
            for b in out["bundles"]:
                BU.mark_done(b["id"])
        rows = D.run([{"host": "cage", "job": {"job": "j", "source": "S1", "target": "holt.text"},
                       "raw": {"kind": "crash", "fields": crash("unescape", "x")}}])[0]
        self.assertEqual((rows[0]["sig"], rows[0]["verdict"]), (s, "seen"))       # and seeing it again changes nothing
        self.assertEqual(F.state()[s]["status"], "user-item")
        res = RM.sweep("holt/src/mounts.rs", tree, runner=FakeRunner({f"{s}.bin": "pass", "crash-1": "pass"}),
                       commit="c0ffee", binp="/x/r")
        self.assertEqual(res["closed"], [s])                      # the user approved it, somebody fixed it
        self.assertEqual(F.state()[o]["status"], "open")
        rc, _, err = og2test.run_cli(["user-item", s, "--why", "x"])
        self.assertEqual(rc, 2)
        self.assertIn("fixed", err)

    def test_reopen(self):
        s = self.add(crash("unescape", "x"), status="user-item")
        self.assertEqual(og2test.run_cli(["user-item", s, "--reopen"])[0], 0)
        self.assertEqual(F.state()[s]["status"], "open")

    def test_fixed_by_an_earlier_commit(self):
        """Its regress test passes on the head: stable showed it when it was minimized, so it is fixed; where
        that was never asked the next window's replay job, in the fuzz build, decides."""
        tree = self.tree()
        a = self.add(crash("unescape", "x"))
        with open(os.path.join(F.sig_dir(a), "min.json"), "w") as f:
            json.dump({"stable": "fail", "verdict": "minimized"}, f)
        b = self.add(crash("f", "g", file="holt/src/json.rs"), target="holt.json", data=b"[")
        c = self.add(crash("h", "i", file="holt/src/json.rs"), target="holt.json", data=b"]")
        r = FakeRunner({f"{a}.bin": "pass", f"og2_{a}": "pass", f"{b}.bin": "pass", f"og2_{b}": "pass"})
        out = BU.make(1, tree=tree, last_cycle=True, runner=r, binp="/x/r", run=None)
        self.assertEqual(self.files(out), [("holt/src/json.rs", [c])])
        self.assertEqual((out["left_out"]["fixed_on_head"], out["left_out"]["replay_pending"]), ([a], [b]))
        self.assertEqual((F.state()[a]["status"], F.state()[b]["status"]), ("fixed", "open"))
        self.assertEqual([x["sigs"] for x in BU.index().values()], [[c]])
        with open(out["bundles"][0]["handoff"]) as f:
            self.assertNotIn(b, f.read())
        wt = os.path.join(self.tmp, "og2-wt")
        RM.stage(wt)
        self.assertEqual(os.listdir(os.path.join(wt, "og2-work", "replay")), [b])
        BU.mark_done(out["bundles"][0]["id"])
        out = BU.make(2, tree=tree, last_cycle=True, runner=r, binp="/x/r")        # not until that job has said
        self.assertEqual(self.files(out), [("holt/src/json.rs", [c])])
        BU.mark_done(out["bundles"][0]["id"])
        from og2lib import collect as C
        for run, res in (("og2-t-c2", "fail"),):
            self.write("replay.jsonl", json.dumps({"sig": b, "kind": "fuzz", "result": res}) + "\n",
                       base=os.path.join(C.run_dir(run), "hosts", "cage", "replay-1"))
            RM.absorb(run)
        out = BU.make(3, tree=tree, last_cycle=True, runner=r, binp="/x/r")        # it fails there: a fixer's
        self.assertEqual(sorted(x for y in out["bundles"] for x in y["sigs"]), sorted([b, c]))

    def test_pending_and_passing_there_is_fixed(self):
        s = self.add(crash("unescape", "x"))
        BU.make(1, tree=self.tree(), last_cycle=True, runner=FakeRunner({f"{s}.bin": "pass", f"og2_{s}": "pass"}),
                binp="/x/r")
        from og2lib import collect as C
        self.write("replay.jsonl", json.dumps({"sig": s, "kind": "fuzz", "result": "pass"}) + "\n",
                   base=os.path.join(C.run_dir("og2-t-c2"), "hosts", "cage", "replay-1"))
        RM.absorb("og2-t-c2")
        self.assertEqual(F.state()[s]["status"], "fixed")

    def test_an_earlier_loops_live_bundles_are_let_go(self):
        """A fixer that died or found nothing to do leaves its bundle live: its file would wait for ever."""
        tree = self.tree()
        s = self.add(crash("unescape", "x"))
        b1 = BU.make(1, tree=tree, last_cycle=True, runner=FakeRunner(), binp="/x/r")["bundles"][0]["id"]
        out = BU.make(1, tree=tree, last_cycle=True, runner=FakeRunner(), binp="/x/r")
        self.assertEqual((out["bundles"], out["left_out"]["in_bundle"]), ([], [s]))
        out = BU.make(1, tree=tree, last_cycle=True, runner=FakeRunner(), binp="/x/r", fresh=True)
        self.assertEqual((out["bundles"][0]["sigs"], out["bundles"][0]["after"]), ([s], None))
        self.assertEqual(BU.index()[b1]["status"], "done")
        self.assertIn("an earlier loop", BU.index()[b1]["note"])
        self.assertEqual(og2test.run_cli(["bundle-done", out["bundles"][0]["id"], "--why", "no fix"])[0], 0)
        self.assertEqual(BU.index()[out["bundles"][0]["id"]]["status"], "done")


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
                if argv[1] == "build":
                    return 0, ""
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
                if argv[1] == "run":
                    return 101, "thread 'main' panicked at holt/src/mounts.rs:1:1:\nanother library's words\n"
                if v == "flaky" and k % 2:
                    return 0, "PASS"
                return 101, out
        keep = os.path.join(self.tmp, "keep")
        rows = RM.host_minimize(tree, keep, os.path.join(self.tmp, "ram"), [s for s, _, _ in sigs], 3600, runner=R(),
                                binp="/x/r", fuzz="/x/og2-fuzz")
        self.assertEqual([r["verdict"] for r in rows], ["minimized", "flaky", "unminimized"])
        self.assertEqual([r["stable"] for r in rows], ["fail"] * 3)       # stable's own words decide nothing
        self.assertEqual(rows[0]["bytes"], 1)
        for r in rows:
            self.assertTrue(os.path.isfile(os.path.join(keep, r["min"])))
        # collected, they fold into the store
        from og2lib import collect as C
        for s, v, _ in sigs:
            self.add(crash("unescape", f"c{[x for x, _, _ in sigs].index(s)}", msg="boom"))
        hd = os.path.join(C.run_dir("og2-t-c1"), "hosts", "cage", "minimize-1")
        shutil.copytree(keep, hd)
        ab = RM.absorb("og2-t-c1")
        self.assertEqual((ab["minimized"], ab["flaky"], ab["unminimized"]), (1, [sigs[1][0]], [sigs[2][0]]))
        self.assertTrue(os.path.isfile(os.path.join(F.sig_dir(sigs[0][0]), "min", f"{sigs[0][0]}.bin")))
        self.assertEqual(RG.input_of(sigs[0][0]), os.path.join(F.sig_dir(sigs[0][0]), "min", f"{sigs[0][0]}.bin"))
        self.assertEqual(F.state()[sigs[1][0]]["status"], "flaky")

    def minimize(self, cls, rerun, kind="crash", stable="pass"):
        """host_minimize's row of one SIG, RERUN(input size, n) the fuzz build's output; the store after absorb."""
        f = {"class": cls, "message": S.parse(ASAN_LOG)[1]["message"] if cls == ASAN else "",
             "frames": ["holt/src/mounts.rs::unescape", "holt/src/mounts.rs::parse_swaps"]}
        s = self.add(f, kind=kind, data=b"x" * 100)
        os.remove(os.path.join(F.sig_dir(s), "min.json"))
        tree = os.path.join(self.tmp, "wt")
        self.assertEqual(RM.stage(tree), [s])
        calls = []

        class R:
            def cmd(self, argv, cwd=None, env=None, timeout=None):
                calls.append(argv[1])
                if argv[1] == "tmin":
                    with open(argv[3] + ".min", "wb") as fh:
                        fh.write(b"x")
                if argv[1] == "rerun":
                    out = rerun(os.path.getsize(argv[3]), calls.count("rerun"))
                    return (1 if out else 0), out
                return (0, "PASS") if argv[1] != "run" or stable == "pass" else (101, "x")
        keep = os.path.join(self.tmp, "og2", "runs", "og2-t-c1", "hosts", "cage", "minimize-1")
        rows = RM.host_minimize(tree, keep, os.path.join(self.tmp, "ram"), [s], 3600, runner=R(), binp="/x/r",
                                fuzz="/x/og2-fuzz")
        RM.absorb("og2-t-c1")
        return s, rows[0], calls

    def test_a_finding_only_the_fuzz_build_shows_is_minimized_in_it(self):
        s, row, calls = self.minimize(ASAN, lambda size, n: ASAN_LOG)
        self.assertEqual((row["verdict"], row["replays"], row["stable"]), ("minimized", 3, None))
        self.assertEqual(calls, ["build"] + ["rerun"] * 3 + ["tmin"] + ["rerun"] * 3)      # and never on stable
        self.assertEqual(row["raw_replays"], 3)
        self.assertEqual(F.state()[s]["status"], "open")

    def test_a_timeouts_stack_may_differ(self):
        n = iter(range(9))
        s, row, _ = self.minimize("timeout", lambda size, k: "==4== ERROR: libFuzzer: timeout after 31 seconds\n"
                                  f"    #5 0x1 in f{next(n)} /w/holt/src/mounts.rs:1:1\n")
        self.assertEqual((row["verdict"], row["replays"]), ("minimized", 3))

    def test_a_crash_stable_passes_is_noted(self):
        log = ("==9==ERROR: AddressSanitizer: stack-overflow on address 0x7 (pc 0x5 bp 0x7 sp 0x7 T0)\n"
               "    #0 0x5 in unescape /w/holt/src/mounts.rs:1:1\n")
        s = S.make(*S.parse(log))
        self.assertFalse(FZ.detected("crash", "asan-stack-overflow"))
        with mock.patch.object(S, "make", lambda *a: s):
            _, row, _ = self.minimize("asan-stack-overflow", lambda size, n: log)
        self.assertEqual((row["verdict"], row["stable"]), ("minimized", "pass"))
        self.assertTrue(RG.fuzz_only(F.state()[s]))

    def test_the_raw_input_failing_3_of_3_is_not_flaky(self):
        s, row, _ = self.minimize(ASAN, lambda size, n: ASAN_LOG if size > 1 or n == 1 else "")
        self.assertEqual((row["verdict"], row["replays"], row["bytes"]), ("unminimized", 3, 100))

    def test_one_that_no_longer_shows_is_not_minimized(self):
        """0/3: flaky where its commit is the one that found it (or nobody knows), fixed since on a later one."""
        s, row, calls = self.minimize(ASAN, lambda size, n: "")
        self.assertEqual((row["verdict"], row["replays"], row["bytes"]), ("flaky", 0, 100))
        self.assertNotIn("tmin", calls)
        self.assertEqual(F.state()[s]["status"], "flaky")
        from og2lib import collect as C
        for found, at, want in (("c1", "c1", "flaky"), ("c0", "c1", "fixed")):
            F.set_status(s, "open")
            self.write("wt.json", {"commit": found}, base=C.run_dir("og2-t-c1"))
            self.write("minimized.jsonl", json.dumps(dict(row, min=None, commit=at)) + "\n",
                       base=os.path.join(C.run_dir("og2-t-c1m1"), "hosts", "cage", "minimize-1"))
            ab = RM.absorb("og2-t-c1m1")
            self.assertEqual(F.state()[s]["status"], want)
            self.assertEqual(ab["gone"], [s] if want == "fixed" else [])

    def test_each_row_is_kept_as_it_comes(self):
        """A job that is stopped (the net went live, a TERM) keeps what it has."""
        tree, keep = os.path.join(self.tmp, "wt"), os.path.join(self.tmp, "keep")
        sigs = ["a" * 16, "b" * 16]
        for s in sigs:
            self.write(f"wt/og2-work/minimize/{s}/meta.json", {"sig": s, "target": "text"})
            self.write(f"wt/og2-work/minimize/{s}/input.bin", "x")

        class R(FakeRunner):
            def cmd(self, argv, cwd=None, env=None, timeout=None):
                if argv[1] == "build" and self.calls:
                    raise KeyboardInterrupt
                self.calls.append(argv)
                return 0, ""
        with self.assertRaises(KeyboardInterrupt):
            RM.host_minimize(tree, keep, os.path.join(self.tmp, "ram"), sigs, 3600, runner=R(), binp="/x/r", fuzz="/x/f")
        with open(os.path.join(keep, "minimized.jsonl")) as f:
            self.assertEqual([json.loads(x)["sig"] for x in f], sigs[:1])

    def window(self, sigs, answer, argv=()):
        """`og2 minimize 1 --run og2-t-c1` in-process: the host's jobs end as soon as they start, ANSWER(sig, run)
        their row's fields (None: no row).  (exit, stdout, the jobs)."""
        jobs = []
        case = self

        class Rem(og2test.FakeRemote):
            def start(self, host, cmd, log):
                import base64
                import re
                j = json.loads(base64.b64decode(re.search(r"printf %s (\S+) \| base64 -d", cmd).group(1)))
                jobs.append(j)
                return 0, "started", ""

            def probe(self, host, run):
                return {"jobs": [{"job": j["job"], "status": "done", "verdict": "PASS", "wall_s": 60} for j in jobs
                                 if j["run"] == run and j["host"] == host]}

            def pull(self, host, src, dst, filters=(), max_size=None):
                run = os.path.basename(src.rstrip("/"))
                for j in jobs:
                    if j["run"] == run and j["host"] == host:
                        rows = [dict(answer(s, run), sig=s) for s in j["params"].get("sigs") or () if answer(s, run)]
                        case.write("minimized.jsonl", "".join(json.dumps(r) + "\n" for r in rows),
                                   base=os.path.join(dst, j["job"]))
                return 0, "", ""
        os.makedirs(os.path.join(self.tmp, "og2-wt", "holt"), exist_ok=True)
        with mock.patch("og2lib.wt.refuse_leaks"), mock.patch("og2lib.remote.Remote", Rem), \
                mock.patch("og2lib.wt.push", return_value={}), mock.patch("og2lib.dispatch.POLL_S", 0.01):
            rc, out, err = og2test.run_cli(["minimize", "1", "--run", "og2-t-c1", "--hosts", "cage,copland", *argv])
        self.assertNotIn("Traceback", err)
        return rc, out + err, [j for j in jobs if j["cls"] != "build"]

    def test_the_minimize_window(self):
        """Criterion 1: every new finding is minimized and replayed 3 times before a fixer starts, or marked."""
        ids = [self.add(crash("unescape", f"c{i}"), data=b"x%d" % i) for i in range(4)]
        for s in ids:
            os.remove(os.path.join(F.sig_dir(s), "min.json"))
        from og2lib import collect as C
        self.write("findings.tsv", "sig\tverdict\n" + "".join(f"{s}\tnew\n" for s in ids), base=C.run_dir("og2-t-c1"))
        rc, out, _ = og2test.run_cli(["findings", "--run", "og2-t-c1"])
        self.assertEqual(rc, 1, out)                              # as smoke 0 left them
        a, b, c, d = ids

        def answer(s, run):
            return {a: {"verdict": "minimized", "replays": 3, "raw_bytes": 9, "bytes": 2},
                    b: {"verdict": "flaky", "replays": 1, "raw_bytes": 9, "bytes": 9},
                    c: {"verdict": "unminimized", "replays": 3, "raw_bytes": 9, "bytes": 9} if run.endswith("m2") else None,
                    }.get(s)
        rc, out, jobs = self.window(ids, answer, ["--last-cycle"])
        self.assertEqual(rc, 0, out)
        self.assertEqual([len(j["params"]["sigs"]) for j in jobs], [1] * 6)        # one a job; c and d twice
        self.assertEqual({j["run"] for j in jobs}, {"og2-t-c1m1", "og2-t-c1m2"})
        self.assertEqual({j["cls"] for j in jobs}, {"minimize"})
        st = F.state()
        self.assertEqual([st[s]["status"] for s in ids], ["open", "flaky", "unminimized", "unminimized"])
        rc, out, _ = og2test.run_cli(["findings", "--run", "og2-t-c1", "--json"])
        rows = {r["sig"]: r for r in json.loads(out)}
        self.assertEqual([rows[s]["ok"] for s in ids], [True, True, True, False])      # d was never replayed: said
        self.assertEqual(rc, 1)
        self.assertEqual((rows[a]["minimized"], rows[a]["replays"], rows[a]["bytes"]), ("minimized", 3, 2))
        rc, out, _ = og2test.run_cli(["findings", "--run", "og2-t-c1"])
        self.assertRegex(out, rf"{a}\s.*minimized 9 -> 2.*3/3")
        self.assertRegex(out, rf"{d}\s.*NO")

    def test_a_user_item_is_minimized_and_stays_the_users(self):
        a, b = (self.add(crash("unescape", x), data=x.encode()) for x in ("x", "y"))
        for s in (a, b):
            os.remove(os.path.join(F.sig_dir(s), "min.json"))
            F.user_item(s, "changes the plan", None, None)
        rc, out, jobs = self.window([a, b], lambda s, run: {"verdict": "unminimized", "replays": 3, "raw_bytes": 9,
                                                            "bytes": 9} if s == a else None, ["--last-cycle"])
        self.assertEqual((rc, len(jobs)), (0, 3), out)
        self.assertEqual([F.state()[s]["status"] for s in (a, b)], ["user-item"] * 2)
        self.assertEqual([r["ok"] for r in RM.verdicts([a, b])], [True, False])

    def test_nothing_to_minimize_starts_nothing(self):
        self.add(crash("unescape", "x"))
        rc, out, jobs = self.window([], lambda *a: None)
        self.assertEqual((rc, jobs), (0, []))
        self.assertIn("nothing to minimize", out)

    def test_one_not_reached_waits_for_the_next_window(self):
        s = self.add(crash("unescape", "x"))
        os.remove(os.path.join(F.sig_dir(s), "min.json"))
        rc, out, jobs = self.window([s], lambda *a: None, ["--passes", "1"])       # not the last cycle
        self.assertEqual((rc, len(jobs), F.state()[s]["status"]), (0, 1, "open"))
        self.assertIn(s, out)

    def test_a_fuzz_build_that_does_not_run_says_nothing(self):
        with self.assertRaises(Og2Error) as cm:
            self.minimize(ASAN, lambda size, n: "error: could not compile `bko-holt`")
        self.assertIn("the fuzz build failed", str(cm.exception))
        s, = F.state()
        self.assertEqual(RM.queue(), [s])                 # no verdict: queued again

    def test_host_replay_runs_the_fuzz_builds_own(self):
        """A sweep leaves an ASan SIG to the replay job, and its pass there closes it; a fixed one that fails
        there is regressed.  A stable pass does neither."""
        tree = self.tree()
        f = dict(crash("unescape", "a", cls=ASAN))
        s, t = self.add(f), self.add(crash("unescape", "b", cls="oom"), status="fixed")
        o = self.add(crash("unescape", "c", cls="leak"))                  # open, no sweep: not its business
        with mock.patch.object(FZ, "lacks", return_value="no nightly here"):
            res = RM.sweep("holt/src/mounts.rs", tree, runner=FakeRunner({"crash-1": "pass"}), commit="c0ffee",
                           binp="/x/r")
        self.assertEqual((res["closed"], res["pending"]), ([], sorted([s, o])))
        self.assertEqual(F.state()[s]["status"], "open")
        os.remove(os.path.join(F.sig_dir(o), "vm-pending.json"))
        wt = os.path.join(self.tmp, "og2-wt")
        RM.stage(wt)
        self.assertEqual(sorted(os.listdir(os.path.join(wt, "og2-work", "replay"))), sorted([s, t]))
        shutil.copytree(os.path.join(wt, "og2-work"), os.path.join(tree, "og2-work"))
        self.write(f"tree/holt/tests/fixtures/og2/text/{t}.bin", "x")

        class R(FakeRunner):
            def cmd(self, argv, cwd=None, env=None, timeout=None):
                if argv[1] == "rerun" and t in argv[3]:
                    return 1, "==3== ERROR: libFuzzer: out-of-memory (malloc(3000000000))\n"
                return super().cmd(argv, cwd, env, timeout)
        keep = os.path.join(self.tmp, "og2", "runs", "og2-t-c2", "hosts", "cage", "replay-1")
        rows = RM.host_replay(tree, keep, runner=R({f"{t}.bin": "pass"}), binp="/x/r", base=self.tmp)
        self.assertEqual({(r["sig"], r["kind"]): r["result"] for r in rows},
                         {(t, "fuzz"): "fail", (s, "fuzz"): "pass"})
        RM.absorb("og2-t-c2")
        st = F.state()
        self.assertEqual((st[s]["status"], st[s]["commit"], st[t]["status"], st[o]["status"]),
                         ("fixed", "c0ffee", "regressed", "open"))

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
