#!/usr/bin/env python3
"""Tests of ht1-json.py (HoltTest1's HT_VARIANT=json checks), on made-up
events and logs shaped as bko-holt's:

    python3 testvm/holttest1d/ht1-json-test.py
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
PY = os.path.join(HERE, "ht1-json.py")
SCHEMA = os.path.join(HERE, "..", "rescue", "holt_schema.py")
TMP = tempfile.mkdtemp(prefix="ht1-json-test-")
fails = 0


def check(ok, what):
    global fails
    print(("ok    " if ok else "FAIL  ") + what)
    if not ok:
        fails += 1


def run(*a, py=PY):
    p = subprocess.run([sys.executable, "-I", py] + list(a), capture_output=True, text=True)
    return p.returncode, p.stdout + p.stderr


def put(name, text):
    p = os.path.join(TMP, name)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        f.write(text)
    return p


def stream_text(evs):
    return "".join(json.dumps(e, separators=(",", ":")) + "\n" for e in evs)


START = {"event": "start", "format": "bko-holt-events", "schema": 1, "version": "0.2.6", "generated": "2026-11-24T20:00:00Z",
         "pid": 42, "plan_sha256": "a" * 64, "log": "/run/bko-holt/log/load.log", "layout": {"hostname": "g", "generated": None}}
ARCH = ["/mnt/share/rustic-bko", "--repository", "/mnt/share/repo", "--password-file", "/run/ht1-keys/repo-password"]
CMDS = {
    "partition": [
        {"kind": "run", "argv": ["wipefs", "--all", "/dev/vdb"], "env": [["LC_ALL", "C"]], "why": "vda -> /dev/vdb: clear it", "stdin_bytes": None},
        {"kind": "run", "argv": ["sfdisk", "--wipe", "always", "/dev/vdb"], "env": [["LC_ALL", "C"]], "why": "the table", "stdin_bytes": 40},
    ],
    "restore": [
        {"kind": "run", "argv": ARCH + ["--json-progress", "--progress-interval", "1s", "restore", "--numeric-id", "latest:/mnt/ht1-src-g", "/mnt/bko-target"],
         "env": [["LC_ALL", "C"], ["RUSTIC_STRICT_EXIT", "1"]], "why": "copy", "stdin_bytes": None, "archiver": {"part": 1, "parts": 1}},
        {"kind": "write", "argv": [], "env": [], "why": "a key", "path": "/mnt/bko-target/etc/k ey", "stdin_bytes": 7, "private": True},
        {"kind": "note", "argv": [], "env": [], "why": "by hand", "stdin_bytes": None},
        {"kind": "run", "argv": ["bash", "-c", "one\n  two"], "env": [["LC_ALL", "C"]], "why": "a script", "stdin_bytes": None},
    ],
    "boot": [
        {"kind": "note", "argv": [], "env": [], "why": "the boot stage", "stdin_bytes": None},
        {"kind": "run", "argv": ["rm", "-rf", "/run/bko-holt/keys"], "env": [["LC_ALL", "C"]], "why": "the key steps are done: bko-holt's own keys go", "stdin_bytes": None},
        {"kind": "run", "argv": ["update-grub"], "env": [["LC_ALL", "C"]], "why": "GRUB's menu", "stdin_bytes": None},
    ],
}


def make_stream(stages, commit, drop=None, change=None):
    evs = [dict(START, commit=commit, dry_run=not commit, stages=stages, stage_commands={s: len(CMDS[s]) for s in stages})]
    for s in stages:
        evs.append({"event": "stage", "stage": s, "commands": len(CMDS[s])})
        for i, c in enumerate(CMDS[s], 1):
            e = {"event": "cmd", "stage": s, "n": i, "of": len(CMDS[s]), "path": None, "dev": None, "private": False,
                 "archiver": None, "would": not commit}
            e.update(c)
            if change and change[0] == (s, i):
                e.update(change[1])
            evs.append(e)
            if e.get("archiver") and commit:
                evs.append({"event": "progress", "stage": s, "n": i, "part": 1, "parts": 1, "bytes": 10, "total_bytes": 10, "secs": 1, "errors": 0})
            if commit:
                evs.append({"event": "cmd_done", "stage": s, "n": i, "status": 0 if c["kind"] == "run" else None, "signal": None, "secs": 0.1})
                if (s, i) == ("boot", 2):
                    evs.append({"event": "keys_done", "stage": s, "n": i})
        evs.append({"event": "stage_done", "stage": s, "secs": 0.2, "checked": commit})
    evs.append({"event": "end", "exit": 0, "stopped": False, "secs": 1.0})
    if drop:
        evs = [e for e in evs if not drop(e)]
    return evs


def test_stream():
    p = put("ok.events", stream_text(make_stream(["partition", "restore"], True)))
    rc, out = run("stream", p, "commit")
    check(rc == 0 and "6 commands, 6 run, 1 progress" in out, "stream: a writing run passes (%s)" % out.strip())
    if os.path.isfile(SCHEMA):
        q = subprocess.run([sys.executable, "-I", SCHEMA, "--quiet", p], capture_output=True, text=True)
        check(q.returncode == 0, "stream: the made-up run passes holt_schema.py too (%s)" % q.stdout.strip()[-300:])
    rc, out = run("stream", p, "dry")
    check(rc == 1 and "start.commit" in out, "stream: a writing run isn't a dry run")
    d = put("dry.events", stream_text(make_stream(["partition", "restore"], False)))
    rc, out = run("stream", d, "dry")
    check(rc == 0 and "would run" in out, "stream: a dry run passes (%s)" % out.strip())
    bad = make_stream(["partition"], True)
    bad[-2:-1] = []
    bad.insert(-1, {"event": "stage_done", "stage": "partition", "secs": 0.2, "checked": True})
    cases = {
        "a nonzero cmd_done": make_stream(["partition"], True, change=None)[:3] + [{"event": "cmd_done", "stage": "partition", "n": 1, "status": 1, "signal": None, "secs": 0.1}] + make_stream(["partition"], True)[4:],
        "end 1": make_stream(["partition"], True)[:-1] + [{"event": "end", "exit": 1, "stopped": False, "secs": 1}],
        "a missing cmd_done": make_stream(["partition"], True, drop=lambda e: e["event"] == "cmd_done" and e["n"] == 2),
        "a failed event": make_stream(["partition"], True)[:-1] + [{"event": "failed", "stage": None, "n": None, "code": "internal", "program": None, "argv": None, "status": None, "signal": None, "text": "x", "tail": [], "log": None}, {"event": "end", "exit": 1, "stopped": False, "secs": 1}],
        "a stage start didn't name": [dict(make_stream(["partition"], True)[0], stages=["partition", "format"])] + make_stream(["partition"], True)[1:],
    }
    for what, evs in cases.items():
        rc, out = run("stream", put("bad.events", stream_text(evs)), "commit")
        check(rc == 1, "stream: fails %s (%s)" % (what, out.strip().splitlines()[:1]))
    nb = make_stream(["partition"], False)
    nb[0]["stages"] = ["partition", "boot"]
    nb[0]["stage_commands"] = {"partition": 2, "boot": 0}
    rc, out = run("stream", put("noboot.events", stream_text(nb)), "dry")
    check(rc == 1 and "boot" in out, "stream: a dry run without its boot stage fails (J11)")
    err = put("err.events", json.dumps({"format": "bko-holt-error", "schema": 1, "code": "no_commit", "text": "x"}) + "\n")
    rc, out = run("stream", err, "dry")
    check(rc == 1 and "no_commit" in out, "stream: an error document says so")


def test_same():
    d = put("dry2.events", stream_text(make_stream(["partition", "restore"], False)))
    c1 = put("c-partition.events", stream_text(make_stream(["partition"], True)))
    c2 = put("c-restore.events", stream_text(make_stream(["restore"], True)))
    rc, out = run("same", d, c1, c2)
    check(rc == 0 and "6 commands" in out, "same: a dry run and the stages it would run (%s)" % out.strip())
    c3 = put("c-restore2.events", stream_text(make_stream(["restore"], True, change=(("restore", 1), {"argv": ["other"]}))))
    rc, out = run("same", d, c1, c3)
    check(rc == 1 and "#3" in out, "same: one argv unlike fails, naming it (%s)" % out.strip().splitlines()[-1:])
    rc, out = run("same", d, c1)
    check(rc == 1, "same: a stage short fails")


TEXT_LOG = """==== bko-holt load 0.2.6 ["bko-holt", "load", "/mnt/share/layout.json", "--only", "partition", "--commit"]
==== stage partition
# vda -> /dev/vdb: clear it
wipefs --all /dev/vdb
/dev/vdb: 8 bytes were erased
4194304 bytes (4.2 MB, 4.0 MiB) copied, 0.00682417 s, 699 MB/s
# the table
sfdisk --wipe always /dev/vdb <<'EOF'
label: gpt
EOF
Checking that no-one is using this disk right now ... OK
==== stage partition done
==== bko-holt load 0.2.6 ["bko-holt", "load", "/mnt/share/layout.json", "--only", "restore", "--commit"]
==== stage restore
# copy
RUSTIC_STRICT_EXIT=1 /mnt/share/rustic-bko --repository /mnt/share/repo --password-file /run/ht1-keys/repo-password --no-progress restore --numeric-id latest:/mnt/ht1-src-g /mnt/bko-target
[INFO] restoring
# a key
cat > '/mnt/bko-target/etc/k ey' <<'EOF'
secret
EOF
# by hand
# a script
bash -c 'one
  two'
