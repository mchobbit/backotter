#!/usr/bin/env python3
"""di1-judge.py WATCH.json FIRST [--second SECOND] [--setup]

Whether the run di1-watch.py watched started only programs of one bundle:
the one whose sums are FIRST (`HASH  NAME` lines), installed when the run
began.  SECOND: the bundle that replaced it during the run; without it, none
did.  --setup: SECOND's own setup was tried first, during the run, and had to
be refused.  Prints one line of what was seen (exit 0), or each reason why
not, one a line (exit 1).  What couldn't be observed is a reason.
"""
import argparse
import json
import os
import re
import sys

BACKUP, HOLT, RUSTIC = "bko-backup", "bko-holt", "rustic-bko"
GAP = 5.0       # the longest time between two samples, in seconds


def read_sums(text):
    return {n: h for h, n in (line.split(None, 1) for line in text.splitlines() if line.strip())}


ap = argparse.ArgumentParser()
ap.add_argument("watch")
ap.add_argument("first")
ap.add_argument("--second")
ap.add_argument("--setup", action="store_true")
a = ap.parse_args()
try:
    with open(a.watch) as f:
        w = json.load(f)
except (OSError, ValueError) as e:
    sys.exit(f"the watcher left no facts ({a.watch}): {e}")
with open(a.first) as f:
    first = read_sums(f.read())
second = None
if a.second:
    with open(a.second) as f:
        second = read_sums(f.read())
no = []


def want(good, why):
    if not good:
        no.append(why)
    return good


def is_bundle(b, sums, when):
    b = b or {}
    want(b.get("files") == sums and read_sums(b.get("sums", "")) == sums,
         f"the bundle installed {when} isn't the one it should be: {b.get('error') or b.get('files')}")
    want(b.get("names") == sorted(["SHA256SUMS", *sums]), f"the bundle's folder {when} holds {b.get('names')}")


want(set(first) == {BACKUP, HOLT, RUSTIC}, f"the first bundle's sums name {sorted(first)}")
if second is not None:
    want(set(second) == set(first) and all(second[n] != first[n] for n in first),
         "the two bundles aren't told apart by every program's sum")
for e in w["errors"]:
    no.append(f"watcher: {e}")
want(w["lost"] == 0, f"the kernel's trace lost events ({w['lost']}): a start may have been missed")
want(w["samples"] > 10 and w["gap"] <= GAP, f"{w['samples']} samples, {w['gap']:.1f} s between two of them at most: too few to tell")
is_bundle(w["installed_start"], first, "as the run began")
is_bundle(w["installed_end"], second or first, "once the run had ended")
want(not w["beside_end"], "a .backotter.new folder is left beside the bundle's")

# The run's own process, and no other bko-backup.
own = [p for p in w["procs"] if p["name"] == BACKUP]
pids = {p["pid"] for p in own}
mains = {}
for p in own:
    if p["parent"] not in pids:         # (else: a child about to start another program)
        mains.setdefault((p["pid"], p["start"]), p)
runs = [p for p in mains.values() if os.path.dirname(p["exe"]) == w["dir"]]
want(len(runs) == 1, f"{len(runs)} bko-backup of {w['dir']} seen, want the run's alone")
for p in mains.values():
    if p not in runs and not (a.setup and os.path.dirname(p["exe"]) == w["from"]):
        no.append(f"another bko-backup ran meanwhile: {p['exe']} (pid {p['pid']})")
for p in own:
    if os.path.dirname(p["exe"]) == w["dir"]:
        want(p["sum"] == first.get(BACKUP), f"bko-backup (pid {p['pid']}) has SHA-256 {p['sum']}, not the first bundle's")

# Every start of bko-holt and rustic-bko, as the kernel recorded it: from a
# copy in the run's private folder.
starts = {HOLT: [], RUSTIC: []}
for e in w["execs"]:
    n = os.path.basename(e["file"])
    if n not in starts:
        continue
    starts[n].append(e)
    want(re.fullmatch(rf"{re.escape(w['work'])}/program-\d+/{n}", e["file"]), f"{n} was started from {e['file']} (pid {e['pid']})")
used = {e["file"] for v in starts.values() for e in v}
for n, v in starts.items():
    want(v, f"no start of {n} seen in the kernel's trace")

