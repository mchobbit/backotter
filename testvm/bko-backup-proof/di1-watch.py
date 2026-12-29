#!/usr/bin/env python3
"""DI1, run in the guest around one bko-backup run (di1-live.sh):

    setsid -f python3 -I /run/di1-watch.py CONF

It only gathers facts; di1-judge.py judges them on the host.  From its start
until /run/di1-watch.stop is there:

  - the kernel's own record (tracefs, a trace instance of its own) of every
    program started from a path with "bko" in it, and of every process named
    so that ended: none is missed, however short it lived;
  - every 20 ms, each bko-backup, bko-holt and rustic-bko process: what
    /proc/PID/exe is, and its SHA-256, read through /proc/PID/exe;
  - every 0.2 s, the run's copies in its private folder, reached through
    /proc/PID/root of bko-backup: each file's inode, size and mtime, and its
    SHA-256 whenever one of those is new.

With "swap" in CONF, once the run's `rustic-bko backup` has written "mib"
MiB (so the bundle was checked, and data is being copied), the bundle in
"dir" is replaced with the one in "from":

  files   as dpkg and rpm do: each new file written beside the old one under
          a temporary name and synced, then each renamed over the old one
  folder  as bko-backup's setup does: the whole new folder written beside the
          old one, the two exchanged in one step, the old one removed

"setup": a command tried first, while the run goes on (the new bundle's own
setup).  The facts go to /run/di1-watch.json, all times CLOCK_MONOTONIC in
seconds, as the trace's.  An error is a fact too ("errors"): the judge fails
on it.
"""
import ctypes
import glob
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time

READY, STOP, OUT = "/run/di1-watch.ready", "/run/di1-watch.stop", "/run/di1-watch.json"
TRACING = "/sys/kernel/tracing"
INSTANCE = TRACING + "/instances/di1"
WORK = "/run/bko-backup/work"
PROGRAMS = ("bko-backup", "bko-holt", "rustic-bko")
SUMS = "SHA256SUMS"
SUBS = ("backup", "check", "init", "cat", "snapshots", "tag", "dump", "list", "repair",
        "forget", "prune", "ls", "key", "run", "setup", "snapshot-layout", "luks-headers")

errors = []


def now():
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC) / 1e9


def put(path, text):
    with open(path, "w") as f:
        f.write(text)


def sha_of(f):
    h = hashlib.sha256()
    while True:
        b = f.read(1 << 20)
        if not b:
            return h.hexdigest()
        h.update(b)


def sha(path):
    with open(path, "rb") as f:
        return sha_of(f)


def installed(folder):
    """The bundle in FOLDER as it is now."""
    out = {"names": [], "files": {}, "sums": ""}
    try:
        out["names"] = sorted(os.listdir(folder))
        for n in PROGRAMS:
            out["files"][n] = sha(os.path.join(folder, n))
        with open(os.path.join(folder, SUMS)) as f:
            out["sums"] = f.read()
    except OSError as e:
        out["error"] = str(e)
    return out


def quick(folder):
    """Which files FOLDER holds, by inode, size and mtime: quicker than their
    sums, for a look while the backup runs."""
    return [[n, ident(os.lstat(os.path.join(folder, n)))] for n in sorted(os.listdir(folder))]


# --- the kernel's record ------------------------------------------------
def trace_start():
    if not os.path.isdir(TRACING + "/instances"):
        subprocess.run(["mount", "-t", "tracefs", "tracefs", TRACING], check=True)
    if os.path.isdir(INSTANCE):
        trace_remove()
    os.mkdir(INSTANCE)
    put(INSTANCE + "/trace_clock", "mono")
    put(INSTANCE + "/buffer_size_kb", "2048")
    ev = INSTANCE + "/events/sched/"
    put(ev + "sched_process_exec/filter", 'filename ~ "*bko*"')
    put(ev + "sched_process_exit/filter", 'comm ~ "*bko*"')
    put(ev + "sched_process_exec/enable", "1")
    put(ev + "sched_process_exit/enable", "1")
    put(INSTANCE + "/tracing_on", "1")


def trace_stop():
    """(execs, exits, how many events were lost)."""
    put(INSTANCE + "/tracing_on", "0")
    execs, exits, lost = [], [], 0
    with open(INSTANCE + "/trace", errors="replace") as f:
        for line in f:
            if "LOST" in line and "EVENTS" in line:
                lost += 1
            m = re.search(r"\s(\d+\.\d+): sched_process_exec: filename=(.*) pid=(\d+) old_pid=\d+", line)
            if m:
                execs.append({"t": float(m[1]), "file": m[2], "pid": int(m[3])})
                continue
            m = re.search(r"\s(\d+\.\d+): sched_process_exit: comm=(.*?) pid=(\d+)\b", line)
            if m:
                exits.append({"t": float(m[1]), "comm": m[2], "pid": int(m[3])})
    stats = glob.glob(INSTANCE + "/per_cpu/cpu*/stats")
    if not stats:
        raise OSError("the trace has no stats files")
    for p in stats:
        with open(p) as f:
            for line in f:
                k, _, v = line.partition(":")
                if k.strip() in ("overrun", "commit overrun", "dropped events"):
                    lost += int(v)
    return execs, exits, lost


