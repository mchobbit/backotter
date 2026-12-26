"""S6's sanitizer and Miri side (ottergrind2.md §4.6, §5.2, §7.2, §8.5): the report parsers and the
`san` host job's body (OG2-10).

Parsers turn a tool's output into raw findings (dicts as og2-host's findings.jsonl holds them, with
their SIG fields, so og2lib/sig.py's of() takes them as they are):
  tsan   ThreadSanitizer's `WARNING: ThreadSanitizer: KIND` reports -> kind `ub`, fields {tool tsan,
         report_kind (the WARNING's kind, lowercased, its `(pid=N)` and any other bracket out: "data
         race", "heap-use-after-free", "lock-order-inversion"), frames}.  A race's two access stacks
         can come in either order, run to run: of the first two stacks' top 3 own frames the smaller
         list (sorted order) is the SIG's, so one race keeps one SIG.
  miri   Miri's `error: Undefined Behavior: MSG` (and `memory leaked`, `deadlock`, `abnormal
         termination`) -> kind `ub`, fields {tool miri, report_kind: the message's class (CLASSES:
         out-of-bounds, use-after-free, dangling, uninit, alignment, data-race, stacked-borrows,
         tree-borrows, invalid-value, overflow, dealloc, unreachable, ub-other; leak, deadlock,
         abnormal-termination), frames: the backtrace's `inside `FN`` notes whose file is holt's or
         rescue's (a crate-relative src/... takes the run's crate), top 3; none: the error's own
         `--> FILE` as FILE::?}.  `error: unsupported operation` (an FFI call, an op Miri lacks) is
         no finding: unsupported() lists it, and the job says so.
  asan   AddressSanitizer (and LeakSanitizer) -> kind `crash` with class asan-KIND (or leak), exactly
         sig.parse()'s fields: S1's fuzz jobs and any other ASan run of the same bug share one SIG
         (§5.2: crash covers ASan).
findings(TEXT, TOOL, crate=...) gives each report once (by SIG), each with "summary", "excerpt" (the
report, at most 80 lines), "toolchain" (§7.2: the nightly recorded on each finding) and, when the
caller knows it, "replay" (the command that shows it again).

The san job (og2-host, class `san`, chopin and cinqcent only: lanes.CAPS; params {tool: miri|tsan,
modules: [MODULE...], sha: the controller's hash of the modules' files, toolchain, cargo}): each
module's tests under the tool, one cargo run a module (Miri stops a test binary at its first error),
offline, RUSTUP_TOOLCHAIN the nightly (§7.2), CARGO_TARGET_DIR a warm dir host_root()/warm/
holt-TOOL-TOOLCHAIN (§8.5 "Wear": rebuilt only when inputs move).  KEEP/san.jsonl one row a module
({tool, module, result: pass|ub|unsupported|test-failed|timeout|error, sigs}); its findings in
KEEP/findings.jsonl; KEEP/artifacts/s6.json for the controller's books (s6.absorb).  Exit 0 when it
ran (a finding makes the job FAIL), 3 on a harness problem (no nightly, no miri, a build that
fails): HARNESS.
  miri  `cargo miri test --offline --locked --manifest-path TREE/holt/Cargo.toml --lib -- MODULE::`,
        MIRIFLAGS -Zmiri-disable-isolation (parser tests read fixture files; params.miriflags).
        Modules: recovery (its write_volatile wipe, recovery.rs, holt's one non-syscall unsafe) and
        the pure parsers json, lzma, parttable, fatfs, bytes; never rescue (decision 7).
  tsan  `cargo test --offline --locked -Zbuild-std --target TRIPLE --manifest-path ... --lib --
        MODULE::` with RUSTFLAGS and RUSTDOCFLAGS -Zsanitizer=thread, TSAN_OPTIONS
        halt_on_error=0; TRIPLE the nightly's host (`rustc -vV`) or params.target.  Modules: the
        pipe-reader threads' load::exec, luksfetch, sys.
"""

import json
import os
import re
import time

from . import Og2Error, append_jsonl, host_root, write_json
from . import local as LC
from . import sig as SIG

NIGHTLY = "nightly-2026-10-31"                      # §2.16, §7.2
MIRI_MODULES = ("recovery", "json", "lzma", "parttable", "fatfs", "bytes")
TSAN_MODULES = ("load::exec", "luksfetch", "sys")
MODULES = {"miri": MIRI_MODULES, "tsan": TSAN_MODULES}
TOOLS = ("miri", "tsan")
EXCERPT_LINES = 80
MIRIFLAGS = "-Zmiri-disable-isolation"


