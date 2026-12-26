"""og2 regress and og2 replay for S4a's kinds (ottergrind2.md §5.4's "S4a, tree, layout case" row, §5.3;
OG2-11b): fault-guest cases (dump.failing-disk, dump.damaged-stack, prop.P7-mdlvm) and rescuer cases
(load.power-cut, load.archiver-killed, load.damaged-repo, load.failing-target), and S4a's
in-process test.

og2 regress SIG (regress.regress hands these to regress_one): the case committed as
testvm/og2/cases/SIG.case ({..., sig, vm: faultguest|rescuer, expect}); a fork finding's (the
archiver's, met by S4a) expects the failure and goes with its fork item, never to a fixer.  An
S4a dump finding whose fault (an error segment or dust blocks) lies in the device's first MiB and
whose case carries that MiB (head_gz) also gets an in-process test, so gate:holt runs it:
holt/tests/fixtures/og2/faultguest/SIG.bin (the fault-free first MiB) and a #[test] og2_SIG in
holt/tests/og2_regress.rs that probes it through a ByteSource whose reads stop short at the bad
range (bytes.rs's contract: fewer bytes on a read error) and must see either what the fault-free
probe sees or nothing.  Checked to fail on the head where it can run (cargo, here).

og2 replay (rm.replay hands these to replay_one): the in-process test where there is one; the case
itself needs a VM, so its result is "skip" with vm=True: it runs in a VM replay job.  The sweep
(rm.sweep) notes such SIGs pending (findings/SIG/vm-pending.json); a VM replay that passes then
marks them fixed (absorb_vm, from og2 collect's rm.absorb), one that fails on a fixed SIG marks it
regressed (rm.fold).

The VM sub-budget (§5.4, §8.5 RMvm: 4 slot-hours, 2 guest-hours, ~12 cases a window): vm_queue()
orders the VM SIGs (open ones and those fixed this run, newest fixes first) and caps them;
stage_vm() (og2 dispatch's and og2 grind's RM.stage) writes the window's into
og2-wt/og2-work/vmreplay/{faultguest,rescuer}.json, which rm.WorkHook hands to the RMvm units
(faultguest replay.vm-fg, rescuer replay.vm): VmHook gives each kind's staged SIGs out in slices,
a job's wall over CASE_MIN a slice, job after job until every staged SIG is in one or RMvm's share
is spent.  The freeze: `og2-fault-guest vm-queue --freeze on` sets the mark (FREEZE_MARK), so the
next stage takes every VM SIG, no cap (§8.4), and an RMvm-only `og2 grind` (ottergrind2.js's
freeze VM grind, its budget and wall) replays them; `vm-queue --freeze off` clears it.
host_vm_replay() is those jobs' body: each case again in the fault guest or the rescuer,
KEEP/replay.jsonl a row a SIG.
"""

import base64
import gzip
import json
import os
import re
import shutil

from . import OG2_DIR, Og2Error, append_jsonl, findings, og2_root, read_json, read_jsonl, utc_now, write_json
from . import faults as F
from . import loadkill as LK
from . import local as LC
from . import sig as SIG

VM_KINDS = ("faultguest", "rescuer")
OPEN = findings.OPEN
CASE_MIN = {"faultguest": 10, "rescuer": 20}     # a case's guest-minutes (rescuer: two runs; OG2-7 measures)
RMVM_GUEST_MIN = 120                             # §5.4: 2 guest-hours a window
WORK = "og2-work"
FREEZE_MARK = "vm-replay-freeze.json"
HEAD_BYTES = 1 << 20


def kind_of(rec):
    """faultguest | rescuer | None."""
    ts = [str(t or "") for t in (rec.get("targets") or ())] + [str(rec.get("target") or "")]
    if any(t in F.TARGETS for t in ts):
        return "faultguest"
    if any(t in LK.TARGETS for t in ts):
        return "rescuer"
    return None


def cases_dir(tree):
    return os.path.join(tree, "testvm", "og2", "cases")


def case_doc(sig, tree=None, root=None):
    """SIG's case: testvm/og2/cases/SIG.case in TREE, else the finding's input; None."""
    p = os.path.join(cases_dir(tree or os.path.dirname(os.path.dirname(OG2_DIR))), f"{sig}.case")
    if not os.path.isfile(p):
        from .regress import input_of
        p = input_of(sig, root)
    doc = read_json(p) if p else None
    return doc if isinstance(doc, dict) else None


