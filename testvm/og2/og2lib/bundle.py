"""`og2 bundle CYCLE` (ottergrind2.md §5.6, §8.3): the cycle's SIGs that need a fixer, grouped into
bundles by the FILE of their cause key, each with its regress tests written and a HANDOFF.md.

Candidates: every SIG in the store that is open, regressed, flaky or unminimized, with a CK (fork
and guest SIGs get none: fork items), and in no live bundle.  Left out: known and fork-reported
SIGs (by status), and, unless --last-cycle (the cutoff one cycle away) or --no-wait-min, an
open S1 SIG still waiting for its minimizer (rm.minimizable: queued for the next window).  And what a
fixer can do nothing about: a user item (findings.py; `og2 user-item`); a SIG whose regress test passes on
the head (settled(): some earlier commit fixed it), which is marked fixed when that says so, else left to
the next window's replay job in the fuzz build; and one that waits for that job already (a sweep's), for at
most MAX_WITHHELD cycles: what fails there, or gets no answer, is a fixer's again.

Rules (§5.6):
- One bundle per file, at most MAX_SIGS (8) SIGs.  A CK is never split across bundles; the
  overflow of a file becomes another bundle for it, `after` the first (it starts once that one
  commits).  A CK with more than 8 SIGs fills a bundle of its own with its 8 first SIGs; the rest
  ride along (`riders`): the sweep after its fix replays them, and any left open bundle again.
- Two live bundles never name one file: a new bundle for a file that has one live from an
  earlier cycle goes `after` it.
- Order: regressed first, then by class (asan, oom, panic/abort/stack-overflow, timeout, the
  rest), then by count.  At most max_bundles (default 12) start a cycle; the rest are `deferred`
  (not recorded: their SIGs bundle again next cycle) and listed; --last-cycle starts them all.
- For each SIG of a started bundle `og2 regress` runs first (§5.4), so the fixer starts with the
  failing tests written; then findings/bundles/cN-B/HANDOFF.md, at most 6 KB, every path it lists
  existing (check_handoff).
The index findings/bundles/index.json: {id: {cycle, file, sigs, cks, riders, status live |
waiting | done, after, handoff, commit, closed}}; the sweep (rm.sweep with the bundle) marks it
done, and a bundle `after` it then goes live.  A fixer that commits nothing closes its bundle with
`og2 bundle-done`; --fresh (a launch's first cycle) closes what an earlier loop left live.
"""

import os
import re
import subprocess

from . import Og2Error, findings, og2_root, read_json, utc_now, write_json
from . import regress as RG
from . import rm as RM
from . import wt as WT

MAX_SIGS = 8
MAX_BUNDLES = 12
MAX_WITHHELD = 2         # cycles a SIG waits for a host replay's answer before it is bundled again
HANDOFF_MAX = 6144
LIVE = ("live", "waiting")
LEVELS = ((16, 20, 200, 3), (8, 10, 160, 3), (4, 6, 120, 3), (2, 3, 100, 3), (0, 2, 80, 2), (0, 0, 60, 1))
PATH_RE = re.compile(r"\b(tree|store):(\S+)")


def bundles_dir(root=None):
    return os.path.join(root or og2_root(), "findings", "bundles")


def index_path(root=None):
    return os.path.join(bundles_dir(root), "index.json")


def index(root=None):
    return read_json(index_path(root)) or {}


def get(bid, root=None):
    b = index(root).get(bid)
    return dict(b, id=bid) if b else None


def mark_done(bid, commit=None, closed=(), root=None, note=None):
    idx = index(root)
    if bid not in idx:
        raise Og2Error(f"no bundle {bid}")
    idx[bid].update(status="done", commit=commit, closed=sorted(closed), done=utc_now(), **({"note": note} if note else {}))
    for b in idx.values():
        if b.get("after") == bid and b["status"] == "waiting":
            b["status"] = "live"
    write_json(index_path(root), idx)


def close_live(note, root=None):
    """Every live or waiting bundle done, with NOTE; [ids]."""
    ids = [k for k, b in index(root).items() if b["status"] in LIVE]
    for k in ids:
        mark_done(k, root=root, note=note)
    return ids


def _pending(sig, root):
    return os.path.join(findings.sig_dir(sig, root), "vm-pending.json")


def withheld(sig, root=None):
    """True while SIG waits for a host replay (vm-pending.json), MAX_WITHHELD cycles at most (counted here)."""
    pend = read_json(_pending(sig, root))
    if not pend or pend.get("withheld", 0) >= MAX_WITHHELD:
        return False
    write_json(_pending(sig, root), dict(pend, withheld=pend.get("withheld", 0) + 1))
    return True


