"""OG2-11a's local proof (ottergrind2.md §16), with real cargo builds on plant copies; skipped unless
OG2_CARGO=1 (it builds holt, rescue and og2-targets offline on stable: several minutes).

One overlaid copy holds four S1 plants (s1-mountinfo, s1-holt-overlay-udev, s1-rescue-esc,
s1-rescue-overlay) and a second plant in mounts.rs (tests/plants/og2-11a-crypttab.diff); a clean
overlaid copy holds none.  Each plant's reproducer goes through og2-replay in the plant copy,
and its output becomes a plant finding in a prove store (never findings.jsonl, §10).  Then:
- `og2 regress` writes each SIG's test in the plant copy: it fails there, and the same test in
  the clean copy passes (holt pub, holt pub(crate), rescue pub, rescue private: S1's kinds);
- `og2 replay` replays each S1 kind (fixture, holt test, holt lib test, rescue test, rescue lib
  test) at least once, and the replay host job's suites run them too;
- the two mounts.rs plants, found as 5 SIGs (unescape reached by four callers, parse_crypttab),
  make one bundle; one fix (the unescape plant reverted) and the sweep closes the other
  unescape SIGs and leaves parse_crypttab's open; the second fix and sweep close it.
Copies and cargo's target dirs live in OG2_LOCAL/proof-11a (default ~/backotter-work/og2-local),
never in the repo; a pass removes them (7.7 GB), a failure leaves them to look at.
"""

import os
import shutil
import subprocess
import sys
import unittest

import og2test
from og2lib import OG2_DIR, bundle as BU, file_sha256, findings as F, local as LC, plants as PL, regress as RG, rm as RM
from og2lib import sig as S

REPO = og2test.REPO
APPLY = os.path.join(OG2_DIR, "overlay", "apply.sh")
PLANTS = ("s1-mountinfo", "s1-holt-overlay-udev", "s1-rescue-esc", "s1-rescue-overlay")
SECOND = os.path.join(og2test.HERE, "plants", "og2-11a-crypttab.diff")
# holt's lib tests build on Linux only (src/ovlorigin.rs's tests call a Linux-only fn): off Linux a
# holt module test (a pub(crate) parser's) cannot run, and says so ("error"), never "pass"
HOLT_LIB = sys.platform.startswith("linux")


def text_arm(name, b):
    return bytes([RG.text_arms().index(name)]) + b


# (plant, target, input): each plant's reproducer (targets/tests/plants.rs) and the unescape
# plant's other callers
FINDINGS = (
    ("s1-mountinfo", "holt.text", text_arm("mounts::parse_mountinfo", b"22 1 8:1 / /mnt/a\\040 rw - ext4 /dev/sda1 rw\n")),
    ("s1-mountinfo", "holt.text", text_arm("mounts::parse_fstab", b"/dev/sda1 /mnt/a\\040 ext4 defaults 0 0\n")),
    ("s1-mountinfo", "holt.text", text_arm("mounts::parse_swaps",
                                           b"Filename Type Size Used Priority\n/swap\\040 file 1024 0 -2\n")),
    ("s1-mountinfo", "holt.text", text_arm("mounts::unescape", b"/mnt/a\\040")),
    ("og2-11a-crypttab", "holt.text", text_arm("mounts::parse_crypttab", b"luks /dev/sda2\n")),
    ("s1-holt-overlay-udev", "holt.text", text_arm("blockdev::parse_udev*", b"E:ID_FS_TYPE=ext4\nS:\n")),
    ("s1-rescue-esc", "rescue.text_secrets", b"\x00\x40a\x1b]0;title\x07b\n"),
    ("s1-rescue-overlay", "rescue.repo_restore", b"\x03\x00{\"event\":\"end\"}"),
)