def trace_remove():
    for e in ("exec", "exit"):
        put(f"{INSTANCE}/events/sched/sched_process_{e}/enable", "0")
    os.rmdir(INSTANCE)


# --- the processes --------------------------------------------------------
def stat_of(pid):
    """(comm, state, parent, start) of PID; None: gone."""
    try:
        with open(f"/proc/{pid}/stat", "rb") as f:
            s = f.read()
    except OSError:
        return None
    a, b = s.find(b"("), s.rfind(b")")
    rest = s[b + 2:].split()
    if a < 0 or len(rest) < 20:
        return None
    return s[a + 1:b].decode("utf-8", "replace"), rest[0].decode(), int(rest[1]), int(rest[19])


def alive(pid, start):
    p = stat_of(pid)
    return p is not None and p[3] == start and p[1] not in ("Z", "X", "x")


def ident(st):
    return f"{st.st_dev}:{st.st_ino}:{st.st_size}:{st.st_mtime_ns}"


class Sampler:
    def __init__(self):
        self.sums = {}      # an ident's SHA-256
        self.procs = {}     # (pid, start, program, ident): its record
        self.copies = {}    # (path in WORK, ident): when seen
        self.private = False
        self.samples = 0
        self.gap = 0.0
        self.last = None
        self.backup = None  # (pid, start) of `rustic-bko backup`

    def sum(self, path, idn):
        """The SHA-256 of the file PATH leads to, once, if it is still IDN's
        (a process may start another program meanwhile: the next sample)."""
        if idn in self.sums:
            return
        try:
            with open(path, "rb") as f:
                if ident(os.fstat(f.fileno())) == idn:
                    self.sums[idn] = sha_of(f)
        except OSError:
            pass            # gone meanwhile: the judge sees an ident with no sum

    def one(self, pid, st, t):
        """Process PID recorded; which of the programs it runs, if one."""
        comm, _, parent, start = st
        exe = f"/proc/{pid}/exe"
        try:
            at = os.readlink(exe)
            idn = ident(os.stat(exe))
            if os.readlink(exe) != at:
                return None     # between its fork and its exec: the next sample
        except OSError:
            return None
        name = os.path.basename(at.removesuffix(" (deleted)"))
        if name not in PROGRAMS:
            return None
        key = (pid, start, name, idn)
        r = self.procs.get(key)
        if r is None:
            r = {"pid": pid, "start": start, "parent": parent, "comm": comm, "name": name,
                 "exe": at, "ident": idn, "first": t, "sub": "", "help": False, "label": ""}
            try:
                with open(f"/proc/{pid}/cmdline", "rb") as f:
                    args = [a.decode("utf-8", "replace") for a in f.read().split(b"\0")[1:]]
                r["sub"] = next((a for a in args if a in SUBS), "")
                r["help"] = "--help" in args
            except OSError:
                pass
            try:
                with open(f"/proc/{pid}/attr/current", "rb") as f:
                    r["label"] = f.read().strip(b"\0\n ").decode("utf-8", "replace")
            except OSError:
                pass
            self.procs[key] = r
        r["last"] = t
        self.sum(exe, idn)
        if name != "bko-backup" and "/program-" in at:
            self.private = True
        if name == "rustic-bko" and r["sub"] == "backup" and not r["help"]:
            self.backup = (pid, start)
        return name

    def look_at_copies(self, pid, t):
        # Only once one of them runs: the whole bundle was checked by then,
        # so none is still being written.
        base = f"/proc/{pid}/root{WORK}"
        try:
            folders = [d for d in os.listdir(base) if d.startswith("program-")]
        except OSError:
            return
        for d in folders:
            try:
                for n in os.listdir(f"{base}/{d}"):
                    p = f"{base}/{d}/{n}"
                    idn = ident(os.lstat(p))
                    c = self.copies.setdefault((f"{d}/{n}", idn), {"first": t})
                    c["last"] = t
                    self.sum(p, idn)
            except OSError:
                continue    # removed as the run ends

    def sample(self):
        t = now()
        if self.last is not None:
            self.gap = max(self.gap, t - self.last)
        self.last = t
        self.samples += 1
        backups = []
        for p in os.listdir("/proc"):
            if not p.isdigit():
                continue
            st = stat_of(int(p))
            # (A program started by its open file is named by a number.)
            if st is None or not (st[0] in PROGRAMS or st[0].isdigit()):
                continue
            if self.one(int(p), st, t) == "bko-backup":
                backups.append(int(p))
        # (Less often: a look must not hold up the run's own unmount.)
        if self.private and self.samples % 10 == 0:
            for p in backups:
                self.look_at_copies(p, t)

    def written(self):
        """What `rustic-bko backup` has written, in bytes; 0: none runs."""
        if self.backup is None or not alive(*self.backup):
            return 0
        try:
            with open(f"/proc/{self.backup[0]}/io") as f:
                return next((int(line.split()[1]) for line in f if line.startswith("wchar:")), 0)
        except OSError:
            return 0


