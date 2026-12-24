"""Finding signatures (ottergrind2.md §5.2).

A SIG is the first 16 hex of the sha256 of a canonical TEXT: the kind, then its signature inputs,
one a line (UTF-8, joined by "\\n", no final newline; None an empty line; a list one line an
item).  The one definition, shared with og2-targets' sig.rs (which computes the crash and oracle
kinds, parsing fuzz logs); testvm/og2/sig-golden.tsv holds vectors both sides' tests check.

  crash     crash, CLASS (panic, abort, stack-overflow, oom, timeout, leak, asan-KIND), MESSAGE
            (a 0x number and a digit run not inside a word -> N, so u64 and sha256 stay; blanks
            collapsed; at most 300 bytes), then up to 3 own frames, top first (FILE::FN: FILE
            from the repo root, holt/src/... or rescue/src/...; FN the function's last name, no
            line).  Not the source or target: S1 and S5 hitting one panic share a SIG.
  oracle    oracle, ORACLE, PATH (every digit run -> N, blanks -> _, empty -> -), CLASS, MODULE
  fault     fault, fault kind, program, operation, outcome class, error class or code, the first
            differing entry's kind, its fsmeta kind
  guest     guest, OS, fs, tool direction, fsmeta kind, entry kind, attribute name or namespace,
            value class
  layout    layout, tier, failing check id, then the shrunk case's edit ops (sorted)
  weak-test weak-test, file, function, mutation operator
  ub        ub, tool, report kind, then the top 3 own frames
A fork finding (restic-bko or rustic-bko) adds three lines: fork, the tool, its version.

of(raw) takes a raw finding as og2-host's handlers write it to JOB/findings.jsonl: {"kind": K,
"fields": {...}}; for crash and ub {"kind": K, "report": TEXT} that parse()/parse_ub() read (a
crash report holding an OG2-FINDING line is that oracle finding); or the kind's fields at the top
level (og2-replay sig's JSON line, whose "sig" must then agree).  "fork": {"tool": T, "version":
V} on a fork finding.
"""

import re

from . import Og2Error, sha256_hex

OWN_CRATES = {"bko_holt": "holt", "bko_rescue": "rescue"}
KINDS = ("crash", "oracle", "fault", "guest", "layout", "weak-test", "ub")
FIELDS = {
    "crash": ("class", "message", "frames"),
    "oracle": ("oracle", "path", "class", "module"),
    "fault": ("fault", "program", "operation", "outcome", "error", "entry_kind", "fsmeta_kind"),
    "guest": ("os", "fs", "direction", "fsmeta_kind", "entry_kind", "attr", "value_class"),
    "layout": ("tier", "check", "ops"),
    "weak-test": ("file", "function", "operator"),
    "ub": ("tool", "report_kind", "frames"),
}
OUTCOMES = ("silent-wrong", "repo-broken", "uncoded-failure", "rerestore-differs")
MARK = "OG2-FINDING"
_HEXDIGITS = frozenset("0123456789abcdefABCDEF")
# Rust's char::is_whitespace (Unicode White_Space), which str.isspace() is not quite.
_WS = frozenset("\t\n\x0b\x0c\r \x85\xa0         "
                "       　")


def _alpha(c):
    return ("a" <= c <= "z") or ("A" <= c <= "Z")


def _digit(c):
    return "0" <= c <= "9"


def _lines(t):
    """Rust's str::lines(): split on \\n, one \\r before it dropped, no empty last line."""
    if not t:
        return []
    ls = t.split("\n")
    if ls[-1] == "":
        ls.pop()
    return [x[:-1] if x.endswith("\r") else x for x in ls]


