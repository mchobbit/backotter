"""bko-rescue's "Try again" after a "Start again" that failed (testvm/holttest1d/rescue-again.py
and rescue-again.sh): load.log's runs and the verdict from them; the stand-ins that kill
bko-holt, and the scripts that put them in place, hold the leftover mount and let go of it,
run by sh on this machine (Linux), nothing mounted; the flow on the real screens, where a
bko-rescue is built (test_rescue_drive.py's rescue_bin), over the fake bko-holt's recorded
documents; BKO_RESCUE_OLD_BIN names one built before c526b518a, to see the old fault told.
No host, no VM."""

import importlib.util
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import types
import unittest
from unittest import mock

TESTS = os.path.dirname(os.path.abspath(__file__))
WT = os.path.dirname(os.path.dirname(os.path.dirname(TESTS)))
HT = os.path.join(WT, "testvm", "holttest1d")
RESCUE = os.path.join(WT, "testvm", "rescue")


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


ra = load("rescue_again", os.path.join(HT, "rescue-again.py"))
trd = load("test_rescue_drive_for_again", os.path.join(TESTS, "test_rescue_drive.py"))


def header(argv):
    """bko-holt's line in load.log (holt/src/load: Rust's {:?} of its arguments)."""
    return "==== bko-holt load 0.2.6 %s\n" % json.dumps(["bko-holt"] + argv)


# The old bko-rescue's Failure screen after Try again in variant A, as a guest run recorded it
# in again.json's "stopped" (tra-old-a, 2026-12-27), cut short.
REFUSED = """the restore didn't end in Done:  BackOtter rescue                                                        Failure
  +----------- Problem: the restore stopped at "Make filesystems" -----------+
  |   [x] Make partitions           [-] Set up encryption                    |
  |   [ ] Make filesystems          [ ] Ready the filesystems                |
  | bko-holt's checks stopped the run before it wrote anything: vda ->       |
  | /dev/vdb: format would make /dev/vdb1 (ext4) anew, and as far as load    |
  | can tell a restore may be in it; this session's format stage stopped or  |
  | failed before its end, so there is no going on with it; to start again,  |
  | run --only partition with --erase /dev/vdb, which wipes it first         |
  | (remake_after_restore)                                                   |
"""

CLOSE, PART, THROUGH = "only close --erase", "only partition --erase", "through close --erase"


