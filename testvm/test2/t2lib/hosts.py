#!/usr/bin/env python3
"""The KVM test hosts' table, testvm/hosts.json: its loader and its command line.

Every script that names the hosts takes them from the table: t2lib's KNOWN_HOSTS and
DEFAULT_HOSTS, drive.py's HOSTS, plan.py's GATE_FALLBACK, vm-update's fleet, bs2's ssh
targets, the gate layers' host_reserve by class; the shell's (guest-slot.sh, run-all.sh,
sync-hosts.sh, stick/build-round.sh) through testvm/hosts.sh, which runs this file.  It
is self-contained (stdlib only, Python 3.9 or newer, no import from t2lib): drive.py,
vm-update and bs2 load it by its path, and t2lib imports it as t2lib.hosts.

The table is found relative to this file (TESTVM/hosts.json, TESTVM being three
directories up: the checkout's testvm/, ~/backotter-work/testvm on the hosts, a private
copy's testvm/); BKO_HOSTS_JSON names another (tests).  A table that doesn't check
(check_table) is a HostsError: nothing falls back to built-in hosts.

A row (hosts.json's notes say more):
    name             the short host name (hostname -s), a-z first
    ssh              USER@HOST, the ssh destination (HOST: addr())
    ip, host_key_alias  an address for when mDNS fails and the name known_hosts pins it
                     under (null: none)
    slot_range       "LO-HI", guest-slot.sh's range (run-all.sh: PORT_BASE LO, GUEST_PORTS)
    stic_ports       [LO, HI], drive.py's check ports, inside slot_range
    class            one of the table's classes (big, small)
    roles            of the table's roles (build, build-arm64, fleet, store-mirror,
                     bigfoot-link, cache)
    default          a host of a run without --hosts
    enabled          false: a reserved row (a host to come); no list or lookup has it
                     unless asked for every row (all_=True, --all)
    arch             optional, one of ARCHES (amd64, arm64; absent: amd64, as every host
                     was before the field): the host's guests' and binaries' architecture.
                     A guest runs only on a host of its own (guest_arch: a guest named
                     *-arm64 is arm64, every other amd64), and the x86 loops (bs2, holt's
                     bko-holt shipping, build-round.sh's and promote-bins.sh's defaults)
                     take only amd64 hosts
    job_slice        optional, a systemd slice (bko.slice) or null: every heavy job there
                     (a guest's QEMU, cmp-run.sh's work) runs in it, started by job_prefix()'s
                     sudo -n systemd-run --scope --slice=SLICE -- setpriv ... -- CMD (vm-run
                     and cmp-run.sh do it themselves)
    rustup_home, cargo_home
                     optional, an absolute path or null: the RUSTUP_HOME and CARGO_HOME of
                     the host's Rust builds (rust_env), for a host whose pinned toolchains
                     live apart from ~/.rustup and ~/.cargo (bigfoot's, in its staging folder)

A host's limits (LIMITS: each optional, in its row, else the table's class_limits for its
class, else the default; limits() and limit() resolve them, and a name not in the table
gets the defaults):
    stic_slots       3     SticTest's checks of ours at once there (drive.py --slots)
    guest_slots      3     guest slots drive.py counts as there (1-3: every check.sh takes
                           slot_take 3 on the host's range, so more could never be had)
    holt_jobs        3     HoltTest jobs at once there (ht1-queue.sh's MAXJOBS): the total,
                           whatever holt_ram_slots and holt_ssd_slots add up to
    holt_ram_slots   null  with scratch_mode "overflow": HoltTest jobs at once there whose
                           scratch is in the RAM disk (0 to 16; null: no cap but holt_jobs)
    holt_ssd_slots   null  the same for jobs whose scratch is on the SSD.  A line takes a
                           RAM slot when one is free and its D fits the RAM disk right now,
                           else an SSD slot when one is free and the SSD has room, else it
                           waits (ht1-queue.sh's place; holt_slots()).  The modes "ram" and
                           "ssd" count no slots: "overflow" with 0 SSD slots is "ram", with
                           0 RAM slots "ssd" (holt_scratch())
    base_gib         6     cmp-run.sh's BASE_GIB there, the GiB kept for the system
                           (BASE_GIB in the environment still wins)
    holt_disk_mode   false true: a holt line over the host's RAM-disk ceiling (its D) whose
                           memory fits runs on /bkoscratch there (HT_RAM=0, --reserve 0 M:
                           ht1-queue.sh's DISK_OVER), and placement checks its memory only
                           (not a +img line: ht1.sh runs +img only in the RAM disk)
    bs2_slots        3     BackShot2's tier 1 and 2 cases at once there (bs2-host queue
                           --slots), 1-6: each case claims a free port of 2943-2949
                           (bs2lib/ports.py), one of the seven left for a run by hand
    max_wall_x       null  a number, 0.5 to 10, or null (no cap): t2's planner keeps a
                           HoltTest2 or GuestTest2 cell off the host when its wall elsewhere
                           (the median of its last measured walls on the other hosts, else its
                           estimate) is over max_wall_x times its family's median wall there,
                           while another host of the cell's is left (plan.Planner.fit_wall):
                           a slow host takes the short cells and leaves the long ones
    scratch_mode     "ram" where a job that can work on either puts its scratch (HoltTest's
                           lines: ht1-queue.sh; the SticTest checks that reserve through
                           stictest1/scratch.sh, img-speed F9; every other job's is in the
                           RAM disk as ever):
                           "ram": in the RAM disk, /mnt/bko-ram, waiting for room there, as
                           every host did before 2026-11-23; "overflow": RAM first: in the
                           RAM disk whenever its reservation fits there now, whatever its
                           size, and on the host's SSD (/bkoscratch) only when it doesn't
                           (the RAM disk has no room for it now, or it is over the RAM-disk
                           ceiling and never fits), instead of waiting; "ssd": always on the
                           SSD.  Not a +img line (ht1.sh runs it only in the RAM disk).  A
                           mode other than "ram" also does what holt_disk_mode does.  (No
                           size cutoff: ssd_cutoff_gib, 12, sent every job over it straight
                           to the SSD beside an empty RAM disk, and went the day it came.)
    ssd_floor_gib    80    the GiB of /bkoscratch that jobs' scratch never takes: cmp-run.sh
                           gives a --reserve-ssd its room only from the free space above it
                           (less what the other SSD jobs hold), so a host short of free SSD
                           gets no overflow (Test2 starts nothing under 80 GB free there)
    heat             0     how hot the host runs, 0 (cool) to 9, a tie-break and nothing
                           else: where a planner has two hosts it rates the same, the tie
                           goes by class, then heat, then the table's order (tie_key)
    hot_max          null  a whole number of degrees C, 50 to 110, or null (no wait): heavy
                           work there waits while the CPU's sensors Tctl is over it, checked
                           before each job (testvm/compare/rustic-exact-round.sh; F10 of
                           docs/design/img-speed.md, which made it a field: it was a wait
                           for Chopin alone)
    xz_threads       4     compress-images.sh's xz -T there, 1 to 16 (its -T wins)
The defaults are what every host had before the table had limits.

Ties (tie_key, tie_order; docs/design/img-speed.md F13, FD2).  A planner that rates two
hosts the same (the same load so far, the same finish) breaks the tie by tie_key: the host's
class (class_rank: big first), then its heat (the cooler first), then its place in the
table, never by the table's order alone, so Chopin, the first row, no longer gets every
tie.  The table's order stays what lists keep (names, reports); nothing reads its first row
as the fleet host (that is the fleet role: guest.py first_host).

Command line (what hosts.sh wraps; exit 0 ok, 1 no such host, 2 usage or a bad table):
    hosts.py names [--all] [--default] [--role R] [--class C] [--arch A] [--field F] [--ties]
                   the names, one a line, in the table's order (--field: that field instead;
                   --ties: in tie_order, a tie's winner first)
    hosts.py get NAME FIELD [--all]
                   one field of NAME's row (NAME may be HOST.DOMAIN; a list: its
                   items, space-separated; null: an empty line)
    hosts.py phrase [--all]   the known names as "a, b, c or d", for messages
    hosts.py arch NAME        NAME's arch (amd64 when its row has none; a name in no row: amd64)
    hosts.py guest-arch GUEST  GUEST's arch (guest_arch)
    hosts.py job-prefix NAME [USER]
                              NAME's job_prefix, one word a line (nothing: no job_slice, or
                              a name in no row); USER default the row's ssh user
    hosts.py rust-env NAME    NAME's rust_env, VAR=VALUE a line (nothing: none, or a name in
                              no row)
    hosts.py limit NAME FIELD  NAME's limit FIELD (limits above; a name not in the table: the
                              default), for cmp-run.sh's BASE_GIB
    hosts.py holt-slots NAME  "MODE RAM SSD": NAME's holt_scratch and holt_slots, for
                              ht1-queue.sh (a name not in the table: ram 3 3)
    hosts.py check            the table checks: prints its path
"""

