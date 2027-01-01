#!/usr/bin/env python3
"""What the runs fcm-base and fcm-fix show, against expect.tsv; it only reads.

    table.py [--runs DIR] [--files]

--files: also the files of A and B, in the source and as each side restored them.
Exit 0 only when every line is ok.
"""
import argparse
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
GUEST = "freebsd15"


def text(path):
    return path.read_text(errors="replace") if path.is_file() else ""


def look(path):
    """in-guest.sh's lines: the mounts, and A's and B's files (their own top folder aside)."""
    lines = text(path).splitlines()
    if not lines or lines[-1] != "END":
        return None
    rows = [x.split("\t") for x in lines]
    out = {"mounts": [r[1] for r in rows if r[0] == "MOUNT"]}
    for name in "AB":
        out[name] = {r[1]: r[2:] for r in rows if r[0] == name and r[1] != "."}
    return out


def files(run, name):
    src, dst = look(run / "logs/fcm-src.txt"), look(run / "logs/fcm-dst.txt")
    if src is None or dst is None:
        return "no record"
    seen = dst[name]
    if not seen:
        return "empty"
    for x in "AB":
        if seen == src[x]:
            return f"{x}'s files"
    return "B's names, not as they were" if set(seen) == set(src["B"]) else "something else"


def source(run):
    src = look(run / "logs/fcm-src.txt")
    if src is None:
        return "no record"
    whole = src["mounts"] == ["/dev/vtbd1p1", "/dev/vtbd1p2"] and len(src["A"]) == 2 and len(src["B"]) == 6
    return "A, then B over it" if whole else "not the case"


def boot(run):
    dst = look(run / "logs/fcm-dst.txt")
    return "no record" if dst is None else "A at /data" if dst["mounts"] == ["/dev/vtbd1p1"] else str(dst["mounts"])


def note(run):
    log = text(run / "logs/rebuild-load.log")
    if not log:
        return "no record"
    has = [bool(re.search(p, log)) for p in (
        r"vtbd1p1: WARNING: its ufs is made anew, EMPTY",
        r"another file system was mounted over fstab's /data \(vtbd1p1\)")]
    return "both" if all(has) else "one" if any(has) else "none"


def result(run):
    lines = text(run / "report.txt").splitlines()
    last = lines[-1] if lines else "no run"
    if not last.startswith("RESULT: FAIL"):
        return {"RESULT: PASS": "PASS"}.get(last, "no run" if not lines else "no RESULT")
    if "harness" in last:
        return "HARNESS"
    fails = [x for x in lines if x.startswith("FAIL ")]
    fs = [x for x in fails if re.match(r"FAIL (mtree|attributes): \d+ differences", x)]
    return "FAIL in fs" if any("mtree" in x for x in fs) and fs == fails else "FAIL"


KEYS = {"source": source, "A": lambda r: files(r, "A"), "B": lambda r: files(r, "B"), "boot": boot, "note": note, "result": result}


def main():
    a = argparse.ArgumentParser(description="what the two runs show")
    a.add_argument("--runs", type=Path, default=Path("/bkoscratch/holttest1d"))
    a.add_argument("--files", action="store_true")
    o = a.parse_args()
    good = True
    for row in text(HERE / "expect.tsv").splitlines():
        if row.startswith("#"):
            continue
        side, key, expected, why = row.split("\t")
        seen = KEYS[key](o.runs / f"fcm-{side}" / GUEST)
        good &= seen == expected
        print(f"{'ok ' if seen == expected else 'NOT'}  {side:4}  {key:6}  {seen:18}  {'' if seen == expected else f'(expected: {expected}) '}{why}")
    if o.files:
        for side in ("base", "fix"):
            for name, f in (("source", "src"), ("restored", "dst")):
                print(f"\n== {side}, {name}\n" + (text(o.runs / f"fcm-{side}" / GUEST / f"logs/fcm-{f}.txt") or "no record"))
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
