#!/usr/bin/env python3
"""S4b `[bb]`'s oracle and tool knowledge (ottergrind2.md §4.4 "S4b", rules 1-6; OG2-8): what the host
runner (bbfault.py), the fault guest's runner (bbguest.py) and a fork item's replay.sh share.  Stdlib
only, no og2lib import: it also runs from a fork item's files/ and, as `bbtool.py g-*`, as root inside
the fault guest (with trees.py and fsmeta.py beside it).

  tool lines     restic-bko's and rustic-bko's command lines for each operation (compare.py's and
                 parity.py's flags; a tag per backup, og2-sN, so a snapshot finds the source record
                 it must restore to)
  exit tables    restic-bko's documented codes (EXIT["restic"]) and rustic-bko's classes; a code not
                 in its tool's table is an uncoded failure.  Unverified until `bbfault.py
                 exit-probe` ran on the farm (§4.4 rule 4, Open 1: "the tools' exit codes (OG2-8)").
  causes         what a non-zero exit's output names: enospc, eio, readonly, lock, damaged, killed,
                 interrupted (cause_of); rule 4 wants the fault's own (EXPECT_CAUSE)
  fault-accept   testvm/og2/fault-accept.tsv: exact upstream messages an interrupted run may leave in
                 a check's output, each with its doc link (load_accept, accepted); check_verdict()
                 is rule 1 on one check's exit and output
  load trees     a seeded tree in trees.py's format, plain metadata (S4b grinds faults, not values:
                 P8/P9 do that), bulk files so a kill lands mid-write, and late entries (new files
                 and one rewritten) planted between the two backups
  judge()        rules 1-6 over a case's observations: raw findings of kind "fault" with the fork's
                 tool and version (every S4b finding is a fork item, §4.4)
  guest helper   `bbtool.py g-CMD ...` in the fault guest: mkfs on a dm linear map, mount, plant,
                 record, run a tool (timed, optionally in the background), FIEMAP extents, repo file
                 lists, tears; one JSON line out.
"""

import json
import os
import random
import re
import subprocess
import sys
import time

try:
    from . import trees as T
except ImportError:                              # a script: og2lib/, a fork item's files/, the guest
    import trees as T

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = {"restic": "restic-bko", "rustic": "rustic-bko"}
TOOLS = ("restic", "rustic")
KEY_TEXT = "og2-s4b-test-key\n"
TAG = "og2-s{}"
HOST_FAULTS = ("kill", "enospc", "torn")
GUEST_FAULTS = ("eio", "flaky-errors", "flaky-drops", "power-cut")
FAULTS = HOST_FAULTS + GUEST_FAULTS
# Which operations each fault meets (§4.4's S4b table, "Against").
OPS = {"kill": ("backup", "restore", "prune", "check"), "enospc": ("backup", "prune", "restore"),
       "torn": ("backup",), "eio": ("backup", "restore-repo", "restore-target"),
       "flaky-errors": ("backup", "prune"), "flaky-drops": ("backup",), "power-cut": ("backup", "prune", "forget")}
# Rule 4: the cause a failing operation must name under each fault (None: any named cause).
EXPECT_CAUSE = {"enospc": ("enospc",), "eio": ("eio", "readonly"), "flaky-errors": ("eio", "readonly"),
                "torn": ("damaged",), "kill": None, "flaky-drops": None, "power-cut": None}

# --- exit codes (rule 4) ------------------------------------------------------------------------
# restic's documented codes (https://restic.readthedocs.io/en/stable/075_scripting.html#exit-codes);
# rustic-bko exits 1 on any error (anyhow), 101 on a Rust panic (uncoded).  Killed: -9/137 (ours).
EXIT = {
    "restic": {0: "ok", 1: "fatal", 2: "go-runtime-error", 3: "source-incomplete", 10: "no-repository",
               11: "lock-failed", 12: "wrong-password", 130: "interrupted"},
    "rustic": {0: "ok", 1: "error"},
}
UNCODED_EXITS = {"restic": {2: "go-runtime-error"}, "rustic": {101: "panic"}}
KILLED = (-9, 137)


