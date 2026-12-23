"""`og2 dispatch CYCLE`: fill the grind lanes for a window (ottergrind2.md §3, §7.1, §8.3-§8.5, §11).

Planner: each budget item's share (budgets.py) goes out as host jobs of at most 60 min
(budgets.job_wall: no job past the cutoff or the window's end), its catalog's units (jobs.py)
in rotation.  A pass offers each item with share left its next unit that fits a lane
(lanes.place; for VM units pick-host ranks the fitting hosts); replay and minimize go first
(the window opens with them), then console VM jobs, then other VM jobs, then host jobs, so
VM jobs get the idle lanes' VM room and fuzz fills the rest.  Passes repeat until one places
nothing.  A placed job is charged its wall; once it is done, what it really used (§8.5, unused()).

simulate() (`--dry`) plays a whole window on paper, the net live or idle throughout (or
switching), and says per host what starts where and per item what share it used: no host is
asked.  Dispatcher.run() is the live loop: lock, og2-wt, --after-net, then every POLL_S the
hosts' probes, the net's state, waiting jobs over a lane that narrowed told to leave
(CMP_RESERVE_STOP, exit 75, their share re-queued) and running ones over it told to end, a
fill, starts; a TERM (or OG2_ROOT/runs/RUN/stop) is seen within a second, touches the stop
files on every host and waits up to 10 min for the jobs.
With BUILD (a run with fuzz or minimize jobs) a host's first job is a build job (class build, no budget's
time): og2-wt's builds under their own reservation; the host is filled once that has ended.
Before each start the wrapper guard (guard.dispatch_refusals, §10): no plant job, no `*.wrap` or
non-round tool path; og2-host checks the tools' sha256 and the job dir again on the host.
A start whose ssh times out or drops is never simply re-queued: _landed() asks the host first.
A dispatcher started again on a run whose window is still open (it was killed) goes on from the
run's dispatch.json: its shares, its jobs, what was refunded (resume()).
dispatch.json's "net" is what --after-net saw (after_net()): a net that never ran is not taken for one.
"""

import base64
import fcntl
import os
import shlex
import signal
import time

from . import Og2Error, budgets as B, canonical, guard, jobs, lanes as L, og2_root, read_json, utc_now, write_json
from . import remote as R

POLL_S = 60
STOP_WAIT_S = 600
HOST_ROOT_REMOTE = "/bkoscratch/og2"
HOST_OG2 = "og2-wt/testvm/og2/og2-host"
FIRST = ("RM", "RMvm")
BUILD_WALL_S = 1800
BUILD_POLL_S = 15                      # while a host builds its lanes wait
NET_GRACE_S = 300                      # a job this near its end is left to it when the net goes live
NET_RAN = ("started", "part")          # after_net's states in which a t2 run had a host job