import json
import os
import re
import sys

ENV = "BKO_HOSTS_JSON"
TESTVM = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TABLE = os.path.join(TESTVM, "hosts.json")
FIELDS = ("name", "ssh", "ip", "host_key_alias", "slot_range", "stic_ports", "class", "roles", "default",
          "enabled", "arch", "job_slice", "rustup_home", "cargo_home", "cache_skip")
REQUIRED = ("name", "ssh", "slot_range", "stic_ports", "class", "roles", "default", "enabled")
# A host's limits and their defaults (the docstring): optional row fields, and the fields of
# the table's class_limits {CLASS: {FIELD: VALUE}}.
LIMITS = {"stic_slots": 3, "guest_slots": 3, "holt_jobs": 3, "base_gib": 6, "holt_disk_mode": False, "bs2_slots": 3,
          "max_wall_x": None, "scratch_mode": "ram", "ssd_floor_gib": 80, "holt_ram_slots": None,
          "holt_ssd_slots": None, "heat": 0, "hot_max": None, "xz_threads": 4}
SCRATCH_MODES = ("ram", "overflow", "ssd")
FIELDS += tuple(LIMITS)
# A host's architecture (its row's arch, else DEFAULT_ARCH), Debian's names; MACHINES maps
# uname -m's to them.  A guest's is in its name (guest_arch): GUEST_ARCH_SUFFIXES.
ARCHES = ("amd64", "arm64")
DEFAULT_ARCH = "amd64"
MACHINES = {"x86_64": "amd64", "amd64": "amd64", "aarch64": "arm64", "arm64": "arm64"}
GUEST_ARCH_SUFFIXES = {"-arm64": "arm64"}
# Optional fields' values when a row leaves them out (get, names --field).
FIELD_DEFAULTS = {"arch": DEFAULT_ARCH}
SLICE_RE = re.compile(r"[A-Za-z0-9_.:-]+\.slice\Z")
# The toolchain homes a row may name (rust_env): field -> environment variable.
RUST_HOMES = {"rustup_home": "RUSTUP_HOME", "cargo_home": "CARGO_HOME"}
HOME_RE = re.compile(r"/[A-Za-z0-9_.@+/-]*\Z")
NAME_RE = re.compile(r"[a-z][a-z0-9-]*\Z")
SSH_RE = re.compile(r"[A-Za-z0-9._-]+@[A-Za-z0-9._-]+\Z")
RANGE_RE = re.compile(r"(\d+)-(\d+)\Z")

