"""Plants, `og2 prove`, the prove store and the guards (ottergrind2.md §4, §4.1, §10, §15).

A test plant of each kind (tests/plants/): selftest-patch, a patch on a copy of a fake og2-wt whose
harness (og2's `noop` class running holt/check.py) panics when it is planted; selftest-wrap, a
wrapper around a stand-in restic-bko in a fake round (its SHA256SUMS as build-round.sh writes it),
run by harness-mtime.sh under `sudo -n sh -c`: the tests' stand-in sudo, or the real one with
OG2_TEST_SUDO=1 where `sudo -n true` works (no password; everything stays in the temp dir and no
root-owned file is left).  No host is asked."""

import contextlib
import glob
import io
import json
import os
import shutil
import subprocess
import unittest
from unittest import mock

import og2test
from og2lib import (Og2Error, dedup as D, dispatch as DP, file_sha256, findings as F, forkitem as FI, guard as G,
                    hostrun as H, jobs as J, local as LC, plants as PL, read_json, read_jsonl, sig as SIG, write_json)

FIX = os.path.join(og2test.HERE, "plants")
CHECK_PY = """import sys

ENTRY_SIZE_MIN = 128
if ENTRY_SIZE_MIN < 128:
    sys.stderr.write("thread 'main' panicked at src/parttable.rs:210:9:\\n"
                     "range end index 128 out of range for slice of length 127\\n"
                     "stack backtrace:\\n   0: rust_begin_unwind\\n   1: bko_holt::parttable::read_gpt\\n"
                     "             at ./src/parttable.rs:210:9\\n")
    sys.exit(101)
print("check: entry size", ENTRY_SIZE_MIN)
"""
OVERLAY_LINE = "#[doc(hidden)] pub mod fuzz_api; // OG2-OVERLAY\n"
LOCK = '# lock\n[[package]]\nname = "bko-holt"\nversion = "0.2.6"\n\n[[package]]\nname = "other"\nversion = "0.2.6"\n'


def real_sudo_ok():
    if os.environ.get("OG2_TEST_SUDO") != "1":
        return False
    try:
        return subprocess.run(["sudo", "-n", "true"], capture_output=True, timeout=10).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


