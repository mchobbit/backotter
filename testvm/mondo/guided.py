#!/usr/bin/env python3
"""bko-stick-mondo in the rescue image, driven from outside as a person would (stick.sh --guided;
docs/design/mondo-guided.md, "In the private image").

  guided.py drive SOCKET --serial S [--new-room TEXT] [--command CMD] [--seconds N]
        at the console that img-boot.py has on SOCKET (IMG_BOOT_RELAY), with its shell: starts the
        command, waits for the words of each screen, and types the answer.  It chooses the disk with
        the serial number S, and gives its new room to the entry that has TEXT, else to none.
        It ends when the word ERASE is asked for, which it doesn't type: exit 0.  Any other screen
        than those of a usual restore ends the run: exit 1, with the reason on the last line
  guided.py erase SOCKET [--seconds N]
        types ERASE there, and waits for the last screen: exit 0 if it says that the system is
        restored.  Then it types m, so that the machine goes on
  guided.py unwritten TABLE SERIAL...
        whether nothing was written to the disks with these serial numbers: TABLE has the counters
        that stick-inner.sh disks wrote as `started`, and as `before-erase`.  The sectors count,
        written or discarded.  A request without any is no write: the kernel counts a request to
        empty the disk's cache as one.  Exit 1, and the disk, if anything was
  guided.py watch RUNS OUT
        in the image, beside the command: what rescuer.sh leaves of its steps, made from the
        newest run folder in RUNS: OUT/steps.tsv, NAME.out and NAME.err of each step, `mounted` and
        `df-unpack`.  What bko-mondo unpack said in JSON becomes the page that it prints without
        --json, which judge.py reads.  It ends when guided-stop is there, beside OUT
  guided.py calls RUN.LOG PAGE [--new-room TEXT]
        whether the calls that wrote are those that bko-mondo's own page PAGE prints, in that order,
        with the erase before them.  With --new-room also whether each load has --fit, or none if
        TEXT is empty: what `drive` was told.  Exit 1, and what differs, if not

Only the standard library, and nothing of the image's own but what is on the screen."""

import argparse
import json
import os
import re
import select
import shlex
import socket
import subprocess
import sys
import time
import unicodedata

DONE = re.compile(r"BKO-GUIDED-(\d+)\n")      # (as it was typed it has "$?" there)
PAGE = "-- Enter: the rest"
# A question ends with this, alone at the start of a line; then nothing more comes.
ASKS = re.compile(r"(?:^|\n)> $|" + re.escape(PAGE) + r"[^\n]*-- $")
QUIET_S = 0.5


class Stop(Exception):
    """Not the screens of a usual restore."""


def plain(b):
    """What the console said, without the sequences that move the cursor or colour it."""
    t = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b[()][A-Z0-9]|\x1b[=>]", "", b.decode("utf-8", "replace"))
    return t.replace("\r\n", "\n").replace("\r", "\n")


class Console:
    """The console on the socket, its text since the last answer in `new`."""

    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.s.connect(path)
        self.new = b""

    def type(self, text):
        self.new = b""
        # In pieces, for a serial port that has a small buffer.
        data = (text + "\r").encode()
        for i in range(0, len(data), 8):
            self.s.sendall(data[i:i + 8])
            time.sleep(0.02)

    def screen(self, seconds):
        """The text up to the next question, or up to the command's end."""
        until = time.monotonic() + seconds
        while time.monotonic() < until:
            text = plain(self.new)
            whole = DONE.search(text) or ASKS.search(text)
            if select.select([self.s], [], [], QUIET_S if whole else 5)[0]:
                b = self.s.recv(65536)
                if not b:
                    raise Stop("the console went away")
                self.new += b
            elif whole:
                return text
        raise Stop("no question for %d s; the last line: %s" % (seconds, last_line(plain(self.new))))


def last_line(text):
    return next((x.strip() for x in reversed(text.splitlines()) if x.strip()), "nothing")


def said(text):
    """The reason that a screen gives, for one line."""
    lines = [x.strip() for x in text.splitlines() if x.strip() not in ("", ">")]
    at = next((i for i, x in enumerate(lines) if x.startswith(("Why:", "It stopped at:", "THE RESTORE", "BackOtter can't"))), None)
    return " ".join(lines[at:at + 6] if at is not None else lines[-6:])[:400]


def on_one_line(text):
    return " ".join(text.split())


