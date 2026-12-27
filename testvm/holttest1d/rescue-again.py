#!/usr/bin/env python3
"""bko-rescue's "Try again" after a "Start again" that failed, with the real
bko-rescue and bko-holt (HoltTest1's HT_VARIANT=rescue, HT_RESCUE_UI=full).

testvm/holttest1d/rescue-again.sh runs it: in a copy of the tree of its own it
takes rescue-drive.py's place, under that name, with the original beside it as
rescue-drive-plain.py, so ht1.sh starts it as its driver, with that one's
arguments.  It is no input of any cell, and its runs write no ledger row.
HT_RESCUE_AGAIN names the variant:

  A  the first restore's bko-holt is killed (kill -9) in format, at its first
     `btrfs subvolume create`: the btrfs top level stays mounted at
     /run/bko-holt/btrfs/UUID.
  B  the same in boot, once the copy is complete.  No BIOS guest's boot stage
     mounts the top level (microos's does, and is UEFI, which the rescue
     variant refuses), so the stand-in mounts it there first, with that
     stage's own command.
  C  as B, and between the failed close and Try again a load by hand over ssh
     (`--only close --commit`, which fails as the program still sits there):
     Try again must ask for the disks again, and erase nothing until then.

The kill: no wrapper round bko-holt.  A stand-in for btrfs (A) or mount (B, C)
goes in the first directory of bko-rescue's own PATH, read from its /proc
environ: bko-rescue gives that PATH to the load it starts in a systemd unit,
and bko-holt runs its tools by name.  It kills the bko-holt that ran it, once,
and is gone before the next step, so all that is judged runs the plain tools.

Then, on the console: Shell from the Failure screen and the console started
anew (a new bko-rescue; a restart of the computer would lose the mount), the
same answers up to Resume, Start again, Review.  Before Restore is pressed a
process (sleep) is put in the leftover mount, over ssh, so close can't unmount
it.  At the Failure screen: Help's text and Power off's question are read, the
process is ended over ssh (never by bko-rescue's Shell, after which it rightly
asks again), and Try again is pressed.  Then on to Done.

What counts is bko-holt's own log, load.log: the `==== bko-holt load` lines
after the failed close must be close, partition with --erase, then --through
close ("right").  In C the Disks screen with its notice must have come first
("unasked": it didn't).  No partition is the old fault ("old_fault"): a
bko-rescue from before c526b518a goes on with the old restore.  In B its runs
say so (boot, close, and "restored").  In A it runs format, which bko-holt
refuses before it writes anything; a refused run has no line in load.log, so
there the Failure screen after Try again says so (at "Make filesystems",
remake_after_restore).  No run and no such screen is "none", the harness's.
DIR (--out) gets, beside rescue-drive.py's files: again.json (the verdict, the runs, the
texts), load-at-failure.log and load-at-end.log.  Exit 0: "right", and Done.

  rescue-again.py verdict new|old again.json HT1_EXIT   (the runner's line)

Python's stdlib only.
"""

import importlib.util
import json
import os
import re
import shlex
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.realpath(__file__))


def load_base():
    """rescue-drive.py: beside this file, or, where this file has its name, as
    rescue-drive-plain.py."""
    for n in ("rescue-drive-plain.py", "rescue-drive.py"):
        p = os.path.join(HERE, n)
        if os.path.exists(p):
            spec = importlib.util.spec_from_file_location("rescue_drive_base", p)
            mod = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(mod)
            return mod
    raise SystemExit("rescue-again: no rescue-drive.py beside " + HERE)


base = load_base()
Stop = base.Stop

