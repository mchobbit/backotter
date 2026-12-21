"""Fork items and their hand-off prompt (ottergrind2.md §5.4, §5.5, decision 17).

write(): OG2_ROOT/fork-items/SIG/, self-contained (the forks' repos have no og2 code):
  README.md   SIG, severity, one-line summary, round, tool versions, host, OS, fs, how to replay
  input/      the minimized input (from findings/SIG/input/, or files given)
  evidence/   excerpts (fsmeta or rt_nodes diff, check output, exit codes, log or serial lines)
  replay.sh   the replay command, with the og2 files it runs copied beside it (files/)
Severity: high silent-wrong, repo-broken; medium a metadata, parity or re-restore difference;
low an uncoded or misnamed failure.  Then the SIG is fork-reported (counted, replayed, not
re-filed).  A plant's item goes to its prove store (ROOT = OG2_ROOT/prove/RUN, plants.py), never
to OG2_ROOT/fork-items/: write() refuses a plant SIG or plant=True anywhere else, and prompt()
reads OG2_ROOT's items only.

write_t2_row(): a t2 row whose cause Classify puts in restic-bko or rustic-bko (`user-fork`: a FAIL
in a fork:* or fork-root:* gate layer, a stic or other cell, §8.3) as a fork item, scripted, no
agent.  Its finding is an oracle finding {oracle t2, path CELL, class FAIL, module FAMILY} with the
fork's tool and version (so the same cell on the same build is one SIG, counted, not re-filed);
its input/ the row (t2-row.json: family, run, cell) and the `t2 explain` excerpt; evidence/ what
the caller gives.  check_item(): an item dir is complete (§5.5).

prompt(): at Report, the items copied to NOTES_DIR/out/fork-items/ and PROMPT.md written there
from the §5.5 template; it lists every item dir once and only dirs it has just checked exist.
Its tool versions: --restic-ver/--rustic-ver where given, else the items' own (versions_of()).
DEST is m@bigfoot.local on Bigfoot, the launch input handoff_ssh on the Mac (required there).
"""

import os
import re
import shlex
import shutil

from . import Og2Error, findings, og2_root, short_host, write_json
from . import sig as SIG

SEVERITY = {"silent-wrong": "high", "repo-broken": "high", "rerestore-differs": "medium",
            "uncoded-failure": "low"}
BIGFOOT_DEST = "m@bigfoot.local"


def items_dir(root=None):
    return os.path.join(root or og2_root(), "fork-items")


def severity(rec):
    f = rec.get("fields") or {}
    if rec.get("kind") == "fault":
        return SEVERITY.get(f.get("outcome"), "medium")
    if rec.get("kind") in ("guest", "oracle"):
        return "medium"
    return "low"


