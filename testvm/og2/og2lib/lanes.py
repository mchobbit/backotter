"""The grind lanes (ottergrind2.md §7.1).

cmp-run.sh holds a reservation for a job's whole run and never pre-empts, so
og2 keeps to lanes: `og2 dispatch` counts its own live jobs per host and starts
none past the host's lane.  A lane is narrow while the net is live (a t2 family
lock of this controller held, or a batch beacon naming the host) and wide while
it is idle.  A lane is (slots, D, M): cores and the sums of its jobs' --reserve
D and M (GiB); a job fits when all three hold, and when the host does the job's
class (CAPS) and the narrow lane's own rules allow it:

  chopin    narrow: host jobs only (no guests at peak: for its cooler, faulty until 2026-11-20)
  cinqcent  narrow: one VM job, or host jobs
  fault guests: idle lanes and cinqcent's narrow lane, never chopin's narrow lane
  bigfoot: no lane at all (the controller); choubox, out of the farm, is in no table here

LANES and CAPS can be replaced from the workflow's `lanes` arg (a JSON file of
the same shape: {host: {"narrow": [S, D, M], "wide": [S, D, M], "does": [...]}}).
"""

import glob
import json
import os

from . import Og2Error, jobs, pid_alive, read_json

EPS = 1e-6
NARROW, WIDE = "narrow", "wide"

LANES = {
    "chopin":   {NARROW: (2, 3.5, 5.0), WIDE: (8, 16.0, 20.0)},
    "cinqcent": {NARROW: (2, 5.0, 5.0), WIDE: (8, 16.0, 20.0)},
    "copland":  {NARROW: (0, 0.0, 0.0), WIDE: (4, 8.0, 12.0)},
    "czerny":   {NARROW: (0, 0.0, 0.0), WIDE: (4, 8.0, 12.0)},
    "clementi": {NARROW: (0, 0.0, 0.0), WIDE: (4, 8.0, 12.0)},
    "cage":     {NARROW: (0, 0.0, 0.0), WIDE: (4, 8.0, 11.0)},
    "bigfoot":  {NARROW: (0, 0.0, 0.0), WIDE: (0, 0.0, 0.0)},
}
_COMMON = ("minimize", "replay", "build", "noop")
CAPS = {
    "chopin": ("fuzz", "san", "mutants", "prop") + _COMMON,
    "cinqcent": ("fuzz", "san", "prop", "fault", "faultguest", "rescuer", "layout", "guest") + _COMMON,
    "copland": ("fuzz", "prop", "guest", "fault", "faultguest", "rescuer", "layout", "mutants") + _COMMON,
    "czerny": ("fuzz", "prop", "guest", "fault", "faultguest", "rescuer", "layout", "mutants") + _COMMON,
    "clementi": ("fuzz", "prop", "guest", "fault", "faultguest", "rescuer", "layout", "mutants") + _COMMON,
    "cage": ("fuzz", "prop", "guest", "fault", "faultguest", "rescuer", "layout", "mutants") + _COMMON,
    "bigfoot": (),
}
# Unit tags a host refuses: chopin runs S2's host properties, not the [bb] P8/P9 (cinqcent's and
# the small hosts'); san (Miri, TSan) needs chopin or cinqcent (decision 2), which CAPS says.
REFUSE_TAGS = {"chopin": ("bb",)}
GRIND_HOSTS = ("chopin", "cinqcent", "copland", "cage", "czerny", "clementi")   # §8.6 grind_hosts


