"""When a BackShot2All run's queues (or its leftovers set) are finished: bs2 BackShot2All
wait RUN [--lo], which bs2all finish runs before the corpus.

A host is done when nothing of the run runs there and every line of its queue.txt has a
row (tier1/tier2.jsonl, or the queue's tierN-queue.jsonl HARNESS row).  Otherwise:
  - a host that doesn't answer (ssh by name, then by hosts.json's ip), or a host of the
    run (the manifest's) whose ROOT/runs/RUN isn't there (its disk not mounted after a
    reboot, say), is busy, for CAP seconds at most; then the wait stops (exit 3): its
    state is unknown, never "done";
  - nothing of the run runs and lines were never taken (a queue killed, as by a reboot):
    its queue is restarted, bs2-host queue RUN with the run's word (t2 batch's resume
    path), at most RESTARTS times; past that the wait stops (exit 3);
  - nothing runs, every line was taken but some have no row (killed while running), or
    RUN/stop stopped the queue: no queue can run them, so once every host is through
    the wait ends with exit 4 (ENDED), naming them ("ended, not done"), never "done".
The leftovers set (--lo: RUN-lo on its host, STEPS from the manifest) is done once
nothing of it runs and every step has a row, or a step (or its tier 0) didn't pass: the
set stops there.  Else it died (exit 5, DIED, its log's last lines named), never "done":
bs2all-20261128-101037-lo died on its first tier 0 step (PermissionError in a root-owned
RAM directory) and the wait said "the leftovers set: done" 30 s after its start.
Exit 0: done.  bs2all goes on to the corpus after 0 or 4 (the report says INCOMPLETE),
after nothing else: not after 3, nor after bs2's 1 for a usage or setup error (its
sys.exit(message): the wait never ran).  bs2all-20261128-101037 said "the queues: done" with cinqcent's 619 cases
unrun after its reboot, and skipped chopin for a poll while its 6 workers ran.

PROBE runs on a host (python3 -I - ROOT RUN) and prints one JSON line; decide() and
wait() are pure (bs2 passes in how to ask a host and restart its queue).
"""

import json
import re
import time

PROBE = r'''
import json, os, subprocess, sys
root, run = sys.argv[1], sys.argv[2]
rd = os.path.join(root, "runs", run)
# [b]s2-host: the pattern doesn't match this probe, or a shell that carries it.
pat = "[b]s2-host.*" + run.replace(".", "\\.")
try:
    alive = len(subprocess.run(["pgrep", "-f", pat], capture_output=True, text=True).stdout.split())
except OSError:
    alive = 0
boot = 0
try:
    with open("/proc/stat") as f:
        boot = next((int(l.split()[1]) for l in f if l.startswith("btime ")), 0)
except (OSError, ValueError):
    pass
def text(n):
    try:
        with open(os.path.join(rd, n)) as f:
            return f.read()
    except OSError:
        return None
lines = []
for l in (text("queue.txt") or "").splitlines():
    w = l.split()
    if len(w) >= 2 and w[0].isdigit():
        b = os.path.basename(w[1])
        lines.append((int(w[0]), b[:-5] if b.endswith(".case") else b))
nxt = (text("queue.next") or "").strip()
nxt = int(nxt) if nxt.isdigit() else 0
t = text("queue.taken")
try:
    taken = {int(x) for x in t.split()} if t is not None else set(range(nxt))
except ValueError:
    taken = set(range(nxt))   # (as bs2-host queue's take() reads it)
taken &= set(range(len(lines)))
rows = set()
for n in ("tier1.jsonl", "tier2.jsonl", "tier1-queue.jsonl", "tier2-queue.jsonl"):
    for l in (text(n) or "").splitlines():
        try:
            r = json.loads(l)
        except ValueError:
            continue
        if isinstance(r, dict):
            rows.add((r.get("tier"), r.get("case")))
unrowed = [lines[i][1] for i in sorted(taken) if lines[i] not in rows]
out = {"alive": alive, "boot": boot, "dir": os.path.isdir(rd), "stop": os.path.exists(os.path.join(rd, "stop")),
       "lines": len(lines), "taken": len(taken), "untaken": len(lines) - len(taken),
       "unrowed": len(unrowed), "unrowed_names": unrowed[:5]}
if run.endswith("-lo"):   # (the leftovers set: its steps' rows, its tier 0's (RUN-lo-t0), its log's end)
    def rows_of(p):
        out = []
        try:
            with open(p) as f:
                for l in f:
                    try:
                        r = json.loads(l)
                    except ValueError:
                        continue
                    if isinstance(r, dict):
                        out.append(r)
        except OSError:
            pass
        return out
    t0 = {}
    for r in rows_of(os.path.join(root, "runs", run + "-t0", "tier0.jsonl")):
        t0[r.get("case")] = r.get("verdict")   # (a case's last row)
    tail = []
    try:
        with open(os.path.join(root, "logs", run + ".log"), "rb") as f:
            f.seek(0, 2)
            f.seek(max(0, f.tell() - 4096))
            tail = [l[:240] for l in f.read().decode("utf-8", "replace").splitlines() if l.strip()][-3:]
    except OSError:
        pass
    lo = {}
    for r in rows_of(os.path.join(rd, "leftovers.jsonl")):
        if "id" in r:
            lo[r["id"]] = r.get("verdict")   # (a step's last row: a set started again appends, as allrun's lrows reads it)
    out.update(lo_rows=list(lo.values()),
               lo_t0_bad=sum(1 for v in t0.values() if v != "PASS"), log_tail=tail)
print(json.dumps(out))
'''

