"""S5: randomized disk layouts through BackShot2's library (ottergrind2.md §4.5, §5.2-§5.4, §10; OG2-9).

BackShot2's generator, edits, rules, tier 0 and tier 1 (testvm/backshot2/bs2lib) are used as a
read-only library under og2's name, always with BS2_NO_LEDGER=1: no bs2 ledger row, no bs2 word,
nothing written under testvm/backshot2.  Job class `layout` (jobs.BUILT) runs the three host
targets; S5's tier 1 is a `rescuer` unit (jobs.CATALOG S5: layout.tier1 on alpine324), routed here
by hostrun.handler_argv.

  layout.tier0          bs2's generator over its built and tier-0 sources (sources.built(),
                        sources.tier0_only()); each case planned by holt's bs2_plan test binary
                        (load plan onto blank targets, golden_plans.rs's invariants), then og2's
                        plan-text checks (plan_checks), then, where the job can (root by `sudo
                        -n`, the source's tools copy fresh in BS2_ROOT/sources/SOURCE/tools), bs2's
                        dry runs chrooted into it (tier0.run, a root child).  A refusal of a valid
                        case, a broken invariant, a plan-text mismatch or a dry-run FAIL is a
                        finding; a panic is a crash.
  layout.plan-only      every other corpus dump (holt/tests/corpus, not a bs2 source): the dump
                        as it is, grown, or shrunk with --fit-largest, planned.  A coded exit 3 or
                        4 passes; an uncoded one (`other`), another exit, an exit 0 that breaks an
                        invariant or a plan-text check is a finding.
  layout.outside-rules  one rule broken on purpose (BREAKS: data over its target, a sector
                        size no tool makes, a name with ", ', $(, a newline or 0xFF, a duplicate
                        UUID, an LV larger than its VG).  A panic is a crash; a refusal passes.
                        The user's ruling of 2026-12-20 (ACCEPTED): nofit, sector and lvbig
                        stay outside the rules, so their exit 0 is a finding (a `nofit` one
                        confirmed by the plan's own numbers); dupuuid and name are accepted,
                        so their exit 0 is judged as a valid case's (the invariants, og2's plan
                        checks, the duplicated UUID on both filesystems: plan-uuid) and a name
                        also by its own check (Name.check, og2lib/plansh.py): any label text
                        run as a command (the canary) is label-exec:VARIANT, a label the plan
                        does not give byte for byte is label-changed:VARIANT.
  layout.tier1          (class rescuer) a bs2 case on an Alpine source through ht1.sh (tier1.
                        run_once) in a root child on og2's guest ports 3600-3619; a FAIL is a
                        finding, shrunk in the job's remaining wall.  Its tier-0 plan goes first
                        (bs2's own refusals keep the case from tier 1; og2's plan-text checks
                        are recorded but do not).

A case is BackShot2's case with "generator": "og2-9", "og2": {target, tier, bs2 (bs2's
GENERATOR)}, and for outside-rules "breaks" (og2's own ops, applied after bs2's edits:
replay()).  Each finding is a `layout` SIG (tier, check id, the shrunk case's ops sorted; a break
op is "break:OP") or a `crash` SIG, its input KEEP/artifacts/cases/N.case ({v, target, tier,
check, case, dump}); at most CASES_PER_SIG a job.  Tier-0 findings are shrunk in the job
(bs2lib/shrink.py's Shrinker, SHRINK_BUDGET tries, SHRINKS_PER_JOB a job).

og2 replay (rm.replay) and og2 regress (regress.regress) hand S5 SIGs to replay_one and
regress_one: the case is committed as testvm/og2/cases/SIG.case; a tier-0 case replays
in-process (bs2_plan built from the tree), a tier-1 case needs a VM (skip on the controller).
The replay host job runs every tier-0 case (host_replay_rows).
"""

import hashlib
import json
import os
import random
import re
import shutil
import subprocess
import sys
import time
import types

if __name__ == "__main__" and not __package__:     # run as a script (the root children, replay by hand)
    sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    import og2lib  # noqa: F401,E402
    __package__ = "og2lib"

from . import OG2_DIR, REPO, Og2Error, host_root, read_json, write_json
from . import local as LC
from . import plansh as PSH
from . import sig as SIG

GENERATOR = "og2-9"
TARGETS = {"layout.tier0": 0, "layout.plan-only": 0, "layout.outside-rules": 0, "layout.tier1": 1}
BATCH = 40                    # cases a planner process
CASES_PER_SIG = 3
SHRINK_BUDGET = 40            # planner runs a tier-0 shrink
SHRINKS_PER_JOB = 6
MIB = 1 << 20
GIB = 1 << 30
SPARE_BYTES, SPARE_PCT = GIB, 5      # holt/src/load/fit.rs data_fits
OG2_PORTS = "3600-3619"              # §3: og2's guests
PORT_DIR = "/mnt/bko-ram/.og2-ports"
CASES_DIR = os.path.join(OG2_DIR, "cases")
EXT = ("ext2", "ext3", "ext4")
# The outside-rules classes the user accepted (2026-12-20): an exit 0 is no finding by itself,
# the case is held to what the dump says.  nofit, sector and lvbig stay outside the rules.
ACCEPTED = ("dupuuid", "name")
# Filesystems a name break labels: those whose label load gives on a command line, where tier 0
# can read it back.
LABEL_TYPES = EXT + ("xfs", "btrfs", "vfat")
LABEL_SETTERS = frozenset(("mke2fs", "mkfs.ext2", "mkfs.ext3", "mkfs.ext4", "tune2fs", "e2label", "mkfs.xfs",
                           "xfs_admin", "mkfs.btrfs", "btrfs", "mkfs.fat", "mkfs.vfat", "mkdosfs", "fatlabel",
                           "dosfslabel", "mlabel", "mkswap", "swaplabel"))


def bs2_root():
    return os.environ.get("BS2_ROOT") or "/bkoscratch/backshot2"


# --- BackShot2's library, read-only --------------------------------------------------------------

_B = {}
MODULES = ("case", "dumpx", "edits", "fitcalc", "generate", "rules", "shrink", "sources", "sweep", "tier0")


def bs2(tree=None):
    """bs2lib's modules (a namespace), from TREE's testvm/backshot2 (default: this checkout).
    BS2_NO_LEDGER=1 is set first: no bs2 ledger row from this process, ever (§1, §2.8)."""
    os.environ["BS2_NO_LEDGER"] = "1"
    if "b" in _B:
        return _B["b"]
    here = os.path.join(tree or REPO, "testvm", "backshot2")
    if here not in sys.path:
        sys.path.insert(0, here)
    import importlib
    ns = types.SimpleNamespace(**{m: importlib.import_module("bs2lib." + m) for m in MODULES})
    ns.here = here
    _B["b"] = ns
    return ns


# --- cases -------------------------------------------------------------------------------------

def canonical(o):
    return json.dumps(o, sort_keys=True, separators=(",", ":"), ensure_ascii=True)


def og2_case(base, target, breaks=None):
    """BASE (a bs2 case) as og2's: "generator" og2-9, "og2" {target, tier, bs2}, "breaks"."""
    c = {k: v for k, v in base.items() if k not in ("name", "failed", "from")}
    c["og2"] = {"target": target, "tier": TARGETS[target], "bs2": base.get("generator")}
    c["generator"] = GENERATOR
    if breaks:
        c["breaks"] = list(breaks)
    else:
        c.pop("breaks", None)
    return c


def source_of(case):
    s = case["source"]
    return s.split("@", 1)[0]


def case_hash(case):
    """16 hex over what the case does: bs2's hashed body and the breaks."""
    body = {"source": source_of(case), "edits": case.get("edits") or [], "target": case.get("target") or {},
            "load_options": case.get("load_options") or [], "content": case.get("content"),
            "snapshots": case.get("snapshots"), "breaks": case.get("breaks") or []}
    return hashlib.sha256(canonical(body).encode()).hexdigest()[:16]


def name_of(case):
    return f"{source_of(case)}-{case_hash(case)}"


def ops_of(case):
    """The layout SIG's ops: the edits' ops and "break:OP" for each break, sorted."""
    return sorted([e.get("op") for e in case.get("edits") or []] +
                  [f"break:{b.get('op')}" for b in case.get("breaks") or []])


def bs2_part(case):
    """CASE without og2's keys: what bs2's case functions take."""
    return {k: v for k, v in case.items() if k not in ("og2", "breaks")}


def replay(b, case, dump):
    """The drifted layout: bs2's edits (case.replay), then og2's breaks."""
    d = b.case.replay(bs2_part(case), dump)
    for br in case.get("breaks") or []:
        op = BREAKS.get(br.get("op"))
        if op is None:
            raise Og2Error(f"no break {br.get('op')!r}")
        d = op.apply(b, d, br)
    return d


