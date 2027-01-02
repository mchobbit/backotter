#!/usr/bin/env python3
"""Drive bko-rescue on a rescue image's serial console through a whole restore
(HoltTest1's HT_VARIANT=rescue: docs/design/rescue-tui.md, RT14).

Usage: rescue-drive.py --socket PATH --ui plain|full --hostname NAME
                       --password-file FILE [--passphrase-file FILE]
                       --map SRC=TGT[,SRC=TGT...] --out DIR
                       [--restart COMMAND] [--rescue-bin PATH] [--timeout SECS]
                       [--target-size TGT=BYTES[,...]] [--backup-disk NAME]
                       [--resume] [--login-file FILE [--login-wrong]]

PATH is img-boot.py's IMG_BOOT_RELAY socket: the console, which img-boot.py
left at the root shell it started sshd from.  From that shell, with
--restart, COMMAND is typed (Linux: the serial getty restarted; illumos: the
serial console's SMF instance; so the console that RT13's launcher is starts
anew, as at boot); without it, the
shell is one under bko-rescue (BSD: the launcher already ran bko-rescue, and
img-boot.py took its first screen on to the menu's shell), so `exit` and
Enter at the menu go back to bko-rescue.  At bko-rescue's first screen (its
key line, as boot-test.py's MENU knows it) its own shell (s) runs `bko-rescue
--profile` and `--version` (bko-rescue at --rescue-bin's path) there, on that line and with that TERM, and exits:
from the redraw after it, every byte goes through testvm/rescue/screen.py's
interpreter held to that profile (plain mode: no escape at all).

--ui full answers each screen with the keys a person would press (the focus
read off the screen: the machine named NAME, the password, the newest
backup, each old disk onto its target as --map says (the old disk whose row
names SRC; by position only where rows show models: by_row; a target by its
--target-size where no chooser row names it, only for a target given one,
ht1-bsd.sh's illumos: by_size), the passphrase from
--passphrase-file twice on each Passphrase screen, each disk's size and name
as its row asks, Restore); --ui plain presses P on the first screen and
answers plain mode's numbered questions.  It waits for "NAME is restored",
or stops at a failure screen, a fault of the interpreter, or the timeout
(--timeout, 3600 s for the restore).  Nothing it types is a secret on the
screen: the password, the passphrase and the login's are checked never to be sent back.

--backup-disk NAME: the disk holding the backup (the repository's mount), which
bko-rescue must say is not offered ("holds the backup being restored") and
never offer in a chooser.  A restore that stops after partitioning for a
restart (Restart to go on: Haiku, which sees new partitions only at boot) is
answered as a person would, Restart pressed, and the exit is 3; then, after
the restart, --resume drives the same flow to Resume's Go on (the Resume
offer is required then, a second restart a failure) and on to Done.

--login-file FILE: the repository is on a REST server that wants a login, whose
password FILE holds: the "Log in to HOST" screen is required, before the
backup password's.  With --login-wrong a wrong one is typed first, and the
problem it ends in must offer Log in again, which is pressed.

DIR gets transcript.txt (the plain text, or the screens it passed through,
one after each step), profile.txt, version.txt and result.json ({ok, why,
ui, steps, version, profile, restart}).  Exit 0 when bko-rescue says NAME is
restored; 3 when Restart to go on came and Restart was pressed (restart
true); 1 otherwise, with the reason on standard error.  Python's stdlib
only; drive.py and screen.py come from testvm/rescue beside this copy.
"""

import argparse
import json
import os
import re
import socket
import sys
import time

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "rescue"))
import drive   # noqa: E402
import screen  # noqa: E402

PROMPT = re.compile(rb"[$#] $")
OLD_MENU = re.compile(rb"Choose \[1-[456]\]: ")
# boot-test.py's RESCUE_FIRST: bko-rescue's first screen, by its key line.
RESCUE_FIRST = re.compile(rb"([^\x1b\r\n]*)\| s: shell \|(?:[^\x1b\r\n]*\|)? L: lines \| C: colour \| P: plain")
MARK = "BKO-RT14-%d"


class Stop(Exception):
    """The flow can't go on: why."""


class Restarted(Exception):
    """Restart to go on came, and its Restart was pressed: the machine restarts."""


# rescue/src/app/strings.rs RESTART_TITLE and RESUME_TITLE.
RESTART_TITLE = "Restart to go on"
RESUME_TITLE = "A restore was started here before"
BACKUP_REFUSED = "holds the backup being restored"


def backup_refused(text, name):
    """Whether TEXT's Not offered lines say the disk NAME holds the backup."""
    return any(re.match(r"%s\b[^;]*: %s" % (re.escape(name), BACKUP_REFUSED), x)
               for x in not_offered(text).split("; "))


def offers(text, name, plain):
    """Whether a chooser's TEXT has a row that offers the disk NAME."""
    rx = r"(\d+)\) %s[,: ]" % re.escape(name) if plain else r"\(.\) %s\b" % re.escape(name)
    return re.search(rx, text) is not None