def norm_message(msg):
    """sig.rs normalize(): a 0x hex number and a digit run not inside a word -> N (inside a word:
    an ASCII letter or _ just before it); blanks collapsed and trimmed; at most 300 bytes."""
    b = msg or ""
    out = []
    i = 0
    while i < len(b):
        c = b[i]
        prev_word = i > 0 and (_alpha(b[i - 1]) or b[i - 1] == "_")
        if c == "0" and b[i + 1:i + 2] == "x" and b[i + 2:i + 3] in _HEXDIGITS and not prev_word:
            i += 2
            while i < len(b) and b[i] in _HEXDIGITS:
                i += 1
            out.append("N")
            continue
        if _digit(c):
            while i < len(b) and _digit(b[i]):
                if prev_word:
                    out.append(b[i])
                i += 1
            if not prev_word:
                out.append("N")
            continue
        if c in _WS:
            if out and out[-1] != " ":
                out.append(" ")
            i += 1
            continue
        out.append(c)
        i += 1
    s = "".join(out)
    while s and s[0] in _WS:
        s = s[1:]
    while s and s[-1] in _WS:
        s = s[:-1]
    e = s.encode("utf-8")
    return e[:300].decode("utf-8", errors="ignore") if len(e) > 300 else s


def norm_path(p):
    """finding.rs indices_out(): every digit run -> N, blanks -> _, empty -> -."""
    out = "".join("_" if c in _WS else c for c in re.sub(r"[0-9]+", "N", p or ""))
    return out or "-"


def repo_path(f):
    """A source path from the repo root (holt/src/..., rescue/src/...) when it has one."""
    f = f.replace("\\", "/")
    for c in ("holt/src/", "rescue/src/"):
        i = f.rfind("/" + c)
        if i >= 0:
            return f[i + 1:]
        if f.startswith(c):
            return f
    return f


def _crate_dir(func):
    s = func.lstrip("<")
    for c, d in OWN_CRATES.items():
        if s.startswith(c + "::"):
            return d
    return None


def own_file(f, func):
    """An own frame's file from the repo root; a crate-relative one (src/..., ./src/...: bko-holt
    built in holt/) takes its crate's dir from the function's crate."""
    p = repo_path(f)
    if p.startswith(("holt/src/", "rescue/src/")):
        return p
    if p.startswith("src/"):
        i = 0
    else:
        i = p.rfind("/src/")
        if i < 0:
            return p
        i += 1
    d = _crate_dir(func)
    return f"{d}/{p[i:]}" if d else p


def fn_name(func):
    """The last path part of a demangled name, its ::hHASH and generics left out; a closure
    (`{{closure}}`, `{closure#0}`) keeps its function."""
    f = func.strip()
    i = f.rfind("::h")
    if i >= 0 and len(f) - i == 19 and all(c in _HEXDIGITS for c in f[i + 3:]):
        f = f[:i]
    out, depth = [], 0
    for c in f:
        if c == "<":
            depth += 1
        elif c == ">" and depth > 0:
            depth -= 1
        elif depth == 0:
            out.append(c)
    out = "".join(out)
    parts = [p for p in out.split("::") if p and not p.startswith("{")]
    return parts[-1] if parts else out


def file_of_path(func):
    """A frame's file when the stack names none: its module path (bko_holt::probe::ext::probe is
    holt/src/probe/ext)."""
    parts = func.lstrip("<").split(" as ")[0].split("::")
    parts.pop()
    krate = OWN_CRATES.get(parts[0], "?") if parts else "?"
    return f"{krate}/src/{'/'.join(parts[1:])}"


_ADDR = re.compile(r"^0x[0-9a-fA-F]+ - ")


def frame_of(func, file=None):
    """FILE::FN of an own frame, or None when FUNC is not holt's or rescue's (FILE: the stack's
    FILE:LINE:COL, or None).  Own: FUNC names their crate, or, as a fuzz build's names have none
    (nightly's debug info: `read_gpt`, `{closure#0}`), FILE is in their src/; there a closure is no
    frame of its own, its function's comes below it."""
    func = _ADDR.sub("", func.strip())
    if not _crate_dir(func) and (
            file is None or fn_name(func).startswith("{")
            or not repo_path(file.rsplit(":", 2)[0]).startswith(("holt/src/", "rescue/src/"))):
        return None
    ff = own_file(file.rsplit(":", 2)[0], func) if file is not None else file_of_path(func)
    return f"{ff}::{fn_name(func)}"


