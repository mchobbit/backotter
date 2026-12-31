"""rg l5 (RescueGrind1's L5, adverse cases with the image as the rescuer; build step RG1-6): the
oracle (the planted any-exit-zero bko-holt caught as SILENT-WRONG among them), load's --json
failure codes and status, the faults (a damaged repository copy, the blkdebug target, the
detached load with its planted exit), the fixture, load's words, the room, and `rg l5`'s plan,
dry run and refusals.  Nothing boots."""
import importlib.machinery
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import test_rg   # noqa: E402 (the grind-world fixture)
from test_rg import rg, write   # noqa: E402

L5 = os.path.join(HERE, "..", "l5.py")
_l = importlib.machinery.SourceFileLoader("rg_l5_under_test", L5)
_s = importlib.util.spec_from_loader("rg_l5_under_test", _l)
l5 = importlib.util.module_from_spec(_s)
_l.exec_module(l5)


def att(rc, code=None, status=False, judge=None):
    return {"rc": rc, "code": code, "status_done": status, "judge": judge}


def make_fixture(d, disks=(("vda", 1 << 30),), uefi=True):
    write(os.path.join(d, "dumps", "src.json"), json.dumps({"storage": {"disks": [
        {"name": n, "kind": "disk", "size_bytes": s} for n, s in disks] + [{"name": "sr0", "kind": "rom"}]}}))
    write(os.path.join(d, "backup", "repo", "config"), "cfg")
    write(os.path.join(d, "backup", "repo", "data", "ab", "ab12"), "x" * 4000)
    write(os.path.join(d, "backup", "repo", "data", "cd", "cd34"), "y" * 100)
    write(os.path.join(d, "backup", "repo-password"), "pw\n")
    write(os.path.join(d, "src-meta.json.zst"), "z")
    write(os.path.join(d, "prep.json"), json.dumps({"source": "alpine324", "options": ["--uefi"] if uefi else [],
                                                    "backup": {"snapshot_path": "/mnt/ht1-src-p-1"}}))
    return d


class Oracle(unittest.TestCase):
    def test_planted_any_exit_zero_is_silent_wrong(self):
        # RG1-6's proof in small: a damaged repository, a load whose exit was made 0, the judges differ
        self.assertEqual(l5.oracle("repo-flip", att(0, judge="diff"))[0], "SILENT-WRONG")
        self.assertEqual(l5.oracle("archiver-kill", att(0, judge="diff"))[0], "SILENT-WRONG")
        # and a rerun that exits 0 with a diff is as bad
        self.assertEqual(l5.oracle("power-cut", att(None), att(0, judge="diff"))[0], "SILENT-WRONG")

    def test_coded_failures_pass(self):
        self.assertEqual(l5.oracle("repo-truncate", att(1, "archiver_failed")), ("PASS", "refused with archiver_failed (exit 1)"))
        self.assertEqual(l5.oracle("too-small", att(4, "plan:target_too_small"))[0], "PASS")
        v, why = l5.oracle("archiver-kill", att(1, "archiver_failed"), att(0, judge="pass"))
        self.assertEqual(v, "PASS")
        self.assertIn("rerun finished", why)
        self.assertEqual(l5.oracle("power-cut", att(None), att(4, "plan:not_blank"))[0], "PASS")

    def test_a_restore_without_all_its_snapshots_is_no_refusal(self):
        """Exit 7: load says that the system is restored, and nothing has compared it."""
        seven = att(7, "snapshots_failed")
        self.assertEqual(l5.oracle("repo-flip", seven)[0], "HARNESS")
        self.assertEqual(l5.oracle("power-cut", att(None), seven)[0], "HARNESS")
        self.assertEqual(l5.oracle("archiver-kill", seven, att(0, judge="pass"))[0], "PASS")

    def test_bugs(self):
        self.assertEqual(l5.oracle("repo-flip", att(1, "other"))[0], "FAIL")
        self.assertEqual(l5.oracle("repo-flip", att(1, None))[0], "FAIL")
        self.assertEqual(l5.oracle("repo-flip", att(101, "internal"))[0], "FAIL")
        self.assertEqual(l5.oracle("archiver-kill", att(1, "archiver_failed", status=True), att(0, judge="pass"))[0],
                         "FAIL")   # the status marks the restore done after the failure
        self.assertEqual(l5.oracle("stick-pulled", att(None), att(1, "other"))[0], "FAIL")

    def test_unfired_and_harness(self):
        self.assertEqual(l5.oracle("failing-target", att(0, judge="pass"))[0], "UNFIRED")
        self.assertEqual(l5.oracle("power-cut", att(0, judge="pass"))[0], "UNFIRED")
        self.assertEqual(l5.oracle("repo-flip", att(0, judge=None))[0], "HARNESS")
        self.assertEqual(l5.oracle("power-cut", att(None))[0], "HARNESS")   # its rerun never ran
        self.assertEqual(l5.oracle("power-cut", {"harness": "no ssh"})[0], "HARNESS")

    def test_verdict_and_classes(self):
        res = {"cases": {"a": {"verdict": "PASS"}, "b": {"verdict": "UNFIRED"}, "c": {"verdict": "SKIP"}}}
        self.assertEqual(l5.verdict_of(res["cases"]), "PASS")
        res["cases"].update(d={"verdict": "FAIL", "why": "x"}, e={"verdict": "SILENT-WRONG", "why": "y"},
                            f={"verdict": "HARNESS", "why": "z"})
        self.assertEqual(l5.verdict_of(res["cases"]), "FAIL")
        self.assertEqual([k for _, k, _ in l5.classify(res)], ["silent-wrong", "bug", "harness"])
        self.assertEqual(l5.verdict_of({}), "FAIL")


