"""Job classes, the work catalog and the job JSON (ottergrind2.md §3, §7.1, §8.2, §8.5).

A host job is one `og2-host run JOB.json` under `cmp-run.sh --reserve D M` with
WEAR_TAG og2:RUN:JOB, at most 60 min (its wall), in /mnt/bko-ram/og2-RUN-JOB
(live) and /bkoscratch/og2/runs/RUN/JOB (kept).  Its class says its room
(§8.5 "Reservations"), its slots (a slot is one core of a lane; a guest takes
2), whether it boots a VM and whether that VM wants a console (those go first
among a window's VM jobs, §11), and which build step makes its body: og2-host
runs only the classes built so far (BUILT) and ends the others HARNESS,
naming the step.

The catalog is what each budget item (budgets.ITEMS) grinds: units of (class,
target), rotated by dispatch.  Target names follow the spec's tables; the
steps that build them (OG2-4..10) own the final names and keep this list in
step with theirs.

Job JSON fields beyond make_job's (OG2-3): `round_bin` (the round's bin dir its tools are checked
against, guard.py; default the .../round<R>/bin they lie in), `wt` (the tree to build and run
from; og2-wt when absent, a patch plant's copy plant-NAME), and on a plant job only (`plant`
NAME, made by `og2 prove`, never by dispatch) `plant_kind` (patch or wrap), `plant_real` ({tool:
the round binary its wrapper runs}), `plant_sha256` (the wrapper's) and, for a fuzz job, `prove`
(the plant's `expect`: the job ends once it has that finding, §4.1).
"""

import os
import re

from . import Og2Error, check_id, utc_now

# name: (D GiB, M GiB, slots, vm, console, built in)
CLASSES = {
    "fuzz":       (0.5, 2.5, 1, False, False, "OG2-4"),
    "prop":       (3.0, 2.0, 1, False, False, "OG2-5"),
    "guest":      (2.0, 4.5, 2, True, False, "OG2-6"),
    "fault":      (3.0, 2.0, 1, False, False, "OG2-8"),
    "faultguest": (5.0, 3.0, 2, True, True, "OG2-7"),
    "rescuer":    (2.0, 4.0, 2, True, True, "OG2-7"),
    "layout":     (3.0, 2.0, 1, False, False, "OG2-9"),
    "san":        (3.0, 3.0, 1, False, False, "OG2-10"),
    "mutants":    (3.0, 3.0, 2, False, False, "OG2-10"),
    "minimize":   (0.5, 2.5, 1, False, False, "OG2-11"),
    "replay":     (3.0, 2.5, 1, False, False, "OG2-11"),
    # a run's first job on a host: og2-wt's fuzz and stable builds.  One rustc of holt under ASan peaks at 4.9 GiB
    # (clementi, 2026-12-22), whatever cargo's -j is; cinqcent's narrow lane holds M 5.
    "build":      (0.5, 5.0, 1, False, False, "OG2-14"),
    # og2's own test class: sleeps, optionally writes a finding; never planned by dispatch.
    "noop":       (0.1, 0.1, 1, False, False, "OG2-2"),
}
BUILT = ("noop", "replay", "minimize")   # the classes og2-host runs today (each step adds its own)
BUILT = BUILT + ("san", "mutants")   # OG2-10: og2lib/s6.py (san.py, mutants.py)
BUILT = BUILT + ("prop",)             # OG2-5: og2lib/props.py (prop.*) and parity.py (bb.*)
BUILT = BUILT + ("layout",)           # OG2-9: og2lib/layouts.py (S5's tier 1 is a rescuer unit, routed there too)
BUILT = BUILT + ("fuzz", "build")     # milestone 0 (OG2-4's og2-fuzz): og2lib/fuzz.py; build: dispatch's own
BUILT = BUILT + ("faultguest", "rescuer")   # OG2-7: og2lib/faultguest.py, loadkill.py (bb.* waits for OG2-8)
BUILT = BUILT + ("fault",)            # OG2-8: og2lib/bbfault.py (S4b host faults; faultguest bb.*: bbguest.py)
BUILT = BUILT + ("guest",)            # OG2-6: og2lib/guestrt.py (S3 [bb], og2-guest-rt.sh)
GRIND_CLASSES = tuple(c for c in CLASSES if c != "noop")
MAX_WALL_S = 3600          # §8.4: a job's wall is at most 60 min
OVERRUN_S = 600            # §11: every job ends itself at its wall + 10 min
MIN_WALL_S = 300           # dispatch starts no job shorter than this

