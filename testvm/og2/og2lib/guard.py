"""og2's guards (ottergrind2.md §4, §4.1, §10): plants, wrappers and the overlay stay out of the loop.

Tools by absolute path (§4).  A job JSON's `tools` map ({restic: ABS, rustic: ABS}) names the
round's binaries.  tool_refusal() checks one: an absolute path, not a `*.wrap`, inside a round's
bin dir (`.../round<R>/bin`, as stick/build-round.sh makes it; the job's `round_bin` when it names
one), and its sha256 equal to the line for it in the nearest SHA256SUMS between its dir and that
bin dir (the round's top SHA256SUMS lists `./linux/restic-bko`; an arm64 host's round has only
`bin/linux-arm64/SHA256SUMS`, build-round.sh:950-966, the file `sha256sum -c` checks at :551).

The wrapper guard (§10), in og2-host before the job's first call (job_refusals) and in dispatch
before a job starts (dispatch_refusals):
  a non-plant job  every tool is the round's (above); its job dirs (KEEP, RAM) hold no `*.wrap`
                   and no file named restic-bko or rustic-bko whose sha256 is not one of the
                   round's; its tree (`wt`: og2-wt, never a plant copy) holds no OG2-PLANT; it
                   has no `plant_kind`, `plant_real` or `plant_sha256`
  a plant job      (`plant` NAME, made only by `og2 prove`) a wrapper plant's wrapped tool is
                   exactly KEEP/plant/NAME.wrap, marked OG2-PLANT, filled in (no @OG2_REAL@ left)
                   with the sha256 `plant_sha256` says, and the real tool it runs (`plant_real`)
                   is the round's; every other tool is the round's.  A patch plant's tree is its
                   copy plant-NAME, which holds OG2-PLANT.
dispatch never starts a plant job: plants go through `og2 prove` only.

The overlay and plant guard of §4.1 (leaks): wt.leak_check() over holt/ and rescue/; plant_files()
checks testvm/og2/plants/ itself (each .diff adds OG2-PLANT to the source it changes, each .wrap
carries it); overlay_lines() that every overlay/APPEND line carries OG2-OVERLAY.
"""

import os
import re

from . import file_sha256
from . import wt as WT

TOOL_NAMES = ("restic-bko", "rustic-bko")
PLANT_MARK = "OG2-PLANT"
OVERLAY_MARK = "OG2-OVERLAY"
REAL_SLOT = "@OG2_REAL@"
_ROUND_DIR = re.compile(r"round[A-Za-z0-9._-]+\Z")


def round_bin_of(path):
    """The `.../round<R>/bin` dir PATH lies in, or None."""
    d = os.path.dirname(os.path.abspath(path))
    while True:
        if os.path.basename(d) == "bin" and _ROUND_DIR.match(os.path.basename(os.path.dirname(d))):
            return d
        up = os.path.dirname(d)
        if up == d:
            return None
        d = up


def read_sums(path):
    """{relative path (no ./): sha256} of a SHA256SUMS file ({} when unreadable)."""
    out = {}
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            for line in f:
                m = re.match(r"([0-9a-fA-F]{64}) [ *](.+)\Z", line.rstrip("\n"))
                if m:
                    out[os.path.normpath(m.group(2))] = m.group(1).lower()
    except OSError:
        pass
    return out


def _within(path, base):
    path, base = os.path.abspath(path), os.path.abspath(base)
    return path == base or path.startswith(base.rstrip("/") + "/")


def round_sum(path, round_bin=None):
    """(the SHA256SUMS that lists PATH, its sha256 there), or (None, why)."""
    rb = round_bin or round_bin_of(path)
    if not rb:
        return None, "not in a round's bin dir (.../round<R>/bin)"
    if not _within(path, rb):
        return None, f"not inside the job's round_bin {rb}"
    d = os.path.dirname(os.path.abspath(path))
    while _within(d, rb):
        sums = os.path.join(d, "SHA256SUMS")
        if os.path.isfile(sums):
            want = read_sums(sums).get(os.path.relpath(os.path.abspath(path), d))
            if want:
                return sums, want
        if os.path.abspath(d) == os.path.abspath(rb):
            break
        d = os.path.dirname(d)
    return None, f"listed in no SHA256SUMS of {rb}"


