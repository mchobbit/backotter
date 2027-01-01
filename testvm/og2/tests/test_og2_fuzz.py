"""S1's fuzz job class (og2lib/fuzz.py; ottergrind2.md §4.1, §5.1, §8.5, §17.1): og2-host's handler over
the real fuzz/og2-fuzz and a fake cargo-fuzz/libFuzzer (tests/fakefuzz.py) in a fake overlaid tree,
libFuzzer's output, known panics, the corpus on a host and the controller's index, streams, work hook,
and `og2 dispatch --dry --sources S1`.  No nightly, no host."""

import json
import os
import re
import shutil
import signal
import subprocess
import threading
import time
from unittest import mock

import fakefuzz
import og2test
from og2lib import (Og2Error, dispatch as DP, faultguest as FG, fuzz as FZ, hostrun as H, jobs as J, lanes as L,
                    layouts as LAY, local as LC, plants as PL, read_json, read_jsonl, rm as RM, san as SAN,
                    sha256_hex, short_host, sig as SIG, write_json)

RUN = "og2-t-c1"
OVERLAY = "#[doc(hidden)] pub mod fuzz_api; // OG2-OVERLAY\n"
KNOWN = ("# test known.tsv\n-\tknown\tholt/src/probe/ext.rs\t3\tattempt to multiply with overflow\tD9 KNOWN\n"
         "-\tknown\tholt/src/probe/xfs.rs\t=let x = a * b;\tattempt to multiply\tD9 KNOWN\n"
         "0123456789abcdef\tfork-reported\t-\t-\t-\ta SIG row\n")


