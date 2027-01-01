"""What the night does for real (nolib/ops.py), as far as this machine alone can show it: the farm
claim in a folder here, t2's own files in a test folder."""

import json
import os
import subprocess
import tempfile
import unittest
from unittest import mock

import fake   # noqa: F401  (sets the host table and the paths)

from nolib import night, ops


class Here(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory(prefix="nightotter-ops-")
        self.addCleanup(d.cleanup)
        self.d = d.name
        env = {"T2_MAC_ROOT": os.path.join(self.d, "mac"), "NIGHTOTTER_ROOT": os.path.join(self.d, "no"), "FARM_CLAIM_HOST": "local",
               "FARM_CLAIM_DIR": os.path.join(self.d, "claim"), "FARM_CLAIM_ID": "a" * 16}
        p = mock.patch.dict(os.environ, env)
        p.start()
        self.addCleanup(p.stop)
        os.environ.pop("T2_NOTIFY", None)
        os.environ.pop("T2_PUSHOVER", None)
        os.makedirs(env["T2_MAC_ROOT"])
        self.ops = ops.Ops()

    def put(self, bid, name, text):
        d = self.ops.batch_dir(bid)
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, name), "w") as f:
            f.write(text)

    def test_claim(self):
        self.assertEqual(self.ops.claim("take")[0], 0)
        self.assertTrue(night.Night.is_mine(self.ops.claim("show")[1]))
        self.assertEqual(self.ops.claim("take")[0], 0)                       # its own, again
        self.assertEqual(self.ops.claim("refresh")[0], 0)
        self.assertEqual(self.ops.claim("release")[0], 0)
        self.assertFalse(night.Night.is_mine(self.ops.claim("show")[1]))

    def test_claim_of_another_job_of_this_machine(self):
        tool = os.path.join(self.ops.checkout, "testvm", "ottergrind", "farm-claim")
        subprocess.run([tool, "take", "--owner", ops.LABEL, "--purpose", "OtterGrind1"], check=True, stdout=subprocess.DEVNULL)
        self.assertEqual(self.ops.claim("take")[0], 2)
        self.assertFalse(night.Night.is_mine(self.ops.claim("show")[1]))

    def test_holds(self):
        with open(os.path.join(ops.TEST2, "holds.json")) as f:
            self.assertEqual(self.ops.holds(), set(json.load(f)["guests"]))

    def test_batches(self):
        self.assertIsNone(self.ops.batch_state("b"))
        self.put("b", "state.json", json.dumps({"entries": {"1": {"run": "t2h-1"}, "2": {"status": "pending"}}}))
        self.put("b", "summary.tsv", "entry\tcell\tverdict\n1\tholt:aa\tPASS\n")
        self.assertEqual((self.ops.batch_state("b"), self.ops.batch_runs("b")), ("open", ["t2h-1"]))
        self.assertEqual([r["cell"] for r in self.ops.summary("b")], ["holt:aa"])
        self.put("b", "report.txt", "x")
        self.assertEqual(self.ops.batch_state("b"), "done")
        self.assertEqual(self.ops.summary("none"), [])

    def test_obstacles(self):
        self.assertEqual(self.ops.obstacles(), [])
        from t2lib import run
        lk = run.FamilyLock("holt", os.environ["T2_MAC_ROOT"]).acquire("t2h-20270101T2200-beef")
        try:
            self.assertEqual(self.ops.obstacles(), ["run t2h-20270101T2200-beef holds the holt lock"])
        finally:
            lk.release()
        d = os.path.join(run.runs_dir(os.environ["T2_MAC_ROOT"]), "t2h-20270101T2200-beef")
        os.makedirs(d)
        open(os.path.join(d, "cells-chopin.json"), "w").close()
        self.assertEqual(self.ops.obstacles(), ["run t2h-20270101T2200-beef is unfinished"])
        self.assertEqual(self.ops.obstacles(["t2h-20270101T2200-beef"]), [])

    def test_store(self):
        sh = os.path.join(self.d, "ssh")
        with open(sh, "w") as f:
            f.write('#!/bin/sh\nfor a; do :; done\necho "$a"\ncase "$a" in *bad*) echo why >&2; exit 4;; esac\n')
        os.chmod(sh, 0o755)
        ticks = []
        with mock.patch.dict(os.environ, {"T2_SSH": sh}):
            rc, text = self.ops.store("push", 60, lambda: ticks.append(1))
            self.assertEqual((rc, text.strip()), (0, "timeout -k 60 60 ~/backotter-work/testvm/vm-store push"))
            rc, text = self.ops.store("publish bad", 60)
            self.assertEqual((rc, text.splitlines()[-1]), (4, "why"))

            def stop():
                raise night.Stopped("x")
            with self.assertRaises(night.Stopped):
                self.ops.store("push", 60, stop)

    def test_no_message_from_a_test(self):
        self.assertEqual(self.ops.notify("x"), (False, "messages are turned off"))

    def test_a_message_is_one_safe_line(self):
        out, sh = os.path.join(self.d, "out"), os.path.join(self.d, "push")
        with open(sh, "w") as f:
            f.write(f'#!/bin/sh\nprintf "%s|" "$@" > {out}\n')
        os.chmod(sh, 0o755)
        with mock.patch.dict(os.environ, {"T2_NOTIFY": "1", "T2_PUSHOVER": sh}):
            self.assertEqual(self.ops.notify('a "b"\n c\\d ' + "x" * 2000)[0], True)
        with open(out) as f:
            got = f.read()
        self.assertTrue(got.startswith("-T|BackOtter|-m|a 'b' c/d xx"))
        self.assertLess(len(got), 940)


if __name__ == "__main__":
    unittest.main()
