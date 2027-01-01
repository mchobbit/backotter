#!/usr/bin/env python3
"""The fake bko-holt's scenarios for RT12's Disks, Passphrases, Resume and
Review screens (rescue-tui.md, RT12), written into scenarios/:

    make-disk-fixtures.py

  app-rec-debian13   recorded: debian13-stack's whole-run plan and its status
                     after the partition stage, as HoltTest1 HT_VARIANT=json
                     recorded them (scenarios/rec-debian13-stack, 04-plan and
                     08-status-after-partition), answering every plan and
                     status call bko-rescue makes; the stick is stick-three's
  app-lovelace       hand-written: rescue-screens.md's sample machine, lovelace
                     (a Samsung 500 GB and a WD Red 2 TB, LUKS on both), on a
                     computer with a Crucial P3 1 TB, the WD Red moved over, a
                     Kingston 480 GB with photos and the stick: the Disks
                     mock's, the offer's (the Kingston, 4.3 % smaller) and the
                     much bigger disk's (the Crucial: kept, or / grown to fill
                     it with --fit sda=fill, RT10n)
  app-lovelace-dry   app-lovelace, its api document app-dry's (no_commit true)
  app-lovelace-small hand-written: the "Too small for the data" variant, a WDC
                     320 GB (38.7 % smaller: the user decides) and a Transcend
                     64 GB (the data doesn't fit)
  app-lovelace-sizes hand-written: the size screens' other rows, on a computer
                     with a Samsung 525 GB (4.9 % bigger: the grow offer), a
                     Kingston 200 GB (64.6 % smaller, the data fitting: past
                     --fit-largest's 50 %, so the user decides, --fit sda=65),
                     a Toshiba 400 GB bko-holt can't resize onto
                     (cant_resize) and the stick
  app-lovelace-trouble hand-written: lovelace's key kept elsewhere once both
                     disks are named (key_blocked), and no answer to the
                     Kingston's second plan (plan_failed)
  app-lovelace-changed  app-lovelace, its Review plan with a problem
                     (plan_changed: the help screen and its fix)
  app-lovelace-bystander  app-lovelace, its Review plan (--only-disk for both
                     targets) refused: the Kingston, left alone, has cryptsrv
                     open on it (bystander_touched: blocked, bko-holt's why
                     shown, Try again or back)
  app-lovelace-empty  app-lovelace, its Review plan with two LVs the dump
                     couldn't read (lv_unread), each gone once
                     --accept-empty names it
  app-lovelace-leave-out  lovelace, its sdb holding none of the backup
                     (disk_not_in_backup, audit 2026-12-14 A6) until
                     --leave-out-disk sdb: Disks asks, Review's problem too
  app-lovelace-leave-out-vg  lovelace, with a volume group that LVM can't make
                     again (unsupported's leave_out_vg) until --leave-out-vg
                     archive: Disks asks, Review's problem too
  app-lovelace-only-copy  app-lovelace, its Review plan refused for sdb2,
                     mounted nowhere at dump time and its only copy on the
                     WD Red (only_copy, audit 2026-12-14 A27), and for sda4,
                     a reiserfs bko-holt doesn't recognise (fs_unrecognised,
                     A18), each gone once --accept-empty names it
  app-lovelace-root-unrecognised  app-lovelace, its Review plan refused for
                     sda3, / on a filesystem bko-holt doesn't recognise
                     (fs_unrecognised for /: no --accept-empty takes it)
  app-lovelace-stale-pool  app-lovelace, its Review plan refused for sdb2,
                     holding an exported ZFS pool rpool that isn't the
                     backup's rpool (another GUID: zfs_stale_pool, audit
                     2026-12-14 list A, entry 6; A14), gone once
                     --accept-empty sdb2 names it
  app-lovelace-stale-pool-luks  the same, the old pool on dm-3, in a LUKS
                     container on sdb2 (review-today P-5), gone once
                     --accept-empty dm-3 names it
  app-lovelace-may-be-there  the same three ways for what may be there, on
                     a disk that can't be read or one that can't be told
                     from a restore's own (only_copy's and zfs_stale_pool's
                     unread, only_copy's undated; 2026-12-22)
  app-lovelace-luks-unread  app-lovelace, its Review plan refused for sda3,
                     a LUKS2 volume whose header metadata the dump couldn't
                     read (luks_unread, 2026-12-22), gone once
                     --accept-luks-defaults sda3 names it
  app-lovelace-unshown  app-lovelace, its Review plan writing a disk that
                     isn't among its candidates (Review blocks)
  app-lovelace-stays  app-lovelace, the Crucial's grow saying / keeps its
                     size (grow.mount_stays: the ext4 in cryptroot didn't
                     fill its LUKS device, so only sda3 grows)
  app-lovelace-edge  hand-set verdicts, to reach each size branch: the Crucial
                     whose Grow the second plan refuses (fit_refused), a
                     Crucial 2 TB that can't grow (grow.possible false), a
                     Kingston 8 GB whose shrink only --fit sda=fill takes
                     (fill: past 99 %; its figures hand-set, the data
                     fitting) and a Toshiba 4 GB an older bko-holt called
                     beyond_limit
  app-lovelace-lv    lovelace whose sda3 holds LVM inside its LUKS, / the
                     linear LV vg/root (holt-json.md's open question 37):
                     each bigger disk's grow.mount_stays is the volume
                     group's, and grow.lv says what --fit sda=fill-lv grows:
                     the Crucial (taken: plans with fill-lv through
                     Review, and the partition-only fill's), a Crucial 2 TB
                     whose fill-lv the second plan refuses, a Crucial 4 TB
                     whose LV can't grow (grow.lv.possible false); its api
                     document lists fit_fill_lv
  app-rec-debian13-again  app-rec-debian13 after a stopped copy: status says
                     only Start again (go_on false, the restore started, a
                     container still open), and the plan with the keys the
                     recorded plan after partition (09-plan-assemble), with
                     the ours_busy problem that open container gives
                     (`--only close` first)
  app-rec-start-again  a restore of this session that failed in boot, its tree
                     still open: Go on (boot, close) and Start again's three
                     runs, also with --reformat /srv=ext4, and what Try again
                     asks after one of them failed (tests/start_again.rs
                     makes them fail)
  app-rec-restore    built from rec-debian13-stack: a fresh status (hand-edited
                     from 08-status-after-partition), and the Restore's one
                     `--through close --commit` run, its stream the recorded
                     stages' under one start and end (RT12's flow isn't
                     recorded), the copy's progress a second apart
  app-rec-dry        the same with app-dry's api (no_commit), its run the
                     recorded dry run (05-dry) with open question 5's figures:
                     the restore's archiver run read-only (runs_dry) and
                     stage_done's would_restore
  app-rec-dry-older  the same, the recorded dry run as it is (a bko-holt
                     before open question 5: no figures)
  app-rec-fail       the same, the run failing in boot (the mock's grub-install,
                     cmd_failed, end 1); Try again's status (boot next) and
                     boot and close alone; Install without an entry's plan,
                     boot with --removable --no-nvram, and close
  app-rec-notdry     app-rec-dry, its dry run answered by a stream that commits
                     (wrong on purpose: bko-rescue stops it at once)
  app-rec-restart    the same, the run stopping after partition for a restart
                     (Haiku's: restart_needed, end 6, exit 6; RT14)
  app-rec-stop       the same, the copy waiting 30 s, for Cancel and Stop;
                     stopped.events is the stream fake-bko-holt then ends
  app-rec-moved      app-rec-fail, its Try again's and Install without an
                     entry's plans with vdb another disk (16.1 GB, not the
                     12.9 GB confirmed): bko-rescue writes nothing more
  app-rec-wiped-moved app-rec-moved after the wipe (open question 25): Try
                     again's plan moved; Disks goes back to the password
  app-rec-nonext     app-rec-moved's failure, its Try again's status with Go on
                     refused and no next stage (open question 41): bko-holt's
                     reason shown, nothing run
  app-rec-nonext-done app-rec-nonext as bko-holt gives it when nothing open
                     could take is there (after a reboot, a disk with no
                     serial): next null and all_done true beside Go on's
                     refusal (audit list A, entry 1): the refusal shown, not
                     Done, nothing run
  app-rec-snapshots  app-rec-restore, two btrfs snapshots of it missing
                     (snapshots_failed, end 7, exit 7), the secrets wiped in
                     boot; Try again's status, and after the password Go on's
                     runs, open (built) to close, which restore them
  app-rec-goon       app-rec-debian13 gone on with: each stage from status's
                     next (assemble) to close alone, to Done
  app-rec-goon-restart app-rec-goon in Haiku's boot that partitioned (RT14):
                     Go on's first run stops for a restart (exit 6)
  app-rec-reboot     app-rec-debian13 after a reboot mid-copy (RT10o): Go on
                     runs status's resume.stages, open (built) then mount to
                     close, each alone; Review's plan's erase_required passed
                     over, and its `open` lists open's commands (open
                     question 38) for Commands
  app-rec-closed     app-rec-reboot in the same session after close, the copy
                     begun: records and marks kept, Review's plan's
                     remake_after_restore passed over; its plan has no
                     `open` (a bko-holt before open question 38)

The hand-written documents are what bko-holt would write for those disks,
by fit's own rules (a margin of max(1 GiB, 5 % of the space used), the most
being the disk less the other partitions): no guest has these disks, so
none is recorded.  Every one passes holt_schema.py, as bko-holt's own do.

Each call's argv is the shape bko-rescue builds (src/app/holt_args.rs):

    load LAYOUT --json STAGE --repo R --password-file F [--key-file N=F]...
         [--map S=T]... [--erase T]... [--only-disk T]... --snapshot ID
         [--fit sda=P|fill] [--reformat M=T]...

(--only-disk: each mapped target, from Review's plan on: Review's, every
run, Try again's status and plan, Install without an entry's plan; Disks'
plans and the status before Review name none.  Approved 2026-12-09 by the
user.  The hand-written plans for those calls list the other disks as
bko-holt does: the `bystanders` note, each candidate not a target and not
the stick refused `bystander`)

(every fit here is old disk 1's, sda: bko-rescue gives each disk its own
--fit, RT10n)

so the Rust tests' fake and fake-bko-holt answer the same calls.  The
app-lovelace* scenarios' api documents (01-version, recorded before RT10n)
list fit_per_disk too, as a bko-holt with --fit SRC=... writes them.  Every
scenario's api document that bko-rescue accepts (one listing stick_copy)
lists only_disk, wipe_secret and ssh_key too (holt-json.md's open question
50, `flag_features`): bko-rescue passes --only-disk, --wipe-secret and
--ssh-key, and fake-bko-holt refuses them, as an older bko-holt does, when
its api document doesn't list them.  Each
scenario also has `03-copy`, `bko-holt stick --copy` of lovelace's layout
as record-stick.py recorded it (scenarios/stick-layouts/03-copy: the
document, and the dump it wrote to OUT as the call's `out`), which
bko-rescue's Disks runs before its first plan (src/app/layout.rs).

Python's stdlib only.
"""

import hashlib
import json
import os
import shutil

HERE = os.path.dirname(os.path.abspath(__file__))
SC = os.path.join(HERE, "scenarios")
GEN = "2026-11-25T18:00:00Z"
GiB = 1 << 30


def sha(n):
    return ("%064x" % (0x51d0 + n))


def load(stage, keys=(), maps=(), erase=0, fit=None, reformat=(), commit=False, removable=False, empty=(), only=None, wiped=False, leave=(), luks=(), leave_vg=()):
    """A load argv as holt_args.rs builds it.  STAGE: plan, status, or a
    writing run's: close (--through close), only-STAGE (--only STAGE);
    COMMIT adds --expect-plan and --commit, as Load::run_of does.  ONLY:
    --only-disk for each mapped target (review_load, from Review's plan
    on); by default a run's and no plan's or status's.  WIPED: after a
    run's keys_done (holt-json.md's open question 25), no --repo,
    --password-file or --snapshot."""
    if only is None:
        only = stage not in ("plan", "status")
    a = ["load", "*", "--json"]
    if stage.startswith("only-"):
        a += ["--only", stage[5:]]
    else:
        a += {"plan": ["--through", "plan"], "status": ["--only", "status"], "partition": ["--only", "partition"],
              "close": ["--through", "close"]}[stage]
    if not wiped:
        a += ["--repo", "*", "--password-file", "*"]
    for k in keys:
        a += ["--key-file", "%s=*" % k]
    for s, t in maps:
        a += ["--map", "%s=%s" % (s, t)]
    a += ["--erase", "*"] * erase
    if only:
        for s, t in maps:
            a += ["--only-disk", t]
    if not wiped:
        a += ["--snapshot", "*"]
    if stage not in ("plan", "status"):
        a += ["--expect-plan", "*"]
    if fit is not None:
        a += ["--fit", "sda=%s" % fit]
    for m in reformat:
        a += ["--reformat", m]
    for lv in empty:
        a += ["--accept-empty", lv]
    for d in luks:
        a += ["--accept-luks-defaults", d]
    for d in leave:
        a += ["--leave-out-disk", d]
    for g in leave_vg:
        a += ["--leave-out-vg", g]
    if removable:
        a += ["--removable", "--no-nvram"]
    if commit:
        a += ["--commit"]
    return a


def write(scen, name, argv, doc=None, exit=None, raw=None, events=None, stderr=None):
    d = os.path.join(SC, scen, name)
    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, "argv"), "w") as f:
        f.write("\n".join(argv) + "\n")
    if events is None:
        with open(os.path.join(d, "stdout"), "w") as f:
            f.write(raw if raw is not None else json.dumps(doc) + "\n")
    else:
        with open(os.path.join(d, "events"), "w") as f:
            f.write(events)
    if stderr is not None:
        with open(os.path.join(d, "stderr"), "w") as f:
            f.write(stderr)
    if exit is not None:
        with open(os.path.join(d, "exit"), "w") as f:
            f.write("%d\n" % exit)


def fresh(scen):
    d = os.path.join(SC, scen)
    if os.path.isdir(d):
        shutil.rmtree(d)
    os.makedirs(d)


def copy_call(src_scen, src_call, scen, name):
    shutil.copytree(os.path.join(SC, src_scen, src_call), os.path.join(SC, scen, name))


def stick(scen, version="stick-three"):
    copy_call(version, "01-version", scen, "01-version")
    copy_call("stick-three", "02-stick", scen, "02-stick")
    # lovelace's layout, copied off the stick by bko-holt (recorded).
    copy_call("stick-layouts", "03-copy", scen, "03-copy")


# ---- app-rec-debian13: recorded documents ---------------------------------

def rec():
    scen = "app-rec-debian13"
    fresh(scen)
    stick(scen)
    plan = open(os.path.join(SC, "rec-debian13-stack", "04-plan", "stdout")).read()
    status = open(os.path.join(SC, "rec-debian13-stack", "08-status-after-partition", "stdout")).read()
    maps = [("vda", "*"), ("vdb", "*")]
    n = 10
    # Review's plans (Start again's, Go on's) name the targets --only-disk.
    for stage, keys, m, erase, only in [
        ("plan", (), (), 0, False),
        ("plan", (), maps, 2, False),
        ("plan", ("md1_crypt",), maps, 2, True),
        ("plan", ("md1_crypt",), maps, 0, True),
        ("status", (), maps, 0, False),
        ("status", ("md1_crypt",), maps, 0, False),
        # Disks again after the keys (a problem's fix): no --only-disk.
        ("plan", ("md1_crypt",), maps, 2, False),
    ]:
        write(scen, "%02d-%s" % (n, stage), load(stage, keys, m, erase, only=only), raw=plan if stage == "plan" else status)
        n += 1
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Recorded documents (rec-debian13-stack's 04-plan and 08-status-after-partition)\n"
                "answering every plan and status call of bko-rescue's Disks to Review (Start\n"
                "again's Review plans --through plan too); see ../../make-disk-fixtures.py.\n")


