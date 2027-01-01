"""S3 `[bb]` (ottergrind2.md §4.3; OG2-6): og2-host's handler for the `guest` class, targets
bb.tree.UNIT (s3caps.UNITS), and its og2 regress and og2 replay hooks.

One job, one unit (a guest and a filesystem), trees from the job's seed until the wall less a margin:
  tools     the round's restic-bko and rustic-bko for the guest's OS: the job's tools' round bin
            (job.round_bin, else the dir they lie in) /UNIT's bin/TOOL-bko, checked against the
            round's SHA256SUMS (guard.tool_refusal).  A wrapper plant's job: the wrapper (KEEP/
            plant/NAME.wrap) made over for the guest, the real tool's host path replaced by
            /root/og2/TOOL-bko.real, which gets the guest OS's round binary
  planter   og2-plant for the guest's GOOS: params.planter_dir or OG2_PLANT_DIR (DIR/GOOS/og2-plant),
            else built once a source digest on this host (og2-plant/build.sh, offline, under a
            flock) into OG2_HOST_ROOT/cache/og2-plant-DIGEST
  disk      the Linux units: a DISK_BYTES file in the job's RAM dir, made by the host's mkfs (as m,
            no root); no mkfs here: the unit is not-covered (exit 0, guestrt.json says so)
  port      one of 3600-3619 (bs2lib's ports.claim, faultguest's), held while the job lives
  replay    up to params.replay_max (2) committed S3 cases of this unit (OG2_TREE/testvm/og2/cases)
            first, their own direction each: a KEEP/replay.jsonl row a SIG (kind vm-guest)
  trees     s3caps.generate(seed + k, UNIT); og2-guest-rt.sh runs the four directions (restic and
            rustic each backing up and each restoring), a fresh `--snapshot` boot each
  oracles   the OS's listings (listings.py), fsmeta.py records (Linux guests with python3) and
            rt_nodes, source against restore (blame: the restorer); rt_nodes of the two tools'
            snapshots of one source (blame: rustic-bko, parity.py's rule); a backup or restore
            that exits non-zero (blame: that tool); a snapshot rt_nodes can't list whole: HARNESS,
            after the tree's findings are written (tool or rig: a person has to look)
  findings  one raw guest finding a (tool, direction, kind, entry kind, attr, value class), with a
            case (artifacts/cases/N.case: the tree, the direction, inner.env) and its replay
            command (s3/replay.sh in a fork item's files/).  Every S3 finding is a fork finding:
            a fork item, never a fixer (§5.4)

Layer: the one place that boots (og2-guest-rt.sh), claims a port, makes filesystems and builds the
planter; tests give a fake.  Exit: 0 ran (findings or not; a unit the host or guest cannot make is
not-covered), 3 HARNESS (guestrt.json and stderr say why).
"""

import fcntl
import hashlib
import json
import os
import shlex
import shutil
import subprocess
import sys
import time

from . import Og2Error, file_sha256, host_root, read_json, read_jsonl, utc_now, write_json
from . import guard as G
from . import listings as LS
from . import s3caps as C

HERE = os.path.dirname(os.path.abspath(__file__))
OG2_DIR = os.path.dirname(HERE)
TESTVM = os.path.dirname(OG2_DIR)
RUNNER = os.path.join(OG2_DIR, "og2-guest-rt.sh")
INNER = os.path.join(OG2_DIR, "s3", "inner.sh")
REPLAY_SH = os.path.join(OG2_DIR, "s3", "replay.sh")
PLANT_SRC = os.path.join(OG2_DIR, "og2-plant")
RT_COMMON = os.path.join(TESTVM, "compare", "rt-common.sh")
FSMETA = os.path.join(TESTVM, "compare", "fsmeta.py")
NBTOOLS = "~/backotter-work/netbsd-tools"       # run-guest-rt.sh's cache of NetBSD's tools (AlpineBSD)

