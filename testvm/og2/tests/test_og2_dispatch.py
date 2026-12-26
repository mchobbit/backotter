"""`og2 dispatch`: the planner, --dry under both lane states, the live loop over a fake Remote
(ottergrind2.md §7.1, §8.3-§8.5, §11).  No host is asked."""

import json
import os
import shutil
import signal
import subprocess
import threading
import time
import unittest
from unittest import mock

import og2test
from og2lib import Og2Error, budgets as B, dispatch as DP, jobs as J, lanes as L, parse_utc, read_json, rm as RM, write_json
from og2lib import remote as R

START = parse_utc("2026-12-15T14:00:00Z")


def lane_ok_at(starts, table, net_fn, t):
    per = {}
    for j in starts:
        st = START + j["at_s"]
        if st <= t < st + j["wall_s"]:
            per.setdefault(j["host"], []).append(j)
    for h, lst in per.items():
        s, d, m = L.used(lst)
        ls, ld, lm = table.lane(h, net_fn(t)[h])
        if s > ls or d > ld + 1e-6 or m > lm + 1e-6:
            return False
    return True


class Simulate(unittest.TestCase):
    def setUp(self):
        self.t = L.Table()
        self.hosts = list(L.GRIND_HOSTS)

    def sim(self, live, window_h=10, cutoff=None, shares=None):
        return DP.simulate(self.t, self.hosts, shares or B.base(), "og2-test-c1", 1, START, window_h * 3600,
                           lambda t: {h: live for h in self.hosts}, cutoff=cutoff)

    def test_idle_spends_the_plan(self):
        s = self.sim(False)
        self.assertAlmostEqual(s["slot_hours"], 144.0, places=3)
        for k, v in s["items"].items():
            self.assertAlmostEqual(v["used"], v["budget"], places=3, msg=k)

    def test_lanes_never_exceeded_walls_within_limits(self):
        for live in (True, False):
            s = self.sim(live)
            ends = sorted({START + j["at_s"] for j in s["starts"]})
            for t in ends:
                self.assertTrue(lane_ok_at(s["starts"], self.t, lambda _t: {h: live for h in self.hosts}, t),
                                (live, t))
            for j in s["starts"]:
                self.assertLessEqual(j["wall_s"], J.MAX_WALL_S)
                self.assertGreaterEqual(j["wall_s"], J.MIN_WALL_S)
                self.assertLessEqual(j["at_s"] + j["wall_s"], 10 * 3600)
                self.assertNotIn(j["host"], ("choubox", "bigfoot"))
                self.assertEqual(J.validate(j), [], j["job"])

    def test_live_uses_only_the_big_hosts_narrow_lanes(self):
        s = self.sim(True)
        self.assertEqual({j["host"] for j in s["starts"]}, {"chopin", "cinqcent"})
        self.assertFalse(any(j["vm"] for j in s["starts"] if j["host"] == "chopin"))
        self.assertLessEqual(s["slot_hours"], 4 * 10 + 1e-6)

    def test_window_opens_with_replay_and_minimize_and_console_jobs(self):
        s = self.sim(False)
        first = [j for j in s["starts"] if j["at_s"] == 0]
        self.assertEqual({first[0]["item"], first[1]["item"]}, {"RM", "RMvm"})
        vm = [j for j in first if j["vm"]]
        self.assertTrue(vm and vm[0]["console"])

    def test_no_wall_past_the_cutoff(self):
        cut = START + 3 * 3600             # cutoff 3 h in: walls end by cutoff - 30 min
        s = self.sim(False, cutoff=cut)
        self.assertTrue(s["starts"])
        for j in s["starts"]:
            self.assertLessEqual(START + j["at_s"] + j["wall_s"], cut - B.CUTOFF_MARGIN_S)

    def test_sources_filter_and_classes(self):
        p = DP.Planner(self.t, self.hosts, {"S1": 2.0}, "r", 1, START + 86400, START + 3600, classes=["fuzz"])
        live = {}
        got = p.fill(START, {h: False for h in self.hosts}, live)
        self.assertEqual(sum(j["wall_s"] for j in got) / 3600, 2.0)
        self.assertTrue(all(j["cls"] == "fuzz" for j in got))
        p = DP.Planner(self.t, self.hosts, {"S4a": 5.0}, "r", 1, START + 86400, START + 3600, classes=["fuzz"])
        self.assertEqual(p.fill(START, {h: False for h in self.hosts}, {}), [])