unmounting /mnt/bko-target in mnt:[4026532346] (pid 1001, systemd-logind)
unmounting /mnt/bko-target in mnt:[4026532351] (pid 1099, chronyd)
==== stage restore done
"""


def json_log(text):
    h = hashlib.sha256(b"secret\n").hexdigest()
    return (text.replace('"--commit"]', '"--commit", "--json", "--expect-plan", "x"]')
            .replace("--no-progress restore", "--json-progress --progress-interval 1s restore")
            .replace("[INFO] restoring\n", '{"message_type":"status","bytes_done":10}\n[INFO] restoring\n')
            .replace("secret\nEOF", "# (7 bytes, sha256 %s, private: not shown)\nEOF" % h)
            .replace("0.00682417 s, 699 MB/s", "0.0060642 s, 712 MB/s")
            .replace("(pid 1001, systemd-logind)\nunmounting /mnt/bko-target in mnt:[4026532351] (pid 1099, chronyd)",
                     "(pid 1088, chronyd)\nunmounting /mnt/bko-target in mnt:[4026532457] (pid 1094, systemd-logind)"))


def test_inlog():
    t = put("text.log", TEXT_LOG)
    c1 = put("i-partition.events", stream_text(make_stream(["partition"], True)))
    c2 = put("i-restore.events", stream_text(make_stream(["restore"], True)))
    rc, out = run("inlog", t, c1, c2)
    check(rc == 0 and "5 commands found" in out and "1 notes" in out, "inlog: every command in order, the flag as text mode's, a quoted path, env, a script of two lines (%s)" % out.strip())
    rc, out = run("inlog", t, c2, c1)
    check(rc == 1, "inlog: out of order fails")
    c4 = put("i-restore4.events", stream_text(make_stream(["restore"], True, change=(("restore", 1), {"env": [["LC_ALL", "C"], ["RUSTIC_STRICT_EXIT", "2"]]}))))
    rc, out = run("inlog", t, c1, c4)
    check(rc == 1 and "restore 1" in out, "inlog: an environment unlike the log's fails")


BOOT_LOG = """==== bko-holt load 0.2.6 ["bko-holt", "load", "/mnt/share/layout.json", "--only", "boot", "--commit"]
==== stage boot
# the boot stage
# the key steps are done: bko-holt's own keys go / rm -rf /run/bko-holt/keys
# GRUB's menu
update-grub
# settle: syncfs /dev/vdb1 (ext4 at /mnt/bko-target): ok
# settle: done in 0.1 s
==== stage boot done
"""
WIPE = "# the key steps are done: bko-holt's own keys go / rm -rf /run/bko-holt/keys\n"


def test_inlog_wipe():
    evs = make_stream(["boot"], True)
    p = put("w-boot.events", stream_text(evs))
    rc, out = run("stream", p, "commit")
    check(rc == 0, "stream: a boot stage with its keys_done passes (%s)" % out.strip())
    if os.path.isfile(SCHEMA):
        q = subprocess.run([sys.executable, "-I", SCHEMA, "--quiet", p], capture_output=True, text=True)
        check(q.returncode == 0, "stream: it passes holt_schema.py too (%s)" % q.stdout.strip()[-300:])
    t = put("w.log", BOOT_LOG)
    rc, out = run("inlog", t, p)
    check(rc == 0 and "2 commands found" in out, "inlog: the wipe of bko-holt's keys as the one line it logs (%s)" % out.strip())
    bsd = put("w-bsd.events", stream_text(make_stream(["boot"], True, change=(("boot", 2), {"argv": ["rm", "-rf", "/var/run/bko-holt/keys"]}))))
    rc, out = run("inlog", put("w-bsd.log", BOOT_LOG.replace("/run/bko", "/var/run/bko")), bsd)
    check(rc == 0, "inlog: off Linux, under /var/run (%s)" % out.strip())
    logs = {
        "another path in the log's rm": BOOT_LOG.replace("/run/bko-holt/keys", "/run/bko-holt"),
        "Linux's events, /var/run in the log": BOOT_LOG.replace("/run/bko", "/var/run/bko"),
        "another why in the log": BOOT_LOG.replace("own keys go", "own keys stay"),
        "no wipe in the log": BOOT_LOG.replace(WIPE, ""),
        "the wipe logged after the next command": BOOT_LOG.replace(WIPE, "").replace("update-grub\n", "update-grub\n" + WIPE),
        "the wipe twice in the log": BOOT_LOG.replace(WIPE, WIPE * 2),
        "a second wipe in the log as a command's own line": BOOT_LOG.replace("update-grub\n", "update-grub\nrm -rf /run/bko-holt/keys\n"),
        "the wipe logged as a command that was started": BOOT_LOG.replace(" / rm -rf", "\nrm -rf"),
        "the next command on the wipe's line": BOOT_LOG.replace("# GRUB's menu\nupdate-grub", "# GRUB's menu / update-grub"),
    }
    for what, text in logs.items():
        rc, out = run("inlog", put("w-bad.log", text), p)
        check(rc == 1, "inlog: %s fails (%s)" % (what, out.strip()[-160:]))
    other = {"argv": ["rm", "-rf", "/mnt/bko-target/etc/keys"]}
    streams = {
        "another path in the events' rm, and in the log's": (make_stream(["boot"], True, change=(("boot", 2), other)), BOOT_LOG.replace("/run/bko-holt/keys", "/mnt/bko-target/etc/keys")),
        "another flag in the events' rm": (make_stream(["boot"], True, change=(("boot", 2), {"argv": ["rm", "-r", "/run/bko-holt/keys"]})), BOOT_LOG),
        "the wipe without its keys_done": ([e for e in evs if e["event"] != "keys_done"], BOOT_LOG),
        "a keys_done for another command": ([dict(e, n=3) if e["event"] == "keys_done" else e for e in evs], BOOT_LOG),
        "the wipe in the log alone": ([e for e in evs if e["event"] != "keys_done" and e.get("n") != 2], BOOT_LOG),
    }
    for what, (bad, text) in streams.items():
        rc, out = run("inlog", put("w-bad.log", text), put("w-bad.events", stream_text(bad)))
        check(rc == 1, "inlog: %s fails (%s)" % (what, out.strip()[-160:]))


def test_wipe_in_the_snapshots_stage():
    """Run without boot, that stage wipes the --wipe-secret files itself, after a
    command of any kind: the keys_done has that one's number."""
    evs = [e for e in make_stream(["boot"], True) if e["event"] != "keys_done" and e.get("n") in (None, 3)]
    for e in evs:
        e.update({k: v for k, v in (("stage", "snapshots"), ("commands", 2), ("of", 2), ("n", 1)) if k in e})
    evs[0].update(stages=["snapshots"], stage_commands={"snapshots": 2})
    at = [e["event"] for e in evs].index("cmd_done") + 1
    said = {"event": "keys_done", "stage": "snapshots", "n": 1}
    skipped = {"event": "snapshot_skipped", "stage": "snapshots", "n": 2, "path": "@s/2", "at": "/s/2",
               "cause": "x", "kept_as": None, "text": "x"}
    log = put("snap.log", "==== stage snapshots\n# GRUB's menu\nupdate-grub\n")
    for what, more, ok in (("right after it", [said], True), ("after one that is skipped", [skipped, said], True),
                           ("for a command that hasn't begun", [dict(said, n=2)], False)):
        p = put("snap.events", stream_text(evs[:at] + more + evs[at:]))
        rc, out = run("inlog", log, p)
        check(rc == 0, "inlog: a keys_done of the snapshots stage needs no command of its own (%s)" % out.strip())
        if os.path.isfile(SCHEMA):
            q = subprocess.run([sys.executable, "-I", SCHEMA, "--quiet", p], capture_output=True, text=True)
            check((q.returncode == 0) == ok, "holt_schema.py: keys_done %s (%s)" % (what, q.stdout.strip()[-300:]))


