"""Fork items and PROMPT.md (ottergrind2.md §5.4, §5.5, §15), the CLI's words and stubs."""

import os
import unittest
from unittest import mock

import og2test
from og2lib import Og2Error, dedup as D, findings as F, forkitem as FI


def fork_raw(tool="rustic-bko", outcome="silent-wrong", op="restore"):
    return {"kind": "fault", "fork": {"tool": tool, "version": "0.10.3+backotter.2"},
            "fields": {"fault": "kill", "program": tool, "operation": op, "outcome": outcome, "error": "exit 0",
                       "entry_kind": "file", "fsmeta_kind": "xattr"},
            "summary": f"{tool} {op} exits 0, xattr user.x lost on xfs", "replay": "sh files/replay-case.sh input/case.json",
            "report": "fsmeta: user.x missing"}


class ForkItems(og2test.Og2Case):
    def sig(self, **kw):
        job = {"run": "og2-t-c1", "job": "fault-bb.kill-001", "source": "S4", "target": "bb.kill"}
        rows, _, _, _ = D.run([{"host": "copland", "job": job, "raw": fork_raw(**kw)}], known={})
        return rows[0]["sig"]

    def test_item_dir_is_self_contained(self):
        s = self.sig()
        ev = self.write("ev/fsmeta.diff", "- user.x\n")
        rf = self.write("files/replay-case.sh", "echo replay\n")
        d = FI.write(s, {"round": "r42", "host": "copland", "os": "debian13", "fs": "xfs"}, evidence=[ev],
                     replay_files=[rf])
        for p in ("README.md", "replay.sh", "evidence/fsmeta.diff", "evidence/excerpt.txt", "files/replay-case.sh"):
            self.assertTrue(os.path.exists(os.path.join(d, p)), p)
        self.assertTrue(os.access(os.path.join(d, "replay.sh"), os.X_OK))
        with open(os.path.join(d, "README.md")) as f:
            text = f.read()
        self.assertIn("- severity: high", text)
        self.assertIn("rustic-bko 0.10.3+backotter.2", text)
        self.assertIn("- fs: xfs", text)
        self.assertEqual(F.state()[s]["status"], "fork-reported")
        self.assertEqual(D.run([{"host": "h", "job": {"job": "j", "source": "S4", "target": "bb.kill"},
                                 "raw": fork_raw()}], known={})[0][0]["verdict"], "fork-reported")

    def test_severity(self):
        self.assertEqual(FI.severity({"kind": "fault", "fields": {"outcome": "uncoded-failure"}}), "low")
        self.assertEqual(FI.severity({"kind": "fault", "fields": {"outcome": "repo-broken"}}), "high")
        self.assertEqual(FI.severity({"kind": "guest", "fields": {}}), "medium")

    def test_refusals(self):
        with self.assertRaises(Og2Error):
            FI.write("0" * 16)
        rows, _, _, _ = D.run([{"host": "h", "job": {"job": "j"}, "raw": {"kind": "crash", "report": "x"}}], known={})
        with self.assertRaises(Og2Error):
            FI.write(rows[0]["sig"])                    # not a fork finding: the loop fixes it
        with self.assertRaises(Og2Error):
            FI.write(self.sig(), plant=True)

    def test_prompt_lists_each_item_once(self):
        s1 = self.sig()
        s2 = self.sig(tool="restic-bko", outcome="uncoded-failure", op="backup")
        FI.write(s1, {"round": "r42"})
        FI.write(s2, {"round": "r42"})
        notes = os.path.join(self.tmp, "notes")
        p = FI.prompt(notes, "og2-20261215", "r42", {"restic": "0.18.1+backotter.5", "rustic": "0.10.3+backotter.2"},
                      FI.BIGFOOT_DEST)
        self.assertEqual(FI.check_prompt(p), [])
        with open(p) as f:
            text = f.read()
        self.assertIn("found 2 fork items", text)
        for s in (s1, s2):
            self.assertEqual(text.count(f"./og2-fork-items/{s}/"), 1)
        self.assertIn("m@bigfoot.local (ssh)", text)
        self.assertIn("never modify, delete or run anything there", text)
        os.makedirs(os.path.join(notes, "out", "fork-items", "stray"))
        self.assertEqual(FI.check_prompt(p), ["stray: listed 0 times"])

    def test_dest_for_both_controllers(self):
        self.assertEqual(FI.dest_for("linux-og"), "m@bigfoot.local")
        self.assertEqual(FI.dest_for("mac-main", "m@mac.local"), "m@mac.local")
        with self.assertRaises(Og2Error):
            FI.dest_for("mac-main")
        with mock.patch("og2lib.forkitem.short_host", return_value="bigfoot"):
            self.assertEqual(FI.dest_for(), "m@bigfoot.local")

    def test_fork_prompt_cli(self):
        s = self.sig()
        FI.write(s)
        notes = os.path.join(self.tmp, "n")
        rc, out, err = og2test.run_cli(["fork-prompt", "--notes", notes, "--label", "L", "--round", "r1",
                                        "--controller", "mac-main"])
        self.assertEqual(rc, 2)
        self.assertIn("handoff_ssh", err)
        rc, out, err = og2test.run_cli(["fork-prompt", "--notes", notes, "--label", "L", "--round", "r1",
                                        "--controller", "mac-main", "--handoff-ssh", "m@mac.local"])
        self.assertEqual(rc, 0, err)
        self.assertTrue(out.strip().endswith("PROMPT.md"))

    def test_prompt_versions_from_the_items_or_the_flags(self):
        s1 = self.sig()                                         # rustic-bko 0.10.3+backotter.2
        FI.write(s1, {"round": "r1"})
        notes = os.path.join(self.tmp, "n")
        argv = ["fork-prompt", "--notes", notes, "--label", "L", "--round", "r1", "--controller", "linux-og"]
        rc, out, err = og2test.run_cli(argv)
        self.assertEqual(rc, 0, err)
        with open(os.path.join(notes, "out", "fork-items", "PROMPT.md")) as f:
            text = f.read()
        self.assertIn("rustic-bko 0.10.3+backotter.2) found 1 fork items", text)
        self.assertIn("restic-bko ?,", text, "no restic item, no flag: unknown")
        s2 = self.sig(tool="restic-bko", outcome="uncoded-failure", op="backup")
        FI.write(s2, {"round": "r1"})
        rc, out, err = og2test.run_cli(argv + ["--rustic-ver", "0.10.4+backotter.3"])
        self.assertEqual(rc, 0, err)
        with open(os.path.join(notes, "out", "fork-items", "PROMPT.md")) as f:
            text = f.read()
        self.assertIn("restic-bko 0.10.3+backotter.2, rustic-bko 0.10.4+backotter.3)", text)   # fork_raw's version
        self.assertNotIn("?", text.split("found")[0])
        # several builds met in one run: each, once
        d = os.path.join(self.tmp, "x")
        for n, (tool, ver) in enumerate((("rustic-bko", "1.0"), ("rustic-bko", "1.1"), ("rustic-bko", "1.0"),
                                         ("restic-bko", "None"))):
            os.makedirs(os.path.join(d, str(n)))
            with open(os.path.join(d, str(n), "README.md"), "w") as f:
                f.write(f"# Fork item {n}\n\n- tool: {tool} {ver}\n")
        self.assertEqual(FI.versions_of([os.path.join(d, str(n)) for n in range(4)]),
                         {"restic": "?", "rustic": "1.0 / 1.1"})
        self.assertEqual(FI.versions_of([], {"restic": "9", "rustic": "?"}), {"restic": "9", "rustic": "?"})


