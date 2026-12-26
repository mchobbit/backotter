"""The smoke run over every Linux corpus dump: its cases draw, the same twice, and pass the rules
(test_families.py's until 2026-12-23: a file, so a process, of its own in t2 self-test)."""

import unittest

import corpus_cases as K
from bs2lib import case as C, families as F, rules


class TestSmoke(unittest.TestCase):
    """Every Linux corpus dump: seeds 0-299 (caps {}) draw without an
    exception, the same twice, and every case's drifted layout passes the
    rules and the source's quirks."""

    def test_every_linux_dump(self):
        from bs2lib import generate as G
        # tinyhat64's TINYHAT (vda2, XFS) is 97 % full by design (docs/design/tinyhat.md), so the
        # rules' 1.1 x used + metadata margin refuses even the source's own size: no BackShot2
        # lane for Tiny Hat yet (bs2lib/sources.py EXCLUDE)
        for g in K.shared([g for g in K.linux_guests() if g != "tinyhat64"]):
            d = K.dump(g)
            h = F.hooks(g, d)
            cs = K.cases(g)
            self.assertEqual(len(cs), K.SEEDS)
            for seed in range(0, K.SEEDS, 10):
                self.assertEqual(G.generate(g, None, d, seed, caps={}), cs[seed], f"{g} seed {seed}: not deterministic")
            for seed, c in enumerate(cs):
                bad = rules.check(d, C.replay(c, d), c["edits"], hooks=h)
                self.assertEqual(bad, [], f"{g} seed {seed}")


if __name__ == "__main__":
    unittest.main()