def test_logcmp_settle():
    t = put("s.log", BOOT_LOG)
    j = BOOT_LOG.replace('"--commit"]', '"--commit", "--json", "--expect-plan", "x"]')
    rc, out = run("logcmp", t, put("s-j.log", j.replace("done in 0.1 s", "done in 12.3 s")))
    check(rc == 0, "logcmp: settle's time may differ (%s)" % out.strip())
    for what, text in {
        "settle's last line missing": j.replace("# settle: done in 0.1 s\n", ""),
        "settle's last line twice": j.replace("# settle: done in 0.1 s\n", "# settle: done in 0.1 s\n" * 2),
        "settle failed instead": j.replace("# settle: done in 0.1 s", "FAILED: syncfs /dev/vdb1: Input/output error"),
        "more on settle's last line": j.replace("done in 0.1 s", "done in 0.1 s, 1 failed"),
        "another result of a settle step": j.replace("/mnt/bko-target): ok", "/mnt/bko-target): read-only"),
        "a settle step missing": j.replace("# settle: syncfs /dev/vdb1 (ext4 at /mnt/bko-target): ok\n", ""),
        "the keys' wipe missing": j.replace(WIPE, ""),
        "the keys' wipe of another path": j.replace("/run/bko-holt/keys", "/run/bko-holt"),
    }.items():
        rc, out = run("logcmp", t, put("s-bad.log", text))
        check(rc == 1, "logcmp: %s fails (%s)" % (what, " ".join(out.split())[-160:]))