class DryCli(og2test.Og2Case):
    def test_dry_both_lane_states_json(self):
        rc, out, err = og2test.run_cli(["dispatch", "1", "--dry", "--json", "--start", "2026-12-15T14:00:00Z"])
        self.assertEqual(rc, 0, err)
        d = json.loads(out)
        self.assertEqual(set(d["states"]), {"live", "idle"})
        self.assertEqual(d["states"]["live"]["farm_slots"], 4)
        self.assertEqual(d["states"]["idle"]["farm_slots"], 32)
        self.assertAlmostEqual(d["states"]["idle"]["slot_hours"], 144.0, places=3)
        self.assertEqual(d["states"]["live"]["first_fill"]["copland"], [])
        self.assertFalse(os.listdir(self.root))          # a dry run writes nothing

    def test_dry_text_and_fake_table(self):
        p = self.write("lanes.json", json.dumps({
            "chopin": {"narrow": [1, 1, 3], "wide": [2, 2, 6]},
            "choubox": {"narrow": [0, 0, 0], "wide": [0, 0, 0]}}))
        rc, out, err = og2test.run_cli(["dispatch", "2", "--dry", "--lanes", p, "--hosts", "chopin,choubox",
                                        "--wall", "2h", "--start", "2026-12-15T14:00:00Z"])
        self.assertEqual(rc, 0, err)
        self.assertIn("== net live", out)
        self.assertIn("== net idle", out)
        self.assertIn("choubox   slots 0/0", out)
        rc, out, err = og2test.run_cli(["dispatch", "2", "--dry", "--hosts", "nosuch"])
        self.assertEqual(rc, 2)
        self.assertIn("not in the lane table", err)

    def test_live_dispatch_refuses_with_nothing_built(self):
        with mock.patch("og2lib.jobs.BUILT", ("noop",)):
            rc, out, err = og2test.run_cli(["dispatch", "1", "--no-sync"])
        self.assertEqual(rc, 2)
        self.assertIn("no grind class is built yet", err)


class Clock:
    def __init__(self, t):
        self.t = t

    def __call__(self):
        return self.t

    def sleep(self, s):
        self.t += s


