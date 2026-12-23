"""og2-host: a job's dirs, verdicts, stop files, the overrun, ending only its own pids, the probe
(ottergrind2.md §3, §5.1, §11).  Jobs here are og2's `noop` class, locally, in temp roots."""

import os
import socket
import subprocess
import sys
import threading
import time
import unittest
from unittest import mock

import og2test
from og2lib import hostrun as H, jobs as J, pid_alive, read_json, write_json


class HostRun(og2test.Og2Case):
    def job(self, name="j1", cls="noop", wall=60, **params):
        u = J.unit(cls, "t.noop", **params)
        j = J.make_job("og2-t-c1", 1, "S1", "S1", u, 1, "local", wall)
        j["job"] = name
        j["wear_tag"] = J.wear_tag(j["run"], name)
        p = os.path.join(self.host_root, "runs", "og2-t-c1", name, "job.json")
        write_json(p, j)
        return p

    def keep(self, name="j1"):
        return os.path.join(self.host_root, "runs", "og2-t-c1", name)

    def test_pass_deletes_the_ram_dir(self):
        res = H.run_job(self.job(seconds=0), poll=0.05)
        self.assertEqual(res["verdict"], "PASS")
        self.assertFalse(os.path.exists(J.ram_dir(self.ram, "og2-t-c1", "j1")))
        self.assertEqual(read_json(os.path.join(self.keep(), "verdict.json"))["verdict"], "PASS")
        self.assertEqual(read_json(os.path.join(self.keep(), "state.json"))["status"], "done")
        pids = H.read_pids(self.keep())
        self.assertEqual([k for _, k, _ in pids], ["proc"])

    def test_finding_is_fail_and_artifacts_kept(self):
        raw = {"kind": "crash", "report": "thread 'main' panicked at src/x.rs:1:2:\nboom 3"}
        p = self.job(seconds=0, finding=raw)
        ram = J.ram_dir(self.ram, "og2-t-c1", "j1")
        os.makedirs(os.path.join(ram, "artifacts"))
        with open(os.path.join(ram, "artifacts", "crash-1"), "w") as f:
            f.write("x")
        res = H.run_job(p, poll=0.05)
        self.assertEqual((res["verdict"], res["findings"]), ("FAIL", 1))
        self.assertTrue(os.path.isfile(os.path.join(self.keep(), "artifacts", "crash-1")))
        self.assertFalse(os.path.exists(ram))

    def test_bad_exit_is_harness(self):
        res = H.run_job(self.job(seconds=0, exit=4), poll=0.05)
        self.assertEqual((res["verdict"], res["exit"]), ("HARNESS", 4))

    def test_unbuilt_class_is_harness_naming_its_step(self):
        with mock.patch.dict(J.CLASSES, {"later": (0.5, 0.5, 1, False, False, "OG2-99")}):     # all real ones are built
            res = H.run_job(self.job(cls="later"), poll=0.05)
            self.assertEqual(res["verdict"], "HARNESS")
            self.assertIn(J.built_in("later"), res["reason"])

    def test_stop_file_before_start(self):
        p = self.job(seconds=5)
        H.stop("og2-t-c1")
        res = H.run_job(p, poll=0.05)
        self.assertEqual(res["verdict"], "STOPPED")
        self.assertFalse(os.path.exists(os.path.join(self.keep(), "pids")))

    def test_stop_file_mid_run_sigint(self):
        p = self.job(seconds=30)
        t = threading.Timer(0.4, lambda: open(os.path.join(self.keep(), "stop"), "w").close())
        t.start()
        t0 = time.time()
        res = H.run_job(p, poll=0.05)
        self.assertEqual(res["verdict"], "STOPPED")
        self.assertLess(time.time() - t0, 10)

    def test_sigkill_after_grace(self):
        p = self.job(seconds=30, ignore_int=True)
        t = threading.Timer(0.4, lambda: H.stop("og2-t-c1"))
        t.start()
        with mock.patch.object(H, "GRACE_S", 0.5):
            t0 = time.time()
            res = H.run_job(p, poll=0.05)
        self.assertEqual(res["verdict"], "STOPPED")
        self.assertLess(time.time() - t0, 10)
        pid = H.read_pids(self.keep())[0][0]
        self.assertFalse(pid_alive(pid))

    def test_overrun_is_harness(self):
        p = self.job(seconds=30, wall=60)
        base = time.time()
        calls = {"n": 0}

        def now():
            calls["n"] += 1
            return base + (0 if calls["n"] == 1 else 60 + J.OVERRUN_S + 1)
        with mock.patch.object(H, "GRACE_S", 0.5):
            res = H.run_job(p, poll=0.05, now=now)
        self.assertEqual(res["verdict"], "HARNESS")
        self.assertIn("wall + 10 min", res["reason"])

    def test_bad_job_refused(self):
        p = self.write("bad.json", {"run": "x"})
        with self.assertRaises(Exception):
            H.run_job(p)

    def test_probe_statuses(self):
        self.job("done1")
        H.run_job(os.path.join(self.keep("done1"), "job.json"), poll=0.05)
        self.job("wait1")
        with open(os.path.join(self.keep("wait1"), "launcher.pid"), "w") as f:
            f.write(str(os.getpid()))
        self.job("left1")
        with open(os.path.join(self.keep("left1"), "launcher.exit"), "w") as f:
            f.write("75\n")
        self.job("dead1")
        write_json(os.path.join(self.keep("dead1"), "state.json"), {"status": "running", "pid": 999999999})
        os.makedirs(os.path.join(self.tmp, "t2host"))
        open(os.path.join(self.tmp, "t2host", "batch-running.json"), "w").close()
        with mock.patch.object(H, "T2_HOST_ROOT", os.path.join(self.tmp, "t2host")):
            pr = H.probe("og2-t-c1")
        st = {j["job"]: j["status"] for j in pr["jobs"]}
        self.assertEqual(st, {"done1": "done", "wait1": "waiting", "left1": "left", "dead1": "dead"})
        ran = {j["job"]: j["wall_s"] for j in pr["jobs"]}
        self.assertIsInstance(ran.pop("done1"), int)          # what it ran: dispatch gives the rest of its share back
        self.assertEqual(set(ran.values()), {None})
        self.assertTrue(pr["beacon"])
        self.assertFalse(pr["stop"])

    def test_stop_touches_run_and_jobs(self):
        self.job("a")
        self.job("b")
        got = H.stop("og2-t-c1", ["b"])
        self.assertEqual(got, [os.path.join(self.keep("b"), "stop")])
        got = H.stop("og2-t-c1")
        self.assertIn(H.run_stop_path("og2-t-c1"), got)
        self.assertTrue(os.path.exists(os.path.join(self.keep("a"), "stop")))

    def test_og2_host_cli_exit_codes(self):
        p = self.job(seconds=0, exit=0)
        env = dict(os.environ)
        r = subprocess.run([sys.executable, os.path.join(og2test.OG2_DIR, "og2-host"), "run", p], env=env,
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        r = subprocess.run([sys.executable, os.path.join(og2test.OG2_DIR, "og2-host"), "probe", "og2-t-c1"],
                           env=env, capture_output=True, text=True)
        self.assertIn('"status": "done"', r.stdout)
        r = subprocess.run([sys.executable, os.path.join(og2test.OG2_DIR, "og2-host"), "bogus"],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)


class Qmp(unittest.TestCase):
    def test_quit(self):
        import shutil
        import tempfile
        # A socket's path fits in sun_path (104 bytes on macOS, 108 on Linux): under t2 self-test's
        # TMPDIR on a Mac (/var/folders/.../T/t2-selftest-.../) it would not, so a long TMPDIR gives /tmp.
        base = tempfile.gettempdir()
        d = tempfile.mkdtemp(prefix="qmp-", dir=base if len(base) <= 40 else "/tmp")
        self.addCleanup(shutil.rmtree, d, True)
        path = os.path.join(d, "qmp.sock")
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(path)
        srv.listen(1)
        got = []

        def serve():
            c, _ = srv.accept()
            f = c.makefile("rwb")
            f.write(b'{"QMP": {}}\n')
            f.flush()
            for _ in range(2):
                got.append(f.readline().decode().strip())
                f.write(b'{"return": {}}\n')
                f.flush()
            c.close()
        th = threading.Thread(target=serve)
        th.start()
        self.assertTrue(H.qmp_quit(path, timeout=5))
        th.join(5)
        srv.close()
        self.assertEqual(got, ['{"execute": "qmp_capabilities"}', '{"execute": "quit"}'])
        self.assertFalse(H.qmp_quit(os.path.join(d, "none.sock"), timeout=1))


if __name__ == "__main__":
    unittest.main()
