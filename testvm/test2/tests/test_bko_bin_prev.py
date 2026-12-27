"""The set that a promotion replaces: testvm/promote-bins.sh keeps a host's bko-bin as
bko-bin.prev-YYYYMMDD, and testvm/janitor-rules.tsv keeps the newest such copy.  Against
test_round_dist's fake hosts and test_janitor's fake tree."""

import os
import re
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)

import test_janitor as TJ  # noqa: E402
import test_round_dist as RD  # noqa: E402

W = "backotter-work"


@unittest.skipUnless(RD.REAL_RSYNC, "no rsync here")
class Promoted(unittest.TestCase):
    def setUp(self):
        self.w = RD.World()
        self.addCleanup(self.w.close)
        self.source("new")
        self.w.put("chopin", f"{W}/holt-bin/linux/bko-holt", "holt new\n", 0o755)

    def source(self, tag):
        for p in ("linux", "linux-arm64"):
            self.w.put("chopin", f"{W}/bko-bin/{p}/restic-bko", f"restic {p} {tag}\n", 0o755)
        self.w.put("chopin", f"{W}/bko-bin/SHA256SUMS", self.w.sums("chopin", f"{W}/bko-bin"))

    def promote(self, *args):
        r = self.w.run([RD.PROMOTE, "--sets", "bko-bin,holt-bin"] + list(args))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def dirs(self, host):
        return sorted(os.listdir(os.path.join(self.w.home(host), W)))

    def test_the_first_set_of_a_day_is_kept(self):
        for h, own in (("cage", "linux"), ("bigfoot", "linux-arm64")):
            with self.subTest(host=h):
                self.source("new")
                self.w.put(h, f"{W}/bko-bin/{own}/restic-bko", "restic old\n", 0o755)
                self.w.put(h, f"{W}/bko-bin/haiku/rustic-bko", "gone in the new set\n", 0o755)
                self.w.put(h, f"{W}/holt-bin/{own}/bko-holt", "holt old\n", 0o755)
                old = self.w.files(h, f"{W}/bko-bin")
                self.promote("--dry-run", "--delete", h)
                self.assertEqual(self.dirs(h), ["bko-bin", "holt-bin"])
                self.promote("--delete", h)
                prev = [d for d in self.dirs(h) if d not in ("bko-bin", "holt-bin")]
                self.assertEqual(len(prev), 1, prev)   # (nothing of holt-bin's, and no .part)
                self.assertRegex(prev[0], r"^bko-bin\.prev-\d{8}$")
                self.assertEqual(self.w.files(h, f"{W}/{prev[0]}"), old)
                self.assertTrue(os.access(os.path.join(self.w.home(h), W, prev[0], own, "restic-bko"), os.X_OK))
                self.assertEqual(self.w.read(h, f"{W}/bko-bin/{own}/restic-bko"), f"restic {own} new\n")
                self.source("newer")
                self.promote("--delete", h)
                self.assertEqual(self.w.read(h, f"{W}/bko-bin/{own}/restic-bko"), f"restic {own} newer\n")
                self.assertEqual(self.dirs(h), ["bko-bin", prev[0], "holt-bin"])
                self.assertEqual(self.w.files(h, f"{W}/{prev[0]}"), old)

    def test_a_first_set_has_none_before_it(self):
        os.makedirs(os.path.join(self.w.home("cage"), W))
        self.promote("cage")
        self.promote("cage")   # up to date
        self.assertEqual(self.dirs("cage"), ["bko-bin", "holt-bin"])

    def test_a_set_that_cant_be_kept_isnt_replaced(self):
        self.w.put("cage", f"{W}/bko-bin/linux/restic-bko", "restic old\n", 0o755)
        self.w.put("cage", "bin/cp", "#!/bin/sh\nmkdir \"$3\"; exit 1\n", 0o755)
        r = self.w.run([RD.PROMOTE, "--sets", "bko-bin", "cage"])
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertTrue(re.search(r"bko-bin not copied to bko-bin\.prev-\d{8}: left as it was", r.stderr), r.stderr)
        self.assertEqual((self.w.read("cage", f"{W}/bko-bin/linux/restic-bko"), self.dirs("cage")), ("restic old\n", ["bko-bin"]))


class Kept(unittest.TestCase):
    """The shipped rules: the newest bko-bin.prev-YYYYMMDD stays however old it is, and neither a
    copy cut short nor another bko-bin.* stays in its place."""

    def test_the_newest_stays(self):
        j = TJ.Janitor("plan")   # (its fake tree, for its setUp, write_rules and plan alone)
        j.setUp()
        self.addCleanup(j.tearDown)
        with open(TJ.RULES, encoding="utf-8") as f:
            j.write_rules([x.rstrip("\n").replace("/bkoscratch", j.b) for x in f])
        w = os.path.join(j.t, "home", W)
        for i, n in enumerate(("prev-20261101", "prev-20261115", "prev-20261120.part.77", "old")):
            TJ.mk(f"{w}/bko-bin.{n}")
            TJ.age(f"{w}/bko-bin.{n}", TJ.OLD + i * 3600)
        kept = {os.path.basename(p): u["keep"] for p, u in j.plan().items() if "/bko-bin." in p}
        self.assertEqual(kept, {"bko-bin.prev-20261101": None, "bko-bin.prev-20261115": "one of the newest 1",
                                "bko-bin.prev-20261120.part.77": None, "bko-bin.old": None})


if __name__ == "__main__":
    unittest.main()