class Line:
    """The relay socket, as drive.py's Pty: read(secs), and master to write to."""

    def __init__(self, path, wait=60):
        end = time.time() + wait
        while True:
            try:
                self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.s.connect(path)
                break
            except OSError:
                self.s.close()
                if time.time() > end:
                    raise Stop("no console at %s in %d s" % (path, wait))
                time.sleep(1)
        self.master = self.s.fileno()

    def read(self, secs):
        import select
        r, _, _ = select.select([self.s], [], [], max(secs, 0))
        if not r:
            return b""
        try:
            b = self.s.recv(65536)
        except OSError:
            return None
        return b or None

    def close(self):
        try:
            self.s.close()
        except OSError:
            pass


class Serial(drive.Drive):
    """drive.Drive on the serial line: raw bytes (and regular expressions on
    them) until begin(), then screen.py's interpreter, or plain mode's text."""

    def __init__(self, line, timeout=30, rate=None):
        self.t = line
        self.timeout = timeout
        self.rate = rate          # bytes a second, or None: each write at once
        self.raw = b""
        self.out = b""
        self.text = b""
        self.started = False      # the interpreter is fed
        self.waiting_esc = False  # begin() asked: from the next escape on
        self.plain = False
        self.to_plain_pending = False
        self.hung_up = False
        self.esc_s = 0.1
        self.rules = screen.Rules()
        self.screen = screen.Screen(24, 80, self.rules)
        self.plain_check = drive.PlainCheck(self.rules)

    def send(self, b, settle=True):
        """drive.Drive's, paced at RATE where the console drops faster input (DragonFly's
        sio: boot-test.py's TYPING_RATE): 16 bytes, then their time."""
        if not self.rate:
            return super().send(b, settle)
        for i in range(0, len(b), 16):
            os.write(self.t.master, b[i:i + 16])
            time.sleep(len(b[i:i + 16]) / self.rate)
        if settle:
            self.quiet()

    def take(self, data):
        if not self.started:
            self.out += data
            if self.waiting_esc:
                i = data.find(b"\x1b")
                if i < 0:
                    self.raw += data
                    return
                self.raw += data[:i]
                self.started, self.waiting_esc = True, False
                data = data[i:]
                self.out = self.out[:len(self.out) - len(data)]
                return drive.Drive.take(self, data)
            self.raw += data
            return
        return drive.Drive.take(self, data)

    def begin(self, prof):
        """From the next escape on, the screen as PROF (bko-rescue --profile's lines) says."""
        rows, cols = 24, 80
        m = re.match(r"(\d+)x(\d+)", prof.get("size", ""))
        if m:
            cols, rows = int(m.group(1)), int(m.group(2))
        self.rules = drive.rules_from(prof)
        self.esc_s = int(prof.get("esc", "100ms").rstrip("ms") or 100) / 1000
        self.screen = screen.Screen(rows, cols, self.rules)
        self.plain_check = drive.PlainCheck(self.rules)
        self.waiting_esc = True

    def expect_raw(self, *pats, secs=60, nudge=None, since=None):
        """Until one of PATS matches the raw bytes after SINCE (None: all of them): its match."""
        end, last = time.time() + secs, time.time()
        start = len(self.raw) if since is None else since
        while True:
            for p in pats:
                m = p.search(self.raw, start)
                if m:
                    return m
            if time.time() > end or self.hung_up:
                raise Stop("waited %d s for %s; the console's last bytes: %r" % (secs, [p.pattern for p in pats], self.raw[-300:]))
            if nudge and time.time() - last > 5:
                self.send(nudge.encode(), settle=False)
                last = time.time()
            self.pump(0.1)

    def raw_mark(self):
        return len(self.raw)

    def line(self, s):
        self.send(s.encode() + b"\r", settle=False)
        time.sleep(0.1)


def says(d, phrase):
    """The phrase on the screen, or in plain mode's text, white space and box lines aside."""
    t = d.dump() if d.plain else "".join(" " if c in screen.BOX or c == "|" else c for c in d.screen.text())
    flat = lambda x: " ".join(x.split())
    return flat(phrase) in flat(t)


# The chooser with nothing to offer (rescue/src/app/strings.rs NO_CANDIDATES), and why each
# disk isn't offered, for the Stop's why.
NO_CANDIDATES = "No disk of this computer can take it."


def not_offered(text):
    """The "Not offered: DISK, SIZE: WHY" lines of TEXT, joined (a full screen's box borders
    and a plain line's wrap undone)."""
    flat = " ".join(x.strip(" |") for x in text.replace("\r", "").split("\n"))
    got = re.findall(r"Not offered:\s+(.*?)(?=Not offered:|Press Enter|<|$)", flat)
    return "; ".join(" ".join(g.split()) for g in got) or "(no Not offered lines)"


# An old disk's row (rescue/src/app/strings.rs old_disk): "Old disk N: NAME, SIZE, ROLE", NAME
# the disk's model when it has one, else its kernel name (disks.rs disk_name): NAME is read
# to its first comma (a kernel name has none; a model with one just names no SRC).
OLD_DISK = re.compile(r"Old disk (\d+): ([^,\n|\u2502]+),")


