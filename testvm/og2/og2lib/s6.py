"""S6 on the controller and og2-host's entry for its classes (ottergrind2.md §4.6, §5.4, §8.5; OG2-10).

Job classes (jobs.BUILT): `san` (Miri or TSan over holt's tests, og2lib/san.py; chopin and cinqcent
only, lanes.CAPS) and `mutants` (one shard of a cargo-mutants slice, og2lib/mutants.py).  S6's
budget item is 10 slot-hours a cycle (§8.5): mutants 8 (4 jobs of 2 slots), Miri and TSan 2.

WorkHook (dispatch.Planner's `work` for S6's units, chained with rm.WorkHook by chain()):
  san      each tool at most once a window, and only when its modules' files changed since its
           last complete run (OG2_ROOT/s6/state.json); else no work, so S6's share goes to mutants
           (§4.6 "run when their files changed; else the 2 go to mutants").  Params {tool,
           modules, sha}.
  mutants  the next slice (in mutants.slices' order, rotating) whose file changed since its last
           complete pass, and its next shard not done for that content nor given this window
           (a slice reruns only when its files change).  A slice not counted yet gets shard 1;
           its job counts it (cargo mutants --list), and absorb() learns N.  Params {slice,
           shard, sha}.  No slice due: no work.
absorb(RUN) (`og2 collect`): each PASS or FAIL san and mutants job's artifacts/s6.json folded into
the state, once a job (plant jobs never): a complete san run records its sha; a mutants shard joins
its slice's done list (the list restarts when the file's sha moved), and a slice whose N shards
are all done is complete for that sha.  The per-slice counts (cargo mutants --list) stay in the
state: `og2 mutants-slices` prints them.
replay_one(REC, TREE) (`og2 replay`, §5.4): a ub SIG's module tests again under its tool, a
weak-test SIG's mutant again (`cargo mutants --file F --re FN`, its slice's filter): "fail" when
the same SIG shows, "pass" when the run is clean of it; "skip" when this machine lacks the tool
(the nightly with miri, or cargo-mutants: chopin and cinqcent have them, §7.3).
"""

import os
import re

from . import Og2Error, og2_root, read_json, read_jsonl, sha256_hex, utc_now, write_json
from . import local as LC
from . import mutants as MU
from . import san as SAN
from . import sig as SIG

CLASSES = ("san", "mutants")
KINDS = ("ub", "weak-test")
FOLD_VERDICTS = ("PASS", "FAIL")


def state_path(root=None):
    return os.path.join(root or og2_root(), "s6", "state.json")


def load_state(root=None):
    st = read_json(state_path(root)) or {}
    for k, v in (("san", {}), ("slices", {}), ("folded", []), ("rot", 0)):
        st.setdefault(k, v)
    return st


def save_state(st, root=None):
    st["folded"] = st["folded"][-5000:]
    write_json(state_path(root), st)


# --- files and their hashes ------------------------------------------------------------------------------

def module_file(tree, module, crate="holt"):
    """holt/src/load/exec.rs of load::exec (or .../mod.rs), from the repo root; None if neither."""
    rel = module.replace("::", "/")
    for f in (f"{crate}/src/{rel}.rs", f"{crate}/src/{rel}/mod.rs"):
        if os.path.isfile(os.path.join(tree, f)):
            return f
    return None


def san_sha(tree, tool):
    """The hash a san tool reruns on: its modules' files, in order."""
    parts = []
    for m in SAN.MODULES[tool]:
        f = module_file(tree, m)
        try:
            with open(os.path.join(tree, f), "rb") as fh:
                parts.append(f + ":" + sha256_hex(fh.read()))
        except (OSError, TypeError):
            parts.append(f"{m}:-")
    return sha256_hex("\n".join(parts))[:16]


# --- dispatch --------------------------------------------------------------------------------------------

