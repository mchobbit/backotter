"""og2's janitor rows (ottergrind2.md §5.1) and the verdict its `fails` keep reads.

ROWS are in testvm/janitor-rules.tsv above the general rules (first match wins:
{HOME}/backotter-work/*-wt would take og2-wt, /bkoscratch/*-wt nothing of ours) since Phase 2
(§18: a file OtterGrind1 syncs and uses waited for it; testvm/og2/phase2/ keeps the rows and
the janitor diff as applied, and the host-check and og2-local rows added since), and the tests check the live
rules against ROWS, the janitor's own parser and the general rules' order, and the live
janitor's og2_verdict() against ours.

`fails` is BackShot2's (janitor bs2_verdict: a case's rows in runs/RUN/*.jsonl); og2's job
dirs say theirs in KEEP/verdict.json (og2-host).  og2_verdict() is what the janitor's
`fails` asks for a unit under /bkoscratch/og2/runs/: PASS (no finding, or HARNESS or
STOPPED: nothing to keep past days=7), FAIL (a finding: held), EXPIRED (a finding's dir
older than FINDING_DAYS, 14: released), None (no verdict.json: the janitor holds it as
triage, as for bs2).
"""

import json
import os
import time

ROWS = (
    ("/bkoscratch/og2/corpus", "infra", "-", "keep", "-", "*", "og2's merged fuzz corpora"),
    ("/bkoscratch/og2/runs/*/*", "record", "days=7,fails", "archive-then-delete", "results", "*",
     "an og2 job's kept dir"),
    # Added after Phase 2: host-check fault-guest's runs, one dir each (hostcheck.py start_line), each
    # kept 14 days: the controller's fault-guest.json names its log, host-check trusts that for 7
    # (MAX_AGE_S) and preflight the HOST.json that follows for 7 more; then to Bigfoot's results set.
    ("/bkoscratch/og2/host-check/*", "record", "days=14", "archive-then-delete", "results", "*",
     "one host-check fault-guest run's result and log"),
    # §5.1 says kind leftover; the janitor's loader allows delete for kind cache only (a plant copy
    # is og2-wt rsynced plus a patch: rebuildable), so cache (phase2/README.md, "Contradictions").
    ("/bkoscratch/og2/plant-*", "cache", "hours=12", "delete", "-", "*", "og2 prove's throwaway copies"),
    ("/bkoscratch/og2/warm/*", "cache", "days=14", "delete", "-", "*", "og2's warm cargo dirs, S4a's plain copies"),
    ("/bkoscratch/og2/vendor/*", "cache", "days=30", "delete", "-", "*", "og2's vendored crates, one dir per lockfile"),
    ("/bkoscratch/og2/cache/*", "cache", "days=30", "delete", "-", "*", "og2-plant's GOMODCACHE and builds"),
    ("{HOME}/backotter-work/og2-wt", "infra", "-", "keep", "-", "*", "OG2_WT, the cycle's frozen copy"),
    # Added after the first farm proofs: one OG2_CARGO=1 test_og2_regress_cargo run left 7.7 GB there.
    ("{HOME}/backotter-work/og2-local/*", "cache", "days=2", "delete", "-", "*",
     "OG2_LOCAL: og2's overlaid copies and cargo dirs of by-hand builds"),
)
FINDING_DAYS = 14
OG2_RUNS = "/bkoscratch/og2/runs/"


def lines():
    return ["\t".join(r) for r in ROWS]


def og2_verdict(unit, now=None):
    """The `fails` verdict of an og2 job dir UNIT (see the module's docstring)."""
    try:
        with open(os.path.join(unit, "verdict.json"), encoding="utf-8") as f:
            v = json.load(f)
    except (OSError, ValueError):
        return None
    verdict = v.get("verdict") if isinstance(v, dict) else None
    if verdict != "FAIL":
        return "PASS" if verdict in ("PASS", "HARNESS", "STOPPED") else None
    now = time.time() if now is None else now
    try:
        age = now - os.stat(os.path.join(unit, "verdict.json")).st_mtime
    except OSError:
        return "FAIL"
    return "EXPIRED" if age > FINDING_DAYS * 86400 else "FAIL"
