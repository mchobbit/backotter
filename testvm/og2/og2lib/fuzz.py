"""S1: the `fuzz` job class, its corpora and the per-target index (ottergrind2.md §4.1, §5.1, §5.3,
§7.2, §7.3, §8.5, §17.1; milestone 0, built on OG2-4's fuzz/og2-fuzz and og2-targets).

Host job `fuzz` (jobs.BUILT; og2-host's handler: handler_main).  Target CRATE.NAME (holt.json,
rescue.time, S2's holt.prop_bytes; a plant's holt/json reads the same), in OG2_TREE (og2-wt, or a
patch plant's copy), through TREE/testvm/og2/fuzz/og2-fuzz:
  1. Cargo.lock and its vendored crates (HOST_ROOT/vendor/fuzz-LOCKSHA, §7.3's one fetch; LOCKSHA
     from the lock's packages with a source only: lock_sha(), `og2-fuzz vendor-dir`), else HARNESS.
     Cargo runs offline on NIGHTLY (params.toolchain), in the warm dir HOST_ROOT/warm/fuzz-TOOLCHAIN (a
     plant's: fuzz-TOOLCHAIN-plant, so a plant never rebuilds og2-wt's), cargo from OG2_CARGO_BIN
     (default ~/.cargo/bin) first on PATH.
  2. `og2-fuzz build NAME` (debug assertions, ASan: cargo fuzz's default sanitizer, which is how
     the S6 plant s6-lzma-asan is found); a failure is HARNESS.
  3. The live corpus RAM/fz/corpus: a copy of this host's corpus HOST_ROOT/corpus/TARGET/ (§5.1:
     the master on MASTER_HOST, chopin; every other host holds a copy the controller refreshes),
     read under a shared flock (HOST_ROOT/corpus/.locks/TARGET.lock); on the master host, a
     master that took inputs from other hosts since its last cmin (.meta/TARGET.merged newer than
     .meta/TARGET.cmin), or one over CORPUS_CAP, is cmin'd in place first (`og2-fuzz cmin`,
     exclusive flock): §4.1's "cmin adds new inputs to the master on Chopin", between windows.
     The seeds (og2-replay seeds, built on local.STABLE as rm.py's; one that does not build or
     run is HARNESS, never a job without its seeds) go in RAM/fz/seeds, a second corpus
     dir libFuzzer reads and never writes; json and layout drop seeds over 1 MiB (MAX_LEN).
  4. `og2-fuzz run NAME RAM/fz SECONDS`: -max_total_time up to the wall less END_MARGIN_S,
     -max_len for json and layout, -timeout and -rss_limit_mb (params timeout_s, rss_mb;
     og2-fuzz's 30 s and 2048 MiB by default, under the class's 2.5 GiB), the known-panic hook's
     OG2_JOB_DIR; with FORK (params.fork, else TREE/testvm/og2/fuzz/fork.conf, OG2-1's answer when
     cargo-fuzz builds panic=abort; capped at the job's slots): -fork=N -ignore_crashes=1.
     libFuzzer ends at its first crash, so without fork it is run again, on the corpus it has grown,
     for what is left of the wall (grind(); §4.1 "After a finding"):
       - a panic or an oracle's finding, once recorded, goes in RAM/fz/sites.tsv, which og2-targets'
         hook (targets/src/sites.rs) reads: it is survived and counted from then on, by its file, line
         and column, message and own frames, so any other bug still ends a run and is recorded;
       - what no hook survives (a stack overflow, an OOM, ASan's, a timeout, an abort) can end every
         run: a corpus or seed file that does it while the corpus is read, and the corpus unit such
         a repeat was mutated from, leave this job's copies; BARREN_CAP runs in a row that found
         nothing new and fuzzed for less than their start took end the job (ended_by "repeat"), as
         do RESTART_CAP restarts.  Waiting between runs would only spend the slot: there is none.
     With fork libFuzzer itself goes on past its crashes: one run, no restart.
     A plant job (job.json `prove`: the plant's expect) ends at the finding it is for (ended_by
     "proved"), once the hook has caught as many known sites as expect asks for, and at no other.
  5. Findings: a run's crash-, timeout-, oom- or leak- artifact, its report the run's log.  A new one
     (by its site's KEY; without one, its SIG) is a raw crash finding (sig.py parses it: an
     OG2-FINDING line is an oracle finding) in KEEP/findings.jsonl at once: its first input in
     KEEP/artifacts/fuzz/, a replay line, its place, and run once more alone (`og2-fuzz rerun`,
     RERUN_TOTAL_S in all) for a report of its own; one that does not crash again keeps the log's.
     The same again only adds to its count (with the hook's hits); its input is dropped.  A report
     matching a known.tsv panic row: the hook should have caught it, the job is HARNESS at once and
     its corpus not merged.  With fork: each artifact (at most RERUN_CAP), one finding per SIG, and
     a known one counts in known-hits.tsv instead.
  6. KEEP/known-hits.tsv and KEEP/known/ (the hook's, or fork mode's), KEEP/artifacts/fuzz-weak/
     (weak.tsv, low-priority refusals: recorded, not findings).
  7. Not a plant, not stopped: the run's new corpus units (files libFuzzer added to RAM/fz/corpus)
     join the host's corpus (exclusive flock) and KEEP/corpus-new/ (the controller streams those
     to the master); a host copy over CORPUS_CAP is cmin'd in place.
  8. KEEP/artifacts/fuzz.json: cov at the first INITED and the most reached, ft, corp, execs,
     exec/s, new units, the corpus' count and bytes, crashes, SIGs, known hits (known_caught: the
     hook's alone), weak, cmin; the slot's time: fuzz_s (from INITED on, all runs), start_s (cargo and
     reading the corpus), rerun_s, unused_s (the wall left when it ended early); restarts, each run
     (runs) and what ended the job (ended_by): wall, stop, proved, repeat, restarts, known, unknown.
Exit 0 when it ran (findings make the job FAIL), 3 a harness problem (HARNESS also when findings came
first: they are kept); a stop (SIGINT or SIGTERM), during a run or between two, ends the fuzzer, skips
the reruns and the merge, and keeps what the job has.

Controller:
  WorkHook   dispatch's `work` for fuzz units (chain() puts it in front of rm's and s6's): every
             fuzz target of an item first gets FLOOR_SH slot-hours a window (§4.1: "at least 2
             per target"; less when the item's share is smaller), then only targets whose cov
             still rose in one of their last RISING_JOBS jobs (none rising: all, in rotation).
             §17.1's rebalance moves slots between targets only; this is it.
  absorb     `og2 collect`: each fuzz job's artifacts/fuzz.json into OG2_ROOT/fuzz/index.json
             (per target: jobs, slot-hours, cov history and end point, rising, corpus count and
             bytes, the master's generation and each host's), once a job, plant jobs never.
  merge_back `og2 collect` (pulling): each job's KEEP/corpus-new/ from a host that is not the
             master streamed into the master (ssh HOST tar c | ssh chopin tar x, nothing stored
             on the controller, §5.1); the master's generation then goes up.
  refresh    dispatch, before a fuzz job starts on a host that is not the master: when the
             master's generation is newer than the host's copy, the master streamed over it.
  table      `og2 fuzz-table`: per target the windows, slot-hours and the hours really fuzzed in them,
             restarts, jobs that ended early (repeat, restarts), cov end point, rising, new SIGs
             (runs/*/new-sigs.json), crashes and known hits: §17.1's data table's inputs.
"""

import fcntl
import glob
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import time

from . import (Og2Error, append_jsonl, host_root, og2_root, read_json, read_jsonl, sha256_hex, short_host,
               utc_now, write_json)
from . import local as LC
from . import sig as SIG