def prepare(b, cases, dumps):
    """[(name, case, drifted, targets)] of CASES ([case]) on DUMPS ({source: dump}); a case whose
    replay fails is left out (its name and why in the second list)."""
    out, bad = [], []
    for c in cases:
        n = name_of(c)
        try:
            d = replay(b, c, dumps[source_of(c)])
            out.append((n, c, d, b.case.targets(bs2_part(c), d)))
        except Exception as e:          # noqa: BLE001 (a generator or break bug: counted, never a finding)
            bad.append((n, f"replay: {type(e).__name__}: {e}"))
    return out, bad


# --- the planner (holt/tests/bs2_plan.rs) --------------------------------------------------------

def planner_bin(tree, runner=None, base=None):
    """bs2_plan's test binary built (release, offline) from TREE's holt, in BASE/bs2plan-KEY (cargo's
    target dir outside the tree).  OG2_BS2_PLANNER names a built one instead."""
    if os.environ.get("OG2_BS2_PLANNER"):
        return os.environ["OG2_BS2_PLANNER"]
    runner = runner or LC.Runner()
    base = base or os.path.join(host_root(), "warm")
    td = os.path.join(base, f"bs2plan-{LC.key_of(tree)}")
    man = os.path.join(tree, "holt", "Cargo.toml")
    argv = ["cargo", "test", "--offline", "--release", "--no-run", "--test", "bs2_plan", "--message-format=json",
            "--manifest-path", man]
    if os.path.isfile(os.path.join(tree, "holt", "Cargo.lock")):
        argv.insert(3, "--locked")
    # (RUSTFLAGS: Rust issue 164297.  A wrong planner would give wrong layouts.)
    rc, out = runner.cmd(argv, env={"CARGO_TARGET_DIR": td, "RUSTFLAGS": LC.UNROLL_FIX, **LC.stable_env()},
                         timeout=LC.BUILD_TIMEOUT_S)
    exe = None
    for line in out.splitlines():
        if not line.startswith("{"):
            continue
        try:
            o = json.loads(line)
        except ValueError:
            continue
        if o.get("executable") and (o.get("target") or {}).get("name") == "bs2_plan":
            exe = o["executable"]
    if rc or not exe:
        raise Og2Error(f"bs2_plan did not build in {tree}: exit {rc}: {LC.tail(out, 12)}")
    return exe


def _run_jobs(runner, planner, jobs_path, out_path, backtrace=False):
    if os.path.exists(out_path):
        os.remove(out_path)
    env = {"BS2_PLAN_JOBS": jobs_path, "BS2_PLAN_OUT": out_path}
    if backtrace:
        env["RUST_BACKTRACE"] = "1"
    rc, out = runner.cmd([planner, "bs2_plan_jobs", "--exact", "--test-threads", "1"], env=env, timeout=600)
    res = {}
    if rc == 0:
        try:
            with open(out_path, encoding="utf-8") as f:
                for line in f:
                    if line.strip():
                        x = json.loads(line)
                        res[x.get("id")] = x
        except (OSError, ValueError) as e:
            return rc, out + f"\n(no planner output: {e})", None
    return rc, out, res


def plan(b, prepared, work, planner, runner=None, extra=()):
    """{name: result} of PREPARED planned (bs2_plan's line: code, out, err, violations, checked,
    maps; or {"error": why}; or {"panic": output} for a case whose plan killed the process: a
    batch that dies is planned again a case a process, with a backtrace).  EXTRA: load options
    added to every case (--json for the problem codes)."""
    runner = runner or LC.Runner()
    if not prepared:
        return {}
    os.makedirs(work, exist_ok=True)
    cases = [(n, dict(c, load_options=list(c.get("load_options") or []) + list(extra)), d, t)
             for n, c, d, t in prepared]
    jobs = b.tier0.plan_jobs(cases, work)
    out_path = os.path.join(work, "plans.jsonl")
    rc, out, res = _run_jobs(runner, planner, jobs, out_path)
    if rc == 0 and res is not None:
        return {n: res.get(n) or {"error": "no line from the planner"} for n, *_ in prepared}
    with open(jobs, encoding="utf-8") as f:
        lines = [x for x in f.read().splitlines() if x.strip()]
    got = {}
    for i, line in enumerate(lines):
        n = json.loads(line)["id"]
        one = os.path.join(work, f"job-{i}.jsonl")
        with open(one, "w", encoding="utf-8") as f:
            f.write(line + "\n")
        rc1, out1, r1 = _run_jobs(runner, planner, one, one + ".out", backtrace=True)
        if rc1 == 0 and r1 is not None and n in r1:
            got[n] = r1[n]
        elif "panicked at" in out1:
            got[n] = {"panic": out1[-20000:], "exit": rc1}
        else:
            got[n] = {"error": f"planner exit {rc1}: {LC.tail(out1, 6)}"}
    return got


def problem_codes(out):
    """The problem codes of a --json plan's output (every "code" under a "problems" list, and an
    error document's own); [] when it has none."""
    codes = []

    def walk(v):
        if isinstance(v, dict):
            for k, x in v.items():
                if k == "problems" and isinstance(x, list):
                    codes.extend(p["code"] for p in x if isinstance(p, dict) and isinstance(p.get("code"), str))
                walk(x)
        elif isinstance(v, list):
            for x in v:
                walk(x)
    for line in (out or "").splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            o = json.loads(line)
        except ValueError:
            continue
        if isinstance(o, dict) and isinstance(o.get("code"), str) and o.get("format") == "bko-holt-error":
            codes.append(o["code"])
        walk(o)
    return sorted(set(codes))


# --- og2's plan-text checks ----------------------------------------------------------------------

def norm_check(text, n=70):
    """A check id from a reason: numbers N (not inside a word), devices DEV, blanks collapsed, at most N
    bytes."""
    t = re.sub(r"/dev/[\w./-]+", "DEV", str(text))
    t = re.sub(r"\b[sv]d[a-z]+\d*\b|\bnvme\w+\b|\bdm-\d+\b", "DEV", t)
    t = re.sub(r"(?<![A-Za-z])\d+(?![A-Za-z])", "N", t)       # (not inside a word: ext4, mke2fs stay)
    return re.sub(r"\s+", " ", t).strip()[:n]


def _script_parts(tgt, script):
    """{number: {start, size}} of a sfdisk script's partition lines."""
    out = {}
    for line in script.splitlines():
        m = re.match(rf"^{re.escape(tgt)}p?(\d+)\s*:\s*(.*)$", line)
        if not m:
            continue
        f = {}
        for kv in m.group(2).split(","):
            k, _, v = kv.strip().partition("=")
            f[k.strip()] = v.strip()
        try:
            out[int(m.group(1))] = {"start": int(f["start"]), "size": int(f["size"])}
        except (KeyError, ValueError):
            pass
    return out


def plan_checks(b, plan_text, drifted, targets, case):
    """[(check, why)]: what load's plan writes against the drifted layout, read from its text (no
    tools, no root): each partition's start and size in the sfdisk scripts (as tier 0's dry runs
    read back, the fit's shifts and fitted partitions as tier0.py has them), each mke2fs's -b
    against the layout's block size (not a --reformat's).  Empty: they agree."""
    T0, dx = b.tier0, b.dumpx
    out = []
    bc = bs2_part(case)
    try:
        shifts = T0.fit_shifts(drifted, targets, bc)
        fitted = T0.fitted_devices(drifted, targets, bc)
        reformats = T0.reformat_uuids(bc, drifted)
    except Exception:                    # noqa: BLE001 (judge.py's fit model can't take it: no fit checks)
        return out
    inv = {f"/dev/{v}": k for k, v in T0.rescue_names(drifted).items()}
    for tgt, script in T0.sfdisk_scripts(plan_text):
        disk = inv.get(tgt)
        dk = dx.disk(drifted, disk) if disk else None
        if dk is None:
            continue
        made = _script_parts(tgt, script)
        for p in dk.get("partitions") or []:
            if p.get("extended") or p["name"] in fitted or p["number"] not in made:
                continue
            want = p["start_lba"] + shifts.get(p["name"], 0)
            got = made[p["number"]]
            if got["start"] != want:
                out.append(("plan-start", f"partition {p['number']} of {disk}: layout start {want}, load's "
                                          f"sfdisk script start={got['start']}"))
            if got["size"] != p["sectors"]:
                out.append(("plan-size", f"partition {p['number']} of {disk}: layout size {p['sectors']}, load's "
                                         f"sfdisk script size={got['size']}"))
    by_uuid = {}                         # (a list: an accepted dupuuid case has two filesystems a UUID)
    for dev, c in dx.filesystems(drifted):
        if c.get("uuid"):
            by_uuid.setdefault(c["uuid"], []).append((dev, c))
    for argv in T0.format_cmds(plan_text):
        if argv[0] != "mke2fs":
            continue
        u = T0.uuid_of(argv)
        if u not in by_uuid or u in reformats:
            continue
        recs = [(dev, c) for dev, c in by_uuid[u] if c.get("type") in EXT and c.get("block_size")]
        if not recs:
            continue
        got = argv[argv.index("-b") + 1] if "-b" in argv[:-1] else None
        if str(got) not in {str(c["block_size"]) for _, c in recs}:
            dev, c = recs[0]
            out.append(("plan-ext-bs", f"{dev['name']} ext: layout block size {c['block_size']}, load's mke2fs "
                                       f"{'-b ' + got if got else 'gives no -b'}"))
    return out


