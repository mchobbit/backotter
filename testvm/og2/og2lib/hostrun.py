"""og2-host's side (ottergrind2.md §3, §5.1, §11): run one job, answer the probe, stop.

A job, as dispatch starts it on a host (from ~/backotter-work):

  sh -c 'echo $$ >KEEP/launcher.pid; WEAR_TAG=og2:RUN:JOB CMP_RESERVE_STOP=KEEP/stop \
         ./cmp-run.sh --reserve D M nice -n 19 python3 og2-wt/testvm/og2/og2-host run KEEP/job.json; \
         echo $? >KEEP/launcher.exit'

KEEP is /bkoscratch/og2/runs/RUN/JOB (kept: job.json, state.json, pids, result.json,
verdict.json, findings.jsonl, artifacts/), RAM /mnt/bko-ram/og2-RUN-JOB (the live work; a
PASS deletes it, otherwise its artifacts/ move to KEEP first).

run_job(): refuses a bad job JSON; ends at once (STOPPED) when RUN/stop or KEEP/stop is there;
then the wrapper and plant guard (guard.job_refusals, §4, §10) before the first call: a refused
job is HARNESS with reason "refused: ..." and runs nothing; then it starts the class's handler
as a child in a session of its own, records it in KEEP/pids ("PID proc"; a handler adds "PID
root" for a root child and "PID qmp SOCKET" for a guest), and
polls every POLL_S (30 s) for the stop files and its wall: on a stop, or past wall + 10 min, it
ends only the pids in KEEP/pids: fuzzers (proc) SIGINT, then SIGKILL after GRACE_S (30 s);
root children `sudo -n kill`; guests QMP quit.  The verdict: PASS (exit 0, no finding), FAIL
(raw findings in KEEP/findings.jsonl), HARNESS (another exit, a class not built yet, the
overrun; a fuzz job's exit 3 also when it had findings before: they are collected all the same),
STOPPED (a stop file).  Handlers come with their steps (jobs.BUILT): replay and
minimize (OG2-11a, og2lib/rm.py: KEEP/replay.jsonl, KEEP/minimized.jsonl) and og2's
test class `noop` (sleep; params: seconds, exit, finding, ignore_int; cmd: an argv run once with
{tree}, {keep}, {ram} and {tool:NAME} filled in, and crash_on_fail: its failing output is a crash
finding: og2's plant self-tests use it as a harness).

A handler's environment: OG2_JOB (KEEP/job.json, its tools map: call tools only by those absolute
paths, §4), OG2_KEEP, OG2_RAM, OG2_WALL_S, OG2_PARAMS, and OG2_TREE: the tree to build and run
from: og2-wt, or a patch plant's copy plant-NAME (the job's `wt`).
"""

import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import time

from . import (Og2Error, canonical, guard, host_root, jobs, pid_alive, ram_root, read_json, read_jsonl,
               short_host, utc_now, write_json, wt_dir)

POLL_S = float(os.environ.get("OG2_POLL_S") or 30)
GRACE_S = float(os.environ.get("OG2_GRACE_S") or 30)
T2_HOST_ROOT = os.environ.get("T2_HOST_ROOT") or "/bkoscratch/test2"
VERDICTS = ("PASS", "FAIL", "HARNESS", "STOPPED")


def keep_of(job):
    return jobs.keep_dir(host_root(), job["run"], job["job"])


def ram_of(job):
    return jobs.ram_dir(ram_root(), job["run"], job["job"])


def run_stop_path(run):
    return os.path.join(host_root(), "runs", run, "stop")


def stopped(job):
    return os.path.exists(run_stop_path(job["run"])) or os.path.exists(os.path.join(keep_of(job), "stop"))


# --- handlers -----------------------------------------------------------------------------