def the_disk(text, serial):
    """The number of the offered disk with this serial number."""
    offered = on_one_line(text.split("Not offered:")[0])
    hits = [n for n, inside in re.findall(r" (\d+)\. /dev/\S+ \(([^()]*)\)", offered) if ("serial " + serial) in inside.split(", ")]
    if len(hits) != 1:
        raise Stop("the disk with the serial number %s isn't offered once: %s" % (serial, offered[-300:]))
    return hits[0]


def the_room(text, wanted):
    rows = re.findall(r"(?m)^  (\d+)\. (.*)$", text)
    hits = [n for n, words in rows if (wanted in words if wanted else words == "Leave the new room unused")]
    if len(hits) != 1:
        raise Stop("no one entry for the new room with %r: %s" % (wanted, rows))
    return hits[0]


def erases_only(text, serial):
    """Whether the question before the erase names one disk, the one with this serial number."""
    part = re.search(r"THIS DISK WILL BE ERASED\n(.*?)\nThen this is written to it:", text, re.S)
    disks = re.findall(r"(?m)^  (/dev/\S+)$", part[1]) if part else []
    if len(disks) != 1 or not re.search(r"(?m)^ +serial +%s$" % re.escape(serial), part[1]):
        raise Stop("it isn't the disk %s alone that would be erased: %s" % (serial, disks))
    return disks[0]


def answer(text, a):
    """What a person types at this screen; None: the word ERASE is asked for."""
    line = on_one_line(text)
    # It ended, and offers to save the logs, which are in the machine's RAM for as long as it runs.
    if line.endswith("Enter: end l: save the logs >"):
        raise Stop("it ended before the question about the erase: " + said(text))
    if re.search(r"Type ERASE to go on:\n+> $", text):
        return None
    for words, key in (("Press Enter to go on, or type q to stop.", ""), ("Is this the computer you want back? [y/N]", "y"),
                       ("Type accept to go on:", "accept")):
        if line.endswith(words + " >"):
            return key
    if re.search(r"Old disk \S+ \([^()]*\) goes onto: 1-\d+, or q to stop >$|Old disk \S+ \([^()]*\) goes onto: 1, or q to stop >$", line):
        return the_disk(text, a.serial)
    if "larger than the old disk" in line and "Leave the new room unused" in line:
        return the_room(text, a.new_room)
    # A btrfs: nobody can say it beforehand.  The restore onto a disk of the old size is what is tested.
    if "It can't be said beforehand whether the files fit" in line and "2. Try it on this one" in line:
        return "2"
    raise Stop("a screen that isn't a usual restore's: " + said(text))


def drive(a):
    con = Console(a.socket)
    # The console's menu gave the shell; each part of the restore comes on a page of its own.
    con.type("%s; echo BKO-GUIDED-$?" % a.command)
    seen = ""
    while True:
        text = con.screen(a.seconds)
        if DONE.search(text):
            raise Stop("it ended before the question about the erase: " + said(text))
        if PAGE in text.rsplit("\n", 1)[-1]:
            seen += text.rsplit("\n", 1)[0] + "\n"
            con.type("")
            continue
        text, seen = seen + text, ""
        key = answer(text, a)
        if key is None:
            print("%s is asked for, with the word ERASE" % erases_only(text, a.serial))
            return 0
        print("%s -> %r" % (last_line(text.rsplit(">", 1)[0]), key), flush=True)
        con.type(key)


def erase(a):
    con = Console(a.socket)
    con.type("ERASE")
    text = con.screen(a.seconds)
    while PAGE in text.rsplit("\n", 1)[-1]:
        seen = text.rsplit("\n", 1)[0] + "\n"
        con.type("")
        text = seen + con.screen(a.seconds)
    result = re.search(r"(?m)^RESTORED(: |, BUT NOT EVERYTHING: ).*$", text)
    why = said(text)
    # Whatever it asks: m, and 3 where it asks about a step, end it and close the disks.
    for key in "m", "3", "m":
        if DONE.search(text):
            break
        con.type(key)
        text = con.screen(600)
    end = DONE.search(text)
    if not result or not end or end[1] not in ("0", "5"):
        raise Stop(why)
    print(result[0])
    return 0


