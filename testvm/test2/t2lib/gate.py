"""GateTest2 (G1): the layers below whole-guest runs, no VMs but gate:holt-root's (docs/design/test2.md
"GateTest2 (new): no VMs"; contract 2.1; rulings R13, R18, R21, R23, R25).

    run(ctx, plan) -> RunResult          GateTest2 and GateTest2All: the plan's due gate
                                         cells, the fast layers one after another, then the
                                         slow ones on every host at once (largest
                                         --reserve first into cmp-run.sh's line)
    run_layers(ctx, names, part=None, plan=None, on_submitted=None)
                                         those layers only; SticTest2 and HoltTest2 call it
                                         for their family's fast part, and the slow part
                                         beside their guests.  {"cells", "rows", "stops",
                                         "stop", "ok", "exit"}
    family_layers(family) -> {"fast": [...], "slow": [...]}
                                         stic: fork, fork-root and bin fast, loop slow;
                                         holt: holt fast; gate: every layer

The layers, and their inputs in the spec format keys.py reads, are
testvm/test2/gate/layers.json.  How a layer's output becomes its needs and verdict is
gate_judge.py, a judge input of every layer (a rule change makes the layers due); this
file is the runner, keyed only by gate:selftest.  Each layer runs, its output is parsed into needs, and it
gets one row in the ledger of the host that ran it (gate:selftest: the Mac's mac.jsonl).
A FAIL, or a run that didn't finish (HARNESS), runs once more as attempt 2 under RUN-r2;
a pass then is FLAKY-FAIL.  Never beside a job that may still run: a host job given up
(no room after its wait, past its timeout, the host not answering) gets a TERM to its
process group, and when it can't be seen gone there is no attempt 2, unless its host rebooted since (the
host rule, run.py's HostWatch, fed a look before each attempt: a HARNESS whose host went away under it
is host-lost; the gate first waits for the host to be back and settled, then reruns it unless its job may
still run there, no reboot seen; a slow layer's host-lost result stops nothing, run_layers' "go").  A fast layer that doesn't pass answers stop-family (no guest
of the calling family starts), a slow one stop-starts.

    gate:holt          holt-test.sh under cmp-run.sh --reserve 7 4, in RAM, every cargo step
                       on one pinned rustup toolchain (HOLT_RUST_TOOLCHAIN, 1.94.1): msrv
                       (cargo +1.85.1 check --lib --bins, holt/Cargo.toml's rust-version),
                       cargo test (--skip golden_), the golden plans in report mode (diff.json goes
                       into extra.plan_diff; a DIFF passes, R23) with their invariants, and
                       redact_dumps over the corpus (and over a host input h1-raw, when the
                       entry names one: none since F7, the dumps being on no host).  A test that
                       checked nothing FAILs it, but for the few that may (gate_judge_holt.py), and
                       the note says how many were ignored or checked nothing and what is new since
                       the last PASS.  docs/design/holt-json.md, which holt's codes are compared
                       with, rescue/, whose reader one test builds (the step backup-store), and
                       what holt/tests/mondo_layouts.rs reads of mondo/ are put beside the
                       copy's holt/ as the copy's commit has them (put_committed)
    gate:rescue        rescue-test.sh, the same for bko-rescue: msrv, cargo test, build, and the
                       terminal tests that need no person (testvm/rescue/pty-test.py,
                       demo-test.py, app-test.py).  rescue/ is in no private copy: it is put
                       beside the copy's testvm/ and holt/ as the copy's commit has it
                       (put_committed), so the layer tests committed sources only, as the fork
                       layers do.  GateTest2's alone (and so SweepTest2's)
    gate:holt-root     holt-root.sh: holt's tests that only root can run (loop devices, md, LUKS, LVM,
                       overlayfs, a ZFS pool), built as m and run as root in a throwaway guest,
                       debian13-zfs.  Each must have checked something and passed; what the guest
                       or its network does wrong is HARNESS.  GateTest2's alone, as gate:rescue
    gate:fork:NAME     testvm/audit/fork-tests.sh --force, run on the Mac, each fork's job
                       on its placed host (with RESERVE its reserve there), BKO_AUDIT_TAG=RUN,
                       the job's WEAR_TAG gate:RUN:fork@HOST; NAME.report judged against
                       gate/baseline.json (R13)
    gate:fork-root:restic
                       fork-root.sh: the reviewed root-only tests of restic-root-tests.txt
                       as root, in RAM (R25: the rest stays m's)
    gate:fork-root:rustic_core
                       fork-root-core.sh: the same for rustic_core-root-tests.txt, with a
                       ZFS pool, btrfs, ext4, JFS and bcachefs of its own for the tests
                       that want one
    gate:fork-race:restic
                       fork-race.sh: the packages of restic-race.txt under Go's race
                       detector, as m; a race the list doesn't know FAILs.  GateTest2's
                       alone, as gate:rescue is

The fast layers have no pin since F7 (docs/design/img-speed.md, FD6): the plan places each
on a host that can run it (arch, ceiling, and its needed host inputs: a fork's stock
baseline, testvm/audit/stock-baseline.sh, needed_inputs), the shared host (Chopin) last,
the forks, which run at once, spread over hosts (fast_place), and a layer with
"place_with": W where W's run is (a fork-root layer's root-list need reads its fork layer's m
run of the commit, on that host; elsewhere it is SKIP).
    gate:bin:abi|static|version
                       bincheck.sh on one host, on the set under test (and on bko-holt's
                       HOST_ROOT/holt-bin/CODE, and that host's rescue-bin, --rescue:
                       docs/design/rescue-tui.md RT9); version's agreement across OSes, with
                       baseline.json's classed exceptions
    gate:loop:linux@HOST, gate:loop:sparse@HOST
                       loop.sh: run-all.sh's linux or sparse steps from the copy, under
                       cmp-run.sh --reserve D M (D from the last rows' RAM peaks).  The small
                       hosts run the same share, so one of them runs it at one key
                       ("one_per_class", class_pass): its PASS stands for the others, in the
                       plan and as a run starts the layer.  Of two loops that don't fit a
                       host's ceiling side by side, the smaller starts once the larger has
                       ended there (followers)
    gate:selftest      on the Mac: t2 self-test and drive.py --self-test, from the run's Mac tree
                       (a composite's: attempt 1 beside its other children, early_selftest)

On the Mac, gate:selftest and the fork layers' fork-tests.sh run from the run's frozen Mac
tree (MAC_ROOT/trees/RUN, run.make_mac_tree: a detached git worktree made the preview the
hosts' copies were made from), which is also where this file reads layers.json, the
baseline and the root list, and what gate:selftest is measured from and its row's commit,
dirty and copy say: a commit or an edit in the checkout mid-run changes none of them.
On a host everything runs from the run's private copy, detached (setsid), its records in
HOST_ROOT/runs/RUN/gate/LAYER/ (scratch only in reserved RAM directories), and its inputs
are measured there afterwards, from the copy, with the host's facts, through the copy's
own t2lib (hostrun.HostCtx, as t2-host's row builders are).  A layer holds
MAC_ROOT/runs/.lock-gate-LAYER while it runs, so that two runs never run one layer at
once (R21).  With the lock held, just before the layer starts, its host's ledger is read
again, and a PASS that another run has got since this run's plan was made is taken instead of
running the layer again (passed_since; T2_GATE_ADOPT=0: never): a valid one at the planned key,
from the same commit and dirty files (adoptable), begun after every failure at that key was
written, on whichever host that was: with a PASS to take, the ledger of every other host that
could have run the layer is read too.  A fresh word's cell (All, SweepTest2, a layer named)
always runs, and so does one when a host asked doesn't answer.  For a layer one host of a class
runs, runs of it at one key that could take each other's PASS (of one tree and set) wait for each
other on every host of the class, this run's or not (.lock-gate-LAYER-CLASS-KEY-TREE-SET), and
take it.
"""

import fcntl
import json
import os
import random
import re
import shlex
import subprocess
import sys
import threading
import time

from . import AUDIT_LEDGER, DEFAULT_HOSTS, HOLT_SPEC, MONDO_READ, gate_hosts, host_class, parse_utc, utc_now
from . import hosts as hosts_table
from .hostjob import (  # noqa: F401 - host_job and its helpers, as gate.X too
    CMP_RUN, FETCH_SCRIPT, POLL_S, UNKNOWN_MAX, HostIO, JobFailure, _q, guards_of, host_job, host_lost, host_seen,
    job_poll_cmd, job_times, layer_dir, tripped, wait_back)
from .hostjob import feed_seen as hostjob_feed_seen
from .gate_judge import (  # noqa: F401 - the judge's names, as gate.X too
    NEED_FAIL, TEXT_MAX, ROOTISH, cut, verdict_of, counts_of, Outcome, harness, CARGO_RESULT,
    CARGO_FAILED, CARGO_ERROR, parse_cargo, parse_steps, parse_kv, parse_diff_json, REDACT_LINE,
    parse_redact, REPORT_HEADS, REPORT_TEST, REPORT_BUILD, parse_fork_report,
    baseline_entry, fork_outcome, GO_RESULT, GO_EVENT, parse_go_v, parse_root_list,
    BINLINE, parse_bincheck, bin_outcome, agreement, loop_outcome,
    selftest_outcome, tail, version_unchecked)
from .gate_judge_fork import fork_race_outcome, fork_root_core_outcome, fork_root_outcome
from .gate_judge_holt import holt_outcome
from .gate_judge_holt_root import holt_root_outcome
from .gate_judge_rescue import STEPS as RESCUE_STEPS, rescue_outcome
from . import gate_judge_selftest as selftest_judge

HERE = os.path.dirname(os.path.abspath(__file__))
TEST2 = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(TEST2))
LAYERS_PATH = "testvm/test2/gate/layers.json"
BASELINE_PATH = "testvm/test2/gate/baseline.json"
ROOT_LIST_PATH = "testvm/test2/gate/restic-root-tests.txt"
CORE_ROOT_LIST_PATH = "testvm/test2/gate/rustic_core-root-tests.txt"
RACE_LIST_PATH = "testvm/test2/gate/restic-race.txt"
FORKS = ("restic", "rustic_core", "rustic")
NOT_PASSED = ("FAIL", "FLAKY-FAIL", "HARNESS", "LOST")
LOCK_POLL_S = 10
SUBMIT_WAIT_S = 30   # a slow layer's job not in cmp-run.sh's line by then: the next one goes anyway
FAST_ORDER = ("holt", "rescue", "holt-root", "fork:restic", "fork:rustic_core", "fork:rustic",
              "fork-root:restic", "fork-root:rustic_core", "fork-race:restic", "bin:abi", "bin:static", "bin:version",
              "selftest")
# The layers a script of gate/ runs on a host from a fork's tree: the fork, the script and its
# list, the judge, info.txt's line with the toolchain, and the outputs it has beside the
# fork-root layers' build.tsv, run.tsv, skips.* and logs.
FORK_SCRIPTS = {
    "fork-root:restic": ("restic", "fork-root.sh", ROOT_LIST_PATH, fork_root_outcome, "go", ()),
    "fork-root:rustic_core": ("rustic_core", "fork-root-core.sh", CORE_ROOT_LIST_PATH, fork_root_core_outcome, "rustc",
                              ("dirs.tsv", "quiet.tsv")),
    "fork-race:restic": ("restic", "fork-race.sh", RACE_LIST_PATH, fork_race_outcome, "go", ("races.json",)),
}


# --- the layer table -------------------------------------------------------------------

def load_layers(checkout=None):
    """layers.json of CHECKOUT (default: the tree this module is in)."""
    with open(os.path.join(checkout or REPO, LAYERS_PATH), encoding="utf-8") as f:
        return json.load(f)


def layer_entries(layers):
    """[(name, entry)] in the file's order."""
    c = layers.get("layers")
    if isinstance(c, dict):
        return list(c.items())
    return [(k, v) for k, v in layers.items() if isinstance(v, dict) and k not in
            ("plumbing", "soft", "defaults", "kinds", "policy")]


def layer_entry(layers, name):
    for n, e in layer_entries(layers):
        if n == name:
            return e
    raise KeyError(f"no gate layer {name!r} in {LAYERS_PATH}")


def entry_or_empty(layers, name):
    try:
        return layer_entry(layers, name)
    except KeyError:
        return {}


def per_host(entry):
    return bool(entry.get("per_host"))


def universe(layers=None, hosts=DEFAULT_HOSTS):
    """Every gate cell: gate:LAYER, and gate:LAYER@HOST for the per-host layers, HOST each
    of gate_hosts(HOSTS) (the plan's universe, plan.Planner.universe, does the same)."""
    layers = layers if layers is not None else load_layers()
    out = []
    for n, e in layer_entries(layers):
        out += [f"gate:{n}@{h}" for h in gate_hosts(hosts)] if per_host(e) else [f"gate:{n}"]
    return out


def family_layers(family, layers=None):
    """{"fast": [layer...], "slow": [layer...]}: the layers whose "families" name FAMILY
    (gate: every layer), by their "part"."""
    layers = layers if layers is not None else load_layers()
    out = {"fast": [], "slow": []}
    for n, e in layer_entries(layers):
        if family == "gate" or family in (e.get("families") or []):
            out["slow" if e.get("part") == "slow" else "fast"].append(n)
    return out


