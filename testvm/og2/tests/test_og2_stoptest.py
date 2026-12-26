"""og2 stop-test (§17, criterion 5): the TERM's timing, what is left on a host, and what may not pass."""

import json
import os
import signal
import subprocess
import unittest
from unittest import mock

import og2test
from og2lib import stoptest as ST


class Child:
    """The dispatcher: ends LAG s after its TERM."""
    pid = 4242

    def __init__(self, clock, lag=20, exit=5, dies=None):
        self.clock, self.lag, self.code, self.dies = clock, lag, exit, dies
        self.t, self.signals, self.returncode = None, [], None

    def send_signal(self, s):
        self.signals.append(s)
        self.t = self.clock()

    def poll(self):
        if self.dies is not None and self.clock() >= self.dies:
            self.returncode = 2
        elif self.t is not None and self.clock() - self.t >= self.lag:
            self.returncode = self.code
        return self.returncode

    def wait(self, timeout=None):
        self.clock.t += self.lag
        return self.poll()


class Clock:
    def __init__(self):
        self.t = 0.0

    def __call__(self):
        return self.t

    def sleep(self, s):
        self.t += s


CLEAN = dict({k: [] for k in ST.KINDS}, errors=[])


class StopTest(og2test.Og2Case):
    hosts = ["cage", "copland"]

    def go(self, ends=(30, 60), child=None, residue=None, never=(), silent=()):
        clock = Clock()
        child = child(clock) if child else Child(clock)
        lag = dict(zip(self.hosts, ends))

        def probe(h):
            def f(run):
                if h in silent and child.t is not None:
                    return {"error": "ssh: timed out"}
                if h in never or clock() < 30:
                    return {"jobs": [{"job": "build-1", "cls": "build", "status": "running"}] if h not in never else []}
                st = "running" if child.t is None or clock() - child.t < lag[h] else "done"
                return {"jobs": [{"job": "build-1", "cls": "build", "status": "done"},
                                 {"job": "fuzz-1", "cls": "fuzz", "status": st}]}
            return f
        rem = og2test.FakeRemote(probes={h: probe(h) for h in self.hosts})
        rem.run = lambda h, cmd, input=None: (0, json.dumps(dict(CLEAN, **(residue or {}).get(h, {}))), "")
        res = ST.run(rem, self.hosts, "og2-t-c1stop", lambda: child, clock=clock, sleep=clock.sleep, say=lambda *_: None)
        return res, child

    def test_pass(self):
        res, child = self.go()
        self.assertEqual((res["ok"], res["problems"]), (True, []))
        self.assertEqual(child.signals, [signal.SIGTERM])
        self.assertEqual(res["live_at_term"], {"cage": 1, "copland": 1})
        self.assertTrue(30 <= res["ended_s"]["cage"] <= 35 and 60 <= res["ended_s"]["copland"] <= 65, res)
        self.assertIn("PASS: 2 live job(s) on 2 of 2 hosts", ST.lines(res)[0])

    def test_the_hosts_that_did_not_grind_are_looked_over_too(self):
        clock = Clock()
        rem = og2test.FakeRemote()
        rem.run = lambda h, cmd, input=None: (0, json.dumps(dict(CLEAN, ram=["/mnt/bko-ram/og2-x"] if h == "czerny" else [])), "")
        res = ST.run(rem, ["cage"], "r", lambda: Child(clock), clock=clock, sleep=clock.sleep, say=lambda *_: None,
                     look=["cage", "czerny"])
        self.assertIn("czerny: left: ram: /mnt/bko-ram/og2-x", res["problems"])

    def test_too_slow_or_left_over_fails(self):
        for kw, why in ((dict(ends=(30, 200)), "copland: its last job ended 200 s"),
                        (dict(ends=(30, 9000)), "copland: jobs still live 600 s"),
                        (dict(silent=("cage",)), "cage: jobs still live 600 s after the TERM, or no answer"),
                        (dict(child=lambda c: Child(c, lag=240)), "the dispatcher ended 240 s"),
                        (dict(child=lambda c: Child(c, exit=0)), "exit is 0, not 5"),
                        (dict(residue={"cage": {"mounts": ["/dev/loop3 /mnt/bko-ram/og2-x ext4"]}}), "cage: left: mounts"),
                        (dict(residue={"cage": {"errors": ["janitor host plan: ValueError"]}}), "cage: janitor host plan")):
            res, _ = self.go(**kw)
            self.assertFalse(res["ok"])
            self.assertTrue(any(why in p for p in res["problems"]), (why, res["problems"]))

    def test_a_host_without_a_job_is_no_pass(self):
        res, child = self.go(never=("copland",))
        self.assertFalse(res["ok"])
        self.assertIn("copland: no job ran there", res["problems"][0])
        self.assertEqual(child.signals, [signal.SIGTERM])                  # the other host's is measured all the same
        self.assertIn("cage", res["ended_s"])

    def test_a_dispatcher_that_ends_by_itself(self):
        res, child = self.go(child=lambda c: Child(c, dies=10))
        self.assertEqual((res["ok"], child.signals), (False, []))
        self.assertIn("no TERM was tried", ST.lines(res)[0])

    def test_what_breaks_it_does_not_leave_the_dispatcher(self):
        clock = Clock()
        child = Child(clock)
        rem = og2test.FakeRemote()
        rem.probe = mock.Mock(side_effect=RuntimeError("x"))
        with self.assertRaises(RuntimeError):
            ST.run(rem, self.hosts, "r", lambda: child, clock=clock, sleep=clock.sleep)
        self.assertEqual(child.signals, [signal.SIGTERM])

    def test_residue(self):
        w = lambda rel, text: self.write(rel, text, base=self.tmp)          # noqa: E731
        w("sys/loop3/loop/backing_file", "/mnt/bko-ram/og2-r-j/disk.img\n")
        w("sys/loop4/loop/backing_file", "/home/m/other.img\n")
        w("sys/dm-0/dm/name", "og2-flakey\n")
        w("proc/mounts", "/dev/loop3 /mnt/bko-ram/og2-r-j/m ext4 rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n")
        w("proc/77/cmdline", "python3\0/home/m/backotter-work/og2-wt/testvm/og2/og2-host\0run\0")
        w("proc/78/cmdline", "bash\0")
        w(f"proc/{os.getpid()}/cmdline", "python3\0og2-host\0residue\0")
        w(f"proc/{os.getpid()}/stat", f"{os.getpid()} (python3 (x)) S 78 1 1\n")
        w("proc/78/stat", "78 (bash) S 1 1 1\n")
        os.makedirs(os.path.join(self.ram, "og2-r-j"))
        plan = json.dumps({"unclassified": ["/bkoscratch/og2-odd", "/home/m/backotter-work/x"]})
        run = lambda *a, **k: subprocess.CompletedProcess(a, 0, plan, "")   # noqa: E731
        r = ST.residue(os.path.join(self.tmp, "proc"), os.path.join(self.tmp, "sys"), run=run)
        self.assertEqual([len(r[k]) for k in ST.KINDS], [1] * 6, r)
        self.assertTrue(r["processes"][0].startswith("77 "))
        self.assertEqual((r["unclassified"], r["errors"]), (["/bkoscratch/og2-odd"], []))
        r = ST.residue(os.path.join(self.tmp, "proc"), os.path.join(self.tmp, "sys"),
                       run=lambda *a, **k: subprocess.CompletedProcess(a, 1, "", "sudo: a password is required"))
        self.assertIn("janitor host plan", r["errors"][0])

    def test_the_word(self):
        """The dispatcher it starts: a run of its own, S1's fuzz jobs alone, og2-wt as it is."""
        seen = {}

        def fake(rem, hosts, name, launch, **kw):
            with mock.patch("subprocess.Popen") as P:
                launch()
            seen.update(argv=P.call_args[0][0], look=kw["look"])
            return {"run": name, "hosts": hosts, "limit_s": 180, "problems": ["x"], "ok": False}
        with mock.patch.object(ST, "run", fake), mock.patch("og2lib.wt.push", return_value={}) as push, mock.patch("og2lib.remote.Remote", lambda *a, **k: og2test.FakeRemote()):
            rc, out, err = og2test.run_cli(["stop-test", "1", "--run", "og2-t-c1", "--hosts", "cage,copland"])
        self.assertEqual(rc, 1, err)
        self.assertEqual(sorted(seen["look"]), ["cage", "chopin", "cinqcent", "clementi", "copland", "czerny"])
        self.assertEqual(sorted(push.call_args[0][1]), ["chopin", "cinqcent", "clementi", "czerny"])
        a = seen["argv"]
        self.assertEqual(a[a.index("dispatch"):][:2], ["dispatch", "1"])
        self.assertEqual(a[a.index("--run") + 1], "og2-t-c1stop")
        self.assertIn("--no-sync", a)
        self.assertEqual(a[a.index("--classes") + 1], "fuzz")
        with open(os.path.join(self.root, "runs", "og2-t-c1stop", "stop-test.json")) as f:
            self.assertFalse(json.load(f)["ok"])
        self.assertTrue(os.path.exists(os.path.join(self.root, "runs", "og2-t-c1stop", "findings.tsv")))
        # its plan gives every grind host a job at once, whatever the lanes' order
        from og2lib import lanes as L
        with mock.patch.dict(os.environ, {"BKO_HOSTS_JSON": os.path.join(og2test.TESTVM, "hosts.json")}):
            rc, out, err = og2test.run_cli(a[a.index("dispatch"):a.index("--hosts")] + ["--hosts", ",".join(L.GRIND_HOSTS)]
                                           + a[a.index("--hosts") + 2:] + ["--dry", "--net", "idle", "--json"])
        self.assertEqual(rc, 0, err)
        first = json.loads(out)["states"]["idle"]["first_fill"]
        self.assertTrue(all(first[h] for h in L.GRIND_HOSTS), first)


if __name__ == "__main__":
    unittest.main()
