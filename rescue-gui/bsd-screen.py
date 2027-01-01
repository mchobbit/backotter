#!/usr/bin/env python3
"""The display tests of bko-rescue-gui on FreeBSD (docs/design/ui.md,
"FreeBSD on Xorg (BSD step 3)"), on the farm host, beside the guest that
bsd-host.sh has booted: the launcher bko-rescue-gui-x on the guest's
console, a real Xorg, real key and mouse events from QEMU's emulated
devices, and QEMU's own picture of the screen.

    bsd-screen.py bios|uefi --qmp SOCKET --port SSH_PORT --key SSH_KEY
                  --out DIR [--only CASE[,CASE...]]

The guest needs bsd-guest.sh's steps pkgs, build and xpkgs.  CASEs, in this
order by default (Tests' methods case_*): flow (the whole dry run with keys
and mouse, the settings, consoles, a held key, the layouts, then Text
console), reboot, killskin, killx, crashx, ctrlc, xfail, noframe, small
(BIOS only: the skin at 800x600, and at 640x480 the way back to the text
console), killlauncher, term.  A failed check doesn't stop its case, a failed
step does; the next case starts afresh.

Out: DIR/results.txt (one line a check: PASS, FAIL, or MEASURED for what
has no right answer), NN-NAME.png for every picture taken, and each case's
skin.log, Xorg.log and so on.  Exit: 1 when a check failed.

Stdlib only.  It signals only pids that the launcher wrote down, in the
guest, and there the launcher's `cat /dev/ttyv8` (killlauncher).
"""

import argparse
import json
import re
import shlex
import socket
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

GUI = "/tmp/bko/rescue-gui"
LAUNCHER = GUI + "/bko-rescue-gui-x"
HELPER = "python3.12 -B %s/tests/screen_guest.py" % GUI
BKO_RESCUE = "/tmp/bko/rescue/target/debug/bko-rescue"
X = "/tmp/bko-x"                      # tests/screen-caller.sh's
NOTE = "BKO_GUI_X_LIB=1; . %s; console_note" % LAUNCHER     # what the console says while X runs
RUN = "/var/run/backotter/gui"        # the launcher's
PASSWORD = "correct horse"            # test_real_rescue.py's
PASSPHRASE = "for md1"
GREY, ACCENT = (0xF3, 0xF4, 0xF6), (0x25, 0x63, 0xEB)    # Theme.qml: window, accent
SHIFTED = 'Ab9!@#$%^&*()_+{}|:"<>?~Zz'
DIALOGS = ("radio", "menu", "choose", "input", "password", "words", "passphrase", "question", "message", "view",
           "review", "cycle")

# What a US keyboard types: character -> (QEMU's key name, shifted).
KEYS = {c: (c, False) for c in "abcdefghijklmnopqrstuvwxyz0123456789"}
KEYS.update({c.upper(): (c, True) for c in "abcdefghijklmnopqrstuvwxyz"})
KEYS.update({s: (d, True) for s, d in zip(")!@#$%^&*(", "0123456789")})
for plain, shifted, name in (("-", "_", "minus"), ("=", "+", "equal"), ("[", "{", "bracket_left"),
                             ("]", "}", "bracket_right"), ("\\", "|", "backslash"), (";", ":", "semicolon"),
                             ("'", '"', "apostrophe"), ("`", "~", "grave_accent"), (",", "<", "comma"),
                             (".", ">", "dot"), ("/", "?", "slash")):
    KEYS[plain], KEYS[shifted] = (name, False), (name, True)
KEYS[" "] = ("spc", False)


class Stop(Exception):
    """This case can't go on."""


class Qmp:
    """QEMU's control socket: its keyboard, its mouse, its screen."""

    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.settimeout(30)
        self.s.connect(path)
        self.f = self.s.makefile("rb")
        json.loads(self.f.readline())
        self.cmd("qmp_capabilities")

    def cmd(self, name, **args):
        self.s.sendall(json.dumps({"execute": name, "arguments": args}).encode() + b"\n")
        while True:
            m = json.loads(self.f.readline())
            if "error" in m:
                raise Stop("QEMU: %s: %s" % (name, m["error"].get("desc")))
            if "return" in m:
                return m["return"]

    def send(self, *events):
        self.cmd("input-send-event", events=[{"type": t, "data": d} for t, d in events])

    def key(self, name, down):
        self.send(("key", {"down": down, "key": {"type": "qcode", "data": name}}))

    def press(self, *names, hold=0.03):
        """The keys down in order, held, and up again in reverse."""
        for n in names:
            self.key(n, True)
            time.sleep(0.02)
        time.sleep(hold)
        for n in reversed(names):
            self.key(n, False)
            time.sleep(0.02)

    def type(self, text):
        for c in text:
            name, shifted = KEYS[c]
            self.press(*(["shift", name] if shifted else [name]))

    def move(self, dx, dy):
        self.send(("rel", {"axis": "x", "value": dx}), ("rel", {"axis": "y", "value": dy}))

    def click(self):
        for down in (True, False):
            self.send(("btn", {"down": down, "button": "left"}))
            time.sleep(0.08)


