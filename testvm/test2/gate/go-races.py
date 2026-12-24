#!/usr/bin/env python3
"""What `go test -race -json` found: the data races, with the source of their two accesses, and the failed tests.

Usage: go-races.py SRC TEST.json      (fork-race.sh runs it; SRC: restic's source tree)

Prints one JSON object, its packages named by their directory in SRC:
  packages  {DIR: {"result": "pass", "fail", "skip" or null (it ended without one), "secs", "tests", "tail"}},
            tail the end of what it printed outside its tests, or of its failed build
  failed    [{"pkg", "test", "raced", "own", "tail"}]: each test that failed (of a test and its subtests the
            innermost, and one with an "own"), raced when Go says that a race was detected while it ran;
            own the lines that say it failed by itself too (own())
  races     [{"pkg", "test", "at", "n", "text"}]: each data race once, n the times it was reported, at its
            two accesses, {"op", "func", "file", "line", "src"}: the innermost frame in SRC (file "" when
            the stack was lost), src that line of the source; text the report's start

The tests that run at the time share a race's failure, and its report can come out in another's output:
which test it was seen in is a hint.
"""
import json
import os
import re
import sys

MODULE = "github.com/restic/restic"
BAR = "=" * 18
ACCESS = re.compile(r"^((?:Previous )?(?:atomic )?(?:read|write)) at 0x[0-9a-f]+ by .*:$", re.I)
FUNC = re.compile(r"^  (\S.*)\(\)$")
PLACE = re.compile(r"^      (/.*):(\d+)(?: \+0x[0-9a-f]+)?$")
NOISE = re.compile(r"^\s*(?:=== (?:RUN|PAUSE|CONT|NAME)|--- (?:FAIL|PASS|SKIP): )")
RACED = "race detected during execution of test"
SAID = re.compile(r"^\s+([\w.-]+\.go):(\d+): (.*)$")          # a test's Log, Error or Fatal, under its line
CALL = re.compile(r"\.(Log|Error|Fatal)f?\(")
DIED = re.compile(r"^(?:panic|fatal error): ")
VARIES = re.compile(r"/[^\s:]*|\b[0-9a-f]{8,}\b|\d+")         # a path, an ID, a number


def short(name):
    return name.replace(MODULE + "/", "")


def tail(lines, n=600):
    return " | ".join(x.strip() for x in lines if x.strip() and not NOISE.match(x))[-n:]


def source(src, path, line):
    try:
        with open(os.path.join(src, path), encoding="utf-8", errors="replace") as f:
            return f.read().split("\n")[line - 1].strip()
    except (OSError, IndexError):
        return ""


def accesses(src, block):
    """The accesses of one report's lines, each at its innermost frame in SRC."""
    out, func, inner = [], None, False
    for line in block:
        m = ACCESS.match(line)
        if m:
            out.append({"op": m.group(1), "func": "", "file": "", "line": 0, "src": ""})
            inner = True
        elif not line.strip():
            inner = False       # the next stack's an access, or where a goroutine was made
        elif inner and FUNC.match(line):
            func = short(FUNC.match(line).group(1))
        elif inner and PLACE.match(line) and func:
            path, n = PLACE.match(line).groups()
            top = next((d for d in (src, os.path.realpath(src)) if path.startswith(d + "/")), None)
            if top:
                path = path[len(top) + 1:]
                out[-1].update(func=func, file=path, line=int(n), src=source(src, path, int(n)))
                inner = False
            out[-1]["func"] = out[-1]["func"] or func     # none in SRC: where it was, at least
    return out


def testers(src):
    """The names of the files whose lines can fail a test, but for *_test.go: Go's testing.go, and those of
    SRC that import testing.  (A command's own message is logged too, under the line that wrote it.)"""
    names = {"testing.go"}
    for d, _, files in os.walk(src):
        for n in files:
            if n.endswith(".go") and not n.endswith("_test.go") and n not in names:
                with open(os.path.join(d, n), encoding="utf-8", errors="replace") as f:
                    if '"testing"' in f.read():
                        names.add(n)
    return names