def closer(gone, cmd):
    return "sh -c '%s || { echo gone; exit 0; }; i=0; until udevadm settle; %s; do i=$((i + 1)); [ $i -lt 5 ] || exit 1; sleep 1; done'\n" % (gone, cmd)


def test_logcmp_busy():
    """A closer's try that found its device busy, in either log (HoltTest2
    debian13-stack+json, t2h-20261227T2017-4924), is no difference."""
    vg = closer("vgs vg0", "vgchange --activate n vg0") + '  0 logical volume(s) in volume group "vg0" now active\n'
    luks = closer("cryptsetup status c0", "cryptsetup close c0") + "\n"
    md = closer("test -e /dev/md/1", "mdadm --stop /dev/md/1") + "\n"
    vg_busy = "  Logical volume vg0/srv contains a filesystem in use.\n  Can't deactivate volume group \"vg0\" with 1 open logical volume(s)\n"
    luks_busy = "Device c0 is still in use.\n"
    md_busy = "mdadm: Cannot get exclusive access to /dev/md/1:Perhaps a running process, mounted filesystem or active volume group?\n"
    stopped = "mdadm: stopped /dev/md/1\n"
    end = "==== stage close done\n"
    calm = vg + "\n" + luks + "\n" + md + stopped + end
    busy = vg + vg_busy * 2 + luks + luks_busy + md + md_busy + stopped + end
    a, b = put("b-calm.log", calm), put("b-busy.log", busy)
    for t, j, what in ((b, a, "text"), (a, b, "--json"), (b, b, "both")):
        rc, out = run("logcmp", t, j)
        check(rc == 0, "logcmp: a closer's busy tries in the %s log are no difference (%s)" % (what, " ".join(out.split())[-160:]))
    for what, text in {
        "another volume group's busy line": busy.replace('group "vg0" with', 'group "vg9" with'),
        "a busy line after another command": calm.replace(end, "sh -c 'true'\n" + luks_busy + end),
        "a closer's other error": calm.replace(vg + "\n", vg + "  WARNING: VG vg0 is missing PV\n"),
        "a closer missing": busy.replace(luks + luks_busy, ""),
        "a group still active": busy.replace("  0 logical", "  1 logical"),
        "an array not said stopped": busy.replace(stopped, ""),
    }.items():
        rc, out = run("logcmp", a, put("b-bad.log", text))
        check(rc == 1, "logcmp: %s fails (%s)" % (what, " ".join(out.split())[-160:]))