HOLT_TARGETS = ("json", "parttable", "probe", "nvlist", "lvmtext", "lzma", "fatfs", "grubprefix", "efi",
                "geli", "luks", "luksfetch", "jsonin", "secrets", "squashfs", "grubenv", "softraid",
                "atimes", "text", "layout")                                   # §4.1, 20
RESCUE_TARGETS = ("plan_stick", "repo_restore", "time", "keys_term", "text_secrets")   # §4.1, 5
S3_GUESTS = ("freebsd15", "freebsd15-ufs", "netbsd11", "openbsd8", "dragonfly6-hammer2", "dragonfly6-ufs",
             "omnios60", "alpinebsd", "linux-bcachefs", "linux-f2fs", "linux-jfs", "linux-nilfs2",
             "linux-zfs")   # §4.3: og2lib/s3caps.py's UNITS (a unit's guest: its VM)
FAULT_GUEST = "debian13-stack"      # §4.4, decision 10
RESCUER_SOURCE = "alpine324"        # §4.4 S4a rescuer cases: Alpine sources (room as tier 1)


def unit(cls, target, guest=None, tags=(), **params):
    if cls not in CLASSES:
        raise Og2Error(f"unknown job class {cls!r}")
    return {"cls": cls, "target": target, "guest": guest, "tags": tuple(tags), "params": params}


def _catalog():
    c = {}
    c["S1"] = [unit("fuzz", f"holt.{t}") for t in HOLT_TARGETS] + [unit("fuzz", f"rescue.{t}") for t in RESCUE_TARGETS]
    # S2 (OG2-5): the property fuzz targets (og2-targets' prop_*, holt's fuzz crate), and og2lib/props.py's
    # host checks (P2's Python oracles, P3 under dash and bash, P5 against glibc, P6 sfdisk/sgdisk, P7 mkfs).
    c["S2"] = ([unit("fuzz", f"holt.prop_{p}") for p in ("json", "bytes", "names", "time")]
               + [unit("prop", f"prop.{p}") for p in ("P2-host", "P3-quoting", "P5-glibc", "P6-tables", "P7-mkfs")]
               + [unit("faultguest", "prop.P7-mdlvm", FAULT_GUEST)])
    c["S2bb"] = [unit("prop", f"bb.{p}.{fs}", tags=("bb", "root")) for p in ("P8", "P9")
                 for fs in ("ext4", "xfs", "btrfs")]
    from .s3caps import UNITS as S3U
    c["S3bb"] = [unit("guest", f"bb.tree.{g}", S3U[g]["vm"], tags=("bb",)) for g in S3_GUESTS]
    c["S4a"] = ([unit("faultguest", f"dump.{k}", FAULT_GUEST) for k in ("failing-disk", "damaged-stack")]
                + [unit("rescuer", f"load.{k}", RESCUER_SOURCE) for k in
                   ("power-cut", "archiver-killed", "damaged-repo", "failing-target")])
    # S4b (OG2-8, og2lib/bbfault.py, bbguest.py): §8.5's host 4 and fault guest 6 of 10 slot-hours: each
    # host fault twice a rotation (6 units of 1 slot) beside the four guest units (2 slots each), 6:8.
    host = lambda k: unit("fault", f"bb.{k}", tags=("bb", "root"))
    guest = lambda k: unit("faultguest", f"bb.{k}", FAULT_GUEST, tags=("bb",))
    c["S4bbb"] = [host("kill"), guest("eio"), host("enospc"), guest("flaky-errors"), host("torn"),
                  guest("flaky-drops"), host("kill"), guest("power-cut"), host("enospc"), host("torn")]
    # S5 (OG2-9, og2lib/layouts.py): tier 1 twice a rotation (2 slots a job), so §8.5's split, tier 0 and
    # plan-only 6 of 14 slot-hours, tier 1 8, holds: 3 host units of 1 slot, 2 guest units of 2.
    c["S5"] = [unit("layout", "layout.tier0"), unit("rescuer", "layout.tier1", RESCUER_SOURCE),
               unit("layout", "layout.plan-only"), unit("rescuer", "layout.tier1", RESCUER_SOURCE),
               unit("layout", "layout.outside-rules")]
    # S6 (OG2-10): the san units run when their files changed (s6.WorkHook); each mutants unit is
    # one job slot, filled with a slice's next shard by the hook (4 a cycle, §4.6).
    c["S6"] = ([unit("san", f"san.{k}", tags=("nightly-big",), tool=k) for k in ("miri", "tsan")]
               + [unit("mutants", f"mutants.shard{k}of4") for k in range(1, 5)])
    c["RM"] = [unit("replay", "replay.host"), unit("minimize", "minimize.host")]
    c["RMvm"] = [unit("rescuer", "replay.vm", RESCUER_SOURCE), unit("faultguest", "replay.vm-fg", FAULT_GUEST)]
    return c