class FuzzBase(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        self.tree = os.environ["OG2_WT"]
        self.make_tree(self.tree)
        self.bin = os.path.join(self.tmp, "bin")
        _, self.replay = fakefuzz.install(self.bin)
        self.clog = os.path.join(self.tmp, "cargo.jsonl")
        p = mock.patch.dict(os.environ, {"OG2_CARGO_BIN": self.bin, "OG2_REPLAY_BIN": self.replay,
                                         "FAKE_CARGO_LOG": self.clog, "OG2_CORPUS_MASTER": "chopin",
                                         "OG2_POLL_S": "0.05"})
        p.start()
        self.addCleanup(p.stop)
        os.makedirs(FZ.vendor_dir(self.tree))

    def make_tree(self, t):
        for crate in ("holt", "rescue"):
            self.write(f"{crate}/src/lib.rs", OVERLAY, t)
        self.write("holt/src/probe/xfs.rs", "fn f() {\n    let y = 1;\n    let x = a * b;\n}\n", t)
        fz = os.path.join(t, "testvm", "og2", "fuzz")
        os.makedirs(fz)
        shutil.copy2(os.path.join(og2test.OG2_DIR, "fuzz", "og2-fuzz"), os.path.join(fz, "og2-fuzz"))
        self.write("testvm/og2/fuzz/Cargo.lock", "# a fake lock\nversion = 4\n", t)
        for n in ("json", "parttable", "probe", "lzma", "layout", "script"):
            self.write(f"testvm/og2/fuzz/holt/fuzz_targets/{n}.rs", "// fake\n", t)
        self.write("testvm/og2/fuzz/rescue/fuzz_targets/time.rs", "// fake\n", t)
        self.write("testvm/og2/known.tsv", KNOWN, t)

    def job(self, target, name="j1", wall=600, **params):
        u = J.unit("fuzz", target, **params)
        j = J.make_job(RUN, 1, "S1", "S1", u, 1, "local", wall)
        j["job"] = name
        j["wear_tag"] = J.wear_tag(RUN, name)
        p = os.path.join(self.host_root, "runs", RUN, name, "job.json")
        write_json(p, j)
        return p

    def keep(self, name="j1"):
        return os.path.join(self.host_root, "runs", RUN, name)

    def calls(self):
        return read_jsonl(self.clog)

    def fuzz_json(self, name="j1"):
        return read_json(os.path.join(self.keep(name), "artifacts", "fuzz.json"))


class HandlerFlow(FuzzBase):
    """Whole jobs through hostrun.run_job (the handler as og2-host starts it)."""

    def test_clean_run_passes_and_grows_the_host_corpus(self):
        hc = FZ.corpus_dir("holt.parttable")
        os.makedirs(hc)
        self.write("old-unit", "old", hc)
        res = H.run_job(self.job("holt.parttable"), poll=0.05)
        self.assertEqual(res["verdict"], "PASS", res)
        rec = self.fuzz_json()
        self.assertEqual((rec["cov_init"], rec["cov"], rec["ft"], rec["execs"]), (100, 150, 300, 5000))
        self.assertEqual(rec["new_inputs"], 2)
        self.assertEqual(rec["mode"], "hook")
        self.assertEqual(rec["toolchain"], FZ.NIGHTLY)
        self.assertEqual(len(os.listdir(hc)), 3)
        self.assertEqual(len(os.listdir(os.path.join(self.keep(), "corpus-new"))), 2)
        self.assertEqual(rec["corpus"]["files"], 3)
        calls = self.calls()
        subs = [c["argv"][2] for c in calls]
        self.assertEqual(subs, ["build", "run"])
        b, r = calls
        self.assertEqual(b["argv"][0], f"+{FZ.NIGHTLY}")
        self.assertIn("parttable", b["argv"])
        for c in calls:
            self.assertEqual(c["env"]["CARGO_NET_OFFLINE"], "true")
            self.assertEqual(c["env"]["CARGO_TARGET_DIR"], FZ.warm_dir(FZ.NIGHTLY))
            self.assertEqual(os.path.realpath(c["cwd"]), os.path.realpath(os.path.join(self.tree, "testvm/og2/fuzz")))
        # the live corpus first, then the seeds (read-only), then libFuzzer's flags
        a = r["argv"]
        corpus_args = a[a.index("parttable") + 1:a.index("--")]
        self.assertEqual([os.path.basename(x) for x in corpus_args], ["corpus", "seeds"])
        self.assertTrue(any(x.startswith("-max_total_time=") for x in a))
        self.assertIn("-rss_limit_mb=2048", a)
        self.assertFalse(any(x.startswith("-max_len") for x in a))
        with open(os.path.join(self.tree, "testvm/og2/fuzz/.cargo/config.toml")) as f:
            cfg = f.read()
        self.assertIn(f'directory = "{FZ.vendor_dir(self.tree)}"', cfg)
        self.assertIn('replace-with = "og2-vendor"', cfg)
        self.assertFalse(os.path.exists(J.ram_dir(self.ram, RUN, "j1")))

    def test_crash_is_one_finding_with_its_input(self):
        res = H.run_job(self.job("holt.json"), poll=0.05)
        self.assertEqual((res["verdict"], res["findings"]), ("FAIL", 1), res)
        raws = read_jsonl(os.path.join(self.keep(), "findings.jsonl"))
        raw, fields, s = SIG.of(raws[0])
        self.assertEqual(raw["kind"], "crash")
        self.assertEqual(fields["class"], "panic")
        self.assertEqual(fields["frames"][0], "holt/src/json.rs::parse_value")
        self.assertEqual(raw["rerun"], "crashed")
        self.assertTrue(os.path.isfile(os.path.join(self.keep(), raw["input"])))
        self.assertTrue(raw["input"].startswith("artifacts/fuzz/crash-"))
        self.assertIn("og2-fuzz rerun json", raw["replay"])
        rec = self.fuzz_json()
        self.assertEqual(rec["sigs"], [s])
        self.assertEqual(rec["seeds_dropped"], 1)          # json: a seed over 1 MiB is dropped (§4.1)
        run = next(c for c in self.calls() if c["argv"][2] == "run" and "-max_total_time" in " ".join(c["argv"]))
        self.assertIn("-max_len=1048576", run["argv"])
        self.assertEqual(rec["new_inputs"], 0)

    def test_hook_known_hits_and_weak_kept(self):
        res = H.run_job(self.job("holt.probe"), poll=0.05)
        self.assertEqual(res["verdict"], "PASS", res)
        self.assertEqual(PL.known_hits(self.keep()), 2)
        self.assertTrue(os.path.isfile(os.path.join(self.keep(), "known", "probe-0-aa.bin")))
        rec = self.fuzz_json()
        self.assertEqual(rec["known_hits"], {"rows": 2, "hits": 10})
        self.assertEqual(rec["weak"], 1)
        self.assertTrue(os.path.isfile(os.path.join(self.keep(), "artifacts", "fuzz-weak", "weak.tsv")))

    def test_fork_mode_counts_known_panics_and_dedups_by_sig(self):
        res = H.run_job(self.job("holt.probe", fork=4), poll=0.05)
        self.assertEqual((res["verdict"], res["findings"]), ("FAIL", 1), res)
        raws = read_jsonl(os.path.join(self.keep(), "findings.jsonl"))
        self.assertEqual(raws[0]["count"], 2)
        self.assertEqual(SIG.of(raws[0])[1]["frames"][0], "holt/src/probe/gpt.rs::read_gpt")
        self.assertEqual(PL.known_hits(self.keep()), 1)
        with open(os.path.join(self.keep(), "known-hits.tsv")) as f:
            tsv = f.read()
        self.assertIn("1\tholt/src/probe/ext.rs:3\tattempt to multiply with overflow\tknown/crash-", tsv)
        rec = self.fuzz_json()
        self.assertEqual(rec["ended_by"], {"why": "wall"})  # its crashes do not end it
        self.assertEqual(rec["known_caught"], {"rows": 0, "hits": 0})
        self.assertEqual(rec["mode"], "fork=1")             # capped at the job's one slot
        self.assertEqual((rec["cov"], rec["execs"]), (230, 300))
        run = next(c for c in self.calls() if c["argv"][2] == "run" and "-fork=1" in c["argv"])
        self.assertIn("-ignore_crashes=1", run["argv"])
        reruns = [c for c in self.calls() if c["argv"][2] == "run" and "-max_total_time" not in " ".join(c["argv"])]
        self.assertEqual(len(reruns), 3)

    def test_known_survival_plant_against_what_ended_the_job(self):
        """s1-known-survival's own expect: found when its finding ended the job after the hook's hits, also after
        another finding, which is named too; not when a known panic did, nor when the job ran out its wall
        without it."""
        pdir = os.path.join(self.tmp, "plants")
        os.makedirs(pdir)
        shutil.copy2(os.path.join(og2test.OG2_DIR, "plants", "s1-known-survival.json"), pdir)
        self.write("s1-known-survival.diff", "--- a/holt/src/probe/xfs.rs\n+++ b/holt/src/probe/xfs.rs\n@@ -1,2 +1,3 @@\n"
                   " fn f() {\n+    // OG2-PLANT\n     let y = 1;\n", pdir)
        self.write("holt/Cargo.toml", '[package]\nname = "bko-holt"\nversion = "0.2.6"\n', self.tree)
        self.write("rescue/Cargo.toml", '[package]\nname = "bko-rescue"\nversion = "0.1.0"\n', self.tree)
        gpt = SIG.of({"kind": "crash", "report": fakefuzz.PROBE_PANIC})[2]
        for end, found, ended, why, runs in (("mem-file", True, "proved", None, 1),
                                             ("known", False, "known", "a known panic ended the job", 1),
                                             ("gpt", False, "wall", "0 of 1 finding", 2),
                                             ("gpt-mem-file", True, "proved", None, 2),
                                             ("", False, "wall", "0 of 0 finding", 1)):
            with mock.patch.dict(os.environ, {"FAKE_PROBE": end}):
                out = PL.prove_here("s1-known-survival", f"prove-{end or 'none'}", pdir, src=self.tree, poll=0.05)
            self.assertEqual(out["found"], found, out)
            keep = os.path.join(self.host_root, "runs", f"prove-{end or 'none'}", "prove-s1-known-survival")
            rec = read_json(os.path.join(keep, "artifacts", "fuzz.json"))
            self.assertEqual(rec["ended_by"]["why"], ended)
            self.assertEqual(rec["known_caught"], {"rows": 2, "hits": 10 * runs})
            self.assertEqual(out["others"], [gpt] if "gpt" in end else [])
            self.assertEqual(out["findings"], len(out["others"]) + found)
            if why:
                self.assertIn(why, out["reason"])
            self.assertTrue(out["cleaned"])

    def test_a_known_panic_that_ends_a_hook_job_is_harness(self):
        """The hook missed it: every such job would end at once and pass.  Under -fork it is a hit, not an end."""
        with mock.patch.dict(os.environ, {"FAKE_PROBE": "known"}):
            res = H.run_job(self.job("holt.probe"), poll=0.05)
        self.assertEqual((res["verdict"], res["exit"], res["findings"]), ("HARNESS", 3, 0), res)
        rec = self.fuzz_json()
        self.assertEqual(rec["ended_by"], {"why": "known", "place": "holt/src/probe/ext.rs:3"})
        self.assertIn("a known panic ended the job: holt/src/probe/ext.rs:3", rec["harness"])
        self.assertTrue([n for n in os.listdir(os.path.join(self.keep(), "known")) if n.startswith("crash-")])
        with open(os.path.join(self.keep(), "handler.log")) as f:
            self.assertIn("HARNESS: a known panic ended the job", f.read())

    def test_known_survival_needs_the_hooks_own_hits(self):
        keep = self.keep()
        p = os.path.join(keep, "artifacts", "fuzz.json")
        good = {"known_caught": {"rows": 2, "hits": 9}, "ended_by": {"why": "proved", "sig": "a" * 16}}
        write_json(p, good)
        self.assertEqual(PL.survived_why(keep, 2, {"a" * 16}), [])
        for bad in (dict(good, known_caught={"rows": 1, "hits": 9}), dict(good, ended_by={"why": "stop"}),
                    dict(good, ended_by={"why": "unknown"}), {"known_caught": {"rows": 2}},
                    dict(good, ended_by={"why": "known", "place": "x"}), dict(good, ended_by={"why": "repeat"}),
                    dict(good, ended_by={"why": "proved", "sig": "b" * 16})):
            write_json(p, bad)
            self.assertEqual(len(PL.survived_why(keep, 2, {"a" * 16})), 1, bad)
        os.remove(p)
        self.assertEqual(len(PL.survived_why(keep, 2, set())), 2)

    def test_timeout_and_oom_artifacts(self):
        res = H.run_job(self.job("rescue.time"), poll=0.05)
        self.assertEqual(res["verdict"], "FAIL", res)
        raw = read_jsonl(os.path.join(self.keep(), "findings.jsonl"))[0]
        self.assertEqual((raw["artifact"], SIG.of(raw)[1]["class"]), ("timeout", "timeout"))
        res = H.run_job(self.job("holt.layout", name="j2"), poll=0.05)
        raw = read_jsonl(os.path.join(self.keep("j2"), "findings.jsonl"))[0]
        self.assertEqual((raw["artifact"], SIG.of(raw)[1]["class"]), ("oom", "oom"))

    def test_build_failure_is_harness(self):
        res = H.run_job(self.job("holt.lzma"), poll=0.05)
        self.assertEqual(res["verdict"], "HARNESS")
        self.assertEqual(res["exit"], 3)
        rec = self.fuzz_json()
        self.assertIn("the fuzz build failed", rec["harness"])

    def test_seeds_that_do_not_build_or_run_are_harness(self):
        """Never a job that fuzzes without its seeds: the reason in fuzz.json and handler.log, nothing fuzzed."""
        self.write("og2-replay-bad", "#!/bin/sh\necho 'no corpus here' >&2\nexit 1\n", self.bin)
        bad = os.path.join(self.bin, "og2-replay-bad")
        os.chmod(bad, 0o755)
        rh = os.path.join(self.tmp, "rustup")
        cases = (("run", {"OG2_REPLAY_BIN": bad}, "og2-replay seeds parttable: exit 1: no corpus here"),
                 ("tc", {"OG2_REPLAY_BIN": ""}, f"no Rust {LC.STABLE} toolchain on this host"),
                 ("build", {"OG2_REPLAY_BIN": ""}, "og2-replay did not build"))     # the fake cargo builds none
        for name, env, why in cases:
            if name == "build":
                os.makedirs(os.path.join(rh, "toolchains", f"{LC.STABLE}-x86_64-unknown-linux-gnu"))
            with mock.patch.dict(os.environ, dict(env, RUSTUP_HOME=rh)):
                res = H.run_job(self.job("holt.parttable", name=name), poll=0.05)
            self.assertEqual((res["verdict"], res["exit"]), ("HARNESS", 3), res)
            self.assertIn("no seeds: ", self.fuzz_json(name)["harness"])
            self.assertIn(why, self.fuzz_json(name)["harness"])
            with open(os.path.join(self.keep(name), "handler.log")) as f:
                self.assertIn(why, f.read())
        self.assertFalse([c for c in self.calls() if c["argv"][2:3] == ["run"]])
        last = self.calls()[-1]
        self.assertEqual((last["argv"][0], last["env"]["RUSTUP_TOOLCHAIN"]), ("build", LC.STABLE))

    def test_no_lock_or_no_vendor_is_harness(self):
        shutil.rmtree(FZ.vendor_dir(self.tree))
        res = H.run_job(self.job("holt.parttable"), poll=0.05)
        self.assertEqual(res["verdict"], "HARNESS")
        self.assertIn("no vendored crates", self.fuzz_json()["harness"])
        os.remove(os.path.join(self.tree, "testvm/og2/fuzz/Cargo.lock"))
        H.run_job(self.job("holt.parttable", name="j2"), poll=0.05)
        self.assertIn("Cargo.lock", self.fuzz_json("j2")["harness"])
        self.assertEqual(self.calls(), [])

    def test_handler_is_built(self):
        self.assertIn("fuzz", J.BUILT)
        argv, why = H.handler_argv({"cls": "fuzz"})
        self.assertIsNone(why)
        self.assertIn("fuzz.handler_main()", argv[-1])


class StableToolchain(og2test.Og2Case):
    """§7.2: every stable build of og2's names Rust 1.95.0, whatever the host's default is."""

    def test_the_callers_encoded_flags_dont_beat_ours(self):
        """cargo takes CARGO_ENCODED_RUSTFLAGS, even an empty one, instead of RUSTFLAGS (Rust issue 164297)."""
        show = ["sh", "-c", 'echo "${RUSTFLAGS-none}|${CARGO_ENCODED_RUSTFLAGS-none}"']
        for v in ("", "-Cdebuginfo=1"):
            with mock.patch.dict(os.environ, {"CARGO_ENCODED_RUSTFLAGS": v}):
                self.assertEqual(LC.Runner().cmd(show, env={"RUSTFLAGS": LC.UNROLL_FIX}), (0, LC.UNROLL_FIX + "|none\n"))
                self.assertEqual(LC.Runner().cmd(show, env={"RUSTFLAGS": ""}), (0, "|none\n"))
                self.assertEqual(LC.Runner().cmd(show)[1].split("|")[1], v + "\n")   # (another command keeps it)

    def test_every_stable_build_is_pinned(self):
        tree = os.path.join(self.tmp, "t")
        self.write("holt/src/lib.rs", OVERLAY, tree)
        self.write("rescue/src/lib.rs", OVERLAY, tree)
        self.write("holt/Cargo.toml", "", tree)
        seen, released = [], []

        class Rec:
            def cmd(self, argv, cwd=None, env=None, timeout=None):
                seen.append((argv[:2], (env or {}).get("RUSTUP_TOOLCHAIN")))
                if "--release" in argv:                    # (Rust issue 164297: docs/rust-fault-164297.md)
                    released.append((argv[1], env.get("RUSTFLAGS")))
                return 1, "error"
        r, base = Rec(), os.path.join(self.tmp, "b")
        builds = (lambda: LC.replay_bin(tree, r, base), lambda: LC.cargo_test(tree, "holt", "test", "x", r, base),
                  lambda: RM._suite(tree, "holt", "test", r, base), lambda: LAY.planner_bin(tree, r, base),
                  lambda: LAY.holt_bin(tree, r, base), lambda: FG.plain_holt(tree, {"run": RUN, "job": "j"}, r))
        rh = os.path.join(self.tmp, "rustup home")
        os.makedirs(os.path.join(rh, "toolchains", f"{LC.STABLE}-aarch64-unknown-linux-gnu"))
        with mock.patch.dict(os.environ, {"RUSTUP_HOME": rh, "OG2_BS2_PLANNER": "", "OG2_HOLT": ""}):
            for b in builds:
                n = len(seen)
                try:
                    b()
                except (Og2Error, FG.Harness):
                    pass
                self.assertGreater(len(seen), n)
            self.assertEqual({tc for _, tc in seen}, {LC.STABLE}, seen)
            self.assertEqual({a[0] for a, _ in seen}, {"cargo"})
            self.assertEqual(released, [(w, LC.UNROLL_FIX) for w in ("test", "build", "build")])
            cb = os.path.join(self.tmp, "cb")              # rustup's cargo, not /usr/bin's, which ignores the pin
            self.write("cargo", "", cb)
            with mock.patch.dict(os.environ, {"OG2_CARGO_BIN": cb, "PATH": "/usr/bin"}):
                self.assertEqual(LC.stable_env()["PATH"], cb + os.pathsep + "/usr/bin")
            shutil.rmtree(rh)
            self.assertEqual(LC.stable_env(), {})                          # a controller: its own stable
            with mock.patch.dict(os.environ, {"OG2_JOB": "/x/job.json"}), self.assertRaises(Og2Error):
                LC.stable_env()

    def test_one_version_everywhere(self):
        for rel in ("fuzz/og2-fuzz", "plants/check-local.sh"):
            with open(os.path.join(og2test.OG2_DIR, rel), encoding="utf-8") as f:
                self.assertIn(f"\nstable={LC.STABLE}\n", f.read(), rel)

    def test_og2_fuzz_builds_og2_replay_on_it(self):
        t = os.path.join(self.tmp, "t")
        self.write("holt/src/lib.rs", OVERLAY, t)
        self.write("rescue/src/lib.rs", OVERLAY, t)
        os.makedirs(os.path.join(t, "testvm/og2/targets"))
        fz = os.path.join(t, "testvm/og2/fuzz/og2-fuzz")
        os.makedirs(os.path.dirname(fz))
        shutil.copy2(os.path.join(og2test.OG2_DIR, "fuzz", "og2-fuzz"), fz)
        b = os.path.join(self.tmp, "bin")
        self.write("cargo", "#!/bin/sh\necho \"cargo $1 on ${RUSTUP_TOOLCHAIN:-the default}\" >&2\nexit 1\n", b)
        os.chmod(os.path.join(b, "cargo"), 0o755)
        rh = os.path.join(self.tmp, "rustup")
        env = dict(os.environ, PATH=b + os.pathsep + os.environ["PATH"], RUSTUP_HOME=rh)
        for k in ("RUSTUP_TOOLCHAIN", "OG2_JOB"):
            env.pop(k, None)

        def seeds(**kw):
            r = subprocess.run([fz, "seeds", "json", os.path.join(self.tmp, "sd")], capture_output=True, text=True,
                               env=dict(env, **kw))
            self.assertEqual(r.returncode, 1)
            return r.stderr
        self.assertIn("cargo build on the default", seeds())
        self.assertIn(f"no Rust {LC.STABLE} toolchain on this host", seeds(OG2_JOB="/x"))
        os.makedirs(os.path.join(rh, "toolchains", f"{LC.STABLE}-x"))
        self.assertIn(f"cargo build on {LC.STABLE}", seeds(OG2_JOB="/x"))


class JobDirect(FuzzBase):
    """fuzz.Job in-process: plants, the master's cmin, the wall."""

    def mk(self, target, plant=None, wall=600, **params):
        j = json.loads(json.dumps(read_json(self.job(target, wall=wall, **params))))
        if plant:
            j["plant"] = plant
        keep = self.keep()
        ram = os.path.join(self.tmp, "ramdir")
        os.makedirs(os.path.join(keep, "artifacts"), exist_ok=True)
        os.makedirs(ram, exist_ok=True)
        return FZ.Job(j, keep, ram, self.tree, binp=self.replay)

    def test_plant_job_never_touches_the_host_corpus(self):
        hc = FZ.corpus_dir("holt.parttable")
        os.makedirs(hc)
        self.write("old-unit", "old", hc)
        j = self.mk("holt.parttable", plant="s1-gpt-entry-size")
        self.assertEqual(j.run(), [])
        self.assertEqual(os.listdir(hc), ["old-unit"])
        self.assertFalse(os.path.exists(os.path.join(self.keep(), "corpus-new")))
        self.assertEqual(j.rec["new_inputs"], 2)
        run = next(c for c in self.calls() if c["argv"][2] == "build")
        # a plant's builds are read once: in the job's RAM dir, not 2 GB a canary on the host's SSD (smoke 0)
        self.assertEqual({c["env"]["CARGO_TARGET_DIR"] for c in self.calls() if "CARGO_TARGET_DIR" in c["env"]},
                         {os.path.join(j.ram, "warm", "fuzz")})
        with mock.patch.object(LC, "replay_bin", return_value=(self.replay, self.tree)) as rb:
            j.binp = None
            with mock.patch.dict(os.environ):
                os.environ.pop("OG2_REPLAY_BIN", None)
                j.seeds(os.path.join(self.tmp, "seeds-ram"))
        self.assertEqual(rb.call_args[0][2], os.path.join(j.ram, "warm", "replay-stable"))

    def test_master_cmins_merged_inputs_first(self):
        with mock.patch.dict(os.environ, {"OG2_CORPUS_MASTER": short_host()}):
            hc = FZ.corpus_dir("holt.parttable")
            os.makedirs(hc)
            self.write("u1", "1", hc)
            FZ.touch(FZ.meta_path("holt.parttable", "merged"))
            j = self.mk("holt.parttable")
            j.run()
            subs = [c["argv"][2] for c in self.calls()]
            self.assertEqual(subs[:3], ["build", "cmin", "run"])
            self.assertTrue(j.rec["cmin"]["ok"])
            self.assertIsNone(FZ.master_due("holt.parttable"))
            # not due again until more inputs are merged in
            j2 = self.mk("holt.parttable")
            j2.run()
            self.assertNotIn("cmin", [c["argv"][2] for c in self.calls()[3:]])

    def test_a_stop_keeps_findings_skips_reruns_and_the_merge(self):
        hc = FZ.corpus_dir("holt.json")
        os.makedirs(hc)
        j = self.mk("holt.json")
        real = j.run_once

        def run_once(*a):
            out = real(*a)
            j.stop = True                      # the SIGINT came while the fuzzer ran
            return out
        j.run_once = run_once
        raws = j.run()
        self.assertEqual(len(raws), 1)
        self.assertEqual(raws[0]["rerun"], "not run")
        self.assertEqual(SIG.of(raws[0])[1]["class"], "panic")       # the run's own log as the report
        self.assertTrue(j.rec["stopped"])
        self.assertEqual((j.rec["ended_by"], j.rec["restarts"]), ({"why": "stop"}, 0))
        self.assertEqual(os.listdir(hc), [])

    def test_no_time_left_is_harness(self):
        j = self.mk("holt.parttable", wall=60)
        with self.assertRaises(FZ.Harness):
            j.run()
        self.assertIn("no time to fuzz", j.rec["harness"])

    def test_fork_conf_and_params(self):
        self.assertEqual(FZ.fork_n(self.tree, {}), 0)
        self.write("testvm/og2/fuzz/fork.conf", "# OG2-1: cargo-fuzz builds panic=abort\n2\n", self.tree)
        self.assertEqual(FZ.fork_n(self.tree, {}, slots=1), 1)
        self.assertEqual(FZ.fork_n(self.tree, {}, slots=4), 2)
        self.assertEqual(FZ.fork_n(self.tree, {"fork": 0}, slots=4), 0)
        with self.assertRaises(FZ.Harness):
            FZ.fork_n(self.tree, {"fork": "x"})


class Restarts(FuzzBase):
    """§4.1 "After a finding" (user, 2026-12-22): the job goes on to its wall, one finding per distinct bug."""

    A, B = fakefuzz.panic("parse_a", line=10), fakefuzz.panic("parse_b", line=20)

    def go(self, bugs, name="j1", verdict="FAIL", target="holt.script", **params):
        with mock.patch.dict(os.environ, {"FAKE_BUGS": json.dumps(bugs)}):
            res = H.run_job(self.job(target, name=name, **params), poll=0.05)
        self.assertEqual(res["verdict"], verdict, res)
        return self.fuzz_json(name), read_jsonl(os.path.join(self.keep(name), "findings.jsonl"))

    def direct(self, bugs, run_s=0, fuzz_s=0, wall=3600, prove=None):
        """fuzz.Job in-process, each run lasting RUN_S on its clock, FUZZ_S of it after INITED: the job, run."""
        j = json.loads(json.dumps(read_json(self.job("holt.script", wall=wall))))
        if prove:
            j.update(plant="s1-x", prove=prove)
        ram = os.path.join(self.tmp, "ramdir")
        for d in (os.path.join(self.keep(), "artifacts"), ram):
            os.makedirs(d, exist_ok=True)
        job = FZ.Job(j, self.keep(), ram, self.tree, binp=self.replay)
        clock, real, t = job.clock, job.run_once, [0.0]
        job.clock = lambda: clock() + t[0]

        def run_once(*a):
            r = real(*a)
            t[0] += run_s
            return dict(r, s=run_s, fuzz_s=fuzz_s) if run_s else r
        job.run_once = run_once
        with mock.patch.dict(os.environ, {"FAKE_BUGS": json.dumps(bugs)}):
            job.run()
        return job

    def test_two_bugs_in_one_job(self):
        hc = FZ.corpus_dir("holt.script")
        os.makedirs(hc)
        self.write("a-unit", "a", hc)
        rec, raws = self.go([fakefuzz.bug("a", self.A), fakefuzz.bug("b", self.B)])
        self.assertEqual([SIG.of(r)[1]["frames"][0] for r in raws],
                         ["holt/src/json.rs::parse_a", "holt/src/json.rs::parse_b"])
        self.assertEqual([r.get("count") for r in raws], [9, 5])      # the crash, then the hook's 4 hits a run
        self.assertEqual([r["place"] for r in raws], ["holt/src/a.rs:1:1", "holt/src/b.rs:1:1"])
        self.assertTrue(all(os.path.isfile(os.path.join(self.keep(), r["input"])) for r in raws))
        self.assertEqual((rec["ended_by"], rec["restarts"], len(rec["sigs"])), ({"why": "wall"}, 2, 2))
        self.assertEqual([r["got"].split()[0] for r in rec["runs"]], ["new", "new", "no"])
        for k in ("fuzz_s", "start_s", "rerun_s", "unused_s"):
            self.assertGreaterEqual(rec[k], 0)
        runs = [c["argv"] for c in self.calls() if any(x.startswith("-max_total_time=") for x in c["argv"])]
        self.assertEqual(len({a[a.index("script") + 1] for a in runs}), 1)          # one live corpus, kept

    def test_the_same_bug_the_hook_cannot_survive(self):
        """Every run ends at it: recorded once, its inputs not kept, the job ended early with the reason."""
        rec, raws = self.go([fakefuzz.bug("a", self.A, abort=True)])
        self.assertEqual(len(raws), 1)
        self.assertEqual(rec["ended_by"]["why"], "repeat")
        self.assertEqual(rec["ended_by"]["sig"], SIG.of(raws[0])[2])
        self.assertEqual(raws[0]["count"], rec["restarts"] + 1)
        self.assertLessEqual(rec["restarts"], FZ.BARREN_CAP + 1)
        self.assertGreater(rec["unused_s"], 300)
        self.assertEqual(len(os.listdir(os.path.join(self.keep(), "artifacts", "fuzz"))), 1)
        reruns = [c for c in self.calls() if c["argv"][2] == "run" and "-max_total_time" not in " ".join(c["argv"])]
        self.assertEqual(len(reruns), 1)

    def test_a_repeat_between_long_runs_does_not_end_the_job(self):
        """A crash no hook survives, met only after minutes of fuzzing each time: the job runs to its wall."""
        j = self.direct([fakefuzz.bug("a", self.A, abort=True)], run_s=300, fuzz_s=290)
        self.assertEqual(j.rec["ended_by"], {"why": "wall"})
        self.assertEqual((j.rec["restarts"], j.raws[0]["count"]), (11, 12))
        self.assertAlmostEqual(j.rec["fuzz_s"], 12 * 290, delta=1)
        self.assertAlmostEqual(j.rec["start_s"], 12 * 10, delta=1)

    def test_timeouts_time_is_no_fuzzing(self):
        j = self.direct([fakefuzz.bug("t", fakefuzz.TIMEOUT, abort=True, kind="timeout")], run_s=35, fuzz_s=31)
        self.assertEqual(j.rec["ended_by"]["why"], "repeat")
        self.assertEqual(len(j.raws), 1)

    def test_a_corpus_file_that_crashes_on_every_start(self):
        """It leaves the job's copy (the host's corpus keeps it) and the job goes on; with nothing to remove,
        or no end of such files, the job ends early."""
        hc = FZ.corpus_dir("holt.script")
        os.makedirs(hc)
        self.write("bad", "REPORT:" + self.A, hc)
        rec, raws = self.go([fakefuzz.bug("b", self.B)])
        self.assertEqual(len(raws), 2)
        self.assertEqual((rec["ended_by"], rec["dropped"], rec["restarts"]), ({"why": "wall"}, 1, 2))
        self.assertIn("bad", os.listdir(hc))
        for i in range(60):
            self.write(f"bad{i:02}", "REPORT:" + self.A + f"{i}\n", hc)
        rec, raws = self.go([], name="j2")
        self.assertEqual((rec["ended_by"]["why"], len(raws)), ("repeat", 1))
        self.assertLess(rec["restarts"], 30)

    def test_messages_that_quote_the_input_are_one_place(self):
        """Three messages of one place, then the place itself is survived; a bug elsewhere still comes."""
        bugs = [fakefuzz.bug(f"m{i}", fakefuzz.panic("parse_a", line=10, msg=f"bad name {c}"), site="S")
                for i, c in enumerate("vwxyz")]
        rec, raws = self.go(bugs + [fakefuzz.bug("b", self.B)])
        self.assertEqual(len(raws), FZ.FRESH_CAP + 1)
        self.assertIn("parse_b", raws[-1]["report"])
        self.assertEqual(rec["ended_by"], {"why": "wall"})

    def test_restarts_are_capped(self):
        with mock.patch.object(FZ, "RESTART_CAP", 4):
            j = self.direct([{"endless": True}])
        self.assertEqual((j.rec["ended_by"], j.rec["restarts"], len(j.raws)), ({"why": "restarts"}, 4, 5))

    def test_no_restart_in_the_last_seconds(self):
        j = self.direct([{"endless": True}], run_s=590, fuzz_s=580, wall=1220)
        self.assertEqual((j.rec["ended_by"], j.rec["restarts"], len(j.raws)), ({"why": "wall"}, 1, 2))
        self.assertLess(j.rec["unused_s"], FZ.RESTART_MIN_S)

    def test_a_stop_file_between_restarts(self):
        stop = os.path.join(self.keep(), "stop")
        rec, raws = self.go([fakefuzz.bug("a", self.A), {"touch": stop}, {"endless": True}],
                            verdict="STOPPED")
        self.assertEqual(rec["ended_by"], {"why": "stop"})
        self.assertTrue(rec["stopped"])
        self.assertTrue(raws)                                  # what it had is kept
        self.assertLess(rec["restarts"], 30)

    def test_a_term_to_the_handler_alone_ends_a_later_run(self):
        """In the second run: the handler passes it on to the fuzzer."""
        def term():
            keep = self.keep()
            for _ in range(600):
                if len(read_jsonl(os.path.join(keep, "findings.jsonl"))) and self.runs() == 2:
                    time.sleep(0.5)
                    os.kill(read_json(os.path.join(keep, "state.json"))["child"], signal.SIGTERM)
                    return
                time.sleep(0.05)
        th = threading.Thread(target=term)
        th.start()
        t = time.time()
        rec, raws = self.go([fakefuzz.bug("a", self.A), {"sleep": 60}])
        th.join()
        self.assertLess(time.time() - t, 45)
        self.assertEqual((rec["ended_by"], rec["restarts"], len(raws)), ({"why": "stop"}, 1, 1))

    def runs(self):
        return sum(1 for c in self.calls() if any(x.startswith("-max_total_time=") for x in c["argv"]))

    def test_a_known_panic_after_a_finding_is_still_harness(self):
        """The finding is kept, and collected; the job is HARNESS, its corpus not merged."""
        hc = FZ.corpus_dir("holt.script")
        os.makedirs(hc)
        rec, raws = self.go([fakefuzz.bug("a", self.A), fakefuzz.bug("k", fakefuzz.KNOWN_PANIC)], verdict="HARNESS")
        self.assertEqual((len(raws), rec["ended_by"]["why"], rec["findings"]), (1, "known", 1))
        self.assertIn("1 raw finding kept", read_json(os.path.join(self.keep(), "result.json"))["reason"])
        self.assertNotIn("corpus", rec)

    def test_an_exit_that_says_nothing_after_a_finding_is_harness(self):
        rec, raws = self.go([fakefuzz.bug("a", self.A), {"exit": 101}], verdict="HARNESS")
        self.assertRegex(rec["harness"], r"(?s)exit 101 with no artifact: .*something else")
        self.assertEqual((len(raws), rec["restarts"]), (1, 1))

    def test_a_proof_ends_at_its_finding_only(self):
        want = {"kind": "crash", "frames": ["holt/src/json.rs::parse_b"]}
        bugs = [fakefuzz.bug("a", self.A), fakefuzz.bug("b", self.B), {"endless": True}]
        j = self.direct(bugs, prove=want)
        self.assertEqual((j.rec["ended_by"]["why"], len(j.raws)), ("proved", 2))
        self.assertEqual(j.rec["ended_by"]["sig"], SIG.of(j.raws[1])[2])

    def test_several_findings_of_one_job_downstream(self):
        """collect's index and dedup's SIGs have each of them; absorb the job once, with its restarts."""
        self.go([fakefuzz.bug("a", self.A), fakefuzz.bug("b", self.B)])
        dst = os.path.join(self.root, "runs", RUN, "hosts", "cage", "j1")
        shutil.copytree(self.keep(), dst)
        rc, out, err = og2test.run_cli(["collect", RUN, "--no-pull"])
        self.assertEqual(rc, 0, err)
        rc, out, err = og2test.run_cli(["dedup", RUN])
        self.assertEqual(rc, 0, err)
        new = read_json(os.path.join(self.root, "runs", RUN, "new-sigs.json"))
        self.assertEqual(sum(len(v) for v in new.values()), 2, new)
        row, = FZ.table()
        self.assertEqual((row["jobs"], row["restarts"], row["early"], row["new_sigs"]), (1, 2, 0, 2))
        self.assertIn("fuzz-h", FZ.format_table([row]))


class Parsing(og2test.Og2Case):
    def test_stats_plain(self):
        log = ("INFO: Seed: 123\n#2\tINITED cov: 41 ft: 42 corp: 1/1b exec/s: 0 rss: 30Mb\n"
               "#3\tNEW    cov: 44 ft: 50 corp: 2/2b lim: 4 exec/s: 0 rss: 30Mb L: 1/1 MS: 1 ChangeByte-\n"
               "#262144\tpulse  cov: 60 ft: 90 corp: 9/100b lim: 100 exec/s: 131072 rss: 35Mb\n"
               "#300000\tDONE   cov: 61 ft: 91 corp: 9/100b lim: 100 exec/s: 150000 rss: 36Mb\n"
               "Done 300000 runs in 2 second(s)\nstat::number_of_executed_units: 300001\n"
               "stat::average_exec_per_sec:     150000\nstat::new_units_added:          8\nstat::peak_rss_mb:              36\n")
        st = FZ.parse_stats(log)
        self.assertEqual((st["cov_init"], st["cov"], st["ft"], st["corp"]), (41, 61, 91, 9))
        self.assertEqual((st["execs"], st["exec_s"], st["new_units"], st["rss_mb"], st["done"]),
                         (300001, 150000, 8, 36, True))

    def test_stats_fork_and_empty(self):
        st = FZ.parse_stats("#120: cov: 7 ft: 8 corp: 3 exec/s 40 oom/timeout/crash: 0/0/0 time: 3s job: 1 dft_time: 0\n"
                            "#500: cov: 9 ft: 12 corp: 4 exec/s 41 oom/timeout/crash: 0/0/1 time: 9s job: 2 dft_time: 0\n")
        self.assertEqual((st["cov_init"], st["cov"], st["ft"], st["corp"], st["exec_s"], st["execs"]), (7, 9, 12, 4, 41, 500))
        st = FZ.parse_stats("error: no such command: `fuzz`\n")
        self.assertEqual((st["cov"], st["done"]), (None, False))
        self.assertEqual(FZ.problem("error: no such command: `fuzz`"), "cargo-fuzz is not installed (§7.3 step 2)")

    def test_excerpt_keeps_the_report(self):
        log = "\n".join(f"#{i}\tpulse cov: 1" for i in range(1000)) + "\n" + fakefuzz.PANIC
        ex = FZ.excerpt(log)
        self.assertIn("panicked at", ex)
        self.assertLess(len(ex.splitlines()), 20)
        self.assertEqual(SIG.parse(ex), SIG.parse(fakefuzz.PANIC))

    def test_artifact_listing(self):
        d = os.path.join(self.tmp, "a")
        for n in ("crash-1", "slow-unit-2", "timeout-3", "oom-4", "leak-5", "README", "crashy"):
            self.write(n, "x", d)
        self.assertEqual(sorted(k for k, _ in FZ.artifacts(d)), ["crash", "leak", "oom", "timeout"])

    def test_symbolizer_for_asans_stacks(self):
        b = os.path.join(self.tmp, "b")
        with mock.patch.dict(os.environ, {"PATH": b}):
            os.environ.pop("ASAN_SYMBOLIZER_PATH", None)
            self.assertIsNone(FZ.symbolizer())
            for n in ("addr2line", "llvm-symbolizer-9", "llvm-symbolizer-22", "llvm-symbolizer"):
                self.write(n, "", b)
                os.chmod(os.path.join(b, n), 0o755)
                self.assertEqual(FZ.symbolizer(), os.path.join(b, n))

    def test_split_target(self):
        self.assertEqual(FZ.split_target("holt.json"), ("holt", "json"))
        self.assertEqual(FZ.split_target("rescue/plan_stick"), ("rescue", "plan_stick"))
        self.assertEqual(FZ.split_target("holt.prop_bytes"), ("holt", "prop_bytes"))
        for bad in ("json", "forks.x", "holt.", "holt.a/b"):
            with self.assertRaises(Exception):
                FZ.split_target(bad)


class Known(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        self.tree = os.path.join(self.tmp, "tree")
        self.write("testvm/og2/known.tsv", KNOWN, self.tree)
        self.write("holt/src/probe/xfs.rs", "fn f() {\n    let y = 1;\n    let x = a * b;\n}\n", self.tree)
        self.rows = FZ.known_rows(self.tree)

    def rep(self, place, msg):
        return f"thread '<unnamed>' panicked at {place}:\n{msg}\nnote: run with RUST_BACKTRACE=1\n"

    def test_rows_skip_sig_rows(self):
        self.assertEqual([r["file"] for r in self.rows], ["holt/src/probe/ext.rs", "holt/src/probe/xfs.rs"])

    def test_number_and_text_lines(self):
        m = FZ.known_match(self.rep("/w/og2-wt/holt/src/probe/ext.rs:3:5", "attempt to multiply with overflow"),
                           self.rows, self.tree)
        self.assertEqual(m["place"], "holt/src/probe/ext.rs:3")
        self.assertIsNone(FZ.known_match(self.rep("/w/og2-wt/holt/src/probe/ext.rs:4:5",
                                                  "attempt to multiply with overflow"), self.rows, self.tree))
        m = FZ.known_match(self.rep("src/probe/xfs.rs:3:13", "attempt to multiply with overflow"), self.rows, self.tree)
        self.assertEqual(m["file"], "holt/src/probe/xfs.rs")
        self.assertIsNone(FZ.known_match(self.rep("src/probe/xfs.rs:2:13", "attempt to multiply with overflow"),
                                         self.rows, self.tree))
        self.assertIsNone(FZ.known_match(self.rep("/w/rescue/src/probe/ext.rs:3:5", "attempt to multiply"),
                                         self.rows, self.tree))
        self.assertIsNone(FZ.known_match(self.rep("/w/holt/src/probe/ext.rs:3:5", "index out of bounds"),
                                         self.rows, self.tree))
        self.assertIsNone(FZ.known_match("no panic here", self.rows, self.tree))

    def test_old_panic_format(self):
        r = "thread 'main' panicked at 'attempt to multiply with overflow', holt/src/probe/ext.rs:3:5\n"
        self.assertEqual(FZ.panic_place(r), ("holt/src/probe/ext.rs", 3, "attempt to multiply with overflow"))

    def test_the_repo_rows_read(self):
        rows = FZ.known_rows(og2test.REPO)
        self.assertGreaterEqual(len(rows), 5)          # D9's five KNOWN


class Consistency(og2test.Og2Case):
    def test_nightly_is_one(self):
        self.assertEqual(FZ.NIGHTLY, SAN.NIGHTLY)
        with open(os.path.join(og2test.OG2_DIR, "fuzz", "og2-fuzz")) as f:
            self.assertIn(f"nightly=${{OG2_NIGHTLY:-{FZ.NIGHTLY}}}", f.read())

    def test_max_len_matches_og2_fuzz_and_the_registry(self):
        with open(os.path.join(og2test.OG2_DIR, "fuzz", "og2-fuzz")) as f:
            m = re.search(r"maxlen\(\).*?case \$1 in\s*(.*?)\) echo \"-max_len=(\d+)\"", f.read(), re.S)
        self.assertEqual(sorted(x.strip() for x in m.group(1).split("|")), sorted(FZ.MAX_LEN))
        self.assertEqual({int(m.group(2))}, set(FZ.MAX_LEN.values()))
        with open(os.path.join(og2test.OG2_DIR, "targets", "src", "registry.rs")) as f:
            reg = set(re.findall(r'max_len: Some\(1 << 20\).*?t\("(\w+)"', f.read()))
        self.assertEqual(reg, set(FZ.MAX_LEN))

    def test_every_catalog_fuzz_unit_has_a_wrapper(self):
        for item, us in J.CATALOG.items():
            for u in us:
                if u["cls"] == "fuzz":
                    c, n = FZ.split_target(u["target"])
                    self.assertTrue(os.path.isfile(os.path.join(og2test.OG2_DIR, "fuzz", c, "fuzz_targets", f"{n}.rs")),
                                    f"{item} {u['target']}")

    def test_vendor_dir_matches_og2_fuzz(self):
        t = os.path.join(self.tmp, "t")
        os.makedirs(os.path.join(t, "testvm", "og2", "fuzz"))
        fz = os.path.join(t, "testvm", "og2", "fuzz", "og2-fuzz")
        shutil.copy2(os.path.join(og2test.OG2_DIR, "fuzz", "og2-fuzz"), fz)
        r = subprocess.run([fz, "vendor-dir"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.write("testvm/og2/fuzz/Cargo.lock", "# lock\n", t)
        r = subprocess.run([fz, "vendor-dir"], capture_output=True, text=True)
        self.assertEqual(r.stdout.strip(), FZ.vendor_dir(t))
        self.assertTrue(FZ.vendor_dir(t).startswith(os.path.join(self.host_root, "vendor", "fuzz-")))

    def test_locksha_names_what_is_vendored(self):
        """§7.3: og2-fuzz's awk and fuzz.py agree on the real lock; a holt or rescue version, plant
        copies' (suffix_versions) or a bump, keeps the name; a registry package's change does not."""
        t = os.path.join(self.tmp, "t")
        real = os.path.join(og2test.OG2_DIR, "fuzz")
        fz = os.path.join(t, "testvm", "og2", "fuzz", "og2-fuzz")
        lock = os.path.join(os.path.dirname(fz), "Cargo.lock")
        os.makedirs(os.path.dirname(fz))
        shutil.copy2(os.path.join(real, "og2-fuzz"), fz)
        shutil.copy2(os.path.join(real, "Cargo.lock"), lock)
        for crate in ("holt", "rescue"):
            os.makedirs(os.path.join(t, crate))
            shutil.copy2(os.path.join(og2test.REPO, crate, "Cargo.toml"), os.path.join(t, crate, "Cargo.toml"))
        with open(lock) as f:
            orig = f.read()

        def name(text=None):
            if text is not None:
                with open(lock, "w") as f:
                    f.write(text)
            r = subprocess.run([fz, "vendor-dir"], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stdout.strip()), (0, FZ.vendor_dir(t)), r.stderr)
            return FZ.lock_sha(t)
        want = name()
        self.assertRegex(want, r"\A[0-9a-f]{16}\Z")
        self.assertNotEqual(want, sha256_hex(b"")[:16])                 # the lock's crates were read
        PL.suffix_versions(t)
        with open(lock) as f:
            planted = f.read()
        self.assertIn("+og2plant", planted)
        self.assertEqual(name(), want)
        bumped = re.sub(r'(name = "bko-holt"\nversion = )"[^"]*"', r'\1"99.0.0"', orig)
        self.assertNotEqual(bumped, orig)
        self.assertEqual(name(bumped), want)
        pkgs = orig.split("[[package]]\n")
        self.assertEqual(name("[[package]]\n".join(pkgs[:1] + pkgs[:0:-1])), want)     # any order
        seen = {want}
        for key in ("version", "checksum", "source"):
            m = re.search(r'name = "libfuzzer-sys"\n(?:.*\n)*?' + key + r' = "([^"]*)"', orig)
            changed = name(orig[:m.end(1)] + "0" + orig[m.end(1):])
            self.assertNotIn(changed, seen, key)
            seen.add(changed)
        self.assertNotIn(name(orig + '\n[[package]]\nname = "zz"\nversion = "1.0.0"\nsource = "git+https://x/#1"\n'),
                         seen)

    def test_og2_fuzz_refuses_a_git_tree_and_no_overlay(self):
        fz = os.path.join(og2test.OG2_DIR, "fuzz", "og2-fuzz")
        r = subprocess.run([fz, "build", "json"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 3)
        self.assertIn("not an overlaid copy", r.stderr)

    def test_the_build_job(self):
        """A run's first job on a host: what every fuzz job there would else build, with the memory that takes."""
        self.assertIn("build", J.BUILT)
        argv, why = H.handler_argv({"cls": "build", "target": "build.host"})
        self.assertIsNone(why)
        self.assertIn("build_main", argv[2])
        seen = []

        class R:
            rc = 0

            def cmd(self, argv, cwd=None, env=None, timeout=None):
                seen.append((argv[1:], env))
                return self.rc, "error: could not compile `bko-holt`" if self.rc else ""
        with mock.patch.object(LC, "replay_bin", return_value=("/x", "/t")) as rb:
            FZ.host_build("/t", R())
        self.assertEqual([a for a, _ in seen], [["build", "json"], ["build", "time"]])
        self.assertEqual({e["CARGO_TARGET_DIR"] for _, e in seen}, {FZ.warm_dir()})
        self.assertTrue(rb.call_args[0][2].endswith("/warm/replay-stable"))
        R.rc = 101
        with self.assertRaisesRegex(Og2Error, "the fuzz build failed"):
            FZ.host_build("/t", R())

    def test_minimize_tmin_gets_the_fuzz_env(self):
        tree = os.path.join(self.tmp, "wt")
        d = os.path.join(tree, RM.WORK_DIR, "minimize", "abcdef0123456789")
        self.write("meta.json", {"sig": "abcdef0123456789", "target": "json"}, d)
        self.write("input.bin", "x", d)
        seen = []

        class R:
            def cmd(self, argv, cwd=None, env=None, timeout=None):
                seen.append((argv, env))
                return (1, "") if "tmin" in argv else (0, "")
        keep = os.path.join(self.tmp, "keep")
        RM.host_minimize(tree, keep, os.path.join(self.tmp, "ram"), ["abcdef0123456789"], 3600, runner=R(),
                         binp="/x/og2-replay", fuzz="/x/og2-fuzz")
        self.assertFalse([s for s in seen if "tmin" in s[0]])     # the input does not crash here: no tmin
        with mock.patch.object(FZ, "run_input", return_value=("fail", "")), mock.patch.object(RM, "_shows", return_value=True):
            RM.host_minimize(tree, keep, os.path.join(self.tmp, "ram"), ["abcdef0123456789"], 3600, runner=R(),
                             binp="/x/og2-replay", fuzz="/x/og2-fuzz")
        argv, env = next(s for s in seen if "tmin" in s[0])
        self.assertEqual(env["OG2_NIGHTLY"], FZ.NIGHTLY)
        self.assertEqual(env["CARGO_TARGET_DIR"], FZ.warm_dir())
        self.assertEqual(env["CARGO_NET_OFFLINE"], "true")


class FakePipe(og2test.FakeRemote):
    def __init__(self, rc=0, **k):
        super().__init__(**k)
        self.rc = rc

    def pipe(self, src_host, src_cmd, dst_host, dst_cmd, timeout=1800):
        self.calls.append(("pipe", src_host, src_cmd, dst_host, dst_cmd))
        return self.rc, "" if not self.rc else "boom"


class Controller(og2test.Og2Case):
    def collected(self, run, host, job, target, rec, verdict="PASS", plant=None):
        rd = os.path.join(self.root, "runs", run)
        jd = os.path.join(rd, "hosts", host, job)
        jj = {"job": job, "cls": "fuzz", "target": target, "run": run, "plant": plant}
        write_json(os.path.join(jd, "job.json"), jj)
        write_json(os.path.join(jd, "artifacts", "fuzz.json"), dict(rec, target=target))
        write_json(os.path.join(jd, "result.json"), {"verdict": verdict})
        with open(os.path.join(rd, "results.jsonl"), "a") as f:
            f.write(json.dumps({"host": host, "job": jj, "result": {"verdict": verdict}}) + "\n")

    def test_absorb_index_merge_back_and_refresh(self):
        self.collected(RUN, "cage", "f1", "holt.json", {"cov_init": 10, "cov": 20, "new_inputs": 3, "slot_h": 1.0})
        self.collected(RUN, "chopin", "f2", "holt.json", {"cov_init": 20, "cov": 20, "new_inputs": 1, "slot_h": 1.0,
                                                          "corpus": {"files": 40, "bytes": 4000}})
        self.collected(RUN, "cage", "f3", "holt.lzma", {"cov_init": 5, "cov": 5, "new_inputs": 0, "slot_h": 1.0})
        self.collected(RUN, "cage", "p1", "holt.json", {"cov": 99, "new_inputs": 9}, plant="s1-json-depth")
        out = FZ.absorb(RUN)
        self.assertEqual(out["jobs"], 3)
        self.assertEqual(out["new_inputs"], {"holt.json": 4})
        self.assertEqual(FZ.absorb(RUN)["jobs"], 0)                       # once a job
        ix = FZ.load_index()
        tj = ix["targets"]["holt.json"]
        self.assertEqual((tj["gen"], tj["cov"], tj["slot_h"], tj["corpus"]["files"]), (1, 20, 2.0, 40))
        self.assertEqual(tj["pending"], [{"run": RUN, "job": "f1", "host": "cage"}])
        self.assertTrue(tj["rising"])                                      # f1 rose (f2 did not)
        self.assertFalse(ix["targets"]["holt.lzma"]["rising"])
        rem = FakePipe()
        self.assertEqual(FZ.merge_back(rem), {"holt.json": ["f1"]})
        (_, src, scmd, dst, dcmd), = [c for c in rem.calls if c[0] == "pipe"]
        self.assertEqual((src, dst), ("cage", "chopin"))
        self.assertIn(f"/bkoscratch/og2/runs/{RUN}/f1/corpus-new", scmd)
        self.assertIn("tar xf - -C /bkoscratch/og2/corpus/holt.json", dcmd)
        self.assertIn("touch /bkoscratch/og2/corpus/.meta/holt.json.merged", dcmd)
        self.assertIn("flock /bkoscratch/og2/corpus/.locks/holt.json.lock", dcmd)
        self.assertEqual(FZ.merge_back(rem), {})                           # not twice
        self.assertEqual(FZ.load_index()["targets"]["holt.json"]["gen"], 2)
        # a host behind the master gets it streamed over its copy, once
        rem = FakePipe()
        self.assertTrue(FZ.refresh(rem, "copland", "holt.json"))
        self.assertFalse(FZ.refresh(rem, "copland", "holt.json"))
        self.assertFalse(FZ.refresh(rem, "chopin", "holt.json"))
        self.assertFalse(FZ.refresh(rem, "copland", "holt.lzma"))         # gen 0: nothing merged yet
        (_, src, scmd, dst, dcmd), = [c for c in rem.calls if c[0] == "pipe"]
        self.assertEqual((src, dst), ("chopin", "copland"))
        self.assertIn("tar cf - holt.json", scmd)
        self.assertIn("mv /bkoscratch/og2/corpus/.in-holt.json/holt.json /bkoscratch/og2/corpus/holt.json", dcmd)
        # a failing stream is said, and retried later
        self.collected("og2-t-c2", "czerny", "f9", "holt.json", {"cov_init": 1, "cov": 2, "new_inputs": 1})
        FZ.absorb("og2-t-c2")
        said = []
        self.assertEqual(FZ.merge_back(FakePipe(rc=255), say=said.append), {})
        self.assertIn("exit 255", said[0])
        self.assertEqual(len(FZ.load_index()["targets"]["holt.json"]["pending"]), 1)
        # the table
        write_json(os.path.join(self.root, "runs", RUN, "new-sigs.json"), {"S1/holt.json": ["a" * 16, "b" * 16]})
        rows = {r["target"]: r for r in FZ.table()}
        self.assertEqual((rows["holt.json"]["new_sigs"], rows["holt.json"]["windows"], rows["holt.json"]["cov"]), (2, 2, 2))
        self.assertIn("holt.json", FZ.format_table(FZ.table()))
        rc, out, _ = og2test.run_cli(["fuzz-table", "--json"])
        self.assertEqual(rc, 0)
        self.assertEqual({r["target"] for r in json.loads(out)}, {"holt.json", "holt.lzma"})

    def test_collect_word_absorbs_without_pulling(self):
        self.collected(RUN, "cage", "f1", "holt.json", {"cov_init": 10, "cov": 20, "new_inputs": 3, "slot_h": 1.0})
        rc, out, _ = og2test.run_cli(["collect", RUN, "--no-pull"])
        self.assertEqual(rc, 0)
        self.assertIn("S1: 1 fuzz job(s) indexed (holt.json); new corpus units holt.json 3", out)

    def test_work_hook_floor_then_rising(self):
        ts = [u["target"] for u in J.CATALOG["S1"]]
        ix = FZ.load_index()
        for t in ts:
            FZ._trec(ix, t)["jobs"] = [{"run": "r", "job": "j", "cov_init": 5, "cov": 9 if t == "holt.json" else 5}]
        FZ.save_index(ix)
        h = FZ.WorkHook({"S1": 100.0})
        self.assertEqual(h.floor["S1"], FZ.FLOOR_SH)
        given = []
        for _ in range(2):
            for u in J.CATALOG["S1"]:
                self.assertEqual(h("S1", u, 3600), {})           # the floor: everyone twice
                given.append(u["target"])
        lzma = next(u for u in J.CATALOG["S1"] if u["target"] == "holt.lzma")
        js = next(u for u in J.CATALOG["S1"] if u["target"] == "holt.json")
        self.assertIsNone(h("S1", lzma, 3600))                  # flat: past the floor, no more
        self.assertEqual(h("S1", js, 3600), {})                 # still rising
        self.assertEqual(h("S1", J.unit("replay", "replay.host"), 3600), {})
        # a small share: the floor is the share over the targets
        h = FZ.WorkHook({"S1": 5.0})
        self.assertAlmostEqual(h.floor["S1"], 5.0 / len(ts))
        # nothing rising: all, in rotation
        ix = FZ.load_index()
        FZ._trec(ix, "holt.json")["jobs"][0]["cov"] = 5
        FZ.save_index(ix)
        h = FZ.WorkHook({"S1": 1.0})
        for u in J.CATALOG["S1"]:
            h("S1", u, 3600)
        self.assertEqual(h("S1", lzma, 3600), {})

    def test_dispatcher_refreshes_before_a_fuzz_start(self):
        ix = FZ.load_index()
        tr = FZ._trec(ix, "holt.json")
        tr["gen"] = 3
        FZ.save_index(ix)
        rem = FakePipe(probes={})
        u = J.unit("fuzz", "holt.json")
        p = DP.Planner(L.Table(), ["copland"], {"S1": 1.0}, RUN, 1, 1e12, 1e12, classes=("fuzz",),
                       catalog={"S1": [u]})
        d = DP.Dispatcher(p, rem, ["copland"], RUN, self.mac, poll=0, sleep=lambda s: None, say=lambda *a: None,
                          before_start=FZ.before_start(rem, say=lambda *a: None))
        d.stop_flag = False
        # one pass of the loop's start: fill and start, then stop
        orig = rem.start

        def start(host, cmd, log):
            d.stop_flag = True
            return orig(host, cmd, log)
        rem.start = start
        d.run_loop()
        kinds = [c[0] for c in rem.calls]
        self.assertLess(kinds.index("pipe"), kinds.index("start"))
        self.assertEqual(FZ.load_index()["targets"]["holt.json"]["hosts"]["copland"], 3)


class DryDispatch(og2test.Og2Case):
    def test_dry_s1_plans_fuzz_jobs_for_every_target(self):
        rc, out, err = og2test.run_cli(["dispatch", "1", "--dry", "--sources", "S1", "--net", "idle", "--json"])
        self.assertEqual(rc, 0, err)
        st = json.loads(out)["states"]["idle"]
        js = st["starts"]
        self.assertTrue(js and all(j["cls"] == "fuzz" and j["item"] == "S1" for j in js))
        self.assertTrue(all(j["wall_s"] == 3600 for j in js))
        targets = {re.sub(r"^fuzz-|-\d+$", "", j["job"]) for j in js}
        self.assertEqual(targets, {u["target"] for u in J.CATALOG["S1"]})
        per = {}
        for j in js:
            t = re.sub(r"^fuzz-|-\d+$", "", j["job"])
            per[t] = per.get(t, 0) + 1
        self.assertGreaterEqual(min(per.values()), 2)          # §4.1: at least 2 a target
        self.assertAlmostEqual(st["items"]["S1"]["used"], 52.0, places=1)

    def test_s1_only_budget_as_ottergrind2_passes_it(self):
        b = self.write("budgets.json", {"S1": 130, "RM": 14, "RMvm": 0})
        rc, out, err = og2test.run_cli(["dispatch", "1", "--dry", "--sources", "S1,RM", "--budgets", b, "--net", "idle",
                                        "--wall", "10h", "--cutoff", "2030-01-01T00:00:00Z", "--json",
                                        "--hosts", "chopin,cinqcent,copland,cage,czerny,clementi"])
        self.assertEqual(rc, 0, err)
        st = json.loads(out)["states"]["idle"]
        self.assertEqual(set(st["items"]), {"S1", "RM", "RMvm"})
        s1 = [j for j in st["starts"] if j["item"] == "S1"]
        holt = sum(j["slots"] * j["wall_s"] for j in s1 if j["job"].startswith("fuzz-holt.")) / 3600
        rescue = sum(j["slots"] * j["wall_s"] for j in s1 if j["job"].startswith("fuzz-rescue.")) / 3600
        self.assertGreater(holt + rescue, 100)
        self.assertAlmostEqual(rescue / (holt + rescue), 25 / 130, delta=0.05)   # §17.1: holt 105, rescue 25
        self.assertTrue({j["cls"] for j in st["starts"] if j["item"] == "RM"} <= {"replay", "minimize"})

    def test_grind_takes_ottergrind2s_args(self):
        cli = og2test.load_cli()
        a = cli.parser().parse_args(["grind", "3", "--wall", "540m", "--run", "og2-L-c3", "--hosts", "chopin,cinqcent",
                                     "--after-net", "20m", "--cutoff", "2026-12-20T02:00:00Z", "--sources", "S1,RM",
                                     "--budgets", "/x/budgets.json", "--lanes", "/x/lanes.json",
                                     "--tools", "restic=/r/restic-bko,rustic=/r/rustic-bko", "--tool-versions",
                                     "restic-bko=ver:1"])
        self.assertEqual((a.cycle, a.wall, a.sources, a.after_net), (3, "540m", "S1,RM", "20m"))
        self.assertIs(a.fn, cli.cmd_grind)


if __name__ == "__main__":
    import unittest
    unittest.main()