def split_cell(cell):
    """gate:loop:linux@chopin -> ("loop:linux", "chopin"); gate:holt -> ("holt", None)."""
    rest = cell[5:] if cell.startswith("gate:") else cell
    if "@" in rest:
        name, host = rest.rsplit("@", 1)
        return name, host
    return rest, None


def full_run(row):
    """A row whose RAM peak is a whole layer's: it finished (not HARNESS or LOST), some need
    of it passed (a run whose every row failed may have stopped at once: copland's sparse
    rows of 2026-11-18 06:19, refused in 3 s, peaked at 44 KiB), and no T2_LOOP_LINUX_FS or
    T2_LOOP_SPARSE_FS cut it down."""
    if row.get("verdict") in ("HARNESS", "LOST"):
        return False
    counts = row.get("counts")
    if isinstance(counts, dict) and counts and not counts.get("PASS"):
        return False
    lp = (row.get("meta") or {}).get("loop") or {}
    return all(lp.get(k) in (None, "default") for k in ("linux_fs", "sparse_fs"))


def base_reserve(entry, cell, host=None):
    """[DISK_GIB, MEM_GIB] before any peak: the entry's "host_reserve" for the cell's host (a
    small host's: its run-all.sh profile runs one job at a time, so less fits its ceiling),
    keyed by the host's name or, failing that, its class in testvm/hosts.json (small), else
    its "reserve", else 2 4.  The cell's host is its @HOST, else HOST (where the plan placed
    a layer that runs on one host: a fork layer's fork-tests.sh RESERVE)."""
    _, h = split_cell(cell)
    host = h or host
    hr = entry.get("host_reserve") or {}
    r = (hr.get(host) or hr.get(host_class(host))) if host else None
    return (list(r or entry.get("reserve") or [2, 4]) + [4])[:2]


def reserve_for(entry, rows, cell, host=None):
    """(DISK_GIB, MEM_GIB) of a layer's cmp-run.sh --reserve: base_reserve's (the entry's
    "host_reserve" for the cell's host, its @HOST else HOST, else its "reserve"); with
    "peak_reserve", once the cell's rows have RAM peaks, 1.1 x the largest of the last 3 plus
    0.25 GiB (contract 2.1).  Only whole runs' peaks count (full_run).  The plan keeps a cell
    off a host whose ceiling (facts.ceiling) this exceeds."""
    d, m = base_reserve(entry, cell, host)
    if entry.get("peak_reserve"):
        mine = sorted((r for r in rows if r.get("cell") == cell and r.get("kind") == "run" and full_run(r)
                       and isinstance(r.get("ram_peak_kib"), int) and r["ram_peak_kib"] > 0),
                      key=lambda r: (r.get("t") or "", r.get("id") or ""), reverse=True)[:3]
        if mine:
            d = round(1.1 * max(r["ram_peak_kib"] for r in mine) / 1048576 + 0.25, 1)
    return float(d), float(m)


def needed_inputs(entry):
    """The host inputs a layer can't run without: its host_inputs given as {"path", "need":
    true} (a fork layer's stock baseline and toolchain: fork-tests.sh exits 2 without the
    baseline on its host).  The plan places the layer only where the facts have them."""
    return [x["path"] for x in (entry.get("host_inputs") or [])
            if isinstance(x, dict) and x.get("need") and x.get("path")]


def lacking(entry, facts):
    """needed_inputs(ENTRY) that FACTS (one host's) say are absent.  An input the facts didn't
    measure, and facts with no host_inputs at all (old facts), lack nothing: their key says so."""
    hi = (facts or {}).get("host_inputs")
    if not isinstance(hi, dict):
        return []
    return [p for p in needed_inputs(entry) if p in hi and hi[p] in (None, "absent")]


# The fast layers that run at once (run_fork_cells: one fork-tests.sh per host, in parallel):
# their placement spreads them over hosts.
FAST_TOGETHER = ("fork:restic", "fork:rustic_core", "fork:rustic")


def fast_place(cells, hosts_of, shared=()):
    """{cell: host} for the unpinned fast layers CELLS (F7, docs/design/img-speed.md), each
    over its hosts HOSTS_OF[cell] (already kept to the hosts that can run it: arch, ceiling,
    needed inputs): the shared host (SHARED, Chopin: the fleet host) last, then the host
    with the fewest of FAST_TOGETHER placed on it so far (they run at once, so two on one
    host run one after the other), then hosts.tie_order (class, heat, the table).  Cells
    go in FAST_ORDER; a cell with no host is left out."""
    order = {n: i for i, n in enumerate(FAST_ORDER)}
    out, together = {}, {}
    for c in sorted(cells, key=lambda c: (order.get(split_cell(c)[0], len(order)), c)):
        hs = list(hosts_of.get(c) or [])
        if not hs:
            continue
        ties = {h: i for i, h in enumerate(hosts_table.tie_order(hs))}
        joint = split_cell(c)[0] in FAST_TOGETHER
        h = min(hs, key=lambda h: (h in shared, together.get(h, 0) if joint else 0, ties[h]))
        out[c] = h
        if joint:
            together[h] = together.get(h, 0) + 1
    return out


def shared_hosts(table=None):
    """The shared host's names (the fleet and store-mirror roles: Chopin), which fast_place
    puts last, as pick-host and the batch scheduler do."""
    out = set()
    for role in ("fleet", "store-mirror"):
        try:
            out |= set(hosts_table.with_role(role, table))
        except Exception:  # noqa: BLE001 - no table: nothing is shared
            pass
    return out


# --- one host of a class at one key ("one_per_class" in layers.json) -----------------------

def class_hosts(entry, host):
    """The hosts whose runs of per-host layer ENTRY count for one another, HOST's among them: the
    host table's of HOST's class and architecture, when the entry's one_per_class names the
    class.  () for any other host: it runs its own share itself."""
    cls = host_class(host) if host else None
    if cls is None or cls not in (entry.get("one_per_class") or ()):
        return ()
    return hosts_table.names(cls=cls, arch=hosts_table.host_arch(host))


def class_key(cell, inputs):
    """CELL's key less its @HOST: the same for two hosts when their inputs are the same."""
    from . import keys
    return keys.key("gate:" + split_cell(cell)[0], inputs or {})


def class_pass(cell, key, rows, counts):
    """The PASS that stands for per-host CELL at KEY (its class_key), or None.  ROWS: the ledger's rows of
    its layer on every host of its class (class_hosts).  It is the newest valid PASS at KEY for which
    COUNTS(row), whose run began after every FAIL and FLAKY-FAIL at KEY, on whichever host, had been
    written: no failure is hidden by a PASS older than it.  None too while CELL's own newest result
    at KEY is a failure: its host answers that itself."""
    at = sorted((r for r in rows if r.get("kind") == "run" and r.get("valid") is True
                 and r.get("verdict") in ("PASS", "FAIL", "FLAKY-FAIL") and class_key(cell, r.get("inputs")) == key),
                key=lambda r: (r.get("t") or "", r.get("id") or ""))
    own = [r for r in at if r.get("cell") == cell]
    if own and own[-1]["verdict"] != "PASS":
        return None
    bad = [r.get("t") or "" for r in at if r["verdict"] != "PASS"]
    ok = [r for r in at if r["verdict"] == "PASS" and (not bad or (r.get("start") or "") > bad[-1]) and counts(r)]
    return ok[-1] if ok else None


def class_place(hosts, need, facts, last, held=(), busy=()):
    """The host of HOSTS, one class's with the same layer due at one key, that runs it for them:
    NEED and LAST are {host: (DISK, MEM) of its --reserve, the time of its own last run or ""}.
    One in HELD (its last try at the key didn't finish) comes last; then one with room for it now
    (facts.room; BUSY hosts have a slow layer of this plan already) comes first, then the one
    with the fewest jobs waiting and the most room, then the one that ran it longest ago, so
    that idle hosts take turns, then hosts.tie_order's."""
    from . import facts as factsmod
    ties = {h: i for i, h in enumerate(hosts_table.tie_order(hosts))}

    def order(h):
        room, waiting = factsmod.room(facts.get(h)) or ((0.0, 0.0), 0)
        d, m = need[h]
        fits = h not in busy and d <= room[0] + 1e-9 and d + m <= room[1] + 1e-9
        return (h in held, not fits, waiting + (h in busy), 0.0 if fits else -room[1], last.get(h) or "", ties[h])
    return min(hosts, key=order)


# --- the run's environment ---------------------------------------------------------------

class RunEnv:
    """What the gate needs to run: the run (RunState as ctx.run, run.py's), its word,
    roots and copy on each host, the set under test, the plan and the host I/O."""

    def __init__(self, ctx, plan=None, io=None, log=None):
        from . import hostrun, mac_root
        self.ctx, self.plan = ctx, plan
        rs = getattr(ctx, "run", None)
        self.rs = rs if rs is not None and hasattr(rs, "run") else None
        self.io = io or HostIO()
        # What runs on the Mac (selftest, fork-tests.sh) and what is read here runs from the
        # run's frozen Mac tree (run.make_mac_tree) when it has one: a commit mid-run changes
        # neither it nor gate:selftest's key.  Without one (a test, a bare run_layers), the checkout.
        self.live = os.path.abspath(getattr(ctx, "checkout", None) or REPO)
        mt = getattr(self.rs, "mac_tree", None) if self.rs else None
        self.mac_tree = dict(mt) if isinstance(mt, dict) and mt.get("path") and os.path.isdir(mt["path"]) else None
        self.checkout = self.mac_tree["path"] if self.mac_tree else self.live
        self.run = self.rs.run if self.rs else new_run_id()
        w = getattr(self.rs, "word", None) if self.rs else None
        w = w or (getattr(plan, "word", None) if plan is not None else None)
        self.word = getattr(w, "text", None) or (w if isinstance(w, str) else "GateTest2")
        self.family = getattr(self.rs, "family", None) or "gate"
        self.hosts = list(getattr(ctx, "hosts", None) or DEFAULT_HOSTS)
        self.facts = dict(getattr(ctx, "facts", None) or {})
        self.mac_root = getattr(self.rs, "mac_root", None) or mac_root()
        hr = getattr(self.rs, "host_root", None) or os.environ.get("T2_HOST_ROOT") or "/bkoscratch/test2"
        self.host_root = hostrun.host_path(hr)
        self.copy_root = hostrun.host_path(os.environ.get("T2_COPY_ROOT") or "~/backotter-work/t2/copy")
        self.rows = list(getattr(ctx, "ledger", None) or [])
        self.layers = load_layers(self.checkout)
        try:
            with open(os.path.join(self.checkout, BASELINE_PATH), encoding="utf-8") as f:
                self.baseline = json.load(f)
        except (OSError, ValueError):
            self.baseline = {}
        s = getattr(plan, "set", None) if plan is not None else None
        if not s and self.rs is not None:
            s = getattr(getattr(self.rs, "plan", None), "set", None)
        self.set = dict(s or {"name": "bko-bin"})
        self.set_name = self.set.get("name") or "bko-bin"
        self.set_dir = self.set.get("dir") or ("~/backotter-work/bko-bin" if self.set_name == "bko-bin"
                                               else f"~/backotter-work/{self.set_name}/bin")
        self.copy = {}
        for h, c in ((getattr(self.rs, "copy", None) or {}) if self.rs else {}).items():
            self.copy[h] = c.get("path") if isinstance(c, dict) else getattr(c, "path", c)
        self.copy_id = next((c.get("id") for c in (getattr(self.rs, "copy", None) or {}).values()
                             if isinstance(c, dict) and c.get("id")), None) if self.rs else None
        self._log = log or (getattr(self.rs, "log", None) if self.rs else None) or _stderr
        self.on_submitted = None   # host_job calls it (HOST, NAME) once a job is in cmp-run.sh's line

    def log(self, text):
        self._log("gate: " + text)

    def mac_fields(self):
        """{commit, committed, dirty, copy} of what ran on the Mac: the Mac tree's, else the
        checkout's now (copies.preview; its errors raise)."""
        if self.mac_tree:
            t = self.mac_tree
            return {"commit": t.get("commit"), "committed": not t.get("dirty"), "dirty": dict(t.get("dirty") or {}),
                    "copy": t.get("id") or "unknown"}
        from . import copies
        pv = copies.preview(self.checkout)
        return {"commit": pv.commit, "committed": not pv.dirty, "dirty": dict(pv.dirty), "copy": pv.id}

    def attempt_run(self, attempt):
        return self.run if attempt == 1 else f"{self.run}-r{attempt}"

    def out_dir(self, name, attempt):
        return f"{self.host_root.rstrip('/')}/runs/{self.attempt_run(attempt)}/gate/{layer_dir(name)}"

    def ram_dir(self, name, attempt):
        return f"/mnt/bko-ram/{self.attempt_run(attempt)}-{layer_dir(name)}"

    def copy_path(self, host):
        p = self.copy.get(host)
        if not p:
            raise RuntimeError(f"no private copy on {host} (run.py's lifecycle makes it before the runner)")
        return p

    def plan_cell(self, cell):
        for pc in (getattr(self.plan, "cells", None) or []) if self.plan is not None else []:
            if getattr(pc, "cell", None) == cell:
                return pc
        return None

    def host_for(self, cell):
        """The host a cell runs on: its @HOST, its pin, the plan's placement (fast_place for an
        unpinned fast layer), else the host with facts a tie goes to (hosts.tie_order: class,
        heat, then the table's order), one that lacks none of its needed inputs first."""
        name, h = split_cell(cell)
        if name == "selftest":
            return "mac"
        if h:
            return h
        e = entry_or_empty(self.layers, name)
        pin = e.get("pin")
        if pin:
            return pin
        pc = self.plan_cell(cell)
        wc = self.plan_cell("gate:" + e["place_with"]) if e.get("place_with") else None
        for x in (getattr(pc, "placed", None), getattr(pc, "host", None), getattr(wc, "placed", None)):
            if x and x in self.hosts:
                return x
        # (no placement: the tie's host of those with facts, one with the inputs it needs first)
        ties = hosts_table.tie_order(self.hosts)
        return next((x for x in ties if x in self.facts and not lacking(e, self.facts[x])),
                    next((x for x in ties if x in self.facts), ties[0]))


