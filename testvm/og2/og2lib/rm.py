"""`og2 replay`, the sweep replay, and the replay and minimize host jobs (ottergrind2.md §5.3, §5.4,
§5.6, §8.3), for S1's kinds (OG2-11a): a fuzz target's crash or oracle finding, its fixture,
its holt or rescue regression test (pub or a module's).

Replaying a SIG (the controller, `og2 replay`): its regress record (findings/SIG/regress.json)
names a fixture (run through og2-replay) and maybe a test (cargo test --exact); with none yet,
its input (findings/SIG/min/, else input/) through og2-replay.  Each in TREE (the checkout by
default), built by og2lib/local.py (an overlaid copy, target dirs outside the tree).  A SIG
passes when every check passes; "error" when a check could not run (a build failure).
A SIG that only a fuzz build shows (regress.fuzz_only: ASan's, a leak, an OOM, a timeout, or one
the stable build passed on the head) is run in that build (`og2-fuzz rerun`) where the nightly
is, else "skip": a stable pass never closes it.  The sweep then leaves it to the next window's
replay job, whose pass marks it fixed.
  --sig SIG...       those SIGs
  --open             the open ones (open, regressed, flaky, unminimized, user-item)
  --all              every replayable SIG but the quiet ones (known, fork-reported): the freeze
  --file FILE        only SIGs whose CK file is FILE or whose stack passes through FILE
  --fixed-seen RUN   dedup's fixed-seen SIGs of RUN: fails -> regressed, passes -> SIG.2 (§5.2)
A fixed SIG that fails is marked `regressed`.  The sweep (§5.6) is `--open --file FILE` after a
bundle's commit: every open SIG on FILE (and the bundle's own) is replayed, and each that passes
is marked `fixed` (fixed_by `sweep`, or `bundle cN-B` for the bundle's own, with the commit);
the bundle is then done (bundle.py).  Only SIGs whose replay passes are marked.

Host jobs (og2-host, from og2-wt, which holds the overlay and the committed regress files):
  replay     every fixture under holt/ and rescue/tests/fixtures/og2/ (one og2-replay process
             each), holt's and rescue's og2_regress tests (--test og2_regress, and --lib
             og2_regress: the modules'), and in the fuzz build the inputs staged in
             og2-wt/og2-work/replay/SIG/ (kind fuzz: the fuzz_only SIGs a sweep left to it, and the
             fixed ones); KEEP/replay.jsonl, one row a check ({sig, kind, name,
             result}).  The job PASSes when everything ran; results are not findings: `og2
             collect` folds them (a fixed SIG failing is regressed).
  minimize   params {"sigs": [...]}: each SIG's input from og2-wt/og2-work/minimize/SIG/ (staged by
             dispatch) replayed 3 times; none fails with the SIG: flaky, no tmin (or fixed since, when
             the job's tree is a later commit than the finding's: absorb()).  Else `fuzz/og2-fuzz tmin
             TARGET INPUT CAP` (cargo fuzz tmin on nightly, 20 min cap, §5.3), and the smaller input
             replayed 3 times: 3/3 with the same SIG minimized; a tmin that fails or loses the SIG:
             the raw input's 3/3 unminimized (the fixer starts from the raw case), fewer flaky.  Each
             SIG's row is written at once: a job that is stopped keeps those it has.  Replayed in the
             fuzz build, where the finding was made: the stable one has no ASan, no OOM or time
             limit, and an older standard library with other panic messages, so another SIG or none.
             What stable makes of it is only noted (`stable`: pass or fail; null: not run).
             KEEP/minimized.jsonl and KEEP/artifacts/min/SIG.bin.

The minimize window (`og2 minimize CYCLE --run RUN`, runs RUNm1, RUNm2): right after a grind's dedup and
before `og2 bundle`, a short dispatch of minimize jobs alone, a SIG a job, on the grind's own og2-wt (the
commit that found them, its warm builds); it ends with its last job.  So a cycle's fixers start from its
minimized inputs, in a smoke's one cycle too; what a window leaves is taken by the next one, or by the next
cycle's window, which opens with minimize jobs.  verdicts() is what the store then says of each finding
(`og2 findings`).
"""

import json
import os
import re
import shutil
import subprocess
import sys
import time

from . import (Og2Error, append_jsonl, findings, host_root, read_json, read_jsonl, utc_now, write_json)
from . import local as LC
from . import regress as RG
from . import sig as SIG
from . import wt as WT