def test_logcmp_notes():
    """The plan's notes: a text run's log has them, a --json run's doesn't."""
    n1, n2 = "note: GELI on vtbd0p3: --key-file takes vtbd0p3, gpt/zfs0\n", "note: WARNING: /win is left empty\n"
    plan = lambda name, h, *notes: put(name, json.dumps({"format": "bko-holt-plan", "ok": True, "problems": [], "plan_sha256": h * 64,
                                                         "notes": [{"code": "other", "text": n[len("note: "):-1]} for n in notes]}))
    text = TEXT_LOG.replace('"--commit"]\n', '"--commit"]\n' + n1 + n2)
    argv = '"--commit", "--json", "--expect-plan", "%s"]'
    head, mid, tail = json_log(TEXT_LOG).split('"--commit", "--json", "--expect-plan", "x"]')
    j = put("n-j.log", head + argv % ("a" * 64) + mid + argv % ("b" * 64) + tail)
    t = put("n-t.log", text)
    a, b = plan("n-a.json", "a", n1, n2), plan("n-b.json", "b", n1, n2)
    rc, out = run("logcmp", t, j, "--plan", a, "--plan", b)
    check(rc == 0, "logcmp: each text run's notes are its plan's (%s)" % out.strip())
    c1 = put("n-1.events", stream_text(make_stream(["partition"], True)))
    c2 = put("n-2.events", stream_text(make_stream(["restore"], True)))
    rc, out = run("logcmp", t, j, "--plan", a, "--plan", b, c1, c2)
    check(rc == 0 and "1 private write" in out, "logcmp: with the plans and the events (%s)" % out.strip())
    check(run("logcmp", t, j)[0] == 1, "logcmp: notes in the text log alone fail without the plans")
    check(run("logcmp", t, j, "--plan", a)[0] == 1, "logcmp: a run without its plan keeps its notes, and fails")
    check(run("logcmp", t, j, "--plan", b, "--plan", a)[0] == 1, "logcmp: the plans in another order than the runs' --expect-plan fail")
    for what, bad in {
        "a note the plan doesn't have": text.replace(n2, n2 + "note: something else\n"),
        "a note unlike the plan's": text.replace("gpt/zfs0", "gpt/zfs1"),
        "a plan's note missing from the text log": text.replace(n2, ""),
        "the plan's notes missing from one text run": text.replace(n1 + n2, "", 1),
        "the plan's notes in another order": text.replace(n1 + n2, n2 + n1),
        "the plan's notes in another place": text.replace(n1 + n2 + "==== stage restore\n", "==== stage restore\n" + n1 + n2),
        "a plan's note a second time, later": text.replace("# copy\n", "# copy\n" + n1),
    }.items():
        assert bad != text, what
        rc, out = run("logcmp", put("n-bad.log", bad), j, "--plan", a, "--plan", b)
        check(rc == 1, "logcmp: %s fails (%s)" % (what, " ".join(out.split())[-160:]))
    with open(j) as f:
        jn = f.read()
    rc, out = run("logcmp", t, put("n-j2.log", jn.replace("# copy\n", "note: by --json alone\n# copy\n")), "--plan", a, "--plan", b)
    check(rc == 1 and "by --json alone" in out, "logcmp: a note in the --json log alone fails")


