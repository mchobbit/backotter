"""The judges of the layers that run a fork's tests with a script of gate/: how the output of
fork-root.sh (restic) and fork-root-core.sh (rustic_core), the root-only tests, and of
fork-race.sh (restic under Go's race detector) becomes their needs.

A file of its own, as gate_judge_rescue.py is: gate_judge.py, whose rules it starts from, is
a judge input of every gate layer, and a change here makes only these layers due.
Pure, as gate_judge.py is: the unit tests feed it real output.
"""

import json
import re

from . import gate_judge
from .gate_judge import GO_EVENT, Outcome, cut, harness, parse_root_list, tail

# go test -v prints a subtest's result below its test's, indented; gate_judge.parse_go_v
# reads the top-level results only.
GO_SUBSKIP = re.compile(r"^\s*--- SKIP: ([^/\s]+)/(\S+) \([\d.]+s\)")


# What fork-root.sh and fork-root-core.sh say of an m run whose skips they couldn't list.
SKIPS_UNREAD = "the m run's skips can't be read"


def skips_unread(files):
    """The fail line of a script that ran to its end and left neither skips.tsv nor skips.none, which
    says that there is no m run: its own words in job.log."""
    said = re.search(re.escape(SKIPS_UNREAD) + ": .+", files.get("job.log") or "")
    return said.group() if said else f"{SKIPS_UNREAD} (job.log): a skip that nobody reviewed isn't noticed"


def skipped_subtests(text):
    """go test -test.v output: {top-level test: [(subtest, what it said)]} of its skipped subtests."""
    said, skipped, cur = {}, {}, None
    for line in (text or "").splitlines():
        m = GO_EVENT.match(line)
        if m:
            cur = m.group(2)
            continue
        m = GO_SUBSKIP.match(line)
        if m:
            skipped.setdefault(m.group(1), []).append(m.group(2))
        elif cur and line.strip() and not line.lstrip().startswith("--- "):
            said.setdefault(cur, []).append(line.strip())
    return {t: [(s, "; ".join(said.get(f"{t}/{s}", [])[-2:])) for s in subs] for t, subs in skipped.items()}


def fork_root_outcome(listing, files):
    """gate:fork-root:restic: gate_judge.fork_root_outcome's needs, a listed test with a skipped
    subtest FAILs (go test passes such a test, which didn't run in full), and root-list does when
    the m run's skips couldn't be read."""
    o = gate_judge.fork_root_outcome(listing, files)
    if o.harness:
        return o
    needs, fails, seen = dict(o.needs), list(o.fails), set()
    runs, _ = parse_root_list(listing)
    for pkg in sorted({p for p, _ in runs}):
        skipped = skipped_subtests(files.get("run-%s.log" % pkg.replace("/", "_")))
        for t in [t for p, t in runs if p == pkg]:
            need = t if t not in seen else f"{pkg}:{t}"     # as gate_judge.fork_root_outcome names it
            seen.add(t)
            if t in skipped and needs.get(need) == "PASS":
                needs[need] = "FAIL"
                subs = skipped[t]
                said = subs[0][1]            # its reason ends the line, which Outcome cuts at 200
                fails.append(f"{t}: {len(subs)} subtests skipped ({', '.join(s for s, _ in subs[:3])}): "
                             + (said if len(said) <= 70 else ".." + said[-68:]))
    if "skips.tsv" not in files and "skips.none" not in files:
        needs["root-list"] = "FAIL"
        fails.insert(0, skips_unread(files))
        o.extra.pop("root_list", None)       # its "no m run": there is one
    return Outcome(needs, fails, o.extra, note=o.note)


# --- rustic_core ---------------------------------------------------------------------------

# What a rustic_core test prints when it returns early, having tested nothing or not all of
# it.  testvm/audit/results.py, which runs alone on the hosts and counts the m run's, has
# the same pattern (test_gate_fork checks).
SAID_SKIP = re.compile(
    r"^(?:skipped: |.*: nothing tested$|BKO_TEST_\w+ not set$|not root: |root removes it anyway$|"
    r"tmpfs not mounted$|can't set security\.selinux in |no (?:immutable|nodump) flag in |"
    r"no user (?:xattrs|extended attributes) in |no (?:holes|fallocate|FIEMAP) in |"
    r"fallocate allocates nothing in |ZFS, btrfs or bcachefs: no holes )")
RUST_RESULT = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored;")