# --- the in-process test -------------------------------------------------------------------------

def bad_ranges(case):
    """The fault's byte ranges inside the first MiB: [(start, end)]."""
    f = case.get("fault") or {}
    out = []
    if f.get("kind") == "error":
        s = int(f["start"]) * F.SECTOR
        out.append((s, s + int(f["len"]) * F.SECTOR))
    elif f.get("kind") == "dust":
        b = int(f.get("blksz", 512))
        out += [(x * b, (x + 1) * b) for x in f.get("blocks") or ()]
    return [(s, min(e, HEAD_BYTES)) for s, e in out if s < HEAD_BYTES]


def inprocess_ok(rec, case):
    return (case.get("target") == "dump.failing-disk" and case.get("head_gz") and bad_ranges(case)
            and not rec.get("fork"))


TEST = """/// og2 {sig}: {summ} (S4a dump over a failing disk, in-process: a read error over {ranges})
#[test]
fn {fn}() {{
    use bko_holt::bytes::{{ByteSource, MemSource}};
    struct Og2Bad {{
        inner: MemSource,
        bad: Vec<(u64, u64)>,
    }}
    impl ByteSource for Og2Bad {{
        fn size(&self) -> u64 {{
            self.inner.size()
        }}
        // A read error: fewer bytes, stopping where the bad range starts (bytes.rs's contract).
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {{
            let end = offset.saturating_add(len as u64);
            let mut stop = end;
            for &(s, e) in &self.bad {{
                if s < end && e > offset {{
                    stop = stop.min(s.max(offset));
                }}
            }}
            self.inner.read_at(offset, (stop - offset) as usize)
        }}
    }}
    let data = og2_fixture("faultguest", "{sig}");
    let want = bko_holt::probe::content_json(&bko_holt::probe::probe_all(&MemSource(data.clone())));
    let bad = Og2Bad {{ inner: MemSource(data), bad: vec![{vec}] }};
    let got = bko_holt::probe::content_json(&bko_holt::probe::probe_all(&bad));
    let nothing = bko_holt::probe::content_json(&[]);
    assert!(got == want || got == nothing, "under a read error the probe saw {{}}, fault-free {{}}", got.compact(), want.compact());
}}
"""


def write_inprocess(sig, rec, case, tree):
    """The fixture and the #[test] (idempotent); {fixture, file, fn, name}."""
    from . import regress as RG
    fx = f"holt/tests/fixtures/og2/faultguest/{sig}.bin"
    p = os.path.join(tree, fx)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "wb") as f:
        f.write(gzip.decompress(base64.b64decode(case["head_gz"]))[:HEAD_BYTES])
    fn = RG.test_fn(sig)
    tf = os.path.join(tree, "holt", "tests", "og2_regress.rs")
    text = ""
    if os.path.isfile(tf):
        with open(tf, encoding="utf-8") as f:
            text = f.read()
    if not re.search(rf"\bfn {fn}\(", text):
        rs = bad_ranges(case)
        body = TEST.format(sig=sig, fn=fn, summ=(rec.get("summary") or "").replace("\n", " ")[:120],
                           ranges=", ".join(f"{s}..{e}" for s, e in rs),
                           vec=", ".join(f"({s}, {e})" for s, e in rs))
        text = (text or RG.HEAD).rstrip("\n") + "\n\n" + body
        with open(tf, "w", encoding="utf-8") as f:
            f.write(text)
    return {"where": "test", "file": "holt/tests/og2_regress.rs", "fn": fn, "name": fn, "fixture": fx}


# --- og2 regress ---------------------------------------------------------------------------------------

