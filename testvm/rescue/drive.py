#!/usr/bin/env python3
"""Drive bko-rescue on a pty of a set size (RT8): scripted keys in, the
screen out through screen.py's strict interpreter, waits on screen text.

As a library (demo-test.py uses it):

    d = Drive("target/debug/bko-rescue", ["--demo"], rows=24, cols=80)
    d.wait("Which machine is this?")
    d.keys("Down", "Enter")
    d.type("sftp://nas/x")
    print(d.dump())
    code = d.exit()

Before it starts the program, it runs `bko-rescue --profile` with the same
options, environment and pty size, and holds the screen to exactly that
profile: its line style, colour and caps.  A profile in plain mode, or
`to_plain()` after `P`, reads lines instead, and then any escape byte at
all is a fault.

As a command, a script of steps (one a line, `#` comments):

    drive.py [--rows 24] [--cols 80] [--env K=V ...] [--dumps DIR]
             --script FILE -- PATH/TO/bko-rescue ARGS...

    wait TEXT          until TEXT is on the screen (5 s, `wait 10 TEXT` longer)
    gone TEXT          until it isn't
    keys K ...         named keys: Up Down Left Right Tab Enter Esc Space BS,
                       or C-x for a control key
    type TEXT          the characters of TEXT, one write each
    dump NAME          the screen in the golden form to DIR/NAME.txt
    focus TEXT         TEXT is in focus (reverse and bold)
    resize ROWS COLS
    plain              the program goes on in plain mode (after P or p)
    signal TERM|HUP
    hangup             close the pty's master, as a terminal hanging up
    exit N             wait for it to end with N (a signal as -N)

The pty is the program's controlling terminal, so Ctrl-C in cooked mode
sends SIGINT and a hang-up sends SIGHUP, as on a console.

Exit 0 when every step passes; else the step, the fault and the screen.
Python's stdlib only.
"""

import argparse
import codecs
import fcntl
import os
import re
import select
import shlex
import signal
import struct
import subprocess
import sys
import termios
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import screen  # noqa: E402

KEYS = {
    "Up": b"\x1b[A", "Down": b"\x1b[B", "Right": b"\x1b[C", "Left": b"\x1b[D",
    "Tab": b"\t", "Enter": b"\r", "Esc": b"\x1b", "Space": b" ", "BS": b"\x7f",
}

PLAIN_HEAD = b"BackOtter rescue (plain mode)"

# The options that pick what bko-rescue does, left out of the --profile run.
MODES = {"--demo", "--spike", "--abi", "--check-tty", "--profile", "--version", "--help"}


class Failed(Exception):
    pass


_PY_DIR = None


def python_dir():
    """A directory with a `python3` in it, this Python: the fakes'
    `#!/usr/bin/env python3` finds it on sys_path() where /usr/bin:/bin
    has none (the BSDs package python3.12 and the like in /usr/local/bin,
    NetBSD in /usr/pkg/bin), as test_real_rescue.py and pipe_binary.rs
    do.  Made once, removed at exit."""
    global _PY_DIR
    if _PY_DIR is None:
        import atexit
        import shutil
        import tempfile
        d = tempfile.mkdtemp(prefix="bko-rescue-drive-py-")
        atexit.register(shutil.rmtree, d, True)
        with open(os.path.join(d, "python3"), "w") as f:
            f.write("#!/bin/sh\nexec %s \"$@\"\n" % shlex.quote(sys.executable))
        os.chmod(os.path.join(d, "python3"), 0o700)
        _PY_DIR = d
    return _PY_DIR


def sys_path():
    """The system part of the runs' PATH: /usr/bin and /bin, then
    python_dir() (last, so a system python3 still wins where there is
    one, as on Linux)."""
    return ["/usr/bin", "/bin", python_dir()]


def base_env(extra=None):
    e = {"PATH": ":".join(sys_path()), "TERM": "xterm", "LANG": "C.UTF-8", "HOME": os.environ.get("HOME", "/")}
    e.update(extra or {})
    return e


def controlling_tty():
    """In the child, after setsid: fd 0 (the slave) as its controlling
    terminal, so ISIG keys and a hang-up send it signals."""
    fcntl.ioctl(0, getattr(termios, "TIOCSCTTY", 0x540E), 0)