class Live(og2test.Og2Case):
    def make(self, shares, hosts=("copland", "cage"), window_s=7200, probes=None, alive=lambda p: False,
             start_rc=0):
        self.clock = Clock(START)
        self.hosts = list(hosts)
        p = DP.Planner(L.Table(), self.hosts, shares, "og2-t-c1", 1, START + 86400, START + window_s,
                       classes=["fuzz", "rescuer"], prefer=lambda ok, u: list(ok))
        self.rem = og2test.FakeRemote(probes=probes, start_rc=start_rc)
        d = DP.Dispatcher(p, self.rem, self.hosts, "og2-t-c1", self.mac, poll=600, clock=self.clock,
                          sleep=self.clock.sleep, say=lambda *a: None, alive=alive)
        return d

    def running_probe(self, d):
        def probe(run):
            jobs = []
            for j in d.started.values():
                st = "running" if self.clock() < j["end_by"] else "done"
                jobs.append({"job": j["job"], "status": st, "cls": j["cls"], "reserve": j["reserve"],
                             "slots": j["slots"], "vm": j["vm"]})
            return {"jobs": jobs, "beacon": False}
        return probe

    def test_loop_starts_jobs_under_cmp_run_and_ends(self):
        d = self.make({"S1": 4.0})
        for h in self.hosts:
            self.rem.probes[h] = self.running_probe(d)
        rc = d.run_loop()
        self.assertEqual(rc, 0)
        starts = [c for c in self.rem.calls if c[0] == "start"]
        self.assertEqual(len(starts), 4)
        for _, host, line, log in starts:
            self.assertIn("./cmp-run.sh --reserve 0.5 2.5 nice -n 19 python3 og2-wt/testvm/og2/og2-host run", line)
            self.assertIn("WEAR_TAG=og2:og2-t-c1:fuzz-", line)
            self.assertIn("CMP_RESERVE_STOP=/bkoscratch/og2/runs/og2-t-c1/", line)
            self.assertTrue(log.startswith("/bkoscratch/og2/runs/og2-t-c1/"))
        st = read_json(os.path.join(self.root, "runs", "og2-t-c1", "dispatch.json"))
        self.assertEqual(len(st["jobs"]), 4)
        self.assertGreaterEqual(self.clock(), START + 3600)

    def test_start_line_carries_the_job(self):
        u = J.CATALOG["S1"][0]
        j = J.make_job("og2-t-c1", 1, "S1", "S1", u, 1, "copland", 3600)
        keep, line = DP.start_line(j)
        import base64
        import re
        b64 = re.search(r"printf %s (\S+) \| base64 -d", line).group(1)
        self.assertEqual(json.loads(base64.b64decode(b64))["job"], j["job"])
        self.assertTrue(line.startswith("cd ~/backotter-work && mkdir -p /bkoscratch/og2/runs/og2-t-c1/"))
        self.assertIn("echo $? >/bkoscratch/og2/runs/og2-t-c1/fuzz-holt.json-001/launcher.exit", line)

    def test_net_goes_live_waiting_jobs_leave_and_are_requeued(self):
        state = {"phase": "wait"}
        d = self.make({"S1": 2.0}, hosts=("copland",))

        def probe(run):
            out = []
            for j in d.started.values():
                if state["phase"] == "wait":
                    out.append({"job": j["job"], "status": "waiting", "cls": "fuzz", "reserve": j["reserve"],
                                "slots": 1, "vm": False})
                else:
                    out.append({"job": j["job"], "status": "left"})
            return {"jobs": out}
        self.rem.probes["copland"] = probe
        lock = self.write(".lock-holt.json", {"pid": 1, "run": "t2-x"}, base=os.path.join(self.mac, "runs"))
        alive = {"v": False}
        d.alive = lambda p: alive["v"]
        d.poll = 60
        orig_sleep = self.clock.sleep

        def sleep(s):
            orig_sleep(s)
            if len(d.started) and not alive["v"]:
                alive["v"] = True               # the net went live after the first fill
            elif alive["v"] and state["phase"] == "wait":
                state["phase"] = "left"
            elif state["phase"] == "left":
                d.stop_flag = True
        d.sleep = sleep
        rc = d.run_loop()
        self.assertEqual(rc, 5)
        stops = [c for c in self.rem.calls if c[0] == "run" and " stop og2-t-c1 fuzz-" in c[2]]
        self.assertEqual(len(stops), 2)          # both waiting jobs told to leave the line
        self.assertAlmostEqual(d.p.left["S1"], 2.0, places=3)    # their share back
        self.assertTrue(os.path.exists(lock))

    def test_net_goes_live_the_wide_lanes_running_jobs_end(self):
        """Smoke 0: a small host's four 60-min jobs kept a t2 cell waiting for 29 min 46 s."""
        d = self.make({"S1": 12.0}, hosts=("copland", "cinqcent"))
        d.poll = 60
        for h in self.hosts:
            self.rem.probes[h] = lambda run, h=h: {"jobs": [
                {"job": j["job"], "status": "running", "cls": "fuzz", "reserve": j["reserve"], "slots": 1, "vm": False}
                for j in d.started.values() if j["host"] == h]}
        self.write(".lock-holt.json", {"pid": 1, "run": "t2-x"}, base=os.path.join(self.mac, "runs"))
        t = {"n": 0}

        def sleep(s):
            self.clock.sleep(s)
            t["n"] += 1
            if t["n"] == 1:
                small = [j for j in d.started.values() if j["host"] == "copland"]
                self.assertEqual(len(small), 4)
                small[0]["end_by"] = self.clock() + 200          # as good as done: left to it
                t["left"] = small[0]["job"]
            d.alive = lambda p: t["n"] >= 1
            d.stop_flag = t["n"] >= 4
        d.sleep = sleep
        with mock.patch.object(DP, "STOP_WAIT_S", 30):
            d.run_loop()
        told = [c for c in self.rem.calls if c[0] == "run" and " stop og2-t-c1 fuzz-" in c[2]]
        self.assertEqual(sorted(c[1] for c in told), ["cinqcent"] * 6 + ["copland"] * 3)      # each once
        cinq = [j for j in d.started.values() if j["host"] == "cinqcent"]                      # it keeps its 2 slots
        self.assertEqual(sum(not any(c[2].endswith(j["job"]) for c in told) for j in cinq), 2)
        self.assertFalse([c for c in told if t["left"] in c[2]])

    def test_a_term_is_seen_within_a_second_or_two(self):
        """§17: a TERM's 3 minutes are the hosts' jobs', not a poll's 60 s sleep."""
        d = self.make({"S1": 1.0})
        real = DP.Dispatcher(d.p, self.rem, self.hosts, "og2-t-c1", self.mac)
        old = signal.signal(signal.SIGTERM, real._term)
        self.addCleanup(signal.signal, signal.SIGTERM, old)
        threading.Timer(0.3, os.kill, (os.getpid(), signal.SIGTERM)).start()
        t = time.monotonic()
        real.sleep(20)
        self.assertLess(time.monotonic() - t, 5)
        self.assertTrue(real._stop_requested())
        real.stopping = True                       # once it stops, its waits between probes are waits again
        t = time.monotonic()
        real.sleep(0.4)
        self.assertGreaterEqual(time.monotonic() - t, 0.4)

    def test_a_stop_waits_for_a_host_that_gives_no_answer(self):
        d = self.make({"S1": 1.0}, hosts=("cage",))
        answers = iter([{"error": "ssh: timed out"}, {"error": "ssh: timed out"}])
        self.rem.probes["cage"] = lambda run: next(answers, {"jobs": []})
        d.stop_flag = True
        self.assertEqual(d.run_loop(), 5)
        self.assertEqual(len([c for c in self.rem.calls if c[0] == "probe"]), 3)

    def test_a_host_builds_before_it_grinds(self):
        """The builds a head change makes due take 5 GiB: one job a host reserves them, and the fuzz jobs start after
        it (smoke 0: they built under 3 GiB, 2.4 GB of it in zram, the others waiting for cargo's lock)."""
        d = self.make({"S1": 8.0})
        d.build = True
        done = set()

        def probe(host):
            def f(run):
                out = []
                for j in d.started.values():
                    if j["host"] == host:
                        st = "done" if j["job"] in done or j["end_by"] <= self.clock() else "running"
                        out.append({"job": j["job"], "status": st, "cls": j["cls"], "reserve": j["reserve"],
                                    "slots": 1, "vm": False, "wall_s": 60, "verdict": "PASS"})
                return {"jobs": out}
            return f
        for h in self.hosts:
            self.rem.probes[h] = probe(h)
        seen = []

        def sleep(s):
            self.clock.sleep(s)
            seen.append((s, [(j["host"], j["cls"]) for j in d.started.values()]))
            if len(seen) == 2:
                done.update(k for k, j in d.started.items() if j["cls"] == "build" and j["host"] == "cage")
        d.sleep = sleep
        self.assertEqual(d.run_loop(), 0)
        both = [("copland", "build"), ("cage", "build")]
        self.assertEqual(sorted(seen[0][1]), sorted(both))
        self.assertLessEqual(seen[0][0], 15)                     # looked at often: every slot waits for it
        self.assertEqual({x for x in seen[2][1] if x not in both}, {("cage", "fuzz")})     # copland still builds
        starts = [c[2] for c in self.rem.calls if c[0] == "start"]
        self.assertEqual(sum("--reserve 0.5 5 " in x and ":build-build.host-" in x for x in starts), 2)
        self.assertNotIn("BUILD", d.p.left)                      # no budget item's time
        self.assertGreater(sum(x[1] == "fuzz" for x in seen[-1][1]), 4)

    def test_a_stopped_build_is_built_again(self):
        d = self.make({"S1": 1.0}, hosts=("cage",))
        now, idle = self.clock(), {"cage": False}
        first = d._builds(now, idle, {}, {})
        self.assertEqual([j["cls"] for j in first], ["build"])
        d.started[first[0]["job"]] = first[0]
        probe = lambda st, v=None: {"cage": {"jobs": [{"job": first[0]["job"], "status": st, "verdict": v}]}}   # noqa: E731
        self.assertEqual((d._builds(now, idle, {}, probe("running")), d.p.hosts), ([], []))
        self.assertEqual((d._builds(now, idle, {}, probe("done", "HARNESS")), d.p.hosts), ([], ["cage"]))
        self.assertEqual(len(d._builds(now, idle, {}, probe("done", "STOPPED"))), 1)
        self.assertEqual(d.p.hosts, [])

    def test_no_build_on_a_host_without_a_lane(self):
        d = self.make({"S1": 1.0}, hosts=("copland", "cinqcent"), alive=lambda p: True)
        d.build = True
        self.write(".lock-holt.json", {"pid": 1, "run": "t2-x"}, base=os.path.join(self.mac, "runs"))
        for h in self.hosts:
            self.rem.probes[h] = self.running_probe(d)
        d.sleep = lambda s: (self.clock.sleep(s), setattr(d, "stop_flag", True))
        with mock.patch.object(DP, "STOP_WAIT_S", 30):
            d.run_loop()
        self.assertEqual([j["host"] for j in d.started.values()], ["cinqcent"])     # its narrow lane holds it

    def test_a_drained_run_ends_with_its_last_job(self):
        d = self.make({"S1": 1.0}, window_s=7200)
        todo = [1]
        d.p.work = lambda item, u, w: {} if todo and todo.pop() else None
        d.drain = lambda: not todo
        for h in self.hosts:
            self.rem.probes[h] = self.running_probe(d)
        self.assertEqual(d.run_loop(), 0)
        self.assertEqual(len(d.started), 1)
        j, = d.started.values()
        self.assertTrue(j["end_by"] <= self.clock() < START + 7200, (j["end_by"], self.clock()))     # not before it

    def test_stop_file_touches_every_host(self):
        d = self.make({"S1": 1.0})
        os.makedirs(os.path.join(self.root, "runs", "og2-t-c1"), exist_ok=True)
        open(os.path.join(self.root, "runs", "og2-t-c1", "stop"), "w").close()
        self.assertEqual(d.run_loop(), 5)
        stops = [c for c in self.rem.calls if c[0] == "run" and c[2].endswith("og2-host stop og2-t-c1")]
        self.assertEqual(sorted(c[1] for c in stops), ["cage", "copland"])
        self.assertFalse([c for c in self.rem.calls if c[0] == "start"])

    def test_failed_start_refunds(self):
        d = self.make({"S1": 1.0}, start_rc=1)
        d.stop_flag = False
        n = {"i": 0}

        def sleep(s):
            n["i"] += 1
            d.stop_flag = n["i"] >= 2
        d.sleep = sleep
        d.run_loop()
        self.assertEqual(d.started, {})
        self.assertAlmostEqual(d.p.left["S1"], 1.0, places=3)

    def test_a_dropped_ssh_never_starts_a_job_twice(self):
        """A start that ends 124 or 255: the host is asked for the job's log.  There: started.  No answer:
        taken as started and asked again.  Not there: its stop file put down first, its share back."""
        for rc in (124, 255):
            shutil.rmtree(os.path.join(self.root, "runs"), ignore_errors=True)      # not the last round's run
            d = self.make({"S1": 1.0}, hosts=("copland",), start_rc=rc)
            answers = [(255, "", "down"), (124, "", ""), (0, "og2-landed\n", "")]
            asked = []

            def run(host, cmd, input=None):
                if "og2-landed" not in cmd:
                    return 0, "", ""
                asked.append(cmd)
                return answers[min(len(asked), len(answers)) - 1]
            self.rem.run = run
            self.rem.probes["copland"] = lambda _r: {"error": "down"}
            n = {"i": 0}

            def sleep(s):
                n["i"] += 1
                self.assertEqual(len(d.started), 1)
                self.assertEqual(d.p.left["S1"], 0.0)              # spent: nothing else starts for it
                self.assertEqual(len(d.unsure), 1 if n["i"] < 3 else 0)
                d.stop_flag = n["i"] >= 4
            d.sleep = lambda s: sleep(s) if not d.stop_flag else self.clock.sleep(s)
            d.run_loop()
            self.assertEqual(len(asked), 3)
            self.assertEqual(len([c for c in self.rem.calls if c[0] == "start"]), 1, rc)

    def test_a_dropped_ssh_start_that_never_landed_is_refunded(self):
        d = self.make({"S1": 1.0}, hosts=("copland",), start_rc=255)
        asked = []

        def run(host, cmd, input=None):
            if "og2-landed" in cmd:
                asked.append(cmd)
                return 0, "og2-not-landed\n", ""
            return 0, "", ""
        self.rem.run = run

        def sleep(s):
            d.stop_flag = True
            self.assertEqual((d.started, d.unsure), ({}, {}))
            self.assertAlmostEqual(d.p.left["S1"], 1.0, places=3)
        d.sleep = lambda s: sleep(s) if not d.stop_flag else self.clock.sleep(s)
        d.run_loop()
        self.assertRegex(asked[0], r"else mkdir -p \S+ && : >/bkoscratch/og2/runs/og2-t-c1/\S+/stop && echo")

    def ran(self, d, secs, verdict="PASS"):
        """A probe where every job ends SECS after its start (its own wall at most)."""
        def probe(run):
            out = []
            for j in d.started.values():
                t0 = j["end_by"] - j["wall_s"]
                w = min(j["wall_s"], secs(j) if callable(secs) else secs)
                fin = self.clock() >= t0 + w
                out.append({"job": j["job"], "status": "done" if fin else "running", "cls": j["cls"],
                            "reserve": j["reserve"], "slots": j["slots"], "vm": j["vm"],
                            "verdict": verdict if fin else None, "wall_s": w if fin else None})
            return {"jobs": out, "beacon": False}
        return probe

    def test_a_job_done_early_gives_its_unused_share_back_once(self):
        """§8.5: a finished job is charged what it ran; what it gives back is ground in the same window, in
        jobs of MIN_WALL_S at least, none past the window's end."""
        d = self.make({"S1": 1.0}, hosts=("copland",), window_s=7200)
        first = {}

        def secs(j):
            first.setdefault("job", j["job"])
            return 900 if j["job"] == first["job"] else 3600
        self.rem.probes["copland"] = self.ran(d, secs)
        self.assertEqual(d.run_loop(), 0)
        js = sorted(d.started.values(), key=lambda j: j["job"][-3:])
        self.assertEqual([j["wall_s"] for j in js], [3600, 2700])          # the second: the three quarters given back
        self.assertAlmostEqual(d.refunded[js[0]["job"]], 0.75, places=3)
        self.assertAlmostEqual(d.p.used["S1"], 1.0, places=3)              # 0.25 + 0.75, however often it was probed
        self.assertTrue(all(j["end_by"] <= START + 7200 for j in js))
        st = read_json(os.path.join(self.root, "runs", "og2-t-c1", "dispatch.json"))
        self.assertEqual(sorted(st["refunded"].values()), [0.0, 0.75])

    def test_what_a_done_job_gives_back(self):
        j = {"slots": 2, "wall_s": 3600}
        for pj, want in (({"status": "running"}, None), ({"status": "dead"}, None), ({"status": "done"}, None),
                         ({"status": "left"}, 2.0), ({"status": "done", "wall_s": 1800, "verdict": "FAIL"}, 1.0),
                         ({"status": "done", "wall_s": 3700, "verdict": "PASS"}, 0.0),
                         ({"status": "done", "wall_s": 3, "verdict": "PASS"}, 2 * 3300 / 3600),
                         ({"status": "done", "wall_s": 20, "verdict": "HARNESS"}, 0.0)):
            self.assertEqual(DP.unused(j, pj), want, pj)

    def test_jobs_that_end_at_once_cannot_spin(self):
        for verdict, most in (("PASS", 12), ("HARNESS", 1)):
            shutil.rmtree(os.path.join(self.root, "runs"), ignore_errors=True)
            d = self.make({"S1": 1.0}, hosts=("copland",), window_s=4 * 3600)
            d.poll = 60
            self.rem.probes["copland"] = self.ran(d, 5, verdict)
            self.assertEqual(d.run_loop(), 0)
            self.assertLessEqual(len(d.started), most)
            self.assertGreaterEqual(min(j["wall_s"] for j in d.started.values()), J.MIN_WALL_S)

    def test_the_replay_jobs_leftover_lets_minimize_run(self):
        """RM's share is one job's wall in a short window: replay takes it all, ends in minutes, and the staged
        SIGs get their minimize job from what it gives back."""
        for staged in (["a" * 16], []):
            shutil.rmtree(os.path.join(self.root, "runs"), ignore_errors=True)
            d = self.make({"RM": 1.0}, hosts=("copland",))
            p = d.p = DP.Planner(L.Table(), ["copland"], {"RM": 1.0}, "og2-t-c1", 1, START + 86400, START + 5400,
                                 classes=["replay", "minimize"], work=RM.WorkHook(staged))
            d.poll = 60
            self.rem.probes["copland"] = self.ran(d, 400)
            self.assertEqual(d.run_loop(), 0)
            self.assertEqual([j["cls"] for j in d.started.values()], ["replay", "minimize"] if staged else ["replay"])
            self.assertLess(p.used["RM"], 0.25)

    def test_a_killed_dispatcher_goes_on_from_its_state(self):
        d = self.make({"S1": 2.0}, hosts=("copland",), window_s=7200)
        probe = self.ran(d, 900)
        self.rem.probes["copland"] = probe

        def die(s):
            self.clock.sleep(s)
            if self.clock() >= START + 1800:
                raise KeyboardInterrupt
        d.sleep = die
        with self.assertRaises(KeyboardInterrupt):
            d.run_loop()
        st = read_json(d.state_path)
        self.assertEqual(sorted(st["refunded"].values()), [0.75, 0.75])
        t, before, back = self.clock(), set(st["jobs"]), dict(st["refunded"])
        d2 = self.make({"S1": 2.0}, hosts=("copland",), window_s=7200)      # the same words again
        self.clock.t = t
        self.rem.probes["copland"] = self.ran(d2, 900)
        self.assertEqual(d2.run_loop(), 0)
        self.assertTrue(before < set(d2.started))
        self.assertLess(len(back), len(before))
        for k, sh in back.items():
            self.assertEqual(d2.refunded[k], sh)
        real = sum(max(J.MIN_WALL_S, min(900, j["wall_s"])) for j in d2.started.values()) / 3600
        self.assertAlmostEqual(d2.p.used["S1"], real, places=2)            # nothing charged or given back twice
        self.assertAlmostEqual(d2.p.used["S1"] + d2.p.left["S1"], 2.0, places=2)
        self.assertEqual(d2.p.window_end, START + 7200)
        # past its window a run starts afresh, but no job's name comes again
        d3 = self.make({"S1": 1.0}, hosts=("copland",))
        self.clock.t = START + 90000
        d3.p.window_end, d3.p.cutoff = START + 95000, START + 200000
        self.assertFalse(d3.resume())
        self.assertEqual((d3.p.left["S1"], d3.started), (1.0, {}))
        self.assertGreaterEqual(d3.p.n, len(d2.started))

    def test_vm_jobs_go_through_pick_host(self):
        d = self.make({"RMvm": 2.0})
        d.p.prefer = lambda ok, u: [h for h in reversed(ok)]
        placed = d.p.fill(START, {"copland": False, "cage": False}, {})
        self.assertEqual(placed[0]["host"], "cage")
        d.p.prefer = lambda ok, u: []
        self.assertEqual(d.p.fill(START, {"copland": False, "cage": False}, {}), [])