def tool_refusal(name, path, round_bin=None, need_file=True):
    """Why tool NAME at PATH is not the round's binary (None: it is).  NEED_FILE False (dispatch on a
    controller without the round): the path's shape only, its sha256 when the file is there."""
    if not isinstance(path, str) or not os.path.isabs(path):
        return f"tool {name}: {path!r} is not an absolute path (§4)"
    if path.endswith(".wrap") or os.path.realpath(path).endswith(".wrap"):
        return f"tool {name}: {path} is a wrapper (*.wrap): plant jobs only (§10)"
    rb = round_bin or round_bin_of(path)
    if not rb:
        return f"tool {name}: {path} is not in a round's bin dir (.../round<R>/bin)"
    if not need_file and not os.path.exists(path):
        return None
    if not os.path.isfile(path):
        return f"tool {name}: {path} is not there"
    sums, want = round_sum(path, rb)
    if sums is None:
        return f"tool {name}: {path} {want}"
    got = file_sha256(path)
    if got != want:
        return f"tool {name}: {path}'s sha256 {got and got[:16]}... is not the round's ({want[:16]}..., {sums})"
    return None


def round_hashes(tools, round_bin=None):
    """{basename: {sha256}} of every file every SHA256SUMS of the tools' rounds lists."""
    out = {}
    seen = set()
    for p in (tools or {}).values():
        rb = round_bin or (round_bin_of(p) if isinstance(p, str) else None)
        if not rb or rb in seen or not os.path.isdir(rb):
            continue
        seen.add(rb)
        for dp, _, fns in os.walk(rb):
            if "SHA256SUMS" in fns:
                for rel, h in read_sums(os.path.join(dp, "SHA256SUMS")).items():
                    out.setdefault(os.path.basename(rel), set()).add(h)
    return out


def dir_refusals(d, hashes, allow=()):
    """A job dir's stray wrappers and foreign tools: [why]."""
    out = []
    if not d or not os.path.isdir(d):
        return out
    allow = {os.path.abspath(a) for a in allow}
    for dp, dns, fns in os.walk(d):
        dns[:] = [x for x in dns if x not in ("target", "__pycache__")]
        for fn in fns:
            p = os.path.join(dp, fn)
            if os.path.abspath(p) in allow:
                continue
            if fn.endswith(".wrap"):
                out.append(f"{p}: a wrapper (*.wrap) in a job dir that may hold none")
            elif fn in TOOL_NAMES and not os.path.islink(p) and file_sha256(p) not in hashes.get(fn, ()):
                out.append(f"{p}: a {fn} that is not the round's")
    return out


def tree_plants(tree):
    """The OG2-PLANT hits in TREE's holt/ and rescue/."""
    return [p for p, m in WT.leak_check(tree) if m == PLANT_MARK]


def job_refusals(job, keep=None, ram=None, default_tree=None):
    """og2-host's guard before the job's first call: [why] (empty: it may run)."""
    out = []
    tools = job.get("tools") or {}
    rb = job.get("round_bin")
    plant = job.get("plant")
    tree = job.get("wt") or default_tree
    if not plant:
        for k in ("plant_kind", "plant_real", "plant_sha256"):
            if job.get(k):
                out.append(f"a non-plant job with {k}")
        for name, path in sorted(tools.items()):
            why = tool_refusal(name, path, rb)
            if why:
                out.append(why)
        hashes = round_hashes(tools, rb)
        out += dir_refusals(keep, hashes) + dir_refusals(ram, hashes)
        if job.get("wt") and os.path.basename(os.path.normpath(job["wt"])).startswith("plant-"):
            out.append(f"a non-plant job on a plant copy ({job['wt']})")
        if tree and os.path.isdir(tree):
            hits = tree_plants(tree)
            if hits:
                out.append(f"{PLANT_MARK} in the job's tree {tree} ({', '.join(hits[:3])}): a leaked plant")
        return out
    kind = job.get("plant_kind")
    if kind not in ("patch", "wrap"):
        return [f"plant job {plant}: plant_kind {kind!r} is not patch or wrap"]
    real = job.get("plant_real") or {}
    wrap = os.path.join(keep, "plant", f"{plant}.wrap") if keep else None
    for name, path in sorted(tools.items()):
        if kind == "wrap" and name in real:
            if path != wrap:
                out.append(f"plant job {plant}: tool {name} is {path}, not its wrapper {wrap}")
                continue
            try:
                with open(path, encoding="utf-8", errors="replace") as f:
                    text = f.read()
            except OSError:
                out.append(f"plant job {plant}: no wrapper at {path}")
                continue
            if PLANT_MARK not in text or REAL_SLOT in text:
                out.append(f"plant job {plant}: {path} is not a filled-in {PLANT_MARK} wrapper")
            if job.get("plant_sha256") and file_sha256(path) != job["plant_sha256"]:
                out.append(f"plant job {plant}: {path} changed since og2 prove copied it")
            why = tool_refusal(name, real[name], rb)
            if why:
                out.append(f"plant job {plant}: the real {why}")
        else:
            why = tool_refusal(name, path, rb)
            if why:
                out.append(why)
    if kind == "wrap" and not real:
        out.append(f"plant job {plant}: a wrapper plant names no real tool (plant_real)")
    hashes = round_hashes(dict(tools, **{f"real-{k}": v for k, v in real.items()}), rb)
    out += dir_refusals(keep, hashes, allow=[wrap] if wrap else ()) + dir_refusals(ram, hashes)
    if kind == "patch":
        if not tree or os.path.basename(os.path.normpath(tree)) != f"plant-{plant}":
            out.append(f"plant job {plant}: a patch plant runs on its copy plant-{plant}, not {tree}")
        elif not tree_plants(tree):
            out.append(f"plant job {plant}: its copy {tree} holds no {PLANT_MARK}")
    return out