DIED = 5        # the leftovers set's wait when nothing of it runs, short of its steps, none failed
ENDED = 4       # the wait's exit when it ended with queued cases unrun (not 1: bs2's sys.exit(message))
CAP_S = 3600     # a host unanswered this long stops the wait (BS2_UNANSWERED_S)
RESTARTS = 2     # a host's queue restarted at most this often in one wait


def state_of(out):
    """PROBE's state (its last line's JSON), or None."""
    try:
        s = json.loads(out.strip().splitlines()[-1])
    except (ValueError, IndexError):
        return None
    return s if isinstance(s, dict) and "alive" in s else None


def run_start(run):
    """The epoch RUN (bs2all-YYYYMMDD-HHMMSS, the Mac's local time) started at, or None."""
    m = re.search(r"-(\d{8}-\d{6})$", run)
    if not m:
        return None
    try:
        return time.mktime(time.strptime(m.group(1), "%Y%m%d-%H%M%S"))
    except ValueError:
        return None


def decide(st, start=None, need_dir=False):
    """(kind, words) for a host's PROBE state: busy (its count of live processes), gone
    (NEED_DIR, a host of the run, and its run directory isn't there: unknown, not done),
    done, restart (its queue died with lines never taken) or unrun (nothing can run its
    unrowed lines: taken but rowless, or RUN/stop)."""
    if st.get("alive"):
        return "busy", str(st["alive"])
    if need_dir and not st.get("dir", True):
        return "gone", "its run directory isn't there (its disk not mounted?)"
    if not st.get("lines"):
        return "done", ""
    boot = st.get("boot") or 0
    rb = (f"; it rebooted at {time.strftime('%m-%d %H:%M', time.localtime(boot))}, after the run's start"
          if start and boot > start else "")
    if st.get("untaken") and not st.get("stop"):
        return "restart", f"its queue stopped at {st['taken']} of {st['lines']} with nothing of the run running{rb}"
    why = []
    if st.get("untaken"):
        why.append(f"{st['untaken']} never started (RUN/stop stopped its queue)")
    if st.get("unrowed"):
        names = st.get("unrowed_names") or []
        why.append(f"{st['unrowed']} started but wrote no row, and nothing of the run runs (killed{rb})"
                   + (f": {', '.join(names)}{' ...' if st['unrowed'] > len(names) else ''}" if names else ""))
    if why:
        return "unrun", f"{st.get('untaken', 0) + st.get('unrowed', 0)} queued cases unrun: " + "; ".join(why)
    return "done", ""