class Traits:
    """What this kernel's ptys do that Linux's don't, found by trying them
    once (pty_traits()), not by the platform's name:

    revokes   the exit of a session's leader revokes its controlling
              terminal, so our own fd to the slave is dead after a run
              (ENOTTY), and the master, which shares the one termios,
              must be read instead.  4.4BSD's exit() revokes the
              session's terminal: macOS and FreeBSD do (tried), OpenBSD,
              NetBSD and DragonFly keep that exit() (by their sources,
              not tried); Linux only hangs it up (tried), as SVR4's
              illumos should (not tried); Haiku is unknown.  (FreeBSD
              also throws away what the master hasn't read by then:
              bko-rescue drains its terminal before it exits, as its
              session's leader, tty::drain_if_leader.)
    eof_echo  what a typed EOF (^D) echoes in canonical mode: 4.4BSD's
              ECHOCTL echoes "^D" and two backspaces (macOS, the BSDs);
              Linux echoes nothing.  The kernel's bytes, not bko-rescue's,
              so plain mode's check leaves them out.
    """

    def __init__(self, revokes, eof_echo):
        self.revokes = revokes
        self.eof_echo = eof_echo

    def __repr__(self):
        return "Traits(revokes=%r, eof_echo=%r)" % (self.revokes, self.eof_echo)


_TRAITS = None


def pty_traits():
    """This kernel's Traits, tried on a pty of its own the first time."""
    global _TRAITS
    if _TRAITS is None:
        _TRAITS = probe_traits()
    return _TRAITS


def probe_traits():
    m, s = os.openpty()
    try:
        # A new pty is in canonical mode with echo: EOF, then a letter;
        # what comes back before the letter's echo is EOF's.
        os.write(m, b"\x04x")
        out, end = b"", time.time() + 3
        while b"x" not in out and time.time() < end:
            if select.select([m], [], [], 0.1)[0]:
                out += os.read(m, 256)
        eof_echo = out[:out.index(b"x")] if b"x" in out else b""
        # A session's leader with the pty as its terminal, gone at once.
        subprocess.run([sys.executable, "-c", "pass"], stdin=s, stdout=subprocess.DEVNULL,
                       start_new_session=True, preexec_fn=controlling_tty, check=True)
        try:
            termios.tcgetattr(s)
            revokes = False
        except termios.error:
            revokes = True
        return Traits(revokes, eof_echo)
    finally:
        os.close(m)
        os.close(s)


def tty_attrs(slave, master):
    """The pty's settings after a run: from our slave fd, or, where the
    run's end revoked it (Traits.revokes), from the master."""
    try:
        return termios.tcgetattr(slave)
    except termios.error:
        if not pty_traits().revokes:
            raise
        return termios.tcgetattr(master)