class PlantCase(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        self.pdir = os.path.join(self.tmp, "plants")
        os.makedirs(self.pdir)
        for f in ("selftest-patch.diff", "selftest-wrap.wrap"):
            shutil.copy2(os.path.join(FIX, f), os.path.join(self.pdir, f))
        self.spec("selftest-patch", kind="patch", harness="noop", target="selftest.parttable", source="S1",
                  budget_slot_min=2, canary=False,
                  params={"cmd": ["python3", "{tree}/holt/check.py"], "crash_on_fail": True},
                  expect={"kind": "crash", "class": "panic", "message": "out of range",
                          "frames": ["src/parttable.rs::read_gpt"]})
        self.spec("selftest-wrap", kind="wrap", tool="restic", harness="noop", target="selftest.mtime",
                  source="S2bb", budget_slot_min=2, canary=False,
                  params={"cmd": ["sh", os.path.join(FIX, "harness-mtime.sh"), "{tool:restic}", "{ram}/target"]},
                  expect={"kind": "oracle", "oracle": "fsmeta", "path": "mtime"})
        self.tree = self.fake_wt(os.path.join(self.tmp, "og2-wt"))
        self.round = self.fake_round(os.path.join(self.tmp, "work", "roundT1"))
        self.restic = os.path.join(self.round, "bin", "linux", "restic-bko")
        if not real_sudo_ok():                     # the stand-in sudo first in PATH
            b = os.path.join(self.tmp, "bin")
            os.makedirs(b)
            shutil.copy2(os.path.join(FIX, "sudo.fake"), os.path.join(b, "sudo"))
            p = mock.patch.dict(os.environ, {"PATH": b + os.pathsep + os.environ.get("PATH", "")})
            p.start()
            self.addCleanup(p.stop)

    def spec(self, name, **kw):
        write_json(os.path.join(self.pdir, f"{name}.json"), kw)

    def fake_wt(self, d, overlaid=True):
        self.write("holt/check.py", CHECK_PY, d)
        self.write("holt/Cargo.toml", '[package]\nname = "bko-holt"\nversion = "0.2.6"\n\n[dependencies]\n'
                   'x = { version = "0.2.6" }\n', d)
        self.write("holt/Cargo.lock", LOCK, d)
        self.write("holt/src/lib.rs", "pub mod a;\n" + (OVERLAY_LINE if overlaid else ""), d)
        self.write("rescue/Cargo.toml", '[package]\nname = "bko-rescue"\nversion = "0.1.0"\n', d)
        self.write("rescue/src/lib.rs", "pub mod b;\n", d)
        self.write("testvm/og2/targets/Cargo.lock", LOCK, d)
        return d

    def fake_round(self, d, arm=False):
        sub = "linux-arm64" if arm else "linux"
        os.makedirs(os.path.join(d, "bin", sub))
        for n in ("restic-bko", "rustic-bko"):
            p = os.path.join(d, "bin", sub, n)
            shutil.copy2(os.path.join(FIX, "restic-bko.fake"), p)
            if n == "rustic-bko":
                with open(p, "a") as f:
                    f.write("# rustic\n")
        top = os.path.join(d, "bin", sub) if arm else os.path.join(d, "bin")
        with open(os.path.join(top, "SHA256SUMS"), "w") as f:
            for n in ("restic-bko", "rustic-bko"):
                rel = n if arm else f"./{sub}/{n}"
                f.write(f"{file_sha256(os.path.join(d, 'bin', sub, n))}  {rel}\n")
        return d


class EveryPlantApplies(og2test.Og2Case):
    def test_no_plant_expects_a_number_in_a_crash_message(self):
        """A SIG's message has its numbers out (N): an expect with one would never match."""
        n = 0
        for name, spec, _ in PL.listing(PL.plants_dir()):
            want = ((spec or {}).get("expect") or {}).get("message")
            if want and spec["expect"].get("kind") == "crash":
                self.assertEqual(SIG.norm_message(want), want, name)
                n += 1
        self.assertGreater(n, 2)

    def test_every_diff_applies_to_an_overlaid_copy(self):
        """A holt or rescue change that breaks a plant shows here, not on the farm: each plants/*.diff (and
        the og2-11a proof's) by apply.sh's own patch call, on an overlaid copy of this tree."""
        tree = og2test.REPO
        if not LC.overlaid(tree):                               # (og2-wt is overlaid already)
            tree = os.path.join(self.tmp, "copy")
            r = subprocess.run(["sh", os.path.join(og2test.OG2_DIR, "overlay", "apply.sh"), "--from", og2test.REPO,
                                tree], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        diffs = sorted(glob.glob(os.path.join(og2test.OG2_DIR, "plants", "*.diff")))
        self.assertGreater(len(diffs), 25)
        bad = {}
        for d in diffs + [os.path.join(FIX, "og2-11a-crypttab.diff")]:
            with open(d, "rb") as f:
                r = subprocess.run(["patch", "-p1", "-s", "--forward", "--dry-run", "-d", tree], stdin=f,
                                   capture_output=True, text=True)
            if r.returncode or G.patch_refusal(d):
                bad[os.path.basename(d)] = G.patch_refusal(d) or (r.stdout + r.stderr).strip()[-300:]
        self.assertEqual(bad, {}, "re-port these plants (then plants/check-local.sh)")


class Guards(PlantCase):
    def test_round_tools_pass_and_a_tampered_one_is_refused(self):
        self.assertIsNone(G.tool_refusal("restic", self.restic))
        arm = self.fake_round(os.path.join(self.tmp, "work", "roundT1arm64"), arm=True)
        self.assertIsNone(G.tool_refusal("rustic", os.path.join(arm, "bin", "linux-arm64", "rustic-bko")))
        with open(self.restic, "a") as f:
            f.write("# changed\n")
        self.assertIn("is not the round's", G.tool_refusal("restic", self.restic))

    def test_wrap_relative_and_off_round_paths_refused(self):
        w = os.path.join(self.round, "bin", "linux", "restic-bko.wrap")
        shutil.copy2(self.restic, w)
        self.assertIn("wrapper", G.tool_refusal("restic", w))
        self.assertIn("absolute", G.tool_refusal("restic", "bin/restic-bko"))
        stray = os.path.join(self.tmp, "restic-bko")
        shutil.copy2(self.restic, stray)
        self.assertIn("not in a round", G.tool_refusal("restic", stray))
        extra = os.path.join(self.round, "bin", "linux", "restic-extra")
        shutil.copy2(self.restic, extra)
        self.assertIn("listed in no SHA256SUMS", G.tool_refusal("restic", extra))
        # dispatch on a controller without the round: the shape only
        self.assertIsNone(G.tool_refusal("restic", "/nowhere/roundX/bin/linux/restic-bko", need_file=False))

    def nonplant(self, **kw):
        j = J.make_job("og2-t-c1", 1, "S1", "S1", J.unit("noop", "t.noop"), 1, "local", 60,
                       tools={"restic": self.restic})
        j.update(kw)
        return j

    def test_nonplant_job_dirs(self):
        keep, ram = os.path.join(self.tmp, "keep"), os.path.join(self.tmp, "ramd")
        os.makedirs(keep)
        os.makedirs(ram)
        self.assertEqual(G.job_refusals(self.nonplant(), keep, ram), [])
        shutil.copy2(self.restic, os.path.join(ram, "restic-bko"))          # the round's, copied for a guest
        self.assertEqual(G.job_refusals(self.nonplant(), keep, ram), [])
        self.write("x/old.wrap", "#!/bin/sh\n", keep)
        self.assertTrue(any("wrapper" in w for w in G.job_refusals(self.nonplant(), keep, ram)))
        os.remove(os.path.join(keep, "x", "old.wrap"))
        self.write("rustic-bko", "#!/bin/sh\necho not the round\n", ram)
        self.assertTrue(any("not the round's" in w for w in G.job_refusals(self.nonplant(), keep, ram)))

    def test_nonplant_job_fields_and_trees(self):
        self.assertTrue(G.job_refusals(self.nonplant(plant_real={"restic": self.restic})))
        self.assertTrue(G.job_refusals(self.nonplant(wt=os.path.join(self.tmp, "plant-x"))))
        self.write("holt/src/a.rs", "// OG2-PLANT: leaked\n", self.tree)
        why = G.job_refusals(self.nonplant(), default_tree=self.tree)
        self.assertTrue(any("leaked plant" in w for w in why), why)

    def test_plant_job_wrapper_rules(self):
        keep = os.path.join(self.tmp, "keep")
        spec = PL.load("selftest-wrap", self.pdir)
        w = PL.install_wrap(spec, keep, self.restic)
        j = self.nonplant(plant="selftest-wrap", plant_kind="wrap", plant_real={"restic": self.restic},
                          plant_sha256=file_sha256(w))
        j["tools"]["restic"] = w
        self.assertEqual(G.job_refusals(j, keep), [])
        j2 = dict(j, tools={"restic": os.path.join(self.tmp, "elsewhere.wrap")})
        self.assertTrue(any("not its wrapper" in x for x in G.job_refusals(j2, keep)))
        with open(w, "a") as f:
            f.write("rm -rf /nothing\n")
        self.assertTrue(any("changed since" in x for x in G.job_refusals(j, keep)))
        shutil.copy2(spec["file"], w)                                          # the template, not filled in
        self.assertTrue(any("filled-in" in x for x in G.job_refusals(dict(j, plant_sha256=None), keep)))

    def test_dispatch_refuses_plants_and_wrappers(self):
        self.assertEqual(G.dispatch_refusals(self.nonplant()), [])
        self.assertTrue(G.dispatch_refusals(self.nonplant(plant="x")))
        self.assertTrue(G.dispatch_refusals(self.nonplant(tools={"restic": "/a/roundR/bin/linux/restic-bko.wrap"})))
        rc, _, err = og2test.run_cli(["dispatch", "1", "--no-sync", "--tools",
                                      f"restic={self.restic}.wrap"])
        self.assertEqual(rc, 2)
        self.assertIn("wrapper", err)

    def test_dispatcher_does_not_start_a_refused_job(self):
        from og2lib import lanes as L
        p = DP.Planner(L.Table(), ["chopin"], {"S1": 1.0}, "og2-t-c1", 1, 1e12, 1e12, classes=("fuzz",),
                       tools={"restic": "/a/roundR/bin/linux/restic-bko.wrap"})
        rem = og2test.FakeRemote()
        t = [1000.0]
        said = []
        d = DP.Dispatcher(p, rem, ["chopin"], "og2-t-c1", self.mac, poll=1, clock=lambda: t[0],
                          sleep=lambda s: t.__setitem__(0, t[0] + 1e13), say=said.append,
                          alive=lambda pid: False)
        d.run_loop()
        self.assertFalse([c for c in rem.calls if c[0] == "start"])
        self.assertTrue(any("refused" in s for s in said))

    def test_og2_host_refuses_before_the_first_call(self):
        j = self.nonplant(params={"cmd": ["sh", "-c", "echo ran >{keep}/ran"]})
        j["tools"] = {"restic": self.restic + ".wrap"}
        p = os.path.join(self.host_root, "runs", j["run"], j["job"], "job.json")
        write_json(p, j)
        res = H.run_job(p, poll=0.05)
        self.assertEqual(res["verdict"], "HARNESS")
        self.assertTrue(res["reason"].startswith("refused:"), res["reason"])
        self.assertFalse(os.path.exists(os.path.join(os.path.dirname(p), "ran")))
        with open(self.restic, "a") as f:
            f.write("# not the round's any more\n")
        j["tools"] = {"restic": self.restic}
        j["job"] = "j2"
        j["wear_tag"] = J.wear_tag(j["run"], "j2")
        p2 = os.path.join(self.host_root, "runs", j["run"], "j2", "job.json")
        write_json(p2, j)
        res = H.run_job(p2, poll=0.05)
        self.assertIn("is not the round's", res["reason"])
        self.assertFalse(os.path.exists(os.path.join(os.path.dirname(p2), "ran")))

    def test_plant_and_wrap_file_rules(self):
        bad = self.write("p/ctx.diff", "--- a/holt/x.rs\n+++ b/holt/x.rs\n@@ -1 +1 @@\n // OG2-PLANT\n-a\n+b\n")
        self.assertIn("no added line", G.patch_refusal(bad))
        out = self.write("p/out.diff", "--- a/testvm/x\n+++ b/testvm/x\n@@ -1 +1 @@\n-a\n+b // OG2-PLANT\n")
        self.assertIn("outside holt/", G.patch_refusal(out))
        self.write("p/nomark.wrap", "#!/bin/sh\n@OG2_REAL@ \"$@\"\n")
        self.write("p/noreal.wrap", "#!/bin/sh\n# OG2-PLANT\nrestic-bko \"$@\"\n")
        names = dict(G.plant_files(os.path.join(self.tmp, "p")))
        self.assertEqual(sorted(names), ["ctx.diff", "nomark.wrap", "noreal.wrap", "out.diff"])
        self.assertEqual(G.plant_files(self.pdir), [])
        self.assertEqual(G.plant_files(os.path.join(og2test.OG2_DIR, "plants")), [])   # og2's own plants
        ap = self.write("APPEND", "# c\nholt/src/lib.rs\tpub mod x; // OG2-OVERLAY\nholt/src/lib.rs\tpub mod y;\n")
        self.assertEqual(len(G.overlay_lines(ap)), 1)


class Preflight(PlantCase):
    def run_pf(self, checkout, *extra):
        r = subprocess.run(["python3", os.path.join(og2test.OG2_DIR, "preflight-og2"), "--checkout", checkout,
                            "--hosts", "chopin", "--json", *extra], capture_output=True, text=True)
        return r.returncode, {x["check"]: x for x in json.loads(r.stdout)}

    def checkout(self):
        d = os.path.join(self.tmp, "co")
        self.write("holt/src/lib.rs", "pub mod a;\n", d)
        self.write("rescue/src/lib.rs", "pub mod b;\n", d)
        for f in ("selftest-patch.diff", "selftest-patch.json"):
            os.makedirs(os.path.join(d, "testvm", "og2", "plants"), exist_ok=True)
            shutil.copy2(os.path.join(self.pdir, f), os.path.join(d, "testvm", "og2", "plants", f))
        self.write("testvm/og2/overlay/APPEND", "holt/src/lib.rs\tpub mod z; // OG2-OVERLAY\n", d)
        subprocess.run(["git", "init", "-q", d], check=True)
        return d

    def test_green_then_each_leak_fails(self):
        d = self.checkout()
        os.makedirs(os.path.join(self.root, "host-check"))
        write_json(os.path.join(self.root, "host-check", "chopin.json"), {"t": "2099-01-01T00:00:00Z", "ok": True})
        rc, r = self.run_pf(d)
        self.assertEqual(rc, 0, r)
        self.assertEqual(r["og2:leaks"]["status"], "PASS")
        for rel, text, check in (("holt/src/x.rs", "// OG2-PLANT\n", "og2:leaks"),
                                 ("rescue/src/y.rs", "pub mod fuzz_api; // OG2-OVERLAY\n", "og2:leaks"),
                                 ("testvm/tools/restic-bko.wrap", "#!/bin/sh\n", "og2:wrap-files"),
                                 ("testvm/og2/plants/bad.diff", "--- a/holt/x\n+++ b/holt/x\n@@ -1 +1 @@\n-a\n+b\n",
                                  "og2:plants")):
            p = self.write(rel, text, d)
            rc, r = self.run_pf(d)
            self.assertEqual((rc, r[check]["status"]), (1, "FAIL"), (rel, r[check]))
            os.remove(p)

    def test_host_check_age_and_og2_wt_leak(self):
        d = self.checkout()
        rc, r = self.run_pf(d)
        self.assertEqual(r["og2:host-check:chopin"]["status"], "FAIL")
        write_json(os.path.join(self.root, "host-check", "chopin.json"), {"t": "2020-01-01T00:00:00Z", "ok": True})
        rc, r = self.run_pf(d)
        self.assertIn("older than 7 days", r["og2:host-check:chopin"]["detail"])
        self.write("holt/src/z.rs", "// OG2-PLANT\n", self.tree)
        rc, r = self.run_pf(d)
        self.assertEqual(r["og2:wt"]["status"], "FAIL")

    def test_phase2_preflight_og2(self):
        """Phase 2 applied phase2/preflight-og2.diff: testvm/ottergrind/preflight has --og2, runs the
        same eight checks without it, and its check_og2 takes preflight-og2's lines (preflight itself
        is not run: it asks the hosts)."""
        import argparse
        import importlib.machinery
        import importlib.util
        live = os.path.join(og2test.TESTVM, "ottergrind", "preflight")
        loader = importlib.machinery.SourceFileLoader("pf_og2", live)
        m = importlib.util.module_from_spec(importlib.util.spec_from_loader("pf_og2", loader))
        loader.exec_module(m)
        m.REPO = og2test.REPO
        m.check_og2(argparse.Namespace())
        self.assertIn("og2:leaks", [x["check"] for x in m.results])
        with open(live) as f:
            text = f.read()
        self.assertIn("checks = [check_git, check_tracked, check_tools, check_work, check_forks, check_notify, "
                      "check_hosts, check_claim]\n    if a.og2:\n        checks.append(check_og2)", text)
        self.assertIn('ap.add_argument("--og2", action="store_true"', text)
        # what Phase 2 applied is the reviewed diff: reversed, it still applies
        d = os.path.join(self.tmp, "pf")
        os.makedirs(os.path.join(d, "testvm", "ottergrind"))
        shutil.copy2(live, os.path.join(d, "testvm", "ottergrind", "preflight"))
        with open(os.path.join(og2test.OG2_DIR, "phase2", "preflight-og2.diff"), "rb") as f:
            r = subprocess.run(["patch", "-p1", "-R", "--dry-run", "-d", d], stdin=f, capture_output=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_og2_preflight_word(self):
        rc, _, _ = og2test.run_cli(["preflight", "--checkout", self.checkout(), "--hosts", "chopin"])
        self.assertEqual(rc, 1)                       # no host-check result: FAIL


class Prove(PlantCase):
    def prove(self, *argv):
        return og2test.run_cli(["prove", *argv, "--local", "--plants", self.pdir, "--no-sync"])

    def test_make_copy_overlay_patch_and_suffix(self):
        bare = self.fake_wt(os.path.join(self.tmp, "bare"), overlaid=False)
        ov = os.path.join(self.tmp, "ov")
        self.write("holt/fuzz_api.rs", "pub fn x() {}\n", ov)
        spec = PL.load("selftest-patch", self.pdir)
        c = PL.make_copy(spec, bare, overlay=ov, dest=os.path.join(self.tmp, "plant-selftest-patch"))
        cp = c["path"]
        self.assertEqual(c["versions"], {"bko-holt": "0.2.6+og2plant", "bko-rescue": "0.1.0+og2plant"})
        with open(os.path.join(cp, "holt", "Cargo.toml")) as f:
            toml = f.read()
        self.assertIn('version = "0.2.6+og2plant"', toml)
        self.assertIn('x = { version = "0.2.6" }', toml)                 # only [package]'s
        for lock in ("holt/Cargo.lock", "testvm/og2/targets/Cargo.lock"):
            with open(os.path.join(cp, lock)) as f:
                text = f.read()
            self.assertIn('name = "bko-holt"\nversion = "0.2.6+og2plant"', text)
            self.assertIn('name = "other"\nversion = "0.2.6"', text)
        with open(os.path.join(cp, "holt", "src", "lib.rs")) as f:
            self.assertIn("OG2-OVERLAY", f.read())
        self.assertTrue(G.tree_plants(cp))
        self.assertEqual(G.tree_plants(bare), [])                         # the source is untouched
        with open(os.path.join(bare, "holt", "Cargo.toml")) as f:
            self.assertNotIn("og2plant", f.read())
        with self.assertRaises(Og2Error):
            PL.make_copy(spec, cp, overlay=ov, dest=os.path.join(self.tmp, "plant-again"))   # planted already

    def test_a_bare_copy_goes_through_apply_sh(self):
        """A tree without the overlay: overlay/apply.sh COPY --plant NAME (OG2-4's) does overlay and plant."""
        ov = os.path.join(self.tmp, "overlay")                            # beside self.pdir (tmp/plants)
        self.write("apply.sh", '#!/bin/sh\nset -eu\nd=$1\nn=$3\necho "$*" >"$d/../apply-args"\n'
                   'echo "pub mod fuzz_api; // OG2-OVERLAY" >>"$d/holt/src/lib.rs"\n'
                   'patch -p1 -s --forward -d "$d" <"$(dirname "$0")/../plants/$n.diff"\necho "apply.sh: done"\n', ov)
        bare = self.fake_wt(os.path.join(self.tmp, "bare"), overlaid=False)
        spec = PL.load("selftest-patch", self.pdir)
        c = PL.make_copy(spec, bare, overlay=ov, dest=os.path.join(self.tmp, "cp", "plant-selftest-patch"))
        with open(os.path.join(self.tmp, "cp", "apply-args")) as f:
            self.assertIn("--plant selftest-patch", f.read())
        self.assertEqual(c["overlay"], {"apply.sh": "apply.sh: done"})
        self.assertTrue(G.tree_plants(c["path"]))

    def test_apply_sh_plant_only(self):
        """og2-wt is always overlaid: apply.sh --plant-only puts the patch alone on such a copy."""
        script = os.path.join(og2test.OG2_DIR, "overlay", "apply.sh")
        diff = os.path.join(self.pdir, "selftest-patch.diff")

        def sh(*a):
            return subprocess.run(["sh", script, *a], capture_output=True, text=True)
        bare = self.fake_wt(os.path.join(self.tmp, "bare"), overlaid=False)
        r = sh("--plant-only", diff, bare)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("not overlaid", r.stderr)
        cp = self.fake_wt(os.path.join(self.tmp, "cp"))
        r = sh("--plant-only", diff, cp)
        self.assertEqual(r.returncode, 0, r.stderr)
        with open(os.path.join(cp, "holt", "src", "lib.rs")) as f:
            self.assertEqual(f.read().count("OG2-OVERLAY"), 1)                # the overlay kept, not redone
        self.assertTrue(G.tree_plants(cp))
        self.assertEqual(sh("--guard", cp).returncode, 1)
        r = sh("--plant-only", diff, cp)
        self.assertEqual(r.returncode, 1)
        self.assertIn("holds a plant already", r.stderr)
        out = os.path.join(self.pdir, "outside.diff")
        with open(diff) as f, open(out, "w") as g:
            g.write(f.read().replace("holt/check.py", "testvm/check.py"))
        cp2 = self.fake_wt(os.path.join(self.tmp, "cp2"))
        r = sh("--plant-only", out, cp2)
        self.assertEqual(r.returncode, 1)
        self.assertIn("outside holt/ and rescue/", r.stderr)
        self.assertEqual(sh("--plant-only", "no-such-plant", cp2).returncode, 2)

    def test_patch_plant_found_recorded_and_cleaned(self):
        rc, out, err = self.prove("selftest-patch", "--from", self.tree, "--run", "prove-t1")
        self.assertEqual(rc, 0, out + err)
        self.assertIn("found", out)
        self.assertFalse(os.path.exists(os.path.join(self.host_root, "plant-selftest-patch")))
        proof = read_jsonl(PL.proofs_path())[-1]
        self.assertEqual((proof["plant"], proof["found"], proof["cleaned"], proof["kind"]),
                         ("selftest-patch", True, True, "patch"))
        self.assertEqual(proof["versions"]["bko-holt"], "0.2.6+og2plant")
        store = PL.store_dir("prove-t1")
        ev = read_jsonl(os.path.join(store, "findings.jsonl"))
        self.assertEqual([(e["ev"], e["sig"], e["plant"]) for e in ev], [("new", proof["sig"], "selftest-patch")])
        self.assertTrue(os.path.isfile(os.path.join(store, "hosts", proof["host"], "prove-selftest-patch",
                                                    "prove.json")))
        self.assertFalse(os.path.exists(F.store_path()))                 # never OG2_ROOT/findings.jsonl
        self.assertEqual(G.tree_plants(self.tree), [])

    def test_a_plant_that_does_not_apply_leaves_no_copy(self):
        self.write("holt/check.py", "print('changed')\n", self.tree)
        cp = os.path.join(self.host_root, "plant-selftest-patch")
        out = PL.prove_here("selftest-patch", "prove-na", self.pdir, src=self.tree, poll=0.05)
        self.assertEqual((out["verdict"], out["found"], out["cleaned"]), ("HARNESS", False, True), out)
        self.assertIn("does not apply", out["reason"])
        self.assertFalse(os.path.exists(cp))
        with mock.patch.object(PL.shutil, "rmtree"):             # a copy that stays is said
            out = PL.prove_here("selftest-patch", "prove-nb", self.pdir, src=self.tree, poll=0.05)
        self.assertTrue(os.path.exists(cp))
        self.assertFalse(out["cleaned"])
        shutil.rmtree(cp)
        self.fake_wt(cp)                                         # --from a dir at the copy's place: refused, kept
        out = PL.prove_here("selftest-patch", "prove-nc", self.pdir, src=cp, poll=0.05)
        self.assertEqual((out["verdict"], out["cleaned"]), ("HARNESS", False))
        self.assertTrue(os.path.isdir(cp))

    def test_patch_plant_missed(self):
        spec = read_json(os.path.join(self.pdir, "selftest-patch.json"))
        spec["expect"]["message"] = "no such message"
        write_json(os.path.join(self.pdir, "selftest-patch.json"), spec)
        rc, out, _ = self.prove("selftest-patch", "--from", self.tree)
        self.assertEqual(rc, 1)
        self.assertIn("MISSED", out)
        self.assertFalse(read_jsonl(PL.proofs_path())[-1]["found"])
        self.assertFalse(os.path.exists(os.path.join(self.host_root, "plant-selftest-patch")))

    def prove_wrap(self, run="prove-w1"):
        return self.prove("selftest-wrap", "--tools", f"restic={self.restic}", "--run", run)

    def test_wrapper_plant_under_sudo_n_found_then_fork_item_in_prove_store_only(self):
        rc, out, err = self.prove_wrap()
        self.assertEqual(rc, 0, out + err)
        proof = read_jsonl(PL.proofs_path())[-1]
        self.assertTrue(proof["found"] and proof["cleaned"])
        keep = J.keep_dir(self.host_root, "prove-w1", "prove-selftest-wrap")
        self.assertFalse(os.path.exists(os.path.join(keep, "plant")))      # the wrapper copy is gone
        job = read_json(os.path.join(keep, "job.json"))
        self.assertEqual(job["tools"]["restic"], os.path.join(keep, "plant", "selftest-wrap.wrap"))
        self.assertEqual(job["plant_real"], {"restic": self.restic})
        with open(os.path.join(keep, "handler.log")) as f:
            log = f.read()
        self.assertIn("mtime 1 (want 1700000000)", log)
        sig = proof["sig"]
        rc, _, err = og2test.run_cli(["fork-item", sig])
        self.assertEqual(rc, 2)                                            # not in OG2_ROOT's store
        rc, out, err = og2test.run_cli(["fork-item", sig, "--prove", "prove-w1", "--round", "T1"])
        self.assertEqual(rc, 0, err)
        item = out.strip()
        self.assertTrue(item.startswith(os.path.join(PL.store_dir("prove-w1"), "fork-items", sig)))
        self.assertTrue(os.path.isfile(os.path.join(item, "README.md")))
        self.assertFalse(os.path.exists(FI.items_dir()))
        self.assertFalse(os.path.exists(F.store_path()))
        notes = os.path.join(self.tmp, "notes")
        p = FI.prompt(notes, "L", "T1", {}, "m@bigfoot.local")
        with open(p) as f:
            self.assertIn("found 0 fork items", f.read())
        with self.assertRaises(Og2Error):
            FI.write(sig, plant=True)                                       # a plant's: the store only

    @unittest.skipUnless(real_sudo_ok(), "OG2_TEST_SUDO=1 and a passwordless `sudo -n true` (else the stand-in)")
    def test_wrapper_plant_under_real_sudo(self):
        rc, out, err = self.prove_wrap("prove-sudo")
        self.assertEqual(rc, 0, out + err)
        keep = J.keep_dir(self.host_root, "prove-sudo", "prove-selftest-wrap")
        with open(os.path.join(keep, "handler.log")) as f:
            log = f.read()
        self.assertIn("restic-bko.fake: restored as uid 0", log)             # really under sudo -n
        self.assertIn(f"uid {os.getuid()}", log)                           # root left no file of its own
        for dp, dns, fns in os.walk(self.tmp):
            for n in dns + fns:
                self.assertEqual(os.lstat(os.path.join(dp, n)).st_uid, os.getuid(), os.path.join(dp, n))

    def test_wrapper_over_a_non_round_tool_is_refused(self):
        with open(self.restic, "a") as f:
            f.write("# swapped\n")
        rc, out, _ = self.prove_wrap()
        self.assertEqual(rc, 2)                       # --tools checked before anything runs
        os.remove(self.restic)
        shutil.copy2(os.path.join(FIX, "restic-bko.fake"), self.restic)
        out = PL.prove_here("selftest-wrap", "prove-w2", self.pdir, tools={"restic": "/x/roundQ/bin/restic-bko"})
        self.assertFalse(out["found"])
        self.assertIn("refused", out["reason"])
        self.assertTrue(out["cleaned"])

    def test_wrapper_plant_needs_its_tool(self):
        out = PL.prove_here("selftest-wrap", "prove-w3", self.pdir)
        self.assertFalse(out["found"])
        self.assertIn("--tools restic", out["reason"])

    def test_prove_needs_a_place_and_a_plant(self):
        self.assertEqual(og2test.run_cli(["prove", "selftest-patch"])[0], 2)
        self.assertEqual(og2test.run_cli(["prove", "--local", "--plants", self.pdir])[0], 2)
        self.assertEqual(og2test.run_cli(["prove", "x", "--host", "chopin", "--plants", self.pdir])[0], 2)
        rc, out, _ = og2test.run_cli(["prove", "--list", "--plants", self.pdir])
        self.assertEqual(rc, 0)
        self.assertIn("selftest-wrap", out)
        self.assertIn("never proven", out)

    def test_bad_spec_refused(self):
        self.spec("bad", kind="patch", harness="noop", target="t", budget_slot_min=0, expect={})
        with self.assertRaises(Og2Error):
            PL.load("bad", self.pdir)
        self.assertTrue(any(n == "bad" and why for n, _, why in PL.listing(self.pdir)))

    def test_budget_item_harness_and_the_s1_plants(self):
        self.spec("item", kind="patch", harness="S1", target="holt/parttable", budget_slot_min=30,
                  expect={"kind": "crash"}, local_test="plants::x")
        shutil.copy2(os.path.join(self.pdir, "selftest-patch.diff"), os.path.join(self.pdir, "item.diff"))
        u = PL.unit_of(PL.load("item", self.pdir))
        self.assertEqual((u["cls"], u["target"]), ("fuzz", "holt.parttable"))
        self.spec("item", kind="patch", harness="S1", target="holt/nosuch", budget_slot_min=30, expect={"kind": "x"})
        with self.assertRaises(Og2Error):
            PL.load("item", self.pdir)
        for n, spec, why in PL.listing(os.path.join(og2test.OG2_DIR, "plants")):
            self.assertIsNone(why, n)                                      # og2's plants all load

    def test_expect_prefix_known_hits_and_whole_wall(self):
        raw = {"kind": "oracle", "fields": {"oracle": "invariant", "path": "quoting.name", "class": "x",
                                            "module": "m"}}
        self.assertEqual(len(PL.match({"kind": "oracle", "path_prefix": "quoting"}, [raw])), 1)
        self.assertEqual(PL.match({"kind": "oracle", "path_prefix": "plan"}, [raw]), [])
        crash = "thread 'main' panicked at src/a.rs:1:1:\nboom\n"
        cmd = ["sh", "-c", "printf 'site1\\tN\\nsite2\\tN\\n' >{keep}/known-hits.tsv; printf %s \"$0\" >&2; exit 101",
               crash]
        for name, extra, found in (("kh2", {"known_hits": 2}, True), ("kh3", {"known_hits": 3}, False),
                                   ("ww", {"whole_wall": True}, False)):
            shutil.copy2(os.path.join(self.pdir, "selftest-patch.diff"), os.path.join(self.pdir, f"{name}.diff"))
            self.spec(name, kind="patch", harness="noop", target="t", budget_slot_min=5,
                      params={"cmd": cmd, "crash_on_fail": True}, expect=dict({"kind": "crash", "message": "boom"},
                                                                             **extra))
            out = PL.prove_here(name, f"prove-{name}", self.pdir, src=self.tree, poll=0.05)
            self.assertEqual(out["found"], found, out)
            self.assertTrue(out["cleaned"])
        self.assertIn("ended after", out["reason"])

    def test_canary_rotates_per_launch(self):
        for n in ("a", "b", "c"):
            shutil.copy2(os.path.join(self.pdir, "selftest-patch.diff"), os.path.join(self.pdir, f"{n}.diff"))
            self.spec(n, kind="patch", harness="fuzz", target="holt.json", budget_slot_min=30,
                      expect={"kind": "crash"})
        with mock.patch.object(J, "BUILT", ("noop", "fuzz")):
            self.assertEqual(PL.canary(self.pdir), ["a", "b"])
            PL.open_store("prove-c1")
            from og2lib import append_jsonl
            append_jsonl(PL.proofs_path(), [{"run": "prove-c1", "plant": "a", "canary": True},
                                            {"run": "prove-c1", "plant": "b", "canary": True}])
            self.assertEqual(PL.canary(self.pdir), ["c", "a"])
        with mock.patch.object(J, "BUILT", ("noop",)), self.assertRaises(Og2Error):
            PL.canary(self.pdir)                                           # fuzz not built: none

    def test_remote_prove_with_a_fake_host(self):
        rem = og2test.FakeRemote()
        prove_json = {"plant": "selftest-patch", "run": "prove-r1", "job": "prove-selftest-patch",
                      "kind": "patch", "found": True, "verdict": "FAIL", "sig": "0" * 16, "cleaned": True}

        def run(host, cmd, input=None):
            rem.calls.append(("run", host, cmd))
            return (0, json.dumps(prove_json), "") if "prove.json" in cmd else (0, "", "")
        rem.run = run
        cli = og2test.load_cli()
        with mock.patch.object(PL, "plants_dir", return_value=self.pdir), \
                mock.patch.object(cli.R, "Remote", return_value=rem), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            rc = cli.main(["prove", "selftest-patch", "--host", "chopin", "--no-sync", "--run", "prove-r1"])
        self.assertIn("og2 prove selftest-patch: found", out.getvalue())
        self.assertEqual(rc, 0)
        start = [c for c in rem.calls if c[0] == "start"][0]
        self.assertIn("./cmp-run.sh --reserve 0.1 0.1 nice -n 19 python3 og2-wt/testvm/og2/og2-host prove "
                      "selftest-patch prove-r1", start[2])
        self.assertIn("WEAR_TAG=og2:prove-r1:prove-selftest-patch", start[2])
        self.assertTrue([c for c in rem.calls if c[0] == "pull"])
        proof = read_jsonl(PL.proofs_path())[-1]
        self.assertEqual((proof["host"], proof["found"]), ("chopin", True))


    def test_a_patch_plants_builds_have_their_room(self):
        """In RAM (fuzz.Job): so they are in the reservation, not on the SSD and not in zram."""
        u = PL.unit_of(PL.load("s1-secrets"))
        self.assertEqual(J.reserve_of(u), (3.0, 5.0))
        self.assertEqual(J.slots_of(u), 1)

    def test_prove_picks_its_host_by_that_room(self):
        rem = og2test.FakeRemote(rank=lambda hs: [h for h in hs if h != "cage"])
        cli = og2test.load_cli()
        with mock.patch.object(cli.R, "Remote", return_value=rem), \
                mock.patch.object(cli, "prove_remote", return_value={"plant": "s1-secrets", "found": True}) as pr, \
                mock.patch.object(PL, "record", return_value={"found": True}), \
                contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(cli.main(["prove", "s1-secrets", "--host", "cage,copland", "--no-sync"]), 0)
            self.assertEqual([c for c in rem.calls if c[0] == "pick"], [("pick", ("cage", "copland"), (3.0, 5.0), None, None)])
            self.assertEqual(pr.call_args[0][1], "copland")
            rem.rank = lambda hs: []
            self.assertEqual(cli.main(["prove", "s1-secrets", "--host", "cage,copland", "--no-sync"]), 2)

    def test_remote_prove_when_the_starts_ssh_drops(self):
        """The host is asked before "not started" is said: there, the job is waited for."""
        cli = og2test.load_cli()
        for answer, want in (("og2-landed\n", None), ("og2-not-landed\n", "not started"), ("", "may run there all the same")):
            rem = og2test.FakeRemote(start_rc=124)

            def run(host, cmd, input=None):
                if "og2-landed" in cmd:
                    self.assertIn("prove-s1-secrets/stop", cmd)
                    return (0 if answer else 255), answer, ""
                return 0, '{"plant": "s1-secrets", "found": true}', ""
            rem.run = run
            if want is None:
                self.assertTrue(cli.prove_remote(rem, "chopin", "s1-secrets", "prove-x", {}, None, 60)["found"])
            else:
                with self.assertRaisesRegex(Og2Error, want):
                    cli.prove_remote(rem, "chopin", "s1-secrets", "prove-x", {}, None, 60)


class OutOfTheBooks(PlantCase):
    """§10: a plant job's SIG never reaches findings.jsonl, known.tsv, a fork item or a ledger row."""

    def raw(self):
        return {"kind": "crash", "report": "thread 'main' panicked at src/a.rs:1:1:\nboom\n"}

    def test_dedup_leaves_plants_out_and_add_refuses_them(self):
        rows, newby, probs, plants = D.run([{"host": "h", "job": {"job": "j", "plant": "p1"}, "raw": self.raw()}],
                                           known={})
        self.assertEqual((rows, plants), ([], 1))
        self.assertFalse(os.path.exists(F.store_path()))
        ev = F.new_event("0123456789abcdef", self.raw(), {}, {"job": "j", "plant": "p1"}, "h")
        self.assertEqual(ev["plant"], "p1")
        with self.assertRaises(Og2Error):
            F.add([ev])
        with self.assertRaises(Og2Error):
            F.add([ev], os.path.join(self.root, "prove", "unmarked"))   # a dir that is not a store
        store = PL.open_store("prove-x")
        F.add([ev], store)
        self.assertIn("0123456789abcdef", F.state(store, known={}))
        self.assertEqual(F.state(known={}), {})

    def test_merge_skips_plant_events(self):
        other = os.path.join(self.tmp, "other")
        ev = F.new_event("0123456789abcdef", self.raw(), {}, {"job": "j", "plant": "p1"}, "h")
        from og2lib import append_jsonl
        append_jsonl(os.path.join(other, "findings.jsonl"), [ev])
        self.assertEqual(F.merge(other)[0], 0)

    def test_ledger_rows_leave_plants_out(self):
        from og2lib import ledger as LG
        res = [{"host": "h", "job": {"job": "j", "plant": "p1", "source": "S1", "target": "t"},
                "result": {"verdict": "FAIL"}}]
        self.assertEqual(LG.rows("og2-t-c1", res, {}, {}, "og2-grind"), [])


if __name__ == "__main__":
    unittest.main()
