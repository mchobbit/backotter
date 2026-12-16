"""stick-backup-qemu.py's room: the cmp-run.sh --reserve D M a run's cases need (--room).

Q40 ran under a fixed `--reserve 17 8 --work-max 17` (docs/design/stick-stacks.md,
"For the user": "Q40 at 17 GiB is tight"): solus49 alone peaks at 16.3 GiB, so a
failure kept before it, or the sampler's one-second overshoot, ended the run in
a STOP.  Now the run sizes D from the guests chosen (Q40_PEAK_GIB, measured),
runs Q40's guests the largest first, and refuses a --work-max under the need at
once.  No VM is started:

    python3 -m unittest discover -s testvm/realworld/tests
"""

import argparse
import importlib.machinery
import importlib.util
import os
import shutil
import subprocess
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
STACKS_RUN = ["Q5", "Q35", "Q36", "Q37", "Q38", "Q39", "Q40", "Q41", "Q42"]


def ns(guests=None, keep_failed=False, keep_max=None):
    return argparse.Namespace(roundtrip_guests=",".join(guests) if guests else None,
                              keep_failed=keep_failed, keep_max=keep_max)


class RoomOfTest(unittest.TestCase):
    def test_peak_plus_a_tenth_up_to_a_whole_gib(self):
        self.assertEqual(sbq.room_of(15.3), 17)     # the full run's --reserve 17
        self.assertEqual(sbq.room_of(16.3), 18)     # solus49
        self.assertEqual(sbq.room_of(15.6), 18)     # ubuntu26-zfsmirror + 2 kept

    def test_a_whole_figure_is_not_rounded_past(self):
        # 1.10 * 10.0 is 11.000000000000002 in floating point: 11, not 12.
        self.assertEqual(sbq.room_of(10.0), 11)
        self.assertEqual(sbq.room_of(0.0), 0)


class Q40OrderTest(unittest.TestCase):
    def test_every_roundtrip_guest_is_measured(self):
        self.assertEqual(sorted(g for g in sbq.ROUNDTRIP if g not in sbq.Q40_PEAK_GIB), [])

    def test_largest_first(self):
        got = sbq.q40_order(list(sbq.ROUNDTRIP))
        self.assertEqual(got[:3], ["solus49", "ubuntu26-zfsmirror", "ubuntu26-raid"])
        self.assertEqual(sorted(got), sorted(sbq.ROUNDTRIP))
        peaks = [sbq.Q40_PEAK_GIB[g] for g in got]
        self.assertEqual(peaks, sorted(peaks, reverse=True))

    def test_unmeasured_guest_counts_as_the_largest_and_ties_keep_their_order(self):
        self.assertEqual(sbq.q40_order(["alpine324-lvm", "newguest", "solus49"]),
                         ["newguest", "solus49", "alpine324-lvm"])
        self.assertEqual(sbq.q40_order(["solus49", "newguest"]), ["solus49", "newguest"])

    def test_q40_guests_reads_roundtrip_guests(self):
        self.assertEqual(sbq.q40_guests(ns(["alpine324-luks", "ubuntu26-luks"])),
                         ["ubuntu26-luks", "alpine324-luks"])
        self.assertEqual(sbq.q40_guests(ns())[0], "solus49")