NIGHTLY = "nightly-2026-10-31"        # §2.16, §7.2 (san.py's too)
MASTER_HOST = "chopin"                # §5.1: the merged corpora's master
CORPUS_CAP = 200 << 20                # §5.1: cmin'd, cap 200 MiB a target
MAX_LEN = {"json": 1 << 20, "layout": 1 << 20}     # §4.1; og2-fuzz maxlen(), registry.rs
ARTIFACT_KINDS = ("crash", "timeout", "oom", "leak")
RERUN_CAP = 20                        # artifacts rerun a job
RUN_INPUT_S = 1800                    # run_input: it may have to build first
RERUN_TOTAL_S = 240                   # their time in all
END_MARGIN_S = 30                     # the fuzzer stops this long before the wall
MIN_FUZZ_S = 60
RESTART_MIN_S = 30                    # less than this left of the wall: no restart
RESTART_CAP = 200                     # restarts a job, whatever they brought
BARREN_CAP = 5                        # runs in a row with nothing new and less fuzzing than starting
BARREN_LOAD = 0.25                    # what a run counts there that got a crashing file out of the corpus
START_FLOOR_S = 5                     # a start counts as this long at least there
FRESH_CAP = 3                         # findings of one place (or, with none, of one class) that count as new there;
                                      # and the messages of one place before the place itself is survived
RUNS_KEPT = 60                        # fuzz.json's `runs`
POLL_S = 0.5
RELAY_S = 5                           # a stop is passed on to the fuzzer again this often
CMIN_CAP_S = 300
FLOOR_SH = 2.0                        # §4.1: at least 2 slot-hours a target a cycle
RISING_JOBS = 2
EXCERPT_LINES = 400
INDEX_JOBS = 60                       # job rows kept per target


class Harness(Exception):
    """A harness problem: the job is HARNESS (exit 3), the reason said."""


# --- names, paths, env ------------------------------------------------------------------------

def split_target(target):
    """("holt", "json") of holt.json or holt/json."""
    t = str(target or "").replace("/", ".")
    c, _, name = t.partition(".")
    if c not in ("holt", "rescue") or not re.fullmatch(r"[a-z0-9_]+", name or ""):
        raise Og2Error(f"fuzz target {target!r}: holt.NAME or rescue.NAME")
    return c, name


def corpus_root():
    return os.path.join(host_root(), "corpus")


def corpus_dir(target):
    return os.path.join(corpus_root(), target)


def lock_path(target):
    return os.path.join(corpus_root(), ".locks", f"{target}.lock")


def meta_path(target, what):
    return os.path.join(corpus_root(), ".meta", f"{target}.{what}")


def fuzz_dir(tree):
    return os.path.join(tree, "testvm", "og2", "fuzz")


def script(tree):
    return os.path.join(fuzz_dir(tree), "og2-fuzz")


def lock_sha(tree):
    """LOCKSHA (§7.3) of TREE's fuzz/Cargo.lock, None without one: the first 16 hex of the sha256 of its
    vendored packages, one line "NAME VERSION SOURCE CHECKSUM" each (those with a source; "-" for no
    checksum), sorted by byte.  The path packages are left out: a holt or rescue version (a bump, a
    plant copy's +og2plant) keeps the name.  og2-fuzz's lock_sha is the same."""
    try:
        with open(os.path.join(fuzz_dir(tree), "Cargo.lock"), encoding="utf-8") as f:
            text = f.read()
    except OSError:
        return None
    rows, pkg = [], None
    for line in text.split("\n") + ["["]:
        if line.startswith("["):
            if pkg and pkg.get("source"):
                rows.append(" ".join((pkg.get("name", ""), pkg.get("version", ""), pkg["source"],
                                      pkg.get("checksum") or "-")) + "\n")
            pkg = {} if line == "[[package]]" else None
        m = re.match(r'(name|version|source|checksum) = "(.*)"\Z', line)
        if m and pkg is not None:
            pkg[m.group(1)] = m.group(2)
    return sha256_hex(b"".join(sorted(r.encode() for r in rows)))[:16]


def vendor_dir(tree):
    s = lock_sha(tree)
    return os.path.join(host_root(), "vendor", f"fuzz-{s}") if s else None


def warm_dir(toolchain=NIGHTLY):
    return os.path.join(host_root(), "warm", f"fuzz-{toolchain}")


def master_host():
    return os.environ.get("OG2_CORPUS_MASTER") or MASTER_HOST


cargo_bin = LC.cargo_bin


def symbolizer():
    """What ASan names a stack's frames with: llvm-symbolizer, a versioned one, else addr2line; None: none here.
    ASan itself looks for the first name only, and a stack overflow without frames has the SIG of every other."""
    dirs = os.environ.get("PATH", "").split(os.pathsep)
    old = sorted((p for d in dirs if d for p in glob.glob(os.path.join(d, "llvm-symbolizer-[0-9]*"))),
                 key=lambda p: int(re.sub(r"\D.*", "", p.rsplit("-", 1)[1]) or 0), reverse=True)
    return (os.environ.get("ASAN_SYMBOLIZER_PATH") or shutil.which("llvm-symbolizer") or (old[0] if old else None)
            or shutil.which("addr2line"))


def fuzz_env(tree, toolchain=NIGHTLY, vendor=None):
    """og2-fuzz's environment: the nightly, the warm target dir, offline with the vendored crates, ASan's symbolizer."""
    env = {"OG2_NIGHTLY": toolchain, "CARGO_TARGET_DIR": warm_dir(toolchain), "CARGO_NET_OFFLINE": "true",
           "RUST_BACKTRACE": "1", "OG2_HOST_ROOT": host_root()}
    v = vendor or vendor_dir(tree)
    if v and os.path.isdir(v):
        env["OG2_VENDOR"] = v
    cb = cargo_bin()
    if os.path.isdir(cb):
        env["PATH"] = cb + os.pathsep + os.environ.get("PATH", "/usr/bin:/bin")
    sym = symbolizer()
    if sym:
        env["ASAN_SYMBOLIZER_PATH"] = sym
    return env


# --- one input in the fuzz build (rm.py: replay and minimize) ----------------------------------------

def detected(kind, cls):
    """True for a crash only a fuzz build shows (KIND and CLS a finding's): ASan's memory errors, LSan's leaks,
    libFuzzer's OOM and timeout.  A stack overflow (asan-stack-overflow) ends any build."""
    c = cls or ""
    return kind == "crash" and (c in ("oom", "timeout", "leak") or (c.startswith("asan-") and c != "asan-stack-overflow"))


def lacks(tree):
    """Why the fuzz build can't run here, or None: the nightly, cargo-fuzz and TREE's vendored crates (§7.3)."""
    home = os.path.expanduser(os.environ.get("RUSTUP_HOME") or "~/.rustup")
    if not glob.glob(os.path.join(glob.escape(home), "toolchains", NIGHTLY + "-*")):
        return f"no {NIGHTLY} here"
    if not os.path.isfile(os.path.join(cargo_bin(), "cargo-fuzz")):
        return "no cargo-fuzz here"
    v = vendor_dir(tree)
    return None if v and os.path.isdir(v) else f"no vendored crates {v} here"


def run_input(tree, target, path, runner, fuzz=None):
    """One input through TARGET's fuzz build, where the finding was made (TREE: an overlaid copy): local.run_input's
    ("pass" | "fail" | "error", output)."""
    rc, out = runner.cmd([fuzz or script(tree), "rerun", target, path], env=fuzz_env(tree), timeout=RUN_INPUT_S)
    if SIG.parse(out):
        return "fail", out
    return "pass" if rc == 0 else "error", out


def fork_n(tree, params, slots=1):
    """libFuzzer's -fork=N for this job: 0 (the known-panic hook) unless params.fork or fork.conf."""
    n = params.get("fork")
    if n is None:
        try:
            with open(os.path.join(fuzz_dir(tree), "fork.conf"), encoding="utf-8") as f:
                n = next((ln.split("#")[0].strip() for ln in f if ln.split("#")[0].strip()), "0")
        except OSError:
            n = 0
    try:
        n = int(n)
    except (TypeError, ValueError):
        raise Harness(f"fuzz/fork.conf or params.fork {n!r}: a number")
    return max(0, min(n, max(1, int(slots))))


# --- libFuzzer's output ------------------------------------------------------------------------

_STAT = re.compile(r"\b(cov|ft|corp|exec/s|rss):?\s+(\d+)")
_PULSE = re.compile(r"^#(\d+)[:\s]")
_FINAL = re.compile(r"^stat::(\w+):\s+(\d+)")