# --- frames -------------------------------------------------------------------------------------------

_FRAME = re.compile(r"^\s*#\d+\s+(?:0x[0-9a-fA-F]+\s+in\s+)?(.*?)\s*$")
_TRAIL = (re.compile(r"\s+\(BuildId: [0-9a-fA-F]+\)$"), re.compile(r"\s+\([^()\s]*\+0x[0-9a-fA-F]+\)$"))


def _frame_parts(line):
    """(FUNC, FILE:LINE:COL or None) of a sanitizer stack line `#N [0xADDR in ]FUNC [FILE:L:C] [(MOD+0xOFF)]`."""
    m = _FRAME.match(line)
    if not m:
        return None
    rest = m.group(1)
    for r in _TRAIL:
        rest = r.sub("", rest)
    head, _, last = rest.rpartition(" ")
    if head and ".rs:" in last:
        return head.strip(), last
    return rest.strip(), None


def stack_frames(lines, n=3):
    """The top N own frames (FILE::FN) of one sanitizer stack (its `#N` lines)."""
    out = []
    for ln in lines:
        p = _frame_parts(ln)
        if not p:
            continue
        fr = SIG.frame_of(*p)
        if fr and (not out or out[-1] != fr):
            out.append(fr)
        if len(out) >= n:
            break
    return out


def own_file(path, crate):
    """A Miri diagnostic's path from the repo root when it is holt's or rescue's (a crate-relative
    src/... is CRATE's), else None (std, a registry crate, og2-targets)."""
    p = SIG.repo_path(path.strip())
    if p.startswith(("holt/src/", "rescue/src/")):
        return p
    if p.startswith("./"):
        p = p[2:]
    if p.startswith("src/") and crate in ("holt", "rescue"):
        return f"{crate}/{p}"
    return None


def _miri_fn(func):
    f = re.sub(r"::\{(?:closure|async block|constant|constructor)#\d+\}", "", func.strip())
    return SIG.fn_name(f)


# --- ThreadSanitizer -----------------------------------------------------------------------------------

_TSAN_HEAD = re.compile(r"WARNING: ThreadSanitizer: (.+?)\s*$")
_ACCESS = re.compile(r"^\s+(?:Previous |Atomic )*(?:atomic )?(?:read|write|Read|Write)\b.* of size \d+")
_SECTION = re.compile(r"^\s{2}\S")       # a report's section heads ("  Write of size", "  Location is", ...)


def _tsan_kind(head):
    k = re.sub(r"\s*\([^()]*\)", "", head).strip().lower()
    return k or "report"


def _tsan_blocks(text):
    """[(kind, [lines])] one per `WARNING: ThreadSanitizer:` report."""
    lines = SIG._lines(text or "")
    out = []
    cur = None
    for ln in lines:
        m = _TSAN_HEAD.search(ln)
        if m:
            cur = (_tsan_kind(m.group(1)), [ln])
            out.append(cur)
            continue
        if cur is None:
            continue
        if ln.startswith("SUMMARY: ThreadSanitizer") or ln.strip().startswith("=================="):
            cur[1].append(ln)
            cur = None
            continue
        cur[1].append(ln)
    return out


def _tsan_stacks(body):
    """[(head, [#N lines])] of a report's sections, in order."""
    stacks = []
    for ln in body[1:]:
        if _SECTION.match(ln) and not ln.lstrip().startswith("#"):
            stacks.append((ln.strip(), []))
        elif ln.lstrip().startswith("#") and stacks:
            stacks[-1][1].append(ln)
    return stacks


def tsan_fields(kind, body):
    stacks = _tsan_stacks(body)
    access = [st for h, st in stacks if _ACCESS.match("  " + h)]
    if kind == "data race" and access:
        cands = [stack_frames(st) for st in access[:2]]
        cands = [c for c in cands if c] or [[]]
        frames = min(cands)
    else:
        frames = []
        for _, st in stacks:
            frames = stack_frames(st)
            if frames:
                break
    return {"tool": "tsan", "report_kind": kind, "frames": frames}


# --- Miri ------------------------------------------------------------------------------------------------

