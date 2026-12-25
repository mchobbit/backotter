"""S6 (OG2-10): TSan, Miri and ASan report parsers, the san and mutants host jobs over fake tools,
slices and shards, mutants-skip.tsv, `og2 check-weak`, S6's dispatch hook and its books, the S6
plants' files and expects (ottergrind2.md §4.6, §5.2, §5.4, §10).  Fixtures in tests/s6/ are
captured-style samples written for these tests (the real tools run only on the farm)."""

import fnmatch
import json
import os
import shutil
import subprocess
import unittest

import og2test
from og2lib import (checkweak as CW, collect as C, hostrun as H, jobs as J, mutants as MU, plants as PL, read_json,
                    read_jsonl, rm as RM, s6 as S6, san as SAN, sig as SIG, write_json)

FIX = os.path.join(og2test.HERE, "s6")
REPO = og2test.REPO
PLANTS = os.path.join(og2test.OG2_DIR, "plants")
LINTS = os.path.join(REPO, "testvm", "audit", "rust", "holt-lints.txt")


def fixture(name):
    with open(os.path.join(FIX, name), encoding="utf-8") as f:
        return f.read()


class FakeRunner:
    """LC.Runner's stand-in: answers by the argv's words (a list of (predicate, rc, output or a
    callable(argv, env) -> (rc, output)))."""

    def __init__(self, rules):
        self.rules, self.calls = rules, []

    def cmd(self, argv, cwd=None, env=None, timeout=None):
        self.calls.append((list(argv), dict(env or {})))
        for pred, rc, out in self.rules:
            if pred(argv):
                return out(argv, env) if callable(out) else (rc, out)
        return 127, f"{argv[0]}: not faked"


def has(*words):
    return lambda argv: all(w in argv for w in words)


# --- parsers ----------------------------------------------------------------------------------------------

class Parsers(og2test.Og2Case):
    def test_tsan_race_is_one_ub_finding_with_own_frames(self):
        raws = SAN.findings(fixture("tsan-race.txt"), "tsan")
        self.assertEqual(len(raws), 1)
        f = raws[0]["fields"]
        self.assertEqual(f, {"tool": "tsan", "report_kind": "data race", "frames": ["holt/src/load/exec.rs::run_cmd"]})
        self.assertEqual(raws[0]["kind"], "ub")
        self.assertEqual(raws[0]["toolchain"], SAN.NIGHTLY)
        _, fields, s = SIG.of(raws[0])                       # sig.py takes the raw finding as it is
        self.assertEqual(s, SIG.make("ub", f))
        self.assertIn("ThreadSanitizer: data race", raws[0]["excerpt"])
        self.assertEqual(SIG.cause_key("ub", fields), "ub|data race|holt/src/load/exec.rs::run_cmd")

    def test_a_race_seen_in_either_order_keeps_one_sig_and_other_kinds_are_their_own(self):
        raws = SAN.findings(fixture("tsan-two-reports.txt"), "tsan")
        self.assertEqual([r["fields"]["report_kind"] for r in raws], ["data race", "thread leak"])
        self.assertEqual(raws[0]["fields"]["frames"], ["holt/src/sys.rs::poll", "holt/src/sys.rs::pump"])
        self.assertEqual(raws[1]["fields"]["frames"], ["holt/src/sys.rs::spawn_reader"])

    def test_tsan_frame_lines(self):
        self.assertEqual(SAN._frame_parts("    #3 0x55 in bko_holt::a::b::h0123456789abcdef /w/holt/src/a.rs:1:2"),
                         ("bko_holt::a::b::h0123456789abcdef", "/w/holt/src/a.rs:1:2"))
        self.assertEqual(SAN._frame_parts("    #0 pthread_create tsan.cpp:10 (bin+0x5)"),
                         ("pthread_create tsan.cpp:10", None))
        self.assertEqual(SAN.stack_frames(["#0 <bko_holt::x::Y<T> as core::ops::Drop>::drop /a/holt/src/x.rs:9:1 (b+0x1)"]),
                         ["holt/src/x.rs::drop"])

    def test_miri_out_of_bounds_with_the_new_backtrace(self):
        raws = SAN.findings(fixture("miri-oob.txt"), "miri")
        self.assertEqual(len(raws), 1)
        self.assertEqual(raws[0]["fields"], {"tool": "miri", "report_kind": "out-of-bounds",
                                             "frames": ["holt/src/lzma.rs::decode",
                                                        "holt/src/lzma.rs::decodes_liblzma_raw_lzma1"]})
        self.assertTrue(raws[0]["summary"].startswith("Miri: Undefined Behavior: memory access failed"))

    def test_miri_old_format_and_classes(self):
        raws = SAN.findings(fixture("miri-old-format.txt"), "miri")
        self.assertEqual(raws[0]["fields"]["report_kind"], "uninit")
        self.assertEqual(raws[0]["fields"]["frames"], ["holt/src/recovery.rs::zeroize_bytes",
                                                       "holt/src/recovery.rs::drop",
                                                       "holt/src/recovery.rs::typed_is_wiped"])
        for msg, cls in (("pointer to alloc12 was dereferenced after this allocation got freed: alloc12 has been freed",
                          "use-after-free"),
                         ("Data race detected between (1) non-atomic write on thread `a` and (2) read", "data-race"),
                         ("trying to retag from <123> for SharedReadOnly permission at alloc4[0x0], but that tag "
                          "does not exist in the borrow stack (Stacked Borrows)", "stacked-borrows"),
                         ("constructing invalid value: encountered 0x02, but expected a boolean", "invalid-value"),
                         ("accessing memory based on pointer with alignment 1, but alignment 4 is required",
                          "alignment"),
                         ("something new", "ub-other")):
            self.assertEqual(SAN.miri_class(msg), cls, msg)
        leak = "error: memory leaked: alloc77 (Rust heap, size: 4, align: 4), allocated here:\n   --> src/json.rs:9:5\n"
        r = SAN.findings(leak, "miri")
        self.assertEqual(r[0]["fields"], {"tool": "miri", "report_kind": "leak", "frames": ["holt/src/json.rs::?"]})

    def test_miri_unsupported_is_no_finding(self):
        text = fixture("miri-unsupported.txt")
        self.assertEqual(SAN.findings(text, "miri"), [])
        self.assertEqual(SAN.unsupported(text), ["unsupported operation: can't call foreign function `ioctl` on OS `linux`"])
        self.assertEqual(SAN.classify_run("miri", 1, text)[0], "unsupported")

    def test_asan_is_a_crash_sharing_s1s_sig(self):
        text = fixture("asan-hbo.txt")
        raws = SAN.findings(text, "asan")
        self.assertEqual(raws[0]["kind"], "crash")
        self.assertEqual(raws[0]["fields"]["class"], "asan-heap-buffer-overflow")
        self.assertEqual(raws[0]["fields"]["frames"], ["holt/src/lzma.rs::decode"])
        self.assertEqual(SIG.make("crash", raws[0]["fields"]), SIG.raw_sig({"kind": "crash", "report": text}))
        self.assertEqual(SAN.findings("no report here", "asan"), [])

    def test_classify_run(self):
        self.assertEqual(SAN.classify_run("miri", 0, "test result: ok.")[0], "pass")
        self.assertEqual(SAN.classify_run("miri", 1, "test x ... FAILED\ntest result: FAILED.")[0], "test-failed")
        self.assertEqual(SAN.classify_run("miri", 124, "(timed out)")[0], "timeout")
        self.assertEqual(SAN.classify_run("tsan", 1, "error: toolchain 'nightly-2026-10-31' is not installed")[0],
                         "error")
        res, raws = SAN.classify_run("tsan", 66, fixture("tsan-race.txt"), module="load::exec")
        self.assertEqual(res, "ub")
        self.assertIn("-- load::exec::", raws[0]["replay"])


