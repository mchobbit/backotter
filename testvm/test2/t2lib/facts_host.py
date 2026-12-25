#!/usr/bin/env python3
"""Test2's host probe (contract 1.4; rulings R23, R26): what this KVM test host
has that keys and preflight read, as one JSON object.  It reads only, makes
no image sums (t2-host imgsum does, into a cache this reads), never prints a
serial, a MAC or a passphrase (only a guest file's sha256), and takes well
under 3 s.  Self-contained: stdlib only, Python 3.9+, no t2lib imports, so
that it runs from stdin:

    ssh m@HOST.local python3 -I - [ARGS] < facts_host.py
    t2-host facts [--want JSON]

ARGS: --want JSON ({"sets": [...], "plumbing": ["shared:PATH"...], "host_inputs": [PATH...],
"guests": [NAME...]: only those guests, default every one; "images": true: the images part}),
--work DIR (T2_WORK, ~/backotter-work), --host-root DIR (T2_HOST_ROOT, /bkoscratch/test2),
--copy-root DIR (T2_COPY_ROOT, ~/backotter-work/t2/copy), --images DIR (T2_IMAGES, WORK/images),
--user NAME and --home DIR (for fake roots: the process's own otherwise; never derived
from --work).  T2_FACTS_ROOT=DIR reads every system path (/proc, /sys, /etc,
/var/lib/dpkg, /bkoscratch, /mnt/bko-ram) under DIR instead: a fake root for tests.

Fields: host, machine, t, versions, preflight, sets, rounds, holt_bins, rescue_bin, guests,
rescuers, caps, plumbing, host_inputs, synced, copies, errors, took_s, and images and
image_round when asked.  rescue_bin is WORK/rescue-bin, bko-rescue's set (stick/img-refresh-rescue.sh,
docs/design/rescue-tui.md RT9): {"path", "sums": {PLAT: sha256 of PLAT/bko-rescue}, "commits":
{PLAT: its COMMIT or None}, "sha256sums": its SHA256SUMS' sha256 or None}, sums and commits empty
when it has none; GateTest2's bin layers check it (gate.run_bin's --rescue).  image_round is {"held": bool, "round": NAME or None, "line": TEXT
or None}: whether an img-round.sh round holds IMAGES/.round.lock (an exclusive flock: its
facts to the end of its fan-out, docs/design/img-speed.md C10), and the name and line the
holder wrote; placement keeps the img cells and +img lines waiting while one does (§10).
preflight.ram.ceiling is [DISK, MEM] GiB, the most one cmp-run.sh --reserve can ever get
here (WORK/cmp-run.sh's ceiling(), run as it is), or null: placement leaves a cell off a
host whose ceiling its reservation exceeds (facts.ceiling reads it).  preflight.ram.room
([DISK, MEM]) and .waiting are cmp-run.sh --free's: the room a new --reserve gets now, behind
the jobs in line, and how many those are; the gate runs a layer that one host of a class runs
for the others where there is most (facts.room reads them).  caps is what else
placement checks (plan.Planner.fit_capabilities): zfs, OpenZFS's zpool is installed
(vm-mount mounts a ZFS source with it); holt_rescuer, HoltTest's rescuer/rescuer.qcow2 is
there; holt_debs, its bin/ has the debs ht1.sh copies into the rescuer; bcachefs and
netbsd_build, what run-all.sh's SPLIT deal needs (split-caps.py).  Old facts have no
caps: nothing of it is checked.  machine is uname -m's (x86_64, aarch64; /proc/sys/kernel/arch
under a fake root): placement keeps a cell off a host whose machine isn't the arch hosts.json
gives it (plan.Planner.arch_why); versions.qemu is that machine's qemu-system-MACHINE's.
"""

import fcntl
import glob
import hashlib
import json
import os
import platform
import pwd
import re
import shutil
import socket
import subprocess
import sys
import time

V = 1
ROOT = os.environ.get("T2_FACTS_ROOT", "").rstrip("/")
VIRTUAL = re.compile(r"(zram|loop|nbd|md|ram|sr|zd)\d+|dm-\d+")   # wear-report.py:37
GUEST_FILES = ("vm-run-options", "ssh-user", "console-passphrase", "luks-passphrase", "zfs-passphrase", "no-ssh")
PKGS = ("e2fsprogs", "xfsprogs", "btrfs-progs", "f2fs-tools", "jfsutils", "nilfs-tools", "dosfstools",
        "zfsutils-linux", "attr", "acl", "mdadm", "lvm2", "cryptsetup-bin", "util-linux", "binutils",
        "fdisk", "gdisk")
DEFAULT_PLUMBING = ("shared:cmp-run.sh", "shared:testvm/compare/iolog.sh")
HOLT_DIR = "/bkoscratch/holttest1d"
ZPOOL = ("/usr/sbin/zpool", "/sbin/zpool", "/usr/local/sbin/zpool", "/usr/bin/zpool", "/bin/zpool")
MKFS_BCACHEFS = ("/usr/sbin/mkfs.bcachefs", "/sbin/mkfs.bcachefs", "/usr/bin/mkfs.bcachefs",
                 "/bkoscratch/tools/arch-root/usr/bin/bcachefs")   # run-all.sh's BKO_ARCH_ROOT default
HEX64 = re.compile(r"[0-9a-f]{64}\Z")
HEX40 = re.compile(r"[0-9a-f]{40}\Z")


def R(p):
    """A system path, under the fake root when there is one."""
    return ROOT + p if ROOT and p.startswith("/") else p


def text(path, limit=1 << 20):
    try:
        with open(path, "rb") as f:
            return f.read(limit).decode("utf-8", "replace")
    except OSError:
        return None


def first_line(path):
    t = text(path, 65536)
    return t.split("\n", 1)[0].strip() if t else None


def sha_file(path):
    try:
        h = hashlib.sha256()
        with open(path, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 20), b""):
                h.update(chunk)
        return h.hexdigest()
    except OSError:
        return None