CLASSES = (                    # (substring of the UB message, class), first match wins
    ("data race", "data-race"), ("Data race", "data-race"),
    ("has been freed", "use-after-free"), ("use-after-free", "use-after-free"),
    ("out-of-bounds", "out-of-bounds"), ("out of bounds", "out-of-bounds"), ("beyond the end", "out-of-bounds"),
    ("in-bounds pointer arithmetic", "out-of-bounds"), ("outside the bounds", "out-of-bounds"),
    ("dangling", "dangling"),
    ("uninitialized", "uninit"), ("uninit", "uninit"),
    ("Stacked Borrows", "stacked-borrows"), ("Tree Borrows", "tree-borrows"),
    ("unaligned", "alignment"), ("alignment", "alignment"),
    ("invalid value", "invalid-value"), ("constructing invalid", "invalid-value"),
    ("overflow", "overflow"),
    ("deallocat", "dealloc"),
    ("unreachable", "unreachable"),
)
_MIRI_ERR = re.compile(r"^(?:test \S+ \.\.\. )?error: (Undefined Behavior|memory leaked"
                       r"|the evaluated program leaked memory|deadlock"
                       r"|the evaluated program deadlocked|abnormal termination|unsupported operation"
                       r"|resource exhaustion)\b:?\s*(.*)$")
_INSIDE = re.compile(r"inside `(.+?)`(?: at (\S+?\.rs):\d+:\d+)?")
_ARROW = re.compile(r"^\s*--> (\S+?\.rs):\d+:\d+")


def miri_class(msg):
    for s, c in CLASSES:
        if s in msg:
            return c
    return "ub-other"


def _miri_kind(what, msg):
    if what == "Undefined Behavior":
        return miri_class(msg)
    if "leak" in what:
        return "leak"
    if "deadlock" in what:
        return "deadlock"
    if what == "abnormal termination":
        return "abnormal-termination"
    return None                                          # unsupported operation, resource exhaustion


def _miri_blocks(text):
    """[(what, msg, [lines])] one per Miri `error:` that ends a run."""
    lines = SIG._lines(text or "")
    out = []
    for i, ln in enumerate(lines):
        m = _MIRI_ERR.match(ln)              # at a line's start, or after libtest's `test NAME ... `
        if not m:
            continue
        j = i + 1
        while j < len(lines) and not lines[j].startswith(("error:", "error[", "test result:", "warning:")) \
                and not (lines[j].startswith("note: ") and "inside" not in lines[j] and "BACKTRACE" not in lines[j]
                         and not lines[j].startswith("note: some details")):
            j += 1
        out.append((m.group(1), m.group(2).strip(), lines[i:j]))
    return out


def miri_frames(block, crate, n=3):
    out = []
    first_at = None
    for k, ln in enumerate(block):
        if first_at is None:
            a = _ARROW.match(ln)
            if a:
                first_at = a.group(1)
        m = _INSIDE.search(ln)
        if not m:
            continue
        path = m.group(2)
        if not path:
            for nxt in block[k + 1:k + 3]:
                a = _ARROW.match(nxt)
                if a:
                    path = a.group(1)
                    break
        f = own_file(path, crate) if path else None
        if not f:
            continue
        fr = f"{f}::{_miri_fn(m.group(1))}"
        if not out or out[-1] != fr:
            out.append(fr)
        if len(out) >= n:
            break
    if not out and first_at:
        f = own_file(first_at, crate)
        if f:
            out = [f"{f}::?"]
    return out


def unsupported(text):
    """Miri's `unsupported operation` (and resource exhaustion) messages in TEXT: not findings."""
    return [f"{w}: {m}" for w, m, _ in _miri_blocks(text) if _miri_kind(w, m) is None]


# --- all tools ---------------------------------------------------------------------------------------------

def _raw(kind, fields, block, summary, toolchain, replay):
    r = {"kind": kind, "fields": fields, "summary": summary[:200],
         "excerpt": "\n".join(block[:EXCERPT_LINES]), "toolchain": toolchain}
    if replay:
        r["replay"] = replay
    return r


