"""og2lib: OtterGrind2's library (docs/design/ottergrind2.md), imported by
testvm/og2/og2 (the controller's CLI) and testvm/og2/og2-host (the host
runner), each from its own directory.  Stdlib only; Python 3.10 or newer.
Nothing here imports t2lib at module level (og2-host runs from a host's
og2-wt with no t2 around); ledger.py reaches for it when it writes rows.

Modules (OG2-2 builds these; later steps add theirs):
- jobs.py      job classes, their reservations and catalogs; the job JSON
- lanes.py     the grind lanes (§7.1), the net's state, fit and placement
- budgets.py   per-source budgets, rebalance, cutoff and wall math (§8.4, §8.5)
- dispatch.py  `og2 dispatch`: plan (and --dry simulate) a cycle; live loop
- remote.py    ssh, rsync, pick-host and the host probe, injectable for tests
- wt.py        og2-wt: the cycle's frozen copy, its overlay, the leak guard
- hostrun.py   og2-host's job runner: dirs, pids, stop files, wall, result
- collect.py   pull jobs' results from the hosts into the controller's store
- sig.py       signatures (§5.2)
- findings.py  the findings store (findings.jsonl, findings/SIG/, known.tsv)
- dedup.py     raw findings -> SIG events and cN-findings.tsv
- forkitem.py  fork-item dirs and PROMPT.md (§5.5), t2-row items
- regress.py   `og2 regress`: a SIG's fixture and regression test in holt or rescue (§5.4)
- rm.py        `og2 replay`, the sweep, the replay and minimize host jobs (§5.3, §5.6)
- bundle.py    `og2 bundle`: a cycle's bundles and their HANDOFF.md (§5.6)
- local.py     overlaid copies, og2-replay builds and cargo test on the controller
- ledger.py    og2 rows in t2's ledger (§6)
- janitor.py   og2's janitor rows and the verdict its `fails` keep reads
- guard.py     tools by absolute path and their round sha256, the wrapper, plant and overlay guards
- plants.py    planted bugs, `og2 prove` (host and controller sides), the prove store, proofs.jsonl
- hostcheck.py `host-check` (OG2-1, §7.3): the hosts' probe, HOST.json, the fault-guest check

Roots (each overridable; tests never use the defaults):
  OG2_ROOT       ~/backotter-work/og2 on the controller (findings, locks, runs)
  OG2_HOST_ROOT  /bkoscratch/og2 on each host (runs/RUN/JOB, corpus, warm, ...)
  OG2_RAM        /mnt/bko-ram on each host (og2-RUN-JOB live dirs)
  OG2_WT         ~/backotter-work/og2-wt (the cycle's frozen copy, both sides)
"""

import hashlib
import json
import os
import re
import socket
import time

HERE = os.path.dirname(os.path.abspath(__file__))
OG2_DIR = os.path.dirname(HERE)            # testvm/og2
TESTVM = os.path.dirname(OG2_DIR)          # testvm
REPO = os.path.dirname(TESTVM)             # the checkout (or og2-wt)

ID_RE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,95}\Z")


class Og2Error(Exception):
    """A refusal or a usage problem, said to the user as is."""


# --- roots --------------------------------------------------------------------------

def _home():
    if hasattr(os, "geteuid") and os.geteuid() == 0 and os.environ.get("SUDO_USER") not in (None, "", "root"):
        try:
            import pwd
            return pwd.getpwnam(os.environ["SUDO_USER"]).pw_dir
        except (KeyError, ImportError):
            pass
    return os.path.expanduser("~")


def expand(p):
    if p is None:
        return None
    p = os.path.expandvars(p)
    if p == "~" or p.startswith("~/"):
        p = _home() + p[1:]
    return p


def og2_root():
    """The controller's store: OG2_ROOT, else ~/backotter-work/og2."""
    return expand(os.environ.get("OG2_ROOT") or "~/backotter-work/og2")


def host_root():
    """A host's og2 dir: OG2_HOST_ROOT, else /bkoscratch/og2."""
    return expand(os.environ.get("OG2_HOST_ROOT") or "/bkoscratch/og2")


def ram_root():
    return expand(os.environ.get("OG2_RAM") or "/mnt/bko-ram")


def wt_dir():
    return expand(os.environ.get("OG2_WT") or "~/backotter-work/og2-wt")


def mac_root():
    """t2's controller root (T2_MAC_ROOT, else ~/backotter-work/test2): its locks, beacon, ledger."""
    return expand(os.environ.get("T2_MAC_ROOT") or "~/backotter-work/test2")


# --- canonical JSON, digests, times ---------------------------------------------------

def canonical(o):
    return json.dumps(o, sort_keys=True, separators=(",", ":"), ensure_ascii=True)


def sha256_hex(data):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return hashlib.sha256(data).hexdigest()


def file_sha256(path):
    try:
        h = hashlib.sha256()
        with open(path, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 20), b""):
                h.update(chunk)
        return h.hexdigest()
    except (FileNotFoundError, NotADirectoryError, IsADirectoryError):
        return None


def utc_now(t=None):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() if t is None else t))