def code_class(tool, rc):
    """The exit's class in TOOL's table, or None (not in it: uncoded)."""
    if rc in KILLED:
        return "killed"
    return EXIT.get(tool, {}).get(rc)


CAUSES = (
    ("enospc", re.compile(r"no space left on device|\bENOSPC\b|disk quota exceeded|not enough space", re.I)),
    ("eio", re.compile(r"input/output error|\bEIO\b|i/o error", re.I)),
    ("readonly", re.compile(r"read-only file system|\bEROFS\b", re.I)),
    ("lock", re.compile(r"already locked|unable to create lock|failed to lock|repository is locked", re.I)),
    ("interrupted", re.compile(r"\binterrupted\b|signal (interrupt|terminated)", re.I)),
    ("damaged", re.compile(r"ciphertext verification failed|unexpected EOF|hash (mismatch|does not match)|"
                           r"does not match|invalid (data|pack|index|snapshot|header)|corrupt|damaged|truncated|"
                           r"not found|no such file|missing|decrypt|\bMAC\b|wrong (length|size)|short read|"
                           r"incomplete|unable to (open|load|read)", re.I)),
)
PANIC = re.compile(r"^(panic:|thread '.*' panicked|fatal error: )", re.M)


def causes_of(text):
    """Every cause TEXT names, in CAUSES order."""
    return [name for name, rx in CAUSES if rx.search(text or "")]


def cause_of(rc, text):
    """The first cause a failing exit names ("killed" for a SIGKILL), or None."""
    if rc in KILLED:
        return "killed"
    c = causes_of(text)
    return c[0] if c else None


def rule4(tool, fault, rc, text):
    """Rule 4 on one failing exit: (ok, error class for the SIG).  A Go or Rust panic, a code not in
    the tool's table, no named cause, or a cause other than the fault's is an uncoded failure."""
    if rc == 0 or rc in KILLED:
        return True, ""
    if PANIC.search(text or "") or rc in UNCODED_EXITS.get(tool, {}):
        return False, f"panic:exit-{rc}"
    if code_class(tool, rc) is None:
        return False, f"exit-{rc}-not-in-table"
    found = causes_of(text)
    if not found:
        return False, f"uncoded:exit-{rc}"
    want = EXPECT_CAUSE.get(fault)
    if want and not any(c in found for c in want) and "lock" not in found:
        return False, f"misnamed:{found[0]}-for-{want[0]}"
    return True, ""


# --- fault-accept.tsv (rule 1) -------------------------------------------------------------------

def accept_path():
    for p in (os.path.join(HERE, "fault-accept.tsv"), os.path.join(os.path.dirname(HERE), "fault-accept.tsv")):
        if os.path.isfile(p):
            return p
    return os.path.join(os.path.dirname(HERE), "fault-accept.tsv")


PLACEHOLDERS = {"{n}": r"\d+", "{id}": r"[0-9a-f]{8,64}", "{path}": r"\S+", "{any}": r".*?"}


def template_rx(msg):
    """An exact upstream message with its placeholders ({n} digits, {id} hex, {path}, {any})."""
    out, i = [], 0
    for m in re.finditer(r"\{(n|id|path|any)\}", msg):
        out.append(re.escape(msg[i:m.start()]))
        out.append(PLACEHOLDERS[m.group(0)])
        i = m.end()
    out.append(re.escape(msg[i:]))
    return re.compile("".join(out))