def tsv(text, n):
    """The rows of a TSV text that have N columns or more."""
    return [p for p in (line.split("\t") for line in (text or "").splitlines()) if len(p) >= n]


def rust_test_result(lines, rc, dirs):
    """(PASS or FAIL, why) of one test's process: what fork-root-core.sh logged of it."""
    counts = next((m.groups() for m in map(RUST_RESULT.match, reversed(lines)) if m), None)
    said = next((x.strip() for x in lines if SAID_SKIP.match(x)), None)
    if lines and lines[0].startswith("not run: "):
        fs = next((d for d in dirs if lines[0].startswith(f"not run: no {d[0]} here")), None)
        return "FAIL", lines[0] + (f": {fs[2].strip()}" if fs else "")
    if counts == ("0", "0", "0"):
        return "FAIL", "listed, but the test binary has no such test (review the list)"
    if rc == "0" and counts and counts[0] == "1" and not said:
        return "PASS", None
    if rc == "0" and said:
        return "FAIL", f"skipped, though run as root: {said}"
    if rc == "0" and counts and counts[2] != "0":
        return "FAIL", "ignored, so it did not run"
    at = next((i for i, x in enumerate(lines) if " panicked at " in x), None)
    why = " ".join(x.strip() for x in lines[at:at + 4]) if at is not None else tail("\n".join(lines))
    return "FAIL", f"exit {rc}: {why}" if counts else f"no result (exit {rc}): {why}"


def fork_root_core_outcome(listing, files):
    """gate:fork-root:rustic_core: one need per listed test (a test that printed that it was
    skipped FAILs) and root-list (a skip of the m run, or a test that returns early and says
    nothing, that the list doesn't review).  FILES: fork-root-core.sh's outputs by name."""
    runs, outs = parse_root_list(listing)
    if not runs:
        return harness("rustic_core-root-tests.txt lists no run lines")
    built = {p[0]: p[1] for p in tsv(files.get("build.tsv"), 2)}
    if not built:
        return harness("fork-root-core.sh built nothing (no build.tsv): " + tail(files.get("job.log")))
    cleaned = [x for x in (files.get("cleanup.txt") or "").splitlines() if x.strip()]
    stays = [x for x in cleaned if x.endswith(" is still there")]
    if stays:
        return harness(f"{stays[0]}: destroy it by hand")
    dirs = tsv(files.get("dirs.tsv"), 3)
    rcs = {(p[0], p[1]): p[2] for p in tsv(files.get("run.tsv"), 3)}
    logs = {}
    for b in {b for b, _ in runs}:
        cur = None
        for line in (files.get(f"run-{b}.log") or "").splitlines():
            if line.startswith("=== "):
                cur = logs.setdefault((b, line[4:]), [])
            elif cur is not None:
                cur.append(line)
    needs, fails = {}, []
    for b, t in runs:
        name = t.rsplit("::", 1)[-1]
        name = t if name in needs else name
        if built.get(b) != "0":
            st, why = "FAIL", f"{b}'s tests didn't compile (cargo test --no-run exit {built.get(b, '?')})"
        elif (b, t) not in logs:
            st, why = "FAIL", "fork-root-core.sh ended before it ran"
        else:
            st, why = rust_test_result(logs[(b, t)], rcs.get((b, t), "?"), dirs)
        needs[name] = st
        if why:
            fails.append(f"{name}: {why}")
    extra, listed, unreviewed = {}, set(runs) | set(outs), {}
    for p in tsv(files.get("skips.tsv"), 3):
        b = p[0].rsplit("[", 1)[-1].rstrip("]")
        if (b, p[1]) not in listed:
            unreviewed[f"{b} {p[1]}"] = cut(p[2], 120)
    for p in tsv(files.get("quiet.tsv"), 4):
        if (p[0], p[1]) not in listed:
            unreviewed.setdefault(f"{p[0]} {p[1]}", cut(f"may return early and say nothing, {p[2]}: {p[3]}", 160))
    if "quiet.tsv" not in files:
        needs["root-list"] = "FAIL"
        fails.insert(0, "rust-quiet-tests.py left no list (job.log): a test that returns early and says nothing isn't noticed")
    elif unreviewed:
        needs["root-list"] = "FAIL"
        # First: Outcome keeps 20 fails.
        fails.insert(0, "not reviewed (a run or out line in rustic_core-root-tests.txt): " +
                     ", ".join(k.rsplit("::", 1)[-1] for k in sorted(unreviewed)[:8]))
        extra["unreviewed"] = unreviewed
    elif "skips.tsv" not in files and "skips.none" not in files:
        needs["root-list"] = "FAIL"
        fails.insert(0, skips_unread(files))
    elif "skips.tsv" not in files:
        needs["root-list"] = "SKIP"
        extra["root_list"] = cut(files["skips.none"] or "no m run of this commit on the host", 150)
    else:
        needs["root-list"] = "PASS"
    extra["cleanup"] = cleaned or "nothing was left mounted or attached"
    return Outcome(needs, fails, extra, note=cut("removed after the tests: " + "; ".join(cleaned), 1000) if cleaned else None)


