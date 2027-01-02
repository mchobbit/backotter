"""The morning's report: at most LINES lines, and one phone message.

Each test is compared with its own result before this night, in the ledger, whoever ran it: so a
night of other guests than last night's says nothing wrong.  An update is no test: an update's row
is never "the result before".
"""

import os
import time

from . import CYCLE_DAYS, DAY, Refused, data

LINES = 30
NEW_MAX = 8                 # new failures with a line of their own
WIDTH = 150
LOW_GB = 150
FAILS = ("FAIL", "FLAKY-FAIL")
NO_RESULT = ("NOT-RUN", "SKIPPED", "BLOCKED", "INCOMPLETE", "REFUSED", "ERROR", "UNKNOWN")


def cut(text, n=WIDTH):
    text = " ".join(str(text).split())
    return text if len(text) <= n else text[:n - 3] + "..."


def names(xs, n=6):
    """`a, b, c and 4 more`."""
    xs = list(xs)
    return ", ".join(xs[:n]) + (f" and {len(xs) - n} more" if len(xs) > n else "")


def before(rows, runs):
    """{cell: its newest test row that none of RUNS gave}."""
    tests, _ = data.by_cell([r for r in rows if r.get("run") not in runs])
    return {c: xs[0] for c, xs in tests.items()}


def classify(results, prev, planned):
    """{new, known, fixed, passed, waiting, trouble, notrun} of RESULTS {cell: summary row} beside PREV
    {cell: ledger row}; PLANNED: the cells the night meant to test.  Each of them is in one group ("fixed" is a
    part of "passed"): a verdict that this file doesn't know says nothing of the guest, so it is trouble."""
    from t2lib import batchreport, report
    out = {k: [] for k in ("new", "known", "fixed", "passed", "waiting", "trouble", "notrun")}
    for cell, r in sorted(results.items()):
        v, why = r.get("verdict"), r.get("reason") or ""
        p = prev.get(cell)
        was = report.shown(p) if p else None
        if v == "PASS":
            out["passed"].append(cell)
            if was in FAILS:
                out["fixed"].append(cell)
        elif v == "TO-CLASS":
            out["waiting"].append(cell)
        elif v in FAILS:
            same = was in FAILS and batchreport.head(batchreport._row_reason(p)) == batchreport.head(why)
            out["known" if same else "new"].append((cell, why if was not in FAILS or same else f"{why} (before: {batchreport._row_reason(p)})"))
        elif v in NO_RESULT:
            out["notrun"].append(cell)
        else:
            out["trouble"].append((cell, why if v in ("HARNESS", "LOST") else f"{v or 'no verdict'}: {why or 'no reason given'}"))
    out["notrun"] = sorted(set(out["notrun"]) | (set(planned) - set(results)))
    return out


def results(nt, rows=()):
    """{cell: summary row} of the night's tests (the update's own rows are no tests): the last result of a
    cell, and why it has none where it has none.  A batch that was cut off has no summary: ROWS, the
    ledger's, say what of it ended."""
    from t2lib import batchreport, report
    out = {}
    for ph in ("try", "try2", "boot", "boot2", "test", "test2"):
        p = nt.doc["phases"].get(ph) or {}
        got = nt.ops.summary(p["batch"]) if p.get("batch") else []
        if p.get("batch") and not got:
            runs = set(nt.ops.batch_runs(p["batch"]))
            got = [{"cell": r["cell"], "verdict": report.shown(r), "reason": batchreport._row_reason(r)}
                   for r in sorted((r for r in rows if r.get("kind") == "run" and r.get("run") in runs), key=lambda r: str(r.get("t")))]
        for r in got:
            c = r.get("cell")
            if c in (None, "", "-") or (c in out and r.get("verdict") in NO_RESULT):
                continue
            out[c] = r
    return out


def by_reason(whys, most=4):
    """`a, b: why; c: another` of {guest: why}, the reason with the most guests first."""
    groups = {}
    for g, w in sorted(whys.items()):
        groups.setdefault(w, []).append(g)
    parts = [f"{names(gs, 4)}: {w}" for w, gs in sorted(groups.items(), key=lambda x: (-len(x[1]), x[0]))]
    return "; ".join(parts[:most]) + ("; ..." if len(parts) > most else "")


def standing(rows, store, tonight):
    """The line on the guests of earlier nights that were merged and not published, or None.  TONIGHT: the
    night's own merges, which have a line of their own."""
    if store is None:
        return "Merged, not published, from earlier nights: can't tell, the store's list can't be read"
    left = {g: x for g, x in data.unpublished(rows, store).items() if g not in tonight}
    if not left:
        return None
    return f"Merged on an earlier night, still not published: {len(left)} (" + names(
        [g + time.strftime(" %Y-%m-%d", time.localtime(t)) + (", in the store but not its latest" if at == "there" else "")
         for g, (t, _, at) in sorted(left.items(), key=lambda x: -x[1][0])], 5) + ")"


