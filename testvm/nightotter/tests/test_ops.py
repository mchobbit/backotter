"""What the night does for real (nolib/ops.py), as far as this machine alone can show it: the farm
claim in a folder here, t2's own files in a test folder."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import fake   # noqa: F401  (sets the host table and the paths)

from nolib import data, night, ops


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
        rc, _, c = self.ops.claim("take")
        self.assertEqual((rc, c["purpose"]), (0, "NightOtter"))
        self.assertEqual(self.ops.claim("show")[2]["started"], c["started"])
        self.assertEqual(self.ops.claim("take")[2]["started"], c["started"])  # its own, again
        self.assertEqual(self.ops.claim("refresh", c["started"])[0], 0)
        for bad in ("2026-01-01T00:00:00Z", None):
            self.assertEqual([self.ops.claim(v, bad)[0] for v in ("refresh", "release")], [2, 2])
        self.assertEqual(self.ops.claim("release", c["started"])[0], 0)
        self.assertEqual(self.ops.claim("show"), (0, "free", None))

    def test_claim_of_another_job_of_this_machine(self):
        tool = os.path.join(self.ops.checkout, "testvm", "ottergrind", "farm-claim")
        subprocess.run([tool, "take", "--owner", ops.LABEL, "--purpose", "OtterGrind1"], check=True, stdout=subprocess.DEVNULL)
        c = self.ops.claim("show")[2]
        self.assertEqual([self.ops.claim("take")[0], self.ops.claim("refresh", c["started"])[0],
                          self.ops.claim("release", c["started"])[0]], [2, 2, 2])
        self.assertEqual(self.ops.claim("show")[2], c)

    def test_no_answer(self):
        with mock.patch.dict(os.environ, {"FARM_CLAIM_HOST": "x", "FARM_CLAIM_SSH": "x", "PATH": self.d + ":" + os.environ["PATH"]}):
            with open(os.path.join(self.d, "ssh"), "w") as f:
                f.write("#!/bin/sh\nexit 255\n")
            os.chmod(os.path.join(self.d, "ssh"), 0o755)
            self.assertEqual(self.ops.claim("take")[::2], (3, None))

    def test_refused_entries(self):
        self.put("b", "state.json", json.dumps({"entries": {
            "stic": {"status": "REFUSED", "note": "preflight refuses: cage: no /mnt/bko-ram"}, "holt": {"status": "PASS", "run": "r"},
            "gate": {"status": "ERROR"}, "img": {"status": "ERROR", "run": "r2"}, "x": {"status": "SKIPPED"}}}))
        self.assertEqual(self.ops.refused("b"), {"stic": "preflight refuses: cage: no /mnt/bko-ram", "gate": "the entry ended ERROR"})
        self.assertEqual(self.ops.refused("none"), {})

    def test_the_stores_list(self):
        self.assertEqual(data.read_store(lambda *a: (0, '{"aa": [{"version": "g1"}]}', "")), {"aa": [{"version": "g1"}]})
        for rc, text in ((255, ""), (0, "no json"), (0, "[]"), (0, '{"aa": 1}')):
            self.assertIsNone(data.read_store(lambda *a, r=rc, t=text: (r, t, "")))
        self.assertEqual(data.version_of("8ecadf9d2e776bf7" + "0" * 48), "g8ecadf9d2e776bf7")

    def test_batches(self):
        self.assertIsNone(self.ops.batch_state("b"))
        self.put("b", "state.json", json.dumps({"entries": {"1": {"run": "t2h-1"}, "2": {"status": "pending"}}}))
        self.put("b", "summary.tsv", "#entry\tcell\tverdict\n1\tholt:aa\tPASS\n")
        self.assertEqual((self.ops.batch_state("b"), self.ops.batch_runs("b")), ("open", ["t2h-1"]))
        self.assertEqual([r["cell"] for r in self.ops.summary("b")], ["holt:aa"])
        self.put("b", "report.txt", "x")
        self.assertEqual(self.ops.batch_state("b"), "done")
        self.assertEqual(self.ops.summary("none"), [])

    def test_obstacles(self):
        self.assertEqual(self.ops.obstacles(), [])
        from t2lib import batch
        os.makedirs(batch.batches_dir(os.environ["T2_MAC_ROOT"]))
        with open(batch.beacon_path(os.environ["T2_MAC_ROOT"]), "w") as f:
            json.dump({"batch": "OLD", "pid": os.getpid()}, f)               # left behind; its PID is another program's now
        self.assertEqual(self.ops.obstacles(), [])
        lk = batch.DriverLock(os.environ["T2_MAC_ROOT"]).acquire("B7")
        self.assertEqual(self.ops.obstacles(), ["batch B7 is running"])
        lk.release()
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

    def test_a_batch_that_outlived_its_night(self):
        from t2lib import batch
        root = os.environ["T2_MAC_ROOT"]
        code = ("import sys,time;sys.path.insert(0,%r)\nfrom t2lib import batch\nlk=batch.DriverLock(%r).acquire('NightOtter-1-test')\n"
                "print('on',flush=True)\ntime.sleep(300)" % (ops.TEST2, root))
        self.assertIsNone(self.ops.living({"NightOtter-1-test"}))
        p = subprocess.Popen([sys.executable, "-B", "-c", code], stdout=subprocess.PIPE)
        self.addCleanup(p.stdout.close)
        self.addCleanup(p.kill)
        p.stdout.readline()
        self.assertIsNone(self.ops.living({"NightOtter-2-test"}))
        own = self.ops.living({"NightOtter-1-test"})
        self.assertEqual((own.bid, own.pid, own.poll()), ("NightOtter-1-test", p.pid, None))
        own.terminate()
        p.wait(60)
        self.assertEqual((own.poll(), batch.DriverLock(root).held()), (0, None))
        own.terminate()                                                     # nothing is there any more

    def test_a_run_by_hand_has_the_services_settings(self):
        out, sh = os.path.join(self.d, "out"), os.path.join(self.d, "systemd-run")
        with open(sh, "w") as f:
            f.write(f'#!/bin/sh\nprintf "%s\\n" "$@" > {out}\n')
        os.chmod(sh, 0o755)
        self.assertFalse(self.ops.in_unit())
        with mock.patch.dict(os.environ, {"PATH": self.d + ":" + os.environ["PATH"]}):
            self.assertEqual(self.ops.start_unit("nightotter-x", ["run", "--guests", "4"], "x", "/l/output.log")[0], 0)
        with open(out) as f:
            got = f.read().splitlines()
        for x in ("--user", "--unit=nightotter-x", "KillMode=mixed", "TimeoutStopSec=8min", "StandardOutput=append:/l/output.log",
                  "--setenv=NIGHTOTTER_UNIT=1", "--setenv=NIGHTOTTER_NAME=x", "SuccessExitStatus=1"):
            self.assertIn(x, got)
        self.assertEqual([os.path.basename(got[-4]), *got[-3:]], ["nightotter", "run", "--guests", "4"])
        self.assertFalse([x for x in got if "%h" in x or x.startswith("ExecStart")])

    def test_store(self):
        sh, ticked = os.path.join(self.d, "ssh"), os.path.join(self.d, "ticked")
        with open(sh, "w") as f:                                            # (held: runs till the first tick, a minute at most)
            f.write('#!/bin/sh\nfor a; do :; done\necho "$a"\ncase "$a" in *bad*) echo why >&2; exit 4;;\n'
                    f'*held*) n=0; until [ -e {ticked} ]; do n=$((n+1)); [ $n -le 600 ] || exit 9; sleep 0.1; done;; esac\n')
        os.chmod(sh, 0o755)
        popen, procs = subprocess.Popen, []

        def started(*a, **kw):
            procs.append(popen(*a, **kw))
            return procs[-1]
        with mock.patch.dict(os.environ, {"T2_SSH": sh}):
            rc, text = self.ops.store("push", 60)                           # (one that ends at once may see no tick)
            self.assertEqual((rc, text.strip()), (0, "timeout -k 60 60 ~/backotter-work/testvm/vm-store push"))
            rc, text = self.ops.store("publish bad", 60)
            self.assertEqual((rc, text.splitlines()[-1]), (4, "why"))

            def stop():
                open(ticked, "w").close()
                raise night.Stopped("x")
            with mock.patch.object(subprocess, "Popen", started), self.assertRaises(night.Stopped):
                self.ops.store("held", 60, stop)
            self.assertEqual(procs[0].returncode, 0)                        # waited for: None if left running, -9 if killed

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