def own(src, names, pkg, said, passed):
    """The lines of SAID, what a failed test printed, that say it failed by itself, whatever raced: a
    crash, and what it wrote with testing's functions from its files and NAMES (testers()), but for its
    logs.  Go prints a log as it does an error.  It is one when its line in the test's file calls Log,
    or, where that calls a helper, when a test that passed wrote it too (PASSED, without VARIES)."""
    out = []
    for x in said:
        m = SAID.match(x)
        if m and RACED not in x and (m.group(1).endswith("_test.go") or m.group(1) in names):
            name, n, text = m.groups()
            call = CALL.search(source(src, f"{pkg}/{name}", int(n))) if name.endswith("_test.go") else None
            if not (call.group(1) == "Log" if call else text and VARIES.sub("#", text) in passed):
                out.append(x.strip())
        elif DIED.match(x):
            out.append(x)
    return out


def main(src, path):
    src = os.path.abspath(src)
    pkgs, output, status, builds = {}, {}, {}, {}
    with open(path, encoding="utf-8", errors="replace") as f:
        for raw in f:
            try:
                e = json.loads(raw) if raw.startswith("{") else {}
            except ValueError:
                continue
            act, pkg, test = e.get("Action"), short(e.get("Package") or ""), e.get("Test") or ""
            if act == "build-output":
                builds.setdefault(e.get("ImportPath"), []).append(e.get("Output", "").rstrip("\n"))
            if not pkg:
                continue
            p = pkgs.setdefault(pkg, {"result": None, "secs": None, "tests": 0, "tail": ""})
            if act == "output":
                # Whole lines, each with the test it came from.
                o = output.setdefault(pkg, [])
                for part in e.get("Output", "").splitlines(True):
                    if o and not o[-1][1].endswith("\n"):
                        o[-1][1] += part
                    else:
                        o.append([test, part])
            elif act == "run":
                status.setdefault((pkg, test), "run")
            elif act in ("pass", "fail", "skip"):
                if test:
                    if status.get((pkg, test)) != "fail":     # with -count=N a later pass doesn't undo it
                        status[(pkg, test)] = act
                    p["tests"] += "/" not in test
                else:
                    p.update(result=act, secs=e.get("Elapsed"))
                    if e.get("FailedBuild"):
                        p["tail"] = tail(builds.get(e["FailedBuild"], []))
    races, failed = {}, []
    for pkg, o in output.items():
        lines = [(t, x.rstrip("\n")) for t, x in o]
        for i, (test, line) in enumerate(lines):
            if line != "WARNING: DATA RACE":
                continue
            block = []
            for _, x in lines[i + 1:i + 400]:
                if x == BAR:
                    break
                block.append(x)
            at = accesses(src, block)
            k = (pkg, tuple(sorted((a["file"], a["src"], a["func"]) for a in at)))
            r = races.setdefault(k, {"pkg": pkg, "test": test, "at": at, "n": 0, "text": tail(block, 10 ** 6)[:600]})
            r["n"] += 1
        if pkgs[pkg]["result"] != "pass" and not pkgs[pkg]["tail"]:
            pkgs[pkg]["tail"] = tail([x for t, x in lines if not t])
    bad = {k for k, st in status.items() if st in ("fail", "run")}       # ("run": it never ended)
    names = testers(src) if bad else set()
    passed = {VARIES.sub("#", m.group(3)) for pkg, o in output.items() for t, x in o if status.get((pkg, t)) == "pass"
              for m in [SAID.match(x.rstrip("\n"))] if m}
    for pkg, test in sorted(bad):
        said = [x.rstrip("\n") for t, x in output.get(pkg, []) if t == test]
        mine = own(src, names, pkg, said, passed) + ["it has no result"] * (status[(pkg, test)] == "run")
        if mine or not any(p == pkg and t.startswith(test + "/") for p, t in bad):
            failed.append({"pkg": pkg, "test": test, "raced": any(RACED in x for x in said), "own": mine[:5], "tail": tail(said)})
    json.dump({"packages": pkgs, "failed": failed, "races": list(races.values())}, sys.stdout, indent=1)
    print()


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__.strip().split("\n\n")[1])
    main(sys.argv[1], sys.argv[2])