def own_frames(text, n=3):
    """The top N own frames of the stacks in TEXT: ASan's `#N 0xADDR in FUNC FILE:LINE:COL` and
    Rust's backtrace (`N: [0xADDR - ]FUNC`, then `at FILE:LINE:COL`)."""
    lines = _lines(text or "")
    out = []

    def push(func, file):
        fr = frame_of(func, file)
        if fr and (not out or out[-1] != fr):
            out.append(fr)

    for i, line in enumerate(lines):
        t = line.lstrip()
        if t.startswith("#"):
            if " in " in t:
                rest = t.split(" in ", 1)[1]
                j = rest.rfind(" ")
                if j >= 0 and (".rs:" in rest[j + 1:] or rest.endswith(".rs")):     # ASan: a frame without a line
                    push(rest[:j], rest[j + 1:])
                else:
                    push(rest, None)
        elif ": " in t:
            num, func = t.split(": ", 1)
            if num and num.isascii() and num.isdigit():
                nxt = lines[i + 1].lstrip() if i + 1 < len(lines) else ""
                file = nxt[3:].strip() if nxt.startswith("at ") and ".rs:" in nxt else None
                push(func, file)
    return out[:n]


def _place_of(s):
    parts = s.strip().rsplit(":", 2)
    if len(parts) < 3 or not (parts[1].isascii() and parts[1].isdigit()):
        return None
    return repo_path(parts[0]), int(parts[1])


def _parse_finding(line):
    rest = line[len(MARK):].lstrip()
    head = rest.split(": ", 1)[0]
    f = {"oracle": "", "path": "-", "class": "", "module": ""}
    for kv in head.split():
        if "=" not in kv:
            return None
        k, v = kv.split("=", 1)
        if k in f:
            f[k] = v
    return f if f["oracle"] else None


def parse(text):
    """sig.rs parse(): (kind, fields) of a log's first OG2-FINDING line, else of its crash; None
    when it shows neither."""
    t = text or ""
    lines = _lines(t)
    for line in lines:
        if MARK in line:
            f = _parse_finding(line[line.find(MARK):])
            if f:
                return "oracle", f
            break
    cls, message, at = None, "", None
    for i, line in enumerate(lines):
        if "panicked at " in line:
            rest = line.split("panicked at ", 1)[1]
            if rest.startswith("'"):
                if "', " in rest[1:]:
                    message, place = rest[1:].rsplit("', ", 1)
                    at = _place_of(place)
            else:
                at = _place_of(rest.rstrip(":"))
                m = []
                for x in lines[i + 1:]:
                    if not x or x.startswith(("note:", "stack backtrace", "==", "thread '")):
                        break
                    m.append(x)
                message = "\n".join(m)
            cls = "panic"
            break
    if "has overflowed its stack" in t:
        cls, message = "stack-overflow", ""
    asan = next((x for x in lines if "ERROR: AddressSanitizer: " in x), None)
    if asan is not None:
        after = asan.split("AddressSanitizer: ")[1]
        kind = (after.split() or ["unknown"])[0]
        cls = "asan-" + kind.lower().rstrip(":")
        if not message:
            message = after
    elif "ERROR: LeakSanitizer: detected memory leaks" in t:
        cls = "leak"
    elif "ERROR: libFuzzer: out-of-memory" in t:
        cls = "oom"
        x = next((x for x in lines if "out-of-memory" in x), "")
        message = x.split("libFuzzer: ")[1] if "libFuzzer: " in x else ""
    elif "ERROR: libFuzzer: timeout" in t:
        cls, message = "timeout", ""
    elif cls is None and ("ERROR: libFuzzer: deadly signal" in t or "ERROR: libFuzzer: crash" in t):
        cls = "abort"
    if cls is None:
        return None
    frames = own_frames(t)
    if not frames and at:
        frames = [f"{at[0]}::?"]
    return "crash", {"class": cls, "message": norm_message(message), "frames": frames[:3]}


