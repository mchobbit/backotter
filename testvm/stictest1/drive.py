#!/usr/bin/env python3
"""Run a SticTest1 round from the Mac: every guest's check.sh, from one queue
shared by the KVM test hosts.

Usage: drive.py [OPTIONS] ROUND [GUEST ...]

ROUND names the binaries: a check gets ~/backotter-work/roundROUND/bin/OS on
its host (stick/build-round.sh ROUND puts them on both hosts), OS as its
check.sh's usage names it ("BIN_DIR ... roundN/bin/OS" or "for OS"; linux
where it names none).  GUEST is a directory beside this script with a
check.sh; the default is every one of them but those --exclude names.

One queue for all hosts, longest guest first (by its newest earlier run that
passed, else the estimates in README.md, else 10 min, weighted by the VMs it
runs at once).  A host of a bigger class (testvm/hosts.json's classes: big
before small) takes first, in that order, the guests no smaller host of
--hosts could run (their binaries, image or --reserve within its ceiling), so
they don't wait behind ones the small hosts could drain; with hosts of one
class only that changes nothing.  Hosts are offered places
by how long their running checks still take, over their --slots.  The moment
a place frees, a host starts the first guest that fits there now:
  - fewer than --slots checks of ours run there (freebsd15-ufs counts 3, its
    three VMs at once);
  - a guest slot is free on the host's range (Chopin 2700-2799, Copland
    2800-2899, Cage 3000-3099, others 2900-2999: the checks' slot_take 3, on
    guest-slot.sh's slot_range_here; the host table's guest_slots, 1-3,
    counts fewer), counting other sessions' slots and slotless QEMU there;
    sculpt2610 boots nothing and takes none;
  - the room cmp-run.sh would offer after its waiting line (budget() and
    after_line() of the host's ~/backotter-work/cmp-run.sh) holds the
    guest's check.sh --reserve figures, less what our started checks have
    not reserved yet: D within its RAM disk, D + M within its memory (since
    2026-11-24 cmp-run.sh charges a job's RAM disk as memory too, and the
    memory room is for both);
  - Tctl (k10temp; coretemp's or zenpower's elsewhere) is at most --hot-c (or the lower HOT_C of someone in
    cmp-run.sh's line) and no NVMe is at 75 C (cmp-run.sh's NVME_C) or more;
  - the host has the guest's binaries and free ports of ours (Chopin
    2780-2799, Copland 2880-2899, Cage 3080-3099, Cinqcent 2980-2999;
    freebsd15-ufs takes three in a row).
A guest that doesn't fit now is passed over for one that does.  Each check.sh
still takes its own guest slot and cmp-run.sh --reserve; this only avoids
starting one that would wait there.  A guest whose --reserve is over a host's
ceiling (cmp-run.sh's ceiling(): the most one job can ever get there, a small
host's 9.0 9.2) is never started there; one over the ceiling of every host of
--hosts is never started at all: once every host's ceiling is read, it is
named TOO BIG (its needs, each host's ceiling) in the log, the summary and
state.json's too_big, and the round ends without it.  A guest is started only
on a host that has its image (a ~/backotter-work/vms/GUEST/*.qcow2 that
resolves: a small host's LRU cache holds only some guests); one that no host
of --hosts with its binaries has is named NOVM (the hosts that lack it) in
the log, the summary and state.json's novm, and the round ends without it,
failed (TOO BIG doesn't fail it).  TOO BIG counts only the hosts with the guest's binaries and image.

Each start is detached on its host (ssh -n, setsid -f), so the checks run on
if the driver or the Mac goes away.  On the host, MARK being --logs-mark:
    ~/backotter-work/stictest1/GUEST/logs/MARK/run.out   the check's output
    .../run.out.start, .end, .exit, .port                 epoch seconds, status, ports
STC_LOGS is that directory and the check's PREFIX is MARK-GUEST.  A guest
with a run.out.start under MARK is never started again: run the same command
again to pick a round back up (after a Ctrl-C, say), and give each recheck a
mark of its own (and its own --out: a state.json there belongs to one mark).
Every --poll seconds one ssh per host reads the exit files (and, where a
place is free or one just freed, the room).  A started guest with no exit
file and no process of it two reads running is LOST (the host rebooted, or
it was killed), so the round still ends.  At the end, in
OUT: results.tsv (guest host exit pass fail limit seconds logdir), fails.txt
(the FAIL lines), and a summary; then it cleans up what is its own only: dead
rows naming MARK in cmp-run.sh's ledger and waiting line (under their lock),
and /mnt/bko-ram, /dev/shm and /bkoscratch entries named MARK-GUEST*.

Options:
  --exclude G,G   leave these guests out (repeatable)
  --first G,G     start these before the rest (a recheck's failed guests)
  --hosts H,H     of testvm/hosts.json's: chopin, cinqcent, copland, cage,
                  czerny, clementi (default its default hosts: copland and cage
                  since 2026-11-14, czerny since 2026-11-19, clementi since
                  2026-12-13;
                  a guest that doesn't fit a small host is placed on the big
                  ones by itself, below)
  --slots N|H=N   checks of ours at once: N on every host, H=N on H
                  (repeatable, comma-separated, later ones win; default
                  each host's stic_slots in testvm/hosts.json, else 3)
  --hot-c C       start nothing while Tctl is over C (default 90)
  --poll S        seconds between checks of the exit files (default 15)
  --logs-mark M   the logs' and scratch's mark (default st1-ROUND)
  --bin DIR       the round's binaries on the hosts
                  (default ~/backotter-work/roundROUND/bin)
  --history GLOB  logs directories on the hosts to time guests by (default
                  ~/backotter-work/stictest1/*/logs): each MARK/run.out.*
                  there; a guest's newest run that exited 0 counts
  --out DIR       here, the driver's log, state, results.tsv and fails.txt
                  (default ~/backotter-work/stictest1/MARK)
  --private-copy  first copy this checkout's committed testvm/stictest1 to
                  ~/backotter-work/st1-wt/testvm/stictest1 on each host (git
                  archive, rsync --delete) and run the checks from there;
                  refused while testvm/stictest1 has uncommitted changes or a
                  check runs from that copy.  Without it they run from
                  ~/backotter-work/testvm/stictest1 (testvm/sync-hosts.sh's).
  --dry-run       print the plan (each host's state now, guest order,
                  estimates, which host, when) and start nothing: it only
                  reads the hosts, over ssh, and writes nothing anywhere
  --self-test     check the queue logic, and this checkout's check.sh
                  parsing, without any host
  --stop-file F   start nothing while F (here, on the Mac) exists; once
                  nothing of ours runs, the round ends there (the guests
                  not started are named in the summary)
  --skip-file F   guests named in F (whitespace-separated, reread every
                  poll) are never started
  --hold-file F   hosts named in F (the first word of each line, reread
                  every poll) start nothing new while named: their running
                  checks go on, and the guests not started yet go to the
                  other hosts that can run them, or wait for the hold to end
                  (Test2's swap rule, per host)
  --lost-after S  a host with checks of ours running that answers no status
                  read for S seconds (default 7200, Test2's host_hold_max_min)
                  gives them up as LOST (host lost), so the round can end;
                  one --hold-file names after 600 s once --stop-file is there
                  (Test2's host rule held it, and the run is stopping)
Test2 (testvm/test2/t2 SticTest2 passes these; README.md "Test2"):
  --t2-run RUN    the Test2 run id the rows belong to
  --t2-copy DIR   run the checks from the run's private copy on the hosts,
                  DIR/testvm/stictest1/GUEST/check.sh, with BKO_TESTVM=
                  DIR/testvm and BKO_WORK=~/backotter-work set for them
  --t2-cells F    the run's cells.json on the hosts (the same path on each)
  --t2-attempt N  the attempt the rows record when cells.json names none
                  (default 1)

Ledger rows: as each guest's exit file shows up (or it is LOST), and once
more at the end for any still missing, the host runs `t2-host row stic`
(DIR/testvm/test2/t2-host with --t2-copy, else ~/backotter-work/testvm/
test2/t2-host, else none, with a warning): one row per guest and attempt,
idempotent by its origin stic:MARK:GUEST:A.  Without --t2-* these are
SticTest1's rows (rule test1).  T2_HOST_ROOT and T2_LEDGER, when set here,
go with the command.  A failed write changes nothing else.

Needs: python3 (stdlib only), ssh with keys for m@HOST.local; git, tar and
rsync for --private-copy.  On the hosts: bash, flock, pgrep, ss, md5sum, and
~/backotter-work/cmp-run.sh (testvm/sync-hosts.sh puts it there).

Examples:
  drive.py --dry-run --exclude haiku6 st3a
  drive.py --private-copy --exclude haiku6 st3a 2>&1 | tee st3a.out
  drive.py --logs-mark st1-st3b --first freebsd15-ufs st3a freebsd15-ufs
"""

import argparse
import contextlib
import fcntl
import hashlib
import importlib.util
import io
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))


def _host_table():
    """testvm/test2/t2lib/hosts.py, the loader of the host table testvm/hosts.json, by its path."""
    p = os.path.join(os.path.dirname(HERE), "test2", "t2lib", "hosts.py")
    if not os.path.isfile(p):
        raise ImportError(f"drive.py: no host table loader {p} (testvm/hosts.json's)")
    spec = importlib.util.spec_from_file_location("st1_hosts_table", p)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


HOSTS_TABLE = _host_table()
# The enabled hosts of testvm/hosts.json: ssh destination, the checks' guest-slot
# range there, our ports (stic_ports).
HOSTS = {r["name"]: dict(ssh=r["ssh"], slot_range=r["slot_range"], ports=tuple(r["stic_ports"]))
         for r in HOSTS_TABLE.rows()}
# --hosts' default, the table's default hosts (copland and cage joined
# 2026-11-14, once HostTest2 and a representative per family had passed there,
# design-classes.md: small hosts; czerny 2026-11-19 and clementi 2026-12-13, by
# the user's choice; choubox was one 2026-11-17 to 2026-12-13).  A
# guest a small host can't run is kept off it by its ceiling, image and
# binaries, never by its name (too_big, novm, prefer).
DEFAULT_HOSTS = HOSTS_TABLE.defaults()
GUEST_SLOTS = 3          # every check.sh's slot_take 3


def host_limit(h, field):
    """One of host h's limits in the host table (its row's, else its class's, else the
    default: stic_slots 3, guest_slots 3; a name not in the table: the default)."""
    return HOSTS_TABLE.limit(h, field)


def guest_slots(h):
    """The guest slots counted as on h's range: its guest_slots (1-3), never more than
    GUEST_SLOTS, which every check.sh's slot_take caps it at."""
    return min(GUEST_SLOTS, int(host_limit(h, "guest_slots")))


def host_rank(h):
    """h's class's place in the host table's classes (0: the biggest; a name not in it: 0)."""
    return HOSTS_TABLE.class_rank(h)


def slots_of(cap, h):
    """Checks of ours at once on h: CAP for every host, or CAP {host: N} (a host it lacks:
    its stic_slots)."""
    if isinstance(cap, dict):
        return cap[h] if h in cap else int(host_limit(h, "stic_slots"))
    return cap


def parse_slots(words, hosts):
    """--slots' words (each N or H=N, comma-separated; later ones win) -> {host: N} for each
    of hosts: its stic_slots from the host table, a bare N for every host, H=N for H.
    ValueError says what is wrong."""
    out = {h: int(host_limit(h, "stic_slots")) for h in hosts}
    for w in words or ():
        for item in (x.strip() for x in str(w).split(",")):
            if not item:
                continue
            h, eq, n = item.rpartition("=")
            if not re.fullmatch(r"[0-9]+", n) or int(n) < 1:
                raise ValueError(f"--slots {item}: N or HOST=N, N at least 1")
            if eq and h not in hosts:
                raise ValueError(f"--slots {item}: {h} is not one of --hosts ({', '.join(hosts)})")
            for x in ([h] if eq else hosts):
                out[x] = int(n)
    return out


def slots_words(cap, hosts):
    """"3" when every one of hosts has the same, else "chopin 3, copland 1"."""
    per = {h: slots_of(cap, h) for h in hosts}
    if len(set(per.values())) > 1:
        return ", ".join(f"{h} {n}" for h, n in per.items())
    return str(next(iter(per.values()))) if per else str(cap)
NVME_C = 75              # cmp-run.sh's: it starts nothing over it
DEFAULT_EST = 600        # README: "Most guests finish in 2 to 15 minutes"
LOST_AFTER_S = 7200      # --lost-after: a host with no status read that long gives up its running checks
LOST_HELD_S = 600        # ... and a --hold-file host, once the --stop-file is there, after this long
OS_WORDS = {"Linux": "linux", "FreeBSD": "freebsd", "NetBSD": "netbsd", "OpenBSD": "openbsd",
            "DragonFly": "dragonfly", "illumos": "omnios", "Haiku": "haiku"}
RESTIC_FROM = {"haiku": "linux"}   # haiku6 reads its repository with Linux's restic-bko
NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]*\Z")
WT_PRIVATE = "backotter-work/st1-wt/testvm/stictest1"
WT_SYNCED = "backotter-work/testvm/stictest1"
ST1_WT_COMMIT = "backotter-work/st1-wt/COMMIT"        # --private-copy's commit (40 hex), for the rows
T2_TOOL_SYNCED = "~/backotter-work/testvm/test2/t2-host"
T2_ENV = ("T2_HOST_ROOT", "T2_LEDGER")                 # passed on to the hosts' row writer


# --- the guests -------------------------------------------------------------------

class Spec:
    """What a guest's check.sh needs: OS of BIN_DIR, --reserve DISK MEM, how
    many VMs it runs at once (n: each takes a slot, a reservation and a port),
    whether it takes guest slots at all, and whether its scratch can overflow to
    the SSD (overflow: it reserves through scratch.sh's stic_scratch DISK MEM,
    img-speed F9)."""
    def __init__(self, os_, d, m, n=1, slotted=True, overflow=False):
        self.os, self.d, self.m, self.n = os_, d, m, n
        self.slots = n if slotted else 0
        self.load = n
        self.overflow = overflow

    def __repr__(self):
        return f"Spec({self.os}, {self.d}/{self.m} x{self.n}, slots {self.slots})"


def parse_check(text):
    lines = text.splitlines()
    code = "\n".join(l for l in lines if not l.lstrip().startswith("#"))
    head = lines[:40]
    os_ = None
    for i, l in enumerate(head):
        m = re.search(r"roundN/bin/([a-z]+(?:-arm64)?)", l)
        if m:
            os_ = m.group(1)
            break
    if os_ is None:
        for i, l in enumerate(head):
            if re.match(r"#\s+BIN_DIR\b", l):
                m = re.search(r"\bfor (" + "|".join(OS_WORDS) + r")\b", " ".join(head[i:i + 2]))
                if m:
                    os_ = OS_WORDS[m.group(1)]
                break
    os_ = os_ or "linux"
    # cmp-run.sh --reserve D M, or scratch.sh's stic_scratch D M (RAM first, the SSD for
    # overflow: the --reserve, or a --reserve-ssd of the same figures; img-speed F9)
    r = re.search(r"(?:--reserve|^\s*stic_scratch)\s+([0-9.]+)\s+(\S+)", code, re.M)
    if not r:
        raise ValueError("no cmp-run.sh --reserve")
    d, mt = float(r.group(1)), r.group(2)
    if re.fullmatch(r"[0-9.]+", mt):
        m = float(mt)
    else:   # ubuntu26-zfsmirror: the guest's MEMORY (MiB) / 1024 + 0.5
        near = code[r.start():r.start() + 300]
        mm = re.search(r"MEMORY:-([0-9]+)", near)
        if not mm or "/ 1024 + 0.5" not in near:
            raise ValueError(f"--reserve memory {mt!r} not understood")
        m = int(mm.group(1)) / 1024 + 0.5
    n = max(1, len(re.findall(r"^\s*admit\s+[A-Za-z]", code, re.M)))
    return Spec(os_, d, m, n, "slot_take" in code, r.group(0).lstrip().startswith("stic_scratch"))


def all_guests():
    return sorted(g for g in os.listdir(HERE) if os.path.isfile(os.path.join(HERE, g, "check.sh")))


def arch_bin_os(g, os_):
    """The bin directory guest g's check takes: its check.sh's OS, and for a guest of another
    architecture than amd64 (hosts.guest_arch: debian13-arm64) that OS's directory of it,
    linux-arm64 (docs/design/arm64.md A2: bin/linux/ stays amd64's)."""
    a = HOSTS_TABLE.guest_arch(g)
    return os_ if a == "amd64" or os_.endswith("-" + a) else f"{os_}-{a}"


def load_specs(guests):
    spec = {}
    for g in guests:
        with open(os.path.join(HERE, g, "check.sh")) as f:
            try:
                spec[g] = parse_check(f.read())
            except ValueError as e:
                raise SystemExit(f"drive.py: {g}/check.sh: {e}")
        spec[g].os = arch_bin_os(g, spec[g].os)
    return spec


def readme_estimates():
    """README.md's "Estimates (seconds ...):" paragraph: GUEST SECONDS pairs."""
    try:
        with open(os.path.join(HERE, "README.md")) as f:
            text = f.read()
    except OSError:
        return {}
    m = re.search(r"^Estimates \(seconds[^\n]*?:\n(.*?)(?:\n\s*\n|\Z)", text, re.M | re.S)
    if not m:
        return {}
    return {g: int(s) for g, s in re.findall(r"([a-z][a-z0-9-]*) (\d+)\b", m.group(1))}