STAGE = {"A": "format", "B": "boot", "C": "boot"}
# rescue/src/app/strings.rs: FAILURE_KEYS and HELP_KEYS (their heads), DISKS_TITLE,
# NO_NEXT_TITLE, POWER_OFF_TITLE, and the texts that came with c526b518a, as they read
# now: TODO_START_AGAIN, TODO_CONFIRM_AGAIN, POWER_OFF_NOT_ERASED (its middle), WIPE_UNSURE.
FAILURE = "h: help | r: report"
# (For wait_any, whose says() takes the bars out of the screen, not out of the phrase.)
FAILED = re.compile(re.escape(FAILURE))
HELP = "o: raw output"
DISKS = "Where each disk goes"
REVIEW = "Ready to restore"
NO_NEXT = "Nothing to try again"
POWER = "Turn the computer off?"
SAYS_START_AGAIN = "Try again starts again and erases the disks. This attempt has not erased the disks yet."
SAYS_CONFIRM = "Try again asks you to confirm the disks again."
SAYS_NOT_ERASED = "This attempt has not erased the disks yet."
NOTICE = "These disks may have changed since you confirmed them: confirm again."


# ---- bko-holt's log ----

HEADER = re.compile(r"^==== bko-holt load \S+ (\[.*\])$", re.M)
WORD = re.compile(r'"((?:[^"\\]|\\.)*)"')


def runs_of(text):
    """load.log's `==== bko-holt load VERSION [ARGS]` lines, each as "only STAGE",
    "through STAGE" or "whole", then " --erase" when a disk is named with it."""
    out = []
    for m in HEADER.finditer(text):
        words = WORD.findall(m.group(1))
        what = "whole"
        for flag in ("--only", "--through"):
            if flag in words[:-1]:
                what = "%s %s" % (flag[2:], words[words.index(flag) + 1])
        out.append(what + (" --erase" if "--erase" in words else ""))
    return out


# What the Stops after Try again begin with; the screen follows.
NOT_DONE = "the restore didn't end in Done: "
NOT_ON = "Try again didn't go on with a restore: "
NOT_ASKED = "Try again after a load by hand didn't ask for the disks: "
RAN_FIRST = "something ran, or the disks changed, before they were confirmed again: "


def format_refused(stopped):
    """Whether STOPPED, again.json's, has the Failure screen after Try again that says that
    bko-holt refused the format stage because a restore may be on the disks."""
    s = stopped or ""
    return (s.startswith((NOT_DONE, NOT_ON)) and 'the restore stopped at "Make filesystems"' in s
            and "(remake_after_restore)" in s)


def judge(after, stopped=None):
    """(verdict, why) for AFTER, the runs in load.log since Try again was pressed, and STOPPED,
    why the driver stopped, if it did."""
    said = ", ".join(after) or "none"
    if not after:
        if format_refused(stopped):
            return "old_fault", ("Try again went on with the old restore's format stage, which bko-holt refused before it wrote "
                                 "anything (remake_after_restore); no partition stage")
        return "none", "no run of bko-holt load since Try again"
    names = [r.replace(" --erase", "") for r in after]
    if names == ["only close", "only partition", "through close"]:
        if after[1].endswith(" --erase"):
            return "right", "Try again repeated Review's runs: " + said
        return "other", "partition ran without --erase: " + said
    if "only partition" not in names and not any(n == "whole" or n.startswith("through ") for n in names):
        return "old_fault", "Try again went on with the old restore, with no partition stage: " + said
    return "other", "not Review's runs: " + said


def judged(doc):
    """(verdict, why) for DOC, again.json's, from what it records."""
    runs, again, stopped = doc.get("runs"), doc.get("at", {}).get("again"), doc.get("stopped")
    if not runs or again is None:       # load.log wasn't read, or Try again never pressed
        return doc["verdict"], doc["why"]
    verdict, why = judge(runs[again:], stopped)
    if doc.get("variant") == "C" and verdict != "old_fault":
        # (The driver reads the Disks screen between Try again and the confirmation, and stops
        # if load.log has grown by then: with no Stop, "disks" came before the next erase.)
        if (stopped or "").startswith((NOT_ASKED, RAN_FIRST)):
            return "unasked", "the disks weren't asked for again before anything ran (%s)" % why
        if verdict == "right" and not doc["texts"].get("disks", {}).get("as_new"):
            return "unasked", "no Disks screen with its notice after Try again (%s)" % why
    return verdict, why


