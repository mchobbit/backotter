"""The findings store (ottergrind2.md §5.1, §5.2), on the controller.

OG2_ROOT/findings.jsonl is append-only: one event a line, never rewritten.
  new     a SIG first seen: kind, fields, fork, source, target, run, host, job, summary
  seen    an open, known or fork-reported SIG seen again: the count and an example
  status  a SIG's status changes: open, fixed, known, fork-reported, regressed, flaky,
          unminimized, user-item (with a note, a commit).  user-item: open, but only the user can
          move it (its fix changes what a restore writes, §9): sweeps and replays go on, and close
          it once it is fixed; it is never bundled for a fixer again (`og2 user-item`)
State is the fold of the events (state()).  OG2_ROOT/findings/SIG/ holds what a fixer
starts from: the first example's input, its replay command (replay.txt) and log excerpt
(excerpt.txt).

testvm/og2/known.tsv (committed; its columns are `sig status file line message note`, OG2-4's
targets/src/known.rs) holds known and fork-reported SIGs as rows with a SIG and `-` for file,
line and message; its panic rows (sig `-`: a known panic site and message) are the fuzz hooks'
and not read here.  A plant job's finding never reaches this store (§10): its events carry
`plant` and add() refuses them anywhere but a prove store (OG2_ROOT/prove/RUN/, plants.py), which
has this store's layout and is passed as ROOT.
"""

import os
import re
import shutil

from . import OG2_DIR, Og2Error, append_jsonl, og2_root, read_jsonl, utc_now

STATUSES = ("open", "fixed", "known", "fork-reported", "regressed", "flaky", "unminimized", "user-item")
OPEN = ("open", "regressed", "flaky", "unminimized", "user-item")     # not fixed, not quiet
QUIET = ("known", "fork-reported")    # counted, not reported
SIG_RE = re.compile(r"[0-9a-f]{16}(\.\d+)?\Z")
MAX_EXAMPLES = 5


def store_path(root=None):
    return os.path.join(root or og2_root(), "findings.jsonl")


def sig_dir(sig, root=None):
    return os.path.join(root or og2_root(), "findings", sig)


def known_path():
    return os.path.join(OG2_DIR, "known.tsv")


def read_known(path=None):
    """{SIG: (status, note)} of known.tsv's SIG rows."""
    out = {}
    try:
        with open(path or known_path(), encoding="utf-8") as f:
            for line in f:
                if not line.strip() or line.startswith("#"):
                    continue
                cols = line.rstrip("\n").split("\t")
                if SIG_RE.match(cols[0]) and len(cols) > 1 and cols[1] in QUIET:
                    # sig status file line message note (targets/src/known.rs); a short row: sig status note
                    out[cols[0]] = (cols[1], cols[5] if len(cols) > 5 else cols[2] if len(cols) > 2 else "")
    except OSError:
        pass
    return out


def _event(ev, sig, **kw):
    return dict(kw, ev=ev, sig=sig, t=kw.get("t") or utc_now(), id=os.urandom(6).hex())


def state(root=None, known=None):
    """{SIG: record} folded from the store, known.tsv's statuses over open ones."""
    recs = {}
    for e in read_jsonl(store_path(root)):
        s = e.get("sig")
        if not s:
            continue
        if e.get("ev") == "new":
            if s in recs:
                r = recs[s]
                r["count"] += 1
            else:
                r = recs[s] = {"sig": s, "kind": e.get("kind"), "fields": e.get("fields"), "fork": e.get("fork"),
                               "summary": e.get("summary"), "status": "open", "count": 1, "first": e.get("t"),
                               "sources": [], "targets": [], "examples": [], "parent": e.get("parent"),
                               "plant": e.get("plant")}
            _example(r, e)
        elif e.get("ev") == "seen" and s in recs:
            recs[s]["count"] += 1
            _example(recs[s], e)
        elif e.get("ev") == "status" and s in recs:
            recs[s]["status"] = e.get("status")
            for k in ("commit", "fixed_by", "bundle"):
                if e.get(k):
                    recs[s][k] = e[k]
    for s, (st, _) in (read_known() if known is None else known).items():
        if s in recs and recs[s]["status"] in ("open",):
            recs[s]["status"] = st
    return recs


def _example(r, e):
    r["last"] = e.get("t")
    r["last_run"] = e.get("run") or r.get("last_run")
    for k, lst in (("source", "sources"), ("target", "targets")):
        if e.get(k) and e[k] not in r[lst]:
            r[lst].append(e[k])
    if len(r["examples"]) < MAX_EXAMPLES:
        r["examples"].append({k: e.get(k) for k in ("run", "host", "job", "input", "t")})


def add(events, root=None):
    from .plants import is_store
    prove = is_store(root)
    for e in events:
        if e.get("plant") and not prove:
            raise Og2Error(f"a plant job's finding ({e.get('sig')}) never reaches findings.jsonl (§10): "
                           "the prove store only")
    if events:
        append_jsonl(store_path(root), events)


