"""gate:holt's judge: gate_judge.holt_outcome's needs, and what holt's tests left unchecked.

To cargo a test that returns early has passed, and an ignored one is a number.  holt's tests say
more, in cargo test's output (holt/README.md, `tests/suite.rs` and after it): the first prints a
marker with why, and the line of an ignored one has its reason.  holt_outcome() reads both, FAILs
the layer for a test that checked nothing where none should ("skips"), for an ignored one that
hides something ("pinned": it pins no open bug docs/audit-ledger.md knows, or the bug is fixed)
and for a bug open there that none pins, asks that the backup store's tests passed where they
have all they need ("backup-store"), writes both to the row (extra.skipped, extra.ignored)
and says in the note what is new since the layer's last PASS.

A file of its own, as gate_judge_rescue.py is: gate_judge.py, whose rules it starts from, is a
judge input of every gate layer, and a change here makes only gate:holt due.
Pure, as gate_judge.py is: the unit tests feed it real output.
"""

import collections
import re

from . import AUDIT_LEDGER, gate_judge
from .gate_judge import cut, verdict_of

# holt/tests/common/skip.rs's line, wherever in a line of output it starts: with one test thread
# it comes after "test NAME ... ".
SKIPPED = re.compile(r"BKO-HOLT-TEST-SKIPPED: (\S+): (.*)$")
IGNORED = re.compile(r"^test (\S+) \.\.\. ignored(?:, (.*))?$")
RESULT = re.compile(r"^test (\S+) \.\.\. (ok|FAILED)$")
# An open bug's id at the start of an ignored test's reason, holt/tests/suite.rs's kind()'s:
# docs/audit-ledger.md's, or OtterGrind2's key.  holt-test.sh finds the tests to run by the same.
BUG = re.compile(r"(og2 [0-9a-f]{16}|[a-z][a-z0-9]*-[0-9]+): ")
ROW = re.compile(r"^\| ([a-z][a-z0-9]*-[0-9]+) \| `([^`]+)` \|[^|]*\|[^|]*\| *([^|]*?) *\|", re.M)

# The tests that may check nothing in a step of holt-test.sh, by its log, and who runs them.
SKIPS_OK = {
    "cargo-test.log": {
        "bs2_plan_jobs": "BackShot2's tier 0, on its jobs (BS2_PLAN_JOBS)",
        "redacted_dumps_plan_the_same": "the redact-corpus step (BKO_HOLT_DUMPS)",
        "redacted_plan_documents_leave_nothing": "the redact-corpus step (BKO_HOLT_DUMPS)",
        "load::unflag::tests::kernel_flags_cleared_as_root": "gate:holt-root (holt-root.sh)",
        "a_real_repository_from_backup_to_scan": "the backup-store step (BKO_HOLT_TEST_RUSTIC)",
        "bko_rescue_reads_the_scan": "the backup-store step (BKO_HOLT_TEST_RESCUE)",
    },
    "backup-store.log": {},
    "pinned.log": {},
    "golden.log": {},
    "redact-corpus.log": {},
}
SPEC_TEST = "load::codes::tests::the_spec_lists_every_code"      # holt-test.sh --no-spec leaves it out


def skipped(text):
    """{test: why} of the tests that said they checked nothing in TEXT, a cargo test's output."""
    out = {}
    for line in (text or "").splitlines():
        m = SKIPPED.search(line)
        if m:
            out.setdefault(m.group(1), cut(m.group(2)))
    return out


def ignored(text):
    """[(test, why it is ignored)] of TEXT, a cargo test's output, in its order."""
    return [(m.group(1), (m.group(2) or "").strip()) for m in map(IGNORED.match, (text or "").splitlines()) if m]


def kind(why):
    """What an ignored test's reason WHY says, by the rule of holt/tests/suite.rs's kind():
    ("pinned", the open bug's id), ("root", None), ("by-hand", None), or (None, None)."""
    m = BUG.match(why)
    if m:
        return "pinned", m.group(1)
    if why.startswith("root only: "):
        return "root", None
    if why.startswith(("needs BKO_", "run by ")):
        return "by-hand", None
    return None, None