NOOP = r"""
import json, os, signal, sys, time
p = json.loads(os.environ["OG2_PARAMS"])
if p.get("ignore_int"):
    signal.signal(signal.SIGINT, signal.SIG_IGN)
if p.get("finding"):
    with open(os.path.join(os.environ["OG2_KEEP"], "findings.jsonl"), "a") as f:
        for r in (p["finding"] if isinstance(p["finding"], list) else [p["finding"]]):
            f.write(json.dumps(r) + "\n")
if p.get("cmd"):
    import subprocess
    tools = json.loads(os.environ.get("OG2_TOOLS") or "{}")
    def fill(x):
        for k, v in (("{tree}", "OG2_TREE"), ("{keep}", "OG2_KEEP"), ("{ram}", "OG2_RAM")):
            x = x.replace(k, os.environ[v])
        for k, v in tools.items():
            x = x.replace("{tool:" + k + "}", v)
        return x
    r = subprocess.run([fill(x) for x in p["cmd"]], capture_output=True, text=True)
    sys.stdout.write(r.stdout)
    sys.stdout.write(r.stderr)
    if r.returncode and p.get("crash_on_fail"):
        out = r.stdout + r.stderr
        with open(os.path.join(os.environ["OG2_KEEP"], "findings.jsonl"), "a") as f:
            f.write(json.dumps({"kind": "crash", "report": out[-20000:],
                                "summary": (out.strip().splitlines() or ["exit %d" % r.returncode])[0][:200]}) + "\n")
    elif r.returncode:
        sys.exit(r.returncode)
end = time.time() + float(p.get("seconds", 0))
while time.time() < end:
    time.sleep(0.05)
sys.exit(int(p.get("exit", 0)))
"""


S6_HANDLER = ("import sys; sys.path.insert(0, {og2!r}); from og2lib import s6; "
              "sys.exit(s6.handler_main({cls!r}))")
RM_HANDLER = ("import sys; sys.path.insert(0, {og2!r}); from og2lib import rm; "
              "sys.exit(rm.handler_main({cls!r}))")
PROP_HANDLER = ("import sys; sys.path.insert(0, {og2!r}); from og2lib import props; "   # OG2-5
                "sys.exit(props.handler_main())")
LAYOUT_HANDLER = ("import sys; sys.path.insert(0, {og2!r}); from og2lib import layouts; "   # OG2-9
                  "sys.exit(layouts.handler_main())")
FUZZ_HANDLER = ("import sys; sys.path.insert(0, {og2!r}); from og2lib import fuzz; "   # S1: og2lib/fuzz.py
                "sys.exit(fuzz.handler_main())")
S4A_HANDLER = ("import sys; sys.path.insert(0, {og2!r}); from og2lib import {mod}; "   # OG2-7
               "sys.exit({mod}.handler_main())")


