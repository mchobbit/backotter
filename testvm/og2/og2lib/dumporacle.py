"""S4a's dump oracle and the stack oracle (ottergrind2.md §4.4; P7's md/LVM half, §4.2), on what the
fault guest sent back.  Pure: JSON and text in, raw findings out.

Dump over a failing disk (judge_dump): no exit 101 (a panic: a crash finding, its report parsed by
sig.py), no hang past 120 s (a crash of class timeout); exit 0: the dump equals the disk's
fault-free dump (volatile keys left out), or names the read failure; else a coded failure (a
non-zero exit with an error said).  A dump that exits 0, differs and names no failure is
`silent-wrong`; a failure with nothing said or a signal's exit is `uncoded-failure`.

How the dump names a read failure (§14 Open 1, "how: checked in OG2-7"): no field of its own
exists today, so the oracle accepts any warning (the dump's `warnings`) or standard-error line
that matches READ_FAILURE (an I/O error, EIO, os error 5, a read that failed or came up short)
or names the faulted device.  The farm run's first findings say whether that is too loose.

Damaged stacks and P7 (check_stack): every md entry of the dump (any object with `raid_disks`)
whose UUID is an array's agrees with `mdadm --detail`/`--examine` on raid_disks and level;
every array mdadm reports is in the dump; every VG entry (an object with `extent_size_bytes`)
agrees with `vgs` on the extent size; every VG vgs reports is in the dump.  Findings are oracle
findings {oracle mdadm|vgs, path md.FIELD|lvm.FIELD, class, module probe::md|probe::lvm}.
"""

import json
import re

VOLATILE = ("generated", "created", "time", "timestamp", "uptime", "boot_id", "duration_ms", "dumped_at", "host")
READ_FAILURE = re.compile(r"(?i)input/output error|\beio\b|os error 5\b|read (?:error|fail|short)|"
                          r"short read|couldn'?t read|could not read|unreadable|i/o error")
PROGRAM = "bko-holt dump"


def normalize(o):
    """O without VOLATILE keys and `warnings` (compared on their own; `restore_refused` repeats some), recursively."""
    if isinstance(o, dict):
        return {k: normalize(v) for k, v in o.items() if k not in VOLATILE and k not in ("warnings", "restore_refused")}
    if isinstance(o, list):
        return [normalize(x) for x in o]
    return o


