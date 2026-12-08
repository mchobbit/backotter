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
reads OG2_ROOT's items only.  t2-row items (a
fork:* gate FAIL, its cell, run and `t2 explain` excerpt) are OG2-11's.

prompt(): at Report, the items copied to NOTES_DIR/out/fork-items/ and PROMPT.md written there
from the §5.5 template; it lists every item dir once and only dirs it has just checked exist.
DEST is m@bigfoot.local on Bigfoot, the launch input handoff_ssh on the Mac (required there).
"""

import os
import shlex
import shutil

from . import Og2Error, findings, og2_root, short_host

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


def write(sig, meta=None, evidence=(), inputs=(), replay=None, replay_files=(), root=None, plant=False):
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
    sev = severity(rec)
    summary = meta.get("summary") or rec.get("summary") or sig
    with open(os.path.join(d, "README.md"), "w", encoding="utf-8") as f:
        f.write(f"# Fork item {sig}\n\n"
                f"- severity: {sev}\n- summary: {summary}\n- tool: {fork.get('tool')} {fork.get('version')}\n"
                f"- round: {meta.get('round', '-')}\n- host: {meta.get('host', '-')}\n- OS: {meta.get('os', '-')}\n"
                f"- fs: {meta.get('fs', '-')}\n- seen: {rec.get('count')} time(s), first {rec.get('first')}\n\n"
                "Replay: `./replay.sh` (input/ holds the minimized input, evidence/ the excerpts, files/ what "
                "replay.sh runs).\n")
    findings.add([findings.status_event(sig, "fork-reported", "fork item written")], root)
    return d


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
    lines = [f"For the restic/rustic forks' team: OtterGrind2 run {label} (round {round_},",
             f"restic-bko {versions.get('restic', '?')}, rustic-bko {versions.get('rustic', '?')}) found "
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