class WorkHook:
    """Params for S6's units (see the module's doc), or None: no work."""

    def __init__(self, tree, root=None):
        self.tree, self.root = tree, root
        self.st = load_state(root)
        self.given_san = set()
        self.given = {}                       # slice name -> {shard} given this window
        self._slices = None

    def slices(self):
        if self._slices is None:
            self._slices = MU.slices(self.tree)
        return self._slices

    def san(self, tool):
        if tool not in SAN.TOOLS or tool in self.given_san:
            return None
        sha = san_sha(self.tree, tool)
        if (self.st["san"].get(tool) or {}).get("sha") == sha:
            return None
        self.given_san.add(tool)
        return {"tool": tool, "modules": list(SAN.MODULES[tool]), "sha": sha}

    def mutants(self):
        sl = self.slices()
        if not sl:
            return None
        start = int(self.st.get("rot") or 0) % len(sl)
        for i in range(len(sl)):
            s = sl[(start + i) % len(sl)]
            sha = MU.slice_sha(self.tree, s)
            rec = self.st["slices"].get(s["name"]) or {}
            if sha is None or rec.get("sha_done") == sha:
                continue
            same = rec.get("cur") == sha
            done = set(rec.get("done") or ()) if same else set()
            n = int(rec.get("n") or 0) if same else 0
            given = self.given.setdefault(s["name"], set())
            todo = [k for k in range(1, max(1, n) + 1) if k not in done and k not in given]
            if not todo:
                continue
            k = todo[0]
            given.add(k)
            self.st["rot"] = (start + i + (1 if len(todo) == 1 else 0)) % len(sl)
            save_state(self.st, self.root)
            return {"slice": s["name"], "shard": k, "sha": sha}
        return None

    def __call__(self, item, u, wall_s):
        if u["cls"] == "san":
            tool = (u.get("params") or {}).get("tool") or str(u["target"]).rpartition(".")[2]
            return self.san(tool)
        if u["cls"] == "mutants":
            return self.mutants()
        return {}


def chain(rm_hook, s6_hook):
    """One Planner `work` hook: S6's classes to S6_HOOK, the rest to RM_HOOK (rm.WorkHook)."""
    def work(item, u, wall_s):
        if u["cls"] in CLASSES:
            return s6_hook(item, u, wall_s)
        return rm_hook(item, u, wall_s) if rm_hook else {}
    return work


# --- collect -----------------------------------------------------------------------------------------------

def absorb(run, root=None):
    """Fold RUN's collected S6 job records into the state: {"san": [tools], "shards": [slice:k], "complete":
    [slices]}."""
    from .collect import run_dir
    st = load_state(root)
    folded = set(st["folded"])
    out = {"san": [], "shards": [], "complete": []}
    for row in read_jsonl(os.path.join(run_dir(run, root), "results.jsonl")):
        job, res = row.get("job") or {}, row.get("result") or {}
        if job.get("cls") not in CLASSES or job.get("plant") or res.get("verdict") not in FOLD_VERDICTS:
            continue
        key = f"{run}/{job.get('job')}"
        if key in folded:
            continue
        rec = read_json(os.path.join(run_dir(run, root), "hosts", row.get("host") or "", job.get("job") or "",
                                     "artifacts", "s6.json"))
        if not isinstance(rec, dict):
            continue
        folded.add(key)
        st["folded"].append(key)
        if rec.get("cls") == "san":
            if rec.get("complete") and rec.get("tool") in SAN.TOOLS and rec.get("sha"):
                st["san"][rec["tool"]] = {"sha": rec["sha"], "t": utc_now(), "run": run, "job": job.get("job"),
                                          "verdict": res.get("verdict")}
                out["san"].append(rec["tool"])
            continue
        name = rec.get("slice")
        if not name:
            continue
        s = st["slices"].setdefault(name, {})
        if s.get("cur") != rec.get("sha"):
            s.update(cur=rec.get("sha"), done=[], missed=0)
        s.update(n=rec.get("shards"), count=rec.get("count"), lines=rec.get("lines"), t=utc_now())
        s["missed"] = int(s.get("missed") or 0) + int(rec.get("missed") or 0)
        if rec.get("complete"):
            k = int(rec.get("shard") or 0)
            done = set(s.get("done") or ())
            done |= set(range(1, int(rec.get("shards") or 1) + 1)) if k == 0 else {k}
            s["done"] = sorted(done)
            out["shards"].append(f"{name}:{k}")
            if set(range(1, int(s.get("n") or 1) + 1)) <= done:
                s["sha_done"] = s["cur"]
                out["complete"].append(name)
    save_state(st, root)
    return out


def slice_table(tree, root=None):
    """[{name, file, filter, lines, sha, count, shards, done, complete}] of every slice."""
    st = load_state(root)
    rows = []
    for s in MU.slices(tree):
        rec = st["slices"].get(s["name"]) or {}
        sha = MU.slice_sha(tree, s)
        same = rec.get("cur") == sha
        rows.append({"name": s["name"], "filter": s["filter"], "lines": MU.lines_of(tree, s), "sha": sha,
                     "count": rec.get("count") if same else None, "shards": rec.get("n") if same else None,
                     "done": rec.get("done") if same else [], "complete": rec.get("sha_done") == sha})
    return rows


# --- replay ------------------------------------------------------------------------------------------------

def handles(rec):
    return rec.get("kind") in KINDS and not rec.get("fork")