def findings(text, tool, crate="holt", toolchain=NIGHTLY, replay=None):
    """Raw findings in TOOL's output TEXT (tsan, miri, asan), each SIG once, in report order."""
    out, seen = [], set()

    def add(raw):
        s = SIG.make(raw["kind"], raw["fields"])
        if s not in seen:
            seen.add(s)
            out.append(raw)

    if tool == "tsan":
        for kind, body in _tsan_blocks(text):
            f = tsan_fields(kind, body)
            add(_raw("ub", f, body, f"ThreadSanitizer: {kind}" + (f" in {f['frames'][0]}" if f["frames"] else ""),
                     toolchain, replay))
    elif tool == "miri":
        for what, msg, block in _miri_blocks(text):
            kind = _miri_kind(what, msg)
            if kind is None:
                continue
            f = {"tool": "miri", "report_kind": kind, "frames": miri_frames(block, crate)}
            add(_raw("ub", f, block, f"Miri: {what}: {msg}"[:200], toolchain, replay))
    elif tool == "asan":
        p = SIG.parse(text)
        if p and p[0] == "crash" and (p[1]["class"].startswith("asan-") or p[1]["class"] == "leak"):
            lines = SIG._lines(text)
            i = next((k for k, x in enumerate(lines) if "Sanitizer:" in x and "ERROR" in x), 0)
            add(_raw("crash", p[1], lines[i:], f"AddressSanitizer: {p[1]['class']}: {p[1]['message']}",
                     toolchain, replay))
    else:
        raise Og2Error(f"san: tool {tool!r}: tsan, miri or asan")
    return out


# --- the san job (og2-host) --------------------------------------------------------------------------------

def default_cargo():
    p = os.path.expanduser("~/.cargo/bin/cargo")
    return p if os.path.isfile(p) else "cargo"


def harness_problem(out):
    """Why a cargo run's OUT says the tool itself is missing or the build broke (None: it ran)."""
    for pat, why in (("is not installed", "the nightly toolchain is not installed (§7.3)"),
                     ("no such command: `miri`", "miri is not installed for the nightly (§7.3)"),
                     ("no such subcommand", "a cargo subcommand is missing (§7.3)"),
                     ("component 'rust-src'", "rust-src is missing for -Zbuild-std (§7.3)"),
                     ("could not compile", "the build failed"),
                     ("failed to select a version", "an offline build needs a fetch (a user item, §7.3)")):
        if pat in out:
            return why
    return None


def host_triple(cargo, toolchain, runner):
    rustc = os.path.join(os.path.dirname(cargo), "rustc") if os.path.isabs(cargo) else "rustc"
    rc, out = runner.cmd([rustc, "-vV"], env={"RUSTUP_TOOLCHAIN": toolchain}, timeout=60)
    m = re.search(r"^host: (\S+)", out or "", re.M)
    if rc or not m:
        raise Og2Error(f"{rustc} -vV (toolchain {toolchain}): exit {rc}: {(out or '').strip()[-200:]}")
    return m.group(1)


def module_argv(tool, cargo, tree, module, triple=None, crate="holt"):
    man = os.path.join(tree, crate, "Cargo.toml")
    lock = ["--locked"] if os.path.isfile(os.path.join(tree, crate, "Cargo.lock")) else []
    if tool == "miri":
        return [cargo, "miri", "test", "--offline", *lock, "--manifest-path", man, "--lib", "--", f"{module}::"]
    return [cargo, "test", "--offline", *lock, "-Zbuild-std", "--target", triple, "--manifest-path", man, "--lib",
            "--", f"{module}::"]


def tool_env(tool, toolchain, target_dir, params=None):
    p = params or {}
    env = {"RUSTUP_TOOLCHAIN": toolchain, "CARGO_TARGET_DIR": target_dir, "RUST_BACKTRACE": "1",
           "CARGO_NET_OFFLINE": "true"}
    if tool == "miri":
        env["MIRIFLAGS"] = p.get("miriflags", MIRIFLAGS)
    else:
        env["RUSTFLAGS"] = env["RUSTDOCFLAGS"] = "-Zsanitizer=thread"
        env["TSAN_OPTIONS"] = p.get("tsan_options", "halt_on_error=0 second_deadlock_stack=1")
    return env


def replay_line(tool, module, toolchain=NIGHTLY, crate="holt"):
    if tool == "miri":
        return (f"RUSTUP_TOOLCHAIN={toolchain} MIRIFLAGS={MIRIFLAGS} cargo miri test --offline --manifest-path "
                f"{crate}/Cargo.toml --lib -- {module}::")
    return (f"RUSTUP_TOOLCHAIN={toolchain} RUSTFLAGS=-Zsanitizer=thread cargo test --offline -Zbuild-std "
            f"--target $(rustc -vV | sed -n 's/^host: //p') --manifest-path {crate}/Cargo.toml --lib -- {module}::")


