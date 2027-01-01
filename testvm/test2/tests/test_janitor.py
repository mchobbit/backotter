"""testvm/janitor, the farm's retention janitor (docs/design/janitor.md): its rules, the
guards that keep a unit (protected paths, mounts, open files, processes, holds, age, a
BackShot2 FAIL), and the archive round trip: pack to the stage, forward to "Bigfoot" (a
local dir here), the receipt, and only then the local copy deleted.  No host needed."""

import glob
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import types
import unittest
from unittest import mock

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
                        # report's disk alarm is about the controller's TMPDIR here, not a host's:
                        # off (a 32 GiB tmpfs on Bigfoot is under the 80 GiB floor); test_report_alarm
                        # turns it on
                        BKO_JANITOR_ALARM_PCT="101", BKO_JANITOR_FLOOR_GIB="0",
                        # a test can't age a ctime; the ctime tests turn it back on
                        BKO_JANITOR_CTIME="0", BKO_JANITOR_REQUIRE_MOUNT="0")
        # macOS's sync takes no files and flushes every disk (seconds): a stub that logs its
        # arguments and what they were in the directory at that moment
        self.synclog = os.path.join(self.t, "sync.log")
        os.makedirs(os.path.join(self.t, "bin"))
        with open(os.path.join(self.t, "bin", "sync"), "w") as f:
            f.write('#!/bin/sh\necho "$* : $(LC_ALL=C ls -A | tr \'\\n\' \' \')" >> "$SYNCLOG"\n')
        os.chmod(os.path.join(self.t, "bin", "sync"), 0o755)
        self.env.update(PATH=os.path.join(self.t, "bin") + ":" + os.environ["PATH"], SYNCLOG=self.synclog)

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

    def holt_run(self, name, guests, days_old):
        """holttest1d/NAME with a guest dir per {guest: report.txt text or None (no report)}."""
        d = f"{self.b}/holttest1d/{name}"
        for g, rep in guests.items():
            os.makedirs(f"{d}/{g}/logs", exist_ok=True)
            if rep is not None:
                with open(f"{d}/{g}/report.txt", "w") as f:
                    f.write(f"HoltTest1 {g} (linux), run {name}\nPASS source boots\n{rep}")
        age(d, time.time() - days_old * 86400)
        return d

    def test_faildays_holt_runs(self):
        self.write_rules([f"{self.b}/holttest1d/*\trecord\tdays=2,faildays=7\tarchive-then-delete\tresults"])
        ok = "RESULT: PASS\n"
        passed = self.holt_run("t2h-pass", {"debian12": ok, "freebsd15": ok}, 3)
        young = self.holt_run("t2h-young", {"debian12": ok}, 1)
        failed = self.holt_run("t2h-fail", {"debian12": ok, "steamos3": "FAIL x\nRESULT: FAIL (1)\n"}, 3)
        retried = self.holt_run("bb5a", {"void": ok, "void.1": "RESULT: FAIL (1)\n"}, 3)
        noresult = self.holt_run("t2h-cut", {"debian12": "PASS dump\n"}, 3)
        noreport = self.holt_run("spk3", {"sparky": None}, 3)
        swept = self.holt_run("t2h-swept", {"debian12": ok}, 3)
        with open(f"{swept}/debian12/logs/kept.txt", "w") as f:
            f.write("swept: the run died\n")
        age(swept, time.time() - 3 * 86400)
        empty = mk(f"{self.b}/holttest1d/t2h-empty")
        age(empty, time.time() - 3 * 86400)
        oldfail = self.holt_run("t2h-oldfail", {"debian12": "RESULT: FAIL (1)\n"}, 8)
        p = self.plan()
        self.assertIsNone(p[passed]["keep"], "a passed run goes after 2 days")
        self.assertIn("younger than 2 days", p[young]["keep"])
        self.assertIn("not a passed run (steamos3: RESULT: FAIL (1))", p[failed]["keep"])
        self.assertIn("void.1: RESULT: FAIL", p[retried]["keep"], "an earlier attempt's FAIL counts")
        self.assertIn("no RESULT line", p[noresult]["keep"])
        self.assertIn("sparky: no report.txt", p[noreport]["keep"])
        self.assertIn("debian12: swept", p[swept]["keep"])
        self.assertIn("no guest dirs", p[empty]["keep"])
        self.assertIsNone(p[oldfail]["keep"], "a failed run goes after 7 days")

    def test_faildays_bs2(self):
        self.write_rules([f"{self.b}/backshot2/*-t[0-9]/*\trecord\tdays=2,faildays=7,fails\tarchive-then-delete\tresults"])
        run = self.bs2()
        age(run, time.time() - 3 * 86400)
        p = self.plan()
        self.assertIsNone(p[f"{run}/caseA"]["keep"], "PASS: 2 days")
        self.assertIn("not a passed run (FAIL)", p[f"{run}/caseB"]["keep"])
        self.assertIn("not a passed run (FIXED)", p[f"{run}/caseC"]["keep"], "a fixed FAIL keeps 7 days")
        age(run)
        p = self.plan()
        self.assertIn("verdict FAIL", p[f"{run}/caseB"]["keep"], "then fails holds it")
        self.assertIsNone(p[f"{run}/caseC"]["keep"])

    def test_shipped_holt_warm_and_record_rules(self):
        """The shipped table, /bkoscratch moved under the test's tree: a holt-warm tag idle 4 days
        goes (no rule above takes it), one idle 2 days stays, the bind-mounted holt-warm root is
        no unit and stays; a passed holttest1d run goes after 2 days, a failed one stays."""
        with open(RULES) as f:
            self.write_rules([l.rstrip("\n").replace("/bkoscratch", self.b) for l in f])
        warm = f"{self.b}/holt-warm"
        stale = mk(f"{warm}/linux-og-audit", files=(".last-used",))
        mk(f"{stale}/target/debug", files=("libx.rlib",))
        age(stale, time.time() - 4 * 86400)
        fresh = mk(f"{warm}/mac-main-fix", files=(".last-used",))
        age(fresh, time.time() - 2 * 86400)
        with open(self.mountf, "w") as fh:     # chopin: a bind mount of /mnt/chopin-cold/holt-warm
            fh.write(f"/dev/nvme0n1p3 {warm} btrfs rw,noatime,compress=zstd:1 0 0\n")
        passed = self.holt_run("t2h-pass", {"debian12": "RESULT: PASS\n"}, 3)
        failed = self.holt_run("t2h-fail", {"debian12": "RESULT: FAIL (1)\n"}, 3)
        p = self.plan()
        self.assertNotIn(warm, p)
        self.assertEqual((p[stale]["kind"], p[stale]["action"], p[stale]["keep"]), ("cache", "delete", None))
        self.assertIn("younger than 3 days", p[fresh]["keep"])
        self.assertIsNone(p[passed]["keep"])
        self.assertIn("not a passed run", p[failed]["keep"])
        for d in (passed, failed):      # no archive here (zstd may be missing): the delete alone
            shutil.rmtree(d)
        self.run_j("host", "run")
        self.assertFalse(os.path.exists(stale))
        self.assertTrue(os.path.isdir(fresh))
        self.assertTrue(os.path.isdir(warm))

    def test_shipped_rules_keep_the_releases(self):
        """The shipped table: release.sh's state and worktree stay, however old; another *-wt goes."""
        home = self.env["BKO_JANITOR_HOME"]
        for n in ("releases", "release-wt", "other-wt"):
            mk(f"{home}/backotter-work/{n}")
            age(f"{home}/backotter-work/{n}", time.time() - 90 * 86400)
        p = self.plan(env=dict(self.env, BKO_JANITOR_RULES=RULES))
        self.assertEqual({os.path.basename(u): (v["action"], v["keep"] is None) for u, v in p.items() if u.startswith(home)},
                         {"releases": ("keep", False), "release-wt": ("keep", False), "other-wt": ("archive-then-delete", True)})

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

    # ---- crashes: torn records, durable writes, same-day repacks

    TORN = {"zero": "", "garbage": "\0\xff{not json", "list": "[1, 2]", "missing": '{"path": "/x"}'}

    def module(self):
        """The janitor as a module, configured by this test's env."""
        m = types.ModuleType("janitor_under_test")
        m.__file__ = JANITOR
        with mock.patch.dict(os.environ, self.env), open(JANITOR) as f:
            exec(compile(f.read(), JANITOR, "exec"), m.__dict__)
        return m

    def pending(self, name="*"):
        return sorted(glob.glob(f"{self.root}/pending/*{name}.json"))

    def staged(self, name="*", ext="tar.zst"):
        return sorted(glob.glob(f"{self.stage}/testhost/*{name}.{ext}"))

    def archives(self, name="*"):
        return sorted(glob.glob(f"{self.bigfoot}/*/janitor/testhost/*/*{name}.tar.zst"))

    def slurp(self, f):
        with open(f, "rb") as fh:
            return fh.read()

    def tree(self, top):
        return {f: self.slurp(f) if os.path.isfile(f) else None for f in glob.glob(f"{top}/**", recursive=True)}

    def tear(self, f, text=""):
        with open(f, "w", encoding="latin-1") as fh:        # "\xff": not UTF-8
            fh.write(text)

    def tear_all(self):
        """The record of unit t2h-KIND torn in KIND's way, and one with a wrong type, a NaN."""
        for k, text in self.TORN.items():
            self.tear(self.pending(f"t2h-{k}")[0], text)
        for k, key, v in (("types", "files", "1"), ("nan", "newest", float("nan")), ("noaction", "action", None)):
            f = self.pending(f"t2h-{k}")[0]
            with open(f) as fh:
                m = json.load(fh)
            m[key] = v
            if v is None:
                del m[key]
            self.tear(f, json.dumps(m))

    def torn_units(self):
        return {k: mk(f"{self.b}/holttest1d/t2h-{k}", data=k.encode()) for k in
                ["good", "late", "types", "nan", "noaction", *self.TORN]}

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_torn_pending_set_aside_by_finish(self):
        units = self.torn_units()
        self.run_j("host", "run")
        self.run_j("host", "forward")
        self.assertEqual(len(glob.glob(f"{self.receipts}/testhost/*.json")), len(units))
        self.tear_all()
        os.makedirs(f"{self.root}/torn")       # evidence of an earlier crash under the same name
        zero = os.path.basename(self.pending("t2h-zero")[0])
        self.tear(f"{self.root}/torn/{zero}", "earlier")
        self.run_j("host", "report")
        before = self.tree(self.root)
        out = self.run_j("host", "finish", "--dry-run", rc=1)
        self.assertEqual(out.count("would set the record aside"), 7, out)
        self.assertEqual(self.tree(self.root), before, "--dry-run changes nothing")
        out = self.run_j("host", "finish", rc=1)
        self.assertEqual(out.count("set aside as"), 7, out)
        for k, d in units.items():
            self.assertEqual(os.path.exists(d), k not in ("good", "late"), f"{k}\n{out}")
        self.assertEqual(self.pending(), [])
        self.assertEqual(self.slurp(f"{self.root}/torn/{zero}"), b"earlier")
        self.assertEqual(self.slurp(f"{self.root}/torn/{zero}.1"), b"")
        self.assertEqual(len(os.listdir(f"{self.root}/torn")), 8)
        self.run_j("host", "finish")           # the failure shows once
        self.run_j("host", "report")

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_dry_finish_changes_nothing(self):
        self.write_rules([f"{self.b}/parked/*\tparked\tdays=3\tarchive-only\tattic",
                          f"{self.b}/rec/*\trecord\tdays=3\tarchive-then-delete\tresults"])
        mk(f"{self.b}/parked/p")
        gone, changed = mk(f"{self.b}/rec/gone"), mk(f"{self.b}/rec/changed")
        self.run_j("host", "run")
        self.run_j("host", "forward")
        shutil.rmtree(gone)
        mk(changed, files=("more",), old=False)
        before = self.tree(self.root)
        self.run_j("host", "finish", "--dry-run")
        self.assertEqual(self.tree(self.root), before)

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_torn_pending_skipped_by_run(self):
        units = self.torn_units()
        self.run_j("host", "run")
        self.tear_all()
        before = {f: self.slurp(f) for f in self.pending()}
        out = self.run_j("host", "run", "--dry-run")
        self.assertEqual(out.count("would pack"), 7, out)
        self.assertNotIn(f"would pack {units['good']} ", out)
        self.assertEqual({f: self.slurp(f) for f in self.pending()}, before)
        out = self.run_j("host", "run")
        self.assertEqual(out.count("packed /"), 7, out)
        for d in units.values():
            self.assertTrue(os.path.isdir(d))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_torn_staged_record_stays_staged(self):
        for k in ["a", "b", *self.TORN]:
            mk(f"{self.b}/holttest1d/t2h-{k}", data=k.encode())
        self.run_j("host", "run")
        for k, text in self.TORN.items():
            self.tear(self.staged(f"t2h-{k}", "json")[0], text)
        out = self.run_j("host", "forward", "--dry-run", rc=1)
        self.assertEqual(out.count("would forward"), 2, out)
        out = self.run_j("host", "forward", rc=1)
        self.assertIn("2 archives to Bigfoot, 4 failed", out)
        self.assertEqual(out.count("is torn, the archive stays staged"), 4, out)
        self.assertEqual(len(self.staged()), 4)
        self.assertEqual(len(self.staged(ext="json")), 4)
        self.assertEqual(len(self.archives()), 2)
        self.run_j("host", "finish")
        self.assertEqual(sorted(os.listdir(f"{self.b}/holttest1d")), sorted(f"t2h-{k}" for k in self.TORN))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_torn_receipt(self):
        """A torn receipt proves nothing: its record is set aside and the unit packs again, to
        a fresh receipt."""
        d = mk(f"{self.b}/holttest1d/t2h-r")
        for text in ("", "\xff", "[]", '{"verified": true}', '{"sha256": null, "verified": true}'):
            self.run_j("host", "run")
            self.run_j("host", "forward")
            self.tear(glob.glob(f"{self.receipts}/testhost/*.json")[0], text)
            self.assertIn("torn receipt", self.run_j("host", "finish", rc=1))
            self.assertTrue(os.path.isdir(d))
            self.assertEqual(len(self.archives()), 1, "the same day's repack of the same bytes")
        self.run_j("host", "run")
        self.run_j("host", "forward")
        self.run_j("host", "finish")
        self.assertFalse(os.path.exists(d))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_repack_after_torn_record(self):
        """The repack of the same day has its own id: the first archive's receipt isn't its
        proof, the first archive is untouched, and its own receipt lets the unit go."""
        d = mk(f"{self.b}/holttest1d/t2h-z", data=b"one")
        self.run_j("host", "run")
        self.run_j("host", "forward")
        first = self.archives()[0]
        was = (self.slurp(first), os.stat(first).st_ino)
        self.tear(self.pending()[0])
        mk(d, files=("b.txt",), data=b"two")
        self.run_j("host", "finish", rc=1)
        self.run_j("host", "run")
        self.assertEqual(len(self.pending()), 1)
        self.assertIn("waiting", self.run_j("host", "finish"), "the first receipt is no proof for it")
        self.assertTrue(os.path.isdir(d))
        self.run_j("host", "forward")
        self.assertEqual((self.slurp(first), os.stat(first).st_ino), was, "the first archive stays as it was")
        self.assertEqual(len(self.archives()), 2)
        self.assertEqual(len(glob.glob(f"{self.receipts}/testhost/*.json")), 2)
        self.run_j("host", "finish")
        self.assertFalse(os.path.exists(d))
        self.assertEqual(self.pending() + self.staged(), [])

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_same_day_repack_of_a_changed_unit(self):
        d = mk(f"{self.b}/holttest1d/t2h-c", data=b"one")
        self.run_j("host", "run")
        self.run_j("host", "forward")
        first = self.archives()[0]
        was = self.slurp(first)
        mk(d, files=("b.txt",), data=b"two")
        self.assertIn("changed since packing", self.run_j("host", "finish"))
        self.run_j("host", "run")
        self.assertIn("waiting", self.run_j("host", "finish"))
        self.run_j("host", "forward")
        self.assertEqual(self.slurp(first), was)
        self.run_j("host", "finish")
        self.assertFalse(os.path.exists(d))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_forward_never_overwrites_an_archive(self):
        """A pass cut short before its receipt: the staged copy (torn or not) doesn't replace
        the archive that is there; one that sums right gets its receipt, another is refused."""
        mk(f"{self.b}/holttest1d/t2h-o")
        self.run_j("host", "run")
        keep = os.path.join(self.t, "keep")
        shutil.copytree(f"{self.stage}/testhost", keep)
        self.run_j("host", "forward")
        arch = self.archives()[0]
        was = (self.slurp(arch), os.stat(arch).st_ino)
        shutil.rmtree(self.receipts)
        shutil.copytree(keep, f"{self.stage}/testhost", dirs_exist_ok=True)
        self.tear(self.staged()[0], "torn archive")
        self.run_j("host", "forward")
        self.assertEqual((self.slurp(arch), os.stat(arch).st_ino), was)
        self.assertEqual(len(glob.glob(f"{self.receipts}/testhost/*.json")), 1)
        shutil.rmtree(self.receipts)
        shutil.copytree(keep, f"{self.stage}/testhost", dirs_exist_ok=True)
        self.tear(arch, "some other archive")
        self.assertIn("not overwritten", self.run_j("host", "forward", rc=1))
        self.assertEqual(self.slurp(arch), b"some other archive")
        self.assertEqual(len(self.staged()), 1)
        self.assertEqual(glob.glob(f"{self.receipts}/testhost/*.json"), [])

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_bad_copy_leaves_nothing_at_its_name(self):
        mk(f"{self.b}/holttest1d/t2h-p")
        self.run_j("host", "run")
        good = self.slurp(self.staged()[0])
        st = os.stat(self.staged()[0])
        self.tear(self.staged()[0], "x" * len(good))
        self.run_j("host", "forward", rc=1)
        self.assertEqual(self.archives(), [])
        with open(self.staged()[0], "wb") as f:
            f.write(good)
        os.utime(self.staged()[0], ns=(st.st_atime_ns, st.st_mtime_ns))
        self.run_j("host", "forward")
        self.assertEqual(self.slurp(self.archives()[0]), good)

    def test_write_json_whole_or_not_at_all(self):
        j = self.module()
        f = os.path.join(self.root, "x.json")
        j.write_json(f, {"a": 1})
        for obj, patch in (({"b": [1, 2, object()]}, None),
                           ({"b": 2}, mock.patch.object(os, "fsync", side_effect=OSError("disk"))),
                           ({"b": 2}, mock.patch.object(os, "replace", side_effect=KeyboardInterrupt))):
            with self.assertRaises((TypeError, OSError, KeyboardInterrupt)):
                if patch:
                    with patch:
                        j.write_json(f, obj)
                else:
                    j.write_json(f, obj)
            self.assertEqual(json.loads(self.slurp(f)), {"a": 1})
            self.assertEqual(os.listdir(self.root), ["x.json"], "no stale temp")
        # in order: the temp flushed whole, the rename, the directory; a leftover is overwritten
        self.tear(f"{self.root}/.x.json.tmp", "leftover of a crash, longer than the record")
        seen = []
        fsync, replace = os.fsync, os.replace

        def spy_fsync(fd):
            seen.append("dir" if stat.S_ISDIR(os.fstat(fd).st_mode) else os.fstat(fd).st_size)
            fsync(fd)

        def spy_replace(a, b):
            seen.append(glob.glob(f"{self.root}/*.json"))
            replace(a, b)
        with mock.patch.object(os, "fsync", spy_fsync), mock.patch.object(os, "replace", spy_replace):
            j.write_json(f, {"c": 3})
        self.assertEqual(seen, [len('{"c": 3}'), [f], "dir"])
        self.assertEqual(json.loads(self.slurp(f)), {"c": 3})
        self.assertEqual(os.listdir(self.root), ["x.json"])

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_leftover_temps_harmless(self):
        d = mk(f"{self.b}/holttest1d/t2h-l")
        self.run_j("host", "run")
        for f in self.pending() + self.staged(ext="json"):
            self.tear(os.path.join(os.path.dirname(f), f".{os.path.basename(f)}.tmp"), "{torn")
        self.run_j("host", "run")
        self.run_j("host", "forward")
        self.run_j("host", "report")
        self.run_j("host", "finish")
        self.assertFalse(os.path.exists(d))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_nothing_unlinked_before_the_durable_write(self):
        """The staged copy stays while its receipt, and a record while archived-only.json, can't
        be written to disk."""
        self.write_rules([f"{self.b}/parked/*\tparked\tdays=3\tarchive-only\tattic"])
        mk(f"{self.b}/parked/p")
        self.run_j("host", "run")
        j = self.module()
        bad = mock.patch.object(os, "fsync", side_effect=OSError("disk"))
        with mock.patch.dict(os.environ, self.env), mock.patch.object(sys, "stdout"):
            with bad, self.assertRaises(OSError):
                j.do_forward()
            self.assertEqual(glob.glob(f"{self.receipts}/testhost/*"), [])
            self.assertEqual(len(self.staged() + self.staged(ext="json")), 2)
            self.assertEqual(j.do_forward(), 0)
            rules = j.load_rules()
            with bad, self.assertRaises(OSError):
                j.do_finish(rules)
            self.assertEqual(len(self.pending()), 1)
            self.assertEqual(os.listdir(self.root + "/pending"), [os.path.basename(self.pending()[0])])
            self.assertFalse(os.path.exists(f"{self.root}/archived-only.json"))
            self.assertEqual(j.do_finish(rules), 0)
        self.assertEqual(self.pending(), [])
        self.assertTrue(os.path.isdir(f"{self.b}/parked/p"))

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_stage_and_bigfoot_synced(self):
        mk(f"{self.b}/holttest1d/t2h-s")
        self.run_j("host", "run")
        with open(self.synclog) as f:
            files, names, last = f.read().splitlines()
        self.assertIn(".tar.zst.part .2", files)
        self.assertNotIn(".json ", files.partition(" : ")[2], "synced under temp names")
        self.assertRegex(names, r"^\. : .*\.tar\.zst\.part .*\.json ")      # the archive's mv is last
        self.assertRegex(last, r"^\. : .*\.json .*\.tar\.zst ")
        self.assertNotIn(".tmp", last)
        self.run_j("host", "forward")
        with open(self.synclog) as f:
            self.assertRegex(f.read().splitlines()[-1], r"\.tar\.zst .*\.json SHA256SUMS \. : ")
        self.assertEqual(glob.glob(f"{self.bigfoot}/*/janitor/*/*/.part"), [])
        os.remove(os.path.join(self.t, "bin", "sync"))
        self.tear(os.path.join(self.t, "bin", "sync"), "#!/bin/sh\nexit 1\n")
        os.chmod(os.path.join(self.t, "bin", "sync"), 0o755)
        mk(f"{self.b}/holttest1d/t2h-f")
        self.assertIn("pack FAILED", self.run_j("host", "run", rc=1))
        self.assertEqual(os.listdir(f"{self.stage}/testhost"), [])

    @unittest.skipUnless(HAVE_ZSTD, "no zstd")
    def test_torn_archived_only_means_archived_again(self):
        self.write_rules([f"{self.b}/parked/*\tparked\tdays=3\tarchive-only\tattic"])
        d = mk(f"{self.b}/parked/p")
        for text in (None, "", "[]", "\0"):
            if text is not None:
                self.tear(f"{self.root}/archived-only.json", text)
            self.assertIn("packed /", self.run_j("host", "run"))
            self.run_j("host", "forward")
            self.assertIn("archived (kept here)", self.run_j("host", "finish"))
            self.assertNotIn("packed /", self.run_j("host", "run"))
            self.assertTrue(os.path.isfile(f"{d}/a.txt"))

    def test_report_alarm(self):
        out = self.run_j("host", "report", env=dict(self.env, BKO_JANITOR_ALARM_PCT="0"), rc=1)
        self.assertIn("bko-janitor: ALARM testhost", out)
        out = self.run_j("host", "report", env=dict(self.env, BKO_JANITOR_ALARM_PCT="101", BKO_JANITOR_FLOOR_GIB="0"))
        self.assertIn("bko-janitor: ok testhost", out)


if __name__ == "__main__":
    unittest.main()