CATALOG = _catalog()


def reserve_of(u):
    d, m, *_ = CLASSES[u["cls"]]
    p = u.get("params") or {}
    return float(p.get("D", d)), float(p.get("M", m))


def slots_of(u):
    return int((u.get("params") or {}).get("slots", CLASSES[u["cls"]][2]))


def is_vm(u):
    return bool(CLASSES[u["cls"]][3])


def is_console(u):
    return bool(CLASSES[u["cls"]][4])


def built_in(cls):
    return CLASSES[cls][5]


def job_id(cls, target, n):
    return check_id("job", re.sub(r"[^A-Za-z0-9._-]", ".", f"{cls}-{target}-{n:03d}"))


def wear_tag(run, job):
    return f"og2:{run}:{job}"


def ram_dir(ram_root, run, job):
    return os.path.join(ram_root, f"og2-{run}-{job}")


def keep_dir(host_root, run, job):
    return os.path.join(host_root, "runs", run, job)


def make_job(run, cycle, item, source, u, n, host, wall_s, tools=None, plant=None, seed=None, now=None):
    """The job JSON dispatch hands to og2-host."""
    check_id("run", run)
    if wall_s > MAX_WALL_S:
        raise Og2Error(f"wall {wall_s} s over {MAX_WALL_S}")
    jid = job_id(u["cls"], u["target"], n)
    d, m = reserve_of(u)
    return {
        "v": 1, "run": run, "cycle": cycle, "job": jid, "cls": u["cls"], "item": item, "source": source,
        "target": u["target"], "guest": u.get("guest"), "tags": list(u.get("tags") or ()),
        "params": dict(u.get("params") or {}), "host": host, "reserve": [d, m], "slots": slots_of(u),
        "vm": is_vm(u), "console": is_console(u), "wall_s": int(wall_s), "tools": dict(tools or {}),
        "plant": plant, "seed": seed, "wear_tag": wear_tag(run, jid), "created": utc_now(now),
    }


JOB_FIELDS = ("v", "run", "cycle", "job", "cls", "item", "source", "target", "host", "reserve", "slots",
              "wall_s", "tools", "plant", "wear_tag")


def validate(job):
    """What is wrong with JOB (a list; empty: fine)."""
    err = []
    if not isinstance(job, dict):
        return ["not an object"]
    for f in JOB_FIELDS:
        if f not in job:
            err.append(f"no {f}")
    if err:
        return err
    for f in ("run", "job"):
        try:
            check_id(f, job[f])
        except Og2Error as e:
            err.append(str(e))
    if job["cls"] not in CLASSES:
        err.append(f"cls {job['cls']!r} unknown")
    if not (isinstance(job["wall_s"], int) and 0 < job["wall_s"] <= MAX_WALL_S):
        err.append(f"wall_s {job['wall_s']!r}: 1..{MAX_WALL_S}")
    if job["wear_tag"] != wear_tag(job["run"], job["job"]):
        err.append("wear_tag is not og2:RUN:JOB")
    if not isinstance(job["tools"], dict) or any(not (isinstance(v, str) and os.path.isabs(v))
                                                 for v in job["tools"].values()):
        err.append("tools: {name: absolute path}")
    return err
