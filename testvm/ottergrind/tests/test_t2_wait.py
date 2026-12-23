"""t2-wait.sh: done, still running, and the guard time."""
import os
import subprocess
import tempfile
import unittest

TOOL = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "t2-wait.sh")


class T2Wait(unittest.TestCase):
    def wait(self, lines, *args):
        with tempfile.NamedTemporaryFile("w", suffix=".pids", delete=False) as f:
            f.write("".join(l + "\n" for l in lines))
        try:
            p = subprocess.run(["bash", TOOL, f.name] + list(args), stdout=subprocess.PIPE, timeout=60)
            return p.returncode, p.stdout.decode()
        finally:
            os.unlink(f.name)

    def test_done(self):
        rc, out = self.wait(["999999 holt /nonexistent"], "5")
        self.assertEqual(rc, 0)
        self.assertIn("holt done", out)

    def test_running_and_guard(self):
        sl = subprocess.Popen(["sleep", "60"])
        try:
            rc, out = self.wait(["%d guest /nonexistent" % sl.pid], "1")
            self.assertEqual(rc, 3)
            self.assertIn("guest running", out)
            rc, _ = self.wait(["%d guest /nonexistent" % sl.pid], "60", "2000-01-01T00:00:00Z")
            self.assertEqual(rc, 4)
        finally:
            sl.kill()
            sl.wait()

    def test_guard_needs_seconds(self):
        rc, _ = self.wait(["999999 holt /nonexistent"], "5", "2000-01-01T00:00Z")
        self.assertEqual(rc, 2)


if __name__ == "__main__":
    unittest.main()