DIRECTIONS = ("restic-restic", "rustic-rustic", "restic-rustic", "rustic-restic")
TOOL = {"restic": "restic-bko", "rustic": "rustic-bko"}
PARITY = "restic-bko|rustic-bko"
MARGIN_S = 300                 # the last tree starts at least this long before the wall
DIR_EST_S = 420                # a direction's first guess (boot, copy, plant, three backups, a restore)
RT_TIMEOUT_S = 1800            # inner.sh's bound in the guest
REPLAY_MAX = 2
MEMORY_MB = 2048
FATAL_STATUS = {10: "the guest did not boot", 11: "copying into the guest failed", 12: "the guest's out/ did not come back"}


class Harness(Exception):
    """The rig failed (not a tool): the job ends HARNESS."""


def unit_of(target):
    return C.unit_of(target)


def sig_os(c):
    """The SIG's os: the OS, AlpineBSD by its own name (NetBSD's kernel, its own userland)."""
    return "alpinebsd" if c["vm"] == "alpinebsd" else c["os"]


def plant_digest():
    """The og2-plant sources' digest (12 hex): the planter cache's key."""
    h = hashlib.sha256()
    for n in sorted(os.listdir(PLANT_SRC)):
        p = os.path.join(PLANT_SRC, n)
        if os.path.isfile(p) and n.endswith((".go", ".mod", ".sum", ".sh")):
            h.update(n.encode() + b"\0")
            with open(p, "rb") as f:
                h.update(f.read())
    return h.hexdigest()[:12]


def which_abs(name, dirs=("/usr/sbin", "/sbin", "/usr/bin", "/bin", "/usr/local/sbin", "/usr/local/bin")):
    for d in dirs:
        p = os.path.join(d, name)
        if os.path.isfile(p) and os.access(p, os.X_OK):
            return p
    return None


def env_text(d):
    """KEY='value' lines (bash and POSIX sh both read them)."""
    return "".join(f"{k}={shlex.quote(str(v))}\n" for k, v in d.items())


def read_env(path):
    """{KEY: value} of env_text's file."""
    out = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            k, eq, v = line.rstrip("\n").partition("=")
            if eq:
                out[k] = (shlex.split(v) or [""])[0]
    return out


def replay_command(case_rel):
    """The replay command, as it runs from a fork item's dir (input/N.case, files/)."""
    return (f"sh files/replay.sh input/{os.path.basename(case_rel)}  # as root on the case's OS, with "
            "RESTIC_BKO, RUSTIC_BKO and OG2_PLANT (files/build.sh) set by absolute path")


def replay_files():
    """A fork item's files/: replay.sh, inner.sh, rt-common.sh, fsmeta.py, the listing oracle and
    the generator (listings.py, s3caps.py, trees.py), og2-plant's sources and build.sh."""
    out = [REPLAY_SH, INNER, RT_COMMON, FSMETA, os.path.join(HERE, "listings.py"), os.path.join(HERE, "s3caps.py"),
           os.path.join(HERE, "trees.py")]
    for n in sorted(os.listdir(PLANT_SRC)):
        if n.endswith((".go", ".mod", ".sum", ".sh")):
            out.append(os.path.join(PLANT_SRC, n))
    return out


# --- the layer -----------------------------------------------------------------------------------------

