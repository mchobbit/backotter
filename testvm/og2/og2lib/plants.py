"""Planted bugs and `og2 prove` (ottergrind2.md §10, §5.1, §12): every harness finds one before it counts.

A plant is testvm/og2/plants/NAME.json and one of
  NAME.diff   a patch on a holt or rescue COPY, adding OG2-PLANT to the source it changes
  NAME.wrap   a #!/bin/sh tool wrapper marked OG2-PLANT that runs the real tool as @OG2_REAL@
              (filled in with the round binary's absolute path when og2 prove copies it to
              KEEP/plant/NAME.wrap: no PATH lookup, so it works under `sudo -n sh -c` and in
              guests) and then does the planted wrong thing.  A wrapper never changes a fork,
              its tree or its binary (decision 3).
NAME.json: {"kind": "patch"|"wrap", "harness": a job class (fuzz, prop, ...) or a budget item
            (S1, S2bb, ...: its catalog unit with this target, jobs.CATALOG), "target": the
            unit's target (holt.parttable; holt/parttable reads the same), "budget_slot_min": N,
            "expect": {...}} and optionally "source" (S1, S2, ...; a budget item harness is its
            own), "tool" (wrap: the `tools` key it wraps, restic or rustic), "params" (the job's),
            "guest", "tags", "canary" (false: never picked by --canary).  Other keys (OG2-4's
            local_test, local_expect for plants/check-local.sh) are left alone.
expect: every finding key must match one raw finding of the plant job: "kind" and "sig" exactly;
other keys against the finding's SIG fields (else the raw finding's own keys): a string is a
substring, a list's items are all in it, anything else equal; KEY_prefix: KEY starts with it.
"min_count" (default 1) such findings.  Job keys: "known_hits" N: KEEP/known-hits.tsv has at
least N rows; "whole_wall" true: the job ran to its wall (a minute's slack); "known_survived" N:
known panics did not end the fuzz job (§4.1): its hook caught at least N known sites, and what
ended it was the finding the proof is for, or its wall (survived_why()).
A fuzz plant's job gets expect as its `prove`: it ends as soon as it has what expect asks for (not
with whole_wall, nor under -fork), and any other finding does not end it: those are named too
(prove.json and proofs.jsonl `others`), and are no reason to miss.

prove_here() runs on the host (og2-host prove; `og2 prove --local` in-process): a patch plant's
copy host_root()/plant-NAME (a copy of og2-wt keeping its overlay, overlaid when it is not yet;
the patch alone applied by overlay/apply.sh --plant-only NAME COPY, with its checks;
holt's and rescue's versions given the suffix +og2plant in Cargo.toml and every Cargo.lock, so
whatever the harness builds there says it is a plant build); a wrapper plant needs no copy and
no build.  The plant job (job.json `plant` NAME, `plant_kind`, `wt` the copy, `plant_real` the
wrapped tool) runs through hostrun.run_job with the plant's budget, its guard first (guard.py).
Then the copy and KEEP/plant/ are deleted (always) and KEEP/prove.json says what happened.

record() runs on the controller: the job's small files into the prove store
OG2_ROOT/prove/RUN/ (hosts/HOST/JOB/), its findings as SIG events into the store's own
findings.jsonl and findings/SIG/ (never OG2_ROOT/findings.jsonl), and one line in
OG2_ROOT/proofs.jsonl (never the t2 ledger).  `og2 fork-item SIG --prove RUN` writes a plant's
fork item under the store too.  The store has OG2_ROOT's layout, so og2lib's store functions
take it as their root; findings.add() refuses a plant event anywhere else.
"""

import json
import os
import re
import shlex
import shutil
import subprocess

from . import (OG2_DIR, Og2Error, append_jsonl, check_id, file_sha256, host_root, jobs, og2_root, read_json,
               read_jsonl, short_host, utc_now, utc_stamp, write_json)
from . import guard as G
from . import wt as WT

KINDS = ("patch", "wrap")
SUFFIX = "+og2plant"
CRATES = (("holt", "bko-holt"), ("rescue", "bko-rescue"))
STORE_MARK = ".og2-prove.json"
SMALL = ("job.json", "result.json", "findings.jsonl", "known-hits.tsv", "prove.json", "handler.log")
SPEC_KEYS = ("kind", "harness", "target", "budget_slot_min", "expect")