_cache = {}
_good = {}           # path -> the last table read there that checked (load keeps it on a bad re-read)
stale_errors = {}    # path -> why load kept that table instead of the file as it is now


class HostsError(Exception):
    """The table can't be read, doesn't check, or has no such host."""


class TableError(HostsError):
    """The table can't be read or doesn't check."""


def path():
    """The table's path: BKO_HOSTS_JSON, else TESTVM/hosts.json."""
    return os.environ.get(ENV) or TABLE


def parse_range(s):
    """"LO-HI" -> (LO, HI), or None when it isn't one."""
    m = RANGE_RE.match(s) if isinstance(s, str) else None
    if not m or int(m.group(1)) > int(m.group(2)):
        return None
    return int(m.group(1)), int(m.group(2))


def limit_error(k, v):
    """Why V can't be limit K's value (a string), or None: it can."""
    if k == "holt_disk_mode":
        return None if type(v) is bool else "true or false"
    if k == "scratch_mode":
        return None if type(v) is str and v in SCRATCH_MODES else "one of " + ", ".join(SCRATCH_MODES)
    if k in ("holt_ram_slots", "holt_ssd_slots"):
        return None if v is None or (type(v) is int and 0 <= v <= 16) else "null, or a whole number, 0 to 16"
    if k == "ssd_floor_gib":
        return None if type(v) in (int, float) and 0 <= v <= 4096 else "a number of GiB, 0 to 4096"
    if k == "base_gib":
        return None if type(v) in (int, float) and 0 <= v <= 64 else "a number of GiB, 0 to 64"
    if k == "guest_slots":
        return None if type(v) is int and 1 <= v <= 3 else "1 to 3 (every check.sh's slot_take 3)"
    if k == "bs2_slots":
        return None if type(v) is int and 1 <= v <= 6 else "1 to 6 (BackShot2's seven ports 2943-2949, one left for a run by hand)"
    if k == "heat":
        return None if type(v) is int and 0 <= v <= 9 else "a whole number, 0 (cool) to 9"
    if k == "hot_max":
        return None if v is None or (type(v) is int and 50 <= v <= 110) else "null, or whole degrees C, 50 to 110"
    if k == "max_wall_x":
        return None if v is None or (type(v) in (int, float) and 0.5 <= v <= 10) else "null, or a number 0.5 to 10"
    return None if type(v) is int and 1 <= v <= 16 else "a whole number, 1 to 16"


