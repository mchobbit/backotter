"""og2's ledger rows (ottergrind2.md §6): cells, verdicts, keys, t2's validate(), the hold for a t2lib without og2."""

import os
import sys
import unittest
from unittest import mock

import og2test
from og2lib import ledger as LG, read_jsonl

sys.path.insert(0, os.path.join(og2test.TESTVM, "test2"))
import t2lib  # noqa: E402
from t2lib import keys, ledger as t2ledger  # noqa: E402


def res(job, verdict, src="S1", tgt="holt.json", plant=None, wall=3600):
    return {"host": "copland", "job": {"job": job, "source": src, "target": tgt, "plant": plant, "host": "copland"},
            "result": {"job": job, "verdict": verdict, "wall_s": wall, "start": "2026-12-15T14:00:00Z",
                       "reason": None if verdict == "PASS" else "x"}}


class Rows(og2test.Og2Case):
    def inp(self):
        return LG.inputs({"holt": "code:" + "a" * 64, "rustic-bko": "ver:0.10.3+backotter.2"},
                         {"nightly": "ver:nightly-2026-10-31", "stable": "ver:1.94.1"})

    def rows(self, results, newby=None):
        return LG.rows("og2-t-c1", results, newby or {}, self.inp(), "OtterGrind2", commit="abcdef1")

    def test_verdicts_and_cells(self):
        rs = self.rows([res("a", "PASS"), res("b", "PASS"),
                        res("c", "FAIL", tgt="holt.lzma"), res("d", "HARNESS", src="S2", tgt="prop.P3-quoting"),
                        res("e", "STOPPED", src="S6", tgt="san.miri"), res("f", "FAIL", tgt="holt.probe", plant="p")],
                       {("S1", "holt.lzma"): ["0123456789abcdef"]})
        by = {r["cell"]: r for r in rs}
        self.assertEqual(set(by), {"og2:S1/holt.json", "og2:S1/holt.lzma", "og2:S2/prop.P3-quoting"})
        self.assertEqual(by["og2:S1/holt.json"]["verdict"], "PASS")
        self.assertEqual(by["og2:S1/holt.json"]["wall_s"], 7200)
        self.assertEqual((by["og2:S1/holt.lzma"]["verdict"], by["og2:S1/holt.lzma"]["fails"]),
                         ("FAIL", ["new SIG 0123456789abcdef"]))
        self.assertEqual(by["og2:S2/prop.P3-quoting"]["class"], "harness")
        for r in rs:
            self.assertEqual(LG.validate(r), [], r["cell"])
            self.assertEqual(r["origin"], f"og2:og2-t-c1:{r['cell'][4:]}")
            self.assertEqual(r["key"], keys.key(r["cell"], r["inputs"]))

    def test_t2_takes_og2_after_phase2(self):
        """Phase 2 put og2 in t2lib's FAMILIES: t2's own validate() takes og2's rows as they are."""
        r = self.rows([res("a", "PASS")])[0]
        self.assertIn("og2", t2lib.FAMILIES)
        self.assertEqual(t2ledger.FAMILIES, t2lib.FAMILIES)
        self.assertTrue(LG.family_known())
        self.assertEqual(t2ledger.validate(r), [])
        self.assertEqual(LG.validate(r), [])

    def test_hold_without_og2_family(self):
        """A t2lib without og2 (a controller not yet at Phase 2) refuses the family; og2's validate()
        takes it as known for the call only."""
        r = self.rows([res("a", "PASS")])[0]
        fam = tuple(f for f in t2lib.FAMILIES if f != "og2")
        with mock.patch.object(t2lib, "FAMILIES", fam), mock.patch.object(t2ledger, "FAMILIES", fam):
            self.assertTrue(any("family" in e for e in t2ledger.validate(r)))
            self.assertFalse(LG.family_known())
            self.assertEqual(LG.validate(r), [])
            self.assertEqual(t2ledger.FAMILIES, fam)            # restored

    def test_inputs_and_keys(self):
        h = LG.harness()
        self.assertIn("testvm/og2/og2", h)
        self.assertIn("testvm/og2/og2-host", h)
        self.assertIn("testvm/og2/og2lib/ledger.py", h)
        self.assertIn("testvm/og2/targets/**", h)
        for v in h.values():
            self.assertTrue(keys.valid_value(v), v)

    def test_holt_code_is_t2s(self):
        self.assertEqual(LG.holt_code(og2test.REPO), keys.holt_code(keys.TreeSource(og2test.REPO)))

    def test_recording(self):
        self.assertFalse(LG.recording()[0])
        self.assertTrue(LG.recording("OtterGrind2")[0])
        self.assertFalse(LG.recording("BackShot2")[0])
        self.assertFalse(LG.recording("OtterGrind2", plant=True)[0])
        with mock.patch.dict(os.environ, {"OG2_WORD": "og2-grind"}):
            self.assertTrue(LG.recording()[0])

    def test_held_then_flushed(self):
        rs = self.rows([res("a", "PASS"), res("b", "HARNESS", tgt="holt.efi")])
        ledger = os.path.join(self.mac, "ledger", "mac.jsonl")
        msgs = []
        with mock.patch.object(t2lib, "FAMILIES", tuple(f for f in t2lib.FAMILIES if f != "og2")):
            self.assertEqual(LG.write_rows("og2-t-c1", rs, mac_ledger=ledger, say=msgs.append), (0, 2, 0))
        self.assertEqual(len(read_jsonl(LG.held_path("og2-t-c1"))), 2)
        self.assertFalse(os.path.exists(ledger))
        fam = tuple(t2lib.FAMILIES) + (("og2",) if "og2" not in t2lib.FAMILIES else ())
        with mock.patch.object(t2lib, "FAMILIES", fam), mock.patch.object(t2ledger, "FAMILIES", fam):
            self.assertEqual(LG.flush("og2-t-c1", mac_ledger=ledger, say=msgs.append), 2)
            self.assertEqual(LG.flush("og2-t-c1", mac_ledger=ledger, say=msgs.append), 0)   # origins there
            rows = t2ledger.read(ledger).rows
            self.assertEqual(sorted(r["cell"] for r in rows), ["og2:S1/holt.efi", "og2:S1/holt.json"])
            self.assertEqual(LG.write_rows("og2-t-c2", rs, mac_ledger=ledger, say=msgs.append), (2, 0, 0))


if __name__ == "__main__":
    unittest.main()