class Reading(unittest.TestCase):
    def test_failure_code(self):
        out = '{"event":"start"}\n{"event":"stage","name":"restore"}\n{"event":"failed","code":"archiver_failed"}\n{"event":"end"}\n'
        self.assertEqual(l5.failure_of(out), "archiver_failed")
        self.assertIsNone(l5.failure_of('{"event":"end"}\nplain text\n'))
        self.assertEqual(l5.attempt_of(1, out)["code"], "archiver_failed")
        self.assertIsNone(l5.attempt_of(0, out)["code"])   # (exit 0: no failure read, the judges decide)
        p = '{"format":"bko-holt-plan","problems":[{"code":"target_too_small","text":"t"}]}'
        self.assertEqual(l5.attempt_of(4, p)["code"], "plan:target_too_small")
        p = '{"problems":[{"code":"other","text":"t"}]}'
        self.assertFalse(l5.coded(l5.attempt_of(4, p)))
        for c in l5.FAILURE_CODES:
            self.assertTrue(l5.coded(att(1, c)))

    def test_failure_codes_are_holts(self):
        text = open(os.path.join(test_rg.REPO, "holt", "src", "load", "codes.rs")).read()
        for c in l5.FAILURE_CODES + ("internal",):
            self.assertIn(f'=> "{c}"', text)

    def test_status(self):
        st = {"all_done": False, "stages": [{"name": "restore", "state": "not_done"}]}
        self.assertFalse(l5.status_done(json.dumps(st)))
        self.assertTrue(l5.status_done(json.dumps({"all_done": True, "stages": []})))
        self.assertIsNone(l5.status_done("no json here"))
        # Every stage done, as an older bko-holt says it and with the stage snapshots, which must be done too.
        for late, want in ((None, True), ("done", True), ("not_done", False)):
            stages = {"restore": "done", "close": "done", **({"snapshots": late} if late else {})}
            doc = {"all_done": False, "stages": [{"name": k, "state": v} for k, v in stages.items()]}
            self.assertEqual(l5.status_done(json.dumps(doc)), want, late)


