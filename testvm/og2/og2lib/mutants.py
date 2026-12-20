"""S6's mutation testing (ottergrind2.md §4.6, §5.2, §5.4, §8.5): slices, shards, cargo-mutants'
output into weak-test findings, mutants-skip.tsv, and the `mutants` host job's body (OG2-10).

Slices.  A slice is one file with its module's test filter: CRATE:src/FILE.rs, its tests
`cargo test --lib MODULE::` (src/probe/ufs.rs -> probe::ufs::, src/probe/mod.rs -> probe::).
holt: the restriction-lint parser files (every holt/src file whose crate-level #![warn(...)] names
clippy::indexing_slicing: 28 at OG2-10), luksfetch.rs, load/{sizes,readback,fit}.rs; rescue:
app/time.rs, text.rs, term/keys.rs.  slices(TREE) finds them in a tree, in that order.

The command (cargo-mutants on stable 1.94.1, §7.2, offline):
  cargo mutants --dir TREE/CRATE --file src/FILE.rs --timeout-multiplier 2 --jobs 2
                --shard K/N --output OUT [--re FN] -- --lib MODULE::
(after `--`: cargo test's own arguments, so only the module's lib tests judge a mutant).  Counting:
the same with --list (one mutant a line, no build); a slice of COUNT mutants has
N = ceil(COUNT / PER_JOB) shards, PER_JOB mutants one 60-min job of 2 slots takes (2 slot-hours at
40 a slot-hour, §4.6's low estimate: 80; OG2_MUTANTS_PER_JOB or the job's params.per_job).

Outcomes: OUT/mutants.out/{missed,caught,timeout,unviable}.txt, one mutant a line,
`src/FILE.rs:LINE:COL: DESCRIPTION`.  A missed mutant is a `weak-test` finding (§5.2: file,
function, mutation operator): FILE from the repo root (holt/src/...), the function's last name,
the operator the description without its function: "replace check_bytes -> Option<String> with
None" -> function check_bytes, operator "replace -> Option<String> with None"; "replace == with !=
in Foo::bar" -> bar, "replace == with !="; "delete match arm None in f" -> f, "delete match arm
None".  No line number: a missed mutant keeps its SIG when the file moves.

mutants-skip.tsv (testvm/og2/): equivalent mutants, `FILE<TAB>FUNCTION<TAB>OPERATOR<TAB>PROOF`
(PROOF one line saying why no test can kill it); a missed mutant matching a row is counted
`skipped`, never a finding.  A new row gets a light lines-review (§8.3).

The mutants job (og2-host, class mutants, params {slice: CRATE:src/FILE.rs, shard: K (0: the whole
slice, a plant's), sha, re, per_job, cargo}): counts the slice, runs shard K of N (K past N: nothing
to do), parses the outcomes; KEEP/findings.jsonl (missed, not skipped), KEEP/artifacts/s6.json
({slice, sha, shard, shards, count, caught, missed, skipped, timeout, unviable, complete}: the
controller's books, s6.absorb).  Exit 0 when it ran, 3 on a harness problem (no cargo-mutants, a
baseline that fails: cargo-mutants' exit 4, a slice not in the tree).
"""

import json
import math
import os
import re
import time

from . import OG2_DIR, Og2Error, append_jsonl, sha256_hex, write_json
from . import local as LC
from . import sig as SIG

STABLE = "1.94.1"                         # §7.2: og2-targets and cargo-mutants
PER_JOB = int(os.environ.get("OG2_MUTANTS_PER_JOB") or 80)
LINT_MARK = "clippy::indexing_slicing"
HOLT_EXTRA = ("src/luksfetch.rs", "src/load/sizes.rs", "src/load/readback.rs", "src/load/fit.rs")
RESCUE_FILES = ("src/app/time.rs", "src/text.rs", "src/term/keys.rs")
OUTCOMES = ("caught", "missed", "timeout", "unviable")
SKIP_COLS = ("file", "function", "operator", "proof")


def skip_path():
    return os.path.join(OG2_DIR, "mutants-skip.tsv")