OPEN = findings.OPEN
TMIN_CAP_S = 1200            # §5.3: cargo fuzz tmin, 20 min
REPLAYS = 3                  # §5.3: every minimized case is replayed 3 times
WORK_DIR = "og2-work"        # in og2-wt: what the controller staged for its host jobs
ROOM_S = 300                 # kept of the job's time after a tmin, for its replays (a timeout's: 30 s each)
MIN_ATTEMPTS = 2             # a SIG queued this many windows with no result: unminimized


# --- choosing ------------------------------------------------------------------------------------

def touches(rec, file):
    """True when REC's CK file is FILE or its stack passes through FILE."""
    _, f = findings.ck_of(rec)
    return f == file or file in SIG.frame_files(rec.get("fields") or {})


def select(root=None, sigs=(), open_=False, all_=False, file=None):
    recs = findings.state(root)
    if sigs:
        miss = [s for s in sigs if s not in recs]
        if miss:
            raise Og2Error(f"no finding {', '.join(miss)}")
        out = [recs[s] for s in sigs]
    elif open_:
        out = [r for r in recs.values() if r["status"] in OPEN]
    elif all_:
        out = [r for r in recs.values() if r["status"] not in findings.QUIET]
    else:
        raise Og2Error("og2 replay: --sig SIG, --open, --all or --fixed-seen RUN")
    if file:
        out = [r for r in out if touches(r, file)]
    return sorted(out, key=lambda r: r["sig"])


def recipe(rec, root=None):
    """How SIG replays: {crate, target, fixture (tree-relative) | input (absolute), test}, or None
    (not an S1 kind: OG2-11b's)."""
    s = rec["sig"]
    r = RG.record(s, root)
    if r and not r.get("case"):                    # a property or [bb] case (OG2-5): props.replay_one
        return {"crate": r["crate"], "target": r["target"], "fixture": r["fixture"], "input": r.get("input"),
                "test": r.get("test")}
    if rec.get("kind") not in RG.S1_KINDS or rec.get("fork"):
        return None
    crate, target = RG.target_of(rec)
    inp = RG.input_of(s, root)
    if not (crate and inp):
        return None
    return {"crate": crate, "target": target, "fixture": None, "input": inp, "test": None}


# --- replaying -----------------------------------------------------------------------------------

def _combine(*rs):
    rs = [r for r in rs if r]
    if "error" in rs:
        return "error"
    return "fail" if "fail" in rs else "pass"


def replay(recs, tree, root=None, runner=None, binp=None):
    """{SIG: {result, fixture, test, tail}} for RECS replayed in TREE."""
    runner = runner or LC.Runner()
    out = {}
    plans = {r["sig"]: recipe(r, root) for r in recs}
    fuzz = {r["sig"] for r in recs if plans[r["sig"]] and RG.fuzz_only(r, root)}
    if binp is None and any(p for s, p in plans.items() if s not in fuzz):
        binp, _ = LC.replay_bin(tree, runner)
    from . import fuzz as FZ
    ftree = LC.copy_of(tree, runner) if fuzz and not FZ.lacks(tree) else tree     # one copy, so one build
    for s, p in plans.items():
        if not p:                                  # OG2-6: S3 [bb] fork SIGs (before props: bb.*)
            from . import guestrt
            r = guestrt.replay_one(next(r for r in recs if r["sig"] == s), tree, runner, root)
            if r is not None:
                out[s] = r
                continue
        if not p:                                  # OG2-5/11b: property host and [bb] fork SIGs, their cases
            from . import props
            r = props.replay_one(next(r for r in recs if r["sig"] == s), tree, runner, root)
            if r is not None:
                out[s] = r
                continue
        if not p:                                  # OG2-8: S4b fork SIGs, their cases
            from . import bbfault
            r = bbfault.replay_one(next(r for r in recs if r["sig"] == s), tree, runner, root)
            if r is not None:
                out[s] = r
                continue
        if not p:
            from . import layouts                  # OG2-9: S5's layout and crash SIGs, their cases
            r = layouts.replay_one(next(r for r in recs if r["sig"] == s), tree, runner, root)
            if r is not None:
                out[s] = r
                continue
        if not p:
            from . import faultcase                # OG2-7: fault-guest and rescuer SIGs (their VM replays)
            r = faultcase.replay_one(next(r for r in recs if r["sig"] == s), tree, runner, root)
            if r is not None:
                out[s] = r
                continue
        if not p:
            from . import s6                       # OG2-10: ub and weak-test SIGs under their tools
            out[s] = s6.replay_one(next(r for r in recs if r["sig"] == s), tree, runner) or \
                {"result": "skip", "why": "not an S1 kind with a target and an input (OG2-11b)"}
            continue
        path = os.path.join(tree, p["fixture"]) if p.get("fixture") else None
        if not (path and os.path.isfile(path)):
            path = p.get("input")
        if not (path and os.path.isfile(path)):
            out[s] = {"result": "error", "why": f"no fixture {p.get('fixture')} in {tree} and no input"}
            continue
        if s in fuzz:
            r1, o1 = RG.in_fuzz_build(ftree, p["target"], path, runner)
            if r1 == "skip":
                out[s] = {"result": "skip", "needs": "fuzz", "why": o1}
                continue
        else:
            r1, o1 = LC.run_input(binp, p["target"], path, runner)
        r2, o2 = (None, "")
        if p.get("test"):
            r2, o2 = LC.cargo_test(tree, p["crate"], p["test"]["where"], p["test"]["name"], runner)
        res = _combine(r1, r2)
        out[s] = {"result": res, "fixture": r1, "test": r2,
                  "tail": LC.tail(o2 if r2 in ("fail", "error") else o1, 20) if res != "pass" else ""}
    return out