def estimates(guests, hist, readme):
    """hist: (guest, mark, start, end, exit) of the hosts' earlier runs."""
    best, failed = {}, {}
    for g, mark, s, e, x in hist:
        if g not in guests or s is None or e is None or e < s:
            continue
        if x == 0:
            if g not in best or s > best[g][0]:
                best[g] = (s, e - s, mark)
        elif g not in failed or s > failed[g][0]:
            failed[g] = (s, e - s, mark)
    est, src = {}, {}
    for g in guests:
        if g in best:
            est[g], src[g] = best[g][1], best[g][2]
        elif g in readme:
            est[g], src[g] = readme[g], "README"
        elif g in failed:   # a failed run may have stopped early: last resort
            est[g], src[g] = max(failed[g][1], 60), failed[g][2] + "(failed)"
        else:
            est[g], src[g] = DEFAULT_EST, "default"
    return est, src


# --- the queue (pure: the live loop, --dry-run's plan and --self-test share it) ----

def order(guests, spec, est, first=()):
    return sorted(guests, key=lambda g: (g not in first, -est[g] * max(spec[g].load, 1), g))


def has_bins(s, have):
    return f"{s.os}/rustic-bko" in have and f"{RESTIC_FROM.get(s.os, s.os)}/restic-bko" in have


def has_vm(g, vms):
    """Whether a host has guest g's image (PROBE_SH's VM lines: vms/g/*.qcow2 there);
    never false while unknown (vms None: a probe that didn't say)."""
    return vms is None or g in vms


def no_vm(guests, spec, probes):
    """{guest: [hosts]} of the guests no host of probes ({host: probe}) can run for want of
    their image: none of the hosts with the guest's binaries has it ([hosts]: those).  None
    while a host's probe, or its images, is unknown; a guest no host has binaries for is
    main()'s (it refuses the round)."""
    if not probes or any(p is None or p.get("vms") is None for p in probes.values()):
        return {}
    out = {}
    for g in guests:
        withbins = [h for h, p in probes.items() if has_bins(spec[g], p["have"])]
        if withbins and not any(g in probes[h]["vms"] for h in withbins):
            out[g] = withbins
    return out


def able_hosts(g, s, hosts, probes):
    """The hosts that could run guest g (spec s) at all: its binaries and its image there
    (a host with no probe: not known, so counted)."""
    return [h for h in hosts if probes.get(h) is None
            or (has_bins(s, probes[h]["have"]) and has_vm(g, probes[h].get("vms")))]


def ssd_most(ceil):
    """The most SSD scratch one job could ever get on the host (cmp-run.sh's ssd_room's MOST),
    the ceiling's third figure; 0 when the host's scratch_mode gives the SSD none (or its
    cmp-run.sh has no --reserve-ssd), or a ceiling of two figures."""
    return ceil[2] if ceil and len(ceil) > 2 else 0


def via_ssd(s, ceil):
    """True when a check can take the SSD on a host: its scratch overflows (stic_scratch)
    and the host's SSD could ever hold its DISK."""
    return s.overflow and ssd_most(ceil) + 1e-3 >= s.d


def over_ceiling(s, ceil):
    """True when a check's --reserve (each VM's) is over a host's ceiling (cmp-run.sh's
    ceiling(): it refuses such a --reserve at once); never while the ceiling is unknown.
    The tolerance is cmp-run.sh's EPS_GIB, the MiB its fits() allows, so this says no to
    exactly what that host would refuse.  A check whose scratch can go to the host's SSD
    (via_ssd: stic_scratch's --reserve-ssd DISK MEM there) is over it only by its MEM."""
    if not ceil:
        return False
    if via_ssd(s, ceil):
        return s.m > ceil[1] + 1e-3
    return s.d > ceil[0] + 1e-3 or s.m > ceil[1] + 1e-3


def room_fits(s, room, ceil):
    """True when room (DISK, MEM[, SSD]: the RAM disk, the memory for D + M, and the SSD's
    room now, --ssd-free; no SSD figure: the SSD's most) holds the check's n VMs: in the RAM
    disk (D within it and the ceiling, D + M of the memory), or, for one that can take the
    SSD (via_ssd), on the SSD (D within its room, M of the memory) as scratch.sh would put it."""
    if ram_fits(s, room, ceil):
        return True
    if not via_ssd(s, ceil):
        return False
    sr = room[2] if len(room) > 2 else ssd_most(ceil)
    return s.n * s.d <= sr + 1e-9 and s.n * s.m <= room[1] + 1e-9


def too_big(guests, spec, ceils):
    """{guest: {host: ceiling}} of the guests over the ceiling of every host of ceils
    ({host: (DISK, MEM)}); none while a host's ceiling is unknown (it might fit there)."""
    if not ceils or any(not c for c in ceils.values()):
        return {}
    return {g: dict(ceils) for g in guests if all(over_ceiling(spec[g], c) for c in ceils.values())}


def too_big_words(s, ceils):
    """"needs 13 6; copland 9.0 9.2, cage 9.0 9.2": a too-big guest's needs and the hosts' ceilings."""
    return f"needs {s.d:g} {s.m:g}; " + ", ".join(f"{h} {c[0]:.1f} {c[1]:.1f}" for h, c in ceils.items())


def prefer(cands, h, able, ranks, first=()):
    """cands (in queue order) as host h takes them: first those no host of a later class
    (ranks {host: host_rank}; a smaller host) could run (able(g): the hosts of the run that
    could), so a big host starts the cells only big hosts can take before ones a small host
    could, and the small hosts drain the rest; --first's still first, the queue's order
    within each part.  With no host of a later class than h in ranks: cands as they are."""
    r = ranks.get(h, 0)
    if not any(x > r for x in ranks.values()):
        return cands
    return sorted(cands, key=lambda g: (g not in first, any(ranks.get(x, 0) > r for x in able(g))))


def ram_fits(s, room, ceil):
    """room_fits' RAM-disk half: D within the RAM disk's room and its ceiling, D + M of the memory."""
    return (s.n * s.d <= room[0] + 1e-9 and s.n * (s.d + s.m) <= room[1] + 1e-9
            and not (ceil and s.d > ceil[0] + 1e-3))


def room_after(room, specs, ceil):
    """room (DISK, MEM[, SSD]) less what specs (checks started there, in order) take of it:
    each in the RAM disk when it fits there (D, and D + M of the memory), else, for one that
    can take the SSD (via_ssd), on the SSD (D of its room, M of the memory), else in the RAM
    disk anyway (a start that waited for room).  The SSD figure, when room has none, is the
    SSD's most (ssd_most)."""
    d, m = room[0], room[1]
    sr = room[2] if len(room) > 2 else ssd_most(ceil)
    for s in specs:
        if not ram_fits(s, (d, m), ceil) and via_ssd(s, ceil) and s.n * s.d <= sr + 1e-9:
            m, sr = m - s.n * s.m, sr - s.n * s.d
        else:
            d, m = d - s.n * s.d, m - s.n * (s.d + s.m)
    return (d, m, sr)


def pick(cands, spec, have, free_cap, free_slots, room, ceil, ports_fn=None, vms=None):
    """The first of cands (in queue order) that fits a host now: (guest, ports,
    why-not list).  room/ceil/vms None: not known, not checked."""
    why = []
    for g in cands:
        s = spec[g]
        if not has_bins(s, have):
            why.append(f"{g}:nobin")
        elif not has_vm(g, vms):
            why.append(f"{g}:novm")
        elif over_ceiling(s, ceil):
            why.append(f"{g}:ceiling")
        elif s.load > free_cap:
            why.append(f"{g}:cap")
        elif s.slots > free_slots:
            why.append(f"{g}:slot")
        elif room and not room_fits(s, room, ceil):
            why.append(f"{g}:room")
        else:
            ports = ports_fn(g) if ports_fn else []
            if ports is None:
                why.append(f"{g}:port")
                continue
            return g, ports, why
    return None, None, why


def ports_for(k, lo, hi, busy, listen, used):
    """k ports in a row in lo..hi, none busy (ours running) or listening; ones
    never used this round first (no lingering forward from a finished guest)."""
    free = [list(range(p, p + k)) for p in range(lo, hi - k + 2)
            if not set(range(p, p + k)) & (busy | listen)]
    fresh = [b for b in free if not set(b) & used]
    return (fresh or free or [None])[0]


def simulate(guests, spec, est, hosts, cap, first=(), ranks=None):
    """The plan: hosts {name: dict(have, slots_free, room, ceil[, vms])} as of now
    (room or vms None: unknown, not checked); cap: checks at once per host, N or {host: N}
    (slots_of); ranks {host: host_rank} (default the host table's): prefer()'s.  Returns
    rows (guest, host, start, end, waited-for-room) and the guests no host can run."""
    rem = order(guests, spec, est, first)
    run = {h: [] for h in hosts}        # (end, guest)
    rows, t = [], 0.0
    caps = {h: slots_of(cap, h) for h in hosts}
    ranks = {h: host_rank(h) for h in hosts} if ranks is None else ranks
    ables = {}

    def able(g):
        if g not in ables:
            ables[g] = [x for x, v in hosts.items() if has_bins(spec[g], v["have"]) and has_vm(g, v.get("vms"))
                        and not over_ceiling(spec[g], v["ceil"])]
        return ables[g]

    def busy_until(h):
        return sum((e - t) * spec[g].load for e, g in run[h]) / caps[h]

    def try_start(relax):
        # (A tie goes by the host table's tie_key: class, heat, then its order; F13.)
        for h in sorted(hosts, key=lambda h: (busy_until(h), HOSTS_TABLE.tie_key(h))):
            v = hosts[h]
            free_cap = caps[h] - sum(spec[g].load for _, g in run[h])
            free_slots = v["slots_free"] - sum(spec[g].slots for _, g in run[h])
            room = None
            if v["room"] is not None and not relax:
                room = room_after(v["room"], [spec[g] for _, g in run[h]], v["ceil"])
            g, _, _ = pick(prefer(rem, h, able, ranks, first), spec, v["have"], free_cap, free_slots, room,
                           v["ceil"], vms=v.get("vms"))
            if g:
                rem.remove(g)
                run[h].append((t + est[g], g))
                rows.append((g, h, t, t + est[g], relax))
                return True
        return False

    while rem or any(run.values()):
        while rem and try_start(False):
            pass
        if rem and not any(run.values()):   # nothing fits the room as it is now
            if not try_start(True):
                break
            continue
        if not any(run.values()):
            break
        t = min(e for h in run for e, _ in run[h])
        for h in run:
            run[h] = [(e, g) for e, g in run[h] if e > t]
    return rows, rem


# --- the stop and skip files, and the ledger row writer (pure) -----------------------

def stop_set(path):
    """Whether --stop-file is there now (none given: never)."""
    return bool(path) and os.path.exists(path)


def hold_read(path):
    """{host: why} --hold-file names now (a line: HOST WHY...; a missing or unreadable file:
    none)."""
    if not path:
        return {}
    try:
        with open(path) as f:
            lines = f.read().splitlines()
    except OSError:
        return {}
    out = {}
    for line in lines:
        w = line.split(None, 1)
        if w and NAME.match(w[0]):
            out[w[0]] = w[1].strip() if len(w) > 1 else "held"
    return out


def skip_read(path):
    """The guests --skip-file names now (a missing or unreadable file names none)."""
    if not path:
        return set()
    try:
        with open(path) as f:
            return {w for w in f.read().split() if NAME.match(w)}
    except OSError:
        return set()


def launch_cmd(a, wt, g, s, ports):
    """The host shell command that starts guest g's check.sh, detached."""
    L = f'"$HOME"/backotter-work/stictest1/{g}/logs/{a.logs_mark}'
    check = rq(f"{wt}/{g}/check.sh")
    binos = rq(f"{a.bin}/{s.os}")
    # A Test2 run's private copy: its testvm/ for the checks' helpers; the
    # work dir (guests, logs, cmp-run.sh) as always.
    t2env = (f'BKO_TESTVM={rq(a.t2_copy + "/testvm")} BKO_WORK="$HOME"/backotter-work PYTHONDONTWRITEBYTECODE=1 '
             if getattr(a, "t2_copy", None) else "")
    # The start file is made (noclobber: only once) before the job starts: a
    # second launch refuses (exit 3).  The port file lets a later driver
    # that adopts the job keep its ports out of others' way.
    return (f'L={L}; mkdir -p "$L" && '
            f'{{ ( set -C; date +%s >"$L/run.out.start" ) 2>/dev/null || {{ [ -e "$L/run.out.start" ] && exit 3; exit 1; }}; }} && '
            f'echo {",".join(str(p) for p in ports)} >"$L/run.out.port" && '
            f'{t2env}WEAR_TAG=stic:{a.logs_mark}:{g} STC_LOGS="$L" setsid -f bash -c \'"$0" "$@" >"$STC_LOGS/run.out" 2>&1; rc=$?; '
            f'date +%s >"$STC_LOGS/run.out.end"; echo $rc >"$STC_LOGS/run.out.exit"\' '
            f'{check} {binos} {ports[0]} {a.logs_mark}-{g} </dev/null >/dev/null 2>&1')


def writer_cmd(a, wt, g, load, waits, lost=False, env=None):
    """The host shell command that appends guest g's row to that host's ledger
    (t2-host row stic).  It prints the tool's output, or NOTOOL when the host
    has no t2-host; it never fails the round."""
    env = os.environ if env is None else env
    q = shlex.quote
    tools = ([f"{a.t2_copy}/testvm/test2/t2-host"] if a.t2_copy else []) + [T2_TOOL_SYNCED]
    args = ["row", "stic", "--mark", q(a.logs_mark), "--guest", q(g), "--bin", rq(a.bin), "--load", q(str(load)),
            "--waits", str(int(waits)), "--attempt", str(int(getattr(a, "t2_attempt", 1) or 1)),
            "--checks", rq(wt)]
    if a.t2_run:
        args += ["--run", q(a.t2_run)]
    if a.t2_cells:
        args += ["--cells", rq(a.t2_cells)]
    if lost:
        args.append("--lost")
    fwd = "".join(f"{k}={rq(env[k])} " for k in T2_ENV if env.get(k))
    return ("T=; for t in " + " ".join(rq(t) for t in tools) + '; do [ -f "$t" ] && { T=$t; break; }; done; '
            '[ -n "$T" ] || { echo NOTOOL; exit 0; }; '
            f'env {fwd}PYTHONDONTWRITEBYTECODE=1 timeout -k 5 60 python3 -B "$T" {" ".join(args)} 2>&1')


# --- the hosts -------------------------------------------------------------------

def disp(p):
    """A host path as the user reads it: ~/x for one under $HOME."""
    return p if p.startswith(("/", "~")) else "~/" + p


def rq(p):
    """A host path for a remote shell: ~/x and x are under $HOME."""
    if p.startswith("/"):
        return shlex.quote(p)
    return '"$HOME"/' + shlex.quote(p[2:] if p.startswith("~/") else p)


# ssh's own failures to reach a host by its name (mDNS: HOST.local), after which the
# host table's ip (with host_key_alias, the name known_hosts pins) is tried: the command
# never ran, so trying it again can't run it twice.  Not a timeout, nor a command's own 255.
UNREACHED = re.compile(r"Could not resolve hostname|Name or service not known|nodename nor servname|"
                       r"Temporary failure in name resolution|No route to host|Network is unreachable|"
                       r"Connection timed out|Connection refused|Operation timed out")
VIA_IP = {}   # host -> ssh_fallback()'s arguments, once its name failed and its ip answered


def ssh_dest(host):
    """The ssh arguments that reach HOST: its ssh from the table, or its ip (VIA_IP)."""
    return VIA_IP.get(host) or [HOSTS[host]["ssh"]]


def ssh(host, cmd, script=None, t=90):
    base = ["ssh", "-T" if script is not None else "-n", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15",
            "-o", "ServerAliveInterval=15"]
    try:
        r = subprocess.run(base + ssh_dest(host) + [cmd], input=script, capture_output=True, text=True, timeout=t)
        if r.returncode == 255 and host not in VIA_IP and UNREACHED.search(r.stderr or ""):
            try:
                alt = HOSTS_TABLE.ssh_fallback(host)
            except HOSTS_TABLE.HostsError:
                alt = None
            if alt:
                r2 = subprocess.run(base + alt + [cmd], input=script, capture_output=True, text=True, timeout=t)
                if r2.returncode != 255 or not UNREACHED.search(r2.stderr or ""):
                    VIA_IP[host] = alt
                    print(f"drive.py: {host}: {HOSTS[host]['ssh']} unreachable ({r.stderr.strip()[:80]}); "
                          f"by its ip from now on: {' '.join(alt)}", file=sys.stderr)
                    return r2.returncode, r2.stdout, r2.stderr
        return r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired:
        return None, "", "timed out"


def run_script(host, script, *args, t=90):
    return ssh(host, "bash -s " + " ".join(shlex.quote(str(a)) for a in args), script, t)