def target_paths(b, d, name):
    """The paths load's plan names dump device NAME by on tier 1's targets: a partition as
    /dev/TARGET N (and TARGETpN), an LV as /dev/VG/LV and its mapper name, others as dumped."""
    dk = b.dumpx.disk_of_part(d, name)
    if dk is not None:
        t = b.tier0.rescue_names(d).get(dk["name"]) or dk["name"]
        n = next((p["number"] for p in dk.get("partitions") or [] if p["name"] == name), None)
        return [f"/dev/{t}{n}", f"/dev/{t}p{n}"] if n is not None else []
    dev = b.dumpx.devices(d).get(name) or {}
    dm = dev.get("dm") or {}
    out = [f"/dev/{name}"]
    for p in (dev.get("path"), dm.get("mapper_path"), f"/dev/mapper/{dm['dm_name']}" if dm.get("dm_name") else None,
              f"/dev/{dm['vg']}/{dm['lv']}" if dm.get("vg") and dm.get("lv") else None):
        if p and p not in out:
            out.append(p)
    return out


# --- the rule-breaking edits (§4.5 item 3) ---------------------------------------------------------

def _clone(b, d):
    return b.dumpx.clone(d)


def _logu(rng, lo, hi):
    import math
    if hi <= lo:
        return lo
    return int(round(math.exp(rng.uniform(math.log(lo), math.log(hi + 1)))))


def _fs_records(b, d):
    """[(device, content)] of the ext and xfs filesystems."""
    return [(dev, c) for dev, c in b.dumpx.filesystems(d) if c.get("type") in EXT + ("xfs",)]


