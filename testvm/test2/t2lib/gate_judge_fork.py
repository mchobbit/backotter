"""The fork-root layers' judge: how fork-root.sh's output becomes gate:fork-root:restic's needs.

A file of its own, as gate_judge_rescue.py is: gate_judge.py, whose rules it starts from, is
a judge input of every gate layer, and a change here makes only the fork-root layer due.
Pure, as gate_judge.py is: the unit tests feed it real output.
"""

import re

from . import gate_judge
from .gate_judge import GO_EVENT, Outcome, parse_root_list

# go test -v prints a subtest's result below its test's, indented; gate_judge.parse_go_v
# reads the top-level results only.
GO_SUBSKIP = re.compile(r"^\s*--- SKIP: ([^/\s]+)/(\S+) \([\d.]+s\)")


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
    """gate:fork-root:restic: gate_judge.fork_root_outcome's needs, and a listed test with a
    skipped subtest FAILs: go test passes such a test, which didn't run in full."""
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
    return Outcome(needs, fails, o.extra, note=o.note)