def behind(ops, commit, paths=(), repo=None, ref="refs/remotes/origin/main"):
    """How many commits REF has that COMMIT lacks (of PATHS), or None: can't tell."""
    if not commit:
        return None
    rc, text = ops.git("rev-list", "--count", "--no-merges", f"{commit}..{ref}", *(["--", *paths] if paths else []), repo=repo)
    return int(text) if rc == 0 and text.isdigit() else None


def said(n, what="behind"):
    return "can't tell" if n is None else "up to date" if n == 0 else f"{n} commit{'s' if n != 1 else ''} {what}"


def programs(ops, facts, holt=None):
    """[line]: the promoted programs and the published images beside main and the forks' own branch."""
    f = facts.get(data.MAIN_HOST) or next((x for x in facts.values() if x), None) or {}
    bins = ((f.get("sets") or {}).get("bko-bin") or {}).get("commits") or {}
    parts = []
    for fork in ("restic", "rustic"):
        c = bins.get(f"linux/{fork}-bko")
        c = c.get("commit") if isinstance(c, dict) else c
        n = behind(ops, c, repo=os.path.expanduser(f"~/git/{fork}"), ref="refs/remotes/origin/backotter")
        parts.append(f"{fork}-bko {said(n)}")
    parts.append(f"bko-holt {said(behind(ops, holt, ('holt',)))}")
    parts.append(f"bko-rescue {said(behind(ops, ((f.get('rescue_bin') or {}).get('commits') or {}).get('linux'), ('rescue',)))}")
    imgs = f.get("images") or {}
    got = {p: behind(ops, (d or {}).get("holt_commit"), ("holt", "rescue", "stick")) for p, d in imgs.items()}
    if not got or None in got.values():
        line = "can't tell" if not got else "can't tell for " + ", ".join(sorted(p for p, n in got.items() if n is None))
    else:
        line = said(max(got.values())) + (f" ({min(got.values())} the best platform)" if min(got.values()) != max(got.values()) else "")
    return ["Programs against their branches: " + ", ".join(parts),
            f"Rescue images against main (holt, rescue, stick): {line}"]


def cycle(nt, rows):
    """How many of the guests that can run had each of their tests in the last CYCLE_DAYS days, by the ledger."""
    now = nt.ops.now()
    tests, _ = data.by_cell(rows)
    want = nt.doc.get("runnable") or {}
    fresh = {c for c, xs in tests.items() if now - data.began(xs[0]) < CYCLE_DAYS * DAY}
    full = sum(1 for cs in want.values() if set(cs) <= fresh)
    some = sum(1 for cs in want.values() if set(cs) & fresh)
    return (f"The cycle: {full} of {len(want)} guests had all their tests in the last {CYCLE_DAYS} days, "
            f"{some - full} more had some of them")