# --- the san job ------------------------------------------------------------------------------------------

def fake_tree(d):
    for crate in ("holt", "rescue"):
        os.makedirs(os.path.join(d, crate, "src"), exist_ok=True)
        with open(os.path.join(d, crate, "Cargo.toml"), "w") as f:
            f.write(f'[package]\nname = "bko-{crate}"\nversion = "0.1.0"\n')
    return d


class SanJob(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        self.tree = fake_tree(os.path.join(self.tmp, "tree"))
        self.keep = os.path.join(self.tmp, "keep")
        os.makedirs(self.keep)

    def test_miri_runs_each_module_and_writes_findings_rows_and_books(self):
        def test(argv, env):
            return (1, fixture("miri-oob.txt")) if argv[-1] == "lzma::" else (0, "test result: ok. 3 passed")
        r = FakeRunner([(has("miri", "setup"), 0, ""), (has("miri", "test"), 0, test)])
        rows = SAN.run_san("miri", self.tree, self.keep, 3600, {"sha": "abc"}, runner=r, base=self.tmp)
        self.assertEqual([(x["module"], x["result"]) for x in rows],
                         [(m, "ub" if m == "lzma" else "pass") for m in SAN.MIRI_MODULES])
        argv, env = r.calls[1]
        self.assertEqual(argv[1:6], ["miri", "test", "--offline", "--manifest-path",
                                     os.path.join(self.tree, "holt", "Cargo.toml")])
        self.assertEqual(argv[-3:], ["--lib", "--", "recovery::"])
        self.assertEqual(env["RUSTUP_TOOLCHAIN"], SAN.NIGHTLY)
        self.assertEqual(env["MIRIFLAGS"], "-Zmiri-disable-isolation")
        self.assertTrue(env["CARGO_TARGET_DIR"].endswith(f"holt-miri-{SAN.NIGHTLY}"))
        found = read_jsonl(os.path.join(self.keep, "findings.jsonl"))
        self.assertEqual(len(found), 1)
        self.assertEqual(found[0]["module"], "lzma")
        self.assertEqual(found[0]["fields"]["report_kind"], "out-of-bounds")
        self.assertEqual(len(read_jsonl(os.path.join(self.keep, "san.jsonl"))), len(SAN.MIRI_MODULES))
        rec = read_json(os.path.join(self.keep, "artifacts", "s6.json"))
        self.assertEqual((rec["cls"], rec["tool"], rec["sha"], rec["complete"]), ("san", "miri", "abc", True))

    def test_tsan_uses_build_std_and_the_nightlys_triple(self):
        r = FakeRunner([(has("-vV"), 0, "rustc 1.97.0-nightly\nhost: x86_64-unknown-linux-gnu\n"),
                        (has("-Zbuild-std"), 66, fixture("tsan-race.txt"))])
        rows = SAN.run_san("tsan", self.tree, self.keep, 3600, {"modules": ["load::exec"]}, runner=r, base=self.tmp)
        self.assertEqual(rows[0]["result"], "ub")
        argv, env = r.calls[1]
        self.assertIn("--target", argv)
        self.assertEqual(argv[argv.index("--target") + 1], "x86_64-unknown-linux-gnu")
        self.assertEqual(env["RUSTFLAGS"], "-Zsanitizer=thread")
        self.assertEqual(argv[-1], "load::exec::")

    def test_no_nightly_is_a_harness_problem(self):
        r = FakeRunner([(has("miri", "setup"), 1, "error: toolchain 'nightly-2026-10-31' is not installed")])
        with self.assertRaises(SAN.Og2Error) as e:
            SAN.run_san("miri", self.tree, self.keep, 3600, {}, runner=r, base=self.tmp)
        self.assertIn("not installed", str(e.exception))
        self.assertFalse(read_json(os.path.join(self.keep, "artifacts", "s6.json"))["complete"])

    def test_og2_host_runs_a_san_job_to_fail_with_its_finding(self):
        """End to end through og2-host's run_job: a fake cargo that prints the Miri fixture."""
        cargo = os.path.join(self.tmp, "cargo")
        with open(cargo, "w") as f:
            f.write("#!/bin/sh\ncase \"$*\" in\n  'miri setup') exit 0 ;;\n"
                    f"  *lzma::*) cat {os.path.join(FIX, 'miri-oob.txt')}; exit 1 ;;\n"
                    "  *) echo 'test result: ok.'; exit 0 ;;\nesac\n")
        os.chmod(cargo, 0o755)
        u = J.unit("san", "san.miri", tool="miri", modules=["json", "lzma"], cargo=cargo)
        j = J.make_job("og2-t-c1", 1, "S6", "S6", u, 1, "local", 600)
        j["wt"] = self.tree
        p = os.path.join(self.host_root, "runs", "og2-t-c1", j["job"], "job.json")
        write_json(p, j)
        res = H.run_job(p, poll=0.05)
        self.assertEqual(res["verdict"], "FAIL", res)
        keep = os.path.dirname(p)
        raw = read_jsonl(os.path.join(keep, "findings.jsonl"))[0]
        self.assertEqual(raw["fields"]["tool"], "miri")
        self.assertEqual(H.handler_argv({"cls": "mutants"})[1], None)


# --- mutants ----------------------------------------------------------------------------------------------

class Mutants(og2test.Og2Case):
    def test_slices_of_the_checkout(self):
        sl = MU.slices(REPO)
        names = [s["name"] for s in sl]
        lint = [n for n in names if n not in [f"holt:{f}" for f in MU.HOLT_EXTRA] and not n.startswith("rescue:")]
        # The other list of the parser files, the lint audit's: a file in one and not in the other fails here.
        with open(LINTS, encoding="utf-8") as f:
            pats = f.read().split("\n[parser-files]\n")[1].split("\n[")[0].split()
        files = {n[len("holt:"):] for n in lint}
        new = sorted(f for f in files if not any(fnmatch.fnmatch(f, p) for p in pats))
        self.assertEqual(new, [], "carries the parser lints, so S6 mutates it already: add it to [parser-files] in "
                                  "testvm/audit/rust/holt-lints.txt, and its parse, read_... functions to "
                                  "testvm/og2/inventory.tsv (`og2 self-test` names them)")
        gone = [p for p in pats if not fnmatch.filter(files, p)]
        self.assertEqual(gone, [], "in holt-lints.txt's [parser-files], but no such file carries the parser lints: "
                                   "give it the #![warn(clippy::indexing_slicing, ...)] (S6 finds its slices by it), or drop the row")
        self.assertNotIn("holt:src/d9.rs", names)      # it allows the lints (#![allow]): not a parser
        for f in MU.HOLT_EXTRA:
            self.assertIn(f"holt:{f}", names)
        self.assertEqual(names[-3:], ["rescue:src/app/time.rs", "rescue:src/text.rs", "rescue:src/term/keys.rs"])
        self.assertEqual(MU.make_slice("holt", "src/probe/mod.rs")["filter"], "probe::")
        self.assertEqual(MU.make_slice("holt", "src/load/sizes.rs")["filter"], "load::sizes::")

    def test_argv_syntax(self):
        sl = MU.make_slice("holt", "src/luksfetch.rs")
        self.assertEqual(MU.argv("cargo", "/t", sl, "/o", (2, 5), re_="check_bytes"),
                         ["cargo", "mutants", "--dir", "/t/holt", "--file", "src/luksfetch.rs", "--timeout-multiplier",
                          "2", "--jobs", "2", "--output", "/o", "--shard", "2/5", "--re", "check_bytes", "--", "--lib",
                          "luksfetch::"])
        self.assertEqual(MU.argv("cargo", "/t", sl, list_=True)[-1], "--list")
        self.assertEqual(MU.env_for()["RUSTUP_TOOLCHAIN"], "1.94.1")

    def test_count_shards_and_descriptions(self):
        self.assertEqual(MU.count_listing(fixture("mutants-list.txt")), 10)
        self.assertEqual((MU.shards_for(0), MU.shards_for(80), MU.shards_for(81), MU.shards_for(10, 3)), (1, 1, 2, 4))
        for d, want in (("replace check_bytes -> Option<String> with None",
                         ("check_bytes", "replace -> Option<String> with None")),
                        ("replace != with == in check_bytes", ("check_bytes", "replace != with ==")),
                        ("delete ! in Fetch::argv", ("argv", "delete !")),
                        ("delete match arm DumpFailed::TooBig(why) in fetch",
                         ("fetch", "delete match arm DumpFailed::TooBig(why)")),
                        ("replace <impl fmt::Display for E>::fmt -> fmt::Result with Ok(Default::default())",
                         ("fmt", "replace -> fmt::Result with Ok(Default::default())")),
                        ("replace Fetch::new with Default::default()", ("new", "replace with Default::default()")),
                        ("replace match guard x > 0 with true in probe", ("probe", "replace match guard x > 0 with true"))):
            self.assertEqual(MU.split_desc(d), want, d)

    def test_skip_rows(self):
        p = self.write("skip.tsv", "# c\n\nholt/src/a.rs\tf\treplace == with !=\tboth sides are the same constant\n"
                                   "holt/src/a.rs\tf\tx\n")
        rows = MU.read_skip(p)
        self.assertIsNone(rows[0][1])
        self.assertIn("columns", rows[1][1])
        self.assertTrue(MU.skipped({"file": "holt/src/a.rs", "function": "f", "operator": "replace == with !="}, rows))
        self.assertFalse(MU.skipped({"file": "holt/src/a.rs", "function": "f", "operator": "x"}, rows))
        self.assertEqual([why for _, why in MU.read_skip()], [])       # the committed file: all rows well formed

    def run_job(self, params, run_rc=2, skip_rows=()):
        tree = fake_tree(os.path.join(self.tmp, "tree"))
        self.write("tree/holt/src/luksfetch.rs", "pub fn check_bytes() {}\n")
        keep, ram = os.path.join(self.tmp, "keep"), os.path.join(self.tmp, "ram1")
        os.makedirs(keep)
        os.makedirs(ram)

        def run(argv, env):
            out = argv[argv.index("--output") + 1]
            shutil.copytree(os.path.join(FIX, "mutants.out"), os.path.join(out, "mutants.out"))
            return run_rc, "10 mutants tested"
        r = FakeRunner([(has("--list"), 0, fixture("mutants-list.txt")), (has("--output"), 0, run)])
        rec = MU.run_mutants(tree, keep, ram, 3600, params, runner=r, skip_rows=list(skip_rows))
        return rec, read_jsonl(os.path.join(keep, "findings.jsonl")), r, keep

    def test_a_shard_run_counts_and_reports_missed_mutants(self):
        rec, raws, r, keep = self.run_job({"slice": "holt:src/luksfetch.rs", "shard": 1, "sha": "s1", "per_job": 4})
        self.assertEqual((rec["count"], rec["shards"], rec["shard"]), (10, 3, 1))
        self.assertEqual((rec["missed"], rec["caught"], rec["timeout"], rec["unviable"]), (3, 5, 1, 1))
        self.assertTrue(rec["complete"])
        self.assertIn("1/3", r.calls[1][0])
        self.assertEqual([x["fields"]["function"] for x in raws], ["check_bytes", "check_bytes", "fmt"])
        self.assertEqual(raws[0]["fields"], {"file": "holt/src/luksfetch.rs", "function": "check_bytes",
                                             "operator": "replace -> Option<String> with None"})
        self.assertIn("--re check_bytes", raws[0]["replay"])
        self.assertEqual(read_json(os.path.join(keep, "artifacts", "s6.json"))["slice"], "holt:src/luksfetch.rs")

    def test_skipped_mutants_and_a_shard_past_the_count(self):
        row = ({"file": "holt/src/luksfetch.rs", "function": "fmt",
                "operator": "replace -> fmt::Result with Ok(Default::default())", "proof": "p"}, None)
        rec, raws, _, _ = self.run_job({"slice": "holt:src/luksfetch.rs", "shard": 0}, skip_rows=[row])
        self.assertEqual(rec["skipped"], 1)
        self.assertEqual(len(raws), 2)
        tree = os.path.join(self.tmp, "tree")
        k2 = os.path.join(self.tmp, "k2")
        os.makedirs(k2)
        r = FakeRunner([(has("--list"), 0, fixture("mutants-list.txt"))])
        rec = MU.run_mutants(tree, k2, self.tmp, 3600, {"slice": "holt:src/luksfetch.rs", "shard": 2}, runner=r)
        self.assertTrue(rec["empty"])                  # 10 mutants: one shard of 80

    def test_a_failing_baseline_is_a_harness_problem(self):
        with self.assertRaises(MU.Og2Error):
            self.run_job({"slice": "holt:src/luksfetch.rs", "shard": 1}, run_rc=4)
        with self.assertRaises(MU.Og2Error):
            MU.slice_named(REPO, "holt:../etc/passwd")


# --- check-weak --------------------------------------------------------------------------------------------

RS = '''pub fn f(x: u32) -> u32 {
    let s = "#[cfg(test)] { not a brace";
    x + 1 // #[cfg(test)]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one() {
        let c = '{';
        assert_eq!(f(1), 2);
    }
}
'''


class CheckWeak(og2test.Og2Case):
    def test_regions_skip_strings_comments_and_chars(self):
        self.assertEqual(CW.test_regions(RS), [(6, 14)])
        src = "struct S {\n    a: u32,\n    #[cfg(test)]\n    b: u32,\n    c: u32,\n}\n#![cfg(test)]\n"
        self.assertEqual(CW.test_regions(src)[0], (3, 4))
        self.assertEqual(CW.test_regions(src)[1], (1, 8))
        self.assertEqual(CW.test_regions("#[cfg(all(test, unix))]\nfn g() {}\n#[cfg(any(test, unix))]\nfn h() {}\n"),
                         [(1, 2)])
        self.assertEqual(CW.test_regions('fn a() { let r = r#"}"#; }\n#[cfg(test)]\nuse x;\n'), [(2, 3)])

    def test_the_weak_commit_plant_is_refused_both_ways(self):
        with open(os.path.join(PLANTS, "s6-weak-commit.diff")) as f:
            diff = f.read()
        res = CW.check_diff(diff, REPO)                  # forward: the checkout without it
        self.assertEqual(res["applied"], "forward")
        self.assertFalse(res["ok"])
        self.assertEqual({(r["side"], r["line"]) for r in res["refused"]}, {("-", 165), ("+", 165), ("+", 166)})
        copy = os.path.join(self.tmp, "copy")
        os.makedirs(os.path.join(copy, "holt", "src"))
        shutil.copy2(os.path.join(REPO, "holt", "src", "luksfetch.rs"), os.path.join(copy, "holt", "src"))
        subprocess.run(["patch", "-p1", "-s", "-d", copy], input=diff.encode(), check=True)
        res2 = CW.check_diff(diff, copy)                 # backward: a plant copy has it applied
        self.assertEqual(res2["applied"], "backward")
        self.assertEqual(res2["refused"], res["refused"])
        rc, out, _ = og2test.run_cli(["check-weak", "--diff", os.path.join(PLANTS, "s6-weak-commit.diff")])
        self.assertEqual(rc, 1)
        self.assertIn("REFUSED", out)

    def test_a_test_only_diff_passes(self):
        with open(os.path.join(PLANTS, "s6-weak-commit.diff")) as f:
            diff = f.read()
        head, hunks = diff.split("\n@@", 1)
        test_hunk = "@@" + hunks.split("\n@@", 1)[1]
        res = CW.check_diff(head + "\n" + test_hunk, REPO)
        self.assertTrue(res["ok"], res["refused"])

    def commit(self, repo, files, msg):
        for rel, text in files.items():
            self.write(rel, text, repo)
        subprocess.run(["git", "-C", repo, "add", "-A"], check=True)
        subprocess.run(["git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg],
                       check=True)
        return subprocess.run(["git", "-C", repo, "rev-parse", "HEAD"], stdout=subprocess.PIPE,
                              check=True).stdout.decode().strip()

    def test_commits_in_a_repo(self):
        repo = os.path.join(self.tmp, "repo")
        os.makedirs(repo)
        subprocess.run(["git", "init", "-q", repo], check=True)
        self.commit(repo, {"holt/src/a.rs": RS, "testvm/og2/mutants-skip.tsv": "# skip\n"}, "base")
        good = self.commit(repo, {
            "holt/src/a.rs": RS.replace("        assert_eq!(f(1), 2);\n",
                                        "        assert_eq!(f(1), 2);\n        assert_eq!(f(2), 3);\n"),
            "holt/tests/x.rs": "#[test]\nfn t() {}\n",
            "testvm/og2/mutants-skip.tsv": "# skip\nholt/src/a.rs\tf\treplace + with -\tnever: a fixture case\n"},
            "tests only")
        res = CW.check_commit(repo, good)
        self.assertTrue(res["ok"], res["refused"])
        self.assertEqual(len(res["review"]), 1)          # the new skip row goes to the lines-review
        bad = self.commit(repo, {"holt/src/a.rs": RS.replace("x + 1 //", "x + 2 //"),
                                 "docs/x.md": "hi\n"}, "code too")
        res = CW.check_commit(repo, bad)
        self.assertFalse(res["ok"])
        self.assertEqual(sorted((r["file"], r["line"]) for r in res["refused"]),
                         [("docs/x.md", None), ("holt/src/a.rs", 3), ("holt/src/a.rs", 3)])
        rc, out, _ = og2test.run_cli(["check-weak", bad, "--repo", repo, "--json"])
        self.assertEqual(rc, 1)
        self.assertFalse(json.loads(out)["ok"])
        badskip = self.commit(repo, {"testvm/og2/mutants-skip.tsv": "# skip\nholt/src/a.rs\tf\n"}, "bad row")
        self.assertFalse(CW.check_commit(repo, badskip)["ok"])
        rc, _, err = og2test.run_cli(["check-weak"])
        self.assertEqual(rc, 2)


# --- dispatch and the books ---------------------------------------------------------------------------------

class S6Books(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        self.tree = fake_tree(os.path.join(self.tmp, "tree"))
        hdr = "#![warn(\n    clippy::indexing_slicing,\n)]\n"
        self.write("tree/holt/src/parttable.rs", hdr + "fn a() {}\n")
        self.write("tree/holt/src/luksfetch.rs", "fn b() {}\n")
        self.write("tree/holt/src/lzma.rs", "fn c() {}\n")

    def test_dispatch_dry_plans_s6_jobs(self):
        rc, out, err = og2test.run_cli(["dispatch", "1", "--dry", "--json", "--start", "2026-12-15T14:00:00Z",
                                        "--net", "idle"])
        self.assertEqual(rc, 0, err)
        st = json.loads(out)["states"]["idle"]
        s6 = [j for j in st["starts"] if j["item"] == "S6"]
        self.assertTrue(any(j["cls"] == "mutants" for j in s6))
        self.assertTrue(any(j["cls"] == "san" for j in s6))
        self.assertTrue(all(j["host"] in ("chopin", "cinqcent") for j in s6 if j["cls"] == "san"))
        self.assertGreater(st["items"]["S6"]["used"], 0)
        self.assertIn("san", J.BUILT)
        self.assertIn("mutants", J.BUILT)

    def test_hook_san_when_files_change_and_mutants_shards(self):
        h = S6.WorkHook(self.tree)
        miri = J.unit("san", "san.miri", tool="miri")
        p = h(None, miri, 3600)
        self.assertEqual((p["tool"], p["modules"]), ("miri", list(SAN.MIRI_MODULES)))
        self.assertIsNone(h(None, miri, 3600))           # once a window
        m = J.unit("mutants", "mutants.shard1of4")
        got = [h(None, m, 3600) for _ in range(3)]
        self.assertEqual([(g["slice"], g["shard"]) for g in got[:2]],
                         [("holt:src/parttable.rs", 1), ("holt:src/luksfetch.rs", 1)])
        self.assertIsNone(got[2])                         # two uncounted slices, shard 1 of each given
        self.assertEqual(h(None, J.unit("replay", "replay.host"), 3600), {})
        work = S6.chain(lambda i, u, w: {"rm": True}, h)
        self.assertEqual(work(None, J.unit("replay", "replay.host"), 60), {"rm": True})

    def fake_collect(self, run, jobs_):
        rows = []
        for host, job, verdict, rec in jobs_:
            jd = os.path.join(C.run_dir(run), "hosts", host, job["job"])
            write_json(os.path.join(jd, "job.json"), job)
            write_json(os.path.join(jd, "artifacts", "s6.json"), rec)
            rows.append({"host": host, "job": job, "result": {"verdict": verdict}})
        os.makedirs(C.run_dir(run), exist_ok=True)
        with open(os.path.join(C.run_dir(run), "results.jsonl"), "w") as f:
            for r in rows:
                f.write(json.dumps(r) + "\n")

    def test_absorb_folds_shards_counts_and_san_runs_once(self):
        h = S6.WorkHook(self.tree)
        p = h(None, J.unit("san", "san.miri", tool="miri"), 3600)
        sha = MU.slice_sha(self.tree, MU.make_slice("holt", "src/parttable.rs"))
        mk = lambda n, cls, plant=None: {"job": n, "cls": cls, "plant": plant}   # noqa: E731
        self.fake_collect("r1", [
            ("chopin", mk("j1", "san"), "PASS", {"cls": "san", "tool": "miri", "sha": p["sha"], "complete": True}),
            ("chopin", mk("j2", "mutants"), "FAIL", {"cls": "mutants", "slice": "holt:src/parttable.rs", "sha": sha,
                                                    "shard": 1, "shards": 2, "count": 150, "missed": 3,
                                                    "complete": True}),
            ("cage", mk("j3", "mutants", plant="p"), "FAIL", {"cls": "mutants", "slice": "holt:src/luksfetch.rs",
                                                             "sha": "x", "shard": 0, "shards": 1, "count": 9,
                                                             "complete": True}),
            ("cage", mk("j4", "san"), "HARNESS", {"cls": "san", "tool": "tsan", "sha": "y", "complete": False})])
        out = S6.absorb("r1")
        self.assertEqual(out, {"san": ["miri"], "shards": ["holt:src/parttable.rs:1"], "complete": []})
        self.assertEqual(S6.absorb("r1"), {"san": [], "shards": [], "complete": []})     # once a job
        h2 = S6.WorkHook(self.tree)
        self.assertIsNone(h2(None, J.unit("san", "san.miri", tool="miri"), 3600))     # files unchanged
        self.assertIsNotNone(h2(None, J.unit("san", "san.tsan", tool="tsan"), 3600))  # its run was HARNESS
        m = J.unit("mutants", "mutants.shard1of4")
        got = [h2(None, m, 3600) for _ in range(3)]
        self.assertIn(("holt:src/parttable.rs", 2), [(g["slice"], g["shard"]) for g in got if g])
        self.assertNotIn(("holt:src/parttable.rs", 1), [(g["slice"], g["shard"]) for g in got if g])
        self.fake_collect("r2", [("chopin", mk("j5", "mutants"), "PASS",
                                  {"cls": "mutants", "slice": "holt:src/parttable.rs", "sha": sha, "shard": 2,
                                   "shards": 2, "count": 150, "complete": True})])
        self.assertEqual(S6.absorb("r2")["complete"], ["holt:src/parttable.rs"])
        rows = {r["name"]: r for r in S6.slice_table(self.tree)}
        self.assertTrue(rows["holt:src/parttable.rs"]["complete"])
        self.assertEqual(rows["holt:src/parttable.rs"]["count"], 150)
        self.write("tree/holt/src/parttable.rs", "#![warn(clippy::indexing_slicing)]\nfn changed() {}\n")
        self.assertFalse({r["name"]: r for r in S6.slice_table(self.tree)}["holt:src/parttable.rs"]["complete"])
        rc, out, _ = og2test.run_cli(["mutants-slices", "--tree", self.tree])
        self.assertEqual(rc, 0)
        self.assertIn("holt:src/luksfetch.rs", out)


# --- replay -------------------------------------------------------------------------------------------------

class S6Replay(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        S6._HAVE.clear()
        self.addCleanup(S6._HAVE.clear)
        self.tree = fake_tree(os.path.join(self.tmp, "tree"))

    def rec(self, text, tool):
        raw = SAN.findings(text, tool)[0]
        return {"sig": SIG.make(raw["kind"], raw["fields"]), "kind": raw["kind"], "fields": raw["fields"]}

    def test_ub_replays_under_its_tool_or_skips_without_it(self):
        rec = self.rec(fixture("miri-oob.txt"), "miri")
        self.assertEqual(S6.ub_module(rec["fields"]), "lzma")
        none = FakeRunner([(has("--version"), 1, "error: no such command: `miri`")])
        self.assertEqual(S6.replay_one(rec, self.tree, none, base=self.tmp)["result"], "skip")
        S6._HAVE.clear()
        still = FakeRunner([(has("--version"), 0, "miri 0.1"), (has("setup"), 0, ""),
                            (has("test"), 1, fixture("miri-oob.txt"))])
        self.assertEqual(S6.replay_one(rec, self.tree, still, base=self.tmp)["result"], "fail")
        fixed = FakeRunner([(has("--version"), 0, "miri 0.1"), (has("setup"), 0, ""),
                            (has("test"), 0, "test result: ok.")])
        self.assertEqual(S6.replay_one(rec, self.tree, fixed, base=self.tmp), {"result": "pass"})
        self.assertIsNone(S6.replay_one({"sig": "x", "kind": "crash"}, self.tree, fixed))

    def test_weak_test_replays_its_mutant(self):
        self.write("tree/holt/src/luksfetch.rs", "fn x() {}\n")
        rec = {"sig": "a" * 16, "kind": "weak-test", "fields": {"file": "holt/src/luksfetch.rs", "function": "check_bytes",
                                                             "operator": "replace -> Option<String> with None"}}

        def run(argv, env):
            out = argv[argv.index("--output") + 1]
            shutil.copytree(os.path.join(FIX, "mutants.out"), os.path.join(out, "mutants.out"), dirs_exist_ok=True)
            return 2, ""
        r = FakeRunner([(has("--version"), 0, "cargo-mutants 25"), (has("--output"), 0, run)])
        self.assertEqual(S6.replay_one(rec, self.tree, r, base=self.tmp)["result"], "fail")
        self.assertIn("check_bytes", r.calls[-1][0])
        rec["fields"]["function"] = "other"
        self.assertEqual(S6.replay_one(rec, self.tree, r, base=self.tmp)["result"], "pass")

    def test_og2_replay_hands_s6_kinds_to_s6(self):
        rec = self.rec(fixture("tsan-race.txt"), "tsan")
        r = FakeRunner([(has("--version"), 1, "")])
        out = RM.replay([rec], self.tree, runner=r)
        self.assertEqual(out[rec["sig"]]["result"], "skip")
        self.assertIn("tsan", out[rec["sig"]]["why"])


# --- the S6 plants ------------------------------------------------------------------------------------------

class S6Plants(og2test.Og2Case):
    NAMES = ("s6-lzma-asan", "s6-lzma-miri", "s6-tsan-racy-counter", "s6-mutants-luksfetch", "s6-weak-commit")

    def test_they_load_apply_and_stay_out_of_the_canary(self):
        for n in self.NAMES:
            spec = PL.load(n)
            self.assertFalse(spec.get("canary", True), n)
            subprocess.run(["git", "-C", REPO, "apply", "--check", spec["file"]], check=True)
        self.assertEqual(PL.unit_of(PL.load("s6-lzma-miri"))["params"], {"tool": "miri", "modules": ["lzma"]})
        self.assertEqual(PL.unit_of(PL.load("s6-tsan-racy-counter"))["cls"], "san")
        self.assertEqual(PL.unit_of(PL.load("s6-lzma-asan"))["cls"], "fuzz")

    def test_each_expect_matches_its_tools_report(self):
        for name, raws in (("s6-lzma-miri", SAN.findings(fixture("miri-oob.txt"), "miri")),
                           ("s6-tsan-racy-counter", SAN.findings(fixture("tsan-race.txt"), "tsan")),
                           ("s6-lzma-asan", [{"kind": "crash", "report": fixture("asan-hbo.txt")}])):
            self.assertEqual(len(PL.match(PL.load(name)["expect"], raws)), 1, name)
        missed = [{"kind": "weak-test", "fields": MU.weak_fields("holt", MU.parse_line(ln))}
                  for ln in fixture("mutants.out/missed.txt").splitlines()]
        self.assertEqual(len(PL.match(PL.load("s6-mutants-luksfetch")["expect"], missed)), 1)
        self.assertEqual(PL.match(PL.load("s6-lzma-miri")["expect"], SAN.findings(fixture("tsan-race.txt"), "tsan")),
                         [])

    def test_the_weak_commit_plants_job_finds_it(self):
        """The plant's own noop job, its cmd run in a copy with the patch applied: a crash finding that
        expect matches (what og2 prove does with it, without the copy machinery)."""
        copy = os.path.join(self.tmp, "plant-s6-weak-commit")
        shutil.copytree(og2test.OG2_DIR, os.path.join(copy, "testvm", "og2"),
                        ignore=shutil.ignore_patterns("target", "__pycache__", "fuzz", "tests"))
        os.makedirs(os.path.join(copy, "holt", "src"))
        shutil.copy2(os.path.join(REPO, "holt", "src", "luksfetch.rs"), os.path.join(copy, "holt", "src"))
        spec = PL.load("s6-weak-commit")
        with open(spec["file"], "rb") as f:
            subprocess.run(["patch", "-p1", "-s", "-d", copy], stdin=f, check=True)
        u = PL.unit_of(spec)
        j = J.make_job("prove-t", 1, "noop", "S6", u, 1, "local", 120, plant="s6-weak-commit")
        j.update(wt=copy, plant_kind="patch")
        p = os.path.join(self.host_root, "runs", "prove-t", j["job"], "job.json")
        write_json(p, j)
        res = H.run_job(p, poll=0.05)                     # the plant guard passes it: its copy, its marker
        self.assertEqual(res["verdict"], "FAIL", res)
        raws = read_jsonl(os.path.join(os.path.dirname(p), "findings.jsonl"))
        self.assertEqual(len(PL.match(spec["expect"], raws)), 1, raws)


if __name__ == "__main__":
    unittest.main()
