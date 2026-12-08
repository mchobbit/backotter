"""Budgets per source per cycle, their rebalance, and the cutoff and wall math
(ottergrind2.md §8.4, §8.5).  Golden values shared with ottergrind2.js live in
testvm/og2/tests/golden/cutoff.json.

Budget items split the spec's sources where their rules differ: S2's `[bb]` P8/P9
(S2bb), S3 (S3bb, all `[bb]`), S4a and S4b (S4bbb), and the replay and minimize
share's VM sub-budget (RMvm, which never gives).  Slot-hours a cycle, at the
planning figure of 144 for a 10 h window:

  S1 52  S2 12  S2bb 6  S3bb 10  S4a 16  S4bbb 10  S5 14  S6 10  RM 10  RMvm 4

Rebalance (§8.5, on by default): an item with no new SIG in each of the last 3
cycles gives half its share to the item with the most new SIGs in the last
cycle, never below 25 % of its own base; `[bb]` items only give; RMvm never
gives; replay and minimize (RM, RMvm) receive nothing (they are not sources).
"""

from . import Og2Error

HOUR = 3600.0
ITEMS = {
    # item: (source, slot-hours, bb)
    "S1": ("S1", 52.0, False),
    "S2": ("S2", 12.0, False),
    "S2bb": ("S2", 6.0, True),
    "S3bb": ("S3", 10.0, True),
    "S4a": ("S4", 16.0, False),
    "S4bbb": ("S4", 10.0, True),
    "S5": ("S5", 14.0, False),
    "S6": ("S6", 10.0, False),
    "RM": ("RM", 10.0, False),
    "RMvm": ("RM", 4.0, False),
}
PLAN_SLOT_HOURS = 144.0
NEVER_GIVES = ("RMvm",)
NEVER_RECEIVES = ("RM", "RMvm")
IDLE_CYCLES = 3
FLOOR = 0.25

CYCLE_HOURS = 12        # decision 6
GRIND_HOURS = 10
CUTOFF_BEFORE_REPORT_S = 13 * HOUR    # freeze 8-9 h, report 2 h, last collect and classify 1 h
HARD_STOP_AFTER_REPORT_S = 1800
CUTOFF_MARGIN_S = 1800  # a job's wall ends at least 30 min before the cutoff


def base():
    return {k: v[1] for k, v in ITEMS.items()}


def source_of(item):
    return ITEMS[item][0]


def is_bb(item):
    return ITEMS[item][2]


def check(budgets):
    bad = [k for k in budgets if k not in ITEMS]
    if bad:
        raise Og2Error(f"budgets: unknown items {', '.join(bad)} (known: {', '.join(ITEMS)})")
    if any((not isinstance(v, (int, float))) or v < 0 for v in budgets.values()):
        raise Og2Error("budgets: slot-hours, not negative")
    return budgets


def scaled(budgets, slot_hours):
    """BUDGETS scaled to a window of SLOT_HOURS (144 at the plan's figure)."""
    f = slot_hours / PLAN_SLOT_HOURS
    return {k: round(v * f, 3) for k, v in budgets.items()}


def rebalance(current, history, base_=None):
    """The next cycle's budgets.  CURRENT: {item: slot-hours}; HISTORY: {item: [new SIGs per cycle,
    oldest first]}.  Returns (new budgets, [(giver, receiver, slot-hours)])."""
    base_ = base_ or base()
    cur = dict(current)
    last = {k: (history.get(k) or [0])[-1] for k in cur}
    takers = [k for k in cur if k not in NEVER_RECEIVES and not is_bb(k) and last[k] > 0]
    if not takers:
        return cur, []
    recv = max(takers, key=lambda k: (last[k], -list(ITEMS).index(k)))
    moves = []
    for k in list(cur):
        if k == recv or k in NEVER_GIVES:
            continue
        h = history.get(k) or []
        if len(h) < IDLE_CYCLES or any(n > 0 for n in h[-IDLE_CYCLES:]):
            continue
        give = min(cur[k] / 2.0, cur[k] - FLOOR * base_.get(k, cur[k]))
        give = round(max(0.0, give), 3)
        if give <= 0:
            continue
        cur[k] = round(cur[k] - give, 3)
        cur[recv] = round(cur[recv] + give, 3)
        moves.append((k, recv, give))
    return cur, moves


# --- cutoff, hard stop, cycles, walls -------------------------------------------------------

def cutoff(report_by):
    """report_by - 13 h (epoch seconds)."""
    return report_by - CUTOFF_BEFORE_REPORT_S


def hard_stop(report_by):
    return report_by + HARD_STOP_AFTER_REPORT_S


def cycles(launch, report_by, cycle_hours=CYCLE_HOURS):
    """(grind hours from launch to the cutoff, whole cycles in them)."""
    h = max(0.0, (cutoff(report_by) - launch) / HOUR)
    return h, int(h // cycle_hours)


def slot_hours(n_cycles, per_cycle=PLAN_SLOT_HOURS):
    return n_cycles * per_cycle


def job_wall(now, share_left_h, slots, cut, max_wall_s=3600):
    """A job's wall in seconds: min(60 min, its item's share left over its slots, cutoff - now - 30 min);
    0 when nothing is left (no grind past the cutoff)."""
    by_share = share_left_h * HOUR / max(1, slots)
    by_cut = cut - now - CUTOFF_MARGIN_S
    return int(max(0.0, min(float(max_wall_s), by_share, by_cut)))