def test_logcmp():
    t = put("t.log", TEXT_LOG)
    j = put("j.log", json_log(TEXT_LOG))
    rc, out = run("logcmp", t, j)
    check(rc == 0 and "1 private write" in out, "logcmp: alike but for argv lines, the flag, the status line, a private write, dd's time and umount-tree's pids (%s)" % out.strip())
    j2 = put("j2.log", json_log(TEXT_LOG).replace("8 bytes were erased", "9 bytes were erased"))
    rc, out = run("logcmp", t, j2)
    check(rc == 1 and "9 bytes" in out, "logcmp: another line fails, shown")
    # The rescuer's own services come and go (HoltTest2 debian13-stack+json,
    # t2h-20261228T0136-2cfa: fwupd, upowerd and xfs_scrub_all in one log).
    own = "unmounting /mnt/bko-target in mnt:[4026532400] (pid 1200, %s)\n"
    done = "==== stage restore done\n"
    more = put("t4.log", TEXT_LOG.replace(done, own % "fwupd" + own % "xfs_scrub_all" + done))
    j4 = json_log(TEXT_LOG)
    for a, b, what in ((more, j, "text"), (t, put("j4.log", j4.replace(done, own % "upowerd" + done)), "--json")):
        rc, out = run("logcmp", a, b)
        check(rc == 0, "logcmp: more of the rescuer's own services in umount-tree's lines of the %s log are no difference (%s)" % (what, " ".join(out.split())[-160:]))
    for what, text in {
        "one of the restore's own programs in umount-tree's lines": j4.replace(done, own % "rustic-bko" + done),
        "another path in umount-tree's lines": j4.replace(done, (own % "upowerd").replace("bko-target", "bko-target2") + done),
        "none of umount-tree's lines": "".join(l for l in j4.splitlines(True) if not l.startswith("unmounting ")),
    }.items():
        rc, out = run("logcmp", t, put("j4.log", text))
        check(rc == 1, "logcmp: %s fails (%s)" % (what, " ".join(out.split())[-160:]))
    j3 = put("j3.log", json_log(TEXT_LOG).replace("7 bytes, sha256", "8 bytes, sha256"))
    rc, out = run("logcmp", t, j3)
    check(rc == 1, "logcmp: a private write whose size isn't the text's fails")
    # Every progress line kept, not the last alone: more status lines than archiver runs.
    j5 = put("j5.log", json_log(TEXT_LOG).replace('{"message_type":"status","bytes_done":10}\n', '{"message_type":"status","bytes_done":5}\n{"message_type":"status","bytes_done":10}\n'))
    rc, out = run("logcmp", t, j5)
    check(rc == 1 and "2 archiver status lines for 1 archiver run" in out, "logcmp: the archiver's progress lines kept, more than its last, fails (%s)" % out.strip().splitlines()[:2])
    # With the events: a private write the events mark must be elided.
    c1 = put("l-partition.events", stream_text(make_stream(["partition"], True)))
    c2 = put("l-restore.events", stream_text(make_stream(["restore"], True)))
    rc, out = run("logcmp", t, j, c1, c2)
    check(rc == 0 and "1 private write" in out, "logcmp: with the events, the one private write elided (%s)" % out.strip())
    jv = put("jv.log", json_log(TEXT_LOG).replace("# (7 bytes, sha256 %s, private: not shown)\nEOF" % hashlib.sha256(b"secret\n").hexdigest(), "secret\nEOF"))
    rc, out = run("logcmp", t, jv)
    check(rc == 0, "logcmp: without the events, a private text logged as it is can't be told (%s)" % out.strip())
    rc, out = run("logcmp", t, jv, c1, c2)
    check(rc == 1 and "the events mark 1 private" in out, "logcmp: with the events, a private text logged as it is fails (%s)" % out.strip().splitlines()[:2])


def test_refused():
    st = dict(START, commit=False, dry_run=True, stages=["partition"], stage_commands={"partition": 2})
    probs = {"event": "problems", "exit": 4, "problems": [
        {"code": "not_blank", "text": "vda -> /dev/vdd: the target isn't blank (ext4); give --erase /dev/vdd to wipe it", "disk": "vda", "target": "vdd"},
        {"code": "target_too_small", "text": "small", "disk": "vda", "target": "vdd"}]}
    end4 = {"event": "end", "exit": 4, "stopped": False, "secs": 0.1}
    p = put("ref.events", stream_text([st, probs, end4]))
    rc, out = run("refused", p, "not_blank", "vdd")
    check(rc == 0 and "not_blank vdd" in out, "refused: the decoy's not_blank among the problems (%s)" % out.strip())
    if os.path.isfile(SCHEMA):
        q = subprocess.run([sys.executable, "-I", SCHEMA, "--quiet", p], capture_output=True, text=True)
        check(q.returncode == 0, "refused: the made-up refusal passes holt_schema.py (%s)" % q.stdout.strip()[-300:])
    check(run("refused", p, "not_blank", "/dev/vdd")[0] == 0, "refused: a target by its /dev/ path too")
    check(run("refused", p, "not_blank", "vdc")[0] == 1, "refused: another target's not_blank isn't the decoy's")
    check(run("refused", p, "erase_required", "vdd")[0] == 1, "refused: another code fails")
    q = put("ref2.events", stream_text([st, probs, {"event": "end", "exit": 0, "stopped": False, "secs": 0.1}]))
    check(run("refused", q, "not_blank", "vdd")[0] == 1, "refused: end 0 fails")
    r = put("ref3.events", stream_text([st, probs, {"event": "stage", "stage": "partition", "commands": 2}, end4]))
    check(run("refused", r, "not_blank", "vdd")[0] == 1, "refused: a stage that ran fails")