def rec_again():
    """app-rec-debian13 after a stopped copy: only Start again."""
    scen = "app-rec-debian13-again"
    fresh(scen)
    stick(scen)
    plan = open(os.path.join(SC, "rec-debian13-stack", "04-plan", "stdout")).read()
    status = json.loads(open(os.path.join(SC, "rec-debian13-stack", "20-status-after-restore", "stdout")).read())
    status["resume"] = {"go_on": False, "why": ["vdb: this session's restore began there, and the next stage would make it anew"]}
    status["marks"]["restore_complete"] = False
    for r in status["stages"]:
        if r["name"] == "restore":
            r["state"] = "partly"
            r["why"] = "the copy didn't finish in this session"
    status["next"] = "restore"
    status["all_done"] = False
    status["open"] = {"containers": [{"source": "md1", "node": "/dev/mapper/md1_crypt"}], "pools": [], "mounted": ["/mnt/bko-target"]}
    maps = [("vda", "*"), ("vdb", "*")]
    write(scen, "10-plan", load("plan"), raw=plan)
    write(scen, "11-plan", load("plan", (), maps, 2), raw=plan)
    write(scen, "14-status", load("status", (), maps, 0), status)
    write(scen, "15-status", load("status", ("md1_crypt",), maps, 0), status)
    # Start again's Review plan (--through plan): the recorded plan after
    # partition, with the ours_busy problem the open container gives
    # (`--only close` first lets go of it), every target written.
    again = json.loads(open(os.path.join(SC, "rec-debian13-stack", "09-plan-assemble", "stdout")).read())
    again["problems"] = [{"code": "ours_busy", "text": "vda -> /dev/vdb: the partition stage would wipe it, but load's own is on it, from an earlier stage (mounted under /mnt/bko-target, or a pool of the layout's imported there); `--only close` first lets go of it", "disk": "vda", "target": "vdb"}]
    again["ok"] = False
    again["exit"] = 4
    write(scen, "12-plan", load("plan", ("md1_crypt",), maps, 2, only=True), again, exit=4)
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("app-rec-debian13 after a stopped copy, hand-edited from rec-debian13-stack's\n"
                "documents; see ../../make-disk-fixtures.py.\n")


# ---- The Restore's runs: built from rec-debian13-stack's recorded ones -------

REC = os.path.join(SC, "rec-debian13-stack")
STAGES = ["partition", "assemble", "format", "mount", "restore", "boot", "close"]
STAGE_CALLS = {"partition": "07-partition", "assemble": "10-assemble", "format": "13-format", "mount": "16-mount",
               "restore": "19-restore", "boot": "22-boot", "close": "25-close"}


def rec_events(call):
    """A recorded call's events, as JSON objects (the fake's own lines left out)."""
    out = []
    for l in open(os.path.join(REC, call, "events")).read().splitlines():
        l = l.strip()
        if l and not l.startswith("#") and l.split()[0] not in ("sleep", "delay"):
            out.append(json.loads(l))
    return out


def rec_plan():
    return json.loads(open(os.path.join(REC, "04-plan", "stdout")).read())


def start_of(stages, commit=True, dry=False):
    """A start event for a run of STAGES, as bko-holt writes one: the first
    recorded run's, its stages, their command counts and the whole run's
    plan hash (what RT12's runs, all with --repo, are reviewed under)."""
    p = rec_plan()
    st = dict(rec_events(STAGE_CALLS["partition"])[0])
    counts = {x["name"]: len(x["commands"]) for x in p["stages"]}
    st.update(stages=list(stages), stage_commands={x: counts[x] for x in stages}, plan_sha256=p["plan_sha256"],
              commit=commit, dry_run=dry)
    if not commit:
        st["log"] = None
    return st


def stage_body(stage, slow=False):
    """A recorded stage's events but its start and end.  SLOW: the copy's
    progress a second apart, for the pty runs to see it move (and stop)."""
    out = []
    for e in rec_events(STAGE_CALLS[stage])[1:-1]:
        out.append(e)
        if slow and e["event"] == "progress":
            out.append("sleep 1")
    return out


def stream(events, comment, delay="0.01"):
    lines = ["# " + c for c in comment.splitlines()] + ["delay " + delay]
    for e in events:
        lines.append(e if isinstance(e, str) else json.dumps(e, separators=(",", ":")))
    return "\n".join(lines) + "\n"


def end(exit=0, stopped=False, secs=60.0):
    return {"event": "end", "exit": exit, "stopped": stopped, "secs": secs}


def whole_run(slow=False):
    ev = [start_of(STAGES)]
    for st in STAGES:
        ev += stage_body(st, slow)
    return ev + [end(0, secs=97.4)]


def failed_boot():
    """Through the copy, then grub-install fails in boot as the mock's: its
    cmd_done with status 1, `failed` (cmd_failed, grub-install past its
    chroot), `end` 1."""
    ev = [start_of(STAGES)]
    for st in STAGES[:5]:
        ev += stage_body(st)
    body = rec_events(STAGE_CALLS["boot"])[1:-1]
    for e in body:
        if e["event"] == "cmd" and "grub-install" in e["argv"]:
            e = dict(e, argv=[a for a in e["argv"] if a != "--no-nvram"])
            ev.append(e)
            ev.append({"event": "cmd_done", "stage": "boot", "n": e["n"], "status": 1, "signal": None, "secs": 0.4})
            text = "grub-install failed (exit status: 1):\n    grub-install: error: efibootmgr failed to register the boot entry: No such file or directory."
            ev.append({"event": "failed", "stage": "boot", "n": e["n"], "code": "cmd_failed", "program": "grub-install", "argv": e["argv"],
                       "status": 1, "signal": None, "text": text,
                       "tail": ["Installing for x86_64-efi platform.", "grub-install: error: efibootmgr failed to register the boot entry: No such file or directory."],
                       "log": "/run/bko-holt/log/load.log"})
            break
        if e["event"] != "stage_done":
            ev.append(e)
    return ev + [end(1, secs=60.2)]


def one_stage(stage, removable=False):
    """A recorded stage run alone, as Try again's runs are: its start's hash
    the whole run's (RT12's runs carry --repo, the recording's boot and close
    didn't)."""
    ev = [start_of([stage])]
    for e in stage_body(stage):
        if removable and e["event"] == "cmd" and "grub-install" in e["argv"]:
            e = dict(e, argv=e["argv"] + ["--removable"])
        ev.append(e)
    return ev + [end(0, secs=20.1)]


def with_wipe(events):
    """EVENTS with bko-holt's wipe after the boot stage's key steps
    (holt-json.md's open question 25): debian13-stack's LUKS opens with a
    passphrase, no key file, so there are no key steps and the wipe is
    command 2, right after the stage's first note; then `keys_done`.  The
    boot stage's later commands numbered on, its counts one more."""
    out = []
    for e in events:
        if not isinstance(e, dict):
            out.append(e)
            continue
        e = dict(e)
        if e["event"] == "start" and "boot" in e["stage_commands"]:
            e["stage_commands"] = dict(e["stage_commands"], boot=e["stage_commands"]["boot"] + 1)
        elif e["event"] == "stage" and e["stage"] == "boot":
            e["commands"] += 1
        elif e.get("stage") == "boot" and isinstance(e.get("n"), int):
            if e["n"] >= 2:
                e["n"] += 1
            if "of" in e:
                e["of"] += 1
        out.append(e)
        if e["event"] == "cmd_done" and e.get("stage") == "boot" and e["n"] == 1:
            of = next(x["of"] for x in out if x.get("event") == "cmd" and x.get("stage") == "boot")
            out.append({"event": "cmd", "stage": "boot", "n": 2, "of": of, "kind": "run", "argv": ["rm", "-rf", "/run/bko-holt/keys"], "env": [],
                        "why": "the key steps are done: bko-holt's own keys go before anything runs from the restored system, each file zeroed first, by bko-holt itself (under --json, bko-rescue wipes its own on keys_done)",
                        "path": None, "dev": None, "stdin_bytes": None, "private": False, "archiver": None, "would": False})
            out.append({"event": "cmd_done", "stage": "boot", "n": 2, "status": 0, "signal": None, "secs": 0.0})
            out.append({"event": "keys_done", "stage": "boot", "n": 2})
    return out


def plan_needing_key():
    """The recorded plan with md1_crypt's passphrase asked for again: what
    a plan after the wipe says when bko-holt's keys.done is gone (the key
    steps would run again)."""
    p = rec_plan()
    p["problems"] = [{"code": "key_needed", "text": "md1_crypt: give its passphrase with --key-file md1_crypt=FILE", "name": "md1_crypt"}]
    p["ok"] = False
    p["exit"] = 4
    return p


def stopped_copy():
    """What fake-bko-holt writes when it is stopped in the copy: the
    archiver's SIGINT exit (130), `stopping`, `end` 5 (holt-json.md, J7)."""
    ev = [start_of(STAGES)]
    for st in STAGES[:4]:
        ev += stage_body(st)
    body = rec_events(STAGE_CALLS["restore"])[1:-1]
    ev.append(body[0])
    ev.append(body[1])
    ev.append(body[2])
    ev.append({"event": "stopping", "signal": "SIGTERM"})
    ev.append({"event": "cmd_done", "stage": "restore", "n": 1, "status": 130, "signal": None, "secs": 1.2})
    return ev + [end(5, stopped=True, secs=31.0)]


def fresh_status():
    """The recorded status as it is before any stage ran: hand-edited from
    08-status-after-partition (no guest recorded one before partition)."""
    st = json.loads(open(os.path.join(REC, "08-status-after-partition", "stdout")).read())
    for r in st["stages"]:
        r["state"] = "not_done" if r["name"] in ("partition", "close") else "unknown"
        r["why"] = ""
    st.update(next="partition", all_done=False)
    st["marks"] = {"partitioned": [], "restore_started": False, "restore_complete": False, "boot": False}
    for t in st["targets"]:
        t["recorded"] = False
    st["resume"] = {"go_on": False, "why": ["nothing of this layout's is on these disks"]}
    st["open"] = {"containers": [], "pools": [], "mounted": []}
    return st


def status_after_restore():
    """Try again's status after the boot stage failed: the copy done, boot
    next (hand-edited from 20-status-after-restore)."""
    st = json.loads(open(os.path.join(REC, "20-status-after-restore", "stdout")).read())
    st.update(next="boot", all_done=False)
    st["resume"] = {"go_on": True, "why": []}
    return st


MAPS = [("vda", "*"), ("vdb", "*")]
KEY = ("md1_crypt",)


def restore_base(scen, version="stick-three"):
    fresh(scen)
    stick(scen, version)
    plan = open(os.path.join(REC, "04-plan", "stdout")).read()
    write(scen, "10-plan", load("plan"), raw=plan)
    write(scen, "11-plan", load("plan", (), MAPS, 2), raw=plan)
    write(scen, "12-plan", load("plan", KEY, MAPS, 2, only=True), raw=plan)
    write(scen, "13-plan", load("plan", KEY, MAPS, 0, only=True), raw=plan)
    write(scen, "14-status", load("status", (), MAPS, 0), fresh_status())
    write(scen, "15-status", load("status", KEY, MAPS, 0), fresh_status())
    # Disks again after the keys (a problem's fix): no --only-disk.
    write(scen, "16-plan", load("plan", KEY, MAPS, 2), raw=plan)


def restores():
    readme = ("Built by ../../make-disk-fixtures.py from rec-debian13-stack's recorded documents\n"
              "and streams (RT12's flow, one --through close --commit run, isn't recorded:\n"
              "its stream is the staged run's, stage by stage, under one start and end).\n")
    scen = "app-rec-restore"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True),
          events=stream(whole_run(slow=True), "The whole run, --through close --commit, built from the recorded stages."))
    open(os.path.join(SC, scen, "README"), "w").write(readme + "Restore to Done.\n")
    scen = "app-rec-dry"
    restore_base(scen, "app-dry")
    write(scen, "20-dry", load("close", KEY, MAPS, 2),
          events=stream(dry_figures(), "Built: the recorded dry run's stream (05-dry), its restore stage's archiver run read-only\n"
                                       "as bko-holt has run it since open question 5 (runs_dry, stage_done's would_restore)."))
    open(os.path.join(SC, scen, "README"), "w").write(readme + "A dry run: the recorded dry run's stream (05-dry), with open question 5's figures.\n")
    scen = "app-rec-dry-older"
    restore_base(scen, "app-dry")
    write(scen, "20-dry", load("close", KEY, MAPS, 2), events=open(os.path.join(REC, "05-dry", "events")).read())
    open(os.path.join(SC, scen, "README"), "w").write(readme + "A dry run: the recorded dry run's stream (05-dry), as it is (a bko-holt before open\n"
                                                      "question 5: no figures).\n")
    scen = "app-rec-notdry"
    restore_base(scen, "app-dry")
    write(scen, "20-dry", load("close", KEY, MAPS, 2),
          events=stream(whole_run(), "Wrong on purpose: a dry run's call answered by a stream that commits (start's commit true),\nwhich bko-rescue must stop at once (holt-json.md, \"The flow\" 6)."))
    open(os.path.join(SC, scen, "README"), "w").write(readme + "A dry run answered as if it committed: bko-rescue stops it.\n")
    scen = "app-rec-fail"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(failed_boot(), "Built: the recorded stages through the copy, then grub-install fails in boot (cmd_failed), end 1."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    # Try again: status (boot next), a plan, boot and close alone.
    write(scen, "30-status", load("status", KEY, MAPS, 0, only=True), status_after_restore())
    write(scen, "31-boot", load("only-boot", KEY, MAPS, 0, commit=True), events=stream(one_stage("boot"), "Built: the recorded boot stage alone."))
    write(scen, "32-close", load("only-close", KEY, MAPS, 0, commit=True), events=stream(one_stage("close"), "Built: the recorded close stage alone."))
    # Install without an entry: its plan, then boot with --removable --no-nvram, and close.
    plan = open(os.path.join(REC, "04-plan", "stdout")).read()
    write(scen, "33-plan", load("plan", KEY, MAPS, 0, removable=True, only=True), raw=plan)
    write(scen, "34-boot", load("only-boot", KEY, MAPS, 0, commit=True, removable=True),
          events=stream(one_stage("boot", removable=True), "Built: the recorded boot stage, grub-install with --removable."))
    write(scen, "35-close", load("only-close", KEY, MAPS, 0, commit=True, removable=True), events=stream(one_stage("close"), "Built: the recorded close stage alone."))
    open(os.path.join(SC, scen, "README"), "w").write(readme + "The boot stage fails (the mock's grub-install); Try again and Install without an entry.\n")
    # The secrets wiped at the boot stage's keys_done (open question 25),
    # then boot fails: Try again and Install without an entry pass no
    # secret, nor --repo or --snapshot.
    scen = "app-rec-wiped"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(with_wipe(failed_boot()), "Built: app-rec-fail's run with bko-holt's wipe and keys_done in boot (open question 25)."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    write(scen, "30-status", load("status", (), MAPS, 0, only=True, wiped=True), status_after_restore())
    write(scen, "31-plan", load("plan", (), MAPS, 0, only=True, wiped=True), raw=plan)
    write(scen, "32-boot", load("only-boot", (), MAPS, 0, commit=True, wiped=True),
          events=stream(with_wipe(one_stage("boot")), "Built: the recorded boot stage alone, its wipe and keys_done again (no key step ran)."))
    write(scen, "33-close", load("only-close", (), MAPS, 0, commit=True, wiped=True), events=stream(one_stage("close"), "Built: the recorded close stage alone."))
    write(scen, "34-plan", load("plan", (), MAPS, 0, removable=True, only=True, wiped=True), raw=plan)
    write(scen, "35-boot", load("only-boot", (), MAPS, 0, commit=True, removable=True, wiped=True),
          events=stream(with_wipe(one_stage("boot", removable=True)), "Built: the recorded boot stage, grub-install with --removable, its wipe and keys_done."))
    write(scen, "36-close", load("only-close", (), MAPS, 0, commit=True, removable=True, wiped=True), events=stream(one_stage("close"), "Built: the recorded close stage alone."))
    open(os.path.join(SC, scen, "README"), "w").write(readme + "Open question 25: the secrets wiped at keys_done, then the boot stage fails; Try again\n"
                                                      "and Install without an entry, with no secret passed.\n")
    # The same, but Try again's plan asks for md1_crypt's passphrase again
    # (bko-holt's keys.done gone): typed once, then the runs with it.
    scen = "app-rec-wiped-keys"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(with_wipe(failed_boot()), "Built: app-rec-fail's run with bko-holt's wipe and keys_done in boot (open question 25)."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    write(scen, "30-status", load("status", (), MAPS, 0, only=True, wiped=True), status_after_restore())
    write(scen, "31-plan", load("plan", (), MAPS, 0, only=True, wiped=True), plan_needing_key(), exit=4)
    write(scen, "32-status", load("status", KEY, MAPS, 0, only=True, wiped=True), status_after_restore())
    write(scen, "33-plan", load("plan", KEY, MAPS, 0, only=True, wiped=True), raw=plan)
    write(scen, "34-boot", load("only-boot", KEY, MAPS, 0, commit=True, wiped=True),
          events=stream(with_wipe(one_stage("boot")), "Built: the recorded boot stage alone, its wipe and keys_done."))
    # Boot's keys_done wiped the passphrase again: close's run is made
    # from a new plan with no key (RT14 haiku6 rt17e: a wiped file named).
    write(scen, "35-plan", load("plan", (), MAPS, 0, only=True, wiped=True), raw=plan)
    write(scen, "36-close", load("only-close", (), MAPS, 0, commit=True, wiped=True), events=stream(one_stage("close"), "Built: the recorded close stage alone."))
    open(os.path.join(SC, scen, "README"), "w").write(readme + "Open question 25: as app-rec-wiped, but Try again's plan asks for md1_crypt's passphrase\n"
                                                      "again (bko-holt's keys.done gone): typed once, then boot with it; its keys_done wipes it\n"
                                                      "again, so close's run comes from a new plan with no key.\n")
    # Haiku's stop after partitioning (RT14): it sees new partitions only at
    # boot, so bko-holt ends there with restart_needed, end 6, exit 6.
    scen = "app-rec-restart"
    restore_base(scen)
    why = "this system sees the new partitions only once restarted: restart it, then run the same load again; it goes on from assemble"
    ev = [start_of(STAGES)] + stage_body("partition") + [
        {"event": "restart_needed", "stage": "partition", "next": "assemble", "why": why}, end(6, secs=2.5)]
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=6,
          events=stream(ev, "Built: the recorded partition stage, then bko-holt's stop for a restart (Haiku's, RT14), end 6."),
          stderr="bko-holt load: %s\n" % why)
    open(os.path.join(SC, scen, "README"), "w").write(readme + "RT14: the run stops after partitioning for a restart (Haiku's restart_needed, exit 6).\n")
    scen = "app-rec-stop"
    restore_base(scen)
    slow = whole_run(slow=True)
    # The copy waits long enough to be stopped by the pty runs' Cancel.
    i = next(i for i, e in enumerate(slow) if isinstance(e, dict) and e["event"] == "progress")
    slow.insert(i + 1, "sleep 30")
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True),
          events=stream(slow, "The whole run, its copy slow: Cancel and Stop end it (fake-bko-holt's SIGTERM: stopping, end 5)."))
    with open(os.path.join(SC, scen, "stopped.events"), "w") as f:
        f.write("\n".join(json.dumps(e, separators=(",", ":")) for e in stopped_copy()) + "\n")
    open(os.path.join(SC, scen, "README"), "w").write(readme + "Stopped in the copy; stopped.events is the stream as the fake ends it then.\n")