PROBE_SH = r'''
set -u
BIN=$1 WT=$2 HIST=$3; shift 3
abs() { case $1 in /*) echo "$1" ;; "~/"*) echo "$HOME/${1#"~/"}" ;; *) echo "$HOME/$1" ;; esac; }
BIN=$(abs "$BIN") WT=$(abs "$WT") HIST=$(abs "$HIST")
for o in linux linux-arm64 freebsd netbsd openbsd dragonfly omnios haiku; do
    for f in restic-bko rustic-bko; do [ -x "$BIN/$o/$f" ] && echo "BIN $o/$f"; done
done
# The guests whose image is here (vm_boot's: vms/GUEST/*.qcow2, a link into the
# LRU cache on a small host, followed); VMS first, so that none is "none here".
echo VMS
for g; do
    for f in "$HOME/backotter-work/vms/$g/"*.qcow2; do [ -f "$f" ] && { echo "VM $g"; break; }; done
done
if [ -d "$WT" ]; then
    (cd "$WT" && for g; do [ -d "$g" ] || continue
        find "$g" -type f ! -path '*/__pycache__/*' ! -name '*.pyc' ! -name .DS_Store -exec md5sum {} +; done) |
        sed 's/^/MD5 /'
else
    echo NOWT
fi
pgrep -f -- "$WT/" >/dev/null && echo BUSYWT
shopt -s nullglob
IFS=$'\n'
# shellcheck disable=SC2086  # HIST is a glob
for s in $HIST/*/run.out.start; do
    b=${s%.start} d=${s%/run.out.start}
    m=${d##*/} g=${d%/*}; g=${g%/*}; g=${g##*/}
    echo "HIST $g $m $(cat "$s" 2>/dev/null || echo -) $(cat "$b.end" 2>/dev/null || echo -) $(cat "$b.exit" 2>/dev/null || echo -)"
done
echo END
'''

# One snapshot of a host (read-only: never writes the ledger or the line).
#   MODE cheap: temperatures, our jobs' start/exit files, our waits
#   MODE full:  that, plus the ledger, cmp-run.sh's budget, the room left
#               after the waiting line and its ceiling, others' slots, QEMU
#               and the listening ports of ours
STATUS_SH = r'''
set -u
MODE=$1 MARK=$2 RANGE=$3 PLO=$4 PHI=$5; shift 5
W=$HOME/backotter-work R=/mnt/bko-ram
declare -A OURS; for g; do OURS[$g]=1; done
guest_of() { guest_of_ "$@" 2>/dev/null; }
guest_of_() {  # PID -> the guest of ours it (or an ancestor) belongs to, else fail
    local p=$1 i l v w g
    for i in $(seq 40); do
        [[ $p =~ ^[0-9]+$ && $p -gt 1 && -d /proc/$p ]] || return 1
        while IFS= read -r -d '' l; do
            [[ $l == STC_LOGS=* ]] || continue
            v=${l#STC_LOGS=}
            if [[ $v == "$W/stictest1/"*"/logs/$MARK" ]]; then
                g=${v#"$W/stictest1/"}; g=${g%%/*}
                [[ -n ${OURS[$g]:-} ]] && { echo "$g"; return 0; }
            fi
        done <"/proc/$p/environ"
        for w in $(tr '\0' '\n' <"/proc/$p/cmdline" | grep -oE -- "$MARK-[A-Za-z0-9_.-]+"); do
            g=${w#"$MARK-"}
            while [[ -n $g ]]; do
                [[ -n ${OURS[$g]:-} ]] && { echo "$g"; return 0; }
                [[ $g == *-* ]] || break
                g=${g%-*}
            done
        done
        p=$(awk '{ print $4 }' "/proc/$p/stat")
    done
    return 1
}

for h in /sys/class/hwmon/hwmon*; do   # the CPU: k10temp (AMD), coretemp (Intel), zenpower
    case $(cat "$h/name" 2>/dev/null) in
    k10temp|coretemp|zenpower) echo "TEMP $(cat "$h/temp1_input")" ;;
    nvme) echo "NVME $(cat "$h/temp1_input")" ;;
    esac
done

for g; do   # GUEST START EXIT END PORTS ALIVE (1: a process of it runs; read only while no exit)
    b=$W/stictest1/$g/logs/$MARK/run.out
    [[ -e $b.start ]] || continue
    s=$(cat "$b.start" 2>/dev/null) x=$(cat "$b.exit" 2>/dev/null) e=$(cat "$b.end" 2>/dev/null)
    p=$(cat "$b.port" 2>/dev/null) a=-
    [[ $s =~ ^[0-9]+$ ]] || s=-; [[ $x =~ ^[0-9]+$ ]] || x=-; [[ $e =~ ^[0-9]+$ ]] || e=-
    [[ $p =~ ^[0-9,]+$ ]] || p=-
    if [[ $x == - ]]; then a=0; pgrep -f -- "$MARK-$g( |\$)" >/dev/null && a=1; fi
    echo "JOB $g $s $x $e $p $a"
done

if [[ -f $R/.reserve.wait ]]; then   # waiting in cmp-run.sh's line: PID OURGUEST(or -) WHAT
    while read -r pid rest; do
        [[ $pid =~ ^[0-9]+$ && -d /proc/$pid ]] || continue
        g=$(guest_of "$pid") || g=-
        echo "WAIT $pid $g $rest"
    done <$R/.reserve.wait
fi

for p in $(pgrep -x sleep); do   # our check.sh shells in slot_take's 10 s loop
    [[ $(tr '\0' ' ' <"/proc/$p/cmdline" 2>/dev/null) == "sleep 10 " ]] || continue
    pp=$(awk '{ print $4 }' "/proc/$p/stat" 2>/dev/null)
    g=$(guest_of "$pp") || continue
    [[ $(tr '\0' ' ' <"/proc/$pp/cmdline" 2>/dev/null) == *check.sh* ]] && echo "SLOTWAIT $g"
done

if [[ $MODE == full ]]; then
    if mountpoint -q $R && [[ -f $W/cmp-run.sh ]]; then
        tmp=$(mktemp -d)
        : >"$tmp/ledger"; : >"$tmp/waits"
        if [[ -f $R/.reserve ]]; then
            while read -r pid d m scope rest; do
                [[ $pid =~ ^[0-9]+$ && -d /proc/$pid ]] || continue
                echo "$pid $d $m $scope $rest" >>"$tmp/ledger"
                g=$(guest_of "$pid") || g=-
                echo "LEDGER $pid $d $m $g $rest"
            done <$R/.reserve
        fi
        if [[ -f $R/.reserve.wait ]]; then
            while read -r pid rest; do
                [[ $pid =~ ^[0-9]+$ && -d /proc/$pid ]] && echo "$pid $rest" >>"$tmp/waits"
            done <$R/.reserve.wait
        fi
        (
            # shellcheck source=/dev/null
            source <(sed -n '/^tree_anon()/,/^}/p; /^budget()/,/^}/p; /^after_line()/,/^}/p; /^ceiling()/,/^}/p' "$W/cmp-run.sh")
            RAM=$R LEDGER=$tmp/ledger WAITS=$tmp/waits
            if read -r bd bm < <(budget) && [[ -n ${bm:-} ]]; then
                echo "BUDGET $bd $bm"
                echo "ROOM $(after_line 0 "$bd" "$bm")"
            fi
            read -r cd cm < <(ceiling) && [[ -n ${cm:-} ]] && echo "CEIL $cd $cm"
        )
        # The SSD's room now and the most one job could ever get (scratch.sh's overflow,
        # img-speed F9): none with a cmp-run.sh from before --reserve-ssd.
        if grep -q -- '--reserve-ssd' "$W/cmp-run.sh"; then
            sr=$("$W/cmp-run.sh" --ssd-free 2>/dev/null) || sr=""
            sm=$(source <(sed -n '/^ssd_room()/,/^}/p' "$W/cmp-run.sh"); SSD=${CMP_SSD_DIR:-/bkoscratch}; ssd_room "" 2>/dev/null)
            [[ $sr =~ ^[0-9.]+$ && ${sm#* } =~ ^[0-9.]+$ ]] && echo "SSD $sr ${sm#* }"
        fi
        rm -rf "$tmp"
    else
        echo "NORAM"
    fi

    d=/tmp/bko-guest-slots-$RANGE n=0   # slots held by others
    for f in "$d"/slot.*; do
        [[ -e $f ]] || continue
        exec {fd}>>"$f"
        if flock -n "$fd"; then flock -u "$fd"; exec {fd}>&-; continue; fi
        exec {fd}>&-
        mine=""
        for l in /proc/[0-9]*/fd/*; do
            [[ $(readlink "$l" 2>/dev/null) == "$f" ]] || continue
            p=${l#/proc/}; p=${p%%/*}
            mine=$(guest_of "$p") && break
        done
        if [[ -n $mine ]]; then echo "SLOT_OURS $mine $f"; else n=$((n + 1)); fi
    done
    echo "SLOTS_OTHER $n"

    for pid in $(pgrep qemu-system); do   # PID PORT SLOTFILE(or -) OURGUEST(or -)
        port=$(tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null | grep -oE 'hostfwd=tcp:127\.0\.0\.1:[0-9]+' | head -n 1)
        port=${port##*:}
        s=$(tr '\0' '\n' <"/proc/$pid/environ" 2>/dev/null | sed -n 's/^BKO_GUEST_SLOT=//p' | head -n 1)
        g=$(guest_of "$pid") || g=-
        echo "QEMU $pid ${port:--} ${s:--} $g"
    done

    ss -Hltn 2>/dev/null | awk -v lo="$PLO" -v hi="$PHI" '
        { n = split($4, a, ":"); p = a[n] + 0; if (p >= lo && p <= hi) print "LISTEN " p }' | sort -u
fi
echo END
'''

# Per guest a RES line (GUEST EXIT PASS FAIL LIMIT SECONDS LOGDIR) and its FAIL lines.
COLLECT_SH = r'''
set -u
MARK=$1; shift
W=$HOME/backotter-work
for g; do
    L=$W/stictest1/$g/logs/$MARK o=$W/stictest1/$g/logs/$MARK/run.out
    [[ -f $o.start ]] || continue
    s=$(cat "$o.start") e=$(cat "$o.end" 2>/dev/null || echo -) x=$(cat "$o.exit" 2>/dev/null || echo -)
    p=$(grep -cE '^PASS ' "$o") f=$(grep -cE '^FAIL ' "$o") l=$(grep -cE '^LIMIT ' "$o")
    d=$(grep -oE '^(logs|\(wall [0-9]+ s; logs) \S+' "$o" | tail -n 1 | awk '{ print $NF }' | tr -d ')')
    if [[ -z $d ]]; then   # the newest entry under STC_LOGS made since the start
        d=$(find "$L" -mindepth 1 -maxdepth 1 -type d -newermt "@$((s - 2))" -printf '%T@ %p\n' |
            sort -n | tail -n 1 | cut -d' ' -f2)
    fi
    secs=-; [[ $e != - ]] && secs=$((e - s))
    echo "RES $g $x $p $f $l $secs ${d:--}"
    grep -E '^FAIL ' "$o" | sed "s/^/FAILLINE $g /"
done
echo END
'''

# What is our own only: dead ledger/line rows naming MARK (a row is a line
# starting with a PID plus its continuation lines), and, once none of our
# checks runs, /mnt/bko-ram, /dev/shm and /bkoscratch entries MARK-GUEST*.
CLEAN_SH = r'''
set -u
MARK=$1; shift
R=${BKO_RAM:-/mnt/bko-ram}
live=""
for g; do pgrep -f -- "$MARK-$g" >/dev/null && live+=" $g"; done
[[ -n $live ]] && echo "LIVE$live"
if [[ -f $R/.reserve ]] && exec 9>>$R/.reserve.lock && flock -w 120 9; then
    for f in $R/.reserve $R/.reserve.wait; do
        [[ -f $f ]] || continue
        new=$f.drive-$$
        awk -v mark="$MARK" -v gl="$*" -v out="$new" '
            BEGIN { n = split(gl, G, " ") }
            function ours(b,  i) {
                if (index(b, "/logs/" mark "/") || index(b, "/logs/" mark " ")) return 1
                for (i = 1; i <= n; i++) if (index(b, mark "-" G[i])) return 1
                return 0 }
            function flush() {
                if (blk == "") return
                if (pid != "" && ours(blk) && system("test -d /proc/" pid) != 0) { print "DROP " FILENAME " " pid; dropped++ }
                else printf "%s", blk > out
                blk = "" }
            /^[0-9]+ / { flush(); pid = $1 }
            { blk = blk $0 "\n" }
            END { flush(); close(out); exit dropped ? 0 : 1 }' "$f" && touch "$new" && cat "$new" >"$f"
        rm -f "$new"
    done
    exec 9>&-
elif [[ -f $R/.reserve ]]; then
    echo "NOLOCK"
fi
if [[ -z $live ]]; then
    for base in $R /dev/shm /bkoscratch; do
        for d in "$base/$MARK-"*; do
            [[ -e $d ]] || continue
            n=${d##*/}; n=${n#"$MARK-"} ok=""
            for g; do case $n in "$g" | "$g"[-._]*) ok=1 ;; esac; done
            [[ -n $ok ]] || continue
            if grep -qE " $d(/| )" /proc/mounts; then echo "MOUNTED $d"; continue; fi
            rm -rf --one-file-system -- "$d" 2>/dev/null || sudo -n rm -rf --one-file-system -- "$d" 2>/dev/null
            if [[ -e $d ]]; then echo "KEPT $d"; else echo "REMOVED $d"; fi
        done
    done
fi
echo END
'''


def probe(host, bin_dir, wt, hist, guests):
    rc, out, err = run_script(host, PROBE_SH, bin_dir, wt, hist, *guests, t=120)
    if rc != 0 or "END" not in out:
        return None
    return arch_only(host, parse_probe(out))


def arch_only(host, p):
    """Probe P of host with the images of guests of another architecture left out (the host
    table's arch; a guest's by its name, hosts.guest_arch): such a guest is never started there,
    as a guest without its image isn't (has_vm)."""
    if p is not None and p.get("vms") is not None:
        a = HOSTS_TABLE.host_arch(host)
        p["vms"] = {g for g in p["vms"] if HOSTS_TABLE.guest_arch(g) == a}
    return p


def no_arch_host(guests, hosts):
    """{guest: why} of the guests no host of hosts has the architecture of."""
    have = {HOSTS_TABLE.host_arch(h) for h in hosts}
    return {g: f"an {HOSTS_TABLE.guest_arch(g)} guest, and no {HOSTS_TABLE.guest_arch(g)} host in --hosts "
               f"({', '.join(hosts)}: hosts.json's arch)"
            for g in guests if HOSTS_TABLE.guest_arch(g) not in have}


def parse_probe(out):
    """PROBE_SH's output -> dict(have, vms, md5, nowt, busywt, hist); vms None when it
    named no images (VMS missing: not known, not checked)."""
    p = dict(have=set(), vms=None, md5={}, nowt=False, busywt=False, hist=[])
    for line in out.splitlines():
        f = line.split()
        if not f:
            continue
        if f[0] == "BIN":
            p["have"].add(f[1])
        elif f[0] == "VMS":
            p["vms"] = p["vms"] or set()
        elif f[0] == "VM" and len(f) == 2 and p["vms"] is not None:
            p["vms"].add(f[1])
        elif f[0] == "MD5" and len(f) >= 3:
            p["md5"][" ".join(f[2:])] = f[1]
        elif f[0] == "NOWT":
            p["nowt"] = True
        elif f[0] == "BUSYWT":
            p["busywt"] = True
        elif f[0] == "HIST" and len(f) == 6:
            num = lambda x: int(x) if x.lstrip("-").isdigit() else None
            p["hist"].append((f[1], f[2], num(f[3]), num(f[4]), num(f[5])))
    return p


def local_md5(guests):
    md5 = {}
    for g in guests:
        for dp, dns, fns in os.walk(os.path.join(HERE, g)):
            dns[:] = [d for d in dns if d != "__pycache__"]
            for fn in fns:
                if fn.endswith(".pyc") or fn == ".DS_Store":
                    continue
                p = os.path.join(dp, fn)
                with open(p, "rb") as f:
                    md5[os.path.relpath(p, HERE)] = hashlib.md5(f.read()).hexdigest()
    return md5


def copy_differs(local, remote, guests):
    """Guests whose files on the host differ from this checkout's."""
    out = {}
    for g in guests:
        keys = {k for k in local if k.startswith(g + "/")} | {k for k in remote if k.startswith(g + "/")}
        n = sum(1 for k in keys if local.get(k) != remote.get(k))
        if n:
            out[g] = n
    return out


