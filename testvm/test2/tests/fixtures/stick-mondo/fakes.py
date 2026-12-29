"""The programs that test_stick_mondo.py puts in place of the real ones, all in one: it goes by the
name that it is called by.  They read what to say from state/, and write each call to `calls`.  None
of them touches anything outside the test's folder."""

import json
import os
import re
import signal
import sys
import time

T, name, args = sys.argv[1], os.path.basename(sys.argv[2]), sys.argv[3:]


def state(what, default=None):
    try:
        with open(os.path.join(T, "state", what)) as f:
            text = f.read()
    except FileNotFoundError:
        return default
    return json.loads(text) if what not in ("dmesg", "stick", "gone", "hangs") else text


def write(path, text, mode="w"):
    with open(os.path.join(T, path), mode) as f:
        f.write(text)


def call():
    """Writes the call down; its number, from 0."""
    p = os.path.join(T, "calls")
    n = len(open(p).readlines()) if os.path.exists(p) else 0
    write(p, json.dumps([name, *args]) + "\n", "a")
    return n


def said(word, usual):
    """What the test wants said to WORD this time, else USUAL: (exit code, text or document)."""
    steps = state("said", {}).get(word)
    if not steps:
        return usual
    p = os.path.join(T, "state", "times-" + word)
    n = int(open(p).read()) if os.path.exists(p) else 0
    write(p, str(n + 1))
    s = steps[min(n, len(steps) - 1)]
    for line in s.get("err", ()):
        sys.stderr.write(line + "\n")
        sys.stderr.flush()
    for what, value in s.get("then", {}).items():
        write("state/" + what, value if isinstance(value, str) else json.dumps(value))
    if "sleep" in s:
        # Until the test says so, or the time is up.
        end = time.time() + s["sleep"]
        while time.time() < end and not os.path.exists(os.path.join(T, "state", "go")):
            time.sleep(0.05)
    if "out" not in s:
        return (s.get("exit", usual[0]), usual[1])
    return s.get("exit", 0), s["out"]


def end(code, out=""):
    sys.stdout.write(out if isinstance(out, str) else json.dumps(out) + "\n")
    sys.stdout.flush()
    sys.exit(code)


def value(option):
    return args[args.index(option) + 1]


def every(option):
    return [args[i + 1] for i, a in enumerate(args[:-1]) if a == option]


# ---- lsblk and its like

def nodes(tops, parent=None):
    for d in tops:
        yield d, parent
        yield from nodes(d.get("children") or [], d)


COLUMNS = {"NAME": "name", "TYPE": "type", "SIZE": "size", "SERIAL": "serial", "FSTYPE": "fstype", "LABEL": "label", "MODEL": "model",
           "UUID": "uuid", "TRAN": "tran", "PARTUUID": "partuuid", "PTUUID": "ptuuid"}


def lsblk():
    disks = state("disks")
    if "-J" in args:
        end(0, {"blockdevices": disks})
    flags = "".join(a[1:] for a in args if re.fullmatch("-[a-z]+", a))
    columns = args[next(i for i, a in enumerate(args) if a.startswith("-") and a.endswith("o")) + 1].split(",")
    want = [a for a in args if a.startswith("/dev/")]
    rows = list(nodes(disks))
    if want:
        hit = [d for d, _ in rows if d["name"] == want[0]]
        if not hit:
            end(32)
        rows = [(d, next(p for x, p in rows if x is d)) for d, _ in nodes(hit)]
    if "d" in flags:
        rows = [(d, p) for d, p in rows if d["name"] in want or not want and p is None]
    for d, p in rows:
        cells = [(os.path.basename(p["name"]) if p else "") if c == "PKNAME" else str(d.get(COLUMNS.get(c)) or "") for c in columns]
        # Raw: a space in a cell is written as \\x20, and an empty cell stays one.
        print(" ".join(c.replace(" ", "\\x20") for c in cells) if "r" in flags else " ".join(cells).rstrip())
    end(0)


def device(node):
    return next((d for d, _ in nodes(state("disks")) if d["name"] == node), None)


def mounted():
    p = os.path.join(T, "mounted")
    return open(p).read().split("\n") if os.path.exists(p) else []


