"""`og2 stop-test` (ottergrind2.md §17, criterion 5): a TERM to `og2 dispatch` in mid-run, measured.

A short S1 dispatch of its own (run RUNstop) on the grind hosts, from og2-wt as it is.  Once every host runs a
fuzz job, and SETTLE_S later, the dispatcher gets the TERM `og2 stop` sends.  Then, asked every POLL_S: when did
each host's last job end, and when the dispatcher?  All within LIMIT_S (3 min) or the test fails; a job is never
signalled from here.  After it, each host's residue() (`og2-host residue`): loop and dm devices, mounts,
processes, RAM dirs and what `janitor host plan` does not classify, each only where it names og2.

The verdict (runs/RUNstop/stop-test.json): ok, or `problems`, a line each: a host that never ran a job is one,
and so is a host that gave no answer: nothing is taken for clean that was not looked at.  The jobs' findings
are collected like a grind's.
"""

import glob
import json
import os
import signal
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor

from . import ram_root, short_host, utc_now
from . import remote as R

READY_S = 900                          # for every host to run a fuzz job (its build job first)
SETTLE_S = 60
LIMIT_S = 180                          # §17
GIVE_UP_S = 600                        # the dispatcher's own (dispatch.STOP_WAIT_S)
POLL_S = 5
LIVE = ("running", "waiting", "starting")
JANITOR = "~/backotter-work/testvm/janitor"
KINDS = ("loops", "dms", "mounts", "processes", "ram", "unclassified")


# --- on the host -------------------------------------------------------------------------------------

def _read(p):
    try:
        with open(p, "rb") as f:
            return f.read().decode(errors="replace").strip()
    except OSError:
        return ""


def _ours(proc):
    """This process and those above it (ssh's shell names og2-wt too)."""
    out, pid = set(), os.getpid()
    while pid > 1 and pid not in out:
        out.add(pid)
        tail = _read(os.path.join(proc, str(pid), "stat")).rpartition(")")[2].split()
        pid = int(tail[1]) if len(tail) > 1 else 0
    return out


def residue(proc="/proc", sysb="/sys/block", janitor=None, run=subprocess.run):
    """What of og2 is left on this host: {host, KINDS: [...], errors: [...]}.  Only looks."""
    out = {"host": short_host(), "errors": []}
    out["loops"] = [f"{f.split('/')[-3]} {_read(f)}" for f in sorted(glob.glob(f"{sysb}/loop*/loop/backing_file"))
                    if "og2" in _read(f)]
    out["dms"] = [_read(f) for f in sorted(glob.glob(f"{sysb}/dm-*/dm/name")) if "og2" in _read(f)]
    out["mounts"] = [" ".join(ln.split()[:3]) for ln in _read(os.path.join(proc, "mounts")).splitlines() if "og2" in ln]
    mine, marks = _ours(proc), ("og2-host", "/og2-wt/", "/bkoscratch/og2/", "/bko-ram/og2-")
    out["processes"] = []
    for d in sorted(glob.glob(os.path.join(proc, "[0-9]*"))):
        cmd = _read(os.path.join(d, "cmdline")).replace("\0", " ").strip()
        if any(m in cmd for m in marks) and int(os.path.basename(d)) not in mine:
            out["processes"].append(f"{os.path.basename(d)} {cmd[:160]}")
    out["ram"] = sorted(glob.glob(os.path.join(ram_root(), "og2-*")))
    out["unclassified"] = []
    argv = ["sudo", "-n", "python3", os.path.expanduser(janitor or JANITOR), "host", "plan", "--json"]
    try:
        r = run(argv, capture_output=True, text=True, timeout=600, stdin=subprocess.DEVNULL)
        out["unclassified"] = [p for p in json.loads(r.stdout)["unclassified"] if "og2" in p]
    except (OSError, subprocess.TimeoutExpired, ValueError, KeyError) as e:
        out["errors"].append(f"janitor host plan: {type(e).__name__} {str(e)[:200]}")
    return out


# --- on the controller -------------------------------------------------------------------------------

def _each(hosts, fn):
    with ThreadPoolExecutor(max(1, len(hosts))) as ex:
        return dict(zip(hosts, ex.map(fn, hosts)))


def ask_residue(rem, host):
    rc, out, err = rem.run(host, f"python3 {R.HOST_OG2} residue")
    try:
        if rc == 0:
            return json.loads(out)
    except ValueError:
        pass
    return {"host": host, "errors": [f"no answer: exit {rc} {(err or out).strip()[-200:]}"]}


