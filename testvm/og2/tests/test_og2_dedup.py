"""The findings store, collect and dedup (ottergrind2.md §5.1-§5.2), and OG2-2's dedup plant: two
crash inputs reaching the same panic by different paths are one SIG, count 2."""

import os
import unittest

import og2test
from og2lib import Og2Error, append_jsonl, collect as C, dedup as D, findings as F, read_json, write_json


def report(caller, idx, length, line):
    return f"""thread 'main' panicked at src/parttable.rs:{line}:9:
range end index {idx} out of range for slice of length {length}
stack backtrace:
   0: rust_begin_unwind
   1: core::panicking::panic_fmt
   2: bko_holt::parttable::read_gpt
             at ./src/parttable.rs:{line}:9
   3: bko_holt::parttable::read_table
             at ./src/parttable.rs:88:20
   4: bko_holt::probe::probe_all
             at ./src/probe/mod.rs:51:3
   5: bko_holt::{caller}
             at ./src/{caller.split('::')[0]}.rs:10:1
   6: og2_targets::holt::run
"""


def job(name, source="S1", target="holt.parttable", plant=None):
    return {"run": "og2-t-c1", "job": name, "source": source, "target": target, "cls": "fuzz", "plant": plant}


class Plant(og2test.Og2Case):
    def host_job(self, host, name, raws, src="S1", tgt="holt.parttable", inputs=()):
        base = os.path.join(self.tmp, "hosts", host)
        d = os.path.join(base, "og2-t-c1", name)
        write_json(os.path.join(d, "job.json"), job(name, src, tgt))
        write_json(os.path.join(d, "result.json"), {"verdict": "FAIL", "job": name, "wall_s": 3600,
                                                    "start": "2026-12-15T14:00:00Z"})
        for i in inputs:
            self.write(os.path.join(d, "artifacts", i), "crash-bytes")
        append_jsonl(os.path.join(d, "findings.jsonl"), raws)
        return base

    def test_dedup_plant_two_inputs_one_sig(self):
        a = self.host_job("copland", "fuzz-holt.parttable-001",
                          [{"kind": "crash", "report": report("stick::read_marker", 135, 128, 210),
                            "input": "artifacts/crash-a", "replay": "replay parttable crash-a"}],
                          inputs=["crash-a"])
        b = self.host_job("cage", "layout-layout.tier0-002",
                          [{"kind": "crash", "report": report("load::plan_disks", 999, 4096, 214),
                            "input": "artifacts/crash-b", "replay": "replay layout crash-b"}], src="S5", tgt="layout.tier0", inputs=["crash-b"])
        rem = og2test.FakeRemote(host_dirs={"copland": a, "cage": b})
        C.pull(rem, "og2-t-c1", ["copland", "cage"])
        found, results = C.index("og2-t-c1")
        self.assertEqual((len(found), len(results)), (2, 2))
        rc, out, err = og2test.run_cli(["dedup", "og2-t-c1"])
        self.assertEqual(rc, 0, err + out)
        self.assertIn("1 SIG(s), 1 new", out)
        with open(os.path.join(self.root, "runs", "og2-t-c1", "findings.tsv")) as f:
            lines = f.read().splitlines()
        self.assertEqual(len(lines), 2)
        row = dict(zip(lines[0].split("\t"), lines[1].split("\t")))
        self.assertEqual((row["verdict"], row["count_run"], row["count_all"]), ("new", "2", "2"))
        self.assertEqual(set(row["sources"].split(",")), {"S1", "S5"})          # S1 and S5 hitting one panic share a SIG
        st = F.state()
        self.assertEqual(len(st), 1)
        rec = st[row["sig"]]
        self.assertEqual(rec["count"], 2)
        d = F.sig_dir(row["sig"])
        self.assertEqual(len(os.listdir(os.path.join(d, "input"))), 1)      # the first example's input
        self.assertTrue(os.path.isfile(os.path.join(d, "replay.txt")))
        with open(os.path.join(d, "excerpt.txt")) as f:
            self.assertIn("panicked", f.read())
        new = read_json(os.path.join(self.root, "runs", "og2-t-c1", "new-sigs.json"))
        self.assertEqual(new, {"S1/holt.parttable": [row["sig"]], "S5/layout.tier0": [row["sig"]]})

    def test_different_top_frames_are_two_sigs(self):
        r1 = {"kind": "crash", "report": report("a::b", 1, 2, 3)}
        r2 = {"kind": "crash", "report": report("a::b", 1, 2, 3).replace("read_table", "read_mbr")}
        rows, newby, probs, plants = D.run([{"host": "h", "job": job("j1"), "raw": r1},
                                            {"host": "h", "job": job("j2"), "raw": r2}], known={})
        self.assertEqual(len(rows), 2)