def regress_one(sig, rec, tree, root=None, runner=None, do_check=True):
    """og2 regress for a fault-guest or rescuer SIG: the record (regress.json's shape), or None."""
    k = kind_of(rec)
    if not k:
        return None
    from .regress import input_of
    inp = input_of(sig, root)
    if not inp:
        raise Og2Error(f"{sig}: no case in findings/{sig}/input")
    doc = read_json(inp)
    if not isinstance(doc, dict):
        raise Og2Error(f"{sig}: {inp} is not a case (JSON)")
    fork = bool(rec.get("fork"))
    out = dict(doc, sig=sig, vm=k, expect="fail" if fork else "pass-when-fixed")
    dest = os.path.join(cases_dir(tree), f"{sig}.case")
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    write_json(dest, out)
    res = {"sig": sig, "crate": None, "target": (rec.get("targets") or [None])[0], "arm": None,
           "fixture": os.path.relpath(dest, tree), "input": inp, "test": None, "tree": tree, "checked": False,
           "case": k, "vm": k,
           "note": ("a fork finding: its case goes with the fork item (og2 fork-item), never to a fixer" if fork
                    else f"a {k} case: RMvm's VM replay jobs (og2 dispatch/grind) run it")}
    if k == "faultguest" and inprocess_ok(rec, doc):
        t = write_inprocess(sig, rec, doc, tree)
        res["test"] = {x: t[x] for x in ("where", "file", "fn", "name")}
        res["crate"] = "holt"
        res["inprocess_fixture"] = t["fixture"]
        if do_check:
            r, o = LC.cargo_test(tree, "holt", "test", t["name"], runner or LC.Runner())
            res.update(checked=True, results={"test": r}, fails=r == "fail", error=r == "error")
            with open(os.path.join(findings.sig_dir(sig, root), "regress.log"), "w", encoding="utf-8") as f:
                f.write(LC.tail(o, 80) + "\n")
    return res


# --- og2 replay ----------------------------------------------------------------------------------------

def replay_one(rec, tree, runner=None, root=None):
    """{result, vm, ...} of a fault-guest or rescuer SIG on the controller, or None (not one).  The
    in-process test failing is "fail" (a fixed SIG regressed); anything else is "skip" with vm set:
    only the case's VM replay closes it (mark_pending, absorb_run)."""
    k = kind_of(rec)
    if not k:
        return None
    from .regress import record
    r = record(rec["sig"], root) or {}
    why = f"a {k} case: replayed in RMvm's VM replay jobs (og2 dispatch/grind)"
    if r.get("test") and r.get("crate") == "holt":
        res, out = LC.cargo_test(tree, "holt", "test", r["test"]["name"], runner or LC.Runner())
        if res != "pass":
            return {"result": res, "vm": k, "test": res, "tail": LC.tail(out, 20), "why": "the in-process test"}
        return {"result": "skip", "vm": k, "test": res, "why": f"the in-process test passes; {why}"}
    return {"result": "skip", "vm": k, "why": why}


def mark_pending(sigs, commit=None, bundle=None, root=None):
    """The sweep's VM SIGs, and those only a fuzz build shows (regress.fuzz_only): fixed once their host
    replay passes (absorb_vm)."""
    for s in sigs:
        write_json(os.path.join(findings.sig_dir(s, root), "vm-pending.json"),
                   {"sig": s, "commit": commit, "bundle": bundle, "t": utc_now()})


def absorb_vm(results, root=None):
    """RESULTS {SIG: [results]} of VM replay rows: a pending SIG whose replay passes is fixed; one that fails is no
    longer pending (host-replay.json says so): it is a fixer's again.  [closed]."""
    recs = findings.state(root)
    events, closed = [], []
    for s, rs in sorted(results.items()):
        p = os.path.join(findings.sig_dir(s, root), "vm-pending.json")
        pend = read_json(p)
        if not pend or s not in recs or recs[s]["status"] not in OPEN:
            continue
        if rs and all(r == "pass" for r in rs):
            events.append(findings.status_event(s, "fixed", "its host replay passes", pend.get("commit"),
                                                fixed_by=f"bundle {pend['bundle']}" if pend.get("bundle") else "sweep",
                                                bundle=pend.get("bundle")))
            closed.append(s)
            os.remove(p)
        elif "fail" in rs:
            write_json(os.path.join(findings.sig_dir(s, root), "host-replay.json"),
                       {"sig": s, "result": "fail", "t": utc_now()})
            os.remove(p)
    findings.add(events, root)
    return closed