def handler_argv(job):
    """(argv, None) for a built class, (None, why) for one built in a later step."""
    if job["cls"] == "noop":
        return [sys.executable, "-c", NOOP], None
    if job["cls"] in ("replay", "minimize"):            # OG2-11a: og2lib/rm.py
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        return [sys.executable, "-c", RM_HANDLER.format(og2=og2, cls=job["cls"])], None
    if job["cls"] in ("san", "mutants"):               # OG2-10: og2lib/s6.py
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        return [sys.executable, "-c", S6_HANDLER.format(og2=og2, cls=job["cls"])], None
    if job["cls"] == "layout" or (job["cls"] == "rescuer" and str(job.get("target") or "").startswith("layout.")):
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))   # OG2-9: og2lib/layouts.py (S5)
        return [sys.executable, "-c", LAYOUT_HANDLER.format(og2=og2)], None
    if job["cls"] == "prop":                            # OG2-5: og2lib/props.py (bb.*: parity.py)
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        return [sys.executable, "-c", PROP_HANDLER.format(og2=og2)], None
    if job["cls"] == "fuzz":                            # S1 (OG2-4's og2-fuzz): og2lib/fuzz.py
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        return [sys.executable, "-c", FUZZ_HANDLER.format(og2=og2)], None
    if job["cls"] == "build":                           # dispatch's first job on a host: og2lib/fuzz.py
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        return [sys.executable, "-c", FUZZ_HANDLER.format(og2=og2).replace("handler_main", "build_main")], None
    if job["cls"] in ("faultguest", "rescuer") and not str(job.get("target") or "").startswith("bb."):
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))   # OG2-7: S4a, P7 md/LVM, RMvm
        mod = "faultguest" if job["cls"] == "faultguest" else "loadkill"
        return [sys.executable, "-c", S4A_HANDLER.format(og2=og2, mod=mod)], None
    if job["cls"] == "fault" or (job["cls"] == "faultguest" and str(job.get("target") or "").startswith("bb.")):
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))   # OG2-8: S4b host faults, fault guest
        mod = "bbfault" if job["cls"] == "fault" else "bbguest"
        return [sys.executable, "-c", S4A_HANDLER.format(og2=og2, mod=mod)], None
    if job["cls"] == "guest":                           # OG2-6: S3 [bb], og2lib/guestrt.py
        og2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        return [sys.executable, "-c", S4A_HANDLER.format(og2=og2, mod="guestrt")], None
    return None, f"class {job['cls']} is built in {jobs.built_in(job['cls'])}; og2-host has no handler for it yet"


# --- pids and ending them -------------------------------------------------------------------

def read_pids(keep):
    out = []
    try:
        with open(os.path.join(keep, "pids"), encoding="utf-8") as f:
            for line in f:
                parts = line.split()
                if len(parts) >= 2 and parts[0].isdigit():
                    out.append((int(parts[0]), parts[1], parts[2] if len(parts) > 2 else None))
    except OSError:
        pass
    return out


def add_pid(keep, pid, kind="proc", arg=None):
    with open(os.path.join(keep, "pids"), "a", encoding="utf-8") as f:
        f.write(f"{pid} {kind}{' ' + arg if arg else ''}\n")


def qmp_quit(sock_path, timeout=10):
    """QMP: capabilities, then quit.  True when the monitor took it."""
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        s.settimeout(timeout)
        s.connect(sock_path)
        with s.makefile("rwb") as f:
            f.readline()                                   # the greeting
            for cmd in ({"execute": "qmp_capabilities"}, {"execute": "quit"}):
                f.write((json.dumps(cmd) + "\n").encode())
                f.flush()
                f.readline()
        return True
    except OSError:
        return False
    finally:
        s.close()


def _child_signals():
    """In the handler (before exec): SIGINT and SIGTERM back to their defaults.  A dispatcher started
    under nohup hands its children SIGINT ignored, and an ignored signal stays ignored across exec:
    a fuzzer would never see the stop's SIGINT."""
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    signal.signal(signal.SIGTERM, signal.SIG_DFL)


def _signal(pid, kind, sig):
    if kind == "root":
        subprocess.run(["sudo", "-n", "kill", f"-{sig.name[3:]}", str(pid)], capture_output=True)
        return
    try:
        os.killpg(pid, sig)          # the handler's own session (it leads it: start_new_session)
    except (ProcessLookupError, PermissionError):
        try:
            os.kill(pid, sig)
        except (ProcessLookupError, PermissionError):
            pass


def running(pid):
    """pid_alive, a zombie (exited, not reaped yet: our own child) counting as gone."""
    if not pid_alive(pid):
        return False
    try:
        with open(f"/proc/{int(pid)}/stat", encoding="utf-8", errors="replace") as f:
            return f.read().rsplit(")", 1)[-1].split()[0] != "Z"
    except (OSError, IndexError, ValueError):
        return True