def parse_crash(text):
    """A crash report's fields; one no crash shows in (a plain failing exit) is an abort with no
    message (og2lib's fallback; sig.rs gives no SIG there)."""
    p = parse(text)
    if p and p[0] == "crash":
        return p[1]
    return {"class": "abort", "message": "", "frames": own_frames(text)}


_SAN = re.compile(r"ERROR: (?:Address|Leak|Thread|Memory)Sanitizer: ([A-Za-z0-9_-]+)")


def parse_ub(text, tool):
    m = _SAN.search(text or "") or re.search(r"(Undefined Behavior|data race)", text or "")
    kind = m.group(1) if m else "report"
    return {"tool": tool, "report_kind": kind, "frames": own_frames(text)}


def _line(v):
    return "" if v is None else str(v)


def canonical(kind, fields, fork=None):
    """The text a SIG hashes (the kind's own fields only, normalized)."""
    if kind not in KINDS:
        raise Og2Error(f"finding kind {kind!r} not one of {', '.join(KINDS)}")
    f = {k: fields.get(k) for k in FIELDS[kind]}
    if kind == "crash":
        f["message"] = norm_message(f["message"])
    if kind in ("crash", "ub"):
        f["frames"] = list(f["frames"] or [])[:3]
    elif kind == "oracle":
        f["path"] = norm_path(f["path"])
    elif kind == "layout":
        f["ops"] = sorted(_line(x) for x in (f["ops"] or []))
    if kind == "fault" and f["outcome"] not in OUTCOMES + (None,):
        raise Og2Error(f"fault outcome {f['outcome']!r} not one of {', '.join(OUTCOMES)}")
    out = [kind]
    for k in FIELDS[kind]:
        v = f[k]
        if isinstance(v, (list, tuple)):
            out.extend(_line(x) for x in v)
        else:
            out.append(_line(v))
    if fork:
        out += ["fork", _line(fork.get("tool")), _line(fork.get("version"))]
    return "\n".join(out)


def make(kind, fields, fork=None):
    """The 16-hex SIG of KIND with FIELDS."""
    return sha256_hex(canonical(kind, fields, fork))[:16]


def fields_of(raw):
    """(kind, fields) of a raw finding: its "fields", its parsed "report", or its top-level fields."""
    kind = raw.get("kind")
    if raw.get("fields"):
        return kind, dict(raw["fields"])
    if kind == "crash" and "report" in raw:
        return parse(raw["report"]) or ("crash", parse_crash(raw["report"]))
    if kind == "ub" and "report" in raw:
        return kind, parse_ub(raw["report"], raw.get("tool"))
    if kind in FIELDS and any(k in raw for k in FIELDS[kind]):
        return kind, {k: raw.get(k) for k in FIELDS[kind]}
    raise Og2Error(f"a raw {kind} finding needs its fields")


def of(raw):
    """(raw, fields, SIG) of a raw finding, RAW's kind as parsed (a crash report with an
    OG2-FINDING line is that oracle finding).  A "sig" the raw carries (og2-replay sig's) must
    agree."""
    kind, fields = fields_of(raw)
    s = make(kind, fields, raw.get("fork"))
    if raw.get("sig") and raw["sig"] != s:
        raise Og2Error(f"the raw finding's sig {raw['sig']} is not og2lib's {s} (sig.py and sig.rs disagree)")
    if kind != raw.get("kind"):
        raw = dict(raw, kind=kind)
    return raw, fields, s