class T2Rows(og2test.Og2Case):
    """A t2 fork row's item (user-fork, §8.3) is complete and PROMPT.md passes §15's check on both
    controllers."""

    def row(self, cell="fork:rustic/xattr-empty@debian13-xfs", tool="rustic"):
        ex = self.write("t2/explain.txt", "cell fork:rustic/... FAIL\nrt_nodes: user.empty missing after restore\n")
        ev = self.write("t2/fsmeta.diff", "- user.empty=''\n")
        return FI.write_t2_row(f"GateTest2:t2-20261216-0400:{cell}", tool, "0.10.3+backotter.2",
                               f"{tool}-bko restore drops an empty user.* xattr on xfs",
                               {"round": "round20261212", "host": "cage", "os": "debian13", "fs": "xfs"},
                               explain=ex, evidence=[ev], outcome="silent-wrong")

    def test_item_complete(self):
        s, d = self.row()
        self.assertEqual(FI.check_item(d), [])
        for p in ("input/t2-row.json", "input/t2-explain.txt", "evidence/fsmeta.diff", "replay.sh", "README.md"):
            self.assertTrue(os.path.exists(os.path.join(d, p)), p)
        with open(os.path.join(d, "README.md")) as f:
            text = f.read()
        self.assertIn("- severity: high", text)
        self.assertIn("- tool: rustic-bko 0.10.3+backotter.2", text)
        rec = F.state()[s]
        self.assertEqual((rec["status"], rec["fork"]["tool"], rec["sources"]), ("fork-reported", "rustic-bko", ["t2"]))
        s2, _ = self.row()                         # the same cell on the same build: one SIG, counted
        self.assertEqual(s2, s)
        self.assertEqual(F.state()[s]["count"], 2)
        s3, _ = self.row(tool="restic")
        self.assertNotEqual(s3, s)

    def test_check_item_finds_gaps(self):
        s, d = self.row()
        os.remove(os.path.join(d, "evidence", "fsmeta.diff"))
        for f in os.listdir(os.path.join(d, "evidence")):
            os.remove(os.path.join(d, "evidence", f))
        with open(os.path.join(d, "replay.sh"), "a") as f:
            f.write("sh files/missing.sh\n")
        probs = FI.check_item(d)
        self.assertIn(f"{s}: evidence/ is empty", probs)
        self.assertIn(f"{s}: replay.sh runs files/missing.sh, not in the item", probs)

    def test_prompt_both_controllers(self):
        s, _ = self.row()
        s2, _ = self.row(cell="stic:restic/acl@freebsd15", tool="restic")
        for ctl, dest in (("linux-og", "m@bigfoot.local"), ("mac-main", "mchobbit@mac.local")):
            notes = os.path.join(self.tmp, "notes-" + ctl)
            p = FI.prompt(notes, "og2-20261216", "round20261212", {"restic": "0.18.1+backotter.5",
                                                                  "rustic": "0.10.3+backotter.2"},
                          FI.dest_for(ctl, dest if ctl == "mac-main" else None))
            self.assertEqual(FI.check_prompt(p), [])
            with open(p) as f:
                text = f.read()
            self.assertIn(f"{dest} (ssh)", text)
            self.assertEqual(text.count("rsync -a"), 2)
            for x in (s, s2):
                self.assertEqual(text.count(f"./og2-fork-items/{x}/"), 1)
                self.assertTrue(os.path.isdir(os.path.join(notes, "out", "fork-items", x)))

    def test_cli(self):
        ex = self.write("t2/explain.txt", "FAIL\n")
        rc, out, err = og2test.run_cli(["fork-item", "--t2-row", "SticTest2:r1:stic:rustic/x@alpine325", "--tool",
                                        "rustic", "--tool-version", "0.10.3+backotter.2", "--summary", "x lost",
                                        "--explain", ex, "--round", "r1", "--host", "cage", "--os", "alpine325",
                                        "--fs", "ext4"])
        self.assertEqual(rc, 0, out + err)
        import json
        o = json.loads(out)
        self.assertEqual(o["problems"], [])
        self.assertTrue(os.path.isdir(o["dir"]))
        rc, out, err = og2test.run_cli(["fork-item", "--t2-row", "bad", "--tool", "rustic", "--tool-version", "v",
                                        "--summary", "x"])
        self.assertEqual(rc, 2)
        self.assertIn("FAMILY:RUN:CELL", err)