def new_run_id(prefix="t2g", t=None):
    return time.strftime(f"{prefix}-%Y%m%dT%H%M", time.gmtime(t or time.time())) + "-%04x" % random.getrandbits(16)


def _stderr(msg):
    sys.stderr.write(time.strftime("%H:%M:%S ") + msg + "\n")
    sys.stderr.flush()


# Measures cells from the run's copy with this host's facts, and appends rows, through
# the copy's own t2lib (hostrun.HostCtx: what t2-host's row builders get).
HOST_SCRIPT = r'''
import json, os, sys
d = json.loads(_T2_DATA)
for k, v in (d.get("env") or {}).items():
    os.environ[k] = v
sys.path.insert(0, d["test2"])
from t2lib import hostrun
ctx = hostrun.HostCtx(tool=os.path.join(d["test2"], "t2-host"))
out = {"tree": ctx.tree_info()}
if d.get("measure"):
    facts = ctx.facts(d.get("want"))
    src = ctx.source()
    out["measure"] = {}
    for c in d["measure"]:
        try:
            out["measure"][c] = ctx.measure(c, opts=d.get("opts"), src=src, facts=facts)
        except Exception as e:
            out["measure"][c] = {"error": "%s: %s" % (type(e).__name__, e)}
if d.get("append"):
    out["ids"] = []
    for r in d["append"]:
        try:
            out["ids"].append(list(ctx.append(ctx.row(**r))))
        except Exception as e:
            out["ids"].append(["error", "%s: %s" % (type(e).__name__, e)])
sys.stdout.write(json.dumps(out))
'''

# One cell's lines in this host's ledger, and the commit of the run's copy when there is one here.
# It imports nothing of ours: a host this run isn't on may have no copy of its tree.
ROWS_SCRIPT = r'''
import json, os, socket, sys
d = json.loads(_T2_DATA)
q, out = d["rows_of"], {"lines": [], "tree": None}
path = d["env"].get("T2_LEDGER") or os.path.join(d["env"]["T2_HOST_ROOT"], "ledger", socket.gethostname().split(".")[0] + ".jsonl")
path = os.path.expanduser(os.path.expandvars(path))
if q["since"] or os.path.exists(path):   # (one that had rows and is gone is no empty one: an error)
    with open(path, "rb") as f:          # (300 MB and more: only the cell's lines are parsed)
        for x in f:
            if q["cell"].encode() in x:
                try:
                    r = json.loads(x)
                except ValueError:
                    continue
                if isinstance(r, dict) and r.get("cell") == q["cell"] and str(r.get("t") or "") >= q["since"]:
                    out["lines"].append(x.decode())
try:
    with open(os.path.join(os.path.expanduser(d["copy"]), "T2-COPY.json"), encoding="utf-8") as f:
        c = json.load(f)
    out["tree"] = {"commit": c.get("commit"), "dirty": c.get("dirty")}
except (OSError, ValueError):
    pass
sys.stdout.write(json.dumps(out))
'''
ROWS_S = 60     # a host that takes longer to answer can't be asked


def _finish(o, host, out, t, tag=None, reserve=None):
    """O with its logs, times and wear tag; RESERVE, the (DISK, MEM) of the job's cmp-run.sh
    --reserve, goes into its row's extra.reserve_gib (report.py notes a RAM peak over it)."""
    o.logs = f"{host}:{out}"
    o.wall_s, o.waits_s = job_times(t)
    if tag:
        o.wear = {tag: None}
    if reserve:
        o.extra["reserve_gib"] = [float(reserve[0]), float(reserve[1])]
    return o


# --- the layers ----------------------------------------------------------------------------

HOLT_CODES = "holt/src/load/codes.rs"     # what holt's tests compare HOLT_SPEC's tables with


def last_pass(rows, cell):
    """CELL's newest valid PASS row in ROWS, wherever it ran, or None."""
    mine = [r for r in rows if r.get("cell") == cell and r.get("kind") == "run" and r.get("valid") is True
            and r.get("verdict") == "PASS"]
    return max(mine, key=lambda r: (str(r.get("t") or ""), str(r.get("id") or "")), default=None)


def run_holt(env, host, attempt):
    name = "holt"
    e = layer_entry(env.layers, name)
    raw = next((x.get("path") if isinstance(x, dict) else x for x in (e.get("host_inputs") or [])
                if "h1-raw" in str(x)), None)
    tree, why = copy_tree(env, host)
    if not why:
        why = (put_committed(env, host, HOLT_SPEC, AUDIT_LEDGER, tree=tree)[1] or put_rescue(env, host, tree)[1]
               or put_committed(env, host, *MONDO_READ, tree=tree)[1])
    if why:
        return harness(why)
    # Uncommitted codes, and maybe their rows in the protocol, which a commit can't have yet; the
    # pins of the other uncommitted files likewise (gate_judge_holt.pinned).
    dirty = tree.get("dirty") or {}
    no_spec = f"{HOLT_CODES} has uncommitted edits, and {HOLT_SPEC} is the commit's" if HOLT_CODES in dirty else None
    out = env.out_dir(name, attempt)
    cmd = (f"bash {_q(env.copy_path(host) + '/testvm/test2/gate/holt-test.sh')} --out {_q(out)} --ram {_q(env.ram_dir(name, attempt))}"
           + (f" --raw {_q(raw)}" if raw else "") + (f" --no-spec {_q(no_spec)}" if no_spec else ""))
    tag = f"gate:{env.attempt_run(attempt)}:holt"
    res = reserve_for(e, env.rows, "gate:holt", host)
    rc, out, t, why = host_job(env, host, name, attempt, cmd, res, tag,
                               int(e.get("timeout_s", 3600)), ram=env.ram_dir(name, attempt))
    if rc is None:
        return _finish(harness(why), host, out, t, tag, res)
    f = env.io.fetch(host, out, ["steps.tsv", "info.txt", "msrv.log", "cargo-test.log", "backup-store.log", "pinned.log", "audit-ledger.md",
                                 "golden.log", "redact-corpus.log", "redact-raw.tsv", "plans/diff.json", "job.log"])
    if rc != 0 or "steps.tsv" not in f:
        return _finish(harness(f"holt-test.sh exit {rc}: " + tail(f.get("job.log"))), host, out, t, tag, res)
    diff = None
    if f.get("plans/diff.json"):
        try:
            diff = json.loads(f["plans/diff.json"])
        except ValueError:
            diff = None
    info = parse_kv(f.get("info.txt"))
    o = holt_outcome(parse_steps(f["steps.tsv"]), f, diff, f.get("redact-raw.tsv"), info, last_pass(env.rows, "gate:holt"),
                     any(p.startswith("holt/") for p in dirty))
    o.meta["holt"] = {"rustc": info.get("rustc"), "msrv_rustc": info.get("msrv_rustc"), "commit": info.get("commit")}
    return _finish(o, host, out, t, tag, res)


COMMIT_MARK = "T2-COMMIT"   # in COPY/rescue, COPY/docs and COPY/mondo: the commit they are of (rescue-test.sh's info.txt names it)
PUT_COMMITTED = r'''
set -e
cd %(copy)s
t=.%(top)s.part.$$
trap 'rm -rf "$t"' EXIT
mkdir "$t"
tar -xf - -C "$t"
echo %(commit)s >"$t/%(top)s/%(mark)s"
python3 -c 'import os, sys; os.rename(sys.argv[1], sys.argv[2])' "$t/%(top)s" %(top)s ||
    [ "$(cat %(top)s/%(mark)s)" = %(commit)s ]
'''


def copy_tree(env, host):
    """What HOST's private copy is (hostrun's tree_info: its commit, its dirty map): (it, None) or
    (None, why)."""
    copy = env.copy_path(host).rstrip("/")
    try:
        tree = env.io.script(host, HOST_SCRIPT, {"test2": copy + "/testvm/test2", "env": _host_env(env)}).get("tree") or {}
    except (RuntimeError, ValueError) as e:
        return None, f"can't read {host}'s copy: {e}"
    if not re.match(r"^[0-9a-f]{40}$", str(tree.get("commit") or "")):
        return None, f"the copy on {host} doesn't say what commit it is of ({tree.get('commit') or 'none'})"
    return tree, None


def put_committed(env, host, *paths, tree=None):
    """PATHS of COMMIT_SCOPE, all it has in one top-level directory, of the commit HOST's private copy
    (TREE, copy_tree's) was made from, put into the copy once, that directory by a rename once
    it is whole: a copy holds SCOPE only, so their uncommitted edits are in no copy, dirty map
    or ID, and are not tested here.  (the commit, None) or (None, why)."""
    copy, top = env.copy_path(host).rstrip("/"), paths[0].split("/", 1)[0]
    if tree is None:
        tree, why = copy_tree(env, host)
        if why:
            return None, why
    commit = tree["commit"]
    rc, _, _ = env.io.sh(host, f'test "$(cat {_q(f"{copy}/{top}/{COMMIT_MARK}")} 2>/dev/null)" = {commit}')
    if rc == 0:
        return commit, None
    d = os.path.join(env.mac_root, "runs", env.run, "gate", top)
    os.makedirs(d, exist_ok=True)
    tar = os.path.join(d, top + ".tar")
    try:
        rc, text = env.io.local(["git", "-C", env.live, "archive", "--format=tar", "-o", tar, commit, *paths], timeout=300)
        if rc != 0:
            return None, f"git archive {commit[:12]} {' '.join(paths)}: " + tail(text)
        with open(tar, "rb") as f:
            rc, text, err = env.io.sh(host, PUT_COMMITTED % {"copy": _q(copy), "top": top, "commit": commit, "mark": COMMIT_MARK},
                                      timeout=300, input=f.read())
    finally:
        if os.path.exists(tar):
            os.unlink(tar)
    if rc != 0:
        what = " and ".join(p if "/" in p else p + "/" for p in paths)
        return None, f"can't put {commit[:12]}'s {what} on {host}: " + tail(text + err)
    return commit, None


def put_rescue(env, host, tree=None):
    """rescue/ of the copy's commit, in the copy (put_committed)."""
    return put_committed(env, host, "rescue", tree=tree)


def run_rescue(env, host, attempt):
    name = "rescue"
    e = layer_entry(env.layers, name)
    commit, why = put_rescue(env, host)
    if why:
        return harness(why)
    out = env.out_dir(name, attempt)
    cmd = (f"bash {_q(env.copy_path(host) + '/testvm/test2/gate/rescue-test.sh')} --out {_q(out)} "
           f"--ram {_q(env.ram_dir(name, attempt))}")
    tag = f"gate:{env.attempt_run(attempt)}:{name}"
    res = reserve_for(e, env.rows, "gate:" + name, host)
    rc, out, t, why = host_job(env, host, name, attempt, cmd, res, tag,
                               int(e.get("timeout_s", 3600)), ram=env.ram_dir(name, attempt))
    if rc is None:
        return _finish(harness(why), host, out, t, tag, res)
    f = env.io.fetch(host, out, ["steps.tsv", "info.txt", "job.log"] + [s + ".log" for s in RESCUE_STEPS])
    if rc != 0 or "steps.tsv" not in f:
        return _finish(harness(f"rescue-test.sh exit {rc}: " + tail(f.get("job.log"))), host, out, t, tag, res)
    info = parse_kv(f.get("info.txt"))
    o = rescue_outcome(parse_steps(f["steps.tsv"]), f, info)
    o.meta["rescue"] = {"rustc": info.get("rustc"), "msrv_rustc": info.get("msrv_rustc"), "commit": commit}
    return _finish(o, host, out, t, tag, res)