def status(host, full, mark, guests):
    h = HOSTS[host]
    rc, out, err = run_script(host, STATUS_SH, "full" if full else "cheap", mark, h["slot_range"],
                              h["ports"][0], h["ports"][1], *guests)
    if rc != 0 or "END" not in out:
        return None
    s = dict(full=full, temp=None, nvme=[], budget=None, room=None, ceil=None, ssd=None, noram=False, ledger=[],
             waits=[], slots_other=0, slots_ours=[], qemu=[], listen=set(), jobs={}, slotwait=[])
    for line in out.splitlines():
        f = line.split()
        if not f:
            continue
        k = f[0]
        try:
            if k == "TEMP":   # the hottest CPU sensor
                s["temp"] = max(int(f[1]) / 1000, s["temp"] if s["temp"] is not None else -1e9)
            elif k == "NVME":
                s["nvme"].append(int(f[1]) / 1000)
            elif k == "BUDGET":
                s["budget"] = (float(f[1]), float(f[2]))
            elif k == "ROOM":
                s["room"] = (float(f[1]), float(f[2]), int(f[3]), int(f[4]))
            elif k == "CEIL":
                s["ceil"] = (float(f[1]), float(f[2]))
            elif k == "SSD":   # (room now, most): the SSD's, for a check that can overflow there
                s["ssd"] = (float(f[1]), float(f[2]))
            elif k == "NORAM":
                s["noram"] = True
            elif k == "LEDGER":
                s["ledger"].append(dict(pid=f[1], d=float(f[2]), m=float(f[3]), g=f[4], what=" ".join(f[5:])))
            elif k == "WAIT":
                s["waits"].append(dict(pid=f[1], g=f[2], what=" ".join(f[3:])))
            elif k == "SLOTWAIT":
                s["slotwait"].append(f[1])
            elif k == "SLOTS_OTHER":
                s["slots_other"] = int(f[1])
            elif k == "SLOT_OURS":
                s["slots_ours"].append((f[1], f[2]))
            elif k == "QEMU":
                s["qemu"].append(dict(pid=f[1], port=f[2], slot=f[3], g=f[4]))
            elif k == "LISTEN":
                s["listen"].add(int(f[1]))
            elif k == "JOB":
                num = lambda x: int(x) if x.isdigit() else None
                s["jobs"][f[1]] = dict(start=num(f[2]), exit=num(f[3]), end=num(f[4]),
                                       ports=[int(p) for p in f[5].split(",") if p.isdigit()],
                                       alive=f[6] != "0")
        except (IndexError, ValueError):
            continue
    if s["ceil"] and s.get("ssd"):   # the ceiling's third figure: the SSD's most (ssd_most)
        s["ceil"] = s["ceil"] + (s["ssd"][1],)
    return s


def hot_limit(a, snap):
    """--hot-c, or the lower heat limit of cmp-run.sh's waiting line (after_line's)."""
    r = snap["room"]
    return min(a.hot_c, r[3]) if r and r[3] > 0 else a.hot_c


def other_qemu(snap, host):
    """Other sessions' slotless QEMU on the host's slot range (slot_others)."""
    lo, hi = (int(x) for x in HOSTS[host]["slot_range"].split("-"))
    return sum(1 for q in snap["qemu"] if q["g"] == "-" and q["slot"] == "-" and q["port"].isdigit()
               and lo <= int(q["port"]) <= hi)


# --- the driver ----------------------------------------------------------------------

class Driver:
    def __init__(self, a, guests, spec, est, probes, wt):
        self.a, self.guests, self.spec, self.est, self.probes, self.wt = a, guests, spec, est, probes, wt
        self.hosts = a.hosts
        self.statef = os.path.join(a.out, "state.json")
        self.logf = open(os.path.join(a.out, "driver.log"), "a", buffering=1)
        if os.path.exists(self.statef):
            with open(self.statef) as f:
                self.state = json.load(f)
            if self.state.get("mark", a.logs_mark) != a.logs_mark:   # its jobs aren't this mark's
                raise SystemExit(f"drive.py: {self.statef} is mark {self.state['mark']}'s, not {a.logs_mark}'s:"
                                 " give this mark an --out of its own")
        else:
            self.state = dict(jobs={}, checks=0, temp_max={}, temp_pauses=0, started=time.time())
        self.state["mark"] = a.logs_mark
        for g in [g for g in self.state["jobs"] if g not in guests]:   # an earlier run's, with other guests
            del self.state["jobs"][g]
        self.state["too_big"] = {}     # this run's hosts' ceilings decide it again
        self.state["novm"] = {}        # and their images
        self.ceils = {}                # {host: cmp-run.sh's ceiling}, from the full status reads
        self.seen = set()   # hosts read at least once: nothing starts before all are (no run twice)
        self.stopped = False                        # --stop-file there (reread every poll)
        self.skipped = set()                        # --skip-file's guests (reread every poll)
        self.hold = {}                              # --hold-file's {host: why} (reread every poll)
        self.unread = {}                            # {host: when its status reads began failing, in a row}
        self.read_files()

    def all_seen(self):
        """Every host read at least once, but those --hold-file names: a held host (Test2's host
        rule holds one that stopped answering) starts nothing anyway, and the others mustn't
        wait for it to answer."""
        return self.seen >= set(self.hosts) - set(self.hold)

    def read_files(self):
        a = self.a
        was, self.stopped = self.stopped, stop_set(getattr(a, "stop_file", None))
        if self.stopped and not was:
            self.log("STOP FILE", a.stop_file, "is there: starting nothing more")
        elif was and not self.stopped:
            self.log("stop file gone: starting again")
        skip = skip_read(getattr(a, "skip_file", None)) & set(self.guests)
        if skip - self.skipped:
            self.log("SKIP FILE names", " ".join(sorted(skip - self.skipped)), "- never started")
        self.skipped |= skip   # once skipped, skipped for the round
        hold = hold_read(getattr(a, "hold_file", None))
        for h in sorted(set(hold) - set(self.hold)):
            self.log("HOLD FILE names", h, "-", hold[h], "- nothing new starts there")
        for h in sorted(set(self.hold) - set(hold)):
            self.log("hold file: ", h, "no longer held")
        self.hold = hold

    def write_row(self, host, g, lost=False):
        """The guest's ledger row, on its host (best effort: a failure changes nothing else)."""
        j = self.jobs()[g]
        if j.get("row"):
            return
        cmd = writer_cmd(self.a, self.wt, g, self.spec[g].load, j.get("ledger_wait", 0) + j.get("slot_wait", 0),
                         lost=lost)
        rc, out, err = ssh(host, cmd, t=90)
        last = (out.strip().splitlines() or [""])[-1]
        if rc == 0 and out.strip() == "NOTOOL":
            if not self.state.setdefault("notool", {}).get(host):
                self.state["notool"][host] = True
                self.log("WARNING: no t2-host on", host, "- no ledger rows written there")
            j["row"] = "none"
        elif rc == 0 and re.fullmatch(r"[a-z0-9-]+-\d{8}T\d{6}Z-[0-9a-f]{8}", last):
            j["row"] = last
            self.log("ROW", g, "on", host, last + (" (lost)" if lost else ""))
        else:
            j["row_fail"] = j.get("row_fail", 0) + 1
            self.log("ROW FAILED", g, "on", host, "rc", rc, (out + err).strip().replace("\n", " | ")[:300])
            if j["row_fail"] >= 3:
                j["row"] = "failed"

    def log(self, *x):
        line = time.strftime("%H:%M:%S ") + " ".join(str(y) for y in x)
        self.logf.write(line + "\n")
        print(line, flush=True)

    def save(self):
        with open(self.statef + ".new", "w") as f:
            json.dump(self.state, f, indent=1)
        os.replace(self.statef + ".new", self.statef)

    def jobs(self):
        return self.state["jobs"]

    def remaining(self):
        return [g for g in self.guests if g not in self.jobs() and g not in self.skipped
                and g not in self.state["too_big"] and g not in self.state["novm"]]

    def mark_novm(self):
        """The guests not started yet that no host with their binaries has the image of
        never start (vm_boot would fail on every host, or a guest left for a host that
        lacks it would be waited for for ever)."""
        nv = no_vm(self.remaining(), self.spec, {h: self.probes.get(h) for h in self.hosts})
        for g, hs in nv.items():
            self.state["novm"][g] = {"hosts": hs}
            self.log("NOVM", g, f"- no image ~/backotter-work/vms/{g}/*.qcow2 on any host with its binaries,"
                     " never started:", ", ".join(hs))
        if nv:
            self.save()

    def mark_too_big(self):
        """Once every host's ceiling is known: the guests not started yet whose --reserve is
        over the ceiling of every host that could run them (their binaries and image there)
        never start (cmp-run.sh would refuse them anywhere, or a guest left for a host it
        fits on would be waited for for ever)."""
        if not set(self.hosts) <= set(self.ceils):
            return
        tb = {}
        for g in self.remaining():
            able = able_hosts(g, self.spec[g], self.hosts, self.probes)
            if able:   # (none: mark_novm's, or main()'s)
                tb.update(too_big([g], self.spec, {h: self.ceils[h] for h in able}))
        for g, cs in tb.items():
            s = self.spec[g]
            self.state["too_big"][g] = {"needs": [s.d, s.m], "ceilings": {h: list(c) for h, c in cs.items()}}
            self.log("TOO BIG", g, "- over the ceiling of every host, never started:", too_big_words(s, cs))
        if tb:
            self.save()

    def running(self, host=None):
        return [g for g, j in self.jobs().items()
                if j.get("exit") is None and (host is None or j["host"] == host)]

    def new_job(self, host, ports, launched, **kw):
        return dict(host=host, ports=ports, launched=launched, exit=None, seen_ledger=0,
                    ledger_wait=0, slot_wait=0, slotfiles=[], **kw)

    def ports(self, host, g, snap):
        lo, hi = HOSTS[host]["ports"]
        mine = [j for j in self.jobs().values() if j["host"] == host]
        busy = {p for j in mine if j.get("exit") is None for p in j["ports"]}
        used = {p for j in mine for p in j["ports"]}
        return ports_for(self.spec[g].n, lo, hi, busy, snap["listen"], used)

    def launch(self, host, g, ports):
        s, a = self.spec[g], self.a
        L = f'"$HOME"/backotter-work/stictest1/{g}/logs/{a.logs_mark}'
        cmd = launch_cmd(a, self.wt, g, s, ports)
        rc, _, err = ssh(host, cmd, t=60)
        if rc == 3:
            self.jobs()[g] = self.new_job(host, ports, time.time(), adopted=True)
            self.log("launch:", g, "already has a start file on", host, "- adopting it, not starting it again")
            return True
        if rc != 0:
            # Did it start?  The start file says so; with the host unreachable it
            # stays unconfirmed, on this host only, until a status says either way.
            time.sleep(5)
            rc2, out, _ = ssh(host, f'cat {L}/run.out.start 2>/dev/null || echo NONE', t=60)
            if rc2 == 0 and out.strip() == "NONE":
                self.log("LAUNCH FAILED", host, g, "rc", rc, err.strip()[:200], "- will retry")
                return False
            if rc2 != 0:
                self.jobs()[g] = self.new_job(host, ports, time.time(), unconfirmed=True)
                self.log("launch of", g, "on", host, "unconfirmed (ssh rc", rc, rc2, ") - waiting for its status")
                return True
            self.log("launch ssh rc", rc, "but", g, "started on", host)
        self.jobs()[g] = self.new_job(host, ports, time.time())
        self.log("START", g, "on", host, "port", ports[0], "bin", s.os, "reserve", s.d, s.m, "x", s.n,
                 "est", self.est[g])
        return True

    def busy_until(self, host, now):
        t = sum(max(self.est[g] - (now - self.jobs()[g]["launched"]), 30) * self.spec[g].load
                for g in self.running(host))
        return t / slots_of(self.a.slots, host)

    def able(self, g):
        """The hosts of the run that could run g: its binaries and image there, its --reserve
        within the host's ceiling (one not read yet: not checked)."""
        s = self.spec[g]
        return [h for h in self.hosts if has_bins(s, self.probes[h]["have"]) and has_vm(g, self.probes[h].get("vms"))
                and not over_ceiling(s, self.ceils.get(h))]

    def take_status(self, host, now, dt):
        a, spec = self.a, self.spec
        load = sum(spec[g].load for g in self.running(host))
        full = bool(self.remaining()) and load < slots_of(a.slots, host)
        snap = status(host, full, a.logs_mark, self.guests)
        if snap is not None and not full and self.remaining() and any(
                (snap["jobs"].get(g) or {}).get("exit") is not None for g in self.running(host)):
            full = True   # a place just freed: read the room now, not a check later
            snap = status(host, True, a.logs_mark, self.guests)
        if snap is None:
            self.log("status FAILED for", host)
            return None
        if snap["temp"] is not None:
            tm = self.state["temp_max"]
            tm[host] = max(tm.get(host, 0), snap["temp"])
        for g, jj in snap["jobs"].items():
            j = self.jobs().get(g)
            if j is None:   # started by an earlier driver that died before saving it
                self.jobs()[g] = self.new_job(host, jj["ports"], jj["start"] or now, adopted=True)
                self.log("ADOPT", g, "on", host, "(start file from",
                         time.strftime("%H:%M:%S", time.localtime(jj["start"] or now)) + ", ports", jj["ports"], ")")
            elif j["host"] != host:
                if not j.get("dup_warned"):
                    j["dup_warned"] = True
                    self.log("WARNING", g, "has a start file on", host, "too; following its run on", j["host"])
            elif jj["ports"] and j["ports"] != jj["ports"]:   # the run's own ports (an adopted one's)
                j["ports"] = jj["ports"]
        for g in list(self.jobs()):
            j = self.jobs()[g]
            if j["host"] != host or j.get("exit") is not None:
                continue
            jj = snap["jobs"].get(g)
            if j.get("unconfirmed"):
                if jj is None:
                    del self.jobs()[g]
                    self.log("launch of", g, "on", host, "never happened (no start file); queued again")
                    continue
                j.pop("unconfirmed")
                self.log("START", g, "on", host, "confirmed")
            if jj and jj["exit"] is not None:
                start = jj["start"] or j["launched"]
                j.update(exit=jj["exit"], start=start, end=jj["end"])
                self.log("DONE", g, "on", host, "exit", jj["exit"], "secs", (jj["end"] or start) - start,
                         "est", self.est[g])
                self.save()
                self.write_row(host, g)   # now, not only at the end: a driver that dies keeps it
                continue
            # No exit file and no process of it (or no start file) twice running:
            # the host rebooted or it was killed.  Lost, so the round can end.
            if jj is None or not jj["alive"]:
                j["gone"] = j.get("gone", 0) + 1
                if j["gone"] >= 2:
                    j.update(exit="lost", start=(jj and jj["start"]) or j["launched"], end=None)
                    self.log("LOST", g, "on", host, "- no exit file and nothing of it runs" if jj else "- no start file")
                    self.save()
                    self.write_row(host, g, lost=True)
                    continue
            else:
                j["gone"] = 0
            if any(w["g"] == g for w in snap["waits"]):
                j["ledger_wait"] += dt
            if g in snap["slotwait"]:
                j["slot_wait"] += dt
            if full:
                j["seen_ledger"] = max(j["seen_ledger"], sum(1 for r in snap["ledger"] if r["g"] == g))
                for q in snap["qemu"]:
                    if q["g"] == g and q["slot"] != "-" and q["slot"] not in j["slotfiles"]:
                        j["slotfiles"].append(q["slot"])
                        ok = q["slot"].startswith(f"/tmp/bko-guest-slots-{HOSTS[host]['slot_range']}/")
                        self.log("SLOT", g, "on", host, "QEMU port", q["port"], "holds", q["slot"],
                                 "OK" if ok else "WRONG RANGE")
        waits = [w["g"] for w in snap["waits"] if w["g"] != "-"]
        other = [w["what"][:50] for w in snap["waits"] if w["g"] == "-"]
        self.log(f"{host}: T={snap['temp']} nvme={snap['nvme']} run={self.running(host)}"
                 + (f" budget={snap['budget']} room={snap['room'] and snap['room'][:2]}"
                    f" slots_other={snap['slots_other']}+{other_qemu(snap, host)}" if full else "")
                 + (f" waits_ours={waits}" if waits else "") + (f" waits_other={other}" if other else "")
                 + (f" slotwait={snap['slotwait']}" if snap["slotwait"] else ""))
        return snap

    def give_up_unread(self, now):
        """The running checks of a host no status read has reached for --lost-after seconds, or,
        once --stop-file is there, for LOST_HELD_S of a host --hold-file names (Test2's host rule
        held it: the run is stopping): LOST, host lost, so the round ends (a LOST needs a status
        read, and a host that never comes back gives none: the round waited for ever).  Their rows
        are written by collect() (the host may still not answer)."""
        after = float(getattr(self.a, "lost_after", None) or LOST_AFTER_S)
        for host, t in sorted(self.unread.items()):
            run, gone = self.running(host), now - t
            if not run or not (gone >= after or (self.stopped and host in self.hold and gone >= LOST_HELD_S)):
                continue
            why = (f"host lost: no status from {host} for {gone / 60:.0f} min"
                   + (f" (held: {self.hold[host]}; the stop file is there)" if gone < after else ""))
            for g in run:
                j = self.jobs()[g]
                j.update(exit="lost", start=j.get("start") or j["launched"], end=None, host_lost=why)
                j.pop("unconfirmed", None)
                self.log("LOST", g, "on", host, "-", why)
            self.save()

    def start_some(self, snaps, now):
        a, spec = self.a, self.spec
        if self.stopped:   # --stop-file: nothing new starts
            return
        tried = set()
        progress = True
        ranks = {h: host_rank(h) for h in self.hosts}
        while progress and self.remaining():
            progress = False
            for host in sorted(snaps, key=lambda h: (self.busy_until(h, now), h)):
                snap = snaps[host]
                if host in tried or not snap["full"]:
                    continue
                hold, lim = None, hot_limit(a, snap)
                if snap["temp"] is not None and snap["temp"] > lim:
                    hold = f"TEMP PAUSE: Tctl {snap['temp']} C over {lim:g}"
                elif any(t >= NVME_C for t in snap["nvme"]):
                    hold = f"NVME PAUSE: {snap['nvme']} C"
                elif snap["room"] is None:
                    hold = "no room figures (no RAM disk or cmp-run.sh?): starting nothing"
                elif host in self.hold:
                    hold = f"HOLD: {self.hold[host]}: starting nothing new here"
                held = self.state.setdefault("held", {})
                if hold:
                    if held.get(host) != hold.split(":")[0]:
                        held[host] = hold.split(":")[0]
                        self.state["temp_pauses"] += hold.startswith("TEMP")
                        self.log(host, hold)
                    tried.add(host)
                    continue
                if held.pop(host, None):
                    self.log(host, "pause over")
                run = self.running(host)
                free_cap = slots_of(a.slots, host) - sum(spec[g].load for g in run)
                free_slots = (guest_slots(host) - snap["slots_other"] - other_qemu(snap, host)
                              - sum(spec[g].slots for g in run))
                # less what our checks will still reserve: the memory is for D + M, and a check
                # that can take the SSD (scratch.sh) takes it where room_after says it would
                pend = []
                for g in run:
                    k = spec[g].n - self.jobs()[g]["seen_ledger"]
                    if k > 0:
                        s = spec[g]
                        pend.append(Spec(s.os, s.d, s.m, k, s.slots > 0, s.overflow))
                room_d, room_m, room_s = room_after(
                    (snap["room"][0], snap["room"][1], snap["ssd"][0] if snap.get("ssd") else 0.0), pend, snap["ceil"])
                cands = prefer(order(self.remaining(), spec, self.est, a.first), host, self.able, ranks, a.first)
                g, ports, why = pick(cands, spec, self.probes[host]["have"], free_cap, free_slots,
                                     (room_d, room_m, room_s), snap["ceil"], lambda g: self.ports(host, g, snap),
                                     vms=self.probes[host].get("vms"))
                if g is None:
                    if free_cap > 0:
                        key = str((free_cap, free_slots, round(room_d, 1), round(room_m, 1), why[:6]))
                        if self.state.setdefault("lastwhy", {}).get(host) != key:
                            self.state["lastwhy"][host] = key
                            self.log(host, "free", free_cap, "slots", free_slots, "room", round(room_d, 1),
                                     round(room_m, 1), "- nothing fits:", " ".join(why[:12]))
                    tried.add(host)
                    continue
                if self.launch(host, g, ports):
                    progress = True
                    snap["listen"] |= set(ports)
                else:
                    tried.add(host)

    def loop(self):
        a = self.a
        self.log("driver start: round", a.round, "mark", a.logs_mark, "hosts", ",".join(self.hosts),
                 "guests", len(self.guests), "checks from", self.wt)
        last = time.time()
        while True:
            self.state["checks"] += 1
            now = time.time()
            dt, last = now - last, now
            self.read_files()
            snaps = {}
            for host in self.hosts:
                snap = self.take_status(host, now, dt)
                if snap is not None:
                    snaps[host] = snap
                    self.seen.add(host)
                    self.unread.pop(host, None)
                    if snap["ceil"]:
                        self.ceils[host] = snap["ceil"]
                else:
                    self.unread.setdefault(host, now)
            self.give_up_unread(time.time())
            self.mark_novm()
            self.mark_too_big()
            self.save()
            if not self.remaining() and not self.running():
                break
            if self.stopped and not self.running() and self.all_seen():
                self.log("stop file: ending the round;", len(self.remaining()), "guests not started:",
                         " ".join(self.remaining()))
                break
            if self.all_seen():
                self.start_some(snaps, now)
            for g, j in self.jobs().items():
                if j.get("exit") is None and not j.get("alerted") and \
                        time.time() - j["launched"] > max(2.5 * self.est[g], 1800):
                    j["alerted"] = True
                    self.log("ALERT", g, "running", int(time.time() - j["launched"]), "s on", j["host"],
                             "(estimate", self.est[g], ")")
            self.save()
            time.sleep(a.poll)
        self.state["finished"] = time.time()
        self.save()

    def collect(self):
        a = self.a
        res, fails = [], []
        for host in self.hosts:
            mine = sorted(g for g, j in self.jobs().items() if j["host"] == host)
            if not mine:
                continue
            for g in mine:   # rows still missing (a driver that died between exit and row, say)
                j = self.jobs()[g]
                if not j.get("row") and j.get("exit") is not None:
                    self.write_row(host, g, lost=j["exit"] == "lost")
            self.save()
            rc, out, err = run_script(host, COLLECT_SH, a.logs_mark, *mine, t=180)
            if rc != 0 or "END" not in out:
                self.log("collect FAILED on", host, err.strip()[:200])
            for line in out.splitlines():
                f = line.split()
                if f[:1] == ["RES"] and len(f) == 8:
                    res.append([f[1], host] + f[2:])
                elif f[:1] == ["FAILLINE"]:
                    fails.append(f"{host} {' '.join(f[1:])}")
        res.sort()
        with open(os.path.join(a.out, "results.tsv"), "w") as f:
            f.write("guest\thost\texit\tpass\tfail\tlimit\tseconds\tlogdir\n")
            for r in res:
                f.write("\t".join(r) + "\n")
        with open(os.path.join(a.out, "fails.txt"), "w") as f:
            f.write("".join(l + "\n" for l in fails))
        return res

    def summary(self, res):
        a = self.a
        bad = [r[0] for r in res if r[2] != "0" or r[4] != "0"]
        big = self.state.get("too_big") or {}
        nv = self.state.get("novm") or {}
        held = [g for g in self.guests if g not in self.jobs() and g not in big and g not in nv]   # never started: skip or stop file
        missing = [g for g in self.guests if g not in {r[0] for r in res} and g not in held and g not in big
                   and g not in nv]
        lines = [f"SticTest1 round {a.round}, mark {a.logs_mark}: {len(res)} guests ran, "
                 f"{len(res) - len(bad)} pass" + (f", {len(bad)} fail: {' '.join(bad)}" if bad else "")
                 + (f"; no result for {' '.join(missing)}" if missing else "")
                 + (f"; not started (skip or stop file): {' '.join(held)}" if held else "")
                 + (f"; too big for every host, not started: " + ", ".join(
                     f"{g} ({too_big_words(self.spec[g], big[g]['ceilings'])})" for g in sorted(big)) if big else "")
                 + (f"; no image on any host with its binaries, not started: " + ", ".join(
                     f"{g} (not on {', '.join(nv[g]['hosts'])})" for g in sorted(nv)) if nv else "")]
        for host in self.hosts:
            js = {g: j for g, j in self.jobs().items() if j["host"] == host and j.get("end")}
            if not js:
                lines.append(f"  {host}: nothing ran")
                continue
            t0 = min(j.get("start", j["launched"]) for j in js.values())
            t1 = max(j["end"] for j in js.values())
            gs = sum((j["end"] - j.get("start", j["launched"])) * self.spec[g].load for g, j in js.items())
            waits = sum(j["ledger_wait"] + j["slot_wait"] for j in js.values())
            lines.append(f"  {host}: {len(js)} guests, busy {time.strftime('%H:%M:%S', time.localtime(t0))}-"
                         f"{time.strftime('%H:%M:%S', time.localtime(t1))} ({int(t1 - t0)} s), "
                         f"{int(gs)} VM-seconds ({gs / max(t1 - t0, 1):.2f} at once), waits {int(waits)} s, "
                         f"Tctl max {self.state['temp_max'].get(host, '?')}")
        lines.append(f"  slowest against its estimate: " + ", ".join(
            f"{r[0]} {r[6]}/{self.est[r[0]]} s" for r in sorted(
                (r for r in res if r[6].isdigit()), key=lambda r: -int(r[6]) / max(self.est[r[0]], 1))[:3]))
        lines.append(f"  results: {os.path.join(a.out, 'results.tsv')}; FAIL lines: {os.path.join(a.out, 'fails.txt')}")
        for l in lines:
            self.log(l)
        # NOVM is a provisioning fault (no host of the round has the image), not a fixed
        # property of a host as TOO BIG is: it fails the round, unnamed among the missing.
        return not bad and not missing and not nv

    def cleanup(self):
        for host in self.hosts:
            rc, out, err = run_script(host, CLEAN_SH, self.a.logs_mark, *self.guests, t=180)
            got = [l for l in out.splitlines() if l and l != "END"]
            self.log(f"cleanup on {host}:", "; ".join(got) if got else "nothing of ours left",
                     "" if rc == 0 and "END" in out else f"(rc {rc} {err.strip()[:200]})")