def utc_stamp(t=None):
    return time.strftime("%Y%m%dT%H%M%SZ", time.gmtime(time.time() if t is None else t))


def parse_utc(s):
    """Epoch seconds of 2026-12-20T15:00:00Z (or None)."""
    if not isinstance(s, str):
        return None
    m = re.match(r"(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)Z\Z", s)
    if not m:
        return None
    import calendar
    return calendar.timegm(tuple(int(x) for x in m.groups()) + (0, 0, 0))


def short_host():
    return socket.gethostname().split(".")[0]


# --- files ----------------------------------------------------------------------------

def read_json(path, default=None):
    try:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return default


def write_json(path, obj):
    """Atomically (temp then rename): og2's own files only."""
    d = os.path.dirname(path)
    if d:
        os.makedirs(d, exist_ok=True)
    tmp = f"{path}.tmp-{os.getpid()}"
    with open(tmp, "w", encoding="utf-8") as f:
        json.dump(obj, f, indent=1, sort_keys=True)
        f.write("\n")
    os.replace(tmp, path)


def append_jsonl(path, rows):
    d = os.path.dirname(path)
    if d:
        os.makedirs(d, exist_ok=True)
    with open(path, "a", encoding="utf-8") as f:
        for r in rows:
            f.write(canonical(r) + "\n")


def read_jsonl(path):
    """Every whole JSON object line of PATH (a torn last line is skipped)."""
    out = []
    try:
        with open(path, encoding="utf-8") as f:
            for line in f:
                line = line.strip()
                if not line:
                    continue
                try:
                    o = json.loads(line)
                except ValueError:
                    continue
                if isinstance(o, dict):
                    out.append(o)
    except OSError:
        pass
    return out


def pid_alive(pid):
    try:
        pid = int(pid)
    except (TypeError, ValueError):
        return False
    if pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def proc_argv(pid):
    """PID's argv, exactly as it was exec'd, or None (gone, a zombie, or not ours to read): Linux's
    /proc/PID/cmdline, and where there is no /proc (the Mac, a controller) the kernel's
    KERN_PROCARGS2, never ps's one line split at its spaces."""
    try:
        pid = int(pid)
    except (TypeError, ValueError):
        return None
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            parts = f.read().split(b"\0")
        if parts and parts[-1] == b"":
            parts.pop()
        return [x.decode(errors="replace") for x in parts] or None
    except OSError:
        if os.path.isdir("/proc/self"):
            return None
    import ctypes
    import ctypes.util
    import struct
    try:
        libc = ctypes.CDLL(ctypes.util.find_library("c"), use_errno=True)
        mib = (ctypes.c_int * 3)(1, 49, pid)              # CTL_KERN, KERN_PROCARGS2
        size = ctypes.c_size_t(0)
        if libc.sysctl(mib, 3, None, ctypes.byref(size), None, ctypes.c_size_t(0)) != 0 or size.value < 4:
            return None
        buf = ctypes.create_string_buffer(size.value)
        if libc.sysctl(mib, 3, buf, ctypes.byref(size), None, ctypes.c_size_t(0)) != 0:
            return None
    except (OSError, AttributeError):
        return None
    raw = buf.raw[:size.value]
    argc = struct.unpack_from("i", raw)[0]
    rest = raw[4:]
    at = rest.find(b"\0")                                 # the exec path, then NULs up to argv[0]
    if at < 0:
        return None
    while at < len(rest) and rest[at] == 0:
        at += 1
    argv = rest[at:].split(b"\0")[:argc]
    return [x.decode(errors="replace") for x in argv] if len(argv) == argc else None


def proc_zombie(pid):
    """True when PID has exited and waits to be reaped (a zombie), False when it runs, None when that
    can't be read: /proc/PID/stat's state, else (no /proc: the Mac) `ps -o stat=`."""
    try:
        pid = int(pid)
        with open(f"/proc/{pid}/stat", encoding="utf-8", errors="replace") as f:
            return f.read().rsplit(")", 1)[-1].split()[0] == "Z"
    except (OSError, IndexError, ValueError, TypeError):
        if os.path.isdir("/proc/self"):
            return None
    import subprocess
    try:
        r = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.SubprocessError):
        return None
    st = r.stdout.strip()
    return st.startswith("Z") if r.returncode == 0 and st else None


def check_id(kind, s):
    if not isinstance(s, str) or not ID_RE.match(s):
        raise Og2Error(f"{kind} {s!r}: letters, digits, '.', '_' and '-' only (at most 96)")
    return s


def parse_duration(s):
    """Seconds of "20m", "10h", "90s", "1h30m" or a plain number of seconds."""
    if isinstance(s, (int, float)):
        return float(s)
    s = str(s).strip()
    if re.fullmatch(r"\d+(\.\d+)?", s):
        return float(s)
    parts = re.findall(r"(\d+(?:\.\d+)?)([smhd])", s)
    if not parts or "".join(a + b for a, b in parts) != s:
        raise Og2Error(f"duration {s!r}: like 20m, 10h, 1h30m or seconds")
    mult = {"s": 1, "m": 60, "h": 3600, "d": 86400}
    return sum(float(a) * mult[b] for a, b in parts)