# --- slices ---------------------------------------------------------------------------------------------

def module_of(file):
    """src/probe/ufs.rs -> probe::ufs; src/probe/mod.rs -> probe."""
    p = file[len("src/"):] if file.startswith("src/") else file
    p = p[:-3] if p.endswith(".rs") else p
    parts = [x for x in p.split("/") if x]
    if parts and parts[-1] == "mod":
        parts.pop()
    return "::".join(parts)


def make_slice(crate, file):
    return {"name": f"{crate}:{file}", "crate": crate, "file": file, "filter": module_of(file) + "::"}


def _lint_files(src):
    out = []
    for dp, dns, fns in os.walk(src):
        dns.sort()
        for fn in sorted(fns):
            if not fn.endswith(".rs"):
                continue
            p = os.path.join(dp, fn)
            try:
                with open(p, encoding="utf-8", errors="replace") as f:
                    head = f.read(4000)
            except OSError:
                continue
            m = re.search(r"#!\[(?:warn|deny|forbid)\(([^\]]*)\)\]", head)
            if m and LINT_MARK in m.group(1):
                out.append(os.path.relpath(p, os.path.dirname(src)).replace(os.sep, "/"))
    return sorted(out)


def slices(tree):
    """Every slice of TREE, in order (holt's lint files, holt's others, rescue's)."""
    out = [make_slice("holt", f) for f in _lint_files(os.path.join(tree, "holt", "src"))]
    out += [make_slice("holt", f) for f in HOLT_EXTRA if os.path.isfile(os.path.join(tree, "holt", f))]
    out += [make_slice("rescue", f) for f in RESCUE_FILES if os.path.isfile(os.path.join(tree, "rescue", f))]
    seen, uniq = set(), []
    for s in out:
        if s["name"] not in seen:
            seen.add(s["name"])
            uniq.append(s)
    return uniq


def slice_named(tree, name):
    crate, _, file = name.partition(":")
    if crate not in ("holt", "rescue") or not file.startswith("src/") or ".." in file.split("/"):
        raise Og2Error(f"mutants: slice {name!r}: CRATE:src/FILE.rs (holt or rescue)")
    if not os.path.isfile(os.path.join(tree, crate, file)):
        raise Og2Error(f"mutants: slice {name}: no {crate}/{file} in {tree}")
    return make_slice(crate, file)


def slice_sha(tree, sl):
    """The hash a slice reruns on: its file's bytes (a slice reruns only when its files change)."""
    try:
        with open(os.path.join(tree, sl["crate"], sl["file"]), "rb") as f:
            return sha256_hex(f.read())[:16]
    except OSError:
        return None


def lines_of(tree, sl):
    try:
        with open(os.path.join(tree, sl["crate"], sl["file"]), "rb") as f:
            return f.read().count(b"\n")
    except OSError:
        return 0


def shards_for(count, per_job=None):
    return max(1, math.ceil(int(count) / max(1, int(per_job or PER_JOB))))


# --- the command ------------------------------------------------------------------------------------------

def argv(cargo, tree, sl, out=None, shard=None, list_=False, re_=None):
    a = [cargo, "mutants", "--dir", os.path.join(tree, sl["crate"]), "--file", sl["file"]]
    if list_:
        return a + ["--list"]
    a += ["--timeout-multiplier", "2", "--jobs", "2"]
    if out:
        a += ["--output", out]
    if shard:
        a += ["--shard", f"{shard[0]}/{shard[1]}"]
    if re_:
        a += ["--re", re_]
    return a + ["--", "--lib", sl["filter"]]


def env_for(params=None):
    p = params or {}
    # cargo-mutants copies the crate into TMPDIR (og2-host sets it to the job's RAM dir) and builds
    # there (handler_main drops CARGO_TARGET_DIR: a shared one would make its two jobs fight).
    return {"RUSTUP_TOOLCHAIN": p.get("toolchain") or STABLE, "CARGO_NET_OFFLINE": "true"}