def classify_run(tool, rc, out, crate="holt", toolchain=NIGHTLY, module=None):
    """(result, raw findings) of one module's run."""
    raws = findings(out, tool, crate, toolchain, replay_line(tool, module, toolchain, crate) if module else None)
    if raws:
        return "ub", raws
    if rc == 124:
        return "timeout", []
    if tool == "miri" and unsupported(out):
        return "unsupported", []
    if rc == 0:
        return "pass", []
    if harness_problem(out):
        return "error", []
    if "test result: FAILED" in out or "panicked at" in out:
        return "test-failed", []
    return "error", []


def run_san(tool, tree, keep, wall_s, params=None, runner=None, clock=time.time, base=None):
    """The san job's body: [rows]; raises Og2Error on a harness problem (after writing what it has)."""
    p = dict(params or {})
    if tool not in TOOLS:
        raise Og2Error(f"san job: tool {tool!r}: miri or tsan")
    runner = runner or LC.Runner()
    toolchain = p.get("toolchain") or NIGHTLY
    cargo = p.get("cargo") or default_cargo()
    crate = "holt"
    modules = list(p.get("modules") or MODULES[tool])
    td = os.path.join(base or os.path.join(host_root(), "warm"), f"{crate}-{tool}-{toolchain}")
    env = tool_env(tool, toolchain, td, p)
    end = clock() + wall_s - 120
    rows, problem = [], None
    triple = None
    try:
        if tool == "tsan":
            triple = p.get("target") or host_triple(cargo, toolchain, runner)
        else:
            rc, out = runner.cmd([cargo, "miri", "setup"], env=env, timeout=1800)
            if rc:
                problem = harness_problem(out) or f"cargo miri setup: exit {rc}: {out.strip()[-200:]}"
    except Og2Error as e:
        problem = str(e)
    for i, m in enumerate(modules):
        if problem:
            break
        left = end - clock()
        if left < 60:
            rows.append({"tool": tool, "module": m, "result": "not-run", "why": "the wall"})
            continue
        rc, out = runner.cmd(module_argv(tool, cargo, tree, m, triple, crate), env=env,
                             timeout=int(max(60, left / (len(modules) - i))))
        res, raws = classify_run(tool, rc, out, crate, toolchain, m)
        for r in raws:
            r["module"] = m
        if raws:
            append_jsonl(os.path.join(keep, "findings.jsonl"), raws)
        row = {"tool": tool, "module": m, "exit": rc, "result": res,
               "sigs": [SIG.make(r["kind"], r["fields"]) for r in raws]}
        if res in ("unsupported",):
            row["why"] = unsupported(out)[:3]
        if res in ("error", "test-failed", "timeout"):
            row["tail"] = LC.tail(out, 15)
        if res == "error":
            problem = f"{m}: {harness_problem(out) or 'exit %d' % rc}"
        rows.append(row)
    append_jsonl(os.path.join(keep, "san.jsonl"), rows)
    write_json(os.path.join(keep, "artifacts", "s6.json"),
               {"cls": "san", "tool": tool, "sha": p.get("sha"), "modules": modules, "toolchain": toolchain,
                "rows": [{k: r.get(k) for k in ("module", "result", "sigs")} for r in rows],
                "complete": problem is None and all(r["result"] != "not-run" for r in rows)})
    if problem:
        raise Og2Error(f"san {tool}: {problem}")
    return rows


def handler_main():
    """og2-host's handler for class san: exit 0 when it ran (findings make the job FAIL), 3 a harness
    problem."""
    import sys
    from . import read_json
    job = read_json(os.environ["OG2_JOB"]) or {}
    params = json.loads(os.environ.get("OG2_PARAMS") or "{}")
    tool = params.get("tool") or str(job.get("target") or "").rpartition(".")[2]
    try:
        rows = run_san(tool, os.environ["OG2_TREE"], os.environ["OG2_KEEP"], int(job.get("wall_s") or 3600),
                       params)
        print(f"og2 san job ({tool}): " + ", ".join(f"{r['module']} {r['result']}" for r in rows))
        return 0
    except Og2Error as e:
        print(f"og2 san job: {e}", file=sys.stderr)
        return 3