def end_pids(keep, grace=None, sleep=time.sleep):
    """Ends only KEEP/pids' processes: guests by QMP quit, the rest SIGINT, then SIGKILL after GRACE."""
    grace = GRACE_S if grace is None else grace
    ps = read_pids(keep)
    for pid, kind, arg in ps:
        if kind == "qmp" and arg:
            qmp_quit(arg)
        elif running(pid):
            _signal(pid, kind, signal.SIGINT)
    end = time.time() + grace
    while time.time() < end and any(running(p) for p, k, _ in ps if k != "qmp"):
        sleep(0.1)
    for pid, kind, _ in ps:
        if running(pid):
            _signal(pid, kind, signal.SIGKILL)


# --- the job ---------------------------------------------------------------------------------

def _result(job, keep, verdict, rc, reason, start, ram, refused=None):
    n = len(read_jsonl(os.path.join(keep, "findings.jsonl")))
    end = time.time()
    res = {"job": job["job"], "run": job["run"], "cls": job["cls"], "source": job.get("source"),
           "target": job.get("target"), "host": short_host(), "verdict": verdict, "exit": rc, "reason": reason,
           "findings": n, "start": utc_now(start), "end": utc_now(end), "wall_s": int(end - start)}
    if job.get("plant"):
        res["plant"] = job["plant"]
    if refused:
        res["refused"] = refused
    write_json(os.path.join(keep, "result.json"), res)
    write_json(os.path.join(keep, "verdict.json"), {"case": job["job"], "verdict": verdict, "t": utc_now(end)})
    write_json(os.path.join(keep, "state.json"), {"status": "done", "pid": os.getpid(), "verdict": verdict,
                                                  "start": utc_now(start), "end": utc_now(end)})
    if os.path.isdir(ram):
        if verdict != "PASS" and os.path.isdir(os.path.join(ram, "artifacts")):
            shutil.move(os.path.join(ram, "artifacts"), os.path.join(keep, "artifacts"))
        shutil.rmtree(ram, ignore_errors=True)
    return res


def run_job(path, poll=None, now=time.time):
    """og2-host run JOB.json: the job's result (also KEEP/result.json)."""
    poll = POLL_S if poll is None else poll
    job = read_json(path)
    errs = jobs.validate(job)
    if errs:
        raise Og2Error(f"{path}: bad job: {'; '.join(errs[:5])}")
    if job.get("cls") not in jobs.CLASSES:
        raise Og2Error(f"{path}: class {job.get('cls')!r}")
    keep, ram = keep_of(job), ram_of(job)
    os.makedirs(keep, exist_ok=True)
    start = now()
    if not os.path.exists(os.path.join(keep, "job.json")):
        write_json(os.path.join(keep, "job.json"), job)
    if stopped(job):
        return _result(job, keep, "STOPPED", None, "a stop file was there before the job started", start, ram)
    refused = guard.job_refusals(job, keep, ram, default_tree=wt_dir())
    if refused:
        return _result(job, keep, "HARNESS", None, "refused: " + "; ".join(refused[:3]), start, ram, refused)
    argv, why = handler_argv(job)
    if argv is None:
        return _result(job, keep, "HARNESS", None, why, start, ram)
    os.makedirs(os.path.join(ram, "artifacts"), exist_ok=True)
    env = dict(os.environ, OG2_JOB=os.path.join(keep, "job.json"), OG2_KEEP=keep, OG2_RAM=ram,
               OG2_WALL_S=str(job["wall_s"]), OG2_PARAMS=canonical(job.get("params") or {}), TMPDIR=ram,
               OG2_TREE=job.get("wt") or wt_dir(), OG2_TOOLS=canonical(job.get("tools") or {}))
    with open(os.path.join(keep, "handler.log"), "ab") as log:
        p = subprocess.Popen(argv, cwd=ram, env=env, stdout=log, stderr=subprocess.STDOUT,
                             stdin=subprocess.DEVNULL, start_new_session=True, preexec_fn=_child_signals)
    add_pid(keep, p.pid, "proc")
    write_json(os.path.join(keep, "state.json"), {"status": "running", "pid": os.getpid(), "child": p.pid,
                                                  "start": utc_now(start)})
    limit = start + job["wall_s"] + jobs.OVERRUN_S
    verdict = reason = None
    while True:
        try:
            rc = p.wait(timeout=poll)
            break
        except subprocess.TimeoutExpired:
            pass
        if stopped(job):
            verdict, reason = "STOPPED", "a stop file"
        elif now() > limit:
            verdict, reason = "HARNESS", f"past its wall + {jobs.OVERRUN_S // 60} min"
        if verdict:
            end_pids(keep)
            try:
                rc = p.wait(timeout=GRACE_S + 5)
            except subprocess.TimeoutExpired:
                rc = None
            break
    if verdict is None:
        n = len(read_jsonl(os.path.join(keep, "findings.jsonl")))
        found = f"{n} raw finding{'s' if n != 1 else ''}"
        if rc == 3 and job["cls"] == "fuzz":           # fuzz.Harness: what it found before never hides it
            verdict, reason = "HARNESS", "handler exit 3" + (f"; {found} kept" if n else "")
        elif n:
            verdict, reason = "FAIL", found
        elif rc == 0:
            verdict = "PASS"
        else:
            verdict, reason = "HARNESS", f"handler exit {rc}"
    return _result(job, keep, verdict, rc, reason, start, ram)