def replay_line(sl, function=None):
    r = f" --re {shlex_quote(function)}" if function else ""
    return (f"RUSTUP_TOOLCHAIN={STABLE} cargo mutants --dir {sl['crate']} --file {sl['file']}{r} -- --lib "
            f"{sl['filter']}")


def shlex_quote(s):
    import shlex
    return shlex.quote(s)


# --- outcomes ---------------------------------------------------------------------------------------------

_MUTANT = re.compile(r"^(?P<file>[^\s:]+\.rs):(?P<line>\d+)(?::(?P<col>\d+))?: (?P<desc>.+?)\s*$")
_IN_FORMS = ("replace match guard", "delete match arm", "delete field", "replace match arm")


def parse_line(line):
    """{file, line, col, desc} of a cargo-mutants mutant line, or None."""
    m = _MUTANT.match(line.strip())
    if not m:
        return None
    return {"file": m.group("file"), "line": int(m.group("line")),
            "col": int(m.group("col")) if m.group("col") else None, "desc": m.group("desc")}


def split_desc(desc):
    """(function last name, operator) of a mutant's description."""
    d = desc.strip()
    fnv = re.match(r"^replace ([A-Za-z_<].*?)( -> .+?)? with (.+)$", d)
    if fnv and not d.startswith(_IN_FORMS) and " in " not in d.rsplit(" with ", 1)[1]:
        func = fnv.group(1)
        op = "replace" + (fnv.group(2) or "") + " with " + fnv.group(3)
        return SIG.fn_name(func), op
    if " in " in d:
        op, func = d.rsplit(" in ", 1)
        return SIG.fn_name(func), op.strip()
    return "", d


def weak_fields(crate, m):
    fn, op = split_desc(m["desc"])
    f = m["file"]
    f = f if f.startswith((crate + "/src/",)) else f"{crate}/{f}" if f.startswith("src/") else f
    return {"file": f, "function": fn, "operator": op}


def read_outcomes(outdir):
    """{outcome: [mutant lines]} of OUTDIR/mutants.out (or OUTDIR itself)."""
    d = os.path.join(outdir, "mutants.out")
    d = d if os.path.isdir(d) else outdir
    res = {}
    for k in OUTCOMES:
        try:
            with open(os.path.join(d, f"{k}.txt"), encoding="utf-8", errors="replace") as f:
                res[k] = [ln.rstrip("\n") for ln in f if ln.strip()]
        except OSError:
            res[k] = []
    return res


def count_listing(text):
    return sum(1 for ln in (text or "").splitlines() if parse_line(ln))


# --- mutants-skip.tsv --------------------------------------------------------------------------------------

def read_skip(path=None):
    """[(row dict, problem or None)] of mutants-skip.tsv's rows (comments and blanks left out)."""
    out = []
    try:
        with open(path or skip_path(), encoding="utf-8") as f:
            lines = f.read().splitlines()
    except OSError:
        return out
    for i, ln in enumerate(lines, 1):
        if not ln.strip() or ln.startswith("#"):
            continue
        out.append(skip_row(ln, i))
    return out


def skip_row(line, n=None):
    cols = line.split("\t")
    row = dict(zip(SKIP_COLS, (c.strip() for c in cols)))
    row["n"] = n
    why = None
    if len(cols) != len(SKIP_COLS):
        why = f"{len(cols)} columns, not {len(SKIP_COLS)} ({', '.join(SKIP_COLS)})"
    elif not row["file"].startswith(("holt/src/", "rescue/src/")) or not row["file"].endswith(".rs"):
        why = "file: holt/src/... or rescue/src/... .rs"
    elif not row["function"] or not row["operator"]:
        why = "function and operator: as the weak-test finding has them"
    elif len(row["proof"]) < 10:
        why = "proof: one line saying why no test can kill the mutant"
    return row, why


def skipped(fields, rows):
    return any(r["file"] == fields["file"] and r["function"] == fields["function"]
               and r["operator"] == fields["operator"] for r, why in rows if not why)