class Verdict(unittest.TestCase):
    def test_runs_of(self):
        text = (header(["load", "/r/l.json", "--through", "close", "--erase", "/dev/vdb", "--commit"]) + "$ mount x\n ==== bko-holt load no\n"
                + header(["load", "a \"b\" --only", "--only", "close", "--commit"]) + header(["load", "x", "--commit"]))
        self.assertEqual(ra.runs_of(text), [THROUGH, "only close", "whole"])
        self.assertEqual(ra.runs_of(""), [])

    def test_judge(self):
        for after, want in (
                ([CLOSE, PART, THROUGH], "right"),
                ([CLOSE, "only partition", THROUGH], "other"),
                ([CLOSE, PART], "other"),
                ([CLOSE], "old_fault"),
                (["only format", "only mount", "only restore", "only boot", "only close"], "old_fault"),
                (["only boot", "only close"], "old_fault"),
                ([CLOSE, THROUGH], "other"),
                ([], "none")):
            self.assertEqual(ra.judge(after)[0], want, after)

    def recorded(self, after, variant="A", stopped=None, **texts):
        """again.json as a run records it: AFTER, the runs since Try again."""
        runs = [THROUGH, CLOSE] + (["only close"] if variant == "C" else [])
        return {"variant": variant, "verdict": "none", "why": "WHY", "stopped": stopped, "done": not stopped, "runs": runs + after,
                "at": {"killed": 1, "failed": 2, "again": len(runs)}, "texts": {k: {"as_new": v, "text": []} for k, v in texts.items()}}

    def verdict(self, tree, doc, rc):
        """The runner's call: (exit status, its first line)."""
        with tempfile.TemporaryDirectory(prefix="ra-verdict-") as d:
            p = os.path.join(d, "again.json")
            with open(p, "w") as f:
                json.dump(doc, f)
            r = subprocess.run([sys.executable, "-B", os.path.join(HT, "rescue-again.py"), "verdict", tree, p, str(rc)],
                               capture_output=True, text=True, timeout=60)
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout.splitlines()[0]

    def test_format_refused_after_try_again(self):
        # No line in load.log: the Failure screen tells.
        doc = self.recorded([], stopped=REFUSED)
        rc, line = self.verdict("old", doc, 1)
        self.assertEqual(rc, 0, line)
        self.assertRegex(line, "^THE OLD FAULT.*format stage, which bko-holt refused .*no partition stage")
        rc, line = self.verdict("new", doc, 1)
        self.assertEqual(rc, 1)
        self.assertRegex(line, r"^FAIL \(old_fault\): .*format stage, which bko-holt refused")
        # Found at once, too.
        self.assertEqual(ra.judge([], REFUSED.replace(ra.NOT_DONE, ra.NOT_ON))[0], "old_fault")

    def test_no_runs_without_that_screen_is_the_harness(self):
        for stopped in (None,
                        "harness: ssh to the rescue system: TimeoutExpired",
                        "waited 60 s for one of ['x']",
                        # Another stage, another refusal, or the screen from before Try again.
                        REFUSED.replace("Make filesystems", "Finish"),
                        REFUSED.replace("remake_after_restore", "other_snapshot"),
                        REFUSED.replace(ra.NOT_DONE, "no focus on Try again after 8 presses: ")):
            for tree in ("old", "new"):
                rc, line = self.verdict(tree, self.recorded([], stopped=stopped), 1)
                self.assertEqual(rc, 1, (tree, stopped))
                self.assertTrue(line.startswith("HARNESS: "), line)
        # load.log not read, or Try again never pressed: as recorded.
        for change in ({"runs": []}, {"at": {"killed": 1, "failed": None, "again": None}}):
            self.assertEqual(ra.judged(dict(self.recorded([], stopped=REFUSED), **change)), ("none", "WHY"))

    def test_c_must_ask_for_the_disks_first(self):
        right = [CLOSE, PART, THROUGH]
        texts = {"help": True, "disks": True}
        self.assertEqual(self.verdict("new", self.recorded(right, "C", **texts), 0)[0], 0)
        for doc in (self.recorded(right, "C", help=True),
                    self.recorded(right, "C", help=True, disks=False),
                    self.recorded(right, "C", ra.NOT_ASKED + "SCREEN", help=True),
                    self.recorded([], "C", ra.NOT_ASKED + "SCREEN", help=True),
                    self.recorded([CLOSE], "C", "harness: x", **texts),
                    self.recorded(right, "C", ra.RAN_FIRST + "[]", **texts),
                    self.recorded([], "C", ra.RAN_FIRST + "[]", **texts)):
            rc, line = self.verdict("new", doc, 0)
            self.assertEqual((rc, line[:5]), (1, "FAIL "), (doc, line))
        # A and B have no such screen.
        self.assertEqual(ra.judged(self.recorded(right, "B", help=True))[0], "right")

    def doc(self, verdict="right", new=True, stopped=None):
        return {"verdict": verdict, "why": "WHY", "stopped": stopped, "texts": {"help": {"as_new": new}}}

    def test_line_of(self):
        for tree, doc, rc, ok, head in (
                ("new", self.doc(), 0, True, "PASS"),
                ("new", self.doc(), 1, False, "FAIL"),
                ("new", self.doc(new=False), 0, False, "FAIL"),
                ("new", self.doc(stopped="s"), 1, False, "FAIL"),
                ("new", self.doc("old_fault"), 1, False, "FAIL"),
                ("new", self.doc("none", stopped="ssh"), 1, False, "HARNESS: ssh"),
                ("new", None, 2, False, "HARNESS"),
                ("old", self.doc("old_fault", new=False), 1, True, "THE OLD FAULT"),
                ("old", self.doc("right"), 0, False, "UNEXPECTED"),
                ("old", self.doc("none"), 1, False, "HARNESS")):
            got = ra.line_of(tree, doc, rc)
            self.assertEqual(got[0], ok, (tree, doc, rc))
            self.assertTrue(got[1].startswith(head), got)