# A fuzz plant's --reserve: 1.3 GB of build dirs and its corpus in RAM, and the 5 GiB one cold fuzz build of holt
# peaks at (measured on clementi 2026-12-22; under 2.5 it went to zram, 2.4 GB of it).
BUILD_ROOM = {"D": 3.0, "M": 5.0}


def plants_dir():
    return os.path.join(OG2_DIR, "plants")


# --- specs -------------------------------------------------------------------------------------

JOB_EXPECT = ("min_count", "known_hits", "whole_wall", "known_survived")


def unit_of(spec):
    """The plant job's unit: HARNESS a job class, or a budget item whose catalog has TARGET."""
    t = str(spec["target"]).replace("/", ".")
    extra = {"tags": spec.get("tags") or ()}
    if spec.get("kind") == "patch":
        cls = spec["harness"] if spec["harness"] in jobs.CLASSES else \
            next((u["cls"] for u in jobs.CATALOG.get(spec["harness"]) or () if u["target"] == t), None)
        if cls == "fuzz":                      # it builds the patched holt, fuzz and stable, in its RAM dir
            spec = dict(spec, params=dict(BUILD_ROOM, **(spec.get("params") or {})))
    if spec["harness"] in jobs.CLASSES:
        return jobs.unit(spec["harness"], t, spec.get("guest"), **extra, **(spec.get("params") or {}))
    for u in jobs.CATALOG.get(spec["harness"]) or ():
        if u["target"] == t:
            return jobs.unit(u["cls"], t, spec.get("guest") or u.get("guest"),
                             tags=spec.get("tags") or u.get("tags") or (),
                             **dict(u.get("params") or {}, **(spec.get("params") or {})))
    raise Og2Error(f"harness {spec['harness']!r} target {spec['target']!r}: neither a job class nor a budget "
                   "item whose catalog (jobs.CATALOG) has that target")


def load(name, pdir=None):
    """NAME's spec (NAME.json, checked; "name" and "file" added) or Og2Error."""
    check_id("plant", name)
    pdir = pdir or plants_dir()
    spec = read_json(os.path.join(pdir, f"{name}.json"))
    if not isinstance(spec, dict):
        raise Og2Error(f"plant {name}: no {name}.json in {pdir} (§10: kind, harness, target, budget_slot_min, "
                       "expect)")
    errs = [f"no {k}" for k in SPEC_KEYS if k not in spec]
    if not errs:
        if spec["kind"] not in KINDS:
            errs.append(f"kind {spec['kind']!r}: patch or wrap")
        try:
            unit_of(spec)
        except Og2Error as e:
            errs.append(str(e))
        if not (isinstance(spec["budget_slot_min"], (int, float)) and spec["budget_slot_min"] > 0):
            errs.append("budget_slot_min: a positive number")
        if not (isinstance(spec["expect"], dict) and spec["expect"].get("kind")):
            errs.append("expect: an object with at least a kind")
        if spec["kind"] == "wrap" and not spec.get("tool"):
            errs.append("a wrapper plant names the tool it wraps (tool)")
    if errs:
        raise Og2Error(f"plant {name}: {'; '.join(errs)}")
    f = os.path.join(pdir, f"{name}.{'diff' if spec['kind'] == 'patch' else 'wrap'}")
    why = G.patch_refusal(f) if spec["kind"] == "patch" else G.wrap_refusal(f)
    if why:
        raise Og2Error(f"plant {name}: {why}")
    return dict(spec, name=name, file=f)


def names(pdir=None):
    pdir = pdir or plants_dir()
    try:
        return sorted(n[:-5] for n in os.listdir(pdir) if n.endswith(".json"))
    except OSError:
        return []


def listing(pdir=None):
    """[(name, spec or None, problem or None)] of every plant file set in PDIR."""
    pdir = pdir or plants_dir()
    try:
        stems = sorted({os.path.splitext(n)[0] for n in os.listdir(pdir)
                        if n.endswith((".json", ".diff", ".wrap"))})
    except OSError:
        stems = []
    out = []
    for n in stems:
        if not os.path.isfile(os.path.join(pdir, f"{n}.json")):
            out.append((n, None, f"no {n}.json: not provable yet"))
            continue
        try:
            out.append((n, load(n, pdir), None))
        except Og2Error as e:
            out.append((n, None, str(e)))
    return out


def wall_of(spec):
    u = unit_of(spec)
    return int(max(60, min(jobs.MAX_WALL_S, spec["budget_slot_min"] * 60 / max(1, jobs.slots_of(u)))))