def check_table(t):
    """The table's errors, a list of strings (empty: it checks)."""
    errs = []
    if not isinstance(t, dict):
        return ["the table is not a JSON object"]
    if t.get("v") != 1:
        errs.append(f"v is {t.get('v')!r}, not 1")
    classes, roles, rows = t.get("classes"), t.get("roles"), t.get("hosts")
    if not isinstance(classes, dict) or not classes:
        errs.append("classes: an object of class names")
        classes = {}
    if not isinstance(roles, dict):
        errs.append("roles: an object of role names")
        roles = {}
    cl = t.get("class_limits", {})
    if not isinstance(cl, dict):
        errs.append("class_limits: an object of {CLASS: {LIMIT: VALUE}}")
        cl = {}
    for c, lims in cl.items():
        if c not in classes:
            errs.append(f"class_limits: class {c!r}: one of {', '.join(classes)}")
        if not isinstance(lims, dict):
            errs.append(f"class_limits.{c}: an object of {{LIMIT: VALUE}}")
            continue
        for k, v in lims.items():
            if k not in LIMITS:
                errs.append(f"class_limits.{c}: no such limit {k!r} (limits: {', '.join(LIMITS)})")
            elif limit_error(k, v):
                errs.append(f"class_limits.{c}: {k} {v!r}: {limit_error(k, v)}")
    if not isinstance(rows, list) or not rows:
        return errs + ["hosts: a list of rows"]
    seen, ranges = set(), []
    for i, r in enumerate(rows):
        if not isinstance(r, dict):
            errs.append(f"hosts[{i}]: not an object")
            continue
        n = r.get("name")
        at = f"hosts[{i}] ({n})" if isinstance(n, str) else f"hosts[{i}]"
        for k in REQUIRED:
            if k not in r:
                errs.append(f"{at}: no {k}")
        for k in r:
            if k not in FIELDS:
                errs.append(f"{at}: no such field {k!r} (fields: {', '.join(FIELDS)})")
        if not isinstance(n, str) or not NAME_RE.match(n):
            errs.append(f"{at}: name {n!r}: lower-case letters, digits and -, a letter first")
        elif n in seen:
            errs.append(f"{at}: name {n} twice")
        else:
            seen.add(n)
        if "ssh" in r and not (isinstance(r["ssh"], str) and SSH_RE.match(r["ssh"])):
            errs.append(f"{at}: ssh {r['ssh']!r}: USER@HOST")
        for k in ("ip", "host_key_alias"):
            if r.get(k) is not None and not (isinstance(r[k], str) and r[k]):
                errs.append(f"{at}: {k}: a string or null")
        cs = r.get("cache_skip")              # vm-store relink's: guests this cache host doesn't link
        if cs is not None and not (isinstance(cs, list) and all(isinstance(g, str) and g for g in cs)):
            errs.append(f"{at}: cache_skip: a list of guest names, or null")
        sr = parse_range(r.get("slot_range"))
        if "slot_range" in r and sr is None:
            errs.append(f"{at}: slot_range {r['slot_range']!r}: \"LO-HI\", LO <= HI")
        if sr:
            for other, (lo, hi) in ranges:
                if sr[0] <= hi and lo <= sr[1]:
                    errs.append(f"{at}: slot_range {r['slot_range']} overlaps {other}'s")
            ranges.append((n, sr))
        sp = r.get("stic_ports")
        if "stic_ports" in r:
            if not (isinstance(sp, list) and len(sp) == 2 and all(type(p) is int for p in sp) and sp[0] <= sp[1]):
                errs.append(f"{at}: stic_ports {sp!r}: [LO, HI], LO <= HI")
            elif sr and not (sr[0] <= sp[0] and sp[1] <= sr[1]):
                errs.append(f"{at}: stic_ports {sp} outside slot_range {r['slot_range']}")
        if "class" in r and r["class"] not in classes:
            errs.append(f"{at}: class {r['class']!r}: one of {', '.join(classes)}")
        rl = r.get("roles")
        if "roles" in r:
            if not (isinstance(rl, list) and all(isinstance(x, str) for x in rl) and len(set(rl)) == len(rl)):
                errs.append(f"{at}: roles: a list of role names, each once")
            else:
                for x in rl:
                    if x not in roles:
                        errs.append(f"{at}: role {x!r}: one of {', '.join(roles)}")
        for k in ("default", "enabled"):
            if k in r and type(r[k]) is not bool:
                errs.append(f"{at}: {k}: true or false")
        if "arch" in r and r["arch"] not in ARCHES:
            errs.append(f"{at}: arch {r['arch']!r}: one of {', '.join(ARCHES)}")
        if r.get("job_slice") is not None and not (isinstance(r["job_slice"], str) and SLICE_RE.match(r["job_slice"])):
            errs.append(f"{at}: job_slice {r['job_slice']!r}: a systemd slice's name (NAME.slice) or null")
        for k in RUST_HOMES:
            v = r.get(k)
            if v is not None and not (isinstance(v, str) and HOME_RE.match(v) and "/../" not in v + "/"):
                errs.append(f"{at}: {k} {v!r}: an absolute path (no spaces, no ..) or null")
        for k in LIMITS:
            if k in r and limit_error(k, r[k]):
                errs.append(f"{at}: {k} {r[k]!r}: {limit_error(k, r[k])}")
        if r.get("default") is True and r.get("enabled") is False:
            errs.append(f"{at}: a default host must be enabled")
    if not any(isinstance(r, dict) and r.get("default") is True for r in rows):
        errs.append("no default host")
    return errs