@unittest.skipUnless(os.environ.get("OG2_CARGO") == "1", "OG2_CARGO=1: real cargo builds on plant copies")
class Proof11a(og2test.Og2Case):
    def sh(self, *argv):
        r = subprocess.run(argv, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, f"{argv}: {r.stdout}{r.stderr}")

    def copies(self):
        base = os.path.join(LC.local_dir(), "proof-11a")
        os.makedirs(base, exist_ok=True)
        pc, cc = os.path.join(base, "plants"), os.path.join(base, "clean")
        for d in (pc, cc):
            shutil.rmtree(d, ignore_errors=True)
        args = []
        for p in PLANTS:
            args += ["--plant", p]
        self.sh("sh", APPLY, "--from", REPO, pc, *args)
        self.sh("patch", "-s", "-p1", "-d", pc, "-i", SECOND)
        self.sh("sh", APPLY, "--from", REPO, cc)
        return pc, cc

    def repo_regress(self):
        """{path: sha256} of what `og2 regress` writes in a tree, in the checkout (real findings' tests)."""
        out = {}
        for c in ("holt", "rescue"):
            t = os.path.join(REPO, c, "tests")
            ps = [os.path.join(t, "og2_regress.rs")]
            ps += [os.path.join(d, n) for d, _, ns in os.walk(os.path.join(t, "fixtures", "og2")) for n in ns]
            out.update((p, file_sha256(p)) for p in ps if os.path.exists(p))
        return out

    def test_proof(self):
        before = self.repo_regress()
        pc, cc = self.copies()
        runner = LC.Runner()
        store = PL.open_store("prove-og2-11a", PLANTS + ("og2-11a-crypttab",))
        binp, _ = LC.replay_bin(pc, runner)
        sigs = {}                      # SIG -> plant
        tmp = os.path.join(self.tmp, "in")
        os.makedirs(tmp)
        for i, (plant, target, data) in enumerate(FINDINGS):
            p = os.path.join(tmp, f"crash-{i}")
            with open(p, "wb") as f:
                f.write(data)
            res, out = LC.run_input(binp, target.split(".")[1], p, runner)
            self.assertEqual(res, "fail", f"{plant} {target}: the plant copy should fail:\n{LC.tail(out, 30)}")
            raw, fields, s = S.of({"kind": "crash", "report": out})
            self.assertNotIn(s, sigs, f"{plant}: {fields}")
            sigs[s] = plant
            ev = F.new_event(s, dict(raw, summary=LC.tail(out, 1)[:150]), fields,
                             {"run": "prove-og2-11a", "job": f"prove-{plant}", "source": "S1", "target": target}, "mac")
            ev["plant"] = plant
            F.add([ev], store)
            F.write_sig_dir(s, {"input": f"crash-{i}"}, tmp, store)
            with open(os.path.join(F.sig_dir(s, store), "min.json"), "w") as f:
                f.write("{}")
        self.assertEqual(len(sigs), len(FINDINGS))

        # og2 regress: each test fails with the plant ...
        kinds = set()
        for s, plant in sigs.items():
            r = RG.regress(s, pc, store, runner, binp=binp)
            with open(os.path.join(F.sig_dir(s, store), "regress.log")) as f:
                log = f.read()[-3000:]
            where = r["test"]["where"] if r["test"] else "fixture"
            kinds.add((r["crate"], where))
            if r["crate"] == "holt" and where == "lib" and not HOLT_LIB:
                self.assertEqual(r["results"], {"fixture": "fail", "test": "error"}, f"{plant} {s}: {r}\n{log}")
                continue
            self.assertTrue(r["fails"], f"{plant} {s}: {r}\n{log}")
            self.assertFalse(r["error"], f"{plant} {s}: {r}")
        self.assertTrue({("holt", "test"), ("holt", "lib"), ("rescue", "test"), ("rescue", "lib")} <= kinds, kinds)
        # ... and passes without it
        cbin, _ = LC.replay_bin(cc, runner)
        for s in sigs:
            RG.regress(s, cc, store, do_check=False)
        res = RM.replay([F.state(store)[s] for s in sigs], cc, store, runner, cbin)
        holt_lib = {s for s in sigs if (RG.record(s, store).get("test") or {}).get("where") == "lib"
                    and RG.record(s, store)["crate"] == "holt"}
        want = {s: "error" if s in holt_lib and not HOLT_LIB else "pass" for s in sigs}
        self.assertEqual({s: r["result"] for s, r in res.items()}, want, res)
        self.assertTrue(all(r["fixture"] == "pass" for r in res.values()))
        # og2 replay runs each S1 kind once: fixtures, holt and rescue tests, pub and module ones
        keep = os.path.join(self.tmp, "keep")
        os.makedirs(keep)
        rows = RM.host_replay(cc, keep, runner, binp=cbin)
        got = {(r["crate"], r["kind"]) for r in rows if r["result"] == "pass" and r["sig"] in sigs}
        self.assertEqual(got, {("holt", "fixture"), ("rescue", "fixture"), ("holt", "test"), ("rescue", "test"),
                               ("rescue", "lib")} | ({("holt", "lib")} if HOLT_LIB else set()), rows)
        bad = [r for r in rows if r["result"] != "pass" and not (r["crate"] == "holt" and r["kind"] == "lib"
                                                               and not HOLT_LIB)]
        self.assertFalse(bad, rows)

        # two plants in mounts.rs, 5 SIGs: one bundle
        for s in sigs:            # regress.json back to the plant copy (the bundle's tree)
            RG.regress(s, pc, store, do_check=False)
        out = BU.make(1, root=store, tree=pc, do_regress=False)
        mb = [b for b in out["bundles"] if b["file"] == "holt/src/mounts.rs"]
        self.assertEqual(len(mb), 1, out)
        mounts = {s for s, p in sigs.items() if p in ("s1-mountinfo", "og2-11a-crypttab")}
        self.assertEqual(set(mb[0]["sigs"]), mounts)
        self.assertEqual(len(mb[0]["cks"]), 2)
        self.assertEqual(BU.check_handoff(mb[0]["handoff"]), [])
        # one fix: the unescape plant out; the sweep closes its 4 SIGs and leaves crypttab's open
        self.sh("patch", "-s", "-R", "-p1", "-d", pc, "-i", os.path.join(OG2_DIR, "plants", "s1-mountinfo.diff"))
        sw = RM.sweep("holt/src/mounts.rs", pc, store, runner, commit="fix-1", bundle=mb[0]["id"], binp=None)
        unesc = {s for s, p in sigs.items() if p == "s1-mountinfo"}
        self.assertEqual(set(sw["closed"]), unesc, sw)
        crypt = [s for s, p in sigs.items() if p == "og2-11a-crypttab"]
        self.assertEqual(sw["still_open"], crypt)
        st = F.state(store)
        self.assertEqual({st[s]["status"] for s in unesc}, {"fixed"})
        self.assertEqual(st[crypt[0]]["status"], "open")
        # the second fix closes the rest
        self.sh("patch", "-s", "-R", "-p1", "-d", pc, "-i", SECOND)
        sw2 = RM.sweep("holt/src/mounts.rs", pc, store, runner, commit="fix-2")
        self.assertEqual(sw2["closed"], crypt)
        self.assertEqual(F.state(store)[crypt[0]]["fixed_by"], "sweep")
        # nothing reached the loop's books, nothing the checkout
        self.assertFalse(os.path.exists(F.store_path()))
        self.sh("sh", APPLY, "--guard", REPO)
        self.assertEqual(self.repo_regress(), before)
        for d in (pc, cc):                              # passed: the copies and their cargo dirs go
            for k in ("target", "test"):
                shutil.rmtree(os.path.join(LC.local_dir(), f"{k}-{LC.key_of(d)}"), ignore_errors=True)
        shutil.rmtree(os.path.join(LC.local_dir(), "proof-11a"), ignore_errors=True)


if __name__ == "__main__":
    unittest.main()
