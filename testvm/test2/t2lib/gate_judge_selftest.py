"""gate:selftest's row, beside its two needs: which tests and steps failed, what was skipped, and
on which controller it ran.

A file of its own, as gate_judge_rescue.py is: gate_judge.py is a judge input of every gate layer.
Pure but for controller(), which describes this machine."""

import json
import platform
import re

from . import short_host
from .gate_judge import TEXT_MAX, cut, tail

NAMED = 20              # a row's fails (ledger.REASONS_MAX)
ROOM = TEXT_MAX - 50    # cut_off's, in a fail after "t2-self-test: exit 124: timed out after 5400 s; "
UNUSUAL = "unusual skips"
BAD = (("failures", "FAIL"), ("errors", "ERROR"), ("unexpected", "UNEXPECTED SUCCESS"))
# A failed test file's line in t2 self-test's output: "     test_x.py: exit 1", or, told as it
# ends, "     FAIL    12.3 s (CPU 9.8 s) test_x.py: exit 1".
FILE = re.compile(r"^ {5}(?:FAIL +[\d.]+ s (?:\(CPU [\d.]+ s\) )?)?(\S+\.py)( \(alone: .*?\))?: exit (-?\d+)")
WALL = re.compile(r" \([\d.]+ s\)(?=: )")
# Skips to expect: what is asked for by hand or doesn't apply, and what a Mac hasn't (a test for the
# farm's hosts).  Another reason (no bash 4, no bko-rescue built) is a test that this controller
# should run and doesn't, and so is one that Homebrew's tools would run.
KNOWN = {"": re.compile(r"\bOG2_\w+=1|refreshes now|has no /run fallback|an aarch64 machine would"),
         "Darwin": re.compile(r"^(?!.*Homebrew).*(Linux|GNU|/proc\b|flock|test hosts|farm|Bigfoot|util-linux|lsblk|sfdisk|dosfstools|"
                              r"e2fsprogs|objcopy|ELF|user namespace|libxcrypt|grub-script-check|rest-server|shellcheck|pykickstart|"
                              r"PATH_MAX|APFS|whiteout)")}


def lines_of(text):
    """The unit tests' record (T2_SELFTEST_TESTS), a line of JSON each, with the time it was written ("at"):
    t2's unit_tests writes how many files there are, and each file's exit once its process has gone and
    nobody holds its output; its UNIT_RUNNER a line at the start of each file's process and one with its
    results at the end, which a process that dies doesn't write.  A torn line is left out."""
    out = []
    for line in (text or "").splitlines():
        try:
            r = json.loads(line)
        except ValueError:
            continue
        if isinstance(r, dict):
            out.append(r)
    return out


def records(text):
    """The record's results: a line per test file's process that came to its end."""
    return [r for r in lines_of(text) if not {"started", "files", "exit"} & set(r)]


# The states of a test file.  LEFT: its results are in, and t2 waits for it all the same: its process hasn't
# gone, or a child that it left holds its output (the record can't tell which).
WAITS, RUNS, LEFT, ENDED, DIED = "waits", "runs", "left", "ended", "died"


def state(started=None, results=None, exit=None):
    """A test file's state, by which of its lines are there (none while it waits for its turn).  Its runner
    exits 0 or 1, after its results."""
    if exit is not None:
        return ENDED if results and exit in (0, 1) else DIED
    return LEFT if results else RUNS if started is not None else WAITS


def cut_off(text, limit):
    """What a self-test that was ended at LIMIT, its time limit, hadn't done, by its record as it stood
    then: the test files that it waited for, the longest first (one that hangs is the first; on a slow
    machine they are young), and after them those that died; of each as many as ROOM has, at least one.
    A line of LIMIT or later is left out: it may be the limit's own doing, whose TERM ends a file's process
    before t2's, and t2 can still tell of it.  (A line without a time, as an older t2 wrote it, counts.)"""
    of, files = "?", {}
    for r in lines_of(text):
        if r.get("at", 0) >= limit:
            continue
        if "files" in r:
            of = r["files"]
            continue
        k = next((k for k in ("started", "exit") if k in r), "results")
        files.setdefault((r.get("dir"), r.get("file"), r.get("mode")), {})[k] = r.get(k, True)
    by = {k: state(**f) for k, f in files.items()}
    age = {k: limit - f.get("started", limit) for k, f in files.items()}
    name = lambda k: f"{k[1]}{' (alone)' if k[2] == 'alone' else ''}"
    waited = [f"{name(k)} ({age[k]:.0f} s{'; results in, not gone' if by[k] == LEFT else ''})"
              for k in sorted(files, key=lambda k: (-age[k], k[1:])) if by[k] in (RUNS, LEFT)]
    died = [f"{name(k)} (exit {f['exit']})" for k, f in files.items() if by[k] == DIED]
    done = sum(s in (ENDED, DIED) for s in by.values())
    some = lambda names, n: ", ".join(names[:n]) + (f" and {len(names) - n} more" if n < len(names) else "")

    def words(w, d):
        return f"{done} of {of} test files done; " + (
            "waited for " + some(waited, w) if waited else "the steps after them weren't" if done == of else "none was running") + (
            "; died: " + some(died, d) if died else "")
    w, d = len(waited), len(died)
    while len(words(w, d)) > ROOM and max(w, d) > 1:
        w, d = (w - 1, d) if w >= d else (w, d - 1)
    return words(w, d)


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
        if rc == 124:       # a limit: its first line says so (gate.selftest_results), the last three needn't
            timed_out, _, rest = text.partition("\n")
            own = [f"{suite}: exit 124: {timed_out}" + (" | " + tail(rest, 1) if rest.strip() else "")]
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