class Planner:
    def __init__(self, table, hosts, shares, run, cycle, cutoff, window_end, catalog=None, classes=None,
                 tools=None, prefer=None, round_bin=None, work=None):
        self.table, self.hosts = table, list(hosts)
        self.left = {k: float(v) for k, v in shares.items()}
        self.run, self.cycle = run, cycle
        self.cutoff, self.window_end = cutoff, window_end
        cat = catalog or jobs.CATALOG
        allowed = set(classes if classes is not None else jobs.GRIND_CLASSES)
        self.units = {k: [u for u in cat.get(k, []) if u["cls"] in allowed] for k in self.left}
        self.ptr = {k: 0 for k in self.left}
        self.n = 0
        self.tools = dict(tools or {})
        self.round_bin = round_bin
        self.prefer = prefer          # (hosts, unit) -> ranked hosts (pick-host), or None
        self.used = {k: 0.0 for k in self.left}
        self.work = work              # (item, unit, wall_s) -> extra params, or None: no work (rm.WorkHook)

    def _order(self):
        def rank(k):
            us = self.units[k]
            u = us[self.ptr[k] % len(us)] if us else None
            first = 0 if k in FIRST else 1
            kind = 0 if u and jobs.is_console(u) else 1 if u and jobs.is_vm(u) else 2
            share = -(self.left[k] / max(1e-9, self.left[k] + self.used[k]))
            return (first, kind, share, list(B.ITEMS).index(k) if k in B.ITEMS else 99)
        return sorted((k for k in self.left if self.left[k] > 1e-9 and self.units.get(k)), key=rank)

    def wall(self, now, item, u):
        w = B.job_wall(now, self.left[item], jobs.slots_of(u), self.cutoff)
        return int(max(0, min(w, self.window_end - now)))

    def fill(self, now, net, live_by_host):
        """Jobs placed now ([job JSON]); LIVE_BY_HOST gains them."""
        placed = []
        while True:
            got = False
            for item in self._order():
                us = self.units[item]
                for i in range(len(us)):
                    u = us[(self.ptr[item] + i) % len(us)]
                    w = self.wall(now, item, u)
                    if w < jobs.MIN_WALL_S:
                        continue
                    pref = None
                    if self.prefer and jobs.is_vm(u):
                        ok = [h for h in self.hosts if L.fits(self.table, h, net.get(h, False),
                                                              live_by_host.get(h, []), u)[0]]
                        pref = self.prefer(ok, u) if ok else []
                        if not pref:
                            continue
                    host, _ = L.place(self.table, self.hosts, net, live_by_host, u, prefer=pref)
                    if not host:
                        continue
                    if self.work is not None:
                        extra = self.work(item, u, w)
                        if extra is None:
                            continue
                        u = dict(u, params=dict(u.get("params") or {}, **extra))
                    self.n += 1
                    j = jobs.make_job(self.run, self.cycle, item, B.source_of(item) if item in B.ITEMS else item,
                                      u, self.n, host, w, tools=self.tools, now=now)
                    if self.round_bin:
                        j["round_bin"] = self.round_bin
                    j["end_by"] = now + w
                    live_by_host.setdefault(host, []).append(j)
                    sh = jobs.slots_of(u) * w / B.HOUR
                    self.left[item] = max(0.0, self.left[item] - sh)
                    self.used[item] += sh
                    self.ptr[item] = (self.ptr[item] + i + 1) % len(us)
                    placed.append(j)
                    got = True
                    break
            if not got:
                return placed

    def refund(self, job, hours=None):
        """JOB's share back: all of it (it left the line before it ran, exit 75), or HOURS slot-hours."""
        sh = job["slots"] * job["wall_s"] / B.HOUR if hours is None else hours
        self.left[job["item"]] = self.left.get(job["item"], 0.0) + sh
        self.used[job["item"]] = max(0.0, self.used.get(job["item"], 0.0) - sh)


def simulate(table, hosts, shares, run, cycle, start, window_s, net_fn, cutoff=None, classes=None, work=None):
    """A window on paper: {"starts": [job...], "items": {item: {budget, used, jobs}}, "first_fill":
    {host: [jobs]}, "slot_hours": farm total}.  NET_FN(t) -> {host: live}.  WORK: a side-effect-free
    Planner `work` hook (fuzz.WorkHook's per-target floor and rising), or None."""
    cutoff = cutoff if cutoff is not None else start + window_s + B.CUTOFF_MARGIN_S
    p = Planner(table, hosts, shares, run, cycle, cutoff, start + window_s, classes=classes, work=work)
    live = {h: [] for h in hosts}
    starts, first, t = [], None, start
    while t < start + window_s:
        for h in hosts:
            live[h] = [j for j in live[h] if j["end_by"] > t]
        placed = p.fill(t, net_fn(t), live)
        for j in placed:
            j["at_s"] = int(t - start)
        starts += placed
        if first is None:
            first = {h: [j["job"] for j in live[h]] for h in hosts}
        ends = [j["end_by"] for h in hosts for j in live[h] if j["end_by"] > t]
        nxt = min(ends) if ends else None
        if nxt is None:
            break
        t = nxt
    items = {k: {"budget": round(float(shares[k]), 3), "used": round(p.used[k], 3),
                 "jobs": sum(1 for j in starts if j["item"] == k)} for k in shares}
    return {"starts": starts, "items": items, "first_fill": first or {},
            "slot_hours": round(sum(p.used.values()), 3)}


# --- the live dispatcher -------------------------------------------------------------------