class Pty:
    """A program on a pty of a set size, its controlling terminal, its
    stderr to a pipe."""

    def __init__(self, argv, rows, cols, env):
        self.master, self.slave = os.openpty()
        self.set_size(rows, cols)
        self.before = termios.tcgetattr(self.slave)
        self.p = subprocess.Popen(argv, stdin=self.slave, stdout=self.slave, stderr=subprocess.PIPE,
                                  env=env, start_new_session=True, preexec_fn=controlling_tty)

    def set_size(self, rows, cols):
        fcntl.ioctl(self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def read(self, secs):
        """Bytes that came within `secs`; b"" at none, None at hang-up."""
        if self.master is None:
            time.sleep(max(secs, 0))
            return None
        r, _, _ = select.select([self.master], [], [], max(secs, 0))
        if not r:
            return b""
        try:
            b = os.read(self.master, 65536)
        except OSError:
            return None
        if not b:
            # The BSDs' and macOS's master reads EOF where Linux's fails
            # (EIO): the slave is gone, as at a hang-up.
            return None
        # A read takes at most what the kernel's pty holds: 1 KiB on
        # macOS, about 2 KiB on FreeBSD (its 9600-baud watermark), 4 KiB
        # on Linux; a bigger frame comes in pieces a fraction of a
        # millisecond apart.  Take the pieces that follow at once (for
        # half a second at most), so a frame isn't judged half drawn.
        stop = time.time() + 0.5
        while time.time() < stop and select.select([self.master], [], [], 0.02)[0]:
            try:
                more = os.read(self.master, 65536)
            except OSError:
                break
            if not more:
                break
            b += more
        return b

    def hang_up(self):
        """Close the master: the kernel hangs the terminal up, and the
        program's session gets SIGHUP."""
        if self.master is not None:
            os.close(self.master)
            self.master = None

    def close(self):
        for fd in (self.master, self.slave):
            if fd is None:
                continue
            try:
                os.close(fd)
            except OSError:
                pass


def profile(binary, args, rows, cols, env):
    """`bko-rescue --profile` with these options on a pty like the run's:
    {key: value} of its lines."""
    keep, skip = [], False
    for a in args:
        if skip:
            skip = False
            if a in ("panic", "linger"):
                continue
        if a.split("=", 1)[0] in MODES:
            skip = a == "--spike"
            continue
        keep.append(a)
    t = Pty([binary, "--profile"] + keep, rows, cols, env)
    out, end = b"", time.time() + 5
    while t.p.poll() is None and time.time() < end:
        b = t.read(0.05)
        if b:
            out += b
    while True:
        b = t.read(0.05)
        if not b:
            break
        out += b
    t.p.wait()
    t.close()
    text = out.decode(errors="replace").replace("\r", "")
    return dict(l.split(" ", 1) for l in text.splitlines() if " " in l)


class PlainCheck:
    """Plain mode's bytes: no escape and no control byte but tab, CR and
    LF; in a UTF-8 profile, strict UTF-8 (a character may be split
    across reads) of only the characters text.rs allows; else ASCII."""

    def __init__(self, rules):
        self.rules = rules
        self.n = 0
        self.dec = codecs.getincrementaldecoder("utf-8")("strict")

    def feed(self, data):
        echo = pty_traits().eof_echo
        if echo:
            # A typed ^D's echo on 4.4BSD's ttys ("^D" and two
            # backspaces, Traits): the kernel's bytes, not bko-rescue's.
            data = data.replace(echo, b"")
        for i, b in enumerate(data):
            if b == 0x1b or (b < 0x20 and b not in (0x09, 0x0a, 0x0d)) or b == 0x7f:
                raise screen.Fault("plain mode, byte %d: 0x%02x" % (self.n + i, b))
            if b >= 0x80 and self.rules.lines != "utf8":
                raise screen.Fault("plain mode, byte %d: 0x%02x outside UTF-8" % (self.n + i, b))
        try:
            chars = self.dec.decode(data)
        except UnicodeDecodeError as e:
            raise screen.Fault("plain mode, near byte %d: not UTF-8 (%s)" % (self.n + e.start, e.reason))
        for ch in chars:
            if ch not in "\t\r\n" and not screen.allowed(ch):
                raise screen.Fault("plain mode: U+%04X, a character bko-rescue never sends" % ord(ch))
        self.n += len(data)

    def end(self):
        """No character left half sent."""
        try:
            self.dec.decode(b"", final=True)
        except UnicodeDecodeError:
            raise screen.Fault("plain mode: the output ends inside a UTF-8 character")


class Drive:
    def __init__(self, binary, args, rows=24, cols=80, env=None, timeout=5):
        self.binary = os.path.abspath(binary)
        self.args = list(args)
        self.env = base_env(env)
        self.timeout = timeout
        self.prof = profile(self.binary, self.args, rows, cols, self.env)
        mode = self.prof.get("mode", "")
        caps = rules_from(self.prof)
        self.esc_s = int(self.prof.get("esc", "250ms").rstrip("ms") or 250) / 1000
        self.rules = caps
        self.screen = screen.Screen(rows, cols, caps)
        self.plain = mode.startswith("plain")
        self.plain_check = PlainCheck(self.rules)
        self.to_plain_pending = False
        self.text = b""                 # what came in plain mode
        self.out = b""                  # every byte
        self.t = Pty([self.binary] + self.args, rows, cols, self.env)
        self.hung_up = False
        self.code = None
        self.err = ""

    # ---- reading ----

    def take(self, data):
        self.out += data
        if self.to_plain_pending:
            # (PLAIN_HEAD can come split across reads, as a 9600-baud line gives them: a tail
            # that may be its start waits for the next read.)
            data = getattr(self, "_pend", b"") + data
            self._pend = b""
            i = data.find(PLAIN_HEAD)
            if i < 0:
                k = next((k for k in range(min(len(data), len(PLAIN_HEAD) - 1), 0, -1)
                          if PLAIN_HEAD.startswith(data[-k:])), 0)
                if k:
                    self._pend = data[-k:]
                    data = data[:-k]
                return self.screen.feed(data)
            self.screen.feed(data[:i])
            self.screen.end()
            self.to_plain_pending = False
            self.plain = True
            data = data[i:]
        if self.plain:
            self.plain_check.feed(data)
            self.text += data
        else:
            self.screen.feed(data)

    def pump(self, secs):
        """Read for `secs`, or until the program hangs up."""
        end = time.time() + secs
        while not self.hung_up:
            left = end - time.time()
            if left <= 0:
                return
            b = self.t.read(left)
            if b is None:
                self.hung_up = True
            elif b:
                self.take(b)

    def quiet(self, secs=0.15, most=3):
        """Read until nothing has come for `secs` (at most `most` s)."""
        end = time.time() + most
        while time.time() < end and not self.hung_up:
            b = self.t.read(secs)
            if b is None:
                self.hung_up = True
            elif not b:
                return
            else:
                self.take(b)

    def shows(self, s):
        if self.plain:
            return s.encode() in self.text.replace(b"\r", b"")
        return s in self.screen.text()

    def wait(self, s, secs=None, since=None):
        """Until `s` shows on the screen (in plain mode: in the text,
        after `since` bytes of it)."""
        end = time.time() + (secs or self.timeout)
        while True:
            if self.plain and since is not None:
                found = s.encode() in self.text[since:].replace(b"\r", b"")
            else:
                found = self.shows(s)
            if found:
                return
            if time.time() > end or self.hung_up:
                raise Failed("waited %ss for %r" % (secs or self.timeout, s))
            self.pump(0.05)

    def gone(self, s, secs=None):
        end = time.time() + (secs or self.timeout)
        while self.shows(s):
            if time.time() > end or self.hung_up:
                raise Failed("waited for %r to go" % s)
            self.pump(0.05)

    def mark(self):
        """Where plain mode's text is now, for `wait(..., since=)`."""
        return len(self.text)

    # ---- writing ----

    def send(self, b, settle=True):
        os.write(self.t.master, b)
        if settle:
            self.quiet()

    def keys(self, *names):
        """Named keys, each its own write; Esc waits out the Esc timeout so
        it isn't read with the next key."""
        for k in names:
            if k in KEYS:
                b = KEYS[k]
            elif re.fullmatch(r"C-[a-z]", k):
                b = bytes([ord(k[2]) - 0x60])
            elif len(k) == 1:
                b = k.encode()
            else:
                raise Failed("no key %r" % k)
            self.send(b, settle=False)
            time.sleep(self.esc_s + 0.1 if k == "Esc" else 0.03)
            self.quiet()

    def type(self, s, line=False):
        """Characters, one write each (in plain mode the line and Enter at
        once when `line`)."""
        if line:
            return self.send(s.encode() + b"\n")
        for ch in s:
            self.send(ch.encode(), settle=False)
            time.sleep(0.01)
        self.quiet()

    def resize(self, rows, cols):
        self.quiet()
        self.t.set_size(rows, cols)
        self.screen.resize(rows, cols)
        self.quiet(0.6)

    def to_plain(self):
        """The next bytes put the terminal back, then plain mode starts."""
        self.to_plain_pending = True

    def set_profile(self, lines=None, colour=None):
        """After `L` or `C`: the screen is held to the new style.  Call it
        after quiet() and before the key."""
        self.quiet()
        if lines is not None:
            self.rules.lines = lines
        if colour is not None:
            self.rules.colour = colour

    def signal(self, sig):
        self.t.p.send_signal(sig)

    def hang_up(self):
        self.quiet()
        self.t.hang_up()
        self.hung_up = True

    # ---- the end ----

    def exit(self, secs=5):
        """Wait for it to end: its exit code (a signal as -N)."""
        end = time.time() + secs
        while self.t.p.poll() is None and time.time() < end:
            if self.hung_up:
                time.sleep(0.02)
            else:
                self.pump(0.05)
        self.quiet(0.1, 1)
        if self.t.p.poll() is None:
            self.t.p.kill()
        self.code = self.t.p.wait()
        self.err = self.t.p.stderr.read().decode(errors="replace")
        if self.plain:
            self.plain_check.end()
        elif not self.to_plain_pending:
            self.screen.end()
        return self.code

    def attrs(self):
        return tty_attrs(self.t.slave, self.t.master)

    def settings_back(self):
        return self.attrs() == self.t.before

    def dump(self):
        if self.plain:
            return self.text.decode(errors="replace").replace("\r", "")
        return self.screen.dump()

    def close(self):
        if self.t.p.poll() is None:
            self.t.p.kill()
            self.t.p.wait()
        self.t.close()


def rules_from(prof):
    """screen.Rules from --profile's lines."""
    lines = prof.get("lines", "ascii").split()[0]
    colour = prof.get("colour", "off").startswith("on")
    j, h, c = screen.Rules.parse_caps(prof.get("caps", "none"))
    return screen.Rules(lines, colour, j, h, c)


# ---- the script runner ----

def run_script(d, steps, dumps):
    for n, raw in steps:
        try:
            step(d, n, raw, dumps)
        except (Failed, screen.Fault) as e:
            raise Failed("line %d, %s: %s" % (n, raw, e))


def step(d, n, raw, dumps):
    w = shlex.split(raw)
    cmd, rest = w[0], w[1:]
    if cmd == "wait" or cmd == "gone":
        secs = None
        if len(rest) > 1 and re.fullmatch(r"\d+(\.\d+)?", rest[0]):
            secs, rest = float(rest[0]), rest[1:]
        (d.wait if cmd == "wait" else d.gone)(" ".join(rest), secs)
    elif cmd == "keys":
        d.keys(*rest)
    elif cmd == "type":
        d.type(" ".join(rest))
    elif cmd == "dump":
        if not dumps:
            raise Failed("dump without --dumps")
        d.quiet()
        with open(os.path.join(dumps, rest[0] + ".txt"), "w") as f:
            f.write(d.dump())
    elif cmd == "focus":
        want = " ".join(rest)
        d.quiet()
        if not any(want in x for x in d.screen.focused()):
            raise Failed("%r isn't in focus: %r is" % (want, d.screen.focused()))
    elif cmd == "resize":
        d.resize(int(rest[0]), int(rest[1]))
    elif cmd == "plain":
        d.to_plain()
    elif cmd == "signal":
        d.signal(getattr(signal, "SIG" + rest[0]))
    elif cmd == "hangup":
        d.hang_up()
    elif cmd == "exit":
        code = d.exit()
        if code != int(rest[0]):
            raise Failed("exit %d, not %s: %s" % (code, rest[0], d.err.strip()))
        if d.t.master is not None and not d.settings_back():
            raise Failed("the terminal's settings weren't put back")
    else:
        raise Failed("line %d: no step %r" % (n, cmd))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--rows", type=int, default=24)
    ap.add_argument("--cols", type=int, default=80)
    ap.add_argument("--env", action="append", default=[])
    ap.add_argument("--dumps")
    ap.add_argument("--script", required=True)
    ap.add_argument("cmd", nargs=argparse.REMAINDER)
    a = ap.parse_args()
    cmd = a.cmd[1:] if a.cmd[:1] == ["--"] else a.cmd
    if not cmd:
        ap.error("give the program after --")
    steps = []
    with open(a.script) as f:
        for n, l in enumerate(f, 1):
            l = l.strip()
            if l and not l.startswith("#"):
                steps.append((n, l))
    if a.dumps:
        os.makedirs(a.dumps, exist_ok=True)
    d = Drive(cmd[0], cmd[1:], a.rows, a.cols, dict(e.split("=", 1) for e in a.env))
    try:
        run_script(d, steps, a.dumps)
    except (Failed, screen.Fault) as e:
        print("drive.py: %s\n%s" % (e, d.dump()), file=sys.stderr)
        d.close()
        return 1
    d.close()
    print("drive.py: %d steps passed" % len(steps))
    return 0


if __name__ == "__main__":
    sys.exit(main())