def load(p=None):
    """The checked table at P (default path()), read once per path and mtime.  A re-read that
    fails (the file edited under a long run, e.g. a field this process's check doesn't know yet)
    keeps the last table this process read there; only a first read raises (stale_errors says
    why it was kept)."""
    p = p or path()
    try:
        st = os.stat(p)
        key = (p, st.st_mtime_ns, st.st_size)
        if key in _cache:
            return _cache[key]
        with open(p, encoding="utf-8") as f:
            t = json.load(f)
    except (OSError, ValueError) as e:
        if p in _good:
            stale_errors[p] = str(e)
            return _good[p]
        raise TableError(f"the host table {p}: {e}") from None
    errs = check_table(t)
    if errs:
        if p in _good:
            stale_errors[p] = "; ".join(errs)
            return _good[p]
        raise TableError(f"the host table {p}: " + "; ".join(errs))
    _cache[key] = _good[p] = t
    stale_errors.pop(p, None)
    return t


def rows(all_=False, table=None):
    """The rows in the table's order: the enabled ones, or every one."""
    t = table if table is not None else load()
    return [r for r in t["hosts"] if all_ or r["enabled"]]


def names(all_=False, default=None, role=None, cls=None, table=None, arch=None):
    """Names, in the table's order: enabled (all_: every row), default (None: either),
    with ROLE, of class CLS, of architecture ARCH (row_arch)."""
    return tuple(r["name"] for r in rows(all_, table)
                 if (default is None or r["default"] is default) and (role is None or role in r["roles"])
                 and (cls is None or r["class"] == cls) and (arch is None or row_arch(r) == arch))


def known(table=None):
    """What --hosts may name: every enabled host."""
    return names(table=table)


