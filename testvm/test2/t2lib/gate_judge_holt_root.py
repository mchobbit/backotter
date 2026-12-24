"""gate:holt-root's judge: how holt-root.sh's output becomes the layer's needs and verdict.

A file of its own, as gate_judge_rescue.py is: gate_judge.py, whose parsers it uses, is a
judge input of every gate layer, and a change here makes only gate:holt-root due.
Pure, as gate_judge.py is: the unit tests feed it real output.
"""

import re

from .gate_judge import Outcome, parse_cargo, tail

TEST = re.compile(r"^test (\S+) \.\.\. (.*)$")
RESULT = re.compile(r"(?:^|\W)(ok|FAILED)$")
IDLE = re.compile(r"BKO-HOLT-TEST-SKIPPED: (\S+): (.*)$", re.M)     # holt/tests/common/skip.rs's line


def results(lines):
    """{test: "ok" or "FAILED"} of a libtest run on one thread: it prints a test's name before
    the test runs and its result after, so a line of a child's may stand between the two."""
    out, name = {}, None
    for line in lines:
        m = TEST.match(line)
        if m:
            name, line = m.group(1), m.group(2)
        r = RESULT.search(line.rstrip())
        if name and r:
            out[name], name = r.group(1), None
    return out


def said(log, test):
    """Why TEST failed: its panic's message (the first line and the last two), in what libtest
    shows of its output."""
    m = re.search(r"^---- %s stdout ----\n(.*?)(?=^---- |^failures:$|\Z)" % re.escape(test), log, re.S | re.M)
    lines = [x.strip() for x in (m.group(1) if m else "").splitlines() if x.strip() and not x.startswith("note: ")]
    lines = lines[next((i + 1 for i, x in enumerate(lines) if " panicked at " in x), 0):]
    return " ".join(lines if len(lines) < 4 else lines[:1] + [".."] + lines[-2:]) or "it failed"


def holt_root_outcome(steps, files, info=None):
    """gate:holt-root from holt-root.sh's steps.tsv (parse_steps) and its outputs ({name: text}): a
    need for the build and one for each test of tests.tsv, by its last name.  A test passes
    when its binary says ok for it, exits 0, and no line says that it checked nothing: one
    that did, or has no result, is a FAIL as one that failed is, and so is an empty list."""
    peak = str((info or {}).get("ram_peak_kib", ""))
    peak = int(peak) if peak.isdigit() else None
    b, text = steps.get("build"), files.get("build.log")
    if b is None or b["rc"] != 0:
        errors = parse_cargo(text)["errors"]
        why = "didn't run" if b is None else errors[0] if errors else f"exit {b['rc']}: {tail(text)}"
        return Outcome({"build": "FAIL"}, [f"build: {why}"], ram_peak_kib=peak)
    needs, fails = {"build": "PASS"}, []
    tests = [tuple(x.split("\t")) for x in (files.get("tests.tsv") or "").splitlines() if x.count("\t") == 1]
    for target, test in tests:
        s, log = steps.get("run-" + target), files.get(f"run-{target}.log") or ""
        got, idle = results(log.splitlines()), dict(IDLE.findall(log + "\n" + (files.get(f"run-{target}.err") or "")))
        end = f"exit {s['rc']} after {s['secs']} s" if s else "didn't run"
        why = None
        if test in idle:
            why = "checked nothing: " + idle[test]
        elif got.get(test) == "FAILED":
            why = said(log, test)
        elif got.get(test) != "ok" or s is None:
            why = f"no result ({target}: {end})"
        elif s["rc"] != 0 and "FAILED" not in got.values():
            why = f"ok, but its test binary isn't ({target}: {end})"
        name = test.rsplit("::", 1)[-1]
        name = test if name in needs else name
        needs[name] = "FAIL" if why else "PASS"
        if why:
            fails.append(f"{name}: {why}")
    if not tests:
        needs["tests"] = "FAIL"
        fails.append("tests: no root-only test was found")
    return Outcome(needs, fails, {"tests": len(tests)}, ram_peak_kib=peak)