def run_first_line(argv, timeout=5):
    try:
        p = subprocess.run(argv, capture_output=True, timeout=timeout, stdin=subprocess.DEVNULL)
        out = (p.stdout or p.stderr).decode("utf-8", "replace").strip()
        return out.split("\n", 1)[0].strip() or None
    except (OSError, subprocess.TimeoutExpired):
        return None


def dir_digest(path):
    """dir: digest: sha256 over sorted "relpath<TAB>sha256" lines of the regular
    files, "relpath<TAB>->target" for symlinks, each with its newline."""
    lines = []
    for dp, dns, fns in os.walk(path):
        dns.sort()
        for n in list(dns):
            if os.path.islink(os.path.join(dp, n)):
                rel = os.path.relpath(os.path.join(dp, n), path).replace(os.sep, "/")
                lines.append(f"{rel}\t->{os.readlink(os.path.join(dp, n))}")
                dns.remove(n)
        for n in fns:
            p = os.path.join(dp, n)
            rel = os.path.relpath(p, path).replace(os.sep, "/")
            if os.path.islink(p):
                lines.append(f"{rel}\t->{os.readlink(p)}")
            elif os.path.isfile(p):
                lines.append(f"{rel}\t{sha_file(p)}")
    return hashlib.sha256("".join(l + "\n" for l in sorted(lines)).encode("utf-8")).hexdigest()


def dpkg_versions(names):
    """{package: version} of the installed ones of NAMES, from /var/lib/dpkg/status."""
    want, out = set(names), {}
    t = text(R("/var/lib/dpkg/status"), 64 << 20)
    if not t:
        return out
    for stanza in t.split("\n\n"):
        pkg = ver = status = None
        for line in stanza.split("\n"):
            if line.startswith("Package: "):
                pkg = line[9:].strip()
            elif line.startswith("Version: "):
                ver = line[9:].strip()
            elif line.startswith("Status: "):
                status = line[8:].strip()
        if pkg in want and ver and status and status.endswith(" installed"):
            out[pkg] = ver
    return out


def machine():
    """uname -m's machine (x86_64, aarch64): /proc/sys/kernel/arch's, else os.uname()'s (not
    under a fake root: None there without the file)."""
    return first_line(R("/proc/sys/kernel/arch")) or (os.uname().machine if not ROOT else None)


def versions(home):
    v = {}
    k = first_line(R("/proc/sys/kernel/osrelease"))
    v["kernel"] = k or (os.uname().release if not ROOT else None)
    v["zfs"] = first_line(R("/sys/module/zfs/version"))
    qb = "qemu-system-" + (machine() if machine() == "aarch64" else "x86_64")
    q = R("/usr/bin/" + qb) if ROOT else shutil.which(qb)
    v["qemu"] = run_first_line([q, "--version"]) if q and os.path.exists(q) else None
    pk = dpkg_versions(PKGS + ("ovmf",))
    v["ovmf"] = pk.pop("ovmf", None)
    v["pkgs"] = {p: pk.get(p) for p in PKGS}
    v["rustc"] = rustc_version(home)
    go = None if ROOT else shutil.which("go")
    if not go:
        cands = sorted(glob.glob(os.path.join(home, "sdk/go*/bin/go")),
                       key=lambda p: [int(x) for x in re.findall(r"\d+", p.split("/sdk/")[-1])])
        go = cands[-1] if cands else None
    v["go"] = go_version(go)
    return v


def go_version(go):
    """The go toolchain's VERSION file's first line (go1.25.10), read, not run:
    running go writes its telemetry counters into the caller's home."""
    if not go:
        return None
    return first_line(os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(go))), "VERSION"))


def rustc_version(home):
    """rustc --version of HOME's rustup default toolchain, run from the toolchain
    itself (the real rustc writes nothing; the ~/.cargo/bin proxy is rustup's,
    and isn't run as root); the proxy only without a rustup default, as a user."""
    tc = None
    for line in (text(os.path.join(home, ".rustup/settings.toml"), 65536) or "").split("\n"):
        m = re.match(r'\s*default_toolchain\s*=\s*"([^"/]+)"', line)
        if m:
            tc = m.group(1)
            break
    if tc:
        tdir = os.path.join(home, ".rustup/toolchains")
        names = [tc] + sorted(n for n in (os.listdir(tdir) if os.path.isdir(tdir) else []) if n.startswith(tc + "-"))
        for n in names:
            rc = os.path.join(tdir, n, "bin/rustc")
            if os.path.isfile(rc):
                return run_first_line([rc, "--version"])
    rc = os.path.join(home, ".cargo/bin/rustc")
    if os.path.exists(rc) and os.geteuid() != 0:
        return run_first_line([rc, "--version"])
    return None


def meminfo():
    out = {}
    for line in (text(R("/proc/meminfo")) or "").split("\n"):
        k, _, rest = line.partition(":")
        if rest.strip():
            try:
                out[k] = int(rest.split()[0])
            except ValueError:
                pass
    return out


def group_members(user):
    """True when USER is in group kvm (by /etc/group, or as its primary group)."""
    gid, members = None, []
    for line in (text(R("/etc/group")) or "").split("\n"):
        f = line.split(":")
        if len(f) >= 4 and f[0] == "kvm":
            gid, members = f[2], [m for m in f[3].split(",") if m]
    if gid is None:
        return False
    if user in members:
        return True
    for line in (text(R("/etc/passwd")) or "").split("\n"):
        f = line.split(":")
        if len(f) >= 4 and f[0] == user:
            return f[3] == gid
    return False


def statvfs(path):
    try:
        s = os.statvfs(path)
        return s.f_blocks * s.f_frsize, s.f_bavail * s.f_frsize
    except OSError:
        return None, None


def rows(path):
    t = text(path)
    return None if t is None else sum(1 for l in t.split("\n") if l.strip())


# cmp-run.sh's own ceiling() (the host's ~/backotter-work/cmp-run.sh, as drive.py's status
# reads it): the most one job could ever get there, "DISK MEM" GiB.  One formula, the
# script's: a --reserve over it exits 1 at once ("can never fit here").
CEILING_SH = 'eval "$(sed -n "/^ceiling()/,/^}/p" "$1")" && RAM=$2 && ceiling'