def build(nt):
    """([line], message)."""
    ops, doc = nt.ops, nt.doc
    day = time.strftime("%a %Y-%m-%d", time.strptime(doc["date"], "%Y%m%d"))
    end = time.strftime("%H:%M", time.localtime(doc.get("finished") or ops.now()))
    title = f"NightOtter, night of {day}" + (f" ({doc['name'][9:]})" if len(doc["name"]) > 8 else "")
    outcome, why = doc.get("outcome"), doc.get("reason")
    hosts = doc.get("hosts") or ops.hosts()
    head = [f"{title}: " + {
        "done": f"done at {end}", "skipped": f"skipped: {cut(why)}", "blocked": cut(why, 250),
        "refused": f"ended at {end}, but {cut(why, 250)}", "unfinished": f"ended at {end}, unfinished: {cut(why, 250)}",
        "stopped": f"stopped by hand at {end}, for good: {cut(why)}"}.get(outcome, f"cut off at {end}: {cut(why)}")]
    if doc.get("commit"):
        n = behind(ops, doc["commit"])
        head.append(f"Version tested: {doc['commit'][:9]}, {said(n, 'behind main')}")
    body, short = [], []
    if doc.get("choice"):
        try:
            rows = ops.ledger()
        except Refused as e:
            rows = None
            body.append(f"No comparison: {cut(e)}")
        planned = [c for g in doc["choice"]["guests"] for c in g["cells"]] + list(doc["choice"]["extras"])
        res = results(nt, rows or ())
        k = classify(res, before(rows or [], set(nt.runs())), planned)
        body.append(f"Passed: {len(k['passed'])} of {len(planned)} tests" + (f"; fixed since their last run: {names(k['fixed'])}" if k["fixed"] else ""))
        if rows is not None:
            body.append(f"New failures: {len(k['new'])}")
            body += ["  " + cut(f"{c}: {w or 'no reason given'}") for c, w in k["new"][:NEW_MAX]]
            if len(k["new"]) > NEW_MAX:
                body.append(f"  and {len(k['new']) - NEW_MAX} more: {names([c for c, _ in k['new'][NEW_MAX:]], 5)}")
            if k["known"]:
                body.append(f"Known failures, the same as before: {len(k['known'])} ({names([c for c, _ in k['known']])})")
        else:
            bad = k["new"] + k["known"]
            body.append(f"Failures, new or known: {len(bad)} ({names([c for c, _ in bad])})")
        if k["waiting"]:
            body.append(f"Waiting for you to accept log lines: {len(k['waiting'])} ({names(k['waiting'])})")
        if k["trouble"]:
            body.append(cut(f"The test system failed, not the guest: {len(k['trouble'])} ({names([c for c, _ in k['trouble']], 4)}): {k['trouble'][0][1]}"))
        if k["notrun"]:
            body.append(f"Not run: {len(k['notrun'])} ({names(k['notrun'])})")
        merged, pub, no = nt.merged(rows or []), doc.get("publish") or {}, doc.get("not_updated") or {}
        body.append(f"Guests updated: {len(merged)}" + (f" ({names(sorted(merged), 8)})" if merged else ""))
        fell = {g: w for g, w in no.items() if g not in merged and w != "nothing new" and "leaves it out" not in w and not w.startswith("held")}
        if fell:
            body.append(cut(f"Not updated: {len(fell)} ({by_reason(fell)})", 300))
        store = ops.store_list()
        # (the store's word goes before the night's: a publish whose answer was lost may have ended well)
        yes = sorted(g for g, gen in merged.items() if (data.where_is(store, g, gen) == "latest" if store is not None else pub.get(g) == "yes"))
        if merged:
            body.append(f"Published: {len(yes)}; copied to Bigfoot: {cut(doc.get('push') or 'no', 90)}")
            nope = {g: (pub.get(g) or "no: the night ended before it")[4:] if pub.get(g) != "yes" else "the store has another latest now"
                    for g in merged if g not in yes}
            if nope:
                body.append(cut(f"Not published: {len(nope)} ({by_reason(nope)})", 300))
        late = doc.get("late") or {}
        for v, text in (("yes", "Published, merged on an earlier night"), ("no", "Merged on an earlier night, still not published")):
            got = {g: w[4:] for g, w in late.items() if w.startswith(v) and (v == "yes" or g not in merged)}
            if got:
                body.append(cut(f"{text}: {len(got)} ({names(got, 8) if v == 'yes' else by_reason(got)})", 300))
        if rows is not None:
            line = standing(rows, store, {**merged, **{g: 1 for g, w in late.items() if w != "yes"}})
            body += [cut(line, 300)] if line else []
        if rows is not None:
            body.append(cycle(nt, rows))
        short = [f"{len(k['passed'])} passed", f"{len(k['new'])} new failures" + (f" ({names([c for c, _ in k['new']], 4)})" if k["new"] else ""),
                 f"{len(k['known'])} known", f"{len(k['waiting'])} waiting for log lines", f"{len(k['notrun'])} not run",
                 f"{len(merged)} guests updated, {len(yes)} published"]
        if k["trouble"]:
            short.insert(3, f"{len(k['trouble'])} test system faults")
    tail = programs(ops, ops.facts(hosts), ops.promoted_holt())
    free = ops.free_gb(hosts)
    low = [f"{h} {free[h]:.0f} GB" for h in hosts if free.get(h) is not None and free[h] < LOW_GB]
    none = [h for h in hosts if free.get(h) is None]
    if low:
        tail.append(f"WARNING: less than {LOW_GB} GB free on /bkoscratch: {', '.join(low)}")
    if none:
        tail.append(f"Free space: can't tell for {', '.join(none)}")
    tail.append(f"Details: {nt.dir}")
    notes = [cut(f"Note: {n}") for n in doc.get("notes") or []]
    room = LINES - len(head) - len(body) - len(tail)
    if len(notes) > room:
        notes = notes[:max(0, room - 1)] + ([f"and {len(notes) - max(0, room - 1)} more notes in night.json"] if room > 0 else [])
    lines = (head + body + notes + tail)[:LINES]
    msg = head[0] + ". " + (", ".join(short) + ". " if short else "") + (f"Little room: {', '.join(low)}. " if low else "") \
        + f"Report: {os.path.join(nt.dir, 'report.txt')}"
    return lines, msg