def fold(results, root=None, mark_fixed=(), commit=None, bundle=None, bundle_sigs=()):
    """Status events for RESULTS: a fixed SIG failing -> regressed; a SIG in MARK_FIXED whose
    replay passes -> fixed.  (closed, regressed)."""
    recs = findings.state(root)
    events, closed, regressed = [], [], []
    for s, r in sorted(results.items()):
        st = recs.get(s, {}).get("status")
        if r["result"] == "fail" and st == "fixed":
            events.append(findings.status_event(s, "regressed", "its replay fails on the head"))
            regressed.append(s)
        elif r["result"] == "pass" and s in mark_fixed and st in OPEN:
            by = f"bundle {bundle}" if bundle and s in bundle_sigs else "sweep"
            events.append(findings.status_event(s, "fixed", f"replay passes ({by})", commit, fixed_by=by,
                                                bundle=bundle))
            closed.append(s)
    findings.add(events, root)
    return closed, regressed


def head_of(tree):
    r = subprocess.run(["git", "-C", tree, "rev-parse", "HEAD"], capture_output=True, text=True)
    return r.stdout.strip() if r.returncode == 0 else None


def sweep(file, tree=None, root=None, runner=None, commit=None, bundle=None, binp=None):
    """The sweep replay after a bundle's commit (§5.6): {file, commit, bundle, closed, still_open,
    results}."""
    from . import bundle as BU
    tree = os.path.abspath(tree or WT.REPO)
    commit = commit or head_of(tree)
    own = []
    if bundle:
        b = BU.get(bundle, root)
        if not b:
            raise Og2Error(f"no bundle {bundle}")
        own = list(b["sigs"])
    recs = select(root, open_=True, file=file)
    allrecs = findings.state(root)
    have = {r["sig"] for r in recs}
    recs += [allrecs[s] for s in own if s not in have and s in allrecs and allrecs[s]["status"] in OPEN]
    results = replay(recs, tree, root, runner, binp)
    closed, _ = fold(results, root, mark_fixed={r["sig"] for r in recs}, commit=commit, bundle=bundle,
                     bundle_sigs=own)
    if bundle:
        BU.mark_done(bundle, commit, closed, root)
    from . import faultcase                        # OG2-7: VM SIGs close when their VM replay passes
    pending = sorted(s for s, r in results.items() if (r.get("vm") or r.get("needs")) and r["result"] == "skip")
    faultcase.mark_pending(pending, commit, bundle, root)
    return {"file": file, "commit": commit, "bundle": bundle, "closed": closed, "pending": pending,
            "still_open": sorted(s for s in results if s not in closed and results[s]["result"] != "skip"),
            "results": {s: r["result"] for s, r in results.items()}}


def fixed_seen(run, tree=None, root=None, runner=None, binp=None):
    """dedup's fixed-seen SIGs of RUN replayed on the head: {SIG: the SIG it is now under}."""
    from . import collect as C, dedup as D
    tsv = os.path.join(C.run_dir(run, root), "findings.tsv")
    sigs = []
    try:
        with open(tsv, encoding="utf-8") as f:
            head = f.readline().rstrip("\n").split("\t")
            for line in f:
                row = dict(zip(head, line.rstrip("\n").split("\t")))
                if row.get("verdict") == "fixed-seen":
                    sigs.append(row["sig"])
    except OSError:
        raise Og2Error(f"no {tsv} (og2 dedup {run} first)")
    tree = os.path.abspath(tree or WT.REPO)
    res = replay(select(root, sigs=sigs), tree, root, runner, binp) if sigs else {}
    out = {}
    for s, r in res.items():
        if r["result"] in ("pass", "fail"):
            out[s] = D.resolve_fixed(s, r["result"] == "fail", root)
        elif r.get("needs"):                       # seen again, and nothing here can say it is gone: open
            out[s] = D.resolve_fixed(s, True, root)
    return out


