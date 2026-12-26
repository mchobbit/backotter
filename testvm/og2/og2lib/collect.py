"""`og2 collect RUN`: the run's job results from the hosts into the controller (§5.1, §8.3).

From each host's /bkoscratch/og2/runs/RUN/ the small files only (job.json, result.json,
findings.jsonl, known-hits.tsv, the replay and minimize jobs' replay.jsonl and minimized.jsonl,
and each finding's input under artifacts/ up to 1 MiB) go to
OG2_ROOT/runs/RUN/hosts/HOST/; the bulk stays on the host (7 days, 14 with a finding: the
janitor rows).  Collect only indexes: OG2_ROOT/runs/RUN/collected.jsonl gets one line per raw
finding ({host, job, raw, dir}) and results.jsonl one per job result; dedup reads the first,
the ledger rows the second.
"""

import os

from . import append_jsonl, og2_root, read_json, read_jsonl

HOST_RUNS = "/bkoscratch/og2/runs"
FILTERS = ("+ */", "+ job.json", "+ result.json", "+ findings.jsonl", "+ known-hits.tsv", "+ replay.jsonl",
           "+ minimized.jsonl", "+ artifacts/**", "- *")
MAX_SIZE = "1m"


def run_dir(run, root=None):
    return os.path.join(root or og2_root(), "runs", run)


def pull(remote, run, hosts, root=None):
    """{host: (exit, stderr tail)}: each host's RUN dir's small files into hosts/HOST/."""
    out = {}
    for h in hosts:
        dst = os.path.join(run_dir(run, root), "hosts", h)
        rc, _, err = remote.pull(h, f"{HOST_RUNS}/{run}", dst, filters=FILTERS, max_size=MAX_SIZE)
        out[h] = (rc, (err or "").strip()[-300:])
    return out


def index(run, root=None):
    """(raw findings, job results) from hosts/*/JOB/, written to collected.jsonl and results.jsonl
    (both replaced)."""
    base = os.path.join(run_dir(run, root), "hosts")
    found, results = [], []
    for h in sorted(os.listdir(base)) if os.path.isdir(base) else ():
        hd = os.path.join(base, h)
        for jn in sorted(os.listdir(hd)):
            jd = os.path.join(hd, jn)
            job = read_json(os.path.join(jd, "job.json"))
            if not isinstance(job, dict):
                continue
            res = read_json(os.path.join(jd, "result.json"))
            results.append({"host": h, "job": job, "result": res})
            for raw in read_jsonl(os.path.join(jd, "findings.jsonl")):
                found.append({"host": h, "job": job, "raw": raw, "dir": jd})
    rd = run_dir(run, root)
    for name, rows in (("collected.jsonl", found), ("results.jsonl", results)):
        p = os.path.join(rd, name)
        if os.path.exists(p):
            os.remove(p)
        append_jsonl(p, rows)
    return found, results