def parse_stats(log):
    """{cov_init, cov, ft, corp, execs, exec_s, rss_mb, new_units, done}: libFuzzer's numbers (also -fork's
    `#N: cov: ...` lines); None where the log has none."""
    out = {"cov_init": None, "cov": None, "ft": None, "corp": None, "execs": None, "exec_s": None,
           "rss_mb": None, "new_units": None, "done": False}
    for line in (log or "").splitlines():
        m = _FINAL.match(line)
        if m:
            k, v = m.group(1), int(m.group(2))
            if k == "number_of_executed_units":
                out["execs"] = v
            elif k == "average_exec_per_sec":
                out["exec_s"] = v
            elif k == "new_units_added":
                out["new_units"] = v
            elif k == "peak_rss_mb":
                out["rss_mb"] = v
            continue
        if "Done " in line and " runs in " in line:
            out["done"] = True
        p = _PULSE.match(line)
        if not p or "cov" not in line:
            continue
        got = {k: int(v) for k, v in _STAT.findall(line)}
        if "cov" not in got:
            continue
        if out["cov_init"] is None and ("INITED" in line or ": cov:" in line):
            out["cov_init"] = got["cov"]
        out["cov"] = got["cov"]
        for k, o in (("ft", "ft"), ("corp", "corp"), ("exec/s", "exec_s"), ("rss", "rss_mb")):
            if k in got:
                out[o] = got[k]
        if out["execs"] is None or int(p.group(1)) > out["execs"]:
            out["execs"] = int(p.group(1))
        if "DONE" in line:
            out["done"] = True
    return out


_START = ("panicked at ", "ERROR: AddressSanitizer", "ERROR: LeakSanitizer", "ERROR: libFuzzer", SIG.MARK,
          "has overflowed its stack", "==ERROR")


def excerpt(text, n=EXCERPT_LINES):
    """The report part of a log: from a few lines before its first crash line, N lines."""
    lines = (text or "").splitlines()
    first = next((i for i, ln in enumerate(lines) if any(s in ln for s in _START)), None)
    if first is None:
        return "\n".join(lines[-n:])
    return "\n".join(lines[max(0, first - 5):first - 5 + n if first >= 5 else n])


_INITED = re.compile(rb"\tINITED|^#\d+: cov:", re.M)     # the corpus is read: plain, -fork
_BASE_UNIT = re.compile(r"base unit: ([0-9a-f]{40})")


def report_id(report):
    """(SIG or None, class) of a crash REPORT; the class: panic, timeout, oom, asan-KIND, ..., oracle."""
    try:
        raw, fields, s = SIG.of({"kind": "crash", "report": report})
    except Og2Error:
        return None, "?"
    return s, fields.get("class") if raw["kind"] == "crash" else raw["kind"]


def artifacts(adir):
    """[(kind, path)] of libFuzzer's artifacts in ADIR, oldest first (slow-unit- ones left out)."""
    out = []
    try:
        names = os.listdir(adir)
    except OSError:
        return out
    for n in names:
        kind = n.split("-", 1)[0]
        p = os.path.join(adir, n)
        if kind in ARTIFACT_KINDS and "-" in n and os.path.isfile(p):
            out.append((os.path.getmtime(p), n, kind, p))
    return [(k, p) for _, _, k, p in sorted(out)]


# --- known panics (known.tsv's panic rows; fork mode, where the hook cannot catch) -------------------

def known_rows(tree):
    rows = []
    try:
        with open(os.path.join(tree, "testvm", "og2", "known.tsv"), encoding="utf-8") as f:
            for ln in f:
                if not ln.strip() or ln.startswith("#"):
                    continue
                c = ln.rstrip("\n").split("\t")
                if len(c) != 6 or c[2] == "-":
                    continue
                line = c[3]
                at = ("any", None) if line in ("-", "") else ("text", line[1:].strip()) if line.startswith("=") \
                    else ("num", int(line)) if line.isdigit() else None
                if at:
                    rows.append({"file": c[2], "line": at, "message": "" if c[4] == "-" else c[4], "status": c[1],
                                 "place": f"{c[2]}:{line}" if at[0] == "num" else f"{c[2]}: {at[1]}" if at[0] == "text"
                                 else c[2]})
    except OSError:
        pass
    return rows


def same_file(loc, row_file):
    """known.rs same_file: a panic's file (absolute, or from the workspace) is ROW_FILE (from the repo root)."""
    loc = loc.replace("\\", "/")
    return loc == row_file or loc.endswith("/" + row_file) or (not loc.startswith("/") and row_file.endswith("/" + loc))


def panic_place(report):
    """(file, line, message) of a report's Rust panic, or None."""
    lines = (report or "").splitlines()
    for i, ln in enumerate(lines):
        if "panicked at " not in ln:
            continue
        rest = ln.split("panicked at ", 1)[1]
        if rest.startswith("'") and "', " in rest[1:]:
            msg, place = rest[1:].rsplit("', ", 1)
        else:
            place, msg = rest.rstrip(":"), []
            for x in lines[i + 1:]:
                if not x or x.startswith(("note:", "stack backtrace", "==", "thread '")):
                    break
                msg.append(x)
            msg = "\n".join(msg)
        parts = place.strip().rsplit(":", 2)
        if len(parts) == 3 and parts[1].isdigit():
            return parts[0], int(parts[1]), msg
        return None
    return None


def known_match(report, rows, tree):
    """The known.tsv panic row REPORT's panic matches (known.rs matching()), or None."""
    pp = panic_place(report)
    if not pp:
        return None
    file, line, msg = pp
    for r in rows:
        if not (same_file(file, r["file"]) and msg.startswith(r["message"])):
            continue
        kind, v = r["line"]
        if kind == "any" or (kind == "num" and v == line):
            return r
        if kind == "text":
            p = file if os.path.isabs(file) and os.path.isfile(file) else os.path.join(tree, r["file"])
            try:
                with open(p, encoding="utf-8", errors="replace") as f:
                    src = f.read().splitlines()
                if 0 < line <= len(src) and src[line - 1].strip() == v:
                    return r
            except OSError:
                pass
    return None


def write_known_hits(keep, *hits):
    """KEEP/known-hits.tsv (known.rs's format) of HITS, each {place: [count, message, first input rel]}: the
    hook's, then the crashes matched afterwards.  No file without any."""
    if not any(hits):
        return
    p = os.path.join(keep, "known-hits.tsv")
    with open(p + ".tmp", "w", encoding="utf-8") as f:
        f.write("# count\tplace\tmessage\tfirst input (in the job dir)\n")
        for h in hits:
            for place, (n, msg, first) in sorted(h.items()):
                f.write(f"{n}\t{place}\t{msg}\t{first}\n")
    os.replace(p + ".tmp", p)


def tsv_rows(path):
    """The columns of PATH's lines, comments and blank lines left out; [] with no file."""
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return [ln.rstrip("\n").split("\t") for ln in f if ln.strip() and not ln.startswith("#")]
    except OSError:
        return []


def remove(path):
    try:
        os.remove(path)
    except OSError:
        pass


# --- the corpus on a host ---------------------------------------------------------------------------

class Flock:
    def __init__(self, path, exclusive):
        self.path, self.ex = path, exclusive
        self.fd = None

    def __enter__(self):
        os.makedirs(os.path.dirname(self.path), exist_ok=True)
        self.fd = os.open(self.path, os.O_RDWR | os.O_CREAT, 0o644)
        fcntl.flock(self.fd, fcntl.LOCK_EX if self.ex else fcntl.LOCK_SH)
        return self

    def __exit__(self, *a):
        fcntl.flock(self.fd, fcntl.LOCK_UN)
        os.close(self.fd)


def dir_stats(d):
    """(files, bytes) of D's regular files (not recursive)."""
    n = b = 0
    try:
        for e in os.scandir(d):
            if e.is_file(follow_symlinks=False):
                n += 1
                b += e.stat().st_size
    except OSError:
        pass
    return n, b


def _files(d):
    try:
        return {e.name for e in os.scandir(d) if e.is_file(follow_symlinks=False)}
    except OSError:
        return set()


def _mtime(p):
    try:
        return os.path.getmtime(p)
    except OSError:
        return None


def touch(p):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "a"):
        pass
    os.utime(p, None)


def master_due(target):
    """Why the master wants a cmin before this job (None: it doesn't)."""
    merged, cmin = _mtime(meta_path(target, "merged")), _mtime(meta_path(target, "cmin"))
    if merged is not None and (cmin is None or merged > cmin):
        return "inputs merged in from other hosts since its last cmin"
    if dir_stats(corpus_dir(target))[1] > CORPUS_CAP:
        return f"over {CORPUS_CAP >> 20} MiB"
    return None