def test_verdict_doc_status():
    a = put("a.txt", "DIFF x\nnote y\n3 differences, 4 ignored, of 9 fields\n")
    b = put("b.txt", "note z\nDIFF x\n3 differences, 4 ignored, of 9 fields\n")
    c = put("c.txt", "DIFF x\nDIFF w\n3 differences, 4 ignored, of 9 fields\n")
    check(run("verdict", a, b)[0] == 0, "verdict: the same DIFF lines and last line")
    check(run("verdict", a, c)[0] == 1, "verdict: another DIFF line fails")
    d = put("d.txt", "DIFF x\n3 differences, 6 ignored, of 9 fields\n")
    e = put("e.txt", "DIFF x\n4 differences, 4 ignored, of 9 fields\n")
    check(run("verdict", a, d)[0] == 0, "verdict: another count of ignored fields is the same verdict")
    check(run("verdict", a, e)[0] == 1, "verdict: another count of differences fails")
    p = put("plan.json", json.dumps({"format": "bko-holt-plan", "ok": True, "problems": [], "plan_sha256": "b" * 64}))
    rc, out = run("doc", p, "bko-holt-plan", "ok=true", "--print", "plan_sha256")
    check(rc == 0 and out.strip() == "b" * 64, "doc: a plan's field printed")
    rc, out = run("doc", p, "bko-holt-status")
    check(rc == 1, "doc: another format fails")
    e = put("err.json", json.dumps({"format": "bko-holt-error", "code": "no_commit", "exit": 2}))
    check(run("doc", e, "bko-holt-error", "code=no_commit", "exit=2")[0] == 0, "doc: an error document's code and exit")
    check(run("doc", e, "bko-holt-error", "code=bad_args")[0] == 1, "doc: a code unlike fails")
    pp = put("planp.json", json.dumps({"format": "bko-holt-plan", "ok": False, "problems": [{"code": "key_needed", "text": "k"}]}))
    rc, out = run("doc", pp, "bko-holt-plan", "ok=true")
    check(rc == 1 and "key_needed" in out, "doc: a plan's problems named")
    s = put("st.json", json.dumps({"format": "bko-holt-status", "stages": [{"name": "format", "state": "done", "why": ""}, {"name": "assemble", "state": "nothing", "why": "no containers"}]}))
    check(run("status", s, "format")[0] == 0, "status: a stage done")
    check(run("status", s, "assemble")[0] == 0, "status: assemble, any state")
    check(run("status", s, "mount")[0] == 1, "status: no row fails")


def test_record():
    d = os.path.join(TMP, "logs")
    os.makedirs(d)
    with open(os.path.join(d, "json-dry.argv"), "w") as f:
        f.write("load\n/mnt/share/layout.json\n--key-file\ncrypt=/run/ht1-keys/passphrase\n--password-file\n/run/ht1-keys/repo-password\n--through\nclose\n--json\n")
    with open(os.path.join(d, "json-dry.events"), "w") as f:
        f.write(stream_text(make_stream(["partition"], False)))
    with open(os.path.join(d, "json-dry.exit"), "w") as f:
        f.write("0\n")
    with open(os.path.join(d, "json-refuse-commit.argv"), "w") as f:
        f.write("load\nx\n--commit\n")
    with open(os.path.join(d, "json-refuse-commit.json"), "w") as f:
        f.write("{}\n")
    with open(os.path.join(d, "json-refuse-commit.exit"), "w") as f:
        f.write("2\n")
    out = os.path.join(TMP, "scen")
    rc, o = run("record", out, d, "g")
    calls = sorted(os.listdir(out)) if os.path.isdir(out) else []
    check(rc == 0 and calls == ["01-refuse-commit", "02-dry", "recorded.txt"], "record: one call a directory, in the run's order, and where from (%s)" % calls)
    with open(os.path.join(out, "02-dry", "argv")) as f:
        argv = f.read().split("\n")
    check("crypt=*" in argv and argv[argv.index("--password-file") + 1] == "*", "record: key and password files' paths as *")
    check(open(os.path.join(out, "01-refuse-commit", "exit")).read().strip() == "2" and not os.path.exists(os.path.join(out, "02-dry", "exit")),
          "record: a nonzero exit kept, 0 left out")


def fake_that(name, old, new):
    """ht1-json.py beside a fake-bko-holt that has NEW for OLD."""
    for n in ("holttest1d/ht1-json.py", "rescue/fake-bko-holt"):
        to = os.path.join(TMP, "fake-" + name, n)
        os.makedirs(os.path.dirname(to))
        with open(os.path.join(HERE, "..", n), encoding="utf-8") as f, open(to, "w", encoding="utf-8") as g:
            g.write(f.read().replace(old, new))
    return os.path.join(TMP, "fake-" + name, "holttest1d", "ht1-json.py")


def put_call(d, name, argv, out=None, events=None, exit=0):
    for ext, text in ((".argv", "\n".join(argv) + "\n"), (".json", out), (".events", events), (".exit", "%d\n" % exit)):
        if text is not None:
            with open(os.path.join(d, "json-" + name + ext), "w") as f:
                f.write(text)