class Layer:
    """The real thing: og2-guest-rt.sh (vm-run through vm-lib.sh), bs2lib's port claim, mkfs, go."""

    def claim_port(self):
        from . import faultguest as FG
        return FG.Layer().claim_port()

    def mkfs(self, fs, path, size):
        """None (made), or why not (not-covered)."""
        argv = C.HOST_MKFS.get(fs)
        tool = argv and which_abs(argv[0])
        if not tool:
            return f"no {argv[0] if argv else 'mkfs for ' + fs} on this host"
        with open(path, "wb") as f:
            f.truncate(size)
        r = subprocess.run([tool, *argv[1:], path], capture_output=True, text=True, stdin=subprocess.DEVNULL)
        if r.returncode:
            return f"{argv[0]} exit {r.returncode}: {(r.stderr or r.stdout).strip()[-200:]}"
        return None

    def build_planter(self, out, goos):
        """None (built), or why not."""
        r = subprocess.run(["sh", os.path.join(PLANT_SRC, "build.sh"), out, goos], capture_output=True, text=True,
                           stdin=subprocess.DEVNULL)
        return None if r.returncode == 0 else f"og2-plant build for {goos}: {(r.stderr or r.stdout).strip()[-300:]}"

    def run(self, guest, port, jobdir, keep, timeout):
        """og2-guest-rt.sh GUEST PORT JOBDIR; its pid and its guests' in KEEP/pids.  Its exit."""
        from .hostrun import add_pid
        log = open(os.path.join(jobdir, "runner.log"), "ab")
        try:
            p = subprocess.Popen(["bash", RUNNER, guest, str(port), jobdir], stdin=subprocess.DEVNULL, stdout=log,
                                 stderr=subprocess.STDOUT, start_new_session=True)
        finally:
            log.close()
        add_pid(keep, p.pid, "proc")
        seen, end = set(), time.time() + timeout
        while p.poll() is None:
            vp = os.path.join(jobdir, "vm.pid")
            try:
                with open(vp) as f:
                    v = int(f.read().strip() or 0)
                if v and v not in seen:
                    seen.add(v)
                    add_pid(keep, v, "proc")
            except (OSError, ValueError):
                pass
            if time.time() > end:
                p.terminate()                       # its INT/TERM trap halts the guest
                try:
                    p.wait(60)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()
                return 124
            time.sleep(2)
        return p.returncode


# --- one direction's results ---------------------------------------------------------------------------

def _read(path, mode="r"):
    try:
        with open(path, mode, **({} if "b" in mode else {"encoding": "utf-8", "errors": "replace"})) as f:
            return f.read()
    except OSError:
        return None


def read_rc(out):
    rc = {}
    for line in (_read(os.path.join(out, "rc.txt")) or "").splitlines():
        f = line.split()
        if len(f) == 2 and f[1].lstrip("-").isdigit():
            rc[f[0]] = int(f[1])
    return rc


def versions_of(text):
    """{restic: line, rustic: line} of versions.txt (restic-bko version; rustic-bko --version)."""
    out = {}
    for line in (text or "").splitlines():
        s = line.strip()
        for t in ("restic", "rustic"):
            if s.startswith(t) and t not in out:
                out[t] = s[:120]
    return out


def nodes_unread(out):
    """Why a snapshot of one direction has no whole rt_nodes listing (diffs_of compares none of its
    nodes then), or None.  nodes.err is of all the listings: its last lines."""
    rc = read_rc(out)
    bad = [f"{s} exit {rc[s]}" for s in ("nodes-src", "nodes-src2", "nodes-dst") if rc.get(s)]
    if not bad:
        return None
    err = " | ".join((_read(os.path.join(out, "nodes.err")) or "").strip().splitlines()[-3:])
    return f"no whole listing of a snapshot ({', '.join(bad)}): {err[-300:] or 'nodes.err is empty'}"