def settled(rec, rg, root=None):
    """What a regress record RG that passed on the head says of REC's S1 SIG: "fixed", "pending" (stable passes, and
    whether it ever failed there was not asked: the fuzz build must say) or None (a fixer's)."""
    if not rg.get("checked") or rg.get("fails") or rg.get("error") or rg.get("case") or \
            rec.get("kind") not in RG.S1_KINDS or rec.get("fork"):
        return None
    d = findings.sig_dir(rec["sig"], root)
    if (read_json(os.path.join(d, "host-replay.json")) or {}).get("result") == "fail":
        return None                                 # the fuzz build was asked: it still shows it
    showed = rg.get("needs") == "fuzz" or (read_json(os.path.join(d, "min.json")) or {}).get("stable") == "fail"
    return "fixed" if showed and rec["status"] != "flaky" else "pending"


def class_rank(rec):
    c = str((rec.get("fields") or {}).get("class") or "") if rec.get("kind") == "crash" else ""
    if c.startswith("asan"):
        return 0
    return {"oom": 1, "panic": 2, "abort": 2, "stack-overflow": 2, "timeout": 3, "leak": 4}.get(c, 5)


def _count(rec, counts):
    return counts.get(rec["sig"], rec.get("count") or 0)


def _prio(recs, counts):
    """A bundle's (or a CK's) order key: regressed first, then class, then count."""
    return (0 if any(r["status"] == "regressed" for r in recs) else 1, min(class_rank(r) for r in recs),
            -sum(_count(r, counts) for r in recs))


def run_counts(run, root=None):
    """{SIG: count_run} from runs/RUN/findings.tsv (dedup's), when there is one."""
    from . import collect as C
    out = {}
    if not run:
        return out
    try:
        with open(os.path.join(C.run_dir(run, root), "findings.tsv"), encoding="utf-8") as f:
            head = f.readline().rstrip("\n").split("\t")
            for line in f:
                row = dict(zip(head, line.rstrip("\n").split("\t")))
                if row.get("sig") and row.get("count_run", "").isdigit():
                    out[row["sig"]] = int(row["count_run"])
    except OSError:
        pass
    return out


def group(cands, counts=None):
    """[{file, sigs, cks, riders}] for candidate records: one file a bundle, at most MAX_SIGS SIGs,
    no CK split; within a file CKs by priority, SIGs within a CK by priority."""
    counts = counts or {}
    byfile = {}
    for r in cands:
        ck, f = findings.ck_of(r)
        byfile.setdefault(f, {}).setdefault(ck, []).append(r)
    out = []
    for f, cks in sorted(byfile.items()):
        cur = None
        for ck, rs in sorted(cks.items(), key=lambda kv: (_prio(kv[1], counts), kv[0])):
            rs = sorted(rs, key=lambda r: (_prio([r], counts), r["sig"]))
            take, ride = rs[:MAX_SIGS], rs[MAX_SIGS:]
            if cur is None or len(cur["sigs"]) + len(take) > MAX_SIGS:
                cur = {"file": f, "sigs": [], "cks": [], "riders": [], "_recs": []}
                out.append(cur)
            cur["sigs"] += [r["sig"] for r in take]
            cur["cks"].append(ck)
            cur["riders"] += [r["sig"] for r in ride]
            cur["_recs"] += take
    return out