class Lifecycle(og2test.Og2Case):
    R = {"kind": "crash", "report": report("x::y", 1, 2, 3)}

    def dd(self, raw=None, plant=None, known=None):
        return D.run([{"host": "h", "job": job("j", plant=plant), "raw": raw or self.R}], known=known or {})

    def test_seen_known_fork_reported_fixed(self):
        rows, newby, _, _ = self.dd()
        s = rows[0]["sig"]
        self.assertEqual(rows[0]["verdict"], "new")
        self.assertEqual(newby, {("S1", "holt.parttable"): [s]})
        rows, newby, _, _ = self.dd()
        self.assertEqual((rows[0]["verdict"], rows[0]["count_all"]), ("seen", 2))
        self.assertEqual(newby, {})
        F.set_status(s, "fork-reported")
        self.assertEqual(self.dd()[0][0]["verdict"], "fork-reported")
        F.set_status(s, "fixed", commit="abcdef1")
        self.assertEqual(self.dd()[0][0]["verdict"], "fixed-seen")
        self.assertEqual(D.resolve_fixed(s, replay_failed=True), s)
        self.assertEqual(F.state()[s]["status"], "regressed")
        F.set_status(s, "fixed")
        s2 = D.resolve_fixed(s, replay_failed=False)
        self.assertEqual(s2, s + ".2")
        st = F.state()
        self.assertEqual((st[s2]["status"], st[s2]["parent"]), ("open", s))
        self.assertEqual(D.resolve_fixed(s, replay_failed=False), s + ".3")

    def test_known_tsv(self):
        from og2lib import sig
        s = sig.raw_sig(self.R)
        rows, newby, _, _ = self.dd(known={s: ("known", "H2-03")})
        self.assertEqual(rows[0]["verdict"], "known")
        self.assertEqual(newby, {})
        p = self.write("known.tsv", f"# sig status file line message note\n{s}\tknown\t-\t-\t-\tH2-03\n"
                                    "-\tknown\tholt/src/probe/ext.rs\t=x\tattempt to multiply\tD9\n")
        self.assertEqual(F.read_known(p), {s: ("known", "H2-03")})
        self.assertEqual(F.read_known(), {})            # the committed one: panic rows only (OG2-4's)

    def test_plant_findings_never_reach_the_store(self):
        rows, newby, probs, plants = self.dd(plant="parttable-gpt")
        self.assertEqual((rows, plants), ([], 1))
        self.assertFalse(os.path.exists(F.store_path()))
        with self.assertRaises(Og2Error):
            F.add([{"sig": "0" * 16, "plant": "x"}])

    def test_unsignable_finding_is_a_problem_not_a_sig(self):
        rows, newby, probs, plants = self.dd(raw={"kind": "oracle"})
        self.assertEqual(rows, [])
        self.assertEqual(len(probs), 1)

    def test_merge_findings(self):
        rows, _, _, _ = self.dd()
        other = os.path.join(self.tmp, "other")
        os.makedirs(other)
        os.environ["OG2_ROOT"] = other
        rows2, _, _, _ = self.dd(raw={"kind": "crash", "report": "thread 'm' panicked at 'zzz', src/q.rs:1:1"})
        os.environ["OG2_ROOT"] = self.root
        self.assertEqual(F.merge(other), (1, 1))
        self.assertEqual(F.merge(other), (0, 0))         # a union: twice is once
        self.assertEqual(len(F.state()), 2)

    def test_status_checked(self):
        with self.assertRaises(Og2Error):
            F.status_event("x", "bogus")
        with self.assertRaises(Og2Error):
            F.set_status("0" * 16, "fixed")


if __name__ == "__main__":
    unittest.main()