def write(sig, meta=None, evidence=(), inputs=(), replay=None, replay_files=(), root=None, plant=False, outcome=None):
    """The item dir of fork SIG; its path."""
    from .plants import is_store
    if plant and not is_store(root):
        raise Og2Error("a plant's fork item goes to its prove store (og2 fork-item SIG --prove RUN), "
                       "never fork-items/")
    recs = findings.state(root)
    rec = recs.get(sig)
    if not rec:
        raise Og2Error(f"no finding {sig}")
    if rec.get("plant") and not is_store(root):
        raise Og2Error(f"{sig} is plant {rec['plant']}'s: its fork item goes to the prove store only")
    if not rec.get("fork"):
        raise Og2Error(f"{sig} is not a fork finding (no tool): the loop fixes it, no fork item")
    meta = dict(meta or {})
    d = os.path.join(items_dir(root), sig)
    os.makedirs(os.path.join(d, "input"), exist_ok=True)
    os.makedirs(os.path.join(d, "evidence"), exist_ok=True)
    src_in = os.path.join(findings.sig_dir(sig, root), "input")
    for p in list(inputs) + ([os.path.join(src_in, f) for f in sorted(os.listdir(src_in))]
                             if os.path.isdir(src_in) and not inputs else []):
        shutil.copy2(p, os.path.join(d, "input", os.path.basename(p)))
    for p in evidence:
        shutil.copy2(p, os.path.join(d, "evidence", os.path.basename(p)))
    ex = os.path.join(findings.sig_dir(sig, root), "excerpt.txt")
    if os.path.isfile(ex) and not os.path.exists(os.path.join(d, "evidence", "excerpt.txt")):
        shutil.copy2(ex, os.path.join(d, "evidence", "excerpt.txt"))
    if replay is None:
        rp = os.path.join(findings.sig_dir(sig, root), "replay.txt")
        if os.path.isfile(rp):
            with open(rp, encoding="utf-8") as f:
                replay = f.read().strip()
    if replay_files:
        os.makedirs(os.path.join(d, "files"), exist_ok=True)
        for p in replay_files:
            shutil.copy2(p, os.path.join(d, "files", os.path.basename(p)))
    with open(os.path.join(d, "replay.sh"), "w", encoding="utf-8") as f:
        f.write("#!/bin/sh\n# Replays fork item " + sig + " from this dir (input/, files/).\nset -eu\n"
                'cd "$(dirname "$0")"\n' + (replay or "echo 'no replay command recorded' >&2; exit 2") + "\n")
    os.chmod(os.path.join(d, "replay.sh"), 0o755)
    fork = rec["fork"]
    sev = SEVERITY.get(outcome) or severity(rec)
    summary = (meta.get("summary") or rec.get("summary") or sig).replace("\n", " ")
    versions = meta.get("versions") or f"{fork.get('tool')} {fork.get('version')}"
    with open(os.path.join(d, "README.md"), "w", encoding="utf-8") as f:
        f.write(f"# Fork item {sig}\n\n"
                f"- severity: {sev}\n- summary: {summary}\n- tool: {fork.get('tool')} {fork.get('version')}\n"
                f"- tool versions: {versions}\n"
                f"- round: {meta.get('round', '-')}\n- host: {meta.get('host', '-')}\n- OS: {meta.get('os', '-')}\n"
                f"- fs: {meta.get('fs', '-')}\n- seen: {rec.get('count')} time(s), first {rec.get('first')}\n\n"
                "Replay: `./replay.sh` (input/ holds the minimized input, evidence/ the excerpts, files/ what "
                "replay.sh runs).\n")
    findings.add([findings.status_event(sig, "fork-reported", "fork item written")], root)
    return d


README_FIELDS = ("severity", "summary", "tool", "tool versions", "round", "host", "OS", "fs")
MUST_HAVE = ("severity", "summary", "tool", "round")


def check_item(d):
    """§5.5: an item dir is self-contained and complete.  [problems]."""
    probs = []
    sig = os.path.basename(d.rstrip("/"))
    try:
        with open(os.path.join(d, "README.md"), encoding="utf-8") as f:
            readme = f.read()
    except OSError:
        return [f"{sig}: no README.md"]
    if f"# Fork item {sig}" not in readme:
        probs.append(f"{sig}: README.md does not name its SIG")
    vals = {}
    for line in readme.splitlines():
        if line.startswith("- ") and ": " in line:
            k, v = line[2:].split(": ", 1)
            vals[k] = v.strip()
    for k in README_FIELDS:
        if k not in vals:
            probs.append(f"{sig}: README.md has no {k}")
        elif k in MUST_HAVE and vals[k] in ("", "-", "None", "None None"):
            probs.append(f"{sig}: README.md's {k} is empty")
    if vals.get("severity") not in (None, "high", "medium", "low"):
        probs.append(f"{sig}: severity {vals['severity']!r}")
    for sub in ("input", "evidence"):
        p = os.path.join(d, sub)
        if not (os.path.isdir(p) and os.listdir(p)):
            probs.append(f"{sig}: {sub}/ is empty")
    rp = os.path.join(d, "replay.sh")
    if not os.path.isfile(rp) or not os.access(rp, os.X_OK):
        probs.append(f"{sig}: no executable replay.sh")
    else:
        with open(rp, encoding="utf-8") as f:
            text = f.read()
        for ref in sorted(set(re.findall(r"\b((?:files|input|evidence)/[A-Za-z0-9._+-]+)", text))):
            if not os.path.exists(os.path.join(d, ref)):
                probs.append(f"{sig}: replay.sh runs {ref}, not in the item")
    return probs