def rescue_proven(rows, src):
    """(the row, None) or (None, why): gate:rescue's PASS for SRC, a commit's keys.GitSource (SCOPE and
    COMMIT_SCOPE), whatever commit the layer ran at.  A row counts only if every file the layer is keyed
    on was as SRC has it (bko-rescue's sources and tests, what they read of holt/, the judge): where a
    commit made the layer due, an older PASS says nothing.  (Its other inputs, the toolchains, are the
    host's.)  The newest PASS, FAIL or FLAKY-FAIL of them decides, and a PASS counts only by the
    committed rule against SRC (copies.committed_ok), as img_round.py's proven() asks of an image."""
    from . import copies, keys
    of_commit = lambda inputs: {g: dict((inputs or {}).get(g) or {}) for g in ("harness", "judge")}  # noqa: E731
    try:
        want = of_commit(keys.resolve("gate:rescue", src, {}).inputs)
    except KeyError:
        return None, f"its {LAYERS_PATH} has no gate:rescue"
    missing = [n for vs in want.values() for n, v in vs.items() if v == "missing"]
    if missing:
        return None, "it has no " + ", ".join(missing)
    good, why = None, "gate:rescue has not run on that commit's files"
    for row in sorted((x for x in rows if x.get("cell") == "gate:rescue" and x.get("valid") is True
                       and x.get("kind") == "run"), key=lambda x: (str(x.get("t") or ""), str(x.get("id") or ""))):
        if of_commit(row.get("inputs")) != want:
            continue
        at = f"at {row.get('t')} on {row.get('host')} ({row.get('id')})"
        if row.get("verdict") in ("FAIL", "FLAKY-FAIL"):
            good, why = None, f"gate:rescue {row['verdict']} on that commit's files {at}"
        elif row.get("verdict") == "PASS":
            if copies.committed_ok(row, src.sha256):
                good = row
            elif good is None and "FAIL" not in why:
                why = f"its PASS {at} ran from an uncommitted copy, and doesn't count"
    return (good, None) if good else (None, why)


def fork_commits(env, names):
    """{fork: commit} the fork layers test: the backotter heads in BKO_GIT (the layers'
    git: inputs); rustic_core with rustic, which is built against it."""
    from . import bko_git
    git = getattr(env.ctx, "bko_git", None) or bko_git()
    heads = (getattr(env.ctx, "options", None) or {}).get("heads") or {}
    out = {}
    for n in sorted(set(names) | ({"rustic_core"} if "rustic" in names else set())):
        if heads.get(n):
            out[n] = heads[n]
            continue
        rc, text = env.io.local(["git", "-C", os.path.join(git, n), "rev-parse", "--verify", "-q", "backotter^{commit}"])
        if rc == 0 and re.match(r"^[0-9a-f]{40}$", text.strip()):
            out[n] = text.strip()
    return out


FRESH_SLACK_S = 600   # the hosts' clocks against the Mac's


def fork_results_info(local, name):
    """NAME's fetched info.txt (audit-host.sh's: name, date, seconds, ...), {} when there's none to read."""
    base = os.path.join(local, "fork-tests")
    try:
        dirs = sorted(os.listdir(base))
    except OSError:
        return {}
    for d in dirs:
        try:
            with open(os.path.join(base, d, "info.txt"), encoding="utf-8", errors="replace") as f:
                kv = parse_kv(f.read())
        except OSError:
            continue
        if kv.get("name") == name and kv.get("date"):
            return kv
    return {}


def fork_results_date(local, name):
    """The epoch of the date= line of NAME's fetched info.txt (audit-host.sh writes it when
    its job reaches NAME's spec), or None when there's none to read."""
    import datetime
    try:
        return datetime.datetime.strptime(fork_results_info(local, name).get("date", ""), "%Y-%m-%d %H:%M:%S %z").timestamp()
    except ValueError:
        return None


def run_forks(env, names, attempt, commits):
    """gate:fork:NAME for NAMES: fork-tests.sh --force on the Mac, one run per host (the
    hosts' jobs carry their own wear tags): {name: Outcome}.  A NAME.report is judged only
    when that host's fork-tests.sh finished (exit 0 or 1: every job of it completed) and its
    results date from this attempt: else HARNESS, whatever report there is.  waits_s is what the
    call took beyond NAME's own seconds: the wait in cmp-run.sh's line, and the host's other fork."""
    from . import bko_git
    out = {n: harness(f"no backotter branch of {n} in BKO_GIT") for n in names if n not in commits}
    names = [n for n in names if n in commits]
    if not names:
        return out
    run = env.attempt_run(attempt)
    local = os.path.join(env.mac_root, "runs", run, "audit")
    os.makedirs(local, exist_ok=True)
    groups = {}
    for n in names:
        groups.setdefault(env.host_for(f"gate:fork:{n}"), []).append(n)
    results, reserves, lock = {}, {}, threading.Lock()

    def one(host, ns):
        # fork-tests.sh's cmp-run.sh --reserve (audit-lib.sh's RESERVE): the layers' reserve for
        # HOST (a small host's host_reserve fits its ceiling), the largest of the host's layers.
        rs = [reserve_for(entry_or_empty(env.layers, f"fork:{n}"), env.rows, f"gate:fork:{n}", host) for n in ns]
        e = dict(os.environ, BKO_AUDIT_TAG=run, BKO_WEAR_TAG=f"gate:{run}:fork@{host}", BKO_AUDIT_LOCAL=local,
                 PYTHONDONTWRITEBYTECODE="1", BKO_GIT=getattr(env.ctx, "bko_git", None) or bko_git(),
                 RESERVE="%g %g" % (max(r[0] for r in rs), max(r[1] for r in rs)))
        hostopt = ["--restic-host", host] if ns == ["restic"] else ["--rustic-host", host]
        if "restic" in ns and len(ns) > 1:
            hostopt += ["--restic-host", host]
        argv = ["bash", os.path.join(env.checkout, "testvm", "audit", "fork-tests.sh"), "--force"] + hostopt + \
            [f"{n}={commits[n]}" for n in ns]
        env.log(f"fork-tests.sh {' '.join(argv[2:])} (job {run}-{host})")
        t0, start = time.time(), utc_now()
        # (with the wait in cmp-run.sh's line; the job has audit-lib.sh's JOB_LIMIT from its start)
        r = env.io.local(argv, cwd=os.path.join(env.checkout, "testvm", "audit"), env=e, timeout=4 * 3600)
        with lock:
            results[host] = (r[0], r[1], start, t0, int(time.time() - t0))
            reserves[host] = [float(x) for x in e["RESERVE"].split()]

    ths = [threading.Thread(target=one, args=(h, ns)) for h, ns in groups.items()]
    for th in ths:
        th.start()
    for th in ths:
        th.join()
    for host, ns in groups.items():
        rc, text, start, t0, wall = results.get(host, (None, "", None, time.time(), 0))
        may_run = False
        if rc not in (0, 1):    # no complete run: its job has ended only if the host says so
            L = f"backotter-work/bko-audit/logs/{run}-{host}"
            r2, ans, _ = env.io.sh(host, f"cd; if test -e {L}.exit; then echo over; elif test -e {L}.pid && "
                                         f"kill -0 \"$(cat {L}.pid)\" 2>/dev/null; then echo runs; else echo over; fi")
            may_run = not (r2 == 0 and ans.strip() == "over")
        for n in ns:
            if rc not in (0, 1):   # a job didn't complete: what's there may be an earlier run's (R13)
                ended = re.search(r"^.* was ended at its limit of .*$", text or "", re.M)     # (audit-lib.sh's wait_tag)
                o = harness(JobFailure(f"fork-tests.sh exit {rc} on {host}: " + (ended.group(0) if ended else tail(text)),
                                       still_running=may_run))
            else:
                try:
                    with open(os.path.join(local, "fork-tests", f"{n}.report"), encoding="utf-8",
                              errors="replace") as f:
                        report = f.read()
                except OSError:
                    report = None
                when = fork_results_date(local, n)
                if report is not None and when is not None and when < t0 - FRESH_SLACK_S:
                    o = harness(f"{n}'s results on {host} date from "
                                f"{time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(when))}, before this attempt")
                else:
                    o = fork_outcome(n, report, env.baseline, f"fork-tests.sh exit {rc}, no {n}.report: " + tail(text))
            o.wall_s, o.start = wall, start
            secs = fork_results_info(local, n).get("seconds", "") if rc in (0, 1) else ""
            o.waits_s = max(wall - int(secs), 0) if secs.isdigit() else 0
            o.logs = f"{host}:~/backotter-work/bko-audit/logs/{run}-{host}.log"
            o.wear = {f"gate:{run}:fork@{host}": None}
            o.meta["commits"] = {k: v for k, v in commits.items() if k == n or (n == "rustic" and k == "rustic_core")}
            o.extra["fork_tests_exit"] = rc
            if host in reserves:
                o.extra["reserve_gib"] = reserves[host]
            out[n] = o
        if may_run:     # its host jobs may still run and use them
            env.log(f"{host}: fork-tests.sh exit {rc} and its job may still run: "
                    f"~/backotter-work/bko-audit/bin-{run} is left for it")
            continue
        # The tools of this run's tag: fork-tests.sh copied them there (audit-lib.sh's RBIN).
        env.io.sh(host, f"rm -rf ~/backotter-work/bko-audit/bin-{shlex.quote(run)}")
    return out


def run_holt_root(env, host, attempt):
    name = "holt-root"
    e = layer_entry(env.layers, name)
    out = env.out_dir(name, attempt)
    cmd = (f"bash {_q(env.copy_path(host) + '/testvm/test2/gate/holt-root.sh')} --out {_q(out)} "
           f"--ram {_q(env.ram_dir(name, attempt))}")
    tag = f"gate:{env.attempt_run(attempt)}:{name}"
    res = reserve_for(e, env.rows, "gate:" + name, host)
    rc, out, t, why = host_job(env, host, name, attempt, cmd, res, tag,
                               int(e.get("timeout_s", 3600)), ram=env.ram_dir(name, attempt))
    if rc is None:
        return _finish(harness(why), host, out, t, tag, res)
    f = env.io.fetch(host, out, ["steps.tsv", "tests.tsv", "info.txt", "build.log", "job.log"])
    if rc != 0 or "steps.tsv" not in f:
        return _finish(harness(f"holt-root.sh exit {rc}: " + tail(f.get("job.log"))), host, out, t, tag, res)
    steps, info = parse_steps(f["steps.tsv"]), parse_kv(f.get("info.txt"))
    ran = [s for s in steps if s.startswith("run-")]
    f.update(env.io.fetch(host, out, [s + x for s in ran for x in (".log", ".err")]) if ran else {})
    if any(s + ".log" not in f for s in ran):
        return _finish(harness(f"can't read what holt-root.sh left on {host}"), host, out, t, tag, res)
    o = holt_root_outcome(steps, f, info)
    o.meta["holt"] = {k: info.get(k) for k in ("toolchain", "commit", "guest")}
    return _finish(o, host, out, t, tag, res)


def run_fork_script(env, host, attempt, commit, name="fork-root:restic"):
    fork, script, list_path, judge, toolchain, more = FORK_SCRIPTS[name]
    e = layer_entry(env.layers, name)
    if not commit:
        return harness(f"no {fork} commit (no backotter branch in BKO_GIT)")
    rc, _, _ = env.io.sh(host, f"test \"$(cat /bkoscratch/bko-audit/src/{fork}-{commit[:12]}/.bko-src 2>/dev/null)\""
                               f" = {commit}")
    if rc != 0:   # fork:FORK didn't run here: the tree as fork-tests.sh ships it
        from . import bko_git
        lib = os.path.join(env.checkout, "testvm", "audit", "audit-lib.sh")
        rc2, text = env.io.local(["bash", "-c", 'source "$1" && ship_src "$2" "$4" "$3"', "_", lib,
                                  f"m@{host}.local", commit, fork], cwd=os.path.dirname(lib),
                                 env=dict(os.environ, BKO_GIT=getattr(env.ctx, "bko_git", None) or bko_git()),
                                 timeout=900)
        if rc2 != 0:
            return harness(f"can't put {fork} {commit[:12]}'s tree on {host}: " + tail(text))
    out = env.out_dir(name, attempt)
    cmd = (f"bash {_q(env.copy_path(host) + '/testvm/test2/gate/' + script)} --commit {commit} --out {_q(out)} "
           f"--ram {_q(env.ram_dir(name, attempt))}")
    tag = f"gate:{env.attempt_run(attempt)}:{name}"
    res = reserve_for(e, env.rows, "gate:" + name, host)
    rc, out, t, why = host_job(env, host, name, attempt, cmd, res, tag,
                               int(e.get("timeout_s", 3600)), ram=env.ram_dir(name, attempt))
    if rc is None:
        return _finish(harness(why), host, out, t, tag, res)
    try:
        with open(os.path.join(env.checkout, list_path), encoding="utf-8") as f:
            listing = f.read()
    except OSError:
        listing = ""
    runs, _ = parse_root_list(listing)
    names = ["build.tsv", "run.tsv", "skips.tsv", "skips.none", "cleanup.txt", "info.txt", "job.log", *more]
    names += ["run-%s.log" % p.replace("/", "_") for p in sorted({p for p, _ in runs})]
    f = env.io.fetch(host, out, names)
    if rc != 0:
        return _finish(harness(f"{script} exit {rc}: " + tail(f.get("job.log"))), host, out, t, tag, res)
    o = judge(listing, f)
    o.meta["commits"] = {fork: commit}
    o.meta[toolchain] = parse_kv(f.get("info.txt")).get(toolchain)
    return _finish(o, host, out, t, tag, res)


def cargo_version(text):
    """The [package] version of a Cargo.toml's text."""
    pkg = False
    for line in (text or "").splitlines():
        s = line.strip()
        if s.startswith("["):
            pkg = s == "[package]"
            continue
        m = re.match(r'^version\s*=\s*"([^"]+)"', s)
        if pkg and m:
            return m.group(1)
    return None