def small():
    if name == "blkid":
        d = device(args[-1])
        end(0 if d and d["fstype"] else 2, (d["fstype"] + "\n") if d and d["fstype"] else "")
    if name == "findmnt":
        if args[-1] == "/cdrom":
            end(0, "tmpfs\n" if state("ram") else "iso9660\n")
        end(0 if args[-1] in mounted() else 1)
    if name == "mount":
        call()
        node, at = args[-2:]
        system = state("systems-on", {}).get(node)
        if state("no-mount"):
            end(32, "mount: it can't be\n")
        if system:
            os.makedirs(at + "/etc", exist_ok=True)
            write(at + "/etc/os-release", 'NAME=x\nPRETTY_NAME="%s"\n' % system)
        write("mounted", at + "\n", "a")
        end(0)
    if name == "umount":
        call()
        if state("no-umount") and args[-1].endswith("/save"):
            end(32, "umount: target is busy\n")
        left = [m for m in mounted() if m and m != args[-1]]
        write("mounted", "".join(m + "\n" for m in left))
        if os.path.exists(args[-1] + "/etc/os-release"):
            os.unlink(args[-1] + "/etc/os-release")
        end(0)
    if name == "dmesg":
        end(0, state("dmesg"))
    if name == "sync":
        # After how many calls.  (No call of its own: finish's comes when all is done.)
        p = os.path.join(T, "calls")
        write("syncs", "%d\n" % (len(open(p).readlines()) if os.path.exists(p) else 0), "a")
        end(1 if state("no-sync") and "-f" in args else 0)
    if name == "udevadm" and "settle" in args and state("late"):
        # What udev was still looking at is there now.
        write("state/disks", json.dumps(state("late")))
        write("state/late", "null")
    if name in ("pvs", "udevadm"):
        end(0)
    # systemctl: nothing may ever get here.
    call()
    end(1)


# ---- bko-store, bko-stick-stacks, the guide's `there`

def store():
    call()
    if args[0] == "release":
        end(0, "released x\n")
    sys.stderr.write("bko-store: looking at /dev/sdb1\n")
    end(*said("scan", (0, state("scan"))))


def there():
    # What the real one says is in test_mondo_guide.py.
    why = state("gone")
    while state("hangs"):
        time.sleep(0.1)
    end(0, {"format": "bko-mondo-guide", "schema": 1, "word": "there", "next": "gone" if why else "yes", "why": why})


# ---- bko-mondo

def mondo():
    call()
    word = args[0]
    if word == "--version":
        end(0, "bko-mondo 0\n")
    if word == "systems":
        end(0, state("systems"))
    if any(a.startswith("--media") for a in args) and any(not m.startswith("/run/bko-store/mondo/") for m in every("--media")):
        end(2)
    layout = state("layout")
    if word == "layout" and "--output" in args:
        if os.path.exists(value("--output")):
            end(3, {"format": "bko-mondo-error", "schema": 1, "exit": 3, "code": "exists", "text": "it is there already"})
        code, out = said("layout", (layout["exit"], layout))
        if code in (0, 4):
            write(value("--output"), "{}\n")
        end(code, out)
    if word == "layout" and "--check" in args:
        if "--json" not in args:
            end(4, "The program's whole page.\n" + "a reason\n" * 60)
        end(*said("layout-check", (layout["exit"], layout)))
    if word == "layout" and "--accept" in args:
        if value("--hash") != layout["token"] or sys.stdin.isatty():
            end(3, {"format": "bko-mondo-error", "schema": 1, "exit": 3, "code": "hash", "text": "another token"})
        end(*said("accept", (0, dict(layout, exit=0, accepted=True, loadable=True))))
    if word in ("check", "unpack") and os.path.exists(value("--layout")):
        for pct in (1, 37, 100):
            sys.stderr.write("bko-mondo %s: %d%%, file set %d\n" % (word, pct, pct))
        end(*said(word, (0, state("report-" + word))))
    end(2, "")


# ---- bko-holt

