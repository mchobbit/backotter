#!/usr/bin/env python3
"""A stand-in for holt's bs2_plan test binary (holt/tests/bs2_plan.rs) in og2's S5 tests: it reads
BS2_PLAN_JOBS and writes BS2_PLAN_OUT as the real one does, with a plan text made from each job's
layout (sfdisk scripts from its partitions, the fit's shifts as tier0.py models them; an mke2fs a
ext filesystem with its -U and -b).  FAKE_PLAN_MODE:
  clean    every job planned (exit 0), the plan as the layout says
  round    the plan's partition starts rounded down to 1 MiB (the unaligned-start plant)
  nob      the mke2fs lines without -b (the ext4 -b plant)
  refuse   every job refused: code 4; with --json, problems coded FAKE_PLAN_CODES (default
           data_wont_fit; "other" for an uncoded one)
  labelexec  as clean, and each ext label set again by `sh -c 'e2label DEV "LABEL"'` (the
           s5-label-exec plant: the label's text in double quotes inside an sh -c script)
  labelmangle  as clean, the mke2fs -L label with " ' $ ` and newline made _ (the
           s5-label-changed plant)
Labels as load gives them: mke2fs -L (shell-quoted as holt's shell_quote), a GPT name in the
sfdisk script's name="..." or, with a double quote or a backslash, a later `sfdisk --part-label`.
FAKE_PANIC=SUBSTR: a job whose id holds it panics (the process exits 101, as a load panic does).
FAKE_PLAN_LOG: each call's job ids appended (one line a call).
"""

import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "..", "backshot2"))
from bs2lib import dumpx, sweep, tier0  # noqa: E402

EXT = ("ext2", "ext3", "ext4")
SAFE = set(b"-_./:=,+@%^")


def shq(s):
    """holt's load::shell_quote."""
    if s and all(chr(c).isalnum() and c < 128 or c in SAFE for c in s.encode("utf-8", "surrogateescape")):
        return s
    return "'" + s.replace("'", "'\\''") + "'"


def plan_one(job, mode):
    with open(job["layout"]) as f:
        lay = json.load(f)
    names = job.get("names") or {}
    opts = job.get("options") or []
    targets = job.get("targets") or {}
    maps = [[dk["name"], names.get(dk["name"], dk["name"]), targets.get(dk["name"], dk["size_bytes"])]
            for dk in dumpx.disks(lay)]
    if mode == "refuse" or "--json" in opts:
        if "--json" in opts:
            codes = (os.environ.get("FAKE_PLAN_CODES") or "data_wont_fit").split(",")
            out = json.dumps({"format": "bko-holt-plan", "problems": [{"code": c, "text": "no"} for c in codes]})
            return {"id": job["id"], "code": 4, "out": out, "err": "", "violations": [], "checked": [], "maps": maps}
        if mode == "refuse":
            return {"id": job["id"], "code": 4, "out": "# PLAN PROBLEMS\n#   - the fake refuses it\n", "err": "",
                    "violations": [], "checked": [], "maps": maps}
    case = {"load_options": opts, "edits": []}
    try:
        shifts = tier0.fit_shifts(lay, targets, case)
    except Exception:                    # noqa: BLE001
        shifts = {}
    lines = ["# ---- partition ----"]
    paths = {}
    for dk in dumpx.disks(lay):
        tgt = "/dev/" + names.get(dk["name"], dk["name"])
        gpt = (dumpx.table(dk) or {}).get("type") == "gpt"
        late = []
        lines.append(f"sfdisk --wipe always --wipe-partitions always {tgt} <<'EOF'")
        for p in dk.get("partitions") or []:
            paths[p["name"]] = f"{tgt}{p['number']}"
            if p.get("extended"):
                continue
            start = p["start_lba"] + shifts.get(p["name"], 0)
            if mode == "round":
                start -= start % 2048
            nm = ""
            if gpt and p.get("partlabel"):
                if any(x in p["partlabel"] for x in '"\\\n'):
                    late.append(f"sfdisk --part-label -- {tgt} {p['number']} {shq(p['partlabel'])}")
                else:
                    nm = ', name="' + p["partlabel"] + '"'
            lines.append(f"{tgt}{p['number']} : start={start}, size={p['sectors']}, type=83{nm}")
        lines.append("EOF")
        lines += late
    lines.append("# ---- format ----")
    for dev, c in dumpx.filesystems(lay):
        if c.get("type") in EXT and c.get("uuid"):
            path = paths.get(dev["name"], "/dev/x")
            argv = ["mke2fs", "-F", "-q", "-t", c["type"], "-U", c["uuid"]]
            label = c.get("label")
            if label:
                lines.append(f"# {dev['name']}: {c['type']} {json.dumps(label)}")
                if mode == "labelmangle":
                    label = "".join("_" if x in "\"'$`\n" else x for x in label)
                argv += ["-L", shq(label)]
            if mode != "nob" and c.get("block_size"):
                argv += ["-b", str(c["block_size"])]
            lines.append(" ".join(argv + [path, f"{(c.get('blocks') or 1) * (c.get('block_size') or 1024) // 1024}k"]))
            if label and mode == "labelexec":
                lines.append("sh -c " + shq(f'e2label {path} "{label}"'))
    lines.append("# ---- mount ----")
    return {"id": job["id"], "code": 0, "out": "\n".join(lines) + "\n", "err": "", "violations": [],
            "checked": ["fake"], "maps": maps}


def main():
    mode = os.environ.get("FAKE_PLAN_MODE") or "clean"
    jobs_path = os.environ["BS2_PLAN_JOBS"]
    out_path = os.environ.get("BS2_PLAN_OUT") or jobs_path + ".out"
    with open(jobs_path) as f:
        jobs = [json.loads(x) for x in f if x.strip()]
    if os.environ.get("FAKE_PLAN_LOG"):
        with open(os.environ["FAKE_PLAN_LOG"], "a") as f:
            f.write(" ".join(j["id"] for j in jobs) + "\n")
    bad = os.environ.get("FAKE_PANIC")
    if bad and any(bad in j["id"] for j in jobs):
        print("running 1 test")
        print("thread 'bs2_plan_jobs' panicked at holt/src/load/fit.rs:2212:20:\nattempt to subtract with overflow")
        print("stack backtrace:\n   0: bko_holt::load::fit::Fitter::data_fits\n             at ./src/load/fit.rs:2212:20")
        sys.exit(101)
    with open(out_path, "w") as f:
        for j in jobs:
            f.write(json.dumps(plan_one(j, mode)) + "\n")
    print("test bs2_plan_jobs ... ok")


if __name__ == "__main__":
    main()