def ceiling(work, mounted):
    """[DISK, MEM] GiB: cmp-run.sh's ceiling() on this host, or None (no RAM disk, no
    cmp-run.sh, or no answer): not known, not checked."""
    script = os.path.join(work, "cmp-run.sh")
    if not mounted or not os.path.isfile(script):
        return None
    try:
        p = subprocess.run(["bash", "-c", CEILING_SH, "-", script, R("/mnt/bko-ram")], capture_output=True,
                           timeout=5, stdin=subprocess.DEVNULL)
    except (OSError, subprocess.TimeoutExpired):
        return None
    f = p.stdout.decode("utf-8", "replace").split()
    if p.returncode != 0 or len(f) != 2:
        return None
    try:
        return [float(f[0]), float(f[1])]
    except ValueError:
        return None


def room(work, mounted):
    """{"room": [DISK, MEM], "waiting": N}: what the host's cmp-run.sh --free says (it writes
    nothing): the room a new --reserve would get now, its line "after", and the jobs in line.
    {} when it says neither: not known."""
    script = os.path.join(work, "cmp-run.sh")
    if not mounted or not os.path.isfile(script):
        return {}
    try:
        p = subprocess.run(["bash", script, "--free"], capture_output=True, timeout=5, stdin=subprocess.DEVNULL)
    except (OSError, subprocess.TimeoutExpired):
        return {}
    t = p.stdout.decode("utf-8", "replace")
    after = re.search(r"^after (\d+\.?\d*) (\d+\.?\d*)$", t, re.M)
    waiting = re.search(r"^waiting (\d+)$", t, re.M)
    if p.returncode != 0 or not after or not waiting:
        return {}
    return {"room": [float(after.group(1)), float(after.group(2))], "waiting": int(waiting.group(1))}


def swap_out(root=""):
    """The bytes swapped out to a real disk since the boot: {"how": "disk:NAMES", "bytes": N}, the
    writes to each swap partition that isn't zram (compressed RAM), 0 when there is none.  Where
    that can't be told (a swap file, a zram with a backing device, a partition whose writes can't
    be read) {"how": "all", ...}: pswpout, zram's pages too.  None when that can't be read either.
    ROOT: a fake root's path.  Self-contained: t2lib/swap.py sends this source to the hosts."""
    import os
    import re

    def read(path):
        with open(root + path, encoding="utf-8", errors="replace") as f:
            return f.read()

    try:
        lines = read("/proc/swaps").splitlines()
        if not lines or not lines[0].startswith("Filename"):
            raise ValueError("/proc/swaps")
        names, total = [], 0
        for line in lines[1:]:
            if not line.strip():
                continue
            path, kind = line.split()[:2]
            if kind != "partition":
                raise ValueError(path)
            name = os.path.basename(os.path.realpath(root + path))
            if re.fullmatch(r"zram[0-9]+", name):
                try:
                    backing = read("/sys/block/" + name + "/backing_dev").strip()
                except FileNotFoundError:    # a kernel without zram writeback
                    backing = "none"
                if backing != "none":
                    raise ValueError(name)
                continue
            total += int(read("/sys/class/block/" + name + "/stat").split()[6]) * 512    # sectors written
            names.append(name)
        return {"how": "disk:" + ",".join(sorted(names)), "bytes": total}
    except (OSError, ValueError, IndexError):
        pass
    try:
        m = re.search(r"^pswpout ([0-9]+)$", read("/proc/vmstat"), re.M)
    except OSError:
        m = None
    return {"how": "all", "bytes": int(m.group(1)) * os.sysconf("SC_PAGE_SIZE")} if m else None


def preflight(user, work=None):
    p = {}
    tctl, nvme = None, {}
    for h in sorted(glob.glob(R("/sys/class/hwmon/hwmon*"))):
        name = first_line(os.path.join(h, "name"))
        t = first_line(os.path.join(h, "temp1_input"))
        if not t or not t.lstrip("-").isdigit():
            continue
        c = int(t) / 1000.0
        if name == "k10temp":
            tctl = c if tctl is None else max(tctl, c)
        elif name == "nvme":
            dev = os.path.basename(os.readlink(os.path.join(h, "device"))) if os.path.islink(os.path.join(h, "device")) else os.path.basename(h)
            nvme[dev] = c
    p["tctl_c"], p["nvme_c"] = tctl, nvme
    mounts = text(R("/proc/mounts")) or ""
    mounted = any(l.split()[1:2] == ["/mnt/bko-ram"] for l in mounts.split("\n") if l.strip())
    size, free = statvfs(R("/mnt/bko-ram")) if mounted else (None, None)
    p["ram"] = {"mounted": mounted, "size": size, "free": free,
                "reserve_rows": rows(R("/mnt/bko-ram/.reserve")), "wait_rows": rows(R("/mnt/bko-ram/.reserve.wait")),
                "ceiling": ceiling(work, mounted) if work else None}
    p["ram"].update(room(work, mounted) if work else {})
    mi = meminfo()
    p["mem_available_kib"] = mi.get("MemAvailable")
    p["swap_used_kib"] = (mi["SwapTotal"] - mi["SwapFree"]) if "SwapTotal" in mi and "SwapFree" in mi else None
    p["swap_out"] = swap_out(ROOT)    # the swap rule's base (run.HostHolds)
    p["pswpout"] = None               # every page swapped out, zram's too: a record only
    for line in (text(R("/proc/vmstat")) or "").split("\n"):
        if line.startswith("pswpout "):
            p["pswpout"] = int(line.split()[1])
    p["kvm"] = group_members(user)
    _, sfree = statvfs(R("/bkoscratch"))
    p["scratch_free_gb"] = None if sfree is None else round(sfree / 1e9, 1)
    disks = {}
    try:
        names = [n for n in os.listdir(R("/sys/block")) if not VIRTUAL.fullmatch(n)]
    except OSError:
        names = []
    stats = {}
    for line in (text(R("/proc/diskstats")) or "").split("\n"):
        f = line.split()
        if len(f) >= 10:
            stats[f[2]] = int(f[9])
    for n in sorted(names):
        if n in stats:
            disks[n] = {"model": (first_line(R(f"/sys/block/{n}/device/model")) or "-").replace(" ", "_"),
                        "sectors_written": stats[n]}
    p["diskstats"] = disks
    return p


