"""og2's rows in Test2's ledger (ottergrind2.md §6, decision 4).

One row per source and target per cycle, family "og2", cell og2:SOURCE/TARGET, on the
controller's MAC_ROOT/ledger/mac.jsonl, by t2's ledger writer (t2lib/ledger.py):
  PASS     the budget ran and found nothing new
  FAIL     a new signature (a fork SIG included); fails lists them
  HARNESS  a job broke (and nothing new was found)
A target whose jobs were all STOPPED gets no row (its budget did not run).

Key inputs (the hard groups): harness (og2 CLI, og2-host, og2lib, the targets and overlay
trees), bin (the holt code digest, as t2's keys.holt_code; the round's tool versions), host
(the toolchains).

Rows are written only for a named run: OG2_WORD (or WORD) one of WORDS (the workflow's
OtterGrind2, a by-hand `og2 grind`), never for a plant (§10).  Phase 2 put "og2" in t2lib's
FAMILIES (testvm/og2/phase2/README.md).  Where a t2lib lacks it (a checkout before Phase 2)
t2's validate() refuses family og2, so the rows are validated as if it were there and held in
OG2_ROOT/runs/RUN/ledger-held.jsonl;
`og2 ledger-flush RUN` appends them once the line is in (the writer skips an origin already
there, so a flush twice is harmless).
"""

import glob
import os
import sys

from . import OG2_DIR, REPO, TESTVM, append_jsonl, og2_root, read_jsonl, sha256_hex, file_sha256

FAMILY = "og2"
WORD_ENV = "OG2_WORD"
WORDS = ("OtterGrind2", "og2-grind")
HARNESS_FILES = ("og2", "og2-host", "og2lib/*.py")
HARNESS_TREES = ("targets", "overlay")
CLASS_OF = {"PASS": "pass", "FAIL": "fail", "HARNESS": "harness"}


def _t2():
    p = os.path.join(TESTVM, "test2")
    if p not in sys.path:
        sys.path.insert(0, p)
    from t2lib import ledger as t2ledger   # noqa: E402
    import t2lib                            # noqa: E402
    return t2lib, t2ledger


def tree_digest(root, rel_base):
    """dir:HEX over sorted "path<TAB>sha256" lines of ROOT's files (target/, __pycache__ left out), or absent."""
    if not os.path.isdir(root):
        return "absent"
    lines = []
    for dp, dns, fns in os.walk(root):
        dns[:] = sorted(d for d in dns if d not in ("target", "__pycache__", ".git"))
        for fn in sorted(fns):
            if fn.endswith(".pyc") or fn == ".DS_Store":
                continue
            p = os.path.join(dp, fn)
            rel = os.path.relpath(p, rel_base).replace(os.sep, "/")
            lines.append(f"{rel}\t{file_sha256(p) or sha256_hex(os.readlink(p))}\n")
    return "dir:" + sha256_hex("".join(sorted(lines)))


def harness(og2_dir=OG2_DIR):
    out = {}
    base = os.path.dirname(os.path.dirname(og2_dir))
    for pat in HARNESS_FILES:
        for p in sorted(glob.glob(os.path.join(og2_dir, pat))):
            out[os.path.relpath(p, base).replace(os.sep, "/")] = "sha256:" + file_sha256(p)
    for t in HARNESS_TREES:
        out[f"testvm/og2/{t}/**"] = tree_digest(os.path.join(og2_dir, t), base)
    return out


def holt_code(checkout=REPO):
    """t2's holt CODE (keys.holt_code): sha256 over sorted "path<TAB>sha256" lines of holt/** less
    target/, tests/ and *.md (and __pycache__, .pyc, .DS_Store, as every t2 source leaves out)."""
    lines = []
    base = os.path.join(checkout, "holt")
    for dp, dns, fns in os.walk(base):
        rel_dir = os.path.relpath(dp, checkout).replace(os.sep, "/")
        dns[:] = [d for d in dns if d not in ("__pycache__",) and not (rel_dir == "holt" and d in ("target", "tests"))]
        for fn in fns:
            rel = f"{rel_dir}/{fn}"
            if fn.endswith((".md", ".pyc")) or fn == ".DS_Store":
                continue
            p = os.path.join(dp, fn)
            lines.append((rel, file_sha256(p) if not os.path.islink(p) else sha256_hex(os.readlink(p))))
    return sha256_hex("".join(f"{p}\t{s}\n" for p, s in sorted(lines)))


def inputs(bins=None, toolchains=None, og2_dir=OG2_DIR):
    return {"harness": harness(og2_dir), "bin": dict(bins or {}), "host": dict(toolchains or {})}


def cell(source, target):
    return f"{FAMILY}:{source}/{target}"


