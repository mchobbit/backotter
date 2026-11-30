"""testvm/janitor, the farm's retention janitor (docs/design/janitor.md): its rules, the
guards that keep a unit (protected paths, mounts, open files, processes, holds, age, a
BackShot2 FAIL), and the archive round trip: pack to the stage, forward to "Bigfoot" (a
local dir here), the receipt, and only then the local copy deleted.  No host needed."""

import glob
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TESTVM = os.path.dirname(os.path.dirname(HERE))
JANITOR = os.path.join(TESTVM, "janitor")
RULES = os.path.join(TESTVM, "janitor-rules.tsv")
OLD = time.time() - 30 * 86400
HAVE_ZSTD = shutil.which("zstd") is not None


def age(path, t=OLD):
    for d, dirs, files in os.walk(path, topdown=False):
        for f in files:
            os.utime(os.path.join(d, f), (t, t), follow_symlinks=False)
        os.utime(d, (t, t))


def mk(path, files=("a.txt",), data=b"x" * 5000, old=True):
    os.makedirs(path, exist_ok=True)
    for f in files:
        with open(os.path.join(path, f), "wb") as fh:
            fh.write(data)
    if old:
        age(path)
    return path


class Janitor(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="janitor-test-")
        self.b = os.path.join(self.t, "bks")
        self.root = os.path.join(self.t, "jroot")
        self.stage = os.path.join(self.t, "stage")
        self.receipts = os.path.join(self.t, "receipts")
        self.bigfoot = os.path.join(self.t, "bigfoot")
        for d in (self.b, self.root, self.bigfoot):
            os.makedirs(d)
        self.openf = os.path.join(self.t, "open.txt")
        self.cmdf = os.path.join(self.t, "cmd.txt")
        self.mountf = os.path.join(self.t, "mounts.txt")
        for f in (self.openf, self.cmdf, self.mountf):
            open(f, "w").close()
        self.rules = os.path.join(self.t, "rules.tsv")
        self.write_rules([
            f"{self.b}/backshot2/*-t[0-9]/*\trecord\tdays=7,fails\tarchive-then-delete\tresults",
            f"{self.b}/holttest1d/*\trecord\tdays=7\tarchive-then-delete\tresults",
            f"{self.b}/holt-warm/*\tcache\tdays=14\tdelete\t-",
            f"{self.b}/rounds/*\tleftover\tnewest=2\tarchive-then-delete\tattic",
            f"{self.b}/tools\tinfra\t-\tkeep\t-",
            f"{self.b}/other/*\tleftover\tdays=3\tarchive-then-delete\tattic\tnothost*",
        ])
        self.env = dict(os.environ, BKO_JANITOR_ROOT=self.root, BKO_JANITOR_RULES=self.rules,
                        BKO_JANITOR_STAGE=self.stage, BKO_JANITOR_RECEIPTS=self.receipts,
                        BKO_JANITOR_BIGFOOT=self.bigfoot, BKO_JANITOR_HOST="testhost",
                        BKO_JANITOR_HOME=os.path.join(self.t, "home"),
                        BKO_JANITOR_OPEN_FILE=self.openf, BKO_JANITOR_CMDLINE_FILE=self.cmdf,
                        BKO_JANITOR_MOUNTS_FILE=self.mountf, BKO_JANITOR_TOPS=self.b,
                        BKO_JANITOR_DISKS=self.t, BKO_JANITOR_BWLIMIT="1000000",
                        BKO_JANITOR_STAGE_FLOOR_GIB="0", BKO_JANITOR_PROTECT="",
                        # a test can't age a ctime; the ctime tests turn it back on
                        BKO_JANITOR_CTIME="0", BKO_JANITOR_REQUIRE_MOUNT="0")

    def tearDown(self):
        shutil.rmtree(self.t, ignore_errors=True)

    def write_rules(self, rows):
        with open(self.rules, "w") as f:
            f.write("# test rules\n" + "\n".join(rows) + "\n")

    def run_j(self, *args, env=None, rc=0):
        r = subprocess.run([sys.executable, "-B", JANITOR] + list(args), capture_output=True,
                           text=True, env=env or self.env)
        if rc is not None:
            self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def plan(self, env=None):
        out = self.run_j("host", "plan", "--json", env=env)
        return {u["path"]: u for u in json.loads(out)["units"]}

    def bs2(self):
        run = f"{self.b}/backshot2/bs2all-1-t1"
        for c in ("caseA", "caseB", "caseC"):
            mk(f"{run}/{c}", files=("dst-0.qcow2", "report.txt"))
        os.makedirs(f"{self.b}/backshot2/runs/bs2all-1")
        os.makedirs(f"{self.b}/backshot2/runs/replay-2")
        with open(f"{self.b}/backshot2/runs/bs2all-1/tier1.jsonl", "w") as f:
            for c, v in (("caseA", "PASS"), ("caseB", "FAIL"), ("caseC", "FAIL")):
                f.write(json.dumps({"case": c, "verdict": v, "t": "2026-11-01T00:00:00Z"}) + "\n")
        with open(f"{self.b}/backshot2/runs/replay-2/tier1.jsonl", "w") as f:
            f.write(json.dumps({"case": "caseC", "verdict": "PASS", "t": "2026-11-02T00:00:00Z"}) + "\n")
        return run

    # ---- rules

    def test_shipped_rules_load(self):
        env = dict(self.env, BKO_JANITOR_RULES=RULES)
        self.run_j("host", "plan", env=env)
        with open(RULES) as f:
            rows = [l.split("\t") for l in f if l.strip() and not l.startswith("#")]
        self.assertTrue(rows)
        for r in rows:
            if r[3] == "delete":
                self.assertEqual(r[1], "cache", r)
            if r[3].startswith("archive"):
                self.assertIn(r[4].strip(), ("results", "attic"), r)

    def test_bad_rules_refused(self):
        for row in (f"{self.b}/x/*\trecord\tdays=7\tdelete\t-",       # delete is for caches only
                    f"{self.b}/x/*\trecord\tweeks=2\tarchive-then-delete\tresults",
                    f"{self.b}/x/*\trecord\tdays=7\tarchive-then-delete\t-",
                    f"{self.b}/x/*\tjunk\tdays=7\tkeep\t-"):
            self.write_rules([row])
            self.assertIn("janitor:", self.run_j("host", "plan", rc=2))

    # ---- keep decisions

    def test_age_and_newest(self):
        mk(f"{self.b}/holttest1d/t2h-old")
        mk(f"{self.b}/holttest1d/t2h-new", old=False)
        age(f"{self.b}/holttest1d/t2h-new", time.time() - 2 * 86400)
        for i, d in enumerate(("r1", "r2", "r3")):
            mk(f"{self.b}/rounds/{d}")
            age(f"{self.b}/rounds/{d}", OLD + i * 3600)
        p = self.plan()
        self.assertIsNone(p[f"{self.b}/holttest1d/t2h-old"]["keep"])
        self.assertIn("younger than 7 days", p[f"{self.b}/holttest1d/t2h-new"]["keep"])
        self.assertIsNone(p[f"{self.b}/rounds/r1"]["keep"])
        self.assertIn("newest 2", p[f"{self.b}/rounds/r2"]["keep"])
        self.assertIn("newest 2", p[f"{self.b}/rounds/r3"]["keep"])

    def test_recent_change_inside_keeps(self):
        d = mk(f"{self.b}/holttest1d/t2h-touched")
        with open(f"{d}/fresh.log", "w") as f:
            f.write("x")
        self.assertIn("last 6 h", self.plan()[d]["keep"])

    def test_bs2_fails_held_and_fixed_released(self):
        run = self.bs2()
        p = self.plan()
        self.assertIsNone(p[f"{run}/caseA"]["keep"])
        self.assertIn("verdict FAIL", p[f"{run}/caseB"]["keep"])
        self.assertIsNone(p[f"{run}/caseC"]["keep"], "a later PASS of the case fixed it")
        self.run_j("release", f"{run}/caseB")
        self.assertIsNone(self.plan()[f"{run}/caseB"]["keep"])

    def test_bs2_no_verdict_held(self):
        d = mk(f"{self.b}/backshot2/lo-9-t1/step1")
        self.assertIn("no verdict", self.plan()[d]["keep"])

    def test_live_guards(self):
        a = mk(f"{self.b}/holttest1d/t2h-open")
        b = mk(f"{self.b}/holttest1d/t2h-20261130T0101-abcd")
        c = mk(f"{self.b}/holttest1d/mounted")
        d = mk(f"{self.b}/holttest1d/heldmark", files=("a", ".janitor-hold"))
        e = mk(f"{self.b}/holttest1d/heldlist")
        f = mk(f"{self.b}/holttest1d/prot")
        with open(self.openf, "w") as fh:
            fh.write(f"{a}/sub/file.qcow2\n")
        with open(self.cmdf, "w") as fh:
            fh.write("python3 t2-host holt --run t2h-20261130T0101-abcd\n")
        with open(self.mountf, "w") as fh:
            fh.write(f"/dev/x {c}/mnt xfs rw 0 0\n")
        self.run_j("hold", e)
        env = dict(self.env, BKO_JANITOR_PROTECT=f)
        p = self.plan(env=env)
        self.assertIn("a process has a file", p[a]["keep"])
        self.assertIn("a process names it", p[b]["keep"])
        self.assertIn("mount point", p[c]["keep"])
        self.assertIn("held", p[d]["keep"])
        self.assertIn("held", p[e]["keep"])
        self.assertIn("protected", p[f]["keep"])
        out = self.run_j("host", "run", env=env)
        for x in (a, b, c, d, e, f):
            self.assertTrue(os.path.isdir(x), out)
        self.assertEqual(glob.glob(f"{self.stage}/*/*.tar.zst"), [])

    def test_host_filter_and_unclassified(self):
        mk(f"{self.b}/other/x")
        mk(f"{self.b}/mystery")
        mk(f"{self.b}/tools")
        out = self.run_j("host", "plan")
        self.assertNotIn(f"{self.b}/other/x ", out, "the rule is for nothost* only")
        self.assertIn(f"{self.b}/mystery  [unclassified", out)
        self.assertNotIn(f"{self.b}/tools  [unclassified", out)

    # ---- actions

    def test_delete_cache(self):
        old = mk(f"{self.b}/holt-warm/old")
        new = mk(f"{self.b}/holt-warm/new", old=False)
        age(new, time.time() - 3 * 86400)
        self.run_j("host", "run", "--dry-run")
        self.assertTrue(os.path.isdir(old))
        out = self.run_j("host", "run")
        self.assertFalse(os.path.exists(old), out)
        self.assertTrue(os.path.isdir(new))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_archive_round_trip(self):
        run = self.bs2()
        u = f"{run}/caseA"
        out = self.run_j("host", "run")
        self.assertIn("packed", out)
        staged = glob.glob(f"{self.stage}/testhost/*caseA.tar.zst")
        self.assertEqual(len(staged), 1, out)
        self.assertTrue(os.path.isdir(u), "not deleted before Bigfoot's copy is verified")
        out = self.run_j("host", "finish")
        self.assertIn("waiting", out)
        self.assertTrue(os.path.isdir(u))
        out = self.run_j("host", "forward")
        self.assertIn("forwarded", out)
        arch = glob.glob(f"{self.bigfoot}/backotter-results/janitor/testhost/*/*caseA.tar.zst")
        self.assertEqual(len(arch), 1, out)
        with open(os.path.join(os.path.dirname(arch[0]), "SHA256SUMS")) as f:
            sums = f.read()
        self.assertIn(os.path.basename(arch[0]), sums)
        self.assertEqual(glob.glob(f"{self.stage}/testhost/*caseA*"), [], "the staged copy goes once forwarded")
        self.assertEqual(len(glob.glob(f"{self.receipts}/testhost/*.json")), 2)   # caseA and caseC
        out = self.run_j("host", "finish")
        self.assertFalse(os.path.exists(u), out)
        self.assertTrue(os.path.isdir(f"{run}/caseB"), "the FAIL stays")
        # the archive holds the unit
        x = os.path.join(self.t, "x")
        os.makedirs(x)
        subprocess.run(f"zstd -dc {arch[0]} | tar -xf - -C {x}", shell=True, check=True)
        self.assertTrue(os.path.isfile(f"{x}/caseA/dst-0.qcow2"))
        with open(os.path.join(self.root, "archived.tsv")) as f:
            self.assertIn(u, f.read())

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_parent_tidied_when_empty(self):
        d = mk(f"{self.b}/backshot2/bs2a-1-t2/caseZ")
        os.makedirs(f"{self.b}/backshot2/runs/bs2a-1")
        with open(f"{self.b}/backshot2/runs/bs2a-1/tier2.jsonl", "w") as f:
            f.write(json.dumps({"case": "caseZ", "verdict": "PASS"}) + "\n")
        self.run_j("host", "run")
        self.run_j("host", "forward")
        self.run_j("host", "finish")
        self.assertFalse(os.path.exists(d))
        self.assertFalse(os.path.exists(os.path.dirname(d)))
        self.assertTrue(os.path.isdir(f"{self.b}/backshot2"))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_changed_after_packing_kept(self):
        d = mk(f"{self.b}/holttest1d/t2h-x")
        self.run_j("host", "run")
        self.run_j("host", "forward")
        with open(f"{d}/new.log", "w") as f:
            f.write("late")
        out = self.run_j("host", "finish")
        self.assertIn("changed since packing", out)
        self.assertTrue(os.path.isdir(d))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_corrupt_stage_never_deletes(self):
        d = mk(f"{self.b}/holttest1d/t2h-y")
        self.run_j("host", "run")
        f = glob.glob(f"{self.stage}/testhost/*.tar.zst")[0]
        with open(f, "r+b") as fh:
            fh.seek(10)
            fh.write(b"\xff\xfe")
        out = self.run_j("host", "forward", rc=1)
        self.assertIn("forward FAILED", out)
        self.assertEqual(glob.glob(f"{self.receipts}/testhost/*.json"), [])
        self.run_j("host", "finish")
        self.assertTrue(os.path.isdir(d))

    # ---- review fixes

    def test_symlinked_component_not_followed(self):
        """A glob reaching a dir through a symlinked path component (here a run dir that is
        a link to a protected tree) is never a unit to act on: the string guards can't see
        where it really is."""
        prot = mk(f"{self.b}/vms/caseP", files=("disk.qcow2",))
        os.makedirs(f"{self.b}/backshot2/runs/evil")
        with open(f"{self.b}/backshot2/runs/evil/tier1.jsonl", "w") as f:
            f.write(json.dumps({"case": "caseP", "verdict": "PASS", "t": "x"}) + "\n")
        os.symlink(f"{self.b}/vms", f"{self.b}/backshot2/evil-t1")
        env = dict(self.env, BKO_JANITOR_PROTECT=f"{self.b}/vms")
        u = f"{self.b}/backshot2/evil-t1/caseP"
        self.assertIn("symlink", self.plan(env=env)[u]["keep"])
        self.run_j("host", "run", env=env)
        self.assertEqual(glob.glob(f"{self.stage}/*/*.tar.zst"), [])
        self.assertTrue(os.path.isfile(f"{prot}/disk.qcow2"))

    def test_literal_rule_not_called_a_symlink(self):
        self.write_rules([f"{self.b}/lit\tleftover\tdays=3\tarchive-then-delete\tattic"])
        d = mk(f"{self.b}/lit")
        self.assertIsNone(self.plan()[d]["keep"])

    def test_copied_in_with_old_mtimes_is_not_idle(self):
        """rsync -a / cp -a / tar x keep the source's mtimes: a dir copied in an hour ago
        looks weeks idle by mtime.  Its ctime says when it arrived."""
        d = mk(f"{self.b}/holttest1d/t2h-copied")          # old mtimes, ctime now
        env = dict(self.env, BKO_JANITOR_CTIME="1")
        self.assertIn("last 6 h", self.plan(env=env)[d]["keep"])
        self.run_j("host", "run", env=env)
        self.assertEqual(glob.glob(f"{self.stage}/*/*.tar.zst"), [])

    def hhmm(self, minutes):
        return time.strftime("%H:%M", time.localtime(time.time() + minutes * 60))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_forward_only_in_the_night_window(self):
        """--until ends a window that starts at BKO_JANITOR_FORWARD_FROM (22:00): a catch-up
        run in the afternoon (Persistent=true after a boot) must not forward."""
        mk(f"{self.b}/holttest1d/t2h-w")
        self.run_j("host", "run")
        out = self.run_j("host", "forward", "--until", self.hhmm(120),
                         env=dict(self.env, BKO_JANITOR_FORWARD_FROM=self.hhmm(60)))
        self.assertNotIn("forwarded", out)
        self.assertEqual(glob.glob(f"{self.bigfoot}/*/janitor/*/*/*.tar.zst"), [])
        out = self.run_j("host", "forward", "--until", self.hhmm(60),
                         env=dict(self.env, BKO_JANITOR_FORWARD_FROM=self.hhmm(-60)))
        self.assertIn("forwarded", out)

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_forward_refuses_an_unmounted_dataset(self):
        """When the archive dataset isn't mounted (DantePool suspended), its dir is a plain
        dir on Bigfoot's system disk: nothing goes there, no receipt, nothing deleted."""
        d = mk(f"{self.b}/holttest1d/t2h-m")
        self.run_j("host", "run")
        out = self.run_j("host", "forward", env=dict(self.env, BKO_JANITOR_REQUIRE_MOUNT="1"), rc=1)
        self.assertIn("not mounted", out)
        self.assertEqual(glob.glob(f"{self.bigfoot}/*/janitor/*/*/*.tar.zst"), [])
        self.assertEqual(glob.glob(f"{self.receipts}/*/*.json"), [])
        self.run_j("host", "finish")
        self.assertTrue(os.path.isdir(d))
        self.assertEqual(len(glob.glob(f"{self.stage}/testhost/*.tar.zst")), 1, "the staged copy stays")

    def test_report_alarm(self):
        out = self.run_j("host", "report", env=dict(self.env, BKO_JANITOR_ALARM_PCT="0"), rc=1)
        self.assertIn("bko-janitor: ALARM testhost", out)
        out = self.run_j("host", "report", env=dict(self.env, BKO_JANITOR_ALARM_PCT="101", BKO_JANITOR_FLOOR_GIB="0"))
        self.assertIn("bko-janitor: ok testhost", out)


if __name__ == "__main__":
    unittest.main()