def run(rem, hosts, name, launch, ready_s=READY_S, settle_s=SETTLE_S, limit_s=LIMIT_S, give_up_s=GIVE_UP_S,
        poll=POLL_S, clock=time.monotonic, sleep=time.sleep, say=print, slow=None, look=None):
    """The test: LAUNCH() -> the dispatcher's Popen (started here, so the one process this signals).
    LOOK: the hosts looked over afterwards (default HOSTS); SLOW: the Remote for it (a janitor plan can take minutes)."""
    res = {"run": name, "hosts": list(hosts), "started": utc_now(), "limit_s": limit_s, "problems": []}
    bad = res["problems"].append

    def jobs_of(h):
        p = rem.probe(h, name) or {}
        return None if p.get("error") else p.get("jobs") or []

    child, termed = launch(), False
    try:
        t0, ready = clock(), {}
        while len(ready) < len(hosts) and clock() - t0 < ready_s and child.poll() is None:
            for h, js in _each([h for h in hosts if h not in ready], jobs_of).items():
                if any(j["status"] == "running" and j.get("cls") != "build" for j in js or ()):
                    ready[h] = round(clock() - t0)
            if len(ready) < len(hosts):
                sleep(poll)
        res["ready_s"] = ready
        for h in hosts:
            if h not in ready:
                bad(f"{h}: no job ran there within {ready_s} s (is its lane 0, a t2 net being live?)")
        if child.poll() is not None:
            bad(f"the dispatcher ended by itself, exit {child.returncode}: no TERM was tried")
            return res
        if not ready:
            bad("no host ran a job: the TERM says nothing")
        else:
            sleep(settle_s)
        live = {h: sum(j["status"] in LIVE for j in js or ()) for h, js in _each(hosts, jobs_of).items()}
        res["live_at_term"], res["term_at"] = live, utc_now()
        say(f"og2 stop-test: TERM to dispatcher pid {child.pid}; live jobs {live}")
        child.send_signal(signal.SIGTERM)
        termed, t1, ended = True, clock(), {}
        while clock() - t1 < give_up_s and (len(ended) < len(hosts) or child.poll() is None):
            for h, js in _each([h for h in hosts if h not in ended], jobs_of).items():
                if js is not None and not any(j["status"] in LIVE for j in js):
                    ended[h] = round(clock() - t1)
            if child.poll() is not None and "dispatcher_s" not in res:
                res["dispatcher_s"] = round(clock() - t1)
            if len(ended) < len(hosts) or child.poll() is None:
                sleep(poll)
        res["ended_s"], res["dispatcher_exit"] = ended, child.poll()
        if child.poll() is not None:
            res.setdefault("dispatcher_s", round(clock() - t1))
        for h in hosts:
            if h not in ended:
                bad(f"{h}: jobs still live {give_up_s} s after the TERM, or no answer")
            elif ended[h] > limit_s:
                bad(f"{h}: its last job ended {ended[h]} s after the TERM (limit {limit_s})")
            for j in jobs_of(h) or ():
                if j["status"] == "dead":
                    bad(f"{h}: {j['job']} died without a result")
        if res["dispatcher_exit"] != 5:
            bad(f"the dispatcher's exit is {res['dispatcher_exit']}, not 5 (stopped)")
        elif res["dispatcher_s"] > limit_s:
            bad(f"the dispatcher ended {res['dispatcher_s']} s after the TERM (limit {limit_s})")
        res["residue"] = _each(list(look or hosts), lambda h: ask_residue(slow or rem, h))
        for h, r in res["residue"].items():
            for k in KINDS:
                for x in r.get(k) or ():
                    bad(f"{h}: left: {k}: {x}")
            for e in r.get("errors") or ():
                bad(f"{h}: {e}")
        return res
    finally:
        if not termed and child.poll() is None:
            child.send_signal(signal.SIGTERM)          # ours, and its jobs must not outlive this
            try:
                child.wait(give_up_s)
            except subprocess.TimeoutExpired:
                bad(f"the dispatcher (pid {child.pid}) is still live")
        res["ok"], res["finished"] = not res["problems"], utc_now()


def lines(res):
    end = res.get("ended_s") or {}
    out = [f"og2 stop-test {res['run']}: {'PASS' if res['ok'] else 'FAIL'}: "
           + (f"{sum((res.get('live_at_term') or {}).values())} live job(s) on {len(res.get('ready_s') or {})} of "
              f"{len(res['hosts'])} hosts at the TERM; ended after "
              + (" ".join(f"{h} {s} s" for h, s in end.items()) or "-")
              + f", the dispatcher {res.get('dispatcher_s', '-')} s (limit {res['limit_s']} s)" if "term_at" in res
              else "no TERM was tried")]
    if res.get("residue"):
        out.append(f"og2 stop-test: loop and dm devices, mounts, processes, RAM dirs and janitor plan looked at on "
                   f"{sum(not (r.get('errors')) for r in res['residue'].values())} of {len(res['residue'])} hosts")
    return out + [f"og2 stop-test: {p}" for p in res["problems"]]