def line_of(tree, doc, rc):
    """The runner's line for TREE (new, old), DOC (again.json's, or None) and ht1.sh's exit
    status RC: (whether it is what that tree must give, the text)."""
    if not doc:
        return False, "HARNESS: no again.json (ht1.sh stopped before or in the driver)"
    v, why = doc["verdict"], doc["why"]
    # (A Stop's text can have a whole screen in it; again.json has it all.)
    stopped = " ".join((doc.get("stopped") or "").split())
    stopped = stopped[:300] + ("..." if stopped[300:] else "")
    if v == "none":
        return False, "HARNESS: %s" % (stopped or why)
    if tree == "old":
        if v == "old_fault":
            return True, "THE OLD FAULT, as expected of this bko-rescue: " + why
        return False, "UNEXPECTED of the old bko-rescue (%s): %s" % (v, why)
    if v != "right":
        return False, "FAIL (%s): %s" % (v, why)
    bad = [k for k, x in sorted(doc["texts"].items()) if not x["as_new"]]
    if stopped:
        return False, "FAIL: %s; but then: %s" % (why, stopped)
    if bad:
        return False, "FAIL: %s; but the text of %s isn't the new one (again.json)" % (why, ", ".join(bad))
    if rc != 0:
        return False, "FAIL: %s; but ht1.sh's exit is %d (its FAIL lines)" % (why, rc)
    return True, "PASS: " + why


# ---- the rescue system, over ssh ----

# The stand-ins' state: what is to be killed (todo), and what was (killed).
STATE = "/run/bko-tra"
# Where bko-holt mounts the top levels (its RUN_DIR/btrfs/UUID).
TOPS = "/run/bko-holt/btrfs"
MARK = "BKO-TRA stand-in"

STAND_IN = r"""#!/bin/sh
# @MARK@ (testvm/holttest1d/rescue-again.py) for @REAL@
d=@STATE@ top=@TOPS@
die() {  # STAGE: kill the bko-holt load that ran this, once
    p=$PPID n=0
    while :; do
        case $(readlink "/proc/$p/exe") in */bko-holt) break ;; esac
        p=$(sed -n 's/^PPid:[[:space:]]*//p' "/proc/$p/status" 2>/dev/null); n=$((n + 1))
        case $p in '' | 0 | 1) return ;; esac
        [ $n -lt 5 ] || return
    done
    mv "$d/todo" "$d/doing" 2>/dev/null || return
    echo "$1 $p" > "$d/killed.new"; mv "$d/killed.new" "$d/killed"
    kill -9 "$p"
    exit 137
}
if [ -e "$d/todo" ]; then
@WHEN@
fi
exec @REAL@ "$@"
"""

WHEN = {
    "format": ("btrfs", r"""    case "$1 $2 $3" in "subvolume create $top/"*) die format ;; esac"""),
    "boot": ("mount", r"""    case " $* " in *" --rbind "*" /mnt/bko-target/dev "*)
        u=$(findmnt -nro UUID --mountpoint /mnt/bko-target | tail -n 1)
        s=$(findmnt -nro SOURCE --mountpoint /mnt/bko-target | tail -n 1); s=${s%%\[*}
        if [ -n "$u" ] && [ -n "$s" ] && mkdir -p "$top/$u" && @REAL@ -t btrfs -o subvolid=5,noatime "$s" "$top/$u"; then
            die boot
        else
            echo "no top level mounted: UUID '$u', source '$s'" > "$d/error"
        fi ;;
    esac"""),
}