def make(cycle, root=None, run=None, max_bundles=MAX_BUNDLES, last_cycle=False, wait_min=True, tree=None,
         do_regress=True, do_check=True, runner=None, binp=None, fresh=False):
    """`og2 bundle CYCLE`: {cycle, bundles: [...], waiting: [deferred ids], left_out: {...}}."""
    tree = os.path.abspath(tree or WT.REPO)
    if fresh:
        close_live("left live by an earlier loop", root)
    recs = findings.state(root)
    idx = index(root)
    live_on = {}
    for bid, b in sorted(idx.items(), key=lambda kv: (kv[1].get("cycle", 0), kv[0])):
        if b["status"] in LIVE:
            live_on[b["file"]] = bid                    # the last live one for the file
    taken = {s for b in idx.values() if b["status"] in LIVE for s in b["sigs"] + b.get("riders", [])}
    counts = run_counts(run, root)
    cands, left = [], {"quiet": [], "no_ck": [], "waiting_min": [], "in_bundle": [], "user_items": [],
                   "fixed_on_head": [], "replay_pending": []}
    for r in sorted(recs.values(), key=lambda r: r["sig"]):
        if r["status"] in findings.QUIET:
            left["quiet"].append(r["sig"])
            continue
        if r["status"] not in RM.OPEN:
            continue
        if r["status"] == "user-item":
            left["user_items"].append(r["sig"])
            continue
        if r["sig"] in taken:
            left["in_bundle"].append(r["sig"])
            continue
        if findings.ck_of(r)[0] is None:
            left["no_ck"].append(r["sig"])
            continue
        if wait_min and not last_cycle and r["status"] == "open" and RM.minimizable(r, root):
            left["waiting_min"].append(r["sig"])
            continue
        if withheld(r["sig"], root):
            left["replay_pending"].append(r["sig"])
            continue
        cands.append(r)
    groups = sorted(group(cands, counts), key=lambda g: (_prio(g["_recs"], counts), g["file"]))
    n0 = sum(1 for k in idx if k.startswith(f"c{cycle}-"))
    started, out, prev, deferred_files = 0, [], {}, set()
    for i, g in enumerate(groups, n0 + 1):
        bid = f"c{cycle}-{i}"
        after = prev.get(g["file"]) or live_on.get(g["file"])
        deferred = g["file"] in deferred_files or (not last_cycle and started >= max_bundles)
        b = {"id": bid, "cycle": cycle, "file": g["file"], "sigs": g["sigs"], "cks": g["cks"],
             "riders": g["riders"], "after": after, "deferred": deferred, "handoff": None, "regress": {}}
        if deferred:
            deferred_files.add(g["file"])
        else:
            started += 1
            prev[g["file"]] = bid
            b["status"] = "waiting" if after else "live"
        out.append(b)
    for b in out:
        if b["deferred"]:
            continue
        for s in list(b["sigs"]):
            if not do_regress:
                break
            try:
                r = RG.regress(s, tree, root, runner, do_check, binp)
                b["regress"][s] = {"test": RG.test_name(r), "fails": r.get("fails"), "error": r.get("error")}
            except Og2Error as e:
                b["regress"][s] = {"test": None, "fails": None, "error": str(e)}
                continue
            how = settled(recs[s], r, root)
            if how == "fixed":
                findings.add([findings.status_event(s, "fixed", f"its regress test passes on the head (og2 bundle {cycle})",
                                                    RM.head_of(tree), fixed_by="an earlier commit")], root)
                left["fixed_on_head"].append(s)
            elif how == "pending":
                from . import faultcase
                faultcase.mark_pending([s], RM.head_of(tree), None, root)
                withheld(s, root)
                left["replay_pending"].append(s)
            if how:
                b["sigs"].remove(s)
        if not b["sigs"]:                               # nothing left for a fixer
            for x in out:
                if x["after"] == b["id"]:
                    x["after"], x["status"] = b["after"], "waiting" if b["after"] else "live"
            continue
        b["cks"] = sorted({findings.ck_of(recs[s])[0] for s in b["sigs"]}, key=b["cks"].index)
        b["handoff"] = write_handoff(b, recs, tree, root)
        idx[b["id"]] = {k: b[k] for k in ("cycle", "file", "sigs", "cks", "riders", "after", "status", "handoff")}
        idx[b["id"]]["made"] = utc_now()
    out = [b for b in out if b["sigs"]]
    write_json(index_path(root), idx)
    return {"cycle": cycle, "bundles": out, "waiting": [b["id"] for b in out if b["deferred"]], "left_out": left}


# --- HANDOFF.md --------------------------------------------------------------------------------------

def xxd(data, lines=16):
    out = []
    for off in range(0, min(len(data), 16 * lines), 16):
        chunk = data[off:off + 16]
        hx = " ".join(chunk[i:i + 2].hex() for i in range(0, len(chunk), 2))
        asc = "".join(chr(c) if 32 <= c < 127 else "." for c in chunk)
        out.append(f"{off:08x}: {hx:<39}  {asc}")
    return out


def git_log(tree, file):
    r = subprocess.run(["git", "-C", tree, "log", "--oneline", "-5", "--", file], capture_output=True, text=True)
    return r.stdout.strip().splitlines() if r.returncode == 0 else []


