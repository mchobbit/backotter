#!/usr/bin/env python3
"""One build host's facts for an image round (docs/design/img-speed.md §5.2 step 1).

img_round.py (on the Mac) sends this file over ssh, after pick-host's room probe, and reads
the one "facts JSON" line it prints.  It reads only: it never touches images/, and writes
nothing but img_inputs.py's hash cache (BKO_DIGEST_CACHE), as img-digest.sh does.

What it gives, per platform: img_inputs.py's three digests (the host's own stick/, media,
builder, host tools, ISO and slim), the host's current image (images/P, not prev-*) with its
provenance, done.exit, the test image's SHA-256 (its ImgTest2 pin's while the pin is the
image's, else hashed through the cache) and the release's SHA256SUMS line, the RAM-disk
reservation img-lanes.sh would ask (images/P/peak-kib, the test image and img-one.sh's 2-stick
modes; also in reserve_gib.P, there when images/P isn't), and whether this stick/ can refresh
the platform yet (I3, I4).  And the host's bko-bin, holt-bin and rescue-bin SHA256SUMS digests (C1,
C10; rescue-bin's None when it has none), each platform's binaries' sizes (bin_sizes: whether a VM
platform's refresh fits, §4.2), and each platform's bko-holt and bko-rescue commits (commits.P:
holt-bin/P/COMMIT and rescue-bin/P/COMMIT, and whether each binary is there), which img_round.py's
rescue_check holds to docs/design/rescue-tui.md's rule (holt's commit is rescue's or an ancestor of it).
Linux's has bko-mondo's too (mondo, the commit its bko-mondo.build names, and mondo_bin), which
mondo_check holds to bko-holt's.
And backup-bin, bko-backup's bundle (docs/design/bko-backup.md, BB13): its SHA256SUMS digest in sets,
and per linux-ARCH/ in it (backup.linux-ARCH) its COMMIT, HOLT_COMMIT, rustic revision and
VERSION and, for each of its three programs, its sum, the set's line for it and the one holt-bin or bko-bin has now; no image carries it,
and img_round.py's backup_check holds it to the round's sets.

From outside: S (the stick/ to read, default BKO_WORK/stick), BKO_WORK, BKO_IMG_DIR (default
BKO_WORK/images), BKO_BIN, BKO_HOLT_BIN, BKO_RESCUE_BIN, BKO_BACKUP_BIN, T2_HOST_ROOT (the pins, default /bkoscratch/test2),
BKO_DIGEST_CACHE, SL and ISO, as img_inputs.py and img-lanes.sh read them.
"""

import glob
import hashlib
import importlib.util
import json
import math
import os
import re
import socket
import sys

HEX64 = re.compile(r"[0-9a-f]{64}\Z")


def env(name, default):
    v = os.environ.get(name)
    return v if v else default