def unwritten(table, serials):
    with open(table, encoding="utf-8") as f:
        rows = [x.split("\t") for x in f.read().splitlines()]
    for serial in serials:
        when = {w: [x for x in rows if x[0] == w and x[2:3] == [serial]] for w in ("started", "before-erase")}
        for w, had in when.items():
            if len(had) != 1 or len(had[0]) != 7 or not all(x.isdigit() for x in had[0][3:]):
                raise Stop("no one row with the counters of %s, %s, in %s" % (serial, w, table))
        a, b = (when[w][0] for w in ("started", "before-erase"))
        if a[1] != b[1] or a[4:6] != b[4:6]:
            raise Stop("something was written to the disk %s before the word ERASE: %s sectors written and %s discarded, "
                       "before it %s and %s: see writes.tsv" % (serial, *b[4:6], *a[4:6]))
    print("no sector was written to %s, and none discarded" % ", ".join(serials))
    return 0


# ---- in the image

ROW = re.compile(r"(?m)^\d\d:\d\d:\d\d \$ (.*)$")
END = re.compile(r"^\d\d:\d\d:\d\d   exit (\d+) after (\d+) s$")


def commands(log):
    """The programs of a run.log: [words, exit status or None, seconds, its messages]."""
    out, now = [], None
    for line in log.splitlines():
        m, end = ROW.match(line), END.match(line)
        if m:
            try:
                now = [shlex.split(m[1]), None, None, []]
            except ValueError:
                now = None
                continue
            out.append(now)
        elif end and now:
            now[1:3] = [int(end[1]), int(end[2])]
            now = None
        elif now and re.match(r"\d\d:\d\d:\d\d   \| ", line):
            now[3].append(line[13:])
    return out


def after(argv, option):
    return argv[argv.index(option) + 1]


def step_of(argv):
    """rescuer.sh's word for a step, and the file with its text in the run folder; None for others."""
    program, word = os.path.basename(argv[0]), argv[1] if len(argv) > 1 else ""
    if (program, word) == ("bko-store", "scan"):
        return "search", None
    if (program, word) == ("bko-mondo", "layout"):
        return next((n, None) for o, n in (("--output", "layout"), ("--accept", "accept"), ("--check", "draft-check")) if o in argv)
    if (program, word) == ("bko-mondo", "check"):
        return "room", "check.txt"
    if (program, word) == ("bko-mondo", "unpack"):
        return "unpack", "unpack.json"
    if (program, word) != ("bko-holt", "load"):
        return None
    if "--commit" not in argv:
        return "plan", "plan.txt"
    stage = after(argv, "--through" if "--through" in argv else "--only")
    return stage, {"mount": "make.events"}.get(stage, stage + ".events")


# entry.rs, unseen: characters that nobody sees, or that change the order of what is around them.
UNSEEN = re.compile("[\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u2028-\u202e\u2060-\u206f\u3164"
                    "\ufe00-\ufe0f\ufeff\uffa0\ufff0-\ufffb\U000e0000-\U000e0fff]")


def shown(name):
    """The bytes NAME as bko-mondo prints a name (entry.rs, show)."""
    return "".join(
        "\\\\" if c == "\\" else
        "".join("\\%03o" % b for b in c.encode("utf-8", "surrogateescape"))
        if 0xdc80 <= ord(c) <= 0xdcff or unicodedata.category(c) == "Cc" or UNSEEN.match(c) else c
        for c in name.decode("utf-8", "surrogateescape"))


def bare_text(text):
    """A reason as bko-mondo prints it (render.rs, plain)."""
    return UNSEEN.sub(lambda m: "\\u{%x}" % ord(m[0]), "".join("?" if unicodedata.category(c) == "Cc" else c for c in text))


def numbered(n, one, many):
    return "%d %s" % (n, one if n == 1 else many)


COUNTS = (("sets", "set", "sets"), ("files", "file", "files"), ("big_files", "big file", "big files"), ("dirs", "directory", "directories"),
          ("symlinks", "symbolic link", "symbolic links"), ("hard_links", "hard link", "hard links"), ("devices", "device", "devices"),
          ("specials", "FIFO or socket", "FIFOs and sockets"), ("xattrs", "extended attribute", "extended attributes"),
          ("acls", "ACL", "ACLs"), ("bytes", "byte", "bytes"))