def by_row(text, pairs):
    """[(k, src, tgt)]: each --map pair SRC=TGT with the old disk k whose row in TEXT names its
    SRC (the kernel name, which a disk with no model shows; or /dev/SRC).  A pair no row names
    goes to the first row that names no SRC (a model's), in bko-rescue's order: by position,
    as before, where the screen can't tell.  Stop when TEXT's rows aren't one for each pair
    (a source disk the map leaves out: the positions would be no guide), or when two rows name
    one SRC."""
    rows = {}
    for m in OLD_DISK.finditer(text):
        rows.setdefault(int(m.group(1)), m.group(2).strip())
    ks = sorted(rows)
    if ks != list(range(1, len(pairs) + 1)):
        raise Stop("Disks: old disk rows %s, and the map has %d pairs (%s)" % (ks, len(pairs), ",".join("=".join(p) for p in pairs)))
    names = lambda src: (src, "/dev/" + src)
    named = {}
    for k in ks:
        hit = [p for p in pairs if rows[k] in names(p[0])]
        if hit:
            if hit[0] in named.values():
                raise Stop("Disks: two old disks named %s (%s)" % (hit[0][0], rows))
            named[k] = hit[0]
    left = [p for p in pairs if p not in named.values()]
    out = []
    for k in ks:
        if k not in named:
            named[k] = left.pop(0)
        out.append((k,) + tuple(named[k]))
    return out


def gb(n):
    """A size as bko-rescue shows it (app/plan.rs gb, demo.rs size): decimal, three figures."""
    if n < 1_000_000_000:
        mb = n / 1e6
        return "%.0f MB" % mb if mb >= 100 else "%.1f MB" % mb if mb >= 10 else "%.2f MB" % mb
    v, unit = n / 1e9, "GB"
    if v >= 1000:
        v, unit = v / 1000, "TB"
    return "%.0f %s" % (v, unit) if v >= 100 else "%.1f %s" % (v, unit) if v >= 10 else "%.2f %s" % (v, unit)


def by_size(rows, tgt, sizes):
    """The one row of ROWS [(key, label, size text)] whose size is TGT's (--target-size), for a
    chooser whose rows name no disk (illumos: every virtio disk a "Virtio Block Device", no
    serial, rt15e): a person picks it by its size there.  Stop when TGT has no size or when no
    row, or more than one, has it."""
    if tgt not in sizes:
        raise Stop("no row names the disk %s, and it has no --target-size: %s" % (tgt, rows))
    want = gb(sizes[tgt])
    hit = [r for r in rows if r[2] == want]
    if len(hit) != 1:
        raise Stop("no row names the disk %s, and %d rows are its size, %s: %s" % (tgt, len(hit), want, rows))
    return hit[0]


def full_rows(text):
    """A full-screen chooser's rows in TEXT, "(.) LABEL  SIZE": [(row, label, size text)]."""
    return [(m.group(0), m.group(1), m.group(2))
            for m in re.finditer(r"\(.\) (\S.*?)\s+([0-9.]+ [MGT]B)\b", text)]


def full_pick(text, tgt, sizes):
    """The full-screen chooser in TEXT (drawn whole) answered for the target TGT: (the focused
    row's pattern to move to, what it is, a note or None).  The row that names TGT; else, only
    where TGT has a --target-size (illumos, whose rows name no disk), the one row of its size
    (by_size).  Without a size the named row is gone to as ever (focus_to presses on to it,
    or stops): a size fallback there could take a decoy of the same size whose row was drawn
    first (the BSDs' decoy is the target's size)."""
    named = re.compile(r"\(.\) %s\b" % re.escape(tgt))
    if named.search(text) or tgt not in sizes:
        return named, "the disk %s" % tgt, None
    _, label, size = by_size(full_rows(text), tgt, sizes)
    return (re.compile(r"\(.\) %s\s+%s\b" % (re.escape(label), re.escape(size))),
            "the disk %s by its size %s" % (tgt, size),
            "disks: no row names %s: the row %s, %s, by its size" % (tgt, label, size))


def plain_rows(text):
    """Plain mode's chooser rows in TEXT, "N) LABEL, SIZE": [(N, label, size text)]."""
    return re.findall(r"(\d+)\) ([^,\n]+), ([0-9.]+ [MGT]B)", text)


def plain_pick(text, tgt, sizes):
    """Plain mode's chooser in TEXT answered for the target TGT: (the number to type, a note
    or None).  The last row that names TGT; else, only where TGT has a --target-size, the one
    row of its size (by_size).  Stop otherwise."""
    m = re.findall(r"(\d+)\) %s[,: ]" % re.escape(tgt), text)
    if m:
        return m[-1], None
    if tgt not in sizes:
        raise Stop("plain: no row for the disk %s in %r" % (tgt, text[-800:]))
    n = by_size(plain_rows(text), tgt, sizes)[0]
    return n, "disks: no row names %s: row %s by its size, %s" % (tgt, n, gb(sizes[tgt]))


# Which backup?'s list on the full screen, the newest chosen (waited for, not its title: rt14v).
FULL_NEWEST = re.compile(r"\(\*\) .*newest")
# Plain Review's choice: "a) Advanced" only where a reformat is possible (review.rs), not on
# the BSDs, where it is "Choose [r, c, b]: " (rt14v).
PLAIN_REVIEW = re.compile(r"Choose \[r, c(?:, a)?, b\]: ")


def wait_any(d, phrases, secs, since=None):
    """Until one of PHRASES shows (plain mode: in the text after SINCE); its index."""
    end = time.time() + secs
    while True:
        for i, p in enumerate(phrases):
            if isinstance(p, re.Pattern):
                hay = d.text[since or 0:].decode(errors="replace").replace("\r", "") if d.plain else d.screen.text()
                if p.search(hay):
                    return i
            elif d.plain and since is not None:
                if p.encode() in d.text[since:].replace(b"\r", b""):
                    return i
            elif says(d, p):
                return i
        if time.time() > end or d.hung_up:
            raise Stop("waited %d s for one of %s" % (secs, [getattr(p, "pattern", p) for p in phrases]))
        d.pump(0.1)