# --- the mutants job (og2-host) -----------------------------------------------------------------------------

def run_mutants(tree, keep, ram, wall_s, params, runner=None, clock=time.time, skip_rows=None):
    """The mutants job's body: its s6.json record; raises Og2Error on a harness problem."""
    from .san import default_cargo
    runner = runner or LC.Runner()
    p = dict(params or {})
    sl = slice_named(tree, p.get("slice") or "")
    cargo = p.get("cargo") or default_cargo()
    env = env_for(p)
    end = clock() + wall_s - 180
    rc, out = runner.cmd(argv(cargo, tree, sl, list_=True), env=env, timeout=900)
    if rc:
        raise Og2Error(f"cargo mutants --list {sl['name']}: exit {rc}: {out.strip()[-300:]}")
    count = count_listing(out)
    k = int(p.get("shard") or 0)
    n = shards_for(count, p.get("per_job"))
    rec = {"cls": "mutants", "slice": sl["name"], "sha": p.get("sha"), "count": count, "shard": k, "shards": n,
           "per_job": int(p.get("per_job") or PER_JOB), "lines": lines_of(tree, sl)}
    if k > n or count == 0:
        rec.update(empty=True, complete=True, **{o: 0 for o in OUTCOMES}, skipped=0)
        write_json(os.path.join(keep, "artifacts", "s6.json"), rec)
        return rec
    outdir = os.path.join(ram, "mutants")
    os.makedirs(outdir, exist_ok=True)
    left = int(end - clock())
    if left < 120:
        raise Og2Error(f"mutants {sl['name']}: {left} s left of the wall")
    rc, out = runner.cmd(argv(cargo, tree, sl, outdir, (k, n) if k else None, re_=p.get("re")), env=env,
                         timeout=left)
    if rc == 4 or (rc not in (0, 2, 3, 124) and "mutants.out" not in out and not os.path.isdir(
            os.path.join(outdir, "mutants.out"))):
        rec.update(complete=False, exit=rc, tail=LC.tail(out, 15))
        write_json(os.path.join(keep, "artifacts", "s6.json"), rec)
        raise Og2Error(f"cargo mutants {sl['name']}: exit {rc} ({'the baseline failed' if rc == 4 else 'no run'}): "
                       f"{out.strip()[-300:]}")
    got = read_outcomes(outdir)
    rows = read_skip() if skip_rows is None else skip_rows
    raws, nskip = [], 0
    for line in got["missed"]:
        m = parse_line(line)
        if not m:
            continue
        f = weak_fields(sl["crate"], m)
        if skipped(f, rows):
            nskip += 1
            continue
        raws.append({"kind": "weak-test", "fields": f, "summary": f"missed mutant {sl['crate']}/{line}"[:200],
                     "mutant": line, "slice": sl["name"], "toolchain": STABLE,
                     "replay": replay_line(sl, f["function"] or None)})
    if raws:
        append_jsonl(os.path.join(keep, "findings.jsonl"), raws)
    rec.update({o: len(got[o]) for o in OUTCOMES}, skipped=nskip, exit=rc, complete=rc in (0, 2, 3))
    write_json(os.path.join(keep, "artifacts", "s6.json"), rec)
    return rec


def handler_main():
    import sys
    from . import read_json
    job = read_json(os.environ["OG2_JOB"]) or {}
    params = json.loads(os.environ.get("OG2_PARAMS") or "{}")
    os.environ.pop("CARGO_TARGET_DIR", None)
    try:
        rec = run_mutants(os.environ["OG2_TREE"], os.environ["OG2_KEEP"], os.environ["OG2_RAM"],
                          int(job.get("wall_s") or 3600), params)
        print(f"og2 mutants job: {rec['slice']} shard {rec['shard']}/{rec['shards']} of {rec['count']}: "
              + ", ".join(f"{o} {rec.get(o, 0)}" for o in OUTCOMES + ("skipped",)))
        return 0
    except Og2Error as e:
        print(f"og2 mutants job: {e}", file=sys.stderr)
        return 3