class DispatchLock:
    """flock on OG2_ROOT/.lock-dispatch for the dispatcher's life; .lock-dispatch.json names it
    (pid, run, cycle, start): `og2 stop` and ottergrind2.js's TERM prove the pid by it."""

    def __init__(self, root=None):
        self.root = root or og2_root()
        self.path = os.path.join(self.root, ".lock-dispatch")
        self.info = self.path + ".json"
        self.fd = None

    def acquire(self, run, cycle):
        os.makedirs(self.root, exist_ok=True)
        fd = os.open(self.path, os.O_RDWR | os.O_CREAT, 0o644)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            os.close(fd)
            h = read_json(self.info) or {}
            raise Og2Error(f"og2 dispatch is running already (pid {h.get('pid')}, run {h.get('run')})")
        self.fd = fd
        write_json(self.info, {"pid": os.getpid(), "run": run, "cycle": cycle, "start": utc_now(),
                               "family": "og2"})

    def release(self):
        if self.fd is not None:
            try:
                os.remove(self.info)
            except OSError:
                pass
            fcntl.flock(self.fd, fcntl.LOCK_UN)
            os.close(self.fd)
            self.fd = None


def start_line(job):
    """The shell line that starts JOB on its host (from anywhere; it cds to ~/backotter-work)."""
    keep = f"{HOST_ROOT_REMOTE}/runs/{job['run']}/{job['job']}"
    q = shlex.quote
    b64 = base64.b64encode(canonical(job).encode()).decode()
    d, m = job["reserve"]
    inner = (f"echo $$ >{q(keep)}/launcher.pid; WEAR_TAG={q(job['wear_tag'])} CMP_RESERVE_STOP={q(keep + '/stop')} "
             f"./cmp-run.sh --reserve {d:g} {m:g} nice -n 19 python3 {HOST_OG2} run {q(keep + '/job.json')}; "
             f"echo $? >{q(keep)}/launcher.exit")
    return keep, (f"cd ~/backotter-work && mkdir -p {q(keep)} && printf %s {b64} | base64 -d >{q(keep)}/job.json "
                  f"&& {inner}")