def parse_t2_row(row):
    """FAMILY:RUN:CELL (the cell may hold colons)."""
    parts = (row or "").split(":", 2)
    if len(parts) != 3 or not all(parts):
        raise Og2Error(f"--t2-row {row!r}: FAMILY:RUN:CELL")
    return parts


def t2_row_sig(family, cell, tool, version):
    """(SIG, fields) of a t2 fork row: the cell on that build of the tool."""
    fields = {"oracle": "t2", "path": cell, "class": "FAIL", "module": family}
    return SIG.make("oracle", fields, {"tool": tool, "version": version}), fields


T2_REPLAY = ("echo 'A t2 row ({family} run {run}, cell {cell}): it replays as that cell of its family; "
             "{explain}evidence/ holds what it showed.' >&2\nexit 2")


def write_t2_row(row, tool, version, summary, meta=None, explain=None, evidence=(), replay=None, replay_files=(),
                 outcome=None, root=None):
    """A t2 fork row's item: (SIG, its dir)."""
    import tempfile
    family, run, cell = parse_t2_row(row)
    if tool not in ("restic", "rustic", "restic-bko", "rustic-bko"):
        raise Og2Error(f"--tool {tool!r}: restic or rustic (restic-bko, rustic-bko)")
    tool = tool if tool.endswith("-bko") else tool + "-bko"
    if not version:
        raise Og2Error("--tool-version: the fork build's version (a fork SIG has it)")
    s, fields = t2_row_sig(family, cell, tool, version)
    meta = dict(meta or {})
    recs = findings.state(root)
    if s not in recs:
        raw = {"kind": "oracle", "fork": {"tool": tool, "version": version}, "summary": summary}
        findings.add([findings.new_event(s, raw, fields, {"run": run, "job": cell, "source": "t2", "target": family},
                                         meta.get("host"))], root)
    elif recs[s]["status"] == "fork-reported" and not meta.get("rewrite"):
        findings.add([findings.seen_event(s, {}, {"run": run, "job": cell, "source": "t2", "target": family},
                                          meta.get("host"))], root)
    with tempfile.TemporaryDirectory(prefix="og2-t2row-") as td:
        rowf = os.path.join(td, "t2-row.json")
        write_json(rowf, {"family": family, "run": run, "cell": cell, "tool": tool, "version": version,
                          "round": meta.get("round")})
        inputs = [rowf]
        if explain:
            ex = os.path.join(td, "t2-explain.txt")
            shutil.copyfile(explain, ex)
            inputs.append(ex)
        ev = list(evidence)
        if not ev and explain:
            ev = [explain]
        d = write(s, meta, evidence=ev, inputs=inputs,
                  replay=replay or T2_REPLAY.format(family=family, run=run, cell=cell, explain=(
                      "input/t2-explain.txt says what ran and how it failed; " if explain else "")),
                  replay_files=replay_files, root=root, outcome=outcome)
    return s, d


def item_line(d):
    """(sig, severity, summary) from an item dir's README.md."""
    sig = os.path.basename(d.rstrip("/"))
    sev, summ = "-", "-"
    try:
        with open(os.path.join(d, "README.md"), encoding="utf-8") as f:
            for line in f:
                if line.startswith("- severity: "):
                    sev = line.split(": ", 1)[1].strip()
                elif line.startswith("- summary: "):
                    summ = line.split(": ", 1)[1].strip()
    except OSError:
        pass
    return sig, sev, summ


def item_tool(d):
    """(tool, version) from an item dir's README.md ("- tool: rustic-bko 0.10.3+backotter.5"), or (None, None)."""
    try:
        with open(os.path.join(d, "README.md"), encoding="utf-8") as f:
            for line in f:
                if line.startswith("- tool: "):
                    parts = line.split(": ", 1)[1].split()
                    if parts and parts[0] not in ("None", "-"):
                        ver = parts[1] if len(parts) > 1 and parts[1] not in ("None", "-", "?") else None
                        return parts[0], ver
    except OSError:
        pass
    return None, None