# The copies: one of each, never another file, the first bundle's bytes.
for n in starts:
    c = [x for x in w["copies"] if os.path.basename(x["path"]) == n]
    if want(len(c) == 1, f"{len(c)} copies of {n} seen in {w['work']}, want one, the same to the end: {[x['path'] for x in c]}"):
        want(c[0]["sum"] == first.get(n), f"the copy of {n} has SHA-256 {c[0]['sum']}, not the first bundle's")
paths = {f"{w['work']}/{x['path']}" for x in w["copies"]}
want(used <= paths, f"started from a copy that wasn't seen: {sorted(used - paths)}")

# The processes sampled: what each one ran.
seen = {}
for n in starts:
    ps = [p for p in w["procs"] if p["name"] == n]
    seen[n] = len({(p["pid"], p["start"]) for p in ps})
    want(ps, f"no {n} process was sampled")
    for p in ps:
        want(p["sum"] == first.get(n), f"{n} (pid {p['pid']}, {p['sub'] or '?'}, {p['exe']}) ran SHA-256 {p['sum']}, not the first bundle's")

# The backup, its end, and the read-back's starts after it.
b = {(p["pid"], p["start"]) for p in w["procs"] if p["name"] == RUSTIC and p["sub"] == "backup" and not p["help"]}
end, after = None, {}
if want(len(b) == 1, f"{len(b)} `rustic-bko backup` processes sampled, want 1"):
    pid = next(iter(b))[0]
    ends = [e["t"] for e in w["exits"] if e["pid"] == pid]
    if want(ends, f"the end of `rustic-bko backup` (pid {pid}) isn't in the kernel's trace"):
        end = max(ends)
        after = {n: [e["t"] for e in v if e["t"] > end] for n, v in starts.items()}
        for n, v in after.items():
            want(v, f"no {n} was started after the backup ended: no read-back seen")
        for x in w["copies"]:
            want(x["last"] >= end, f"the copy {x['path']} wasn't seen after the backup ended")

said = ""
s = w["swap"]
if second is None:
    want(s is None, "the bundle was replaced, and shouldn't have been")
elif want(s is not None, "the bundle wasn't replaced: no `rustic-bko backup` was seen writing enough data"):
    want("error" not in s, f"the replacement failed: {s.get('error')}")
    want(s.get("as_it_was"), "the bundle wasn't as the run found it when the replacement began")
    is_bundle(s.get("after"), second, "right after it was replaced")
    want(s.get("alive"), "the replacement came too late: the backup had ended")
    want(b == {x for x in b if x[0] == s["pid"]}, "the replacement waited for another process than the backup")
    if end is not None and want("end" in s, "when the replacement ended isn't known"):
        want(s["end"] < end, f"the replacement came too late: it ended {s['end'] - end:.2f} s after the backup did")
        said = (f"; the bundle replaced ({s['how']}) once the backup had written {s['written'] >> 20} MiB, in {s['end'] - s['start']:.2f} s, "
                f"{end - s['end']:.1f} s before the backup ended; after that end "
                f"{len(after.get(HOLT, []))} starts of {HOLT} and {len(after.get(RUSTIC, []))} of {RUSTIC}")
    if a.setup:
        t = s.get("setup") or {}
        want(t.get("rc") == 4 and "another bko-backup run holds" in t.get("said", ""),
             f"the new bundle's setup during the run: exit {t.get('rc')} (want 4, the run's lock): {t.get('said', '')[-300:]!r}")
        want(t.get("alive"), "the new bundle's setup came too late: the backup had ended")
        want(t.get("same") and not t.get("beside"), "the new bundle's setup, refused, changed the bundle installed or left one beside it")
        said += "; its own setup before that, during the run: exit 4, nothing changed"

if no:
    print("\n".join(no))
    sys.exit(1)
labels = sorted({p["label"] for p in w["procs"] if p["name"] in starts and p["label"]})
print(f"{len(starts[HOLT])} starts of {HOLT} and {len(starts[RUSTIC])} of {RUSTIC} (the kernel's trace), each from the run's one copy of it; "
      f"{seen[HOLT]} and {seen[RUSTIC]} of those processes sampled ({w['samples']} samples, {w['gap']:.2f} s apart at most), each with the "
      f"SHA-256 of the bundle installed as the run began, as both copies had to the end{said}"
      + (f"; security label {', '.join(labels)}" if labels else ""))
