#!/usr/bin/env python3
"""The shape of bko-holt's --json documents and events (holt-json.md), one
checker for both sides (RT10h): bko-holt's golden documents, the fake's
scenarios (fake-bko-holt) and every recorded run go through it, so the fake
can't drift from bko-holt.

    holt_schema.py [--quiet] PATH...

Each PATH is a file or a directory:

  - a document (`bko-holt-plan`, `-status`, `-stick`, `-stick-copy`,
    `-luks-headers`, `-snapshot-layout`, `-recovery`, `-error`, `-api`, and
    a dump's `keyboard` and `time` sections, `bko-holt`): one JSON
    value, on one line or pretty-printed (a golden's `version` VERSION lets
    GENERATED and PLAN_SHA256 stand in for the run's own);
  - an events stream (a file named `events` or `*.events`/`*.ndjson`): one
    JSON object a line, from `start` to `end`, or one `bko-holt-error`
    document alone; a scenario's `sleep`, `delay` and `#` lines are the
    fake's and skipped;
  - a directory: every plan.json and status.json under it, every *.json in a
    directory whose name ends in `-json` (holt/tests/fixtures/status-json),
    and every fake scenario call (a directory with an `argv`): its `stdout`
    as a document and its `events` as a stream.  A call with a file named
    `invalid` must fail the check, with that file's words (its first line)
    in the reason: a fixture that is wrong on purpose (demo-schema).

It knows every document's and event's required fields and their types; a
field it doesn't know is allowed (readers skip them), an event it doesn't
know is not (it is a typo, or the checker is behind bko-holt).  Exit 0 when
everything is as it should be, 1 when anything isn't, 2 for bad usage.

Python's stdlib only.
"""

import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

# The first bko-holt that writes schema 1 of the protocol (RT10a-RT10g
# landed while main's version was 0.2.6): a recorded run's start.version
# older than this can't be one of its runs.
MIN_VERSION = (0, 2, 6)
SCHEMA = 1
STAGES = ("partition", "assemble", "format", "mount", "restore", "boot", "snapshots", "close", "open")
ERROR_CODES = ("bad_args", "no_commit", "layout_unreadable", "layout_not_json", "layout_refused",
               "arch_mismatch", "schema_unknown", "json_not_here", "out_unsafe",
               # stick --copy's refusals (exit 1; holt-json.md, open question 8)
               "config_not_ok", "no_such_machine", "two_machines", "machine_not_ok", "no_layout", "copy_failed",
               # luks-headers' (exit 1; open question 12)
               "header_fetch_failed", "header_mismatch",
               # snapshot-layout's (exit 1; open question 15)
               "no_system_json", "system_fetch_failed", "system_refused")
FAILURE_CODES = ("cmd_failed", "wrong_passphrase", "archiver_failed", "efi_vars", "readback_failed",
                 "not_done_after", "no_restored_tree", "commit_refused", "write_failed", "snapshots_failed", "lock_held",
                 "internal")
STATES = ("done", "partly", "not_done", "nothing", "unknown")
KINDS = ("run", "write", "check", "note")
# A golden's stand-ins (holt/tests/plan_json.rs replaces these).
GOLDEN = {"version": "VERSION", "generated": "GENERATED", "sha256": "PLAN_SHA256"}


# ---- types ------------------------------------------------------------------

class Opt:
    """A field that may be left out."""
    def __init__(self, t):
        self.t = t


class Or:
    def __init__(self, *ts):
        self.ts = ts


class List:
    def __init__(self, t):
        self.t = t


class Obj:
    """An object: FIELDS each required (Opt: may be left out), any other
    key allowed; VALUES, when given, the type of every value (a map)."""
    def __init__(self, fields=None, values=None):
        self.fields = fields or {}
        self.values = values


class Enum:
    def __init__(self, *vs):
        self.vs = vs


class Const:
    def __init__(self, v):
        self.v = v


class Re:
    """A string matching PATTERN; GOLDEN_KEY's stand-in too in a golden."""
    def __init__(self, pattern, what, golden_key=None):
        self.re = re.compile(pattern)
        self.what = what
        self.golden_key = golden_key