def by_kind(tests):
    """extra.ignored of TESTS (ignored()): {kind: [a pin's bug, another's name]}, "other" the
    ones whose reason says no kind."""
    out = {}
    for name, why in tests:
        k, bug = kind(why)
        out.setdefault(k or "other", []).append(bug or name)
    return {k: sorted(v) for k, v in sorted(out.items())}


def own(test):
    """TEST's own name, one of a kind among holt's ignored tests (suite.rs)."""
    return test.rsplit("::", 1)[-1]


def open_findings(text):
    """{(id, its test's own name)} of docs/audit-ledger.md's rows (TEXT) but those "fixed on ..."."""
    return {(bug, own(test)) for bug, test, status in ROW.findall(text or "") if not status.startswith("fixed on")}


def pinned(step, logs, dirty=False):
    """(what is wrong, where the pins and the ledger's open rows differ) with the ignored tests of LOGS:
    each must say why, in a form kind() knows, and each that pins a bug must pin an open one of the
    ledger's and have failed again in STEP, the run of them alone; and each open row must have its
    pin.  With uncommitted files in holt/ (DIRTY) the row's change may be uncommitted too: that is
    no failure, but the run is no commit's."""
    tests = ignored(logs.get("cargo-test.log"))
    pins = {t: kind(why)[1] for t, why in tests if kind(why)[0] == "pinned"}
    bad = [f"{own(t)} is ignored for no reason holt/tests/suite.rs knows: {why or 'none'}" for t, why in tests if not kind(why)[0]]
    n = gate_judge.parse_cargo(logs.get("cargo-test.log"))["ignored"]
    if n != len(tests):
        bad.append(f"cargo test counts {n} ignored tests and names {len(tests)}")
    known = open_findings(logs.get("audit-ledger.md"))
    lost = [f"{own(t)} pins {bug}, no open finding of {AUDIT_LEDGER} with that test" for t, bug in pins.items()
            if not bug.startswith("og2 ") and (bug, own(t)) not in known]       # (OtterGrind2's: suite.rs)
    lost += [f"{bug} is open in {AUDIT_LEDGER}, and no ignored test {t} pins it (close its row, or put the test back)"
             for bug, t in sorted(known - {(bug, own(t)) for t, bug in pins.items()})]
    ran = [m.groups() for m in map(RESULT.match, (logs.get("pinned.log") or "").splitlines()) if m]
    bad += [f"{own(t)} passes: {bug} is fixed (drop its #[ignore], close its row in {AUDIT_LEDGER}), or the test is too lax"
            for t, bug in pins.items() if (t, "ok") in ran]
    none = [own(t) for t in pins if t not in {t for t, _ in ran}]
    if none:
        why = "didn't run" if step is None else f"skipped: {step['note']}" if step["rc"] == "skip" else f"exit {step['rc']}"
        bad.append(f"{len(none)} of {len(pins)} have no result ({why}): {', '.join(none[:3])}" + (" ..." if none[3:] else ""))
    return (bad, lost) if dirty else (bad + lost, [])


def backup_store(step, log):
    """What is wrong with STEP, holt-test.sh's backup-store with its output LOG, or None: cargo-test
    lets two of its tests check nothing because this one runs them."""
    if step is None:
        return "didn't run"
    if step["rc"] == "skip":
        return f"skipped: {step['note']}"
    c = gate_judge.parse_cargo(log or "")
    if step["rc"] == 0 and c["results"] and not c["failed"]:
        return None
    if c["failed_tests"]:
        return f"{c['failed']} failed: " + ", ".join(c["failed_tests"][:8])
    return c["errors"][0] if c["errors"] else f"exit {step['rc']}, {c['results']} test binaries reported"


