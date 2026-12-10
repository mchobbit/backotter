"""stick-backup-qemu.py's Janitor: --keep-failed keeps a failed guest's files, not its case's.

The stick-stacks farm runs of 2026-12-10 (findings F14, H6): once one guest of a
multi-guest case (Q35-Q41) had failed, --keep-failed kept every later guest's
disk images too, passing ones included (Janitor.done checked the whole case's
failures), and WORK_DIR outgrew its cmp-run.sh reservation.  Now each guest is
judged by the failures since its mark, a file already kept is never deleted by
a later guest's done, and --keep-max bounds what is kept.  No VM is started:

    python3 -m unittest discover -s testvm/realworld/tests
"""

import argparse
import importlib.machinery
import importlib.util
import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stick-backup-qemu.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stick_backup_qemu", SCRIPT)
    spec = importlib.util.spec_from_loader("stick_backup_qemu", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


sbq = load()


class JanitorTest(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="sbq-janitor-")
        self.addCleanup(shutil.rmtree, self.work, True)
        self.res = sbq.Results(self.work)
        self.jan = None
        self.devnull = open(os.devnull, "w")
        self.addCleanup(self.devnull.close)
        self._stdout, sys.stdout = sys.stdout, self.devnull
        self.addCleanup(setattr, sys, "stdout", self._stdout)

    def janitor(self, keep_failed=True, keep_max=None):
        a = argparse.Namespace(work=self.work, keep_failed=keep_failed, keep_max=keep_max)
        self.jan = sbq.Janitor(a, self.res)
        self.addCleanup(self.jan.stop.set)
        return self.jan

    def touch(self, name, size=4096):
        p = os.path.join(self.work, name)
        with open(p, "wb") as f:
            f.write(b"x" * size)
        return p

    def there(self, name):
        return os.path.exists(os.path.join(self.work, name))

    def test_passing_guest_after_a_failed_one_is_freed(self):
        jan = self.janitor()
        m = jan.mark("Q35")
        self.touch("q35-ubuntu26-raid-d0.qcow2")
        self.res.check("Q35", False, "ubuntu26-raid: PASS")
        jan.done(("Q35",), "q35-ubuntu26-raid-*.qcow2", since=m)
        m = jan.mark("Q35")
        self.touch("q35-debian13-stack-d0.qcow2")
        self.res.check("Q35", True, "debian13-stack: PASS")
        jan.done(("Q35",), "q35-debian13-stack-*.qcow2", since=m)
        self.assertTrue(self.there("q35-ubuntu26-raid-d0.qcow2"), "the failed guest's file is kept")
        self.assertFalse(self.there("q35-debian13-stack-d0.qcow2"), "the passing guest's file is freed")

    def test_kept_file_survives_a_later_passing_unit_with_a_wider_pattern(self):
        jan = self.janitor()
        m = jan.mark("Q36")
        self.touch("q36-ubuntu26-raid-drop1-d0.qcow2")
        self.res.check("Q36", False, "ubuntu26-raid-drop1: PASS")
        jan.done(("Q36",), "q36-ubuntu26-raid-*.qcow2", since=m)
        m = jan.mark("Q36")
        self.touch("q36-ubuntu26-raid-drop0-d1.qcow2")
        self.res.check("Q36", True, "ubuntu26-raid-drop0: PASS")
        jan.done(("Q36",), "q36-ubuntu26-raid-*.qcow2", since=m)
        self.assertTrue(self.there("q36-ubuntu26-raid-drop1-d0.qcow2"))
        self.assertFalse(self.there("q36-ubuntu26-raid-drop0-d1.qcow2"))

    def test_without_a_mark_the_whole_case_counts(self):
        jan = self.janitor()
        self.touch("q38-uncovered.raw")
        self.res.check("Q38", False, "refused")
        jan.done(("Q38",), "q38-*.raw")
        self.assertTrue(self.there("q38-uncovered.raw"))

    def test_without_keep_failed_everything_goes(self):
        jan = self.janitor(keep_failed=False)
        m = jan.mark("Q35")
        self.touch("q35-solus-d0.qcow2")
        self.res.check("Q35", False, "solus: PASS")
        jan.done(("Q35",), "q35-solus-*.qcow2", since=m)
        self.assertFalse(self.there("q35-solus-d0.qcow2"))

    def test_keep_max_bounds_what_is_kept(self):
        mib = 2 ** 20
        jan = self.janitor(keep_max=3 * mib / 2 ** 30)  # 3 MiB, in GiB
        for g in ("a", "b"):
            m = jan.mark("Q40")
            self.touch(f"q40-{g}-d0.qcow2", 2 * mib)
            self.res.check("Q40", False, f"{g}: PASS")
            jan.done(("Q40",), f"q40-{g}-*.qcow2", since=m)
        self.assertTrue(self.there("q40-a-d0.qcow2"), "the first failure fits --keep-max")
        self.assertFalse(self.there("q40-b-d0.qcow2"), "the second would exceed --keep-max: freed")


if __name__ == "__main__":
    unittest.main()