@unittest.skipUnless(sys.platform.startswith("linux"), "Linux's /proc")
class Scripts(unittest.TestCase):
    """What runs on the rescue system, here: its state and bko-holt's folder in a directory of
    the test's, tools that only write down their arguments."""

    def setUp(self):
        self.tmp = os.path.realpath(tempfile.mkdtemp(prefix="ra-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        for name, d in (("STATE", "state"), ("TOPS", "tops")):
            p = mock.patch.object(ra, name, os.path.join(self.tmp, d))
            p.start()
            self.addCleanup(p.stop)
        self.first, self.real = os.path.join(self.tmp, "first"), os.path.join(self.tmp, "real")
        os.mkdir(self.real)
        self.calls = os.path.join(self.tmp, "calls")
        for tool in ("btrfs", "mount"):
            self.script(tool, 'echo "%s $*" >> %s\n' % (tool, self.calls))
        self.script("findmnt", 'case "$*" in *UUID*) echo u-u-i-d ;; *) echo "/dev/vdb3[/root]" ;; esac\n')
        # A shell under bko-holt's name, for the stand-in to find above it.
        self.holt = os.path.join(self.tmp, "bko-holt")
        shutil.copy(os.path.realpath(shutil.which("sh")), self.holt)
        self.rescue = os.path.join(self.tmp, "bko-rescue")
        shutil.copy(os.path.realpath(shutil.which("sleep")), self.rescue)
        self.tty = os.path.join(self.tmp, "tty")
        open(self.tty, "w").close()
        self.path = "%s:%s:%s" % (self.first, self.real, os.environ["PATH"])
        self.box = ra.Box("/r/logs/rescue")
        self.box.command = lambda args: ["sh", "-s", "--"] + list(args)

    def script(self, name, body):
        p = os.path.join(self.real, name)
        with open(p, "w") as f:
            f.write("#!/bin/sh\n" + body)
        os.chmod(p, 0o755)

    def start_rescue(self, path=None):
        with open(self.tty) as f:
            p = subprocess.Popen([self.rescue, "60"], stdin=f, env={"PATH": path or self.path})
        self.addCleanup(lambda: (p.kill(), p.wait()))
        # (Popen returns once it runs.)

    def plant(self, stage):
        tool, script = ra.plant_script(stage)
        return self.box.must("plant", script, tool, self.rescue, self.tty)

    def holt_runs(self, line):
        return subprocess.run([self.holt, "-c", line + "\necho went on"], env={"PATH": self.path}, capture_output=True, text=True, timeout=30)

    def called(self):
        try:
            with open(self.calls) as f:
                return f.read().splitlines()
        except FileNotFoundError:
            return []

    def test_format(self):
        self.start_rescue()
        at = self.plant("format")
        self.assertEqual(at, os.path.join(self.first, "btrfs"))
        # Any other command goes through, as does the same one from another program.
        r = self.holt_runs("btrfs filesystem show 'a  b'")
        self.assertEqual((r.returncode, r.stdout), (0, "went on\n"), r.stderr)
        sub = "btrfs subvolume create %s/u/home" % ra.TOPS
        subprocess.run(["sh", "-c", sub + "; :"], env={"PATH": self.path}, check=True, timeout=30)
        self.assertEqual(self.called(), ["btrfs filesystem show a  b", sub])
        with self.assertRaisesRegex(ra.Stop, "killed nothing"):
            self.box.unplant(at)
        at = self.plant("format")
        r = self.holt_runs(sub)
        self.assertEqual((r.returncode, r.stdout), (-9, ""), r.stderr)
        self.assertEqual(len(self.called()), 2)
        # Once only.
        self.assertEqual(self.holt_runs(sub).returncode, 0)
        self.assertRegex(self.box.unplant(at), r"^format \d+$")
        self.assertFalse(os.path.exists(at))

    def test_boot(self):
        self.start_rescue()
        at = self.plant("boot")
        self.assertEqual(self.holt_runs("mount -t ext4 /dev/vdb2 /mnt/bko-target/boot").returncode, 0)
        r = self.holt_runs("mount --rbind --make-rslave /dev /mnt/bko-target/dev")
        self.assertEqual(r.returncode, -9, r.stderr)
        top = os.path.join(ra.TOPS, "u-u-i-d")
        self.assertTrue(os.path.isdir(top))
        self.assertEqual(self.called(), ["mount -t ext4 /dev/vdb2 /mnt/bko-target/boot", "mount -t btrfs -o subvolid=5,noatime /dev/vdb3 " + top])
        self.assertRegex(self.box.unplant(at), r"^boot \d+$")

    def test_boot_without_a_top_level_says_so(self):
        self.start_rescue()
        at = self.plant("boot")
        self.script("mount", "exit 1\n")
        self.holt_runs("mount --rbind --make-rslave /dev /mnt/bko-target/dev")
        with self.assertRaisesRegex(ra.Stop, "no top level mounted"):
            self.box.unplant(at)

    def test_no_place_for_a_stand_in(self):
        with self.assertRaisesRegex(ra.Stop, "no bko-rescue with a PATH"):
            self.plant("format")
        self.start_rescue("%s:%s" % (self.real, os.environ["PATH"]))
        with self.assertRaisesRegex(ra.Stop, "no place before it"):
            self.plant("format")

    def test_hold_and_release(self):
        top = os.path.join(self.tmp, "a top")
        os.mkdir(top)
        pid = self.box.hold(top)
        try:
            with open("/proc/%s/cmdline" % pid) as f:
                self.assertNotIn(top, f.read())     # close refuses for that, too: not what is tested
            with self.assertRaisesRegex(ra.Stop, "isn't the process"):
                self.box.release(pid, self.tmp)
            self.assertEqual(self.box.held(pid), top)
        finally:
            self.box.release(pid, top)
        self.assertEqual(self.box.held(pid), "")

    def test_the_mounts(self):
        with self.assertRaisesRegex(ra.Stop, "0 btrfs top levels"):
            self.box.top()

    def test_syntax(self):
        for s in (ra.plant_script("format")[1], ra.plant_script("boot")[1], ra.UNPLANT, ra.HOLD, ra.HELD, ra.RELEASE, ra.TOP, ra.DISK_FACTS):
            r = subprocess.run(["sh", "-n"], input=ra.filled(s), capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            self.assertNotRegex(ra.filled(s), "@(STATE|MARK|TOPS|WHEN|STANDIN)@")


class FakeBox:
    """The rescue system: load.log from the fake bko-holt's calls, one process."""

    def __init__(self):
        self.earlier, self.run, self.extra, self.pid = "", None, "", None
        self.did = []

    def calls(self):
        return "".join(header(c["argv"]) for c in self.run.calls() if c.get("argv", [])[:1] == ["load"] and "--commit" in c["argv"])

    def log(self):
        # (The load by hand came between the failed close and Try again's runs.)
        lines = (self.earlier + self.calls()).splitlines(True)
        return "".join(lines[:2]) + self.extra + "".join(lines[2:])

    def plant(self, stage, rescue_bin):
        return "/first/x"

    def unplant(self, at):
        return "stage 1"

    def top(self):
        return "/top"

    def hold(self, top):
        self.pid = "7"
        return "7"

    def held(self, pid):
        return "/top" if self.pid else ""

    def release(self, pid, top):
        self.did.append("release")
        self.pid = None

    def disks(self, targets):
        return " ".join(targets)

    def by_hand(self, pairs):
        self.did.append("by hand")
        self.extra = header(["load", "/mnt/share/layout.json", "--only", "close", "--commit"])
        os.makedirs(os.path.join(self.run.holt_run, "log"), exist_ok=True)
        with open(os.path.join(self.run.holt_run, "log", "load.log"), "a") as f:
            f.write(self.extra)
        return 1, "umount: /top: target is busy."


CLOSE_FAILS = """delay 0.01
%(start)s
{"event":"stage","stage":"close","commands":2}
{"event":"cmd","stage":"close","n":1,"of":2,"kind":"run","argv":["umount","/run/bko-holt/btrfs/u"],"env":[],"why":"left by an earlier run","path":null,"dev":null,"stdin_bytes":null,"private":false,"archiver":null,"would":false}
{"event":"cmd_done","stage":"close","n":1,"status":32,"signal":null,"secs":0.1}
{"event":"failed","stage":"close","n":1,"code":"cmd_failed","program":"umount","argv":["umount","/run/bko-holt/btrfs/u"],"status":32,"signal":null,"text":"umount failed (exit status: 32): umount: /run/bko-holt/btrfs/u: target is busy.","tail":["umount: /run/bko-holt/btrfs/u: target is busy."],"log":"/run/bko-holt/log/load.log"}
{"event":"end","exit":1,"stopped":false,"secs":0.2}
"""


class Flow(unittest.TestCase):
    def setUp(self):
        self.bin, why = trd.rescue_bin()
        if not self.bin:
            self.skipTest(why)
        self.app = load("app_test_again", os.path.join(RESCUE, "app-test.py"))
        self.app.FAILS.clear()
        self.tmp = tempfile.mkdtemp(prefix="ra-flow-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        # The recorded Start again, its first close failing.
        self.scen = os.path.join(self.tmp, "scen")
        shutil.copytree(os.path.join(RESCUE, "scenarios", "app-rec-start-again"), self.scen)
        first = os.path.join(self.scen, "29-close")
        shutil.copytree(os.path.join(self.scen, "30-close"), first)
        with open(os.path.join(first, "events")) as f:
            start = next(l for l in f if l.startswith('{"event":"start"'))
        with open(os.path.join(first, "events"), "w") as f:
            f.write(CLOSE_FAILS % {"start": start.strip()})
        with open(os.path.join(first, "exit"), "w") as f:
            f.write("1\n")

    def killed(self, stage):
        """A first restore whose bko-holt is killed in STAGE: its events just end."""
        d = os.path.join(self.tmp, "killed-" + stage)
        shutil.rmtree(d, True)
        shutil.copytree(os.path.join(RESCUE, "scenarios", "app-rec-fail"), d)
        ev = os.path.join(d, "20-restore", "events")
        with open(ev) as f:
            lines = f.readlines()
        i = next(i for i, l in enumerate(lines) if l.startswith('{"event":"cmd","stage":"%s"' % stage) and '"kind":"run"' in l)
        with open(ev, "w") as f:
            f.writelines(lines[:i + 1])
        with open(os.path.join(d, "20-restore", "exit"), "w") as f:
            f.write("137\n")
        os.unlink(os.path.join(d, "20-restore", "stderr"))
        return d

    def run_again(self, variant, binary=None):
        self.app.BIN = os.path.abspath(binary or self.bin)
        runs, box, said = [], FakeBox(), []

        def start(holt):
            r = self.app.Run("ra-%s-%d" % (variant, time.monotonic_ns()), holt=holt, fake_mount=True, state=True, term="vt220")
            runs.append(r)
            box.run = r
            return r

        class Again(ra.Again):
            def new_rescue(self):
                self.secrets_kept()
                box.earlier = box.calls()
                trd.drain(self.d)
                self.d.close()
                self.d = start(test.scen).d

        test = self
        a = types.SimpleNamespace(hostname="lovelace", password=self.app.PASSWORD, passphrase="for md1", out=self.tmp,
                                  rescue_bin="/x", map_pairs=[("vda", "vdb"), ("vdb", "vdc")], target_sizes={}, timeout=60)
        flow = Again(start(self.killed(ra.STAGE[variant])).d, a, said.append, box=box, variant=variant)
        err = None
        try:
            flow.full()
        except ra.Stop as e:
            err = str(e)
        finally:
            trd.drain(flow.d)
            flow.d.close()
        with open(os.path.join(self.tmp, "again.json")) as f:
            doc = json.load(f)
        return doc, err, box, "\n".join(said)

    def test_right(self):
        # (A; B differs in the stand-in alone, and the kill in boot is C's and the old one's.)
        doc, err, box, said = self.run_again("A")
        self.assertIsNone(err, said[-3000:])
        self.assertEqual((doc["verdict"], doc["done"]), ("right", True), doc)
        self.assertEqual(doc["runs"], [THROUGH, CLOSE, CLOSE, PART, THROUGH])
        self.assertEqual(doc["at"], {"killed": 1, "failed": 2, "again": 2})
        self.assertTrue(all(t["as_new"] for t in doc["texts"].values()), doc["texts"])
        self.assertEqual(sorted(doc["texts"]), ["help", "power off"])
        self.assertTrue(ra.line_of("new", doc, 0)[0])
        self.assertNotIn(self.app.PASSWORD, said)

    def test_a_load_by_hand_between(self):
        doc, err, box, said = self.run_again("C")
        self.assertIsNone(err, said[-3000:])
        self.assertEqual(box.did, ["by hand", "release"])
        self.assertEqual(doc["runs"], [THROUGH, CLOSE, "only close", CLOSE, PART, THROUGH])
        self.assertEqual((doc["verdict"], doc["at"]["again"]), ("right", 3))
        self.assertTrue(all(t["as_new"] for t in doc["texts"].values()), doc["texts"])
        self.assertEqual(sorted(doc["texts"]), ["disks", "help", "help after a load by hand", "power off"])

    def test_the_old_fault(self):
        old = os.environ.get("BKO_RESCUE_OLD_BIN")
        if not old:
            self.skipTest("BKO_RESCUE_OLD_BIN: a bko-rescue from before c526b518a")
        doc, err, _, said = self.run_again("B", old)
        self.assertEqual(doc["verdict"], "old_fault", (doc, said[-3000:]))
        self.assertTrue(ra.line_of("old", doc, 1)[0])
        self.assertIn("old_fault", err)
        self.assertEqual((doc["runs"][2:], doc["done"]), (["only boot", "only close"], True))


if __name__ == "__main__":
    unittest.main()