def dry_figures():
    """The recorded dry run (05-dry) as bko-holt runs it since open question
    5 (holt-json.md, "The flow" 6): the restore's archiver command runs
    read-only (`runs_dry`, still no cmd_done), and the stage's `stage_done`
    has `would_restore`: the recorded copy's 710088947 bytes, rustic-bko's
    rounded size for them, and file and directory counts as its Files: and
    Dirs: lines would give them (built: the recording's run printed none)."""
    ev = rec_events("05-dry")
    for e in ev:
        if e["event"] == "cmd" and e["stage"] == "restore" and e.get("archiver"):
            e["runs_dry"] = True
        if e["event"] == "stage_done" and e["stage"] == "restore":
            e["secs"] = 2.41
            e["would_restore"] = {"files": 31904, "dirs": 3612, "bytes": 710088947, "size": "677.2 MiB", "ran": 1, "not_run": 0}
    return ev


def start_again():
    """A restore of this session that failed in boot, everything open: Start
    again's runs, and Try again's calls."""
    scen = "app-rec-start-again"
    fresh(scen)
    stick(scen)
    first = json.loads(open(os.path.join(REC, "04-plan", "stdout")).read())
    # What the old restore made on the disks, which are blank in the recording.
    of = lambda dev, kind, label=None: {"dev": dev, "type": kind, "label": label, "size_bytes": 1 << 30, "used_bytes": None}
    for c in first["candidates"]:
        d = c["node"]
        if d in ("vdb", "vdc"):
            c.update(blank=False, contents=[of(d + "1", "vfat"), of(d + "2", "ext4", "boot"), of(d + "3", "linux_raid_member", "lovelace:1")])
    st = status_after_restore()
    st["resume"]["stages"] = ["boot", "close"]
    st["marks"].update(restore_started=True, restore_complete=True)
    st["open"] = {"containers": [{"source": "md1", "node": "/dev/mapper/md1_crypt"}], "pools": [], "mounted": ["/mnt/bko-target"]}
    write(scen, "10-plan", load("plan"), first)
    write(scen, "11-plan", load("plan", (), MAPS, 2), first)
    write(scen, "12-plan", load("plan", KEY, MAPS, 2), first)
    write(scen, "13-status", load("status", (), MAPS, 0), st)
    write(scen, "14-status", load("status", KEY, MAPS, 0), st)
    # Review's plans, and Try again's: Go on's, Start again's.
    write(scen, "15-plan", load("plan", KEY, MAPS, 0, only=True), first)
    write(scen, "16-plan", load("plan", KEY, MAPS, 2, only=True), first)
    srv = ("/srv=ext4",)
    write(scen, "17-plan", load("plan", KEY, MAPS, 2, only=True, reformat=srv), first)
    write(scen, "20-status", load("status", KEY, MAPS, 0, only=True), st)
    write(scen, "21-status", load("status", (), MAPS, 0, only=True, wiped=True), st)
    write(scen, "22-status", load("status", KEY, MAPS, 0, only=True, reformat=srv), st)
    rest = [start_of(STAGES), {"event": "skip", "stage": "partition", "state": "done", "why": ""}]
    for x in STAGES[1:]:
        rest += stage_body(x)
    runs = [("close", "only-close", one_stage("close"), "the recorded close stage alone"),
            ("partition", "only-partition", one_stage("partition"), "the recorded partition stage alone"),
            ("through", "close", rest + [end(0)], "the recorded stages after partition, which is done")]
    for n, (name, stage, events, what) in enumerate(runs):
        write(scen, "%d-%s" % (30 + n, name), load(stage, KEY, MAPS, 2, commit=True), events=stream(events, "Built: %s." % what))
        write(scen, "%d-%s" % (40 + n, name), load(stage, KEY, MAPS, 2, commit=True, reformat=srv), events=stream(events, "Built: %s." % what))
    write(scen, "50-boot", load("only-boot", KEY, MAPS, 0, commit=True), events=stream(one_stage("boot"), "Built: the recorded boot stage alone."))
    write(scen, "51-close", load("only-close", KEY, MAPS, 0, commit=True), events=stream(one_stage("close"), "Built: the recorded close stage alone."))
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Built by ../../make-disk-fixtures.py from rec-debian13-stack's recorded documents\n"
                "and streams: a restore of this session that failed in boot, everything open.  Go on\n"
                "is boot and close; Start again is close, partition, then to close.\n")


def moved_plan():
    """The recorded plan with another disk at vdb: 16.1 GB, where the one
    confirmed on Review was 12.9 GB (a disk taken out and another put in, the
    kernel giving it the same name)."""
    p = rec_plan()
    new = 16_106_127_360
    for c in p["candidates"]:
        if c["node"] == "vdb":
            c["size_bytes"] = new
    for d in p["disks"]:
        if d["target"] and d["target"]["node"] == "vdb":
            d["target"]["size_bytes"] = new
    p["plan_sha256"] = sha(7)
    return p