class Table:
    """Lanes and capabilities, the built-in ones or a `lanes` JSON's."""

    def __init__(self, lanes=None, caps=None, refuse=None):
        self.lanes = {h: {k: tuple(v) for k, v in d.items()} for h, d in (lanes or LANES).items()}
        self.caps = {h: tuple(v) for h, v in (caps or CAPS).items()}
        self.refuse = {h: tuple(v) for h, v in (refuse if refuse is not None else REFUSE_TAGS).items()}

    @classmethod
    def load(cls, path):
        try:
            with open(path, encoding="utf-8") as f:
                d = json.load(f)
        except (OSError, ValueError) as e:
            raise Og2Error(f"lanes {path}: {e}")
        lanes = {h: {NARROW: tuple(v[NARROW]), WIDE: tuple(v[WIDE])} for h, v in d.items()}
        caps = {h: tuple(v.get("does", CAPS.get(h, ()))) for h, v in d.items()}
        refuse = {h: tuple(v.get("refuse", REFUSE_TAGS.get(h, ()))) for h, v in d.items()}
        return cls(lanes, caps, refuse)

    def lane(self, host, live):
        """(slots, D, M) of HOST's lane with the net live (narrow) or idle (wide); none: zeros."""
        d = self.lanes.get(host)
        if not d:
            return (0, 0.0, 0.0)
        return tuple(d[NARROW if live else WIDE])

    def does(self, host, u):
        if u["cls"] not in self.caps.get(host, ()):
            return False
        return not set(u.get("tags") or ()) & set(self.refuse.get(host, ()))


def used(live_jobs):
    """(slots, D, M) the jobs LIVE_JOBS (job JSONs or units with reserve) hold."""
    s, d, m = 0, 0.0, 0.0
    for j in live_jobs:
        r = j.get("reserve") or jobs.reserve_of(j)
        s += int(j.get("slots") or jobs.slots_of(j))
        d += float(r[0])
        m += float(r[1])
    return s, d, m


def fits(table, host, live, live_jobs, u):
    """(True, None) when unit U fits HOST's lane beside LIVE_JOBS, else (False, why)."""
    if not table.does(host, u):
        return False, f"{host} does not run {u['cls']}" + (f" ({'/'.join(u.get('tags') or ())})" if u.get("tags") else "")
    ls, ld, lm = table.lane(host, live)
    if ls <= 0:
        return False, f"{host}'s {'narrow' if live else 'wide'} lane is 0"
    vm = jobs.is_vm(u)
    if live and vm:
        if host == "chopin":
            return False, "chopin's narrow lane: host jobs only"
        if any(j.get("vm") or (j.get("cls") in jobs.CLASSES and jobs.is_vm(j)) for j in live_jobs):
            return False, f"{host}'s narrow lane holds one VM job"
    if u["cls"] == "faultguest" and live and host != "cinqcent":
        return False, "fault guests run in idle lanes and cinqcent's narrow lane"
    s, d, m = used(live_jobs)
    rd, rm = jobs.reserve_of(u)
    rs = jobs.slots_of(u)
    if s + rs > ls:
        return False, f"{host}: slots {s}+{rs} over {ls}"
    if d + rd > ld + EPS:
        return False, f"{host}: D {d:g}+{rd:g} over {ld:g}"
    if m + rm > lm + EPS:
        return False, f"{host}: M {m:g}+{rm:g} over {lm:g}"
    return True, None


def room_left(table, host, live, live_jobs):
    ls, ld, lm = table.lane(host, live)
    s, d, m = used(live_jobs)
    return ls - s, ld - d, lm - m


# --- the net's state ----------------------------------------------------------------------

def live_family_locks(mac_root, alive=pid_alive):
    """The t2 runs holding a family lock on this controller: [{family, run, pid}] from
    MAC_ROOT/runs/.lock-FAMILY.json (exclusive) and .lock-FAMILY.d/pid-*.json (shared), whose pid
    lives (t2lib/run.py FamilyLock).  og2's own lock lives elsewhere (OG2_ROOT/.lock-dispatch.json)."""
    out = []
    rd = os.path.join(mac_root, "runs")
    for p in sorted(glob.glob(os.path.join(rd, ".lock-*.json")) + glob.glob(os.path.join(rd, ".lock-*.d", "pid-*.json"))):
        j = read_json(p)
        if not isinstance(j, dict) or not alive(j.get("pid")):
            continue
        name = os.path.basename(os.path.dirname(p)) if os.path.basename(p).startswith("pid-") else os.path.basename(p)
        fam = name[len(".lock-"):].rsplit(".", 1)[0]   # .lock-FAMILY.json, .lock-FAMILY.d
        if fam == "og2":
            continue
        out.append({"family": fam, "run": j.get("run"), "pid": j.get("pid")})
    return out


