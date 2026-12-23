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
        rc, out = self.run_("take", owner="a")   # own claim again: a refresh, start kept
        self.assertEqual((rc, out["claim"]["started"], out["claim"]["purpose"]), (0, started, "OtterGrind1 r5"))
        self.assertEqual(self.run_("release", owner="b")[0], 2)
        self.assertEqual(self.run_("release", owner="a")[0], 0)
        self.assertEqual(self.run_("release", owner="a")[1]["said"], "nothing to release")
        self.assertEqual(self.run_("take", owner="b")[0], 0)
        with open(os.path.join(self.dir, "history.log")) as f:
            hist = f.read()
        self.assertIn("take by a@", hist)
        self.assertIn("release by a@", hist)

    def test_expired_is_free(self):
        self.assertEqual(self.run_("take", owner="a")[0], 0)
        p = os.path.join(self.dir, "claim.json")
        with open(p) as f:
            c = json.load(f)
        c["expires_epoch"] = int(time.time()) - 5
        with open(p, "w") as f:
            json.dump(c, f)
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


if __name__ == "__main__":
    unittest.main()