def moved():
    readme = ("Built by ../../make-disk-fixtures.py from rec-debian13-stack's recorded documents:\n"
              "app-rec-fail, its Try again's and Install without an entry's plans with vdb\n"
              "another disk (16.1 GB, not the 12.9 GB confirmed on Review).  bko-rescue runs\n"
              "nothing more: 31-boot and the rest are never answered.\n")
    scen = "app-rec-moved"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(failed_boot(), "Built: the recorded stages through the copy, then grub-install fails in boot (cmd_failed), end 1."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    write(scen, "13-plan", load("plan", KEY, MAPS, 0, only=True), moved_plan())
    write(scen, "30-status", load("status", KEY, MAPS, 0, only=True), status_after_restore())
    write(scen, "33-plan", load("plan", KEY, MAPS, 0, removable=True, only=True), moved_plan())
    open(os.path.join(SC, scen, "README"), "w").write(readme)
    # The same after the wipe (open question 25): Try again's plan moved,
    # and Disks goes back to the repository's password, which the new
    # Review needs (review of 2026-12-10).
    scen = "app-rec-wiped-moved"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(with_wipe(failed_boot()), "Built: app-rec-fail's run with bko-holt's wipe and keys_done in boot (open question 25)."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    write(scen, "30-status", load("status", (), MAPS, 0, only=True, wiped=True), status_after_restore())
    write(scen, "31-plan", load("plan", (), MAPS, 0, only=True, wiped=True), moved_plan())
    open(os.path.join(SC, scen, "README"), "w").write(
        readme.replace("app-rec-fail, its Try again's and Install without an entry's plans",
                       "app-rec-wiped's run (the secrets wiped at keys_done), its Try again's plan")
        + "Open question 25: Disks then goes back to the repository's password.\n")


def nonext():
    readme = ("Built by ../../make-disk-fixtures.py from rec-debian13-stack's recorded documents:\n"
              "app-rec-moved's failed boot, its Try again's status after a reboot with one\n"
              "target open can't take back: go_on false with resume.why, next null, all_done\n"
              "false (open question 41).  bko-rescue shows bko-holt's reason and runs nothing.\n")
    scen = "app-rec-nonext"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(failed_boot(), "Built: the recorded stages through the copy, then grub-install fails in boot (cmd_failed), end 1."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    st = status_after_restore()
    st.update(next=None, all_done=False)
    st["resume"] = {"go_on": False, "why": ["/dev/vdb: it can't be told from the source machine's own disk (the dump or the disk has no serial or WWID to compare), so an earlier restore there can't be told from the old system, and this session has no record that load's partition stage wrote it (a reboot forgets them)"]}
    write(scen, "30-status", load("status", KEY, MAPS, 0, only=True), st)
    open(os.path.join(SC, scen, "README"), "w").write(readme)


def nonext_done():
    """app-rec-nonext as bko-holt writes it after a reboot when the target
    can't be told from the source's own disk: nothing open could take, so
    `all_done` true (status's `earlier_restore` needs `resumable`), with Go
    on refused and its reason (audit list A, entry 1)."""
    readme = ("Built by ../../make-disk-fixtures.py from rec-debian13-stack's recorded documents:\n"
              "app-rec-moved's failed boot, its Try again's status after a reboot with one\n"
              "target open can't take back, as bko-holt gives it: go_on false with\n"
              "resume.why, next null and all_done true (nothing open could take).\n"
              "bko-rescue shows bko-holt's reason, not Done, and runs nothing (audit list A,\n"
              "entry 1).\n")
    scen = "app-rec-nonext-done"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(failed_boot(), "Built: the recorded stages through the copy, then grub-install fails in boot (cmd_failed), end 1."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    st = status_after_restore()
    st.update(next=None, all_done=True)
    st["resume"] = {"go_on": False, "why": ["/dev/vdb: it can't be told from the source machine's own disk (the dump or the disk has no serial or WWID to compare), so an earlier restore there can't be told from the old system, and this session has no record that load's partition stage wrote it (a reboot forgets them)"], "stages": []}
    write(scen, "30-status", load("status", KEY, MAPS, 0, only=True), st)
    open(os.path.join(SC, scen, "README"), "w").write(readme)


def unmounted_status(stages):
    """app-rec-wiped's Try again status when, after the failed boot stage,
    the tree was unmounted from the shell (or closed): the copy complete
    (restore.done), boot not run, the tree's rows unseen; next mount, and
    Go on's STAGES as bko-holt gives them (audit review P-1)."""
    st = status_after_restore()
    for r in st["stages"]:
        if r["name"] == "mount":
            r.update(state="not_done", why="not mounted: /mnt/bko-target")
        elif r["name"] in ("restore", "boot"):
            r.update(state="unknown", why="the tree isn't mounted, so this can't be seen")
    st.update(next="mount", all_done=False)
    st["resume"] = {"go_on": True, "why": [], "stages": stages}
    return st


def unmounted():
    """Audit review P-1: the boot stage fails after its key steps (the
    secrets wiped), then the tree is unmounted from the shell, md1_crypt
    still open.  Try again runs status's mount, boot, close (not the copy
    again: it is complete), with no secret.  And the same after a close:
    Go on opens first, which needs the passphrase that was wiped, so
    Try again runs nothing."""
    base = ("Built by ../../make-disk-fixtures.py from rec-debian13-stack's recorded documents:\n"
            "app-rec-wiped's run (the secrets wiped at keys_done, then the boot stage fails), then\n")
    plan = open(os.path.join(REC, "04-plan", "stdout")).read()
    scen = "app-rec-unmounted"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(with_wipe(failed_boot()), "Built: app-rec-fail's run with bko-holt's wipe and keys_done in boot (open question 25)."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    write(scen, "30-status", load("status", (), MAPS, 0, only=True, wiped=True), unmounted_status(["mount", "boot", "close"]))
    write(scen, "31-plan", load("plan", (), MAPS, 0, only=True, wiped=True), raw=plan)
    write(scen, "32-mount", load("only-mount", (), MAPS, 0, commit=True, wiped=True),
          events=stream(one_stage("mount"), "Built: the recorded mount stage alone."))
    write(scen, "33-boot", load("only-boot", (), MAPS, 0, commit=True, wiped=True),
          events=stream(with_wipe(one_stage("boot")), "Built: the recorded boot stage alone, its wipe and keys_done again (no key step ran)."))
    write(scen, "34-close", load("only-close", (), MAPS, 0, commit=True, wiped=True), events=stream(one_stage("close"), "Built: the recorded close stage alone."))
    open(os.path.join(SC, scen, "README"), "w").write(
        base + "the tree unmounted from the shell (md1_crypt still open).  Try again's status gives\n"
        "mount, boot, close (the copy is complete: audit review P-1); bko-rescue runs them, with\n"
        "no secret, to Done.\n")
    scen = "app-rec-closed-wiped"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=1,
          events=stream(with_wipe(failed_boot()), "Built: app-rec-fail's run with bko-holt's wipe and keys_done in boot (open question 25)."),
          stderr="bko-holt load: boot: grub-install failed (exit status: 1)\n")
    st = unmounted_status(["open", "mount", "boot", "close"])
    for r in st["stages"]:
        if r["name"] == "assemble":
            r.update(state="not_done", why="missing: /dev/mapper/md1_crypt")
        elif r["name"] == "close":
            r.update(state="done", why="")
    st["open"] = {"containers": [], "pools": [], "mounted": []}
    write(scen, "30-status", load("status", (), MAPS, 0, only=True, wiped=True), st)
    open(os.path.join(SC, scen, "README"), "w").write(
        base + "closed (`--only close` from the shell).  Go on opens first, which needs md1_crypt's\n"
        "passphrase, wiped: Try again runs nothing (audit review P-1's neighbour).\n")


# What bko-holt says of two btrfs snapshots it couldn't restore: its own words
# (holt/src/load/late.rs, and exec.rs's missing_text), which demo-test.py checks.
GONE = "deleted beside it, so that snapper doesn't list it: "
MISSING = [
    ("@snapshots/7/snapshot", "the pack 3f0a is damaged", ".bko-holt-unfinished-271",
     "@snapshots/7/snapshot: failed: the pack 3f0a is damaged; what could be restored is in .bko-holt-unfinished-271; " + GONE + "/.snapshots/7/info.xml"),
    ("@snapshots/9/snapshot", "no room", None, "@snapshots/9/snapshot: skipped, no room; " + GONE + "/.snapshots/9/info.xml"),
]
MISSING_COUNT = "2 of 9 btrfs snapshots weren't restored completely"
HOW_KEPT = ("A name that starts with .bko-holt-unfinished is in the top level of the btrfs: if the system doesn't show that, mount the btrfs with -o subvolid=5.  It takes up space.  You may delete it, with btrfs subvolume delete.")
AGAIN = ("They are still in the backup.  To try them again, while this system stays on: --only open (where the disks are encrypted, "
         "or hold LVM, RAID or a pool), then this load again with --through close.  It keeps the snapshots that are whole.")


def missing_list():
    """MISSING as `failed.missing` and status have it."""
    out = []
    for path, _, kept, text in MISSING:
        at = "/." + path[1:]
        out.append({"path": path, "state": "incomplete", "at": at, "gone": [os.path.dirname(at) + "/info.xml"], "kept_as": kept,
                    "kept_at": None, "text": text})
    return out


def lacks_snapshots(events):
    """EVENTS, a run whose stages have the restore, with MISSING's snapshots
    left out (btrfs-snapshots.md, "When a snapshot fails"): one fails in the
    restore stage's last command, the other is skipped after it; every
    stage goes on, then `failed` with their names and `end` 7."""
    out = []
    last = max(e["n"] for e in events if isinstance(e, dict) and e.get("event") == "cmd" and e.get("stage") == "restore")
    lost = lambda name, i: {"event": name, "stage": "restore", "n": last, "path": MISSING[i][0], "at": "/." + MISSING[i][0][1:], "cause": MISSING[i][1],
                            "kept_as": MISSING[i][2], "text": MISSING[i][3]}
    for e in events[:-1]:
        if isinstance(e, dict) and e["event"] == "cmd_done" and e["stage"] == "restore" and e["n"] == last:
            out += [lost("snapshot_failed", 0), dict(e, status=1), lost("snapshot_skipped", 1)]
        else:
            out.append(e)
    missing = missing_list()
    text = "the system is restored and complete, but %s:\n%s%s\n%s" % (MISSING_COUNT, "".join("  %s\n" % m[3] for m in MISSING), HOW_KEPT, AGAIN)
    out.append({"event": "failed", "stage": "restore", "n": None, "code": "snapshots_failed", "program": None, "argv": None, "status": None,
                "signal": None, "text": text, "tail": [], "log": "/run/bko-holt/log/load.log", "missing": missing})
    return out + [dict(events[-1], exit=7, snapshots_missing=len(missing))]


def snapshots():
    """A restore that lacks two btrfs snapshots: Done names them, and Try
    again, with the secrets wiped, begins at the password; Go on's runs
    restore them.  (debian13-stack has no btrfs: its recorded documents
    stand in.)"""
    scen = "app-rec-snapshots"
    restore_base(scen)
    write(scen, "20-restore", load("close", KEY, MAPS, 2, commit=True), exit=7,
          events=stream(lacks_snapshots(with_wipe(whole_run())), "Built: the whole run, two btrfs snapshots of it missing (end 7)."),
          stderr="bko-holt load: WARNING: the system is restored and complete, but %s:\n" % MISSING_COUNT)
    st = reboot_status()
    for r in st["stages"]:
        if r["name"] == "restore":
            r.update(state="partly", why=MISSING_COUNT + ": " + ", ".join(m[0] for m in MISSING))
    st.update(next="mount", all_done=False, snapshots_missing=missing_list())
    st["marks"] = {"partitioned": ["vdb", "vdc"], "restore_started": True, "restore_complete": True, "boot": True}
    for t in st["targets"]:
        t["recorded"] = True
    write(scen, "30-status", load("status", (), MAPS, 0, only=True, wiped=True), st)
    # From the password on again: status as it is now, and Go on's runs.
    write(scen, "44-status", load("status", (), MAPS, 0), st)
    write(scen, "45-status", load("status", KEY, MAPS, 0), st)
    write(scen, "51-open", load("only-open", KEY, MAPS, 0, commit=True), events=stream(open_events(), "Built: the open stage (RT10o)."))
    for n, x in enumerate(STAGES[3:6], 52):
        ev = one_stage(x)
        write(scen, "%02d-%s" % (n, x), load("only-" + x, KEY, MAPS, 0, commit=True),
              events=stream(with_wipe(ev) if x == "boot" else ev, "Built: the recorded %s stage alone." % x))
    # Boot's keys_done wiped them again: close's run is from a new plan.
    write(scen, "55-plan", load("plan", (), MAPS, 0, only=True, wiped=True), raw=open(os.path.join(REC, "04-plan", "stdout")).read())
    write(scen, "56-close", load("only-close", (), MAPS, 0, commit=True, wiped=True), events=stream(one_stage("close"), "Built: the recorded close stage alone."))
    open(os.path.join(SC, scen, "README"), "w").write(
        "Built by ../../make-disk-fixtures.py from rec-debian13-stack's recorded documents: a restore\n"
        "that lacks two btrfs snapshots (snapshots_failed, exit 7), the secrets wiped in boot; status\n"
        "then, and Go on's runs from the password on, which restore them (btrfs-snapshots.md, \"When a\n"
        "snapshot fails\").  That machine has no btrfs: only the events and the status name one.\n")


def goon():
    """app-rec-debian13 gone on with: status's next is assemble, so each
    stage from it to close alone (--only STAGE --commit), to Done."""
    scen = "app-rec-goon"
    fresh(scen)
    src = os.path.join(SC, "app-rec-debian13")
    for c in sorted(os.listdir(src)):
        if os.path.isdir(os.path.join(src, c)):
            copy_call("app-rec-debian13", c, scen, c)
        elif c != "README":
            shutil.copy(os.path.join(src, c), os.path.join(SC, scen, c))
    for n, st in enumerate(STAGES[1:], 21):
        write(scen, "%02d-%s" % (n, st), load("only-" + st, KEY, MAPS, 0, commit=True),
              events=stream(one_stage(st), "Built: the recorded %s stage alone." % st))
    open(os.path.join(SC, scen, "README"), "w").write(
        "Built by ../../make-disk-fixtures.py: app-rec-debian13's recorded documents, and Go on's\n"
        "runs, each recorded stage from assemble to close alone, to Done.\n")


def goon_restart():
    """app-rec-goon on Haiku in the boot that partitioned (RT14, the review
    of 602cbef6): Go on's first run, --only assemble, is refused by
    bko-holt's restart mark (restart_needed, end 6, exit 6) as a --through
    run after partition is, so Restart to go on comes, naming assemble.
    After the restart, Go on is app-rec-goon's own."""
    scen = "app-rec-goon-restart"
    fresh(scen)
    src = os.path.join(SC, "app-rec-goon")
    for c in sorted(os.listdir(src)):
        # (Up to Review's plan: nothing runs after the stop.)
        if os.path.isdir(os.path.join(src, c)) and c < "20":
            copy_call("app-rec-goon", c, scen, c)
    why = "this system sees the new partitions only once restarted: restart it, then run the same load again; it goes on from assemble"
    ev = [start_of(["assemble"]), {"event": "restart_needed", "stage": "partition", "next": "assemble", "why": why}, end(6, secs=0.2)]
    write(scen, "21-assemble", load("only-assemble", KEY, MAPS, 0, commit=True), exit=6,
          events=stream(ev, "Built: Go on's first run in the boot that partitioned: bko-holt's stop for a restart (Haiku's, RT14), end 6."),
          stderr="bko-holt load: %s\n" % why)
    open(os.path.join(SC, scen, "README"), "w").write(
        "Built by ../../make-disk-fixtures.py: app-rec-goon on Haiku before the restart (RT14): Go on's\n"
        "first run (--only assemble) stops for a restart (restart_needed, end 6, exit 6).\n")


def open_cmds():
    """The open stage of rec-debian13-stack's disks after a reboot (RT10o),
    as bko-holt plans it: each member read back, then md's arrays
    assembled, the LUKS container opened, the volume group activated;
    built, not recorded (the names and UUIDs the recorded assemble's).
    (kind, argv, dev, why) each."""
    made = {}
    for e in rec_events(STAGE_CALLS["assemble"]):
        if e["event"] == "cmd" and e["argv"][:2] == ["mdadm", "--create"]:
            uuid = [a for a in e["argv"] if a.startswith("--uuid=")][0][7:]
            made[e["argv"][2]] = (uuid, [a for a in e["argv"] if a.startswith("/dev/vd")])
    cmds = []
    for node, (uuid, members) in sorted(made.items()):
        cmds += [("check", [], m, None) for m in members]
        stop = ("for m in %s; do b=$(basename \"$(readlink -f \"$m\")\"); for h in /sys/class/block/\"$b\"/holders/md*; do "
                "[ -e \"$h\" ] || continue; mdadm --stop \"/dev/${h##*/}\" || exit; done; done; " % " ".join(members))
        cmds.append(("run", ["sh", "-c", "[ -e %s ] || { %smdadm --assemble %s --run --uuid=%s %s; }" % (node, stop, node, uuid, " ".join(members))], None,
                     "md array %s: assembled from its members as they are, nothing made (unless %s is there already)" % (node.split("/")[-1], node)))
    cmds.append(("check", [], "/dev/md/1", None))
    cmds.append(("run", ["sh", "-c", "[ -e /dev/mapper/md1_crypt ] || cryptsetup open --key-file=/run/ht1-keys/passphrase /dev/md/1 md1_crypt"], None,
                 "LUKS on /dev/md/1: opened as md1_crypt, nothing made (unless it is open already)"))
    cmds.append(("check", [], "/dev/mapper/md1_crypt", None))
    cmds.append(("run", ["vgchange", "--devicesfile", "", "--devices", "/dev/mapper/md1_crypt", "--activate", "y", "--ignoreactivationskip",
                         "debian13-stack-vg"], None, "volume group debian13-stack-vg: activated as it is, nothing made"))
    return cmds


def open_plan():
    """The plan document's `open` (open question 38): open_cmds() as a
    stage's commands are given (PLAN_CMD)."""
    return [{"kind": kind, "argv": argv, "env": [["LC_ALL", "C"]] if argv else [], "why": why, "path": None, "dev": dev,
             "stdin": None, "stdin_bytes": None, "stdin_sha256": None, "private": False, "archiver": False}
            for kind, argv, dev, why in open_cmds()]


def open_events():
    """The open stage's run (open_cmds()), each command and its end."""
    cmds = open_cmds()
    st = dict(start_of(["partition"]))
    st.update(stages=["open"], stage_commands={"open": len(cmds)})
    ev = [st, {"event": "stage", "stage": "open", "commands": len(cmds)}]
    for n, (kind, argv, dev, why) in enumerate(cmds, 1):
        ev.append({"event": "cmd", "stage": "open", "n": n, "of": len(cmds), "kind": kind, "argv": argv,
                   "env": [["LC_ALL", "C"]] if argv else [], "why": why, "path": None, "dev": dev, "stdin_bytes": None,
                   "private": False, "archiver": None, "would": False})
        ev.append({"event": "cmd_done", "stage": "open", "n": n, "status": 0 if argv else None, "signal": None, "secs": 0.05})
    ev.append({"event": "stage_done", "stage": "open", "secs": 1.4, "checked": True})
    return ev + [end(0, secs=1.6)]


def reboot_status():
    """rec-debian13-stack's disks after a reboot mid-copy (J14, RT10o): what
    assemble made is there but closed, no record or mark of this session;
    Go on opens first.  Hand-edited from app-rec-goon's status."""
    st = json.loads(open(os.path.join(SC, "app-rec-debian13", "14-status", "stdout")).read())
    for r in st["stages"]:
        if r["name"] == "close":
            r.update(state="done", why="")
    st.update(next=None, all_done=True)
    st["marks"] = {"partitioned": [], "restore_started": False, "restore_complete": False, "boot": False}
    for t in st["targets"]:
        t.update(recorded=False, resumable=True)
    st["resume"] = {"go_on": True, "why": [], "stages": ["open", "mount", "restore", "boot", "close"]}
    st["open"] = {"containers": [], "pools": [], "mounted": []}
    return st


def reboot():
    """app-rec-debian13 after a reboot mid-copy: Go on opens (RT10o), then
    mount, restore, boot and close, each alone; Review's plan names
    erase_required for both disks (no record until open runs)."""
    scen = "app-rec-reboot"
    fresh(scen)
    src = os.path.join(SC, "app-rec-debian13")
    for c in sorted(os.listdir(src)):
        if os.path.isdir(os.path.join(src, c)):
            copy_call("app-rec-debian13", c, scen, c)
        elif c != "README":
            shutil.copy(os.path.join(src, c), os.path.join(SC, scen, c))
    st = reboot_status()
    write(scen, "14-status", load("status", (), MAPS, 0), st)
    write(scen, "15-status", load("status", KEY, MAPS, 0), st)
    plan = json.loads(open(os.path.join(SC, "app-rec-debian13", "13-plan", "stdout")).read())
    plan["problems"] = [{"code": "erase_required",
                         "text": "%s -> /dev/%s: it carries this layout's own identifiers (an earlier restore's, or the source's own disk as found), and this session has no record that load wrote it; give --erase /dev/%s to wipe it" % (s, t, t),
                         "disk": s, "target": t, "ours": True, "same_identity": False} for s, t in (("vda", "vdb"), ("vdb", "vdc"))]
    plan["ok"] = False
    plan["exit"] = 4
    plan["open"] = open_plan()
    write(scen, "13-plan", load("plan", KEY, MAPS, 0, only=True), plan, exit=4)
    write(scen, "21-open", load("only-open", KEY, MAPS, 0, commit=True),
          events=stream(open_events(), "Built: the open stage after a reboot (RT10o)."))
    for n, st_ in enumerate(STAGES[3:], 22):
        write(scen, "%02d-%s" % (n, st_), load("only-" + st_, KEY, MAPS, 0, commit=True),
              events=stream(one_stage(st_), "Built: the recorded %s stage alone." % st_))
    open(os.path.join(SC, scen, "README"), "w").write(
        "Built by ../../make-disk-fixtures.py: app-rec-debian13 after a reboot mid-copy (RT10o): its\n"
        "status hand-edited (nothing recorded, Go on opens first), Review's plan with erase_required\n"
        "for both disks and open's commands (open question 38), and Go on's runs: open (built), then\n"
        "the recorded mount to close, each alone.\n")


def closed():
    """app-rec-debian13 in the same session after close, the copy begun
    (RT10o's review): status's records and marks still here, Go on opens
    first; Review's plan, over every stage, has assemble run again
    (remake_after_restore), which Go on's runs never do."""
    scen = "app-rec-closed"
    fresh(scen)
    src = os.path.join(SC, "app-rec-reboot")
    for c in sorted(os.listdir(src)):
        if os.path.isdir(os.path.join(src, c)):
            copy_call("app-rec-reboot", c, scen, c)
        elif c != "README":
            shutil.copy(os.path.join(src, c), os.path.join(SC, scen, c))
    st = reboot_status()
    st["marks"].update(partitioned=["vdb", "vdc"], restore_started=True)
    for t in st["targets"]:
        t["recorded"] = True
    write(scen, "14-status", load("status", (), MAPS, 0), st)
    write(scen, "15-status", load("status", KEY, MAPS, 0), st)
    plan = json.loads(open(os.path.join(SC, "app-rec-debian13", "13-plan", "stdout")).read())
    plan["problems"] = [{"code": "remake_after_restore",
                         "text": "%s -> /dev/%s: assemble would make what it makes anew there, over the copy this session's restore began on it; to start again, run --only partition with --erase /dev/%s, which wipes it first" % (s, t, t),
                         "disk": s, "target": t, "stage": "assemble"} for s, t in (("vda", "vdb"), ("vdb", "vdc"))]
    plan["ok"] = False
    plan["exit"] = 4
    write(scen, "13-plan", load("plan", KEY, MAPS, 0, only=True), plan, exit=4)
    open(os.path.join(SC, scen, "README"), "w").write(
        "Built by ../../make-disk-fixtures.py: app-rec-reboot in the same session after close, the copy\n"
        "begun (RT10o's review): status with the records and marks, Go on opening first, Review's plan\n"
        "with remake_after_restore for both disks and no `open` (a bko-holt before open question 38),\n"
        "and Go on's runs as app-rec-reboot's.\n")


# ---- lovelace: hand-written by fit's rules ---------------------------------

SAMSUNG = 500_107_862_016
WDRED = 2_000_398_934_016
OTHERS_A = 35_107_862_016          # sda1 (EFI), sda2 (/boot), sda4 (swap)
ROOT_OLD = SAMSUNG - OTHERS_A       # sda3, LUKS, ext4 /: 465 GB
ROOT_USED = 41_700_000_000
SRV_OLD = WDRED - 1_048_576
SRV_USED = 1_210_000_000_000


def margin(used):
    return max(GiB, used * 5 // 100)


def needed(used):
    # statvfs's size leaves out the metadata: a little above used + margin.
    return used + margin(used) + used // 400


def size(src, node_bytes):
    """sizes[] for old disk SRC on a disk of NODE_BYTES, as fit gives it."""
    old, used, other, mount, part, total = {
        "sda": (ROOT_OLD, ROOT_USED, OTHERS_A, "/", "sda3", SAMSUNG),
        "sdb": (SRV_OLD, SRV_USED, WDRED - SRV_OLD, "/srv", "sdb1", WDRED),
    }[src]
    v = {"source": src, "verdict": "same", "fit_pct": None, "change_pct": None, "partition": part, "mount": mount,
         "old_bytes": old, "new_bytes": None, "used_bytes": used, "margin_bytes": None, "needed_bytes": None,
         "most_bytes": None, "data_fits": None, "reason": None, "fill": False, "grow": None, "why": None}
    if node_bytes == total:
        return v
    if node_bytes > total:
        extra = node_bytes - total
        pct = -(-extra * 100 // old)
        # --fit SRC=fill: the largest takes the extra, in whole MiB.
        v.update(verdict="bigger", data_fits=True,
                 grow={"possible": True, "to_bytes": old + extra // (1 << 20) * (1 << 20), "why": None,
                       "mount_stays": None, "unused_bytes": 0})
        if pct <= 99:
            v.update(fit_pct=pct, new_bytes=old + extra, change_pct=round(extra * 1000 / old) / 10)
        return v
    most = (node_bytes - other) // (1 << 20) * (1 << 20)
    need = needed(used)
    v.update(margin_bytes=margin(used), needed_bytes=need, most_bytes=most, data_fits=need <= most)
    if need > most:
        v.update(verdict="data_wont_fit", reason="data",
                 why="%s holds %d bytes; the most it could get on this disk is %d bytes" % (mount, used, most))
        return v
    change = round((old - most) * 1000 / old) / 10
    pct = -(-(old - most) * 100 // old)
    # --fit SRC=PCT takes up to 99 % (RT10n); past it, --fit SRC=fill.
    v.update(verdict="smaller", fit_pct=pct if pct <= 99 else None, fill=pct > 99,
             new_bytes=most, change_pct=change)
    return v


def cand(node, by_id, size_bytes, model, serial, transport, contents=(), refused=None, removable=False):
    return {"node": node, "path": "/dev/" + node, "by_id": by_id, "size_bytes": size_bytes, "model": model,
            "serial": serial, "wwid": None, "sector": 512, "transport": transport, "removable": removable,
            "serial_shared": False, "target_of": None, "ours": False, "blank": not contents,
            "contents": list(contents), "refused": refused, "erase_needed": bool(contents),
            "sizes": [] if refused else [size("sda", size_bytes), size("sdb", size_bytes)]}


CT1000 = cand("nvme0n1", "/dev/disk/by-id/nvme-CT1000P3PSSD8_2318E6F3A9C1", 1_000_204_886_016, "CT1000P3PSSD8", "2318E6F3A9C1", "nvme")
WDRED_HERE = cand("sdb", "/dev/disk/by-id/ata-WDC_WD20EFRX-68EUZN0_WD-WCC4M5XK7HPL", WDRED, "WDC WD20EFRX-68EUZN0", "WD-WCC4M5XK7HPL", "sata",
                  contents=[{"dev": "sdb1", "type": "crypto_LUKS", "label": None, "size_bytes": SRV_OLD, "used_bytes": None}])
KINGSTON = cand("sda", "/dev/disk/by-id/ata-KINGSTON_SA400S37480G_50026B7782A1F3C4", 480_103_981_056, "KINGSTON SA400S37480G", "50026B7782A1F3C4", "sata",
                contents=[{"dev": "sda1", "type": "ext4", "label": "photos", "size_bytes": 480_102_000_000, "used_bytes": 312_000_000_000}])
STICK = cand("sdc", "/dev/disk/by-id/usb-SanDisk_Ultra_4C530001240526108341-0:0", 32_015_679_488, "SanDisk Ultra", "4C530001240526108341", "usb",
             contents=[{"dev": "sdc3", "type": "vfat", "label": "BACKOTTER", "size_bytes": 268_435_456, "used_bytes": None}],
             refused={"code": "boot_disk", "text": "sdc is the disk this system booted from; never a target"}, removable=True)
WD320 = cand("sda", "/dev/disk/by-id/ata-WDC_WD3200AAKX-00ERMA0_WD-WCAV2K318842", 320_072_933_376, "WDC WD3200AAKX", "WD-WCAV2K318842", "sata")
TS64 = cand("sdd", "/dev/disk/by-id/ata-TS64GSSD370S_F431270087", 64_023_257_088, "TS64GSSD370S", "F431270087", "sata")

SOURCES = [
    {"name": "sda", "size_bytes": SAMSUNG, "model": "Samsung SSD 870 EVO 500GB", "serial": "S6PXNM0T412345A", "wwid": None,
     "sector": 512, "table": "gpt", "mounts": ["/", "/boot", "/boot/efi"],
     "largest": {"partition": "sda3", "size_bytes": ROOT_OLD, "holds": "LUKS2, ext4", "mount": "/", "used_bytes": ROOT_USED}},
    {"name": "sdb", "size_bytes": WDRED, "model": "WDC WD20EFRX-68EUZN0", "serial": "WD-WCC4M5XK7HPL", "wwid": None,
     "sector": 512, "table": "gpt", "mounts": ["/srv"],
     "largest": {"partition": "sdb1", "size_bytes": SRV_OLD, "holds": "LUKS2, ext4", "mount": "/srv", "used_bytes": SRV_USED}},
]

REFORMAT = [
    {"mount": "/", "type": "ext4", "to": {"xfs": None, "btrfs": {"code": "reformat_refused", "reason": "no_fsck",
     "text": "--reformat /=btrfs: the source doesn't have btrfs-progs installed; install it there and back up again, or the restored system has no fsck or repair for btrfs"}}},
    {"mount": "/boot", "type": "ext4", "to": {
        "xfs": {"code": "reformat_refused", "reason": "grub_reads", "text": "--reformat /boot=xfs: GRUB reads /boot from it; under GRUB, --reformat makes ext4 only"},
        "btrfs": {"code": "reformat_refused", "reason": "grub_reads", "text": "--reformat /boot=btrfs: GRUB reads /boot from it; under GRUB, --reformat makes ext4 only"}}},
    {"mount": "/srv", "type": "ext4", "to": {"xfs": None, "btrfs": None}},
]

TEXT = """# bko-holt load plan for /run/bko-rescue/layout.json
# Source: lovelace, Debian GNU/Linux 13 (trixie), UEFI boot with grub, dumped 2026-11-22T01:00:11Z
#
# Disks:
#   sda (466 GiB) -> {sda}
#   sdb (1.8 TiB) -> {sdb}

# ---- partition ----
# sda -> {sda}: clear the old table and signatures
wipefs --all {sda}
sfdisk --wipe always --wipe-partitions always {sda} <<'EOF'
label: gpt
label-id: 7D2B4E10-3C9A-4F6B-9E21-5A8C0D4F3B77
first-lba: 2048
{sda}p1 : start=2048, size=1048576, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, uuid=0D6C2B6E-7F1A-4B44-9E8E-3C3A5A1D9B21
EOF
# ---- assemble ----
# cryptroot: LUKS2, the source's UUID and cipher, a new key
cryptsetup luksFormat --batch-mode --type=luks2 --uuid=6f1c2a9e-4b7d-4f3e-a2c1-9d8e7f6a5b4c --key-file /run/bko-rescue/k0 {sda}3
cryptsetup open --key-file /run/bko-rescue/k0 {sda}3 cryptroot
# ---- format ----
mke2fs -F -q -t ext4 -O none,has_journal,ext_attr,dir_index,filetype,extent,64bit,flex_bg,sparse_super,large_file,huge_file,dir_nlink,extra_isize,metadata_csum /dev/mapper/cryptroot
"""


def human(n):
    """report.rs's `human`: binary units, one decimal under 100."""
    units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]
    v, i = float(n), 0
    while v >= 1024 and i < len(units) - 1:
        v /= 1024
        i += 1
    if i == 0:
        return "%d B" % n
    if v >= 100 or abs(v - round(v)) < 0.05:
        return "%d %s" % (round(v), units[i])
    return "%.1f %s" % (v, units[i])


def describe(c):
    """target.rs's `TargetDisk::describe` of candidate C."""
    s = "%s (%s" % (c["path"], human(c["size_bytes"]))
    if c["model"]:
        s += ", " + c["model"]
    if c["serial"]:
        s += ", serial " + c["serial"]
    return s + ")"


def plan(cands, targets, maps=(), keys_given=False, fit=None, reformat=(), extra_problems=(), only=False, left_out=()):
    """A plan document: CANDS here, TARGETS {source: (cand, matched_by)}.
    ONLY: given --only-disk for each target, so every other disk is a
    bystander (target.rs's `refusal` and `map_disks`).  LEFT_OUT: the old
    disks --leave-out-disk names, listed with no target and no problem."""
    cands = json.loads(json.dumps(cands))
    disks, problems, notes, fits = [], [], [], []
    for src in SOURCES:
        t = targets.get(src["name"])
        target = None
        if t is not None:
            c, by = t
            c = next(x for x in cands if x["node"] == c["node"])
            c["target_of"] = src["name"]
            # The candidate's own verdict (hand-set ones too).
            sz = next((z for z in c["sizes"] if z["source"] == src["name"]), None) or size(src["name"], c["size_bytes"])
            target = dict({k: c[k] for k in ("node", "path", "by_id", "size_bytes", "model", "serial", "wwid", "sector", "transport", "removable")},
                          matched_by=by, same_identity=c["serial"] == src["serial"], blank=c["blank"], contents=c["contents"],
                          ours=False, recorded=False, erase=bool(maps), will_erase=True, writes=["partition", "assemble", "format"],
                          size=None if sz["verdict"] == "same" else sz)
            if sz["verdict"] != "same" and fit is None and sz["verdict"] != "bigger":
                problems.append({"code": "target_too_small", "text": "%s -> %s: the target is smaller than the source (%d < %d bytes); --fit %s=%s would fit it"
                                 % (src["name"], c["path"], c["size_bytes"], src["size_bytes"], src["name"], sz["fit_pct"]),
                                 "disk": src["name"], "target": c["node"], "target_bytes": c["size_bytes"], "source_bytes": src["size_bytes"]})
            # Old disk 1's own --fit: no other disk changes (RT10n).
            if fit is not None and src["name"] == "sda":
                old = src["largest"]["size_bytes"]
                if sz["verdict"] == "bigger" and fit in ("fill", "fill-lv"):
                    new = sz["grow"]["to_bytes"]
                elif sz["verdict"] == "bigger":
                    new = old + min(c["size_bytes"] - src["size_bytes"], old * fit // 100)
                elif sz["verdict"] == "same":
                    new = old
                else:
                    new = sz["new_bytes"]
                fits.append({"disk": src["name"], "target": c["node"], "pct": fit, "flag": "--fit sda=%s" % fit, "sector": 512,
                             "old_bytes": src["size_bytes"], "new_bytes": c["size_bytes"],
                             "old_last_sector": src["size_bytes"] // 512 - 34, "new_last_sector": c["size_bytes"] // 512 - 34,
                             "partition": {"number": 3 if src["name"] == "sda" else 1, "name": src["largest"]["partition"], "what": "ext4 in LUKS2",
                                           "old_sectors": old // 512, "new_sectors": new // 512},
                             "moved": [], "data": [], "notes": []})
                # --fit sda=fill-lv: the LV grown with it (fit[].lv).
                lv = (sz.get("grow") or {}).get("lv")
                if fit == "fill-lv" and lv:
                    fits[-1]["lv"] = {"name": lv["name"], "mount": lv["mount"], "what": "ext4", "old_bytes": lv["old_bytes"], "new_bytes": lv["to_bytes"]}
                    fits[-1]["notes"].append("%s grows by %d bytes, and its ext4 with it" % (lv["name"], lv["to_bytes"] - lv["old_bytes"]))
                if new != old:
                    notes.append({"code": "fit_change", "text": "%s -> %s: %s from %d to %d bytes (--fit sda=%s)" % (src["name"], c["path"], src["largest"]["partition"], old, new, fit),
                                  "disk": src["name"], "target": c["node"]})
        elif src["name"] not in left_out:
            problems.append({"code": "not_mapped", "text": "%s: no target disk; give --map %s=DEV" % (src["name"], src["name"]), "disk": src["name"]})
        disks.append({"source": src, "target": target})
    if not keys_given:
        problems.append({"code": "key_needed", "text": "cryptroot: give its new passphrase with --key-file cryptroot=FILE", "name": "cryptroot", "group": "cryptroot"})
    problems.extend(extra_problems)
    for m in reformat:
        mount, to = m.split("=")
        notes.append({"code": "reformat", "text": "%s is made as %s" % (mount, to), "mount": mount, "from": "ext4", "to": to})
    if only:
        nodes = [t[0]["node"] for t in targets.values()]
        alone = [c for c in cands if c["node"] not in nodes]
        for c in alone:
            if c["refused"] is None:
                c["refused"] = {"code": "bystander", "text": "%s is left alone (--only-disk); never a target" % c["path"]}
        if alone:
            notes.append({"code": "bystanders", "text": "left alone (--only-disk, --exclude-disk): %s; never a target, never written"
                          % "; ".join(describe(c) for c in alone), "disks": [c["node"] for c in alone]})
    tg = {s: (targets[s][0]["path"] if s in targets else "/dev/" + s) for s in ("sda", "sdb")}
    return {
        "format": "bko-holt-plan", "schema": 1, "version": "0.2.6", "generated": GEN, "dry_run": False,
        "ok": not problems, "exit": 4 if problems else 0, "plan_sha256": sha(len(maps) * 7 + {None: 0, "fill": 100, "fill-lv": 101}.get(fit, fit) + 3 * len(reformat) + int(keys_given)),
        "layout": {"path": "/run/bko-rescue/s-1-0/layout.json", "sha256": sha(1)},
        "args": ["load", "/run/bko-rescue/s-1-0/layout.json", "--json"],
        "source": {"hostname": "lovelace", "os": {"id": "debian", "version_id": "13", "name": "Debian GNU/Linux 13 (trixie)"},
                   "family": "linux", "arch": "x86_64", "boot_mode": "uefi", "loader": "grub",
                   "generated": "2026-11-22T01:00:11Z", "dmi_uuid": "4c4c4544-0042-4b10-8031-b3c04f4e3332", "reformat_possible": True},
        "here": {"dmi_uuid": "5a6b7c8d-1e2f-4a3b-8c4d-5e6f7a8b9c0d", "boot_mode": "uefi", "efivars": True, "arch": "x86_64",
                 "privileged": True, "same_machine": False},
        "disks": disks, "candidates": cands,
        "erase": [c[0]["by_id"] for c in targets.values()] if maps else [],
        "keys": [{"group": "cryptroot", "kind": "luks", "names": ["cryptroot", "cryptsrv"], "devices": ["sda3", "sdb1"],
                  "holds": ["/", "/srv"], "unlock": "passphrase", "given": keys_given, "new_ok": True,
                  "min_bytes": 1, "max_bytes": 512, "shared_at_boot": True}],
        "tokens": [], "reformat": REFORMAT, "fit": fits, "problems": problems, "notes": notes,
        "stages": [{"name": "partition", "commands": [{"kind": "run", "argv": ["wipefs", "--all", tg["sda"]], "env": [["LC_ALL", "C"]],
                                                       "why": "sda -> %s: clear the old table and signatures" % tg["sda"], "path": None, "dev": None,
                                                       "stdin": None, "stdin_bytes": None, "stdin_sha256": None, "private": False, "archiver": False}]}],
        "text": TEXT.format(sda=tg["sda"], sdb=tg["sdb"]),
    }


STATUS_FRESH = {
    "format": "bko-holt-status", "schema": 1, "version": "0.2.6", "generated": GEN, "dry_run": False, "exit": 0,
    "target": "/mnt/bko-target",
    "stages": [{"name": n, "state": "not_done" if n in ("partition", "close") else "unknown", "why": ""} for n in
               ("partition", "assemble", "format", "mount", "restore", "boot", "close")],
    "next": "partition", "all_done": False,
    "marks": {"partitioned": [], "restore_started": False, "restore_complete": False, "boot": False},
    "targets": [{"source": "sda", "node": "nvme0n1", "ours": False, "same_identity": False, "recorded": False},
                {"source": "sdb", "node": "sdb", "ours": True, "same_identity": True, "recorded": False}],
    "temporary_keys": [], "resume": {"go_on": False, "why": ["nothing of this layout's is on these disks"]},
    "open": {"containers": [], "pools": [], "mounted": []}, "problems": [],
}

CT = "*nvme-CT1000P3PSSD8*"
WD = "*WDC_WD20EFRX*"
KG = "*KINGSTON*"
W3 = "*WD3200AAKX*"


def lovelace(scen="app-lovelace", version="stick-three", review=None, tweak=None):
    fresh(scen)
    stick(scen, version)
    cands = json.loads(json.dumps([CT1000, WDRED_HERE, KINGSTON, STICK]))
    if tweak is not None:
        tweak(cands)
    n = [10]

    def w(argv, doc):
        write(scen, "%02d" % n[0], argv, doc)
        n[0] += 1
    w(load("plan"), plan(cands, {"sdb": (WDRED_HERE, "serial")}))
    # The Crucial for old disk 1, then both named on OK.
    w(load("plan", maps=[("sda", CT)], erase=1), plan(cands, {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1]))
    w(load("plan", maps=[("sda", CT), ("sdb", WD)], erase=2), plan(cands, {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}, maps=[1, 2]))
    keys = ("cryptroot", "cryptsrv")
    both = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}
    doc = plan(cands, both, maps=[1, 2], keys_given=True, only=True)
    if review is not None:
        review(doc)
    # Review's plans: --only-disk for both targets (review_load).
    w(load("plan", keys, [("sda", CT), ("sdb", WD)], 2, only=True), doc)
    w(load("plan", keys, [("sda", CT), ("sdb", WD)], 2, reformat=["/srv=xfs"], only=True), plan(cands, both, maps=[1, 2], keys_given=True, reformat=["/srv=xfs"], only=True))
    # The Kingston: the offer's second plan, then on.
    kg = {"sda": (KINGSTON, "map"), "sdb": (WDRED_HERE, "serial")}
    w(load("plan", maps=[("sda", KG)], erase=1, fit=5), plan(cands, kg, maps=[1], fit=5))
    kg2 = {"sda": (KINGSTON, "map"), "sdb": (WDRED_HERE, "map")}
    w(load("plan", maps=[("sda", KG), ("sdb", WD)], erase=2, fit=5), plan(cands, kg2, maps=[1, 2], fit=5))
    w(load("plan", keys, [("sda", KG), ("sdb", WD)], 2, fit=5, only=True), plan(cands, kg2, maps=[1, 2], keys_given=True, fit=5, only=True))
    # The Crucial grown to fill (--fit sda=fill): the much bigger disk's
    # second plan, then on to Review.
    ct = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "serial")}
    w(load("plan", maps=[("sda", CT)], erase=1, fit="fill"), plan(cands, ct, maps=[1], fit="fill"))
    w(load("plan", maps=[("sda", CT), ("sdb", WD)], erase=2, fit="fill"), plan(cands, both, maps=[1, 2], fit="fill"))
    w(load("plan", keys, [("sda", CT), ("sdb", WD)], 2, fit="fill", only=True), plan(cands, both, maps=[1, 2], keys_given=True, fit="fill", only=True))
    for k in ((), keys):
        w(load("status", k, [("sda", CT), ("sdb", WD)]), STATUS_FRESH)
        w(load("status", k, [("sda", KG), ("sdb", WD)], fit=5), STATUS_FRESH)
        w(load("status", k, [("sda", CT), ("sdb", WD)], fit="fill"), STATUS_FRESH)
    # Disks again after the keys (a problem's fix): no --only-disk.
    w(load("plan", keys, [("sda", CT), ("sdb", WD)], 2), plan(cands, both, maps=[1, 2], keys_given=True))
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: rescue-screens.md's lovelace.\n")


def lovelace_small():
    scen = "app-lovelace-small"
    fresh(scen)
    stick(scen)
    cands = [WD320, WDRED_HERE, TS64, STICK]
    n = [10]

    def w(argv, doc):
        write(scen, "%02d" % n[0], argv, doc)
        n[0] += 1
    w(load("plan"), plan(cands, {"sdb": (WDRED_HERE, "serial")}))
    pct = size("sda", WD320["size_bytes"])["fit_pct"]
    w(load("plan", maps=[("sda", W3)], erase=1, fit=pct), plan(cands, {"sda": (WD320, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1], fit=pct))
    w(load("plan", maps=[("sda", W3), ("sdb", WD)], erase=2, fit=pct), plan(cands, {"sda": (WD320, "map"), "sdb": (WDRED_HERE, "map")}, maps=[1, 2], fit=pct))
    w(load("plan", ("cryptroot", "cryptsrv"), [("sda", W3), ("sdb", WD)], 2, fit=pct, only=True),
      plan(cands, {"sda": (WD320, "map"), "sdb": (WDRED_HERE, "map")}, maps=[1, 2], keys_given=True, fit=pct, only=True))
    for k in ((), ("cryptroot", "cryptsrv")):
        w(load("status", k, [("sda", W3), ("sdb", WD)], fit=pct), STATUS_FRESH)
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: the \"Too small for the data\" variant.\n")


SAMSUNG525 = cand("sda", "/dev/disk/by-id/ata-Samsung_SSD_525GB_S7A2NX0W501234B", 525_112_255_488, "Samsung SSD 525GB", "S7A2NX0W501234B", "sata")
KG200 = cand("sdd", "/dev/disk/by-id/ata-KINGSTON_SA400S37200G_50026B7682B05D11", 200_049_647_616, "KINGSTON SA400S37200G", "50026B7682B05D11", "sata")
TOSHIBA = cand("sde", "/dev/disk/by-id/ata-TOSHIBA_DT01ACA040_Z4K7PL0AS", 400_088_457_216, "TOSHIBA DT01ACA040", "Z4K7PL0AS", "sata")
for z in TOSHIBA["sizes"]:
    z.update(verdict="cant_resize", fit_pct=None, change_pct=None, new_bytes=None, data_fits=None, most_bytes=None,
             needed_bytes=None, margin_bytes=None, reason="resize",
             why="the partition after / can't be moved: bko-holt moves only what follows the largest one at the end of the disk")


def lovelace_sizes():
    scen = "app-lovelace-sizes"
    fresh(scen)
    stick(scen)
    cands = [SAMSUNG525, KG200, TOSHIBA, WDRED_HERE, STICK]
    n = [10]

    def w(argv, doc):
        write(scen, "%02d" % n[0], argv, doc)
        n[0] += 1
    w(load("plan"), plan(cands, {"sdb": (WDRED_HERE, "serial")}))
    pct = size("sda", SAMSUNG525["size_bytes"])["fit_pct"]
    w(load("plan", maps=[("sda", "*Samsung_SSD_525GB*")], erase=1, fit=pct), plan(cands, {"sda": (SAMSUNG525, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1], fit=pct))
    w(load("plan", maps=[("sda", "*Samsung_SSD_525GB*")], erase=1), plan(cands, {"sda": (SAMSUNG525, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1]))
    # The Kingston 200 GB: past --fit-largest's 50 %, the decision's second
    # plan with --fit sda=65.
    kp = size("sda", KG200["size_bytes"])["fit_pct"]
    w(load("plan", maps=[("sda", "*KINGSTON_SA400S37200G*")], erase=1, fit=kp), plan(cands, {"sda": (KG200, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1], fit=kp))
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: the size screens' other rows.\n")


def lovelace_trouble():
    scen = "app-lovelace-trouble"
    fresh(scen)
    stick(scen)
    cands = [CT1000, WDRED_HERE, KINGSTON, STICK]
    n = [10]

    def w(argv, doc):
        write(scen, "%02d" % n[0], argv, doc)
        n[0] += 1
    w(load("plan"), plan(cands, {"sdb": (WDRED_HERE, "serial")}))
    w(load("plan", maps=[("sda", CT)], erase=1), plan(cands, {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1]))
    # Both named: the key is kept on another disk (key_blocked).
    elsewhere = plan(cands, {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}, maps=[1, 2])
    elsewhere["keys"][0]["unlock"] = "key_file_elsewhere"
    elsewhere["problems"] = [x for x in elsewhere["problems"] if x["code"] != "key_needed"]
    elsewhere["ok"], elsewhere["exit"] = True, 0
    w(load("plan", maps=[("sda", CT), ("sdb", WD)], erase=2), elsewhere)
    w(load("status", (), [("sda", CT), ("sdb", WD)]), STATUS_FRESH)
    # The Kingston's second plan has no answer: the fake's exit 98.
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: lovelace's problems on the way to Review.\n")


def lovelace_luks():
    """app-lovelace, its layout keeping two LUKS2 headers and its copy
    saying so (hand-made from stick-layouts' recorded copy), luks-headers' recorded
    fetch (scenarios/luks-headers/02-fetch, any snapshot), and every load
    given --luks-header-dir (open question 12)."""
    scen = "app-lovelace-luks"
    lovelace(scen)
    # The layout's storage.luks_headers: the two the recorded fetch returns
    # (uc24-fde's, as record-luks.py made them), so the copy's count, the
    # layout and the fetch agree (oq12 review); its bytes and SHA-256 then.
    rows = json.loads(open(os.path.join(SC, "luks-headers", "02-fetch", "stdout")).read())["headers"]
    corpus = os.path.join(HERE, "..", "..", "holt", "tests", "corpus", "uc24-fde", "src.json")
    kept = {h["file"]: h for h in json.load(open(corpus))["storage"]["luks_headers"]}
    o = os.path.join(SC, scen, "03-copy", "out")
    lay = json.loads(open(o).read())
    lay["storage"]["luks_headers"] = [dict(kept[r["file"]], bytes=r["bytes"], sha256=r["sha256"]) for r in rows]
    body = (json.dumps(lay, indent=2, ensure_ascii=False) + "\n").encode()
    with open(o, "wb") as f:
        f.write(body)
    p = os.path.join(SC, scen, "03-copy", "stdout")
    doc = json.loads(open(p).read())
    doc["luks_headers"] = len(rows)
    doc["bytes"], doc["sha256"] = len(body), hashlib.sha256(body).hexdigest()
    with open(p, "w") as f:
        f.write(json.dumps(doc, separators=(",", ":")) + "\n")
    copy_call("luks-headers", "02-fetch", scen, "04-luks-headers")
    a = os.path.join(SC, scen, "04-luks-headers", "argv")
    words = open(a).read().split("\n")
    words[words.index("--snapshot") + 1] = "*"
    with open(a, "w") as f:
        f.write("\n".join(words))
    for c in sorted(os.listdir(os.path.join(SC, scen))):
        a = os.path.join(SC, scen, c, "argv")
        if not os.path.exists(a):
            continue
        words = open(a).read().rstrip("\n").split("\n")
        if words[0] == "load":
            at = words.index("--snapshot") + 2
            words[at:at] = ["--luks-header-dir", "*"]
            with open(a, "w") as f:
                f.write("\n".join(words) + "\n")
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: app-lovelace, its layout keeping two LUKS2 headers\n"
                "(the copy's luks_headers 2), fetched by luks-headers' recorded call before the first plan.\n")


def lovelace_luks_older():
    """app-lovelace-luks restored from an older backup (open question 15):
    the api document snapshot-layout's recorded one (it lists
    snapshot_layout), and snapshot-layout's recorded 02-older (any
    snapshot) as 05-snapshot-layout, OUT app-lovelace-luks' layout: Disks
    asks the chosen snapshot for its own layout, then fetches its headers
    from the same snapshot, and never runs stick --copy."""
    scen = "app-lovelace-luks-older"
    if os.path.exists(os.path.join(SC, scen)):
        shutil.rmtree(os.path.join(SC, scen))
    shutil.copytree(os.path.join(SC, "app-lovelace-luks"), os.path.join(SC, scen))
    shutil.rmtree(os.path.join(SC, scen, "01-version"))
    copy_call("snapshot-layout", "01-version", scen, "01-version")
    copy_call("snapshot-layout", "02-older", scen, "05-snapshot-layout")
    a = os.path.join(SC, scen, "05-snapshot-layout", "argv")
    words = open(a).read().rstrip("\n").split("\n")
    words[words.index("--snapshot") + 1] = "*"
    with open(a, "w") as f:
        f.write("\n".join(words) + "\n")
    shutil.copyfile(os.path.join(SC, scen, "03-copy", "out"), os.path.join(SC, scen, "05-snapshot-layout", "out"))
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: app-lovelace-luks, its bko-holt asking the chosen\n"
                "snapshot for its own layout (snapshot-layout's recorded 02-older, any snapshot, OUT the luks\n"
                "layout), then fetching the headers from the same snapshot; its stick --copy never asked.\n")


def lovelace_unchecked():
    """app-lovelace whose bko-holt asks each snapshot for its own layout
    (holt-json.md's open question 22): snapshot-layout's recorded
    01-version (it lists snapshot_layout) and its recorded 05-before
    (no_system_json, any snapshot) as 05-snapshot-layout.  And
    ../rustic/unchecked: lovelace's backups, the second newest tagged
    bko-unchecked (and weekly).  Disks for that backup stops on a problem
    screen, and never runs stick --copy or a plan."""
    scen = "app-lovelace-unchecked"
    if os.path.exists(os.path.join(SC, scen)):
        shutil.rmtree(os.path.join(SC, scen))
    shutil.copytree(os.path.join(SC, "app-lovelace"), os.path.join(SC, scen))
    shutil.rmtree(os.path.join(SC, scen, "01-version"))
    copy_call("snapshot-layout", "01-version", scen, "01-version")
    copy_call("snapshot-layout", "05-before", scen, "05-snapshot-layout")
    a = os.path.join(SC, scen, "05-snapshot-layout", "argv")
    words = open(a).read().rstrip("\n").split("\n")
    words[words.index("--snapshot") + 1] = "*"
    with open(a, "w") as f:
        f.write("\n".join(words) + "\n")
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: app-lovelace, its bko-holt asking the chosen\n"
                "snapshot for its own layout and told no_system_json (snapshot-layout's recorded 05-before, any\n"
                "snapshot).  With ../../rustic/unchecked (the second newest tagged bko-unchecked): open question 22.\n")
    r = os.path.join(HERE, "rustic")
    dst = os.path.join(r, "unchecked")
    if os.path.exists(dst):
        shutil.rmtree(dst)
    shutil.copytree(os.path.join(r, "lovelace"), dst)
    snaps = os.path.join(dst, "02-snapshots", "stdout")
    text = open(snaps).read()
    empty = '"tags": []'
    at = [i for i in range(len(text)) if text.startswith(empty, i)][1]
    with open(snaps, "w") as f:
        f.write(text[:at] + '"tags": ["weekly", "bko-unchecked"]' + text[at + len(empty):])


def newest_unchecked():
    """../rustic/unchecked-newest: lovelace's backups, the newest tagged
    bko-unchecked, so Snapshot's first row chooses nothing (holt-json.md's
    open question 28).  ../rustic/unchecked-only: the newest alone, tagged
    the same.  Both with app-lovelace-unchecked's bko-holt."""
    r = os.path.join(HERE, "rustic")
    for name, keep in (("unchecked-newest", None), ("unchecked-only", 1)):
        dst = os.path.join(r, name)
        if os.path.exists(dst):
            shutil.rmtree(dst)
        shutil.copytree(os.path.join(r, "lovelace"), dst)
        for call in ("02-snapshots", "04-snapshots-recovery"):
            p = os.path.join(dst, call, "stdout")
            doc = json.load(open(p))
            snaps = doc[0]["snapshots"]
            if keep:
                del snaps[keep:]
            snaps[0]["tags"] = ["bko-unchecked"]
            with open(p, "w") as f:
                json.dump(doc, f, indent=2)
                f.write("\n")


def lovelace_nosince():
    """app-lovelace-nosince: app-lovelace-unchecked's bko-holt as it was
    recorded, before open question 32: it lists snapshot_layout but not
    layouts_since (round-20261206's, the mybig512 rescue disk's), so its
    stick --json drops each machine's layouts_since.  With ../rustic/lovelace
    (no tags), a backup that holds no layout of its own is planned from the
    stick's copy, and Disks says it can't tell whether that backup's check
    failed.  Made before since_feature() adds layouts_since to the others."""
    scen = "app-lovelace-nosince"
    if os.path.exists(os.path.join(SC, scen)):
        shutil.rmtree(os.path.join(SC, scen))
    shutil.copytree(os.path.join(SC, "app-lovelace-unchecked"), os.path.join(SC, scen))
    with open(os.path.join(SC, scen, "01-version", "stdout")) as f:
        assert "layouts_since" not in f.read()
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: app-lovelace-unchecked's bko-holt as recorded, its api\n"
                "listing snapshot_layout but not layouts_since (from before holt-json.md's open question 32), so a\n"
                "backup that holds no layout of its own is planned from the stick's copy, and Disks says it can't\n"
                "tell whether that backup's check failed.  With ../../rustic/lovelace.\n")


def since_feature():
    """The api document of every app-lovelace* scenario whose bko-holt asks
    each snapshot for its own layout lists layouts_since: today's bko-holt
    passes each machine's layouts_since on (holt-json.md's open question
    32), and the recorded documents are from before it.  Not
    app-lovelace-nosince, which is from before on purpose."""
    for scen in sorted(os.listdir(SC)):
        p = os.path.join(SC, scen, "01-version", "stdout")
        if not scen.startswith("app-lovelace") or scen == "app-lovelace-nosince" or not os.path.exists(p):
            continue
        t = open(p).read()
        if '"snapshot_layout":[' in t and "layouts_since" not in t:
            t = t.replace('"features":[', '"features":["layouts_since",', 1)
            with open(p, "w") as f:
                f.write(t)


def plan_changed(doc):
    doc["problems"].append({"code": "plan_changed", "text": "--expect-plan %s: this run's plan is %s: a command or a disk's identity changed since the plan was reviewed" % (sha(1), sha(2)),
                            "expected": sha(1), "got": sha(2), "targets": None})
    doc["ok"], doc["exit"] = False, 4


def bystander_touched(doc):
    """Review's plan with --only-disk: the Kingston, left alone, has
    cryptsrv open on it (target.rs's `bystander_problems`, its text)."""
    doc["problems"].append({"code": "bystander_touched",
                            "text": "/dev/mapper/cryptsrv (sdb1 of the layout) is here already, as dm-0 on /dev/sda, which is left alone (--only-disk): assemble would find the name taken, and format, mount and close would act on that one; stop it (mdadm --stop, cryptsetup close, vgchange -an) or disconnect that disk, then plan again",
                            "target": "sda", "flag": "--only-disk", "dev": "/dev/mapper/cryptsrv"})
    doc["ok"], doc["exit"] = False, 4


def lovelace_empty():
    scen = "app-lovelace-empty"
    lovelace(scen, review=unread(EMPTY))
    keys = ("cryptroot", "cryptsrv")
    cands = [CT1000, WDRED_HERE, KINGSTON, STICK]
    both = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}
    for i, n in enumerate((1, 2)):
        doc = plan(cands, both, maps=[1, 2], keys_given=True, only=True)
        unread(EMPTY[n:])(doc)
        write(scen, "3%d" % i, load("plan", keys, [("sda", CT), ("sdb", WD)], 2, empty=EMPTY[:n], only=True), doc)


EMPTY = ["vg0/vm-101-disk-0", "vg0/scratch"]


# A27's and A18's refusals (holt-json.md's only_copy and fs_unrecognised;
# unbacked.rs's and unrecognised.rs's texts), hand-set on lovelace.
ONLY_COPY = {"code": "only_copy",
             "text": "sdb2: its ext4 \"archive\" is on /dev/sdb2 right now, as the dump found it, but it was mounted nowhere when the dump was made (fstab's line for /srv/archive, noauto), so no backup of files has what is on it: this is its only copy, and the restore would erase it and make it anew, EMPTY; mount it and back up again (or copy off what it holds) before restoring onto /dev/sdb, or give --accept-empty sdb2 to restore with it made anew empty",
             "dev": "sdb2", "target": "sdb", "type": "ext4", "mount": "/srv/archive"}
UNRECOGNISED = {"code": "fs_unrecognised",
                "text": "sda4: nothing bko-holt recognises is on it (its content in the dump is null), but fstab mounts /srv/old (reiserfs) from it: load would make no filesystem there, and that mount would fail after the disks were rewritten; move those files to a filesystem bko-holt load can make (or stop mounting it), then dump and back up again, or give --accept-empty sda4 to restore with it left empty and unmounted",
                "dev": "sda4", "mount": "/srv/old", "type": "reiserfs", "by": "fstab"}
ROOT_UNRECOGNISED = {"code": "fs_unrecognised",
                     "text": "sda3: nothing bko-holt recognises is on it (its content in the dump is null), but fstab mounts / (reiserfs) from it: load would make no filesystem there, and that mount would fail after the disks were rewritten; / can't be left out, so no flag allows this: move the system to a filesystem bko-holt load can make, then dump and back up again",
                     "dev": "sda3", "mount": "/", "type": "reiserfs", "by": "fstab"}
EMPTY_FS = [ONLY_COPY, UNRECOGNISED]


def refused(problems):
    def edit(doc):
        doc["problems"].extend(dict(x) for x in problems)
        if problems:
            doc["ok"], doc["exit"] = False, 4
    return edit


def lovelace_only_copy(scen="app-lovelace-only-copy", problems=EMPTY_FS):
    lovelace(scen, review=refused(problems))
    keys = ("cryptroot", "cryptsrv")
    cands = [CT1000, WDRED_HERE, KINGSTON, STICK]
    both = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}
    for i in range(len(problems)):
        doc = plan(cands, both, maps=[1, 2], keys_given=True, only=True)
        refused(problems[i + 1:])(doc)
        write(scen, "3%d" % i, load("plan", keys, [("sda", CT), ("sdb", WD)], 2, empty=[x["dev"] for x in problems[:i + 1]], only=True), doc)


# A14's in-place refusal (holt-json.md's zfs_stale_pool; unbacked.rs's
# stale_pool_problems text), hand-set on lovelace: an old install's
# exported rpool on the WD Red's sdb2.
STALE_POOL = {"code": "zfs_stale_pool",
              "text": "sdb2: the exported ZFS pool rpool (GUID 9999999999999999999) is on /dev/sdb2 right now, and it is not the imported rpool (GUID 15105800815207446011) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes /dev/sdb); if it holds data, import it under another name (`zpool import 9999999999999999999 NEWNAME`) and dump and back up again, or restore onto another disk; if it is an old install's leftover, clear its labels (`zpool labelclear`) or give --accept-empty sdb2 to restore with it erased",
              "dev": "sdb2", "target": "sdb", "pool": "rpool", "guid": "9999999999999999999", "live_guid": "15105800815207446011"}


# The same for a pool on LUKS (review-today P-5): an old install's rpool in
# a LUKS container on the WD Red's sdb2, the pool's device dm-3.
STALE_POOL_LUKS = {"code": "zfs_stale_pool",
                   "text": "dm-3: the exported ZFS pool rpool (GUID 9999999999999999999) is on dm-3, over the LUKS container sdb2 (UUID 5ca1ab1e-0000-4000-8000-0000000000aa), which is on /dev/sdb2 right now, and it is not the imported rpool (GUID 15105800815207446011) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes /dev/sdb, and with it that LUKS container); if it holds data, open what it is on, import it under another name (`zpool import 9999999999999999999 NEWNAME`) and dump and back up again, or restore onto another disk; if it is an old install's leftover, clear its labels (`zpool labelclear`) or give --accept-empty dm-3 to restore with it erased",
                   "dev": "dm-3", "target": "sdb", "pool": "rpool", "guid": "9999999999999999999", "live_guid": "15105800815207446011",
                   "container": "crypto_LUKS", "container_at": "sdb2"}


# Both where the WD Red can't be read (`unread`), and an only copy that may
# be an earlier restore's (`undated`); 2026-12-22, unbacked.rs's texts.
UNREAD = "sdb2 can't be read at byte 0 (Input/output error (os error 5))"
MAY_BE_THERE = [
    {"code": "only_copy",
     "text": "sdb2: " + UNREAD + ", so it isn't known whether its ext4 \"archive\" is still on /dev/sdb; it was mounted nowhere when the dump was made (fstab's line for /srv/archive, noauto), so no backup of files has what was on it: this may be its only copy, and the restore would erase it and make it anew, EMPTY; copy off what can still be read of /dev/sdb, or restore onto another disk, or give --accept-empty sdb2 to restore with it made anew empty",
     "dev": "sdb2", "target": "sdb", "type": "ext4", "mount": "/srv/archive", "unread": UNREAD},
    {"code": "only_copy",
     "text": "sdb3: its vfat \"DATA\" is on /dev/sdb3 right now, and it can't be told whether that is the one the dump found or one that an earlier restore made anew, empty; it was mounted nowhere when the dump was made, so no backup of files has what was on it: this may be its only copy, and the restore would erase it and make it anew, EMPTY; mount it to see what it holds, and back up again (or copy that off) before restoring onto /dev/sdb, or give --accept-empty sdb3 to restore with it made anew empty",
     "dev": "sdb3", "target": "sdb", "type": "vfat", "mount": "", "undated": True},
    {"code": "zfs_stale_pool",
     "text": "dm-3: " + UNREAD + ", so it isn't known whether the LUKS container sdb2 (UUID 5ca1ab1e-0000-4000-8000-0000000000aa) is still there, with the exported ZFS pool rpool (GUID 9999999999999999999) in it; it is not the imported rpool (GUID 15105800815207446011) that the backup has: it wasn't imported when the dump was made, so no backup has it, and the restore would erase it (the partition stage wipes /dev/sdb, and with it that LUKS container); copy off what can still be read of that disk, or restore onto another one, or give --accept-empty dm-3 to restore with it erased",
     "dev": "dm-3", "target": "sdb", "pool": "rpool", "guid": "9999999999999999999", "live_guid": "15105800815207446011",
     "container": "crypto_LUKS", "unread": UNREAD},
]


def lovelace_stale_pool(scen="app-lovelace-stale-pool", problem=STALE_POOL):
    lovelace(scen, review=refused([problem]))
    keys = ("cryptroot", "cryptsrv")
    cands = [CT1000, WDRED_HERE, KINGSTON, STICK]
    both = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}
    doc = plan(cands, both, maps=[1, 2], keys_given=True, only=True)
    write(scen, "30", load("plan", keys, [("sda", CT), ("sdb", WD)], 2, empty=[problem["dev"]], only=True), doc)


# The refusal of 2026-12-22 (holt-json.md's luks_unread; commands.rs's
# luks_defaults text), hand-set on lovelace's cryptroot.
LUKS_UNREAD = {"code": "luks_unread",
               "text": "sda3: the dump couldn't read its LUKS2 header's metadata (unexpected character at 0), so what it was made with isn't known: its cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards); load would make it anew on /dev/nvme0n1p3 with cryptsetup's defaults instead (its UUID, label and subsystem are known, and kept; its data offset and sector size are worked out from the opened container's); check that header on the source (cryptsetup luksDump), then dump (with --keep-luks-header sda3 its own header is written back) and back up again, or give --accept-luks-defaults sda3 to restore with cryptsetup's defaults",
               "dev": "sda3", "json_error": "unexpected character at 0", "accept": True}


def lovelace_luks_unread():
    scen = "app-lovelace-luks-unread"
    lovelace(scen, review=refused([LUKS_UNREAD]))
    keys = ("cryptroot", "cryptsrv")
    cands = [CT1000, WDRED_HERE, KINGSTON, STICK]
    both = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}
    doc = plan(cands, both, maps=[1, 2], keys_given=True, only=True)
    write(scen, "30", load("plan", keys, [("sda", CT), ("sdb", WD)], 2, luks=["sda3"], only=True), doc)