def test_record_replay():
    d = os.path.join(TMP, "logs2")
    os.makedirs(d)
    base = ["load", "/mnt/share/layout.json", "--map", "vda=vdb", "--key-file", "crypt=/run/ht1-keys/passphrase"]
    plan = lambda h: json.dumps({"format": "bko-holt-plan", "ok": True, "problems": [], "plan_sha256": h}) + "\n"
    status = lambda st: json.dumps({"format": "bko-holt-status", "stages": [{"name": "partition", "state": st}]}) + "\n"
    put_call(d, "plan", base + ["--only", "plan", "--json"], out=plan("a" * 64))
    # One argv asked three times, three answers: the stage plans and the status after each.
    for s, h in (("partition", "b" * 64), ("format", "c" * 64)):
        put_call(d, "plan-" + s, base + ["--only", "plan", "--json"], out=plan(h))
        put_call(d, s, base + ["--only", s, "--commit", "--json", "--expect-plan", h], events=stream_text(make_stream(["partition"], True)))
        put_call(d, "status-after-" + s, base + ["--only", "status", "--json"], out=status("done" if s == "format" else "todo"))
    out = os.path.join(TMP, "scen2")
    rc, o = run("record", out, d, "g")
    calls = sorted(c for c in os.listdir(out) if c != "recorded.txt") if os.path.isdir(out) else []
    want = ["01-plan", "02-plan-partition", "03-partition", "04-status-after-partition", "05-plan-format", "06-format", "07-status-after-format"]
    check(rc == 0 and calls == want, "record: each stage's plan before it, its status after it (%s)" % calls)
    check("7 calls replayed in order" in o and "2 --expect-plan from the plan before it" in o,
          "record: then replayed through the fake, each call by its own recording, each --expect-plan from the plan before it (%s)" % o.strip().splitlines()[-1:])
    # A start event may differ from the recording's in its pid alone: not with a fake that gives another version too.
    rc, o = run("replay", out, py=fake_that("version", 'e["pid"] = os.getpid()', 'e["pid"], e["version"] = os.getpid(), "9"'))
    check(rc == 1 and "03-partition: its output isn't the recording's" in o, "replay: a start event unlike the recording's in more than its pid fails")
    # The fake's watcher of a call's keys outlives the call and logs into the replay's directory.
    seen = os.path.join(TMP, "seen")
    rc, o = run("replay", out, py=fake_that("slow", 'log({"left": p})', 'time.sleep(1); open(%r, "a").write("x")' % seen))
    n = os.path.getsize(seen) if os.path.exists(seen) else 0
    check(rc == 0 and n == len(want), "replay: over only when the fake's watchers are (%d of %d)" % (n, len(want)))
    # Without the stage plans (the first recordings'), the stages can't be replayed.
    shutil.rmtree(os.path.join(out, "02-plan-partition"))
    rc, o = run("replay", out)
    check(rc == 1 and "03-partition: answered by None" in o, "replay: a stage whose plan isn't recorded fails (%s)" % o.strip().splitlines()[:1])
    # The fake without FAKE_BKO_HOLT_STATE: the first match, always (each call alone, as before).
    env = dict(os.environ, FAKE_BKO_HOLT_SCENARIO=out)
    env.pop("FAKE_BKO_HOLT_STATE", None)
    fake = os.path.join(HERE, "..", "rescue", "fake-bko-holt")
    keys = tempfile.mkdtemp(prefix="keys-", dir=TMP)
    k = os.path.join(keys, "k")
    with open(k, "w") as f:
        f.write("0123456789abcdef")
    os.chmod(k, 0o600)
    a = base[:-1] + ["crypt=" + k, "--only", "status", "--json"]
    outs = [subprocess.run([sys.executable, "-I", fake] + a, env=dict(env, FAKE_BKO_HOLT_REMOVE_SECS="0"), capture_output=True, text=True).stdout for _ in range(2)]
    check(outs[0] == outs[1] == status("todo"), "fake: without FAKE_BKO_HOLT_STATE a call is answered by the first match, each time")
    st = os.path.join(keys, "state")
    outs = [subprocess.run([sys.executable, "-I", fake] + a, env=dict(env, FAKE_BKO_HOLT_STATE=st, FAKE_BKO_HOLT_REMOVE_SECS="0"), capture_output=True, text=True).stdout for _ in range(3)]
    check(outs == [status("todo"), status("done"), status("done")], "fake: with FAKE_BKO_HOLT_STATE the next match each time, then the last again")


def test_recorded_scenarios():
    scen = os.path.join(HERE, "..", "rescue", "scenarios")
    recs = sorted(d for d in os.listdir(scen) if d.startswith("rec-")) if os.path.isdir(scen) else []
    check(bool(recs), "replay: recorded scenarios to replay (%d)" % len(recs))
    for r in recs:
        rc, o = run("replay", os.path.join(scen, r))
        check(rc == 0, "replay %s: %s" % (r, o.strip().splitlines()[-1] if o.strip() else "?"))


for t in (test_stream, test_same, test_inlog, test_inlog_wipe, test_wipe_in_the_snapshots_stage, test_logcmp, test_logcmp_settle, test_logcmp_busy, test_logcmp_notes, test_refused, test_verdict_doc_status, test_record, test_record_replay,
          test_recorded_scenarios):
    t()
shutil.rmtree(TMP)
print("%d failed" % fails)
sys.exit(1 if fails else 0)