STR, INT, NUM, BOOL, NULL, ANY = "str", "int", "num", "bool", "null", "any"
STAMP = Re(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$", "an RFC 3339 UTC time", "generated")
VERSION = Re(r"^\d+\.\d+\.\d+", "a version", "version")
SHA = Re(r"^[0-9a-f]{64}$", "a SHA-256 in hex", "sha256")
S_ = Or(STR, NULL)
I_ = Or(INT, NULL)
B_ = Or(BOOL, NULL)


class Ctx:
    def __init__(self, golden=False, events=False):
        self.golden = golden
        # In an event, any long string may be given as {"bytes", "sha256"}
        # (holt-json.md, "Common rules").
        self.events = events


def tname(v):
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "a boolean"
    if isinstance(v, int):
        return "an integer"
    if isinstance(v, float):
        return "a number"
    if isinstance(v, str):
        return "a string"
    if isinstance(v, list):
        return "a list"
    return "an object"


def bounded(v):
    return isinstance(v, dict) and set(v) == {"bytes", "sha256"} and isinstance(v["bytes"], int) \
        and isinstance(v["sha256"], str) and SHA.re.match(v["sha256"]) is not None


def check(v, t, path, errs, ctx):
    """Append to ERRS what is wrong with V as T, at PATH."""
    if isinstance(t, Or):
        tries = []
        for x in t.ts:
            e = []
            check(v, x, path, e, ctx)
            if not e:
                return
            tries.append(e)
        errs.append(min(tries, key=len)[0] if len(tries) == 1 else "%s: %s, not one of its types (%s)" % (path, tname(v), "; ".join(e[0] for e in tries)))
        return
    if t == ANY:
        return
    if t == STR:
        if not (isinstance(v, str) or (ctx.events and bounded(v))):
            errs.append("%s: %s, not a string" % (path, tname(v)))
        return
    if t == INT:
        if not (isinstance(v, int) and not isinstance(v, bool)):
            errs.append("%s: %s, not an integer" % (path, tname(v)))
        return
    if t == NUM:
        if not (isinstance(v, (int, float)) and not isinstance(v, bool)):
            errs.append("%s: %s, not a number" % (path, tname(v)))
        return
    if t == BOOL:
        if not isinstance(v, bool):
            errs.append("%s: %s, not a boolean" % (path, tname(v)))
        return
    if t == NULL:
        if v is not None:
            errs.append("%s: %s, not null" % (path, tname(v)))
        return
    if isinstance(t, Const):
        if v != t.v or type(v) is not type(t.v):
            errs.append("%s: %s, not %s" % (path, json.dumps(v)[:60], json.dumps(t.v)))
        return
    if isinstance(t, Enum):
        if not isinstance(v, str) or v not in t.vs:
            errs.append("%s: %s, not one of %s" % (path, json.dumps(v)[:60], ", ".join(t.vs)))
        return
    if isinstance(t, Re):
        if ctx.golden and t.golden_key and v == GOLDEN[t.golden_key]:
            return
        if not isinstance(v, str) or not t.re.match(v):
            errs.append("%s: %s, not %s" % (path, json.dumps(v)[:80], t.what))
        return
    if isinstance(t, List):
        if not isinstance(v, list):
            errs.append("%s: %s, not a list" % (path, tname(v)))
            return
        for i, x in enumerate(v):
            check(x, t.t, "%s[%d]" % (path, i), errs, ctx)
        return
    if isinstance(t, Obj):
        if not isinstance(v, dict):
            errs.append("%s: %s, not an object" % (path, tname(v)))
            return
        for k, ft in t.fields.items():
            opt = isinstance(ft, Opt)
            if k not in v:
                if not opt:
                    errs.append("%s: no %r" % (path, k))
                continue
            check(v[k], ft.t if opt else ft, "%s.%s" % (path, k), errs, ctx)
        if t.values is not None:
            for k, x in v.items():
                check(x, t.values, "%s.%s" % (path, k), errs, ctx)
        return
    raise AssertionError("unknown type %r" % (t,))


# ---- the documents ----------------------------------------------------------

def header(fmt, **more):
    f = {"format": Const(fmt), "schema": Const(SCHEMA), "version": VERSION, "generated": STAMP, "dry_run": BOOL}
    f.update(more)
    return Obj(f)


CODED = Obj({"code": STR, "text": STR})

ERROR = header("bko-holt-error", exit=INT, code=Enum(*ERROR_CODES), text=STR)

# dump_schemas: Opt, as recordings from before 2026-11-26 (holt-json.md's open
# question 11) don't carry it; the marker's is null when it names none.
API = header("bko-holt-api", documents=Obj(values=List(INT)), dump_schemas=Opt(List(INT)), features=List(STR),
             platform=Obj({"os": STR, "arch": STR}), run_dir=STR, no_commit=BOOL)

DISK = {"node": STR, "path": STR, "by_id": S_, "size_bytes": INT, "model": S_, "serial": S_, "wwid": S_,
        "sector": INT, "transport": S_, "removable": B_, "unread": Opt(STR)}
CONTENT = Obj({"dev": STR, "type": S_, "label": S_, "size_bytes": I_, "used_bytes": I_})
# fill, grow's mount_stays and unused_bytes: Opt, as recordings from before
# the RT10n review fixes don't carry them; grow.lv (holt-json.md's open
# question 37, --fit SRC=fill-lv) likewise.
SIZE = Obj({"source": STR, "verdict": STR, "fit_pct": I_, "change_pct": Or(NUM, NULL), "partition": S_,
            "mount": S_, "old_bytes": I_, "new_bytes": I_, "used_bytes": I_, "margin_bytes": I_,
            "needed_bytes": I_, "most_bytes": I_, "data_fits": B_, "reason": S_, "fill": Opt(BOOL),
            "grow": Or(NULL, Obj({"possible": BOOL, "to_bytes": I_, "why": S_, "mount_stays": Opt(S_),
                                  "unused_bytes": Opt(INT),
                                  "lv": Opt(Or(NULL, Obj({"possible": BOOL, "name": S_, "mount": S_, "old_bytes": I_,
                                                          "to_bytes": I_, "why": S_, "luks": BOOL})))})), "why": S_})
TARGET = Obj(dict(DISK, matched_by=Enum("map", "wwid", "serial"), same_identity=BOOL, blank=BOOL,
                  contents=List(CONTENT), ours=BOOL, recorded=BOOL, erase=BOOL, will_erase=BOOL,
                  writes=List(STR), size=Or(NULL, SIZE)))
CANDIDATE = Obj(dict(DISK, serial_shared=BOOL, target_of=S_, ours=BOOL, blank=BOOL, contents=List(CONTENT),
                     refused=Or(NULL, CODED), erase_needed=BOOL, sizes=List(SIZE)))
SOURCE_DISK = Obj({"name": STR, "size_bytes": I_, "model": S_, "serial": S_, "wwid": S_, "sector": I_, "table": S_,
                   "mounts": List(STR),
                   # Opt: recordings from before 2026-12-28 don't carry it.
                   "system": Opt(BOOL),
                   "largest": Or(NULL, Obj({"partition": STR, "size_bytes": INT, "holds": S_, "mount": S_, "used_bytes": I_}))})
KEY = Obj({"group": STR, "kind": Enum("luks", "luks_kept_header", "zfs", "geli", "softraid"), "names": List(STR),
           "devices": List(STR), "holds": List(STR),
           "unlock": Enum("passphrase", "old_passphrase", "temporary", "key_file_elsewhere"),
           "given": BOOL, "new_ok": BOOL, "min_bytes": INT, "max_bytes": INT, "shared_at_boot": BOOL})
PLAN_CMD = Obj({"kind": Enum(*KINDS), "argv": List(STR), "env": List(List(STR)), "why": S_, "path": S_, "dev": S_,
                "stdin": S_, "stdin_bytes": I_, "stdin_sha256": Or(SHA, NULL), "private": BOOL, "archiver": BOOL})
PLAN = header(
    "bko-holt-plan",
    ok=BOOL, exit=INT, plan_sha256=Or(SHA, NULL),
    layout=Obj({"path": STR, "sha256": SHA}),
    args=List(STR),
    source=Obj({"hostname": S_, "os": Obj({"id": S_, "version_id": S_, "name": S_}), "family": STR, "arch": S_,
                "boot_mode": S_, "loader": S_, "generated": S_, "dmi_uuid": S_, "reformat_possible": BOOL}),
    here=Obj({"dmi_uuid": S_, "boot_mode": S_, "efivars": B_, "arch": STR, "privileged": BOOL, "same_machine": BOOL}),
    disks=List(Obj({"source": SOURCE_DISK, "target": Or(NULL, TARGET)})),
    candidates=List(CANDIDATE),
    erase=List(STR),
    keys=List(KEY),
    tokens=List(Obj({"container": STR, "kind": S_})),
    reformat=List(Obj({"mount": STR, "type": S_, "to": Obj(values=Or(NULL, Obj({"code": STR, "reason": STR, "text": STR})))})),
    # pct: --fit-largest's or --fit's percentage, "fill" or "fill-lv"; flag
    # the one given (RT10n: Opt, as older recordings have neither); lv: the
    # LV fill-lv grew (open question 37), null for any other flag.
    fit=List(Obj({"disk": STR, "target": STR, "pct": Opt(Or(INT, Const("fill"), Const("fill-lv"))),
                  "flag": Opt(Re(r"^--fit(-largest \d+| \S+=(\d+|fill|fill-lv))$", "a fit flag")),
                  "lv": Opt(Or(NULL, Obj({"name": STR, "mount": S_, "what": STR, "old_bytes": INT, "new_bytes": INT})))})),
    problems=List(CODED), notes=List(CODED),
    stages=List(Obj({"name": Enum(*STAGES), "commands": List(PLAN_CMD)})),
    # open question 38: what --only open would run (Opt: older recordings).
    open=Opt(List(PLAN_CMD)),
    text=STR)

REST = Opt(Const(True))
# btrfs snapshots that aren't restored, or not completely: the path in the btrfs
# (null: something of all of them), what kind of lack it is (not-made-yet: the
# snapshots stage, after boot, makes it), its place in the
# restored tree if its files aren't there, the files beside it that went with it,
# the name of what could be restored of it, where that tree shows that, and why.
# rest: it is no snapshot, but of what no mount of the btrfs showed (the path /: the
# top level's own files).
MISSING = List(Obj({"path": S_, "state": Enum("incomplete", "inexact", "not-in-backup", "not-made-yet"), "at": S_, "gone": List(STR),
                    "kept_as": S_, "kept_at": S_, "text": STR, "rest": REST}))
STATUS = header(
    "bko-holt-status",
    exit=INT, target=STR,
    stages=List(Obj({"name": Enum(*STAGES), "state": Enum(*STATES), "why": STR})),
    next=Or(Enum(*STAGES), NULL), all_done=BOOL,
    # snapshot: the one this session's copy there is of (older recordings
    # have none).
    marks=Obj({"partitioned": List(STR), "restore_started": BOOL, "restore_complete": BOOL, "boot": BOOL,
               "snapshot": Opt(S_)}),
    targets=List(Obj({"source": STR, "node": STR, "ours": BOOL, "same_identity": BOOL, "recorded": BOOL,
                      "resumable": Opt(BOOL)})),
    temporary_keys=List(Obj({"name": STR, "kept": BOOL})),
    # stages: what Go on runs, each --only STAGE --commit (RT10o; a
    # bko-holt before it leaves it out).
    resume=Obj({"go_on": BOOL, "why": List(STR), "stages": Opt(List(Enum(*STAGES))), "ask_again": Opt(BOOL)}),
    # The btrfs snapshots this session's restore couldn't make; left out when
    # there are none.
    snapshots_missing=Opt(MISSING),
    # Load's own files in the restored tree, until its close stage; left out
    # when there are none.
    own_files=Opt(List(STR)),
    open=Obj({"containers": List(Obj({"source": STR, "node": STR})), "pools": List(STR), "mounted": List(STR)}),
    problems=List(CODED),
    bystanders=Opt(List(Obj({"disk": STR, "flag": Enum("--only-disk", "--exclude-disk"), "about": STR}))))

# bko-holt stick --json (RT10k): the config partition and its machines.
UUID = re.compile(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")
CONFIG_STATES = ("ok", "missing", "damaged", "two_sticks", "unreadable")
MACHINE_STATES = ("ok", "checksum_bad", "checksum_missing", "schema_unknown", "unreadable")
# A machine's layout (holt-json.md's open question 18), and the codes of
# layout_left_out that bko-holt passes on (stick.rs's LAYOUT_LEFT_OUT_CODES).
LAYOUT_STATES = ("present", "left_out", "none")
LEFT_OUT_CODES = ("system_too_big", "stick_full")
# The most of a system.json a stick's bko-holt reads (stick.rs's SYSTEM_MAX).
SYSTEM_MAX = 64 << 20
# Where the same codes are kept in the sources, checked against
# LEFT_OUT_CODES when this runs from a whole tree (open question 18's
# review): (file from the tree's top, the constant's name).
CODE_LISTS = (("holt/src/stick.rs", "LAYOUT_LEFT_OUT_CODES"), ("rescue/src/app/stick.rs", "LEFT_OUT_CODES"))
# A machine's layouts_since as bko-holt passes it on (stick.rs's
# is_utc_stamp; open question 22): whole seconds, UTC.
UTC_STAMP = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")
# The dump's keyboard and time sections (holt-json.md, "The dump's new facts
# (J15)"; RT10l): every field is there, each may be null.  A stick's row
# passes system.json's own on (the backup tool's, with at_setup filled) or,
# until it writes them, the dump's in its layout; recordings and fixtures
# from before RT10l may give a part of one, so a row's fields are Opt.
XKB_PAIR = Obj({"layout": STR, "variant": S_})
PROMPT_WHERE = ("initramfs", "grub", "loader", "boot", "system", "plymouth", "none")
KEYBOARD_FIELDS = {
    "console": Or(NULL, Obj({"source": S_, "native": S_, "cmdline": S_})),
    "boot_prompt": Or(NULL, Obj({"where": Enum(*PROMPT_WHERE), "builder": S_, "native": S_, "us_fallback": B_,
                                 "why": S_, "xkb": Opt(Or(NULL, XKB_PAIR))})),
    # prompts: each container a start-up prompt asks the passphrase of, at
    # each prompt (holt-json.md's open question 34); null with no / in the
    # dump.  Opt: dumps from before it have none.
    "prompts": Opt(Or(NULL, List(Obj({"kind": Enum("luks", "zfs", "geli", "softraid"), "name": S_, "uuid": S_,
                                       "device": S_, "where": Enum(*PROMPT_WHERE),
                                       "xkb": Or(NULL, XKB_PAIR)})))),
    "xkb": Or(NULL, Obj({"source": S_, "model": S_, "layout": S_, "variant": S_, "options": S_})),
    "desktop": Or(NULL, List(Obj({"source": STR, "layouts": List(XKB_PAIR)}))),
    # at_setup: the backup tool's (the layout when the repository password
    # was typed, or "ssh"); always null in a dump.
    "at_setup": Or(NULL, STR, XKB_PAIR),
    "canonical": Or(NULL, Obj({"layout": STR, "variant": S_, "from": Enum("xkb", "console")})),
    "notes": List(STR)}
TIME_FIELDS = {
    "zone": S_, "zone_from": Enum("symlink", "hint-file", "content-match", "none"), "zone_file": S_,
    "posix_rule": S_, "utc_offset_seconds": I_, "abbreviation": S_, "measured_at": STAMP,
    "rtc": Enum("utc", "local", "unknown"), "rtc_from": S_}
KEYBOARD = Obj(KEYBOARD_FIELDS)
TIME = Obj(TIME_FIELDS)
KEYBOARD_ROW = Obj({k: Opt(t) for k, t in KEYBOARD_FIELDS.items()})
TIME_ROW = Obj({k: Opt(t) for k, t in TIME_FIELDS.items()})
# bko-holt dump's document, as far as this checker reads it: the two
# sections (Opt: a dump from before RT10l has neither, an offline one too).
# Each mount's figures and each imported pool's (holt-json.md, "Mount sizes
# everywhere"; RT10m): numbers where the dump has them, every platform's.
# Opt: a mount dump can't measure, a kernel's own (devfs), and dumps from
# before RT10m have none.
MOUNT = Obj({"target": STR, "size_bytes": Opt(INT), "used_bytes": Opt(INT), "available_bytes": Opt(INT)})
POOL = Obj({"name": STR, "size": Opt(I_), "allocated": Opt(I_), "free": Opt(I_)})
STORAGE = Obj({"mounts": Opt(List(MOUNT)),
               "zfs": Opt(Or(NULL, Obj({"tools": Opt(Or(NULL, Obj({"imported_pools": Opt(List(POOL))})))})))})
DUMP = Obj({"format": Const("bko-holt"), "schema": Const(SCHEMA), "keyboard": Opt(Or(NULL, KEYBOARD)),
            "time": Opt(Or(NULL, TIME)), "storage": Opt(STORAGE)})
MACHINE = Obj({"install_id": STR, "path": STR, "state": Enum(*MACHINE_STATES), "why": S_, "schema": I_,
               "known_schema": BOOL, "hostname": S_, "os": Obj({"id": S_, "version_id": S_}), "written": S_,
               "sequence": I_, "dmi_uuid": S_, "this_computer": BOOL,
               "repository": Or(NULL, Obj({"kind": S_, "url": S_,
                                           # drive: bko-backup's local drive by its file
                                           # system (holt-json.md, 2026-12-22), else absent.
                                           "drive": Opt(Obj({"uuid": S_, "label": S_, "serial": S_,
                                                             "fstype": S_, "path": S_}))})), "repository_id": S_,
               "keyboard": Or(NULL, KEYBOARD_ROW), "time": Or(NULL, TIME_ROW), "password_hint": S_,
               # layout: Opt, as recordings from before open question 18
               # don't carry it; null when the file couldn't be judged.
               "layout": Opt(Or(NULL, Obj({"state": Enum(*LAYOUT_STATES),
                                           "code": Or(NULL, Enum(*LEFT_OUT_CODES)), "bytes": I_}))),
               # layouts_since: Opt, as recordings from before open question
               # 22 don't carry it; a UTC time (UTC_STAMP) or null.
               "layouts_since": Opt(S_)})
STICK = header(
    "bko-holt-stick",
    boot_disk=Or(NULL, Obj({"node": STR, "found_by": Enum("cdrom_mount", "live_media", "root_mount", "boot_mount", "marker_scan")})),
    config=Obj({"state": Enum(*CONFIG_STATES), "partition": I_, "label": S_, "why": S_, "dev": S_}),
    # Opt, as recordings from before rescue-ram.md's R5 don't carry them:
    # where the config was read, and the copy made at boot's source.json.
    config_from=Opt(Or(NULL, Enum("stick", "ram_copy"))),
    ram_copy=Opt(Or(NULL, Obj({"partuuid": S_, "fat_serial": STR, "label": STR, "image_id": STR, "copied": S_,
                               "complete": BOOL}))),
    image=Or(NULL, Obj({"image_id": STR, "platform": S_, "built": S_, "system_schemas": List(INT),
                            "dump_schemas": Opt(Or(NULL, List(INT))),
                            # Opt, as recordings from before open question 21
                            # don't carry it; null for a marker that names none.
                            "holt_features": Opt(Or(NULL, List(STR)))})),
    stick=Or(NULL, Obj({"stick_id": S_, "name": S_})),
    here=Obj({"dmi_uuid": S_}),
    machines=List(MACHINE), notes=List(CODED))

# bko-holt stick --copy INSTALL_ID OUT --json (open question 8): the layout
# system.json carries, written to OUT (a golden's out is "OUT").
# luks_headers: Opt, as recordings from before open question 12 don't carry it.
STICK_COPY = header(
    "bko-holt-stick-copy",
    install_id=STR, path=STR, out=STR, bytes=INT, sha256=SHA, system_sha256=SHA, luks_headers=Opt(INT))

# bko-holt luks-headers LAYOUT DIR --repo REPO ... --json (open question 12):
# the LUKS2 headers the dump kept, fetched from the backup into DIR.
HEADER_FILE = re.compile(r"[A-Za-z0-9_-][A-Za-z0-9._-]*")
LUKS_HEADERS = header(
    "bko-holt-luks-headers",
    layout=STR, dir=STR, snapshot=STR, repo_dir=STR,
    headers=List(Obj({"device": STR, "label": S_, "file": STR, "path": STR, "from": STR, "bytes": INT, "sha256": SHA})))

# bko-holt snapshot-layout OUT --repo REPO ... --json (open question 15): the
# layout the snapshot's own system.json carries (/.bko-holt/system.json),
# written to OUT (a golden's out is "OUT").
SNAPSHOT_LAYOUT = header(
    "bko-holt-snapshot-layout",
    snapshot=STR, install_id=STR, sequence=I_, written=S_, out=STR, bytes=INT, sha256=SHA,
    system_sha256=SHA, luks_headers=INT, **{"from": STR})

# bko-holt recovery-words OUT --json (RT10p): the words' verdict, never the words.
RECOVERY = header(
    "bko-holt-recovery",
    ok=BOOL, words=INT, expected=INT, problem=Or(NULL, Enum("unknown_words", "count", "checksum")),
    unknown=List(Obj({"position": INT, "short": BOOL, "suggest": List(STR)})),
    checksum_ok=B_, written=BOOL, error=S_)

DOCUMENTS = {"bko-holt-plan": PLAN, "bko-holt-status": STATUS, "bko-holt-stick": STICK, "bko-holt-stick-copy": STICK_COPY,
             "bko-holt-luks-headers": LUKS_HEADERS, "bko-holt-snapshot-layout": SNAPSHOT_LAYOUT,
             "bko-holt-recovery": RECOVERY,
             "bko-holt-error": ERROR, "bko-holt-api": API, "bko-holt": DUMP}

# ---- the events -------------------------------------------------------------

EVENTS = {
    "start": Obj({"format": Const("bko-holt-events"), "schema": Const(SCHEMA), "version": VERSION, "generated": STAMP,
                  "pid": INT, "commit": BOOL, "dry_run": BOOL, "stages": List(STR), "stage_commands": Obj(values=INT),
                  "plan_sha256": Or(SHA, NULL), "log": S_, "layout": Or(NULL, Obj({"hostname": S_, "generated": S_}))}),
    "problems": Obj({"problems": List(CODED), "exit": Const(4)}),
    "stage": Obj({"stage": STR, "commands": INT}),
    "skip": Obj({"stage": STR, "state": Enum("done", "nothing"), "why": STR}),
    "cmd": Obj({"stage": STR, "n": INT, "of": INT, "kind": Enum(*KINDS), "argv": List(STR), "env": List(List(STR)),
                "why": S_, "path": S_, "dev": S_, "stdin_bytes": I_, "private": BOOL,
                "archiver": Or(NULL, Obj({"part": INT, "parts": INT})), "would": BOOL,
                # open question 5: the dry run's archiver, run read-only.
                "runs_dry": Opt(BOOL)}),
    "progress": Obj({"stage": STR, "n": INT, "part": INT, "parts": INT, "bytes": I_, "total_bytes": I_, "secs": NUM,
                     "errors": INT}),
    "warning": Obj({"stage": STR, "n": INT, "source": Enum("archiver", "cmd"), "text": STR, "item": S_}),
    # A btrfs snapshot that isn't live: the stage that makes it goes on without it.  (rest: as in MISSING.)
    "snapshot_failed": Obj({"stage": Enum("restore", "snapshots"), "n": INT, "path": S_, "at": S_, "cause": STR, "kept_as": S_, "text": STR, "rest": REST}),
    "snapshot_skipped": Obj({"stage": Enum("restore", "snapshots"), "n": INT, "path": S_, "at": S_, "cause": STR, "kept_as": S_, "text": STR, "rest": REST}),
    "silent": Obj({"stage": STR, "n": INT, "secs": INT}),
    "cmd_done": Obj({"stage": STR, "n": INT, "status": I_, "signal": I_, "secs": NUM}),
    "stage_done": Obj({"stage": STR, "secs": NUM, "checked": BOOL,
                       # open question 5: the dry run's restore, its figures.
                       "would_restore": Opt(Obj({"files": I_, "dirs": I_, "bytes": I_, "size": S_, "ran": INT, "not_run": INT}))}),
    "stopping": Obj({"signal": STR}),
    # open question 25: the boot stage's key steps are done and bko-holt's
    # keys wiped; right after that wipe's cmd_done, its n.  (Or the snapshots
    # stage's, run without boot: n is the last command's that ended.)
    "keys_done": Obj({"stage": Enum("boot", "snapshots"), "n": INT}),
    "failed": Obj({"stage": S_, "n": I_, "code": Enum(*FAILURE_CODES), "program": S_, "argv": Or(NULL, List(STR)),
                   "status": I_, "signal": I_, "text": STR, "tail": List(STR), "log": S_,
                   # with snapshots_failed, and only then.
                   "missing": Opt(MISSING)}),
    # RT14 (Haiku only): a committed run came to a stage after partition in
    # the boot partition ran in; NEXT is the stage it would have run.  Never
    # inside a stage, and the run ends right after it, exit 6.
    "restart_needed": Obj({"stage": Const("partition"), "next": Enum(*STAGES), "why": STR}),
    "end": Obj({"exit": INT, "stopped": BOOL, "secs": NUM, "snapshots_missing": Opt(INT)}),
}


def version_tuple(v):
    m = re.match(r"^(\d+)\.(\d+)\.(\d+)", v) if isinstance(v, str) else None
    return tuple(int(x) for x in m.groups()) if m else None


def check_document(v, where):
    """What is wrong with one document V, as a list of reasons."""
    if not isinstance(v, dict):
        return ["%s: %s, not a document" % (where, tname(v))]
    fmt = v.get("format")
    t = DOCUMENTS.get(fmt)
    if t is None:
        return ["%s: format %s, not a document this checker knows" % (where, json.dumps(fmt))]
    if v.get("schema") != SCHEMA:
        return ["%s: %s schema %s, not %d" % (where, fmt, json.dumps(v.get("schema")), SCHEMA)]
    errs = []
    check(v, t, where, errs, Ctx(golden=v.get("version") == GOLDEN["version"]))
    if fmt == "bko-holt-plan" and isinstance(v.get("ok"), bool) and isinstance(v.get("problems"), list):
        if v["ok"] != (not v["problems"]):
            errs.append("%s: ok is %s with %d problems" % (where, v["ok"], len(v["problems"])))
        if v.get("exit") != (0 if v["ok"] else 4):
            errs.append("%s: exit %s with ok %s" % (where, v.get("exit"), v["ok"]))
    if fmt == "bko-holt-stick" and not errs:
        state = v["config"]["state"]
        if state != "ok" and (v["machines"] or v["stick"] is not None):
            errs.append("%s: config %s, yet machines or stick given" % (where, state))
        if (state == "ok") != (v["config"]["why"] is None):
            errs.append("%s: config %s with why %s" % (where, state, json.dumps(v["config"]["why"])))
        # R5: read from somewhere only when ok; the copy's fields only with
        # it, and then nothing to write to.
        if "config_from" in v:
            src = v["config_from"]
            if (state == "ok") != (src is not None) or (src == "ram_copy") != (v.get("ram_copy") is not None):
                errs.append("%s: config %s, config_from %s, ram_copy %s" % (where, state, json.dumps(src),
                                                                          json.dumps(v.get("ram_copy"))))
            if src == "ram_copy" and (v["config"]["dev"] is not None or v["boot_disk"] is not None):
                errs.append("%s: read from the copy made at boot, yet dev %s, boot_disk %s" % (
                    where, json.dumps(v["config"]["dev"]), json.dumps(v["boot_disk"])))
            # Read from the copy: its note first, and ram_copy_incomplete exactly
            # when the copy isn't complete (a source.json whose complete is missing
            # or not true counts as not: rescue-ram.md, L4).
            if src == "ram_copy" and v.get("ram_copy") is not None:
                codes = [n["code"] for n in v["notes"]]
                if codes[:1] != ["config_from_ram_copy"]:
                    errs.append("%s: read from the copy made at boot, yet notes %s" % (where, json.dumps(codes)))
                if (v["ram_copy"]["complete"] is not True) != ("ram_copy_incomplete" in codes):
                    errs.append("%s: ram_copy complete %s, notes %s" % (
                        where, json.dumps(v["ram_copy"]["complete"]), json.dumps(codes)))
        for i, m in enumerate(v["machines"]):
            if (m["state"] == "ok") != (m["why"] is None) or (m["state"] == "ok" and not m["known_schema"]):
                errs.append("%s: machines[%d]: state %s, why %s, known_schema %s" % (where, i, m["state"], json.dumps(m["why"]), m["known_schema"]))
            # A machine's directory is its install ID, a UUID (never ../..).
            if not UUID.fullmatch(m["install_id"]) or m["path"] != "backotter/machines/%s/system.json" % m["install_id"]:
                errs.append("%s: machines[%d]: install_id %s, path %s" % (where, i, json.dumps(m["install_id"]), json.dumps(m["path"])))
            # Only a layout left out has a code, and only a code its bytes.
            lay = m.get("layout")
            if lay is not None and ((lay["state"] != "left_out" and lay["code"] is not None)
                                    or (lay["code"] is None and lay["bytes"] is not None)):
                errs.append("%s: machines[%d]: layout %s" % (where, i, json.dumps(lay, sort_keys=True)))
            if lay is None and "layout" in m and m["state"] == "ok":
                errs.append("%s: machines[%d]: state ok, yet layout null" % (where, i))
            # layouts_since is a time bko-holt checked (open question 22).
            since = m.get("layouts_since")
            if since is not None and not UTC_STAMP.fullmatch(since):
                errs.append("%s: machines[%d]: layouts_since %s isn't a UTC time" % (where, i, json.dumps(since)))
            # system_too_big's size is over SYSTEM_MAX, or not given.
            if lay is not None and lay["code"] == "system_too_big" and lay["bytes"] is not None and lay["bytes"] <= SYSTEM_MAX:
                errs.append("%s: machines[%d]: layout system_too_big of %d bytes, not over %d" % (where, i, lay["bytes"], SYSTEM_MAX))
        if sum(1 for m in v["machines"] if m["this_computer"]) > 1:
            errs.append("%s: more than one machine is this computer" % where)
    if fmt == "bko-holt-stick-copy" and not errs:
        if not UUID.fullmatch(v["install_id"]) or v["path"] != "backotter/machines/%s/system.json" % v["install_id"]:
            errs.append("%s: install_id %s, path %s" % (where, json.dumps(v["install_id"]), json.dumps(v["path"])))
        if not (v["out"].startswith("/") or v["out"] == "OUT"):
            errs.append("%s: out %s isn't absolute" % (where, json.dumps(v["out"])))
    if fmt == "bko-holt-luks-headers" and not errs:
        if not v["dir"].startswith("/") or v["repo_dir"] != "/.bko-holt/luks-headers":
            errs.append("%s: dir %s, repo_dir %s" % (where, json.dumps(v["dir"]), json.dumps(v["repo_dir"])))
        files = [h["file"] for h in v["headers"]]
        if len(set(files)) != len(files):
            errs.append("%s: a header file named twice" % where)
        for i, h in enumerate(v["headers"]):
            # One file of DIR, from REPO_DIR in the snapshot asked for.
            if not HEADER_FILE.fullmatch(h["file"]) or h["path"] != v["dir"].rstrip("/") + "/" + h["file"]:
                errs.append("%s: headers[%d]: file %s, path %s" % (where, i, json.dumps(h["file"]), json.dumps(h["path"])))
            if not h["from"].endswith(v["repo_dir"] + "/" + h["file"]) or not h["from"].startswith(v["snapshot"]):
                errs.append("%s: headers[%d]: from %s, not %s's %s" % (where, i, json.dumps(h["from"]), v["snapshot"], v["repo_dir"]))
    if fmt == "bko-holt-snapshot-layout" and not errs:
        # One machine's, from the snapshot asked for, its system.json's place.
        if not UUID.fullmatch(v["install_id"]):
            errs.append("%s: install_id %s" % (where, json.dumps(v["install_id"])))
        if not v["from"].startswith(v["snapshot"]) or not v["from"].endswith("/.bko-holt/system.json"):
            errs.append("%s: from %s, not %s's /.bko-holt/system.json" % (where, json.dumps(v["from"]), v["snapshot"]))
        if not (v["out"].startswith("/") or v["out"] == "OUT"):
            errs.append("%s: out %s isn't absolute" % (where, json.dumps(v["out"])))
    if fmt == "bko-holt-recovery" and not errs:
        if v["ok"] != (v["problem"] is None) or (v["ok"] and v["checksum_ok"] is not True):
            errs.append("%s: ok %s with problem %s, checksum_ok %s" % (where, v["ok"], json.dumps(v["problem"]), v["checksum_ok"]))
        if v["written"] and not v["ok"]:
            errs.append("%s: written without ok" % where)
        if (v["problem"] == "unknown_words") != bool(v["unknown"]):
            errs.append("%s: problem %s with %d unknown words" % (where, json.dumps(v["problem"]), len(v["unknown"])))
        if any(len(u["suggest"]) > 3 for u in v["unknown"]):
            errs.append("%s: more than 3 suggestions for a word" % where)
    return errs


def check_stream(lines, where):
    """What is wrong with an events stream (LINES: (number, text) pairs),
    as a list of reasons: each event's fields, and their order."""
    errs = []
    evs = []
    for n, l in lines:
        try:
            evs.append((n, json.loads(l)))
        except ValueError as e:
            errs.append("%s:%d: not JSON (%s)" % (where, n, e))
    if errs:
        return errs
    if not evs:
        return ["%s: no events" % where]
    n0, first = evs[0]
    if isinstance(first, dict) and "event" not in first and first.get("format") == "bko-holt-error":
        errs = check_document(first, "%s:%d" % (where, n0))
        if len(evs) > 1:
            errs.append("%s:%d: a line after the bko-holt-error document, which is the whole stream" % (where, evs[1][0]))
        return errs
    stages = None       # start's names, when it gave any
    open_stage = None   # the stage inside which events go now
    pending = None      # a command that ran: (n), until its cmd_done
    last_n = 0
    seen = set()
    ended = False
    problems = False
    commit = None       # start's
    done_n = None       # the n of the last cmd_done, while nothing came after it
    ended_n = None      # the same, whatever came after it
    keys_done = False
    last_code = None    # the last failed's
    restart = False     # a restart_needed came: only end, exit 6, may follow it
    for i, (n, e) in enumerate(evs):
        at = "%s:%d" % (where, n)
        if not isinstance(e, dict) or not isinstance(e.get("event"), str):
            errs.append("%s: no \"event\"" % at)
            continue
        name = e["event"]
        if ended:
            errs.append("%s: %s after end" % (at, name))
            continue
        if restart and name != "end":
            errs.append("%s: %s after restart_needed, not end" % (at, name))
            continue
        if i == 0 and name != "start":
            errs.append("%s: %s first, not start" % (at, name))
        t = EVENTS.get(name)
        if t is None:
            errs.append("%s: an event this checker doesn't know: %s" % (at, json.dumps(name)))
            continue
        if name == "start":
            if i != 0:
                errs.append("%s: a start that isn't first" % at)
            if e.get("schema") != SCHEMA or e.get("format") != "bko-holt-events":
                errs.append("%s: format %s schema %s, not bko-holt-events schema %d" % (at, json.dumps(e.get("format")), json.dumps(e.get("schema")), SCHEMA))
                return errs
        ev_errs = []
        check(e, t, "%s %s" % (at, name), ev_errs, Ctx(golden=e.get("version") == GOLDEN["version"], events=True))
        errs.extend(ev_errs)
        if name == "end":
            ended = True
        if ev_errs:
            continue
        st = e.get("stage")
        after_done, done_n = done_n, (e["n"] if name == "cmd_done" else None)
        if name in ("stage", "cmd_done"):
            ended_n = done_n
        if name == "keys_done":
            # (A snapshot that is skipped, in between, has no command.)
            if open_stage != st or (ended_n if st == "snapshots" else after_done) != e["n"]:
                errs.append("%s: keys_done for command %s of %s, not right after the cmd_done of a command of that stage going (%s)" % (at, e["n"], st, after_done))
            if keys_done:
                errs.append("%s: a second keys_done" % at)
            if commit is False:
                errs.append("%s: keys_done in a run that doesn't commit" % at)
            keys_done = True
            continue
        if name == "start":
            vt = version_tuple(e["version"])
            if vt is not None and vt < MIN_VERSION:
                errs.append("%s: version %s, older than %s, the first to write schema %d" % (at, e["version"], ".".join(map(str, MIN_VERSION)), SCHEMA))
            stages = e["stages"] or None
            commit = e["commit"]
            for s in e["stages"]:
                if s not in STAGES:
                    errs.append("%s: start names a stage %s" % (at, json.dumps(s)))
            continue
        if name in ("stage", "skip") and stages is not None and st not in stages:
            errs.append("%s: %s %s, not one of start's stages" % (at, name, json.dumps(st)))
        if name in ("stage", "skip"):
            if problems:
                errs.append("%s: %s %s after problems, when nothing runs" % (at, name, st))
            if open_stage is not None:
                errs.append("%s: %s while %s is still going" % (at, name, open_stage))
            if st in seen:
                errs.append("%s: %s %s a second time" % (at, name, st))
            seen.add(st)
            open_stage = st if name == "stage" else None
            last_n = 0
            continue
        if name == "problems":
            # Before any stage, or as one's turn comes: it runs nothing.
            if seen and (open_stage is None or last_n):
                errs.append("%s: problems after a stage began" % at)
            problems = True
            continue
        if name == "stopping":
            continue
        if name == "restart_needed":
            nx = e["next"]
            if open_stage is not None or pending is not None:
                errs.append("%s: restart_needed while %s is still going" % (at, open_stage))
            if problems:
                errs.append("%s: restart_needed after problems, when nothing runs" % at)
            if commit is False:
                errs.append("%s: restart_needed in a run that doesn't commit" % at)
            # A stage after partition, the first this run doesn't skip: each
            # of start's before it ran or was skipped.
            if nx == "partition" or nx in seen or (stages is not None and (nx not in stages or set(stages[:stages.index(nx)]) - seen)):
                errs.append("%s: restart_needed names next %s, not the stage after partition this run comes to next" % (at, json.dumps(nx)))
            restart = True
            continue
        if name == "end":
            if restart and e["exit"] != 6:
                errs.append("%s: end %d after restart_needed, not 6" % (at, e["exit"]))
            if e["exit"] == 6 and not restart:
                errs.append("%s: exit 6, but no restart_needed" % at)
            if pending is not None:
                errs.append("%s: end with command %d of %s still running" % (at, pending, open_stage))
            if problems and e["exit"] != 4:
                errs.append("%s: end %d after problems, not 4" % (at, e["exit"]))
            if e["stopped"] and e["exit"] != 5:
                errs.append("%s: stopped, but exit %d, not 5" % (at, e["exit"]))
            if e["exit"] == 5 and not e["stopped"]:
                errs.append("%s: exit 5, but not stopped" % at)
            if (e["exit"] == 7) != (last_code == "snapshots_failed"):
                errs.append("%s: end %d after failed %s (7 goes with snapshots_failed)" % (at, e["exit"], json.dumps(last_code)))
            if e["exit"] == 0 and open_stage is not None:
                errs.append("%s: end 0 while %s is still going" % (at, open_stage))
            continue
        if name == "failed":
            if st is not None and open_stage is not None and st != open_stage:
                errs.append("%s: failed in %s while %s is going" % (at, st, open_stage))
            last_code = e["code"]
            if bool(e.get("missing")) != (last_code == "snapshots_failed"):
                errs.append("%s: failed %s with %d missing (they go with snapshots_failed)" % (at, last_code, len(e.get("missing") or [])))
            if last_code == "snapshots_failed" and open_stage is not None:
                errs.append("%s: snapshots_failed while %s is still going" % (at, open_stage))
            open_stage, pending = None, None
            continue
        # cmd, progress, warning, silent, cmd_done, stage_done: inside their stage.
        if st != open_stage:
            errs.append("%s: %s in %s, but the stage going is %s" % (at, name, json.dumps(st), open_stage))
            continue
        if name == "cmd":
            if pending is not None:
                errs.append("%s: cmd %d before cmd %d's cmd_done" % (at, e["n"], pending))
            if not 1 <= e["n"] <= e["of"] or e["n"] <= last_n:
                errs.append("%s: cmd %d of %d after %d" % (at, e["n"], e["of"], last_n))
            last_n = e["n"]
            if commit is False and not e["would"]:
                errs.append("%s: cmd %d runs, but start says the run doesn't commit" % (at, e["n"]))
            pending = None if e["would"] else e["n"]
        elif name in ("progress", "warning", "silent"):
            if e["n"] != last_n:
                errs.append("%s: %s for command %d, the last was %d" % (at, name, e["n"], last_n))
        elif name == "snapshot_failed" and e["n"] != last_n or name == "snapshot_skipped" and e["n"] < last_n:
            errs.append("%s: %s for command %d, the last was %d" % (at, name, e["n"], last_n))
        elif name == "cmd_done":
            if pending != e["n"]:
                errs.append("%s: cmd_done %d, but no command %d is running (one that would run has no cmd_done)" % (at, e["n"], e["n"]))
            pending = None
        elif name == "stage_done":
            if pending is not None:
                errs.append("%s: stage_done with command %d still running" % (at, pending))
            open_stage, pending = None, None
    if not ended:
        errs.append("%s: no end" % where)
    return errs


# ---- files ------------------------------------------------------------------

def stream_lines(text, fake):
    """An events file's lines, (number, text); the fake's own lines left out
    when FAKE."""
    out = []
    for n, raw in enumerate(text.splitlines(), 1):
        l = raw.strip()
        if not l:
            continue
        if fake and (l.startswith("#") or l.split()[0] in ("sleep", "delay")):
            continue
        out.append((n, l))
    return out


def is_stream(path):
    b = os.path.basename(path)
    return b == "events" or b.endswith(".events") or b.endswith(".ndjson")


def check_file(path, fake=False):
    try:
        with open(path, encoding="utf-8") as f:
            text = f.read()
    except (OSError, UnicodeDecodeError) as e:
        return ["%s: %s" % (path, e)]
    if is_stream(path):
        return check_stream(stream_lines(text, fake), path)
    try:
        v = json.loads(text)
    except ValueError as e:
        return ["%s: not JSON (%s)" % (path, e)]
    return check_document(v, path)


def check_call(d):
    """A fake scenario's call: its stdout and its events.  Returns (reasons,
    files checked)."""
    errs, n = [], 0
    for name in ("stdout", "events"):
        p = os.path.join(d, name)
        if os.path.isfile(p) and os.path.getsize(p) > 0:
            n += 1
            errs.extend(check_file(p, fake=True))
    inv = os.path.join(d, "invalid")
    if os.path.isfile(inv):
        with open(inv) as f:
            words = (f.readline().strip() or "?")
        if not errs:
            return ["%s: marked invalid (%s), but its files pass" % (d, words)], n
        if not any(words in e for e in errs):
            return ["%s: marked invalid (%s), but it fails for another reason: %s" % (d, words, errs[0])], n
        return [], n
    return errs, n


def walk(top):
    """Every file and call to check under TOP: (kind, path)."""
    out = []
    for d, subdirs, files in os.walk(top):
        subdirs.sort()
        if "argv" in files:
            out.append(("call", d))
            subdirs[:] = []
            continue
        for f in sorted(files):
            p = os.path.join(d, f)
            if f in ("plan.json", "status.json") or (f.endswith(".json") and os.path.basename(d).endswith("-json")) or is_stream(p):
                out.append(("file", p))
    return out


def check_code_lists(top):
    """What is wrong with the sources' copies of LEFT_OUT_CODES under TOP
    (the tree's top): a list of reasons, or None when they aren't there."""
    errs, seen = [], 0
    for f, name in CODE_LISTS:
        p = os.path.join(top, f)
        if not os.path.exists(p):
            continue
        seen += 1
        with open(p) as fh:
            m = re.search(r"\b%s: &\[&str\] = &\[([^\]]*)\];" % name, fh.read())
        got = tuple(re.findall(r'"([^"]*)"', m.group(1))) if m else None
        if got != LEFT_OUT_CODES:
            errs.append("%s: %s is %s, not %s as here" % (f, name, json.dumps(got), json.dumps(list(LEFT_OUT_CODES))))
    return errs if seen else None


def main(argv):
    quiet = "--quiet" in argv
    paths = [a for a in argv if a != "--quiet"]
    if not paths or any(a.startswith("-") for a in paths):
        print(__doc__.strip().split("\n\n")[1], file=sys.stderr)
        return 2
    bad, n = [], 0
    for p in paths:
        if os.path.isdir(p):
            todo = walk(p)
            if not todo:
                bad.append("%s: nothing to check there" % p)
        elif os.path.exists(p):
            todo = [("file", p)]
        else:
            bad.append("%s: no such file or directory" % p)
            todo = []
        for kind, x in todo:
            if kind == "call":
                errs, k = check_call(x)
                n += k
            else:
                errs = check_file(x)
                n += 1
            bad.extend(errs)
            if not quiet:
                print(("ok    " if not errs else "FAIL  ") + x)
    codes = check_code_lists(os.path.join(HERE, "..", ".."))
    if codes is not None:
        n += 1
        bad.extend(codes)
        if not quiet:
            print(("ok    " if not codes else "FAIL  ") + "layout_left_out's codes in holt and rescue")
    for e in bad:
        print("  " + e)
    print("%d checked, %d problems" % (n, len(bad)))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