# --- the minimize queue, staged into og2-wt, and dispatch's work hook --------------------------

def queue_path(root=None):
    from . import og2_root
    return os.path.join(root or og2_root(), "minimize.json")


def minimizable(rec, root=None):
    """An S1 crash or oracle SIG, open or regressed (or the user's: §17 wants its verdict too), with an input and
    no minimize result yet."""
    if rec.get("kind") not in RG.S1_KINDS or rec.get("fork") or rec.get("plant"):
        return False
    if rec["status"] not in ("open", "regressed", "user-item"):
        return False
    d = findings.sig_dir(rec["sig"], root)
    return (RG.target_of(rec)[0] is not None and not os.path.exists(os.path.join(d, "min.json"))
            and os.path.isdir(os.path.join(d, "input")) and bool(os.listdir(os.path.join(d, "input"))))


def queue(root=None):
    """The SIGs waiting for a minimize job, oldest first; a SIG queued MIN_ATTEMPTS windows with
    no result is marked unminimized and leaves the queue (the fixer starts from the raw case)."""
    q = read_json(queue_path(root)) or {}
    recs = findings.state(root)
    out, events = [], []
    for r in sorted(recs.values(), key=lambda r: (r.get("first") or "", r["sig"])):
        if not minimizable(r, root):
            continue
        if q.get(r["sig"], {}).get("attempts", 0) >= MIN_ATTEMPTS:
            if r["status"] != "user-item":                     # (that one stays the user's)
                events.append(findings.status_event(r["sig"], "unminimized",
                                                    f"no minimize result after {MIN_ATTEMPTS} windows"))
            continue
        out.append(r["sig"])
    findings.add(events, root)
    return out


def stage(wt, root=None):
    """The queue's inputs into og2-wt/og2-work/minimize/SIG/ (meta.json, input.bin), pushed to the
    hosts with og2-wt; [SIGs staged]."""
    base = os.path.join(wt, WORK_DIR, "minimize")
    shutil.rmtree(base, ignore_errors=True)
    recs = findings.state(root)
    staged = []
    for s in queue(root):
        rec = recs[s]
        crate, target = RG.target_of(rec)
        inp = RG.input_of(s, root)
        if not inp:
            continue
        d = os.path.join(base, s)
        os.makedirs(d, exist_ok=True)
        shutil.copyfile(inp, os.path.join(d, "input.bin"))
        write_json(os.path.join(d, "meta.json"), {"sig": s, "crate": crate, "target": target, "kind": rec.get("kind"),
                                                  "class": (rec.get("fields") or {}).get("class")})
        staged.append(s)
    stage_fuzz(wt, recs, root)
    from . import faultcase                        # OG2-7: RMvm's VM cases (the freeze's: all of them)
    faultcase.stage_vm(wt, root)
    return staged


def stage_fuzz(wt, recs, root=None):
    """The inputs the window's replay job runs in the fuzz build, into og2-wt/og2-work/replay/SIG/: the fuzz_only
    SIGs that wait for it (a sweep's) or are fixed; [SIGs]."""
    base = os.path.join(wt, WORK_DIR, "replay")
    shutil.rmtree(base, ignore_errors=True)
    out = []
    for s, rec in sorted(recs.items()):
        if rec["status"] != "fixed" and not (rec["status"] in OPEN and os.path.exists(
                os.path.join(findings.sig_dir(s, root), "vm-pending.json"))):
            continue
        p = None if rec.get("plant") else recipe(rec, root)
        inp = RG.input_of(s, root) if p and RG.fuzz_only(rec, root) else None
        if inp:
            os.makedirs(os.path.join(base, s), exist_ok=True)
            shutil.copyfile(inp, os.path.join(base, s, "input.bin"))
            write_json(os.path.join(base, s, "meta.json"), {"sig": s, "crate": p["crate"], "target": p["target"],
                                                            "times": REPLAYS if rec["status"] == "flaky" else 1})
            out.append(s)
    return out