def canary(pdir=None, root=None):
    """`og2 prove --canary`: two provable plants whose harness is built, rotated per launch (the
    number of canary runs in proofs.jsonl so far)."""
    ok = []
    for n, spec, why in listing(pdir):
        if spec and not why and spec.get("canary", True) and unit_of(spec)["cls"] in jobs.BUILT \
                and unit_of(spec)["cls"] != "noop":
            ok.append(n)
    if len(ok) < 2:
        raise Og2Error(f"--canary: {len(ok)} provable plant(s) with a built harness; two are needed")
    k = len({p.get("run") for p in read_jsonl(proofs_path(root)) if p.get("canary")})
    return [ok[(2 * k) % len(ok)], ok[(2 * k + 1) % len(ok)]]


# --- the copy -------------------------------------------------------------------------------------

def copy_path(name):
    return os.path.join(host_root(), f"plant-{check_id('plant', name)}")


def suffix_versions(tree, suffix=SUFFIX):
    """holt's and rescue's package versions in TREE (a copy) get SUFFIX: Cargo.toml's [package]
    and every Cargo.lock's entry, so a --locked build still agrees.  {package: new version}."""
    out = {}
    for crate, pkg in CRATES:
        p = os.path.join(tree, crate, "Cargo.toml")
        if not os.path.isfile(p):
            continue
        with open(p, encoding="utf-8") as f:
            text = f.read()
        m = re.search(r'(?ms)^\[package\]\s*$.*?^version\s*=\s*"([^"]+)"', text)
        if not m:
            raise Og2Error(f"{crate}/Cargo.toml: no [package] version")
        ver = m.group(1)
        new = ver if ver.endswith(suffix) else ver + suffix
        s, e = m.span(1)
        text = text[:s] + new + text[e:]
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
        out[pkg] = new
    for dp, dns, fns in os.walk(tree):
        dns[:] = [d for d in dns if d not in WT.EXCLUDES]
        if "Cargo.lock" not in fns:
            continue
        p = os.path.join(dp, "Cargo.lock")
        with open(p, encoding="utf-8") as f:
            text = f.read()
        new_text = text
        for pkg, ver in out.items():
            old = ver[:-len(suffix)]
            new_text = new_text.replace(f'name = "{pkg}"\nversion = "{old}"\n', f'name = "{pkg}"\nversion = "{ver}"\n')
        if new_text != text:
            with open(p, "w", encoding="utf-8") as f:
                f.write(new_text)
    return out


def apply_sh(overlay=None):
    return os.path.join(overlay or os.path.join(OG2_DIR, "overlay"), "apply.sh")


def plant_only(tree, spec):
    """SPEC's patch alone into TREE (a copy overlaid already): overlay/apply.sh --plant-only (its
    checks: TREE overlaid, no plant yet, the marker, holt/ and rescue/ only, applies cleanly)."""
    why = G.patch_refusal(spec["file"])
    if why:
        raise Og2Error(f"plant: {why}")
    in_tree = os.path.realpath(os.path.dirname(spec["file"])) == os.path.realpath(os.path.join(OG2_DIR, "plants"))
    r = subprocess.run(["sh", apply_sh(), "--plant-only", spec["name"] if in_tree else spec["file"], tree],
                       capture_output=True, text=True)
    if r.returncode:
        raise Og2Error(f"overlay/apply.sh --plant-only {spec['name']} {tree}: exit {r.returncode}: "
                       f"{(r.stderr or r.stdout).strip()[-300:]}")
    return (r.stdout.strip().splitlines() or [""])[-1]


