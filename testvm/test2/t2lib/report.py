"""What Test2 prints: the plan form (contract 1.7) and a run's report (1.9, R22, R27).

render_plan(plan)          the plan form: selection, reasons, estimates (one line when nothing is due)
render_report(rr, plan, ledger, policy, now, head_sha256)
                           the report: a line per cell, stops, the rows written, a note for each
                           row whose RAM peak is over its reservation, budget warnings, the sweep
                           line, and last the wear line per host and disk (no serials)
sweep_line(policy, last, now)   how long since the last complete SweepTest2, and what a later one
                                that didn't finish lacks, on every report
fresh_line(fam, cells, rows, policy, now, head_sha256)   how many of a family's cells last passed by
                                a run of their own over 14 days ago, on every plan and report
verdict_flips(rows, run_ids)    what changed at an unchanged key, against other runs
flip_notes(), recurring(rows, run_ids)      every family's report: the verdicts that changed at an
                                unchanged key, and the failures that came back on a guest within 30 days
render_composite(children, flips, totals, coverage, policy)     BkoTest2's and SweepTest2's report
shown(r)                   a result's verdict as every report and count says it: TO-CLASS apart from FAIL
"""

import re
import time

from . import copies, harness_stop_line, parse_utc
from . import words

NOUN = {"stic": "checks", "holt": "cells", "gate": "layers", "guest": "guests", "img": "images"}
FAMILY_ALL = {"stic": "SticTest2All", "holt": "HoltTest2All", "gate": "GateTest2All", "guest": "GuestTest2All",
              "img": "ImgTest2All"}
GB = 1e9
STANDS = "another host's PASS stands"    # (the plan's note: a gate layer one host of a class ran for the others)
PLAN_NOTES = ("verdict changed", "the fork heads' round", "testvm/test2/", "no round", "inputs differ", "disk differs",
              "fingerprint rules", "not in any spec", "not in a bare", "no section ", "bko-rescue ", "held (", STANDS)


def fmt_min(s):
    s = int(s or 0)
    if s < 90:
        return f"~{s} s"
    if s < 5400:
        return f"~{round(s / 60)} min"
    return f"~{s / 3600:.1f} h"


def gb(x):
    return f"{x:.1f}" if x is not None else "?"


def cut(text, n):
    return text if len(text) <= n else text[:n - 2] + ".."


def grouped(cells, key):
    """[(key, [cells])] in first-seen order."""
    out = {}
    for c in cells:
        out.setdefault(key(c), []).append(c)
    return list(out.items())


def names(cells, n=8):
    cs = [c.cell for c in cells]
    return ", ".join(cs[:n]) + (f" and {len(cs) - n} more" if len(cs) > n else "")


def hhmm(t):
    e = t if isinstance(t, (int, float)) else parse_utc(t)
    return time.strftime("%H:%MZ", time.gmtime(e)) if e else "?"


TO_CLASS = "TO-CLASS"


def unmet(r):
    """The needs that R (a ledger row, a run's cell, an attempt's row-summary) doesn't meet."""
    return sorted(n for n, v in (r.get("needs") or {}).items() if v not in ("PASS", "SKIP", "LIMIT"))


def shown(r):
    """The verdict of R (a ledger row, a run's cell, an attempt's row-summary) as a person or a
    workflow reads and counts it: TO-CLASS for a guest's FAIL where new log lines are all that is
    wrong (logs is its only unmet need: what `t2 guest-lines --accept` takes).  Never a PASS, and no
    fault found either: 383 of GuestTest2's 447 FAILs of 5-21 December 2026 were such, and the 64
    real ones hid among them.  FAIL stays FAIL when:
    - an after:* need is LIMIT-NEW, beside the lines or alone: a failed unit, a down service, a wrong
      mount or kernel is a fault, also when it was there before the update.  The row waits for a fix
      or for a class in guest/limits.json (its to_class_only is true, the planner's `to-class`);
    - it is the rerun of a real FAIL (a row's rule "rerun", a run's cell's failed_first): with no new
      line it would be FLAKY-FAIL.
    The row itself says FAIL, class fail, in every case: the planner, guest-lines --accept,
    merge-controller-state and every row written before go by that."""
    if r.get("verdict") == "FAIL" and (r.get("to_class_only") or (r.get("extra") or {}).get("to_class_only")) \
            and unmet(r) == ["logs"] and r.get("rule") != "rerun" and not r.get("failed_first"):
        return TO_CLASS
    return r.get("verdict")


# --- the plan form -------------------------------------------------------------------

