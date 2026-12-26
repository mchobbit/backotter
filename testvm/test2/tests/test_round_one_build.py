"""plan.py's one_build (script audit issue 11, the planner's half): a round whose binaries differ
between the hosts in use is refused, with the hosts and each build's commits named; over the
synthetic world of tests/fixtures/p2/world.py.  And the sums facts_host.py gives of an arm64 host's
set.  build-round.sh's half: test_round_name.py."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))   # (test_plan.py says why)
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import plan   # noqa: E402
import world             # noqa: E402

HOSTS3 = ("chopin", "cinqcent", "cage")


class OneBuild(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-one-build-")
        cls.w = world.World(cls.tmp)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def facts(self, hosts=HOSTS3, **sets):
        """Facts with SETS' rel4 set on the hosts named, the fixture's on the others."""
        f = self.w.facts(hosts=hosts)
        for h, s in sets.items():
            f[h]["sets"]["roundrel4"] = s
        return f

    def other(self, commits="c2", **kw):
        return self.w.binset("rel4b", self.w.forks[commits], **kw)

    def test_a_round_built_twice_is_refused(self):
        f = self.facts(cage=self.other())
        for word in ("SticTest2 rel4", "SticTest2 rel4 debian12", "GateTest2 rel4", "SticTest2 rel4 plan"):
            with self.subTest(word):
                with self.assertRaises(plan.PlanError) as e:
                    self.w.plan(word, facts=f, hosts=HOSTS3)
                text = str(e.exception)
                a, b = self.w.round_commits["rel4"], self.w.forks["c2"]
                self.assertIn("round rel4 isn't one build on the hosts in use", text)
                self.assertIn(f"chopin, cinqcent: restic {a['restic'][:7]}, rustic {a['rustic'][:7]}, rustic_core {a['rustic_core'][:7]}; "
                              f"cage: restic {b['restic'][:7]}, rustic {b['rustic'][:7]}, rustic_core {b['rustic_core'][:7]}", text)
                self.assertIn("--dist-only --replace", text)
        # the hosts of one build run it
        self.assertTrue(self.w.plan("SticTest2 rel4 plan", facts=f, hosts=HOSTS3[:2]).cells)
        self.assertTrue(self.w.plan("SticTest2 rel4 plan", facts={"cage": f["cage"]}, hosts=("cage",)).cells)

    def test_the_default_round_too(self):
        """The same commits built again (another toolchain): the default round at the fork heads."""
        f = self.facts(cage=self.other("c0"))
        with self.assertRaisesRegex(plan.PlanError, "round rel4 isn't one build"):
            self.w.plan("SticTest2 plan", facts=f, hosts=HOSTS3)

    def test_one_binary_is_enough(self):
        s = self.w.binset("rel4", self.w.round_commits["rel4"], only={"haiku/rustic-bko": "rel4b"})
        with self.assertRaisesRegex(plan.PlanError, r"\(binaries that differ: 1, haiku/rustic-bko first\)"):
            self.w.plan("SticTest2 rel4 plan", facts=self.facts(cinqcent=s), hosts=HOSTS3)

    def test_more_files_are_no_other_build(self):
        """mx25holes1: arm64 was added on two of six hosts, and a commit file beside it."""
        s = self.w.binset("rel4", self.w.round_commits["rel4"])
        s["sums"].update({"linux-arm64/restic-bko": "a" * 64, "linux-arm64/rustic-bko": "b" * 64, "restic-commit": "c" * 64,
                          "linux/restic-bko.digest": "d" * 64})
        t = self.w.binset("rel4", self.w.round_commits["rel4"])
        t["sums"].update({"linux-arm64/restic-bko": "e" * 64, "restic-commit": "f" * 64, "linux/restic-bko.digest": "0" * 64})
        self.assertTrue(self.w.plan("SticTest2 rel4 plan", facts=self.facts(chopin=s, cage=t), hosts=HOSTS3).cells)

    def test_an_arm64_host_is_held_to_its_own_directories(self):
        s = self.other()        # an older build of the amd64 platforms, which bigfoot never runs
        s["sums"]["linux-arm64/restic-bko"] = "a" * 64
        hosts = ("chopin", "bigfoot")
        f = self.facts(hosts=hosts, bigfoot=s)
        f["bigfoot"]["machine"] = "aarch64"
        self.assertTrue(self.w.plan("SticTest2 rel4 plan", facts=f, hosts=hosts).cells)

    def test_a_host_without_the_round_is_named_as_before(self):
        f = self.facts()
        f["cage"]["sets"]["roundrel4"] = None
        p = self.w.plan("SticTest2 rel4 plan", facts=f, hosts=HOSTS3)
        self.assertEqual(p.set["missing_on"], ["cage"])


class Arm64Facts(unittest.TestCase):
    """facts_host.py against a fake root: an arm64 host has a round's *-arm64 directories alone, each
    with its SHA256SUMS and none at the top, and was told it has no such round."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="t2-arm64-facts-")
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.work = os.path.join(self.tmp, "home", "m", "backotter-work")

    def put(self, path, text):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)

    def sets(self, machine):
        self.put(os.path.join(self.tmp, "proc", "sys", "kernel", "arch"), machine + "\n")
        with open(os.path.join(os.path.dirname(HERE), "t2lib", "facts_host.py"), "rb") as f:
            p = subprocess.run([sys.executable, "-I", "-", "--work", self.work, "--user", "m", "--home", os.path.dirname(self.work),
                                "--want", json.dumps({"sets": ["bko-bin", "roundrel4", "roundrel5"]})], stdin=f,
                               capture_output=True, env=dict(os.environ, T2_FACTS_ROOT=self.tmp), timeout=60)
        self.assertEqual(p.returncode, 0, p.stderr)
        return json.loads(p.stdout)["sets"]

    def test_an_arm64_hosts_sums(self):
        for d, x in (("roundrel4/bin", "a"), ("bko-bin", "b")):
            self.put(os.path.join(self.work, d, "linux-arm64", "SHA256SUMS"), x * 64 + "  ./restic-bko\n" + "c" * 64 + "  ./restic-commit\n")
            self.put(os.path.join(self.work, d, "linux-arm64", "restic-commit"), "5" * 40 + "\n")
        s = self.sets("aarch64")
        self.assertEqual(s["roundrel4"]["sums"], {"linux-arm64/restic-bko": "a" * 64, "linux-arm64/restic-commit": "c" * 64})
        self.assertEqual(s["roundrel4"]["commits"], {"linux-arm64/restic-bko": "5" * 40})
        self.assertEqual(s["bko-bin"]["sums"]["linux-arm64/restic-bko"], "b" * 64)
        self.assertIsNone(s["roundrel5"])
        # an amd64 host with no top SHA256SUMS doesn't have the round (yet)
        self.assertEqual(self.sets("x86_64"), {"bko-bin": None, "roundrel4": None, "roundrel5": None})


if __name__ == "__main__":
    unittest.main()
