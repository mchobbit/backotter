"""gate:rescue's judge: how rescue-test.sh's output becomes the layer's needs and verdict.

A file of its own, since gate_judge.py (whose parsers and Outcome it uses) is a judge
input of every gate layer: a change here makes gate:rescue due and no other layer.
Pure, as gate_judge.py is: the unit tests feed it real output.
"""

import re

from .gate_judge import Outcome, cut, parse_cargo, tail

TERMINAL = ("pty-test", "demo-test", "app-test")     # testvm/rescue/STEP.py, each on ptys of its own
STEPS = ("msrv", "haiku", "cargo-test", "build") + TERMINAL
CARGO_IGNORED = re.compile(r"^test (\S+) \.\.\. ignored(?:, (.*))?$")
CARGO_DIED = re.compile(r"process didn't exit successfully: .*?\(((?:signal|exit).*?)\)$")
CHECK = re.compile(r"^(ok  |FAIL|skip) (.*)$")       # a terminal test's line per check
FAILED = re.compile(r"^(\d+) failed$")               # and its last word


def parse_terminal(text):
    """A terminal test's output: {"ok": count, "failed": [check...], "skipped": [what...],
    "end": the count of its "N failed" line, None when it never got there}."""
    out = {"ok": 0, "failed": [], "skipped": [], "end": None}
    for line in (text or "").splitlines():
        m = CHECK.match(line)
        if m:
            if m.group(1) == "ok  ":
                out["ok"] += 1
            else:
                out["failed" if m.group(1) == "FAIL" else "skipped"].append(m.group(2).strip())
            continue
        m = FAILED.match(line)
        if m:
            out["end"] = int(m.group(1))
    return out


def rescue_outcome(steps, logs, info=None):
    """gate:rescue from rescue-test.sh's steps.tsv (parse_steps) and its logs ({name: text}).
    PASS when every step of STEPS ran and passed: a step that is missing or a "skip" is a
    FAIL.  A test that ran nothing is no pass either: cargo-test needs a passed test and a
    result from cargo, a terminal test a check that passed and its closing "0 failed".  What
    the tests themselves left out (cargo's ignored tests, a terminal test's skip lines) is
    counted in extra and named in the note, which the run's report shows."""
    needs, fails, extra, left_out = {}, [], {}, []
    info = info or {}
    if info.get("msrv_toolchain") or info.get("toolchain"):
        extra["toolchains"] = {k: info[k] for k in ("toolchain", "msrv_toolchain", "rust_version") if info.get(k)}
    for name in STEPS:
        s, text = steps.get(name), logs.get(name + ".log", "")
        if s is None or s["rc"] == "skip":
            why = f"skipped: {s['note']}" if s is not None and s["note"] else "didn't run"
        elif name in TERMINAL:
            why = terminal_step(name, s, text, extra, left_out)
        else:
            why = cargo_step(name, s, text, info, extra, left_out)
        needs[name] = "FAIL" if why else "PASS"
        if why:
            fails.append(f"{name}: {why}")
    peak = info.get("ram_peak_kib", "")
    note = f"{len(left_out)} ignored or skipped in its tests: " + "; ".join(left_out) if left_out else None
    return Outcome(needs, fails, extra, note=cut(note, 1000) if note else None,
                   ram_peak_kib=int(peak) if str(peak).isdigit() else None)


def cargo_step(name, s, text, info, extra, left_out):
    """Why the cargo step NAME failed, or None."""
    c = parse_cargo(text)
    error = c["errors"][0] if c["errors"] else f"exit {s['rc']}"
    if name != "cargo-test":
        if s["rc"] == 0:
            return None
        if name == "haiku":
            return f"bko-rescue no longer builds with Haiku's own Rust ({info.get('haiku_rustc') or '?'}): {error}"
        return error if name == "build" else (
            f"bko-rescue no longer builds on its rust-version {info.get('rust_version') or '?'} "
            f"({info.get('msrv_rustc') or info.get('msrv_toolchain') or 'the MSRV toolchain'}): {error}")
    extra["cargo"] = {k: c[k] for k in ("results", "passed", "failed", "ignored", "filtered")}
    for line in text.splitlines():
        m = CARGO_IGNORED.match(line)
        if m:
            left_out.append(f"cargo test {m.group(1)}" + (f" ({m.group(2)})" if m.group(2) else ""))
    if s["rc"] == 0 and c["passed"] and not c["failed"]:
        return None
    if c["failed_tests"]:
        return f"{c['failed']} failed: " + ", ".join(c["failed_tests"][:8])
    died = next((m.group(1) for m in map(CARGO_DIED.search, text.splitlines()) if m), None)
    if died:
        return f"a test binary died ({died})"
    return error if c["errors"] else f"exit {s['rc']}, {c['passed']} passed in {c['results']} test binaries"


def terminal_step(name, s, text, extra, left_out):
    """Why the terminal test NAME failed, or None."""
    t = parse_terminal(text)
    extra.setdefault("terminal", {})[name] = {"ok": t["ok"], "failed": len(t["failed"]), "skipped": len(t["skipped"])}
    left_out += [f"{name} {x}" for x in t["skipped"]]
    if s["rc"] == 0 and t["end"] == 0 and t["ok"] and not t["failed"]:
        return None
    if s["rc"] in (124, 137):
        return f"ended at its time limit after {s['secs']} s, {t['ok']} checks ok" + \
            (f", {len(t['failed'])} failed: " + "; ".join(t["failed"][:3]) if t["failed"] else "")
    if t["failed"]:
        return f"{len(t['failed'])} failed: " + "; ".join(t["failed"][:4])
    return f"exit {s['rc']}, {t['ok']} checks ok, no \"0 failed\" at its end: " + tail(text)