def fit_need(used, shrink):
    """load's data_fits: what a filesystem shrunk by SHRINK must have free (fit.rs)."""
    return shrink + max(SPARE_BYTES, used * SPARE_PCT // 100)


def used_for_short(msize, shrink, k):
    """The least used bytes (0..MSIZE) for which need - free >= K on a mount of MSIZE (free = MSIZE
    - used); (used, need - free) or None.  need - free grows with used, by 1 to 1.05 a byte."""
    def short(u):
        return fit_need(u, shrink) - (msize - u)
    lo, hi = 0, msize
    if short(hi) < k:
        return None
    while lo < hi:
        mid = (lo + hi) // 2
        if short(mid) >= k:
            hi = mid
        else:
            lo = mid + 1
    s = short(lo)
    return (lo, s) if s > 0 else None


class Break:
    name = ""
    variants = ()

    def draw(self, rng, b, d, case):
        """(case with its edits and options for the break, break dict) or None."""
        raise NotImplementedError

    def apply(self, b, d, br):
        raise NotImplementedError


class NoFit(Break):
    """Data over its target: a --fit-largest case whose shrunk filesystem's mount says it holds
    used_bytes, SHORT bytes over what load's data_fits needs free (under-1mib: 4 KiB to 1 MiB less
    4 KiB; gross: 1 MiB up to a tenth of it)."""
    name = "nofit"
    variants = ("under-1mib", "gross")

    def draw(self, rng, b, d, case):
        dk = b.dumpx.disk(d)
        if dk is None or not dk.get("partitions"):
            return None
        ss = b.dumpx.sector(dk)
        by = -max(MIB, (_logu(rng, MIB, max(MIB, dk["size_bytes"] // 10)) // MIB) * MIB)
        try:
            e = b.edits.build(d, "target_size", {"disk": dk["name"], "by_bytes": by - by % ss})
        except Exception:                # noqa: BLE001
            return None
        targets = {x["name"]: x["size_bytes"] for x in b.dumpx.disks(d)}
        targets[dk["name"]] += e["by_bytes"]
        try:
            pct = b.fitcalc.pct_needed(d, targets)
            if pct is None:
                return None
            blocks = b.fitcalc.fs_blocks(d, targets, pct)
        except Exception:                # noqa: BLE001
            return None
        for dev, c in _fs_records(b, d):
            ms = [m for m in b.dumpx.mount_of(d, dev) if m.get("size_bytes")]
            if dev["name"] not in blocks or not ms or not c.get("block_size"):
                continue
            size = c.get("size_bytes") or (c.get("blocks") or 0) * c["block_size"]
            shrink = size - blocks[dev["name"]] * c["block_size"]
            if shrink <= 0:
                continue
            v = "under-1mib" if rng.random() < 0.7 else "gross"
            k = rng.randint(8, 256 - 8) * 4096 if v == "under-1mib" else _logu(rng, MIB, max(2 * MIB, size // 10))
            got = used_for_short(ms[0]["size_bytes"], shrink, k)
            if not got:
                continue
            used, short = got
            if v == "under-1mib" and not 0 < short < MIB:
                continue
            nc = dict(case, edits=list(case.get("edits") or []) + [e], load_options=["--fit-largest", str(pct)],
                      target={k_: {"size_bytes": v_} for k_, v_ in sorted(targets.items())})
            return nc, {"op": self.name, "variant": v, "dev": dev["name"], "used_bytes": used, "short_bytes": short,
                        "shrink_model": shrink}
        return None

    def apply(self, b, d, br):
        d = _clone(b, d)
        for m in b.dumpx.storage(d).get("mounts") or []:
            if m.get("device") == br["dev"] and m.get("size_bytes"):
                m["used_bytes"] = br["used_bytes"]
                m["available_bytes"] = max(0, m["size_bytes"] - br["used_bytes"])
        return d

    def confirm(self, b, br, drifted, plan_text):
        """Whether the plan's own numbers break the rule: the planned mkfs size for the device
        (tier0.cmd_bytes), the shrink it means and load's need against the mount's free bytes.
        (True, why) or (False, why): a model miss, not a finding."""
        dev = b.dumpx.devices(drifted).get(br["dev"]) or {}
        c = dev.get("content") or {}
        u = c.get("uuid")
        want = 0
        for argv in b.tier0.format_cmds(plan_text):
            if b.tier0.uuid_of(argv) == u:
                want = b.tier0.cmd_bytes(argv)
        size = c.get("size_bytes") or (c.get("blocks") or 0) * (c.get("block_size") or 0)
        ms = [m for m in b.dumpx.mount_of(drifted, dev) if m.get("size_bytes")] if dev else []
        if not (want and size and ms):
            return True, "the plan gives no size for its mkfs: the model's numbers stand"
        shrink = size - want
        used = ms[0]["used_bytes"]
        free = ms[0]["size_bytes"] - used
        need = fit_need(used, shrink)
        if free >= need:
            return False, f"model miss: the plan shrinks {br['dev']} by {shrink}, needing {need} free of {free}"
        return True, f"{br['dev']} shrinks by {shrink} with {free} free, {need - free} bytes short of load's {need}"


class Sector(Break):
    """A sector size no tool makes, on a disk (its partitions' sectors kept)."""
    name = "sector"
    SIZES = (256, 520, 1000, 3072, 8192, 65536)

    def draw(self, rng, b, d, case):
        ds = b.dumpx.disks(d)
        if not ds:
            return None
        dk = rng.choice(ds)
        return dict(case), {"op": self.name, "disk": dk["name"], "size": rng.choice(self.SIZES)}

    def apply(self, b, d, br):
        d = _clone(b, d)
        for dk in b.dumpx.storage(d).get("disks") or []:
            if dk.get("name") == br["disk"]:
                dk["logical_sector_size"] = dk["physical_sector_size"] = br["size"]
                if isinstance(dk.get("partition_table"), dict) and "sector_size" in dk["partition_table"]:
                    dk["partition_table"]["sector_size"] = br["size"]
        return d


class Name(Break):
    """A filesystem label or a GPT partition name with ", ', $(, a backquote, a newline or 0xFF in
    it (0xFF as U+00FF and as the lone surrogate U+DCFF, the nearest a JSON dump holds).  The
    pieces that can end a quote or start a command carry the canary (plansh.CANARY): it runs
    only if the label's text is run as a command.  Accepted (user, 2026-12-20): an exit 0 is
    judged by check()."""
    name = "name"
    C = PSH.CANARY
    PIECES = {"dquote": f'";{C};"', "squote": f"';{C};'", "cmdsub": f"$({C})", "backquote": f"`{C}`",
              "newline": f"\n{C}\n", "xff": "ÿ", "xff-raw": "\udcff"}
    variants = tuple(PIECES)

    def draw(self, rng, b, d, case):
        places = [("label", dev["name"]) for dev, c in b.dumpx.filesystems(d) if c.get("type") in LABEL_TYPES]
        for dk in b.dumpx.disks(d):
            if (b.dumpx.table(dk) or {}).get("type") == "gpt":
                places += [("partlabel", p["name"]) for p in dk.get("partitions") or []]
        if not places:
            return None
        where, dev = rng.choice(places)
        v = rng.choice(sorted(self.PIECES))
        return dict(case), {"op": self.name, "variant": v, "where": where, "dev": dev,
                            "value": f"og2{self.PIECES[v]}x"}

    def apply(self, b, d, br):
        d = _clone(b, d)
        dev = b.dumpx.devices(d).get(br["dev"])
        if dev is not None:
            if br["where"] == "label" and isinstance(dev.get("content"), dict):
                dev["content"]["label"] = br["value"]
            elif br["where"] == "partlabel":
                dev["partlabel"] = br["value"]
        return d

    def check(self, b, br, drifted, plan_text, work, bash=None):
        """(verdict, check, why) of an exit-0 plan of a name case: the plan run as sh reads it
        with nothing real run (plansh.run).  FINDING label-exec:VARIANT when the canary ran (some
        label text was run as a command); FINDING label-changed:VARIANT when the device's label
        commands are there but none gives the value byte for byte; HARNESS when the run could
        not be made or ran out of time; else PASS (also when no command names the device:
        unseen, said in why)."""
        v = br.get("variant") or "?"
        r = PSH.run(plan_text, work, bash=bash)
        if r["canary"]:
            return "FINDING", f"label-exec:{v}", (f"the canary {PSH.CANARY} ran {r['canary']} time(s): label text "
                                                  f"was run as a command ({canonical(br)[:200]})")
        if r["error"]:
            return "HARNESS", None, f"plan words: {r['error']}"
        if r["timeout"]:
            return "HARNESS", None, f"plan words: a round ran out of its {PSH.TIMEOUT_S} s"
        seen, ok, got = self.found(b, br, drifted, r["calls"], r["stdin"])
        if not seen:
            return "PASS", None, f"label: no command of the plan names {br['dev']} (unseen)"
        if ok:
            return "PASS", None, f"label: given byte for byte ({len(r['calls'])} call(s) read)"
        return "FINDING", f"label-changed:{v}", (f"{br['where']} of {br['dev']}: the dump's {br['value']!r}, the "
                                                 f"plan's {', '.join(repr(g) for g in got[:4]) or 'none'}")

    def found(self, b, br, drifted, calls, stdins):
        """(seen, ok, [what the plan gives]) of BR's label among the recorded CALLS: seen when a
        command sets the device's label (a filesystem's: a LABEL_SETTERS call naming its path; a
        GPT name: its sfdisk script line, `sfdisk --part-label`, `sgdisk -c`), ok when one
        gives exactly the value and none gives another."""
        want = br["value"]
        got, seen = [], False
        if br["where"] == "label":
            paths = set(target_paths(b, drifted, br["dev"]))
            exact = False
            for argv in calls:
                if not paths & set(argv) or not any(os.path.basename(a) in LABEL_SETTERS for a in argv):
                    continue
                seen = True
                if want in argv:
                    exact = True
                    continue
                for k, a in enumerate(argv[:-1]):
                    if a in ("-L", "-n", "--label"):
                        got.append(argv[k + 1])
            return seen, exact and not got, got + ([want] if exact else [])
        dk = b.dumpx.disk_of_part(drifted, br["dev"])
        if dk is None:
            return False, False, []
        t = "/dev/" + (b.tier0.rescue_names(drifted).get(dk["name"]) or dk["name"])
        n = str(next((p["number"] for p in dk.get("partitions") or [] if p["name"] == br["dev"]), ""))
        parts = (f"{t}{n}", f"{t}p{n}")
        for argv, stdin in zip(calls, stdins):
            base = os.path.basename(argv[0]) if argv else ""
            if base == "sfdisk" and "--part-label" in argv and t in argv:
                k = argv.index(t)
                if argv[k + 1:k + 2] == [n] and len(argv) > k + 2:
                    seen = True
                    got.append(argv[k + 2])
            elif base == "sfdisk" and t in argv and stdin:
                for line in stdin.decode("utf-8", "surrogateescape").splitlines():
                    head = line.split(":", 1)[0].strip()
                    if head not in parts:
                        continue
                    seen = True
                    m = re.search(r'\bname="([^"]*)"', line) or re.search(r"\bname=([^,\s]*)", line)
                    if m:
                        got.append(m.group(1))
            elif base == "sgdisk":
                for k, a in enumerate(argv[:-1]):
                    if a in ("-c", "--change-name") and argv[k + 1].startswith(n + ":") and t in argv:
                        seen = True
                        got.append(argv[k + 1][len(n) + 1:])
        return seen, bool(got) and all(g == want for g in got), got


class DupUuid(Break):
    """Two filesystems with one UUID: the second takes the first's."""
    name = "dupuuid"

    def draw(self, rng, b, d, case):
        fs = [dev["name"] for dev, c in b.dumpx.filesystems(d) if c.get("uuid") and c.get("type") != "swap"]
        if len(fs) < 2:
            return None
        a, z = rng.sample(fs, 2)
        return dict(case), {"op": self.name, "from": a, "to": z}

    def apply(self, b, d, br):
        d = _clone(b, d)
        devs = b.dumpx.devices(d)
        src, dst = devs.get(br["from"]), devs.get(br["to"])
        if src and dst and isinstance(dst.get("content"), dict):
            dst["content"]["uuid"] = (src.get("content") or {}).get("uuid")
        return d

    def check(self, b, br, drifted, plan_text):
        """[(check, why)] of an exit-0 plan of a dupuuid case (accepted, user 2026-12-20): each of
        the two filesystems, where the plan's mke2fs or mkfs.xfs for its device gives a UUID,
        must get the dump's (the duplicated one): plan-uuid."""
        out = []
        devs = b.dumpx.devices(drifted)
        cmds = b.tier0.format_cmds(plan_text)
        for name in (br.get("from"), br.get("to")):
            c = (devs.get(name) or {}).get("content") or {}
            want = c.get("uuid")
            if not want or c.get("type") not in EXT + ("xfs",):
                continue
            paths = set(target_paths(b, drifted, name))
            for argv in cmds:
                if argv[0] not in ("mke2fs", "mkfs.xfs") or not paths & set(argv):
                    continue
                got = b.tier0.uuid_of(argv)
                if got and got != want:
                    out.append(("plan-uuid", f"{name} {c.get('type')}: the dump's UUID {want}, load's {argv[0]} {got}"))
        return out


class LvBig(Break):
    """An LV larger than its VG: its size and first segment grown past the VG's extents."""
    name = "lvbig"

    def draw(self, rng, b, d, case):
        for v in b.dumpx.vgs(d):
            lvs = [x for x in v.get("logical_volumes") or [] if x.get("segments")]
            if lvs and v.get("extent_size_bytes"):
                lv = rng.choice(lvs)
                total = sum(int(p.get("pe_count") or 0) for p in v.get("physical_volumes") or [])
                return dict(case), {"op": self.name, "vg": v["name"], "lv": lv["name"],
                                    "extents": total + rng.randint(1, 64)}
        return None

    def apply(self, b, d, br):
        d = _clone(b, d)
        v = b.dumpx.vg(d, br["vg"])
        lv = b.dumpx.lv(v, br["lv"]) if v else None
        if lv is None:
            return d
        es = v["extent_size_bytes"]
        have = sum(int(s.get("extent_count") or 0) for s in lv.get("segments") or [])
        lv["segments"][0]["extent_count"] = int(lv["segments"][0].get("extent_count") or 0) + br["extents"] - have
        lv["size_bytes"] = br["extents"] * es
        dm = b.dumpx.lv_device(d, br["vg"], br["lv"])
        if dm is not None:
            dm["size_bytes"] = lv["size_bytes"]
        return d


BREAKS = {o.name: o for o in (NoFit(), Sector(), Name(), DupUuid(), LvBig())}


def draw_break(rng, b, dump, base, only=None):
    """(case, break) for one break drawn on DUMP, or None (no break has a place on it)."""
    names = [n for n in sorted(BREAKS) if not only or n in only]
    rng.shuffle(names)
    for n in names:
        try:
            got = BREAKS[n].draw(rng, b, dump, base)
        except Exception:                # noqa: BLE001 (a dump the draw can't read: the next break)
            got = None
        if got:
            return got
    return None


# --- judging --------------------------------------------------------------------------------------

def judge(b, target, name, case, drifted, targets, res, codes=None):
    """(verdict, check, why) of one planned case: verdict PASS, FINDING, CRASH, REFUSED (exit
    3/4 of a case whose codes decide: judge again with CODES, from the --json plan), HARNESS."""
    if res is not None and "panic" in res:
        return "CRASH", None, res["panic"]
    if res is not None and "error" in res and target == "layout.outside-rules":
        return "PASS", None, f"refused before the plan: {res['error'][:300]}"    # (the dump's own JSON, say)
    if res is None or "error" in res:
        return "HARNESS", None, (res or {}).get("error") or "no result"
    got = {m[0]: m[1] for m in res.get("maps") or []}
    if got != b.tier0.rescue_names(drifted):
        return "HARNESS", None, f"the planner's targets {got} aren't tier 1's {b.tier0.rescue_names(drifted)}"
    code = res.get("code")
    reasons = [ln[6:] for ln in (res.get("out") or "").splitlines() if ln.startswith("#   - ")]
    why = "; ".join(reasons)[:600] or (res.get("err") or "").strip()[-300:]
    if target == "layout.outside-rules":
        br = (case.get("breaks") or [{}])[0]
        if code == 0 and br.get("op") in ACCEPTED:
            return judge_accepted(b, br, res, drifted, targets, case)
        if code == 0:
            v = br.get("variant")
            return "FINDING", f"accepted:{br.get('op')}" + (f":{v}" if v else ""), \
                f"load planned a case outside the rules ({canonical(br)[:200]})"
        return "PASS", None, f"refused, exit {code}"
    if code not in (0, None):
        if code not in (3, 4):
            return "FINDING", f"exit-{code}", f"load plan exit {code}: {why}"
        if codes is None:
            return "REFUSED", None, why
        uncoded = not codes or "other" in codes
        if target == "layout.plan-only":
            return ("FINDING", f"uncoded:{code}", f"exit {code} with an uncoded problem: {why}") if uncoded else \
                ("PASS", None, f"coded exit {code}: {','.join(codes)}")
        if "--new-uuids" in (case.get("load_options") or []) and "isn't built yet" in why:
            return "PASS", None, "UNSUPPORTED --new-uuids"
        return "FINDING", "refused:" + (",".join(codes)[:60] if not uncoded else "other"), \
            f"load refused a valid case, exit {code}: {why}"
    if res.get("violations"):
        v = res["violations"][0]
        return "FINDING", "inv:" + norm_check(v), "; ".join(res["violations"])[:600]
    pc = plan_checks(b, res.get("out") or "", drifted, targets, case)
    if pc:
        return "FINDING", pc[0][0], "; ".join(w for _, w in pc)[:600]
    return "PASS", None, "planned; " + "; ".join(res.get("checked") or [])


def judge_accepted(b, br, res, drifted, targets, case):
    """(verdict, check, why) of an exit-0 plan of an accepted break (ACCEPTED): a valid case's
    checks (the invariants, og2's plan-text checks) and the dupuuid's own (plan-uuid).  A name's
    own check needs a run (Name.check): judge_all makes it."""
    if res.get("violations"):
        v = res["violations"][0]
        return "FINDING", "inv:" + norm_check(v), "; ".join(res["violations"])[:600]
    pc = plan_checks(b, res.get("out") or "", drifted, targets, case)
    if br.get("op") == "dupuuid":
        pc += BREAKS["dupuuid"].check(b, br, drifted, res.get("out") or "")
    if pc:
        return "FINDING", pc[0][0], "; ".join(w for _, w in pc)[:600]
    return "PASS", None, f"accepted {br.get('op')} (user, 2026-12-20): planned as the dump says"


def judge_all(b, target, prepared, work, planner, runner=None):
    """{name: (verdict, check, why, res)} of PREPARED: one plan, then the refused ones again with
    --json for their problem codes; an outside-rules nofit exit 0 confirmed by its plan; an
    outside-rules name exit 0 run through Name.check (its label-exec or label-changed comes
    before a valid case's checks)."""
    res = plan(b, prepared, os.path.join(work, "p"), planner, runner)
    out, refused = {}, []
    for i, (n, c, d, t) in enumerate(prepared):
        v, chk, why = judge(b, target, n, c, d, t, res.get(n))
        if v == "REFUSED":
            refused.append((n, c, d, t))
        br = (c.get("breaks") or [{}])[0] if target == "layout.outside-rules" else {}
        if v == "FINDING" and br.get("op") == "nofit":
            ok, w = BREAKS["nofit"].confirm(b, br, d, res[n].get("out") or "")
            v, why = ("FINDING", why + "; " + w) if ok else ("PASS", w)
            chk = chk if ok else None
        if v in ("PASS", "FINDING") and br.get("op") == "name" and (res.get(n) or {}).get("code") == 0:
            v2, chk2, why2 = BREAKS["name"].check(b, br, d, res[n].get("out") or "", os.path.join(work, f"sh{i}"))
            if v2 == "FINDING" or (v2 == "HARNESS" and v == "PASS"):
                v, chk, why = v2, chk2, why2
            elif v == "PASS":
                why = f"{why}; {why2}"
        out[n] = (v, chk, why, res.get(n))
    if refused:
        rj = plan(b, refused, os.path.join(work, "j"), planner, runner, extra=("--json",))
        for n, c, d, t in refused:
            r = rj.get(n) or {}
            codes = problem_codes(r.get("out")) if "error" not in r and "panic" not in r else []
            v, chk, why = judge(b, target, n, c, d, t, res.get(n), codes=codes)
            out[n] = (v, chk, why, res.get(n))
    return out


# --- shrinking (tier 0, in the job) ----------------------------------------------------------------

def shrink(b, case, dump, target, check, work, planner, runner=None, budget=SHRINK_BUDGET, log=None):
    """CASE shrunk with bs2's Shrinker while its plan fails CHECK (TARGET's judge): the smallest case
    (og2's, its breaks kept).  A shrinker that can't take the source: CASE as it is."""
    breaks = case.get("breaks") or []
    k = [0]

    def still_fails(c2):
        oc = og2_case(c2, target, breaks)
        k[0] += 1
        prep, _ = prepare(b, [oc], {source_of(oc): dump})
        if not prep:
            return False
        r = judge_all(b, target, prep, os.path.join(work, f"s{k[0]}"), planner, runner)
        v, chk, _, _ = r[prep[0][0]]
        return v == "FINDING" and chk == check
    try:
        sh = b.shrink.Shrinker(dump, still_fails, budget=budget, log=log or (lambda *_: None))
        best = sh.shrink(bs2_part(case))
    except Exception:                    # noqa: BLE001 (a source bs2's rules can't take: unshrunk)
        return case
    finally:
        shutil.rmtree(work, ignore_errors=True)
    return og2_case(best, target, breaks)


# --- sources and dumps ------------------------------------------------------------------------------

def tier0_sources(b):
    """bs2's built sources and its tier-0 ones (their families' tier 0: §4.5 item 1)."""
    return sorted(set(b.sources.built()) | set(b.sources.tier0_only()))


def plan_only_sources(b):
    """Every other corpus dump (holt/tests/corpus/GUEST/src.json, arm64 ones too)."""
    t0 = set(tier0_sources(b))
    return sorted(n for n in b.sources.index_rows() if n not in t0)


def host_dump(source, root=None):
    """(dump, gen) of BS2_ROOT/sources/SOURCE (bs2's preparation on this host: read, never made
    here), or (None, None)."""
    d = os.path.join(root or bs2_root(), "sources", source.replace(":", "-"))
    try:
        with open(os.path.join(d, "gen"), encoding="utf-8") as f:
            gen = f.read().strip()
        with open(os.path.join(d, "src.json"), encoding="utf-8") as f:
            return json.load(f), gen
    except (OSError, ValueError):
        return None, None


def dump_of(b, source, prefer_host=False, root=None):
    """(dump, gen, where): the corpus dump (where "corpus"), else the host's (where "host"); with
    PREFER_HOST the host's first.  (None, None, None) when neither is here."""
    if prefer_host:
        d, g = host_dump(source, root)
        if d is not None:
            return d, g, "host"
    d = b.sources.dump(source)
    if d is not None:
        return d, b.sources.corpus_gen(source), "corpus"
    d, g = host_dump(source, root)
    return (d, g, "host") if d is not None else (None, None, None)


def tools_root(b, source, dump, gen, root=None):
    """BS2_ROOT/sources/SOURCE/tools when bs2 copied it here for GEN (tools.json) and the source's
    family runs dry runs (tier0 "chroot"); else None."""
    d = os.path.join(root or bs2_root(), "sources", source.replace(":", "-"))
    meta = read_json(os.path.join(d, "tools.json")) or {}
    if meta.get("gen") != gen or not os.path.isdir(os.path.join(d, "tools", "usr")):
        return None
    try:
        from bs2lib import families
        if families.hooks(None, dump).tier0 != "chroot":
            return None
    except Exception:                    # noqa: BLE001
        return None
    if not b.tier0.in_root(os.path.join(d, "tools"), "/usr/bin/env"):
        return None
    return os.path.join(d, "tools")


# --- case streams ------------------------------------------------------------------------------------

def base_case(source, gen, seed):
    return {"source": f"{source}@{gen}" if gen else source, "seed": seed, "edits": [], "load_options": []}


def draw_case(b, target, source, gen, dump, seed, params=None):
    """One og2 case of TARGET on SOURCE from SEED, or None (nothing to draw)."""
    params = params or {}
    rng = random.Random(f"og2:{target}:{source}:{seed}")
    if target in ("layout.tier0", "layout.tier1"):
        c = b.generate.generate(source, gen, dump, seed)
        if target == "layout.tier1" and rng.random() < float(params.get("ext4_bs_p", 0.3)):
            c = with_ext4_block_size(b, c, dump, rng) or c
        return og2_case(c, target)
    if target == "layout.plan-only":
        c = base_case(source, gen, seed)
        dk = b.dumpx.disk(dump)
        r = rng.random()
        if dk is not None and r < 0.6:
            ss = b.dumpx.sector(dk)
            by = (_logu(rng, MIB, max(MIB, dk["size_bytes"] // 4)) // ss) * ss
            if r < 0.3:
                by = -by
            try:
                e = b.edits.build(dump, "target_size", {"disk": dk["name"], "by_bytes": by})
            except Exception:            # noqa: BLE001
                e = None
            if e:
                t = {x["name"]: x["size_bytes"] for x in b.dumpx.disks(dump)}
                t[dk["name"]] += by
                pct = None
                if by < 0:
                    try:
                        pct = b.fitcalc.pct_needed(dump, t)
                    except Exception:    # noqa: BLE001
                        pct = None
                if by > 0 or pct:
                    c["edits"] = [e]
                    c["target"] = {k: {"size_bytes": v} for k, v in sorted(t.items())}
                    c["load_options"] = ["--fit-largest", str(pct)] if pct else []
        return og2_case(c, target)
    if target == "layout.outside-rules":
        got = draw_break(rng, b, dump, base_case(source, gen, seed), params.get("breaks"))
        if not got:
            return None
        c, br = got
        return og2_case(c, target, [br])
    raise Og2Error(f"no S5 target {target!r}")


def with_ext4_block_size(b, case, dump, rng):
    """CASE with an ext4_geometry edit giving an ext filesystem another block size appended (the
    tier-1 plant's ground: Alpine's ext4 geometry edits), when the rules take it; else None."""
    d = b.case.replay(case, dump)
    for dev, c in b.dumpx.filesystems(d):
        if c.get("type") not in EXT or not c.get("block_size"):
            continue
        for bs in rng.sample([1024, 2048, 4096], 3):
            if bs == c["block_size"]:
                continue
            try:
                e = b.edits.build(d, "ext4_geometry", {"fs": b.dumpx.locator(d, dev), "block_size": bs})
                d2 = b.edits.apply(d, [e])
                if b.rules.check(dump, d2, list(case.get("edits") or []) + [e]):
                    continue
            except Exception:            # noqa: BLE001
                continue
            return dict(case, edits=list(case.get("edits") or []) + [e])
    return None


# --- the job ------------------------------------------------------------------------------------------

class Job:
    """One S5 job's findings: KEEP/findings.jsonl and its cases (artifacts/cases/N.case)."""

    def __init__(self, job, keep):
        self.job, self.keep = job, keep
        self.cases = os.path.join(keep, "artifacts", "cases")
        os.makedirs(self.cases, exist_ok=True)
        self.n = len([x for x in os.listdir(self.cases) if x.endswith(".case")])
        self.per_sig = {}
        self.found = 0
        self.counts = {}

    def count(self, k):
        self.counts[k] = self.counts.get(k, 0) + 1

    def add(self, kind, case, tier, check, why, where, report=None):
        if kind == "layout":
            fields = {"tier": tier, "check": check, "ops": ops_of(case)}
            raw = {"kind": "layout", "fields": fields}
        else:
            raw = {"kind": "crash", "report": report or ""}
        try:
            s = SIG.of(raw)[2]
        except Og2Error:
            s = "unparsed"
        self.per_sig[s] = self.per_sig.get(s, 0) + 1
        if self.per_sig[s] > CASES_PER_SIG:
            return s
        self.n += 1
        rel = f"artifacts/cases/{self.n}.case"
        write_json(os.path.join(self.keep, rel), {"v": 1, "target": self.job.get("target"), "tier": tier,
                                                  "check": check, "kind": kind, "case": case, "dump": where,
                                                  "why": why[:2000]})
        head = (report or "").strip().splitlines()
        summary = f"{name_of(case)}: {check}: {why}" if kind == "layout" else \
            next((ln for ln in head if "panicked at" in ln), (head or ["panic"])[0])
        row = dict(raw, summary=summary[:300], input=rel, replay=replay_command(rel), target=self.job.get("target"),
                   excerpt=(why if kind == "layout" else "\n".join(head[-40:]))[:4000])
        with open(os.path.join(self.keep, "findings.jsonl"), "a", encoding="utf-8") as fh:
            fh.write(json.dumps(row, sort_keys=True) + "\n")
        self.found += 1
        return s


def replay_command(rel):
    return f"python3 {os.path.join(OG2_DIR, 'og2lib', 'layouts.py')} replay {os.path.basename(rel)}"


def _sources_for(b, target, params):
    if params.get("sources"):
        return list(params["sources"])
    if target == "layout.tier0":
        return tier0_sources(b)
    if target == "layout.plan-only":
        return plan_only_sources(b)
    if target == "layout.outside-rules":
        return tier0_sources(b) + plan_only_sources(b)
    return list(b.sources.ALPINE_SOURCES)


def sudo_ok(runner):
    rc, _ = runner.cmd(["sudo", "-n", "true"], timeout=20)
    return rc == 0


def host_job(job, keep, ram, tree, runner=None, planner=None, clock=time.time, sudo=None):
    """The layout job's body (layout.tier0, plan-only, outside-rules): exit 0 (ran, findings or
    not); an Og2Error is HARNESS."""
    target = job.get("target") or ""
    if target not in TARGETS or TARGETS[target] != 0:
        raise Og2Error(f"layout job: no target {target!r} (layout.tier0, layout.plan-only, layout.outside-rules)")
    b = bs2(tree)
    runner = runner or LC.Runner()
    p = dict(job.get("params") or {})
    seed = int(p.get("seed", job.get("seed") or int(hashlib.sha256(job["job"].encode()).hexdigest()[:8], 16)))
    wall = float(os.environ.get("OG2_WALL_S") or job.get("wall_s") or 3600)
    start = clock()
    stop_at = start + wall - float(p.get("margin_s", min(300.0, wall / 6)))
    planner = planner or planner_bin(tree, runner)
    work = os.path.join(ram, "layouts")
    srcs = _sources_for(b, target, p)
    dumps, gens, where, tools = {}, {}, {}, {}
    want_dry = target == "layout.tier0" and not p.get("no_dry") and (sudo if sudo is not None else sudo_ok(runner))
    for s in srcs:
        d, g, w = dump_of(b, s, prefer_host=want_dry)
        if d is None:
            continue
        dumps[s], gens[s], where[s] = d, g, w if w == "corpus" else f"host:{g}"
        if want_dry and w == "host":
            tr = tools_root(b, s, d, g)
            if tr:
                tools[s] = tr
    if not dumps:
        raise Og2Error(f"{target}: none of its sources has a dump here ({', '.join(srcs[:6])}...)")
    J = Job(job, keep)
    names = sorted(dumps)
    count = int(p.get("count", BATCH))
    batches = p.get("batches")
    shrinks = 0
    k = 0
    try:
        while True:
            if batches is not None and k >= int(batches):
                break
            if k and clock() > stop_at:
                break
            cases = []
            for i in range(count):
                n = seed + k * count + i
                s = names[n % len(names)]
                try:
                    c = draw_case(b, target, s, gens[s], dumps[s], n, p)
                except Exception as e:   # noqa: BLE001 (bs2's generator on a source: counted, not a finding)
                    J.count("gen-error")
                    if J.counts["gen-error"] <= 3:
                        print(f"{target}: {s} seed {n}: generator: {type(e).__name__}: {e}", flush=True)
                    c = None
                if c is not None:
                    cases.append(c)
            k += 1
            prep, bad = prepare(b, cases, dumps)
            for _ in bad:
                J.count("replay-error")
            res = judge_all(b, target, prep, os.path.join(work, f"b{k}"), planner, runner)
            dry = []
            for n_, c, d, t in prep:
                v, chk, why, r = res[n_]
                J.count(v)
                s = source_of(c)
                if v == "CRASH":
                    J.add("crash", c, 0, None, why, where[s], report=why)
                elif v == "FINDING":
                    best = c
                    if target != "layout.outside-rules" and shrinks < int(p.get("shrinks", SHRINKS_PER_JOB)) \
                            and clock() < stop_at:
                        shrinks += 1
                        best = shrink(b, c, dumps[s], target, chk, os.path.join(work, f"sh{shrinks}"), planner,
                                      runner, budget=int(p.get("shrink_budget", SHRINK_BUDGET)))
                    J.add("layout", best, 0, chk, why, where[s])
                elif v == "PASS" and s in tools:
                    dry.append((n_, c))
            if dry:
                for (n_, c), (v, chk, why) in zip(dry, dry_runs(b, dry, dumps, tools, planner, work, keep, runner)):
                    J.count(f"dry-{v}")
                    if v == "FAIL":
                        J.add("layout", c, 0, chk, why, where[source_of(c)])
            shutil.rmtree(os.path.join(work, f"b{k}"), ignore_errors=True)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(f"{target}: {sum(J.counts.get(v, 0) for v in ('PASS', 'FINDING', 'CRASH', 'HARNESS'))} case(s) from seed "
          f"{seed} over {len(names)} source(s), {J.found} finding(s) kept ({len(J.per_sig)} SIG(s)); "
          + ", ".join(f"{a} {n}" for a, n in sorted(J.counts.items())), flush=True)
    return 0


# --- root children: dry runs and tier 1 ------------------------------------------------------------------

def _root_child(runner, keep, args, cmd, timeout):
    """`sudo -n` python3 layouts.py CMD ARGS.json (env BS2_NO_LEDGER=1, og2's ports): its output
    JSON, or raises Og2Error.  The child's pid is recorded in KEEP/pids as root (hostrun ends it)."""
    ap = os.path.join(keep, f"{cmd}-args.json")
    op = os.path.join(keep, f"{cmd}-out.json")
    write_json(ap, args)
    if os.path.exists(op):
        os.remove(op)
    env = ["BS2_NO_LEDGER=1", f"BS2_PORTS={OG2_PORTS}", f"BS2_PORT_DIR={PORT_DIR}", f"BS2_ROOT={bs2_root()}",
           f"PYTHONDONTWRITEBYTECODE=1", f"SUDO_OWNER={os.getuid()}:{os.getgid()}"]
    argv = ["sudo", "-n", "/usr/bin/env"] + env + [sys.executable, os.path.abspath(__file__), cmd, ap, op]
    if hasattr(runner, "spawn"):
        rc, out = runner.spawn(argv, keep, timeout)
    else:
        rc, out = runner.cmd(argv, timeout=timeout)
    got = read_json(op)
    if got is None:
        raise Og2Error(f"root child {cmd}: exit {rc}: {LC.tail(out, 8)}")
    return got


class PidRunner(LC.Runner):
    """LC.Runner whose spawn() records the child in KEEP/pids (kind root) while it runs."""

    def spawn(self, argv, keep, timeout):
        from . import hostrun
        with open(os.path.join(keep, "root-child.log"), "ab") as log:
            p = subprocess.Popen(argv, stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
            hostrun.add_pid(keep, p.pid, "root")
            try:
                rc = p.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                subprocess.run(["sudo", "-n", "kill", "-INT", str(p.pid)], capture_output=True)
                rc = p.wait()
        with open(os.path.join(keep, "root-child.log"), encoding="utf-8", errors="replace") as f:
            return rc, f.read()[-4000:]


def dry_runs(b, cases, dumps, tools, planner, work, keep, runner):
    """[(verdict, check, why)] of tier 0's dry runs for CASES ([(name, case)], each PASSed its plan),
    in the source's tools by a root child (bs2's tier0.run)."""
    by = {}
    for n, c in cases:
        by.setdefault(source_of(c), []).append((n, c))
    args = {"planner": planner, "work": os.path.join(work, "dry"), "groups": [
        {"source": s, "tools": tools[s], "dump": os.path.join(work, f"dump-{s}.json"),
         "cases": [[n, bs2_part(c), c.get("breaks") or []] for n, c in cs]} for s, cs in by.items()]}
    for s in by:
        write_json(os.path.join(work, f"dump-{s}.json"), dumps[s])
    try:
        got = _root_child(runner if hasattr(runner, "spawn") else PidRunner(), keep, args, "dry", 3000)
    except Og2Error as e:
        print(f"dry runs: {e}", flush=True)
        return [("HARNESS", None, str(e))] * len(cases)
    res = {n: (v, why) for n, v, why in got.get("results") or []}
    out = []
    for n, c in cases:
        v, why = res.get(n, ("HARNESS", ["no result"]))
        text = "; ".join(why)[:600]
        out.append((v, "dry:" + norm_check(why[0] if why else v) if v == "FAIL" else None, text))
    return out


def child_dry(args):
    """Root: tier0.run with the tools for each group; {"results": [[name, verdict, why]]}."""
    b = bs2()
    out = []
    for g in args["groups"]:
        dump = read_json(g["dump"])
        cases = [(n, c) for n, c, _ in g["cases"]]
        w = os.path.join(args["work"], g["source"])
        try:
            r, _ = b.tier0.run(dump, cases, w, args["planner"], g["tools"], {})
            out += [[n, v, why] for n, v, why in r]
        except Exception as e:           # noqa: BLE001
            out += [[n, "HARNESS", [f"tier0.run: {type(e).__name__}: {e}"]] for n, _ in cases]
        finally:
            shutil.rmtree(w, ignore_errors=True)
    shutil.rmtree(args["work"], ignore_errors=True)
    return {"results": out}


def child_tier1(args):
    """Root: one tier-1 case through ht1.sh (bs2lib tier1.run_once, its HARNESS rerun once as
    tier1.run does, no ledger row), on a port of og2's range."""
    b = bs2()
    from bs2lib import ports as P
    from bs2lib import tier1 as T1
    port = P.claim(None, False)
    case = args["case"]
    res = None
    for attempt in (1, 2):
        v, check, fails, wall, k = T1.run_once(case, args["name"], args["source"], 1, args["run"], port, b.here,
                                               os.path.dirname(b.here), args["root"], args["holt"])
        res = {"verdict": v, "check": check, "fails": fails[:5], "wall_s": round(wall), "dir": k, "attempt": attempt,
               "port": port}
        if v != "HARNESS":
            break
    return res


def _chown(path, owner):
    if not owner:
        return
    u, _, g = owner.partition(":")
    subprocess.run(["chown", "-R", f"{u}:{g}", path], capture_output=True)


def holt_bin(tree, runner, base=None):
    """bko-holt built (release, offline) from TREE for tier 1: OG2_HOLT names a built one instead."""
    if os.environ.get("OG2_HOLT"):
        return os.environ["OG2_HOLT"]
    base = base or os.path.join(host_root(), "warm")
    td = os.path.join(base, f"holt-{LC.key_of(tree)}")
    argv = ["cargo", "build", "--offline", "--release", "--manifest-path", os.path.join(tree, "holt", "Cargo.toml")]
    if os.path.isfile(os.path.join(tree, "holt", "Cargo.lock")):
        argv.insert(2, "--locked")
    rc, out = runner.cmd(argv, env={"CARGO_TARGET_DIR": td, "RUSTFLAGS": LC.UNROLL_FIX, **LC.stable_env()},
                         timeout=LC.BUILD_TIMEOUT_S)   # (Rust issue 164297)
    p = os.path.join(td, "release", "bko-holt")
    if rc or not os.path.isfile(p):
        raise Og2Error(f"bko-holt did not build in {tree}: exit {rc}: {LC.tail(out, 12)}")
    return p


def tier1_job(job, keep, ram, tree, runner=None, planner=None, holt=None, clock=time.time):
    """layout.tier1 (class rescuer): bs2 cases on the Alpine sources through tier 1, a root child a
    case; the first FAIL shrunk in what is left of the wall (each candidate a VM run)."""
    b = bs2(tree)
    runner = runner or PidRunner()
    p = dict(job.get("params") or {})
    seed = int(p.get("seed", job.get("seed") or int(hashlib.sha256(job["job"].encode()).hexdigest()[:8], 16)))
    wall = float(os.environ.get("OG2_WALL_S") or job.get("wall_s") or 3600)
    start = clock()
    stop_at = start + wall - float(p.get("margin_s", 300))
    if not (p.get("no_sudo_check") or sudo_ok(runner)):
        raise Og2Error("layout.tier1 needs root by `sudo -n` (ht1.sh): refused without it")
    planner = planner or planner_bin(tree, runner)
    holt = holt or holt_bin(tree, runner)
    dumps, gens, where = {}, {}, {}
    for s in _sources_for(b, "layout.tier1", p):
        d, g, w = dump_of(b, s, prefer_host=True)
        if d is not None:
            dumps[s], gens[s], where[s] = d, g, w if w == "corpus" else f"host:{g}"
    if not dumps:
        raise Og2Error("layout.tier1: no Alpine source has a dump here (bs2's BS2_ROOT/sources/SOURCE/src.json, "
                       "or the corpus's alpine324)")
    names = sorted(dumps)
    J = Job(job, keep)
    work = os.path.join(ram, "layouts")
    rec_root = os.path.join(keep, "t1")
    run = f"og2-{job['run']}-{job['job']}"[:90]
    per_case = None
    n = seed
    shrunk = False

    def run_t1(c):
        name = name_of(c)
        return _root_child(runner, keep, {"case": bs2_part(c), "name": name, "source": source_of(c), "run": run,
                                          "root": rec_root, "holt": holt}, "tier1", int(wall) + 600)
    try:
        while clock() + (per_case or 0) < stop_at:
            s = names[n % len(names)]
            c = draw_case(b, "layout.tier1", s, gens[s], dumps[s], n, p)
            n += 1
            prep, bad = prepare(b, [c], dumps)
            if not prep:
                J.count("replay-error")
                continue
            r = judge_all(b, "layout.tier0", prep, os.path.join(work, f"t0-{n}"), planner, runner)[prep[0][0]]
            v0, chk0, why0, _ = r
            if v0 == "CRASH":
                J.add("crash", c, 0, None, why0, where[s], report=why0)
                continue
            if v0 == "FINDING":
                J.add("layout", c, 0, chk0, why0, where[s])
                if not chk0.startswith("plan-"):
                    continue             # bs2's own refusal or invariant: no tier 1 (og2's plan checks: on)
            if v0 == "HARNESS":
                J.count("t0-harness")
                continue
            t = clock()
            res = run_t1(c)
            per_case = max(per_case or 0, clock() - t)
            J.count(f"t1-{res['verdict']}")
            if res["verdict"] != "FAIL":
                continue
            check = "t1:" + (res.get("check") or "fail")
            why = "; ".join(res.get("fails") or [])[:600]
            best = c
            if not shrunk:
                shrunk = True
                best = shrink_t1(b, c, dumps[s], res.get("check"), run_t1, stop_at, per_case, clock, keep)
            J.add("layout", best, 1, check, why, where[s])
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(f"layout.tier1: {J.found} finding(s) kept; " + ", ".join(f"{a} {k}" for a, k in sorted(J.counts.items())),
          flush=True)
    return 0


def shrink_t1(b, case, dump, check, run_t1, stop_at, per_case, clock, keep):
    """CASE shrunk at tier 1 while it FAILs CHECK, within the wall (each try a VM run); the last
    smaller case kept in KEEP/artifacts/t1-shrink.case as it goes (a later job resumes from it)."""
    budget = int(max(0, (stop_at - clock()) // max(per_case or 1, 1)))
    if budget < 2:
        return case

    def still_fails(c2):
        if clock() + (per_case or 0) > stop_at:
            return False
        r = run_t1(og2_case(c2, "layout.tier1"))
        ok = r.get("verdict") == "FAIL" and r.get("check") == check
        if ok:
            write_json(os.path.join(keep, "artifacts", "t1-shrink.case"), og2_case(c2, "layout.tier1"))
        return ok
    try:
        best = b.shrink.Shrinker(dump, still_fails, budget=budget, log=lambda *_: None).shrink(bs2_part(case))
    except Exception:                    # noqa: BLE001
        return case
    return og2_case(best, "layout.tier1")


def handler_main():
    """og2-host's handler for the layout class and the rescuer class's layout.* targets."""
    job = read_json(os.environ["OG2_JOB"]) or {}
    keep, ram, tree = os.environ["OG2_KEEP"], os.environ["OG2_RAM"], os.environ.get("OG2_TREE") or REPO
    try:
        if job.get("target") == "layout.tier1":
            return tier1_job(job, keep, ram, tree)
        return host_job(job, keep, ram, tree)
    except Og2Error as e:
        print(f"HARNESS: {e}", file=sys.stderr, flush=True)
        return 2


# --- og2 replay and og2 regress for S5 SIGs -------------------------------------------------------------

def kind_of(rec):
    """"layout" (an S5 layout SIG), "crash" (a panic S5 found) or None."""
    targets = [t or "" for t in rec.get("targets") or ()] + [rec.get("target") or ""]
    if rec.get("fork"):
        return None
    if rec.get("kind") == "layout":
        return "layout"
    if rec.get("kind") == "crash" and any(t.startswith("layout.") for t in targets):
        return "crash"
    return None


def case_file(sig, tree=None, root=None):
    p = os.path.join(tree or REPO, "testvm", "og2", "cases", f"{sig}.case")
    if os.path.isfile(p):
        return p
    from .regress import input_of
    return input_of(sig, root)


def replay_doc(doc, tree, runner=None, planner=None, base=None):
    """A tier-0 case doc planned again: {"result": pass|fail|skip|error, "sig", "check", "tail"}.
    "fail" when it shows a finding of its own kind and check (a layout case) or a panic (a crash)."""
    if int(doc.get("tier") or 0) >= 1:
        return {"result": "skip", "why": "a tier-1 case needs a VM (ht1.sh, root): the RMvm replay or the freeze"}
    case = doc.get("case") or {}
    b = bs2(tree)
    src = source_of(case)
    w = doc.get("dump") or "corpus"
    if w == "corpus":
        dump = b.sources.dump(src)
    else:
        d, g = host_dump(src)
        dump = d if d is not None and w == f"host:{g}" else None
    if dump is None:
        return {"result": "skip", "why": f"{src}'s dump ({w}) is not here: a host replay where bs2 prepared it"}
    prep, bad = prepare(b, [case], {src: dump})
    if not prep:
        return {"result": "error", "why": bad[0][1] if bad else "no case"}
    runner = runner or LC.Runner()
    planner = planner or planner_bin(tree, runner, base or LC.local_dir())
    target = doc.get("target") if doc.get("target") in TARGETS else "layout.tier0"
    work = os.path.join(base or LC.local_dir(), f"s5-replay-{os.getpid()}")
    try:
        v, chk, why, _ = judge_all(b, target, prep, work, planner, runner)[prep[0][0]]
    finally:
        shutil.rmtree(work, ignore_errors=True)
    if v == "HARNESS":
        return {"result": "error", "why": why}
    if doc.get("kind") == "crash":
        return {"result": "fail" if v == "CRASH" else "pass", "tail": LC.tail(why if v == "CRASH" else "", 20)}
    same = v == "FINDING" and chk == doc.get("check")
    return {"result": "fail" if same else "pass", "check": chk, "tail": why[-2000:] if same else ""}


def replay_one(rec, tree, runner=None, root=None, planner=None):
    """{result, ...} of an S5 SIG replayed (rm.replay), or None (not an S5 kind)."""
    if not kind_of(rec):
        return None
    p = case_file(rec["sig"], tree, root)
    doc = read_json(p) if p else None
    if not isinstance(doc, dict) or "case" not in doc:
        return {"result": "error", "why": f"no S5 case for {rec['sig']} (og2 regress writes testvm/og2/cases/SIG.case)"}
    r = replay_doc(doc, tree, runner, planner)
    if r["result"] == "fail" and doc.get("kind") == "crash":
        p_ = SIG.parse(r.get("tail") or "") if r.get("tail") else None
        if p_ and not (p_[0] == "crash" and SIG.same_crash(p_[1], rec.get("fields") or {})):
            r["result"] = "pass"
    return r


def regress_one(sig, rec, tree, root=None):
    """og2 regress for an S5 SIG: its case committed as testvm/og2/cases/SIG.case in TREE (og2 replay
    reruns it).  The record (regress.json's shape), or None (not an S5 kind)."""
    if not kind_of(rec):
        return None
    from .regress import input_of
    inp = input_of(sig, root)
    doc = read_json(inp) if inp else None
    if not isinstance(doc, dict) or "case" not in doc:
        raise Og2Error(f"{sig}: no S5 case in findings/{sig}/input")
    dest = os.path.join(tree, "testvm", "og2", "cases", f"{sig}.case")
    write_json(dest, dict(doc, sig=sig, expect="pass-when-fixed"))
    return {"sig": sig, "crate": None, "target": doc.get("target"), "arm": None,
            "fixture": os.path.relpath(dest, tree), "input": inp, "test": None, "tree": tree, "checked": False,
            "case": "layout", "note": "og2 replay reruns the case (tier 0 in-process; tier 1 in a VM job)"}


def host_replay_rows(tree, runner=None, base=None, planner=None):
    """The replay host job's S5 half: every tier-0 case in TREE's testvm/og2/cases, planned again:
    [{sig, kind "case", crate None, name, result}]."""
    d = os.path.join(tree, "testvm", "og2", "cases")
    docs = []
    for f in sorted(os.listdir(d)) if os.path.isdir(d) else ():
        if f.endswith(".case"):
            doc = read_json(os.path.join(d, f)) or {}
            if str(doc.get("target") or "").startswith("layout.") and int(doc.get("tier") or 0) == 0:
                docs.append((f[:-5], doc))
    rows = []
    if not docs:
        return rows
    runner = runner or LC.Runner()
    try:
        planner = planner or planner_bin(tree, runner, base)
    except Og2Error as e:
        return [{"sig": None, "kind": "case", "crate": None, "name": "layout cases", "result": "error",
                 "tail": str(e)[-600:]}]
    for s, doc in docs:
        r = replay_doc(doc, tree, runner, planner, base)
        if r["result"] == "skip":
            continue                     # (its dump is not on this host: no row, never a pass)
        rows.append({"sig": s, "kind": "case", "crate": None, "name": f"cases/{s}.case", "result": r["result"]})
    return rows


# --- by hand and the root children -----------------------------------------------------------------------

def main(argv):
    if len(argv) == 3 and argv[0] in ("dry", "tier1"):
        args = read_json(argv[1])
        res = child_dry(args) if argv[0] == "dry" else child_tier1(args)
        write_json(argv[2], res)
        owner = os.environ.get("SUDO_OWNER")
        for pth in (argv[2], (args or {}).get("root")):
            if pth and os.path.exists(pth):
                _chown(pth, owner)
        return 0
    if len(argv) >= 2 and argv[0] == "replay":
        doc = read_json(argv[1])
        if not isinstance(doc, dict) or "case" not in doc:
            print(f"{argv[1]}: not an S5 case", file=sys.stderr)
            return 2
        r = replay_doc(doc, REPO)
        print(r["result"] + (f": {r.get('why')}" if r.get("why") else "") + ("\n" + r["tail"] if r.get("tail") else ""))
        return {"pass": 0, "fail": 1, "skip": 0}.get(r["result"], 2)
    print("usage: layouts.py replay CASE   (OG2_BS2_PLANNER: a built bs2_plan; else built from this checkout)",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