def dispatch_refusals(job):
    """dispatch's guard before it starts JOB on a host (its files are there, not here): [why]."""
    out = []
    if job.get("plant") or job.get("plant_kind") or job.get("plant_real"):
        out.append("a plant job: plants run through `og2 prove` only, never dispatch (§10)")
    if job.get("wt") and os.path.basename(os.path.normpath(job["wt"])).startswith("plant-"):
        out.append(f"a job on a plant copy ({job['wt']})")
    for name, path in sorted((job.get("tools") or {}).items()):
        why = tool_refusal(name, path, job.get("round_bin"), need_file=False)
        if why:
            out.append(why)
    return out


def patch_refusal(path):
    """Why the plant patch PATH is not a proper plant (None: it is): it must add OG2-PLANT to the
    source it changes (so the leak guard sees it), and change holt/ or rescue/ only."""
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            lines = f.read().splitlines()
    except OSError as e:
        return f"{path}: {e.strerror}"
    added = [ln for ln in lines if ln.startswith("+") and not ln.startswith("+++")]
    if not any(PLANT_MARK in ln for ln in added):
        return f"{os.path.basename(path)}: no added line carries {PLANT_MARK}"
    for ln in lines:
        if ln.startswith("+++ ") or ln.startswith("--- "):
            p = ln[4:].split("\t")[0].strip()
            if p == "/dev/null":
                continue
            p = p.split("/", 1)[1] if p.startswith(("a/", "b/")) else p
            if not p.startswith(("holt/", "rescue/")):
                return f"{os.path.basename(path)}: changes {p}, outside holt/ and rescue/"
    return None


def wrap_refusal(path):
    """Why the wrapper template PATH is not a proper plant wrapper (None: it is)."""
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            text = f.read()
    except OSError as e:
        return f"{path}: {e.strerror}"
    name = os.path.basename(path)
    if not text.startswith("#!/bin/sh"):
        return f"{name}: not a #!/bin/sh script"
    if PLANT_MARK not in text:
        return f"{name}: no {PLANT_MARK} marker"
    if REAL_SLOT not in text:
        return f"{name}: never runs the real tool ({REAL_SLOT}, filled in with its absolute path)"
    return None


def plant_files(plants_dir):
    """[(file, why)] of plants_dir's .diff and .wrap files that are not proper plants."""
    out = []
    try:
        names = sorted(os.listdir(plants_dir))
    except OSError:
        return out
    for n in names:
        p = os.path.join(plants_dir, n)
        why = patch_refusal(p) if n.endswith(".diff") else wrap_refusal(p) if n.endswith(".wrap") else None
        if why:
            out.append((n, why))
    return out


def overlay_lines(append_path):
    """[why] for overlay/APPEND lines without OG2-OVERLAY (apply.sh refuses those too)."""
    out = []
    try:
        with open(append_path, encoding="utf-8") as f:
            for i, line in enumerate(f, 1):
                if line.startswith("#") or not line.strip():
                    continue
                if OVERLAY_MARK not in line:
                    out.append(f"{os.path.basename(append_path)}:{i}: a line without {OVERLAY_MARK}")
    except OSError:
        pass
    return out