class Dispatcher:
    def __init__(self, planner, remote, hosts, run, mac_root, root=None, poll=POLL_S, clock=time.time,
                 sleep=None, say=print, alive=None, before_start=None, net=None, drain=None,
                 build=False):
        self.p, self.remote, self.hosts, self.run = planner, remote, list(hosts), run
        self.before_start = before_start   # (job) before its start line: fuzz.before_start's corpus refresh
        self.net = net             # after_net's answer (dispatch.json "net"); None: no --after-net
        self.mac_root, self.root = mac_root, root or og2_root()
        self.poll, self.clock, self.sleep, self.say = poll, clock, sleep or self._nap, say
        self.drain = drain         # () -> True: no work is left to hand out, so the run ends with its last job
        self.build = build         # a build job first on each host
        self.told = set()          # running jobs told to end, the net being live
        self.alive = alive
        self.started = {}          # job id -> job JSON
        self.unsure = {}           # job id -> job JSON: its start's ssh failed and the host has not said since
        self.refunded = {}         # job id -> slot-hours given back, once a job (0: it used its wall)
        self.stop_flag = False
        self.stopping = False
        self.state_path = os.path.join(self.root, "runs", run, "dispatch.json")

    def _term(self, *_):
        self.stop_flag = True

    def _nap(self, secs):
        """time.sleep, but a TERM or the stop file ends it: a stop's 3 minutes (§17) go to the hosts' jobs."""
        end = time.monotonic() + secs
        while time.monotonic() < end and not (self._stop_requested() and not self.stopping):
            time.sleep(max(0.0, min(1.0, end - time.monotonic())))

    def _stop_requested(self):
        return self.stop_flag or os.path.exists(os.path.join(self.root, "runs", self.run, "stop"))

    def _live_by_host(self, probes):
        out = {h: [] for h in self.hosts}
        for h in self.hosts:
            seen = set()
            for pj in (probes.get(h) or {}).get("jobs") or ():
                seen.add(pj["job"])
                if pj["status"] in ("running", "waiting") and pj["job"] in self.started:
                    out[h].append(dict(self.started[pj["job"]], status=pj["status"]))
                elif pj["status"] in ("running", "waiting"):
                    out[h].append({"job": pj["job"], "cls": pj.get("cls"), "reserve": pj.get("reserve"),
                                   "slots": pj.get("slots"), "vm": pj.get("vm"), "status": pj["status"]})
            for j in self.started.values():       # started, not in the probe yet
                if j["host"] == h and j["job"] not in seen and j.get("end_by", 0) > self.clock():
                    out[h].append(dict(j, status="starting"))
        return out

    def _requeue(self, probes):
        for h in self.hosts:
            for pj in (probes.get(h) or {}).get("jobs") or ():
                j = self.started.get(pj["job"])
                if j and pj["job"] not in self.refunded and j["cls"] != "build":
                    sh = unused(j, pj)
                    if sh is not None:
                        self.p.refund(j, sh)
                        self.refunded[pj["job"]] = round(sh, 4)

    def _builds(self, now, net, live, probes):
        """The build jobs to start now; the planner then fills only the hosts whose build has ended (however: a
        failed one shows in the jobs that build again).  One that left the line, was stopped (the net) or never
        got a lane is started when the host has a lane for it."""
        status = {pj["job"]: "left" if pj.get("verdict") == "STOPPED" else pj["status"]
                  for pr in probes.values() for pj in (pr or {}).get("jobs") or ()}
        out, ready = [], []
        for h in self.hosts:
            mine = [j for j in self.started.values() if j["host"] == h and j["cls"] == "build"
                    and status.get(j["job"]) != "left"]
            if any(status.get(j["job"]) in ("done", "dead") or j.get("end_by", 0) <= now for j in mine):
                ready.append(h)
            elif not mine:
                u = jobs.unit("build", "build.host")
                w = int(min(BUILD_WALL_S, self.p.window_end - now, self.p.cutoff - B.CUTOFF_MARGIN_S - now))
                if w >= jobs.MIN_WALL_S and L.fits(self.p.table, h, net.get(h, False), live.get(h, []), u)[0]:
                    self.p.n += 1
                    j = jobs.make_job(self.run, self.p.cycle, "BUILD", "build", u, self.p.n, h, w, now=now)
                    j["end_by"] = now + w
                    live.setdefault(h, []).append(j)
                    out.append(j)
        self.p.hosts = ready
        return out

    def _landed(self, j):
        """After a start whose ssh timed out or dropped: is J on its host?  True or None (no answer yet: it
        counts as started, its share stays spent, and the next pass asks again), so that nothing starts it a
        second time while it runs; False: not there and it will not come (its stop file is), refunded."""
        keep, _ = start_line(j)
        got = R.landed(self.remote, j["host"], keep + "/launcher.log", keep + "/stop")
        if got is None:
            self.unsure[j["job"]] = j
        else:
            self.unsure.pop(j["job"], None)
        if got is False:
            self.started.pop(j["job"], None)
            self._refund(j)
        self.say(f"og2: {j['host']}: {j['job']}: the start's ssh failed; " + {
            True: "the job is there", False: "the job is not there: refunded",
            None: "no answer from the host: taken as started, asked again"}[got])
        return got

    def _refund(self, j):
        if j["cls"] != "build":
            self.p.refund(j)

    def _narrowed(self, net, live_by_host):
        """The jobs over a lane that narrowed: the waiting ones told to leave the line, then the running ones told
        to end (guests last, else the one with the most time left first), but for those that end within
        NET_GRACE_S.  Only the narrow lane's jobs stay: a reservation holds for its whole job, and a t2 cell
        would wait for up to an hour of the wide lane's (smoke 0, on copland: 29 min 46 s)."""
        for h in self.hosts:
            if not net.get(h):
                continue
            lane = self.p.table.lane(h, True)
            lst = live_by_host.get(h, [])
            keep = [j for j in lst if j["job"] not in self.told]
            for j in [j for j in reversed(lst) if j.get("status") == "waiting"]:
                if not _over(keep, lane):
                    break
                self._stop_job(h, j)
                keep = [x for x in keep if x is not j]
                lst.remove(j)
                self.say(f"og2: {h}: {j['job']} told to leave the line (the net went live)")
            rest = lambda j: j.get("end_by", 0) - self.clock()          # noqa: E731
            for j in sorted((j for j in keep if j.get("status") == "running" and rest(j) > NET_GRACE_S),
                            key=lambda j: (bool(j.get("vm")), -rest(j))):
                if not _over(keep, lane):
                    break
                self._stop_job(h, j)
                self.told.add(j["job"])
                keep = [x for x in keep if x is not j]
                self.say(f"og2: {h}: {j['job']} told to end (the net went live)")

    def _stop_job(self, h, j):
        self.remote.run(h, f"python3 ~/backotter-work/{HOST_OG2} stop {shlex.quote(self.run)} {shlex.quote(j['job'])}")

    def _save(self):
        write_json(self.state_path, {"run": self.run, "hosts": self.hosts, "t": utc_now(),
                                     "left": self.p.left, "used": self.p.used, "refunded": self.refunded,
                                     "window_end": self.p.window_end, "n": self.p.n,
                                     **({"net": self.net} if self.net else {}),
                                     "jobs": {k: {x: v.get(x) for x in ("host", "item", "cls", "target", "wall_s",
                                                                        "reserve", "slots", "vm", "end_by", "created")}
                                              for k, v in self.started.items()}})

    def resume(self):
        """The run's dispatch.json taken over: a dispatcher that was killed starts again within its window with
        the shares left, the jobs started (never charged or refunded twice) and the window's own end.  Past that
        window only the job numbers go on: a job's name, and so its dir, is never used twice.  True: resumed."""
        st = read_json(self.state_path) or {}
        self.p.n = max(self.p.n, int(st.get("n") or 0), *(int(k.rsplit("-", 1)[-1]) for k in st.get("jobs") or ()
                                                          if k.rsplit("-", 1)[-1].isdigit()), 0)
        if not st.get("window_end") or st["window_end"] <= self.clock():
            return False
        for k in self.p.left:
            if k in st["left"]:
                self.p.left[k], self.p.used[k] = float(st["left"][k]), float(st["used"].get(k) or 0.0)
        self.p.window_end = min(self.p.window_end, st["window_end"])
        self.started = {k: dict(v, job=k, run=self.run) for k, v in (st.get("jobs") or {}).items()}
        self.refunded = dict(st.get("refunded") or {})
        was = st.get("net")          # the window's net: one that started stays said, though it has ended since
        if was and not (self.net and was["state"] not in NET_RAN and self.net["state"] in NET_RAN):
            self.net = was
        self.say(f"og2: {self.run} goes on from its dispatch.json: {len(self.started)} job(s) started, "
                 f"{sum(self.p.left.values()):.2f} slot-hours left")
        return True

    def stop_hosts(self):
        for h in self.hosts:
            self.remote.run(h, f"python3 ~/backotter-work/{HOST_OG2} stop {shlex.quote(self.run)}")

    def run_loop(self):
        old = signal.signal(signal.SIGTERM, self._term)
        try:
            self.resume()
            while True:
                if self._stop_requested():
                    self.stopping = True
                    self.say("og2: stop: touching the stop files on every host")
                    self.stop_hosts()
                    end = self.clock() + STOP_WAIT_S
                    while self.clock() < end:
                        probes = {h: self.remote.probe(h, self.run) for h in self.hosts}
                        if not any(pr.get("error") or pj["status"] in ("running", "waiting")
                                   for pr in probes.values() for pj in pr.get("jobs") or ({"status": None},)):
                            break
                        self.sleep(min(self.poll, 10))
                    self._requeue(probes)
                    self._save()
                    return 5
                now = self.clock()
                probes = {h: self.remote.probe(h, self.run) for h in self.hosts}
                for h, pr in probes.items():
                    if pr.get("error"):
                        self.say(f"og2: {h}: probe: {pr['error']}")
                for j in list(self.unsure.values()):
                    self._landed(j)
                kw = {"alive": self.alive} if self.alive else {}
                net = L.net_state(self.hosts, self.mac_root, probes, **kw)
                live = self._live_by_host(probes)
                self._requeue(probes)
                self._narrowed(net, live)
                if now < self.p.window_end:
                    first = self._builds(now, net, live, probes) if self.build else []
                    for j in first + self.p.fill(now, net, live):
                        refused = guard.dispatch_refusals(j)
                        if refused:
                            self.say(f"og2: {j['job']} refused, not started: {'; '.join(refused[:3])}")
                            self._refund(j)
                            continue
                        if self.before_start:
                            self.before_start(j)
                        keep, line = start_line(j)
                        rc, _, err = self.remote.start(j["host"], line, keep + "/launcher.log")
                        if R.unsure(rc):
                            if self._landed(j) is False:
                                continue
                        elif rc:
                            self.say(f"og2: {j['host']}: {j['job']} not started: {err.strip()[-200:]}")
                            self._refund(j)
                            continue
                        self.started[j["job"]] = j
                        self.say(f"og2: {j['host']}: {j['job']} ({j['wall_s'] // 60} min, "
                                 f"{'narrow' if net.get(j['host']) else 'wide'} lane)")
                    self._save()
                    if self.drain and self.drain() and not self.unsure and not any(live.values()):   # (live: this pass's too)
                        return 0
                elif not any(j.get("status") in ("running", "waiting") for lst in live.values() for j in lst):
                    self._save()
                    return 0
                self.sleep(min(self.poll, BUILD_POLL_S) if self.build and len(self.p.hosts) < len(self.hosts) and any(
                    j["cls"] == "build" and j["host"] not in self.p.hosts for j in self.started.values()) else self.poll)
        finally:
            signal.signal(signal.SIGTERM, old)