def absorb_run(run, root=None):
    """og2 collect's part (rm.absorb): RUN's VM replay rows (kind vm-*) to absorb_vm.  [closed]."""
    from . import collect as C
    results = {}
    for dp, _, fns in os.walk(os.path.join(C.run_dir(run, root), "hosts")):
        if "replay.jsonl" in fns:
            for r in read_jsonl(os.path.join(dp, "replay.jsonl")):
                if str(r.get("kind") or "").startswith(("vm-", "fuzz")) and r.get("sig"):     # fuzz: rm.host_replay
                    results.setdefault(r["sig"], []).append(r.get("result"))
    return absorb_vm(results, root)


# --- the VM sub-budget and the freeze ------------------------------------------------------------------

def _status_times(root=None):
    """{SIG: (status, t)} of each SIG's last status event."""
    out = {}
    for e in read_jsonl(findings.store_path(root)):
        if e.get("ev") == "status" and e.get("sig"):
            out[e["sig"]] = (e.get("status"), e.get("t") or "")
    return out


def vm_queue(root=None, run_start=None, freeze=False, guest_min=RMVM_GUEST_MIN, tree=None):
    """[(SIG, kind)] for the window's VM replays (§5.4): in the freeze every replayable VM SIG; else
    first those fixed this run (a sweep's pending ones, then fixed since RUN_START, UTC ISO), newest
    fixes first, then the open ones newest first, up to GUEST_MIN guest-minutes (CASE_MIN a case)."""
    recs = findings.state(root)
    times = _status_times(root)
    fixed, open_ = [], []
    for s, r in recs.items():
        k = kind_of(r)
        if not k or r.get("plant") or r["status"] in findings.QUIET or not case_doc(s, tree, root):
            continue
        pend = read_json(os.path.join(findings.sig_dir(s, root), "vm-pending.json"))
        t = times.get(s, ("", ""))[1]
        if freeze:
            open_.append((r.get("last") or "", s, k))
        elif pend and r["status"] in OPEN:
            fixed.append((pend.get("t") or "", s, k))
        elif r["status"] == "fixed" and run_start and t >= run_start:
            fixed.append((t, s, k))
        elif r["status"] in OPEN:
            open_.append((r.get("last") or "", s, k))
    order = sorted(fixed, reverse=True) + sorted(open_, reverse=True)
    if freeze:
        return [(s, k) for _, s, k in order]
    out, used = [], 0
    for _, s, k in order:
        if used + CASE_MIN[k] > guest_min:
            continue
        out.append((s, k))
        used += CASE_MIN[k]
    return out


def freeze_requested(root=None):
    return os.path.isfile(os.path.join(root or og2_root(), FREEZE_MARK))


def request_freeze(root=None, on=True):
    p = os.path.join(root or og2_root(), FREEZE_MARK)
    if on:
        write_json(p, {"t": utc_now()})
    elif os.path.exists(p):
        os.remove(p)
    return p


def stage_vm(wt, root=None, run_start=None, freeze=None, tree=None):
    """The window's VM cases into og2-wt/og2-work/vmreplay/KIND.json ([{sig, case}]); {kind: [SIGs]}."""
    freeze = freeze_requested(root) if freeze is None else freeze
    base = os.path.join(wt, WORK, "vmreplay")
    shutil.rmtree(base, ignore_errors=True)
    os.makedirs(base, exist_ok=True)
    by = {k: [] for k in VM_KINDS}
    for s, k in vm_queue(root, run_start, freeze, tree=tree):
        doc = case_doc(s, tree, root)
        if doc:
            by[k].append({"sig": s, "case": dict(doc, sig=s)})
    for k, rows in by.items():
        write_json(os.path.join(base, f"{k}.json"), {"freeze": bool(freeze), "t": utc_now(), "cases": rows})
    return {k: [r["sig"] for r in v] for k, v in by.items()}


def staged(wt, kind):
    return (read_json(os.path.join(wt, WORK, "vmreplay", f"{kind}.json")) or {}).get("cases") or []


def work(hook, u, wall_s):
    """rm.WorkHook's OG2-7 part, for the faultguest and rescuer classes: RMvm's replay units get the
    staged cases (VmHook); the rest (S4a, P7, S5's layout.tier1) as the catalog has them (S4bbb's
    faultguest bb.* units are OG2-8's: rm.WorkHook hands them to bbfault.WorkHook first)."""
    if u.get("target") in VmHook.UNITS:
        if getattr(hook, "og2_vm", None) is None:
            from . import wt_dir
            hook.og2_vm = VmHook(wt_dir())
        return hook.og2_vm(None, u, wall_s)
    return {}