def holt():
    """Like the real one, which the command must not take for simpler than it is: under --json it ends at a Ctrl-C, also
    when it was started where SIGINT is ignored; its plan, and so the hash, has what holds a disk in it; and the boot stage
    of a UEFI system fails where the firmware can't be written to.  And its plan erases a disk, but for one that has the
    partitions that this session made."""
    n = call()
    efi = os.path.isdir(os.path.join(T, "efi"))
    if args[0] == "--version":
        end(0, "bko-holt 0\n")
    if not os.path.exists(args[1]):
        end(2, {"format": "bko-holt-error", "schema": 1, "exit": 2, "code": "usage", "text": "no layout"})
    if "--commit" in args:
        stage = value("--only" if "--only" in args else "--through")
        start = {"event": "start", "format": "bko-holt-events", "schema": 1}
        signal.signal(signal.SIGINT, lambda *_: end(1, "".join(json.dumps(x) + "\n" for x in (
            start, {"event": "stage", "stage": stage}, {"event": "stopping", "signal": "SIGINT"}, {"event": "end", "exit": 1, "stopped": True}))))
        made = state("plan-made", {})
        if "--expect-plan" in args and (value("--expect-plan"), state("holder")) != (made.get("hash"), made.get("holder")):
            end(4, "".join(json.dumps(x) + "\n" for x in (
                start, {"event": "problems", "problems": [{"code": "plan_changed", "text": "the plan has changed"}]},
                {"event": "end", "exit": 4, "stopped": False})))
        if stage == "partition" and state("holder"):
            write("state/holder", "null")
        if stage == "boot" and state("layout")["layout"]["firmware"]["mode"] == "uefi" and not efi and "--no-nvram" not in args:
            end(1, "".join(json.dumps(x) + "\n" for x in (
                start, {"event": "stage", "stage": stage},
                {"event": "failed", "stage": stage, "code": "efi_vars", "program": "efibootmgr", "text": "efibootmgr failed"},
                {"event": "end", "exit": 1, "stopped": False})))
        if stage == "close":
            for f in os.listdir(os.path.join(T, "holt")):
                if f != "log":
                    os.unlink(os.path.join(T, "holt", f))
        elif stage != "boot":
            write("holt/partition.unfinished", "")
        if stage in ("partition", "close"):
            write("state/made", json.dumps({d["name"]: d["ptuuid"] for d in state("disks") if stage == "partition"}))
        os.makedirs(os.path.join(T, "holt/log"), exist_ok=True)
        write("holt/log/load.log", stage + "\n", "a")
        stages = ["format", "mount"] if stage == "mount" else [stage]
        lines = [start]
        for s in stages:
            lines += [{"event": "stage", "stage": s}, {"event": "stage_done", "stage": s}]
        lines.append({"event": "end", "exit": 0, "stopped": False})
        code, out = said(stage, (0, "".join(json.dumps(x) + "\n" for x in lines)))
        if stage == "partition" and code:
            write("state/made", "{}")
        end(code, out)
    doc = state("plan")
    row, layout, disks = doc["disks"][0], state("layout"), {d["name"]: d for d in state("disks")}
    doc["disks"], doc["erase"] = [], every("--erase")
    for m in every("--map"):
        old, _, link = m.partition("=")
        node = link
        if link.startswith("/dev/disk/by-id/"):
            node = "/dev/" + os.path.basename(os.readlink(os.path.join(T, "by-id", os.path.basename(link))))
        d = disks[node]
        r = json.loads(json.dumps(row))
        r["source"].update(name=old, size_bytes=next(x["size_bytes"] for x in layout["layout"]["storage"]["disks"] if x["name"] == old))
        made = state("made", {})
        r["target"].update(will_erase=not (node in made and made[node] == d["ptuuid"]), node=node[5:], path=node, by_id=link, size_bytes=d["size"], serial=d["serial"], unread=None)
        doc["disks"].append(r)
    # Each plan has another hash, so that it shows which one is used.
    doc.update(ok=True, exit=0, problems=[], plan_sha256="%064x" % (n + 1), text="# the plan\n")
    doc["here"].update(efivars=efi, boot_mode="uefi" if efi else "bios")
    write("state/plan-made", json.dumps({"hash": doc["plan_sha256"], "holder": state("holder")}))
    code, out = said("plan", (0, doc))
    if isinstance(out, dict) and out.get("problems") and "disks" not in out:
        out = dict(doc, ok=False, exit=code, problems=out["problems"])
    end(code, out)


if name == "lsblk":
    lsblk()
elif name == "bko-store":
    store()
elif name == "bko-stick-stacks":
    call()
    end(*said("stacks", (0, "")))
elif name == "bko-mondo":
    mondo()
elif name == "bko-holt":
    holt()
elif name == "fake":
    there()
else:
    small()