# --- --private-copy ------------------------------------------------------------------

def private_copy(hosts, probes, dry):
    rel = os.path.relpath(HERE, REPO)
    st = subprocess.run(["git", "-C", REPO, "status", "--porcelain", "--", rel], capture_output=True, text=True)
    if st.returncode != 0:
        raise SystemExit(f"drive.py: git status failed: {st.stderr.strip()}")
    refuse = []
    if st.stdout.strip():
        refuse.append(f"{rel} has uncommitted changes:\n{st.stdout.rstrip()}")
    busy = [h for h in hosts if probes[h]["busywt"]]
    if busy:
        refuse.append(f"a check runs from ~/{WT_PRIVATE} on {', '.join(busy)}")
    if refuse:
        msg = "--private-copy: " + "; ".join(refuse)
        if not dry:
            raise SystemExit("drive.py: " + msg)
        print("it would refuse " + msg)
        return
    head = subprocess.run(["git", "-C", REPO, "rev-parse", "--short", "HEAD"], capture_output=True, text=True).stdout.strip()
    full = subprocess.run(["git", "-C", REPO, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    if dry:
        print(f"--private-copy: would copy {rel} at {head} to ~/{WT_PRIVATE} on {', '.join(hosts)}")
        return
    with tempfile.TemporaryDirectory(prefix="st1-copy-") as tmp:
        arch = subprocess.Popen(["git", "-C", REPO, "archive", "HEAD", rel], stdout=subprocess.PIPE)
        subprocess.run(["tar", "-x", "-C", tmp], stdin=arch.stdout, check=True)
        if arch.wait() != 0:
            raise SystemExit("drive.py: git archive failed")
        for h in hosts:
            # The copy's commit, for the ledger rows (a test1 row counts only when
            # it equals the synced tree's stamp): gone while the tree changes, so
            # that a copy cut short never names the commit of the one before.
            rc, _, err = ssh(h, f"mkdir -p {rq(WT_PRIVATE)} && rm -f {rq(ST1_WT_COMMIT)}")
            r = subprocess.run(["rsync", "-rlp", "--checksum", "--delete", "--exclude", "__pycache__",
                                "--exclude", "*.pyc", "--exclude", ".DS_Store",
                                os.path.join(tmp, rel) + "/", f"{HOSTS[h]['ssh']}:{WT_PRIVATE}/"])
            if rc != 0 or r.returncode != 0:
                raise SystemExit(f"drive.py: --private-copy to {h} failed {err.strip()}")
            if re.fullmatch(r"[0-9a-f]{40}", full):
                rc, _, err = ssh(h, f"printf '%s\\n' {full} >{rq(ST1_WT_COMMIT)}")
                if rc != 0:
                    raise SystemExit(f"drive.py: --private-copy to {h}: can't write ~/{ST1_WT_COMMIT} "
                                     f"(rc {rc}) {err.strip()}")
            print(f"--private-copy: {rel} at {head} -> {h}:~/{WT_PRIVATE}")


# --- --dry-run -------------------------------------------------------------------------

def fmt_t(s):
    s = int(s)
    return f"{s // 3600}:{s // 60 % 60:02d}:{s % 60:02d}" if s >= 3600 else f"{s // 60}:{s % 60:02d}"


def dry_run(a, guests, spec, est, src, probes, wt, unrunnable):
    hosts_v, hosts_now, marked = {}, {}, {}
    for h in a.hosts:
        snap = status(h, True, a.logs_mark, guests)
        p = probes[h]
        if snap is None:
            print(f"{h}: status FAILED")
            continue
        for g, jj in snap["jobs"].items():
            marked[g] = (h, jj)
        oq = other_qemu(snap, h)
        ours_ledger = [r for r in snap["ledger"] if r["g"] != "-"]
        oses = sorted({k.split("/")[0] for k in p["have"]})
        lim = hot_limit(a, snap)
        print(f"{h}: Tctl {snap['temp']} C (limit {lim:g}{', OVER: it would wait' if (snap['temp'] or 0) > lim else ''}), "
              f"NVMe {'/'.join(str(x) for x in snap['nvme'])} C")
        if snap["noram"]:
            print(f"  no /mnt/bko-ram or ~/backotter-work/cmp-run.sh: no room figures, it would start nothing")
        else:
            print(f"  cmp-run.sh budget {snap['budget']} GiB disk/mem, room after the line {snap['room'] and snap['room'][:2]}"
                  f" ({snap['room'][2] if snap['room'] else '?'} waiting), ceiling {snap['ceil']}; "
                  f"ledger rows {len(snap['ledger'])} ({len(ours_ledger)} ours)")
        print(f"  guest slots on {HOSTS[h]['slot_range']}: {snap['slots_other']} held by others, {oq} slotless QEMU of "
              f"others, {guest_slots(h) - snap['slots_other'] - oq} free of {guest_slots(h)}; checks of ours at once "
              f"{slots_of(a.slots, h)}; ports {HOSTS[h]['ports'][0]}-"
              f"{HOSTS[h]['ports'][1]}: {len(snap['listen'])} listening")
        print(f"  binaries in {a.bin}: {' '.join(oses) or 'NONE'}")
        if p.get("vms") is not None:
            lack = [g for g in guests if g not in p["vms"]]
            print(f"  guest images in ~/backotter-work/vms: {len(guests) - len(lack)} of {len(guests)}"
                  + (f"; none of {', '.join(lack)}" if lack else ""))
        if p["nowt"]:
            print(f"  checks: {disp(wt)} is missing" + (" (--private-copy would make it)" if a.private_copy else ""))
        else:
            diff = copy_differs(local_md5(guests), p["md5"], guests)
            print(f"  checks in {disp(wt)}: " + ("same as this checkout for every guest" if not diff else
                  "DIFFER from this checkout for " + ", ".join(f"{g} ({n} files)" for g, n in sorted(diff.items()))
                  + (" (--private-copy would replace them)" if a.private_copy else "")))
        # An idle host's room is its ceiling, the memory for D + M as pick() takes it (cmp-run.sh's
        # --free: within the ceiling's DISK + MEM).
        ceil_room = (snap["ceil"][0], snap["ceil"][0] + snap["ceil"][1]) if snap["ceil"] else None
        hosts_v[h] = dict(have=p["have"], slots_free=guest_slots(h), room=ceil_room, ceil=snap["ceil"], vms=p.get("vms"))
        hosts_now[h] = dict(have=p["have"], vms=p.get("vms"), slots_free=guest_slots(h) - snap["slots_other"] - oq,
                            room=(tuple(snap["room"][:2]) + ((snap["ssd"][0],) if snap.get("ssd") else ())
                                  if snap["room"] else (0, 0)), ceil=snap["ceil"],
                            hot=(snap["temp"] or 0) > lim or any(t >= NVME_C for t in snap["nvme"]))
    if a.private_copy:
        private_copy(a.hosts, probes, True)
    counts = {}
    for g in guests:
        k = "README" if src[g] == "README" else "default" if src[g] == "default" else "history"
        counts[k] = counts.get(k, 0) + 1
    print(f"estimates: " + ", ".join(f"{n} from {k}" for k, n in sorted(counts.items())))
    nv = no_vm([g for g in guests if g not in unrunnable], spec, {h: probes.get(h) for h in a.hosts})
    todo = [g for g in guests if g not in marked and g not in unrunnable and g not in nv]
    if marked:
        print(f"already started under {a.logs_mark} (adopted, not run again): " + ", ".join(
            f"{g}@{h}{'' if jj['exit'] is None else ' exit ' + str(jj['exit'])}" for g, (h, jj) in sorted(marked.items())))
    rows, left = simulate(todo, spec, est, hosts_v, a.slots, a.first)
    print(f"plan for {len(todo)} guests, {slots_words(a.slots, list(hosts_v))} at once per host, on idle hosts"
          f" (room: cmp-run.sh's ceiling; "
          f"w: over it; from: min:s after the first start):")
    print(f"  {'#':>2}  {'guest':<19} {'host':<9} {'bin':<10} {'reserve':<11} {'est':>5}  {'from':<6} {'source'}")
    for i, (g, h, t0, t1, w) in enumerate(sorted(rows, key=lambda r: (r[2], r[1])), 1):
        s = spec[g]
        print(f"  {i:>2}  {g:<19} {h:<9} {s.os:<10} {f'{s.d:g}/{s.m:g}' + (f' x{s.n}' if s.n > 1 else ''):<11} "
              f"{est[g]:>5}  {fmt_t(t0):>6}{'w' if w else ' '} {src[g]}")
    for h in a.hosts:
        mine = [r for r in rows if r[1] == h]
        if mine:
            gs = sum((r[3] - r[2]) * spec[r[0]].load for r in mine)
            end = max(r[3] for r in mine)
            print(f"  {h}: {len(mine)} guests, ends at {fmt_t(end)}, {gs / end:.2f} VMs at once")
    if left:
        print("  no host can run: " + ", ".join(left))
    for g, why in sorted(unrunnable.items()):
        print(f"  not runnable: {g} ({why})")
    for g, hs in sorted(nv.items()):
        print(f"  NOVM, never started: {g} (no ~/backotter-work/vms/{g} on {', '.join(hs)})")
    rem = order(todo, spec, est, a.first)
    ranks = {h: host_rank(h) for h in hosts_now}

    def able_now(g):
        return [x for x, v in hosts_now.items() if has_bins(spec[g], v["have"]) and has_vm(g, v.get("vms"))
                and not over_ceiling(spec[g], v["ceil"])]
    for h, v in hosts_now.items():   # what would start this minute
        started, why = [], []
        while not v["hot"]:
            free_cap = slots_of(a.slots, h) - sum(spec[g].load for g in started)
            free_slots = v["slots_free"] - sum(spec[g].slots for g in started)
            room = room_after(v["room"], [spec[g] for g in started], v["ceil"])
            g, _, why = pick(prefer(rem, h, able_now, ranks, a.first), spec, v["have"], free_cap, free_slots, room,
                             v["ceil"], vms=v.get("vms"))
            if not g:
                break
            started.append(g)
            rem.remove(g)
        print(f"  now, {h} would start: " + (", ".join(started) or "nothing")
              + (" (too hot)" if v["hot"] else f" (then: room {v['room'][0]:g}/{v['room'][1]:g} GiB less theirs; "
                 + " ".join(why[:4]) + ")" if why else ""))
    print("--dry-run: nothing started, nothing written")


# --- --self-test ------------------------------------------------------------------------

def self_test():
    ok = True

    def check(cond, what):
        nonlocal ok
        print(("ok   " if cond else "FAIL ") + what)
        ok = ok and cond

    want_os = {"freebsd15": "freebsd", "freebsd15-ufs": "freebsd", "hardenedbsd15": "freebsd",
               "hardenedbsd15-zfs": "freebsd", "ghostbsd26": "freebsd", "ghostbsd26-zfs": "freebsd", "freebsd14": "freebsd",
               "freebsd15-geli": "freebsd", "netbsd11": "netbsd", "alpinebsd": "netbsd",
               "openbsd8": "openbsd", "openbsd8-crypt": "openbsd", "dragonfly6": "dragonfly", "omnios60": "omnios", "oi2610": "omnios", "haiku6": "haiku"}
    guests = all_guests()
    spec = load_specs(guests)
    for g in guests:
        w = arch_bin_os(g, want_os.get(g, "linux"))
        if spec[g].os != w:
            check(False, f"{g}: BIN_DIR bin/{spec[g].os}, want bin/{w}")
    check(all(spec[g].os == arch_bin_os(g, want_os.get(g, "linux")) for g in guests),
          f"BIN_DIR of {len(guests)} guests as their usage says (Linux guests and sculpt2610: bin/linux; the -arm64 ones bin/linux-arm64)")
    for g, d, m, n, sl in (("debian13-zfs", 5.5, 5, 1, 1), ("ubuntu26-zfs", 5.5, 5, 1, 1), ("ubuntu26-zfsmirror", 23, 4.5, 1, 1),
                           ("freebsd15-ufs", 3, 6, 3, 3), ("sculpt2610", 2, 2, 1, 0), ("mint22", 2, 4, 1, 1)):
        if g in spec:
            s = spec[g]
            check((s.d, s.m, s.n, s.slots) == (d, m, n, sl), f"{g}: --reserve {s.d:g} {s.m:g} x{s.n}, slots {s.slots}")
    nums = set()
    for g in guests:
        with open(os.path.join(HERE, g, "check.sh")) as f:
            nums |= set(re.findall(r'(?:slot_take |slots="|SLOTMAX=)(\d+)', f.read()))
    check(nums <= {str(GUEST_SLOTS)}, f"every check takes slot_take {GUEST_SLOTS} ({sorted(nums)})")
    fixed = [g for g in guests if re.search(r"\b[23]\d00-[23]\d99\b", re.sub(r"(?m)^\s*#.*$", "", open(os.path.join(HERE, g, "check.sh")).read()))]
    check(not fixed, f"the checks take their host's range from slot_range_here, none a fixed one ({fixed})")
    gs = os.path.join(os.path.dirname(HERE), "compare", "guest-slot.sh")
    here_ranges = {h: subprocess.run(["bash", "-c", '. "$1"; slot_range_here "$2"', "-", gs, h],
                                     capture_output=True, text=True).stdout.strip() for h in HOSTS}
    check(all(here_ranges[h] == HOSTS[h]["slot_range"] for h in HOSTS),
          f"HOSTS' slot ranges are guest-slot.sh's slot_range_here ({here_ranges})")
    check(all(int(HOSTS[h]["slot_range"].split("-")[0]) <= HOSTS[h]["ports"][0] <= HOSTS[h]["ports"][1]
              <= int(HOSTS[h]["slot_range"].split("-")[1]) for h in HOSTS), "every host's ports are in its slot range")
    check(set(DEFAULT_HOSTS) <= set(HOSTS) and {"copland", "cage", "czerny", "clementi"} <= set(DEFAULT_HOSTS)
          and "choubox" not in HOSTS and all(HOSTS_TABLE.host_arch(h) == "amd64" for h in DEFAULT_HOSTS),
          "every default host is an amd64 host of HOSTS, copland, cage, czerny and clementi among them; "
          "choubox (a reserved row) is none")
    check(HOSTS["cage"] == dict(ssh="m@cage.local", slot_range="3000-3099", ports=(3080, 3099)),
          "cage: m@cage.local, slots 3000-3099, ports 3080-3099")
    rd = readme_estimates()
    check(all(g in rd for g in guests if g != "haiku6"), f"README.md estimates for {len(rd)} guests")

    # The queue, on made-up guests.
    sp = dict(big=Spec("linux", 13, 6), long=Spec("linux", 3, 6), ufs=Spec("freebsd", 3, 6, 3),
              short=Spec("linux", 2, 2), bsd=Spec("netbsd", 3, 6), noslot=Spec("linux", 2, 2, 1, False))
    est = dict(big=900, long=800, ufs=400, short=100, bsd=300, noslot=50)
    o = order(list(sp), sp, est)
    check(o[0] == "ufs" and o[1:3] == ["big", "long"], f"longest first, weighted by VMs: {o}")
    check(order(list(sp), sp, est, {"short"})[0] == "short", "--first goes first")
    have = {"linux/restic-bko", "linux/rustic-bko", "freebsd/restic-bko", "freebsd/rustic-bko"}
    g, _, why = pick(o, sp, have, 3, 3, (10, 12), None)
    check(g == "long" and "ufs:room" in why and "big:room" in why, f"a guest that doesn't fit is passed over: {g} {why}")
    g, _, why = pick(["long", "short"], sp, have, 3, 3, (10, 8.9), None)
    check(g == "short" and why == ["long:room"],
          f"the room's memory is for D + M (cmp-run.sh's since 2026-11-24): 3 + 6 is over 8.9 ({g} {why})")
    g, _, why = pick(["long"], sp, have, 3, 3, (3, 9.0), None)
    check(g == "long", "D + M exactly the memory room, D exactly the RAM disk's: it fits")
    g, _, why = pick(["bsd", "short"], sp, have, 3, 3, (50, 50), None)
    check(g == "short" and "bsd:nobin" in why, "no binaries for its OS: not on this host")
    g, _, _ = pick(["ufs", "short"], sp, have, 2, 3, (50, 50), None)
    check(g == "short", "freebsd15-ufs-like (3 VMs) needs 3 free places")
    g, _, _ = pick(["long", "noslot"], sp, have, 1, 0, (50, 50), None)
    check(g == "noslot", "no free guest slot: only a guest that takes none")
    g, _, why = pick(["big"], sp, have, 3, 3, (50, 50), (12, 40))
    check(g is None and why == ["big:ceiling"], "over cmp-run.sh's ceiling: never on that host")
    small = (9.0, 9.2)
    check(over_ceiling(sp["big"], small) and not over_ceiling(sp["long"], small) and not over_ceiling(sp["big"], None)
          and not over_ceiling(Spec("linux", 9, 9.2), small), "over a ceiling: either figure over it; never unknown")
    check(too_big(["big", "long"], sp, {"copland": small, "cage": small}) == {"big": {"copland": small, "cage": small}},
          "too big: over the ceiling of every host")
    check(too_big(["big"], sp, {"copland": small, "chopin": (29.0, 20.1)}) == {}, "too big: not while one host fits")
    check(too_big(["big"], sp, {"copland": small, "cage": None}) == {}, "too big: not while a ceiling is unknown")
    # img-speed F9: a check whose scratch overflows to the SSD (scratch.sh's stic_scratch)
    for g, want in (("debian13-zfs", True), ("ubuntu24", True), ("ubuntu26-zfs", True),
                    ("ubuntu26-zfsmirror", True), ("qubes43", False), ("mint22", False)):
        if g in spec:
            # (debian13-zfs, ubuntu24 and ubuntu26-zfs within a small host's 9.0 since 2026-12-22: 5.5 5)
            check(spec[g].overflow == want and (spec[g].d > 9.0) == (g not in ("mint22", "debian13-zfs", "ubuntu24", "ubuntu26-zfs")),
                  f"{g}: {'stic_scratch' if want else 'a plain --reserve'} {spec[g].d:g} {spec[g].m:g}")
    ov, sm = Spec("linux", 13, 5, overflow=True), (9.0, 10.1, 300.0)
    check(not over_ceiling(ov, sm) and over_ceiling(ov, (9.0, 10.1)) and over_ceiling(ov, (9.0, 10.1, 0.0))
          and over_ceiling(sp["big"], sm) and over_ceiling(Spec("linux", 13, 11, overflow=True), sm)
          and over_ceiling(Spec("linux", 13, 5, overflow=True), (9.0, 10.1, 12.0)),
          "overflow: over the RAM-disk ceiling but not the SSD's most nor the memory's, it fits; "
          "with no SSD (scratch_mode ram: most 0, or no figure) or a plain --reserve, it is over")
    check(too_big(["ov"], {"ov": ov}, {"copland": sm, "cage": sm}) == {}
          and too_big(["ov"], {"ov": ov}, {"copland": small}) == {"ov": {"copland": small}},
          "too big: an overflow check is not, where a host's SSD can take it")
    check(room_fits(ov, (9.0, 10.1, 100.0), sm) and not room_fits(ov, (9.0, 4.0, 100.0), sm)
          and not room_fits(ov, (9.0, 10.1, 12.0), sm) and room_fits(ov, (20, 20, 0.0), (23.0, 40.0, 0.0))
          and not room_fits(Spec("linux", 13, 5), (9.0, 10.1, 100.0), sm),
          "room: over the RAM disk, on the SSD with its D there now and its M of the memory;"
          " within it, the RAM disk as before; a plain --reserve never the SSD")
    g, _, why = pick(["ov"], {"ov": ov}, have, 3, 3, (9.0, 10.1, 100.0), sm)
    check(g == "ov" and pick(["ov"], {"ov": ov}, have, 3, 3, (9.0, 10.1, 5.0), sm)[2] == ["ov:room"],
          "pick: an overflow check starts on a small host with SSD room, waits for it without")
    r = room_after((9.0, 19.1, 300.0), [ov, ov], sm)
    check(abs(r[0] - 9.0) < 1e-9 and abs(r[1] - 9.1) < 1e-9 and abs(r[2] - 274.0) < 1e-9
          and room_after((20, 30), [ov], (23.0, 40.0, 100.0)) == (7, 12, 100.0),
          f"room after: on the SSD only M of the memory and D of its room ({r}); in RAM as before")
    hv = {"copland": dict(have=have, slots_free=3, room=(9.0, 19.1), ceil=sm),
          "cage": dict(have=have, slots_free=3, room=(9.0, 19.1), ceil=(9.0, 10.1))}
    rows, left = simulate(["ov"], {"ov": ov}, {"ov": 60}, hv, 2, ranks={"copland": 1, "cage": 1})
    check(not left and [r[1] for r in rows] == ["copland"], f"simulate: on the host whose SSD can take it ({rows})")
    check(too_big_words(sp["big"], {"copland": small}) == "needs 13 6; copland 9.0 9.2", "too big: its words")
    g, p, why = pick(["long", "short"], sp, have, 3, 3, (50, 50), None, lambda g: None if g == "long" else [1])
    check(g == "short" and "long:port" in why, "no free port: the next one")
    check(ports_for(1, 2780, 2799, set(), set(), set()) == [2780], "first port")
    check(ports_for(1, 2780, 2799, {2781}, {2782}, {2780}) == [2783], "ports: not busy, listening or used before")
    check(ports_for(1, 2780, 2799, {2781}, set(), set(range(2780, 2800)) - {2790} | {2780}) == [2790],
          "ports: unused ones first")
    check(ports_for(1, 2780, 2780, set(), set(), {2780}) == [2780], "ports: a used one when no other is free")
    check(ports_for(3, 2780, 2799, {2781}, {2784}, set()) == [2785, 2786, 2787], "three in a row")
    check(ports_for(3, 2780, 2783, {2781}, set(), set()) is None, "none free")
    allhave = have | {"netbsd/restic-bko", "netbsd/rustic-bko"}
    # (Rooms as cmp-run.sh gives them: the memory for D + M, 26 GiB of RAM disk beside 20 of memory.)
    hosts = dict(a=dict(have=allhave, slots_free=3, room=(26, 46), ceil=None),
                 b=dict(have=have, slots_free=3, room=(26, 46), ceil=None))
    rows, left = simulate(list(sp), sp, est, hosts, 3)
    check(not left and len(rows) == len(sp), f"plan places every guest: {[(r[0], r[1], int(r[2])) for r in rows]}")
    check(all(r[1] == "a" for r in rows if r[0] == "bsd"), "plan: a guest goes only where its binaries are")
    ok_cap = True
    for h in hosts:
        for t in sorted({r[2] for r in rows}):
            at = [r for r in rows if r[1] == h and r[2] <= t < r[3]]
            if sum(sp[r[0]].load for r in at) > 3 or any(r[4] for r in at) or \
                    sum(sp[r[0]].n * sp[r[0]].d for r in at) > 26 + 1e-9 or \
                    sum(sp[r[0]].n * (sp[r[0]].d + sp[r[0]].m) for r in at) > 46 + 1e-9:
                ok_cap = False
    check(ok_cap, "plan: never more than 3 places or the room on a host")
    hosts["a"]["room"] = hosts["b"]["room"] = (5, 5)
    rows, left = simulate(["big", "short"], sp, est, hosts, 3)
    check([r[0] for r in rows if r[4]] == ["big"] and not left, "plan: a guest over the room now waits (w), never lost")
    rows, left = simulate(["bsd"], sp, est, dict(b=hosts["b"]), 3)
    check(left == ["bsd"], "plan: no host with its binaries: left over")

    # Per-host slots (--slots N, H=N; the host table's stic_slots, guest_slots) and the
    # big-first preference (a big host takes the guests no small host could run first).
    check(parse_slots([], ["chopin", "cinqcent"]) == {"chopin": 3, "cinqcent": 3},
          "--slots: each host's stic_slots, 3 with the table as it is")
    check(parse_slots(["2"], ["chopin", "cage"]) == {"chopin": 2, "cage": 2}, "--slots N: every host")
    check(parse_slots(["4", "cage=1"], ["chopin", "cage"]) == {"chopin": 4, "cage": 1}
          and parse_slots(["cage=1,2"], ["chopin", "cage"]) == {"chopin": 2, "cage": 2}, "--slots H=N: later ones win")
    for bad in (["0"], ["x"], ["copland=2"], ["cage=-1"], ["cage="]):
        try:
            parse_slots(bad, ["chopin", "cage"])
            check(False, f"--slots {bad} refused")
        except ValueError:
            pass
    check(slots_of(3, "x") == 3 and slots_of({"a": 1}, "a") == 1 and slots_of({"a": 1}, "chopin") == 3,
          "slots_of: N, {host: N}, a host it lacks its stic_slots")
    check(slots_words({"a": 3, "b": 3}, ["a", "b"]) == "3" and slots_words({"a": 3, "b": 1}, ["a", "b"]) == "a 3, b 1"
          and slots_words(3, []) == "3", "slots_words")
    check(all(guest_slots(h) == GUEST_SLOTS for h in HOSTS) and guest_slots("nosuch") == GUEST_SLOTS,
          "guest_slots: 3 on every host with the table as it is")
    check([host_rank(h) for h in ("chopin", "cinqcent", "czerny", "cage", "nosuch")] == [0, 0, 1, 1, 0],
          "host_rank: big 0, small 1, a name in no row 0")
    ranks2 = {"big1": 0, "small1": 1}
    ab = {"big": ["big1"], "long": ["big1", "small1"], "short": ["big1", "small1"]}
    check(prefer(["long", "short", "big"], "big1", ab.get, ranks2) == ["big", "long", "short"],
          "prefer: on a big host, the guests only big hosts can run first, the queue's order otherwise")
    check(prefer(["long", "short", "big"], "small1", ab.get, ranks2) == ["long", "short", "big"],
          "prefer: on the smallest class, the queue as it is")
    check(prefer(["long", "big"], "big1", ab.get, ranks2, {"long"}) == ["long", "big"], "prefer: --first stays first")
    check(prefer(["long", "big"], "big1", ab.get, {"big1": 0, "big2": 0}) == ["long", "big"],
          "prefer: hosts of one class: the queue as it is")
    # big (13 6) fits only big1's ceiling; it is the shortest here, but big1 takes it first,
    # and small1 (one check at once, its stic_slots) drains the others.
    mix = dict(big1=dict(have=allhave, slots_free=3, room=None, ceil=(29.0, 23.0)),
               small1=dict(have=allhave, slots_free=3, room=None, ceil=(9.0, 9.2)))
    est3 = dict(big=100, long=800, short=700, bsd=600)
    rows, left = simulate(["big", "long", "short", "bsd"], sp, est3, mix, {"big1": 1, "small1": 1}, ranks=ranks2)
    first_big1 = min((r for r in rows if r[1] == "big1"), key=lambda r: r[2])
    check(not left and first_big1[0] == "big" and first_big1[2] == 0,
          f"plan: a big host starts the guest only it can run first ({[(r[0], r[1], int(r[2])) for r in rows]})")
    rows0, _ = simulate(["big", "long", "short", "bsd"], sp, est3, mix, {"big1": 1, "small1": 1},
                        ranks={"big1": 0, "small1": 0})
    check(min((r for r in rows0 if r[1] == "big1"), key=lambda r: r[2])[0] == "long",
          "plan: without classes, longest first as before")
    rows, _ = simulate(["long", "short", "bsd"], sp, est3, mix, {"big1": 3, "small1": 1}, ranks=ranks2)
    check(sum(1 for r in rows if r[1] == "small1" and r[2] == 0) == 1 and sum(1 for r in rows if r[1] == "big1") == 2,
          f"plan: --slots per host ({[(r[0], r[1], int(r[2])) for r in rows]})")
    rows3, _ = simulate(list(sp), sp, est, hosts, 3)
    rowsd, _ = simulate(list(sp), sp, est, hosts, {"a": 3, "b": 3})
    check(rows3 == rowsd, "plan: {host: 3} is the same plan as 3")

    # Images: a guest goes only where ~/backotter-work/vms/GUEST is (a small host's LRU
    # cache holds some guests only).
    g, _, why = pick(["long", "short"], sp, have, 3, 3, (50, 50), None, vms={"short"})
    check(g == "short" and why == ["long:novm"], f"no image of the guest here: passed over ({g} {why})")
    g, _, why = pick(["bsd", "long"], sp, have, 3, 3, (50, 50), None, vms=set())
    check(g is None and why == ["bsd:nobin", "long:novm"], f"no binaries comes before no image ({why})")
    g, _, _ = pick(["long"], sp, have, 3, 3, (50, 50), None)
    check(g == "long", "images not known (vms None): not checked, as before")
    g, _, why = pick(["big", "long"], sp, have, 3, 3, (50, 50), (12, 40), vms={"big"})
    check(g is None and why == ["big:ceiling", "long:novm"], f"image and ceiling each checked ({why})")
    imgs = dict(a=dict(hosts["a"], vms={"short", "bsd"}), b=dict(hosts["b"], room=(26, 46), vms={"short", "long"}))
    imgs["a"]["room"] = (26, 20)
    rows, left = simulate(["long", "short", "bsd"], sp, est, imgs, 3)
    check(not left and [r[1] for r in rows if r[0] == "long"] == ["b"] and [r[1] for r in rows if r[0] == "bsd"] == ["a"],
          f"plan: a guest goes only where its image is ({[(r[0], r[1]) for r in rows]})")
    rows, left = simulate(["long"], sp, est, dict(a=imgs["a"]), 3)
    check(left == ["long"] and not rows, "plan: no host with its image: left over")
    pa, pb = dict(have=have, vms={"short", "bsd"}), dict(have=allhave, vms={"short"})
    check(no_vm(["long", "short", "bsd"], sp, {"a": pa, "b": pb}) == {"long": ["a", "b"], "bsd": ["b"]},
          f"novm: no host with its binaries has its image ({no_vm(['long', 'short', 'bsd'], sp, {'a': pa, 'b': pb})})")
    check(no_vm(["long"], sp, {"a": pa, "b": None}) == {} and no_vm(["long"], sp, {"a": pa, "b": dict(have=have)}) == {},
          "novm: never while a host's probe or its images are unknown")
    check(no_vm(["bsd"], sp, {"a": dict(have=have, vms=set())}) == {},
          "novm: a guest no host has binaries for is not novm (main() refuses the round)")
    check(able_hosts("long", sp["long"], ["a", "b", "c"], {"a": pa, "b": dict(have=have, vms={"long"})}) == ["b", "c"],
          "able hosts: binaries and image there, or no probe of the host")
    out = parse_probe("BIN linux/restic-bko\nVMS\nVM short\nVM long extra\nEND\n")
    check(out["vms"] == {"short"} and out["have"] == {"linux/restic-bko"}, f"probe: VM lines ({out['vms']})")
    check(parse_probe("BIN linux/restic-bko\nVM short\nEND\n")["vms"] is None,
          "probe: no VMS line, no images known (a VM line alone counts for nothing)")
    check(arch_bin_os("debian13", "linux") == "linux" and arch_bin_os("debian13-arm64", "linux") == "linux-arm64"
          and arch_bin_os("debian13-arm64", "linux-arm64") == "linux-arm64" and arch_bin_os("freebsd15", "freebsd") == "freebsd",
          "an arm64 guest's binaries are bin/linux-arm64's, an amd64 guest's bin/linux's, as ever")
    check(parse_check("# BIN_DIR is roundN/bin/linux-arm64\ncmp-run.sh --reserve 2 2\n").os == "linux-arm64"
          and parse_check("# BIN_DIR is roundN/bin/linux (restic-bko)\ncmp-run.sh --reserve 2 2\n").os == "linux",
          "BIN_DIR roundN/bin/linux-arm64 is linux-arm64, roundN/bin/linux linux")
    arm = Spec("linux-arm64", 2, 2)
    check(has_bins(arm, {"linux-arm64/rustic-bko", "linux-arm64/restic-bko"})
          and not has_bins(arm, {"linux/rustic-bko", "linux/restic-bko"})
          and not has_bins(Spec("linux", 2, 2), {"linux-arm64/rustic-bko", "linux-arm64/restic-bko"}),
          "an arm64 guest needs bin/linux-arm64's binaries, and an amd64 one bin/linux's: neither takes the other's")
    both = "VMS\nVM debian13\nVM debian13-arm64\nEND\n"
    check(arch_only("chopin", parse_probe(both))["vms"] == {"debian13"}
          and arch_only("bigfoot", parse_probe(both))["vms"] == {"debian13-arm64"}
          and arch_only("bigfoot", parse_probe("END\n"))["vms"] is None,
          "probe: a host's images of another arch's guests are left out (hosts.json's arch)")
    check(no_arch_host(["debian13", "debian13-arm64"], ["chopin", "cinqcent"]).keys() == {"debian13-arm64"}
          and no_arch_host(["debian13", "debian13-arm64"], ["bigfoot"]).keys() == {"debian13"}
          and no_arch_host(["debian13", "debian13-arm64"], ["copland", "bigfoot"]) == {},
          "an arm64 guest needs an arm64 host in --hosts, an amd64 one an amd64 host")
    if shutil.which("bash"):
        with tempfile.TemporaryDirectory(prefix="drive-probe-") as home:
            vd = os.path.join(home, "backotter-work", "vms")
            for d in ("short", "long", "sym", "gone", "other"):
                os.makedirs(os.path.join(vd, d))
            open(os.path.join(vd, "short", "short.qcow2"), "w").close()
            open(os.path.join(home, "cache.qcow2"), "w").close()
            os.symlink(os.path.join(home, "cache.qcow2"), os.path.join(vd, "sym", "sym.qcow2"))
            os.symlink(os.path.join(home, "nowhere.qcow2"), os.path.join(vd, "gone", "gone.qcow2"))
            open(os.path.join(vd, "other", "disk.qcow2"), "w").close()
            r = subprocess.run(["bash", "-s", "bin", "nowt", "hist", "short", "long", "sym", "gone", "other", "absent"],
                               input=PROBE_SH, capture_output=True, text=True, timeout=60,
                               env=dict(os.environ, HOME=home))
            got = parse_probe(r.stdout)
            check(r.returncode == 0 and got["vms"] == {"short", "sym", "other"} and got["nowt"],
                  f"PROBE_SH: an image that resolves, through a link too, by any *.qcow2 name ({got['vms']})")

    # The stop and skip files, and the commands to the hosts.
    with tempfile.TemporaryDirectory(prefix="drive-selftest-") as tmp:
        stopf, skipf = os.path.join(tmp, "stop"), os.path.join(tmp, "skip")
        check(not stop_set(stopf) and not stop_set(None), "no stop file: starts go on")
        open(stopf, "w").close()
        check(stop_set(stopf), "a stop file: nothing starts")
        check(skip_read(skipf) == set() and skip_read(None) == set(), "no skip file: nothing skipped")
        with open(skipf, "w") as f:
            f.write("short\nbig  bad/name\n")
        check(skip_read(skipf) == {"short", "big"}, f"skip file: names, one or more a line ({sorted(skip_read(skipf))})")
        a = argparse.Namespace(out=tmp, logs_mark="t2s-20261108T0315-4f2a", hosts=["chopin"], slots=3, first=set(),
                               poll=15, hot_c=90, round="rel4", bin="~/backotter-work/roundrel4/bin",
                               t2_run=None, t2_copy=None, t2_cells=None, t2_attempt=1, stop_file=None, skip_file=skipf)
        two = dict(short=sp["short"], big=sp["big"])

        def quiet_driver():
            with contextlib.redirect_stdout(io.StringIO()):
                d = Driver(a, ["big", "short"], two, dict(big=900, short=100), {"chopin": dict(have=have)}, WT_SYNCED)
            d.log = lambda *x: None
            return d
        drv = quiet_driver()
        check(drv.remaining() == [], f"skip file: skipped guests aren't left to start ({drv.remaining()})")
        os.remove(skipf)
        drv.read_files()
        check(drv.remaining() == [], "skip file: once skipped, skipped for the round")
        a.skip_file, a.stop_file = None, stopf
        drv.logf.close()
        drv = quiet_driver()
        started = []
        drv.launch = lambda host, g, ports: started.append(g) or drv.jobs().setdefault(
            g, drv.new_job(host, ports, time.time())) is not None
        snap = dict(full=True, temp=50.0, nvme=[40.0], room=(26.0, 46.0, 0, 0), ceil=None, slots_other=0, qemu=[],
                    listen=set())
        drv.start_some({"chopin": snap}, time.time())
        check(started == [], f"stop file: start_some starts nothing ({started})")
        os.remove(stopf)
        drv.read_files()
        drv.start_some({"chopin": snap}, time.time())
        check(started == ["big", "short"], f"stop file gone: the queue goes on, longest first ({started})")
        drv.logf.close()

        # --hold-file (Test2's swap rule, per host): a host it names starts nothing new; the
        # other host takes the queue, and the held one starts again once the file drops it.
        holdf = os.path.join(tmp, "hold")
        check(hold_read(holdf) == {} and hold_read(None) == {}, "no hold file: no host held")
        with open(holdf, "w") as f:
            f.write("chopin chopin: 1.20 GiB swapped out in the last 10 min\nbad/name x\n")
        check(hold_read(holdf) == {"chopin": "chopin: 1.20 GiB swapped out in the last 10 min"},
              f"hold file: a host and its why a line ({hold_read(holdf)})")
        a.hold_file, a.hosts = holdf, ["chopin", "cinqcent"]
        with contextlib.suppress(FileNotFoundError):
            os.remove(os.path.join(tmp, "state.json"))
        with contextlib.redirect_stdout(io.StringIO()):
            drv = Driver(a, ["big", "short"], two, dict(big=900, short=100),
                         {"chopin": dict(have=have), "cinqcent": dict(have=have)}, WT_SYNCED)
        said = []
        drv.log = lambda *x: said.append(" ".join(str(y) for y in x))
        started = []
        drv.launch = lambda host, g, ports: started.append((host, g)) or drv.jobs().setdefault(
            g, drv.new_job(host, ports, time.time())) is not None
        drv.read_files()
        drv.start_some({h: dict(snap, listen=set()) for h in ("chopin", "cinqcent")}, time.time())
        check(started and all(h == "cinqcent" for h, _ in started),
              f"hold file: the held host starts nothing, the other takes its checks ({started})")
        check(any(x.startswith("chopin HOLD: chopin: 1.20 GiB") for x in said), f"hold file: said once ({said})")
        drv.seen = {"cinqcent"}
        check(drv.all_seen(), "hold file: a held host never read doesn't keep the others from starting")
        drv.seen = set()
        check(not drv.all_seen(), "hold file: an unheld host not read yet: nothing starts")
        for g in [g for g in drv.jobs()]:
            del drv.jobs()[g]
        del started[:]
        os.remove(holdf)
        drv.read_files()
        drv.start_some({"chopin": dict(snap, listen=set())}, time.time())
        check(drv.hold == {} and started and all(h == "chopin" for h, _ in started),
              f"hold file gone: the host starts again ({started})")
        # A host with checks running that never answers again (2026-11-19 review: the round
        # waited for ever): its checks are LOST, host lost, after --lost-after; a held one
        # once the stop file is there, after LOST_HELD_S.
        t = time.time()
        drv.unread = {"chopin": t - LOST_HELD_S - 1}
        a.lost_after = LOST_AFTER_S
        drv.give_up_unread(t)
        check(drv.running("chopin") != [], "an unread host, not held, no stop file: its checks still run")
        with open(holdf, "w") as f:
            f.write("chopin chopin: no answer since 2026-11-19T15:30:00Z\n")
        open(stopf, "w").close()
        drv.read_files()
        drv.give_up_unread(t)
        lost = [g for g, j in drv.jobs().items() if j["exit"] == "lost" and str(j.get("host_lost", "")).startswith("host lost")]
        check(drv.running("chopin") == [] and lost, f"held, unread {LOST_HELD_S} s, stop file: LOST, host lost ({lost})")
        os.remove(stopf)
        os.remove(holdf)
        drv.read_files()
        for g in drv.jobs():
            drv.jobs()[g]["exit"] = None
        drv.unread = {"chopin": t - 60}
        a.lost_after = 30
        drv.give_up_unread(t)
        check(drv.running("chopin") == [], "unread past --lost-after: LOST, held or not")
        a.lost_after = LOST_AFTER_S
        a.hold_file, a.hosts = None, ["chopin"]
        drv.logf.close()
        with contextlib.suppress(FileNotFoundError):
            os.remove(os.path.join(tmp, "state.json"))
        drv = quiet_driver()

        old = ('L="$HOME"/backotter-work/stictest1/short/logs/t2s-20261108T0315-4f2a; mkdir -p "$L" && '
               '{ ( set -C; date +%s >"$L/run.out.start" ) 2>/dev/null || { [ -e "$L/run.out.start" ] && exit 3; exit 1; }; } && '
               'echo 2780 >"$L/run.out.port" && '
               'WEAR_TAG=stic:t2s-20261108T0315-4f2a:short STC_LOGS="$L" setsid -f bash -c \'"$0" "$@" >"$STC_LOGS/run.out" 2>&1; rc=$?; '
               'date +%s >"$STC_LOGS/run.out.end"; echo $rc >"$STC_LOGS/run.out.exit"\' '
               '"$HOME"/backotter-work/testvm/stictest1/short/check.sh "$HOME"/backotter-work/roundrel4/bin/linux 2780 '
               't2s-20261108T0315-4f2a-short </dev/null >/dev/null 2>&1')
        check(launch_cmd(a, WT_SYNCED, "short", sp["short"], [2780]) == old,
              "launch without --t2-copy: the command SticTest1 always ran")
        a.t2_run, a.t2_copy = "t2s-20261108T0315-4f2a", "/home/m/backotter-work/t2/copy/6fff54b"
        a.t2_cells = "/bkoscratch/test2/runs/t2s-20261108T0315-4f2a/cells.json"
        wt2 = a.t2_copy + "/testvm/stictest1"
        lc = launch_cmd(a, wt2, "short", sp["short"], [2780])
        check("BKO_TESTVM=/home/m/backotter-work/t2/copy/6fff54b/testvm BKO_WORK=\"$HOME\"/backotter-work "
              "PYTHONDONTWRITEBYTECODE=1 WEAR_TAG=stic:" in lc
              and " /home/m/backotter-work/t2/copy/6fff54b/testvm/stictest1/short/check.sh " in lc,
              "launch with --t2-copy: the copy's check.sh, BKO_TESTVM and BKO_WORK set")
        wc = writer_cmd(a, wt2, "short", 1, 42.7, env={"T2_HOST_ROOT": "~/backotter-work/t2core-p4/state"})
        check(wc.index("/home/m/backotter-work/t2/copy/6fff54b/testvm/test2/t2-host") < wc.index(
            '"$HOME"/backotter-work/testvm/test2/t2-host'), "row writer: the copy's t2-host first, then the synced one")
        check(" row stic --mark t2s-20261108T0315-4f2a --guest short --bin \"$HOME\"/backotter-work/roundrel4/bin"
              " --load 1 --waits 42 --attempt 1 --checks /home/m/backotter-work/t2/copy/6fff54b/testvm/stictest1"
              " --run t2s-20261108T0315-4f2a --cells /bkoscratch/test2/runs/t2s-20261108T0315-4f2a/cells.json" in wc
              and "--lost" not in wc, f"row writer: its command line ({wc[wc.index(' row '):][:80]}...)")
        check("env T2_HOST_ROOT=\"$HOME\"/backotter-work/t2core-p4/state PYTHONDONTWRITEBYTECODE=1 timeout" in wc
              and "echo NOTOOL; exit 0" in wc, "row writer: T2_HOST_ROOT passed on; no tool: NOTOOL, never a failure")
        a.t2_run = a.t2_copy = a.t2_cells = None
        wc = writer_cmd(a, WT_SYNCED, "big", 1, 0, lost=True, env={})
        check(wc.startswith("T=; for t in \"$HOME\"/backotter-work/testvm/test2/t2-host; do")
              and " --run " not in wc and " --cells " not in wc and wc.endswith(" --lost 2>&1")
              and "env PYTHONDONTWRITEBYTECODE=1 " in wc,
              "row writer, SticTest1: the synced t2-host only, no run or cells, --lost for a lost guest")
        drv.logf.close()

        # The loop under a stop file, and the row writer's answers, with a fake host.
        real = {k: globals()[k] for k in ("ssh", "status", "run_script")}
        polls, sent, answer = {"n": 0}, [], {"rc": 0, "out": "NOTOOL\n"}

        def fake_status(host, full, mark, guests):
            polls["n"] += 1
            done = polls["n"] >= 2
            jobs = {"big": dict(start=1000, exit=0 if done else None, end=1900 if done else None, ports=[2780],
                                alive=not done)}
            return dict(full=full, temp=50.0, nvme=[], budget=None, room=(26.0, 46.0, 0, 0), ceil=None, noram=False,
                        ledger=[], waits=[], slots_other=0, slots_ours=[], qemu=[], listen=set(), jobs=jobs,
                        slotwait=[])

        def fake_ssh(host, cmd, script=None, t=90):
            if " row stic " in cmd:
                sent.append(cmd)
                return answer["rc"], answer["out"], "boom" if answer["rc"] else ""
            return 0, "", ""
        try:
            globals().update(ssh=fake_ssh, status=fake_status, run_script=lambda *x, **k: (0, "END\n", ""))
            open(stopf, "w").close()
            a.stop_file, a.skip_file, a.poll = stopf, None, 0
            drv = quiet_driver()
            said = []
            drv.log = lambda *x: said.append(" ".join(str(y) for y in x))
            drv.jobs()["big"] = drv.new_job("chopin", [2780], time.time())
            drv.loop()
            check(polls["n"] == 2 and drv.remaining() == ["short"] and drv.jobs()["big"]["exit"] == 0,
                  f"stop file: the running guest ends, nothing new starts, the round ends ({polls['n']} polls, "
                  f"left {drv.remaining()})")
            check(any(s.endswith("guests not started: short") for s in said),
                  "stop file: the round's end names the guest not started")
            ok_sum = drv.summary([["big", "chopin", "0", "5", "0", "0", "900", "-"]])
            check(ok_sum and any("not started (skip or stop file): short" in s for s in said)
                  and not any("no result for" in s for s in said),
                  "stop file: a guest not started is no missing result (the exit stays SticTest1's)")
            check(drv.jobs()["big"].get("row") == "none" and len(sent) == 1
                  and sum("no t2-host on chopin" in s for s in said) == 1,
                  "row writer: no t2-host on the host: NOTOOL, the row marked none, one warning")
            drv.jobs()["short"] = dict(drv.new_job("chopin", [2781], time.time(), start=1000, end=1100), exit=0)
            drv.write_row("chopin", "short")
            check(drv.jobs()["short"].get("row") == "none" and len(sent) == 2
                  and sum("no t2-host on chopin" in s for s in said) == 1,
                  "row writer: NOTOOL again: no second warning")
            answer.update(rc=1, out="")
            drv.jobs()["short"].pop("row")
            for _ in range(4):
                drv.write_row("chopin", "short")
            check(drv.jobs()["short"].get("row") == "failed" and drv.jobs()["short"].get("row_fail") == 3
                  and len(sent) == 5 and sum("ROW FAILED short" in s for s in said) == 3,
                  "row writer: a failed write is tried 3 times, then given up (the round goes on)")
            answer.update(rc=0, out="note: x\nchopin-20261108T040000Z-0000abcd\n")
            drv.jobs()["big"].pop("row")
            drv.write_row("chopin", "big")
            check(drv.jobs()["big"].get("row") == "chopin-20261108T040000Z-0000abcd",
                  "row writer: the row id, the tool's last line")
            drv.logf.close()

            # A guest over every host's ceiling (ubuntu24's 13 6 on czerny and cage; copland
            # until 2026-11-29, out of the table since): never
            # started, named, and the round ends when the rest has (it used to poll for ever).
            polls["n"] = 0

            def small_status(host, full, mark, guests):
                polls["n"] += 1
                done = polls["n"] >= 3   # the second poll's reads (two hosts a poll)
                jobs = {"short": dict(start=1000, exit=0 if done else None, end=1100 if done else None, ports=[3180],
                                      alive=not done)} if host == "czerny" else {}
                return dict(full=full, temp=50.0, nvme=[], budget=None, room=(9.0, 18.2, 0, 0), ceil=small,
                            noram=False, ledger=[], waits=[], slots_other=0, slots_ours=[], qemu=[], listen=set(),
                            jobs=jobs, slotwait=[])
            globals().update(status=small_status)
            answer.update(rc=0, out="NOTOOL\n")
            a.stop_file, a.hosts = None, ["czerny", "cage"]
            with contextlib.suppress(FileNotFoundError):   # the last round's: other jobs
                os.remove(os.path.join(tmp, "state.json"))
            drv = quiet_driver()
            said = []
            drv.log = lambda *x: said.append(" ".join(str(y) for y in x))
            drv.jobs()["short"] = drv.new_job("czerny", [3180], time.time())
            drv.loop()
            check(polls["n"] == 4 and drv.remaining() == [] and not drv.running() and "big" not in drv.jobs(),
                  f"too big for every host: never started, the round ends ({polls['n']} reads, jobs {sorted(drv.jobs())})")
            check(drv.state["too_big"] == {"big": {"needs": [13, 6], "ceilings": {"czerny": [9.0, 9.2], "cage": [9.0, 9.2]}}},
                  f"too big: in state.json, its needs and each host's ceiling ({drv.state['too_big']})")
            check(any(x.startswith("TOO BIG big") and x.endswith("needs 13 6; czerny 9.0 9.2, cage 9.0 9.2") for x in said),
                  "too big: the log names it, its needs and the ceilings")
            ok_sum = drv.summary([["short", "czerny", "0", "5", "0", "0", "100", "-"]])
            check(ok_sum and any("too big for every host, not started: big (needs 13 6; czerny 9.0 9.2, cage 9.0 9.2)"
                                 in x for x in said) and not any("no result for" in x or "skip or stop" in x for x in said),
                  "too big: the summary names it apart, no missing result, the exit SticTest1's")
            drv.logf.close()

            # A guest no host has the image of (gentoo on the M900s' LRU cache): never
            # started, named NOVM, and the round ends when the rest has.
            polls["n"] = 0
            os.remove(os.path.join(tmp, "state.json"))
            two_l = dict(long=sp["long"], short=sp["short"])
            nvp = {h: dict(have=have, vms={"short"}) for h in ("czerny", "cage")}
            with contextlib.redirect_stdout(io.StringIO()):
                drv = Driver(a, ["long", "short"], two_l, dict(long=800, short=100), nvp, WT_SYNCED)
            said = []
            drv.log = lambda *x: said.append(" ".join(str(y) for y in x))
            drv.jobs()["short"] = drv.new_job("czerny", [3180], time.time())
            drv.loop()
            check(polls["n"] == 4 and drv.remaining() == [] and not drv.running() and "long" not in drv.jobs(),
                  f"novm: never started, the round ends ({polls['n']} reads, jobs {sorted(drv.jobs())})")
            check(drv.state["novm"] == {"long": {"hosts": ["czerny", "cage"]}} and drv.state["too_big"] == {},
                  f"novm: in state.json, the hosts that lack it ({drv.state['novm']})")
            check(sum(x.startswith("NOVM long") and x.endswith("never started: czerny, cage") for x in said) == 1,
                  "novm: the log names it once, and the hosts")
            ok_sum = drv.summary([["short", "czerny", "0", "5", "0", "0", "100", "-"]])
            check(not ok_sum and any("no image on any host with its binaries, not started: long (not on czerny, cage)" in x
                                 for x in said) and not any("no result for" in x or "skip or stop" in x for x in said),
                  "novm: the summary names it apart, no missing result, and the round fails")
            drv.logf.close()

            # TOO BIG counts the hosts that could run it only: big fits chopin's ceiling, but
            # chopin hasn't its image here, so it is too big for czerny, the one with it.
            os.remove(os.path.join(tmp, "state.json"))
            a.hosts = ["czerny", "chopin"]
            tbp = {"czerny": dict(have=have, vms={"big", "short"}), "chopin": dict(have=have, vms={"short"})}
            with contextlib.redirect_stdout(io.StringIO()):
                drv = Driver(a, ["big", "short"], two, dict(big=900, short=100), tbp, WT_SYNCED)
            drv.log = lambda *x: None
            drv.ceils = {"czerny": small, "chopin": (29.0, 20.1)}
            drv.mark_novm()
            drv.mark_too_big()
            check(drv.state["too_big"] == {"big": {"needs": [13, 6], "ceilings": {"czerny": [9.0, 9.2]}}}
                  and drv.state["novm"] == {} and drv.remaining() == ["short"],
                  f"too big: over the ceiling of every host with its image ({drv.state['too_big']})")
            drv.ceils = {"czerny": small}
            drv.state["too_big"] = {}
            drv.mark_too_big()
            check(drv.state["too_big"] == {}, "too big: not before every host's ceiling is known")
            drv.logf.close()
        finally:
            globals().update(real)
    print("self-test:", "all ok" if ok else "FAILED")
    return 0 if ok else 1


# --- main --------------------------------------------------------------------------------

def main():
    if any(x in ("-h", "--help") for x in sys.argv[1:]):
        print(__doc__.strip())
        return 0
    ap = argparse.ArgumentParser(usage="drive.py [OPTIONS] ROUND [GUEST ...]   (--help: all of it)", add_help=False)
    ap.add_argument("round", nargs="?", metavar="ROUND", help="the round whose binaries the checks get")
    ap.add_argument("guests", nargs="*", metavar="GUEST", help="default: every guest here but --exclude's")
    ap.add_argument("--exclude", action="append", default=[], metavar="G,G", help="leave these guests out")
    ap.add_argument("--first", default="", metavar="G,G", help="start these before the rest")
    ap.add_argument("--hosts", default=",".join(DEFAULT_HOSTS), metavar="H,H",
                    help=f"of {', '.join(HOSTS)} (default {','.join(DEFAULT_HOSTS)})")
    ap.add_argument("--slots", action="append", default=[], metavar="N|H=N",
                    help="checks of ours at once: N per host, H=N on H (repeatable, comma-separated;"
                         " default each host's stic_slots in testvm/hosts.json, 3)")
    ap.add_argument("--hot-c", type=float, default=90, metavar="C", help="start nothing while Tctl is over C (90)")
    ap.add_argument("--poll", type=float, default=15, metavar="S", help="seconds between checks (15)")
    ap.add_argument("--logs-mark", metavar="MARK", help="default st1-ROUND")
    ap.add_argument("--bin", metavar="DIR", help="on the hosts; default ~/backotter-work/roundROUND/bin")
    ap.add_argument("--history", default="~/backotter-work/stictest1/*/logs", metavar="GLOB",
                    help="earlier runs on the hosts to time guests by (default %(default)s)")
    ap.add_argument("--out", metavar="DIR", help="here; default ~/backotter-work/stictest1/MARK")
    ap.add_argument("--private-copy", action="store_true",
                    help=f"run the checks from a copy of this checkout's committed tree in ~/{WT_PRIVATE}")
    ap.add_argument("--dry-run", action="store_true", help="print the plan; start and write nothing")
    ap.add_argument("--self-test", action="store_true", help="check the queue logic without hosts")
    ap.add_argument("--stop-file", metavar="F", help="start nothing while F exists (here)")
    ap.add_argument("--skip-file", metavar="F", help="never start the guests F names (here, reread every poll)")
    ap.add_argument("--hold-file", metavar="F", help="start nothing new on the hosts F names (here, reread every poll)")
    ap.add_argument("--lost-after", type=float, default=LOST_AFTER_S, metavar="S",
                    help="give up a host's running checks as LOST after S s with no status read (%(default)s)")
    ap.add_argument("--t2-run", metavar="RUN", help="Test2: the run id the ledger rows belong to")
    ap.add_argument("--t2-copy", metavar="DIR", help="Test2: the run's private copy on the hosts")
    ap.add_argument("--t2-cells", metavar="F", help="Test2: the run's cells.json on the hosts")
    ap.add_argument("--t2-attempt", type=int, default=1, metavar="N", help="Test2: the rows' attempt (1)")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not a.round:
        ap.error("ROUND is needed")
    if not NAME.match(a.round):
        ap.error(f"bad ROUND {a.round!r}")
    a.logs_mark = a.logs_mark or f"st1-{a.round}"
    if not NAME.match(a.logs_mark):
        ap.error(f"bad --logs-mark {a.logs_mark!r}")
    if a.t2_run and not NAME.match(a.t2_run):
        ap.error(f"bad --t2-run {a.t2_run!r}")
    if a.t2_copy and a.private_copy:
        ap.error("--t2-copy and --private-copy: one or the other")
    if a.t2_copy and not re.fullmatch(r"[~A-Za-z0-9_./-]+", a.t2_copy):
        ap.error(f"bad --t2-copy {a.t2_copy!r}")
    if (a.t2_cells or a.t2_copy) and not a.t2_run:
        ap.error("--t2-copy and --t2-cells go with --t2-run")
    if a.t2_attempt not in (1, 2):
        ap.error("--t2-attempt is 1 or 2")
    for f in (a.stop_file, a.skip_file, a.hold_file):
        if f and not os.path.isdir(os.path.dirname(os.path.abspath(f))):
            ap.error(f"no directory for {f}")
    a.bin = a.bin or f"~/backotter-work/round{a.round}/bin"
    a.out = os.path.expanduser(a.out or f"~/backotter-work/stictest1/{a.logs_mark}")
    a.hosts = [h for h in a.hosts.split(",") if h]
    for h in a.hosts:
        if h not in HOSTS:
            ap.error(f"unknown host {h} (known: {', '.join(HOSTS)})")
    try:
        a.slots = parse_slots(a.slots, a.hosts)
    except ValueError as e:
        ap.error(str(e))
    if a.poll < 1:
        ap.error("--poll must be at least 1")
    known = all_guests()
    excl = {g for e in a.exclude for g in e.split(",") if g}
    a.first = {g for g in a.first.split(",") if g}
    for g in excl | a.first | set(a.guests):
        if g not in known:
            ap.error(f"no guest {g} (no {g}/check.sh beside drive.py)")
    guests = [g for g in (a.guests or known) if g not in excl]
    if not a.guests:
        # A round that names no guests leaves out those of an architecture no host of --hosts
        # has (the -arm64 guests without bigfoot: docs/design/arm64.md A6); named, one is refused.
        guests = [g for g in guests if g not in no_arch_host([g], a.hosts)]
    if not guests:
        ap.error("no guests left")
    spec = load_specs(guests)
    wt = WT_PRIVATE if a.private_copy else WT_SYNCED
    if a.t2_copy:
        wt = a.t2_copy.rstrip("/") + "/testvm/stictest1"

    probes = {}
    for h in a.hosts:
        probes[h] = probe(h, a.bin, wt, a.history, guests)
        if probes[h] is None:
            raise SystemExit(f"drive.py: cannot read {h} ({HOSTS[h]['ssh']})")
    est, src = estimates(set(guests), [x for p in probes.values() for x in p["hist"]], readme_estimates())
    unrunnable = {g: f"no host has {spec[g].os}/rustic-bko and {RESTIC_FROM.get(spec[g].os, spec[g].os)}/restic-bko in {a.bin}"
                  for g in guests if not any(has_bins(spec[g], probes[h]["have"]) for h in a.hosts)}
    unrunnable.update(no_arch_host(guests, a.hosts))
    if a.dry_run:
        print(f"drive.py --dry-run: round {a.round}, mark {a.logs_mark}, binaries {a.bin}, checks from {disp(wt)}, "
              f"{len(guests)} guests" + (f" (excluded: {', '.join(sorted(excl))})" if excl else ""))
        dry_run(a, guests, spec, est, src, probes, wt, unrunnable)
        return 0
    if unrunnable:
        raise SystemExit("drive.py: " + "; ".join(f"{g}: {w}" for g, w in sorted(unrunnable.items()))
                         + f" (leave it out: --exclude {','.join(sorted(unrunnable))})")
    os.makedirs(a.out, exist_ok=True)
    lockf = open(os.path.join(a.out, "driver.lock"), "w")
    try:
        fcntl.flock(lockf, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        raise SystemExit(f"drive.py: another driver runs on {a.out}")
    if a.private_copy:
        private_copy(a.hosts, probes, False)
        for h in a.hosts:
            probes[h] = probe(h, a.bin, wt, a.history, guests) or probes[h]
    drv = Driver(a, guests, spec, est, probes, wt)
    local = local_md5(guests)
    for h in a.hosts:
        diff = copy_differs(local, probes[h]["md5"], guests)
        if diff:
            drv.log(f"WARNING: {h}:{disp(wt)} differs from this checkout for", ", ".join(sorted(diff)))
    drv.log("estimates", {g: (est[g], src[g]) for g in order(guests, spec, est, a.first)})
    try:
        drv.loop()
    except KeyboardInterrupt:
        drv.save()
        drv.log("interrupted: the checks started keep running; the same command picks the round back up")
        return 130
    res = drv.collect()
    good = drv.summary(res)
    drv.cleanup()
    drv.log("all done")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