def load_accept(path=None):
    """[(tool, op, compiled message, doc)] of fault-accept.tsv: tool restic|rustic|*, op an
    operation or *, an exact message, a doc link (every row needs one)."""
    rows = []
    p = path or accept_path()
    with open(p, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            if not line.strip() or line.startswith("#"):
                continue
            parts = line.rstrip("\n").split("\t")
            if len(parts) != 4 or not all(x.strip() for x in parts):
                raise ValueError(f"{p}:{n}: tool, op, message, doc (four tab-separated fields)")
            tool, op, msg, doc = parts
            if tool not in TOOLS + ("*",):
                raise ValueError(f"{p}:{n}: tool {tool!r}")
            if not doc.startswith("https://"):
                raise ValueError(f"{p}:{n}: a doc link (https://...) for every accepted message")
            rows.append((tool, op, template_rx(msg.strip()), doc))
    return rows


LOG_PREFIX = re.compile(r"^(\[?\d{4}-\d\d-\d\d[T ][0-9:.]+Z?\]?\s+)?(\[?(ERROR|WARN|INFO|DEBUG)\]?:?\s+)?")


def strip_line(line):
    return LOG_PREFIX.sub("", line.strip(), count=1).strip()


def accepted(tool, op, line, rows):
    s = strip_line(line)
    return any((t in (tool, "*")) and (o in (op, "*")) and rx.fullmatch(s) for t, o, rx, _ in rows)


ERROR_LINE = re.compile(r"(?i)(^|[^a-z])(error|errors|fatal|panic|panicked|damaged|corrupt\w*|unexpected eof|"
                        r"mismatch|failed|invalid|not found|missing)([^a-z]|$)")
BENIGN = (re.compile(r"(?i)^no errors were found\.?$"), re.compile(r"(?i)\b0 errors\b"),
          re.compile(r"(?i)^check (succeeded|finished)"))


def error_lines(text):
    out = []
    for line in (text or "").splitlines():
        s = strip_line(line)
        if s and ERROR_LINE.search(s) and not any(b.search(s) for b in BENIGN):
            out.append(s[:300])
    return out


def check_verdict(tool, rc, text, rows, op="check"):
    """Rule 1 on one `check --read-data`: (pass|accepted|fail, [error lines not accepted]).  A check
    that exits 0 but prints errors fails too (a log line is no pass)."""
    bad = [ln for ln in error_lines(text) if not accepted(tool, op, ln, rows)]
    if rc == 0 and not bad:
        return "pass", []
    if rc != 0 and not bad and any(accepted(tool, op, ln, rows) for ln in (text or "").splitlines()):
        return "accepted", []
    return "fail", bad or [f"exit {rc}"]


def check_loud(rc, text):
    """A check that says the repo is damaged: a non-zero exit or an error line."""
    return rc != 0 or bool(error_lines(text))


# --- tool command lines ----------------------------------------------------------------------------

def base_args(tool, repo, key):
    a = ["-r", repo, "--password-file", key, "--no-cache"]
    return a + (["--no-progress"] if tool == "rustic" else [])


def args_of(tool, op, repo, key, src=None, dst=None, tag=None, snap="latest"):
    """TOOL's argv (after its path) for OP: init, backup, restore, check, snapshots, forget, prune,
    forget-prune, unlock, version."""
    b = base_args(tool, repo, key)
    r = tool == "rustic"
    if op == "version":
        return ["--version"] if r else ["version"]
    if op == "init":
        return b + (["init"] if r else ["init", "-q"])
    if op == "backup":
        tags = ["--tag", tag] if tag else []
        return b + (["backup", "--set-atime", "yes"] + tags + [src] if r else
                    ["backup", "-q", "--with-atime"] + tags + [src])
    if op == "restore":
        return b + (["restore", "--numeric-id", f"{snap}:{src}", dst] if r else
                    ["restore", "-q", f"{snap}:{src}", "--target", dst])
    if op == "check":
        return b + ["check", "--read-data"]
    if op == "snapshots":                              # read with restic-bko, either tool's repo
        return ["-r", repo, "--password-file", key, "--no-cache", "--no-lock", "snapshots", "--json"]
    if op == "forget":
        return b + ["forget", "--keep-last", "1"]
    if op in ("prune", "forget-prune"):
        return b + (["forget", "--keep-last", "1", "--prune"] if op == "forget-prune" else ["prune"])
    if op == "unlock":
        return b + ["unlock"]
    raise ValueError(f"no tool operation {op!r}")


def snapshots_of(rc, text):
    """[{id, tags, time}] from restic-bko's `snapshots --json`, or None (unreadable)."""
    if rc:
        return None
    try:
        doc = json.loads(text)
    except ValueError:
        return None
    if not isinstance(doc, list):
        return None
    return [{"id": s.get("id"), "tags": list(s.get("tags") or ()), "time": s.get("time")} for s in doc
            if isinstance(s, dict) and s.get("id")]


def tag_index(tags):
    for t in tags or ():
        m = re.fullmatch(r"og2-s(\d+)", str(t))
        if m:
            return int(m.group(1))
    return None


# --- load trees ------------------------------------------------------------------------------------

MiB = 1 << 20


def load_tree(seed, fs, bulk_mib=48):
    """A tree for S4b: plain metadata, about BULK_MIB of data in a few bulk files (so a kill lands
    mid-write), small files, a sparse file, a symlink and a hard link; "late" entries (new bulk files
    and one rewritten small file) are planted between backups 0 and 1."""
    r = random.Random(f"og2-s4b-load:{fs}:{seed}")
    out, late = [], []
    t0 = T.PLAIN_MTIME_NS

    def add(lst, kind, path, **kw):
        e = {"i": len(out) + len(late), "kind": kind, "path": path.hex(), "mtime_ns": t0 + len(out) + len(late)}
        if kind != "symlink" and kind != "hardlink":
            e["mode"] = 0o755 if kind == "dir" else 0o644
        e.update(kw)
        lst.append(e)
        return e

    for d in (b"a", b"b", b"c", b"a/sub"):
        add(out, "dir", d)
    small = []
    cap = min(3 * MiB, max(2, bulk_mib) * MiB // 2)       # small trees (unit tests, soak) stay small
    for k in range(r.randrange(6, 13)):
        size = r.choice([0, 1, 4095, 4096, 65537, r.randrange(1, 200000), r.randrange(1, cap)])
        small.append(add(out, "file", r.choice([b"a", b"b", b"c", b"a/sub"]) + b"/f%d" % k, size=size, holes=[],
                         fill=r.randrange(1 << 30)))
    total = bulk_mib * MiB
    nb = r.randrange(2, 5)
    for k in range(nb):
        add(out, "file", b"b/bulk%d" % k, size=max(MiB, total // 2 // nb + r.randrange(0, MiB)), holes=[],
            fill=r.randrange(1 << 30))
    sp = 8 * MiB if bulk_mib >= 8 else 2 * MiB
    add(out, "file", b"c/sparse", size=sp, holes=[[MiB // 2 if sp < 8 * MiB else MiB, sp // 2]], fill=r.randrange(1 << 30))
    add(out, "symlink", b"a/link", to=b"../b/bulk0".hex())
    add(out, "hardlink", b"c/hard", to=small[0]["path"])
    for k in range(r.randrange(1, 4)):
        add(late, "file", b"a/late%d" % k, size=max(MiB, total // 2 // 3 + r.randrange(0, MiB)), holes=[],
            fill=r.randrange(1 << 30))
    re_ = dict(r.choice([e for e in small if e is not small[0]] or small))
    re_.update(i=len(out) + len(late), size=r.randrange(1, 300000), fill=r.randrange(1 << 30))
    late.append(re_)
    return {"v": 1, "generator": "og2-s4b-load-1", "seed": seed, "fs": fs, "entries": out, "late": late}


def tree_bytes(tree):
    n = 0
    for e in list(tree.get("entries") or ()) + list(tree.get("late") or ()):
        if e["kind"] == "file":
            n += e["size"] - sum(h[1] for h in e.get("holes") or ())
    return n


def image_bytes(tree):
    """A loop image or scratch fs for TREE: its data twice and 128 MiB, at least 320 MiB (mkfs.xfs)."""
    return max(320 * MiB, (2 * tree_bytes(tree) + 128 * MiB + MiB - 1) // MiB * MiB)


def valid(tree):
    probs = T.valid({"entries": tree.get("entries")})
    late = tree.get("late") or []
    if any(e["kind"] != "file" for e in late):
        probs.append("late entries are files")
    return probs


# --- records ---------------------------------------------------------------------------------------

def clean_record(rec):
    """A fsmeta record without og2's own markers (the filler, the fakes' marker files)."""
    return {p: e for p, e in (rec or {}).items() if not os.path.basename(p).startswith(".og2-")}


def diff_info(differences, before, after):
    """{"diff": {fsmeta kind: [paths]}, "kinds": {path: entry type}} of a restore against its source
    record (DIFFERENCES: fsmeta.differences)."""
    before, after = clean_record(before), clean_record(after)
    diff = differences(before, after)
    kinds = {p: ((before.get(p) or after.get(p) or {}).get("type") or "") for ps in diff.values() for p in ps}
    return {"diff": diff, "kinds": kinds}


def first_diff(diff, kinds=None):
    """(entry kind, fsmeta kind, path) of the first difference, or ("", "", "")."""
    for kind in sorted(diff):
        for p in diff[kind]:
            t = (kinds or {}).get(p) or ""
            return ({"symlink": "link", "chardev": "dev", "blockdev": "dev"}.get(t, t), kind, p)
    return "", "", ""


def diff_summary(diff, n=8):
    out = []
    for kind in sorted(diff):
        ps = diff[kind]
        out.append(f"{kind}: {len(ps)} path(s): " + ", ".join(str(p)[:80] for p in ps[:n]))
    return out


# --- the judge (rules 1-6) ----------------------------------------------------------------------------

def finding(case, outcome, operation, error, summary, evidence, versions, program=None, entry_kind="",
            fsmeta_kind=""):
    tool = program or case["tool"]
    ev = [str(x)[:300] for x in evidence if x is not None][:30]
    return {"kind": "fault",
            "fields": {"fault": case["fault"], "program": TOOL[tool], "operation": operation, "outcome": outcome,
                       "error": error, "entry_kind": entry_kind, "fsmeta_kind": fsmeta_kind},
            "fork": {"tool": TOOL[tool], "version": (versions or {}).get(tool) or "?"},
            "summary": summary[:300], "evidence": ev, "excerpt": "\n".join(ev)}


def tail(text, n=8):
    return (text or "").strip().splitlines()[-n:]


def judge(case, obs, versions, rows):
    """Rules 1-6 over CASE's observations OBS: [raw fault findings].

    OBS: op {rc, out, fired, secs} (the faulted operation; fired: the fault met it), checks
    {tool: {rc, out}} (after the fault, the fault gone; unlocked: restic unlock ran first),
    snapshots ([{id, tags}] or None), restores [{tag, id, rc, out, diff, kinds}] (every snapshot by
    the case's tool onto a fresh fs; diff_info's), rerestore {rc, out, diff, kinds} (rule 5: the
    restore over the leftovers, the fault gone), torn {file, kind, state writing|committed, mode},
    next_backup {rc, out}, src {fault_list: [paths]} (rule 6), op_restore {diff, kinds} (a faulted
    restore's own target after it), new_snapshot (the faulted backup's tag is in the listing)."""
    fault, tool, op = case["fault"], case["tool"], case["op"]
    opname = {"restore-repo": "restore", "restore-target": "restore", "forget-prune": "prune"}.get(op, op)
    out = []
    o = obs.get("op") or {}
    rc, text = o.get("rc"), o.get("out") or ""
    torn = obs.get("torn")
    # Rule 4: the faulted operation's own failure names its cause.
    if rc not in (None, 0) and not (fault in ("kill", "torn", "power-cut") and o.get("fired")):
        ok, err = rule4(tool, fault, rc, text)
        if not ok:
            out.append(finding(case, "uncoded-failure", opname, err,
                               f"{TOOL[tool]} {opname} under {fault} exits {rc} without naming the cause ({err})",
                               [f"exit {rc}"] + tail(text), versions))
    # Rule 6 (source faults): a backup exiting 0 with a listed file in its set; listed files absent or
    # named; files off the list restore as recorded (the restores below).
    src = obs.get("src") or {}
    flist = list(src.get("fault_list") or ())
    if fault == "eio" and op == "backup" and flist and o.get("fired", True):
        if rc == 0:
            out.append(finding(case, "silent-wrong", "backup", "exit-0-with-unreadable-source",
                               f"{TOOL[tool]} backup exits 0 though {len(flist)} source file(s) met EIO "
                               f"({'restic must exit 3' if tool == 'restic' else 'rustic-bko must exit non-zero'})",
                               ["fault list: " + ", ".join(flist[:8])] + tail(text), versions))
    # Flaky errors: an exit 0 must have left its snapshot.
    if fault == "flaky-errors" and op == "backup" and rc == 0 and obs.get("new_snapshot") is False:
        out.append(finding(case, "silent-wrong", "backup", "exit-0-no-snapshot",
                           f"{TOOL[tool]} backup exits 0 under dm-flakey error_writes and leaves no snapshot",
                           tail(text), versions))
    # Rule 3 on the faulted restore itself.
    ore = obs.get("op_restore")
    if ore and rc == 0 and ore.get("diff"):
        ek, fk, p = first_diff(ore["diff"], ore.get("kinds"))
        out.append(finding(case, "silent-wrong", "restore", "exit-0-differs",
                           f"{TOOL[tool]} restore under {fault} exits 0 and the target differs ({fk} {p})",
                           diff_summary(ore["diff"]) + tail(text), versions, entry_kind=ek, fsmeta_kind=fk))
    # Rule 1: both tools' check --read-data on the repo, the fault gone.
    # a committed file torn is damage a check must report; a whole snapshot file deleted is not (the
    # repo stays consistent without it: that snapshot is gone from the listing, its data unreferenced)
    committed_damage = bool(torn and torn.get("state") == "committed"
                            and not (torn.get("kind") == "snapshot" and torn.get("mode") == "delete"))
    drops_fired = fault == "flaky-drops" and o.get("fired")
    checks = obs.get("checks") or {}
    passed = {}
    for t in TOOLS:
        c = checks.get(t)
        if not c:
            continue
        v, bad = check_verdict(t, c.get("rc"), c.get("out") or "", rows)
        passed[t] = v in ("pass", "accepted")
        if committed_damage:
            if not check_loud(c.get("rc"), c.get("out") or ""):
                out.append(finding(case, "silent-wrong", "check", f"torn-{torn.get('kind')}-passed",
                                   f"{TOOL[t]} check --read-data passes a repo whose {torn.get('kind')} "
                                   f"{torn.get('file')} ({torn.get('mode')}) a snapshot needs",
                                   [f"exit {c.get('rc')}"] + tail(c.get("out")), versions, program=t))
            continue
        if v == "fail" and not drops_fired:
            # the error class: the checking tool and the cause its output names (never the message
            # itself: pack ids and counts would split one cause over many SIGs)
            err = f"check-by-{TOOL[t]}:{cause_of(c.get('rc'), chr(10).join(bad) or c.get('out') or '') or 'exit-' + str(c.get('rc'))}"
            out.append(finding(case, "repo-broken", opname, err,
                               f"after {fault} of {TOOL[tool]} {opname}, {TOOL[t]} check --read-data fails "
                               f"({bad[0] if bad else 'exit ' + str(c.get('rc'))})",
                               [f"exit {c.get('rc')}"] + bad[:10] + tail(c.get("out")), versions))
    # Rules 2 and 3: every snapshot restores as recorded (flaky drops: those the checks pass).
    for r in obs.get("restores") or ():
        if drops_fired and not all(passed.values()):
            break
        diff = r.get("diff") or {}
        if fault == "eio" and op == "backup" and flist and r.get("tag") == TAG.format(1):
            diff = {k: [p for p in ps if p not in flist] for k, ps in diff.items()}
            diff = {k: ps for k, ps in diff.items() if ps}
        if r.get("rc") == 0 and diff:
            ek, fk, p = first_diff(diff, r.get("kinds"))
            out.append(finding(case, "silent-wrong", "restore", "exit-0-differs",
                               f"after {fault} of {TOOL[tool]} {opname}, its restore of {r.get('tag')} exits 0 and "
                               f"differs from the source ({fk} {p})",
                               diff_summary(diff) + tail(r.get("out")), versions, entry_kind=ek, fsmeta_kind=fk))
        elif r.get("rc") not in (None, 0):
            ok, err = rule4(tool, "torn" if committed_damage else fault, r["rc"], r.get("out") or "")
            if committed_damage and ok:
                continue                                  # an affected restore failing coded: as expected
            if not ok:
                out.append(finding(case, "uncoded-failure", "restore", err,
                                   f"after {fault}, {TOOL[tool]} restore of {r.get('tag')} exits {r['rc']} "
                                   f"without naming the cause ({err})", tail(r.get("out")), versions))
            elif all(passed.values()) and passed:
                out.append(finding(case, "repo-broken", "restore", f"restore-fails-check-passes",
                                   f"after {fault} of {TOOL[tool]} {opname}, the checks pass but its restore of "
                                   f"{r.get('tag')} exits {r['rc']}", tail(r.get("out")), versions))
    # Rule 6's other half: listed files absent or named; files off the list as recorded (above).
    if fault == "eio" and op == "backup" and flist and rc not in (None, 0):
        for r in obs.get("restores") or ():
            if r.get("tag") != TAG.format(1) or r.get("rc") not in (0,):
                continue
            bad = [p for kind, ps in (r.get("diff") or {}).items() for p in ps
                   if p in flist and kind != "missing" and os.path.basename(p) not in text]
            if bad:
                out.append(finding(case, "silent-wrong", "backup", "unreadable-file-stored-wrong",
                                   f"{TOOL[tool]} backup under EIO exits {rc} but stores {len(bad)} unreadable "
                                   f"file(s) changed without naming them", ["changed: " + ", ".join(bad[:8])]
                                   + tail(text), versions, entry_kind="file", fsmeta_kind="content"))
    # Rule 5: a restore over the leftovers, the fault gone.
    rr = obs.get("rerestore")
    if rr:
        diff = rr.get("diff") or {}
        if rr.get("rc") not in (None, 0) or diff:
            ek, fk, p = first_diff(diff, rr.get("kinds"))
            out.append(finding(case, "rerestore-differs", "restore", "differs" if not rr.get("rc") else
                               f"exit-{rr.get('rc')}",
                               f"{TOOL[tool]} restore over the leftovers of a {fault} exits {rr.get('rc')} and "
                               f"{'differs (' + fk + ' ' + str(p) + ')' if diff else 'fails'}",
                               diff_summary(diff) + tail(rr.get("out")), versions, entry_kind=ek, fsmeta_kind=fk))
    # Torn: the next backup on the damaged repo (a writing file torn: fine; committed: coded at worst).
    nb = obs.get("next_backup")
    if nb and nb.get("rc") not in (None, 0):
        ok, err = rule4(tool, "torn" if committed_damage else "kill", nb["rc"], nb.get("out") or "")
        if not ok:
            out.append(finding(case, "uncoded-failure", "backup", f"next:{err}",
                               f"the next {TOOL[tool]} backup after a torn {torn and torn.get('kind')} exits "
                               f"{nb['rc']} without naming the cause", tail(nb.get("out")), versions))
    for f in out:
        f["case_fault"] = {k: case.get(k) for k in ("fault", "op", "tool", "fs", "seed")}
    return out


# --- FIEMAP (rule 6's fault list) ------------------------------------------------------------------

FS_IOC_FIEMAP = 0xC020660B
FIEMAP_EXTENT_LAST = 0x1


def fiemap(path, max_extents=256):
    """[(physical byte offset, length)] of PATH's extents (FIEMAP; [] on a hole-only file)."""
    import fcntl
    import struct
    hdr = struct.Struct("=QQIIII")                 # start, length, flags, mapped, count, reserved
    ext = struct.Struct("=QQQQQIIII")              # logical, physical, length, r, r, flags, r, r, r
    out, start = [], 0
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    try:
        while True:
            buf = bytearray(hdr.pack(start, (1 << 64) - 1 - start, 1, 0, max_extents, 0) + b"\0" * ext.size * max_extents)
            fcntl.ioctl(fd, FS_IOC_FIEMAP, buf, True)
            mapped = hdr.unpack_from(buf)[3]
            last = False
            for i in range(mapped):
                lg, ph, ln, _, _, fl, _, _, _ = ext.unpack_from(buf, hdr.size + i * ext.size)
                out.append((ph, ln))
                start = lg + ln
                last = bool(fl & FIEMAP_EXTENT_LAST)
            if not mapped or last:
                return out
    finally:
        os.close(fd)


def files_meeting(extents, bad_start, bad_len, sector=512):
    """The files whose extents ({path: [(phys bytes, len)]}) meet sectors [BAD_START, +BAD_LEN)."""
    lo, hi = bad_start * sector, (bad_start + bad_len) * sector
    return sorted(p for p, es in extents.items() if any(ph < hi and ph + ln > lo for ph, ln in es))


def pick_bad_range(rng, extents, sectors, in_file=0.75, sector=512):
    """(start, len) sectors: mostly inside a drawn file extent (so the fault meets data, not only
    metadata), else anywhere past the first MiB."""
    data = [(p, ph, ln) for p, es in sorted(extents.items()) for ph, ln in es if ln >= sector]
    if data and rng.random() < in_file:
        _, ph, ln = rng.choice(data)
        s0, n0 = ph // sector, max(1, ln // sector)
        off = rng.randrange(0, n0)
        return s0 + off, max(1, min(n0 - off, rng.choice([1, 8, 64, 2048])))
    lo = min(sectors - 1, 2048)
    s = rng.randrange(lo, max(lo + 1, sectors - 64))
    return s, rng.choice([8, 64, 2048])


# --- the guest helper (bbtool.py g-CMD, as root in the fault guest) ------------------------------------

def _run(argv, timeout=None):
    r = subprocess.run(argv, capture_output=True, text=True, timeout=timeout)
    return r.returncode, r.stdout, r.stderr


def _fsmeta():
    sys.path.insert(0, HERE)
    import fsmeta
    return fsmeta


def g_main(argv):
    """One guest command, one JSON line on stdout (exit 0 unless the command itself is malformed)."""
    cmd, a = argv[0], argv[1:]
    if cmd == "g-plant":                       # TREE.json KEY(entries|late) ROOT
        with open(a[0], encoding="utf-8") as f:
            tree = json.load(f)
        fails = T.plant(a[2], {"entries": tree[a[1]]})
        out = {"fails": fails}
    elif cmd == "g-record":                    # PATH
        out = {"record": clean_record(_fsmeta().record(a[0]))}
    elif cmd == "g-tool":                      # TIMEOUT OUTFILE PIDFILE ABS ARGS...: runs it, times it
        t0 = time.time()
        with open(a[1], "w") as f:
            p = subprocess.Popen(["setsid", "sh", "-c", 'echo $$ >"$0"; exec "$@"', a[2]] + a[3:], stdout=f,
                                 stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
            try:
                rc = p.wait(timeout=float(a[0]))
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, 9)
                rc = p.wait()
        with open(a[1], errors="replace") as f:
            out = {"rc": rc, "out": f.read()[-20000:], "secs": round(time.time() - t0, 2)}
    elif cmd == "g-fiemap":                    # ROOT
        ext = {}
        for dp, dns, fns in os.walk(a[0]):
            for n in fns:
                p = os.path.join(dp, n)
                if os.path.islink(p) or not os.path.isfile(p):
                    continue
                try:
                    ext[os.path.relpath(p, a[0])] = fiemap(p)
                except OSError:
                    pass
        out = {"extents": ext}
    elif cmd == "g-files":                     # REPO: [rel, size, mtime_ns]
        rows = []
        for dp, dns, fns in os.walk(a[0]):
            for n in fns:
                st = os.lstat(os.path.join(dp, n))
                rows.append([os.path.relpath(os.path.join(dp, n), a[0]), st.st_size, st.st_mtime_ns])
        out = {"files": sorted(rows)}
    elif cmd == "g-tear":                      # PATH truncate|delete OFFSET
        if a[1] == "delete":
            os.unlink(a[0])
        else:
            os.truncate(a[0], int(a[2]))
        out = {"torn": a[0]}
    else:
        print(json.dumps({"error": f"no guest command {cmd}"}))
        return 2
    print(json.dumps(out, sort_keys=True))
    return 0


def main(argv):
    if argv and argv[0].startswith("g-"):
        return g_main(argv)
    print("usage: bbtool.py g-plant|g-record|g-tool|g-fiemap|g-files|g-tear ...  (the fault guest's helper; "
          "host side: bbfault.py)", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