class Picture:
    """What a monitor would show: QEMU's screendump, a PPM."""

    def __init__(self, path):
        data = Path(path).read_bytes()
        m = re.match(rb"P6\s+(?:#.*\n)?(\d+)\s+(\d+)\s+255\s", data)
        self.w, self.h = int(m[1]), int(m[2])
        self.rows = [data[m.end() + y * self.w * 3:m.end() + (y + 1) * self.w * 3] for y in range(self.h)]

    def at(self, x, y):
        return tuple(self.rows[y][3 * x:3 * x + 3])

    def save(self, path):
        def chunk(kind, body):
            return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
        with open(path, "wb") as f:
            f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", self.w, self.h, 8, 2, 0, 0, 0)) +
                    chunk(b"IDAT", zlib.compress(b"".join(b"\0" + r for r in self.rows), 6)) + chunk(b"IEND", b""))

    def differs(self, other, box=None):
        """The box (x0, y0, x1, y1) in which the two differ, or None."""
        if (self.w, self.h) != (other.w, other.h):
            return (0, 0, max(self.w, other.w), max(self.h, other.h))
        bx0, by0, bx1, by1 = box or (0, 0, self.w, self.h)
        bx0, by0, bx1, by1 = max(bx0, 0), max(by0, 0), min(bx1, self.w), min(by1, self.h)
        xs, ys = [], []
        for y in range(by0, by1):
            a, b = self.rows[y][3 * bx0:3 * bx1], other.rows[y][3 * bx0:3 * bx1]
            if a != b:
                n = [i for i in range(len(a)) if a[i] != b[i]]
                xs += [n[0] // 3, n[-1] // 3]
                ys.append(y)
        return (bx0 + min(xs), ys[0], bx0 + max(xs) + 1, ys[-1] + 1) if ys else None

    def accents(self):
        """The boxes of the accent colour, top to bottom: the ring of the
        control that has the focus, and a filled button."""
        want, found = bytes(ACCENT), []
        for y, row in enumerate(self.rows):
            first, last = self._ends(row, want)
            if first is None:
                continue
            if found and y == found[-1][3]:
                b = found[-1]
                found[-1] = (min(b[0], first), b[1], max(b[2], last + 1), y + 1)
            else:
                found.append((first, y, last + 1, y + 1))
        return [b for b in found if b[2] - b[0] > 12 and b[3] - b[1] > 12]

    @staticmethod
    def _ends(row, want):
        i = row.find(want)
        while i >= 0 and i % 3:
            i = row.find(want, i + 1)
        if i < 0:
            return None, None
        j = row.rfind(want)
        while j % 3:
            j = row.rfind(want, 0, j + 2)
        return i // 3, j // 3


def near(a, b, by=6):
    return all(abs(x - y) <= by for x, y in zip(a, b))


class Guest:
    def __init__(self, port, key, out):
        self.ctl = str(Path(out) / "ssh")
        self.base = ["ssh", "-o", "LogLevel=ERROR", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no",
                     "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=30", "-S", self.ctl,
                     "-i", key, "-p", str(port), "root@127.0.0.1"]
        # One connection for every command: each new one takes a second.
        subprocess.run(["timeout", "60"] + self.base[:-1] + ["-fNM", self.base[-1]], check=True,
                       stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)

    def close(self):
        subprocess.run(["timeout", "20"] + self.base[:-1] + ["-O", "exit", self.base[-1]],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def run(self, cmd, secs=60):
        """(exit code, output) of a shell command in the guest."""
        p = subprocess.run(["timeout", str(secs)] + self.base + ["/bin/sh -c " + shlex.quote(cmd)],
                           stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        return p.returncode, p.stdout.decode("utf-8", "replace").rstrip("\n")

    def out(self, cmd, secs=60):
        rc, out = self.run(cmd, secs)
        if rc:
            raise Stop("in the guest: %s: status %d: %s" % (cmd, rc, out[-400:]))
        return out


class Tests:
    def __init__(self, o):
        self.boot, self.dir = o.boot, Path(o.out)
        self.dir.mkdir(parents=True, exist_ok=True)
        self.q, self.g = Qmp(o.qmp), Guest(o.port, o.key, o.out)
        self.results = open(self.dir / "results.txt", "a", encoding="utf-8")
        self.failed = 0
        self.case = "begin"
        self.shots = 0

    # -- what is written down

    def note(self, verdict, what, detail=""):
        line = "%s %s: %s%s" % (verdict, self.case, what, " (%s)" % detail if detail else "")
        print(line, flush=True)
        print(line, file=self.results, flush=True)
        self.failed += verdict == "FAIL"

    def check(self, ok, what, detail=""):
        self.note("PASS" if ok else "FAIL", what, "" if ok else str(detail))
        return ok

    def shot(self, name):
        ppm = self.dir / "shot.ppm"
        self.q.cmd("screendump", filename=str(ppm.resolve()))
        p = Picture(ppm)
        ppm.unlink()
        self.shots += 1
        p.save(self.dir / ("%02d-%s-%s.png" % (self.shots, self.case, name)))
        return p

    def until(self, cond, what, secs=30):
        end = time.monotonic() + secs
        while True:
            v = cond()
            if v:
                return v
            if time.monotonic() > end:
                raise Stop("after %d s, still no %s" % (secs, what))
            time.sleep(0.15)

    # -- one run of the launcher

    def draw(self, more=":"):
        """The caller's fixed text, and what the shell code `more` prints."""
        self.g.out("rm -f {0}/drawn; ({1}) >{0}/draw.new; mv {0}/draw.new {0}/draw".format(X, more))
        self.until(lambda: self.g.run("[ -e %s/drawn ]" % X)[0] == 0, "text from the caller", 20)
        time.sleep(0.5)

    def launch(self, args="", rescue=None, lib="", env="", typed=""):
        """Has the caller on ttyv0 run the launcher.  rescue: another
        bko-rescue than the real one on the fakes.  lib: shell code between
        the launcher's functions and its main().  typed: what the case will
        type on the console, after the launcher's note."""
        self.run = json.loads(self.g.out("%s make %s" % (HELPER, BKO_RESCUE)))
        self.messages, self.answers = [], []
        self.draw(NOTE + "; printf %s " + shlex.quote(typed))
        self.noted = self.shot("console-expected")
        self.draw()
        self.before = self.shot("console-before")
        args = shlex.join(shlex.split(args) + ["--debug", "--rescue", rescue or self.run["rescue"], "--"] + self.run["args"])
        if lib:
            go = "BKO_GUI_X_LIB=1 . %s; here=%s; %s; main %s" % (LAUNCHER, GUI, lib, args)
        else:
            go = "exec %s %s" % (LAUNCHER, args)
        self.g.out("rm -rf {0}/rc {0}/err {1}; echo {2} >{0}/go.new; mv {0}/go.new {0}/go".format(
            X, RUN, shlex.quote("%s\n%s" % (env, go))))
        self.running = True

    def pids(self):
        """The launcher's own notes of its pids."""
        got = {}
        for name in ("launcher", "xorg", "skin"):
            rc, out = self.g.run("cat %s/%s.pid" % (RUN, name))
            if rc == 0 and out.isdigit():
                got[name] = int(out)
        return got

    def ready(self):
        """The skin on the screen, and the display to talk to."""
        self.until(lambda: self.g.run("[ -e {0}/ready ] || [ -e {1}/rc ]".format(RUN, X))[0] == 0, "first frame", 130)
        if self.g.run("[ -e %s/rc ]" % X)[0] == 0:
            raise Stop("the launcher ended early: " + self.g.run("cat {0}/rc {0}/err".format(X))[1])
        self.pid = self.pids()
        self.x_env = "DISPLAY=:%s XAUTHORITY=%s/cookie " % (self.g.out("head -n 1 %s/display" % RUN), RUN)

    def read_log(self):
        """Every message in the skin's --debug log so far."""
        text = self.g.run("cat %s/skin.log" % RUN)[1]
        self.messages, self.answers = [], []
        for line in text.split("\n"):
            if line[:2] not in ("< ", "> "):
                continue
            try:
                m = json.loads(line[2:])
            except ValueError:
                continue    # a line still being written
            (self.messages if line[0] == "<" else self.answers).append(m)

    def dialog(self, kind, title=None, after=0, secs=30):
        """Waits for a new dialog of that kind to be the last one sent."""
        def there():
            self.read_log()
            asked = [m for m in self.messages if m.get("type") in DIALOGS + ("progress",)]
            m = asked[-1] if asked else {}
            return m if (m.get("type") == kind and m.get("id", 0) > after and
                         title in (None, m.get("chrome", {}).get("title"))) else None
        m = self.until(there, "%s dialog %r" % (kind, title or ""), secs)
        time.sleep(0.6)
        return m

    def press(self, *names, times=1):
        for _ in range(times):
            self.q.press(*names)
            time.sleep(0.12)

    def last_answer(self, count, secs=15):
        """The answer after the first `count` of them."""
        def there():
            self.read_log()
            return len(self.answers) > count
        self.until(there, "answer from the skin", secs)
        time.sleep(0.4)
        return self.answers[count]

    def where(self):
        out = self.g.out(self.x_env + "xdotool getmouselocation --shell")
        return tuple(int(re.search(r"^%s=(-?\d+)" % a, out, re.M)[1]) for a in "XY")

    def point(self, x, y):
        """The pointer to x, y, as a hand does it: move, look, correct."""
        for _ in range(80):
            px, py = self.where()
            dx, dy = x - px, y - py
            if abs(dx) <= 3 and abs(dy) <= 3:
                return
            # Small steps: libinput speeds up fast ones.
            for _ in range(max(1, min(12, max(abs(dx), abs(dy)) // 12))):
                self.q.move(max(-6, min(6, dx)), max(-6, min(6, dy)))
                time.sleep(0.012)
            time.sleep(0.05)
        raise Stop("the pointer doesn't get to %d,%d: it is at %r" % (x, y, self.where()))

    def click(self, box):
        self.point((box[0] + box[2]) // 2, (box[1] + box[3]) // 2)
        self.q.click()
        time.sleep(0.3)

    def alive(self, pid):
        return self.g.run("kill -0 %d" % pid)[0] == 0

    @staticmethod
    def same(a, b):
        """Whether two pictures differ in the cursor's cell at most."""
        d = a.differs(b)
        return d is None or (d[2] - d[0] <= 32 and d[3] - d[1] <= 32)

    def ended(self, code, secs=90):
        """The launcher's end: its exit code, the console as it was before
        and with the launcher's note, nothing left behind."""
        self.until(lambda: self.g.run("[ -e %s/rc ]" % X)[0] == 0, "end of the launcher", secs)
        self.running = False
        rc = int(self.g.out("cat %s/rc" % X))
        err = self.g.out("cat %s/err" % X)
        self.check(rc == code, "the launcher exits %d" % code, "%d: %s" % (rc, err))
        time.sleep(1)
        after = self.shot("console-after")
        if err:
            self.note("MEASURED", "it said", err.replace("\n", " | "))
            self.check(not self.same(after, self.noted), "its reason is on the console", "the screen shows no change")
        self.draw()
        again = self.shot("console-drawn-again")
        self.check(self.same(again, self.before), "the console is back",
                   "the pictures differ in %r" % (again.differs(self.before),))
        if not err:
            self.check(self.same(after, self.noted), "the console is back at once, with the launcher's note",
                       "the pictures differ in %r" % (after.differs(self.noted),))
        left = self.g.run("ps -axo pid,args | grep -e '[X]org ' -e '[b]ko_rescue_gui' -e '[b]ko-rescue --ui' -e '[d]bus-' -e '[c]at /dev/tty'")[1]
        self.check(not left, "no Xorg, skin, bko-rescue or helper left", left)
        left = self.g.run("%s left %s" % (HELPER, self.run["dir"]))[1]
        self.check(not left, "bko-rescue's session files are gone", left)
        self.check(self.g.run("[ -e %s/cookie ]" % RUN)[0] != 0, "the cookie is deleted", "")
        return err

    def keep_logs(self):
        d = self.dir / self.case
        d.mkdir(exist_ok=True)
        for f in (RUN + "/Xorg.log", RUN + "/Xorg.out", RUN + "/xorg.conf", RUN + "/skin.log", X + "/err",
                  self.run["dir"] + "/fake.log"):
            rc, text = self.g.run("cat " + f)
            if rc == 0:
                (d / Path(f).name).write_text(text + "\n", encoding="utf-8")

    def cleanup(self):
        """After a case that stopped half way: the launcher ends its own
        session at TERM."""
        if self.running and "launcher" in self.pids():
            self.g.run("kill %d" % self.pids()["launcher"])
        if self.running:
            try:
                self.until(lambda: self.g.run("[ -e %s/rc ]" % X)[0] == 0, "end", 100)
            except Stop:
                self.note("FAIL", "cleaning up", "the launcher doesn't end at TERM")
        self.running = False

    # -- the cases

    def begin(self):
        method = self.g.out("sysctl -n machdep.bootmethod")
        self.check(method == self.boot.upper(), "machdep.bootmethod is " + self.boot.upper(), method)
        # Nothing of the system's own on the console during the pictures.
        self.g.run("service syslogd stop; sysctl kern.consmute=1")
        self.until(lambda: self.g.run("[ -e %s/drawn ]" % X)[0] == 0, "caller on ttyv0", 60)

    def to_password(self):
        self.dialog("radio", "Which machine is this?")
        self.press("down")
        self.press("ret")
        return self.dialog("password", "The backup password")

    def fills_the_screen(self):
        p = self.shot("skin")
        size = tuple(int(n) for n in self.g.out(self.x_env + "xdotool getdisplaygeometry").split())
        self.check((p.w, p.h) == size, "the picture has X's size", "%dx%d, X %r" % (p.w, p.h, size))
        self.note("MEASURED", "the screen", "%dx%d" % (p.w, p.h))
        spots = {"bottom left": (3, p.h - 4), "bottom right": (p.w - 4, p.h - 4), "right edge": (p.w - 4, p.h * 3 // 20)}
        for name, at in spots.items():
            self.check(near(p.at(*at), GREY), "the skin fills the screen: " + name, "%r at %r" % (p.at(*at), at))

    def settings(self):
        out = self.g.out(self.x_env + "xset q")
        self.check(re.search(r"timeout:\s+0\s", out), "the screen saver is off", out[-600:])
        self.check(re.search(r"DPMS is Disabled|does not have the DPMS", out), "DPMS is off", out[-600:])
        out = self.g.run("sockstat -46l | grep -E '[:.]60[0-9][0-9] '")[1]
        self.check(not out, "nothing listens on TCP 6000 and up", out)
        display = self.x_env.split()[0]
        for who, cmd in (("root", "env -i PATH=/usr/local/bin HOME=/nonexistent %s xset q"),
                         ("another user", "su -m bkotest -c 'env -i PATH=/usr/local/bin HOME=/nonexistent %s xset q'")):
            rc, out = self.g.run(cmd % display)
            self.check(rc != 0 and "unable to open display" in out, "no cookie, no X for " + who, out[:200])

    def pointer(self):
        """Two pictures, the pointer moved between them."""
        size = [int(n) for n in self.g.out(self.x_env + "xdotool getdisplaygeometry").split()]
        spots, shots = [(60, size[1] * 3 // 4), (160, size[1] * 3 // 4)], []
        for s in spots:
            self.point(*s)
            time.sleep(0.2)
            shots.append((self.where(), self.shot("pointer")))
        for (x, y), _ in shots:
            self.check(shots[0][1].differs(shots[1][1], (x - 4, y - 4, x + 20, y + 24)),
                       "the pointer shows at %d,%d" % (x, y), "no change there")

    def consoles(self):
        self.q.press("ctrl", "alt", "f1")
        time.sleep(1.5)
        p = self.shot("ctrl-alt-f1")
        self.check(self.same(p, self.noted), "Ctrl+Alt+F1 shows the text console, with the launcher's note",
                   "differs in %r" % (p.differs(self.noted),))
        self.q.press("alt", "f9")
        time.sleep(1.5)
        self.skin_again("Alt+F9 shows the skin again")
        # As fast as a hand can do it: scfb draws nothing by itself, and the
        # launcher must not miss the switch.  Alt+F9 before the console is
        # there goes to X and does nothing.
        active = "vidcontrol -i active </dev/ttyv0"
        bad = []
        for i in range(12):
            self.q.press("ctrl", "alt", "f1")
            self.until(lambda: self.g.out(active) == "1", "console after Ctrl+Alt+F1", 5)
            time.sleep(0.2 + 0.03 * i)
            self.q.press("alt", "f9")
            self.until(lambda: self.g.out(active) == "9", "X's terminal after Alt+F9", 5)
            time.sleep(1.5)
            if not self.skin_again():
                bad.append(i)
        self.check(not bad, "12 quick looks at the console, and the skin is back after each", "not after %r" % bad)

    def skin_again(self, what=None):
        p = self.shot("alt-f9")
        ok = near(p.at(p.w - 4, p.h - 4), GREY) and near(p.at(3, p.h - 4), GREY)
        if what:
            self.check(ok, what, p.at(3, p.h - 4))
        return ok

    def fill_first(self, text):
        """Review, the focus on its first field: TEXT in place of what is
        there, then OK, with the second serial right.  What the skin sent
        for the first field."""
        self.q.press("ctrl", "a")
        text() if callable(text) else self.q.type(text)
        time.sleep(0.3)
        n = len(self.answers)
        self.press("ret", times=3)
        a = self.last_answer(n)
        self.until(lambda: self.read_log() or self.messages[-1].get("type") != "progress", "answer from bko-rescue")
        return a.get("typed", [None])[0]

    def case_flow(self):
        self.launch()
        self.ready()
        m = self.dialog("radio", "Which machine is this?")
        self.fills_the_screen()
        self.settings()
        self.pointer()
        self.consoles()
        self.press("down")
        self.press("ret")
        self.dialog("password", "The backup password")
        self.check(True, "keys reach the skin after the switch and back")
        self.q.type(PASSWORD)
        self.shot("password")
        self.press("ret")
        self.dialog("radio", "Which backup?")
        self.press("ret")
        m = self.dialog("menu", "Where each disk goes")
        ok = self.shot("disks").accents()
        if not ok:
            raise Stop("no control has the focus's ring on Disks")
        self.click(ok[-1])
        self.dialog("passphrase", "Passphrase 1 of 1", after=m["id"])
        self.check(True, "a click on the OK button")
        self.q.type(PASSPHRASE)
        self.press("ret")
        self.q.type(PASSPHRASE)
        self.press("ret")
        self.dialog("review", "Ready to restore")
        lengths = [a.get("secret") or a.get("secrets") for a in self.answers if a.get("secret") or a.get("secrets")]
        want = ["<%d chars>" % len(PASSWORD), ["<%d chars>" % len(PASSPHRASE)] * 2]
        self.check(lengths == want, "the secrets have the typed lengths", lengths)
        self.review()
        done = self.dialog("message", "The dry run of lovelace is done", secs=90)
        self.press("l")
        self.dialog("view")
        self.press("pgdn")
        self.shot("commands")
        self.press("esc")
        self.dialog("message", "The dry run of lovelace is done", after=done["id"] + 1)
        self.press("tab")
        self.press("ret")
        self.until(lambda: self.read_log() or (self.messages and self.messages[-1].get("type") == "bye"), "bye")
        time.sleep(1.5)
        self.shot("end-screen")
        for tty in ("ttyv8", "ttyv0"):
            n = self.g.out("%s unread /dev/%s" % (HELPER, tty))
            self.check(n == "0", "no key waits to be read on " + tty, n + " bytes")
        self.press("t")
        self.ended(21)
        rc, out = self.g.run("%s check %s %s/skin.log" % (HELPER, self.run["dir"], RUN))
        self.check(rc == 0, "test_real_rescue.py's checks of the whole flow", out[-600:])

    def first_field(self, was, name="review-refused"):
        """Where Review's first field is now.  was: the boxes of the field
        and of the OK button when the dialog came.  A refusal's words make
        the card taller about its middle: the button goes down by as much
        as the field goes up."""
        ok = self.shot(name).accents()[-1]
        down = (ok[1] + ok[3] - was[-1][1] - was[-1][3]) // 2
        x0, y0, x1, y1 = was[0]
        return (x0, y0 - down, x1, y1 - down)

    def review(self):
        was = self.shot("review").accents()
        if len(was) != 2:
            raise Stop("Review shows no focused field and OK button: %r" % (was,))
        self.q.type("12.9GBvdx")
        self.press("ret")
        self.q.type("12.9GBvdc")
        self.press("ret")
        n = len(self.answers)
        self.press("ret")
        typed = self.last_answer(n).get("typed")
        self.check(typed == ["12.9GBvdx", "12.9GBvdc"], "the serials arrive as typed", typed)
        self.until(lambda: self.read_log() or self.messages[-1].get("type") == "refused", "refusal")
        time.sleep(0.4)
        # A refusal takes the focus from the field: a click brings it back.
        first = self.first_field(was)
        self.click(first)
        box = self.shot("review-clicked").accents()
        self.check(box and near(box[0], first), "a click on a field gives it the focus", box)
        typed = self.fill_first(SHIFTED)
        self.check(typed == SHIFTED, "capitals, digits and shifted signs arrive as typed", typed)
        self.click(first)
        typed = self.fill_first(lambda: self.q.press("h", hold=0.07))
        self.check(typed == "h", "a 100 ms press gives one character", typed)
        self.click(first)
        typed = self.fill_first(lambda: self.q.press("h", hold=1.5)) or ""
        self.check(set(typed) == {"h"} and len(typed) > 5, "a held key repeats", typed)
        self.note("MEASURED", "a key held for 1.5 s", "%d characters" % len(typed))
        self.click(first)
        self.layouts(first)
        self.fill_first("12.9GBvdb")

    def layouts(self, first):
        times = []

        def layout(*args):
            out = self.g.out(self.x_env + "sh -c 'time -p setxkbmap %s' 2>&1" % " ".join(args))
            times.append(re.search(r"real\s+([\d.]+)", out)[1])

        def both():
            self.q.type("yz-")
            layout("de", "nodeadkeys")
            self.q.type("yz-")
            layout("us")
            self.q.type("yz-")
        typed = self.fill_first(both)
        self.note("MEASURED", "y z - typed under us, de nodeadkeys, us, in one field", repr(typed))
        self.note("MEASURED", "setxkbmap took", ", ".join(t + " s" for t in times))
        self.click(first)
        if self.boot != "uefi":
            return    # no USB controller in that machine

        def plugged():
            layout("de", "nodeadkeys")
            self.q.cmd("device_add", driver="usb-kbd", bus="xhci.0", id="late")
            time.sleep(4)
            self.q.type("yz-")
        typed = self.fill_first(plugged)
        self.note("MEASURED", "y z - on a USB keyboard plugged in after setxkbmap de nodeadkeys", repr(typed))
        self.note("MEASURED", "keyboards X has then", self.g.run(
            "grep -c 'Adding extended input device.*type: KEYBOARD' %s/Xorg.log" % RUN)[1])
        self.q.cmd("device_del", id="late")
        time.sleep(1)
        self.click(first)
        typed = self.fill_first("yz-")
        self.note("MEASURED", "y z - on the first keyboard, that one unplugged again", repr(typed))
        layout("us")
        self.click(first)

    def case_reboot(self):
        boot = self.g.out("sysctl -n kern.boottime")
        self.launch(rescue="/usr/bin/false")
        self.ready()
        time.sleep(1.5)
        self.press("b")
        self.shot("asked")
        self.press("shift", "tab")
        self.shot("reboot-focused")
        self.press("ret")
        self.ended(20)
        now = self.g.out("sysctl -n kern.boottime")
        secs = [int(re.search(r"sec = (\d+)", b)[1]) for b in (boot, now)]
        self.check(abs(secs[0] - secs[1]) <= 5, "the launcher itself reboots nothing", "%s, %s" % (boot, now))

    def killed(self, which):
        self.launch()
        self.ready()
        self.to_password()
        self.q.type("hunter2")
        self.shot("typed")
        self.g.out("kill -KILL %d" % self.pid[which])
        self.ended(1)

    def case_killskin(self):
        self.killed("skin")

    def case_killx(self):
        self.killed("xorg")

    def case_crashx(self):
        """Xorg crashes with a typed secret in it: no core file.  First
        without the launcher's limit, to see that this guest writes one."""
        core = X + "/Xorg.core"
        self.g.out("sysctl kern.coredump=1 kern.corefile=%s/%%N.core" % X)
        for lib in ("ulimit() { :; }", ""):
            self.g.out("rm -f " + core)
            self.launch(lib=lib)
            self.ready()
            self.to_password()
            self.q.type("hunter2")
            self.g.out("kill -SEGV %d" % self.pid["xorg"])
            self.ended(1)
            there = self.g.run("ls -l " + core)
            if lib:
                self.note("MEASURED", "Xorg's core file without the launcher's limit", there[1])
                self.g.run("rm -rf " + shlex.quote(self.run["dir"]))
            else:
                self.check(there[0] != 0, "a crashed Xorg leaves no core file", there[1])
        self.g.run("rm -f " + core)

    def case_ctrlc(self):
        """The way out that the note on the console names."""
        self.launch(typed="^C")
        self.ready()
        self.to_password()
        self.q.press("ctrl", "alt", "f1")
        time.sleep(1.5)
        # An earlier case's Alt+F9 leaves the kernel thinking that a PS/2
        # keyboard's Alt is held (ui.md, "Leaving X by hand"): the screen
        # would show ^[^C.  A tap ends that.
        self.q.press("alt")
        self.q.press("ctrl", "c")
        self.ended(130)

    def case_xfail(self):
        self.launch(args="--driver " + {"bios": "scfb", "uefi": "vesa"}[self.boot])
        err = self.ended(1)
        self.check("Xorg" in err, "it names Xorg", err)

    def case_noframe(self):
        self.g.out("printf '#!/bin/sh\\nexec sleep 600\\n' >{0}/never; chmod +x {0}/never".format(X))
        self.launch(lib="FRAME_SECS=8", env="BKO_GUI_PYTHON=%s/never" % X)
        self.until(lambda: "skin" in self.pids(), "stand-in skin")
        time.sleep(2)
        p = self.shot("root")
        self.check(near(p.at(p.w // 2, p.h // 4), (0x1F, 0x29, 0x37)), "the root window has its colour", p.at(p.w // 2, p.h // 4))
        err = self.ended(1)
        self.check("drew nothing" in err, "it says that nothing was drawn", err)

    def launch_at(self, mode):
        """The launcher with an xorg.conf that also names a mode.  vesa takes
        it only when it doesn't ask the monitor for its own (NoDDC); scfb
        has only the firmware's."""
        self.launch(lib="""conf=$(xorg_conf vesa | awk '{ print }
            /Driver/ { print "Option \\"NoDDC\\" \\"true\\"" }
            /DefaultDepth/ { print "SubSection \\"Display\\"\\nDepth 24\\nModes \\"%s\\"\\nEndSubSection" }')
            xorg_conf() { echo "$conf"; }""" % mode)

    def case_small(self):
        if self.boot != "bios":
            self.note("MEASURED", "not run", "scfb has only the firmware's mode")
            return
        self.launch_at("800x600")
        self.ready()
        self.dialog("radio", "Which machine is this?")
        self.fills_the_screen()
        size = self.g.out(self.x_env + "xdotool getdisplaygeometry")
        self.check(size == "800 600", "X has the size asked for", size)
        self.g.out("kill %d" % self.pid["launcher"])
        self.ended(143)
        self.g.run("rm -rf " + shlex.quote(self.run["dir"]))
        self.launch_at("640x480")
        err = self.ended(1)
        self.check("smaller than 800x600" in err and "Error" not in err, "it says that the screen is too small, only that", err)

    def case_term(self):
        self.launch()
        self.ready()
        self.dialog("radio", "Which machine is this?")
        self.g.out("kill %d" % self.pid["launcher"])
        self.ended(143)

    def case_killlauncher(self):
        """A second start while the first one's Xorg and skin run on."""
        self.launch()
        self.ready()
        self.dialog("radio", "Which machine is this?")
        self.g.out("kill -KILL %d" % self.pid["launcher"])
        self.until(lambda: self.g.run("[ -e %s/rc ]" % X)[0] == 0, "end of the launcher")
        self.running = False
        rc, out = self.g.run(LAUNCHER)
        self.check(rc == 1 and "are: Xorg (pid %(xorg)d), the skin (pid %(skin)d)\n" % self.pid in out,
                   "a second start names what still runs, and ends", "%d: %s" % (rc, out))
        self.check(self.alive(self.pid["xorg"]) and self.alive(self.pid["skin"]), "both still run")
        self.skin_again("the skin is still on the screen")
        self.press("down")
        self.press("ret")
        self.dialog("password", "The backup password")
        self.check(True, "the first skin still works")
        # The end, by hand: the skin (bko-rescue ends with it), Xorg, and the
        # reader of X's terminal.
        for pid in (self.pid["skin"], self.pid["xorg"]):
            self.g.out("kill %d" % pid)
            self.until(lambda: not self.alive(pid), "end of pid %d" % pid, 70)
        self.g.run("kill $(ps -axo pid,args | awk '$2 == \"cat\" && $3 == \"/dev/ttyv8\" { print $1 }')")

    CASES = ("flow", "reboot", "killskin", "killx", "crashx", "ctrlc", "xfail", "noframe", "small", "killlauncher", "term")

    def go(self, only):
        try:
            self.begin()
            for name in only:
                self.case, self.running, self.run = name, False, None
                try:
                    getattr(self, "case_" + name)()
                except Stop as e:
                    self.note("FAIL", "stopped", e)
                    self.shot("stopped")
                if self.run:
                    self.cleanup()
                    self.keep_logs()
                    self.g.run("rm -rf " + shlex.quote(self.run["dir"]))
        except Stop as e:
            self.note("FAIL", "stopped", e)
        finally:
            self.g.close()
        return 1 if self.failed else 0


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("boot", choices=("bios", "uefi"))
    p.add_argument("--qmp", required=True)
    p.add_argument("--port", type=int, required=True)
    p.add_argument("--key", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--only", default=",".join(Tests.CASES))
    o = p.parse_args()
    only = o.only.split(",")
    if set(only) - set(Tests.CASES):
        p.error("--only: one or more of " + ",".join(Tests.CASES))
    return Tests(o).go(only)


if __name__ == "__main__":
    sys.exit(main())