def sums_file(path):
    """{OS/FILE: hex} of a SHA256SUMS ("HASH *OS/FILE" in bko-bin, "HASH  ./OS/FILE" in a round)."""
    out = {}
    for line in (text(path) or "").split("\n"):
        f = line.split(None, 1)
        if len(f) == 2 and HEX64.match(f[0]):
            n = f[1].strip()
            n = n[1:] if n.startswith("*") else n
            n = n[2:] if n.startswith("./") else n
            out[n] = f[0]
    return out


def arm64_sums(d):
    """{OS/FILE: hex} of set D's *-arm64 directories, from the SHA256SUMS in each, on an arm64
    host: all that one holds of a set, with none at its top (stick/build-round.sh).  Elsewhere {}:
    a set without its top SHA256SUMS isn't whole."""
    out = {}
    for p in glob.glob(os.path.join(d, "*-arm64", "SHA256SUMS")) if machine() == "aarch64" else ():
        osd = os.path.basename(os.path.dirname(p))
        out.update((f"{osd}/{n}", h) for n, h in sums_file(p).items())
    return out


def set_dir(work, name):
    for d in (os.path.join(work, name, "bin"), os.path.join(work, name), name):
        if os.path.isfile(os.path.join(d, "SHA256SUMS")) or arm64_sums(d):
            return d
    return None


def commit_of(path):
    t = text(path, 65536)
    if not t:
        return None, None
    lines = t.split("\n")
    c = lines[0].split()[0] if lines[0].split() else None
    core = None
    for l in lines[1:]:
        f = l.split()
        if len(f) >= 2 and f[0] == "rustic_core" and HEX40.match(f[1]):
            core = f[1]
    return (c if c and HEX40.match(c) else None), core


def one_set(work, name):
    d = set_dir(work, name)
    if d is None:
        return None
    s = {"path": d, "sums": sums_file(os.path.join(d, "SHA256SUMS")) or arm64_sums(d),
         "commits": {}, "digests": {}, "digest_texts": {}, "build_info": first_line(os.path.join(d, "BUILD-INFO"))}
    for osd in sorted(os.listdir(d)):
        od = os.path.join(d, osd)
        if not os.path.isdir(od):
            continue
        rc, _ = commit_of(os.path.join(od, "restic-commit"))
        if rc:
            s["commits"][f"{osd}/restic-bko"] = rc
        uc, core = commit_of(os.path.join(od, "rustic-commit"))
        if uc:
            s["commits"][f"{osd}/rustic-bko"] = {"commit": uc, "rustic_core": core}
        for f in sorted(os.listdir(od)):
            if f.endswith(".digest"):
                t = text(os.path.join(od, f), 65536) or ""
                n = f"{osd}/{f[:-len('.digest')]}"
                dl = [l[7:].strip() for l in t.split("\n") if l.startswith("digest ")]
                s["digests"][n] = dl[-1] if dl else None
                s["digest_texts"][n] = "".join(l + "\n" for l in t.split("\n")
                                               if l.strip() and not l.startswith(("built on ", "reused ")))
    return s


ROUND_BUILDERS = ("chopin", "cinqcent")   # the builders of a round with no build-hosts file

# What a round's bin holds when it is whole, by architecture: each platform's
# directory and the binaries in it (stick/build-round.sh's units).  Haiku has only
# rustic-bko, there being no restic for it; bin/omnios is bin/illumos' copy and isn't
# asked for.  An arm64 directory also carries a SHA256SUMS of its own, by which the
# copy an arm64 host gets is checked (docs/design/arm64.md, A2), so its binaries must
# be in that one too.
BOTH_TOOLS = ("restic-bko", "rustic-bko")
ROUND_PLATS = {
    "amd64": (("linux", BOTH_TOOLS), ("freebsd", BOTH_TOOLS), ("netbsd", BOTH_TOOLS),
              ("openbsd", BOTH_TOOLS), ("dragonfly", BOTH_TOOLS), ("illumos", BOTH_TOOLS),
              ("haiku", ("rustic-bko",))),
    "arm64": (("linux-arm64", BOTH_TOOLS),),
}


def round_builders(d):
    """Who built this round: its build-hosts file, one host a line, which build-round.sh
    writes on the collector before the builds start.  A round built before that file
    existed (or a copy of one that reached a host before it) has none: then it is the two
    hosts that built every round until 2026-11-14."""
    t = text(os.path.join(d, "build-hosts"))
    names = [l.strip() for l in (t or "").split("\n") if l.strip()]
    return tuple(names) or ROUND_BUILDERS


def round_arches(d, sums=None):
    """The architectures a round in D was built for, from the files its SHA256SUMS names
    (the round's own list of what it ships, which the gather writes on the collector and
    the distribution copies whole): arm64 when the sums name a file of an arm64 platform,
    amd64 when they name one of an amd64 platform or no arm64 one at all (every round
    before --arch was amd64).  A directory the sums don't name counts for nothing: the
    distribution deletes nothing (rsync --checksum, no --delete), so a bin can still hold
    the bin/linux-arm64 a failed --arch arm64 attempt left behind, and that leftover is no
    architecture of the round that was then built and summed."""
    sums = sums_file(os.path.join(d, "SHA256SUMS")) if sums is None else sums
    arm = any(n.startswith(p + "/") for n in sums for p, _ in ROUND_PLATS["arm64"])
    amd = any(n.startswith(p + "/") for n in sums for p, _ in ROUND_PLATS["amd64"])
    return tuple((["amd64"] if amd or not arm else []) + (["arm64"] if arm else []))