def not_all(text):
    """Stops where TEXT, bko-rescue's end, says that not all snapshots, or not all
    subvolumes, are restored: that title begins as Done's does."""
    if re.search(r"is restored, but\s+not all its (snapshots|subvolumes)", text):
        raise Stop("the restore ended without all its snapshots or subvolumes: %s" % text[-1500:])


class Flow:
    def __init__(self, d, a, log):
        self.d, self.a, self.log = d, a, log
        self.host = a.hostname
        self.password = a.password
        self.passphrase = a.passphrase
        self.login = getattr(a, "login", "")
        self.login_wrong = getattr(a, "login_wrong", False)
        self.map = a.map_pairs
        self.steps = []
        # --backup-disk: whether a Not offered line said it holds the backup.
        self.backup_said = False
        self.resume = getattr(a, "resume", False)
        self.resumed = False

    def step(self, what):
        self.steps.append(what)
        self.log("step: %s" % what)
        if not self.d.plain:
            self.log(self.d.screen.text())

    def backup_check(self, text, chooser):
        """--backup-disk's: TEXT (Disks, or a CHOOSER) says the backup's disk isn't offered,
        or at least offers it nowhere (a chooser)."""
        name = getattr(self.a, "backup_disk", "")
        if not name:
            return
        if backup_refused(text, name):
            if not self.backup_said:
                self.step("backup disk %s refused: %s" % (name, BACKUP_REFUSED))
            self.backup_said = True
        if chooser and offers(text, name, self.d.plain):
            raise Stop("Disks: the backup's disk %s is offered as a target (Not offered: %s)" % (name, not_offered(text)))

    def backup_checked(self):
        if getattr(self.a, "backup_disk", "") and not self.backup_said:
            raise Stop("Disks: the backup's disk %s was never said to hold the backup (Not offered: %s)"
                       % (self.a.backup_disk, not_offered(self.d.dump() if self.d.plain else self.d.screen.text())))

    def secrets_kept(self):
        for s in (self.password, self.passphrase, self.login):
            if s and s.encode() in self.d.out:
                raise Stop("a secret came back on the console")

    # ---- full screen ----

    def focus_to(self, pred, keys=("Down",), most=40, what="a row"):
        for _ in range(most):
            f = self.d.screen.focused()
            if f and pred(f):
                return
            self.d.keys(*keys)
        raise Stop("no focus on %s after %d presses (focus: %s)" % (what, most, self.d.screen.focused()))

    def password_full(self, login, what, backup=True):
        """The server's password (LOGIN, when there is one), then the backup's (BACKUP)."""
        d = self.d
        if login:
            d.wait("Type the server's password:", secs=120)
            self.step(what)
            d.type(login)
            d.keys("Enter")
        if not backup:
            return
        d.wait("The backup password", secs=120)
        self.step("password")
        d.type(self.password)
        d.keys("Enter")

    def full(self):
        d = self.d
        d.wait("Which machine is this?", secs=120)
        self.step("machine")
        host = re.compile(r"\(.\) %s\b" % re.escape(self.host))
        self.focus_to(lambda f: bool(host.match(f[0])), what="the machine %s" % self.host)
        d.keys("Enter")
        if self.login and self.login_wrong:
            self.password_full("not " + self.login, "login, a wrong one")
            i = wait_any(d, ["Problem: no backups at that address", "Which backup?", "Tries so far"], 600)
            if i != 0:
                raise Stop("a wrong login didn't end in its problem: %s" % d.screen.text())
            self.focus_to(lambda f: "Log in again" in f[0], keys=("Tab",), what="< Log in again >")
            self.step("log in again")
            d.keys("Enter")
            d.gone("Problem:", secs=60)
            # (The backup password typed before is kept: only the server's is asked again.)
            self.password_full(self.login, "login", backup=False)
        else:
            self.password_full(self.login, "login")
        i = wait_any(d, ["Which backup?", "Tries so far", "Problem:"], 600)
        if i != 0:
            raise Stop("the password wasn't taken: %s" % d.screen.text())
        self.step("snapshot")
        # The title comes in the redraw's first reads and the list after it (at 115200 baud
        # rt14v's netbsd11 and openbsd8 had the title over the last screen's "Reading
        # backups"): the list is waited for, not read at the title.
        try:
            wait_any(d, [FULL_NEWEST], 30)
        except Stop:
            raise Stop("Which backup? doesn't have the newest chosen: %s" % d.screen.text())
        d.keys("Enter")
        i = wait_any(d, ["Where each disk goes", "Problem:"], 900)
        if i != 0:
            raise Stop("no Disks screen: %s" % d.screen.text())
        self.disks_full()
        while True:
            i = wait_any(d, [re.compile(r"Passphrase \d+ of \d+"), "Ready to restore", "Problem:", "h: help", RESUME_TITLE], 600)
            if i == 4:
                self.resume_full()
                continue
            if i == 0:
                self.step("passphrase")
                if not self.passphrase:
                    raise Stop("a Passphrase screen, and no --passphrase-file")
                title = re.search(r"Passphrase \d+ of \d+", d.screen.text()).group(0)
                d.type(self.passphrase)
                d.keys("Enter")
                d.type(self.passphrase)
                d.keys("Enter")
                # The next screen (or the next passphrase's): a mismatch stays, and fails here.
                d.gone(title, secs=120)
                continue
            if i == 1:
                break
            raise Stop("a problem before Review: %s" % d.screen.text())
        if self.resume and not self.resumed:
            raise Stop("--resume: no Resume offer (%s) before Review" % RESUME_TITLE)
        self.review_full()
        self.restore_wait_full()

    def resume_full(self):
        d = self.d
        if not self.resume or self.resumed:
            raise Stop("a Resume offer where none was expected: %s" % d.screen.text())
        d.quiet(0.5, 5)
        self.step("resume")
        self.resumed = True
        self.focus_to(lambda f: f[0].strip("<> ") == "Go on", keys=("Tab",), most=8, what="Go on")
        d.keys("Enter")
        d.gone(RESUME_TITLE, secs=120)

    def restart_full(self):
        """Restart to go on, drawn whole: its rows and Restart pressed."""
        d = self.d
        try:
            d.wait("Tab: buttons | Enter: press", secs=60)
        except (drive.Failed, TimeoutError):
            raise Stop("Restart to go on: the box never finished drawing: %s" % d.screen.text())
        d.quiet(0.5, 5)
        if "< Restart >" not in d.screen.text() or "Cancel" in d.screen.text():
            raise Stop("Restart to go on: no Restart, or Restoring's Cancel still there: %s" % d.screen.text())
        self.step("restart screen")
        self.focus_to(lambda f: f[0].strip("<> ") == "Restart", keys=("Tab",), most=8, what="Restart")
        # (Sent, not read back through the interpreter: what the console shows next is the
        # restart's, its launcher's reset among it, no screen of bko-rescue's: rt17b.)
        d.send(drive.KEYS["Enter"], settle=False)
        raise Restarted("Restart to go on: Restart pressed")

    def disks_full(self):
        d = self.d
        # (Every old disk's row drawn, the last one's too, and the redraw read to its end, the
        # rows' targets under them too, before they're read.)
        d.wait("Old disk %d: " % len(self.map), secs=60)
        d.quiet(0.5, 5)
        self.backup_check(d.screen.text(), False)
        order = by_row(d.screen.text(), self.map)
        self.log("disks: %s" % ", ".join("old disk %d %s -> %s" % o for o in order))
        for k, src, tgt in order:
            rows = d.screen.text().split("\n")
            want = None
            for r, row in enumerate(rows):
                if re.search(r"Old disk %d: " % k, row) and r + 1 < len(rows):
                    want = re.search(r"-> %s\b" % re.escape(tgt), rows[r + 1]) is not None
                    break
            if want is None:
                raise Stop("Disks: no row for old disk %d" % k)
            if want:
                continue
            self.step("disks: old disk %d onto %s" % (k, tgt))
            on = lambda f: f[0].startswith("Old disk %d:" % k)
            try:
                self.focus_to(on, keys=("Down",), most=len(self.map) + 1, what="old disk %d" % k)
            except Stop:
                self.focus_to(on, keys=("Up",), most=2 * len(self.map) + 2, what="old disk %d" % k)
            d.keys("Enter")
            d.wait("Old disk %d of %d: where does it go?" % (k, len(self.map)), secs=60)
            # (The chooser's title comes before its rows: the redraw is read to its end before
            # the rows are, or a row not drawn yet would look missing.)
            d.quiet(0.5, 5)
            if says(d, NO_CANDIDATES):
                raise Stop("Disks: bko-rescue offers no disk for old disk %d: %s" % (k, not_offered(d.screen.text())))
            self.backup_check(d.screen.text(), True)
            row, what, note = full_pick(d.screen.text(), tgt, self.a.target_sizes)
            if note:
                self.log(note)
            self.focus_to(lambda f: row.match(f[0]) is not None, what=what)
            d.keys("Enter")
            i = wait_any(d, ["Where each disk goes", "This disk is much bigger"], 120)
            if i == 1:
                d.keys("Enter")
                d.wait("Where each disk goes", secs=120)
            d.quiet(0.5, 5)
            self.backup_check(d.screen.text(), False)
        self.backup_checked()
        self.step("disks")
        self.focus_to(lambda f: f[0].strip("<> ") == "OK", keys=("Tab",), most=8, what="OK")
        d.keys("Enter")

    def go_on_review(self, text):
        """After the restart, Review is Go on's: nothing erased, nothing partitioned again
        (a resume that wiped the disks again would still end in Done)."""
        if not self.resumed:
            return
        flat = " ".join(text.split())
        if "Nothing is erased: the restore goes on from" not in flat or "ERASED" in flat:
            raise Stop("Review after the restart isn't Go on's (nothing erased): %s" % text[-1500:])
        m = re.search(r'goes on from "([^"]+)"', flat)
        if m and m.group(1) == "Make partitions":
            raise Stop("Review after the restart goes on from Make partitions: %s" % text[-1500:])
        self.log("review: Go on's, from %s" % (m.group(1) if m else "?"))

    def review_full(self):
        d = self.d
        # (Its title first: the rows under it are read once the redraw has ended.)
        d.quiet(0.5, 5)
        self.step("review")
        self.go_on_review(d.screen.text())
        rows = [r for r in d.screen.text().split("\n") if "no serial: type " in r]
        typed = [re.sub(r"[│|]", "", r.split("no serial: type ", 1)[1]).strip() for r in rows]
        if len(typed) != len(self.map):
            raise Stop("Review: %d disks to confirm by size and name, and %d targets (serials aren't typed here)" % (len(typed), len(self.map)))
        for t in typed:
            d.type(t)
            d.keys("Enter")
        d.pump(0.5)
        f = d.screen.focused()
        if not f or f[0] != "< Restore >":
            raise Stop("Review: the focus isn't on Restore after the confirmations (%s): %s" % (f, d.screen.text()))
        self.step("review confirmed")
        d.keys("Enter")

    def restore_wait_full(self):
        d = self.d
        d.wait("Restoring %s" % self.host, secs=120)
        self.step("restoring")
        i = wait_any(d, ["%s is restored" % self.host, "h: help | r: report", "Problem:", RESTART_TITLE], self.a.timeout)
        self.step("end")
        if i == 3 and not self.resume:
            self.restart_full()
        if i != 0:
            raise Stop("the restore didn't end in Done: %s" % d.screen.text())
        # The title comes first in the redraw: the Done box is whole once its
        # buttons and its keys line are there (no Cancel left from Restoring).
        try:
            d.wait("Tab: buttons | Enter: press", secs=60)
        except (drive.Failed, TimeoutError):
            raise Stop("Done: the box never finished drawing (no Restart, Shell, Power off keys line): %s" % d.screen.text())
        # The keys line's head can come in one read and the blanks over the rest of Restoring's
        # longer line ("... Enter on Cancel: stop ...") in the next (rt14s, at 115200 baud):
        # the redraw is read to its end before Cancel is looked for.
        d.quiet(0.5, 5)
        if "Cancel" in d.screen.text() or "< Restart >" not in d.screen.text():
            raise Stop("Done: the box still shows Restoring's Cancel, or no Restart: %s" % d.screen.text())
        not_all(d.screen.text())
        self.step("done screen")

    # ---- plain mode ----

    def plain_choose(self, rx, since, what):
        text = self.d.text[since:].decode(errors="replace").replace("\r", "")
        m = re.findall(rx, text)
        if not m:
            raise Stop("plain: no row for %s in %r" % (what, text[-800:]))
        return m[-1]

    def password_plain(self, login, what, m, backup=True):
        """The server's password (LOGIN, when there is one), then the backup's (BACKUP): the
        mark before the last was typed."""
        d = self.d
        if login:
            d.wait("Type the server's password, or press Enter alone for other choices:", secs=120, since=m)
            self.step(what)
            m = d.mark()
            d.type(login, line=True)
        if not backup:
            return m
        d.wait("Type the backup password, or press Enter alone for other choices:", secs=120, since=m)
        self.step("password")
        m = d.mark()
        d.type(self.password, line=True)
        return m

    def plain(self):
        d = self.d
        m = d.mark()
        d.to_plain()
        d.keys("P")
        d.wait("t, s]: ", secs=60, since=m)
        self.step("machine")
        n = self.plain_choose(r"(\d+)\) %s\b" % re.escape(self.host), m, "the machine %s" % self.host)
        m = d.mark()
        d.type(n, line=True)
        if self.login and self.login_wrong:
            m = self.password_plain("not " + self.login, "login, a wrong one", m)
            i = wait_any(d, ["Problem: no backups at that address", re.compile(r"Choose \[1(?:-\d+)?, b\]: "), "Tries so far"], 600, since=m)
            if i != 0:
                raise Stop("a wrong login didn't end in its problem: %s" % d.text[m:].decode(errors="replace")[-800:])
            wait_any(d, [re.compile(r"Choose \[[^\]\n]*\]: ")], 60, since=m)
            n = self.plain_choose(r"(?i)(\w+)\) log in again\b", m, "Log in again")
            self.step("log in again")
            m = d.mark()
            d.type(n, line=True)
            m = self.password_plain(self.login, "login", m, backup=False)
        else:
            m = self.password_plain(self.login, "login", m)
        i = wait_any(d, [re.compile(r"Choose \[1(?:-\d+)?, b\]: "), "Tries so far", "Problem:"], 600, since=m)
        if i != 0:
            raise Stop("the password wasn't taken: %s" % d.text[m:].decode(errors="replace")[-800:])
        self.step("snapshot")
        if not re.search(r"  1\) .*newest", d.text[m:].decode(errors="replace")):
            raise Stop("plain: Which backup?'s first row isn't the newest")
        m = d.mark()
        d.type("1", line=True)
        overview = "o) these are right"
        i = wait_any(d, [overview, "Problem:"], 900, since=m)
        if i != 0:
            raise Stop("no Disks question: %s" % d.text[m:].decode(errors="replace")[-800:])
        order = by_row(d.text[m:].decode(errors="replace").replace("\r", ""), self.map)
        self.backup_check(d.text[m:].decode(errors="replace").replace("\r", ""), False)
        self.log("disks: %s" % ", ".join("old disk %d %s -> %s" % o for o in order))
        for k, src, tgt in order:
            text = d.text[m:].decode(errors="replace").replace("\r", "")
            block = re.search(r"Old disk %d: [^\n]*\n((?:  [^\n]*\n)*)" % k, text)
            if block and re.search(r"Goes to: %s\b" % re.escape(tgt), block.group(1)):
                continue
            self.step("disks: old disk %d onto %s" % (k, tgt))
            m2 = d.mark()
            d.type(str(k), line=True)
            d.wait("where does it go?", secs=60, since=m2)
            if wait_any(d, ["Choose [", NO_CANDIDATES], 60, since=m2) == 1:
                raise Stop("plain: bko-rescue offers no disk for old disk %d: %s" % (k, not_offered(d.text[m2:].decode(errors="replace"))))
            # (The chooser whole: its question line, after its rows.)
            wait_any(d, [re.compile(r"Choose \[[^\]]*\]: ")], 60, since=m2)
            self.backup_check(d.text[m2:].decode(errors="replace").replace("\r", ""), True)
            n, note = plain_pick(d.text[m2:].decode(errors="replace").replace("\r", ""), tgt, self.a.target_sizes)
            if note:
                self.log(note)
            m = d.mark()
            d.type(n, line=True)
            i = wait_any(d, [overview, "much bigger"], 120, since=m)
            if i == 1:
                raise Stop("plain: the much bigger question (not in HoltTest's same-size targets)")
            self.backup_check(d.text[m:].decode(errors="replace").replace("\r", ""), False)
        self.backup_checked()
        self.step("disks")
        m = d.mark()
        d.type("o", line=True)
        review = PLAIN_REVIEW
        seen = ""  # (Review's text, its confirmations' questions and all.)
        while True:
            i = wait_any(d, ["Passphrase: ", "or b to go back: ", review, "Problem:", RESUME_TITLE], 600, since=m)
            text = d.text[m:].decode(errors="replace").replace("\r", "")
            if i == 4:
                if not self.resume or self.resumed:
                    raise Stop("a Resume offer where none was expected: %s" % text[-800:])
                wait_any(d, [re.compile(r"Choose \[[^\]]*\]: ")], 60, since=m)
                text = d.text[m:].decode(errors="replace").replace("\r", "")
                self.step("resume")
                self.resumed = True
                k = self.plain_choose(r"(\w)\) go on\b", m, "Go on")
                m = d.mark()
                d.type(k, line=True)
                continue
            if i == 0:
                self.step("passphrase")
                if not self.passphrase:
                    raise Stop("a passphrase asked, and no --passphrase-file")
                m = d.mark()
                d.type(self.passphrase, line=True)
                d.wait("Type it again: ", secs=60, since=m)
                m = d.mark()
                d.type(self.passphrase, line=True)
                continue
            if i == 1:
                self.step("review")
                seen += text
                want = re.search(r"type its size and name, (.+?), or b to go back: ", text)
                if not want:
                    raise Stop("plain: a disk's confirmation that isn't by size and name: %r" % text[-400:])
                m = d.mark()
                d.type(want.group(1), line=True)
                continue
            if i == 2:
                seen += text
                break
            raise Stop("a problem before Review: %s" % text[-800:])
        if self.resume and not self.resumed:
            raise Stop("--resume: no Resume offer (%s) before Review" % RESUME_TITLE)
        self.go_on_review(seen)
        self.step("review confirmed")
        m = d.mark()
        d.type("r", line=True)
        d.wait("Type c and Enter to stop", secs=120, since=m)
        self.step("restoring")
        i = wait_any(d, ["%s is restored" % self.host, "h) help", "Problem:", RESTART_TITLE], self.a.timeout, since=m)
        self.step("end")
        if i == 3 and not self.resume:
            wait_any(d, [re.compile(r"Choose \[[^\]]*\]: ")], 60, since=m)
            self.step("restart screen")
            k = self.plain_choose(r"(\w)\) restart\b", m, "Restart")
            # (Sent, not read back: the restart's output isn't bko-rescue's plain text.)
            d.send(k.encode() + b"\n", settle=False)
            raise Restarted("Restart to go on: Restart pressed")
        if i != 0:
            raise Stop("the restore didn't end in Done: %s" % d.text[m:].decode(errors="replace")[-1500:])
        d.quiet(0.5, 5)
        not_all(d.text[m:].decode(errors="replace"))
        if b"\x1b" in d.text:
            raise Stop("plain mode sent an escape sequence")