class Faults(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="rg-l5-")

    def tearDown(self):
        shutil.rmtree(self.t, ignore_errors=True)

    def test_damage_a_copy(self):
        fx = make_fixture(os.path.join(self.t, "fx"))
        src = os.path.join(fx, "backup", "repo")
        os.chmod(os.path.join(src, "data", "ab", "ab12"), 0o444)
        c = l5.copy_repo(src, os.path.join(self.t, "c1"))
        why = l5.damage_repo(c, "truncate")
        self.assertIn("4000 -> 2000", why)
        self.assertEqual(os.path.getsize(os.path.join(c, "data", "ab", "ab12")), 2000)
        c = l5.copy_repo(src, os.path.join(self.t, "c2"))
        why = l5.damage_repo(c, "flip")
        with open(os.path.join(c, "data", "ab", "ab12"), "rb") as f:
            b = f.read()
        self.assertEqual(b[2000], ord("x") ^ 0xFF)
        self.assertEqual(b[:2000] + b[2001:], b"x" * 3999)
        self.assertIn("byte 2000 flipped", why)
        # the fixture itself is untouched
        self.assertEqual(os.path.getsize(os.path.join(src, "data", "ab", "ab12")), 4000)
        with self.assertRaisesRegex(ValueError, "no pack"):
            l5.damage_repo(os.path.join(self.t, "fx", "dumps"), "flip")

    def test_targets_and_blkdebug(self):
        a = l5.target_args(["/r/t-0.raw", "/r/t-1.raw"], failing=(0, 4096))
        self.assertEqual(a.count("-blockdev"), 2)
        n0 = json.loads(a[1])
        self.assertEqual(n0["file"]["driver"], "blkdebug")
        self.assertEqual(n0["file"]["inject-error"], [{"event": "write_aio", "errno": 5, "sector": 4096, "once": False}])
        self.assertEqual(n0["file"]["image"]["filename"], "/r/t-0.raw")
        self.assertEqual(json.loads(a[5])["file"], {"driver": "file", "filename": "/r/t-1.raw"})
        self.assertEqual(a[3], "virtio-blk-pci,drive=l5tgt0,serial=bkotgt0")

    def test_detached_load_and_the_plant(self):
        fake = os.path.join(self.t, "bin")
        write(os.path.join(fake, "setsid"), '#!/bin/sh\nexec "$@"\n', 0o755)
        env = dict(os.environ, PATH=fake + os.pathsep + os.environ["PATH"])
        for plant, want in ((None, "3"), ("any-exit-zero", "0")):
            d = os.path.join(self.t, f"run-{plant}")
            line = l5.detached(["sh", "-c", "echo out; echo err >&2; exit 3"], plant, d=d)
            subprocess.run(["sh", "-c", line], env=env, check=True)
            for _ in range(100):
                if os.path.exists(os.path.join(d, "rc")):
                    break
                subprocess.run(["sleep", "0.05"])
            with open(os.path.join(d, "rc")) as f:
                self.assertEqual(f.read().strip(), want)
            with open(os.path.join(d, "out.json")) as f:
                self.assertEqual(f.read(), "out\n")
            self.assertTrue(open(os.path.join(d, "sh.pid")).read().strip().isdigit())

    def test_draws_are_seeded(self):
        self.assertEqual(l5.draw("7", "power-cut").random(), l5.draw("7", "power-cut").random())
        self.assertNotEqual(l5.draw("7", "power-cut").random(), l5.draw("7", "stick-pulled").random())