def round_missing(d):
    """What a round in D lacks of the binaries its architectures require (ROUND_PLATS):
    a list of "PLAT: why" strings, in the platforms' order, empty when it has them all.
    A binary counts only when the file is there and the round's SHA256SUMS names it (an
    arm64 directory's SHA256SUMS too).  So a round built with --only, or over hosts that
    couldn't take every unit, is short of platforms and says which."""
    sums = sums_file(os.path.join(d, "SHA256SUMS"))
    out = []
    for arch in round_arches(d, sums):
        for plat, bins in ROUND_PLATS[arch]:
            own = sums_file(os.path.join(d, plat, "SHA256SUMS")) if arch == "arm64" else None
            why = []
            for b in bins:
                if not os.path.isfile(os.path.join(d, plat, b)):
                    why.append(f"no {b}")
                elif f"{plat}/{b}" not in sums:
                    why.append(f"{b} not in SHA256SUMS")
                elif own is not None and b not in own:
                    why.append(f"{b} not in {plat}/SHA256SUMS")
            if why:
                out.append(f"{plat}: {', '.join(why)}")
    return out


def round_complete(d):
    """A round's build has ended here and left a whole round: every builder's
    build-HOST.tsv and .files, a SHA256SUMS naming every file they list (build-round.sh
    has the collector write it last, once it has gathered them all), and every binary the
    round's architectures require (round_missing: the named builders having finished says
    nothing about the platforms a --only or a short --hosts left out).  A round whose
    linux commit files are there while the other platforms still build is not complete.
    A round with no build-hosts file is read as it was before that file: its two builders
    alone, whatever platforms it holds."""
    sums = sums_file(os.path.join(d, "SHA256SUMS"))
    if not sums:
        return False
    for m in round_builders(d):
        files = text(os.path.join(d, f"build-{m}.files"))
        if files is None or not os.path.isfile(os.path.join(d, f"build-{m}.tsv")):
            return False
        if any(n.strip() and n.strip() not in sums for n in files.split("\n")):
            return False
    return not (os.path.isfile(os.path.join(d, "build-hosts")) and round_missing(d))


def rounds(work):
    out = {}
    for d in sorted(glob.glob(os.path.join(work, "round*", "bin"))):
        name = os.path.basename(os.path.dirname(d))[len("round"):]
        rc, _ = commit_of(os.path.join(d, "linux", "restic-commit"))
        uc, core = commit_of(os.path.join(d, "linux", "rustic-commit"))
        out[name] = {"path": d, "restic": rc, "rustic": uc, "rustic_core": core,
                     "sums": os.path.isfile(os.path.join(d, "SHA256SUMS")), "complete": round_complete(d),
                     # which platforms it is short of, for the plan's message (a round
                     # with no build-hosts file isn't held to them: round_complete)
                     "missing": round_missing(d) if os.path.isfile(os.path.join(d, "build-hosts")) else []}
    return out


def build_info_sums(code_dir):
    """{PLAT: sha256} from a holt-bin/CODE directory's BUILD-INFO files (R26:
    hashed at the build), "linux" for the top-level bko-holt."""
    out = {}
    for bi in [os.path.join(code_dir, "BUILD-INFO")] + sorted(glob.glob(os.path.join(code_dir, "*", "BUILD-INFO"))):
        t = text(bi)
        if not t:
            continue
        here = os.path.basename(os.path.dirname(bi))
        plat_default = "linux" if os.path.dirname(bi) == code_dir else here
        try:
            j = json.loads(t)
        except ValueError:
            j = None
        if isinstance(j, dict):
            for k in ("sums", "sha256s"):
                if isinstance(j.get(k), dict):
                    for p, h in j[k].items():
                        if isinstance(h, str) and HEX64.match(h):
                            out[p.split("/")[0] if "/" in p else (plat_default if p == "bko-holt" else p)] = h
            if isinstance(j.get("sha256"), str) and HEX64.match(j["sha256"]):
                out[j.get("plat") or plat_default] = j["sha256"]
            continue
        for line in t.split("\n"):
            toks = line.replace("=", " ").replace(":", " ").split()
            hexes = [x for x in toks if HEX64.match(x) and x != os.path.basename(code_dir)]   # not CODE itself
            named = any(w.lower() in ("sha256", "sha256sum") for w in toks) or any(x.endswith("bko-holt") for x in toks)
            if len(hexes) != 1 or not named:
                continue
            path = next((x for x in toks if x.endswith("bko-holt")), None)
            plat = plat_default
            if path and "/" in path:
                parent = path.rstrip("/").split("/")[-2]
                if os.path.isdir(os.path.join(code_dir, parent)):
                    plat = parent
            out.setdefault(plat, hexes[0])
    return out


def holt_bins(host_root, extra=(), home=""):
    """bko-holt sets: holttest1d's bin/, each HOST_ROOT/holt-bin/CODE, and the --holt-bin
    directories asked for (EXTRA: named as asked, their sums from their SHA256SUMS)."""
    out = {}
    for d in extra or ():
        q = R(d) if d.startswith("/") else expand_home(d, home)
        if os.path.isfile(os.path.join(q, "SHA256SUMS")):
            sums = {}
            for n, h in sums_file(os.path.join(q, "SHA256SUMS")).items():
                if n == "bko-holt":
                    sums["linux"] = h
                elif n.endswith("/bko-holt"):
                    sums[n[:-len("/bko-holt")]] = h
            out[d] = {"path": q, "sums": sums, "build_info": first_line(os.path.join(q, "BUILD-INFO"))}
    hb = R("/bkoscratch/holttest1d/bin")
    if os.path.isdir(hb):
        sums = {}
        if os.path.isfile(os.path.join(hb, "bko-holt")):
            sums["linux"] = sha_file(os.path.join(hb, "bko-holt"))
        for p in sorted(os.listdir(hb)):
            f = os.path.join(hb, p, "bko-holt")
            if os.path.isfile(f):
                sums[p] = sha_file(f)
        out["holttest1d"] = {"path": hb, "sums": sums, "build_info": first_line(os.path.join(hb, "BUILD-INFO"))}
    for d in sorted(glob.glob(os.path.join(host_root, "holt-bin", "*"))):
        if not os.path.isdir(d) or d.endswith(".part") or ".part." in os.path.basename(d):
            continue
        present = ["linux"] if os.path.isfile(os.path.join(d, "bko-holt")) else []
        present += [p for p in sorted(os.listdir(d)) if os.path.isfile(os.path.join(d, p, "bko-holt"))]
        known = build_info_sums(d)
        out[os.path.basename(d)] = {"path": d, "sums": {p: known.get(p) for p in present},
                                    "build_info": first_line(os.path.join(d, "BUILD-INFO"))}
    return out