class LocalRemote(R.Remote):
    """Remote with ssh's place taken by a local shell: its stdout and stderr are pipes, as ssh's are."""

    def _argv(self, host, cmd):
        return ["timeout", str(self.timeout + 10), "bash", "-c", cmd]


class DetachedStart(og2test.Og2Case):
    def setUp(self):
        super().setUp()
        og2test.setsid_on_path(self)          # the host line's setsid: a stand-in on a Mac

    def test_start_returns_at_once_and_the_job_runs_on(self):
        d = os.path.join(self.tmp, "keep dir")
        log = os.path.join(d, "launcher.log")
        go, done = os.path.join(self.tmp, "go"), os.path.join(self.tmp, "done")
        cmd = (f"echo $$ >'{d}/pid'; echo out; echo err >&2; i=0; while [ ! -e '{go}' ] && [ $i -lt 300 ]; do sleep 0.1; "
               f"i=$((i+1)); done; echo end; : >'{done}'")
        t = time.time()
        rc, out, err = LocalRemote(timeout=20).start("x", cmd, log)       # communicate(): until both pipes close
        self.assertLess(time.time() - t, 10)
        self.assertEqual((rc, out.strip(), err), (0, "started", ""))
        self.assertFalse(os.path.exists(done))
        for _ in range(100):
            with open(log) as f:
                if "err" in f.read():
                    break
            time.sleep(0.05)
        with open(os.path.join(d, "pid")) as f:
            pid = int(f.read())
        os.kill(pid, 0)                                                   # still running
        self.assertEqual(os.getsid(pid), pid)                             # in a session of its own
        self.assertIs(R.landed(LocalRemote(timeout=20), "x", log), True)
        open(go, "w").close()
        for _ in range(100):
            if os.path.exists(done):
                break
            time.sleep(0.05)
        with open(log) as f:
            self.assertEqual(f.read().split(), ["out", "err", "end"])

    def test_a_log_that_cannot_be_made_is_a_failed_start(self):
        f = self.write("file", "x")
        ran = os.path.join(self.tmp, "ran")
        rem = LocalRemote(timeout=20)
        for log in (os.path.join(f, "d", "launcher.log"), self.tmp):      # no dir; not a file
            rc, out, _ = rem.start("x", f": >'{ran}'", log)
            self.assertNotEqual(rc, 0)
            self.assertFalse(R.unsure(rc))
            self.assertNotIn("started", out)
        time.sleep(0.2)
        self.assertFalse(os.path.exists(ran))

    def test_landed_puts_the_stop_file_before_it_says_no(self):
        d = os.path.join(self.tmp, "k")
        self.assertIs(R.landed(LocalRemote(timeout=20), "x", d + "/launcher.log", d + "/stop"), False)
        self.assertTrue(os.path.exists(d + "/stop"))
        self.assertIsNone(R.landed(og2test.FakeRemote(), "x", d + "/launcher.log"))