# bko-rescue's PATH: the one on the serial line's.  Then the stand-in in its first directory.
PLANT = r"""set -u
tool=$1 path=
for p in /proc/[0-9]*; do
    [ "$(readlink "$p/exe" 2>/dev/null)" = "$2" ] && [ "$(readlink "$p/fd/0" 2>/dev/null)" = "$3" ] || continue
    path=$(tr '\000' '\n' < "$p/environ" | sed -n 's/^PATH=//p')
done
[ -n "$path" ] || { echo "no bko-rescue with a PATH on $3"; exit 1; }
real=$(PATH=$path command -v "$tool") || { echo "no $tool on bko-rescue's PATH ($path)"; exit 1; }
first=${path%%:*}
case $first in /*) ;; *) echo "bko-rescue's PATH begins with no directory ($path)"; exit 1 ;; esac
[ "$real" != "$first/$tool" ] || { echo "$real is in the first directory of bko-rescue's PATH: no place before it"; exit 1; }
rm -rf @STATE@ && mkdir -m 700 @STATE@ && mkdir -p "$first" || exit 1
sed "s|@@REAL@@|$real|g" > "$first/$tool.new" <<'STANDIN'
@STANDIN@STANDIN
chmod 755 "$first/$tool.new" && : > @STATE@/todo && mv "$first/$tool.new" "$first/$tool" || exit 1
[ "$(PATH=$path command -v "$tool")" = "$first/$tool" ] || { echo "$first/$tool isn't found first"; exit 1; }
echo "$first/$tool"
"""

UNPLANT = r"""[ ! -e "$1" ] || { grep -q '@MARK@' "$1" && rm -f "$1"; } || { echo "$1 isn't the stand-in"; exit 1; }
[ ! -e @STATE@/error ] || { cat @STATE@/error; exit 1; }
[ -e @STATE@/killed ] || { echo "the stand-in killed nothing"; exit 1; }
read -r stage p < @STATE@/killed
[ "$(readlink "/proc/$p/exe" 2>/dev/null)" = '' ] || { echo "bko-holt (pid $p) still runs"; exit 1; }
echo "$stage $p"
"""

# The leftover top level: one, or none is said.
TOP = r"""awk '$5 ~ "^@TOPS@/[^/]*$" { print $5 }' /proc/self/mountinfo"""

# (By its working directory alone: the path is in no command line that stays, and close would
# refuse for that too.)
HOLD = r"""cd "$1" || exit 1
setsid sleep 100000 </dev/null >/dev/null 2>&1 &
echo $!
"""

HELD = r"""readlink "/proc/$1/cwd" """

RELEASE = r"""[ "$(readlink "/proc/$1/cwd")" = "$2" ] || { echo "pid $1 isn't the process put in $2"; exit 1; }
kill "$1"; n=0
while [ -e "/proc/$1" ]; do n=$((n + 1)); [ $n -lt 50 ] || { echo "pid $1 is still there"; exit 1; }; sleep 0.2; done
"""

DISK_FACTS = r"""for t; do echo "== $t"; sfdisk -d "/dev/$t"; blkid "/dev/$t"*; done; """ + TOP


def filled(text):
    for k, v in dict(STATE=STATE, MARK=MARK, TOPS=TOPS).items():
        text = text.replace("@%s@" % k, v)
    return text


def plant_script(stage):
    """(the tool stood in for, the script that puts its stand-in in place)."""
    tool, when = WHEN[stage]
    body = STAND_IN.replace("@WHEN@", when).replace("@REAL@", "@@REAL@@")
    return tool, filled(PLANT.replace("@STANDIN@", body))


