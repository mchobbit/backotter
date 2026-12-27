"""testvm/realworld/stick-backup-qemu.py's --cases: a name it doesn't know is refused, for --room too,
and a run in which an asked case left no result ends with 1.  No VM is started."""

import contextlib
import importlib.machinery
import importlib.util
import io
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(os.path.dirname(HERE)), "realworld", "stick-backup-qemu.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stick_backup_qemu_cases", SCRIPT)
    mod = importlib.util.module_from_spec(importlib.util.spec_from_loader("stick_backup_qemu_cases", loader))
    loader.exec_module(mod)
    return mod


sbq = load()


class Names(unittest.TestCase):
    def run_script(self, *args):
        return subprocess.run([sys.executable, "-B", SCRIPT, *args], capture_output=True, text=True, timeout=60)

    def test_unknown_names_are_refused(self):
        for args in (("--room",), ("img", "guest", "luks", "/nonexistent/work")):
            for cases, named in (("Q3,Q99", "Q99"), ("Q3,q5,Q40r", "q5, Q40r"), ("Q3,", "''")):
                with self.subTest(args=args, cases=cases):
                    p = self.run_script(*args, "--cases", cases)
                    self.assertEqual((p.returncode, p.stdout), (2, ""))
                    self.assertIn(f"--cases: no such case: {named}\n", p.stderr)

    def test_every_known_name_passes(self):
        p = self.run_script("--room", "--cases", ",".join([*sbq.ALL, *sbq.STACK_CASES, "Q43r", "Q44r"]))
        self.assertEqual(p.returncode, 0, p.stderr)
        p = self.run_script("--room", "--cases", "Q43,Q43r")
        self.assertEqual((p.returncode, p.stdout), (0, f"12 {sbq.ROOM_MEM_GIB}\n"), p.stderr)


class NoResult(unittest.TestCase):
    """main() with Q6 alone: the sticks made already, its function a stand-in."""

    def run_main(self, q6):
        with tempfile.TemporaryDirectory() as d:
            for f in ("guest.qcow2", "stick.raw", "image-sector0", "stick-base.qcow2", "small-base.qcow2", "vars.fd"):
                with open(os.path.join(d, f), "w"):
                    pass
            os.mkdir(os.path.join(d, "guest"))
            os.rename(os.path.join(d, "guest.qcow2"), os.path.join(d, "guest", "guest.qcow2"))
            out = io.StringIO()
            with mock.patch.object(sbq, "refused_case", q6), mock.patch.object(sbq, "overlay", lambda new, base: new), \
                    mock.patch.object(sys, "argv", [SCRIPT, "img", os.path.join(d, "guest"), "luks", d, "--cases", "Q6"]), \
                    contextlib.redirect_stdout(out):
                return sbq.main(), out.getvalue()

    def test_a_case_that_never_ran_is_no_pass(self):
        rc, out = self.run_main(lambda *a: None)
        self.assertIn("Q6: not run", out)
        self.assertEqual(rc, 1)

    def test_a_case_that_passed(self):
        rc, out = self.run_main(lambda a, res, case, *more: res.check(case, True, "refused"))
        self.assertIn("Q6: PASS", out)
        self.assertEqual(rc, 0)


if __name__ == "__main__":
    unittest.main()