def expected_versions(env, commits):
    """{OS/NAME: (version, core)}: what each binary must say, from the set's commit files
    (the facts) and the forks' version lines at those commits in BKO_GIT."""
    from . import bko_git
    git = getattr(env.ctx, "bko_git", None) or bko_git()
    cache = {}

    def show(repo, commit, path):
        k = (repo, commit, path)
        if k not in cache:
            rc, text = env.io.local(["git", "-C", os.path.join(git, repo), "show", f"{commit}:{path}"])
            cache[k] = text if rc == 0 else None
        return cache[k]

    out = {}
    for name, c in sorted((commits or {}).items()):
        if name.endswith("/restic-bko") and isinstance(c, str):
            m = re.search(r'Version\s*=\s*"([^"]+)"', show("restic", c, "internal/global/global.go") or "")
            if m:
                out[name] = (m.group(1), "")
        elif name.endswith("/rustic-bko"):
            c = c if isinstance(c, dict) else {"commit": c}
            v = cargo_version(show("rustic", c["commit"], "Cargo.toml")) if c.get("commit") else None
            core = cargo_version(show("rustic_core", c["rustic_core"], "crates/core/Cargo.toml")) \
                if c.get("rustic_core") else None
            if v:
                out[name] = (v, core or "")
    return out


def rescue_versions(env, commits):
    """{rescue/PLAT/bko-rescue: (version, "")}: what each of the host's rescue-bin binaries must say,
    rescue/Cargo.toml's [package] version at its COMMIT (facts.rescue_bin.commits) in the run's
    checkout; a platform whose COMMIT git can't show has none (version_unchecked: a SKIP
    with a note)."""
    out, cache = {}, {}
    for plat, c in sorted((commits or {}).items()):
        if not c:
            continue
        if c not in cache:
            rc, text = env.io.local(["git", "-C", env.checkout, "show", f"{c}:rescue/Cargo.toml"])
            cache[c] = cargo_version(text) if rc == 0 else None
        if cache[c]:
            out[f"rescue/{plat}/bko-rescue"] = (cache[c], "")
    return out


def holt_sums(text):
    """{PLAT: sha256} of sha256sum's lines of a holt-bin/CODE directory (bko-holt is linux's)."""
    out = {}
    for line in (text or "").splitlines():
        m = re.fullmatch(r"([0-9a-f]{64})  (?:([A-Za-z0-9_-]+)/)?bko-holt", line)
        if m:
            out[m.group(2) or "linux"] = m.group(1)
    return out


def run_bin(env, check, host, attempt):
    from . import keys
    name = f"bin:{check}"
    e = layer_entry(env.layers, name)
    out = env.out_dir(name, attempt)
    code = keys.holt_code(keys.TreeSource(env.checkout))
    holt = f"{env.host_root.rstrip('/')}/holt-bin/{code}"
    sf = (((env.facts.get(host) or {}).get("sets") or {}).get(env.set_name)) or {}
    commits = sf.get("commits") or {}
    # (bko-rescue's set on this host, RT9: a missing one is a SKIP.  Every image carries bko-rescue
    # since 2026-12-14, but this checks a host's set, not an image; a FAIL here would re-key the
    # gate:bin cells, the user's call.)
    rbf = (env.facts.get(host) or {}).get("rescue_bin") or {}
    rescue = rbf.get("path") or "~/backotter-work/rescue-bin"
    rexp = {}
    rc, _, err = env.io.sh(host, f"mkdir -p {_q(out)}")
    if rc != 0:
        return harness(f"can't make {out} on {host}: {err.strip()[-120:]}")
    extra_args = ""
    if check == "version":
        exp = expected_versions(env, commits)
        if not exp:
            return harness(f"no expected versions: the facts have no commits of {env.set_name} on {host}")
        rexp = rescue_versions(env, rbf.get("commits"))
        lines = "".join(f"{n}\t{v}\t{c}\n" for n, (v, c) in sorted({**exp, **rexp}.items()))
        rc, _, err = env.io.sh(host, f"cat > {_q(out + '/expect.tsv')}", input=lines.encode())
        if rc != 0:
            return harness(f"can't write {out}/expect.tsv on {host}: {err.strip()[-120:]}")
        extra_args = f" --expect {_q(out + '/expect.tsv')}"
        try:   # bko-holt's: holt/Cargo.toml's version (a harness input of this layer)
            with open(os.path.join(env.checkout, "holt", "Cargo.toml"), encoding="utf-8") as f:
                hv = cargo_version(f.read())
        except OSError:
            hv = None
        if hv:
            extra_args += f" --holt-version {shlex.quote(hv)}"
    holt_arg = ' ${h:+--holt "$h"}' if check in ("abi", "version") else ""
    # holt-bin/CODE isn't there until bko-holt is built: bincheck.sh then has no holt binaries;
    # nor is rescue-bin until a refresh or a promotion brings it: then no bko-rescue lines.
    # What of bko-holt was there, by its own bytes, before and after the check: a HoltTest2 beside
    # the gate may ship it meanwhile, and the row counts only for the build the check read (built_since).
    cmd = (f"sums() {{ [ -z \"$h\" ] || (cd \"$h\" && sha256sum bko-holt */bko-holt 2>/dev/null); }}; "
           f"cd {_q(env.copy_path(host))} && h={_q(holt)}; [ -d \"$h\" ] || h=; "
           f"sums > {_q(out + '/holt.before')}; "
           f"r={_q(rescue)}; [ -d \"$r\" ] || r=; "
           f"bash testvm/test2/gate/bincheck.sh {check} --set {_q(env.set_dir)}{holt_arg}"
           f' ${{r:+--rescue "$r"}}{extra_args}'
           f" > {_q(out + '/bincheck.out')} 2>&1; rc=$?; "
           f"sums > {_q(out + '/holt.after')}; echo $rc > {_q(out + '/.exit')}")
    t0 = time.time()
    env.io.sh(host, cmd, timeout=int(e.get("timeout_s", 600)))
    wall = int(time.time() - t0)
    f = env.io.fetch(host, out, ["bincheck.out", ".exit", "holt.before", "holt.after"])
    brc = int(f[".exit"].strip()) if f.get(".exit", "").strip().isdigit() else None
    if brc is None:
        o = harness(f"bincheck.sh {check} didn't run on {host}")
    else:
        o = bin_outcome(check, f.get("bincheck.out", ""), brc, env.baseline, sf.get("sums") or {}, commits)
        if check == "version":
            # An unchecked set binary (no line, or no expectation) fails, never a SKIP.
            version_unchecked(o, commits, exp, rescue=rbf.get("commits") or {}, rescue_exp=rexp)
    o.logs, o.wall_s = f"{host}:{out}", wall
    o.meta["bin"] = {"set": env.set_name, "commits": commits, "build_info": sf.get("build_info"), "holt_code": code}
    held = holt_sums(f.get("holt.before"))
    after = holt_sums(f.get("holt.after"))
    held = {p: s for p, s in held.items() if after.get(p) == s}
    if held:
        o.meta["bin"]["holt"] = held   # {PLAT: sha256} of the bko-holt binaries there all through the check
    if rbf.get("sums"):
        o.meta["bin"]["rescue"] = {"sums": rbf.get("sums"), "commits": rbf.get("commits")}
    return o


def loop_prefix(run, kind, attempt=1):
    """run-all.sh's RUN_PREFIX for a loop layer: bkog, the run id's time (HHMM) and its 4 hex
    digits, l or s, and the attempt after the first (bko + letters or digits)."""
    m = re.search(r"T(\d{4})-([0-9a-f]{4})$", run or "")
    mid = m.group(1) + m.group(2) if m else "%08x" % random.getrandbits(32)
    return f"bkog{mid}{kind[0]}" + ("" if attempt == 1 else str(attempt))


NO_OLD_BUILD = "no older"   # a loop's note: SPEC3 2's old half is SKIP (loop.sh's old_build)


def run_loop(env, kind, host, attempt):
    name = f"loop:{kind}"
    cell = f"gate:{name}@{host}"
    e = layer_entry(env.layers, name)
    out = env.out_dir(name, attempt)
    pfx = loop_prefix(env.run, kind, attempt)
    ev = {k: os.environ[k] for k in ("T2_LOOP_LINUX_FS", "T2_LOOP_SPARSE_FS", "IMG_GB", "BIG") if os.environ.get(k)}
    cmd = f"bash {_q(env.copy_path(host) + '/testvm/test2/gate/loop.sh')} {kind} --bin {_q(env.set_dir)} --out {_q(out)} --prefix {pfx}"
    d, mem = reserve_for(e, env.rows, cell)
    if kind == "sparse" and os.environ.get("IMG_GB") and d == float(base_reserve(e, cell)[0]):
        d = float(os.environ["IMG_GB"]) + 4   # contract 2.1: IMG_GB + 4 until a peak is logged
    tag = f"gate:{env.attempt_run(attempt)}:{name}@{host}"
    rc, out, t, why = host_job(env, host, name, attempt, cmd, (d, mem), tag, int(e.get("timeout_s", 6 * 3600)),
                               extra_env=ev)   # its RAM names are PFX-*, without the run id run.py's leftovers need
    if rc is None:
        o = harness(why)
    else:
        f = env.io.fetch(host, out, ["log/summary.json", "info.txt", "run-all.out", "job.log"])
        summary = None
        if f.get("log/summary.json"):
            try:
                summary = json.loads(f["log/summary.json"])
            except ValueError:
                summary = None
        info = parse_kv(f.get("info.txt"))
        o = loop_outcome(summary, rc, info, f.get("run-all.out") or f.get("job.log", ""))
        # each tool's build under test, and the old one its snapshots were compared with (SHA256 PATH)
        new, old = ({t: info.get(f"{w}_{t}") for t in ("restic", "rustic")} for w in ("new", "old"))
        o.meta["loop"] = {"set": env.set_name, "new": new, "old": old, "linux_fs": info.get("linux_fs"),
                          "sparse_fs": info.get("sparse_fs")}
        none = [f"{t}-bko" for t, b in old.items() if (b or "").startswith("none")]
        if none:
            o.note = f"{NO_OLD_BUILD} {', '.join(none)} on {host}: snapshot identity SKIP"
    cutdown = {k: v for k, v in ev.items() if k in ("T2_LOOP_LINUX_FS", "T2_LOOP_SPARSE_FS")}
    if cutdown:   # not the cell's whole check: its row can't make the cell current
        o.invalid = "a cut-down run (" + ", ".join(f"{k}={v}" for k, v in sorted(cutdown.items())) + \
            "): not the layer's whole check"
        o.meta.setdefault("loop", {}).update({"linux_fs": ev.get("T2_LOOP_LINUX_FS") or "default",
                                              "sparse_fs": ev.get("T2_LOOP_SPARSE_FS") or "default"})
    o.extra.setdefault("peaks", {})["reserved_gib"] = d
    o.extra["prefix"] = pfx
    return _finish(o, host, out, t, tag, (d, mem))


EARLY = "early.json"   # gate:selftest's attempt 1, run beside a composite's children (early_selftest)
TESTS = "tests.jsonl"  # its unit tests, a line per file (T2_SELFTEST_TESTS: t2's UNIT_RUNNER)
# t2 self-test's limit (s): it ends one that hangs, and is no verdict on a slow machine.  1800 was: over
# that on Bigfoot (2026-12-22, two FAILs), 2963 s on a Mac at load 40 with 4 jobs (2026-12-24).
# Past it, its output so far is kept, and says what still ran (t2's unit_tests, hostjob.HostIO.local).
SELFTEST_S = 5400


def selftest_results(checkout, d, io):
    """{suite: (rc, output)}: t2 self-test and drive.py --self-test from CHECKOUT, with roots
    of their own under D (removed after: never this run's, never the defaults), and D's TESTS."""
    import shutil
    import tempfile
    os.makedirs(d, exist_ok=True)
    roots = tempfile.mkdtemp(prefix="roots-", dir=d)
    e = dict(os.environ, PYTHONDONTWRITEBYTECODE="1", T2_MAC_ROOT=os.path.join(roots, "mac"),
             T2_HOST_ROOT=os.path.join(roots, "host"), T2_COPY_ROOT=os.path.join(roots, "copy"),
             T2_SELFTEST_TESTS=os.path.join(d, TESTS))
    open(e["T2_SELFTEST_TESTS"], "w").close()
    e.pop("T2_LEDGER", None)
    res = {}
    t2 = os.path.join(checkout, "testvm", "test2", "t2")
    t0 = time.monotonic()       # (HostIO.local's limit goes by this clock, which stands still in a Mac's sleep)
    res["t2-self-test"] = (io.local([sys.executable, "-B", t2, "self-test"], cwd=checkout, env=e, timeout=SELFTEST_S)
                           if os.path.exists(t2) else (None, "no testvm/test2/t2"))
    if res["t2-self-test"][0] == 124:       # what it hadn't done, on the line that says it timed out (HostIO.local's first)
        limit = time.time() - (time.monotonic() - t0 - SELFTEST_S)      # its TERM came then or just after, never before
        with open(e["T2_SELFTEST_TESTS"], encoding="utf-8", errors="replace") as f:
            timed_out, _, text = res["t2-self-test"][1].partition("\n")
            res["t2-self-test"] = (124, f"{timed_out}; {selftest_judge.cut_off(f.read(), limit)}\n{text}")
    drive = os.path.join(checkout, "testvm", "stictest1", "drive.py")
    res["drive-self-test"] = io.local([sys.executable, "-B", drive, "--self-test"], cwd=checkout, env=e, timeout=600)
    shutil.rmtree(roots, ignore_errors=True)
    return res


