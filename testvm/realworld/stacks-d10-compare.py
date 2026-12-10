#!/usr/bin/env python3
"""stick-stacks D10 (9ea3cd99: boot.esps lists fstab's ESP first): restores of debian13-stack
from the old dump and from the new one, compared with fsmeta and judge.

Usage: stacks-d10-compare.py OLD_RUN NEW_RUN [--json OUT]

OLD_RUN and NEW_RUN are HoltTest1 run directories of debian13-stack (ht1.sh's
/bkoscratch/holttest1d/RUN/debian13-stack), one made with the bko-holt from before D10,
one with the bko-holt of D10, everything else the same.  Checked:

  1. each run's own verdict: report.txt's "RESULT: PASS" (its judge.txt and fsjudge.txt
     held the restore to its source);
  2. the source dumps (dumps/src.json): the same ESPs in boot.esps, by device; the new
     one lists fstab's /boot/efi first; the old order is printed beside it;
  3. the restored disks (dst-meta.json[.zst], fsmeta.py's record made before the restored
     disk first booted): every difference between the old restore and the new one, atimes
     aside, must be one of
       - in an ESP (a path under one of boot.esps' mount points): what D10 may move, should
         load's grub-install follow esps[0] (on debian13-stack both loads take /boot/efi,
         so only the loaders' times differ there);
       - what load's boot stage writes in every restore (judge.py's BOOT_STAGE, the rules
         each run's fsjudge excused it by, and check 1 holds both to their fsjudge): /boot/grub,
         the initrds, load's own var/log/bko-holt, at each restore's own time;
       - a difference the two sources (src-meta.json[.zst]) already have, of the same kind
         at the same path: the two source boots' churn (random-seed, wtmp, the journal);
  4. the dumps of the restored systems after their boot (dumps/dst.json): judge.py OLD NEW;
     a DIFF line about the ESPs or the firmware's boot entries is expected (D10 moves
     where GRUB goes), any other is not.

Exit 0 when all four hold, 1 otherwise, 2 on bad usage.  Prints one line per check, then
the differences (examples, never whole records).  --json OUT writes the result as JSON.

How to run it (on the farm, later: nothing here runs on the Mac):
  a. Two bko-holt builds, before D10 and D10 itself, from this checkout (no branch, no
     worktree: a tree per commit, by git archive), each built by build-holt.sh linux on a
     build host (pick-host), under a reservation:
       H=$(testvm/pick-host --reserve 4 4)
       for c in c5b5bc06 9ea3cd99; do
         git archive $c holt | ssh $H "rm -rf ~/backotter-work/stickstacks/d10/$c && mkdir -p ~/backotter-work/stickstacks/d10/$c && tar -x -C ~/backotter-work/stickstacks/d10/$c"
         ssh $H "cd ~/backotter-work && mkdir -p /mnt/bko-ram/d10-$c && WEAR_TAG=stickstacks:d10 ./cmp-run.sh --reserve 4 4 \\
           env TMPDIR=/mnt/bko-ram/d10-$c HOLT_SRC=~/backotter-work/stickstacks/d10/$c/holt HOLT_OUT=~/backotter-work/stickstacks/d10/$c/bin \\
           HOLT_LOGS=~/backotter-work/stickstacks/d10/$c/logs stickstacks-wt/testvm/holttest1d/build-holt.sh linux"
       done
     (c5b5bc06 is 9ea3cd99's parent; stickstacks-wt is this checkout rsynced to the host;
     ~/backotter-work/stickstacks/* falls under testvm/janitor-rules.tsv.)
  b. Two HoltTest1 runs of debian13-stack on a host with the guest, one after the other,
     each as ht1.sh's README says (as root, under ram-size.sh's reservation), the only
     difference HT_HOLT:
       HT_HOLT=~m/backotter-work/stickstacks/d10/c5b5bc06/bin/bko-holt ./ht1.sh debian13-stack d10-old
       HT_HOLT=~m/backotter-work/stickstacks/d10/9ea3cd99/bin/bko-holt ./ht1.sh debian13-stack d10-new
  c. On that host:
       python3 testvm/realworld/stacks-d10-compare.py /bkoscratch/holttest1d/d10-old/debian13-stack \\
         /bkoscratch/holttest1d/d10-new/debian13-stack --json ~/backotter-work/stickstacks/d10/compare.json
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TESTVM = os.path.dirname(HERE)
FSMETA = os.path.join(TESTVM, "compare", "fsmeta.py")
JUDGE = os.path.join(TESTVM, "holttest1d", "judge.py")
# judge.py's DIFF lines D10 may cause: where GRUB went (the ESPs) and the firmware's
# entries that point at it.
EXPECTED_DIFF = re.compile(r"esps|nvram|efi|boot_?order|Boot[0-9A-F]{4}|grub", re.I)


def load_fsmeta():
    spec = importlib.util.spec_from_file_location("fsmeta", FSMETA)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def record_of(run: str, name: str) -> str | None:
    for f in (f"{name}.json.zst", f"{name}.json", f"{name}.json.gz"):
        if os.path.exists(os.path.join(run, f)):
            return os.path.join(run, f)
    return None


def load_judge():
    spec = importlib.util.spec_from_file_location("judge", JUDGE)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def sort_differences(diff: dict, src_diff: dict | None, mounts: list[str], stage: list) -> dict:
    """The old restore's differences from the new one (fsmeta.differences, atimes left out)
    by cause: "esp" (under one of the ESPs' mount points), "boot stage" (a rule of stage,
    judge.py's BOOT_STAGE, for that kind and path), "sources" (src_diff, the two sources'
    differences, has the same kind at the same path; None: no source records) and
    "unexpected", each {kind: [path, ...]}."""
    out: dict[str, dict[str, list[str]]] = {"esp": {}, "boot stage": {}, "sources": {}, "unexpected": {}}
    roots = [m.strip("/") for m in mounts]
    src = {k: set(v) for k, v in (src_diff or {}).items()}
    for kind, paths in diff.items():
        if kind.startswith("atime"):
            continue
        for p in paths:
            # (fsmeta's paths are relative to the restored root: "boot/efi/EFI/...".)
            q = p.lstrip("/")
            if any(q == m or q.startswith(m + "/") for m in roots):
                where = "esp"
            elif any(kind in kinds and re.search(r, q) for r, kinds, _ in stage):
                where = "boot stage"
            elif p in src.get(kind, ()):
                where = "sources"
            else:
                where = "unexpected"
            out[where].setdefault(kind, []).append(p)
    return out


def esps(dump: dict) -> list[dict]:
    return ((dump.get("boot") or {}).get("esps")) or []


def esp_id(e: dict) -> str:
    return str(e.get("partuuid") or e.get("uuid") or e.get("device") or e.get("dev") or json.dumps(e, sort_keys=True))


def verdict(run: str) -> str:
    try:
        lines = open(os.path.join(run, "report.txt")).read().splitlines()
    except OSError:
        return "no report.txt"
    res = [ln for ln in lines if ln.startswith("RESULT: ")]
    return res[-1][len("RESULT: "):] if res else "no RESULT line"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("old")
    ap.add_argument("new")
    ap.add_argument("--json")
    a = ap.parse_args()
    for d in (a.old, a.new):
        if not os.path.isdir(d):
            ap.error(f"no run directory {d}")
    out: dict = {"old": a.old, "new": a.new, "checks": {}}
    ok = True

    def check(name: str, good: bool, what: str) -> None:
        nonlocal ok
        print(f"{'ok  ' if good else 'FAIL'} {name}: {what}")
        out["checks"][name] = {"ok": good, "what": what}
        ok = ok and good

    # 1. The runs' own verdicts.
    vo, vn = verdict(a.old), verdict(a.new)
    check("verdicts", vo == "PASS" and vn == "PASS", f"old {vo}; new {vn}")

    # 2. The source dumps' boot.esps.
    try:
        so = json.load(open(os.path.join(a.old, "dumps", "src.json")))
        sn = json.load(open(os.path.join(a.new, "dumps", "src.json")))
    except (OSError, ValueError) as e:
        check("source dumps", False, f"can't read dumps/src.json: {e}")
        so = sn = {}
    eo, en = esps(so), esps(sn)
    order_o = [f"{esp_id(e)}@{e.get('mounted_at')}" for e in eo]
    order_n = [f"{esp_id(e)}@{e.get('mounted_at')}" for e in en]
    out["esps"] = {"old": order_o, "new": order_n}
    check("source ESPs", len(eo) >= 2 and sorted(map(esp_id, eo)) == sorted(map(esp_id, en)),
          f"the same {len(en)} ESPs in both dumps (old order {order_o}; new {order_n})")
    check("fstab's ESP first", bool(en) and en[0].get("mounted_at") == "/boot/efi",
          f"the new dump's esps[0] is mounted at {en[0].get('mounted_at') if en else None}")
    mounts = sorted({e.get("mounted_at") for e in eo + en if e.get("mounted_at")}, key=len, reverse=True)

    # 3. The restored disks' records, old against new.
    ro, rn = record_of(a.old, "dst-meta"), record_of(a.new, "dst-meta")
    if ro and rn:
        fm = load_fsmeta()
        diff = fm.differences(fm.load_record(ro), fm.load_record(rn))
        so_, sn_ = record_of(a.old, "src-meta"), record_of(a.new, "src-meta")
        src_diff = fm.differences(fm.load_record(so_), fm.load_record(sn_)) if so_ and sn_ else None
        by = sort_differences(diff, src_diff, mounts, load_judge().BOOT_STAGE)
        n = {k: sum(map(len, v.values())) for k, v in by.items()}
        out["fsmeta"] = {"expected" if k == "esp" else k.replace(" ", "_"):
                         {kind: {"count": len(v), "examples": v[:5]} for kind, v in d.items()} for k, d in by.items()}
        check("restored trees", not by["unexpected"],
              f"old vs new restore: {n['esp']} difference(s) in the ESPs ({', '.join(mounts)}), "
              f"{n['boot stage']} the boot stage's, "
              f"{n['sources'] if src_diff is not None else 'no src-meta: none'} the sources' own, "
              f"{n['unexpected']} elsewhere")
        for label, key in (("in an ESP", "esp"), ("boot stage", "boot stage"), ("sources", "sources"),
                           ("ELSEWHERE", "unexpected")):
            for kind, paths in sorted(by[key].items()):
                print(f"     {label:10} {kind:18} {len(paths):6}  e.g. {', '.join(repr(p) for p in paths[:3])}")
    else:
        check("restored trees", False, f"no dst-meta record (old {ro}, new {rn})")

    # 4. The restored systems' dumps.
    do, dn = os.path.join(a.old, "dumps", "dst.json"), os.path.join(a.new, "dumps", "dst.json")
    if os.path.exists(do) and os.path.exists(dn):
        r = subprocess.run([sys.executable, JUDGE, do, dn], capture_output=True, text=True)
        lines = [ln for ln in r.stdout.splitlines() if ln.startswith("DIFF ")]
        exp = [ln for ln in lines if EXPECTED_DIFF.search(ln)]
        unexp = [ln for ln in lines if not EXPECTED_DIFF.search(ln)]
        out["judge"] = {"rc": r.returncode, "expected": exp, "unexpected": unexp}
        check("restored dumps", not unexp, f"judge.py old-restored new-restored: {len(exp)} DIFF line(s) about ESPs or boot "
              f"entries, {len(unexp)} other")
        for ln in exp[:20]:
            print(f"     expected   {ln}")
        for ln in unexp[:40]:
            print(f"     UNEXPECTED {ln}")
    else:
        check("restored dumps", False, "no dumps/dst.json in one of the runs")

    out["ok"] = ok
    if a.json:
        with open(a.json, "w") as f:
            json.dump(out, f, indent=1)
    print("D10 comparison:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
