"""BackShot1's layout comparison (bs1-verify, bs1-layout): the restored
system's dump against the source's, by HoltTest1's judge.py.  No root, no
target: the scripts' own text, and dumps made here."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot.
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
REPO = TESTS.parent.parent.parent
BS1 = REPO / "testvm" / "realworld" / "backshot1"
VERIFY = BS1 / "bs1-verify"
BASH = shutil.which("bash")


def one(pattern, text, what):
    m = re.findall(pattern, text, re.M)
    assert len(m) == 1, f"{what}: {len(m)} matches of {pattern}"
    return m[0]


class FitLine(unittest.TestCase):
    """bs1-verify reads from the attempt's plan.txt whether load fitted the
    layout, and with which PCT.  The plan's lines are made here from load's own
    format strings (holt/src/load), so a change of their words fails here."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.line = one(r"^fit=\$\(sed .*$", VERIFY.read_text(), "bs1-verify's fit")

    def fit(self, plan=None):
        if plan is not None:
            (self.t / "plan.txt").write_text(plan)
        r = subprocess.run([BASH, "-c", f'set -uo pipefail; ATTEMPT=$1\n{self.line}\nprintf "[%s]" "$fit"', "x", str(self.t)],
                           capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return r.stdout

    def report(self, by, disk="nvme0n1", target="/dev/vdb"):
        fit, plan = ((REPO / "holt/src/load" / n).read_text() for n in ("fit.rs", "plan.rs"))
        largest = one(r'fn shown\(.*\{\n\s+match self \{\n\s+By::Largest\(p\) => format!\("(.*)"\)', fit, "load's --fit-largest")
        line = one(r'"(\{\} -> \{\}: fitted with .*)"', fit, "load's fit report")
        lead = one(r'for l in p\.fit\.report\(\) \{\n\s+out \+= &format!\("(.*)\\n"\)', plan, "the plan's fit lines")
        for x in (disk, target, largest.replace("{p}", str(by)), "64 GiB", "48 GiB", "134217694", "100663262"):
            line = line.replace("{}", x, 1)
        return lead.replace("{l}", line) + "\n"

    def test_fitted(self):
        head = "# bko-holt load plan\n#   nvme0n1 (64 GiB) -> /dev/vdb\n#\n# Fit: this is not the source's geometry\n"
        rest = "#     nvme0n1p3 (LVM) shrinks by 16 GiB: 131072000 -> 97517568 sectors\n\n# ---- partition ----\n"
        self.assertEqual(self.fit(head + self.report(75) + rest), "[75]")
        # An option of load's own command line, with no fit made of it (a disk
        # of the source's size), and a bigger disk whose new end stays unused.
        self.assertEqual(self.fit(head.replace("Fit: this", "Not: this") + "# bko-holt load --fit-largest 75 x.json\n" + rest), "[]")

    def test_no_plan(self):
        self.assertEqual(self.fit(), "[]")

    def test_handed_to_the_file_comparison(self):
        """lvm_groups may call a group fitted only then (bs1-manifest --fitted)."""
        text = VERIFY.read_text()
        cmd = one(r'(?s)(^python3 "\$HERE/bs1-manifest" --compare .*?) 2>&1', text, "bs1-verify's file comparison")
        self.assertIn("${fit:+--fitted}", cmd)
        self.assertLess(text.index(self.line), text.index(cmd))


if __name__ == "__main__":
    unittest.main()