# The A6 refusal (holt-json.md's disk_not_in_backup; unbacked.rs's text),
# hand-set on lovelace as if its backup were an own-tree system's.
NOT_IN_BACKUP = {"code": "disk_not_in_backup",
                 "text": "Ubuntu Core: the dump has sdb (WDC WD20EFRX-68EUZN0, 1.8 TiB) too, which holds nothing of the backup's tree: its files aren't in the backup (the gadget's four partitions only), so a restore would erase its target and leave it empty; to leave it out (no target, nothing erased or written there), give load --leave-out-disk sdb; or dump again with --only-disk sda",
                 "disks": ["sdb"], "system": ["sda"], "os": "Ubuntu Core"}


def not_in_backup(doc):
    doc["problems"].append(dict(NOT_IN_BACKUP))
    doc["ok"], doc["exit"] = False, 4


def lovelace_leave_out():
    """app-lovelace-leave-out: lovelace whose sdb holds none of the backup
    (disk_not_in_backup, audit 2026-12-14 A6) until --leave-out-disk sdb:
    Disks asks first; Yes plans with the flag (sdb listed, no target), No
    goes on with sdb on the WD Red, and Review's plan, refused, offers it
    again."""
    scen = "app-lovelace-leave-out"
    fresh(scen)
    stick(scen)
    cands = json.loads(json.dumps([CT1000, WDRED_HERE, KINGSTON, STICK]))
    keys = ("cryptroot", "cryptsrv")
    n = [10]

    def w(argv, doc):
        write(scen, "%02d" % n[0], argv, doc)
        n[0] += 1
    out = ["sdb"]
    ct = {"sda": (CT1000, "map")}
    # Disks' first plan: refused for sdb.
    w(load("plan"), plan(cands, {"sdb": (WDRED_HERE, "serial")}, extra_problems=[NOT_IN_BACKUP]))
    # Yes: sdb left out on every load after it.
    w(load("plan", leave=out), plan(cands, {}, left_out=out))
    w(load("plan", maps=[("sda", CT)], erase=1, leave=out), plan(cands, ct, maps=[1], left_out=out))
    w(load("status", maps=[("sda", CT)], leave=out), STATUS_FRESH)
    w(load("status", keys, [("sda", CT)], leave=out), STATUS_FRESH)
    w(load("plan", keys, [("sda", CT)], 1, only=True, leave=out), plan(cands, ct, maps=[1], keys_given=True, only=True, left_out=out))
    # No: sdb on the WD Red; refused on every plan, Review's too.
    both = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}
    w(load("plan", maps=[("sda", CT)], erase=1), plan(cands, {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1], extra_problems=[NOT_IN_BACKUP]))
    w(load("plan", maps=[("sda", CT), ("sdb", WD)], erase=2), plan(cands, both, maps=[1, 2], extra_problems=[NOT_IN_BACKUP]))
    for k in ((), keys):
        w(load("status", k, [("sda", CT), ("sdb", WD)]), STATUS_FRESH)
    w(load("plan", keys, [("sda", CT), ("sdb", WD)], 2, only=True), plan(cands, both, maps=[1, 2], keys_given=True, only=True, extra_problems=[NOT_IN_BACKUP]))
    # Left out on Review, and no passphrase asked for what is left.
    w(load("plan", maps=[("sda", CT)], erase=1, only=True, leave=out), plan(cands, ct, maps=[1], keys_given=True, only=True, left_out=out))
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: lovelace, its sdb holding none of the backup\n"
                "(disk_not_in_backup, audit 2026-12-14 A6) until --leave-out-disk sdb.\n")