# --- the probe and stop -----------------------------------------------------------------------

def job_status(keep):
    st = read_json(os.path.join(keep, "state.json")) or {}
    if st.get("status") == "done":
        return "done"
    if st.get("status") == "running":
        return "running" if pid_alive(st.get("pid")) else "dead"
    try:
        with open(os.path.join(keep, "launcher.exit")) as f:
            ex = f.read().strip()
        return "left" if ex == "75" else "dead"
    except OSError:
        pass
    try:
        with open(os.path.join(keep, "launcher.pid")) as f:
            lp = f.read().strip()
        return "waiting" if pid_alive(lp) else "dead"
    except OSError:
        return "dead"


def probe(run):
    """{host, run, stop, beacon, jobs: [{job, status, cls, reserve, slots, vm, verdict, wall_s (what it ran)}]}."""
    base = os.path.join(host_root(), "runs", run)
    out = []
    try:
        names = sorted(os.listdir(base))
    except OSError:
        names = []
    for n in names:
        keep = os.path.join(base, n)
        j = read_json(os.path.join(keep, "job.json"))
        if not isinstance(j, dict):
            continue
        res = read_json(os.path.join(keep, "result.json")) or {}
        out.append({"job": n, "status": job_status(keep), "cls": j.get("cls"), "reserve": j.get("reserve"),
                    "slots": j.get("slots"), "vm": j.get("vm"), "item": j.get("item"), "verdict": res.get("verdict"),
                    "wall_s": res.get("wall_s")})
    return {"host": short_host(), "run": run, "stop": os.path.exists(run_stop_path(run)),
            "beacon": os.path.exists(os.path.join(T2_HOST_ROOT, "batch-running.json")), "jobs": out}


def stop(run, job_ids=()):
    """Touch RUN/stop (no JOB: the whole run) and each job's KEEP/stop (so a waiting --reserve
    leaves by CMP_RESERVE_STOP, exit 75)."""
    base = os.path.join(host_root(), "runs", run)
    os.makedirs(base, exist_ok=True)
    touched = []
    if not job_ids:
        open(run_stop_path(run), "a").close()
        touched.append(run_stop_path(run))
        job_ids = [n for n in sorted(os.listdir(base)) if os.path.isdir(os.path.join(base, n))]
    for j in job_ids:
        d = os.path.join(base, j)
        if os.path.isdir(d):
            open(os.path.join(d, "stop"), "a").close()
            touched.append(os.path.join(d, "stop"))
    return touched