class Fixture(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="rg-l5-")

    def tearDown(self):
        shutil.rmtree(self.t, ignore_errors=True)

    def test_check_and_facts(self):
        d = os.path.join(self.t, "fx")
        self.assertIn("dumps/src.json", l5.check_fixture(d))
        make_fixture(d, disks=(("vda", 8 << 30), ("vdb", 2 << 30)))
        self.assertEqual(l5.check_fixture(d), [])
        f = l5.fixture_facts(d)
        self.assertEqual(f["disks"], [{"name": "vda", "size": 8 << 30}, {"name": "vdb", "size": 2 << 30}])
        self.assertEqual((f["snapshot"], f["uefi"], f["source"]), ("/mnt/ht1-src-p-1", True, "alpine324"))
        self.assertTrue(f["meta"].endswith("src-meta.json.zst"))
        self.assertEqual(f["repo_bytes"], 4103)
        os.unlink(os.path.join(d, "src-meta.json.zst"))
        self.assertEqual(l5.check_fixture(d), ["src-meta.json.zst or src-meta.json"])

    def test_load_words(self):
        f = {"disks": [{"name": "vda"}, {"name": "vdb"}], "snapshot": "/mnt/ht1-src-p-1"}
        a = l5.load_argv(f, ["/dev/vdc", "/dev/vdd"], "/mnt/share/passphrase", nvram=False)
        self.assertEqual(a[:3], ["bko-holt", "load", "/mnt/share/layout.json"])
        self.assertEqual(a[3:11], ["--map", "vda=vdc", "--erase", "/dev/vdc", "--map", "vdb=vdd", "--erase", "/dev/vdd"])
        for w in ("--no-nvram", "--commit", "--json", "latest:/mnt/ht1-src-p-1", "/mnt/repo"):
            self.assertIn(w, a)
        s = l5.status_argv(f, ["/dev/vdc", "/dev/vdd"])
        self.assertEqual(s[-3:], ["--only", "status", "--json"])
        self.assertNotIn("--erase", s)

    def test_room(self):
        f = {"repo_bytes": 2 << 30}
        self.assertEqual(l5.room(f, ["power-cut"]), (7.5, 4.0))
        self.assertEqual(l5.room(f, ["repo-flip"]), (9.5, 4.0))

    def test_cases_cli(self):
        p = subprocess.run([sys.executable, "-B", L5, "cases"], capture_output=True, text=True)
        self.assertEqual(p.returncode, 0)
        self.assertEqual(len(p.stdout.splitlines()), len(l5.CASES))
        with self.assertRaisesRegex(ValueError, "nope"):
            l5.want_cases("power-cut,nope")


class Plan(test_rg.Base):
    def grind_linux(self, w):
        d = os.path.join(w.images, "linux")
        for k, sub in (("release", ""), ("test", "test")):
            img = os.path.join(d, sub, "backotter-live-linux-x-amd64.img")
            write(img, f"{k} image")
            write(os.path.join(d, sub, "SHA256SUMS"), f"{rg.sha256_file(img)}  {os.path.basename(img)}\n")
        write(os.path.join(d, "done.exit"), "0\n")

    def test_plan_dry_run_and_refusals(self):
        w = self.init()
        self.grind_linux(w)
        bs2 = os.path.join(self.t, "bs2")
        self.env["RG_BS2_ROOT"] = bs2
        w = self.world()
        with self.assertRaisesRegex(rg.Refused, "lacks"):
            rg.l5_plan(w, "linux", "r1")
        make_fixture(os.path.join(bs2, "sources", "alpine324", "prep"))
        write(os.path.join(self.real, "vms", "alpine324", "luks-passphrase"), "secret")
        plan = rg.l5_plan(w, "linux", "r1", plant="any-exit-zero", cases="repo-flip,power-cut")
        said = []
        self.assertEqual(rg.do_layer(w, plan, dry=True, out=said.append), 0)
        self.assertFalse(os.path.exists(plan["out"]) or os.path.exists(plan["ram_dir"]))
        text = "\n".join(said)
        self.assertIn("PLANTED any-exit-zero", text)
        self.assertIn("WEAR_TAG=rg1:r1:l5.linux", text)
        argv = plan["argv"]
        self.assertEqual(argv[argv.index("--passphrase") + 1], os.path.join(self.real, "vms", "alpine324",
                                                                          "luks-passphrase"))
        self.assertEqual(argv[argv.index("--cases") + 1], "repo-flip,power-cut")
        self.assertEqual(argv[argv.index("--seed") + 1], "r1")
        self.assertEqual(argv[:3], [self.cmp, "--reserve", f"{plan['ram_gib']:.1f}"])
        with self.assertRaisesRegex(rg.Refused, "Linux image first"):
            rg.l5_plan(w, "freebsd", "r1")
        with self.assertRaisesRegex(rg.Refused, "nope"):
            rg.l5_plan(w, "linux", "r1", cases="nope")
        rc, out, err = self.cli("l5", "linux", "--label", "t", "--tree", self.tree, "--dry-run", "--fixture",
                                os.path.join(bs2, "sources", "alpine324", "prep"))
        self.assertEqual(rc, 0, out + err)
        self.assertIn("rg l5 linux", out)


if __name__ == "__main__":
    unittest.main()