# The refusal of a volume group that LVM can't make again (the user,
# 2027-01-01; holt-json.md's unsupported with leave_out_vg; unseen.rs's and
# leftvg.rs's texts), hand-set on lovelace: an exported group on sdb3.
ARCHIVE = {"name": "archive", "uuid": "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff", "on": ["sdb3"]}
ARCHIVE_SAYS = "volume group archive was exported (vgexport) when the dump was made, and LVM activates no volume of such a group"
ARCHIVE_GONE = {
    "volumes": ["archive/media", "archive/old"], "mounts": ["/srv/media"],
    "missing": ["volume group archive (UUID Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff, on sdb3) isn't made, so these are missing: its volumes archive/media and archive/old, what was mounted at /srv/media",
                "sdb3 is made and left blank",
                "the backup has no files of /srv/media",
                "the backup has nothing of archive/media and archive/old",
                "the restored system's line for /srv/media gets nofail, so that it starts without it"]}
VG_EXPORTED = {"code": "unsupported",
               "text": ARCHIVE_SAYS + ": the restore would stop there with the disks wiped; import it on the source (vgimport archive, then vgchange --activate y archive), then dump and back up again; or, if the source is gone, give load --leave-out-vg archive to restore everything but that group",
               "vg": "archive", "why": "exported", "says": ARCHIVE_SAYS,
               "leave_out_vg": [dict({"vgs": ["archive"], "groups": [ARCHIVE]}, **ARCHIVE_GONE)], "needed": []}