class Cli(og2test.Og2Case):
    def test_later_words_name_their_step(self):
        cli = og2test.load_cli()
        self.assertEqual(cli.LATER, {})                  # check-weak came with OG2-10 (test_og2_s6.py)
        cli.LATER["later-word"] = "OG2-99"
        self.assertEqual(cli.later("later-word")(None), 3)

    def test_status_and_stop_without_dispatch(self):
        rc, out, err = og2test.run_cli(["status"])
        self.assertEqual(rc, 0)
        self.assertIn("dispatch: not running", out)
        rc, out, err = og2test.run_cli(["stop"])
        self.assertEqual(rc, 2)
        self.assertIn("no live og2 dispatch", err)

    def test_stop_refuses_a_pid_that_is_not_dispatch(self):
        from og2lib import write_json
        write_json(os.path.join(self.root, ".lock-dispatch.json"), {"pid": os.getpid(), "run": "r"})
        rc, out, err = og2test.run_cli(["stop"])
        self.assertEqual(rc, 2)
        self.assertIn("not og2 dispatch", err)

    def test_stop_terms_a_proven_dispatcher(self):
        import subprocess
        import sys
        from og2lib import write_json
        fake = self.write("bin/og2", "import time\ntime.sleep(30)\n")
        p = subprocess.Popen([sys.executable, fake, "dispatch", "1"])
        self.addCleanup(p.kill)
        import time
        for _ in range(50):          # until its argv is in /proc
            if og2test.load_cli().is_dispatch(p.pid):
                break
            time.sleep(0.05)
        write_json(os.path.join(self.root, ".lock-dispatch.json"), {"pid": p.pid, "run": "r"})
        rc, out, err = og2test.run_cli(["stop"])
        self.assertEqual(rc, 0, err)
        self.assertEqual(p.wait(10), -15)

    def test_collect_no_pull_and_dedup_empty(self):
        rc, out, err = og2test.run_cli(["collect", "og2-t-c1", "--no-pull"])
        self.assertEqual(rc, 0, err)
        self.assertIn("0 job result(s), 0 raw finding(s)", out)
        rc, out, err = og2test.run_cli(["dedup", "og2-t-c1"])
        self.assertEqual(rc, 0, err)
        self.assertIn("0 SIG(s), 0 new", out)


if __name__ == "__main__":
    unittest.main()