def to_first_screen(d, a, log):
    """From img-boot.py's root shell to bko-rescue's first screen; then its
    profile and version, read in its own shell on this line.  The profile."""
    d.send(b"\r", settle=False)
    d.expect_raw(PROMPT, secs=60, nudge="\r")
    m = d.raw_mark()
    if a.restart:
        log("restart: %s" % a.restart)
        d.line(a.restart)
    else:
        d.line("exit")
        d.expect_raw(OLD_MENU, secs=60, since=m)
        d.send(b"\r", settle=False)
    first = d.expect_raw(RESCUE_FIRST, secs=180, since=m)
    log("bko-rescue's first screen on the serial line")
    time.sleep(1)
    d.quiet(0.5, 5)
    d.send(b"s" if b"Arrows" in first.group(1) else b"\ts", settle=False)
    m = d.raw_mark()
    d.expect_raw(PROMPT, secs=60, nudge="\r", since=m)
    # (bash as sh, Haiku's: bracketed paste off, or its ESC [ ?2004l after the exit line below
    # comes after begin(), where the profile allows no such sequence: rt15a's haiku6.)
    d.line("stty -echo; [ -z \"$BASH_VERSION\" ] || bind 'set enable-bracketed-paste off' 2>/dev/null;"
           " echo %s-$((6*7)); echo term $TERM; %s --version; %s --profile; echo %s-$((6*7))-END"
           % (MARK % 1, a.rescue_bin, a.rescue_bin, MARK % 1))
    got = d.expect_raw(re.compile(rb"BKO-RT14-1-42\r?\n(.*?)BKO-RT14-1-42-END", re.S), secs=60, since=m)
    lines = got.group(1).decode(errors="replace").replace("\r", "").splitlines()
    version = next((l for l in lines if l.startswith("bko-rescue ")), "")
    prof = dict(l.split(" ", 1) for l in lines if " " in l and not l.startswith("bko-rescue "))
    with open(os.path.join(a.out, "profile.txt"), "w") as f:
        f.write("\n".join(lines) + "\n")
    with open(os.path.join(a.out, "version.txt"), "w") as f:
        f.write(version + "\n")
    if not prof.get("mode", "").startswith("full"):
        raise Stop("bko-rescue's profile on the serial line isn't full screen: %s" % prof)
    d.expect_raw(PROMPT, secs=30, since=got.end())
    d.begin(prof)
    d.line("stty echo; exit")
    d.wait("Which machine is this?", secs=60)
    return prof, version


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--socket", required=True)
    ap.add_argument("--ui", choices=("plain", "full"), required=True)
    ap.add_argument("--hostname", required=True)
    ap.add_argument("--password-file", required=True)
    ap.add_argument("--passphrase-file")
    ap.add_argument("--login-file", help="the REST server's password: its login is asked for before the backup password")
    ap.add_argument("--login-wrong", action="store_true", help="with --login-file: a wrong one first, then Log in again")
    ap.add_argument("--map", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--restart")
    ap.add_argument("--rescue-bin", default="/usr/local/bin/bko-rescue",
                    help="bko-rescue's path on the image (Haiku: /boot/system/non-packaged/bin/bko-rescue)")
    ap.add_argument("--timeout", type=int, default=3600)
    ap.add_argument("--target-size", default="",
                    help="TGT=BYTES[,...]: each target's size, for a chooser whose rows name no disk (picked by it)")
    ap.add_argument("--rate", type=int, help="typing speed in bytes a second (DragonFly: 960, boot-test.py's TYPING_RATE)")
    ap.add_argument("--backup-disk", default="",
                    help="the disk holding the backup: said not offered, and offered nowhere")
    ap.add_argument("--resume", action="store_true",
                    help="after Restart to go on's restart: Resume's Go on, required, then on to Done")
    a = ap.parse_args()
    a.password = open(a.password_file).read().strip("\n")
    a.passphrase = open(a.passphrase_file).read().strip("\n") if a.passphrase_file else ""
    a.login = open(a.login_file).read().strip("\n") if a.login_file else ""
    a.map_pairs = [tuple(x.split("=", 1)) for x in a.map.split(",") if x]
    a.target_sizes = {k: int(v) for k, v in (x.split("=", 1) for x in a.target_size.split(",") if x)}
    os.makedirs(a.out, exist_ok=True)
    tlog = open(os.path.join(a.out, "transcript.txt"), "w")

    def log(s):
        tlog.write(s + "\n")
        tlog.flush()

    result = {"ok": False, "why": None, "ui": a.ui, "steps": [], "version": None, "profile": None, "restart": False}
    d = None
    flow = None
    try:
        d = Serial(Line(a.socket), rate=a.rate)
        prof, version = to_first_screen(d, a, log)
        result.update(version=version, profile=prof)
        flow = Flow(d, a, log)
        flow.full() if a.ui == "full" else flow.plain()
        flow.secrets_kept()
        result["ok"] = True
    except Restarted as e:
        flow.secrets_kept()
        result.update(restart=True, why="%s" % e)
        # (What the console shows as the restart begins, raw, for the transcript: never fed
        # to the interpreter, which would call the launcher's reset a fault.)
        tail, end = b"", time.time() + 10
        while time.time() < end:
            b = d.t.read(0.5)
            if b is None:
                break
            tail += b
        log("---- after Restart (raw, %d bytes): %r" % (len(tail), tail[-600:]))
    except (Stop, drive.Failed, screen.Fault) as e:
        result["why"] = "%s: %s" % (type(e).__name__, e)
    finally:
        if flow:
            result["steps"] = flow.steps
        if d is not None:
            try:
                log("---- the end: %s" % ("plain text" if d.plain else "screen"))
                log(d.dump() if (d.plain or d.started) else d.raw[-4000:].decode(errors="replace"))
            except Exception as e:  # a dump that fails says so
                log("(no dump: %s)" % e)
            d.t.close()
        with open(os.path.join(a.out, "result.json"), "w") as f:
            json.dump(result, f, indent=1)
        tlog.close()
    if result["restart"]:
        sys.stderr.write("rescue-drive: %s\n" % result["why"])
        return 3
    if not result["ok"]:
        sys.stderr.write("rescue-drive: %s\n" % result["why"])
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