VG_LEFT_OUT = dict({"code": "vg_left_out", "text": "--leave-out-vg: WARNING: " + "; ".join(ARCHIVE_GONE["missing"])}, **ARCHIVE, **ARCHIVE_GONE)


def lovelace_leave_out_vg():
    """app-lovelace-leave-out-vg: lovelace with a volume group on sdb3 that LVM
    can't make again, until --leave-out-vg archive: Disks asks first; Yes plans
    with the option (its note says what is missing), No goes on with the group,
    and Review's plan, refused, offers it again."""
    scen = "app-lovelace-leave-out-vg"
    fresh(scen)
    stick(scen)
    cands = json.loads(json.dumps([CT1000, WDRED_HERE, KINGSTON, STICK]))
    keys = ("cryptroot", "cryptsrv")
    n = [10]

    def w(argv, doc):
        write(scen, "%02d" % n[0], argv, doc)
        n[0] += 1
    red = {"sdb": (WDRED_HERE, "serial")}
    one = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "serial")}
    both = {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "map")}
    maps = [("sda", CT), ("sdb", WD)]
    # Without the option, then with it: the same restore, refused or not.
    for vgs in ((), ("archive",)):
        problems = () if vgs else [VG_EXPORTED]

        def doc(*a, **k):
            d = plan(cands, *a, extra_problems=problems, **k)
            if vgs:
                d["notes"].append(dict(VG_LEFT_OUT))
            return d
        w(load("plan", leave_vg=vgs), doc(red))
        w(load("plan", maps=maps[:1], erase=1, leave_vg=vgs), doc(one, maps=[1]))
        w(load("plan", maps=maps, erase=2, leave_vg=vgs), doc(both, maps=[1, 2]))
        for k in ((), keys):
            w(load("status", k, maps, leave_vg=vgs), STATUS_FRESH)
        w(load("plan", keys, maps, 2, only=True, leave_vg=vgs), doc(both, maps=[1, 2], keys_given=True, only=True))
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: lovelace, with an exported volume group\n"
                "on sdb3 (holt-json.md's unsupported with leave_out_vg) until --leave-out-vg archive.\n")


