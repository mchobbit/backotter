"""rescue-gui/flow-test.sh and bsd-test.sh: each run's own tree on the host and its own
screenshots dir here (the 2026-12-23 rescue/stick audit, F18).

Both used to rsync --delete into one fixed dir per host (~/backotter-work/rescue-gui-wt,
rescue-gui-bsd-wt), so two sessions that pick-host sent to the same host overwrote each
other's tree mid-run, and the local shots dir was emptied by every run.  Now the run's tag
(its time and pid) is in both, and the host's copy goes at the end with the RAM dir.

The scripts run for real from this checkout, with ssh and rsync stubs that note their
arguments: nothing leaves the machine."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
GUI = REPO / "rescue-gui"
HOST = "m@farmhost.test"

STUB = r'''#!/usr/bin/env python3
import json, os, sys
name = os.path.basename(sys.argv[0])
with open(os.environ["STUB_CALLS"], "a") as f:
    f.write(json.dumps([name] + sys.argv[1:]) + "\n")
fail = os.environ.get("STUB_FAIL_" + name.upper(), "")
cmd = " ".join(sys.argv[1:])
sys.exit(1 if (fail and fail in cmd) else 0)
'''


class HostDirs(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="t2-f18-gui-")).resolve()
        self.addCleanup(shutil.rmtree, self.t, True)
        self.home = self.t / "home"
        self.bin = self.t / "bin"
        self.bin.mkdir()
        for n in ("ssh", "rsync"):
            (self.bin / n).write_text(STUB)
            (self.bin / n).chmod(0o755)
        self.calls = self.t / "calls"
        # An earlier run's shots, of the old fixed name: never emptied now.
        for d in ("flow", "freebsd"):
            p = self.home / "backotter-work" / "rescue-gui-shots" / d
            p.mkdir(parents=True)
            (p / "keep.png").write_text("x")

    def run_it(self, script, **env):
        e = dict(os.environ, HOME=str(self.home), PATH=f"{self.bin}:{os.environ['PATH']}",
                 STUB_CALLS=str(self.calls))
        e.update(env)
        if self.calls.exists():
            self.calls.unlink()
        r = subprocess.run(["sh", str(GUI / script), HOST], env=e, capture_output=True, text=True, timeout=60)
        calls = [json.loads(l) for l in self.calls.read_text().splitlines()] if self.calls.exists() else []
        return r, calls

    def tag(self, r, kind):
        m = re.search(rf"/mnt/bko-ram/rescue-gui-{kind}-(\d{{8}}-\d{{6}}-\d+), ", r.stdout)
        self.assertTrue(m, r.stdout + r.stderr)
        return m.group(1)

    def assert_no_fixed_dir(self, calls):
        text = json.dumps(calls)
        self.assertNotRegex(text, r"rescue-gui-(bsd-)?wt/")
        self.assertNotRegex(text, r"rescue-gui-(bsd-)?wt[\" ]")

    def assert_old_shots_kept(self):
        for d in ("flow", "freebsd"):
            self.assertEqual((self.home / "backotter-work" / "rescue-gui-shots" / d / "keep.png").read_text(), "x")

    def test_flow_test_uses_and_removes_its_own_host_dir(self):
        r, calls = self.run_it("flow-test.sh", STUB_FAIL_SSH="test -d")
        self.assertEqual(r.returncode, 0, r.stderr)
        tag = self.tag(r, "flow")
        wt, ram = f"backotter-work/rescue-gui-wt-{tag}", f"/mnt/bko-ram/rescue-gui-flow-{tag}"
        rs = [c for c in calls if c[0] == "rsync"]
        self.assertEqual(rs[0][-1], f"{HOST}:{wt}/")
        self.assertIn("--delete", rs[0])
        main = [c for c in calls if c[0] == "ssh" and "cmp-run.sh" in c[-1]]
        self.assertEqual(len(main), 1, calls)
        self.assertIn(f"WEAR_TAG=rescue-gui:flow-{tag}", main[0][-1])
        self.assertIn(f"(cd ~/{wt}/rescue && cargo build --locked --offline)", main[0][-1])
        self.assertIn(f"~/{wt}/rescue-gui/check.sh real >", main[0][-1])
        self.assertEqual(calls[-1], ["ssh", HOST, f"rm -rf {ram} ~/{wt}"])
        self.assert_no_fixed_dir(calls)
        shots = self.home / "backotter-work" / "rescue-gui-shots" / f"flow-{tag}"
        self.assertTrue(shots.is_dir())
        self.assertIn(f"flow-test: screenshots in {shots}", r.stdout)
        self.assert_old_shots_kept()

    def test_two_flow_runs_never_share_a_dir(self):
        a = self.tag(self.run_it("flow-test.sh")[0], "flow")
        b = self.tag(self.run_it("flow-test.sh")[0], "flow")
        self.assertNotEqual(a, b)

    def test_flow_test_under_pyqt6(self):
        r, _ = self.run_it("flow-test.sh", BKO_QT_BINDING="pyqt6", STUB_FAIL_SSH="test -d")
        tag = self.tag(r, "flow")
        self.assertTrue((self.home / "backotter-work" / "rescue-gui-shots" / f"flow-pyqt6-{tag}").is_dir())

    def test_flow_test_removes_the_host_dir_when_the_copy_fails(self):
        r, calls = self.run_it("flow-test.sh", STUB_FAIL_RSYNC="rescue-gui-wt-")
        self.assertNotEqual(r.returncode, 0)
        tag = self.tag(r, "flow")
        self.assertEqual(calls[-1], ["ssh", HOST, f"rm -rf /mnt/bko-ram/rescue-gui-flow-{tag} "
                                                  f"~/backotter-work/rescue-gui-wt-{tag}"])
        self.assertFalse([c for c in calls if c[0] == "ssh" and "cmp-run.sh" in c[-1]])

    def test_bsd_test_uses_and_removes_its_own_host_dir(self):
        r, calls = self.run_it("bsd-test.sh")
        self.assertEqual(r.returncode, 0, r.stderr)
        tag = self.tag(r, "bsd")
        wt, ram = f"backotter-work/rescue-gui-bsd-wt-{tag}", f"/mnt/bko-ram/rescue-gui-bsd-{tag}"
        rs = [c for c in calls if c[0] == "rsync"]
        self.assertEqual(rs[0][-1], f"{HOST}:{wt}/")
        main = [c for c in calls if c[0] == "ssh" and "cmp-run.sh" in c[-1]]
        self.assertEqual(len(main), 1, calls)
        self.assertIn(f"bash ~/{wt}/rescue-gui/bsd-host.sh {ram}", main[0][-1])
        # The cleanup: bsd-host.sh stopped first (its pid file in the RAM dir), then both go.
        last = calls[-1]
        self.assertEqual(last[:2], ["ssh", HOST])
        self.assertIn(f"cat {ram}/host.pid", last[2])
        self.assertTrue(last[2].rstrip().endswith(f"rm -rf {ram} ~/{wt}"), last[2])
        self.assertLess(last[2].index("kill -TERM"), last[2].index("rm -rf"))
        self.assert_no_fixed_dir(calls)
        out = self.home / "backotter-work" / "rescue-gui-shots" / f"freebsd-{tag}"
        self.assertTrue(out.is_dir())
        self.assertIn(f"bsd-test: logs and screenshots in {out}", r.stdout)
        self.assertEqual([c for c in calls if c[0] == "rsync"][-1][-1], f"{out}/")
        self.assert_old_shots_kept()

    def test_two_bsd_runs_never_share_a_dir(self):
        a = self.tag(self.run_it("bsd-test.sh")[0], "bsd")
        b = self.tag(self.run_it("bsd-test.sh")[0], "bsd")
        self.assertNotEqual(a, b)

    def test_bsd_host_and_check_take_the_tree_they_sit_in(self):
        host = (GUI / "bsd-host.sh").read_text()
        self.assertIn('here=$(cd "$(dirname "$0")" && pwd)\ntree=$(dirname "$here")\n', host)
        self.assertIn('tar -C "$tree" ', host)
        self.assertNotRegex(host, r"(?m)^[^#]*rescue-gui-(bsd-)?wt")
        check = (GUI / "check.sh").read_text()
        self.assertIn('here=$(cd "$(dirname "$0")" && pwd)\n', check)
        self.assertNotRegex(check, r"(?m)^[^#]*rescue-gui-(bsd-)?wt")

    def test_the_janitor_covers_a_left_copy(self):
        rules = (REPO / "testvm" / "janitor-rules.tsv").read_text()
        for glob in ("{HOME}/backotter-work/rescue-gui-wt-*", "{HOME}/backotter-work/rescue-gui-bsd-wt-*"):
            self.assertIn(f"\n{glob}\tcache\t", rules)
            # Above the general {HOME}/backotter-work/*-wt rule (the first match decides).
            self.assertLess(rules.index(f"\n{glob}\t"), rules.index("\n{HOME}/backotter-work/*-wt\t"))


if __name__ == "__main__":
    unittest.main()