def ub_module(fields):
    """The module whose tests showed a ub finding: its top own frame's, preferring the tool's list."""
    tool = (fields or {}).get("tool")
    mods = []
    for fr in (fields or {}).get("frames") or ():
        f = fr.rsplit("::", 1)[0]
        if f.startswith("holt/src/"):
            mods.append(MU.module_of(f[len("holt/"):]))
    for m in mods:
        if m in SAN.MODULES.get(tool, ()):
            return m
    return mods[0] if mods else None


_HAVE = {}


def have_tool(what, runner, cargo=None):
    """True when this machine can run WHAT (miri, tsan, mutants); cached a process."""
    if what in _HAVE:
        return _HAVE[what]
    cargo = cargo or SAN.default_cargo()
    if what == "miri":
        rc, _ = runner.cmd([cargo, "miri", "--version"], env={"RUSTUP_TOOLCHAIN": SAN.NIGHTLY}, timeout=60)
    elif what == "tsan":
        rc, out = runner.cmd([cargo, "--version"], env={"RUSTUP_TOOLCHAIN": SAN.NIGHTLY}, timeout=60)
        rc = rc or ("nightly" not in out)
    else:
        rc, _ = runner.cmd([cargo, "mutants", "--version"], env={"RUSTUP_TOOLCHAIN": MU.STABLE}, timeout=60)
    _HAVE[what] = rc == 0
    return _HAVE[what]


def replay_one(rec, tree, runner=None, cargo=None, base=None):
    """{result, why|tail} of an S6 SIG replayed in TREE, or None (not an S6 kind)."""
    if not handles(rec):
        return None
    runner = runner or LC.Runner()
    cargo = cargo or SAN.default_cargo()
    base = base or LC.local_dir()
    f = rec.get("fields") or {}
    if rec["kind"] == "ub":
        tool = f.get("tool")
        if tool not in SAN.TOOLS:
            return {"result": "skip", "why": f"ub tool {tool!r}: og2 replays miri and tsan findings"}
        m = ub_module(f)
        if not m:
            return {"result": "skip", "why": "no own frame in holt/src names the module to rerun"}
        if not have_tool(tool, runner, cargo):
            return {"result": "skip", "why": f"no {SAN.NIGHTLY} with {tool} here (chopin, cinqcent: §7.3)"}
        td = os.path.join(base, f"san-{tool}-{LC.key_of(tree)}")
        triple = SAN.host_triple(cargo, SAN.NIGHTLY, runner) if tool == "tsan" else None
        if tool == "miri":
            runner.cmd([cargo, "miri", "setup"], env=SAN.tool_env(tool, SAN.NIGHTLY, td), timeout=1800)
        rc, out = runner.cmd(SAN.module_argv(tool, cargo, tree, m, triple), env=SAN.tool_env(tool, SAN.NIGHTLY, td),
                             timeout=LC.BUILD_TIMEOUT_S)
        res, raws = SAN.classify_run(tool, rc, out)
        sigs = [SIG.make(r["kind"], r["fields"]) for r in raws]
        if rec["sig"].split(".")[0] in sigs:
            return {"result": "fail", "tail": LC.tail(out, 20)}
        if res == "pass":
            return {"result": "pass"}
        why = {"ub": f"another report ({', '.join(sigs)}) ends the run first", "unsupported": "an unsupported op"
               }.get(res, res)
        return {"result": "error", "why": why, "tail": LC.tail(out, 20)}
    file = f.get("file") or ""
    crate, _, rel = file.partition("/")
    if crate not in ("holt", "rescue") or not rel.startswith("src/"):
        return {"result": "skip", "why": f"weak-test file {file!r} is not holt's or rescue's"}
    if not have_tool("mutants", runner, cargo):
        return {"result": "skip", "why": "no cargo-mutants here (the build hosts: §7.3)"}
    sl = MU.make_slice(crate, rel)
    outdir = os.path.join(base, f"mutants-{rec['sig']}")
    rc, out = runner.cmd(MU.argv(cargo, tree, sl, outdir, re_=re.escape(f.get("function") or "") or None),
                         env=MU.env_for(), timeout=LC.BUILD_TIMEOUT_S)
    got = MU.read_outcomes(outdir)
    for line in got["missed"]:
        m = MU.parse_line(line)
        if m and MU.weak_fields(crate, m) == {k: f.get(k) for k in ("file", "function", "operator")}:
            return {"result": "fail", "tail": line}
    if rc in (0, 2, 3):
        return {"result": "pass"}
    return {"result": "error", "why": f"cargo mutants exit {rc}", "tail": LC.tail(out, 20)}


# --- og2-host ------------------------------------------------------------------------------------------------

def handler_main(cls):
    if cls == "san":
        return SAN.handler_main()
    if cls == "mutants":
        return MU.handler_main()
    raise Og2Error(f"s6: class {cls!r}")