def unread(lvs):
    def edit(doc):
        for lv in lvs:
            doc["problems"].append({"code": "lv_unread", "text": "thin LV %s (8 GiB) wasn't active when the dump was made, so the dump has no device for it and its content wasn't read: load would make it empty; activate it (lvchange -ay %s), then dump and back up again, remove it if nothing needs it, or give --accept-empty %s if it may come back empty" % (lv, lv, lv),
                                    "lv": lv, "bytes": 8 << 30})
        if lvs:
            doc["ok"], doc["exit"] = False, 4
    return edit


def unshown(doc):
    doc["candidates"] = [c for c in doc["candidates"] if c["node"] != "nvme0n1"]


# What fit says of cryptroot's ext4, which was 400 GB in its 465 GB device
# (resize_fs: a filesystem that didn't fill its device keeps its size).
STAYS = "dm-0: the ext4 was 373 GiB in a 433 GiB device, so it keeps that size and the spare room grows"


def stays(cands):
    for z in cands[0]["sizes"]:
        if z["source"] == "sda":
            z["grow"]["mount_stays"] = STAYS


CT2000 = cand("nvme1n1", "/dev/disk/by-id/nvme-CT2000P3PSSD8_2402E1A2B3C4", 2_000_398_934_016, "CT2000P3PSSD8", "2402E1A2B3C4", "nvme")
for z in CT2000["sizes"]:
    z["grow"] = {"possible": False, "to_bytes": None, "why": "--fit sda=fill: sda3 holds LUKS, and the dump doesn't say what was opened on it",
                 "mount_stays": None, "unused_bytes": 0}
KG8 = cand("sdd", "/dev/disk/by-id/ata-KINGSTON_SA400S37008G_50026B7600000008", 8_002_000_000, "KINGSTON SA400S37008G", "50026B7600000008", "sata")
for z in KG8["sizes"]:
    if z["source"] == "sda":
        # Hand-set: 1.20 GB used of the 465, so the shrink past 99 % fits.
        z.update(verdict="smaller", fit_pct=None, fill=True, change_pct=99.2, new_bytes=3_700_000_000, used_bytes=1_200_000_000,
                 margin_bytes=GiB, needed_bytes=1_200_000_000 + GiB + 3_000_000, most_bytes=3_700_000_000, data_fits=True,
                 reason=None, why=None)
TS4 = cand("sde", "/dev/disk/by-id/ata-TS4GSSD_F4000004", 4_001_000_000, "TS4GSSD", "F4000004", "sata")
for z in TS4["sizes"]:
    if z["source"] == "sda":
        # An older bko-holt's word for a shrink past what its --fit took.
        z.update(verdict="beyond_limit", fit_pct=None, fill=False, change_pct=99.6, new_bytes=1_700_000_000, used_bytes=600_000_000,
                 margin_bytes=GiB, needed_bytes=600_000_000 + GiB + 1_500_000, most_bytes=1_700_000_000, data_fits=True,
                 reason=None, why="--fit sda=99: sda3 would shrink by 99.6 %, more than 99 %")


def lovelace_edge():
    scen = "app-lovelace-edge"
    fresh(scen)
    stick(scen)
    cands = [CT1000, CT2000, KG8, TS4, WDRED_HERE, STICK]
    n = [10]

    def w(argv, doc):
        write(scen, "%02d" % n[0], argv, doc)
        n[0] += 1
    w(load("plan"), plan(cands, {"sdb": (WDRED_HERE, "serial")}))
    # The Crucial's Grow: the second plan refuses it.
    refused = {"code": "fit_refused", "reason": "other", "disk": "sda",
               "text": "--fit sda=fill: the layout it fits isn't one load can read back: a partition past the disk's end"}
    w(load("plan", maps=[("sda", CT)], erase=1, fit="fill"),
      plan(cands, {"sda": (CT1000, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1], fit="fill", extra_problems=[refused]))
    # The Kingston 8 GB: --fit sda=fill shrinks it, the user deciding.
    w(load("plan", maps=[("sda", "*KINGSTON_SA400S37008G*")], erase=1, fit="fill"),
      plan(cands, {"sda": (KG8, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1], fit="fill"))
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: hand-set verdicts reaching each size branch\n"
                "(a Grow refused by its second plan, a grow not possible, a shrink only fill takes, an older\n"
                "bko-holt's beyond_limit).\n")


# lovelace with LVM inside sda3's LUKS, / the linear LV vg/root (open
# question 37): 4 MiB extents, the LV 448 GB of the 465 GB partition.
EXT = 4 << 20
LV_OLD = 106_800 * EXT
CT2000L = cand("nvme1n1", "/dev/disk/by-id/nvme-CT2000P3PSSD8_2402E1A2B3C4", 2_000_398_934_016, "CT2000P3PSSD8", "2402E1A2B3C4", "nvme")
CT4000L = cand("nvme2n1", "/dev/disk/by-id/nvme-CT4000P3PSSD8_2402E1A2B3C5", 4_000_787_030_016, "CT4000P3PSSD8", "2402E1A2B3C5", "nvme")
LV_CANT = "--fit sda=fill-lv: the ext4 on vg/root was 400 GiB in a 417 GiB LV at the backup, so it keeps its size"


def lv_grows(cands):
    """Each bigger disk's verdict for sda as fit gives it with LVM in
    sda3: fill grows the PV alone (mount_stays the group's), and grow.lv
    is fill-lv's (the 4 TB's can't)."""
    for c in cands:
        for z in c["sizes"]:
            g = z.get("grow")
            if z["source"] != "sda" or not g or not g["possible"]:
                continue
            gain = (g["to_bytes"] - ROOT_OLD) // EXT
            g["mount_stays"] = "the volume group vg grows by %d extents, which stay free in it: no logical volume changes" % gain
            ok = c["node"] != "nvme2n1"
            g["lv"] = {"possible": ok, "name": "vg/root", "mount": "/", "old_bytes": LV_OLD,
                       "to_bytes": LV_OLD + gain * EXT if ok else None, "why": None if ok else LV_CANT, "luks": True}


def lovelace_lv():
    scen = "app-lovelace-lv"
    fresh(scen)
    stick(scen)
    cands = json.loads(json.dumps([CT1000, CT2000L, CT4000L, WDRED_HERE, KINGSTON, STICK]))
    lv_grows(cands)
    ct, c2 = cands[0], cands[1]
    n = [10]

    def w(argv, doc):
        write(scen, "%02d" % n[0], argv, doc)
        n[0] += 1
    w(load("plan"), plan(cands, {"sdb": (WDRED_HERE, "serial")}))
    keys = ("cryptroot", "cryptsrv")
    one = {"sda": (ct, "map"), "sdb": (WDRED_HERE, "serial")}
    both = {"sda": (ct, "map"), "sdb": (WDRED_HERE, "map")}
    for fit in ("fill-lv", "fill"):
        # The third row's second plan (or the partition-only Grow's),
        # then the overview's, then Review's.
        w(load("plan", maps=[("sda", CT)], erase=1, fit=fit), plan(cands, one, maps=[1], fit=fit))
        w(load("plan", maps=[("sda", CT), ("sdb", WD)], erase=2, fit=fit), plan(cands, both, maps=[1, 2], fit=fit))
        w(load("plan", keys, [("sda", CT), ("sdb", WD)], 2, fit=fit, only=True), plan(cands, both, maps=[1, 2], keys_given=True, fit=fit, only=True))
        for k in ((), keys):
            w(load("status", k, [("sda", CT), ("sdb", WD)], fit=fit), STATUS_FRESH)
    # The Crucial 2 TB: fill-lv's second plan refuses it.
    refused = {"code": "fit_refused", "reason": "other", "disk": "sda",
               "text": "--fit sda=fill-lv: vg/root is the origin of a snapshot, and version 1 grows a linear LV; --fit sda=fill grows the partition alone"}
    w(load("plan", maps=[("sda", "*nvme-CT2000P3PSSD8*")], erase=1, fit="fill-lv"),
      plan(cands, {"sda": (c2, "map"), "sdb": (WDRED_HERE, "serial")}, maps=[1], fit="fill-lv", extra_problems=[refused]))
    with open(os.path.join(SC, scen, "README"), "w") as f:
        f.write("Hand-written by ../../make-disk-fixtures.py: lovelace with LVM inside sda3's LUKS, / the linear\n"
                "LV vg/root (holt-json.md's open question 37): grow.lv on each bigger disk, --fit sda=fill-lv\n"
                "through Review, its refusal by a second plan, and an LV that can't grow.\n")


def fit_feature():
    """Every app-lovelace* scenario's api document lists fit_per_disk:
    bko-rescue passes --fit SRC=... (RT10n), and the recorded documents are
    from before it."""
    for scen in sorted(os.listdir(SC)):
        p = os.path.join(SC, scen, "01-version", "stdout")
        if not scen.startswith("app-lovelace") or not os.path.exists(p):
            continue
        t = open(p).read()
        if "fit_per_disk" not in t:
            t = t.replace('"features":[', '"features":["fit_per_disk",', 1)
            with open(p, "w") as f:
                f.write(t)
        # --fit SRC=fill-lv (open question 37): app-lovelace-lv's.
        if scen == "app-lovelace-lv" and "fit_fill_lv" not in t:
            t = t.replace('"features":[', '"features":["fit_fill_lv",', 1)
            with open(p, "w") as f:
                f.write(t)


# The api features for the flags bko-rescue passes that an older bko-holt
# refuses (holt-json.md's open question 50): today's bko-holt lists them.
FLAG_FEATURES = ("only_disk", "wipe_secret", "ssh_key", "repo_file")


def flag_features():
    """Every scenario's api document from a bko-holt bko-rescue accepts
    (its documents name stick_copy) lists only_disk, wipe_secret, ssh_key
    and repo_file (--repo-file, bko-backup.md's BB12): the recorded ones are
    from before open question 50, and today's bko-holt lists them.  The Rust tests and app-test.py take a bko-holt
    without one from these documents, with the feature taken out."""
    for scen in sorted(os.listdir(SC)):
        p = os.path.join(SC, scen, "01-version", "stdout")
        if not os.path.exists(p):
            continue
        t = open(p).read()
        if '"stick_copy":[' not in t:
            continue
        for f in FLAG_FEATURES:
            if '"%s"' % f not in t:
                t = t.replace('"features":[', '"features":["%s",' % f, 1)
        with open(p, "w") as fh:
            fh.write(t)


if __name__ == "__main__":
    rec()
    lovelace()
    lovelace("app-lovelace-dry", "app-dry")
    lovelace_small()
    lovelace_sizes()
    lovelace_trouble()
    lovelace("app-lovelace-changed", review=plan_changed)
    lovelace("app-lovelace-bystander", review=bystander_touched)
    lovelace_empty()
    lovelace_leave_out()
    lovelace_leave_out_vg()
    lovelace_only_copy()
    lovelace("app-lovelace-root-unrecognised", review=refused([ROOT_UNRECOGNISED]))
    lovelace_stale_pool()
    lovelace_stale_pool("app-lovelace-stale-pool-luks", STALE_POOL_LUKS)
    lovelace_only_copy("app-lovelace-may-be-there", MAY_BE_THERE)
    lovelace_luks_unread()
    lovelace("app-lovelace-unshown", review=unshown)
    lovelace("app-lovelace-stays", tweak=stays)
    lovelace_edge()
    lovelace_lv()
    lovelace_luks()
    lovelace_luks_older()
    lovelace_unchecked()
    lovelace_nosince()
    since_feature()
    newest_unchecked()
    rec_again()
    restores()
    start_again()
    moved()
    nonext()
    nonext_done()
    unmounted()
    snapshots()
    goon()
    goon_restart()
    reboot()
    closed()
    fit_feature()
    flag_features()
