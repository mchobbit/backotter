"""gate:holt's judge: gate_judge.holt_outcome's needs, and what holt's tests left unchecked.

To cargo a test that returns early has passed, and an ignored one is a number.  holt's tests say
more, in cargo test's output (holt/README.md, `tests/suite.rs` and after it): the first prints a
marker with why, and the line of an ignored one has its reason.  holt_outcome() reads both, FAILs
the layer for a test that checked nothing where none should ("skips"), writes both to the row
(extra.skipped, extra.ignored) and says in the note what is new since the layer's last PASS.

A file of its own, as gate_judge_rescue.py is: gate_judge.py, whose rules it starts from, is a
judge input of every gate layer, and a change here makes only gate:holt due.
Pure, as gate_judge.py is: the unit tests feed it real output.
"""

import collections
import re

from . import gate_judge
from .gate_judge import cut, verdict_of

# holt/tests/common/skip.rs's line, wherever in a line of output it starts: with one test thread
# it comes after "test NAME ... ".
SKIPPED = re.compile(r"BKO-HOLT-TEST-SKIPPED: (\S+): (.*)$")
IGNORED = re.compile(r"^test (\S+) \.\.\. ignored(?:, (.*))?$")

# The tests that may check nothing in a step of holt-test.sh, by its log, and who runs them.
SKIPS_OK = {
    "cargo-test.log": {
        "bs2_plan_jobs": "BackShot2's tier 0, on its jobs (BS2_PLAN_JOBS)",
        "redacted_dumps_plan_the_same": "the redact-corpus step (BKO_HOLT_DUMPS)",
        "redacted_plan_documents_leave_nothing": "the redact-corpus step (BKO_HOLT_DUMPS)",
        "load::unflag::tests::kernel_flags_cleared_as_root": "root, by hand (holt/README.md)",
    },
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
    bug = why.split(": ", 1)[0] if ": " in why else ""
    if re.match(r"og2 [0-9A-Fa-f]{16}\Z" if bug.startswith("og2 ") else r"[a-z].*-[0-9]+\Z", bug):
        return "pinned", bug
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


def holt_outcome(steps, logs, diff, raw_tsv=None, info=None, last=None):
    """gate:holt's outcome: gate_judge.holt_outcome's, and "skips": every test that checked
    nothing is one of SKIPS_OK's for its step.  LAST: the layer's newest valid PASS row, whose
    ignored and skipped tests this run's are compared with, in the note and in short in .say
    (gate.run_one: the cell's reasons).  A cargo test that failed ran only some of the test
    binaries: its lists are neither kept nor compared.  INFO's no_spec (holt-test.sh --no-spec):
    the codes weren't compared with the protocol, so the row can't stand for the commit that
    has them."""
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