def diffs_of(direction, out, tree):
    """[(tool, direction field, kind, attr, entry kind, detail, path)] of one direction's out/.
    Nodes are compared only where both listings are whole: the caller asks nodes_unread too."""
    b, r = direction.split("-")
    dfield = f"{TOOL[b]}->{TOOL[r]}"
    rc = read_rc(out)
    prep = _read(os.path.join(out, "prep.txt")) or ""
    atime_ok = "ATIME=yes" in prep
    res = []
    if rc.get("backup", 0):
        res.append((b, dfield, "backup exit", "exit", "tree", f"{TOOL[b]} backup exit {rc['backup']}", ""))
    if rc.get("restore", 0):
        res.append((r, dfield, "restore exit", "exit", "tree", f"{TOOL[r]} restore exit {rc['restore']}", ""))
    if "backup" in rc and not rc["backup"] and "restore" not in rc:
        raise Harness(f"{direction}: the backup ran but no restore was recorded (rc.txt)")
    src = _read(os.path.join(out, "src.list"), "rb")
    dst = _read(os.path.join(out, "dst.list"), "rb")
    if src is not None and dst is not None:
        for p, k, a, ek, d in LS.listing_diffs(LS.parse_listing(src), LS.parse_listing(dst), atime_ok):
            res.append((r, dfield, k, a, ek, d, p))
    fb, fa = (read_json(os.path.join(out, f"{x}.fsmeta.json")) for x in ("src", "dst"))
    if isinstance(fb, dict) and isinstance(fa, dict):
        fb, fa = (x.get("entries", x) for x in (fb, fa))
        for p, k, a, ek, d in LS.fsmeta_diffs(fb, fa, atime_ok):
            res.append((r, dfield, k, a, ek, d, p))
    sn, dn = _read(os.path.join(out, "src.nodes")), _read(os.path.join(out, "dst.nodes"))
    if sn is not None and dn is not None and not rc.get("nodes-src") and not rc.get("nodes-dst"):
        for p, k, a, ek, d in LS.node_diffs(LS.parse_nodes(sn), LS.parse_nodes(dn), atime_ok):
            res.append((r, dfield, k, a, ek, d, p))
    if rc.get("backup2", 0):
        res.append((r, dfield, "backup exit", "exit", "tree", f"{TOOL[r]} backup exit {rc['backup2']}", ""))
    s2 = _read(os.path.join(out, "src2.nodes"))
    if (b, r) == ("restic", "rustic") and sn is not None and s2 is not None and \
            not rc.get("nodes-src") and not rc.get("nodes-src2"):                  # once a tree (not rustic-restic too)
        for p, k, a, ek, d in LS.node_diffs(LS.parse_nodes(sn), LS.parse_nodes(s2), atime_ok):
            res.append(("rustic", PARITY, k, a, ek, "parity (restic-bko's snapshot -> rustic-bko's): " + d, p))
    return res


def raw_findings(diffs, tree, c, versions, case_rel):
    """The raw guest findings of DIFFS, one a (tool, direction, kind, entry kind, attr, value class)."""
    bp = C.by_path(tree)
    groups = {}
    for tool, dfield, kind, attr, ek, detail, path in diffs:
        vc = C.value_class(kind, attr, bp.get(path), c["fs"]) if path else "tree"
        g = groups.setdefault((tool, dfield, kind, ek, attr, vc), {"ev": [], "paths": []})
        if detail not in g["ev"]:
            g["ev"].append(detail)
        if path and path not in g["paths"]:
            g["paths"].append(path)
    out = []
    for (tool, dfield, kind, ek, attr, vc), g in sorted(groups.items()):
        ev = g["ev"][:20]
        out.append({"kind": "guest",
                    "fields": {"os": sig_os(c), "fs": c["fs"], "direction": dfield, "fsmeta_kind": kind,
                               "entry_kind": ek, "attr": attr, "value_class": vc},
                    "fork": {"tool": TOOL[tool], "version": versions.get(tool) or "?"},
                    "summary": f"S3 {c['unit']} {dfield}: {kind} {attr} on {ek or 'the tree'} ({vc}): {ev[0]}"[:300],
                    "evidence": ev, "excerpt": "\n".join(ev),
                    "examples": [LS.disp(p) for p in g["paths"][:10]], "count": max(1, len(g["paths"])),
                    "input": case_rel, "replay": replay_command(case_rel)})
    return out


# --- the job -------------------------------------------------------------------------------------------