def early_selftest(checkout, run, mac_root=None, log=None, cancelled=None, io=None):
    """gate:selftest's attempt 1 ahead of its run RUN (a composite's gate child, t2g-S), beside
    the composite's other children: RUN's Mac tree made now (MAC_ROOT/runs/RUN/mac-tree.json,
    which run.make_mac_tree adopts when RUN starts: it is the run's own, unchanged), both
    self-tests run from it under the layer's lock (R21), and their results in
    MAC_ROOT/runs/RUN/gate/selftest/early.json for run_selftest.  Nothing is kept when
    CANCELLED() says so after (a Ctrl-C, a run-wide stop: the gate child won't run, or not
    with these).  The doc kept, or None.  copies.CopyError when the tree can't be made."""
    from types import SimpleNamespace
    from . import copies
    from . import run as runmod
    say = log or _stderr
    rd = runmod.run_dir(run, mac_root)
    rec = os.path.join(rd, "mac-tree.json")
    info = runmod.read_json(rec)
    if not (info and copies.tree_info_ok(info)):
        info = copies.make_tree(checkout, os.path.join(runmod.trees_dir(mac_root), run), log=say)
        runmod.write_json(rec, info)
    d = os.path.join(rd, "gate", "selftest")
    lk = SimpleNamespace(mac_root=mac_root or runmod.default_mac_root(), run=run, log=lambda t: say("gate: " + t))
    with LayerLock(lk, "gate:selftest"):
        start, t0 = utc_now(), time.time()
        res = selftest_results(info["path"], d, io or HostIO())
        if cancelled is not None and cancelled():
            say("gate: gate:selftest beside the children: not kept (the run stopped)")
            return None
        doc = {"run": run, "tree": info["path"], "digest": info.get("digest"), "start": start,
               "wall_s": int(time.time() - t0), "res": {k: [rc, text] for k, (rc, text) in res.items()}}
        runmod.write_json(os.path.join(d, EARLY), doc)
    say(f"gate: gate:selftest ran beside the children ({doc['wall_s']} s): {run} takes it")
    return doc


def early_result(env, d):
    """early_selftest's doc in D, when it ran for this run from this run's own Mac tree (its
    path and digest), else None (said when there was one)."""
    from . import run as runmod
    doc = runmod.read_json(os.path.join(d, EARLY))
    if not isinstance(doc, dict):
        return None
    t = env.mac_tree or {}
    if doc.get("run") == env.run and t.get("digest") and doc.get("digest") == t.get("digest") \
            and doc.get("tree") == t.get("path") and isinstance(doc.get("res"), dict):
        return doc
    env.log(f"gate:selftest: the run beside the children was of another tree ({cut(doc.get('tree'), 120)}): run again")
    return None


def run_selftest(env, attempt):
    t0 = time.time()
    d = os.path.join(env.mac_root, "runs", env.attempt_run(attempt), "gate", "selftest")
    os.makedirs(d, exist_ok=True)
    early = early_result(env, d) if attempt == 1 else None
    if early:
        res = {k: tuple(v) for k, v in early["res"].items()}
        env.log(f"gate:selftest: attempt 1 ran beside the children from {early.get('start')} ({early.get('wall_s')} s)")
    else:
        res = selftest_results(env.checkout, d, env.io)
    try:
        with open(os.path.join(d, TESTS), encoding="utf-8", errors="replace") as f:
            tests = selftest_judge.records(f.read())
    except OSError:
        tests = []
    o = selftest_judge.tell(selftest_outcome(res), res, tests)
    o.meta["controller"] = selftest_judge.controller()
    o.wall_s = int(early["wall_s"]) if early else int(time.time() - t0)
    if early and early.get("start"):
        o.start = early["start"]
    o.logs = "mac:" + d
    try:
        for k, (rc, text) in res.items():
            with open(os.path.join(d, k + ".log"), "w", encoding="utf-8") as f:
                f.write(f"exit {rc}\n{text or ''}")
    except OSError:
        pass
    return o


# --- measuring and rows --------------------------------------------------------------------

def measure_opts(env, cell, commits=None):
    o = {"set": env.set_name}
    if env.set.get("pending"):
        o["pending"] = env.set["pending"]
    if split_cell(cell)[0].startswith("fork") and commits:
        o["gitrepos"] = dict(commits)   # the commits tested: the hosts have no BKO_GIT
    return o


def _host_env(env):
    e = {"T2_HOST_ROOT": env.host_root, "T2_COPY_ROOT": env.copy_root, "PYTHONDONTWRITEBYTECODE": "1"}
    if os.environ.get("T2_LEDGER"):
        e["T2_LEDGER"] = os.environ["T2_LEDGER"]
    return e


def measure(env, host, cell, opts):
    """keys.measure() of CELL as run: on HOST from the run's copy with that host's facts
    (on the Mac, for mac, from the run's Mac tree, else the checkout).  {"error"} when it can't."""
    from . import keys
    try:
        specs = keys.Specs(keys.TreeSource(env.checkout))
        if host == "mac":
            return keys.measure(cell, keys.TreeSource(env.checkout), {"host": "mac"}, specs, opts)
        data = {"test2": env.copy_path(host).rstrip("/") + "/testvm/test2", "measure": [cell], "opts": opts,
                "want": keys.wants(specs, ("gate",), sets=[env.set_name]), "env": _host_env(env)}
        r = env.io.script(host, HOST_SCRIPT, data, timeout=180)
        return (r.get("measure") or {}).get(cell) or {"error": "no measure"}
    except Exception as e:   # noqa: BLE001 - an unmeasured row is invalid, never a crash
        return {"error": f"{type(e).__name__}: {e}"}


def built_since(cell, o, m, planned_key, holt_bins):
    """["bin/PLAT/bko-holt"] of the bko-holt binaries of the tested code that weren't on the
    host when CELL was planned (HOLT_BINS: its facts' then) and that O's check checked: a
    HoltTest2 beside the gate builds that code and ships it to every host.  Only when they are
    all that M's key differs from PLANNED_KEY by (with them absent it is PLANNED_KEY exactly),
    else [].  One that came during or after the check (its line a SKIP, or none; or its bytes
    not there all through the check: run_bin's meta) isn't what O tested, nor is another build
    of it than the one M's key names."""
    from . import keys
    if planned_key is None or not (m or {}).get("key") or m["key"] == planned_key:
        return []
    tested = o.meta.get("bin") or {}
    code, held = tested.get("holt_code"), tested.get("holt") or {}
    then = ((holt_bins or {}).get(code) or {}).get("sums") or {}
    names = []
    for n, v in sorted(((m.get("inputs") or {}).get("bin") or {}).items()):
        plat, _, b = n.rpartition("/")
        need = "holt/bko-holt" if plat == "linux" else f"holt/{plat}/bko-holt"   # bincheck.sh's names
        if b == "bko-holt" and held.get(plat) and v == "sha256:" + held[plat] and not then.get(plat) \
                and o.needs.get(need) in ("PASS", "FAIL"):
            names.append("bin/" + n)
    return names if names and keys.key_absent(cell, m["inputs"], names) == planned_key else []


def make_row(env, cell, attempt, o, m, start, rule, reasons, planned_key, rerun_of=None, made=()):
    """One attempt's row (contract 1.2) less host, commit, committed, dirty and copy,
    which HostCtx.row() fills on the host (append_rows() on the Mac).  MADE: built_since()'s
    inputs, absent when planned; the key may differ from the planned one by them alone."""
    err, unknown = (m or {}).get("error"), (m or {}).get("unknown") or []
    as_planned = planned_key is None or (m or {}).get("key") == planned_key or bool(made)
    valid = not err and not unknown and as_planned and not o.invalid
    notes = []
    if o.invalid:
        notes.append(o.invalid)
    if err:
        notes.append(f"inputs not measured: {err}")
    elif not as_planned:
        notes.append("its inputs as run differ from the plan's")
    elif made:
        notes.append("built since the plan, absent then: " + ", ".join(n.partition("/")[2] for n in made)
                     + " (the planned key is this one with them absent)")
    if unknown:
        notes.append("not measured: " + ", ".join(unknown[:5]))
    if o.note:
        notes.append(o.note)
    extra = dict(o.extra)
    if made:
        extra["made"] = list(made)   # (ledger.validate)
    if rerun_of:
        extra["rerun_of"] = rerun_of
    return {
        "origin": f"gate:{env.run}:{cell}:{attempt}", "family": "gate", "cell": cell, "kind": "run",
        "run": env.run, "word": cut(env.word or "GateTest2"), "rule": rule, "reasons": [cut(r) for r in reasons][:20],
        "attempt": attempt, "start": start, "inputs": (m or {}).get("inputs") or {}, "spec": (m or {}).get("spec"),
        "planned_key": planned_key, "valid": bool(valid), "verdict": o.verdict,
        "class": {"PASS": "pass", "FAIL": "fail", "FLAKY-FAIL": "fail", "HARNESS": "harness", "LOST": "lost"}[o.verdict],
        "needs": o.needs, "counts": counts_of(o.needs), "fails": o.fails, "gm": 0.0, "wall_s": int(o.wall_s),
        "waits_s": int(o.waits_s), "wear": dict(o.wear), "ram_peak_kib": o.ram_peak_kib, "seed": None,
        "logs": o.logs, "meta": dict(o.meta, set=env.set_name, run_family=env.family), "extra": extra, "via": None,
        "note": cut("; ".join(notes), 1000) if notes else None,
    }


def append_row(env, host, row):
    """Write ROW on HOST through the copy's t2lib (complete, scrub, validate, append), or
    on the Mac into mac.jsonl.  (id, appended) or ("error", why)."""
    if host == "mac":
        from . import ledger, mac_ledger_file
        try:
            common = env.mac_fields()
        except Exception as e:   # noqa: BLE001
            common = {"commit": None, "committed": False, "dirty": None, "copy": "unknown"}
            env.log(f"mac: no copy preview: {e}")
        try:
            r = ledger.complete(dict(common, **row), host="mac")
            ledger.check(r)
            return tuple(ledger.append(mac_ledger_file(), [r])[0])
        except Exception as e:   # noqa: BLE001
            return ("error", f"{type(e).__name__}: {e}")
    data = {"test2": env.copy_path(host).rstrip("/") + "/testvm/test2", "append": [row], "env": _host_env(env)}
    try:
        r = env.io.script(host, HOST_SCRIPT, data, timeout=120)
        ids = r.get("ids") or [["error", "no id"]]
        return tuple(ids[0])
    except (RuntimeError, ValueError) as e:
        return ("error", str(e))


# --- one layer, with its rerun -------------------------------------------------------------

def told(note, extra):
    """What the report's line says first of a result, from its row's NOTE and EXTRA: that gate:holt's
    ignored and skipped tests aren't its last PASS's (gate_judge_holt's .say), then a note that names
    an unaccepted plan diff (R23), no older build to compare with, or a self-test's unusual skips."""
    first = ("plan diff not yet accepted", "unproven golden plans", NO_OLD_BUILD, selftest_judge.UNUSUAL)
    return [x for x in ((extra or {}).get("say"), note if (note or "").startswith(first) else None) if x]


