"""Finding signatures (ottergrind2.md §5.2).

A SIG is the first 16 hex of the sha256 of the canonical JSON of the kind and its
signature inputs:

  crash     class (panic, oom, timeout, abort, stack-overflow, asan-KIND), the message with
            numbers and addresses replaced by N, the top 3 frames inside our crates (file::fn, no
            line numbers).  Not the source or target: S1 and S5 hitting one panic share a SIG.
  oracle    property or oracle id, the first differing field's path pattern (indices -> N),
            the value class, the module the oracle names
  fault     fault kind, program, operation, outcome class, error class or code, the first
            differing entry's kind and fsmeta kind
  guest     OS, fs, tool direction, fsmeta kind, entry kind, attribute name or namespace, value class
  layout    tier, failing check id, the shrunk case's edit ops (sorted)
  weak-test file, function, mutation operator
  ub        tool, report kind, top 3 own frames
A fork finding (restic-bko or rustic-bko) adds the tool and its version.

raw_sig(raw) takes a raw finding as og2-host's handlers write it to JOB/findings.jsonl:
{"kind": K, "fields": {...}} with the inputs above, or for crash and ub {"kind": K, "report":
TEXT} that parse_crash()/parse_ub() read; "fork": {"tool": T, "version": V} on a fork finding.
"""

import re

from . import Og2Error, canonical, sha256_hex

OWN_CRATES = ("bko_holt", "bko_rescue", "bko_recovery_words")
KINDS = ("crash", "oracle", "fault", "guest", "layout", "weak-test", "ub")
FIELDS = {
    "crash": ("class", "message", "frames"),
    "oracle": ("oracle", "path", "value_class", "module"),
    "fault": ("fault", "program", "operation", "outcome", "error", "entry_kind", "fsmeta_kind"),
    "guest": ("os", "fs", "direction", "fsmeta_kind", "entry_kind", "attr", "value_class"),
    "layout": ("tier", "check", "ops"),
    "weak-test": ("file", "function", "operator"),
    "ub": ("tool", "report_kind", "frames"),
}
OUTCOMES = ("silent-wrong", "repo-broken", "uncoded-failure", "rerestore-differs")

_HEX = re.compile(r"0x[0-9a-fA-F]+")
_NUM = re.compile(r"(?<![A-Za-z0-9_.])-?\d+(\.\d+)?")
_HASH = re.compile(r"::h[0-9a-f]{16}$")


def norm_message(msg):
    """Numbers and addresses -> N, whitespace folded, at most 300 characters."""
    m = _HEX.sub("N", msg or "")
    m = _NUM.sub("N", m)
    return " ".join(m.split())[:300]


def norm_path(p):
    """A field path's pattern: [3] -> [N], .3. -> .N."""
    p = re.sub(r"\[\d+\]", "[N]", p or "")
    return re.sub(r"(?<=[./])\d+(?=[./]|$)", "N", p)


def _own(symbol):
    s = symbol.lstrip("<")
    return any(s.startswith(c + "::") for c in OWN_CRATES)


def frame_of(symbol, at=None):
    """file::fn of an own frame: FILE from its `at` path (from src/ on), else the module path;
    FN the symbol's last segment that is not a closure."""
    sym = _HASH.sub("", symbol.strip())
    sym = re.sub(r"<[^<>]*>", "", re.sub(r"<[^<>]*>", "", sym))     # generic args, two levels
    segs = [s for s in sym.split("::") if s and not s.startswith("{{")]
    fn = segs[-1] if segs else sym
    if at:
        m = re.search(r"(src/[^:]+\.rs)", at)
        if m:
            return f"{m.group(1)}::{fn}"
    mod = "/".join(segs[1:-1]) or segs[0] if segs else ""
    return f"{mod}::{fn}"


_BT_RUST = re.compile(r"^\s*\d+:\s+(?:0x[0-9a-f]+ - )?(\S.*?)\s*$")
_BT_AT = re.compile(r"^\s+at\s+(\S+)")
_BT_SAN = re.compile(r"^\s*#\d+\s+0x[0-9a-f]+\s+in\s+(\S+)(?:\s+(\S+))?")