def rows(run, results, newby, inp, word, commit=None):
    """The cycle's rows from RESULTS (collect's results.jsonl lines) and NEWBY ({(source, target):
    [new SIGs]}, dedup's)."""
    t2lib, t2ledger = _t2()
    per = {}
    for r in results:
        job, res = r.get("job") or {}, r.get("result") or {}
        if job.get("plant") or job.get("cls") == "build":      # a host's builds are no source's result
            continue
        per.setdefault((job.get("source"), job.get("target")), []).append((job, res))
    out = []
    for (src, tgt), lst in sorted(per.items()):
        verdicts = [res.get("verdict") or "HARNESS" for _, res in lst]
        new = sorted(set(newby.get((src, tgt), [])))
        if new:
            v, fails = "FAIL", [f"new SIG {s}" for s in new]
        elif "HARNESS" in verdicts or "FAIL" in verdicts:
            v = "HARNESS"
            fails = [f"{res.get('job')}: {res.get('reason') or res.get('verdict')}"
                     for _, res in lst if res.get("verdict") in ("HARNESS", "FAIL", None)]
        elif all(x == "STOPPED" for x in verdicts):
            continue
        else:
            v, fails = "PASS", []
        starts = sorted(res.get("start") for _, res in lst if res.get("start"))
        out.append(t2ledger.complete({
            "origin": f"og2:{run}:{src}/{tgt}", "family": FAMILY, "cell": cell(src, tgt), "kind": "run",
            "run": run, "word": word, "rule": "og2", "attempt": 1, "inputs": inp, "valid": True, "verdict": v,
            "class": CLASS_OF[v], "commit": commit, "committed": commit is not None, "copy": "og2-wt",
            "start": starts[0] if starts else t2lib.utc_now(), "fails": fails[:20],
            "wall_s": sum(int(res.get("wall_s") or 0) for _, res in lst),
            "extra": {"jobs": len(lst), "sigs": new, "hosts": sorted({j.get("host") for j, _ in lst if j.get("host")})}}))
    return out


def family_known():
    t2lib, _ = _t2()
    return FAMILY in t2lib.FAMILIES


def validate(row):
    """t2's validate(), with family og2 taken as known when FAMILIES lacks it (a t2lib before Phase 2)."""
    _, t2ledger = _t2()
    if FAMILY in t2ledger.FAMILIES:
        return t2ledger.validate(row)
    saved = t2ledger.FAMILIES
    t2ledger.FAMILIES = tuple(saved) + (FAMILY,)
    try:
        return t2ledger.validate(row)
    finally:
        t2ledger.FAMILIES = saved


def recording(word=None, plant=False):
    """(write?, why not)."""
    if plant:
        return False, "a plant run writes no ledger row (§10)"
    w = word or os.environ.get(WORD_ENV)
    if not w:
        return False, f"{WORD_ENV} isn't set: no named og2 run (the workflow sets OtterGrind2, og2 grind og2-grind)"
    if w not in WORDS:
        return False, f"{WORD_ENV}={w!r} isn't one of {', '.join(WORDS)}"
    return True, None


def held_path(run, root=None):
    return os.path.join(root or og2_root(), "runs", run, "ledger-held.jsonl")


def write_rows(run, rs, mac_ledger=None, root=None, say=print):
    """Validated rows to t2's ledger, or held while FAMILIES lacks og2; (written, held, bad)."""
    bad = [(r["cell"], e) for r in rs for e in validate(r)]
    if bad:
        say(f"og2: ledger rows not written: {bad[:3]}")
        return 0, 0, len(bad)
    if not family_known():
        append_jsonl(held_path(run, root), rs)
        say(f"og2: {len(rs)} ledger row(s) held in {held_path(run, root)}: t2lib FAMILIES has no og2 yet "
            "(Phase 2, testvm/og2/phase2/README.md); `og2 ledger-flush {run}` writes them then")
        return 0, len(rs), 0
    t2lib, t2ledger = _t2()
    path = mac_ledger or t2lib.mac_ledger_file()
    t2ledger.Ledger(path).append_rows(rs)
    return len(rs), 0, 0


def flush(run, mac_ledger=None, root=None, say=print):
    rs = read_jsonl(held_path(run, root))
    if not rs:
        say(f"og2: no held rows for {run}")
        return 0
    if not family_known():
        say("og2: t2lib FAMILIES has no og2 yet: nothing written")
        return 0
    t2lib, t2ledger = _t2()
    res = t2ledger.Ledger(mac_ledger or t2lib.mac_ledger_file()).append_rows(rs)
    n = sum(1 for _, appended in res if appended)
    say(f"og2: {n} row(s) written, {len(rs) - n} there already")
    return n