def controller_beacon(mac_root, alive=pid_alive):
    """The live batch beacon of this controller (MAC_ROOT/batches/.running), or None."""
    b = read_json(os.path.join(mac_root, "batches", ".running"))
    if not isinstance(b, dict) or not alive(b.get("pid")):
        return None
    return b


def beacon_hosts(b):
    if not b:
        return set()
    hs = set(b.get("hosts") or ())
    for r in b.get("running") or ():
        hs.update(r.get("hosts") or ())
    return hs


def net_state(hosts, mac_root, probes=None, alive=pid_alive):
    """{host: True (net live: narrow lane) | False (idle: wide)}.  Live everywhere while a family
    lock of this controller is held; per host where this controller's beacon names it, or its probe
    (og2-host probe) saw HOST_ROOT/batch-running.json (another controller's batch)."""
    locks = live_family_locks(mac_root, alive)
    bh = beacon_hosts(controller_beacon(mac_root, alive))
    out = {}
    for h in hosts:
        p = (probes or {}).get(h) or {}
        out[h] = bool(locks) or h in bh or bool(p.get("beacon"))
    return out


def _host_job(mac_root, run):
    """True when t2 run RUN has handed out its first host job: its run dir holds a cells-HOST.json
    (run.py writes them as the hosts' jobs start, R1 step 6), or, for a composite (t2b-S, t2w-S),
    one of its children's does (t2g-S, t2h-S, ...).  The signal is the nearest the tree gives;
    OG2-14's smoke checks it against the hosts' cmp-run.sh lines."""
    if not run:
        return False
    d = "t2?" + glob.escape(run[3:]) if run.startswith(("t2b-", "t2w-")) else glob.escape(run)
    return bool(glob.glob(os.path.join(glob.escape(mac_root), "runs", d, "cells-*.json")))


def net_runs(mac_root, seen=(), alive=pid_alive):
    """The t2 runs of this controller, one per process: the live ones and those of SEEN (an earlier
    call's answer): [{family, run, pid, state}].  state: "started" (it has, or had, a host job),
    "waiting" (live, none yet) or "ended" (gone without one: refused in t2's preflight, nothing due,
    stopped).  run is None until t2 has named it (its lock says "pending").  A run that ended before
    any call saw it is in no answer: an empty list says only that none is live."""
    out = {r["pid"]: dict(r, live=False) for r in seen}
    for lk in live_family_locks(mac_root, alive):
        if not lk.get("run"):
            continue
        run = None if lk["run"] == "pending" else lk["run"]
        r = out.setdefault(lk["pid"], {"family": lk["family"], "run": None, "pid": lk["pid"]})
        r["live"] = True
        r["run"] = run or r["run"]
        if len(lk["family"]) < len(r["family"]):          # holt, not its .lock-holt-bin-ID
            r["family"] = lk["family"]
    for r in out.values():
        live = r.pop("live")
        r["state"] = "started" if _host_job(mac_root, r["run"]) else "waiting" if live else "ended"
    return [out[p] for p in sorted(out)]


# --- placement ----------------------------------------------------------------------------

def place(table, hosts, net, live_by_host, u, prefer=None):
    """The host for unit U among HOSTS (in PREFER's order when given, e.g. pick-host's ranking),
    else the one with the most slots then D room left; (host, None) or (None, [reasons])."""
    why, ok = [], []
    for h in hosts:
        f, w = fits(table, h, net.get(h, False), live_by_host.get(h, []), u)
        if f:
            ok.append(h)
        else:
            why.append(w)
    if not ok:
        return None, why
    if prefer:
        for h in prefer:
            if h in ok:
                return h, None
        return None, why + [f"pick-host preferred none of {', '.join(ok)}"]
    order = list(hosts)
    ok.sort(key=lambda h: (-room_left(table, h, net.get(h, False), live_by_host.get(h, []))[0],
                           -room_left(table, h, net.get(h, False), live_by_host.get(h, []))[1], order.index(h)))
    return ok[0], None


def farm_slots(table, hosts, live):
    return sum(table.lane(h, live)[0] for h in hosts)