UNKNOWN = (None, "", "?")


def versions_of(dirs, given=None):
    """{restic, rustic}: GIVEN's where known (--restic-ver, --rustic-ver), else the items' own (each
    item's README records its fork build: write() and write_t2_row()), several joined with " / ",
    else "?"."""
    out = {}
    for tool in ("restic", "rustic"):
        g = (given or {}).get(tool)
        if g not in UNKNOWN:
            out[tool] = g
            continue
        seen = sorted({v for t, v in (item_tool(d) for d in dirs) if t and v and t.split("-")[0] == tool})
        out[tool] = " / ".join(seen) if seen else "?"
    return out


def dest_for(controller=None, handoff_ssh=None):
    """§5.5's DEST: Bigfoot's own, or the Mac's handoff_ssh (required there)."""
    c = controller or ("linux-og" if short_host() == "bigfoot" else "mac-main")
    if c == "linux-og":
        return BIGFOOT_DEST
    if not handoff_ssh:
        raise Og2Error("on the Mac the launch input handoff_ssh names DEST (§5.5)")
    return handoff_ssh


def prompt(notes_dir, label, round_, versions, dest, root=None):
    """Copy the items to NOTES_DIR/out/fork-items/ and write PROMPT.md there; its path."""
    src = items_dir(root)
    out = os.path.join(notes_dir, "out", "fork-items")
    os.makedirs(out, exist_ok=True)
    names = sorted(n for n in os.listdir(src) if os.path.isdir(os.path.join(src, n))) if os.path.isdir(src) else []
    for n in names:
        dst = os.path.join(out, n)
        if os.path.exists(dst):
            shutil.rmtree(dst)
        shutil.copytree(os.path.join(src, n), dst, symlinks=True)
    present = [n for n in names if os.path.isfile(os.path.join(out, n, "README.md"))]
    abs_out = os.path.abspath(out)
    versions = versions_of([os.path.join(out, n) for n in present], versions)
    lines = [f"For the restic/rustic forks' team: OtterGrind2 run {label} (round {round_},",
             f"restic-bko {versions['restic']}, rustic-bko {versions['rustic']}) found "
             f"{len(present)} fork items, read-only evidence on",
             f"{dest} (ssh) in {abs_out}. Copy them; never modify, delete or run anything there.",
             "Build and test scripts are deliberately not in any repo: each item carries",
             "its own (replay.sh and the files it needs; README.md says how)."]
    for n in present:
        lines.append(f"  rsync -a {dest}:{shlex.quote(os.path.join(abs_out, n))}/ ./og2-fork-items/{n}/")
    for n in present:
        sig, sev, summ = item_line(os.path.join(out, n))
        lines.append(f"  {sig}  {sev}  {summ}")
    lines.append("Report results to the user, not by editing DEST.")
    p = os.path.join(out, "PROMPT.md")
    with open(p, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    return p


def check_prompt(path):
    """§15's check: every item dir beside PROMPT.md listed exactly once, every rsync path there,
    nothing listed that isn't.  [problems]."""
    d = os.path.dirname(path)
    dirs = sorted(n for n in os.listdir(d) if os.path.isdir(os.path.join(d, n)))
    with open(path, encoding="utf-8") as f:
        text = f.read()
    listed = []
    probs = []
    for line in text.splitlines():
        parts = line.split()
        if len(parts) >= 4 and parts[0] == "rsync":
            p = parts[2].split(":", 1)[1].rstrip("/")
            listed.append(os.path.basename(p))
            if not os.path.isdir(p):
                probs.append(f"listed but not there: {p}")
    for n in dirs:
        c = listed.count(n)
        if c != 1:
            probs.append(f"{n}: listed {c} times")
    for n in listed:
        if n not in dirs:
            probs.append(f"{n}: listed, no such item dir")
    return probs