def defaults(table=None):
    """The hosts of a run without --hosts."""
    return names(default=True, table=table)


def with_role(role, table=None):
    return names(role=role, table=table)


def short(hostname):
    """chopin.local -> chopin."""
    return str(hostname).split(".")[0]


def phrase(ns):
    """("a", "b", "c") -> "a, b or c"."""
    ns = list(ns)
    return ", ".join(ns[:-1]) + " or " + ns[-1] if len(ns) > 1 else "".join(ns)


def find(name, all_=False, table=None):
    """NAME's row (NAME or NAME.DOMAIN), or None: not in the table (not enabled, unless all_)."""
    n = short(name)
    for r in rows(all_, table):
        if r["name"] == n:
            return r
    return None


def row(name, all_=False, table=None):
    """NAME's row; a HostsError names the known ones when there's none."""
    r = find(name, all_, table)
    if r is None:
        t = table if table is not None else load()
        if not all_ and find(name, True, t) is not None:
            raise HostsError(f"{short(name)} is not enabled in the host table (a reserved row)")
        raise HostsError(f"no such host {short(name)} (known: {', '.join(names(all_, table=t))})")
    return r


def host_class(name, table=None):
    """NAME's class, or None when it isn't a known host."""
    r = find(name, table=table)
    return r["class"] if r else None


def limits(name, table=None):
    """NAME's limits, {LIMIT: VALUE} for every one of LIMITS: its row's, else its class's
    (class_limits), else the default.  A name not in the table (a reserved row's included)
    gets its row's and class's still, a name in no row the defaults."""
    t = table if table is not None else load()
    r = find(name, True, t) or {}
    cls = (t.get("class_limits") or {}).get(r.get("class")) or {}
    return {k: r[k] if k in r else cls.get(k, d) for k, d in LIMITS.items()}


def limit(name, field, table=None):
    """One of NAME's limits (limits())."""
    if field not in LIMITS:
        raise HostsError(f"no such limit {field} (limits: {', '.join(LIMITS)})")
    return limits(name, table)[field]


def scratch_mode(name, table=None):
    """NAME's scratch_mode (SCRATCH_MODES); "ram" for a name in no row."""
    return limit(name, "scratch_mode", table)


def holt_slots(name, table=None):
    """(RAM, SSD): NAME's HoltTest slots, the jobs at once whose scratch is in the RAM disk and
    on the SSD in mode overflow: its holt_ram_slots and holt_ssd_slots, each holt_jobs when it
    is null and never more than holt_jobs (the total is holt_jobs's alone)."""
    lim = limits(name, table)
    n = int(lim["holt_jobs"])
    return tuple(n if lim[k] is None else min(int(lim[k]), n) for k in ("holt_ram_slots", "holt_ssd_slots"))


def holt_scratch(name, table=None):
    """NAME's scratch mode as ht1-queue.sh takes it (SCRATCH_MODES): its scratch_mode, but an
    "overflow" with no SSD slot is "ram" and one with no RAM slot is "ssd" (neither: "ram")."""
    mode = limit(name, "scratch_mode", table)
    if mode == "overflow":
        r, s = holt_slots(name, table)
        return "ram" if s == 0 else "ssd" if r == 0 else mode
    return mode


def disk_scratch(name, table=None):
    """Whether a job on NAME may put its scratch on the SSD: its mode (holt_scratch) is not
    "ram", or its holt_disk_mode is on (a line over the RAM-disk ceiling, the older rule)."""
    return holt_scratch(name, table) != "ram" or limits(name, table)["holt_disk_mode"] is True


def class_rank(name, table=None):
    """NAME's class's place in the table's classes (0 the first, the biggest: big 0, small 1);
    0 for a name in no row.  Placement prefers, on a host, the cells no host of a later class
    could take."""
    t = table if table is not None else load()
    r = find(name, True, t)
    return list(t["classes"]).index(r["class"]) if r else 0


def tie_key(name, table=None):
    """NAME's place when a planner rates hosts the same (F13): (class_rank, heat, its row's
    place in the table, its name), the smallest wins: a big host before a small one, then
    the cooler (its heat limit), then the table's order.  A name in no row (mac, a test's):
    after every row, then by name."""
    t = table if table is not None else load()
    n = short(name)
    order = [r["name"] for r in t["hosts"]]
    if n not in order:
        return (len(t["classes"]), 0, len(order), n)
    return (class_rank(n, t), limit(n, "heat", t), order.index(n), n)