class RoomNeededTest(unittest.TestCase):
    def test_q40_alone_needs_its_largest_guest(self):
        d, how = sbq.room_needed(ns(), ["Q40"])
        self.assertEqual(d, 18)
        self.assertEqual(how[0], "Q40 solus49: 16.3 -> 18")

    def test_kept_files_sit_under_every_guest_but_the_first(self):
        d, how = sbq.room_needed(ns(keep_failed=True, keep_max=2), ["Q40"])
        self.assertEqual(d, 18)
        self.assertEqual(how[0], "Q40 solus49: 16.3 -> 18")
        self.assertEqual(how[1], "Q40 ubuntu26-zfsmirror: 13.6 + 2 kept -> 18")
        # A larger --keep-max makes the second guest the one that sizes the run.
        self.assertEqual(sbq.room_needed(ns(keep_failed=True, keep_max=4), ["Q40"])[0], 20)

    def test_without_solus49(self):
        rest = [g for g in sbq.ROUNDTRIP if g != "solus49"]
        self.assertEqual(sbq.room_needed(ns(rest), ["Q40"])[0], 15)
        self.assertEqual(sbq.room_needed(ns(rest, True, 2), ["Q40"])[0], 16)

    def test_small_guests_fit_a_small_reservation(self):
        self.assertEqual(sbq.room_needed(ns(["alpine324-luks", "alpine324-lvm"], True, 2), ["Q40"])[0], 7)

    def test_keep_max_without_keep_failed_counts_nothing(self):
        self.assertEqual(sbq.room_needed(ns(keep_max=2), ["Q40"])[0], 18)

    def test_the_stacks_cases_together(self):
        # Q40 after Q5 and Q35-Q39: solus49 may sit over a failure kept before it.
        d, how = sbq.room_needed(ns(keep_failed=True, keep_max=2), STACKS_RUN)
        self.assertEqual(d, 21)
        self.assertIn("Q40 solus49: 16.3 + 2 kept -> 21", how)
        self.assertEqual(sbq.room_needed(ns(), STACKS_RUN)[0], 18)

    def test_multipart_case_counts_its_own_kept_parts_even_first(self):
        self.assertEqual(sbq.room_needed(ns(keep_failed=True, keep_max=2), ["Q41"])[0], 18)
        self.assertEqual(sbq.room_needed(ns(), ["Q41"])[0], 16)
        self.assertEqual(sbq.room_needed(ns(keep_failed=True, keep_max=2), ["Q42"])[0], 11)

    def test_the_full_run_keeps_its_17(self):
        self.assertEqual(sbq.room_needed(ns(), list(sbq.ALL))[0], 17)

    def test_unbounded_keep_is_said(self):
        _, how = sbq.room_needed(ns(keep_failed=True), ["Q40"])
        self.assertTrue(how[-1].startswith("--keep-failed without --keep-max"))


class MainTest(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="sbq-room-")
        self.addCleanup(shutil.rmtree, self.d, True)

    def run_script(self, *args):
        return subprocess.run([sys.executable, SCRIPT, *args], capture_output=True, text=True, timeout=60)

    def test_room_prints_d_and_m_and_needs_no_paths(self):
        p = self.run_script("--room", "--cases", "Q40", "--keep-failed", "--keep-max", "2")
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(p.stdout, f"18 {sbq.ROOM_MEM_GIB}\n")
        self.assertIn("Q40 solus49: 16.3 -> 18", p.stderr)

    def test_room_for_chosen_guests(self):
        p = self.run_script("--room", "--cases", "Q40", "--roundtrip-guests", "ubuntu26-luks,alpine324-luks")
        self.assertEqual(p.stdout, f"11 {sbq.ROOM_MEM_GIB}\n")

    def test_keep_max_still_needs_keep_failed(self):
        p = self.run_script("--room", "--cases", "Q40", "--keep-max", "2")
        self.assertEqual(p.returncode, 2)
        self.assertIn("--keep-max needs --keep-failed", p.stderr)

    def test_a_run_still_needs_its_paths(self):
        p = self.run_script("--cases", "Q40")
        self.assertEqual(p.returncode, 2)
        self.assertIn("are needed (all but --room)", p.stderr)

    def test_work_max_under_the_need_is_refused_before_anything_is_made(self):
        work = os.path.join(self.d, "work")
        p = self.run_script(os.path.join(self.d, "img"), self.d, self.d, work, "--cases", "Q40",
                            "--work-max", "17", "--keep-failed", "--keep-max", "2")
        self.assertEqual(p.returncode, 2)
        self.assertIn("--work-max 17 is under the 18 GiB these cases need", p.stderr)
        self.assertIn("cmp-run.sh --reserve 18 8 with --work-max 18", p.stderr)
        self.assertIn("room: Q40 solus49: 16.3 -> 18", p.stdout)
        self.assertFalse(os.path.exists(work))

    def test_work_max_at_the_need_passes_the_check(self):
        work = os.path.join(self.d, "work")
        # Past the room check the run looks for GUEST_DIR's disk, which isn't there.
        p = self.run_script(os.path.join(self.d, "img"), os.path.join(self.d, "none"), self.d, work,
                            "--cases", "Q40", "--work-max", "18", "--keep-failed", "--keep-max", "2")
        self.assertNotIn("is under the", p.stderr)
        self.assertIn("room: these cases need cmp-run.sh --reserve 18 8, --work-max 18", p.stdout)
        self.assertIn("Q40's guests, the largest first (room): solus49,ubuntu26-zfsmirror,", p.stdout)
        self.assertIn("want one qcow2", p.stderr)


if __name__ == "__main__":
    unittest.main()