def first_diff(a, b, path=""):
    """The path of the first difference of A and B (None: equal)."""
    if type(a) is not type(b):
        return path or "."
    if isinstance(a, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a or k not in b:
                return f"{path}.{k}" if path else k
            d = first_diff(a[k], b[k], f"{path}.{k}" if path else k)
            if d:
                return d
        return None
    if isinstance(a, list):
        for i, (x, y) in enumerate(zip(a, b)):
            d = first_diff(x, y, f"{path}[{i}]")
            if d:
                return d
        return f"{path}[{min(len(a), len(b))}]" if len(a) != len(b) else None
    return None if a == b else (path or ".")


def entry_kind(path):
    """The first differing entry's kind, for the SIG: the path's first named part, digits gone."""
    if not path:
        return None
    head = re.split(r"[.\[]", path.lstrip("."), maxsplit=1)[0]
    return re.sub(r"\d+", "N", head) or None


def warnings_of(dump):
    """The dump's warnings (top level, as dump writes them, and any a disk or entry carries)."""
    out = []
    for o in walk(dump):
        w = o.get("warnings")
        if isinstance(w, list):
            out += [x if isinstance(x, str) else json.dumps(x, sort_keys=True) for x in w]
        elif w:
            out.append(str(w))
    return out


def names_failure(dump, err, device=None):
    """True when the dump's warnings or standard error name a read failure (READ_FAILURE) or DEVICE."""
    texts = warnings_of(dump) + (err or "").splitlines()
    return any(READ_FAILURE.search(t) or (device and device in t) for t in texts)


def judge_dump(clean, faulted_text, rc, err, hung, fault_kind, device=None, case_rel=None):
    """(verdict, [raw findings]) of one faulted dump.  CLEAN: the fault-free dump (a dict),
    FAULTED_TEXT its stdout, RC its exit, ERR its stderr, HUNG: killed at DUMP_TIMEOUT_S.
    verdict: equal | named | coded | silent-wrong | uncoded | crash | hang."""
    base = {"input": case_rel, "target": "dump.failing-disk"}
    if hung:
        return "hang", [dict(base, kind="crash", fields={"class": "timeout", "message":
                                                           f"bko-holt dump hung past 120 s under a {fault_kind} fault",
                                                           "frames": []},
                             summary=f"bko-holt dump hung past 120 s under {fault_kind}",
                             excerpt=(err or "")[-3000:])]
    if rc == 101 or "panicked at" in (err or ""):
        return "crash", [dict(base, kind="crash", report=err or "", summary=((err or "").strip().splitlines() or
                                                                               ["exit 101"])[0][:200])]
    if rc != 0:
        said = bool((err or "").strip()) and 0 < rc < 64
        if said:
            return "coded", []
        return "uncoded", [dict(base, kind="fault", fields={"fault": fault_kind, "program": PROGRAM,
                                                            "operation": "dump", "outcome": "uncoded-failure",
                                                            "error": f"exit {rc}", "entry_kind": None,
                                                            "fsmeta_kind": None},
                                summary=f"bko-holt dump exit {rc} under {fault_kind}, nothing said",
                                excerpt=(err or "")[-3000:])]
    try:
        faulted = json.loads(faulted_text)
    except ValueError:
        return "silent-wrong", [dict(base, kind="fault", fields={"fault": fault_kind, "program": PROGRAM,
                                                                 "operation": "dump", "outcome": "silent-wrong",
                                                                 "error": "not-json", "entry_kind": None,
                                                                 "fsmeta_kind": None},
                                     summary=f"bko-holt dump exit 0 under {fault_kind}, its output not JSON",
                                     excerpt=(faulted_text or "")[:2000])]
    d = first_diff(normalize(clean), normalize(faulted))
    if d is None:
        return "equal", []
    if names_failure(faulted, err, device):
        return "named", []
    return "silent-wrong", [dict(base, kind="fault", fields={"fault": fault_kind, "program": PROGRAM,
                                                             "operation": "dump", "outcome": "silent-wrong",
                                                             "error": None, "entry_kind": entry_kind(d),
                                                             "fsmeta_kind": None},
                                 summary=f"bko-holt dump exit 0 under {fault_kind}: differs from the fault-free "
                                         f"dump at {d}, names no read failure",
                                 excerpt=f"first difference: {d}\nwarnings: {warnings_of(faulted)[:5]}")]


def judge_run(rc, err, hung, what, case_rel=None):
    """(verdict, [raw findings]) of a dump with no fault-free twin (a damaged stack, P7): no panic,
    no hang, exit 0 or a coded failure."""
    if hung or rc == 101 or "panicked at" in (err or ""):
        v, f = judge_dump({}, "{}", rc, err, hung, what, case_rel=case_rel)
        for x in f:
            x["target"] = what
        return v, f
    if rc not in (0,) and not ((err or "").strip() and 0 < rc < 64):
        return "uncoded", [{"kind": "fault", "input": case_rel, "target": what,
                            "fields": {"fault": what, "program": PROGRAM, "operation": "dump",
                                       "outcome": "uncoded-failure", "error": f"exit {rc}", "entry_kind": None,
                                       "fsmeta_kind": None},
                            "summary": f"bko-holt dump exit {rc} ({what}), nothing said",
                            "excerpt": (err or "")[-3000:]}]
    return ("ok" if rc == 0 else "coded"), []


# --- the stack oracle ----------------------------------------------------------------------------

def walk(o):
    """Every dict in O, depth first."""
    if isinstance(o, dict):
        yield o
        for v in o.values():
            yield from walk(v)
    elif isinstance(o, list):
        for v in o:
            yield from walk(v)


def hexid(u):
    h = re.sub(r"[^0-9a-f]", "", str(u or "").lower())
    return h if len(h) >= 16 else None


def _int(v):
    try:
        return int(str(v).strip().rstrip("Bb"))
    except (TypeError, ValueError):
        return None


def _level(v):
    v = str(v or "").lower()
    return v if v.startswith("raid") or not v else ("raid" + v if v.isdigit() else v)


def ofinding(oracle, path, cls, module, detail, what, case_rel):
    return {"kind": "oracle", "input": case_rel, "target": what,
            "fields": {"oracle": oracle, "path": path, "class": cls, "module": module},
            "summary": f"{path}: {detail}"[:300],
            "excerpt": f"OG2-FINDING oracle={oracle} path={path} class={cls} module={module}: {detail}"}


def check_stack(dump, query, what, case_rel=None, only_md=None, only_vg=None):
    """[raw oracle findings]: DUMP's md arrays and VGs against QUERY (the guest's mdadm/vgs JSON,
    faults.QUERY_PY).  ONLY_MD (UUID hexes) and ONLY_VG (names) narrow what must be in the dump
    (the case's own; None: every one)."""
    out = []
    arrays = {}
    for dev, d in sorted((query.get("detail") or {}).items()):
        u = hexid(d.get("MD_UUID"))
        if u:
            arrays[u] = {"dev": dev, "level": _level(d.get("MD_LEVEL")), "devices": _int(d.get("MD_DEVICES")),
                         "metadata": d.get("MD_METADATA"), "degraded": _int(d.get("MD_DEGRADED")) or 0}
    for mem, e in sorted((query.get("examine") or {}).items()):
        u = hexid(e.get("MD_UUID"))
        if u and u not in arrays:
            arrays[u] = {"dev": mem, "level": _level(e.get("MD_LEVEL")), "devices": _int(e.get("MD_DEVICES")),
                         "metadata": e.get("MD_METADATA"), "degraded": 0}
    seen = set()
    for o in walk(dump):
        if "raid_disks" not in o:
            continue
        u = hexid(o.get("uuid") or o.get("md_uuid") or o.get("array_uuid"))
        a = arrays.get(u) if u else None
        if not a:
            continue
        seen.add(u)
        cls = f"{a['level'] or 'md'}-{a['metadata'] or '?'}" + ("-degraded" if a["degraded"] else "")
        rd = _int(o.get("raid_disks"))
        if a["devices"] is not None and rd != a["devices"]:
            out.append(ofinding("mdadm", "md.raid_disks", cls, "probe::md",
                                f"dump {rd}, mdadm {a['devices']} ({a['dev']})", what, case_rel))
        lv = o.get("level")
        if lv is not None and a["level"] and _level(lv) != a["level"]:
            out.append(ofinding("mdadm", "md.level", cls, "probe::md",
                                f"dump {lv!r}, mdadm {a['level']!r} ({a['dev']})", what, case_rel))
    for u, a in sorted(arrays.items()):
        if u not in seen and (only_md is None or u in only_md):
            out.append(ofinding("mdadm", "md.missing", f"{a['level'] or 'md'}-{a['metadata'] or '?'}", "probe::md",
                                f"{a['dev']} ({u[:8]}) is in no md entry of the dump", what, case_rel))
    vgs = {v.get("vg_name"): v for v in query.get("vgs") or () if v.get("vg_name")}
    vseen = set()
    for o in walk(dump):
        if "extent_size_bytes" not in o:
            continue
        name = o.get("name") or o.get("vg_name")
        v = vgs.get(name)
        if not v:
            continue
        vseen.add(name)
        want, got = _int(v.get("vg_extent_size")), _int(o.get("extent_size_bytes"))
        if want is not None and got != want:
            out.append(ofinding("vgs", "lvm.extent_size", f"{want // (1 << 20) if want else 0}MiB", "probe::lvm",
                                f"dump {got}, vgs {want} ({name})", what, case_rel))
    for n in sorted(vgs):
        if n not in vseen and (only_vg is None or n in only_vg):
            out.append(ofinding("vgs", "lvm.missing", "vg", "probe::lvm", f"VG {n} is in no entry of the dump",
                                what, case_rel))
    return out