def decide_lo(st, steps):
    """("done", "") or ("died", words) for the leftovers set's host, nothing of it running:
    done when each of its STEPS has a row, or a step or a tier 0 step didn't pass (the set
    stops there; the report says how); else it died."""
    rows = st.get("lo_rows") or []
    if len(rows) >= steps or any(v != "PASS" for v in rows) or st.get("lo_t0_bad"):
        return "done", ""
    tail = st.get("log_tail") or []
    return "died", (f"the set ended with {len(rows)} of {steps} steps run, none failed, and nothing of it running"
                    + (f"; its log ends: {' | '.join(tail)}" if tail else "; its log is empty"))


def wait(hosts, ask, restart, start=None, poll=300, cap=CAP_S, restarts_max=RESTARTS, what="the queues",
         now=time.time, sleep=time.sleep, say=print, need=(), steps=0):
    """Poll HOSTS until they're through (module doc).  ASK(h): its PROBE state, or None when
    it didn't answer; RESTART(h): start its queue again, True when it started; NEED: the
    hosts whose run directory must be there (the manifest's: its gone is unknown).  Exit 0
    done, ENDED (4) ended with queued cases unrun, 3 stopped (a host unanswered CAP seconds, or a
    queue that died again after RESTARTS_MAX restarts); with STEPS (the leftovers set's),
    DIED (5) when it ended short of them (decide_lo())."""
    silent, restarts = {}, {}
    while True:
        busy, unrun, died = [], {}, {}
        for h in hosts:
            st = ask(h)
            kind, words = ("gone", None) if st is None else decide(st, start, h in need)
            if kind == "gone":   # (unanswered, or its run directory not there: unknown)
                t0 = silent.setdefault(h, now())
                gone = now() - t0
                why = words or "didn't answer (by name or ip)"
                if gone >= cap:
                    say(f"bs2: {h}: {why}, for {int(gone // 60)} min: {what} there are in an unknown state, so not "
                        "finished: stopping (once it answers, bs2all finish again; bs2all report for now)")
                    return 3
                say(f"bs2: {h}: {why}: counted as busy, stopping in {int((cap - gone) // 60)} min if it still is so")
                busy.append(f"{h} ?")
                continue
            silent.pop(h, None)
            if kind == "done" and steps:
                kind, words = decide_lo(st, steps)
            if kind == "died":
                died[h] = words
            elif kind == "busy":
                busy.append(f"{h} {words}")
            elif kind == "restart":
                n = restarts.get(h, 0)
                if n >= restarts_max:
                    say(f"bs2: {h}'s queue died: {st['untaken'] + st.get('unrowed', 0)} cases unrun ({words}; "
                        f"restarted {n} times already): stopping")
                    return 3
                restarts[h] = n + 1
                ok = restart(h)
                say(f"bs2: {h}: {words}: {'restarted' if ok else 'its restart failed'} "
                    f"({restarts[h]} of {restarts_max})")
                busy.append(f"{h} restarted")
            elif kind == "unrun":
                unrun[h] = (words, st.get("untaken", 0) + st.get("unrowed", 0))
        if busy:
            say(f"{time.strftime('%H:%M', time.localtime(now()))} {what} still running: {'; '.join(busy)}")
            sleep(poll)
            continue
        for h, (words, _) in unrun.items():
            say(f"bs2: {h}: {words}")
        when = time.strftime('%H:%M', time.localtime(now()))
        for h, words in died.items():
            say(f"bs2: {h}: {words}")
        if died:
            say(f"{when} {what}: died, not done (the report counts its steps without a row INCOMPLETE)")
            return DIED
        if unrun:
            say(f"{when} {what}: ended, not done: {sum(n for _, n in unrun.values())} queued cases unrun on "
                f"{', '.join(unrun)} (the report counts them INCOMPLETE)")
            return ENDED
        say(f"{when} {what}: done")
        return 0