def run_one(env, cell, attempt_fn):
    """CELL's attempts (ATTEMPT_FN(n) -> Outcome; a second on FAIL or HARNESS), each
    measured and written.  Its RunResult cell entry."""
    host = env.host_for(cell)
    pc = env.plan_cell(cell)
    rule = getattr(pc, "rule", None) or "fresh:names"
    reasons = list(getattr(pc, "reasons", None) or ([] if pc is not None else [f"run by {env.word}"]))
    planned = None
    if pc is not None:
        planned = (getattr(pc, "keys", None) or {}).get(host) or getattr(pc, "key", None)
    ids, first, first_fails, prev, o = [], None, [], None, None
    lost, row, host_lost = 0, None, None
    for a in (1, 2):
        start = utc_now()
        env.log(f"{cell} on {host}: attempt {a}")
        host_look(env, host)   # (the host rule's boot id before the job: a reboot under it then holds the host)
        try:
            o = attempt_fn(a)
        except Exception as ex:   # noqa: BLE001 - the layer's code failing is a harness result
            o = harness(f"{type(ex).__name__}: {ex}")
        start = o.start or start   # the fork layers ran before run_one: their own start
        if getattr(o, "say", None):
            o.extra["say"] = o.say     # (told: a run that takes this row says it too)
        if a == 2 and first == "FAIL" and o.verdict == "PASS":
            o.verdict, o.fails = "FLAKY-FAIL", first_fails
            o.note = cut("passed on the rerun after a FAIL: flaky" + (f"; {o.note}" if o.note else ""), 1000)
        m = measure(env, host, cell, measure_opts(env, cell, o.meta.get("commits")))
        made = built_since(cell, o, m, planned, (env.facts.get(host) or {}).get("holt_bins"))
        row = make_row(env, cell, a, o, m, start, rule if a == 1 else "rerun",
                       reasons if a == 1 else ([f"attempt 1: {first}"] + reasons)[:20], planned, prev, made)
        rid = append_row(env, host, row)
        if rid and rid[0] == "error":
            env.log(f"{cell}: its row wasn't written: {rid[1]}")
            ids.append(f"unwritten ({cut(rid[1], 80)})")
            prev = None
            lost += 1
        else:
            ids.append(rid[0])
            prev = rid[0]
        env.log(f"{cell} on {host}: attempt {a} {o.verdict}" + (f": {o.fails[0]}" if o.fails else ""))
        if a == 1:
            first, first_fails = o.verdict, list(o.fails or [])
        # its host went away under it (the host rule, run.HostWatch): host-lost; a slow layer's
        # starts no stop, and attempt 2 waits for the host to be back (and settled)
        host_lost = layer_host_lost(env, cell, host, start, o) if o.verdict == "HARNESS" else None
        if o.verdict not in ("FAIL", "HARNESS"):
            break
        stops = getattr(env.rs, "stops", None) if env.rs is not None else None
        rb = getattr(stops, "rebooted", None)
        if host_lost and a == 1:
            # first back (a host still powered off when host_job gave up can't show its reboot
            # yet), then whether attempt 1's job may still run there
            env.log(f"{cell}: host lost on {host} ({host_lost}): attempt 2 once it is back")
            ws = getattr(getattr(stops, "watch", None), "max_s", 7200)
            if not wait_back(stops, host, lambda h: host_seen(env.io, h), env.io.sleep, ws, env.log,
                             cancelled=lambda: tripped(env.rs)):
                env.log(f"{cell}: no rerun: {host} isn't back")
                break
        if o.still_running and not (host_lost and rb is not None and rb(host, start)):
            # its job may still run on the host: never a second beside it (one that rebooted since: none does)
            env.log(f"{cell}: no rerun: attempt {a}'s job may still run")
            break
    name, _ = split_cell(cell)
    reasons = told(o.note, o.extra) + reasons
    cls = {"PASS": "pass", "FLAKY-FAIL": "fail", "FAIL": "fail", "HARNESS": "harness"}.get(o.verdict, "lost")
    if lost:   # the ledger doesn't hold what this entry says: the cell stays due, and the run says so
        cls = "lost"
    valid = bool((row or {}).get("valid"))
    if not valid and row is not None:   # the report says it: a PASS nothing measured is no PASS
        reasons = [cut(f"row invalid: {row.get('note') or 'not measured'}", 160)] + reasons
    return {"cell": cell, "outcome": "ran", "rule": rule, "reasons": reasons, "rows": ids, "verdict": o.verdict,
            "class": cls, "unwritten": lost, "valid": valid,
            "gm": 0.0, "wall_s": o.wall_s, "gb": None, "host": host, "needs": o.needs, "fails": o.fails,
            "note": o.note, "part": "slow" if entry_or_empty(env.layers, name).get("part") == "slow" else "fast",
            "plan_diff": o.extra.get("plan_diff") if name == "holt" else None, "host_lost": host_lost}


def host_look(env, host):
    """A look at HOST (hostjob.host_seen) fed to the host rule, as the other families' polls do:
    the gate's own looks, so a standalone gate's rule knows the host's boot before each job."""
    stops = getattr(env.rs, "stops", None) if env.rs is not None else None
    if stops is None or not host or host in ("mac", "local") or getattr(stops, "feed_seen", None) is None:
        return
    try:
        hostjob_feed_seen(stops, host, host_seen(env.io, host))
    except Exception:   # noqa: BLE001 - a look that fails stops nothing
        pass


def layer_host_lost(env, cell, host, start, o):
    """Why CELL's HARNESS outcome O (its job from START, on HOST) is its host's going away
    (hostjob.host_lost: the host rule, a look at the host first when it knows of nothing), or None."""
    stops = getattr(env.rs, "stops", None) if env.rs is not None else None
    if stops is None or not host or host in ("mac", "local"):
        return None
    why = host_lost(stops, host, start, utc_now(), seen=lambda h: host_seen(env.io, h),
                    text=" ".join([str(x) for x in (o.fails or [])] + [str(o.note or "")]))
    if why:
        add = getattr(stops, "add_host_lost", None)
        if add is not None:
            try:
                add(f"{cell} HARNESS on {host}: host lost ({why}): no stop rule counts it")
            except Exception:   # noqa: BLE001 - only the report's note
                pass
    return why