# --- the job ----------------------------------------------------------------------------------------

class Job:
    def __init__(self, job, keep, ram, tree, runner=None, clock=time.time, binp=None):
        self.job, self.keep, self.ram, self.tree = job, keep, ram, tree
        self.runner = runner or LC.Runner()
        self.clock = clock
        self.binp = binp
        self.p = dict(job.get("params") or {})
        self.target = str(job["target"]).replace("/", ".")
        self.crate, self.name = split_target(self.target)
        self.plant = bool(job.get("plant"))
        self.toolchain = self.p.get("toolchain") or NIGHTLY
        self.t0 = clock()
        self.end = self.t0 + int(job.get("wall_s") or 3600) - END_MARGIN_S
        self.stop = False
        self.relay = None                              # passes a stop on to the fuzzer (handler_main)
        self.raws = []                                 # the raw findings, in the order they came
        self.ids = {}                                  # a site's KEY, or a SIG: its raw finding
        self.rows = {}                                 # sites.tsv: KEY or SITE -> its raw finding
        self.groups = {}                               # a SITE, or a class: how many findings it gave
        self.known, self.missed = {}, {}               # known.tsv hits: the hook's, crashes matched afterwards
        self.rerun_left = RERUN_TOTAL_S
        self.rec = {"cls": "fuzz", "target": self.target, "toolchain": self.toolchain, "plant": self.plant,
                    "host": short_host(), "job": job.get("job"), "run": job.get("run"), "t": utc_now()}

    # --- steps ---

    def env(self, **extra):
        e = fuzz_env(self.tree, self.toolchain)
        if self.plant:                                 # a copy of its own, built once: never on the host's SSD
            e["CARGO_TARGET_DIR"] = self.warm("fuzz")
        if self.p.get("timeout_s"):
            e["OG2_TIMEOUT"] = str(int(self.p["timeout_s"]))
        if self.p.get("rss_mb"):
            e["OG2_RSS_MB"] = str(int(self.p["rss_mb"]))
        e.update({k: str(v) for k, v in extra.items()})
        return e

    def warm(self, name):
        """A build dir: the host's warm one, a plant job's own in its RAM dir (its reservation has the room)."""
        return os.path.join(self.ram, "warm", name) if self.plant else os.path.join(host_root(), "warm", name)

    def cmd(self, argv, timeout, **extra):
        return self.runner.cmd(argv, env=self.env(**extra), timeout=max(10, int(timeout)))

    def check_inputs(self):
        fz = script(self.tree)
        if not os.path.isfile(fz):
            raise Harness(f"no {fz} (og2-wt or the plant copy lacks testvm/og2/fuzz)")
        if lock_sha(self.tree) is None:
            raise Harness("no testvm/og2/fuzz/Cargo.lock: OG2-1's fetch commits it (§7.3); nothing builds offline")
        v = vendor_dir(self.tree)
        if not os.path.isdir(v):
            raise Harness(f"no vendored crates {v} for this Cargo.lock (§7.3 step 3: a user item)")
        self.rec["vendor"] = v
        return fz

    def build(self, fz):
        t = self.clock()
        cap = max(300, min(1800, self.end - t - MIN_FUZZ_S))
        rc, out = self.cmd([fz, "build", self.name], cap)
        self.rec["build_s"] = int(self.clock() - t)
        if rc:
            raise Harness(f"og2-fuzz build {self.name}: {problem(out) or 'exit %d' % rc}: {LC.tail(out, 6)}")

    def corpus_in(self, fz, live):
        """This host's corpus into LIVE (the master cmin'd first when due); (files, bytes) copied."""
        hc = corpus_dir(self.target)
        if not self.plant and short_host() == master_host() and os.path.isdir(hc):
            why = master_due(self.target)
            if why:
                self.rec["cmin"] = self.cmin_in_place(fz, hc, why, min(CMIN_CAP_S, (self.end - self.clock()) / 6))
                if self.rec["cmin"].get("ok"):
                    touch(meta_path(self.target, "cmin"))
        os.makedirs(live, exist_ok=True)
        if not os.path.isdir(hc):
            return 0, 0
        with Flock(lock_path(self.target), False):
            for n in _files(hc):
                shutil.copyfile(os.path.join(hc, n), os.path.join(live, n))
        return dir_stats(live)

    def cmin_in_place(self, fz, d, why, cap):
        before = dir_stats(d)
        with Flock(lock_path(self.target), True):
            rc, out = self.cmd([fz, "cmin", self.name, d], max(30, cap))
        after = dir_stats(d)
        return {"why": why, "ok": rc == 0, "exit": rc, "before": list(before), "after": list(after),
                "tail": LC.tail(out, 4) if rc else ""}

    def seeds(self, sd):
        os.makedirs(sd, exist_ok=True)
        try:
            binp = self.binp or os.environ.get("OG2_REPLAY_BIN") or \
                LC.replay_bin(self.tree, self.runner, self.warm("replay-stable"))[0]
        except Og2Error as e:
            if self.stop:
                return 0
            raise Harness(f"no seeds: {str(e)[-500:]}")
        rc, out = self.runner.cmd([binp, "seeds", self.name, sd], env={"OG2_REPO": self.tree}, timeout=600)
        if rc and not self.stop:
            raise Harness(f"no seeds: og2-replay seeds {self.name}: exit {rc}: {LC.tail(out, 3)}")
        dropped = 0
        lim = MAX_LEN.get(self.name)
        for n in _files(sd):
            if lim and os.path.getsize(os.path.join(sd, n)) > lim:
                os.remove(os.path.join(sd, n))          # §4.1: libFuzzer would cut it
                dropped += 1
        self.rec["seeds_dropped"] = dropped
        return len(_files(sd))

    def run_once(self, fz, work, seeds, fork, secs):
        """One run of the fuzzer, SECS at most: {rc, log, s, fuzz_s}; fuzz_s: from INITED on."""
        shutil.rmtree(os.path.join(work, "artifacts"), ignore_errors=True)
        for n in ("site.tsv", "site-hits.tsv", "known-hits.tsv", ".status"):
            remove(os.path.join(work, n))
        extra = {"OG2_CORPUS_EXTRA": seeds} if seeds else {}
        if fork:
            extra["OG2_FORK"] = fork
        out = os.path.join(work, "run.out")
        t = self.clock()
        inited = sent = None
        over, seen = False, b""
        with open(out, "wb") as w, open(out, "rb") as f:
            p = subprocess.Popen([fz, "run", self.name, work, str(secs)], env=dict(os.environ, **self.env(**extra)),
                                 stdout=w, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
            while True:
                try:
                    rc = p.wait(POLL_S)
                except subprocess.TimeoutExpired:
                    rc = None
                now = self.clock()
                if inited is None:
                    seen = seen[-64:] + f.read()
                    if _INITED.search(seen):
                        inited = now
                if rc is not None:
                    break
                if self.stop and self.relay and (sent is None or now - sent >= RELAY_S):
                    sent = now                         # again: one that came as the fuzzer was starting is lost
                    self.relay()
                if now - t > secs + 300:
                    over = True
                    if self.relay:                     # the fuzzer too, not og2-fuzz alone
                        self.relay()
                        try:
                            p.wait(10)
                        except subprocess.TimeoutExpired:
                            pass
                    p.kill()
                    rc = p.wait()
                    break
        with open(out, encoding="utf-8", errors="replace") as f:
            log = f.read()
        now = self.clock()
        return {"rc": rc, "log": log, "s": now - t, "fuzz_s": now - inited if inited is not None else 0.0,
                "over": over}

    def grind(self, fz, work, seeds, fork):
        """The fuzzer until the wall, started again after each finding (§4.1 "After a finding"); what ended it
        is rec["ended_by"].  Raises Harness (no time, an exit that says nothing, a known panic)."""
        rec = self.rec
        rec.update(restarts=0, fuzz_s=0.0, start_s=0.0, rerun_s=0.0, runs=[],
                   artifacts=dict.fromkeys(ARTIFACT_KINDS, 0))
        barren = 0.0
        while True:
            if self.stop:
                rec["ended_by"] = {"why": "stop"}
                return
            secs = int(self.end - self.clock())
            if secs < MIN_FUZZ_S and not rec["runs"]:
                raise Harness(f"{secs} s left of the wall after the build and the corpus: no time to fuzz")
            r = self.run_once(fz, work, seeds, fork, secs)
            st = parse_stats(r["log"])
            self.add_run(r, st, work)
            got = self.fork_crashes(fz, work, r["log"]) if fork else self.crash(fz, work, r)
            row = {"s": round(r["s"], 1), "fuzz_s": round(r["fuzz_s"], 1), "execs": st["execs"], "cov": st["cov"],
                   "got": got["what"]}
            if len(rec["runs"]) < RUNS_KEPT:
                rec["runs"].append(row)
            print(f"og2 fuzz job {self.target}: run {rec['restarts'] + 1}: {row['s']} s, {row['fuzz_s']} s of it "
                  f"fuzzing, cov {row['cov']}: {row['got']}", flush=True)
            end, why = None, None
            if got.get("known"):
                end = {"why": "known", "place": got["known"]}
                why = (f"a known panic ended the job: {got['known']}: the known-panic hook did not catch it "
                       "(§4.1; its input is in known/)")
            elif r["over"]:
                end = {"why": "unknown"}
                why = f"og2-fuzz run {self.name}: still running {int(r['s']) - secs} s past its {secs} s"
            elif self.stop:
                end = {"why": "stop"}
            elif self.proven():
                end = {"why": "proved", "sig": self.proven()}
            elif fork or not got["crash"]:
                done = "wrapping up soon" in r["log"] if fork else st["done"]
                end = {"why": "wall" if done else "unknown"}
                if r["rc"] and not got["crash"] and not st["done"]:
                    why = (f"og2-fuzz run {self.name}: exit {r['rc']} with no artifact: "
                           f"{problem(r['log']) or LC.tail(r['log'], 6)}")
            else:
                spent = max(START_FLOOR_S, r["s"] - r["fuzz_s"])
                if got["fresh"] or r["fuzz_s"] - got["hung"] >= spent:
                    barren = 0.0
                else:
                    barren += BARREN_LOAD if got["dropped"] else 1.0
                if barren >= BARREN_CAP:
                    end = {"why": "repeat", "sig": got["sig"], "place": got["place"], "runs": len(rec["runs"])}
                elif int(self.end - self.clock()) < RESTART_MIN_S:
                    end = {"why": "wall"}
                elif rec["restarts"] >= RESTART_CAP:
                    end = {"why": "restarts"}
            if end:
                rec["ended_by"] = end
                rec["unused_s"] = max(0, int(self.end - self.clock()))
            self.save()
            if why:
                raise Harness(why)
            if end:
                return
            rec["restarts"] += 1

    def add_run(self, r, st, work):
        """A run's numbers, known hits and hits of recorded sites, added to the job's."""
        rec = self.rec
        rec["fuzz_s"] = round(rec["fuzz_s"] + r["fuzz_s"], 1)
        rec["start_s"] = round(rec["start_s"] + r["s"] - r["fuzz_s"], 1)
        rec["fuzz_exit"], rec["done"] = r["rc"], st["done"]
        for k in ("cov_init", "cov", "ft", "corp", "execs", "exec_s", "rss_mb", "new_units"):
            a, b = rec.get(k), st[k]
            if a is None or b is None:
                rec[k] = b if a is None else a
            elif k in ("cov", "ft", "rss_mb"):
                rec[k] = max(a, b)
            elif k in ("execs", "new_units"):
                rec[k] = a + b
            elif k in ("corp", "exec_s"):
                rec[k] = b
        if rec["restarts"] and rec["execs"] and rec["fuzz_s"] >= 1:
            rec["exec_s"] = int(rec["execs"] / rec["fuzz_s"])
        for c in tsv_rows(os.path.join(work, "known-hits.tsv")):
            if len(c) < 4 or not c[0].isdigit():
                continue
            h = self.known.setdefault(c[1], [0, c[2], None])
            h[0] += int(c[0])
            src = os.path.join(work, "known", os.path.basename(c[3]))
            if h[2] is None and os.path.isfile(src):
                h[2] = self.keep_known(src)
        shutil.rmtree(os.path.join(work, "known"), ignore_errors=True)      # each run writes its own first inputs
        for c in tsv_rows(os.path.join(work, "site-hits.tsv")):
            raw = self.rows.get(c[1]) if len(c) > 1 and c[0].isdigit() else None
            if raw:
                raw["count"] = raw.get("count", 1) + int(c[0])

    def keep_known(self, path):
        os.makedirs(os.path.join(self.keep, "known"), exist_ok=True)
        shutil.copyfile(path, os.path.join(self.keep, "known", os.path.basename(path)))
        return f"known/{os.path.basename(path)}"

    def save(self):
        """What the job has so far, into KEEP: findings.jsonl, known-hits.tsv, fuzz.json (a job that is killed
        keeps them)."""
        if self.raws:
            p = os.path.join(self.keep, "findings.jsonl")
            remove(p + ".tmp")
            append_jsonl(p + ".tmp", self.raws)
            os.replace(p + ".tmp", p)
        write_known_hits(self.keep, self.known, self.missed)
        self.rec["known_caught"] = {"rows": len(self.known), "hits": sum(h[0] for h in self.known.values())}
        self.rec["known_hits"] = known_hit_rows(self.keep)
        self.rec["sigs"] = sorted({s for s in map(raw_sig, self.raws) if s})
        self.rec["findings"] = len(self.raws)
        write_json(os.path.join(self.keep, "artifacts", "fuzz.json"), self.rec)

    def proven(self):
        """The SIG of the finding a plant job is for, once it has all its proof asks for; else None."""
        want = self.job.get("prove")
        if not want or want.get("whole_wall"):
            return None
        from . import plants
        hits = plants.match(want, self.raws)
        need = max(int(want.get(k) or 0) for k in ("known_hits", "known_survived"))
        return hits[0][1] if len(hits) >= int(want.get("min_count", 1)) and len(self.known) >= need else None

    # --- crashes ---

    def rerun(self, fz, path):
        """(report or None, what the rerun did) of the artifact PATH run once more alone."""
        left = min(self.rerun_left, 120)
        if self.stop or left <= 5:
            return None, "not run"
        t = self.clock()
        rc, out = self.cmd([fz, "rerun", self.name, path], left)
        took = self.clock() - t
        self.rerun_left -= took
        self.rec["rerun_s"] = round(self.rec["rerun_s"] + took, 1)
        return (excerpt(out), "crashed") if SIG.parse(out) else (None, f"exit {rc}, no crash")

    def raw(self, path, kind, report, rerun):
        base = os.path.basename(path)
        d = os.path.join(self.keep, "artifacts", "fuzz")
        os.makedirs(d, exist_ok=True)
        shutil.copyfile(path, os.path.join(d, base))
        return {"kind": "crash", "report": report, "input": f"artifacts/fuzz/{base}", "artifact": kind, "rerun": rerun,
                "summary": summary(report, kind),
                "replay": f"testvm/og2/fuzz/og2-fuzz rerun {self.name} INPUT   (nightly {self.toolchain}); "
                          f"stable: testvm/og2/fuzz/og2-fuzz replay {self.name} INPUT"}

    def miss(self, row, path):
        """The known.tsv panic ROW matched after the crash PATH, which no hook caught."""
        h = self.missed.setdefault(row["place"], [0, row["message"], None])
        h[0] += 1
        if h[2] is None:
            h[2] = self.keep_known(path)

    def crash(self, fz, work, r):
        """What a run without fork ended at: {what, crash: False} with no artifact; known (a known.tsv place); else
        sig, place, fresh (new, and not the umpteenth of its place or class), dropped (a crashing corpus file
        left the job's copies), hung (seconds of the run that were the timeout's)."""
        arts = artifacts(os.path.join(work, "artifacts"))
        if not arts:
            return {"what": "no finding" if parse_stats(r["log"])["done"] else f"exit {r['rc']}, no artifact",
                    "crash": False}
        kind, path = arts[0]                           # one: libFuzzer ends at its first
        self.rec["artifacts"][kind] += 1
        report = excerpt(r["log"])
        k = known_match(report, known_rows(self.tree), self.tree)
        if k:
            self.miss(k, path)
            return {"what": f"known {k['place']}", "crash": True, "known": k["place"]}
        c = (tsv_rows(os.path.join(work, "site.tsv")) or [[]])[0]
        key, site, place = c if len(c) == 3 and kind == "crash" else (None, None, None)
        s, cls = report_id(report)
        raw = self.ids.get(key or s or "?" + kind)
        again = raw is not None
        if not again:
            own, rerun = self.rerun(fz, path)
            s2 = report_id(own)[0] if own else None
            raw = self.ids.get(s2) if s2 and not key else None        # its own report says it is an old one
            again = raw is not None
            if not again:
                raw = self.raw(path, kind, own or report, rerun)
                if place:
                    raw["place"] = place
                self.raws.append(raw)
                s = s2 or s
            for i in (key, s2, s) if not key else (key,):
                if i:
                    self.ids[i] = raw
            if not key and not s:                      # a report no SIG can be made of
                self.ids["?" + kind] = raw
        if again:
            raw["count"] = raw.get("count", 1) + 1
        fresh = False
        if not again:
            group = site or cls
            n = self.groups[group] = self.groups.get(group, 0) + 1
            fresh = n <= FRESH_CAP
            if key:
                self.rows[key] = raw
                if n >= FRESH_CAP and site != key:
                    self.rows.setdefault(site, raw)
                with open(os.path.join(work, "sites.tsv"), "w", encoding="utf-8") as f:
                    f.writelines(f"{i}\t{x.get('place')}\n" for i, x in self.rows.items())
        dropped = False
        if not key or again:                           # no hook will survive it: keep its inputs away
            if "\tINITED" not in r["log"]:
                dropped = self.drop_start_unit(path, work)
            elif again:
                self.drop_base_unit(r["log"], work)
        sig = raw_sig(raw) or "?"
        return {"what": f"{'again' if again else 'new'} {sig} {raw['summary'][:100]}", "crash": True, "sig": sig,
                "place": raw.get("place"), "fresh": fresh, "dropped": dropped,
                "hung": int(self.p.get("timeout_s") or 30) if kind == "timeout" else 0}

    def drop_start_unit(self, path, work):
        """The corpus or seed files with the bytes of the artifact PATH, which the run crashed on while reading
        them, out of this job's copies (the host's corpus keeps its own): True when there were any."""
        with open(path, "rb") as f:
            bad = f.read()
        lim, out = MAX_LEN.get(self.name), False
        for d in ("corpus", "seeds"):
            for n in _files(os.path.join(work, d)):
                p = os.path.join(work, d, n)
                size = os.path.getsize(p)
                if size == len(bad) or (lim == len(bad) and size > lim):
                    with open(p, "rb") as f:
                        if f.read(len(bad)) == bad:
                            os.remove(p)
                            out = True
        self.rec["dropped"] = self.rec.get("dropped", 0) + out
        return out

    def drop_base_unit(self, log, work):
        """The corpus unit that a repeated crash was mutated from, out of the live corpus (into RAM/fz/dropped:
        it is a sound unit, and joins the host's corpus if it is new)."""
        m = _BASE_UNIT.findall(log)
        p = os.path.join(work, "corpus", m[-1]) if m else ""
        if os.path.isfile(p):
            os.makedirs(os.path.join(work, "dropped"), exist_ok=True)
            os.replace(p, os.path.join(work, "dropped", m[-1]))
            self.rec["dropped"] = self.rec.get("dropped", 0) + 1

    def fork_crashes(self, fz, work, log):
        """-fork's artifacts, which did not end it: raw findings, one per SIG, and known hits: {what, crash}."""
        arts = artifacts(os.path.join(work, "artifacts"))
        for kind, _ in arts:
            self.rec["artifacts"][kind] += 1
        rows = known_rows(self.tree)
        tail = excerpt(log)
        for kind, path in arts[:RERUN_CAP]:
            report, rerun = self.rerun(fz, path)
            if report is None:
                report = tail if len(arts) == 1 else f"(an artifact of a -fork run: {os.path.basename(path)})\n{tail}"
            k = known_match(report, rows, self.tree)
            if k:
                self.miss(k, path)
                continue
            s = report_id(report)[0] or "?" + os.path.basename(path)
            if s in self.ids:
                self.ids[s]["count"] = self.ids[s].get("count", 1) + 1
                continue
            self.ids[s] = self.raw(path, kind, report, rerun)
            self.raws.append(self.ids[s])
        self.rec["artifacts_left"] = max(0, len(arts) - RERUN_CAP)
        return {"what": f"{len(arts)} artifact(s)", "crash": bool(arts)}

    def corpus_out(self, live, before):
        """The job's new units into this host's corpus and KEEP/corpus-new/; a copy over the cap cmin'd."""
        dropped = os.path.join(os.path.dirname(live), "dropped")
        at = {n: os.path.join(d, n) for d in (dropped, live) for n in _files(d) - before}
        new = sorted(at)
        self.rec["new_inputs"] = len(new)
        if self.plant or self.stop or not new:
            return
        hc = corpus_dir(self.target)
        out = os.path.join(self.keep, "corpus-new")
        os.makedirs(out, exist_ok=True)
        with Flock(lock_path(self.target), True):
            os.makedirs(hc, exist_ok=True)
            for n in new:
                shutil.copyfile(at[n], os.path.join(out, n))
                tmp = os.path.join(hc, f".{n}.tmp")
                shutil.copyfile(at[n], tmp)
                os.replace(tmp, os.path.join(hc, n))

    def keep_weak(self, work):
        """weak.tsv, a line per target and kind (each run's process writes its own), and its inputs."""
        rows = {tuple(c[:2]): c for c in reversed(tsv_rows(os.path.join(work, "weak.tsv")))}
        if rows:
            d = os.path.join(self.keep, "artifacts", "fuzz-weak")
            os.makedirs(d, exist_ok=True)
            with open(os.path.join(d, "weak.tsv"), "w", encoding="utf-8") as f:
                f.writelines("\t".join(c) + "\n" for _, c in sorted(rows.items()))
            if os.path.isdir(os.path.join(work, "weak")):
                shutil.copytree(os.path.join(work, "weak"), os.path.join(d, "weak"), dirs_exist_ok=True)
        self.rec["weak"] = len(rows)

    # --- the whole job ---

    def run(self):
        """The job: [raw findings] (also KEEP/findings.jsonl); raises Harness.  KEEP/artifacts/fuzz.json always."""
        work = os.path.join(self.ram, "fz")
        try:
            fz = self.check_inputs()
            self.build(fz)
            live = os.path.join(work, "corpus")
            n, b = self.corpus_in(fz, live)
            before = _files(live)
            self.rec["corpus_in"] = {"files": n, "bytes": b}
            sd = os.path.join(work, "seeds")
            self.rec["seeds"] = self.seeds(sd)
            fork = fork_n(self.tree, self.p, self.job.get("slots") or 1)
            self.rec["symbolizer"] = symbolizer()
            self.rec["mode"] = f"fork={fork}" if fork else "hook"
            try:
                self.grind(fz, work, sd if self.rec["seeds"] else "", fork)
            finally:
                self.keep_weak(work)
            self.corpus_out(live, before)
            hc = corpus_dir(self.target)
            if not self.plant and not self.stop and dir_stats(hc)[1] > CORPUS_CAP \
                    and self.clock() < self.end + 300:
                self.rec["cmin_out"] = self.cmin_in_place(fz, hc, f"over {CORPUS_CAP >> 20} MiB", CMIN_CAP_S)
            self.rec["corpus"] = dict(zip(("files", "bytes"), dir_stats(hc if not self.plant else live)))
            self.rec["stopped"] = self.stop
            return self.raws
        except Harness as e:
            self.rec["harness"] = str(e)[:600]
            raise
        finally:
            self.rec["secs"] = int(self.clock() - self.t0)
            self.rec["slot_h"] = round(int(self.job.get("slots") or 1) * self.rec["secs"] / 3600.0, 3)
            write_json(os.path.join(self.keep, "artifacts", "fuzz.json"), self.rec)


def raw_sig(raw):
    try:
        return SIG.of(raw)[2]
    except Og2Error:
        return None


def known_hit_rows(keep):
    """{rows, hits}: KEEP/known-hits.tsv's rows and their counts summed."""
    rows = hits = 0
    try:
        with open(os.path.join(keep, "known-hits.tsv"), encoding="utf-8", errors="replace") as f:
            for ln in f:
                if ln.strip() and not ln.startswith("#"):
                    rows += 1
                    c = ln.split("\t", 1)[0]
                    hits += int(c) if c.isdigit() else 0
    except OSError:
        pass
    return {"rows": rows, "hits": hits}


def summary(report, kind):
    p = SIG.parse(report)
    if p and p[0] == "oracle":
        f = p[1]
        return f"oracle {f['oracle']} {f['path']} {f['class']} ({f['module']})"
    if p:
        f = p[1]
        return f"{f['class']}: {f['message'][:120]}" + (f" at {f['frames'][0]}" if f["frames"] else "")
    return f"{kind} (no report parsed)"


def problem(out):
    """Why a cargo-fuzz call's OUT says the tool or the build is the problem (None: not that)."""
    for pat, why in (("is not installed", "the nightly toolchain is not installed (§7.3 step 1)"),
                     ("no such command: `fuzz`", "cargo-fuzz is not installed (§7.3 step 2)"),
                     ("no such subcommand", "a cargo subcommand is missing (§7.3 step 2)"),
                     ("could not compile", "the fuzz build failed"),
                     ("failed to select a version", "the offline build needs crates the vendor dir lacks (§7.3 step 3)"),
                     ("no matching package named", "the offline build needs crates the vendor dir lacks (§7.3 step 3)"),
                     ("is not an overlaid copy", "the tree is not overlaid (overlay/apply.sh)"),
                     ("is a git work tree", "og2-fuzz refuses a git work tree")):
        if pat in (out or ""):
            return why
    return None


BUILD_TARGETS = ("json", "time")       # one a crate: the crate and its dependencies are what takes the time


def host_build(tree, runner=None):
    """The build job's body: TREE's holt and rescue in the fuzz build, and the stable og2-replay, into the host's warm
    dirs.  A fuzz or minimize job then links its own target only.  Seconds when they are fresh."""
    runner = runner or LC.Runner()
    for t in BUILD_TARGETS:
        rc, out = runner.cmd([script(tree), "build", t], env=fuzz_env(tree), timeout=1800)
        if rc:
            raise Og2Error(f"og2-fuzz build {t}: {problem(out) or f'exit {rc}'}: {LC.tail(out, 6)}")
    LC.replay_bin(tree, runner, os.path.join(host_root(), "warm", "replay-stable"))


def build_main():
    """og2-host's handler for class build: exit 0 built, 3 a harness problem."""
    if os.path.isdir(cargo_bin()):
        os.environ["PATH"] = cargo_bin() + os.pathsep + os.environ.get("PATH", "/usr/bin:/bin")
    try:
        host_build(os.environ["OG2_TREE"])
    except Og2Error as e:
        print(f"og2 build job: {e}", file=sys.stderr)
        return 3
    print("og2 build job: built")
    return 0


def handler_main():
    """og2-host's handler for class fuzz (hostrun.handler_argv): exit 0 when it ran, 3 a harness problem."""
    job = read_json(os.environ["OG2_JOB"]) or {}
    if os.path.isdir(cargo_bin()):                     # og2-replay's stable build (the seeds) finds cargo too
        os.environ["PATH"] = cargo_bin() + os.pathsep + os.environ.get("PATH", "/usr/bin:/bin")
    j = Job(job, os.environ["OG2_KEEP"], os.environ["OG2_RAM"], os.environ["OG2_TREE"])

    def on_int(*_):
        j.stop = True
    signal.signal(signal.SIGINT, on_int)
    signal.signal(signal.SIGTERM, on_int)
    if os.getpgrp() == os.getpid():                    # og2-host's child leads its own group: all of it is this job
        j.relay = lambda: os.killpg(0, signal.SIGINT)
    try:
        raws = j.run()
        print(f"og2 fuzz job {j.target}: cov {j.rec.get('cov_init')} -> {j.rec.get('cov')}, "
              f"{j.rec.get('execs')} execs in {j.rec.get('fuzz_s')} s, {j.rec.get('restarts')} restart(s), "
              f"ended by {json.dumps(j.rec.get('ended_by'))}, {len(raws)} finding(s), known hits {j.rec.get('known_hits')}, "
              f"{j.rec.get('new_inputs')} new input(s){' (stopped)' if j.stop else ''}")
        return 0
    except (Harness, Og2Error) as e:
        print(f"og2 fuzz job {job.get('target')}: HARNESS: {e}", file=sys.stderr)
        return 3


# --- controller: the index ------------------------------------------------------------------------------

def index_path(root=None):
    return os.path.join(root or og2_root(), "fuzz", "index.json")


def load_index(root=None):
    ix = read_json(index_path(root)) or {}
    ix.setdefault("targets", {})
    ix.setdefault("folded", [])
    ix.setdefault("merged", [])
    return ix


def save_index(ix, root=None):
    ix["folded"] = ix["folded"][-20000:]
    ix["merged"] = ix["merged"][-20000:]
    write_json(index_path(root), ix)


def _trec(ix, target):
    return ix["targets"].setdefault(target, {"gen": 0, "hosts": {}, "jobs": [], "slot_h": 0.0, "cov": None,
                                             "cov_max": None, "corpus": None})


def rising(trec):
    """True when the target's cov still rose in one of its last RISING_JOBS jobs (no job yet: True)."""
    js = [j for j in trec.get("jobs") or () if j.get("cov") is not None and not j.get("stopped")]
    if not js:
        return True
    for j in js[-RISING_JOBS:]:
        if j.get("cov_init") is None or j["cov"] > j["cov_init"]:
            return True
    return False


def absorb(run, root=None):
    """RUN's collected fuzz jobs folded into the index: {"jobs": n, "targets": [...], "new_inputs": {target: n}}."""
    from .collect import run_dir
    ix = load_index(root)
    folded = set(ix["folded"])
    out = {"jobs": 0, "targets": [], "new_inputs": {}}
    for row in read_jsonl(os.path.join(run_dir(run, root), "results.jsonl")):
        job, res = row.get("job") or {}, row.get("result") or {}
        if job.get("cls") != "fuzz" or job.get("plant"):
            continue
        key = f"{run}/{job.get('job')}"
        if key in folded:
            continue
        host = row.get("host") or ""
        rec = read_json(os.path.join(run_dir(run, root), "hosts", host, job.get("job") or "", "artifacts", "fuzz.json"))
        if not isinstance(rec, dict):
            continue
        folded.add(key)
        ix["folded"].append(key)
        t = str(job.get("target") or rec.get("target")).replace("/", ".")
        tr = _trec(ix, t)
        jr = {"run": run, "job": job.get("job"), "host": host, "verdict": res.get("verdict"), "t": rec.get("t")}
        for k in ("cov_init", "cov", "ft", "corp", "execs", "exec_s", "fuzz_s", "secs", "slot_h", "new_inputs",
                  "findings", "known_hits", "mode", "stopped", "harness", "sigs", "restarts", "start_s", "unused_s",
                  "ended_by"):
            if rec.get(k) is not None:
                jr[k] = rec[k]
        tr["jobs"] = (tr["jobs"] + [jr])[-INDEX_JOBS:]
        tr["slot_h"] = round(float(tr.get("slot_h") or 0) + float(rec.get("slot_h") or 0), 3)
        if rec.get("cov") is not None:
            tr["cov"] = rec["cov"]
            tr["cov_max"] = max(tr.get("cov_max") or 0, rec["cov"])
        if host == master_host() and rec.get("corpus"):
            tr["corpus"] = dict(rec["corpus"], host=host, t=rec.get("t"))
        n = int(rec.get("new_inputs") or 0)
        if n and res.get("verdict") in ("PASS", "FAIL") and not rec.get("stopped"):
            out["new_inputs"][t] = out["new_inputs"].get(t, 0) + n
            if host == master_host():
                tr["gen"] = int(tr.get("gen") or 0) + 1        # the master grew in place
                tr["hosts"][host] = tr["gen"]
            else:
                tr.setdefault("pending", []).append({"run": run, "job": job.get("job"), "host": host})
        tr["rising"] = rising(tr)
        out["jobs"] += 1
        if t not in out["targets"]:
            out["targets"].append(t)
    save_index(ix, root)
    return out


# --- controller: streams (§5.1: ssh A tar c | ssh B tar x, nothing kept here) ----------------------------

def _q(s):
    return shlex.quote(s)


def merge_back(remote, root=None, say=print, host_root_remote="/bkoscratch/og2"):
    """Every pending job's KEEP/corpus-new/ streamed into the master: {target: [jobs merged]}; a target that
    took any goes up a generation (other hosts refresh before their next job of it)."""
    ix = load_index(root)
    done = set(ix["merged"])
    out = {}
    hr = host_root_remote
    for t, tr in sorted(ix["targets"].items()):
        left = []
        for p in tr.get("pending") or ():
            key = f"{p['run']}/{p['job']}"
            if key in done:
                continue
            new = "/".join((hr, "runs", p["run"], p["job"], "corpus-new"))
            src = f"cd {_q(new)} && tar cf - ."
            d = f"{hr}/corpus"
            dst = (f"mkdir -p {_q(d + '/' + t)} {_q(d + '/.locks')} {_q(d + '/.meta')} && "
                   f"flock {_q(d + '/.locks/' + t + '.lock')} tar xf - -C {_q(d + '/' + t)} && "
                   f"touch {_q(d + '/.meta/' + t + '.merged')}")
            rc, err = remote.pipe(p["host"], src, master_host(), dst)
            if rc:
                say(f"og2: fuzz corpus {t}: {p['host']} {p['job']} -> {master_host()}: exit {rc}: {(err or '').strip()[-200:]}")
                left.append(p)
                continue
            done.add(key)
            ix["merged"].append(key)
            out.setdefault(t, []).append(p["job"])
        tr["pending"] = left
        if t in out:
            tr["gen"] = int(tr.get("gen") or 0) + 1
            tr["hosts"][master_host()] = tr["gen"]
    save_index(ix, root)
    return out


def refresh(remote, host, target, root=None, say=print, host_root_remote="/bkoscratch/og2"):
    """HOST's copy of TARGET's corpus replaced by the master when the master is newer: True when it was."""
    if host == master_host():
        return False
    ix = load_index(root)
    tr = ix["targets"].get(target)
    if not tr or int(tr.get("gen") or 0) <= int((tr.get("hosts") or {}).get(host) or 0):
        return False
    d = f"{host_root_remote}/corpus"
    src = f"cd {_q(d)} && tar cf - {_q(target)}"
    new = f"{d}/.in-{target}"
    dst = (f"mkdir -p {_q(d + '/.locks')} && rm -rf {_q(new)} && mkdir -p {_q(new)} && tar xf - -C {_q(new)} && "
           f"flock {_q(d + '/.locks/' + target + '.lock')} sh -c "
           + _q(f"rm -rf {_q(d + '/' + target)} && mv {_q(new + '/' + target)} {_q(d + '/' + target)}")
           + f" && rm -rf {_q(new)}")
    rc, err = remote.pipe(master_host(), src, host, dst)
    if rc:
        say(f"og2: fuzz corpus {target}: {master_host()} -> {host}: exit {rc}: {(err or '').strip()[-200:]} "
            "(the job starts from the host's own copy)")
        return False
    tr["hosts"][host] = tr["gen"]
    save_index(ix, root)
    return True


def before_start(remote, root=None, say=print):
    """dispatch.Dispatcher's before_start for fuzz jobs: refresh the host's copy when the master is newer."""
    def hook(job):
        if job.get("cls") == "fuzz" and not job.get("plant"):
            refresh(remote, job["host"], str(job["target"]).replace("/", "."), root, say)
    return hook


# --- controller: dispatch's work hook --------------------------------------------------------------------

class WorkHook:
    """Params for fuzz units ({} start it, None skip it this time); see the module's doc."""

    def __init__(self, shares, root=None, catalog=None):
        from . import jobs
        cat = catalog or jobs.CATALOG
        self.units = {k: [u["target"] for u in cat.get(k, ()) if u["cls"] == "fuzz"] for k in shares}
        self.floor = {k: min(FLOOR_SH, float(shares[k]) / len(us)) if us else 0.0 for k, us in self.units.items()}
        ix = load_index(root)
        self.rising = {t: rising(tr) for t, tr in ix["targets"].items()}
        self.given = {}

    def __call__(self, item, u, wall_s):
        if u["cls"] != "fuzz":
            return {}
        ts = self.units.get(item) or [u["target"]]
        t = u["target"]
        under = [x for x in ts if self.given.get(x, 0.0) < self.floor.get(item, 0.0) - 1e-9]
        if under and t not in under:
            return None
        if not under:
            up = [x for x in ts if self.rising.get(x, True)]
            if up and t not in up:
                return None
        from . import jobs
        self.given[t] = self.given.get(t, 0.0) + jobs.slots_of(u) * wall_s / 3600.0
        return {}


def chain(fuzz_hook, rest):
    """One Planner `work`: fuzz units to FUZZ_HOOK, the rest to REST (s6.chain(...))."""
    def work(item, u, wall_s):
        if u["cls"] == "fuzz":
            return fuzz_hook(item, u, wall_s)
        return rest(item, u, wall_s) if rest else {}
    return work


# --- controller: §17.1's per-target table ----------------------------------------------------------------

def table(root=None):
    """[{target, jobs, windows, slot_h, fuzz_h, restarts, early, cov, cov_max, rising, new_sigs, new_by_window,
    findings, known_hits, corpus, harness}] for every target the index has.  slot_h: the slots' time;
    fuzz_h: how much of it the fuzzer fuzzed; early: jobs that a repeated crash ended before the wall."""
    ix = load_index(root)
    base = os.path.join(root or og2_root(), "runs")
    newby = {}
    for run in sorted(os.listdir(base)) if os.path.isdir(base) else ():
        ns = read_json(os.path.join(base, run, "new-sigs.json")) or {}
        for k, sigs in ns.items():
            _, _, t = k.partition("/")
            if sigs:
                newby.setdefault(t.replace("/", "."), {})[run] = len(sigs)
    rows = []
    for t, tr in sorted(ix["targets"].items()):
        js = tr.get("jobs") or []
        rows.append({"target": t, "jobs": len(js), "windows": len({j["run"] for j in js}),
                     "slot_h": tr.get("slot_h"), "fuzz_h": round(sum(float(j.get("fuzz_s") or 0) for j in js) / 3600, 3),
                     "restarts": sum(int(j.get("restarts") or 0) for j in js),
                     "early": sum(1 for j in js if (j.get("ended_by") or {}).get("why") in ("repeat", "restarts")),
                     "cov": tr.get("cov"), "cov_max": tr.get("cov_max"),
                     "rising": rising(tr), "new_sigs": sum((newby.get(t) or {}).values()),
                     "new_by_window": newby.get(t) or {}, "findings": sum(int(j.get("findings") or 0) for j in js),
                     "known_hits": sum(int((j.get("known_hits") or {}).get("hits") or 0) for j in js),
                     "corpus": tr.get("corpus"), "gen": tr.get("gen"),
                     "harness": sum(1 for j in js if j.get("harness"))})
    return rows


def format_table(rows):
    out = [f"{'target':22} {'jobs':>4} {'win':>3} {'slot-h':>7} {'fuzz-h':>7} {'rst':>4} {'early':>5} {'cov':>7} {'rise':>4} {'newSIG':>6} "
           f"{'finds':>5} {'known':>6} {'corpus':>14} {'harn':>4}"]
    for r in rows:
        c = r.get("corpus") or {}
        corp = f"{c.get('files', '-')}/{(c.get('bytes') or 0) >> 20}M" if c else "-"
        out.append(f"{r['target']:22} {r['jobs']:4} {r['windows']:3} {r['slot_h'] or 0:7.2f} "
                   f"{r['fuzz_h']:7.2f} {r['restarts']:4} {r['early']:5} "
                   f"{r['cov'] if r['cov'] is not None else '-':>7} {'yes' if r['rising'] else 'no':>4} "
                   f"{r['new_sigs']:6} {r['findings']:5} {r['known_hits']:6} {corp:>14} {r['harness']:4}")
    return "\n".join(out)


def dumps(rows):
    return json.dumps(rows, indent=1, sort_keys=True)