def make_copy(spec, src, overlay=None, dest=None):
    """A patch plant's throwaway copy of SRC (og2-wt) at DEST (host_root()/plant-NAME): the overlay
    (when SRC has none), the patch, the version suffix.  {path, versions, overlay}."""
    dest = dest or copy_path(spec["name"])
    if not os.path.isdir(os.path.join(src, "holt")) and not os.path.isdir(os.path.join(src, "rescue")):
        raise Og2Error(f"plant {spec['name']}: {src} holds no holt/ or rescue/ (og2-wt not made?)")
    if os.path.realpath(dest) == os.path.realpath(WT.REPO) or os.path.realpath(src) == os.path.realpath(dest):
        raise Og2Error("a plant goes into a throwaway copy, never the checkout or og2-wt")
    hits = G.tree_plants(src)
    if hits:
        raise Og2Error(f"{src} holds {G.PLANT_MARK} already ({', '.join(hits[:3])}): a leaked plant, refused")
    shutil.rmtree(dest, ignore_errors=True)            # a killed prove's leftover

    def ignore(_d, ns):
        return [n for n in ns if n in WT.EXCLUDES]
    shutil.copytree(src, dest, symlinks=True, ignore=ignore)
    applied = None
    overlaid = any(m == G.OVERLAY_MARK for _, m in WT.leak_check(dest))
    ov = overlay or os.path.join(OG2_DIR, "overlay")
    script = apply_sh(ov)
    if not overlaid and os.path.isfile(script) and \
            os.path.realpath(os.path.dirname(spec["file"])) == os.path.realpath(os.path.join(os.path.dirname(ov),
                                                                                            "plants")):
        # a bare copy: apply.sh does both, the overlay and then plants/NAME.diff (it refuses a git
        # work tree, an overlaid copy and a plant without its marker)
        why = G.patch_refusal(spec["file"])
        if why:
            raise Og2Error(f"plant: {why}")
        r = subprocess.run(["sh", script, dest, "--plant", spec["name"]], capture_output=True, text=True)
        if r.returncode:
            raise Og2Error(f"overlay/apply.sh {dest} --plant {spec['name']}: exit {r.returncode}: "
                           f"{(r.stderr or r.stdout).strip()[-300:]}")
        applied = {"apply.sh": (r.stdout.strip().splitlines() or [""])[-1]}
    else:
        # og2-wt is overlaid already (wt.make ran apply.sh): the copy keeps that overlay and gets
        # the patch only, through apply.sh --plant-only
        if not overlaid:
            applied = WT.apply_overlay(dest, overlay)
        plant_only(dest, spec)
    if not G.tree_plants(dest):
        raise Og2Error(f"plant {spec['name']}: the patched copy holds no {G.PLANT_MARK}")
    return {"path": dest, "versions": suffix_versions(dest), "overlay": applied}


def install_wrap(spec, keep, real):
    """KEEP/plant/NAME.wrap from the plant's template, @OG2_REAL@ the real tool's quoted path."""
    if not (isinstance(real, str) and os.path.isabs(real)):
        raise Og2Error(f"plant {spec['name']}: the real {spec['tool']} needs an absolute path (--tools)")
    with open(spec["file"], encoding="utf-8") as f:
        text = f.read()
    d = os.path.join(keep, "plant")
    os.makedirs(d, exist_ok=True)
    p = os.path.join(d, f"{spec['name']}.wrap")
    with open(p, "w", encoding="utf-8") as f:
        f.write(text.replace(G.REAL_SLOT, shlex.quote(real)))
    os.chmod(p, 0o755)
    return p


# --- matching ---------------------------------------------------------------------------------------

def _matches(want, got):
    if isinstance(want, str):
        return want in (got if isinstance(got, str) else json.dumps(got) if got is not None else "")
    if isinstance(want, list):
        return all(_matches(w, got) for w in want)
    return want == got


def match(expect, raws):
    """[(raw, sig)] of RAWS that EXPECT names (raws whose signature can't be made are left out)."""
    from . import sig as SIG
    out = []
    for raw in raws:
        try:
            raw, fields, s = SIG.of(raw)
        except Og2Error:
            continue
        ok = True
        for k, want in expect.items():
            if k in JOB_EXPECT:
                continue
            if k == "kind":
                ok = raw.get("kind") == want
            elif k == "sig":
                ok = s == want
            elif k.endswith("_prefix"):
                b = k[:-len("_prefix")]
                got = fields[b] if b in fields else raw.get(b)
                ok = isinstance(got, str) and got.startswith(str(want))
            else:
                ok = _matches(want, fields[k] if k in fields else raw.get(k))
            if not ok:
                break
        if ok:
            out.append((raw, s))
    return out


# --- on the host ----------------------------------------------------------------------------------

def known_hits(keep):
    """Rows of KEEP/known-hits.tsv (no comment or blank lines)."""
    try:
        with open(os.path.join(keep, "known-hits.tsv"), encoding="utf-8", errors="replace") as f:
            return sum(1 for ln in f if ln.strip() and not ln.startswith("#"))
    except OSError:
        return 0


