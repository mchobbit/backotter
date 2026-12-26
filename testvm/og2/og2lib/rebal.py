"""The per-cycle rebalance, wired (ottergrind2.md §8.5 "Rebalance (on)"): `og2 dispatch` and `og2 grind`
(and `og2 dispatch --dry`'s plan) start from the budgets the previous cycle used and rebalance them
with budgets.rebalance() over each item's new SIGs (dedup's `new`) in the earlier cycles of the
same launch.

The earlier cycles of RUN `PREFIX-cN` are the run dirs OG2_ROOT/runs/PREFIX-cM, M < N, whose dedup
ran (new-sigs.json there); a run named otherwise (the freeze's `og2-LABEL-freeze`, `og2-dry-cN`'s
none) has no history and keeps its budgets.  A cycle's new SIGs per item: new-sigs.json's
{SOURCE/TARGET: [SIGs]} mapped to items by that run's own jobs (results.jsonl: item, source,
target), else by the catalog (jobs.CATALOG, whose targets are unique within a source), else the
source when it is an item (S1, S5, S6).  The budgets a cycle used are written to its run dir
(budgets.json: base, budgets, moves, history) by the live dispatch; the next cycle starts from
them (items it does not grind start from the base).  Only the items being ground (after
--sources) take part, so nothing is given to or taken from an item that is not running.
"""

import os
import re

from . import budgets as B, jobs as J, og2_root, read_json, read_jsonl, write_json

FILE = "budgets.json"
RUN_RE = re.compile(r"^(?P<prefix>.+)-c(?P<cycle>\d+)$")


def runs_dir(root=None):
    return os.path.join(root or og2_root(), "runs")


def earlier_runs(run, root=None):
    """[(cycle, run)] of RUN's launch before it, oldest first; [] for a run not named PREFIX-cN."""
    m = RUN_RE.match(run or "")
    if not m:
        return []
    prefix, cyc = m.group("prefix"), int(m.group("cycle"))
    out = []
    try:
        names = os.listdir(runs_dir(root))
    except OSError:
        return []
    for n in names:
        mm = RUN_RE.match(n)
        if mm and mm.group("prefix") == prefix and int(mm.group("cycle")) < cyc \
                and os.path.isdir(os.path.join(runs_dir(root), n)):
            out.append((int(mm.group("cycle")), n))
    return sorted(out)


def _catalog_map():
    m = {}
    for item, units in J.CATALOG.items():
        src = B.source_of(item) if item in B.ITEMS else item
        for u in units:
            m.setdefault((src, u.get("target")), item)
    return m


def new_by_item(run, root=None):
    """{item: new SIGs} of RUN (dedup's new-sigs.json), or None when its dedup did not run."""
    d = os.path.join(runs_dir(root), run)
    newby = read_json(os.path.join(d, "new-sigs.json"))
    if not isinstance(newby, dict):
        return None
    own = {}
    for r in read_jsonl(os.path.join(d, "results.jsonl")):
        j = r.get("job") or {}
        if j.get("item"):
            own.setdefault((j.get("source"), j.get("target")), j["item"])
    cat = _catalog_map()
    sigs = {}
    for key, ss in newby.items():
        src, _, tgt = key.partition("/")
        item = own.get((src, tgt)) or cat.get((src, tgt)) or (src if src in B.ITEMS else None)
        if item:
            sigs.setdefault(item, set()).update(ss or ())
    return {k: len(v) for k, v in sigs.items()}


def history(run, items, root=None):
    """({item: [new SIGs per earlier cycle, oldest first]}, [the runs counted])."""
    hist = {k: [] for k in items}
    used = []
    for _, r in earlier_runs(run, root):
        nb = new_by_item(r, root)
        if nb is None:
            continue
        used.append(r)
        for k in items:
            hist[k].append(nb.get(k, 0))
    return hist, used


def previous_budgets(run, root=None):
    """(the budgets the latest earlier cycle used, its run) or (None, None)."""
    for _, r in reversed(earlier_runs(run, root)):
        doc = read_json(os.path.join(runs_dir(root), r, FILE))
        if isinstance(doc, dict) and isinstance(doc.get("budgets"), dict):
            return {k: float(v) for k, v in doc["budgets"].items()}, r
    return None, None


def plan(run, base_shares, root=None, enabled=True):
    """This cycle's budgets: {base, budgets, moves [(giver, receiver, slot-hours)], history, runs, from,
    enabled}.  BASE_SHARES: the items being ground at their base (the workflow's budgets, after
    --sources)."""
    base_ = {k: float(v) for k, v in base_shares.items()}
    out = {"run": run, "base": base_, "budgets": dict(base_), "moves": [], "history": {}, "runs": [],
           "from": None, "enabled": bool(enabled)}
    if not enabled:
        return out
    prev, frm = previous_budgets(run, root)
    cur = {k: (prev[k] if prev and k in prev else v) for k, v in base_.items()}
    hist, used = history(run, list(base_), root)
    new, moves = B.rebalance(cur, hist, base_) if used else (cur, [])
    out.update(budgets=new, moves=[list(m) for m in moves], history=hist, runs=used, **{"from": frm})
    return out


def record(run, info, root=None):
    """INFO (plan()'s) into RUN's dir: the next cycle starts from its budgets."""
    d = os.path.join(runs_dir(root), run)
    os.makedirs(d, exist_ok=True)
    write_json(os.path.join(d, FILE), info)
    return os.path.join(d, FILE)


def say_lines(info):
    """Human lines for the dispatch log (none when nothing to say)."""
    if not info.get("enabled"):
        return ["og2: rebalance off (--no-rebalance): the budgets as given"]
    if not info.get("runs"):
        return []
    lines = [f"og2: rebalance over {len(info['runs'])} earlier cycle(s) ({' '.join(info['runs'])})"
             + (f", from {info['from']}'s budgets" if info.get("from") else "")
             + (": no move" if not info["moves"] else "")]
    for g, r, h in info["moves"]:
        lines.append(f"og2: rebalance: {g} gives {h:g} slot-hours to {r}")
    return lines