def tie_order(ns, table=None):
    """NS sorted by tie_key: the host a tie goes to first."""
    t = table if table is not None else load()
    return sorted(ns, key=lambda h: tie_key(h, t))


def tie_first(ns, table=None):
    """The host of NS a tie goes to (tie_order's first), or None for none."""
    ns = list(ns)
    return tie_order(ns, table)[0] if ns else None


def row_arch(r):
    """A row's architecture: its arch, else DEFAULT_ARCH."""
    return r.get("arch") or DEFAULT_ARCH


def host_arch(name, table=None):
    """NAME's architecture (amd64, arm64): its row's (a reserved row's too), DEFAULT_ARCH when
    the row has none or NAME is in no row (every host was amd64 before the field)."""
    r = find(name, True, table)
    return row_arch(r) if r else DEFAULT_ARCH


def machine_arch(machine):
    """uname -m's machine (x86_64, aarch64) as an arch (amd64, arm64); None: not one of ARCHES."""
    return MACHINES.get(str(machine or "").strip().lower())


def guest_arch(guest):
    """A guest's architecture, by its name: arm64 for debian13-arm64 (GUEST_ARCH_SUFFIXES),
    DEFAULT_ARCH for every other.  A cell's or a queue line's variant (pop24+img,
    debian13-arm64+img) and a vms/ path's last part count as the guest's."""
    g = str(guest or "").rstrip("/").rsplit("/", 1)[-1].split("+", 1)[0]
    for suffix, a in GUEST_ARCH_SUFFIXES.items():
        if g.endswith(suffix):
            return a
    return DEFAULT_ARCH


def runs_on(guest, name, table=None):
    """Whether GUEST may run on host NAME: their architectures are the same."""
    return guest_arch(guest) == host_arch(name, table)


def job_slice(name, table=None):
    """NAME's job_slice (bko.slice), or None: none, or NAME in no enabled row."""
    r = find(name, table=table)
    return (r or {}).get("job_slice") or None


def job_prefix(name, user=None, table=None):
    """The words that start a heavy job (a guest's QEMU, cmp-run.sh's work) on NAME in its
    job_slice, as USER (default the row's ssh user) with that user's own groups (kvm among
    them: systemd-run's --uid keeps sudo's root group instead):
        sudo -n systemd-run --scope --quiet --slice=SLICE -- setpriv --reuid=USER
            --regid=USER --init-groups --reset-env --
    [] when NAME has no job_slice.  --reset-env clears the environment: a caller that needs
    its own puts env NAME=VALUE... after the prefix (vm-run does)."""
    s = job_slice(name, table)
    if not s:
        return []
    u = user or row(name, table=table)["ssh"].split("@", 1)[0]
    return ["sudo", "-n", "systemd-run", "--scope", "--quiet", f"--slice={s}", "--",
            "setpriv", f"--reuid={u}", f"--regid={u}", "--init-groups", "--reset-env", "--"]


def rust_env(name, table=None):
    """{VAR: PATH} of NAME's toolchain homes (RUST_HOMES: RUSTUP_HOME, CARGO_HOME) its row
    names; {} for none, or NAME in no enabled row.  A build there exports each one the
    caller hasn't set (build-round.sh, build-holt.sh, zig-tools.sh: hosts.sh's
    hosts_rust_env)."""
    r = find(name, table=table) or {}
    return {var: r[k] for k, var in RUST_HOMES.items() if r.get(k)}


def ssh(name, table=None):
    return row(name, table=table)["ssh"]


def addr(name, table=None):
    """The host part of NAME's ssh destination: chopin.local."""
    return ssh(name, table).split("@", 1)[1]


def slot_range(name, all_=False, table=None):
    """(LO, HI) of NAME's guest-slot range."""
    return parse_range(row(name, all_, table)["slot_range"])


def stic_ports(name, table=None):
    return tuple(row(name, table=table)["stic_ports"])