def survived_why(keep, need, sigs):
    """Why KEEP's fuzz job does not show that known panics are survived ([]: it does): the hook itself caught
    NEED known sites (a crash fuzz.py matched to a known row afterwards is none), and the job ended at its
    wall or at the finding it is for, one of SIGS, never at a known panic."""
    rec = read_json(os.path.join(keep, "artifacts", "fuzz.json")) or {}
    why = []
    n = (rec.get("known_caught") or {}).get("rows") or 0
    if n < int(need):
        why.append(f"the hook caught {n} known site(s), {need} expected")
    end = rec.get("ended_by") or {}
    if end.get("why") == "known":
        why.append(f"a known panic ended the job: {end.get('place')}")
    elif end.get("why") == "proved":
        if end.get("sig") not in sigs:
            why.append(f"the job ended at a finding expect does not name: {end.get('sig')}")
    elif end.get("why") != "wall":
        why.append(f"what ended the job is not its finding nor its wall: {end.get('why') or 'no record of it'}")
    return why


def others(raws, hits):
    """The SIGs of RAWS that no HITS (match()) has: what a plant job found besides its plant."""
    got = {s for _, s in hits}
    return sorted({s for _, s in match({}, raws)} - got)


def prove_here(name, run, pdir=None, src=None, tools=None, round_bin=None, overlay=None, poll=None):
    """Prove plant NAME here (og2-host prove): its result, also KEEP/prove.json."""
    from . import hostrun, wt_dir
    check_id("run", run)
    spec = load(name, pdir)
    jid = check_id("job", f"prove-{name}")
    keep = jobs.keep_dir(host_root(), run, jid)
    if os.path.exists(os.path.join(keep, "job.json")):
        raise Og2Error(f"{keep}: plant {name} was proven in run {run} already")
    os.makedirs(keep, exist_ok=True)
    tools = dict(tools or {})
    copy = None
    out = {"plant": name, "run": run, "job": jid, "host": short_host(), "kind": spec["kind"],
           "harness": spec["harness"], "target": spec["target"], "source": spec.get("source"),
           "budget_slot_min": spec["budget_slot_min"], "expect": spec["expect"], "start": utc_now()}
    try:
        u = unit_of(spec)
        source = spec.get("source") or (spec["harness"] if spec["harness"] in jobs.CATALOG else "prove")
        job = jobs.make_job(run, 0, "prove", source, u, 1, short_host(), wall_of(spec),
                            tools=tools, plant=name)
        job["job"], job["wear_tag"], job["plant_kind"] = jid, jobs.wear_tag(run, jid), spec["kind"]
        if round_bin:
            job["round_bin"] = round_bin
        if job["cls"] == "fuzz":
            job["prove"] = spec["expect"]
        if spec["kind"] == "patch":
            src = src or wt_dir()
            if os.path.realpath(src) != os.path.realpath(copy_path(name)):   # (make_copy refuses that)
                copy = copy_path(name)                 # set first: a patch that fails leaves a copy too
            c = make_copy(spec, src, overlay)
            job["wt"] = c["path"]
            out["versions"] = c["versions"]
        else:
            real = tools.get(spec["tool"])
            if not real:
                raise Og2Error(f"plant {name} wraps {spec['tool']}: --tools {spec['tool']}=ABS (the round's) needed")
            w = install_wrap(spec, keep, real)
            job["tools"][spec["tool"]] = w
            job["plant_real"] = {spec["tool"]: real}
            job["plant_sha256"] = out["wrap_sha256"] = file_sha256(w)
        path = os.path.join(keep, "job.json")
        write_json(path, job)
        res = hostrun.run_job(path, poll=poll)
        raws = read_jsonl(os.path.join(keep, "findings.jsonl"))
        hits = match(spec["expect"], raws)
        need = int(spec["expect"].get("min_count", 1))
        found = len(hits) >= need
        why = []
        kh = spec["expect"].get("known_hits")
        if kh is not None:
            n = known_hits(keep)
            out["known_hits"] = n
            if n < int(kh):
                why.append(f"known-hits.tsv: {n} row(s), {kh} expected")
        if spec["expect"].get("whole_wall") and (res.get("wall_s") or 0) < job["wall_s"] - 60:
            why.append(f"the job ended after {res.get('wall_s')} s of its {job['wall_s']} s wall")
        if spec["expect"].get("known_survived") is not None:
            why += survived_why(keep, spec["expect"]["known_survived"], {s for _, s in hits})
        if not found:
            why.insert(0, f"{len(hits)} of {len(raws)} finding(s) match expect ({need} needed)"
                       + (f"; {res['verdict']}: {res['reason']}" if res.get("reason") else ""))
        out.update(verdict=res["verdict"], reason="; ".join(why) or res.get("reason"),
                   wall_s=res.get("wall_s"), findings=len(raws), matched=len(hits), sig=hits[0][1] if hits else None,
                   sigs=sorted({s for _, s in hits}), found=found and not why, others=others(raws, hits))
    except Og2Error as e:
        out.update(verdict="HARNESS", reason=str(e), found=False)
    finally:
        if copy:                                       # also a copy whose patch failed
            shutil.rmtree(copy, ignore_errors=True)
        shutil.rmtree(os.path.join(keep, "plant"), ignore_errors=True)
        out["cleaned"] = not any(os.path.lexists(p) for p in [os.path.join(keep, "plant")]
                                 + ([copy_path(name)] if spec["kind"] == "patch" else []))
        out["end"] = utc_now()
        write_json(os.path.join(keep, "prove.json"), out)
    return out