def plan_header(plan):
    w, h, s = plan.word, plan.header, plan.set or {}
    parts = []
    if plan.family == "holt":
        code = (s.get("holt_code") or "")[:7]
        built = s.get("holt_built")
        parts.append(f"bko-holt code {code} ({'built on ' + ', '.join(built) if built else 'not built'}), "
                     f"rustic-bko {s.get('name', 'bko-bin')}")
    elif s.get("round"):
        parts.append(f"round {s['round']} ({s.get('dir')})" + (", not built" if s.get("pending") else ""))
    elif s.get("name"):
        parts.append(f"set {s['name']}" + (f" ({s['why']})" if s.get("why") else ""))
    base = f"base {h.get('base')}"
    if h.get("uncommitted"):
        base += f" + {h['uncommitted']} uncommitted path{'s' if h['uncommitted'] != 1 else ''}"
    parts.append(base)
    pulled = [f"{x}" for x in (h.get("pulled") or {}).values() if x]
    pt = [hhmm(p.get("t")) for p in (h.get("pulled") or {}).values() if isinstance(p, dict) and p.get("t")]
    parts.append(f"ledger {h.get('ledger_rows', 0)} rows" + (f" (pulled {max(pt)})" if pt else "")
                 + ("" if pulled else " (not pulled)"))
    facts = h.get("facts") or {}
    fx = " ".join(f"{k} {hhmm(t)}" for k, t in facts.items())
    for u in h.get("unreachable") or []:
        fx += f" {u} unreachable"
    parts.append("facts " + (fx.strip() or "none"))
    return f"{w.word} plan: " + ", ".join(parts)


def nothing_due_line(plan):
    c = plan.totals.get("counts", {})
    bits = [f"{c[s]} {s}" for s in ("current", "canary-verified", "awaiting-canaries", "soft-stale", "carried",
                                     "class-pending", "to-class", "not-runnable") if c.get(s)]
    s = plan.set or {}
    where = []
    if s.get("round"):
        where.append(f"round {s['round']}")
    elif plan.family == "holt" and s.get("holt_code"):
        where.append(f"bko-holt code {s['holt_code'][:7]}")
    elif s.get("name"):
        where.append(f"set {s['name']}")
    where.append(f"base {plan.header.get('base')}")
    return f"{plan.word.word}: nothing due ({', '.join(bits) or 'no cells'}); {', '.join(where)}"


def each_line(plan):
    """A cell per not-runnable line: each one's reason names what to run for that cell."""
    return plan.family == "img" or getattr(plan.word, "update", False)


def pending_lines(plan):
    """A line for each representative whose PASS will cover other cells, or does already: they don't run."""
    by_rep, due = {}, {c.cell for c in plan.by_status("due")}
    for c in plan.by_status("class-pending"):
        by_rep.setdefault((c.klass, c.rep), []).append(c.cell)
    return [f"class-pending: {', '.join(cs)} ({k}, covered " + (f"if {rep} passes)" if rep in due else f"by {rep}'s PASS)")
            for (k, rep), cs in sorted(by_rep.items(), key=lambda x: str(x[0]))]


def class_lines(plan):
    """What another host's PASS stands for in gate plan PLAN, and what one it runs will."""
    return pending_lines(plan) + [n for n in plan.notes if n.startswith(STANDS)]


def render_plan(plan):
    t = plan.totals
    if not t.get("due"):
        lines = [nothing_due_line(plan)]
        nr = plan.by_status("not-runnable")
        if each_line(plan):
            lines += [f"not runnable: {c.cell} ({'; '.join(c.reasons)})" for c in nr]
        elif nr:
            why = {}
            for c in nr:
                why.setdefault("; ".join(c.reasons) or "no host can run it", []).append(c.cell)
            for w_, cs in sorted(why.items(), key=lambda x: -len(x[1]))[:3]:
                lines.append(f"not runnable: {', '.join(cs[:6])}{' ...' if len(cs) > 6 else ''} ({cut(w_, 120)})")
        for c in plan.by_status("to-class"):
            lines.append(f"to-class: {c.cell} ({cut('; '.join(c.reasons), 120)})")
        for n in plan.notes:
            if n.startswith(PLAN_NOTES) or "unreachable" in n:
                lines.append("note: " + n)
        lines += [plan.header[k] for k in ("fresh", "sweep") if plan.header.get(k)]
        return "\n".join(lines) + "\n"
    out = [plan_header(plan)]
    noun = NOUN.get(plan.family, "cells")
    gbh = t.get("gb") or {}
    out.append(f"due: {t['due']} of {t.get('cells', len(plan.cells))} {noun}, est. {t['gm']:.1f} gm, "
               f"{fmt_min(t['wall_s'])} wall, {sum(gbh.values()):.1f} GB"
               + (" (" + ", ".join(f"{h} {x:.1f}" for h, x in gbh.items()) + ")" if gbh else ""))
    due = plan.by_status("due")
    w1 = max([len(c.cell) for c in due] + [10])
    w3 = max([len(c.rule or "") for c in due] + [8])
    for c in due:
        why = "; ".join(c.reasons) or "-"
        run = f"  [running {c.running}]" if c.running else ""
        out.append(f"  {c.cell:<{w1}}  {c.host:<8} {c.rule or '-':<{w3}}  {cut(why, 110)}  "
                   f"{c.est.get('gm', 0):.1f} gm  {c.est.get('src', '')}{run}")
    out += pending_lines(plan)
    car = plan.by_status("carried")
    for (rule, why), cs in grouped(car, lambda c: (c.rule, cut("; ".join(c.reasons), 90))):
        out.append(f"carried: {names(cs)} ({rule}: {why})")
    aw = plan.by_status("awaiting-canaries")
    if aw:
        out.append(f"awaiting canaries: {len(aw)} ({', '.join(c.cell for c in aw[:8])}"
                   + (" ..." if len(aw) > 8 else "") + f"): {aw[0].reasons[-1] if aw[0].reasons else ''}")
    cv = plan.by_status("canary-verified")
    soft = plan.by_status("soft-stale")
    beside = [c.cell for c in due if c.rule == "stale:beside"]
    if soft or beside:
        parts = [f"{names(cs, 4)}: {why}" for (why,), cs in grouped(soft, lambda c: (cut(c.reasons[0] if c.reasons else "", 70),))]
        out.append(f"soft-stale: {len(soft)}" + (" (" + "; ".join(parts) + ")" if parts else "")
                   + (f"; beside this run: {', '.join(beside)}" if beside else ""))
    for c in plan.by_status("to-class"):
        out.append(f"to-class: {c.cell} ({cut('; '.join(c.reasons), 110)})")
    if plan.header.get("panel"):
        out.append(plan.header["panel"])
    nr = plan.by_status("not-runnable")
    tail = f"current: {len(plan.by_status('current'))}"
    if cv:
        tail += f"   canary-verified: {len(cv)}"
    if nr and each_line(plan):
        tail += "\n" + "\n".join(f"not runnable: {c.cell} ({'; '.join(c.reasons)})" for c in nr)
    elif nr:
        tail += "   not runnable: " + "; ".join(f"{c.cell} ({cut('; '.join(c.reasons), 70)})" for c in nr[:6]) \
                + (f"; +{len(nr) - 6} more" if len(nr) > 6 else "")
    out.append(tail)
    if plan.unmapped:
        out.append("unmapped: name them in a spec or in policy.unmapped_ignore: " + ", ".join(plan.unmapped[:20]))
    for n in plan.notes:
        out.append("note: " + n)
    out += [plan.header[k] for k in ("fresh", "sweep") if plan.header.get(k)]
    if plan.word.plan:
        out.append("plan only: nothing started, nothing written")
    return "\n".join(out) + "\n"