RESCUE_PLATS = ("linux", "linux-arm64", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku")


def rescue_bin(work):
    """bko-rescue's set, WORK/rescue-bin: each platform's bko-rescue by sha256 and its COMMIT (the
    module's doc); sums and commits empty when there is none."""
    d = os.path.join(work, "rescue-bin")
    sums, commits = {}, {}
    for p in RESCUE_PLATS:
        f = os.path.join(d, p, "bko-rescue")
        if os.path.isfile(f):
            sums[p] = sha_file(f)
            c = first_line(os.path.join(d, p, "COMMIT"))
            commits[p] = c if c and re.fullmatch(r"[0-9a-f]{40}", c) else None
    s = os.path.join(d, "SHA256SUMS")
    return {"path": d, "sums": sums, "commits": commits, "sha256sums": sha_file(s) if os.path.isfile(s) else None}


def imgsum_cache(host_root):
    try:
        with open(os.path.join(host_root, "cache", "imgsum.json"), encoding="utf-8") as f:
            c = json.load(f)
        return c.get("files", {}) if isinstance(c, dict) else {}
    except (OSError, ValueError):
        return {}


def cached_sum(cache, path):
    """The cached sha256 of PATH while its size, mtime and inode still match, else None."""
    e = cache.get(path)
    try:
        st = os.stat(path)
    except OSError:
        return None
    if isinstance(e, dict) and e.get("size") == st.st_size and e.get("mtime_ns") == st.st_mtime_ns \
            and e.get("ctime_ns") == st.st_ctime_ns and e.get("inode") == st.st_ino \
            and isinstance(e.get("sha256"), str):
        return e["sha256"]
    return None


def combine(sums):
    """A guest's img: sum from its disks' {basename: sha256}."""
    return "img:" + hashlib.sha256("".join(f"{n}\t{h}\n" for n, h in sorted(sums.items())).encode()).hexdigest()


def guest_disks(gdir, opts_text):
    disks = sorted(glob.glob(os.path.join(gdir, "*.qcow2")))
    toks = (opts_text or "").split()
    for i, t in enumerate(toks):
        if t == "--disk" and i + 1 < len(toks):
            p = toks[i + 1]
            p = p if os.path.isabs(p) else os.path.join(gdir, p)
            if p not in disks:
                disks.append(p)
    return disks


def fw_of(tokens):
    """The firmware a guest claims, from vm-run-options' words: bios, uefi, uefi-sb or q35."""
    if "--uefi" in tokens:
        return "uefi" if "--no-secure-boot" in tokens else "uefi-sb"
    return "q35" if "--q35" in tokens else "bios"


def read_json(path):
    try:
        with open(path, encoding="utf-8") as f:
            d = json.load(f)
        return d if isinstance(d, dict) else None
    except (OSError, ValueError):
        return None


def fingerprint_of(gdir, generation):
    """vms/G/image-fingerprint.json as the keys read it, or None: it counts only at the
    generation image-state names."""
    d = read_json(os.path.join(gdir, "image-fingerprint.json"))
    if not d or not generation or d.get("generation") != generation:
        return None
    h, s = d.get("holt") or {}, d.get("stic") or {}
    return {"generation": generation, "holt": h.get("digest"), "stic": s.get("digest"), "fine": s.get("fine"),
            "holt_was": list(h.get("was") or []), "stic_was": list(s.get("was") or []), "rules": d.get("rules")}


def stat_of(gdir):
    """vms/G/image-stat.json (this host's record of its disks at the last merge), or None."""
    return read_json(os.path.join(gdir, "image-stat.json"))


def guests(work, host_root, only=None):
    """Each vms/GUEST holding a qcow2 (ONLY: just these names)."""
    out = {}
    cache = imgsum_cache(host_root)
    for gdir in sorted(glob.glob(os.path.join(work, "vms", "*"))):
        g = os.path.basename(gdir)
        if only is not None and g not in only:
            continue
        if not os.path.isdir(gdir) or not glob.glob(os.path.join(gdir, "*.qcow2")):
            continue
        st = None
        try:
            with open(os.path.join(gdir, "image-state"), encoding="utf-8") as f:
                st = json.load(f)
        except (OSError, ValueError):
            st = None
        files = {}
        for n in GUEST_FILES:
            h = sha_file(os.path.join(gdir, n))
            files[n] = h if h else "absent"
        opts = text(os.path.join(gdir, "vm-run-options"))
        disks, sums, ok = [], {}, True
        for p in guest_disks(gdir, opts):
            try:
                s = os.stat(p)
            except OSError:
                disks.append({"path": p, "size": None, "mtime": None, "mtime_ns": None, "inode": None})
                ok = False
                continue
            disks.append({"path": p, "size": s.st_size, "mtime": int(s.st_mtime), "mtime_ns": s.st_mtime_ns,
                          "inode": s.st_ino})
            h = cached_sum(cache, p)
            if h is None:
                ok = False
            else:
                sums[os.path.basename(p)] = h
        # state_sha256: the disks' SHA-256s its image-state records (a vm-store cache's: the objects'
        # own names): an update round's --ship hosts are those whose equal the fleet's (img-speed F1)
        out[g] = {"generation": (st or {}).get("generation"), "updates": (st or {}).get("updates"),
                  "state_sha256": (st or {}).get("sha256") if isinstance((st or {}).get("sha256"), dict) else None,
                  "files": files, "disks": disks, "imgsum": combine(sums) if ok and sums else None,
                  "firmware": "uefi" if "--uefi" in (opts or "").split() else "bios",
                  "fw": fw_of((opts or "").split()), "stat": stat_of(gdir),
                  "fingerprint": fingerprint_of(gdir, (st or {}).get("generation"))}
    return out


def rescuers(host_root):
    images, binf = {}, {}
    cache = imgsum_cache(host_root)
    for p in sorted(glob.glob(R("/bkoscratch/holttest1d/rescuer/*.qcow2"))):
        try:
            s = os.stat(p)
        except OSError:
            continue
        sv = None
        sl = first_line(p + ".sha256")
        if sl and sl.split() and HEX64.match(sl.split()[0]):
            sv = sl.split()[0]
        h = cached_sum(cache, p)
        images[os.path.basename(p)] = {"sha256": sv, "size": s.st_size, "mtime": int(s.st_mtime),
                                       "imgsum": ("img:" + h) if h else None}
    bdir = R("/bkoscratch/holttest1d/bin")
    for p in sorted(glob.glob(os.path.join(bdir, "*.deb")) + [os.path.join(bdir, "bcachefs")]):
        if os.path.isfile(p):
            binf[os.path.basename(p)] = sha_file(p)
    return {"images": images, "bin": binf}


def bcachefs_ok():
    """A bcachefs format tool here, and a kernel with the file system (loaded, or a module)."""
    tool = any(os.path.isfile(R(p)) and os.access(R(p), os.X_OK) for p in MKFS_BCACHEFS)
    try:
        with open(R("/proc/filesystems"), encoding="utf-8") as f:
            kern = "bcachefs" in f.read().split()
    except OSError:
        kern = False
    if not kern:
        kern = os.path.isdir(R("/sys/module/bcachefs"))
    if not kern:
        try:
            with open(R(f"/lib/modules/{os.uname().release}/modules.dep"), encoding="utf-8") as f:
                kern = "/bcachefs.ko" in f.read()
        except OSError:
            pass
    return tool and kern


def caps(work=None):
    """What this host can do that a cell may need (plan.Planner.fit_capabilities reads it):
    zfs, an OpenZFS zpool where root's PATH has it (vm-mount: "this host has no OpenZFS"
    without one), zpool its path, zfs_module whether the module is loaded; holt_rescuer,
    HOLT_DIR/rescuer/rescuer.qcow2 is a file (ht1.sh falls back to the debian13 guest
    without it, ht1-offline.sh fails); holt_debs, HOLT_DIR/bin has a .deb (ht1.sh copies
    them into the rescuer).  On an aarch64 host only, holt_rescuer_arm64: HOLT_DIR/rescuer/
    rescuer-arm64.qcow2 is a file (make-rescuer.sh --arch arm64: the arm64 sources' rescuer,
    docs/design/arm64.md A6); an amd64 host's caps are as they were.
    For run-all.sh's SPLIT deal (testvm/test2/split-caps.py; img-speed.md F6): bcachefs, a
    bcachefs format tool (mkfs.bcachefs, or run-all.sh's arch-root bcachefs) and a kernel that
    has or can load the file system; netbsd_build, WORK/vms-bko-build/netbsd11-rust.qcow2 is a
    file (run-all.sh's sparse-rt.sh in NetBSD's build image)."""
    zp = next((p for p in ZPOOL if os.path.isfile(R(p)) and os.access(R(p), os.X_OK)), None)
    if zp is None and not ROOT:
        zp = shutil.which("zpool")
    out = {"zfs": zp is not None, "zpool": zp, "zfs_module": os.path.isdir(R("/sys/module/zfs")),
           "holt_rescuer": os.path.isfile(R(HOLT_DIR + "/rescuer/rescuer.qcow2")),
           "holt_debs": bool(glob.glob(os.path.join(R(HOLT_DIR + "/bin"), "*.deb"))),
           "bcachefs": bcachefs_ok(),
           "netbsd_build": bool(work) and os.path.isfile(os.path.join(work, "vms-bko-build", "netbsd11-rust.qcow2"))}
    if platform.machine() == "aarch64" and not ROOT:
        out["holt_rescuer_arm64"] = os.path.isfile(R(HOLT_DIR + "/rescuer/rescuer-arm64.qcow2"))
    return out


def one_image(d, plat, host_root):
    """images/PLAT's facts, or None with no current image (no test/*.img: a build moved it away)."""
    tests = sorted(glob.glob(os.path.join(d, "test", "*.img")))
    if not tests:
        return None
    tp = tests[-1]
    s = os.stat(tp)
    rel = {"name": None, "sha256": None}
    for n, h in sums_file(os.path.join(d, "SHA256SUMS")).items():
        if n.endswith(".img"):
            rel = {"name": n, "sha256": h}
    pdir = os.path.join(host_root, "img-pin", plat)
    src = read_json(os.path.join(pdir, "source.json")) or {}
    same = bool(src) and os.path.realpath(str(src.get("path"))) == os.path.realpath(tp) \
        and (src.get("size"), src.get("mtime_ns"), src.get("inode")) == (s.st_size, s.st_mtime_ns, s.st_ino)
    sl = first_line(os.path.join(pdir, "rescuer.img.sha256"))
    pin = sl.split()[0] if sl and sl.split() and HEX64.match(sl.split()[0]) else None
    done = first_line(os.path.join(d, "done.exit"))
    commit, rescue = (first_line(os.path.join(d, n + ".commit")) for n in ("bko-holt", "bko-rescue"))
    return {"bins": sums_file(os.path.join(d, "bko-bin.sha256")), "release": rel,
            "test": {"name": os.path.basename(tp), "path": tp, "size": s.st_size, "mtime_ns": s.st_mtime_ns,
                     "inode": s.st_ino},
            "pin": {"sha256": pin, "current": bool(same and pin), "bins_stale": os.path.exists(os.path.join(pdir, "bins-stale"))},
            "done_exit": int(done) if done and done.lstrip("-").isdigit() else None,
            "holt_commit": commit if commit and HEX40.match(commit) else None,
            "rescue_commit": rescue if rescue and HEX40.match(rescue) else None,
            "bko_bin_info": first_line(os.path.join(d, "result.txt"))}


def images_part(images, host_root, errors=None):
    """{PLAT: facts} of each IMAGES/PLAT with a current image.  One that can't be read is left
    out and named in ERRORS: the other platforms' images stand."""
    out = {}
    for d in sorted(glob.glob(os.path.join(images, "*"))):
        if not os.path.isdir(d):
            continue
        try:
            im = one_image(d, os.path.basename(d), host_root)
        except OSError as e:
            if errors is not None:
                errors.append(f"images/{os.path.basename(d)}: {type(e).__name__}: {e}")
            continue
        if im is not None:
            out[os.path.basename(d)] = im
    return out


def image_round(images):
    """{"held", "round", "line"} of IMAGES/.round.lock (C10): held when an exclusive flock is on
    it, which a shared one, tried without waiting and let go at once, finds (promote-bins.sh's
    and img-refresh-holt.sh's shared ones don't count).  No file: not held.  Read only."""
    path = os.path.join(images, ".round.lock")
    try:
        fd = os.open(path, os.O_RDONLY)
    except FileNotFoundError:
        return {"held": False, "round": None, "line": None}
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        except OSError:
            line = (os.read(fd, 512).decode("utf-8", "replace").splitlines() or [""])[0].strip()[:200] or None
            return {"held": True, "round": line.split()[0] if line else None, "line": line}
        fcntl.flock(fd, fcntl.LOCK_UN)
        return {"held": False, "round": None, "line": None}
    finally:
        os.close(fd)


def default_home():
    """The process's home; as root under sudo, SUDO_USER's (never $HOME)."""
    su = os.environ.get("SUDO_USER")
    if su and os.geteuid() == 0:
        try:
            return pwd.getpwnam(su).pw_dir
        except KeyError:
            pass
    return os.path.expanduser("~")


def default_user():
    su = os.environ.get("SUDO_USER")
    if su and os.geteuid() == 0:
        return su
    try:
        return pwd.getpwuid(os.getuid()).pw_name
    except KeyError:
        return os.environ.get("USER") or "m"


def expand_home(p, home):
    return home + p[1:] if p == "~" or p.startswith("~/") else p


def collect(want=None, work=None, host_root=None, copy_root=None, user=None, home=None, images=None):
    """The facts as a dict.  Home and user are the process's (under T2_FACTS_ROOT the fake root's
    home), or --home and --user; a WORK set for a test world says nothing about them."""
    t0 = time.monotonic()
    want = want or {}
    home = os.path.abspath(os.path.expanduser(home)) if home else R(default_home())
    if work is None:
        work = os.environ.get("T2_WORK") or os.path.join(home, "backotter-work")
    work = os.path.abspath(os.path.expanduser(expand_home(work, home)))
    host_root = expand_home(os.path.expandvars(host_root or os.environ.get("T2_HOST_ROOT") or R("/bkoscratch/test2")),
                            home)
    copy_root = expand_home(os.path.expandvars(copy_root or os.environ.get("T2_COPY_ROOT")
                                               or os.path.join(work, "t2", "copy")), home)
    user = user or default_user()
    images = images or os.environ.get("T2_IMAGES") or os.path.join(work, "images")
    images = os.path.abspath(os.path.expanduser(expand_home(images, home)))
    f = {"v": V, "host": socket.gethostname().split(".")[0], "t": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
         "work": work, "host_root": host_root, "copy_root": copy_root, "errors": []}

    def part(name, fn, *a):
        try:
            f[name] = fn(*a)
        except Exception as e:   # a part that fails is null, and named in errors
            f[name] = None
            f["errors"].append(f"{name}: {type(e).__name__}: {e}")

    part("machine", machine)
    part("versions", versions, home)
    part("preflight", preflight, user, work)
    part("sets", lambda: {n: one_set(work, n) for n in (want.get("sets") or ["bko-bin"])})
    part("rounds", rounds, work)
    part("holt_bins", holt_bins, host_root, want.get("holt_bin_dirs"), home)
    part("rescue_bin", rescue_bin, work)
    part("guests", guests, work, host_root, set(want["guests"]) if want.get("guests") is not None else None)
    part("rescuers", rescuers, host_root)
    part("caps", caps, work)
    if want.get("images"):
        part("images", images_part, images, host_root, f["errors"])
        part("image_round", image_round, images)
    part("plumbing", lambda: {n: sha_file(os.path.join(work, n[len("shared:"):]))
                              for n in (want.get("plumbing") or DEFAULT_PLUMBING) if n.startswith("shared:")})

    def hin():
        out = {}
        for p in want.get("host_inputs") or []:
            q = expand_home(p, home)
            if os.path.isdir(q):
                out[p] = "dir:" + dir_digest(q)
            elif os.path.isfile(q):
                out[p] = "sha256:" + sha_file(q)
            else:
                out[p] = "absent"
        return out
    part("host_inputs", hin)
    part("synced", lambda: {d: first_line(os.path.join(work, d, ".backotter-commit")) for d in ("testvm", "stick")})
    part("copies", lambda: sorted(n for n in (os.listdir(copy_root) if os.path.isdir(copy_root) else [])
                                  if os.path.isfile(os.path.join(copy_root, n, ".t2-complete"))))
    f["took_s"] = round(time.monotonic() - t0, 3)
    return f


def main(argv):
    import argparse
    a = argparse.ArgumentParser(prog="facts_host.py", description="Test2's host probe: one JSON object.")
    a.add_argument("--want", default=None, help='JSON: {"sets": [...], "plumbing": [...], "host_inputs": [...]}')
    a.add_argument("--work")
    a.add_argument("--host-root")
    a.add_argument("--copy-root")
    a.add_argument("--user")
    a.add_argument("--home")
    a.add_argument("--images")
    o = a.parse_args(argv)
    want = json.loads(o.want) if o.want else {}
    if not want and "_T2_DATA" in globals():
        want = json.loads(globals()["_T2_DATA"])
    f = collect(want, o.work, o.host_root, o.copy_root, o.user, o.home, o.images)
    sys.stdout.write(json.dumps(f, sort_keys=True) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
