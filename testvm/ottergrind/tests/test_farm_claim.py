"""farm-claim's rules, run locally (FARM_CLAIM_HOST=local) in a temporary directory."""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest

TOOL = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "farm-claim")


class FarmClaim(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = os.path.join(self.tmp.name, "farm-claim")

    def tearDown(self):
        self.tmp.cleanup()

    def run_(self, *args, owner=None, machine="m1"):
        env = dict(os.environ, FARM_CLAIM_HOST="local", FARM_CLAIM_DIR=self.dir, FARM_CLAIM_ID=machine)
        env.pop("FARM_CLAIM_OWNER", None)
        cmd = [sys.executable, TOOL] + list(args) + ["--json"]
        if owner:
            cmd += ["--owner", owner]
        p = subprocess.run(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
        return p.returncode, (json.loads(p.stdout) if p.stdout.strip() else None)

    def test_take_refuse_release(self):
        rc, out = self.run_("show")
        self.assertEqual((rc, out["said"]), (0, "free"))
        rc, out = self.run_("take", "--purpose", "OtterGrind1 r5", owner="a")
        self.assertEqual(rc, 0)
        self.assertEqual(out["claim"]["owner"], "a")
        started = out["claim"]["started"]
        rc, out = self.run_("take", owner="b")
        self.assertEqual(rc, 2)
        self.assertIn("held by a", out["said"])
        self.assertEqual(self.run_("check", owner="b")[0], 2)
        self.assertEqual(self.run_("check", owner="a")[0], 0)
        rc, out = self.run_("refresh", owner="b")
        self.assertEqual(rc, 2)
        rc, out = self.run_("take", "--purpose", "OtterGrind1 r5", owner="a")   # own claim again: a refresh, start kept
        self.assertEqual((rc, out["claim"]["started"], out["claim"]["purpose"]), (0, started, "OtterGrind1 r5"))
        self.assertEqual(self.run_("release", owner="b")[0], 2)
        self.assertEqual(self.run_("release", owner="a")[0], 0)
        self.assertEqual(self.run_("release", owner="a")[1]["said"], "nothing to release")
        self.assertEqual(self.run_("take", owner="b")[0], 0)
        with open(os.path.join(self.dir, "history.log")) as f:
            hist = f.read()
        self.assertIn("take by a@", hist)
        self.assertIn("release by a@", hist)

    def expire(self):
        p = os.path.join(self.dir, "claim.json")
        with open(p) as f:
            c = json.load(f)
        c["expires_epoch"] = int(time.time()) - 5
        with open(p, "w") as f:
            json.dump(c, f)

    def raw(self):
        try:
            with open(os.path.join(self.dir, "claim.json")) as f:
                return f.read()
        except FileNotFoundError:
            return None

    def test_only_the_claim_that_was_taken(self):
        """--if-started, --if-purpose: the label is every session's, so they name the one claim."""
        c = self.run_("take", "--purpose", "NightOtter", owner="a")[1]["claim"]
        it = ("--if-started", c["started"], "--if-purpose", "NightOtter")
        rc, out = self.run_("refresh", "--hours", "3", *it, owner="a")
        self.assertEqual((rc, out["claim"]["started"], out["claim"]["hours"]), (0, c["started"], 3))
        before = self.raw()
        for op in ("refresh", "release"):
            for bad in (("--if-started", "2026-01-01T00:00:00Z"), ("--if-purpose", "x"), ("--if-purpose", ""),
                        ("--if-started", c["started"], "--if-purpose", "x")):
                rc, out = self.run_(op, *bad, owner="a")
                self.assertEqual((rc, self.raw()), (2, before), (op, bad))
                self.assertIn("not the claim you took", out["said"])
            self.assertEqual(self.run_(op, *it, owner="b")[0], 2)
            self.assertEqual(self.run_(op, *it, owner="a", machine="m2")[0], 2)
        self.assertEqual(self.raw(), before)
        self.assertEqual(self.run_("release", *it, owner="a")[0], 0)
        self.assertIsNone(self.raw())
        for op in ("refresh", "release"):
            rc, out = self.run_(op, *it, owner="a")
            self.assertEqual((rc, out["said"], self.raw()), (2, "there is no claim now", None))

    def test_only_the_claim_that_was_taken_expired(self):
        c = self.run_("take", "--purpose", "NightOtter", owner="a")[1]["claim"]
        it = ("--if-started", c["started"])
        self.expire()
        before = self.raw()
        rc, out = self.run_("refresh", *it, owner="a")
        self.assertEqual((rc, self.raw()), (2, before))
        self.assertIn("it has expired", out["said"])
        self.assertEqual(self.run_("release", *it, owner="a")[0], 0)        # its own leftover
        self.run_("take", "--purpose", "NightOtter", owner="a")
        self.expire()
        self.assertEqual(self.run_("refresh", owner="a")[0], 0)             # without the option: taken again, as ever

    def test_the_condition_goes_with_refresh_and_release_only(self):
        for args in (("take", "--if-started", "x"), ("show", "--if-purpose", "x"), ("release", "--if-started", "x", "--force"),
                     ("refresh", "--if-started", "x", "--testbed", "S1")):
            self.assertEqual(self.run_(*args, owner="a")[0], 3, args)

    def test_own_claim_for_another_job(self):
        """Two sessions of one controller have one label: the second's take is refused, and changes nothing."""
        self.assertEqual(self.run_("take", "--purpose", "ultramarine45", "--hours", "20", owner="a")[0], 0)
        for args in (("--purpose", "Gentoo finish"), ()):
            rc, out = self.run_("take", *args, owner="a")
            self.assertEqual(rc, 2, args)
            self.assertIn('"ultramarine45": release it first', out["said"])
            c = self.run_("show")[1]["claim"]
            self.assertEqual((c["purpose"], c["hours"]), ("ultramarine45", 20))
        self.assertEqual(self.run_("take", "--purpose", "Gentoo finish", "--force", owner="a")[1]["claim"]["purpose"], "Gentoo finish")
        with open(os.path.join(self.dir, "history.log")) as f:
            self.assertIn("FORCED take over a", f.read())
        self.expire()
        self.assertEqual(self.run_("take", "--purpose", "ultramarine45", owner="a")[0], 0)      # an expired one is free
        self.run_("release", owner="a")
        self.assertEqual(self.run_("take", owner="a")[0], 0)
        self.assertEqual(self.run_("take", owner="a")[0], 0)                        # no purpose twice: the same
        self.assertEqual(self.run_("take", "--purpose", "x", owner="a")[0], 2)

    def test_a_grind_relaunched_with_a_new_end(self):
        p = "OtterGrind1 r5 until 2026-12-%sT06:30:00Z"
        self.assertEqual(self.run_("take", "--purpose", p % 28, owner="a")[0], 0)
        self.expire()
        self.assertEqual(self.run_("refresh", owner="a")[1]["claim"]["purpose"], p % 28)    # (it still says whose it is)
        rc, out = self.run_("take", "--purpose", p % 29, owner="a")
        self.assertEqual((rc, out["claim"]["purpose"]), (0, p % 29))
        self.assertEqual(self.run_("take", "--purpose", "OtterGrind1 r6 until 2026-12-29T06:30:00Z", owner="a")[0], 2)

    def test_expired_is_free(self):
        self.assertEqual(self.run_("take", owner="a")[0], 0)
        self.expire()
        self.assertEqual(self.run_("check", owner="b")[0], 0)
        self.assertEqual(self.run_("refresh", owner="b")[0], 2)
        rc, out = self.run_("refresh", owner="a")   # an expired claim of yours: taken again
        self.assertEqual(rc, 0)
        self.assertTrue(out["live"])
        self.assertEqual(self.run_("take", owner="b")[0], 2)

    def test_force_and_broken(self):
        self.assertEqual(self.run_("take", owner="a")[0], 0)
        self.assertEqual(self.run_("take", "--force", owner="b")[0], 0)
        self.assertEqual(self.run_("check", owner="a")[0], 2)
        with open(os.path.join(self.dir, "claim.json"), "w") as f:
            f.write("{not json")
        self.assertEqual(self.run_("take", owner="a")[0], 2)
        self.assertEqual(self.run_("release", "--force", owner="a")[0], 0)
        self.assertEqual(self.run_("take", owner="a")[0], 0)

    def test_owner_needed(self):
        self.assertEqual(self.run_("take")[0], 3)

    def test_bad_arguments_exit_3(self):
        self.assertEqual(self.run_("tkae", owner="a")[0], 3)

    def test_same_label_other_machine(self):
        self.assertEqual(self.run_("take", owner="a", machine="m1")[0], 0)
        rc, out = self.run_("take", owner="a", machine="m2")
        self.assertEqual(rc, 2)
        self.assertIn("in use by another machine", out["said"])
        self.assertEqual(self.run_("check", owner="a", machine="m2")[0], 2)
        self.assertEqual(self.run_("refresh", owner="a", machine="m2")[0], 2)
        self.assertEqual(self.run_("release", owner="a", machine="m2")[0], 2)
        self.assertEqual(self.run_("refresh", owner="a", machine="m1")[0], 0)
        self.assertEqual(self.run_("release", owner="a", machine="m1")[0], 0)

    def test_check_without_owner(self):
        self.assertEqual(self.run_("check")[0], 0)                       # free
        self.assertEqual(self.run_("take", owner="a", machine="m1")[0], 0)
        rc, out = self.run_("check", machine="m1")                       # this machine's: ours
        self.assertEqual((rc, out["said"]), (0, "taken by this machine"))
        self.assertEqual(self.run_("check", machine="m2")[0], 2)          # another machine's

    def test_bad_field(self):
        os.makedirs(self.dir)
        with open(os.path.join(self.dir, "claim.json"), "w") as f:
            json.dump({"owner": "a", "expires_epoch": "soon"}, f)
        rc, out = self.run_("show")
        self.assertEqual(rc, 0)
        self.assertIn("broken", out["said"])
        self.assertEqual(self.run_("check", owner="b")[0], 2)
        self.assertEqual(self.run_("take", owner="b")[0], 2)
        self.assertEqual(self.run_("release", "--force", owner="b")[0], 0)
        self.assertEqual(self.run_("take", owner="b")[0], 0)


class Testbed(unittest.TestCase):
    """--testbed SERIAL: one claim per BackShot1 testbed, ours by the machine alone, apart from the farm's."""
    A, B = "S7XMNF0Y787118", "TTSMA259LX00914"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.farm = os.path.join(self.tmp.name, "farm-claim")
        self.dir = os.path.join(self.tmp.name, "testbed-claim")
        self.locks = os.path.join(self.tmp.name, "locks")       # never the controller's own: release --force removes a record
        os.mkdir(self.locks)

    def run_(self, *args, machine="m1", testbed=A, label=None, **env):
        e = dict(os.environ, FARM_CLAIM_HOST="local", FARM_CLAIM_DIR=self.farm, TESTBED_CLAIM_DIR=self.dir,
                 FARM_CLAIM_ID=machine, BS1_LOCK_DIR=self.locks, **env)
        e.pop("FARM_CLAIM_OWNER", None)
        if label:
            e["FARM_CLAIM_OWNER"] = label
        cmd = [sys.executable, TOOL] + list(args) + ["--json"] + (["--testbed", testbed] if testbed is not None else [])
        p = subprocess.run(cmd, env=e, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
        self.err = p.stderr.decode()
        return p.returncode, (json.loads(p.stdout) if p.stdout.strip() else None)

    def expire(self, serial=A):
        p = os.path.join(self.dir, serial, "claim.json")
        with open(p) as f:
            c = json.load(f)
        c["expires_epoch"] = int(time.time()) - 5
        with open(p, "w") as f:
            json.dump(c, f)

    def test_two_machines(self):
        rc, out = self.run_("take", "--purpose", "phase2 x")
        self.assertEqual((rc, out["claim"]["testbed"], out["claim"]["machine_id"]), (0, self.A, "m1"))
        self.assertTrue(out["claim"]["owner"])          # no label: the host's name
        for op in ("take", "refresh", "check"):
            rc, out = self.run_(op, machine="m2")
            self.assertEqual(rc, 2, op)
            self.assertIn("phase2 x", out["said"])
        self.assertEqual(self.run_("take", machine="m2", testbed=self.B)[0], 0)     # another testbed

    def test_the_label_is_only_said(self):
        self.assertEqual(self.run_("take", label="one")[0], 0)
        rc, out = self.run_("take", label="two")
        self.assertEqual((rc, out["claim"]["owner"]), (0, "two"))
        self.assertEqual(self.run_("take", "--purpose", "phase2 x", label="one")[0], 0)     # nor is the purpose the farm's rule
        self.assertEqual(self.run_("take", label="two", machine="m2")[0], 2)        # the label isn't enough
        self.assertEqual(self.run_("release", "--force")[0], 0)
        self.assertEqual(self.run_("show")[1]["said"], "free")

    def test_expired(self):
        """Ours: taken again.  Another machine's: exit 4, untouched, until --takeover."""
        self.run_("take")
        self.expire()
        rc, out = self.run_("take", machine="m2")
        self.assertEqual((rc, out["claim"]["machine_id"]), (4, "m1"))
        self.assertEqual(self.run_("refresh", machine="m2")[0], 2)
        self.assertEqual(self.run_("refresh")[0], 0)
        self.assertEqual(self.run_("take", "--takeover", machine="m2")[0], 2)       # live again
        self.expire()
        self.assertEqual(self.run_("take", "--takeover", machine="m2")[0], 0)
        self.assertEqual(self.run_("take")[0], 2)
        with open(os.path.join(self.dir, self.A, "history.log")) as f:
            self.assertIn("take over the expired claim of", f.read())

    def test_force(self):
        self.run_("take")
        self.assertEqual(self.run_("take", "--force", machine="m2")[0], 0)
        self.assertEqual(self.run_("release", "--force")[0], 0)

    def test_release_is_backshot1s(self):
        """Refused, and pointed there; --force takes this machine's own record away too."""
        rec, other = (os.path.join(self.locks, s + ".claim") for s in (self.A, self.B))
        for p in (rec, other):
            with open(p, "w"):
                pass
        self.run_("take")
        self.assertEqual(self.run_("release"), (2, None))
        self.assertIn("claim release", self.err)
        self.assertTrue(self.run_("show")[1]["live"])
        self.assertTrue(os.path.exists(rec))
        self.assertEqual(self.run_("release", "--force")[0], 0)
        self.assertEqual((self.run_("show")[1]["said"], os.path.exists(rec), os.path.exists(other)), ("free", False, True))

    def test_never_cut_short(self):
        """Ours, live: its end only moves on.  The farm's own claim is as it was."""
        self.run_("take", "--hours", "20")
        for args in (("refresh", "--hours", "2"), ("take", "--hours", "2")):
            c = self.run_(*args)[1]
            self.assertEqual(c["claim"]["hours"], 20, args)
            self.assertGreater(c["claim"]["expires_epoch"], time.time() + 19 * 3600, args)
            self.assertAlmostEqual(c["left"], 20 * 3600, delta=30)
        self.assertEqual(self.run_("refresh", "--hours", "30")[1]["claim"]["hours"], 30)
        self.assertEqual(self.run_("take", "--force", "--hours", "2", machine="m2")[1]["claim"]["hours"], 2)     # another's: anew
        self.run_("take", "--hours", "20", testbed=None, label="a")
        rc, out = self.run_("refresh", "--hours", "2", testbed=None, label="a")
        self.assertEqual((out["claim"]["hours"], "left" in out), (2, False))

    def test_apart_from_the_farms(self):
        self.assertEqual(self.run_("take", testbed=None, label="a")[0], 0)
        self.assertEqual(self.run_("take", machine="m2")[0], 0)
        self.assertEqual(self.run_("release", "--force", machine="m2")[0], 0)
        rc, out = self.run_("show", testbed=None)
        self.assertIn("held by a", out["said"])
        self.assertNotIn("testbed", out["claim"])
        self.assertEqual(sorted(os.listdir(self.farm)), [".lock", "claim.json", "history.log"])
        # The farm's own: an expired claim is free, --takeover isn't its.
        self.assertEqual(self.run_("take", "--takeover", testbed=None, label="a")[0], 3)

    def test_hostile_serials(self):
        for s in ("", ".", "..", "../x", "a/b", "/etc", ".lock", "-x", "a b", "a\n", "a\nb", "$(id)", "x" * 65, "\u00e9"):
            with self.subTest(serial=s):
                rc, out = self.hostile(s)
                self.assertEqual((rc, out), (3, None))
                self.assertIn("isn't a plain serial number", self.err)
        self.assertFalse(os.path.exists(self.dir))

    def hostile(self, serial):
        e = dict(os.environ, FARM_CLAIM_HOST="local", TESTBED_CLAIM_DIR=self.dir, FARM_CLAIM_ID="m1")
        p = subprocess.run([sys.executable, TOOL, "take", "--json", "--testbed=" + serial], env=e, stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, timeout=30)
        self.err = p.stderr.decode()
        return p.returncode, (p.stdout or None)

    def test_two_at_once_agree_on_a_new_machine_id(self):
        """The first claims of a machine, for two testbeds at once: one id."""
        env = dict(os.environ, FARM_CLAIM_HOST="local", TESTBED_CLAIM_DIR=self.dir, HOME=self.tmp.name)
        env.pop("FARM_CLAIM_ID", None)
        ps = [subprocess.Popen([sys.executable, TOOL, "take", "--testbed", f"T{i}", "--json"], env=env, stdout=subprocess.PIPE)
              for i in range(6)]
        ids = {json.loads(p.communicate(timeout=60)[0])["claim"]["machine_id"] for p in ps}
        self.assertEqual(len(ids), 1)
        with open(os.path.join(self.tmp.name, ".config/backotter/farm-claim-id")) as f:
            self.assertEqual({f.read().strip()}, ids)


if __name__ == "__main__":
    unittest.main()