class VmHook:
    """rm.WorkHook's part for RMvm's units: replay.vm (rescuer) and replay.vm-fg (faultguest) each get
    their kind's staged SIGs in slices, as many as a job's wall holds (CASE_MIN a case), job after
    job, each SIG once a window, until all are given (the planner stops at RMvm's share): the
    window's capped queue, or in the freeze every VM SIG (§5.4, §8.4).  Nothing (left): None (not
    started)."""

    UNITS = {"replay.vm": "rescuer", "replay.vm-fg": "faultguest"}

    def __init__(self, wt=None, by_kind=None):
        self.wt = wt
        self.by = by_kind
        self.next = {}                # kind: how many of its staged SIGs are given

    def _sigs(self, k):
        rows = (self.by or {}).get(k) if self.by is not None else (staged(self.wt, k) if self.wt else [])
        return [r if isinstance(r, str) else r["sig"] for r in rows or ()]

    def left(self, k):
        return self._sigs(k)[self.next.get(k, 0):]

    def __call__(self, item, u, wall_s):
        k = self.UNITS.get(u.get("target"))
        if not k:
            return {}
        rest = self.left(k)
        n = int(wall_s // 60 // CASE_MIN[k])
        if not rest or n < 1:
            return None
        self.next[k] = self.next.get(k, 0) + min(n, len(rest))
        return {"vm_sigs": rest[:n]}


# --- the VM replay host job ----------------------------------------------------------------------------

def host_vm_replay(job, keep, ram, tree, runner_cls=None, layer=None):
    """RMvm's job body (faultguest replay.vm-fg, rescuer replay.vm): each staged case again; a row a SIG
    in KEEP/replay.jsonl ({sig, kind vm-KIND, name, result}).  A replay's findings go to
    KEEP/replay-findings.jsonl, never findings.jsonl.  Exit 0 ran, 3 HARNESS."""
    k = "faultguest" if job.get("target") == "replay.vm-fg" else "rescuer"
    want = set((job.get("params") or {}).get("vm_sigs") or ())
    rows = [r for r in staged(tree, k) if r["sig"] in want] if want else staged(tree, k)
    if not rows:
        append_jsonl(os.path.join(keep, "replay.jsonl"), [])
        print(f"og2 VM replay ({k}): nothing staged")
        return 0
    cases = [dict(r["case"], sig=r["sig"]) for r in rows]
    p = dict(job.get("params") or {}, cases=cases, findings_file="replay-findings.jsonl")
    j = dict(job, params=p)
    if k == "faultguest":
        from . import faultguest as FG
        R = runner_cls or FG.Runner
        rc = R(j, keep, ram, tree, layer=layer).run()
    else:
        R = runner_cls or LK.Runner
        rc = R(j, keep, ram, tree, layer=layer).run()
    got = {}
    for raw in read_jsonl(os.path.join(keep, "replay-findings.jsonl")):
        try:
            _, _, s = SIG.of(raw)
        except Og2Error:
            continue
        doc = read_json(os.path.join(keep, raw.get("input") or "")) or {}
        got.setdefault(doc.get("sig"), set()).add(s)
    ran = {(read_json(os.path.join(keep, f"artifacts/cases/{i}.case")) or {}).get("sig")
           for i in range(1, len(cases) + 1) if os.path.isfile(os.path.join(keep, f"artifacts/cases/{i}.case"))}
    out = []
    for c in cases:
        s = c["sig"]
        res = "error" if s not in ran else ("fail" if s in got.get(s, set()) else "pass")
        out.append({"sig": s, "kind": f"vm-{k}", "name": f"{k} case {s}", "result": res})
    append_jsonl(os.path.join(keep, "replay.jsonl"), out)
    print(f"og2 VM replay ({k}): {len(out)} case(s), {sum(r['result'] == 'fail' for r in out)} failing, "
          f"{sum(r['result'] == 'error' for r in out)} not run")
    return 3 if rc == 3 else 0
