"""og2-wt: the cycle's frozen copy (ottergrind2.md §3, §4.1, §5.1 janitor row OG2_WT).

make(): holt/, rescue/ and testvm/ of the checkout's HEAD (`git archive`, so a commit or edit
mid-cycle can't change what runs; --worktree takes the working tree instead, for a by-hand
try) into ~/backotter-work/og2-wt on the controller, recorded in og2-wt/.og2-wt.json (commit,
time); then the overlay (apply_overlay) and a push to each grind host's
~/backotter-work/og2-wt (rsync --delete, no target/ or __pycache__).

The overlay (§4.1) is OG2-4's testvm/og2/overlay/apply.sh COPY (the fuzz_api shims and the
marked lines of overlay/APPEND); apply_overlay() runs it, and without it copies the shims and
appends `#[doc(hidden)] pub mod fuzz_api; // OG2-OVERLAY` to each lib.rs itself.  Only ever a
copy: leak_check() refuses a checkout whose holt/ or rescue/ holds OG2-OVERLAY or OG2-PLANT
(dispatch calls it; preflight --og2 and apply.sh --guard make the same check).
"""

import io
import os
import shutil
import subprocess
import tarfile

from . import OG2_DIR, REPO, Og2Error, utc_now, write_json

PARTS = ("holt", "rescue", "testvm")
EXCLUDES = ("target", "__pycache__", ".git")
OVERLAY_LINE = "#[doc(hidden)] pub mod fuzz_api; // OG2-OVERLAY"
MARKERS = ("OG2-OVERLAY", "OG2-PLANT")      # every file of holt/ and rescue/ but target/ (as apply.sh --guard)


def leak_check(checkout=REPO):
    """[(path, marker)] of every OG2-OVERLAY or OG2-PLANT in CHECKOUT's holt/ and rescue/ (target/ left out;
    overlay/apply.sh --guard is the same check in sh)."""
    hits = []
    for crate in ("holt", "rescue"):
        base = os.path.join(checkout, crate)
        for dp, dns, fns in os.walk(base):
            dns[:] = [d for d in dns if d not in EXCLUDES]
            for fn in fns:
                p = os.path.join(dp, fn)
                if os.path.islink(p):
                    continue
                try:
                    with open(p, "rb") as f:
                        data = f.read()
                except OSError:
                    continue
                for m in MARKERS:
                    if m.encode() in data:
                        hits.append((os.path.relpath(p, checkout), m))
    return hits


def refuse_leaks(checkout=REPO):
    hits = leak_check(checkout)
    if hits:
        raise Og2Error("og2 refuses: og2 code in committed sources (" +
                       ", ".join(f"{p}: {m}" for p, m in hits[:5]) + "); overlays and plants go to copies only")


def head_commit(checkout=REPO):
    r = subprocess.run(["git", "-C", checkout, "rev-parse", "HEAD"], text=True, capture_output=True)
    return r.stdout.strip() if r.returncode == 0 else None


def _copy_tree(src, dst):
    def ignore(d, names):
        return [n for n in names if n in EXCLUDES]
    shutil.copytree(src, dst, symlinks=True, ignore=ignore)


def make(dest, checkout=REPO, worktree=False, overlay=None):
    """The frozen copy in DEST (replaced); its record."""
    refuse_leaks(checkout)
    tmp = dest.rstrip("/") + ".new"
    shutil.rmtree(tmp, ignore_errors=True)
    os.makedirs(tmp)
    commit = head_commit(checkout)
    if worktree or not commit:
        for part in PARTS:
            if os.path.isdir(os.path.join(checkout, part)):
                _copy_tree(os.path.join(checkout, part), os.path.join(tmp, part))
    else:
        r = subprocess.run(["git", "-C", checkout, "archive", "--format=tar", "HEAD", *PARTS], capture_output=True)
        if r.returncode:
            raise Og2Error(f"git archive: {r.stderr.decode(errors='replace')[-300:]}")
        with tarfile.open(fileobj=io.BytesIO(r.stdout)) as tf:
            try:
                tf.extractall(tmp, filter="tar")
            except TypeError:          # (a Python without extraction filters)
                tf.extractall(tmp)
    from .ledger import holt_code
    code = holt_code(tmp) if os.path.isdir(os.path.join(tmp, "holt")) else None   # before the overlay: t2's CODE
    applied = apply_overlay(tmp, overlay)
    rec = {"commit": commit, "worktree": bool(worktree or not commit), "made": utc_now(), "overlay": applied,
           "holt_code": code}
    write_json(os.path.join(tmp, ".og2-wt.json"), rec)
    shutil.rmtree(dest, ignore_errors=True)
    os.replace(tmp, dest)
    return rec


def apply_overlay(copy, overlay=None):
    """The overlay into COPY (a copy, never the checkout).  OVERLAY/apply.sh (OG2-4's: the shims and
    overlay/APPEND's marked lines; it refuses a git work tree and a copy overlaid already) does it
    when it is there: {"apply.sh": its last line}.  Without it, the shims alone: each
    OVERLAY/CRATE/*.rs into CRATE/src/ and OVERLAY_LINE onto CRATE/src/lib.rs: {crate: [files]}
    (empty: no overlay)."""
    overlay = overlay or os.path.join(OG2_DIR, "overlay")
    if os.path.realpath(copy) == os.path.realpath(REPO):
        raise Og2Error("the overlay goes to copies only, never the checkout")
    script = os.path.join(overlay, "apply.sh")
    if os.path.isfile(script):
        r = subprocess.run(["sh", script, copy], capture_output=True, text=True)
        if r.returncode:
            raise Og2Error(f"overlay/apply.sh {copy}: exit {r.returncode}: {(r.stderr or r.stdout).strip()[-300:]}")
        return {"apply.sh": (r.stdout.strip().splitlines() or [""])[-1]}
    out = {}
    for crate in ("holt", "rescue"):
        od = os.path.join(overlay, crate)
        if not os.path.isdir(od):
            continue
        files = sorted(f for f in os.listdir(od) if f.endswith(".rs"))
        if not files:
            continue
        src = os.path.join(copy, crate, "src")
        lib = os.path.join(src, "lib.rs")
        if not os.path.isfile(lib):
            raise Og2Error(f"overlay: {crate}/src/lib.rs not in the copy")
        for f in files:
            shutil.copy2(os.path.join(od, f), os.path.join(src, f))
        with open(lib, encoding="utf-8") as f:
            text = f.read()
        if OVERLAY_LINE not in text:
            with open(lib, "a", encoding="utf-8") as f:
                f.write(("" if text.endswith("\n") else "\n") + OVERLAY_LINE + "\n")
        out[crate] = files
    return out


def push(remote, hosts, src, dest="~/backotter-work/og2-wt"):
    """{host: (exit, stderr tail)} of the copy's rsync to each host."""
    out = {}
    for h in hosts:
        rc, _, err = remote.push(h, src, dest, excludes=EXCLUDES)
        out[h] = (rc, (err or "").strip()[-300:])
    return out