# --- the replacement --------------------------------------------------------
def new_file(src, dst, mode):
    with open(src, "rb") as i, open(dst, "xb") as o:
        shutil.copyfileobj(i, o, 1 << 20)
        os.fchmod(o.fileno(), mode)
        o.flush()
        os.fsync(o.fileno())


def sync_folder(d):
    fd = os.open(d, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def swap_files(c, folder):
    new = [(c["sums"], SUMS, 0o644)] + [(os.path.join(c["from"], n), n, 0o755) for n in PROGRAMS]
    for src, n, mode in new:
        new_file(src, os.path.join(folder, n + ".dpkg-new"), mode)
    for _, n, _ in new:
        os.rename(os.path.join(folder, n + ".dpkg-new"), os.path.join(folder, n))
    sync_folder(folder)


def beside(folder):
    return os.path.join(os.path.dirname(folder), f".{os.path.basename(folder)}.new")


def swap_folder(c, folder):
    b = beside(folder)
    os.mkdir(b, 0o755)
    for n in PROGRAMS:
        new_file(os.path.join(c["from"], n), os.path.join(b, n), 0o755)
    new_file(c["sums"], os.path.join(b, SUMS), 0o644)
    sync_folder(b)
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.renameat2(-100, os.fsencode(b), -100, os.fsencode(folder), 2) != 0:   # AT_FDCWD, RENAME_EXCHANGE
        e = ctypes.get_errno()
        raise OSError(e, "renameat2: " + os.strerror(e))
    sync_folder(os.path.dirname(folder))
    shutil.rmtree(b)


def swap(c, folder, was, pid, start, r):
    """R, the facts, is filled in as they come.  WAS: what FOLDER held as the
    run began (`quick`)."""
    try:
        r["as_it_was"] = quick(folder) == was
        if c.get("setup"):
            i = os.stat(folder).st_ino
            s = {"start": now()}
            r["setup"] = s
            p = subprocess.run(c["setup"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, timeout=300)
            s["rc"] = p.returncode
            s["said"] = p.stdout.decode("utf-8", "replace")[-2000:]
            s["alive"] = alive(pid, start)
            s["end"] = now()
            s["same"] = os.stat(folder).st_ino == i and quick(folder) == was
            s["beside"] = os.path.lexists(beside(folder))
        r["start"] = now()
        {"files": swap_files, "folder": swap_folder}[c["how"]](c, folder)
        r["end"] = now()
        # Looked at after the last rename: the backup still ran then.
        r["alive"] = alive(pid, start)
        r["after"] = installed(folder)
    except Exception as e:  # noqa: BLE001  (whatever it is, the judge fails on it)
        r["error"] = f"{type(e).__name__}: {e}"


def main():
    with open(sys.argv[1]) as f:
        conf = json.load(f)
    folder, c = conf["dir"], conf.get("swap")
    out = {"dir": os.path.realpath(folder), "work": WORK, "from": c and c["from"], "errors": errors,
           "installed_start": installed(folder), "swap": None, "execs": [], "exits": [], "lost": None}
    traced = False
    try:
        trace_start()
        traced = True
    except (OSError, subprocess.SubprocessError) as e:
        errors.append(f"no trace of the programs started: {e}")
    s, t, was = Sampler(), None, quick(folder) if c else None
    out["from_t"] = now()
    s.sample()
    put(READY, "")
    while not os.path.exists(STOP):
        try:
            s.sample()
            if c and t is None:
                w = s.written()
                if w >= c["mib"] << 20:
                    out["swap"] = {"how": c["how"], "trigger": now(), "written": w, "pid": s.backup[0]}
                    t = threading.Thread(target=swap, args=(c, folder, was, *s.backup, out["swap"]), daemon=True)
                    t.start()
        except Exception as e:  # noqa: BLE001
            errors.append(f"sampling: {type(e).__name__}: {e}")
            if len(errors) > 20:
                break
        time.sleep(0.02)
    out["to_t"] = now()
    if t is not None:
        t.join(120)
        if t.is_alive():
            errors.append("the replacement hadn't ended when the run had")
    if traced:
        try:
            out["execs"], out["exits"], out["lost"] = trace_stop()
        except (OSError, ValueError) as e:
            errors.append(f"the trace couldn't be read: {e}")
        try:
            trace_remove()
        except OSError:
            pass            # the next watcher does it
    out["installed_end"] = installed(folder)
    out["beside_end"] = os.path.lexists(beside(folder))
    out["samples"], out["gap"] = s.samples, s.gap
    out["procs"] = [{**r, "sum": s.sums.get(r["ident"])} for r in s.procs.values()]
    out["copies"] = [{"path": p, "ident": i, "sum": s.sums.get(i), **v} for (p, i), v in s.copies.items()]
    with open(OUT + ".new", "w") as f:
        json.dump(out, f, indent=1)
    os.rename(OUT + ".new", OUT)


main()