def ssh_fallback(name, table=None):
    """ssh arguments that reach NAME by its ip, known_hosts checking it as host_key_alias
    (["-o", "HostKeyAlias=ALIAS", "USER@IP"]); None when the row has no ip."""
    r = row(name, table=table)
    if not r.get("ip"):
        return None
    user = r["ssh"].split("@", 1)[0]
    alias = r.get("host_key_alias") or addr(name, table)
    return ["-o", f"HostKeyAlias={alias}", f"{user}@{r['ip']}"]


# --- the command line --------------------------------------------------------------------

def _value(v):
    if v is None:
        return ""
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, list):
        return " ".join(_value(x) for x in v)
    return str(v)


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    usage = ("usage: hosts.py names [--all] [--default] [--role R] [--class C] [--arch A] [--field F] [--ties] | "
             "get NAME FIELD [--all] | limit NAME FIELD | phrase [--all] | arch NAME | guest-arch GUEST | "
             "job-prefix NAME [USER] | rust-env NAME | holt-slots NAME | check")
    if not argv:
        print(usage, file=sys.stderr)
        return 2
    word, rest = argv[0], argv[1:]
    opts, pos = {}, []
    i = 0
    while i < len(rest):
        a = rest[i]
        if a in ("--all", "--default", "--ties"):
            opts[a] = True
        elif a in ("--role", "--class", "--field", "--arch"):
            if i + 1 >= len(rest):
                print(f"hosts.py: {a} needs a value", file=sys.stderr)
                return 2
            opts[a] = rest[i + 1]
            i += 1
        elif a.startswith("-"):
            print(f"hosts.py: no such option {a}\n{usage}", file=sys.stderr)
            return 2
        else:
            pos.append(a)
        i += 1
    try:
        t = load()
        if word == "names" and not pos:
            f = opts.get("--field", "name")
            if f not in FIELDS:
                print(f"hosts.py: no such field {f} (fields: {', '.join(FIELDS)})", file=sys.stderr)
                return 2
            if opts.get("--arch") is not None and opts["--arch"] not in ARCHES:
                print(f"hosts.py: no such arch {opts['--arch']} (arches: {', '.join(ARCHES)})", file=sys.stderr)
                return 2
            ns = names(opts.get("--all", False), True if opts.get("--default") else None,
                       opts.get("--role"), opts.get("--class"), table=t, arch=opts.get("--arch"))
            for n in (tie_order(ns, t) if opts.get("--ties") else ns):
                print(_value(row(n, True, t).get(f, FIELD_DEFAULTS.get(f))))
            return 0
        if word == "get" and len(pos) == 2 and not set(opts) - {"--all"}:
            if pos[1] not in FIELDS:
                print(f"hosts.py: no such field {pos[1]} (fields: {', '.join(FIELDS)})", file=sys.stderr)
                return 2
            print(_value(row(pos[0], opts.get("--all", False), t).get(pos[1], FIELD_DEFAULTS.get(pos[1]))))
            return 0
        if word == "arch" and len(pos) == 1 and not opts:
            print(host_arch(pos[0], t))
            return 0
        if word == "guest-arch" and len(pos) == 1 and not opts:
            print(guest_arch(pos[0]))
            return 0
        if word == "job-prefix" and len(pos) in (1, 2) and not opts:
            for w in job_prefix(pos[0], pos[1] if len(pos) == 2 else None, t):
                print(w)
            return 0
        if word == "rust-env" and len(pos) == 1 and not opts:
            for k, v in rust_env(pos[0], t).items():
                print(f"{k}={v}")
            return 0
        if word == "limit" and len(pos) == 2 and not opts:
            if pos[1] not in LIMITS:
                print(f"hosts.py: no such limit {pos[1]} (limits: {', '.join(LIMITS)})", file=sys.stderr)
                return 2
            print(_value(limit(pos[0], pos[1], t)))
            return 0
        if word == "holt-slots" and len(pos) == 1 and not opts:
            print(holt_scratch(pos[0], t), *holt_slots(pos[0], t))
            return 0
        if word == "phrase" and not pos:
            print(phrase(names(opts.get("--all", False), table=t)))
            return 0
        if word == "check" and not pos and not opts:
            print(path())
            return 0
    except HostsError as e:
        print(f"hosts.py: {e}", file=sys.stderr)
        return 2 if isinstance(e, TableError) else 1
    print(usage, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main())