def holt_outcome(steps, logs, diff, raw_tsv=None, info=None, last=None, dirty=False):
    """gate:holt's outcome: gate_judge.holt_outcome's; "skips": every test that checked nothing
    is one of SKIPS_OK's for its step; "backup-store" (backup_store()); and "pinned" (pinned(); DIRTY: holt/ has uncommitted
    files).  LAST: the layer's newest valid PASS row, whose
    ignored and skipped tests this run's are compared with, in the note and in short in .say
    (gate.run_one: the cell's reasons).  The lists of a cargo test
    that failed are neither kept nor compared: a test binary that crashed gave only part of
    its own.  INFO's no_spec (holt-test.sh --no-spec): the codes weren't compared with the
    protocol, so the row can't stand for the commit that has them."""
    o = gate_judge.holt_outcome(steps, logs, diff, raw_tsv, info)
    found, wrong = {}, []
    for log, ok in SKIPS_OK.items():
        for test, why in sorted(skipped(logs.get(log)).items()):
            found.setdefault(test, why)
            if test not in ok:
                wrong.append(f"skips: {test} checked nothing: {why}")
    if (info or {}).get("no_spec"):
        found[SPEC_TEST] = cut(info["no_spec"])
        o.invalid = f"holt's codes weren't compared with the protocol: {info['no_spec']}"
    whole = o.needs.get("cargo-test") == "PASS"
    o.needs["skips"] = "FAIL" if wrong else "PASS" if whole else "SKIP"
    why = backup_store(steps.get("backup-store"), logs.get("backup-store.log"))
    o.needs["backup-store"] = "FAIL" if why else "PASS"
    if why:
        wrong.append(f"backup-store: {why}")
    bad, lost = pinned(steps.get("pinned"), logs, dirty) if whole else ([], [])
    o.needs["pinned"] = "FAIL" if bad else "PASS" if whole else "SKIP"
    wrong += [f"pinned: {b}" for b in bad]
    if lost:
        o.invalid = "; ".join(x for x in (o.invalid, "holt/ has uncommitted files, and " + "; ".join(lost[:3])) if x)
    o.fails = (o.fails + [cut(w) for w in wrong])[:20]
    o.verdict = verdict_of(o.needs)
    if whole:
        o.extra["skipped"] = dict(sorted(found.items()))
        o.extra["ignored"] = by_kind(ignored(logs.get("cargo-test.log")))
        new = changes(o.extra, last)
        o.note = cut("; ".join(x for x in (o.note, left_out(o.extra), since(new, last)) if x), 1000)
        o.say = ", ".join(counted(*x[:3]) for x in new) + " since its last PASS" if new else None
    return o


def left_out(extra):
    """What the tests of a row's EXTRA left unchecked, in words."""
    words = (("pinned", "pin an open bug"), ("root", "need root"), ("by-hand", "are run by hand"), ("other", "say no reason"))
    ig, sk = extra["ignored"], extra["skipped"]
    parts = [f"{len(ig[k])} {w}" for k, w in words if ig.get(k)]
    return (f"holt's tests: {sum(map(len, ig.values()))} ignored" + (f" ({', '.join(parts)})" if parts else "")
            + f", {len(sk)} checked nothing" + (f" ({', '.join(t.rsplit('::', 1)[-1] for t in sk)})" if sk else ""))


def changes(extra, last):
    """[("ignored" or "skipped", how many in LAST, a row, how many in EXTRA, which)] where the two differ."""
    was, out = (last or {}).get("extra") or {}, []
    for what, flat in (("ignored", lambda d: [x for v in d.values() for x in v]), ("skipped", list)):
        now = flat(extra[what])
        if was.get(what) is None:       # a row from before the lists were kept: its count, if it has one
            n = (was.get("cargo") or {}).get(what)
            if n is not None and n != len(now):
                out.append((what, n, len(now), ""))
            continue
        a, b = collections.Counter(flat(was[what])), collections.Counter(now)
        which = [(w, sorted(x.elements())) for w, x in (("new", b - a), ("gone", a - b)) if x]
        if which:
            out.append((what, sum(a.values()), len(now), "; ".join(
                f"{w} {', '.join(x[:12])}" + (f" and {len(x) - 12} more" if len(x) > 12 else "") for w, x in which)))
    return out


def counted(what, n, m):
    return f"{what} {n} -> {m}" if n != m else f"{what} {n}, not the same ones"


def since(new, last):
    """changes()'s NEW since LAST, in words, or None."""
    if not new:
        return None
    return (f"since its PASS of {str(last.get('t') or '?')[:10]} on {last.get('host') or '?'}: "
            + "; ".join(counted(*x[:3]) + (f" ({x[3]})" if x[3] else "") for x in new))
