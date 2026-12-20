"""The tier-0-only sources (bs2lib/sources.py "tier0", 2026-12-17: the BSDs, illumos
and Redox, whose families have no tier 1 driver in BackShot2 yet; Haiku's was one until
its case mode, tests/test_bs2_haiku.py): bs2-host
makes one ready from its corpus dump (no boot), its generation is the dump's, the
space preflight counts no preparation for it, and bs2 holds it on every host that
answers, with no tier 1 or 2 case.  Nothing here reaches a host."""

import json
import os
import shutil
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
from test_bs2_hosts import load_bs2, load_host  # noqa: E402
from bs2lib import sources as S, space as SP  # noqa: E402

B = load_bs2()


class Host(unittest.TestCase):
    def setUp(self):
        self.H = load_host()
        self.tmp = tempfile.mkdtemp()
        self.root = mock.patch.object(self.H, "ROOT", self.tmp)
        self.root.start()

    def tearDown(self):
        self.root.stop()
        shutil.rmtree(self.tmp)

    def test_generation_is_the_corpus_dumps(self):
        for s in S.tier0_only()[:1]:   # (the BSDs', Haiku's and illumos' built ones are no_prep(): their guests' generation)
            self.assertEqual(self.H.generation(s), S.corpus_gen(s))
        self.assertTrue(self.H.generation("omnios58").startswith("corpus:"))   # (omnios60 is built: illumos' case mode)

    def test_ready_from_the_corpus_dump(self):
        d = self.H.source_dir("redox")
        os.makedirs(d)
        words = self.H.source_from_corpus("redox", d)
        self.assertIn("its corpus dump, tier 0 only", words)
        with open(f"{d}/src.json") as f, open(os.path.join(S.CORPUS, "redox", "src.json")) as g:
            self.assertEqual(json.load(f), json.load(g))
        self.assertEqual(self.H.source_ready("redox"), S.corpus_gen("redox"))
        self.assertIn("ready (its corpus dump)", self.H.source_from_corpus("redox", d))
        # A refreshed corpus dump is a new generation: made again.
        with open(f"{d}/gen", "w") as f:
            f.write("corpus:0000000000000000\n")
        self.assertIsNone(self.H.source_ready("redox"))
        self.assertIn("tier 0 only", self.H.source_from_corpus("redox", d))
        self.assertFalse(self.H.tools_wanted(S.dump("redox")))


class Bs2(unittest.TestCase):
    def test_space_counts_a_dump_only(self):
        for s in S.tier0_only()[:1]:
            self.assertEqual(SP.estimate(s), (0, 1 << 20, "measured"), s)

    def test_held_everywhere_a_host_answers(self):
        out = mock.Mock(returncode=0, stdout="@ceiling 9.0 10.1\ndebian13\n")
        with mock.patch.object(B, "ssh", return_value=out), mock.patch.object(B, "RUN_HOSTS", {"cage": "cage"}), \
                mock.patch.object(B, "disk_ok", return_value=False):
            have = B.held(["debian13", "omnios58", "redox"])   # (freebsd15: built since the BSDs' tier 1)
        self.assertEqual(have["cage"], {"debian13", "omnios58", "redox"})
        bad = mock.Mock(returncode=255, stdout="")
        with mock.patch.object(B, "ssh", return_value=bad), mock.patch.object(B, "RUN_HOSTS", {"cage": "cage"}):
            self.assertEqual(B.held(["freebsd15"])["cage"], set())

    def test_in_sources_and_home(self):
        for s in S.tier0_only():
            self.assertIn(s, B.SOURCES)
            self.assertIn(s, B.HOME)
            self.assertEqual(B.n_of(20, s), 0)
            self.assertEqual(B.tier2_of(s, list(B.SOURCES)), 0)
        self.assertNotIn("guix15-luks", B.SOURCES)


if __name__ == "__main__":
    unittest.main()