def _plant(job):
    return {"plant": job["plant"]} if job.get("plant") else {}


def new_event(sig, raw, fields, job, host):
    return _event("new", sig, kind=raw.get("kind"), fields=fields, fork=raw.get("fork"),
                  summary=(raw.get("summary") or "")[:200], source=job.get("source"), target=job.get("target"),
                  run=job.get("run"), host=host, job=job.get("job"), input=raw.get("input"),
                  parent=raw.get("parent"), **_plant(job))


def seen_event(sig, raw, job, host):
    return _event("seen", sig, source=job.get("source"), target=job.get("target"), run=job.get("run"),
                  host=host, job=job.get("job"), input=raw.get("input"), **_plant(job))


def status_event(sig, status, note=None, commit=None, **extra):
    """EXTRA: fixed_by (sweep, a bundle, a fixer), bundle (cN-B)."""
    if status not in STATUSES:
        raise Og2Error(f"status {status!r} not one of {', '.join(STATUSES)}")
    return _event("status", sig, status=status, note=note, commit=commit,
                  **{k: v for k, v in extra.items() if v is not None})


def set_status(sig, status, note=None, commit=None, root=None, **extra):
    recs = state(root)
    if sig not in recs:
        raise Og2Error(f"no finding {sig}")
    add([status_event(sig, status, note, commit, **extra)], root)


def user_item(sig, why, patch=None, root=None):
    """An open SIG becomes the user's: WHY, and the fix as a patch in findings/SIG/user-item.patch."""
    rec = state(root).get(sig)
    if not rec:
        raise Og2Error(f"no finding {sig}")
    if rec["status"] not in OPEN:
        raise Og2Error(f"{sig} is {rec['status']}, not open: no user item")
    if patch:
        os.makedirs(sig_dir(sig, root), exist_ok=True)
        shutil.copyfile(patch, os.path.join(sig_dir(sig, root), "user-item.patch"))
    add([status_event(sig, "user-item", why)], root)


def crate_of(rec):
    """holt or rescue: the crate of a finding's fuzz target (its first), or None."""
    from .sig import crate_of_target
    for t in rec.get("targets") or ():
        c = crate_of_target(t)
        if c:
            return c
    return None


def ck_of(rec):
    """(CK, FILE) of a store record (None, None: no cause key: a fork or guest finding)."""
    from .sig import cause_key, ck_file
    if rec.get("kind") not in ("crash", "oracle", "fault", "layout", "weak-test", "ub") or rec.get("fork"):
        return None, None
    ck = cause_key(rec["kind"], rec.get("fields") or {})
    return ck, ck_file(rec["kind"], rec.get("fields") or {}, ck, crate_of(rec))


def next_sig(sig, recs):
    """A fixed SIG seen again whose replay passes is a new SIG: SIG.2, SIG.3, ..."""
    base = sig.split(".")[0]
    n = 2
    while f"{base}.{n}" in recs:
        n += 1
    return f"{base}.{n}"


def write_sig_dir(sig, raw, src_dir, root=None):
    """findings/SIG/: the example input (from SRC_DIR, the collected job dir), replay.txt, excerpt.txt."""
    d = sig_dir(sig, root)
    os.makedirs(d, exist_ok=True)
    inp = raw.get("input")
    if inp and src_dir:
        p = os.path.normpath(os.path.join(src_dir, inp))
        if p.startswith(os.path.normpath(src_dir) + os.sep) and os.path.isfile(p):
            os.makedirs(os.path.join(d, "input"), exist_ok=True)
            shutil.copy2(p, os.path.join(d, "input", os.path.basename(p)))
    if raw.get("replay"):
        with open(os.path.join(d, "replay.txt"), "w", encoding="utf-8") as f:
            f.write(raw["replay"].rstrip("\n") + "\n")
    text = raw.get("excerpt") or raw.get("report") or ""
    if text:
        with open(os.path.join(d, "excerpt.txt"), "w", encoding="utf-8") as f:
            f.write("\n".join(text.splitlines()[:80]) + "\n")
    return d


def merge(other_root, root=None):
    """`og2 merge-findings DIR`: DIR's events not in ours (by id) appended, its findings/SIG/ and
    fork-items/SIG/ dirs copied where ours has none; (events added, dirs copied)."""
    mine = {e.get("id") for e in read_jsonl(store_path(root))}
    theirs = [e for e in read_jsonl(store_path(other_root))
              if e.get("id") and e["id"] not in mine and not e.get("plant")]      # a plant's: never (§10)
    if theirs:
        append_jsonl(store_path(root), theirs)
    copied = 0
    for sub in ("findings", "fork-items"):
        src = os.path.join(other_root, sub)
        if not os.path.isdir(src):
            continue
        for s in sorted(os.listdir(src)):
            dst = os.path.join(root or og2_root(), sub, s)
            if SIG_RE.match(s) and not os.path.exists(dst):
                shutil.copytree(os.path.join(src, s), dst, symlinks=True)
                copied += 1
    return len(theirs), copied