class Box:
    """The rescue system, over the run's ssh: ht1.sh's key and port."""

    HOLT = "/usr/local/bin/bko-holt"

    def __init__(self, out):
        self.key = os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(out))), "img-key")
        self.port = os.environ.get("SSH_PORT") or os.environ.get("HT_PORT") or "2690"

    def command(self, args):
        return ["ssh", "-q", "-i", self.key, "-p", self.port, "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no",
                "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=30", "-o", "ServerAliveInterval=15",
                "root@127.0.0.1", "sh -s -- " + " ".join(shlex.quote(a) for a in args)]

    def sh(self, script, *args, secs=120):
        """(exit status, standard output and error) of SCRIPT, given on standard input."""
        try:
            r = subprocess.run(self.command(args), input=script.encode(), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=secs)
        except (OSError, subprocess.TimeoutExpired) as e:
            raise Stop("harness: ssh to the rescue system: %s" % type(e).__name__)
        return r.returncode, r.stdout.decode(errors="replace").strip()

    def must(self, what, script, *args, **more):
        rc, out = self.sh(script, *args, **more)
        if rc != 0:
            raise Stop("harness: %s: exit %d: %s" % (what, rc, out[-600:]))
        return out

    def plant(self, stage, rescue_bin):
        tool, script = plant_script(stage)
        return self.must("the stand-in for " + tool, script, tool, rescue_bin, "/dev/ttyS0")

    def unplant(self, at):
        return self.must("the kill", filled(UNPLANT), at)

    def top(self):
        got = self.must("the mounts", filled(TOP)).split()
        if len(got) != 1:
            raise Stop("harness: %d btrfs top levels left mounted, not one: %s" % (len(got), got))
        return got[0]

    def hold(self, top):
        pid = self.must("the process in the leftover mount", HOLD, top)
        if not pid.isdigit() or self.held(pid) != top:
            raise Stop("harness: no process in %s (%s)" % (top, pid))
        return pid

    def held(self, pid):
        return self.sh(HELD, pid)[1]

    def release(self, pid, top):
        self.must("ending the process in the leftover mount", RELEASE, pid, top)

    def log(self):
        return self.must("load.log", "cat /run/bko-holt/log/load.log")

    def disks(self, targets):
        return self.must("the disks", filled(DISK_FACTS), *targets)

    def by_hand(self, pairs):
        """The load by hand: the simplest that writes load.log's line.  Text mode needs no plan's
        hash, and close neither a repository nor a key.  The program still in the leftover
        mount makes it fail at the first unmount, so it changes nothing."""
        maps = [x for p in pairs for x in ("--map", "%s=%s" % tuple(p))]
        return self.sh('exec "$@"', self.HOLT, "load", "/mnt/share/layout.json", *maps, "--only", "close", "--commit", secs=300)


# ---- the console ----