def page_of(d):
    """What `bko-mondo unpack` prints without --json, made from its document D (render.rs, text): judge.py
    reads that page.  Only where its lines are broken can differ."""
    if d.get("format") != "bko-mondo-unpack":
        return "bko-mondo: %s\n" % bare_text(str(d.get("text")))
    m = d["media"]
    out = ["Mondo backup: %s, %s, %s%s" % (numbered(m["count"], "medium", "media"), numbered(m["sets"], "file set", "file sets"),
                                           numbered(m["big_files"], "big file", "big files"),
                                           ", made " + bare_text(m["made"]) if m.get("made") else "")]
    if d.get("target"):
        out.append("Target: " + shown(d["target"].encode("utf-8", "surrogateescape")))
    for key, title in ("incomplete", "Not as in the backup"), ("notes", "Notes"):
        items, more = d[key]["items"], d[key]["unlisted"]
        if items or more:
            out += ["", "%s (%d):" % (title, len(items) + more)]
        for i in items:
            path = bytes.fromhex(i["path_hex"]) if i.get("path_hex") else (i.get("path") or "").encode("utf-8", "surrogateescape")
            out.append("  %s%s%s" % (shown(path) + ": " if path else "", bare_text(i["text"]),
                                     " (set %d)" % i["set"] if i.get("set") is not None else ""))
        if more:
            out.append("  and %d more, too many to list" % more)
    if d.get("counts"):
        out += ["", "Restored: " + ", ".join(numbered(d["counts"][k], one, many) for k, one, many in COUNTS)]
    if d.get("check_now"):
        out += ["", "Check these now:"]
        for o in d["check_now"]:
            out += ["  " + bare_text(o["what"]), "      if wrong:  " + bare_text(o["risk"])]
    if d.get("stopped"):
        last = "Stopped: %s.  The rest wasn't tried, and the target can't be used as it is: make its file systems again." % bare_text(d["stopped"])
    elif d["exit"] == 4:
        last = "Finished, but the restore is incomplete: not everything is as in the backup, see above."
    else:
        last = "Everything in the backup was restored."
    return "\n".join([*out, "", last, ""])


def page_or_text(text):
    """page_of the report TEXT.  One that is empty or cut off stays as it is: judge.py says then that it isn't whole."""
    try:
        d = json.loads(text)
    except ValueError:
        return text
    return page_of(d)


def read(path):
    with open(path, encoding="utf-8", errors="surrogateescape") as f:
        return f.read()


def put(path, text, like=None):
    """Writes the file PATH if it has another text, with the time of the file LIKE: judge.py goes by it
    (Files.unpack_end).  It is made outside of the folder, which is copied while this runs."""
    if os.path.exists(path) and read(path) == text:
        return
    new = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(path))), "guided.new")
    with open(new, "w", encoding="utf-8", errors="surrogateescape") as f:
        f.write(text)
    if like:
        s = os.stat(like)
        os.utime(new, ns=(s.st_atime_ns, s.st_mtime_ns))
    os.replace(new, path)


def told(run, out, before):
    """Writes what the run folder RUN says so far, after the steps BEFORE it; the steps that ended."""
    rows = [(step_of(c[0]), c) for c in commands(read(os.path.join(run, "run.log"))) if c[0]]
    rows = [(s, c) for s, c in rows if s]
    try:
        for (name, text), (_, code, _, errors) in rows:
            if code is None:
                continue
            put(os.path.join(out, name + ".err"), "".join(x + "\n" for x in errors))
            source = os.path.join(run, text) if text else ""
            if text and os.path.exists(source):
                said_ = read(source)
                put(os.path.join(out, name + ".out"), page_or_text(said_) if text.endswith(".json") else said_, source)
    finally:
        # Whatever is wrong with a report: stick.sh takes the stage of a failure from the last row.
        put(os.path.join(out, "steps.tsv"), before + "".join("%s\t%d\t%d\n" % (s[0], c[1], c[2]) for s, c in rows if c[1] is not None))
    return [s[0] for s, c in rows if c[1] is not None], [s[0] for s, c in rows if c[1] is None]


def newest(runs):
    # By name: they are UTC times.
    names = sorted(n for n in (os.listdir(runs) if os.path.isdir(runs) else []) if re.match(r"\d{8}-\d{6}", n))
    return os.path.join(runs, names[-1]) if names else None