# --- restic under Go's race detector ---------------------------------------------------------

def race_list(text):
    """restic-race.txt: its packages, and its known races as (FILE, STATEMENT)."""
    lines = [re.sub(r"\s+# .*", "", x).strip() for x in (text or "").splitlines() if not x.startswith("#")]
    return ([x.split()[1] for x in lines if x.startswith("package ")],
            [m.groups() for m in (re.match(r"known (\S+): (.+)", x) for x in lines) if m])


def known_race(race, known):
    """The known race RACE is: one access at its statement, the other in the same file or lost."""
    at = race.get("at") or []
    return next((k for k in known if any((a["file"], a["src"]) == k for a in at)
                 and all(a["file"] in (k[0], "") for a in at)), None)


def race_text(race):
    """RACE in a line; a file of its own package without the directory (Outcome cuts at 200)."""
    at = [f"{a['op'].lower()} at {a['file'].removeprefix(race['pkg'] + '/')}:{a['line']} ({cut(a['src'], 40)})" if a["file"]
          else f"{a['op'].lower()} in {a['func'] or 'a lost stack'}" for a in race.get("at") or []]
    return f"data race: {', '.join(at) or cut(race.get('text'), 100)}, in {race.get('test') or 'no test'}"


def fork_race_outcome(listing, files):
    """gate:fork-race:restic: one need per package of restic-race.txt.  A data race the list
    doesn't know FAILs it, and so does a test that failed without one, or by itself beside one
    (go-races.py's "own"); the tests a known race alone failed are in extra (gate:fork:restic runs
    them without the detector)."""
    pkgs, known = race_list(listing)
    if not pkgs:
        return harness("restic-race.txt lists no package")
    try:
        got = json.loads(files.get("races.json") or "")
    except ValueError:
        return harness("fork-race.sh wrote no races.json: " + tail(files.get("job.log")))
    needs, fails, seen, excused, found = {}, [], {}, [], []
    for p in pkgs:
        r = got["packages"].get(p) or {}
        races = [x for x in got["races"] if x["pkg"] == p]
        failed = [x for x in got["failed"] if x["pkg"] == p]
        new = [x for x in races if not known_race(x, known)]
        bad = [race_text(x) for x in new]
        found += new
        for x in races:
            if x not in new:
                k = ": ".join(known_race(x, known))
                seen[k] = seen.get(k, 0) + x["n"]
        for x in failed:
            if not x["raced"]:
                bad.append(f"{x['test']} failed: {x['tail'] or '(no output)'}")
            elif x.get("own"):
                bad.append(f"{x['test']} failed by itself too, beside a data race: {'; '.join(x['own'])}")
            elif not races:
                bad.append(f"{x['test']} failed by a data race whose report isn't in the output")
            elif not new:
                excused.append(f"{p} {x['test']}")
        if r.get("result") is None:
            bad.append("go test gave no result for it: " + (r.get("tail") or "it isn't in the output"))
        elif r["result"] == "fail" and not races and not failed:
            bad.append("failed: " + (r.get("tail") or "(no output)"))
        elif not r.get("tests") and not bad:
            bad.append("no test ran")
        needs[p] = "FAIL" if bad else "PASS"
        fails += [f"{p}: {x}" for x in bad]
    extra = {"packages": {p: {k: (got["packages"].get(p) or {}).get(k) for k in ("tests", "secs")} for p in pkgs}}
    if found:
        extra["new_races"] = found[:5]
    if seen:
        extra.update(known_races=seen, failed_by_them_alone=excused)
    return Outcome(needs, fails, extra, note="upstream's known race was seen: " + "; ".join(
        f"{k} ({n} times)" for k, n in seen.items()) if seen else None)
