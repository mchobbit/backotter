"""gate:selftest's row, beside its two needs: which tests and steps failed, what was skipped, and
on which controller it ran.

A file of its own, as gate_judge_rescue.py is: gate_judge.py is a judge input of every gate layer.
Pure but for controller(), which describes this machine."""

import json
import platform
import re

from . import short_host
from .gate_judge import cut

NAMED = 20              # a row's fails (ledger.REASONS_MAX)
UNUSUAL = "unusual skips"
BAD = (("failures", "FAIL"), ("errors", "ERROR"), ("unexpected", "UNEXPECTED SUCCESS"))
# A failed test file's line in t2 self-test's output: "     test_x.py: exit 1", or, told as it
# ends, "     FAIL    12.3 s (CPU 9.8 s) test_x.py: exit 1".  A process that draws the tests' cases
# (t2's UNIT_WARM) has a line of its own.
FILE = re.compile(r"^ {5}(?:FAIL +[\d.]+ s (?:\(CPU [\d.]+ s\) )?)?(\S+\.py|BackShot2's cases \d+/\d+)( \(alone: .*?\))?: exit (-?\d+)")
WALL = re.compile(r" \([\d.]+ s\)(?=: )")
# Skips to expect: what is asked for by hand or doesn't apply, and what a Mac hasn't (a test for the
# farm's hosts).  Another reason (no bash 4, no bko-rescue built) is a test that this controller
# should run and doesn't, and so is one that Homebrew's tools would run.
KNOWN = {"": re.compile(r"\bOG2_\w+=1|refreshes now|has no /run fallback|an aarch64 machine would"),
         "Darwin": re.compile(r"^(?!.*Homebrew).*(Linux|GNU|/proc\b|flock|test hosts|farm|Bigfoot|util-linux|lsblk|sfdisk|dosfstools|"
                              r"e2fsprogs|objcopy|ELF|user namespace|libxcrypt|grub-script-check|rest-server|shellcheck|pykickstart|"
                              r"PATH_MAX|APFS|whiteout)")}


def records(text):
    """The unit tests' record (T2_SELFTEST_TESTS: t2's UNIT_RUNNER appends a line per test
    file's process), a torn line left out."""
    out = []
    for line in (text or "").splitlines():
        try:
            r = json.loads(line)
        except ValueError:
            continue
        if isinstance(r, dict):
            out.append(r)
    return out


def failed_tests(recs):
    """["FAIL: test_x.C.test_y", ...]: each test once, its failed subtests as a count."""
    ids = {}
    for r in recs:
        for k, word in BAD:
            for i in r.get(k) or ():
                test = i.split(" (", 1)[0]          # (a subtest's "(n=1)"; "setUpClass (test_x.C)" stays whole)
                ids.setdefault((word, test if "." in test else i), []).append(i)
    return [f"{w}: {i[0]}" + (f" and {len(i) - 1} more of its subtests" if len(i) > 1 else "") for (w, _), i in ids.items()]


def failed_lines(text, recs):
    """What else a self-test's output says failed: a test file with no failed test in RECS (it
    died, or its tests couldn't be found), and the steps after the unit tests."""
    told = {(r.get("file"), r.get("mode")) for r in recs if any(r.get(k) for k, _ in BAD)}
    out = []
    for line in (text or "").splitlines():
        m = FILE.match(line)
        if m and (m.group(1).rsplit("/", 1)[-1], "alone" if m.group(2) else "pool") not in told:
            out.append(f"{m.group(1)}{m.group(2) or ''}: exit {m.group(3)}, no test named")
        elif line.startswith("FAIL ") and not line.startswith("FAIL unit tests"):
            out.append(WALL.sub("", line[5:]).strip())
    return list(dict.fromkeys(out))         # (a file is named twice where it is told as it ends)


def unusual_skips(recs, system):
    """{reason: tests} of the skips that KNOWN doesn't expect on SYSTEM (platform.system()'s)."""
    out = {}
    for r in recs:
        for why, n in (r.get("skipped") or {}).items():
            if not any(KNOWN[k].search(why) for k in ("", system) if k in KNOWN):
                out[why] = out.get(why, 0) + n
    return dict(sorted(out.items(), key=lambda x: (-x[1], x[0])))


def controller():
    """The machine this runs on: the row's host is "mac" on every controller, and its key has the
    platform alone (keys.CONTROLLER)."""
    return {"name": short_host(), "platform": f"{platform.system()} {platform.machine()}", "python": platform.python_version()}


def tell(o, results, recs, system=None):
    """O, gate_judge.selftest_outcome's of RESULTS ({suite: (rc, output)}), with every failed test
    and step in its fails, the tests, skips and unusual skips in extra.selftest, and a note for
    the last."""
    fails = []
    for suite, (rc, text) in results.items():
        if rc == 0:
            continue
        own = [f for f in o.fails if f.startswith(suite + ": ")]
        named = (failed_tests(recs) if suite == "t2-self-test" else []) + failed_lines(text, recs)
        # exit 1 is "something failed", which NAMED says; any other (a limit, a crash) is news itself
        fails += named if rc == 1 and named else own + named
    o.fails = [cut(f) for f in fails]
    st = {"tests": sum(r.get("run") or 0 for r in recs), "skipped": sum(sum((r.get("skipped") or {}).values()) for r in recs)}
    if len(o.fails) > NAMED:
        st["fails"] = o.fails[:200]
        o.fails = o.fails[:NAMED - 1] + [f"and {len(fails) - NAMED + 1} more: extra.selftest.fails"]
    odd = unusual_skips(recs, system or platform.system())
    if odd:
        st["unusual"] = {cut(k, 120): n for k, n in list(odd.items())[:30]}
        o.note = cut(f"{UNUSUAL}: {sum(odd.values())} tests: " + "; ".join(f"{k} ({n})" for k, n in odd.items()))
    o.extra["selftest"] = st
    return o