def same_crash(a, b):
    """True when two crashes' fields show one bug whatever build each ran in: their class and own frames.  Not
    their message: the standard library words a panic differently from one Rust to the next, so two builds' SIGs
    of one bug may differ.  Only a crash replayed in the build that found it is compared by SIG."""
    return a.get("class") == b.get("class") and list(a.get("frames") or ())[:3] == list(b.get("frames") or ())[:3]


def raw_sig(raw):
    return of(raw)[2]


# --- cause keys (§5.6) ---------------------------------------------------------------------------
# A finding's cause key CK, beside its SIG, computed here only (not in sig.rs); vectors in
# sig-golden.tsv's `ck` rows.  SIGs with one CK count as one cause: `og2 bundle` never splits
# one, and groups CKs by their FILE.  The text is the kind and its CK fields joined by "|":
#   crash     crash|CLASS|F1          (F1 the top own frame FILE::FN; none: crash|CLASS|-)
#   ub        ub|REPORT_KIND|F1       (the race or UB report's kind as its class)
#   oracle    oracle|ID|MODULE
#   fault     fault|PROGRAM|OPERATION|OUTCOME   (og2's own: not a fork finding)
#   layout    layout|CHECK
#   weak-test weak-test|FILE|FUNCTION
# guest/tree findings and every fork SIG have none: they become fork items and get no fixer.
# ck_file(): the FILE a CK groups under: F1's file (crash, ub), the module's file in its crate
# (oracle: CRATE/src/MODULE as a path, .rs; the crate from the finding's target), the weak test's
# file; for a CK with no file (fault, layout, no frame) the CK itself, so it bundles alone.

CK_SEP = "|"


def cause_key(kind, fields, fork=None):
    """The CK text of a finding, or None (guest/tree, any fork finding)."""
    if fork or kind == "guest" or kind not in KINDS:
        return None
    f = fields or {}
    if kind in ("crash", "ub"):
        fr = list(f.get("frames") or [])
        cls = f.get("class") if kind == "crash" else f.get("report_kind")
        parts = [kind, _line(cls), fr[0] if fr else "-"]
    elif kind == "oracle":
        parts = [kind, _line(f.get("oracle")), _line(f.get("module"))]
    elif kind == "fault":
        parts = [kind, _line(f.get("program")), _line(f.get("operation")), _line(f.get("outcome"))]
    elif kind == "layout":
        parts = [kind, _line(f.get("check"))]
    else:                                     # weak-test
        parts = [kind, _line(f.get("file")), _line(f.get("function"))]
    return CK_SEP.join(p.replace(CK_SEP, "/") for p in parts)


def module_file(crate, module):
    """CRATE/src/MODULE.rs of an oracle's module (term::keys: rescue/src/term/keys.rs)."""
    m = (module or "").replace("::", "/").replace(".", "/").strip("/")
    return f"{crate or '?'}/src/{m or 'lib'}.rs"


def crate_of_target(target):
    """holt or rescue of a fuzz target name (holt.parttable, rescue/text_secrets), or None."""
    t = (target or "").replace("/", ".")
    c = t.split(".", 1)[0]
    return c if c in ("holt", "rescue") and "." in t else None


_UNSET = object()


def ck_file(kind, fields, ck=_UNSET, crate=None, fork=None):
    """The FILE a cause key groups under (see above); None when the finding has no CK."""
    ck = cause_key(kind, fields, fork) if ck is _UNSET else ck
    if ck is None:
        return None
    f = fields or {}
    if kind in ("crash", "ub"):
        fr = list(f.get("frames") or [])
        if fr and "::" in fr[0]:
            return fr[0].rsplit("::", 1)[0]
        return ck
    if kind == "oracle":
        return module_file(crate, f.get("module"))
    if kind == "weak-test":
        return _line(f.get("file")) or ck
    return ck


def frame_files(fields):
    """The files of a finding's own frames (its stack passes through them)."""
    return [fr.rsplit("::", 1)[0] for fr in (fields or {}).get("frames") or () if "::" in fr]