# --- the prove store (controller) -----------------------------------------------------------------

def proofs_path(root=None):
    return os.path.join(root or og2_root(), "proofs.jsonl")


def store_dir(run, root=None):
    return os.path.join(root or og2_root(), "prove", check_id("run", run))


def is_store(path):
    """True when PATH is a prove store: OG2_ROOT/prove/RUN holding .og2-prove.json."""
    if not path:
        return False
    p = os.path.realpath(path)
    return (os.path.dirname(p) == os.path.realpath(os.path.join(og2_root(), "prove"))
            and os.path.isfile(os.path.join(p, STORE_MARK)))


def open_store(run, plants=(), root=None):
    d = store_dir(run, root)
    os.makedirs(d, exist_ok=True)
    mark = os.path.join(d, STORE_MARK)
    rec = read_json(mark) or {"run": run, "made": utc_now(), "plants": []}
    rec["plants"] = sorted(set(rec["plants"]) | set(plants))
    write_json(mark, rec)
    return d


def new_run():
    return f"prove-{utc_stamp()}"


def copy_small(keep, dst):
    """A job dir's small files (and its artifacts' up to 1 MiB) into DST."""
    os.makedirs(dst, exist_ok=True)
    for n in SMALL:
        p = os.path.join(keep, n)
        if os.path.isfile(p):
            shutil.copy2(p, os.path.join(dst, n))
    art = os.path.join(keep, "artifacts")
    for dp, _, fns in os.walk(art):
        for fn in fns:
            p = os.path.join(dp, fn)
            if os.path.getsize(p) <= 1 << 20:
                t = os.path.join(dst, os.path.relpath(p, keep))
                os.makedirs(os.path.dirname(t), exist_ok=True)
                shutil.copy2(p, t)


def record(store, host, job_dir, out, canary_run=False, commit=None, root=None):
    """The plant job's findings into the prove STORE (SIG events with `plant`), its proof into
    proofs.jsonl.  JOB_DIR: the job's small files under the store (hosts/HOST/JOB).  The proof."""
    from . import findings as F, sig as SIG
    if not is_store(store):
        raise Og2Error(f"{store} is not a prove store (OG2_ROOT/prove/RUN): a plant's findings go nowhere else")
    name = out["plant"]
    job = read_json(os.path.join(job_dir, "job.json")) or {"job": out.get("job"), "run": out.get("run"),
                                                           "plant": name}
    recs = F.state(store, known={})
    events = []
    for raw in read_jsonl(os.path.join(job_dir, "findings.jsonl")):
        try:
            raw, fields, s = SIG.of(raw)
        except Og2Error:
            continue
        if s in recs or any(e["sig"] == s and e["ev"] == "new" for e in events):
            events.append(F.seen_event(s, raw, job, host))
        else:
            events.append(F.new_event(s, raw, fields, job, host))
            F.write_sig_dir(s, raw, job_dir, store)
    for e in events:
        e["plant"] = name
    F.add(events, store)
    proof = {k: out.get(k) for k in ("plant", "run", "job", "kind", "harness", "target", "source", "found",
                                      "verdict", "reason", "sig", "sigs", "others", "matched", "findings", "wall_s",
                                      "budget_slot_min", "cleaned", "versions")}
    proof.update(t=utc_now(), host=host, canary=bool(canary_run), commit=commit, store=store)
    append_jsonl(proofs_path(root), [proof])
    return proof
