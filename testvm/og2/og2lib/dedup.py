"""`og2 dedup`: a run's collected raw findings into SIG events and cN-findings.tsv (§5.2, §8.3).

Each raw finding (collect.py's collected.jsonl: host, job, raw, dir) gets its SIG (sig.py).
Against the store (findings.py state(), with known.tsv):
  new            a SIG never seen: a "new" event, findings/SIG/ written
  seen           an open (or regressed, flaky, unminimized) SIG again: a count and an example
  known          a known.tsv or store "known" SIG: counted, not reported
  fork-reported  a fork SIG written up already: counted, replayed, not re-filed
  fixed-seen     a fixed SIG again: its minimized case is replayed on the head (`og2 replay`,
                 OG2-11), and resolve_fixed() records the answer: fails -> regressed; passes ->
                 a new SIG (SIG.2)
A plant job's finding is left out (it goes to the prove store, OG2-3), and so is a raw finding
whose signature can't be made (a harness problem: listed, never a SIG).
"""

import os

from . import Og2Error, findings, sig as SIG

TSV_HEAD = ("sig", "verdict", "kind", "fork", "count_run", "count_all", "sources", "targets", "summary", "example")


def run(collected, root=None, known=None):
    """(rows for the TSV, {(source, target): [new SIGs]}, [problems], plants left out)."""
    recs = findings.state(root, known)
    known = findings.read_known() if known is None else known
    events, out, newby, problems, plants = [], {}, {}, [], 0
    for c in collected:
        job, raw, host = c.get("job") or {}, c.get("raw") or {}, c.get("host")
        if job.get("plant"):
            plants += 1
            continue
        try:
            fields = SIG.fields_of(raw)
            s = SIG.make(raw.get("kind"), fields, raw.get("fork"))
        except Og2Error as e:
            problems.append(f"{host}:{job.get('job')}: {e}")
            continue
        key = (job.get("source"), job.get("target"))
        if s not in recs and s not in out:
            events.append(findings.new_event(s, raw, fields, job, host))
            if s in known:
                verdict = known[s][0]
                events.append(findings.status_event(s, verdict, "known.tsv"))
            else:
                verdict = "new"
                newby.setdefault(key, []).append(s)
                findings.write_sig_dir(s, raw, c.get("dir"), root)
            out[s] = {"sig": s, "verdict": verdict, "kind": raw.get("kind"), "fork": _fork(raw),
                      "count_run": 1, "count_all": 1, "sources": [job.get("source")], "targets": [job.get("target")],
                      "summary": (raw.get("summary") or _summary(fields))[:120],
                      "example": f"{host}:{job.get('job')}:{raw.get('input') or '-'}"}
            continue
        events.append(findings.seen_event(s, raw, job, host))
        if s in out:
            r = out[s]
            if r["verdict"] == "new" and s not in newby.setdefault(key, []):
                newby[key].append(s)          # new this cycle: each source and target that found it
            r["count_run"] += 1
            r["count_all"] += 1
            for k, v in (("sources", job.get("source")), ("targets", job.get("target"))):
                if v not in r[k]:
                    r[k].append(v)
            continue
        rec = recs[s]
        st = rec["status"]
        verdict = {"fixed": "fixed-seen"}.get(st, st if st in findings.QUIET else "seen")
        out[s] = {"sig": s, "verdict": verdict, "kind": rec.get("kind"), "fork": _fork(rec),
                  "count_run": 1, "count_all": rec["count"] + 1, "sources": [job.get("source")],
                  "targets": [job.get("target")], "summary": (rec.get("summary") or "")[:120],
                  "example": f"{host}:{job.get('job')}:{raw.get('input') or '-'}"}
    findings.add(events, root)
    return list(out.values()), newby, problems, plants


def _fork(r):
    f = r.get("fork")
    return f"{f.get('tool')} {f.get('version')}" if isinstance(f, dict) else ""


def _summary(fields):
    if "message" in fields:
        return f"{fields.get('class')}: {fields.get('message')}"
    return " ".join(str(v) for v in fields.values() if v not in (None, "", []))


def write_tsv(rows, path):
    os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
    order = {"new": 0, "fixed-seen": 1, "seen": 2, "regressed": 2, "fork-reported": 3, "known": 4}
    with open(path, "w", encoding="utf-8") as f:
        f.write("\t".join(TSV_HEAD) + "\n")
        for r in sorted(rows, key=lambda r: (order.get(r["verdict"], 2), -r["count_run"], r["sig"])):
            f.write("\t".join(_cell(r[k]) for k in TSV_HEAD) + "\n")
    return path


def _cell(v):
    if isinstance(v, list):
        v = ",".join(str(x) for x in v if x)
    return str(v).replace("\t", " ").replace("\n", " ")


def resolve_fixed(sig, replay_failed, root=None):
    """A fixed SIG seen again, after its replay on the head: fails -> `regressed` (the same SIG);
    passes -> a new SIG (SIG.2, its parent SIG).  Returns the SIG the finding is now under."""
    recs = findings.state(root)
    if sig not in recs:
        raise Og2Error(f"no finding {sig}")
    if replay_failed:
        findings.add([findings.status_event(sig, "regressed", "seen again after its fix; replay fails")], root)
        return sig
    rec = recs[sig]
    s2 = findings.next_sig(sig, recs)
    raw = {"kind": rec.get("kind"), "fork": rec.get("fork"), "summary": rec.get("summary"), "parent": sig}
    ex = (rec.get("examples") or [{}])[-1]
    findings.add([findings.new_event(s2, raw, rec.get("fields"), {"run": ex.get("run"), "job": ex.get("job"),
                                                                    "source": (rec.get("sources") or [None])[-1],
                                                                    "target": (rec.get("targets") or [None])[-1]},
                                     ex.get("host"))], root)
    return s2