def _render(b, recs, tree, root, level):
    nx, nf, ns, nfr = level
    store = os.path.join(root or og2_root(), "findings")

    def sp(p):                                   # a store path as store:REL
        return "store:" + os.path.relpath(p, store)
    log = git_log(tree, b["file"])
    lines = [f"# og2 bundle {b['id']}: {b['file']}",
             f"cycle {b['cycle']}; {len(b['sigs'])} SIG(s), {len(b['cks'])} cause(s); after: {b['after'] or 'none'}"
             + (f"; riders (same cause, replayed by the sweep): {' '.join(b['riders'])}" if b["riders"] else ""),
             f"tree: {tree}", f"store: {store}",
             "A path below follows the word tree or store and a colon: it is under that dir.",
             f"Check a SIG: og2 replay --sig SIG --tree {tree}", "",
             f"## Last fixes of {b['file']} (git log --oneline -5)"] + (log or ["(none)"])
    for n, s in enumerate(b["sigs"], 1):
        r = recs[s]
        f = r.get("fields") or {}
        ck, _ = findings.ck_of(r)
        rg = RG.record(s, root) or {}
        lines += ["", f"## {n}. {s}  ({r.get('kind')} {f.get('class') or f.get('oracle') or ''}, count "
                      f"{r.get('count')}, {r['status']})",
                  f"cause: {ck}", f"summary: {(r.get('summary') or '').replace(chr(10), ' ')[:ns]}"]
        fr = f.get("frames") or []
        if fr and nfr:
            lines.append("frames: " + " | ".join(fr[:nfr]))
        inp = rg.get("input") or RG.input_of(s, root)
        if inp and os.path.isfile(inp):
            with open(inp, "rb") as fh:
                data = fh.read(16 * max(nx, 1))
            lines.append(f"input: {sp(inp)} ({os.path.getsize(inp)} bytes)")
            lines += ["    " + x for x in xxd(data, nx)]
        else:
            lines.append("input: (none in the store)")
        reg = b.get("regress", {}).get(s) or {}
        if rg.get("test"):
            lines.append(f"test: {RG.test_name(rg)}  tree:{rg['test']['file']}")
        elif rg:
            lines.append(f"test: the {RG.test_name(rg)}")
        else:
            lines.append(f"test: none written ({reg.get('error') or 'og2 regress not run'})")
        if rg.get("fixture") and os.path.isfile(os.path.join(tree, rg["fixture"])):
            lines.append(f"fixture: tree:{rg['fixture']}")
        if rg.get("checked") and not rg.get("fails"):
            lines.append("NOTE: the test did not fail on the head when written"
                         + (" (it could not run)" if rg.get("error") else ""))
        if rg.get("needs") == "fuzz":
            lines.append("NOTE: only a fuzz build (nightly, ASan) shows it; a stable run passing proves nothing. In an "
                         f"overlaid copy on a grind host: testvm/og2/fuzz/og2-fuzz rerun {rg['target']} FIXTURE. After "
                         "the sweep the next window's replay job closes it")
        lines.append(f"replay: og2 replay --sig {s}")
        logp = os.path.join(findings.sig_dir(s, root), "regress.log")
        if nf and os.path.isfile(logp):
            with open(logp, encoding="utf-8", errors="replace") as fh:
                tl = [x for x in fh.read().splitlines() if x.strip()][-nf:]
            lines += ["fails with:"] + ["    " + x[:160] for x in tl]
    return "\n".join(lines) + "\n"


def write_handoff(b, recs, tree, root=None):
    """findings/bundles/ID/HANDOFF.md, at most HANDOFF_MAX bytes: its path."""
    d = os.path.join(bundles_dir(root), b["id"])
    os.makedirs(d, exist_ok=True)
    text = ""
    for level in LEVELS:
        text = _render(b, recs, tree, root, level)
        if len(text.encode()) <= HANDOFF_MAX:
            break
    if len(text.encode()) > HANDOFF_MAX:
        raise Og2Error(f"bundle {b['id']}: HANDOFF.md is {len(text.encode())} bytes at its shortest (max "
                       f"{HANDOFF_MAX})")
    p = os.path.join(d, "HANDOFF.md")
    with open(p, "w", encoding="utf-8") as f:
        f.write(text)
    return p


def check_handoff(path):
    """§15's check: at most 6 KB, every tree: and store: path it lists exists.  [problems]."""
    with open(path, encoding="utf-8") as f:
        text = f.read()
    probs = []
    if len(text.encode()) > HANDOFF_MAX:
        probs.append(f"{len(text.encode())} bytes, over {HANDOFF_MAX}")
    base = {}
    for line in text.splitlines():
        for k in ("tree", "store"):
            if line.startswith(f"{k}: ") and k not in base:
                base[k] = line[len(k) + 2:].strip()
    for k, rel in PATH_RE.findall(text):
        if k not in base:
            probs.append(f"{k}:{rel}: no {k} line")
        elif not os.path.exists(os.path.join(base[k], rel)):
            probs.append(f"{k}:{rel}: not there")
    return probs