# --- the run report ----------------------------------------------------------------------

def _when(t):
    return t if isinstance(t, (int, float)) else parse_utc(t)


def sweep_line(policy, last, now):
    """R27, on every report and nothing-due line.  LAST: run.last_sweep's document, or None.  A sweep
    is due every policy.sweep.days until shadow_days after the first complete one, then every
    then_days.  A hand-run family All doesn't count."""
    sw = (policy or {}).get("sweep") or {}
    t = _when((last or {}).get("t"))
    tried = (last or {}).get("tried")
    since = ""
    if tried:
        at, days = _when(tried.get("t")) or 0, sw.get("days", 7)
        since = f"; last tried {str(tried.get('ended') or tried.get('t'))[:10]}, incomplete: {sweep_lacks(tried)}"
        if now - at <= days * 86400:
            since += f" (`t2 SweepTest2 rest` runs what it lacks, until {time.strftime('%Y-%m-%d', time.gmtime(at + days * 86400))})"
    if not t:
        return f"sweep: SweepTest2 never {'finished' if tried else 'ran'}, due now" + since
    first = _when(last.get("first_t")) or t
    days = sw.get("days", 7)
    if now > first + float(sw.get("shadow_days", 14)) * 86400:
        days = sw.get("then_days", days)
    ago = int((now - t) // 86400)
    return (f"sweep: SweepTest2 last ran {time.strftime('%Y-%m-%d', time.gmtime(t))} ({ago} days ago), "
            f"due in {max(days - ago, 0)} days") + since


def sweep_lacks(doc):
    """What the sweep of an incomplete sweep.json lacks: its cells without a result first."""
    miss = sorted((str(m) for m in doc.get("missing") or ()), key=lambda m: "with no decisive row" not in m)
    return cut("; ".join(miss) or "?", 240)


def fresh_line(fam, cells, rows, policy, now, head_sha256=None):
    """How many of CELLS (a family's, all of them) have no PASS by a run of their own in the last
    policy.sweep.then_days, and the oldest of the others: a sweep would run them all.  Whatever the
    rule of that run; a class or carried PASS ran nothing here.  With HEAD_SHA256 (the ctx's) a row
    counts by the planner's committed rule: also one of an uncommitted copy whose files HEAD has now."""
    days = ((policy or {}).get("sweep") or {}).get("then_days", 14)
    newest = dict.fromkeys(cells, "")
    for r in rows or ():
        if r.get("cell") in newest and r.get("kind") == "run" and r.get("verdict") == "PASS" \
                and r.get("valid") is True and (r.get("t") or "") > newest[r["cell"]] \
                and (r.get("committed") is True or head_sha256 is not None and copies.committed_ok(r, head_sha256)):
            newest[r["cell"]] = r["t"]
    ran = {c: max(int((now - (parse_utc(t) or now)) // 86400), 0) for c, t in newest.items() if t}   # (a run's NOW is its start)
    stale = sum(1 for d in ran.values() if d >= days)
    never = len(newest) - len(ran)
    noun = NOUN.get(fam, "cells")
    line = f"fresh: {stale + never} of {len(newest)} {noun} have no PASS by a run of their own in {days} days"
    if never:
        line += f" ({never} never had one)"
    if ran:
        old = max(sorted(ran), key=ran.get)
        line += f"; the oldest is {old}'s, {ran[old]} days ago"
    return line


def wear_lines(wear):
    """wear: {host: {disk: {model, window_bytes, ours_bytes, today_bytes[, kept_bytes]}}} (no
    serials).  kept_bytes, the part of our jobs' a failed run's state kept wrote (iolog.sh's
    keep=), is real wear: it stays in the total, and the line says how much of it it was."""
    out = []
    for h in sorted(wear or {}):
        for d in sorted(wear[h] or {}):
            x = wear[h][d] or {}

            def g(k):
                v = x.get(k)
                return f"{v / GB:.2f} GB" if isinstance(v, (int, float)) else "?"
            model = f" ({x['model']})" if x.get("model") else ""
            kb = x.get("kept_bytes")
            kept = f"; {kb / GB:.2f} GB of it a failed run's state kept or a job's SSD scratch" if isinstance(kb, (int, float)) and kb > 0 else ""
            out.append(f"{h} {d}{model}: run window {g('window_bytes')} (diskstats, all writers), our jobs "
                       f"{g('ours_bytes')} (wear tags{kept}), today {g('today_bytes')} (SMART)")
    return out or ["wear: no disk figures (facts or wear logs unreachable)"]


# --- RAM peaks over the reservation ------------------------------------------------------------
# A row's extra.reserve_gib is [DISK, MEM] (MEM may be null), the cmp-run.sh --reserve its job ran
# under; nothing enforces a reservation, so a job that outgrows its DISK GiB of /mnt/bko-ram goes
# unseen until a neighbour hits ENOSPC (gate:holt, 2026-11-17).  A row without the field (an old
# row, img's) is never checked.  Where each family's reservation comes from:
RESERVE_FIX = {
    "gate": 'raise "reserve" or set "peak_reserve" in gate/layers.json',
    "stic": "raise the --reserve DISK in testvm/stictest1/{name}/check.sh",
    "holt": "raise its D in testvm/holttest1d/ram-sizes.tsv (ram-size.sh)",
    "guest": 'the next run sizes D from this peak (1.1 x + 0.25 GiB); if that is past "ram_gib_max" '
             '(classes.json policy.guest), raise it',
}
KIB_PER_GIB = 1048576


def reserve_gib(row):
    """The DISK GiB of ROW's extra.reserve_gib, or None when it records none."""
    r = (row.get("extra") or {}).get("reserve_gib") if isinstance(row, dict) else None
    if isinstance(r, (list, tuple)) and r and isinstance(r[0], (int, float)) and not isinstance(r[0], bool):
        return float(r[0])
    return None


def over_reserve(row):
    """(peak GiB, reserved GiB) when ROW's RAM peak is over the DISK GiB it reserved, else None."""
    peak, d = row.get("ram_peak_kib") if isinstance(row, dict) else None, reserve_gib(row)
    if d is None or not isinstance(peak, int) or isinstance(peak, bool) or peak <= 0:
        return None
    return (peak / KIB_PER_GIB, d) if peak > d * KIB_PER_GIB else None


def gib_pair(peak, d):
    """PEAK and D as GiB text that never reads the same figure twice: one decimal, else two,
    else MiB (a peak within a few MiB of D)."""
    for f in ("{:.1f}", "{:.2f}"):
        a, b = f.format(peak), f.format(d)
        if a != b:
            return a + " GiB", b + " GiB"
    return f"{peak * 1024:.0f} MiB", f"{d * 1024:.0f} MiB"


def run_rows(rr, ledger=()):
    """(row, its cell's entry) of each run row this run wrote for RR's cells, ids looked up in LEDGER."""
    by_id = {r.get("id"): r for r in ledger or () if isinstance(r, dict)}
    # Only rows this run (or its retries) wrote: an adopted cell lists another run's row, and
    # that run's report has already noted it.
    mine = {rr.get("run")} | {f"{rr.get('run')}-r{a}" for a in range(2, 10)}
    seen = set()
    for c in rr.get("cells") or ():
        if c.get("outcome") == "adopted":
            continue
        for i in c.get("rows") or ():
            rid = i.get("id") if isinstance(i, dict) else i
            row = by_id.get(rid) or (i if isinstance(i, dict) else None)
            if not row or rid in seen or row.get("kind", "run") != "run":
                continue
            if rr.get("run") and row.get("run") and row.get("run") not in mine:
                continue
            seen.add(rid)
            yield row, c


def reserve_notes(rr, ledger=()):
    """A note for each run row of RR's cells whose RAM peak is over the reservation its job ran under."""
    out = []
    for row, c in run_rows(rr, ledger):
        o = over_reserve(row)
        if o is None:
            continue
        cell = row.get("cell") or c.get("cell") or "?"
        fam, _, name = cell.partition(":")
        peak, d = gib_pair(*o)
        fix = RESERVE_FIX.get(fam)
        out.append(f"over its RAM reservation: {cell} on {row.get('host') or c.get('host') or '?'} peaked {peak}, "
                   f"reserved {d} (cmp-run.sh --reserve)"
                   + (": " + fix.format(name=name.split("@")[0].split("+")[0]) if fix else ""))
    return out


def check_notes(rr, ledger=()):
    """A note for each run row of RR's cells with checks that weren't made: those its last PASS made
    (extra.needs_gone, a HARNESS row: rows_holt.py, img.py), and what HoltTest itself said it
    couldn't check (extra.harness_notes, its "note: harness:" lines; such a run may have passed)."""
    out = []
    for row, c in run_rows(rr, ledger):
        ex, at = row.get("extra") or {}, f"{row.get('cell') or c.get('cell')} on {row.get('host') or c.get('host') or '?'}"
        if ex.get("needs_gone"):
            out.append(f"{at}: no verdict for {', '.join(ex['needs_gone'])}, which its last PASS had: no PASS until it is back, "
                       "its check or judge changed, or needs-gone.json accepts it")
        out += [f"{at}: a check not made: {n}" for n in ex.get("harness_notes") or ()]
    return out


def budget_binds(bind_from, now=None):
    """policy.budget.bind_from: null warns only; a date (YYYY-MM-DD or a UTC time) binds from then
    on ("warn for two weeks, then bind")."""
    if not bind_from:
        return False
    t = parse_utc(bind_from + "T00:00:00Z" if len(str(bind_from)) == 10 else bind_from)
    return bool(t) and (now or time.time()) >= t


def run_bytes(rr):
    """{host: GB} this run's jobs wrote: the cells' gb when a runner gives it, else the wear
    tags' sums (rr["wear"][HOST][DISK]["ours_bytes"], R22)."""
    per = {}
    for c in rr.get("cells", ()):
        if c.get("host") and c.get("gb") is not None:
            per[c["host"]] = per.get(c["host"], 0.0) + float(c["gb"] or 0)
    for h, disks in (rr.get("wear") or {}).items():
        if h in per:
            continue
        vals = [d.get("ours_bytes") for d in (disks or {}).values() if isinstance(d, dict)]
        vals = [v for v in vals if isinstance(v, (int, float))]
        if vals:
            per[h] = sum(vals) / GB
    return per


def budget_lines(rr, policy, sweep=False, ledger=(), now=None, update=False):
    """Budget warnings (1.9, R22): this run's jobs per host (their wear tags), and the day's
    Test2 jobs per host (the ledger's rows of today, other runs', plus this run's).  Other
    sessions' writes count in neither: SMART's day figure is on the wear line, never acted on.
    The run line is the true total; rr's write_allowed ({host: {cell: bytes}}, holt's write
    allowances) and write_kept ({host: bytes} failed runs' state wrote as it was kept, the
    jobs.log lines' keep=) add how much of it the stop rule left out."""
    b = (policy or {}).get("budget") or {}
    run_gb = b.get("update_gb", 40) if update else b.get("sweep_gb" if sweep else "run_gb", 2)
    day_gb = b.get("day_gb", 50)
    bind = b.get("bind_from")
    mode = ("binds" if budget_binds(bind, now) else f"warn only until {bind}") if bind else \
        "warn only (bind_from not set)"
    out = []
    per = run_bytes(rr)
    allowed = rr.get("write_allowed") or {}     # {host: {cell: bytes}}: holt's write allowances
    allow_gb = rr.get("write_allow_gb") or {}   # {cell: GB}
    kept = rr.get("write_kept") or {}           # {host: bytes}: failed runs' state, kept
    for h, x in sorted(per.items()):
        if x > run_gb:
            line = f"budget: {h} wrote {x:.2f} GB in this run's jobs, over {run_gb} GB ({mode})"
            kb = kept.get(h)
            if isinstance(kb, (int, float)) and kb > 0:
                line += (f"; {min(kb / GB, x):.2f} GB of it a failed run's kept state or a job's SSD scratch on /bkoscratch, "
                         "which the stop rule doesn't count")
            mine = {c: v for c, v in (allowed.get(h) or {}).items() if isinstance(v, (int, float)) and v > 0}
            if mine:
                cells = ", ".join(f"{c}'s {allow_gb[c]:g} GB" if isinstance(allow_gb.get(c), (int, float)) else c
                                  for c in sorted(mine))
                # (the allowed bytes are the runner's last poll of jobs.log, the total the cells'
                # or the final wear figures: never more of it than the total)
                line += (f"; {min(sum(mine.values()) / GB, x):.2f} GB of it within the write allowance of {cells}, "
                         "which the stop rule doesn't count")
            out.append(line)
    day = time.strftime("%Y-%m-%d", time.gmtime(now or time.time()))
    daily = dict(per)
    mine = {rr.get("run")} | {f"{rr.get('run')}-r{a}" for a in range(2, 10)}
    for r in ledger or ():
        if not str(r.get("t") or "").startswith(day) or not str(r.get("run") or "").startswith("t2"):
            continue
        if r.get("run") in mine:
            continue   # this run's: in PER, from its wear tags
        vals = [v for v in (r.get("wear") or {}).values() if isinstance(v, (int, float))]
        if vals and r.get("host"):
            daily[r["host"]] = daily.get(r["host"], 0.0) + sum(vals) / GB
    for h, x in sorted(daily.items()):
        if x > day_gb:
            out.append(f"budget: {h}: Test2's jobs wrote {x:.1f} GB today, over {day_gb} GB a day ({mode})")
    return out


def render_report(rr, plan, ledger=(), policy=None, now=None, head_sha256=None):
    """rr: a runner's RunResult as a dict (contract 1.9's runner API)."""
    now = now or time.time()
    h = plan.header if plan else {}
    s = (plan.set if plan else None) or {}
    hosts = rr.get("hosts") or (sorted({c.get("host") for c in rr.get("cells", ()) if c.get("host")}))
    head = (f"{rr.get('word') or (plan.word.word if plan else '?')} report: run {rr.get('run')}, "
            f"word \"{plan.word.text if plan else rr.get('word')}\", base {h.get('base', '?')}"
            + (f" + {h['uncommitted']} uncommitted" if h.get("uncommitted") else "")
            + f", copy {rr.get('copy') or h.get('copy') or '?'}"
            + (f", round {s['round']}" if s.get("round") else "")
            + (f", bko-holt code {s['holt_code'][:7]}" if s.get("holt_code") else "")
            + f", hosts {' '.join(hosts) or '-'}")
    out = [head]
    hs = harness_stop_line((policy or {}).get("stop"))   # (T2_HARNESS_STOP: never the policy's own number)
    if hs:
        out.append(hs)
    seen = set()
    cells = rr.get("cells") or []
    by_id = {r.get("id"): r for r in ledger or ()}
    wc = max([len(c.get("cell", "")) for c in cells] + [len(pc.cell) for pc in (plan.cells if plan else ())] + [10])
    for c in cells:
        seen.add(c.get("cell"))
        rows = c.get("rows") or []
        rid = rows[-1] if rows else "-"
        if isinstance(rid, dict):
            rid = rid.get("id", "-")
        gbs = c.get("gb")
        if gbs is None:     # the wear pulled in for this cell's rows
            tags = {t: v for i in rows for t, v in ((by_id.get(i.get("id") if isinstance(i, dict) else i) or {}).get("wear") or {}).items()
                    if isinstance(v, (int, float))}
            gbs = sum(tags.values()) / GB if tags else None
        out.append(f"  {c.get('outcome', 'ran'):<8} {c.get('cell', ''):<{wc}} {shown(c) or '-':<10} "
                   f"{c.get('rule') or '-':<16} {cut('; '.join(c.get('reasons') or []), 70) or '-'}  "
                   f"{float(c.get('gm') or 0):.1f} gm  {'-' if gbs is None else f'{float(gbs):.2f}'} GB  "
                   f"{c.get('host') or '-'}  {rid}")
    if plan:
        for pc in plan.cells:
            if pc.cell in seen:
                continue
            why = pc.rule or pc.status
            out.append(f"  {'skipped':<8} {pc.cell:<{wc}} {'-':<10} {why:<16} "
                       f"{cut(pc.status + (': ' + '; '.join(pc.reasons) if pc.reasons else ''), 70)}")
    for block in rr.get("blocks") or ():
        out.append(str(block).rstrip("\n"))
    stops = rr.get("stops") or []
    out.append("stops: " + ("; ".join(stops) if stops else "none"))
    mine = [c for c in cells if c.get("outcome") != "adopted"]   # (an adopted cell's row is another run's)
    rows = [r for c in mine for r in (c.get("rows") or [])] + list(rr.get("derived") or [])
    by = {}
    for c in mine:
        for _ in c.get("rows") or []:
            by[c.get("host") or "?"] = by.get(c.get("host") or "?", 0) + 1
    if rr.get("derived"):
        by["mac"] = by.get("mac", 0) + len(rr["derived"])
    out.append(f"rows: {len(rows)} written" + (" (" + ", ".join(f"{k} {v}" for k, v in sorted(by.items())) + ")"
                                               if by else ""))
    for n in (plan.notes if plan else ()):
        if n.startswith(("due after", "no longer due", "dropped after", "verdict changed", "debian13+oneshot",
                         "disk differs", "fingerprint rules", "not in any spec", "not in a bare", "bko-rescue ", STANDS)):
            out.append("note: " + n)
    for n in rr.get("notes") or ():
        out.append("note: " + str(n))
    out += ["note: " + n for n in check_notes(rr, ledger) + reserve_notes(rr, ledger)]
    out += ["note: " + n for n in flip_notes(ledger, [rr.get("run")]) + recurring(ledger, [rr.get("run")])]
    fam = rr.get("family") or (plan.family if plan else None)
    sweep = bool(plan and getattr(plan.word, "sweep", False))   # SweepTest2's budget only
    update = bool(plan and getattr(plan.word, "update", False))     # an update round's
    out += budget_lines(rr, policy, sweep, ledger, now, update=update)
    if fam:
        if h.get("fresh"):      # (the plan's line, with the run's rows)
            out.append(fresh_line(fam, [c.cell for c in plan.cells] + list(h.get("others") or ()), ledger, policy, now,
                                  head_sha256))
        out.append(sweep_line(policy, rr.get("last_sweep"), now))
    out += wear_lines(rr.get("wear"))
    return "\n".join(out) + "\n"


# --- what changed at an unchanged key, and what came back -----------------------------------------

DECISIVE = ("PASS", "FAIL", "FLAKY-FAIL")
_ATTEMPT = re.compile(r"-r\d\Z")


def _base_run(run):
    return _ATTEMPT.sub("", run or "")


def _input_diff(a, b, group):
    x, y = (a.get("inputs") or {}).get(group) or {}, (b.get("inputs") or {}).get(group) or {}
    return [(n, x.get(n), y.get(n)) for n in sorted(set(x) | set(y)) if x.get(n) != y.get(n)]


def _soft_says(a, b):
    """(text, [(guest, old generation, new generation)]) of what differs in soft and plumbing:
    a host fact is a bare name, a guest's generation or fine fingerprint has "G:"."""
    soft = _input_diff(a, b, "soft")
    host = [d for d in soft if ":" not in d[0]]
    guest = [d for d in soft if ":" in d[0]]
    plumb = _input_diff(a, b, "plumbing")
    bits = []
    if host:
        bits.append("host soft inputs differ (" + ", ".join(d[0] for d in host) + ")")
    if guest:
        bits.append("the fingerprint may miss an input (" + ", ".join(d[0] for d in guest) + ")")
    if plumb:
        bits.append("plumbing differs (" + ", ".join(d[0] for d in plumb) + ")")
    gens = [(d[0].split(":", 1)[0], (d[1] or "").replace("gen:", ""), (d[2] or "").replace("gen:", ""))
            for d in guest if d[0].endswith(":generation")]
    return "; ".join(bits) or "soft and plumbing inputs are the same", gens


def verdict_flips(rows, run_ids):
    """For each decisive row of RUN_IDS (or HARNESS/LOST, on their own lines), the newest earlier
    decisive valid row at the same cell and key from another run.  Returns dicts:
      {kind: verdict | harness | needs, cell, prev, now, ids: [prev id, now id], text,
       guest_gens: [(guest, generation before, generation after)], flake: bool}
    guest_gens is for the conductor: tool_guest pkgdiff G GENa GENb."""
    run_ids = {_base_run(r) for r in run_ids or ()}
    order = sorted((r for r in rows or () if isinstance(r, dict) and r.get("cell")),
                   key=lambda r: (r.get("t") or "", r.get("id") or ""))
    prior, out = {}, []     # {(cell, key): the newest decisive valid row of another run}
    for r in order:
        mine = _base_run(r.get("run")) in run_ids
        verdict = r.get("verdict")
        k = (r.get("cell"), r.get("key"))
        if mine and r.get("kind") == "run" and (verdict in DECISIVE or verdict in ("HARNESS", "LOST")):
            p = prior.get(k)
            if p is not None:
                flake = "known-flake" in (r.get("class"), p.get("class"))
                tag = " (known flake)" if flake else ""
                ids = [p.get("id"), r.get("id")]
                says, gens = _soft_says(p, r)
                was, now = shown(p), shown(r)
                base = {"cell": r["cell"], "prev": was, "now": now, "ids": ids, "guest_gens": gens,
                        "flake": flake}
                if now != was:
                    if verdict in ("HARNESS", "LOST"):
                        out.append(dict(base, kind="harness", text=f"{verdict.lower()} result at an unchanged key: {r['cell']} "
                                        f"{was} to {now} ({ids[0]}, {ids[1]}){tag}: {says}"))
                    else:
                        out.append(dict(base, kind="verdict", text=f"new verdict at an unchanged key: {r['cell']} "
                                        f"{was} to {now} ({ids[0]}, {ids[1]}){tag}: {says}"))
                elif (p.get("needs") or {}) != (r.get("needs") or {}) and verdict in DECISIVE:
                    out.append(dict(base, kind="needs", text=f"needs differ at an unchanged key: {r['cell']} ({ids[0]}, {ids[1]})"))
        if not mine and r.get("kind") in ("run", "carried", "class") and verdict in DECISIVE and r.get("valid") is True:
            prior[k] = r
    return out


def fails_of(row, by_id):
    """What ROW failed with: its fails, or for a FLAKY-FAIL without any (one of before 2026-12-23, or
    GuestTest2's) those of the attempt it is the rerun of."""
    return row.get("fails") or (by_id.get((row.get("extra") or {}).get("rerun_of")) or {}).get("fails") or []


def flip_notes(rows, run_ids):
    """A line for each cell of RUN_IDS whose verdict changed at an unchanged key (verdict_flips), with
    what the failing run failed with: a cell that failed and then passed is no plain PASS.  Of a
    guest cell only a PASS after a FAIL: its key doesn't hold the guest's own state, so an update's
    news makes a FAIL there as a matter of course."""
    by_id = {r.get("id"): r for r in rows or () if isinstance(r, dict)}
    out = []
    last = {f["cell"]: f for f in verdict_flips(rows, run_ids) if f["kind"] == "verdict"}   # (attempt 2's after attempt 1's)
    for f in last.values():
        if f["now"] != "PASS" and f["cell"].startswith("guest:"):
            continue
        failed = by_id.get(f["ids"][1 if f["now"] != "PASS" else 0]) or {}
        fails = fails_of(failed, by_id)
        out.append(f["text"] + ("; it failed with: " + cut(fails[0], 120) + (f" (and {len(fails) - 1} more)" if len(fails) > 1 else "")
                                if fails else ""))
    return out


RECUR_DAYS = 30
# (a count of lines or fields that differ, whichever they are, names no cause)
NO_CAUSE = re.compile(r"(?:logs|the dumps differ): [0-9]+ (?:lines|fields)\b")


def _same_text(s):
    """A failure text without what differs from run to run: sums, PIDs, times, counts."""
    return " ".join(re.sub(r"[0-9]+", "#", re.sub(r"\b[0-9a-f]{7,}\b", "#", str(s))).split())[:160]


def _guest(row):
    """The guest of ROW's cell, whatever the family and variant (a gate layer: the layer)."""
    return str(row.get("cell") or "").partition(":")[2].split("@")[0].split("+")[0]


def recurring(rows, run_ids, days=RECUR_DAYS):
    """The failures of RUN_IDS that came back: a line for each text (_same_text) that failed on the
    same guest in another run, at most DAYS before, when that cell passed in between.  Run after
    run over one bug, with no PASS between them, is no recurrence."""
    ids = {_base_run(r) for r in run_ids or ()}
    runs = [r for r in rows or () if isinstance(r, dict) and r.get("kind") == "run" and r.get("valid") is True
            and r.get("verdict") in DECISIVE and parse_utc(r.get("t")) is not None]
    mine = sorted((r for r in runs if _base_run(r.get("run")) in ids and r["verdict"] != "PASS"),
                  key=lambda r: (r["t"], r.get("id") or ""))
    by_id = {r.get("id"): r for r in rows or () if isinstance(r, dict)} if mine else {}
    guests = {_guest(r) for r in mine}
    failed, passed = {}, {}         # {(guest, text): [other runs' rows]}, {cell: [when it passed]}
    for r in runs:
        if _guest(r) not in guests:
            continue
        if r["verdict"] != "FAIL":  # (a FLAKY-FAIL: its rerun passed)
            passed.setdefault(r["cell"], []).append(r["t"])
        if r["verdict"] != "PASS" and _base_run(r.get("run")) not in ids:
            for f in fails_of(r, by_id):
                failed.setdefault((_guest(r), _same_text(f)), []).append(r)
    out, said = [], set()
    for r in mine:
        for f in fails_of(r, by_id):
            k = (_guest(r), _same_text(f))
            if k in said or NO_CAUSE.search(str(f)):
                continue
            before = sorted((b for b in failed.get(k, ()) if 0 < parse_utc(r["t"]) - parse_utc(b["t"]) <= days * 86400
                             and any(b["t"] <= p < r["t"] for p in passed.get(b["cell"], ()))), key=lambda b: (b["t"], b.get("id") or ""))
            if not before:
                continue
            said.add(k)
            b, n = before[-1], len({_base_run(x.get("run")) for x in before})
            out.append(f"recurring on {k[0]}: {cut(f, 120)}: {r['cell']} ({r.get('id')}), and before it {b['cell']} on {b['t'][:10]} "
                       f"({b.get('id')})" + (f", {n} runs since {before[0]['t'][:10]}" if n > 1 else "") + ", with a PASS in between")
    return out[:20] + ([f"recurring: {len(out) - 20} more failures that came back"] if len(out) > 20 else [])


def render_composite(children, flips, totals, coverage, policy):
    """BkoTest2's and SweepTest2's report.
    children  [{word, run, exit, text (the child's report or one line), gm, wall_s, gb {host: x}}]
    flips     verdict_flips()'s list (a "pkgdiff" text in one is printed under it)
    totals    {word, run, gm, wall_s, gb {host: x}, stops [text], last_sweep, now}: gm, wall_s and gb
              default to the children's sums
    coverage  [line]: printed as "coverage: LINE"
    """
    t = totals or {}
    kids = list(children or ())
    gm = t.get("gm", sum(float(c.get("gm") or 0) for c in kids))
    wall = t.get("wall_s", sum(int(c.get("wall_s") or 0) for c in kids))
    per = dict(t.get("gb") or {})
    if not per:
        for c in kids:
            for h, x in (c.get("gb") or {}).items():
                per[h] = per.get(h, 0.0) + float(x or 0)
    out = [f"{t.get('word', 'composite')} report: run {t.get('run', '?')}"]
    hs = harness_stop_line((policy or {}).get("stop"))
    if hs:
        out.append(hs)
    for c in kids:
        out.append(f"== {c.get('word', '?')} {c.get('run') or '-'} (exit {c.get('exit', '-')})")
        out.append(str(c.get("text") or "not run").rstrip("\n"))
    out.append("== the whole run")
    out.append(f"total: {float(gm):.1f} gm, {fmt_min(wall)} wall, "
               + (", ".join(f"{h} {float(x):.2f} GB" for h, x in sorted(per.items())) or "0 GB"))
    stops = t.get("stops") or []
    out.append("stops: " + ("; ".join(stops) if stops else "none"))
    said = "\n".join(str(c.get("text") or "") for c in kids)
    for f in flips or ():
        if isinstance(f, dict) and not f.get("pkgdiff") and f["text"] in said:
            continue        # (its family's report says it: flip_notes)
        out.append(f["text"] if isinstance(f, dict) else str(f))
        if isinstance(f, dict) and f.get("pkgdiff"):
            out.append("  " + str(f["pkgdiff"]))
    for line in coverage or ():
        line = str(line)
        out.append(line if line.startswith("coverage:") else "coverage: " + line)
    out.append(sweep_line(policy, t.get("last_sweep"), t.get("now") or time.time()))
    return "\n".join(out) + "\n"


def word_of(plan):
    return plan.word.word if plan else words.FAMILY_WORD.get("stic")