class Again(base.Flow):
    """The scenario, in the place of rescue-drive.py's one restore."""

    def __init__(self, d, a, log, box=None, variant=None):
        super().__init__(d, a, log)
        self.variant = variant or os.environ.get("HT_RESCUE_AGAIN", "")
        if self.variant not in STAGE:
            raise Stop("harness: HT_RESCUE_AGAIN: A, B or C, not %r" % self.variant)
        self.box = box or Box(a.out)
        self.top = self.pid = None
        # Runs in load.log: before Start again's, at the Failure screen, when Try again is pressed.
        self.n = {"killed": None, "failed": None, "again": None}
        self.doc = {"variant": self.variant, "verdict": "none", "why": "", "stopped": None, "done": False,
                    "runs": [], "at": self.n, "texts": {}}

    def full(self):
        try:
            self.scenario()
            self.doc["done"] = True
        except (Stop, base.drive.Failed, base.screen.Fault) as e:
            self.doc["stopped"] = "%s" % e
            self.log("again: stopped: %s; the screen then:\n%s" % (e, self.d.screen.text()))
            self.conclude()
            raise Stop("Try again: %s (%s); stopped: %s" % (self.doc["verdict"], self.doc["why"], e))
        self.conclude()
        if self.doc["verdict"] != "right":
            raise Stop("Try again: %s: %s" % (self.doc["verdict"], self.doc["why"]))

    def plain(self):
        raise Stop("harness: rescue-again.py drives the full screen only (HT_RESCUE_UI=full)")

    def keep(self, name, text):
        with open(os.path.join(self.a.out, name), "w", encoding="utf-8") as f:
            f.write(text + "\n")

    def conclude(self):
        """again.json, from load.log as it is now."""
        doc = self.doc
        try:
            text = self.box.log()
            self.keep("load-at-end.log", text)
            doc["runs"] = runs_of(text)
        except Stop as e:
            doc["why"] = "%s" % e
        else:
            if self.n["again"] is None:
                doc["why"] = "Try again was never pressed"
            else:
                doc["verdict"], doc["why"] = judged(doc)
        self.keep("again.json", json.dumps(doc, indent=1))
        self.log("again: %s: %s" % (doc["verdict"], doc["why"]))
        for i, r in enumerate(doc["runs"], 1):
            marks = [k for k, n in self.n.items() if n == i - 1]
            self.log("again: run %d: %s%s" % (i, r, "   <- the first since: " + ", ".join(marks) if marks else ""))

    # ---- the parts ----

    def to_disks(self):
        """Machine, the password, the newest backup: rescue-drive.py's full() to Disks."""
        d = self.d
        d.wait("Which machine is this?", secs=120)
        self.step("machine")
        host = re.compile(r"\(.\) %s\b" % re.escape(self.host))
        self.focus_to(lambda f: bool(host.match(f[0])), what="the machine %s" % self.host)
        d.keys("Enter")
        self.password_full("", "")
        i = base.wait_any(d, ["Which backup?", "Tries so far", "Problem:"], 600)
        if i != 0:
            raise Stop("the password wasn't taken: %s" % d.screen.text())
        base.wait_any(d, [base.FULL_NEWEST], 30)
        self.step("snapshot")
        d.keys("Enter")
        i = base.wait_any(d, [DISKS, "Problem:"], 900)
        if i != 0:
            raise Stop("no Disks screen: %s" % d.screen.text())

    def to_review(self, resume):
        """Disks to Review.  RESUME: Start again is to be chosen at Resume, which must come."""
        d, chosen = self.d, False
        self.disks_full()
        while True:
            i = base.wait_any(d, [re.compile(r"Passphrase \d+ of \d+"), REVIEW, "Problem:", FAILED, base.RESUME_TITLE], 600)
            d.quiet(0.5, 5)
            if i == 0:
                if not self.passphrase:
                    raise Stop("a Passphrase screen, and no --passphrase-file")
                title = re.search(r"Passphrase \d+ of \d+", d.screen.text()).group(0)
                fields = 2 if "Type it again:" in d.screen.text() else 1
                self.step("passphrase (%d fields)" % fields)
                for _ in range(fields):
                    d.type(self.passphrase)
                    d.keys("Enter")
                end = time.time() + 120
                # (Resume's, then Start again's, have one title: the fields tell.)
                while title in d.screen.text() and fields == (2 if "Type it again:" in d.screen.text() else 1):
                    if time.time() > end:
                        raise Stop("the passphrase wasn't taken: %s" % d.screen.text())
                    d.pump(0.1)
            elif i == 4 and resume and not chosen:
                self.step("resume")
                self.focus_to(lambda f: f[0].strip("<> ") == "Start again", keys=("Tab",), most=8, what="Start again")
                d.keys("Enter")
                d.gone(base.RESUME_TITLE, secs=120)
                chosen = True
            elif i == 1:
                break
            else:
                raise Stop("%s before Review: %s" % ("a Resume offer not expected" if i == 4 else "a problem", d.screen.text()))
        if resume and not chosen:
            raise Stop("no Resume offer (%s) before Review" % base.RESUME_TITLE)
        d.quiet(0.5, 5)
        if "ERASED" not in d.screen.text():
            raise Stop("Review doesn't say that the disks are erased: %s" % d.screen.text())

    def text_of(self):
        """The box's whole text, white space and lines aside: read down where it scrolls."""
        seen = []
        for _ in range(60):
            t = self.shown()
            if seen and t == seen[-1]:
                break
            seen.append(t)
            self.d.keys("Down")
        return seen

    def shown(self):
        t = "".join(" " if c in base.screen.BOX or c == "|" else c for c in self.d.screen.text())
        return " ".join(t.split())

    def note(self, name, new, scrolls=False):
        """The text shown now (all of it, where it SCROLLS), in again.json as NAME: NEW is what
        the fixed bko-rescue says."""
        got = self.text_of() if scrolls else [self.shown()]
        self.step(name)
        self.doc["texts"][name] = {"as_new": any(new in t for t in got), "text": got}

    def help(self, name, new):
        d = self.d
        d.keys("h")
        d.wait(HELP, secs=60)
        d.quiet(0.5, 5)
        self.note(name, new, scrolls=True)
        d.keys("Esc")
        d.wait(FAILURE, secs=60)
        d.quiet(0.5, 5)

    def power_off_words(self):
        """Power off's question, read and left with Esc (Back, which has its focus)."""
        d = self.d
        self.focus_to(lambda f: f[0].strip("<> ") == "Power off", keys=("Tab",), most=8, what="Power off")
        d.keys("Enter")
        d.wait(POWER, secs=60)
        d.quiet(0.5, 5)
        self.note("power off", SAYS_NOT_ERASED)
        d.keys("Esc")
        d.gone(POWER, secs=60)
        d.wait(FAILURE, secs=60)
        d.quiet(0.5, 5)

    def new_rescue(self):
        """A new bko-rescue on this console: Shell at the Failure screen, and from there the
        getty started again, as rescue-drive.py begins."""
        d = self.d
        self.secrets_kept()
        d.send(b"s", settle=False)
        # (The same line, read raw again until the new bko-rescue's first screen.)
        d.__init__(d.t, rate=d.rate)
        base.to_first_screen(d, self.a, self.log)

    def failed(self, *others, secs=None):
        """Until the Failure screen, with its Try again (True), or one of OTHERS (False).  Any
        other problem's screen has other keys, and stops here."""
        d = self.d
        i = base.wait_any(d, [FAILED, "Problem:"] + list(others), secs or self.a.timeout)
        d.quiet(0.5, 5)
        if i > 1:
            return False
        try:
            d.wait(FAILURE, secs=30)
        except base.drive.Failed:
            raise Stop("a problem without the Failure screen's keys: %s" % d.screen.text())
        return True

    def to_done(self):
        """Done, drawn whole, as restore_wait_full has it; without its wait for Restoring first,
        which a short run (the old fault's) is through before it is looked for."""
        d = self.d
        failed = self.failed("%s is restored" % self.host, base.RESTART_TITLE)
        self.step("end")
        if failed or not base.says(d, "%s is restored" % self.host):
            raise Stop(NOT_DONE + d.screen.text())
        d.wait("Tab: buttons | Enter: press", secs=60)
        d.quiet(0.5, 5)
        if "Cancel" in d.screen.text() or "< Restart >" not in d.screen.text():
            raise Stop("Done: the box still shows Restoring's Cancel, or no Restart: %s" % d.screen.text())
        base.not_all(d.screen.text())
        self.step("done screen")

    def runs(self, keep=None):
        text = self.box.log()
        if keep:
            self.keep(keep, text)
        return runs_of(text)

    # ---- the whole ----

    def scenario(self):
        box, stage = self.box, STAGE[self.variant]
        at = box.plant(stage, self.a.rescue_bin)
        self.log("again: the stand-in is %s; it kills bko-holt in %s" % (at, stage))
        self.to_disks()
        self.to_review(False)
        self.review_full()
        failed = self.failed("%s is restored" % self.host, base.RESTART_TITLE)
        self.step("the first restore's end")
        if not failed:
            raise Stop("harness: the first restore wasn't killed: %s" % self.d.screen.text())
        killed = box.unplant(at)
        self.top = box.top()
        self.log("again: killed (stage, pid): %s; left mounted: %s" % (killed, self.top))
        self.n["killed"] = len(self.runs())

        self.new_rescue()
        self.to_disks()
        self.to_review(True)
        # As late as it can be put there: with Review on the screen.
        self.pid = box.hold(self.top)
        self.log("again: pid %s sits in %s" % (self.pid, self.top))
        self.review_full()
        failed = self.failed("%s is restored" % self.host, base.RESTART_TITLE)
        self.step("the failed close")
        if box.held(self.pid) != self.top:
            raise Stop("harness: the process put in %s is gone" % self.top)
        runs = self.runs("load-at-failure.log")
        self.n["failed"] = len(runs)
        since = [r.replace(" --erase", "") for r in runs[self.n["killed"]:]]
        if not failed or since != ["only close"]:
            raise Stop("harness: Start again didn't stop at close (its runs: %s): %s" % (", ".join(since) or "none", self.d.screen.text()))
        self.help("help", SAYS_START_AGAIN)
        self.power_off_words()

        before = None
        if self.variant == "C":
            rc, out = box.by_hand(self.map)
            self.log("again: by hand, --only close --commit: exit %d: %s" % (rc, out[-600:]))
            runs = self.runs()
            if rc == 0 or runs[self.n["failed"]:] != ["only close"]:
                raise Stop("harness: the load by hand: exit %d, load.log's runs since: %s: %s" % (rc, runs[self.n["failed"]:], out[-600:]))
            self.help("help after a load by hand", SAYS_CONFIRM)
            before = box.disks([t for _, t in self.map])
        box.release(self.pid, self.top)
        self.n["again"] = len(self.runs())
        self.focus_to(lambda f: f[0].strip("<> ") == "Try again", keys=("Tab",), most=8, what="Try again")
        self.step("try again")
        self.d.keys("Enter")
        self.d.gone(FAILURE, secs=300)
        i = base.wait_any(self.d, ["Restoring %s" % self.host, "%s is restored" % self.host, DISKS, FAILED, NO_NEXT, "Problem:"], 900)
        self.d.quiet(0.5, 5)
        self.step("after try again")
        if self.variant == "C":
            if i != 2:
                raise Stop(NOT_ASKED + self.d.screen.text())
            self.note("disks", NOTICE)
            now, runs = box.disks([t for _, t in self.map]), self.runs()
            if len(runs) != self.n["again"] or now != before:
                self.keep("disks-before.txt", before)
                self.keep("disks-after.txt", now)
                raise Stop("%s%s" % (RAN_FIRST, runs[self.n["again"]:]))
            self.to_review(True)
            self.review_full()
        elif i not in (0, 1):
            raise Stop(NOT_ON + self.d.screen.text())
        self.to_done()


def main():
    if sys.argv[1:2] == ["verdict"]:
        tree, path, rc = sys.argv[2:5]
        try:
            with open(path, encoding="utf-8") as f:
                doc = json.load(f)
            # From what is recorded, by today's rules.
            doc["verdict"], doc["why"] = judged(doc)
        except (OSError, ValueError):
            doc = None
        ok, text = line_of(tree, doc, int(rc))
        print(text)
        for i, r in enumerate((doc or {}).get("runs", [])):
            marks = {"killed": "Start again", "failed": "after the failed close", "again": "Try again"}
            got = [marks[k] for k, n in doc["at"].items() if n == i]
            print("   %d. %s%s" % (i + 1, r, "   <- %s" % ", ".join(got) if got else ""))
        return 0 if ok else 1
    base.Flow = Again
    return base.main()


if __name__ == "__main__":
    sys.exit(main())
