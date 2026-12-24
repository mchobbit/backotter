"""testvm/holttest1d's own test programs, in t2 self-test's pool: every *-test.sh and *-test.py there is a test
here, passed when it exits 0.  They ran by hand only, and ht1-json-test.py failed for a month (from 25 November
2026) before anyone saw it (script audit issue 20).  A program added there is run from then on; one that can't
be is named in ELSEWHERE.  No VM, no root, no host.

    python3 -B -m unittest test_ht1_programs                    all of them
    python3 -B -m unittest test_ht1_programs.Programs.test_ht1_bsd_test_sh
"""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import shtools  # noqa: E402

HT1 = os.path.join(os.path.dirname(os.path.dirname(HERE)), "holttest1d")
ELSEWHERE = {"judge-test.py": "in the same pool, test by test (t2's UNIT_FILES)",
             "ht1-lib-test.sh": "on a farm host, as root on its RAM disk (holttest1d/README.md)"}
# What a program needs besides bash 4.4, and whether it is here.  (ht1-snap-test.sh is run without an IMAGE: no VM.
# cmp-launch-test.sh finds Homebrew's flock by itself, in these places.)
FLOCK = os.pathsep.join(["/opt/homebrew/opt/util-linux/bin", "/usr/local/opt/util-linux/bin", os.environ.get("PATH", os.defpath)])
NEEDS = {"cmp-launch-test.sh": ("flock (util-linux, Homebrew's on a Mac)", shutil.which("flock", path=FLOCK)),
         "ht1-snap-test.sh": ("Linux's /proc", sys.platform.startswith("linux"))}
BASH = shtools.bash(4, 4)
LIMIT = 900     # seconds; ht1-bsd-test.sh, the longest, takes 47 on the Mac


def programs():
    return sorted(n for n in os.listdir(HT1) if n.endswith(("-test.sh", "-test.py")) and n not in ELSEWHERE)


class Programs(unittest.TestCase):
    def run_program(self, name):
        what, here = NEEDS.get(name, ("", True))
        if not here:
            self.skipTest(f"needs {what}")
        if name.endswith(".sh") and not BASH:
            self.skipTest("needs bash 4.4")
        with tempfile.TemporaryDirectory(prefix="ht1-programs-") as d:
            env = dict(os.environ, TMPDIR=d, HT_SNAP_DIR=os.path.join(d, "snap"))
            # This bash for those that the program starts too: alone in its directory, so that no real ssh beside it
            # comes before the self-test's own, which refuses.
            if BASH:
                os.mkdir(os.path.join(d, "bin"))
                os.symlink(BASH, os.path.join(d, "bin", "bash"))
                env["PATH"] = os.path.join(d, "bin") + os.pathsep + env.get("PATH", os.defpath)
            run = [BASH] if name.endswith(".sh") else [sys.executable, "-B"]
            try:
                p = subprocess.run([*run, os.path.join(HT1, name)], env=env, cwd=d, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=LIMIT)
                end, out = f"exit {p.returncode}", p.stdout
            except subprocess.TimeoutExpired as e:
                end, out = f"still running after {LIMIT} s", e.output or b""
        if end != "exit 0":
            # All it said but its passed checks: FAIL lines, a traceback, the shell's own errors.  (t2 shows the last 30 lines
            # of a file's output: with 20 of these NAME is among them.)
            said = [ln for ln in out.decode("utf-8", "replace").splitlines() if not re.match(r"\s*(ok|PASS)\b", ln)]
            more = [f"and {len(said) - 20} more lines of {name}'s"] if len(said) > 20 else []
            self.fail("\n".join([f"{name}: {end}"] + said[:20] + more))

    def test_elsewhere_and_needs_name_programs(self):
        self.assertEqual([n for n in [*ELSEWHERE, *NEEDS] if not os.path.isfile(os.path.join(HT1, n))], [])


for _n in programs():
    setattr(Programs, "test_" + re.sub(r"\W", "_", _n), lambda self, n=_n: self.run_program(n))


if __name__ == "__main__":
    unittest.main()