class LayerLock:
    """MAC_ROOT/runs/.lock-gate-LAYER for as long as a layer runs (R21): a second run of
    the same layer waits for the first."""

    def __init__(self, env, cell):
        self.env, self.cell = env, cell
        d = os.path.join(env.mac_root, "runs")
        os.makedirs(d, exist_ok=True)
        self.path = os.path.join(d, ".lock-gate-" + layer_dir(cell[5:]))
        self.fd = None
        self.waited_from = None   # utc_now() when it found the lock held: another run had it

    def __enter__(self):
        self.fd = os.open(self.path, os.O_RDWR | os.O_CREAT, 0o644)
        said = False
        while True:
            try:
                fcntl.flock(self.fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except OSError:
                if not said:
                    try:
                        holder = os.pread(self.fd, 4096, 0).decode("utf-8", "replace").strip()
                    except OSError:
                        holder = "?"
                    self.env.log(f"{self.cell} is running in another run ({holder or '?'}): waiting for it")
                    said = True
                    self.waited_from = utc_now()
                time.sleep(LOCK_POLL_S)
        os.ftruncate(self.fd, 0)
        os.pwrite(self.fd, f"run {self.env.run}, pid {os.getpid()}, started {utc_now()}\n".encode(), 0)
        return self

    def __exit__(self, *a):
        try:
            os.ftruncate(self.fd, 0)
            fcntl.flock(self.fd, fcntl.LOCK_UN)
        finally:
            os.close(self.fd)


# --- the parts --------------------------------------------------------------------------------

def cells_of(env, names):
    """Gate cells for NAMES (cells or layer names).  A per-host layer's name gives a cell
    for each host with facts, or, with a plan, each one the plan has due."""
    out = []
    hosts = [h for h in env.hosts if h in env.facts] or list(env.hosts)
    for n in names:
        name, h = split_cell(n)
        if h or not per_host(entry_or_empty(env.layers, name)):
            c = f"gate:{name}" + (f"@{h}" if h else "")
            if c not in out:
                out.append(c)
            continue
        cs = [f"gate:{name}@{x}" for x in hosts]
        if env.plan is not None:
            due = [c for c in cs if getattr(env.plan_cell(c), "status", None) == "due"]
            cs = due or cs
        out += [c for c in cs if c not in out]
    return out


def gate_plan(ctx):
    """The GateTest2 plan for the calling run's set (SticTest2: its round) when run_layers
    gets none: the cells' rules, reasons and planned keys.  None when it can't be made."""
    try:
        import copy
        from . import plan as planmod, words
        rs = getattr(ctx, "run", None)
        s = getattr(getattr(rs, "plan", None), "set", None) or {}
        rnd = s.get("round") if isinstance(s, dict) else None
        fresh = bool((getattr(ctx, "options", None) or {}).get("gate_fresh"))   # a sweep's children: every layer
        w = words.Word("gate", ("GateTest2All" if fresh else "GateTest2") + (f" {rnd}" if rnd else ""))
        w.round = rnd
        if fresh:
            w.all = w.sweep = True
        c = copy.copy(ctx)   # the caller's --universe names its own family's cells
        c.options = {k: v for k, v in (getattr(ctx, "options", None) or {}).items() if k != "universe"}
        gate_plan.error = None
        return planmod.make(w, c)
    except Exception as e:   # noqa: BLE001 - the rows then have no planned key
        gate_plan.error = f"{type(e).__name__}: {e}"   # (stic.py's gate_step names it)
        return None


def slow_size(env, c):
    """Slow cell C's --reserve (reserve_for's D, M); 0, 0 for a layer with none."""
    try:
        d, m = reserve_for(entry_or_empty(env.layers, split_cell(c)[0]), env.rows, c)
        return float(d), float(m)
    except Exception:   # noqa: BLE001 - a layer with no reserve sorts last
        return 0.0, 0.0


def slow_order(env, cells):
    """The slow CELLS in the order their jobs go into cmp-run.sh's line: the largest --reserve
    first (its D, then M), so the biggest takes the room while it is free and the
    smaller ones fit beside it or wait less; then by cell."""
    return sorted(cells, key=lambda c: (tuple(-x for x in slow_size(env, c)), c))


def followers(env, order):
    """{cell: the cell it starts after} among the slow cells ORDER (slow_order's): one whose --reserve
    doesn't fit its host's ceiling beside the one before it there (on the small hosts loop:sparse beside
    loop:linux) waits for that one's end here, in no line: in cmp-run.sh's it would be passed for
    BACKFILL_MAX (30 min) and then hold the host for itself."""
    from . import facts as factsmod
    out, on = {}, {}
    for c in order:
        host = env.host_for(c)
        ceil = factsmod.ceiling(env.facts.get(host))
        d, m = slow_size(env, c)
        if host in on and ceil is not None:
            before, d0, m0 = on[host]
            if d0 + d > ceil[0] + 1e-9 or d0 + m0 + d + m > sum(ceil) + 1e-9:   # (D is memory too: cmp-run.sh)
                out[c] = before
        on[host] = (c, d, m)
    return out


def run_layers(ctx, names, part=None, plan=None, env=None, io=None, log=None, on_submitted=None):
    """Run the gate layers NAMES (fast: one after another; slow: all at once, their jobs put
    into cmp-run.sh's line largest first, slow_order: each next one once the one before is in
    the line, or after SUBMIT_WAIT_S; but one that doesn't fit beside it on its host after its
    end, followers).
    {"cells": [entry], "rows": [id], "stops": [text], "stop": None|stop-family|stop-starts,
    "ok": bool, "go": bool, "exit": 0|1}: ok, every layer passed and ran; go, nothing in them
    stops the rest (a slow layer whose host went away under it, host-lost, didn't pass but stops
    nothing: SticTest2 goes on beside it).  Once a run-wide stop rule (RunGuards) has fired, no further layer
    starts: its entry is outcome not-started, with no row.  ON_SUBMITTED(HOST, NAME): called once a
    layer, as its host job is in cmp-run.sh's line (or couldn't start), hostjob.host_job's; at
    once for a follower, whose place comes later, and for a layer whose PASS is another run's."""
    if env is None:
        if plan is None:
            plan = gate_plan(ctx)
        env = RunEnv(ctx, plan, io=io, log=log)
    cells = cells_of(env, names)
    if part is None:
        part = "slow" if cells and all(entry_or_empty(env.layers, split_cell(c)[0]).get("part") == "slow"
                                       for c in cells) else "fast"
    results = []

    def guarded(fn, c):
        """FN()'s entry for C, or C's not-started entry once a run-wide stop rule has fired."""
        return not_started(env, c) if tripped(env.rs) else fn()

    if part == "slow":
        res, lock, told = {}, threading.Lock(), set()
        put = {c: threading.Event() for c in cells}
        ended = {c: threading.Event() for c in cells}
        by_job = {(env.host_for(c), split_cell(c)[0]): c for c in cells}
        order = slow_order(env, cells)
        after = followers(env, order)

        def submitted(host, name):
            c = by_job.get((host, name))
            if c is not None:
                put[c].set()
            with lock:   # (once a layer: a follower's was said as it began to wait, an attempt 2 is no news)
                news = (host, name) not in told
                told.add((host, name))
            if news and on_submitted is not None:
                on_submitted(host, name)
        env.on_submitted = submitted

        def one(c):
            try:
                if c in after:
                    env.log(f"{c} starts once {after[c]} has ended: {env.host_for(c)} has no room for both")
                    submitted(env.host_for(c), split_cell(c)[0])
                    ended[after[c]].wait()
                r = guarded(lambda: locked(env, c, lambda: run_cell(env, c)), c)
                if r.get("outcome") == "adopted":   # (no job of its own to wait for)
                    submitted(env.host_for(c), split_cell(c)[0])
            finally:
                put[c].set()   # (it ended, or didn't start: the next one goes)
                ended[c].set()
            with lock:
                res[c] = r

        ths = []
        for c in order:
            th = threading.Thread(target=one, args=(c,))
            th.start()
            ths.append(th)
            put[c].wait(SUBMIT_WAIT_S)
        for th in ths:
            th.join()
        results = [res[c] for c in cells]
    else:
        order = {n: i for i, n in enumerate(FAST_ORDER)}
        cells.sort(key=lambda c: order.get(split_cell(c)[0], len(order)))
        forks = [c for c in cells if split_cell(c)[0].startswith("fork:")]
        done, commits = {}, {}
        for c in cells:
            name = split_cell(c)[0]
            if name.startswith("fork:"):
                if not done:
                    if tripped(env.rs):
                        done = {x: not_started(env, x) for x in forks}
                    else:
                        commits = fork_commits(env, [split_cell(x)[0][5:] for x in forks])
                        done = run_fork_cells(env, forks, commits)
                results.append(done[c])
                continue
            if name in FORK_SCRIPTS and FORK_SCRIPTS[name][0] not in commits:
                commits.update(fork_commits(env, [FORK_SCRIPTS[name][0]]))
            results.append(guarded(lambda c=c: locked(env, c, lambda c=c: run_cell(env, c, commits)), c))
    # (a slow layer whose host went away under it, host-lost, starts no stop: the guests beside it
    # aren't its; it still didn't pass.  A fast one still keeps its family's guests from starting)
    stops = [f"{'stop-family' if part == 'fast' else 'stop-starts'}: {part} gate {r['cell']} {r['verdict']}"
             for r in results if r["verdict"] in NOT_PASSED and not (part == "slow" and r.get("host_lost"))]
    unpassed = any(r["verdict"] in NOT_PASSED for r in results)
    lost = any(r.get("class") == "lost" for r in results)
    unran = any(r.get("outcome") == "not-started" for r in results)   # a gate that didn't run didn't pass
    return {"cells": results, "rows": [i for r in results for i in r["rows"]], "stops": stops,
            "stop": (("stop-family" if part == "fast" else "stop-starts") if stops else None),
            "ok": not stops and not unran and not unpassed, "go": not stops and not unran,
            "exit": 1 if stops or lost or unran or unpassed else 0}


def not_started(env, cell):
    """The entry of a layer a run-wide stop rule kept from starting: no row, no verdict."""
    pc = env.plan_cell(cell)
    return {"cell": cell, "outcome": "not-started", "rule": getattr(pc, "rule", None), "reasons": ["a run-wide stop rule fired first"],
            "rows": [], "verdict": None, "class": None, "gm": 0.0, "wall_s": 0, "gb": None, "host": None, "needs": {},
            "fails": [], "note": None, "part": entry_or_empty(env.layers, split_cell(cell)[0]).get("part") or "fast",
            "plan_diff": None}


# Another run's PASS, taken as a layer starts.
ADOPT_ENV = "T2_GATE_ADOPT"
OWN_ONLY = ("failed", "new", "pass-uncommitted")   # what only a PASS of the cell's own host answers


def adopt_enabled():
    """T2_GATE_ADOPT=0: every due layer runs, whatever another run has passed since the plan."""
    return os.environ.get(ADOPT_ENV) != "0"


def taken_from(env, cell):
    """(KEY, HOSTS): a PASS another run gets after this run's plan was made may stand for CELL when it
    is at KEY (a class_key: CELL's as planned) and ran on one of HOSTS, CELL's own host or, for a
    layer one host of a class runs, any of the class (class_hosts; its own alone for a rule in
    OWN_ONLY).  (None, ()): CELL runs whatever passed (a fresh word's, no plan, T2_GATE_ADOPT=0;
    a self-test whose attempt 1 ran beside the composite's children: its result is this run's)."""
    name, at = split_cell(cell)
    pc = env.plan_cell(cell)
    rule = getattr(pc, "rule", None) or ""
    if not adopt_enabled() or not (rule in OWN_ONLY or rule.startswith("changed:")) \
            or (name == "selftest" and os.path.exists(os.path.join(env.mac_root, "runs", env.run, "gate", "selftest", EARLY))):
        return None, ()
    host = env.host_for(cell)
    inp = (getattr(pc, "inp", None) or {}).get(host)
    if not inp:
        return None, ()
    others = () if rule in OWN_ONLY else class_hosts(entry_or_empty(env.layers, name), at)
    return class_key(cell, inp), others or (host,)


def locked(env, cell, fn):
    """FN()'s entry for CELL, run under its LayerLock, or the entry of another run's PASS taken for it
    once the lock is held (passed_since)."""
    key, hosts = taken_from(env, cell)

    def take_or_run():
        with LayerLock(env, cell):
            return passed_since(env, cell, key, hosts) or fn()
    if len(hosts) < 2:
        return take_or_run()
    name, host = split_cell(cell)
    # one run of it at a time at this key, on whichever host of the class, of those whose PASS this one
    # could take (adoptable): another tree's or set's isn't waited for
    test = "-".join(x for x in (key[:12], env.copy_id, tested_set(env, name)) if x)
    with LayerLock(env, f"gate:{name}@{host_class(host)}-{test}"):
        return take_or_run()


def tested_set(env, name):
    """The set of binaries this run tests in layer NAME, or None: the layer tests none."""
    return env.set_name if entry_or_empty(env.layers, name).get("bins") else None


def adoptable(r, tree, set_name, run):
    """Whether PASS row R is of the test this run (RUN) would do on TREE, its copy on R's host (tree_info):
    another run's, from the same commit and dirty files (both known: tree_info's None, a copy whose
    stamps don't say it is clean, is like no other), on SET_NAME (None: the layer tests no set)."""
    commit, dirty = (tree or {}).get("commit"), (tree or {}).get("dirty")
    return (r.get("run") != run and bool(commit) and r.get("commit") == commit
            and isinstance(dirty, dict) and r.get("dirty") == dirty
            and (set_name is None or (r.get("meta") or {}).get("set") == set_name))


def passed_since(env, cell, key, hosts):
    """CELL's entry, outcome adopted, from the newest PASS another run has got since this run's plan was
    made (taken_from's KEY and HOSTS, whose ledgers are read now) of the test this run would do
    (adoptable), no failure at KEY hidden by it (class_pass), on whichever host: with a PASS to take,
    other_hosts are asked for theirs.  None: CELL runs, as when a host asked can't answer (it may
    have a failure)."""
    if key is None:
        return None
    name, at = split_cell(cell)
    known, set_name = {r.get("id") for r in env.rows}, tested_set(env, name)
    mine, others = ({h: f"gate:{name}@{h}" if at else cell for h in hs} for hs in (hosts, other_hosts(env, cell, hosts)))
    rows, trees, r = [r for r in env.rows if r.get("cell") in (*mine.values(), *others.values())], {}, None
    for asked in (mine, others):
        for h, (got, tree) in rows_now(env, asked).items():
            if got is None:
                env.log(f"{cell}: {h}'s ledger can't be read: it runs here")
                return None
            rows += [r for r in got if r.get("id") not in known]
            trees[h] = tree
        r = class_pass(cell, key, rows, lambda r: r.get("id") not in known and r.get("host") in mine
                       and adoptable(r, trees.get(r.get("host")), set_name, env.run))
        if r is None:
            return None
    env.log(f"{cell}: {r.get('host')} passed it at this key since the plan ({r.get('id')}, run {r.get('run')}): not run again")
    return adopted(env, cell, r, f"{r.get('host')}'s PASS stands: {r.get('id')}, run {r.get('run')}'s, since the plan")


def other_hosts(env, cell, hosts):
    """The hosts but HOSTS (taken_from's) whose failure of CELL's layer counts for CELL: the rest of the
    class, for a layer one host of a class runs (class_hosts), due by a rule in OWN_ONLY; any host of the
    table that is of its host's architecture, for a layer without @HOST: it runs wherever a run's plan
    places it."""
    name, at = split_cell(cell)
    if "mac" in hosts:
        return ()
    may = class_hosts(entry_or_empty(env.layers, name), at) if at else hosts_table.names(arch=hosts_table.host_arch(hosts[0]))
    return tuple(h for h in may if h not in hosts)


def rows_now(env, cells):
    """{host: rows_since()'s answer} for CELLS, {host: the cell to ask it for}: all asked at once, each
    from a little before what the plan knew of it."""
    out = {h: (None, None) for h in cells}

    def ask(h):
        newest = parse_utc(max((str(r.get("t") or "") for r in env.rows if r.get("host") == h), default=""))
        out[h] = rows_since(env, h, cells[h], utc_now(newest - 600) if newest else "")
    ths = [threading.Thread(target=ask, args=(h,)) for h in cells]
    for th in ths:
        th.start()
    for th in ths:
        th.join()
    return out


def rows_since(env, host, cell, since):
    """(rows of CELL in HOST's ledger written since SINCE, this run's tree there), read now
    (the Mac's mac.jsonl, and its Mac tree or checkout, for mac); (None, None) when they can't be read.
    The tree is None on a host with no copy of it, so that no run of it has run there.  One that isn't
    this run's may have another run's: a tree's copy is at one path on every host (copies.py:
    COPY_ROOT/ID)."""
    from . import ledger, mac_ledger_file
    try:
        if host == "mac":
            mf = env.mac_fields()
            rows = [r for r in ledger.read(mac_ledger_file()).rows
                    if r.get("cell") == cell and str(r.get("t") or "") >= since]
            return rows, {"commit": mf["commit"], "dirty": mf["dirty"]}
        copy = env.copy.get(host) or next(p for p in env.copy.values() if p)
        data = {"copy": copy, "rows_of": {"cell": cell, "since": since}, "env": _host_env(env)}
        r = env.io.script(host, ROWS_SCRIPT, data, timeout=ROWS_S)
        return [x for x in (ledger.parse_line(x.encode()) for x in r["lines"]) if x], r["tree"]
    except Exception:   # noqa: BLE001 - nothing adopted: the layer runs
        return None, None


def adopted(env, cell, r, why):
    """CELL's entry, outcome adopted, from another run's PASS row R (WHY it stands for it): no row is
    written, and its host is the one that ran it."""
    name, _ = split_cell(cell)
    pc = env.plan_cell(cell)
    note = r.get("note")
    reasons = told(note, r.get("extra")) + [cut(why)] + list(getattr(pc, "reasons", None) or [])
    return {"cell": cell, "outcome": "adopted", "rule": getattr(pc, "rule", None) or "fresh:names",
            "reasons": reasons[:20], "rows": [r.get("id")],
            "verdict": "PASS", "class": "pass", "unwritten": 0, "valid": True, "gm": 0.0, "wall_s": 0, "gb": None,
            "host": r.get("host"), "needs": r.get("needs") or {}, "fails": [], "note": note, "adopted_from": r.get("run"),
            "part": "slow" if entry_or_empty(env.layers, name).get("part") == "slow" else "fast",
            "plan_diff": (r.get("extra") or {}).get("plan_diff") if name == "holt" else None}


def run_cell(env, cell, commits=None):
    name, h = split_cell(cell)
    host = env.host_for(cell)
    if name == "holt":
        fn = lambda a: run_holt(env, host, a)
    elif name == "rescue":
        fn = lambda a: run_rescue(env, host, a)
    elif name == "holt-root":
        fn = lambda a: run_holt_root(env, host, a)
    elif name in FORK_SCRIPTS:
        fork = FORK_SCRIPTS[name][0]
        fn = lambda a: run_fork_script(env, host, a, (commits or {}).get(fork) or fork_commits(env, [fork]).get(fork), name)
    elif name.startswith("bin:"):
        fn = lambda a: run_bin(env, name[4:], host, a)
    elif name.startswith("loop:"):
        fn = lambda a: run_loop(env, name[5:], host, a)
    elif name == "selftest":
        fn = lambda a: run_selftest(env, a)
    else:
        fn = lambda a: harness(f"no runner for the gate layer {name}")
    return run_one(env, cell, fn)


def run_fork_cells(env, cells, commits):
    """The fork layers: one fork-tests.sh per host and attempt, for those no other run has passed since
    the plan (passed_since); the layers that FAIL (or don't finish) run again together as
    attempt 2.  {cell: entry}."""
    locks = [LayerLock(env, c) for c in cells]
    for lk in locks:
        lk.__enter__()
    try:
        out = {c: passed_since(env, c, *taken_from(env, c)) for c in cells}
        left = [c for c in cells if out[c] is None]
        names = [split_cell(c)[0][5:] for c in left]
        first = run_forks(env, names, 1, commits) if left else {}
        again = [n for n in names if first[n].verdict in ("FAIL", "HARNESS") and not first[n].still_running]
        second = run_forks(env, again, 2, commits) if again else {}
        for c, n in zip(left, names):
            seq = iter([first[n]] + ([second[n]] if n in second else []))
            out[c] = run_one(env, c, lambda a, seq=seq: next(seq, None) or harness("no second fork-tests.sh run"))
        return out
    finally:
        for lk in reversed(locks):
            lk.__exit__()


# --- the word ---------------------------------------------------------------------------------

def due_cells(plan):
    return [pc.cell for pc in (getattr(plan, "cells", None) or [])
            if getattr(pc, "status", None) == "due" and str(getattr(pc, "cell", "")).startswith("gate:")]


def run(ctx, plan, io=None, log=None):
    """GateTest2's runner (run.py's lifecycle calls it after the copy): the plan's due
    cells, the fast layers first, then the slow ones.  A RunResult dict (contract 1.9)."""
    env = RunEnv(ctx, plan, io=io, log=log)
    start = utc_now()
    rs = env.rs
    if rs is not None and hasattr(rs, "write_cells"):
        try:
            rs.write_cells(plan)
        except Exception as e:   # noqa: BLE001 - the gate reads no cells.json; say so and go on
            env.log(f"cells.json not written: {e}")
    due = due_cells(plan)
    fast = [c for c in due if entry_or_empty(env.layers, split_cell(c)[0]).get("part") != "slow"]
    slow = [c for c in due if c not in fast]
    cells, stops = [], []
    for part, cs in (("fast", fast), ("slow", slow)):
        if cs:
            r = run_layers(ctx, cs, part, plan, env=env)
            cells += r["cells"]
            stops += r["stops"]
    notes = [c["note"] if c["cell"] == "gate:holt" else f"{c['cell']}: {c['note']}" for c in cells
             if c.get("note") and c["cell"] in ("gate:holt", "gate:rescue")]
    return {"run": env.run, "word": env.word, "family": "gate", "start": start, "end": utc_now(), "cells": cells,
            "stops": stops, "notes": notes, "wear": {}, "hosts": sorted({c["host"] for c in cells if c.get("host")}),
            "copy": env.copy_id,
            "exit": 1 if any(c["verdict"] in NOT_PASSED or c.get("class") == "lost" for c in cells) else 0}
