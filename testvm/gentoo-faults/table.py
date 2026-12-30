#!/usr/bin/env python3
"""What the Gentoo fault runs show, against expect.tsv; it only reads.

  table.py [--steps FILE] [--runs DIR] [--logs DIR] [--expect FILE]

--runs holds gbt-SIDE-CASE/GUEST (ht1.sh's records), --logs stop-SIDE-GUEST
(gbt.sh stop's).  --steps: only the runs of FILE's lines (gbt.sh lane NAME
--list; "-": standard input).  A line for each row of expect.tsv; exit 0 only
when every one is ok.
"""
import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def text(path):
    """A record's text, zstd-compressed or not; None: there is none."""
    for p in (path, path.with_name(path.name + ".zst")):
        if p.is_file():
            data = p.read_bytes()
            if data[:4] == b"\x28\xb5\x2f\xfd":
                data = subprocess.run(["zstd", "-dc", str(p)], capture_output=True, check=True).stdout
            return data.decode(errors="replace")
    return None


def result(run):
    report = text(run / "report.txt")
    if report is None:
        return "no run"
    lines = report.splitlines()
    last = lines[-1] if lines else ""
    if last == "RESULT: PASS":
        return "PASS"
    if not last.startswith("RESULT: FAIL"):
        return "no RESULT"
    if "harness" in last:
        return "HARNESS"
    return "FAIL in fs" if any(x.startswith("FAIL fsmeta:") for x in lines) else "FAIL"


def boot_log(run):
    """The last boot stage in load's log, or None."""
    log = text(run / "logs/rebuild-load.log") or ""
    parts = re.findall(r"^==== stage boot$(.*?)^==== stage boot done$", log, re.M | re.S)
    return parts[-1] if parts else None


def dracut(run):
    boot = boot_log(run)
    if boot is None:
        return "no boot stage"
    return str(len(re.findall(r"^(?:\w+=\S* )*chroot .*dracut --force", boot, re.M)))


def ugrd(run):
    boot = boot_log(run)
    if boot is None:
        return "no boot stage"
    return str(len(re.findall(r"^(?:\w+=\S* )*chroot .*ugrd --no-rotate --kver", boot, re.M)))


def note(run):
    log = text(run / "logs/rebuild-load.log")
    if log is None or boot_log(run) is None:
        return "no boot stage"
    return "present" if re.search(r"^note: .*untested on a booted restore", log, re.M) else "absent"


def image(run, name, end=""):
    """The initramfs (its name with END) in NAME, one of fsmeta.py's records (long: only this entry is parsed)."""
    record = text(run / name) or ""
    found = [json.JSONDecoder().raw_decode(record, m.end())[0]
             for m in re.finditer(rf'"boot/initramfs-[^"/]*\.img{re.escape(end)}"\s*:\s*(?=\{{)', record)]
    return found[0] if len(found) == 1 else None


def link(run):
    if (image(run, "src-meta.json") or {}).get("type") != "symlink":
        return "no link in the source"
    return (image(run, "dst-meta.json") or {}).get("type", "no record")


def target(run):
    """The file that prep-link.sh's symlink leads to: another one than the source's?"""
    src, dst = (image(run, f"{x}-meta.json", ".1.old") for x in ("src", "dst"))
    if not src or not dst:
        return "no record"
    return "same" if all(src.get(k) == dst.get(k) for k in ("sha256", "mtime")) else "remade"


def xattr(run):
    names = ("user.bko-test", "security.selinux")
    src, dst = ((image(run, f"{x}-meta.json") or {}).get("xattrs") for x in ("src", "dst"))
    if src is None or dst is None:
        return "no record"
    if any(n not in src for n in names):
        return "not in the source"
    same = [dst.get(n) == src[n] for n in names]
    return "kept" if all(same) else "lost" if not any(n in dst for n in names) else "changed"


def found(run, mode, name):
    """in-rescuer.py's RESULT lines called NAME in MODE's output: their fields."""
    lines = (text(run / f"mode-{mode}.txt") or "").splitlines()
    rows = [x.split("\t")[1:] for x in lines if x.startswith("RESULT\t")]
    return [r[1:] for r in rows if r[0] == name]


def values(fields):
    return dict(f.split("=", 1) for f in fields if "=" in f)


def sweep(run):
    rows = [values(r) for r in found(run, "sweep", "sweep")]
    # Two states, three ways to stop; none of them without a point.
    if len(rows) != 6 or any(int(r["points"]) == 0 for r in rows):
        return "no whole sweep"
    return str(sum(int(r["lost"]) for r in rows))


def stop_token(run):
    rows = found(run, "stop-token", "stop-token")
    return values(rows[-1])["token"] if rows else "no record"


def uki_no_size(run):
    rows = found(run, "uki-no-size", "uki-no-size")
    return rows[-1][0] if rows else "no record"


def key_copies(run):
    rows = found(run, "stop-ugrd", "stop-ugrd")
    if not rows:
        return "no record"
    v = values(rows[-1])
    if v["stopped"] != "yes" or v["copy_seen"] != "yes":
        return "not stopped with a copy there"
    return v["left_after_second_run"]


KEYS = {"result": result, "dracut": dracut, "ugrd": ugrd, "note": note, "link": link, "target": target, "xattr": xattr, "sweep": sweep,
        "stop-token": stop_token, "uki-no-size": uki_no_size, "key-copies": key_copies}


def fits(expected, seen):
    if expected == ">0":
        return seen.isdigit() and int(seen) > 0
    return seen == expected


def main():
    a = argparse.ArgumentParser(description="what the Gentoo fault runs show")
    a.add_argument("--steps")
    a.add_argument("--runs", type=Path, default=Path("/bkoscratch/holttest1d"))
    a.add_argument("--logs", type=Path, default=HERE.parents[1] / "logs")
    a.add_argument("--expect", type=Path, default=HERE / "expect.tsv")
    o = a.parse_args()
    steps = None
    if o.steps:
        lines = (sys.stdin if o.steps == "-" else open(o.steps)).read().splitlines()
        # "run SIDE CASE GUEST" or "stop SIDE GUEST", as (CASE, SIDE, GUEST).
        steps = {(w[2] if w[0] == "run" else "stop", w[1], w[-1]) for w in map(str.split, lines) if w}
    rows = [x.split("\t") for x in o.expect.read_text().splitlines() if x and not x.startswith("#")]
    out, results = [("CASE", "SIDE", "GUEST", "RESULT", "LOOKED FOR", "EXPECTED", "SEEN", "", "FAULT")], {}
    good = bool(rows)
    for case, side, guest, key, expected, fault, sure in rows:
        run = o.logs / f"stop-{side}-{guest}" if case == "stop" else o.runs / f"gbt-{side}-{case}" / guest
        if steps is not None and (case, side, guest) not in steps:
            continue
        if run not in results:
            results[run] = result(run)
        seen = results[run] if results[run] == "no run" else KEYS[key](run)
        ok = fits(expected, seen)
        good &= ok
        out.append((case, side, guest, results[run], key, expected, seen, "ok" if ok else "NOT",
                    "" if fault == "0" else fault + ("" if sure == "sure" else ", " + sure)))
    width = [max(len(r[i]) for r in out) for i in range(len(out[0]))]
    for r in out:
        print("  ".join(c.ljust(w) for c, w in zip(r, width)).rstrip())
    return 0 if good and len(out) > 1 else 1


if __name__ == "__main__":
    sys.exit(main())