class Lock(og2test.Og2Case):
    def test_one_dispatcher(self):
        a = DP.DispatchLock()
        a.acquire("r1", 1)
        info = read_json(os.path.join(self.root, ".lock-dispatch.json"))
        self.assertEqual((info["pid"], info["run"], info["family"]), (os.getpid(), "r1", "og2"))
        b = DP.DispatchLock()
        with self.assertRaises(Og2Error):
            b.acquire("r2", 1)
        a.release()
        self.assertFalse(os.path.exists(os.path.join(self.root, ".lock-dispatch.json")))
        b.acquire("r2", 1)
        b.release()


class AfterNet(og2test.Og2Case):
    """--after-net tells a net that started from no net at all and from one that ended without a host job
    (smoke 0: both t2 runs refused in t2's preflight, and the grind said they had their first host jobs)."""

    def lock(self, fam, pid, run):
        self.write(f".lock-{fam}.json", {"pid": pid, "run": run}, base=os.path.join(self.mac, "runs"))

    def cells(self, run):
        self.write(f"runs/{run}/cells-cage.json", "{}", base=self.mac)

    def after(self, c, alive, wait=1200, sleep=None, seen=None):
        return DP.after_net(self.mac, wait, clock=c, sleep=sleep or c.sleep, alive=alive, seen=seen)

    def test_none_is_live_goes_on_at_once(self):
        c = Clock(START)
        rec = self.after(c, lambda p: True)
        self.assertEqual((rec["state"], rec["runs"], c()), ("none", [], START))
        line = DP.net_line(rec)
        self.assertIn("no t2 run is live", line)
        self.assertNotIn("first host job", line)

    def test_started(self):
        c = Clock(START)
        self.lock("gate", 1, "t2g")

        def sleep(s):
            c.sleep(s)
            if c() >= START + 90:
                self.cells("t2g")
        rec = self.after(c, lambda p: True, sleep=sleep)
        self.assertEqual((rec["state"], rec["waited_s"], c()), ("started", 90, START + 90))
        self.assertEqual(rec["runs"], [{"family": "gate", "run": "t2g", "pid": 1, "state": "started"}])
        self.assertIn("first host job: gate t2g", DP.net_line(rec))

    def test_waited_out(self):
        c = Clock(START)
        self.lock("gate", 1, "t2g")
        rec = self.after(c, lambda p: True)
        self.assertGreaterEqual(c(), START + 1200)
        self.assertEqual(rec["state"], "waited-out")
        self.assertIn("waited it out", DP.net_line(rec))
        self.assertIn("no host job yet: gate t2g", DP.net_line(rec))

    def test_ended_without_a_host_job(self):
        """Refused in t2's preflight: the lock named no run yet, and the process went."""
        c = Clock(START)
        self.lock("gate", 1, "pending")
        self.lock("holt", 2, "pending")
        rec = self.after(c, lambda p: c() < START + 60)
        self.assertEqual((rec["state"], c()), ("ended", START + 60))
        self.assertEqual({(r["family"], r["run"], r["state"]) for r in rec["runs"]},
                         {("gate", None, "ended"), ("holt", None, "ended")})
        line = DP.net_line(rec)
        self.assertIn("ended without a host job: gate (pid 1), holt (pid 2)", line)
        self.assertNotIn("first host job", line)

    def test_part_of_the_net(self):
        c = Clock(START)
        self.lock("gate", 1, "t2g")
        self.lock("holt", 2, "pending")
        self.cells("t2g")
        rec = self.after(c, lambda p: p == 1 or c() < START + 60)
        self.assertEqual(rec["state"], "part")
        self.assertIn("first host job: gate t2g", DP.net_line(rec))
        self.assertIn("ended without a host job: holt (pid 2)", DP.net_line(rec))

    def test_a_run_seen_before_the_push_and_gone_after_it(self):
        """The grind looks as it starts: og2-wt's push takes minutes, a refusal seconds."""
        c = Clock(START)
        self.lock("gate", 1, "pending")
        seen = L.net_runs(self.mac, alive=lambda p: True)
        rec = self.after(c, lambda p: False, seen=seen)
        self.assertEqual((rec["state"], c()), ("ended", START))

    def test_dispatch_json_holds_it_and_status_says_it(self):
        ended = {"state": "ended", "t": "2026-12-22T15:49:00Z", "waited_s": 0,
                 "runs": [{"family": "gate", "run": None, "pid": 1, "state": "ended"}]}
        started = dict(ended, state="started", runs=[{"family": "gate", "run": "t2g", "pid": 3, "state": "started"}])
        none = dict(ended, state="none", runs=[])
        path = os.path.join(self.root, "runs", "og2-t-c1", "dispatch.json")

        def disp(net):
            p = DP.Planner(L.Table(), ["cage"], {"S1": 1.0}, "og2-t-c1", 1, START + 86400, START + 7200, classes=["fuzz"])
            return DP.Dispatcher(p, og2test.FakeRemote(), ["cage"], "og2-t-c1", self.mac, clock=Clock(START),
                                 say=lambda *a: None, net=net)
        disp(None)._save()
        self.assertNotIn("net", read_json(path))                 # no --after-net: as before
        os.remove(path)
        disp(ended)._save()
        self.assertEqual(read_json(path)["net"], ended)
        rc, out, _ = og2test.run_cli(["status", "og2-t-c1"])
        self.assertEqual(rc, 0)
        self.assertIn("ended without a host job: gate (pid 1)", out)
        # a dispatcher started again in the window: a net that started stays said, one that had not may have since
        for was, now, want in ((ended, None, ended), (ended, started, started), (started, none, started),
                               (ended, none, ended)):
            write_json(path, dict(read_json(path), net=was, window_end=START + 7200))
            d = disp(now)
            self.assertTrue(d.resume())
            d._save()
            self.assertEqual(read_json(path)["net"], want)

    def dispatch(self, argv, push=lambda *a: {}):
        """`og2 dispatch` in-process up to its Dispatcher: (stdout, the net it was given)."""
        got = {}

        class Disp:
            def __init__(self, *a, net=None, **kw):
                got["net"] = net

            def run_loop(self):
                return 0
        with mock.patch("og2lib.wt.refuse_leaks"), mock.patch("og2lib.wt.push", side_effect=push), \
                mock.patch("og2lib.wt.make", return_value={"commit": "c", "overlay": None}), \
                mock.patch("og2lib.rm.stage", return_value=[]), mock.patch("og2lib.dispatch.Dispatcher", Disp), \
                mock.patch("og2lib.remote.Remote", og2test.FakeRemote):
            rc, out, err = og2test.run_cli(["dispatch", "1", "--wall", "1h", "--hosts", "cage", "--sources", "S1"] + argv)
        self.assertEqual(rc, 0, err)
        return out, got["net"]

    def test_the_cli_names_a_net_refused_while_it_pushed(self):
        p = subprocess.Popen(["sleep", "60"])
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        self.lock("gate", p.pid, "pending")

        def push(*a):
            p.kill()
            p.wait()
            return {}
        out, net = self.dispatch(["--after-net", "20m"], push)
        self.assertEqual(net["state"], "ended")
        self.assertIn(f"ended without a host job: gate (pid {p.pid})", out)
        self.assertNotIn("first host job", out)

    def test_the_cli_with_no_net(self):
        out, net = self.dispatch(["--after-net", "20m"])                  # the freeze, S1 by hand
        self.assertEqual(net["state"], "none")
        self.assertIn("no t2 run is live", out)
        out, net = self.dispatch([])
        self.assertIsNone(net)
        self.assertNotIn("--after-net", out)


if __name__ == "__main__":
    unittest.main()