def watch(runs, out, target="/mnt/bko-target"):
    steps = os.path.join(out, "steps.tsv")
    stop = os.path.join(os.path.dirname(os.path.abspath(out)), "guided-stop")
    before = read(steps) if os.path.exists(steps) else ""
    while True:
        last = os.path.exists(stop)
        run = newest(runs)
        if run and os.path.exists(os.path.join(run, "run.log")):
            ended, now = told(run, out, before)
            if now == ["unpack"]:
                # The boot step mounts more below the target, so only while the files are copied.
                put(os.path.join(out, "mounted"), subprocess.run(["findmnt", "-R", target], capture_output=True, text=True).stdout)
                put(os.path.join(out, "df-unpack"), "".join(
                    x + "\n" for x in subprocess.run(["df", "-B1", "--output=target,size,used,avail,itotal,iused"], capture_output=True,
                                                     text=True).stdout.splitlines() if x.startswith(("Mounted", target))))
        if last:
            return 0
        time.sleep(1)


# ---- are they the same calls?

ADDED = ("--expect-plan", "--erase", "--only-disk", "--fit")


def bare(argv):
    """A call without what the guided restore adds, and without the places of files."""
    out, i, n = [os.path.basename(argv[0]), argv[1]], 2, 0
    while i < len(argv):
        x = argv[i]
        if x in ADDED:
            i += 2
            continue
        if x == "--json":
            i += 1
            continue
        if x == "--media":
            n, i = n + 1, i + 2
            continue
        if x == "--map":
            i += 2
            out += [x, argv[i - 1].partition("=")[0]]
            continue
        out.append("LAYOUT" if x.startswith("/") else x)
        i += 1
    return " ".join(out + ["with %d media" % n] * (n > 0))


def writes(argv):
    return "--commit" in argv or [os.path.basename(argv[0]), *argv[1:2]] == ["bko-mondo", "unpack"]


def calls(log, page, room=None):
    with open(log, encoding="utf-8", errors="surrogateescape") as f:
        did = [c[0] for c in commands(f.read()) if c[0] and writes(c[0])]
    with open(page, encoding="utf-8", errors="surrogateescape") as f:
        should = [bare(shlex.split(x)) for x in f.read().splitlines() if re.match(r"  bko-(mondo|holt) ", x) and writes(shlex.split(x))]
    if len(should) < 4:
        raise Stop("the page %s has %d steps that write" % (page, len(should)))
    erase_first = should[0].replace("--through mount", "--only partition")
    if [bare(x) for x in did] != [erase_first] + should:
        raise Stop("the page's calls are: %s; it called: %s" % ("; ".join([erase_first] + should), "; ".join(bare(x) for x in did)))
    # What it added, the same for each.
    options = {tuple(x for i, x in enumerate(c) if c[i - 1] in ("--map", "--only-disk", "--erase", "--fit")) for c in did if "--commit" in c}
    if len(options) != 1:
        raise Stop("not every load had the same options: %s" % sorted(options))
    fit = [c for c in did if "--commit" in c and "--fit" in c]
    if room is not None and bool(fit) != bool(room):
        raise Stop("the new room was to go to the entry with %r, and no load has --fit" % room if room else "the new room was to stay unused: %s" % shlex.join(fit[0]))
    bad = [c for c in did if ("--only" in c and after(c, "--only") == "partition" or "--through" in c) and "--expect-plan" not in c]
    if bad:
        raise Stop("a call without the plan's hash: %s" % bad[0])
    print("%d calls that wrote, as the page has them" % len(did))
    return 0


def main(argv):
    p = argparse.ArgumentParser(usage=__doc__)
    words = p.add_subparsers(dest="word", required=True)
    for w in "drive", "erase":
        q = words.add_parser(w)
        q.add_argument("socket")
        q.add_argument("--seconds", type=int, default=10800, help="how long nothing may be asked")
        if w == "drive":
            q.add_argument("--serial", required=True)
            q.add_argument("--new-room")
            q.add_argument("--command", default="/usr/local/bin/bko-stick-mondo")
    for w, names in (("watch", ("runs", "out")), ("calls", ("log", "page")), ("unwritten", ("table",))):
        q = words.add_parser(w)
        for n in names:
            q.add_argument(n)
        if w == "unwritten":
            q.add_argument("serials", nargs="+")
        if w == "calls":
            q.add_argument("--new-room")
    a = p.parse_args(argv)
    try:
        if a.word == "drive":
            return drive(a)
        if a.word == "erase":
            return erase(a)
        if a.word == "unwritten":
            return unwritten(a.table, a.serials)
        return watch(a.runs, a.out) if a.word == "watch" else calls(a.log, a.page, a.new_room)
    except (Stop, OSError) as e:
        print("guided: %s" % e)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