def first_line(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.readline().strip()
    except OSError:
        return None


def read_json(path):
    try:
        with open(path, encoding="utf-8") as f:
            d = json.load(f)
        return d if isinstance(d, dict) else None
    except (OSError, ValueError):
        return None


def commit_of(path):
    """The 40 hex on a COMMIT file's first line, or None."""
    c = first_line(path)
    return c if c and re.fullmatch(r"[0-9a-f]{40}", c) else None


def build_commit(path):
    """The 40 hex of a NAME.build's "commit" line (build-holt.sh writes it), or None."""
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            m = re.search(r"^commit ([0-9a-f]{40})$", f.read(), re.M)
    except OSError:
        return None
    return m.group(1) if m else None


def file_sha(path):
    """The SHA-256 of a small file (a SHA256SUMS), or None."""
    try:
        with open(path, "rb") as f:
            return hashlib.sha256(f.read()).hexdigest()
    except OSError:
        return None


def sums_line(name, *paths):
    """NAME's sum in the first of the SHA256SUMS files PATHS that has a line for it, or None.
    Each of PATHS: (file, prefix of NAME its lines leave out)."""
    for path, off in paths:
        n = name[len(off):]
        try:
            for line in open(path, encoding="utf-8", errors="replace"):
                w = line.split()
                if len(w) == 2 and HEX64.match(w[0]) and re.sub(r"^\*?(\./)?", "", w[1]) == n:
                    return w[0]
        except OSError:
            pass
    return None


BUNDLE = {"bko-backup": None, "bko-holt": "holt", "rustic-bko": "bko"}


def rustic_of(path):
    """A rustic-commit's revision: rustic's commit, then rustic_core's when it names one (as
    backup-set.sh's backup_set_rustic), or None."""
    try:
        lines = [x.split() for x in open(path, encoding="utf-8", errors="replace")]
    except OSError:
        return None
    if not lines or not lines[0] or not re.fullmatch(r"[0-9a-f]{40}", lines[0][0]):
        return None
    core = [w[1] for w in lines if len(w) > 1 and w[0] == "rustic_core"]
    return " ".join([lines[0][0]] + core[-1:])


def backup_facts(kb, hb, bb, sha):
    """backup-bin KB's bundles, {linux-ARCH: {commit, holt_commit, rustic, version, files: {NAME:
    {sha, line, set}}}}: SHA(path) a file's sum, line KB/SHA256SUMS's for it, set the one holt-bin HB or
    bko-bin BB has for the same program (None: none there, or bko-backup, which is in neither)."""
    out = {}
    for arch, p in (("linux-amd64", "linux"), ("linux-arm64", "linux-arm64")):
        d = os.path.join(kb, arch)
        if not os.path.isdir(d):
            continue
        files = {}
        for n, which in BUNDLE.items():
            f, top = os.path.join(d, n), {"holt": hb, "bko": bb}.get(which)
            files[n] = {"sha": sha(f) if os.path.isfile(f) else None,
                        "line": sums_line(f"{arch}/{n}", (os.path.join(kb, "SHA256SUMS"), "")),
                        "set": sums_line(f"{p}/{n}", (os.path.join(top, "SHA256SUMS"), ""),
                                         (os.path.join(top, p, "SHA256SUMS"), f"{p}/")) if top else None}
        out[arch] = {"commit": commit_of(os.path.join(d, "COMMIT")),
                     "holt_commit": commit_of(os.path.join(d, "HOLT_COMMIT")),
                     "rustic": rustic_of(os.path.join(d, "rustic-commit")),
                     "version": first_line(os.path.join(d, "VERSION")), "files": files}
    return out


def sums_img(path):
    """SHA256SUMS' .img line: (name, sha256), or (None, None)."""
    try:
        for line in open(path, encoding="utf-8", errors="replace"):
            w = line.split()
            if len(w) >= 2 and HEX64.match(w[0]) and w[-1].lstrip("*").endswith(".img"):
                return w[-1].lstrip("*").lstrip("./"), w[0]
    except OSError:
        pass
    return None, None


# img-lanes.sh's boot width (WIDTH: as many 4.5 GiB modes as its MEM=10 holds), and the image
# size its floor counts when a platform with 2-stick modes has no test image yet.
LANES_WIDTH = 2
GUESS_IMG_BYTES = 1600000000
# img-lanes.sh's modetmp: uefi-restore-ram-otherdisk's guest in TMPDIR (its backup and the
# restored disks, about 5 GiB with ubuntu26-uefi, stick/boot-test.py), held at 5.5 GiB.
OTHERDISK_TMP_GIB = 5.5


def reserve_gib(d, plat, modes=()):
    """img-lanes.sh's RAM-disk figure for PLAT: 1.1 x the last peak + 0.25 GiB, else 6 (linux 1),
    and at least the test image + 0.5 GiB (the boot tests' copy in the RAM disk, img-speed.md §9),
    plus a copy more for each of MODES (img-one.sh's for PLAT) that is a 2-stick mode, as many
    as run at once (LANES_WIDTH), plus OTHERDISK_TMP_GIB when MODES has
    uefi-restore-ram-otherdisk."""
    k = first_line(os.path.join(d, "peak-kib"))
    if k and k.isdigit() and int(k) > 0:
        g = round(int(k) * 1.1 / 1048576 + 0.25, 1)
    else:
        g = 1.0 if plat == "linux" else 6.0
    tests = sorted(glob.glob(os.path.join(d, "test", "*.img")))
    try:
        b = os.stat(tests[-1]).st_size if tests else 0
    except OSError:
        b = 0
    n = min(LANES_WIDTH, sum(1 for m in modes or () if "-2stick" in m))
    x = OTHERDISK_TMP_GIB if "uefi-restore-ram-otherdisk" in (modes or ()) else 0
    if n and not b:
        b = GUESS_IMG_BYTES
    if b or x:
        g = max(g, math.ceil(((1 + n) * b / 1073741824 + 0.5 + x) * 10 - 1e-9) / 10)
    return g


def modes_for(II, plat):
    """img-one.sh's boot modes for PLAT (img_inputs.modes_of, as the tests digest reads them)."""
    return II.modes_of(II.repo_root()).get("linux" if plat == "linux" else "other") or []


def pin_sha(host_root, plat, path):
    """The ImgTest2 pin's SHA-256 of PATH while the pin is that very file (source.json's stat)."""
    pdir = os.path.join(host_root, "img-pin", plat)
    src = read_json(os.path.join(pdir, "source.json")) or {}
    try:
        st = os.stat(path)
    except OSError:
        return None
    if not src or os.path.realpath(str(src.get("path"))) != os.path.realpath(path) \
            or (src.get("size"), src.get("mtime_ns"), src.get("inode")) != (st.st_size, st.st_mtime_ns, st.st_ino):
        return None
    sl = (first_line(os.path.join(pdir, "rescuer.img.sha256")) or "").split()
    return sl[0] if sl and HEX64.match(sl[0]) else None


def refresh_ready(stick):
    """Whether this stick/ has each platform's refresh (§4; built in I3 and I4): Linux's
    img-one.sh and build-backotter-layer.sh take --refresh-from, a VM platform's build.sh has a
    refresh subcommand and img-one.sh passes --refresh-from."""
    def has(path, pat):
        try:
            return re.search(pat, open(path, encoding="utf-8", errors="replace").read(), re.M) is not None
        except OSError:
            return False
    one = has(os.path.join(stick, "img-one.sh"), r"--refresh-from")
    out = {"linux": one and has(os.path.join(stick, "build-backotter-layer.sh"), r"--refresh-from")}
    for p in ("freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku"):
        out[p] = one and has(os.path.join(stick, p, "build.sh"), r"^\s*refresh\)")
    return out


def image(II, cache, images, host_root, plat):
    """images/PLAT's current image, or None when there is none."""
    d = os.path.join(images, plat)
    if not os.path.isdir(d):
        return None
    out = {"done_exit": None, "provenance": None, "test_sha256": None, "release_sha256": None,
           "reserve_gib": reserve_gib(d, plat, modes_for(II, plat)), "why": None}
    done = first_line(os.path.join(d, "done.exit"))
    out["done_exit"] = int(done) if done and done.lstrip("-").isdigit() else None
    rel_name, rel_sha = sums_img(os.path.join(d, "SHA256SUMS"))
    out["release_name"], out["release_sha256"] = rel_name, rel_sha
    tests = sorted(n for n in os.listdir(os.path.join(d, "test")) if n.endswith(".img")) \
        if os.path.isdir(os.path.join(d, "test")) else []
    out["test_name"] = tests[-1] if tests else None
    pv = read_json(os.path.join(d, "provenance.json"))
    if pv is not None:
        pv.get("base", {}).pop("trees", None)   # (the listing's summary: not the planner's)
        out["provenance"] = pv
    if not tests:
        out["why"] = "no test image (a build moved it away)"
        return out
    tp = os.path.join(d, "test", tests[-1])
    want = ((pv or {}).get("test") or {}).get("file")
    if pv is not None and want and os.path.normpath(want) != os.path.join("test", tests[-1]):
        out["why"] = f"its provenance names {want}, and the test image is test/{tests[-1]}"
        return out
    s = pin_sha(host_root, plat, tp)
    if s is None and pv is not None:
        try:
            s = cache.sha256(tp)
        except OSError as e:
            out["why"] = f"can't read test/{tests[-1]}: {e}"
    out["test_sha256"] = s
    return out


def main():
    work = env("BKO_WORK", "/home/m/backotter-work")
    stick = env("S", os.path.join(work, "stick"))
    images = env("BKO_IMG_DIR", os.path.join(work, "images"))
    host_root = env("T2_HOST_ROOT", "/bkoscratch/test2")
    rb = env("BKO_RESCUE_BIN", os.path.join(work, "rescue-bin"))
    kb = env("BKO_BACKUP_BIN", os.path.join(work, "backup-bin"))
    f = {"host": socket.gethostname().split(".")[0], "stick": stick, "images": images, "errors": [],
         "sets": {"bko-bin": file_sha(os.path.join(env("BKO_BIN", os.path.join(work, "bko-bin")), "SHA256SUMS")),
                  "holt-bin": file_sha(os.path.join(env("BKO_HOLT_BIN", os.path.join(work, "holt-bin")),
                                                    "SHA256SUMS")),
                  "rescue-bin": file_sha(os.path.join(rb, "SHA256SUMS")),
                  "backup-bin": file_sha(os.path.join(kb, "SHA256SUMS"))},
         "digests": {}, "images": {}, "reserve_gib": {}, "refresh": refresh_ready(stick), "bin_sizes": {},
         "commits": {}, "backup": {}}
    os.environ["S"] = stick
    try:
        spec = importlib.util.spec_from_file_location("img_inputs", os.path.join(stick, "img_inputs.py"))
        II = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(II)
    except (OSError, ImportError, SyntaxError) as e:
        f["errors"].append(f"no {stick}/img_inputs.py ({type(e).__name__}: {e}): sync stick/ there")
        print("facts " + json.dumps(f, sort_keys=True))
        return 0
    cache = II.Cache()
    bb, hb = env("BKO_BIN", os.path.join(work, "bko-bin")), env("BKO_HOLT_BIN", os.path.join(work, "holt-bin"))
    try:
        f["backup"] = backup_facts(kb, hb, bb, cache.sha256)
    except OSError as e:
        f["errors"].append(f"backup-bin: {type(e).__name__}: {e}")
    for p in II.PLATFORMS:
        f["bin_sizes"][p] = {n: os.path.getsize(x) for n, x in (
            ("restic-bko", os.path.join(bb, p, "restic-bko")), ("rustic-bko", os.path.join(bb, p, "rustic-bko")),
            ("bko-holt", os.path.join(hb, p, "bko-holt")), ("bko-rescue", os.path.join(rb, p, "bko-rescue")),
            ("bko-mondo", os.path.join(hb, p, "bko-mondo")))
            if os.path.isfile(x)}
        f["commits"][p] = {"holt": commit_of(os.path.join(hb, p, "COMMIT")),
                           "holt_bin": os.path.isfile(os.path.join(hb, p, "bko-holt")),
                           "rescue": commit_of(os.path.join(rb, p, "COMMIT")),
                           "rescue_bin": os.path.isfile(os.path.join(rb, p, "bko-rescue"))}
        if p == "linux":
            f["commits"][p].update(mondo=build_commit(os.path.join(hb, p, "bko-mondo.build")),
                                   mondo_bin=os.path.isfile(os.path.join(hb, p, "bko-mondo")))
        try:
            f["digests"][p] = II.digest(p, cache)
        except Exception as e:   # (one platform's failure leaves the others standing)
            f["digests"][p] = {"error": f"{type(e).__name__}: {e}"}
        try:
            im = image(II, cache, images, host_root, p)
        except OSError as e:
            im = {"why": f"{type(e).__name__}: {e}"}
        if im is not None:
            f["images"][p] = im
        # (Also where there is no image yet: the reservation of its first build.)
        try:
            f["reserve_gib"][p] = reserve_gib(os.path.join(images, p), p, modes_for(II, p))
        except Exception as e:
            f["errors"].append(f"reserve_gib {p}: {type(e).__name__}: {e}")
    cache.save()
    print("facts " + json.dumps(f, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