class Runner:
    def __init__(self, job, keep, ram, tree, layer=None, clock=time.time):
        self.job, self.keep, self.ram, self.tree = job, keep, ram, tree
        self.layer = layer or Layer()
        self.clock = clock
        self.start = clock()
        self.params = job.get("params") or {}
        self.wall = float(os.environ.get("OG2_WALL_S") or job.get("wall_s") or 3600)
        self.unit = unit_of(job.get("target"))
        self.c = C.caps(self.unit) if self.unit else None
        self.summary = {"target": job.get("target"), "unit": self.unit, "start": utc_now(), "trees": 0,
                        "directions": 0, "findings": 0, "not_covered": None, "not_covered_values": 0,
                        "replays": [], "verdict": None}
        self.ncase = 0
        self.versions = {}

    def say(self, msg):
        print(f"og2-guest-rt: {msg}", flush=True)

    # tools, planter, disk

    def guest_tools(self):
        """{restic|rustic: (path for the guest, the real binary when PATH is a wrapper)}."""
        tools, real = self.job.get("tools") or {}, self.job.get("plant_real") or {}
        out = {}
        for t in ("restic", "rustic"):
            p = tools.get(t)
            host_real = real.get(t) or p
            if not (isinstance(host_real, str) and os.path.isabs(host_real)):
                raise Harness(f"tool {t}: {host_real!r} is not an absolute path (§4)")
            rb = self.job.get("round_bin") or G.round_bin_of(host_real)
            if not rb:
                raise Harness(f"tool {t}: {host_real} is not in a round's bin dir (.../round<R>/bin)")
            gp = os.path.join(rb, self.c["bin"], f"{t}-bko")
            why = G.tool_refusal(t, gp, rb)
            if why:
                raise Harness(f"{why} (the {self.c['bin']} build for {self.unit})")
            if t in real:
                with open(p, encoding="utf-8") as f:
                    text = f.read()
                q = shlex.quote(real[t])
                if q not in text:
                    raise Harness(f"plant wrapper {p}: the real {t}'s path {q} is not in it")
                w = os.path.join(self.ram, f"{t}-bko.guest-wrapper")
                with open(w, "w", encoding="utf-8") as f:
                    f.write(text.replace(q, f"/root/og2/{t}-bko.real"))
                os.chmod(w, 0o755)
                out[t] = (w, gp)
            else:
                out[t] = (gp, None)
        return out

    def planter(self):
        goos = self.c["os"]
        d = self.params.get("planter_dir") or os.environ.get("OG2_PLANT_DIR")
        if d:
            p = os.path.join(d, goos, "og2-plant")
            if not os.path.isfile(p):
                raise Harness(f"no og2-plant for {goos} in {d}")
            return p
        d = os.path.join(host_root(), "cache", f"og2-plant-{plant_digest()}")
        p = os.path.join(d, goos, "og2-plant")
        if os.path.isfile(p):
            return p
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, ".lock"), "w") as lk:
            fcntl.flock(lk, fcntl.LOCK_EX)
            if not os.path.isfile(p):
                why = self.layer.build_planter(d, goos)
                if why:
                    raise Harness(why)
        if not os.path.isfile(p):
            raise Harness(f"og2-plant build for {goos} made no {p}")
        return p

    def disk(self):
        """The Linux units' extra disk (path), "" (none needed), or None (not-covered: summary says why)."""
        if self.c["prep"] != "linux-disk":
            return ""
        img = os.path.join(self.ram, f"s3-{self.c['fs']}.img")
        why = self.layer.mkfs(self.c["fs"], img, C.DISK_BYTES)
        if why:
            self.summary["not_covered"] = why
            return None
        return img

    # one tree

    def write_jobdir(self, jd, tree, dirs, tools, planter, disk):
        os.makedirs(jd, exist_ok=True)
        write_json(os.path.join(jd, "tree.json"), tree)
        env = self.inner_env()
        with open(os.path.join(jd, "inner.env"), "w", encoding="utf-8") as f:
            f.write(env_text(env))
        nb = os.path.expanduser(NBTOOLS)
        rt = {"GUEST_VM": self.c["vm"], "DIRECTIONS": " ".join(dirs),
              "RESTIC": tools["restic"][0], "RESTIC_REAL": tools["restic"][1] or "",
              "RUSTIC": tools["rustic"][0], "RUSTIC_REAL": tools["rustic"][1] or "",
              "PLANTER": planter, "INNER": INNER, "RT_COMMON": RT_COMMON,
              "FSMETA": FSMETA if self.c["fsmeta"] else "",
              "NBTOOLS": nb if self.c["vm"] == "alpinebsd" and os.path.isdir(nb) else "",
              "DISK": disk, "MEMORY": str(self.params.get("memory_mb") or MEMORY_MB),
              "RT_TIMEOUT": str(self.params.get("rt_timeout_s") or RT_TIMEOUT_S)}
        with open(os.path.join(jd, "rt.env"), "w", encoding="utf-8") as f:
            f.write(env_text(rt))
        return env

    def inner_env(self):
        return {"OG2_OS": self.c["os"], "OG2_FS": self.c["fs"], "OG2_PREP": self.c["prep"], "OG2_DIR": self.c["dir"],
                "OG2_DISK_BYTES": str(C.DISK_BYTES), "OG2_FSMETA": "1" if self.c["fsmeta"] else "0"}

    def run_tree(self, tree, dirs, label, tools, planter, disk):
        """{direction: (status, inner rc, out dir)} of one tree's directions."""
        jd = os.path.join(self.ram, label)
        shutil.rmtree(jd, ignore_errors=True)
        self.write_jobdir(jd, tree, dirs, tools, planter, disk)
        bound = len(dirs) * (int(self.params.get("rt_timeout_s") or RT_TIMEOUT_S) + 900)
        rc = self.layer.run(self.c["vm"], self.port, jd, self.keep,
                            max(600, min(bound, self.start + self.wall - self.clock())))
        if rc not in (0,):
            raise Harness(f"og2-guest-rt.sh exit {rc} ({label}; {jd}/runner.log)")
        out = {}
        for d in dirs:
            st = (_read(os.path.join(jd, d, "status")) or "").strip()
            if not st.isdigit():
                raise Harness(f"{label} {d}: og2-guest-rt.sh left no status")
            if int(st) in FATAL_STATUS:
                raise Harness(f"{label} {d}: {FATAL_STATUS[int(st)]} ({jd}/{d}/run.log)")
            o = os.path.join(jd, d, "out")
            irc = (_read(os.path.join(o, "inner.rc")) or "").strip()
            out[d] = (int(st), int(irc) if irc.lstrip("-").isdigit() else None, o)
            if not self.versions:
                self.versions = versions_of(_read(os.path.join(o, "versions.txt")))
        return out

    def check_inner(self, label, d, irc, o):
        """True: analyse it; False: not-covered (the unit); Harness otherwise."""
        if irc == 4:
            self.summary["not_covered"] = ((_read(os.path.join(o, "inner.log")) or "").strip().splitlines() or
                                           ["not-covered"])[-1][:300]
            return False
        if irc != 0:
            tail = " | ".join((_read(os.path.join(o, "inner.log")) or "").strip().splitlines()[-3:])
            raise Harness(f"{label} {d}: inner.sh exit {irc}: {tail[:300]}")
        nc = read_json(os.path.join(o, "plant.json")) or {}
        self.summary["not_covered_values"] = max(self.summary["not_covered_values"], len(nc.get("not_covered") or ()))
        return True

    def write_case(self, tree, direction, out):
        self.ncase += 1
        rel = os.path.join("artifacts", "cases", f"{self.ncase}.case")
        nc = (read_json(os.path.join(out, "plant.json")) or {}).get("not_covered") or []
        write_json(os.path.join(self.keep, rel),
                   {"v": 1, "s3": True, "target": self.job.get("target"), "unit": self.unit, "guest": self.c["vm"],
                    "os": self.c["os"], "fs": self.c["fs"], "direction": direction, "seed": tree.get("seed"),
                    "tree": tree, "env": self.inner_env(), "tools_versions": self.versions,
                    "planter_sha256": self.planter_sha, "not_covered": nc[:200],
                    "plant": self.job.get("plant")})
        return rel

    def add_findings(self, raws):
        if not raws:
            return
        with open(os.path.join(self.keep, "findings.jsonl"), "a", encoding="utf-8") as f:
            for r in raws:
                f.write(json.dumps(r, sort_keys=True) + "\n")
        self.summary["findings"] += len(raws)

    def analyse(self, tree, res, label):
        """The findings of one tree's directions (written); [SIG] of them.  False: not-covered.
        Harness, once they are all written, if a snapshot had no whole listing."""
        from . import sig as SIG
        sigs, unread = [], []
        for d, (st, irc, o) in sorted(res.items()):
            if not self.check_inner(label, d, irc, o):
                return False
            ds = diffs_of(d, o, tree)
            why = nodes_unread(o)
            if why:
                unread.append(f"{label} {d}: {why}")
            self.summary["directions"] += 1
            if not ds:
                continue
            rel = self.write_case(tree, d, o)
            raws = raw_findings(ds, tree, self.c, self.versions, rel)
            self.add_findings(raws)
            for r in raws:
                try:
                    sigs.append(SIG.of(r)[2])
                except Og2Error:
                    pass
        if unread:
            raise Harness("; ".join(unread))
        return sigs

    # replay of committed cases

    def committed(self):
        d = os.path.join(self.tree, "testvm", "og2", "cases") if self.tree else ""
        out = []
        for f in sorted(os.listdir(d)) if d and os.path.isdir(d) else ():
            if f.endswith(".case"):
                doc = read_json(os.path.join(d, f)) or {}
                if doc.get("s3") and doc.get("unit") == self.unit and doc.get("direction") in DIRECTIONS:
                    out.append((doc.get("sig") or f[:-5], doc))
        return out[:int(self.params.get("replay_max", REPLAY_MAX))]

    def replay(self, tools, planter, disk):
        from . import sig as SIG
        rows = []
        for k, (s, doc) in enumerate(self.committed()):
            res = self.run_tree(doc["tree"], [doc["direction"]], f"replay{k}", tools, planter, disk)
            (st, irc, o), = res.values()
            if irc == 4:
                result = "skip"
            elif irc != 0:
                result = "error"
            else:
                got = set()
                for r in raw_findings(diffs_of(doc["direction"], o, doc["tree"]), doc["tree"], self.c,
                                      self.versions, ""):
                    try:
                        got.add(SIG.of(r)[2])
                    except Og2Error:
                        pass
                result = "fail" if s in got else "error" if nodes_unread(o) else "pass"
            rows.append({"sig": s, "kind": "vm-guest", "result": result, "unit": self.unit, "t": utc_now()})
        if rows:
            from . import append_jsonl
            append_jsonl(os.path.join(self.keep, "replay.jsonl"), rows)
        self.summary["replays"] = [(r["sig"], r["result"]) for r in rows]

    # the whole job

    def finish(self, verdict, why=None):
        self.summary.update(verdict=verdict, why=why, end=utc_now(), wall_s=round(self.clock() - self.start))
        write_json(os.path.join(self.keep, "guestrt.json"), self.summary)
        if why:
            print(f"{'HARNESS: ' if verdict == 'HARNESS' else ''}{why}", file=sys.stderr, flush=True)
        return 3 if verdict == "HARNESS" else 0

    def run(self):
        if not self.unit:
            return self.finish("HARNESS", f"guest: no S3 unit in target {self.job.get('target')!r} "
                                          f"(bb.tree.UNIT: {', '.join(C.NAMES)})")
        release = None
        try:
            tools = self.guest_tools()
            planter = self.planter()
            self.planter_sha = file_sha256(planter)
            disk = self.disk()
            if disk is None:
                return self.finish("not-covered", self.summary["not_covered"])
            self.port, release = self.layer.claim_port()
            self.summary["port"] = self.port
            self.replay(tools, planter, disk)
            seed = int(self.params.get("seed") or 0)
            dirs = [d for d in (self.params.get("directions") or DIRECTIONS) if d in DIRECTIONS]
            est = len(dirs) * DIR_EST_S
            limit = int(self.params.get("trees") or 0)
            k = 0
            while (not limit or k < limit) and self.clock() + est + MARGIN_S <= self.start + self.wall:
                t0 = self.clock()
                tree = C.generate(seed + k, self.unit)
                res = self.run_tree(tree, dirs, f"t{k}", tools, planter, disk)
                got = self.analyse(tree, res, f"t{k}")
                self.summary["trees"] += 1
                if got is False:
                    return self.finish("not-covered", self.summary["not_covered"])
                est = max(est // 2, self.clock() - t0)
                k += 1
                if not self.params.get("keep_dirs"):
                    shutil.rmtree(os.path.join(self.ram, f"t{k - 1}"), ignore_errors=True)
            self.say(f"{self.unit}: {self.summary['trees']} tree(s), {self.summary['directions']} direction(s), "
                     f"{self.summary['findings']} finding(s)")
            return self.finish("ran")
        except (Harness, Og2Error, OSError) as e:
            return self.finish("HARNESS", str(e))
        finally:
            if release:
                release()


def handler_main():
    """og2-host's handler for the guest class (hostrun's environment)."""
    job = read_json(os.environ["OG2_JOB"]) or {}
    return Runner(job, os.environ["OG2_KEEP"], os.environ["OG2_RAM"], os.environ.get("OG2_TREE") or "").run()


# --- og2 regress and og2 replay (OG2-11b's hooks) ------------------------------------------------------

def kind_of(rec):
    """"s3" for a SIG of the guest class's bb.tree.* targets, else None."""
    ts = [str(t or "") for t in (rec.get("targets") or ())] + [str(rec.get("target") or "")]
    if rec.get("kind") == "guest" and any(t.startswith("bb.tree.") for t in ts):
        return "s3"
    return None


def regress_one(sig, rec, tree, root=None):
    """og2 regress for an S3 SIG: the case committed as testvm/og2/cases/SIG.case (expect "fail":
    a fork finding's case goes with its fork item, never to a fixer; the next S3 job of its unit
    replays it).  The record (regress.json's shape), or None (not an S3 SIG)."""
    if not kind_of(rec):
        return None
    from .regress import input_of
    inp = input_of(sig, root)
    if not inp:
        raise Og2Error(f"{sig}: no case in findings/{sig}/input")
    doc = read_json(inp)
    if not (isinstance(doc, dict) and doc.get("s3") and doc.get("tree")):
        raise Og2Error(f"{sig}: {inp} is not an S3 case")
    dest = os.path.join(tree, "testvm", "og2", "cases", f"{sig}.case")
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    write_json(dest, dict(doc, sig=sig, expect="fail"))
    return {"sig": sig, "crate": None, "target": (rec.get("targets") or [None])[0], "arm": None,
            "fixture": os.path.relpath(dest, tree), "input": inp, "test": None, "tree": tree, "checked": False,
            "case": "s3", "vm": "guest",
            "note": "a fork finding: its case goes with the fork item (og2 fork-item), never to a fixer; "
                    "the next S3 job of its unit replays it (KEEP/replay.jsonl, kind vm-guest)"}


def replay_one(rec, tree, runner=None, root=None):
    """{result: skip, vm: guest} of an S3 SIG (rm.replay), or None: only a guest replays it."""
    if not kind_of(rec):
        return None
    return {"result": "skip", "vm": "guest",
            "why": "an S3 case: the next S3 job of its unit replays it in a guest (KEEP/replay.jsonl)"}


def replay_rows(keep):
    """KEEP/replay.jsonl's S3 rows."""
    return [r for r in read_jsonl(os.path.join(keep, "replay.jsonl")) if r.get("kind") == "vm-guest"]