class WorkHook:
    """dispatch.Planner's `work`: a unit's params, or None (no work: the unit is not started).
    replay: one job a window, which opens it; minimize: the staged SIGs, a batch per job (one per
    20 min of its wall), each SIG once a window; any other class: as the catalog has it."""

    def __init__(self, staged=(), root=None, per_job=None):
        self.todo = list(staged)
        self.root = root
        self.per_job = per_job             # at most so many SIGs a minimize job (None: as its wall allows)
        self.replay_given = False

    def __call__(self, item, u, wall_s):
        if u["cls"] == "replay":
            if self.replay_given:
                return None
            self.replay_given = True
            return {}
        if u["cls"] == "minimize":
            if not self.todo:
                return None
            n = self.per_job or max(1, int(wall_s // TMIN_CAP_S))
            batch, self.todo = self.todo[:n], self.todo[n:]
            q = read_json(queue_path(self.root)) or {}
            for s in batch:
                q.setdefault(s, {"queued": utc_now(), "attempts": 0})["attempts"] += 1
            write_json(queue_path(self.root), q)
            return {"sigs": batch}
        if u["cls"] in ("fault", "faultguest") and str(u.get("target") or "").startswith("bb."):   # OG2-8: S4b
            from . import bbfault, wt_dir
            if getattr(self, "og2_bb", None) is None:
                self.og2_bb = bbfault.WorkHook(wt_dir())
            return self.og2_bb(item, u, wall_s)
        if u["cls"] in ("faultguest", "rescuer"):    # OG2-7: RMvm's VM replays
            from . import faultcase
            return faultcase.work(self, u, wall_s)
        return {}


# --- folding host results (og2 collect) ----------------------------------------------------------

def tree_of(run, root=None):
    """og2-wt's record as RUN ran it (runs/RUN/wt.json, written by dispatch): {commit, holt_code, ...} or {}."""
    from . import collect as C
    return read_json(os.path.join(C.run_dir(run, root), "wt.json")) or {} if run else {}


def _other_code(rec, m, root=None):
    """True when minimize row M ran on another code than the run that last saw REC."""
    was = tree_of(rec.get("last_run"), root)
    if RG.target_of(rec)[0] == "holt" and was.get("holt_code") and m.get("holt_code"):
        return was["holt_code"] != m["holt_code"]
    return bool(was.get("commit") and m.get("commit") and was["commit"] != m["commit"])


def verdicts(sigs=None, root=None):
    """What the store holds of SIGS (default: every open one), §17's criterion 1: [{sig, status, kind, target,
    minimized (minimized, unminimized, flaky, None: not tried), raw_bytes, bytes, replays, fails, ok, why}].  OK: a
    minimized input or the mark, and a 3/3 replay or the flaky flag; None for the kinds S1 does not have (their
    case files are minimal as written: §5.3)."""
    recs = findings.state(root)
    out = []
    for s in sorted(recs) if sigs is None else sigs:
        rec = recs.get(s)
        if not rec or (sigs is None and rec["status"] not in OPEN):
            continue
        m = read_json(os.path.join(findings.sig_dir(s, root), "min.json")) or {}
        rg = RG.record(s, root) or {}
        row = {"sig": s, "status": rec["status"], "kind": rec.get("kind"), "target": (rec.get("targets") or [None])[0],
               "class": (rec.get("fields") or {}).get("class"), "minimized": m.get("verdict") or
               ("unminimized" if rec["status"] == "unminimized" else None), "raw_bytes": m.get("raw_bytes"),
               "bytes": m.get("bytes"), "replays": m.get("replays"), "fails": rg.get("fails"), "ok": None, "why": ""}
        if rec["status"] in findings.QUIET:
            row["why"] = rec["status"]
        elif rec.get("kind") in RG.S1_KINDS and not rec.get("fork"):
            flaky = "flaky" in (rec["status"], row["minimized"])
            row["ok"] = flaky or (row["minimized"] is not None and row["replays"] == REPLAYS)
            if not row["ok"]:
                row["why"] = "never minimized or replayed" if not m else \
                    f"{row['minimized']}, {row['replays'] or 0}/{REPLAYS} replays" \
                    + (f": {m['why']}" if m.get("why") else "")
        out.append(row)
    return out


def absorb(run, root=None):
    """The run's replay.jsonl and minimized.jsonl (collected) into the store: {minimized: n,
    flaky: [...], unminimized: [...], gone: [...], regressed: [...]}.  Gone: 0/3 on another code than the finding's
    run had: fixed since, by a commit that did not name it (dedup asks again should it come back)."""
    from . import collect as C
    base = os.path.join(C.run_dir(run, root), "hosts")
    recs = findings.state(root)
    events, out = [], {"minimized": 0, "flaky": [], "unminimized": [], "gone": [], "regressed": []}
    results = {}
    for dp, _, fns in os.walk(base):
        if "minimized.jsonl" in fns:
            for m in read_jsonl(os.path.join(dp, "minimized.jsonl")):
                s = m.get("sig")
                if s not in recs:
                    continue
                d = findings.sig_dir(s, root)
                src = os.path.join(dp, m["min"]) if m.get("min") else None
                if src and os.path.isfile(src):
                    os.makedirs(os.path.join(d, "min"), exist_ok=True)
                    shutil.copyfile(src, os.path.join(d, "min", f"{s}.bin"))
                write_json(os.path.join(d, "min.json"), dict(m, run=run, job=os.path.basename(dp)))
                v = m.get("verdict")
                if v == "minimized":
                    out["minimized"] += 1
                elif v == "flaky" and not m.get("replays") and recs[s]["status"] in OPEN and _other_code(recs[s], m, root):
                    events.append(findings.status_event(
                        s, "fixed", f"0/{REPLAYS} in the fuzz build at {str(m.get('commit'))[:12]}, a later commit than "
                        "the finding's", m.get("commit"), fixed_by="an earlier commit"))
                    out["gone"].append(s)
                elif v in ("flaky", "unminimized") and recs[s]["status"] in ("open", "unminimized", "flaky"):
                    events.append(findings.status_event(s, v, f"minimize: {m.get('replays')}/{REPLAYS} replays"))
                    out[v].append(s)
        if "replay.jsonl" in fns:
            for r in read_jsonl(os.path.join(dp, "replay.jsonl")):
                s = r.get("sig")
                if s:
                    results.setdefault(s, []).append(r.get("result"))
    findings.add(events, root)
    _, out["regressed"] = fold({s: {"result": _combine(*rs)} for s, rs in results.items() if s in recs}, root)
    from . import faultcase                        # OG2-7: RMvm's VM replays close pending SIGs
    out["vm_fixed"] = faultcase.absorb_run(run, root)
    return out


# --- the host jobs ---------------------------------------------------------------------------------

def _sig_of_test(name):
    m = re.search(r"\bog2_([0-9a-f]{16})(?:_(\d+))?$", name)
    return (m.group(1) + (f".{m.group(2)}" if m.group(2) else "")) if m else None


TEST_LINE = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)", re.M)


def _suite(tree, crate, where, runner, base):
    """[(name, result)] of a crate's og2_regress tests; a suite whose process died is run test by
    test (a stack overflow ends the test binary)."""
    man = os.path.join(tree, crate, "Cargo.toml")
    td = os.path.join(base, f"test-{LC.key_of(tree)}")
    sel = ["--test", "og2_regress"] if where == "test" else ["--lib"]
    lock = ["--locked"] if os.path.isfile(os.path.join(tree, crate, "Cargo.lock")) else []
    env = {"CARGO_TARGET_DIR": td, **LC.stable_env()}
    flt = [] if where == "test" else ["og2_regress::"]
    rc, out = runner.cmd(["cargo", "test", "--offline", *lock, "--manifest-path", man, *sel, "--", *flt],
                         env=env, timeout=LC.BUILD_TIMEOUT_S)
    got = [(n, "pass" if r == "ok" else "fail") for n, r in TEST_LINE.findall(out) if r != "ignored"]
    if rc == 0 or "test result:" in out:
        return got, None
    rc2, lst = runner.cmd(["cargo", "test", "--offline", *lock, "--manifest-path", man, *sel, "--", *flt, "--list"],
                          env=env, timeout=LC.BUILD_TIMEOUT_S)
    names = [ln[:-len(": test")] for ln in lst.splitlines() if ln.endswith(": test")]
    if rc2 or not names:
        return got, LC.tail(out, 20)
    return [(n, LC.cargo_test(tree, crate, where, n, runner, base)[0]) for n in names], None


def host_replay(tree, keep, runner=None, base=None, binp=None):
    """The replay job's body: [rows] (also KEEP/replay.jsonl).  Raises Og2Error on a harness
    problem (og2-replay does not build)."""
    runner = runner or LC.Runner()
    base = base or os.path.join(host_root(), "warm", "replay-stable")
    rows = []
    work = os.path.join(tree, WORK_DIR, "replay")
    fuzz = sorted(os.listdir(work)) if os.path.isdir(work) else []
    fixtures = []
    for crate in ("holt", "rescue"):
        fd = os.path.join(tree, crate, "tests", "fixtures", "og2")
        if os.path.isdir(fd):
            for t in sorted(os.listdir(fd)):
                td = os.path.join(fd, t)
                for f in sorted(os.listdir(td)) if os.path.isdir(td) else ():
                    if f.endswith(".bin") and f[:-4] not in fuzz:       # (those below: stable would say nothing)
                        fixtures.append((crate, t, os.path.join(td, f)))
    if fixtures and binp is None:
        binp = os.environ.get("OG2_REPLAY_BIN") or LC.replay_bin(tree, runner, base)[0]
    for crate, t, p in fixtures:
        r, _ = LC.run_input(binp, t, p, runner)
        rows.append({"sig": os.path.basename(p)[:-4], "kind": "fixture", "crate": crate, "name": f"{t}/"
                     f"{os.path.basename(p)}", "result": r})
    for crate in ("holt", "rescue"):
        if not os.path.isfile(os.path.join(tree, crate, "Cargo.toml")):
            continue
        wheres = (["test"] if os.path.isfile(os.path.join(tree, crate, "tests", "og2_regress.rs")) else []) + \
            (["lib"] if _has_lib_tests(os.path.join(tree, crate, "src")) else [])
        for where in wheres:
            got, err = _suite(tree, crate, where, runner, base)
            if err:
                rows.append({"sig": None, "kind": where, "crate": crate, "name": "og2_regress", "result": "error",
                             "tail": err})
            for n, r in got:
                rows.append({"sig": _sig_of_test(n), "kind": where, "crate": crate, "name": n, "result": r})
    from . import layouts                          # OG2-9: S5's tier-0 cases (testvm/og2/cases)
    rows += layouts.host_replay_rows(tree, runner, base)
    append_jsonl(os.path.join(keep, "replay.jsonl"), rows)
    from . import fuzz as FZ
    for s in fuzz:
        meta = read_json(os.path.join(work, s, "meta.json")) or {}
        for _ in range(int(meta.get("times") or 1)):                    # (a flaky one: any failure is one)
            r, o = FZ.run_input(tree, meta.get("target"), os.path.join(work, s, "input.bin"), runner, _fuzz(tree))
            if r != "pass":
                break
        rows.append({"sig": s, "kind": "fuzz", "crate": meta.get("crate"), "name": f"{meta.get('target')}/{s}",
                     "result": r, **({"tail": LC.tail(o, 20)} if r == "error" else {})})
        append_jsonl(os.path.join(keep, "replay.jsonl"), rows[-1:])       # each at once: one may take minutes
    return rows


def _fuzz(tree):
    return os.environ.get("OG2_FUZZ") or os.path.join(tree, "testvm", "og2", "fuzz", "og2-fuzz")


def _has_lib_tests(src):
    for dp, _, fns in os.walk(src):
        for fn in fns:
            if fn.endswith(".rs"):
                try:
                    with open(os.path.join(dp, fn), encoding="utf-8", errors="replace") as f:
                        if "mod og2_regress {" in f.read():
                            return True
                except OSError:
                    pass
    return False


def _shows(out, sig, cls):
    """True when OUT is SIG's crash, in the build that found it.  A timeout's or an OOM's stack is wherever the limit
    struck, another one each time: there the class is enough."""
    p = SIG.parse(out)
    if not p:
        return False
    return SIG.make(*p) == sig.split(".")[0] or (cls in ("timeout", "oom") and p[1].get("class") == cls)


def host_minimize(tree, keep, ram, sigs, wall_s, runner=None, base=None, binp=None, fuzz=None, clock=time.time):
    """The minimize job's body: [rows] (also KEEP/minimized.jsonl, KEEP/artifacts/min/SIG.bin).  Raises Og2Error
    after them when the fuzz build did not run: those SIGs have no row and are queued again."""
    from . import fuzz as FZ                            # the fuzz jobs' nightly, warm dir, vendored crates
    runner = runner or LC.Runner()
    base = base or os.path.join(host_root(), "warm", "replay-stable")
    fuzz = fuzz or _fuzz(tree)
    end = clock() + wall_s - 120
    at = read_json(os.path.join(tree, ".og2-wt.json")) or {}
    at = {k: at[k] for k in ("commit", "holt_code") if at.get(k)}
    rows, errs = [], []

    def add(row):
        rows.append(dict(row, **at))
        append_jsonl(os.path.join(keep, "minimized.jsonl"), rows[-1:])       # at once: the next one may take 20 min
    for s in sigs:
        left = end - clock()
        if left < 120:
            break                                       # not reached: queued again next window
        d = os.path.join(tree, WORK_DIR, "minimize", s)
        meta = read_json(os.path.join(d, "meta.json")) or {}
        src = os.path.join(d, "input.bin")
        if not (meta.get("target") and os.path.isfile(src)):
            add({"sig": s, "verdict": "unminimized", "replays": 0, "why": "not staged", "min": None})
            continue
        work = os.path.join(ram, "min", s)
        os.makedirs(work, exist_ok=True)
        inp = os.path.join(work, "input")
        shutil.copyfile(src, inp)
        rc, out = runner.cmd([fuzz, "build", meta["target"]], env=FZ.fuzz_env(tree), timeout=FZ.RUN_INPUT_S)
        if rc:                                          # (first, so tmin's cap is all tmin's)
            errs.append(f"{s}: og2-fuzz build {meta['target']}: {FZ.problem(out) or f'exit {rc}'}: {LC.tail(out, 6)}")
            continue
        cand = inp + ".min"

        def replays(path):
            k = 0
            for _ in range(REPLAYS):
                r, o = FZ.run_input(tree, meta["target"], path, runner, fuzz)
                if r == "error":
                    raise Og2Error(f"{s}: {FZ.problem(o) or 'the fuzz build did not run'}: {LC.tail(o, 6)}")
                k += r == "fail" and _shows(o, s, meta.get("class"))
            return k
        try:
            k, rc, kr = 0, None, replays(inp)                   # the raw input first: a verdict whatever tmin does
            if kr:
                cap = int(min(TMIN_CAP_S, max(end - clock() - ROOM_S, 60)))
                rc, out = runner.cmd([fuzz, "tmin", meta["target"], inp, str(cap)], env=FZ.fuzz_env(tree),
                                     timeout=cap + 120)
                k = replays(cand) if os.path.isfile(cand) else 0       # (a tmin its cap ended has one too)
        except Og2Error as e:
            errs.append(str(e))
            continue
        row = {"sig": s, "target": meta["target"], "raw_bytes": os.path.getsize(src), "raw_replays": kr,
               "tmin_exit": rc}
        if k == REPLAYS:
            row.update(verdict="minimized", replays=k, bytes=os.path.getsize(cand))
            keepf = cand
        else:
            row.update(verdict="unminimized" if kr == REPLAYS else "flaky",
                       replays=max(k, kr), bytes=os.path.getsize(src),
                       why=f"the raw input failed 0/{REPLAYS} with the SIG" if not kr
                       else f"tmin exit {rc}" if rc else f"the smaller input failed {k}/{REPLAYS} with the SIG")
            keepf = cand if k > kr else inp
        dst = os.path.join(keep, "artifacts", "min", f"{s}.bin")
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copyfile(keepf, dst)
        row["min"] = f"artifacts/min/{s}.bin"
        row["stable"] = None
        if not FZ.detected(meta.get("kind"), meta.get("class")):     # (an OOM's input: never where nothing limits it)
            try:
                binp = binp or os.environ.get("OG2_REPLAY_BIN") or LC.replay_bin(tree, runner, base)[0]
                row["stable"] = LC.run_input(binp, meta["target"], keepf, runner)[0]
            except Og2Error as e:
                errs.append(str(e))
        add(row)
    if errs:
        raise Og2Error("; ".join(errs))
    return rows


def handler_main(cls):
    """og2-host's handler for the replay and minimize classes (hostrun.handler_argv): exit 0 when the
    job ran, 3 on a harness problem."""
    job = read_json(os.environ["OG2_JOB"]) or {}
    tree, keep, ram = os.environ["OG2_TREE"], os.environ["OG2_KEEP"], os.environ["OG2_RAM"]
    params = json.loads(os.environ.get("OG2_PARAMS") or "{}")
    try:
        if cls == "replay":
            rows = host_replay(tree, keep)
            print(f"og2 replay job: {len(rows)} check(s), {sum(r['result'] == 'fail' for r in rows)} failing, "
                  f"{sum(r['result'] == 'error' for r in rows)} not run")
            return 3 if any(r["result"] == "error" for r in rows) else 0
        rows = host_minimize(tree, keep, ram, list(params.get("sigs") or ()), int(job.get("wall_s") or 3600))
        print("og2 minimize job: " + ", ".join(f"{r['sig']} {r['verdict']}" for r in rows))
        return 0
    except Og2Error as e:
        print(f"og2 {cls} job: {e}", file=sys.stderr)
        return 3