def unused(job, pj):
    """The slot-hours of JOB's charge to give back now that its host's probe says PJ; None: nothing to settle
    (yet).  One that left the line: all.  One that is done: what it did not run of its wall, but at least
    jobs.MIN_WALL_S stays charged, so jobs that end in seconds can't fill a window with starts; HARNESS: none
    of it, or a broken harness would be started again at once, for the whole window."""
    if pj["status"] == "left":
        return job["slots"] * job["wall_s"] / B.HOUR
    if pj["status"] != "done" or not isinstance(pj.get("wall_s"), (int, float)):
        return None
    if pj.get("verdict") == "HARNESS":
        return 0.0
    return job["slots"] * max(0.0, job["wall_s"] - max(pj["wall_s"], jobs.MIN_WALL_S)) / B.HOUR


def _within(u, lane):
    return u[0] <= lane[0] and u[1] <= lane[1] + L.EPS and u[2] <= lane[2] + L.EPS


def _over(jobs_, lane):
    return bool(jobs_) and not _within(L.used(jobs_), lane)


def after_net(mac_root, wait_s, clock=time.time, sleep=time.sleep, poll=30, alive=None, seen=()):
    """--after-net: wait until no live t2 run is without its first host job, or WAIT_S.  What the net was
    then, for dispatch.json's "net": {state, t, waited_s, runs} (runs: lanes.net_runs, from SEEN on):
      started     every run seen has had its first host job
      part        some have; the others ended without one
      ended       runs were seen, all ended without a host job (refused, nothing due): no net ran
      none        no t2 run was live: no net (none was wanted, or it ended before og2 looked)
      waited-out  WAIT_S passed with a run still waiting for its first host job"""
    t0 = clock()
    kw = {"alive": alive} if alive else {}
    while True:
        seen = L.net_runs(mac_root, seen or (), **kw)
        states = {r["state"] for r in seen}
        left = t0 + wait_s - clock()
        if "waiting" not in states or left <= 0:
            break
        sleep(min(poll, left))
    state = ("waited-out" if "waiting" in states else "none" if not states else
             states.pop() if len(states) == 1 else "part")
    return {"state": state, "t": utc_now(), "waited_s": int(clock() - t0), "runs": seen}


def net_line(net):
    """What the log and `og2 status` say of after_net's answer NET."""
    if not net["runs"]:
        return "og2: --after-net: no t2 run is live: the grind goes on with no net beside it"
    by = {}
    for r in net["runs"]:
        by.setdefault(r["state"], []).append(f"{r['family']} {r['run']}" if r["run"] else f"{r['family']} (pid {r['pid']})")
    said = [f"{what}: {', '.join(by[st])}" for st, what in (
        ("started", "first host job"), ("waiting", "no host job yet"),
        ("ended", "ended without a host job")) if st in by]
    return "og2: --after-net: the net's runs: " + ("waited it out; " if net["state"] == "waited-out" else "") + "; ".join(said)