def own_frames(text, n=3):
    """The top N own frames of a Rust or sanitizer backtrace in TEXT."""
    out = []
    lines = (text or "").splitlines()
    for i, line in enumerate(lines):
        m = _BT_SAN.match(line)
        if m:
            sym, at = m.group(1), m.group(2)
        else:
            m = _BT_RUST.match(line)
            if not m:
                continue
            sym = m.group(1)
            nxt = lines[i + 1] if i + 1 < len(lines) else ""
            a = _BT_AT.match(nxt)
            at = a.group(1) if a else None
        if _own(sym):
            f = frame_of(sym, at)
            if not out or out[-1] != f:
                out.append(f)
            if len(out) >= n:
                break
    return out


_PANIC_NEW = re.compile(r"panicked at [^\n]*?:\d+:\d+:\n(.*)")
_PANIC_OLD = re.compile(r"panicked at '(.*?)', ")
_ASAN = re.compile(r"ERROR: (?:Address|Leak|Thread|Memory)Sanitizer: ([A-Za-z0-9_-]+)")


def parse_crash(text):
    """{class, message, frames} of a crash report (a panic, libFuzzer's or a sanitizer's)."""
    t = text or ""
    cls, msg = "abort", ""
    m = _ASAN.search(t)
    if "has overflowed its stack" in t or (m and m.group(1) == "stack-overflow"):
        cls, msg = "stack-overflow", "stack overflow"
    elif m:
        cls, msg = f"asan-{m.group(1)}", m.group(1)
    elif "out-of-memory" in t or "memory allocation of" in t:
        cls, msg = "oom", "out of memory"
    elif "ERROR: libFuzzer: timeout" in t or "timeout after" in t:
        cls, msg = "timeout", "timeout"
    else:
        p = _PANIC_NEW.search(t) or _PANIC_OLD.search(t)
        if p:
            cls, msg = "panic", p.group(1).splitlines()[0] if p.group(1) else ""
    return {"class": cls, "message": norm_message(msg), "frames": own_frames(t)}


def parse_ub(text, tool):
    m = _ASAN.search(text or "") or re.search(r"(Undefined Behavior|data race)", text or "")
    kind = m.group(1) if m else "report"
    return {"tool": tool, "report_kind": kind, "frames": own_frames(text)}


def make(kind, fields, fork=None):
    """The 16-hex SIG of KIND with FIELDS (only the kind's own, normalized)."""
    if kind not in KINDS:
        raise Og2Error(f"finding kind {kind!r} not one of {', '.join(KINDS)}")
    f = {k: fields.get(k) for k in FIELDS[kind]}
    if kind == "crash":
        f["message"] = norm_message(f["message"])
        f["frames"] = list(f["frames"] or [])[:3]
    elif kind == "ub":
        f["frames"] = list(f["frames"] or [])[:3]
    elif kind == "oracle":
        f["path"] = norm_path(f["path"])
    elif kind == "layout":
        f["ops"] = sorted(f["ops"] or [])
    if kind == "fault" and f["outcome"] not in OUTCOMES + (None,):
        raise Og2Error(f"fault outcome {f['outcome']!r} not one of {', '.join(OUTCOMES)}")
    doc = {"kind": kind, "in": f}
    if fork:
        doc["fork"] = {"tool": fork.get("tool"), "version": fork.get("version")}
    return sha256_hex(canonical(doc))[:16]


def fields_of(raw):
    """A raw finding's signature fields: its own "fields", or parsed from its "report"."""
    kind = raw.get("kind")
    if raw.get("fields"):
        return dict(raw["fields"])
    if kind == "crash":
        return parse_crash(raw.get("report", ""))
    if kind == "ub":
        return parse_ub(raw.get("report", ""), raw.get("tool"))
    raise Og2Error(f"a raw {kind} finding needs its fields")


def raw_sig(raw):
    return make(raw.get("kind"), fields_of(raw), raw.get("fork"))
