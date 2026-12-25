"""testvm/holttest1d's own test programs, in t2 self-test's pool: every *-test.sh and *-test.py there is a test
here, passed when it exits 0, and so is each of OTHERS, a few programs of testvm's other directories.  They ran
by hand only, and ht1-json-test.py failed for a month (from 25 November 2026) before anyone saw it (script audit
issue 20).  A program added to holttest1d is run from then on; one that can't be is named in ELSEWHERE.
No VM, no root, no host.

    python3 -B -m unittest test_ht1_programs                    all of them
    python3 -B -m unittest test_ht1_programs.Programs.test_ht1_bsd_test_sh
"""

import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import shtools  # noqa: E402

HT1 = os.path.join(os.path.dirname(os.path.dirname(HERE)), "holttest1d")
ELSEWHERE = {"judge-test.py": "in the same pool, test by test (t2's UNIT_FILES)",
             "ht1-lib-test.sh": "on a farm host, as root on its RAM disk (holttest1d/README.md)",
             "../compare/cmp-run-test.sh": "on a farm host, as m with sudo, in its /mnt/bko-ram; takes minutes",
             "../compare/slot-wait-test.sh": "on an amd64 farm host: its --dry-run of run-all.sh needs the host's row in "
                                             "testvm/hosts.json, and is refused on Bigfoot (arm64) and on the Mac (no row)"}
# Programs outside holttest1d that run here too, by their path from it: only those named.
OTHERS = ("../compare/rt-decoder-test.sh", "../go-netbsd-fix-test.sh", "../rolog/make-dirty-test.sh")
# What a program needs besides bash 4.4, and whether it is here.  (ht1-snap-test.sh is run without an IMAGE: no VM.
# cmp-launch-test.sh finds Homebrew's flock by itself, in these places.)
FLOCK = os.pathsep.join(["/opt/homebrew/opt/util-linux/bin", "/usr/local/opt/util-linux/bin", os.environ.get("PATH", os.defpath)])
NEEDS = {"cmp-launch-test.sh": ("flock (util-linux, Homebrew's on a Mac)", shutil.which("flock", path=FLOCK)),
         "ht1-snap-test.sh": ("Linux's /proc", sys.platform.startswith("linux"))}
BASH = shtools.bash(4, 4)
LIMIT = 900     # seconds; ht1-bsd-test.sh, the longest, takes 47 on the Mac


def programs():
    return sorted(n for n in os.listdir(HT1) if n.endswith(("-test.sh", "-test.py")) and n not in ELSEWHERE) + list(OTHERS)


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
            # In a session of its own, so that all it started ends with it: at the limit, and on a Ctrl-C, a TERM (t2's,
            # to stop a file) or a HUP, none of which reach it there; then the signal does what it did before.  Not once
            # it is reaped: nothing holds its stdout then, and its id may be another's.
            p = None
            old = {n: h for n in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP) if (h := signal.getsignal(n)) != signal.SIG_IGN}

            def stop(n=None, _frame=None):
                if p and p.returncode is None:
                    try:
                        os.killpg(p.pid, signal.SIGKILL)
                    except OSError:
                        pass
                if n:
                    signal.signal(n, old[n])
                    signal.raise_signal(n)
            try:
                for n in old:
                    signal.signal(n, stop)
                p = subprocess.Popen([*run, os.path.join(HT1, name)], env=env, cwd=d, stdin=subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)
                with p:
                    try:
                        out = p.communicate(timeout=LIMIT)[0]
                        end = f"exit {p.returncode}"
                    except subprocess.TimeoutExpired as e:
                        end, out = f"still running after {LIMIT} s", e.output or b""
                    finally:
                        stop()
            finally:
                for n, h in old.items():
                    signal.signal(n, h)
        if end != "exit 0":
            # All it said but its passed checks: FAIL lines, a traceback, the shell's own errors.  (t2 shows the last 30 lines
            # of a file's output: with 20 of these NAME is among them.)
            said = [ln for ln in out.decode("utf-8", "replace").splitlines() if not re.match(r"\s*(ok|PASS)\b", ln)]
            more = [f"and {len(said) - 20} more lines of {name}'s"] if len(said) > 20 else []
            self.fail("\n".join([f"{name}: {end}"] + said[:20] + more))

    def test_elsewhere_and_needs_name_programs(self):
        self.assertEqual([n for n in [*ELSEWHERE, *OTHERS, *NEEDS] if not os.path.isfile(os.path.join(HT1, n))], [])


for _n in programs():
    setattr(Programs, "test_" + re.sub(r"\W", "_", _n.removeprefix("../")), lambda self, n=_n: self.run_program(n))


if __name__ == "__main__":
    unittest.main()
