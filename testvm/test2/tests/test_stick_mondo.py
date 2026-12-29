"""bko-stick-mondo, the whole command (docs/design/mondo-guided.md, section 8): on a terminal (a
pty), with fake bko-mondo, bko-holt and bko-store, and fakes of lsblk, mount and the like.

The guide is the real bko-mondo-guide, but for its word `there`, which reads disks and has its own
tests.  One Python process (fixtures/stick-mondo/resident.py) runs the guide and the fakes: a run of the
command calls them about 190 times, and a start of Python for each call was nearly all the time that these
tests took.  Run(real=True) starts each program by itself.

The script is a copy in which only the lines with the places of things are changed, and the check for
root; in its library hard_reboot and hard_poweroff are replaced, since they would restart this machine,
and so is what looks for the stick.  Each call of a fake is written down.  What must hold for any run is
looked at after each one of them (Run.audit): nothing is written without the word ERASE, the hash is the
shown plan's, no disk with a backup and not the stick is named, no line is wider than 80 columns."""

import atexit
import copy
import errno
import fcntl
import functools
import json
import os
import py_compile
import re
import select
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tarfile
import tempfile
import termios
import threading
import time
import types
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_mondo_guide as mg  # noqa: E402
import test_stick_backup_stacks as stacks  # noqa: E402

GB, BASH, LIB, exe, function = mg.GB, stacks.BASH, stacks.LIB, stacks.exe, stacks.function
SCRIPT = LIB.parent / "bko-stick-mondo"
FAKES = Path(__file__).resolve().parent / "fixtures/stick-mondo/fakes.py"
RESIDENT = FAKES.with_name("resident.py")
NVME, SDA = "/dev/nvme0n1", "/dev/sda"
HELD = ("/dev/sdb", "/dev/sdc", "/dev/sdd")      # the backup's, another backup's, the stick
LINUX = sys.platform.startswith("linux")


def item(code, path="/home/ann/film.mkv", n=7, text="its data are damaged"):
    return {"code": code, "path": path, "path_hex": None, "set": n, "text": text}


def report(word, code=0, items=(), unlisted=0, **over):
    """A report of `bko-mondo check` or `unpack`, in the shape of a real one."""
    d = mg.fix("check-good.json" if word == "check" else "unpack-damaged.json")
    d.update(exit=code, incomplete={"items": list(items), "unlisted": unlisted}, generated=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()))
    d["notes"] = {"items": [], "unlisted": 0}
    d.update(over)
    return d


def room(fits, larger=None, remedy=None, i=1):
    d = mg.fix("check-good.json")["room"]
    d[i].update(fits=fits, larger_by_bytes=larger, remedy=remedy)
    return d


def error(code, text="the reason", exit_code=3, form="bko-mondo-error", **over):
    return dict({"format": form, "schema": 1, "exit": exit_code, "code": code, "text": text, "needs": None, "faults": None}, **over)


def events(*stages, code=0, failed=None, text="it broke", problems=None, begin=()):
    out = [{"event": "start", "format": "bko-holt-events", "schema": 1}]
    if problems:
        out.append({"event": "problems", "problems": problems})
    for s in stages:
        out += [{"event": "stage", "stage": s, "commands": 1}, {"event": "stage_done", "stage": s, "secs": 1, "checked": True}]
    out += [{"event": "stage", "stage": s, "commands": 1} for s in begin]
    if failed:
        out += [{"event": "stage", "stage": failed, "commands": 1}, {"event": "failed", "stage": failed, "code": "cmd_failed", "text": text}]
    out.append({"event": "end", "exit": code, "stopped": False, "secs": 1})
    return "".join(json.dumps(x) + "\n" for x in out)


# The start of a program that the resident process runs; for sh, whose start is quicker than bash's.  9 is a pipe for the
# answer; 6 is its other end, which can be opened since the pipe comes from a here-document (in a shell that makes a file for
# one, the program starts by itself).  7 and 8 are the program's input and output: 0 and 1 are something else while sh writes
# the line and reads the answer.  The line says who asks, which program it is, and the test's folder.  A worker first says that
# it has the call; 6 is closed then, so that the wait ends with the worker.
CLIENT = """exec 7<&0 8>&1 9<<end
-
end
if [ -p /dev/fd/9 ] && kill -0 %d 2>/dev/null; then
    exec 6<>/dev/fd/9
    read -r rc <&9
    printf '%%s\\n' "$$ %s %s" >'%s' && read -r rc <&6
    exec 6>&-
    read -r rc <&9
    [ "${rc:-real}" = real ] || exit "$rc"
fi
exec 7<&- 8>&- 9<&-
"""


class Resident:
    """The process that runs the guide and the fakes, and the programs that it has: each compiled once."""

    lock = threading.Lock()
    home = None

    @classmethod
    def has(cls, name, text):
        """The name and the bytecode of a program: "fake", or "guide-N" for each text of the guide."""
        with cls.lock:
            if cls.home is None:
                cls.home = Path(tempfile.mkdtemp(prefix="bsm-resident-"))
                cls.known = {}
                os.mkfifo(cls.home / "fifo", 0o600)
                cls.p = subprocess.Popen([sys.executable, "-I", str(RESIDENT), str(cls.home)], stdin=subprocess.PIPE,
                                         env={"LC_ALL": "C.UTF-8", "PATH": "/usr/bin:/bin"}, start_new_session=True)
                atexit.register(cls.end)
            if text not in cls.known:
                kind = name if name == "fake" else "%s-%d" % (name, len(cls.known))
                (cls.home / (kind + ".py")).write_text(text)
                py_compile.compile(str(cls.home / (kind + ".py")), str(cls.home / (kind + ".new")), doraise=True)
                os.rename(cls.home / (kind + ".new"), cls.home / (kind + ".pyc"))
                cls.known[text] = kind, (cls.home / (kind + ".pyc")).read_bytes()
            return cls.known[text]

    @classmethod
    def end(cls):
        cls.p.stdin.close()
        cls.p.wait()
        shutil.rmtree("%s.gone" % cls.home, True)


@functools.lru_cache(None)
def the_guide(changes):
    """The guide's text, with the places of things in the folder that it is in, and CHANGES."""
    guide = mg.GUIDE.read_text()
    for name, value in (("SYS_BLOCK", "sys"), ("DEV_DISK", "by-id"), ("UDEV_DATA", "udev"), ("MOUNTINFO", "mountinfo")):
        guide, n = re.subn(r'(?m)^%s = "[^"]*"$' % name, '%s = os.path.join(os.path.dirname(__file__), "%s")' % (name, value), guide)
        assert n == 1, name
    for a, b in changes:
        assert guide.count(a) == 1, a
        guide = guide.replace(a, b)
    return guide


class Run:
    """One run of the command, in a folder of its own.  REAL: each program is started by itself, without the resident process."""

    def __init__(self, test, rows=300, guide=(), numbers=(), prefix="bsm-", real=False):
        self.test, self.rows = test, rows
        self.t = t = Path(tempfile.mkdtemp(prefix=prefix))
        test.addCleanup(shutil.rmtree, t, True)
        self.p = self.fd = None
        test.addCleanup(self.kill)
        for d in ("bin", "usr/local/bin", "sys", "by-id", "udev", "run", "holt", "state"):
            (t / d).mkdir(parents=True)
        os.chmod(t / "run", 0o700)
        self.raw, self.out, self.at, self.erased, self.status = b"", "", 0, [], None
        self.said, self.auto, self.passed = {}, True, 0
        self.stick = "sdd"
        self.disks = mg.world()
        self.scan = mg.scan(*mg.three())
        self.layout = copy.deepcopy(mg.OLD)
        self.set("ram", True)
        self.set("dmesg", "[    1.000000] sdb: I/O error, long before\n")
        for name in ("lsblk", "blkid", "findmnt", "mount", "umount", "dmesg", "pvs", "systemctl", "sync", "udevadm"):
            os.symlink("../fake", t / "bin" / name)
        for name in ("bko-mondo", "bko-holt", "bko-store", "bko-stick-stacks"):
            os.symlink("../../../fake", t / "usr/local/bin" / name)
        self.program(t / "fake", "fake", FAKES.read_text(), 'exec %s -I -S %s/fake.pyc %s "$0" "$@"\n' % (sys.executable, t, t), real)
        self.copy_programs(tuple(guide), dict({"TICK": 1, "SLOW": 0}, **dict(numbers)), real)

    def program(self, path, name, text, start, real, first=""):
        """A Python program at PATH.  START: the line of sh that starts it by itself.  FIRST: what is looked at before."""
        kind, code = Resident.has(name, text)
        (self.t / (name + ".pyc")).write_bytes(code)
        client = CLIENT % (Resident.p.pid, kind, self.t, Resident.home / "fifo")
        exe(path, "#!/bin/sh\n" + first + ("" if real else client) + start)

    def copy_programs(self, changes, numbers, real):
        t, at = self.t, self.t / "usr/local/bin"
        places = {"HOLT": at / "bko-holt", "MONDO": at / "bko-mondo", "STORE": at / "bko-store", "GUIDE": at / "bko-mondo-guide",
                  "STACKSPY": at / "bko-stick-stacks", "RUN": t / "run", "RUNS": t / "run/stick-mondo", "TGT": t / "target",
                  "HOLT_RUN": t / "holt", "EFI": t / "efi", "UPTIME": t / "uptime", "KEYMAPS": t / "keymap"}
        text = SCRIPT.read_text()
        for name, value in places.items():
            text, n = re.subn(r"(?m)^%s=/?\S*$" % name, "%s=%s" % (name, value), text)
            assert n == 1, name
        for name, value in numbers.items():
            text, n = re.subn(r"(?m)^%s=\d+ " % name, "%s=%d " % (name, value), text)
            assert n == 1, name
        root = '[[ $EUID -eq 0 ]] || { echo "bko-stick-mondo: run it as root" >&2; exit 1; }\n'
        assert text.count(root) == 1
        exe(at / "bko-stick-mondo", text.replace(root, ""))
        (t / "uptime").write_text("100.00 200.00\n")
        lib = LIB.read_text()
        for name, body in (("hard_reboot", 'echo reboot >>"%s/ended"' % t), ("hard_poweroff", 'echo poweroff >>"%s/ended"' % t),
                           ("live_medium", 'cat "%s/state/stick" 2>/dev/null' % t)):
            lib = lib.replace(function(lib, name, "bko-stick-lib"), "%s() { %s; }\n" % (name, body))
        assert "read -r -a words 2>/dev/null </proc/cmdline " in lib
        lib = lib.replace("/proc/cmdline", str(t / "cmdline"))
        (t / "cmdline").write_text("BOOT_IMAGE=/casper/vmlinuz quiet\n")
        assert "sysrq-trigger\n" not in re.sub(r"(?m)^#.*\n", "", lib)
        (at / "bko-stick-lib").write_text(lib)
        self.program(at / "bko-mondo-guide", "guide", the_guide(changes), 'exec %s -I %s/guide.pyc "$@"\n' % (sys.executable, t), real,
                     first='[ "$1" != there ] || exec "%s/fake" "$@"\n' % t)

    # ---- the state that the fakes read

    def set(self, name, value):
        p = self.t / "state" / name
        p.write_text(value if isinstance(value, str) else json.dumps(value))

    def says(self, word, *answers):
        """What the fake says to WORD: the first time, the second, and so on; the last one for good.  Each a document, or
        (exit code, text or document), or a dict with `exit`, `out`, `err`, `sleep`, `then` (state to change)."""
        out = []
        for a in answers:
            if isinstance(a, tuple):
                a = {"exit": a[0], "out": a[1]}
            elif "format" in a:
                a = {"exit": a.get("exit", 0), "out": a}
            out.append(a)
        self.said[word] = out

    def world(self):
        """Writes the disks down.  Can be called while the command runs."""
        if self.stick:
            self.set("stick", "/dev/%s1\n" % self.stick)
        elif (self.t / "state/stick").exists():
            (self.t / "state/stick").unlink()
        shutil.rmtree(self.t / "sys")
        for link in (self.t / "by-id").iterdir():
            link.unlink()
        for d in self.disks:
            name = d["name"][5:]
            (self.t / "sys" / name / "device").mkdir(parents=True)
            if d["serial"]:
                (self.t / "sys" / name / "device/serial").write_text(d["serial"] + "\n")
                os.symlink("/nowhere/" + name, self.t / "by-id" / ("wwn-" + d["serial"]))
        self.set("disks", self.disks)

    # ---- the terminal

    def start(self, *args, shell=False):
        self.world()
        self.set("scan", self.scan)
        self.set("layout", self.layout)
        self.set("systems", mg.fix("systems.json"))
        self.set("plan", json.loads((mg.SCENARIOS / "app-lovelace-bystander/13/stdout").read_text()))
        self.set("said", self.said)
        for word in ("check", "unpack"):
            self.set("report-" + word, report(word))
        env = {"PATH": "%s:/usr/bin:/bin:/usr/sbin:/sbin" % (self.t / "bin"), "TERM": "dumb", "HOME": str(self.t)}
        self.fd, slave = os.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", self.rows, 80, 0, 0))
        # setsid -c makes the pty the terminal that Ctrl-C comes from.
        program = [BASH, "--norc", "--noprofile"] if shell else [str(self.t / "usr/local/bin/bko-stick-mondo"), *args]
        self.p = subprocess.Popen(["setsid", "-c", *program], stdin=slave, stdout=slave,
                                  stderr=slave, env=env, cwd=self.t)
        os.close(slave)
        return self

    def read(self, timeout):
        if self.fd is None or not select.select([self.fd], [], [], timeout)[0]:
            return False
        try:
            b = os.read(self.fd, 65536)
        except OSError as e:
            if e.errno != errno.EIO:
                raise
            b = b""
        self.raw += b
        self.out += b.decode("utf-8", "replace")
        if not b:
            os.close(self.fd)
            self.fd = None
        return True

    # Two questions that say nothing by themselves: most tests have them answered with Enter.
    NOTHING = re.compile(r"No damage was found\.(?:(?!\n> )[\s\S])*?Press Enter to go on, or type q to stop\.\r?\n> |"
                         r"Enter: end   l: save the logs\r?\n> ")

    def pass_by(self):
        m = self.NOTHING.search(self.out, self.passed) if self.auto else None
        if m:
            self.passed = m.end()
            self.type("\n")

    def expect(self, text, timeout=60, pattern=None):
        """Waits for TEXT after what was found last, whatever its line breaks are."""
        pattern = re.compile(pattern or r"\s+".join(re.escape(w) for w in text.split()))
        end = time.monotonic() + timeout
        while True:
            m = pattern.search(self.out, self.at)
            if m:
                self.at = m.end()
                return self
            if self.fd is None or time.monotonic() > end:
                self.test.fail("%r didn't come.  The last of the screen:\n%s\nThe last of the log:\n%s" % (
                    text, self.out[self.at:][-3000:], self.log()[-3000:]))
            self.read(0.2)
            self.pass_by()

    def send(self, text):
        self.prompt()
        if text == "ERASE":
            self.erased.append(len(self.calls()))
        return self.type(text + "\n")

    def prompt(self):
        """Waits for the "> " of a question, which is alone at the start of its line."""
        return self.expect("> ", pattern=r"(?m)^> ")

    def type(self, text):
        os.write(self.fd, text.encode())
        return self

    def go(self, *steps):
        """STEPS: what to wait for, and the answer to it (None: no answer), one after the other."""
        self.test.assertEqual(len(steps) % 2, 0, steps)
        for wait, answer in zip(steps[::2], steps[1::2]):
            self.expect(wait)
            if answer is not None:
                self.send(answer)
        return self

    def wait(self, timeout=60):
        """The exit status, when the command has ended."""
        end = time.monotonic() + timeout
        while self.p.poll() is None:
            self.read(0.05)
            self.pass_by()
            if time.monotonic() > end:
                self.test.fail("it doesn't end:\n" + self.out[-3000:])
        self.status = self.p.returncode
        while self.fd is not None and self.read(0.2):
            pass
        self.audit()
        return self.status

    def hang_up(self):
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None

    def kill(self):
        if self.p and self.p.poll() is None:
            self.p.kill()
            self.p.wait()
        self.hang_up()

    # ---- what it did

    def calls(self, program=None, *words):
        """The calls of the fakes so far, as lists of words; of PROGRAM, with all of WORDS in them."""
        try:
            lines = (self.t / "calls").read_text().splitlines()
        except FileNotFoundError:
            return []
        out = [json.loads(x) for x in lines]
        return [c for c in out if program in (None, c[0]) and all(w in c for w in words)]

    @property
    def w(self):
        return max((self.t / "run/stick-mondo").glob("[0-9]*"), key=lambda p: p.stat().st_mtime_ns)

    def log(self):
        return (self.w / "run.log").read_text()

    def result(self):
        return (self.w / "RESULT").read_text().split("\n")[:4]

    def ended(self):
        p = self.t / "ended"
        return p.read_text().split() if p.exists() else []

    def writes(self):
        """What was written, one word each: the stage of each `load --commit`, and unpack."""
        out = []
        for c in self.calls():
            if c[0] == "bko-holt" and "--commit" in c:
                out.append(c[c.index("--only" if "--only" in c else "--through") + 1])
            elif c[:2] == ["bko-mondo", "unpack"]:
                out.append("unpack")
        return out

    def as_in_the_image(self, text):
        """TEXT with the run folders and the programs where they are in the image: how long the name of this test's own folder
        is says nothing about the command's lines."""
        return text.replace(str(self.t / "run/stick-mondo"), "/run/backotter/stick-mondo").replace(str(self.t / "usr"), "/usr")

    def audit(self):
        t, calls = self.test, self.calls()
        # Once a restore has failed, no screen of a second try says that nothing was erased.
        tried = self.out.find("THE RESTORE DIDN'T FINISH")
        t.assertNotRegex(self.out[tried:] if tried >= 0 else "", r"Nothing\s+(was|is)\s+(erased|changed)")
        for line in re.split(r"[\r\n]+", self.as_in_the_image(self.out)):
            t.assertLessEqual(mg.g.width(line), 80, line)
            t.assertTrue(line.isprintable(), repr(line))
        loads = [(i, c) for i, c in enumerate(calls) if c[:2] == ["bko-holt", "load"]]
        plans, options = {}, None
        for i, c in loads:
            stage = [x for x in ("--only", "--through") if x in c]
            own = [x for n, x in enumerate(c) if x not in ("--only", "--through", "--expect-plan", "--commit", "--json")
                   and c[n - 1] not in ("--only", "--through", "--expect-plan")]
            if "--commit" not in c:
                t.assertEqual(stage, [], c)
                plans[i], options = c, own
                continue
            # No other option than those of the last plan, but where the start entry failed and isn't wanted any more.
            if options and own != options:
                t.assertEqual((own, stage), (options + NO_ENTRY, ["--only"]))
                t.assertIn(c[c.index("--only") + 1], ("boot", "close"))
            if c[c.index(stage[0]) + 1] == "close":
                continue
            # The word was typed after the last plan before the erase, and the hash is that plan's.  The next step has the
            # hash of a plan that was made after the erase.
            last = max(n for n in plans if n < i)
            erase = max(n for n, c in loads if n <= i and "partition" in c)
            t.assertTrue([n for n in self.erased if max(n for n in plans if n < erase) < n <= erase], "written without the word ERASE: %s" % c)
            if "boot" not in c:
                t.assertEqual(c[c.index("--expect-plan") + 1], "%064x" % (last + 1), c)
                t.assertTrue(last > erase or i == erase, c)
        for i, c in enumerate(calls):
            if c[:2] == ["bko-mondo", "unpack"]:
                t.assertTrue(self.erased and i >= self.erased[0])
            for held in HELD if c[0] == "bko-holt" else ():
                disk = next((d for d in self.disks if d["name"] == held), None)
                t.assertFalse([x for x in c if held in x or disk and disk["serial"] in x], c)


NO_ENTRY = ["--no-nvram", "--removable"]
START = ("Press Enter to go on", "")
LAYOUT = (*START, "Is this the computer you want back?", "y", "Type accept to go on:", "accept")
DISK = ("goes onto: 1-2", "2", "Choose 1-2:", "1")
GOOD = (*LAYOUT, *DISK)
ERASE = ("Type ERASE to go on:", "ERASE")
ALL = ["partition", "mount", "unpack", "boot", "close"]
LOST = "/etc/shadow"
AGAIN = "A disk may have changed since the last search, so the disks are searched again."
READ_AGAIN = "The whole backup is read again after that."
IN_CASE = "it searches the disks for backups first, in case /dev/nvme0n1 is another disk now."


class Base(unittest.TestCase):

    def setUp(self):
        if not (BASH and LINUX and shutil.which("setsid")):
            self.skipTest("needs Linux, bash and setsid")

    def run_of(self, *steps, setup=None, args=(), **over):
        r = Run(self, **over)
        if setup:
            setup(r)
        return r.start(*args).go(*steps)

    def stopped(self, r, code=1, say="Stopped. Nothing was changed."):
        """It ended, and no fake was called with --commit."""
        r.expect(say)
        self.assertEqual(r.wait(), code)
        self.assertEqual([c for c in r.calls() if "--commit" in c or c[:2] == ["bko-mondo", "unpack"]], [])
        self.assertEqual((r.ended(), r.result()[0]), ([], "STOPPED"))
        return r

    def restored(self, r, code=0, writes=ALL):
        self.assertEqual(r.wait(), code, r.out[-3000:])
        self.assertEqual(r.writes(), writes)
        self.assertEqual(r.result()[0], "PARTLY" if code == 5 else "RESTORED")
        return r


class TheWholeWay(Base):

    def test_a_usual_run(self):
        """One question after the other, and then the programs in their order."""
        r = self.restored(self.run_of(*GOOD, *ERASE, "Enter: start it", "", real=True))
        self.assertEqual(r.ended(), ["reboot"])
        steps = ["Looking for Mondo backups", "Backup of alder", "Mondo didn't write down everything", "goes onto",
                 "Reading the whole backup", "No damage was found", "THIS DISK WILL BE ERASED", "Restoring.", "RESTORED: alder"]
        self.assertEqual(sorted(steps, key=r.out.index), steps)
        for x in ("erase the disk", "make partitions and file systems", "copy the files", "make the system start", "close the disks"):
            self.assertRegex(r.out, r"\[done\]  %s +\d+ s" % x)
        # The first plan is made before the long read, the second one after it, and the third one after the erase.
        words = [" ".join([c[1], *(c[c.index(x) + 1] for x in ("--only", "--through") if x in c)]) for c in r.calls() if c[0] in ("bko-mondo", "bko-holt")]
        at = words.index("check")
        self.assertEqual((words[at - 1], words[at + 1:at + 5], words.count("load")),
                         ("load", ["load", "load partition", "load", "load mount"], 3))
        self.assertEqual(r.calls("bko-holt", "--only", "boot")[0].count("--expect-plan"), 0)
        first = r.calls("bko-holt", "--only", "partition")[0]
        self.assertEqual(first[2:], [str(r.w / "layout.json"), "--map", "vda=/dev/disk/by-id/wwn-50026B", "--only-disk",
                                     "/dev/disk/by-id/wwn-50026B", "--erase", "/dev/disk/by-id/wwn-50026B", "--fit", "vda=fill",
                                     "--only", "partition", "--expect-plan", first[-3], "--commit", "--json"])
        unpack = r.calls("bko-mondo", "unpack")[0]
        self.assertEqual(unpack[2:], ["--layout", str(r.w / "layout.json"), *["--media", "/run/bko-store/mondo/iso/0", "--media",
                                      "/run/bko-store/mondo/iso/1", "--media", "/run/bko-store/mondo/iso/2"], "--json"])

    def test_the_stick_isnt_searched_and_other_mounts_are_closed(self):
        r = self.restored(self.run_of(*GOOD, *ERASE, "Enter: start it", "m"))
        self.assertEqual(r.calls("bko-store", "scan"), [["bko-store", "scan", "--mondo", "--exclude-disk", "/dev/sdd"]])
        kept = ["/run/bko-store/mondo/iso/%d" % i for i in range(3)]
        self.assertEqual([c[1:] for c in r.calls("bko-store", "release")], [
            ["release", "--base", "/run/bko-store"], ["release", "--mondo", *[x for k in kept for x in ("--keep", k)]], ["release", "--mondo"]])

    def test_the_backup_is_let_go_of_before_the_last_screen(self):
        """The person unplugs its disk, and only then presses Enter."""
        r = self.run_of(*GOOD, *ERASE, "Unplug the backup's disk", None)
        r.expect("Enter: start it")
        self.assertEqual(r.calls()[-1], ["bko-store", "release", "--mondo"])
        n = len(r.calls())
        r.send("")
        self.restored(r)
        self.assertEqual(len(r.calls()), n)

    def test_the_run_folder(self):
        """Everything is in the logs: the screens, the commands, the answers, how each ended.  Only root can read them."""
        r = self.restored(self.run_of(*GOOD, *ERASE, "Enter: start it", "m"))
        self.assertEqual(r.ended(), [])
        names = {p.name for p in r.w.iterdir()}
        self.assertLessEqual({"run.log", "found.json", "layout.json", "layout.txt", "check.json", "check.txt", "plan.json", "plan.txt",
                              "disks-shown.json", "unpack.json", "unpack.txt", "bko-holt-log", "dmesg.txt", "lsblk-start.txt",
                              "lsblk-end.txt", "options", "RESULT"}, names)
        self.assertNotIn("pipe", names)
        for p in [r.w, *r.w.rglob("*")]:
            self.assertEqual(p.stat().st_mode & 0o077, 0, p)
        self.assertEqual(r.result(), ["RESTORED", "", "the end", NVME])
        log = r.log()
        for x in ("THIS DISK WILL BE ERASED", "answer: accept", "answer: ERASE", "'--expect-plan'", "exit 0 after", "[done]  copy the files"):
            self.assertIn(x, log)
        self.assertNotIn("37%", log)
        self.assertNotRegex(log, r"[\x00-\x08\x0b-\x1f]")

    def test_not_everything_was_restored(self):
        """Files that weren't saved: told, and exit 5."""
        lost = item("not_in_set", LOST, 3, "it is listed, and isn't in the set")
        r = self.run_of(*GOOD, setup=lambda r: (r.says("check", report("check", 4, [lost])), r.says("unpack", report("unpack", 4, [lost]))))
        r.go(*ERASE, "Enter: start it", "p")
        self.restored(r, 5)
        self.assertEqual(r.ended(), ["poweroff"])
        self.assertIn("1 file wasn't saved when the backup was made", r.out)

    def test_uefi(self):
        def setup(r):
            r.layout = mg.fix("layout-ext4-uefi.json")
            (r.t / "efi").mkdir()
        r = self.restored(self.run_of(*START, "want back?", "y", "Type accept", "accept", "goes onto", "2", "Leave the new room", "1",
                                      *ERASE, "Enter: start it", "", setup=setup))
        self.assertNotIn("WARNING: the old computer started", r.out)
        self.assertEqual(r.calls("bko-stick-stacks")[0][1:], ["esp-unmounted", str(r.w / "plan.txt"), str(r.t / "target")])

    UEFI = (*LAYOUT[:4], "Go on all the same?", "y", "Type accept", "accept", "goes onto", "2", "Leave the new room", "1")

    def test_a_uefi_system_on_a_computer_that_was_started_with_bios(self):
        """No start entry can be made then.  So it is restored without one, and says so before the erase and at the end."""
        r = self.run_of(*self.UEFI, setup=lambda r: setattr(r, "layout", mg.fix("layout-ext4-uefi.json")))
        r.go("This computer's firmware can't be written to now, so no start entry is made in it.", None, *ERASE,
             "No start entry was made in this computer's firmware.", None, "Enter: start it", "m")
        self.restored(r)
        self.assertIn("If you go on, BackOtter can't make a start entry in this", r.out)
        for c in r.calls("bko-holt", "--commit"):
            self.assertLessEqual(set(NO_ENTRY), set(c))
        self.assertEqual(r.calls("bko-holt", "partition")[0][3:-6], (r.w / "options-2").read_text().split("\n")[:-1])

    def test_a_uefi_system_whose_start_entry_cant_be_made(self):
        """The firmware refuses it only at the boot step: the person can go on without the entry."""
        no = dict(exit=1, out=events(code=1, failed="boot", text="efibootmgr failed").replace('"cmd_failed"', '"efi_vars"'))

        def setup(r):
            r.layout = mg.fix("layout-ext4-uefi.json")
            (r.t / "efi").mkdir()
            r.says("boot", no, {})
        r = self.run_of(*LAYOUT, "goes onto", "2", "Leave the new room", "1", *ERASE, "Do it without a start entry", "5", "You typed: 5", "4",
                        "No start entry was made in this computer's firmware.", None, "Enter: start it", "m", setup=setup)
        self.restored(r, writes=["partition", "mount", "unpack", "boot", "boot", "close"])
        boots = [c[3:] for c in r.calls("bko-holt", "boot")]
        self.assertEqual([[x for x in c if x in NO_ENTRY] for c in boots], [[], NO_ENTRY])
        self.assertEqual([x for x in r.calls("bko-holt", "close")[0] if x in NO_ENTRY], NO_ENTRY)
        # Not for another failure, and not for a system that starts with BIOS.
        other = dict(exit=1, out=events(code=1, failed="boot"))
        for layout, answer in (("layout-ext4-uefi.json", other), (None, no)):
            def setup2(r, layout=layout, answer=answer):
                if layout:
                    r.layout = mg.fix(layout)
                    (r.t / "efi").mkdir()
                r.says("boot", answer)
            r = self.run_of(*LAYOUT, "goes onto", "2", "1-2:", "1", *ERASE, "Choose 1-3:", "3", "p: power off", "m", setup=setup2)
            self.assertEqual(r.wait(), 2)
            self.assertNotIn("without a start entry", r.out)

    def test_what_the_boot_step_warned_of(self):
        """It is on the last screen and in the logs, and the restore is still a whole one."""
        warned = events("boot").replace('{"event": "stage_done"', "".join(
            json.dumps({"event": "warning", "stage": "boot", "n": 2, "source": "cmd", "text": x}) + "\n" for x in ("no room for a second kernel", "b")
        ) + '{"event": "stage_done"')
        r = self.run_of(*GOOD, *ERASE, "The step that makes the system start gave 2 warnings:", None, "- no room for a second kernel", None,
                        "Enter: start it", "m", setup=lambda r: r.says("boot", dict(out=warned)))
        self.restored(r)
        self.assertEqual((r.w / "warnings.txt").read_text(), "no room for a second kernel\nb\n")
        self.assertIn("warning: no room for a second kernel", r.log())

    def test_the_checks_result_waits_for_enter(self):
        """On 24 lines the question about the erase would push it off the screen."""
        r = Run(self, rows=24)
        r.auto = False
        r.start()
        for key in ("", "y", "accept", "2", "1"):
            while r.expect("", pattern=r"-- Enter: the rest[^\n]*-- |(?<=\n)> ").out[:r.at].endswith("-- "):
                r.type("\n")
            r.type(key + "\n")
        r.expect("No damage was found.").expect("Press Enter to go on, or type q to stop.").prompt()
        time.sleep(1)
        r.read(0)
        self.assertNotIn("THIS DISK WILL BE ERASED", r.out)
        self.stopped(r.type("q\n"))
        self.assertNotIn("THIS DISK WILL BE ERASED", r.out)

    def test_uefi_whose_efi_partition_wouldnt_be_mounted(self):
        for answer in ((0, "nvme0n1p1\n"), (1, "")):
            def setup(r):
                r.layout = mg.fix("layout-ext4-uefi.json")
                r.says("stacks", answer)
            r = self.run_of(*self.UEFI, setup=setup)
            self.stopped(r)
            self.assertEqual(r.calls("bko-mondo", "check"), [])

    def test_started_another_way_than_the_old_computer(self):
        r = self.run_of(*START, "want back?", "y", "WARNING: the old computer started with BIOS", None, setup=lambda r: (r.t / "efi").mkdir())
        self.stopped(r.go("Go on all the same?", "n"))

    def test_long_screens_come_a_page_at_a_time(self):
        r = self.run_of(rows=14).expect("-- Enter: the rest").type("\n").go(*LAYOUT).expect("-- Enter: the rest").type("\n")
        self.stopped(r.go("goes onto", "q"))
        # Nothing was lost between two pages.
        for line in ("  - the disk to restore onto.  Everything on it will be erased.", "  1. /dev/sda (Samsung SSD 870, 465.8G, serial S5Y1, SATA)",
                     "  /dev/sdf (SATA DOM, 7.5G, serial 3JV1): smaller than the old disk (16 GiB)"):
            self.assertEqual((r.out.count(line), r.log().count(line)), (1, 1), line)
        self.assertNotIn("-- Enter", r.log())


class NothingWithoutTheWord(Base):
    """Before the word ERASE nothing is written: test 1 of the design."""

    PLACES = {"start": (), "old computer": START, "guesses": LAYOUT[:4], "disk": LAYOUT, "room": (*LAYOUT, *DISK[:2]), "erase": GOOD}
    PROMPTS = {"start": START[0], "old computer": LAYOUT[2], "guesses": LAYOUT[4], "disk": DISK[0], "room": DISK[2], "erase": ERASE[0]}

    def at(self, place):
        r = self.run_of(*self.PLACES[place])
        return r.expect(self.PROMPTS[place])

    def test_q_at_every_question(self):
        for place in self.PLACES:
            self.stopped(self.at(place).send("q"))

    def test_the_end_of_the_input_at_every_question(self):
        for place in self.PLACES:
            r = self.at(place).prompt().type("\x04")
            self.stopped(r)
            self.assertIn("(the input ended)", r.result()[2])

    def test_ctrl_c_at_every_question(self):
        for place in self.PLACES:
            self.stopped(self.at(place).prompt().type("\x03"))

    def test_ctrl_c_while_the_backup_is_read(self):
        r = self.run_of(*GOOD, setup=lambda r: r.says("check", dict(sleep=30, out=report("check"))))
        self.stopped(r.expect("37%").type("\x03"))

    def test_the_terminal_goes_away(self):
        """Before the word it is an end, as a closed SSH session is."""
        r = self.at("erase").prompt()
        r.hang_up()
        self.assertEqual(r.wait(), 1)
        self.assertEqual((r.writes(), r.result()[0]), ([], "STOPPED"))

    def test_wrong_words_then_the_right_one(self):
        r = self.at("erase")
        for word in ("", "erase", "yes", "y", "Erase", "ERASE.", "ERAS", "ERASE ERASE", "accept", "\x1b[2JERASE"):
            n = len(r.calls())
            r.prompt().type(word + "\n").expect("Nothing was erased. Type ERASE in capital letters, or q to stop:")
            self.assertEqual(r.writes(), [])
            self.assertEqual(len(r.calls()), n)
        self.restored(r.send("ERASE").go("Enter: start it", "m"))
        self.assertIn("You typed: yes", r.out)

    def test_wrong_words_at_the_other_questions(self):
        r = self.run_of(*START, "want back?", "perhaps", "You typed: perhaps", "y", "Type accept", "yes", "You typed: yes", "accept",
                        "goes onto", "3", "You typed: 3", "2", "Choose 1-2:", "9", "You typed: 9", "1", ERASE[0], "q")
        self.stopped(r)

    def test_keys_of_a_long_wait_are_no_answer(self):
        """What was typed while the backup was read doesn't answer the question after it."""
        r = self.run_of(*GOOD, setup=lambda r: r.says("check", dict(sleep=30, out=report("check"))))
        r.expect("37%").type("ERASE\nERASE\n")
        time.sleep(2.5)
        r.set("go", "1")
        r.expect(ERASE[0]).prompt()
        time.sleep(1)
        self.assertEqual(r.writes(), [])
        self.stopped(r.type("q\n"))
        self.assertNotIn("answer: ERASE", r.log())

    def test_what_was_typed_ahead_is_no_answer(self):
        """All answers in one go, before their questions are on the screen: only the first one counts."""
        for ahead in ("1\nERASE\nERASE\n", "1\n\x04ERASE\n", "1\n\x04\x04\nERASE\n"):
            r = self.run_of(*GOOD[:-2], "Choose 1-2:", None).prompt().type(ahead)
            r.expect(ERASE[0]).prompt()
            time.sleep(1)
            r.read(0)
            self.assertEqual(r.writes(), [])
            self.stopped(r.type("q\n"))
            self.assertNotIn("answer: ERASE", r.log())
        r = self.run_of(rows=14).expect("-- Enter: the rest").type("\n" * 9)
        r.expect("Press Enter to go on, or type q to stop.").prompt()
        time.sleep(1)
        r.read(0)
        self.assertNotIn("Looking for Mondo backups", r.out)
        self.stopped(r.type("q\n"))

    def test_the_command_looks_at_the_words_itself(self):
        """A guide that takes another word erases nothing: the command has the words too."""
        for name, steps in (("ERASE", GOOD), ("ACCEPT", LAYOUT[:4]), ("DAMAGED", GOOD)):
            old = getattr(mg.g, name)
            line = '\n%s = "%s"\n' % (name, old)
            r = self.run_of(*steps, guide=[(line, line.replace('"%s"' % old, '"yes"'))],
                            setup=lambda r: name == "DAMAGED" and r.says("check", report("check", 4, [item("data_damaged")])))
            r.go("Type yes", "yes")
            self.stopped(r)

    def test_only_one_line_writes(self):
        """And that function refuses without the word."""
        text = SCRIPT.read_text()
        code = [x for x in text.splitlines() if "--commit" in x and not x.lstrip().startswith("#")]
        self.assertEqual(len(code), 1, code)
        f = function(text, "writing", "bko-stick-mondo")
        self.assertIn(code[0], f)
        head = 'ERASE=ERASE LAYOUT=l LOAD=(-x) HOLT=holt\ndie() { echo "die: $*"; exit 1; }\nfresh() { :; }\ntool() { echo "ran: $*"; }\n'
        for typed, writing, args, ran in (
                ("", "no", "partition step --only partition", False), ("erase", "yes", "partition step --only partition", False),
                ("ERASE", "no", "partition step --only partition", False), ("", "yes", "make step --through mount", False),
                ("", "no", "boot step --only boot", False), ("", "no", "close quiet --only close --only partition", False),
                ("", "no", "close quiet --only close", True), ("ERASE", "yes", "partition step --only partition", True)):
            r = subprocess.run([BASH, "-c", head + f + "TYPED=%s WRITING=%s\nwriting %s" % (typed, writing, args)], capture_output=True, text=True)
            self.assertEqual("ran: " in r.stdout, ran, (args, r.stdout, r.stderr))

    def test_nothing_else_writes_to_a_disk(self):
        """The command has no program that writes to a disk but bko-holt and bko-mondo, but for the mount that saves the logs."""
        code = "\n".join(x for x in SCRIPT.read_text().splitlines() if not x.lstrip().startswith("#"))
        for x in ("mkfs", "wipefs", "sgdisk", "sfdisk", "dd ", "blkdiscard", "/dev/tcp", "curl", "wget", "ssh "):
            self.assertNotIn(x, code)
        self.assertEqual(code.count("rw,"), 1)
        self.assertEqual([x.strip() for x in code.splitlines() if "$TGT" in x and "mkdir" not in x], [
            'if findmnt -rn "$TGT" >/dev/null 2>&1; then', 'run umount --recursive "$TGT"',
            """x=$("$STACKSPY" esp-unmounted "${PLAN%.json}.txt" "$TGT" 2>>"$LOG") || die "bko-holt's plan couldn't be looked at\""""])


class Finding(Base):

    def test_nothing_there_then_connected(self):
        r = self.run_of(*START, "No Mondo backup was found", "", setup=lambda r: r.says("scan", mg.scan(), mg.scan(*mg.three())))
        r.expect("want back?").send("q")
        self.stopped(r)
        self.assertEqual(len(r.calls("bko-store", "scan")), 2)

    def test_what_cant_be_restored(self):
        r = self.run_of(*START, "No Mondo backup was found", "?", "This version can't restore:", None, "-- Enter: back --", None,
                        setup=lambda r: r.says("scan", mg.scan())).type("\n").go("No Mondo backup was found", "q")
        self.stopped(r)

    def test_a_missing_disc(self):
        r = self.run_of(*START, "This backup isn't complete.", "q", setup=lambda r: r.says("scan", mg.scan(*mg.three()[:2])))
        self.stopped(r)

    def test_discs_and_one_drive(self):
        r = self.run_of(*START, "Copy each disc to a file", "q", setup=lambda r: r.says("scan", mg.scan(mg.disc(0, 1, False))))
        self.stopped(r)

    def test_two_backups(self):
        """The other one's disk stays held back, and only the chosen one is mounted."""
        def setup(r):
            r.scan = mg.scan(*mg.three(), *mg.three(3, device="/dev/sdc1", folder="/old", hostname="birch", serial="other"))
            r.disks[3].update(tran="sata")
        r = self.run_of(*START, "Which one?", "1", *LAYOUT[2:], "a Mondo backup", None, setup=setup)
        r.go("goes onto: 1-2", "q")
        self.stopped(r)
        keep = r.calls("bko-store", "release", "--mondo")[0]
        self.assertEqual(keep[4::2], ["/run/bko-store/mondo/iso/%d" % i for i in range(3)])

    def test_the_search_fails(self):
        r = self.run_of(*START, setup=lambda r: r.says("scan", dict(exit=1, out="", err=["bko-store: it is broken"])))
        r.expect("the disks couldn't be searched: bko-store: it is broken")
        self.stopped(r)

    def test_text_from_the_backup_is_harmless(self):
        nasty = "x\x1b[2J\x07\r\n\x9b1m\u202e" + "y" * 200

        def setup(r):
            for m in r.scan["media"]:
                m.update(hostname=nasty, label=nasty)
            r.layout["layout"]["host"]["hostname"] = nasty
            r.layout["layout"]["mondo"]["open"][0].update(what=nasty, code="other")
            r.disks[0]["children"][0]["label"] = nasty
            r.says("check", dict(out=report("check", 4, [item("data_damaged", nasty, text=nasty)]), exit=4, err=["bko-mondo: " + nasty]))
        # Run.audit looks at each line.
        r = self.run_of(*GOOD, "Type damaged", "q", setup=setup)
        self.stopped(r)
        self.assertNotIn("\x1b", r.out)


class TheOldComputer(Base):
    """Steps 2 to 4 of the design's section 4: each code, and its screen."""

    def test_no(self):
        self.stopped(self.run_of(*START, "want back?", "n"))
        self.stopped(self.run_of(*START, "want back?", ""))

    def test_no_with_another_backup(self):
        """Then the list comes again."""
        r = self.run_of(*START, "Which one?", "1", "want back?", "n", "Which one?", "2", "want back?", "q",
                        setup=lambda r: setattr(r, "scan", mg.scan(*mg.three(), *mg.three(3, device="/dev/sdc1", folder="/old", serial="other"))))
        self.stopped(r)

    def test_a_system_that_isnt_supported(self):
        """Screen U.  The backup stays mounted, for the commands on it."""
        r = self.run_of(*START, "BackOtter can't make this computer again.", "", setup=lambda r: r.says("layout", mg.fix("refused-os.json")))
        self.stopped(r)
        self.assertNotIn(["bko-store", "release", "--mondo"], r.calls())
        self.assertTrue((r.t / "target").is_dir())
        self.assertIn("openSUSE", r.result()[1])

    def test_other_refusals_lead_to_the_same_screen(self):
        for code in ("luks", "zfs", "partition_image", "a_new_code"):
            self.stopped(self.run_of(*START, "BackOtter can't make this computer again.", "",
                                     setup=lambda r: r.says("layout", error(code))))
        r = self.run_of(*START, "The image lacks a program that this backup needs", "", setup=lambda r: r.says("layout", error("no_program")))
        self.stopped(r)

    def test_a_system_that_the_backup_doesnt_name(self):
        r = self.run_of(*START, "Which system was it?", "1", "want back?", "q",
                        setup=lambda r: r.says("layout", error("os_unknown"), r.layout))
        self.stopped(r)
        want = "os=" + mg.fix("systems.json")["systems"][0]["os"]
        first, second = r.calls("bko-mondo", "layout", "--output")
        self.assertNotIn("--set", first)
        self.assertEqual(second[second.index("--set") + 1], want)

    def test_answers_that_the_backup_doesnt_have(self):
        """Two questions; a wrong answer brings them again; what was typed goes on as it is, as one word."""
        needs = [{"name": "loader", "why": "which one", "offer": "grub"}, {"name": "label:vda1", "why": "its label", "offer": None}]
        ask = error("needs_answer", needs=needs)
        r = self.run_of(*START, "perhaps: grub", "lilo", "label:vda1: its label", "a; rm -rf $HOME", "That can't be right: no such loader", None,
                        "perhaps: grub", "grub", "label:vda1: its label", "boot 1", "want back?", "q",
                        setup=lambda r: r.says("layout", ask, error("usage", "no such loader", 2), r.layout))
        self.stopped(r)
        sets = [[x for i, x in enumerate(c) if c[i - 1] == "--set"] for c in r.calls("bko-mondo", "layout", "--output")]
        self.assertEqual(sets, [[], ["loader=lilo", "label:vda1=a; rm -rf $HOME"], ["loader=grub", "label:vda1=boot 1"]])

    def test_media_that_cant_be_used(self):
        r = self.run_of(*START, "Copy the missing ISO files", "", "want back?", "q",
                        setup=lambda r: r.says("layout", mg.fix("refused-missing.json"), r.layout))
        self.stopped(r)
        self.assertEqual(len(r.calls("bko-store", "scan")), 2)

    def test_ends_that_nobody_knows(self):
        for word, answer in (("layout", (1, "")), ("layout", (3, "not JSON")), ("layout", error("usage", "x", 2)), ("layout", (4, "")),
                             ("layout-check", (3, error("schema")))):
            self.stopped(self.run_of(*START, setup=lambda r: r.says(word, answer)))
        self.stopped(self.run_of(*LAYOUT, setup=lambda r: r.says("accept", error("hash", "the token is another one"))))

    def test_the_details_and_the_acceptance(self):
        r = self.run_of(*LAYOUT[:4], "Type accept", "d", "The program's whole page.", None, "-- Enter: back --", None)
        r.type("\n").go("Type accept to go on:", "accept", "goes onto", "q")
        self.stopped(r)
        accept = r.calls("bko-mondo", "layout", "--accept")
        self.assertEqual(len(accept), 1)
        self.assertEqual(accept[0][accept[0].index("--hash") + 1], r.layout["token"])

    def test_no_guesses(self):
        def setup(r):
            r.layout["layout"]["mondo"]["open"] = []
            r.layout.update(accepted=True, loadable=True, exit=0)
        r = self.run_of(*LAYOUT[:4], "goes onto", "q", setup=setup)
        self.stopped(r)
        self.assertEqual(r.calls("bko-mondo", "--accept"), [])


class TheDisks(Base):

    def test_another_disk_after_all(self):
        """b leads back.  The backup isn't read a second time for that."""
        r = self.run_of(*LAYOUT, "goes onto", "2", "Choose 1-2:", "b", "goes onto", "2", "Choose 1-2:", "2", ERASE[0], "b", *DISK, *ERASE,
                        "Enter: start it", "m")
        self.restored(r)
        self.assertEqual(len(r.calls("bko-mondo", "check")), 1)
        self.assertIn("vda=fill", r.calls("bko-holt", "partition")[0])

    def test_the_new_room_stays_unused(self):
        r = self.run_of(*LAYOUT, "goes onto", "2", "Choose 1-2:", "2", *ERASE, "Enter: start it", "m")
        self.restored(r)
        self.assertNotIn("--fit", r.calls("bko-holt", "partition")[0])

    def test_no_disk_then_one_is_connected(self):
        """The disks are searched again then: the new one could have a backup on it as well."""
        def setup(r):
            r.all = r.disks
            r.disks = r.disks[2:5]
        r = self.run_of(*LAYOUT, "no disk here can take its place", None, setup=setup)
        r.disks = r.all
        r.world()
        r.send("").go("goes onto", "q")
        self.stopped(r)
        self.assertEqual(len(r.calls("bko-store", "scan")), 2)

    def test_a_disk_that_was_connected_meanwhile_is_searched(self):
        r = self.run_of(*LAYOUT[:4], "Type accept", None)
        r.disks.append(mg.disk("sdg", "NEW", "N1", 600 * GB, "sata"))
        r.world()
        r.send("accept").go(AGAIN, None, "goes onto: 1-3", "q")
        self.stopped(r)
        # The backup wasn't read yet.
        self.assertNotIn(READ_AGAIN, r.out)
        self.assertEqual(len(r.calls("bko-store", "scan")), 2)

    def test_partitions_that_udev_hasnt_told_of_yet(self):
        """The backup's disk was plugged in just before Enter.  That is no reason to search twice."""
        def setup(r):
            every, r.disks = r.disks, [dict(d, children=[]) if d["name"] == "/dev/sde" else d for d in r.disks]
            r.set("late", every)
            r.says("scan", dict(out=r.scan, then={"disks": every}))
        r = self.run_of(*LAYOUT, "goes onto", "q", setup=setup)
        self.stopped(r)
        self.assertEqual(len(r.calls("bko-store", "scan")), 1)

    def test_the_stick_isnt_offered_also_if_it_isnt_on_usb(self):
        def setup(r):
            r.disks[4]["tran"] = "sata"
        r = self.run_of(*LAYOUT, "Not offered:", None, "/dev/sdd (SanDisk Ultra, 57.3G, serial 4C53): the BackOtter stick", None,
                        "goes onto: 1-2", "q", setup=setup)
        self.stopped(r)

    def test_a_disk_that_an_earlier_search_found_a_backup_on(self):
        """It isn't offered, also if the next search doesn't see that backup any more."""
        r = self.run_of(*START, "Which one?", "1", *LAYOUT[2:4], "Type accept", None, setup=lambda r: r.says(
            "scan", mg.scan(*mg.three(), *mg.three(3, device="/dev/sda1", folder="/old")), mg.scan(*mg.three())))
        r.disks.append(mg.disk("sdg", "NEW", "N1", 600 * GB, "sata"))
        r.world()
        r.send("accept").go("Not offered:", None, "/dev/sda (Samsung SSD 870, 465.8G, serial S5Y1): it holds a Mondo backup too", None,
                            "goes onto: 1-2", "q")
        self.stopped(r)
        self.assertEqual(len(r.calls("bko-store", "scan")), 2)

    def test_the_disks_that_are_left_alone_arent_looked_into(self):
        """Which system is on a disk is only looked up for those that hold no backup, and not for the stick."""
        def setup(r):
            r.scan = mg.scan(*mg.three(), *mg.three(3, device="/dev/sdc1", folder="/old"))
            r.disks[3]["children"][0]["fstype"] = "ext4"
            r.disks[4]["children"].append(mg.part("/dev/sdd4", GB, "ext4", None, "dd-4"))
        r = self.run_of(*START, "Which one?", "1", *LAYOUT[2:], "goes onto: 1-2", "q", setup=setup)
        self.stopped(r)
        self.assertEqual({c[-2] for c in r.calls("mount")}, {"/dev/sda2"})

    def test_the_old_computers_disk_is_connected(self):
        """It stops before the long read."""
        def setup(r):
            r.disks[0]["children"][1]["uuid"] = mg.OLD_ID
        r = self.run_of(*LAYOUT, "looks like the old computer's own disk", None, *DISK, "the same file system IDs as the backup", "b", "goes onto", "q", setup=setup)
        self.stopped(r)
        self.assertEqual(r.calls("bko-mondo", "check"), [])

    def test_the_plans_problems(self):
        """Each row of the table for step 6: nothing was erased, and the reason is on the screen."""
        def problem(*codes):
            return dict(exit=4, out={"problems": [{"code": c, "text": "because of " + c, "disks": ["sda"]} for c in codes]})
        for code in ("target_too_small", "sector_size", "read_only", "boot_disk", "running_root", "no_such_disk"):
            r = self.run_of(*GOOD, "because of " + code, "b", "goes onto", "q", setup=lambda r: r.says("plan", problem(code)))
            self.stopped(r)
        for code in ("in_use", "held_unreleasable"):
            r = self.run_of(*GOOD, "because of " + code, "", *ERASE, "Enter: start it", "m", setup=lambda r: r.says("plan", problem(code), {}))
            self.restored(r)
        self.stopped(self.run_of(*GOOD, "the same file system IDs", "q", setup=lambda r: r.says("plan", problem("duplicate_vg"))))
        for code in ("kernel_cannot_mount", "tool_missing", "lvm_too_old", "a_new_code"):
            self.stopped(self.run_of(*GOOD, "because of " + code, None, setup=lambda r: r.says("plan", problem(code))))
        for answer in (error("layout", "it can't be loaded", form="bko-holt-error"), (1, ""), (0, "no JSON")):
            self.stopped(self.run_of(*GOOD, setup=lambda r: r.says("plan", answer)))

    def test_an_earlier_run_left_something_open(self):
        """It is closed, and nothing else is written.  If that doesn't help, it stops."""
        busy = dict(exit=4, out={"problems": [{"code": "ours_busy", "text": "it is open", "disks": []}]})
        r = self.run_of(*GOOD, "It is closed now.", None, *ERASE, "Enter: start it", "m", setup=lambda r: r.says("plan", busy, {}))
        self.restored(r, writes=["close", *ALL])
        r = self.run_of(*GOOD, "it can't be closed", None, setup=lambda r: r.says("plan", busy))
        self.assertEqual(r.wait(), 1)
        self.assertEqual(r.writes(), ["close"])
        self.assertIn("Stopped.  Nothing was erased.", r.out)


class ReadingTheBackup(Base):
    """Step 7: each row of the table, and the screens after it."""

    def check(self, *answers, after=GOOD, **over):
        def setup(r):
            r.says("check", *answers)
            over.get("setup", lambda r: None)(r)
        return self.run_of(*after, setup=setup)

    def test_damage_wants_its_word(self):
        """Each code of the group, and one that nobody knows."""
        for code in ("set_damaged", "after_damage", "data_damaged", "mismatch", "list_damaged", "a_new_code"):
            d = report("check", 4, [item(code)])
            r = self.check(d).go("Type damaged to restore the rest", "ERASE", "You typed: ERASE", "yes", "You typed: yes", "damaged", ERASE[0], "q")
            self.stopped(r)
            self.assertIn('you typed "damaged"', r.out)
        self.stopped(self.check(report("check", 4, unlisted=3)).go("Type damaged to restore the rest", "q"))

    def test_what_isnt_damage(self):
        for code in ("not_in_set", "newline_name", "big_file_missing", "partition_image"):
            self.stopped(self.check(report("check", 4, [item(code)])).go(ERASE[0], "q"))

    def test_it_doesnt_fit(self):
        r = self.check(report("check", 7, room=room("no", 5 * GB, "larger"))).go("The files don't fit:", "1", *DISK, "The files don't fit:", "2")
        self.stopped(r)
        # What was read is judged again for the other disk; it isn't read again.
        self.assertEqual(len(r.calls("bko-mondo", "check")), 1)

    def test_it_doesnt_fit_and_is_damaged(self):
        r = self.check(report("check", 7, [item("data_damaged")], room=room("no", 5 * GB, "larger")))
        self.stopped(r.expect("film.mkv").go("The files don't fit:", "2"))

    def test_a_larger_disk_wouldnt_help(self):
        r = self.check(report("check", 7, room=room("no", None, "It has too few inodes."))).go("A larger disk doesn't help", "")
        self.stopped(r)
        self.assertNotIn(["bko-store", "release", "--mondo"], r.calls())

    def test_it_cant_be_said_whether_it_fits(self):
        d = report("check", 7, room=room("unsure"))
        self.stopped(self.check(d).go("It can't be said beforehand", "3"))
        self.stopped(self.check(d).go("It can't be said beforehand", "1", "goes onto", "q"))
        self.restored(self.check(d).go("It can't be said beforehand", "2", *ERASE, "Enter: start it", "m"))

    def test_the_question_about_the_room_is_asked_for_each_disk(self):
        r = self.check(report("check", 7, room=room("unsure"))).go("It can't be said beforehand", "2", ERASE[0], "b", *DISK,
                                                                  "It can't be said beforehand", "3")
        self.stopped(r)

    def test_it_cant_be_said_and_is_damaged(self):
        """Both are asked."""
        r = self.check(report("check", 7, [item("data_damaged")], room=room("unsure")))
        self.stopped(r.go("It can't be said beforehand", "2", "Type damaged", "damaged", ERASE[0], "q"))

    def test_ends_that_nobody_knows(self):
        for answer in (error("media"), (1, ""), (0, "no JSON"), (0, report("check", 4, [item("data_damaged")])), (4, report("check"))):
            r = self.check(answer)
            self.stopped(r)
            self.assertNotIn(ERASE[0], r.out)

    LOG = "[  150.000000] I/O error, dev sdb, sector 5 op 0x0:(READ)\n"

    def test_read_errors(self):
        """A loose cable: read again, or go on with what could be read."""
        bad = report("check", 4, [item("data_damaged")])
        r = self.check(dict(exit=4, out=bad, then={"dmesg": self.LOG}), dict(out=report("check"), then={"dmesg": ""}))
        self.stopped(r.go("couldn't be read everywhere", "1").expect("No damage was found").go(ERASE[0], "q"))
        self.assertEqual(len(r.calls("bko-mondo", "check")), 2)
        r = self.check(dict(exit=4, out=bad, then={"dmesg": self.LOG}))
        self.stopped(r.go("couldn't be read everywhere", "2", "Type damaged", "damaged", ERASE[0], "q"))
        self.stopped(self.check(dict(exit=4, out=bad, then={"dmesg": self.LOG})).go("couldn't be read everywhere", "3"))

    def test_read_errors_of_a_second_read(self):
        """"Go on with what could be read" was said of the first one only."""
        r = self.check(dict(exit=4, out=report("check", 4, [item("data_damaged")]), then={"dmesg": self.LOG}))
        r.go("couldn't be read everywhere", "2", "Type damaged", "damaged", ERASE[0], None)
        r.set("gone", "its disk isn't there")
        r.send("ERASE").expect("The backup can't be read any more")
        (r.t / "state/gone").unlink()
        self.stopped(r.go(*DISK, "couldn't be read everywhere", "3"))
        self.assertEqual(len(r.calls("bko-mondo", "check")), 2)

    def test_what_wasnt_searched_is_on_the_erase_screen(self):
        def setup(r):
            nvme = {"name": "/dev/nvme0n1", "type": "disk", "model": "KINGSTON NV2", "serial": "50026B", "size_bytes": 1000204886016, "tran": "nvme"}
            r.disks[1]["children"] = [mg.part("/dev/nvme0n1p1", GB, "ext4", None, "n1")]
            r.scan["disks"].append(nvme)
            r.scan["looked_at"].append(dict(r.scan["looked_at"][1], device="/dev/nvme0n1p1", disks=["/dev/nvme0n1"]))
            r.scan["bad_isos"] = [{"device": "/dev/nvme0n1p1", "path": "/old/m-1.iso", "why": "wrong fs type", "size_bytes": 5}]
        doubt = "It can hold a Mondo backup that wasn't seen: /old/m-1.iso on nvme0n1p1"
        r = self.run_of(*LAYOUT, doubt, None, *DISK, "THIS DISK WILL BE ERASED", None, doubt, None, "Type ERASE to go on:", "q", setup=setup)
        self.stopped(r)

    def test_the_backup_was_pulled(self):
        """There is no going on with it.  After Enter it is searched for again, and read again."""
        bad = report("check", 4, [item("set_damaged")])
        r = self.check(dict(exit=4, out=bad, then={"gone": "its disk isn't there"}), report("check"))
        r.expect("couldn't be read everywhere")
        self.assertNotIn("Go on with what could be read", r.out)
        r.set("gone", "")
        (r.t / "state/gone").unlink()
        self.stopped(r.send("1").go(ERASE[0], "q"))
        self.assertEqual(len(r.calls("bko-mondo", "check")), 2)

    def test_the_other_copy(self):
        two = mg.scan(*mg.three(), *mg.three(3, device="/dev/sdc1", folder="/old"))
        r = self.check(report("check", 4, [item("set_damaged")]), report("check"), after=(*START, "Which one?", "1", *LAYOUT[2:], *DISK),
                       setup=lambda r: setattr(r, "scan", two))
        self.stopped(r.go("Another copy of this backup is on /dev/sdc", "o", ERASE[0], "q"))
        media = [c[c.index("--media") + 1] for c in r.calls("bko-mondo", "check")]
        self.assertEqual(media, ["/run/bko-store/mondo/iso/0", "/run/bko-store/mondo/iso/3"])


class WhileTheQuestionWasOpen(Base):
    """Step 10: test 8 of the design."""

    def asked(self, **over):
        return self.run_of(*GOOD, ERASE[0], None, **over)

    def back(self, r, say):
        r.send("ERASE").expect(say)
        r.go("goes onto", "q")
        return self.stopped(r)

    def test_it_was_changed_during_the_read(self):
        """Hours can pass between the choice and the question.  A disk without a serial number, taken for the chosen one, was
        never searched for a backup: so there is a new search, and no question about the erase."""
        def setup(r, **over):
            r.disks[1].update(serial=None)
            r.says("check", dict(out=report("check"), then={"disks": r.disks[:1] + [dict(r.disks[1], **over)] + r.disks[2:]}))
        r = self.run_of(*GOOD, "The disk isn't the one that you chose any more. Nothing was erased.", None, "its model changed", None,
                        "goes onto", None, setup=lambda r: setup(r, model="KINGSTON NV3"))
        self.assertNotIn(ERASE[0], r.out)
        # What was read before was read from other mounts, if not from another disk: so it is read again.
        self.stopped(r.go("1-2, or q to stop", "2", *DISK[2:], ERASE[0], "q"))
        self.assertEqual((len(r.calls("bko-store", "scan")), len(r.calls("bko-mondo", "check"))), (2, 2))
        r = self.run_of(*GOOD, *ERASE, "Enter: start it", "m", setup=setup)
        self.assertIn("vda=/dev/nvme0n1", self.restored(r).calls("bko-holt", "partition")[0])

    def test_the_backup_is_read_again_after_a_new_search(self):
        r = self.asked()
        r.set("gone", "its disk isn't there")
        r.send("ERASE").expect("The backup can't be read any more")
        (r.t / "state/gone").unlink()
        self.stopped(r.go(*DISK, ERASE[0], "q"))
        self.assertEqual(len(r.calls("bko-mondo", "check")), 2)

    def test_the_backups_disk_doesnt_answer(self):
        """A read that never ends counts as gone."""
        r = self.asked(numbers={"LOOK_TIME": 1})
        r.set("hangs", "1")
        r.send("ERASE").expect("The backup can't be read any more: it can't be read. Nothing was erased.")
        (r.t / "state/hangs").unlink()
        self.stopped(r.go("goes onto", "q"))

    def test_two_disks_changed_places(self):
        r = self.asked()
        a, b = r.disks[:2]
        r.disks[:2] = (dict(b, name=a["name"], kname=a["kname"]), dict(a, name=b["name"], kname=b["kname"]))
        r.world()
        self.back(r, "The disks changed while the question was open. Nothing was erased.")

    def test_the_target_changed(self):
        for change in (dict(serial="other"), dict(ptuuid="another"), dict(children=[mg.part("/dev/nvme0n1p1", GB, "ext4", None, "new")]),
                       dict(size=900 * GB)):
            r = self.asked()
            r.disks[1].update(change)
            r.world()
            self.back(r, "Nothing was erased.")
            # Another disk has never been searched for a backup.
            self.assertEqual(len(r.calls("bko-store", "scan")), 2)

    def test_the_disk_was_exchanged_and_b_was_typed(self):
        """Without a serial number only what is on it tells the new disk from the old one: each way back to the choice looks."""
        unsure = report("check", 7, room=room("unsure"))
        twice = dict(exit=4, out={"problems": [{"code": "duplicate_vg", "text": "x", "disks": ["sda"]}]})
        for steps, setup in (((*GOOD, ERASE[0], None), lambda r: None),
                             ((*GOOD, "It can't be said beforehand", None), lambda r: r.says("check", unsure)),
                             ((*GOOD, "the same file system IDs", None), lambda r: r.says("plan", twice))):
            r = Run(self)
            r.disks[1].update(serial=None)
            setup(r)
            r.start().go(*steps)
            r.disks[1].update(children=[mg.part("/dev/nvme0n1p1", GB, "ext4", "PHOTOS", "new")])
            r.world()
            r.send("1" if "beforehand" in steps[-2] else "b").go("goes onto", "q")
            self.stopped(r)
            self.assertEqual(len(r.calls("bko-store", "scan")), 2)

    def test_the_target_was_unplugged(self):
        r = self.asked()
        del r.disks[1]
        r.world()
        r.send("ERASE").expect("/dev/nvme0n1 isn't there any more")
        r.go("goes onto", "q")
        self.stopped(r)

    def test_the_backup_went_away(self):
        r = self.asked()
        r.set("gone", "its disk isn't there")
        self.back(r, "The backup can't be read any more: its disk isn't there. Nothing was erased.")
        self.assertEqual(len(r.calls("bko-store", "scan")), 2)

    def test_bko_holt_sees_another_plan(self):
        """plan_changed, from bko-holt itself: nothing was begun."""
        changed = dict(exit=4, out=events(code=4, problems=[{"code": "plan_changed", "text": "the plan isn't the one that was shown"}]))
        r = self.run_of(*GOOD, *ERASE, "the plan isn't the one that was shown", None, setup=lambda r: r.says("partition", changed))
        self.assertEqual(r.wait(), 1)
        self.assertEqual((r.writes(), r.result()[0]), (["partition"], "STOPPED"))
        self.assertIn("Stopped.  Nothing was changed.", r.out)


class AfterTheWord(Base):

    FAILED = "THE RESTORE DIDN'T FINISH."

    def failed(self, stage, answer, *steps, more=lambda r: None, **over):
        def setup(r):
            r.says(stage, *(answer if isinstance(answer, list) else [answer]))
            more(r)
        return self.run_of(*GOOD, *ERASE, self.FAILED, None, *steps, setup=setup, **over)

    def ends(self, r, writes, code=2):
        self.assertEqual(r.wait(), code, r.out[-2000:])
        self.assertEqual(r.writes(), writes)
        self.assertEqual(r.result()[0], "FAILED")
        self.assertEqual(r.ended(), [])
        return r

    def test_the_erase_fails(self):
        """What isn't sure is told as "may have been"."""
        for answer in (dict(exit=1, out=events(code=1, failed="partition")), (0, "no events"), (0, events("partition")[:-20]), (1, "")):
            r = self.failed("partition", answer)
            r.expect("/dev/nvme0n1 may have been erased.").send("m")
            self.ends(r, ["partition"])

    def test_nothing_was_begun(self):
        for answer in (error("usage", "it is refused", 2, form="bko-holt-error"), dict(exit=5, out=events(code=5))):
            r = self.run_of(*GOOD, *ERASE, "Stopped. Nothing was changed.", None, setup=lambda r: r.says("partition", answer))
            self.assertEqual(r.wait(), 1)
            self.assertEqual(r.writes(), ["partition"])

    def test_a_file_system_cant_be_made(self):
        r = self.failed("mount", dict(exit=1, out=events("format", code=1, failed="mount", text="it can't be mounted")))
        r.expect("It stopped at: make partitions and file systems").expect("Why: it can't be mounted").expect("was erased and won't start")
        self.ends(r.send("m"), ["partition", "mount", "close"])

    def test_the_disk_gives_write_errors(self):
        log = "[  150.000000] I/O error, dev nvme0n1, sector 5 op 0x1:(WRITE)\n"
        r = self.failed("mount", dict(exit=1, out=events(code=1, failed="format"), then={"dmesg": log}))
        r.expect(mg.g.ADVICE["target"][:40]).send("m")
        self.ends(r, ["partition", "mount", "close"])

    def test_the_copy_fails(self):
        """The disks are closed, and there is no boot step."""
        for answer, say in ((error("target", "it isn't empty"), "it isn't empty"), ((1, report("unpack", 1, stopped="No space left on device")),
                            "No space left on device"), ((1, ""), "a way that this program doesn't know"), ((137, ""), "exit code 137")):
            r = self.failed("unpack", answer)
            self.ends(r.expect(say).send("m"), ["partition", "mount", "unpack", "close"])

    def test_the_backup_couldnt_be_read_any_more(self):
        """Damage that only unpack has: no boot step without g."""
        bad = report("unpack", 4, [item("set_damaged")])
        r = self.failed("unpack", bad)
        r.expect("couldn't be read any more")
        # Until it is known what comes next, the files stay mounted.
        self.assertEqual(r.writes(), ["partition", "mount", "unpack"])
        self.ends(r.send("m"), ["partition", "mount", "unpack", "close"])

    def test_go_on_with_what_was_copied(self):
        r = self.failed("unpack", report("unpack", 4, [item("set_damaged")]), "g: go on", "g", "Enter: start it", "m")
        self.restored(r, 5)

    def test_the_same_damage_as_in_the_check(self):
        """Then the restore goes on, and says so at the end."""
        def setup(r):
            r.says("check", report("check", 4, [item("set_damaged")]))
            r.says("unpack", report("unpack", 4, [item("set_damaged")]))
        r = self.run_of(*GOOD, "Type damaged", "damaged", *ERASE, "Enter: start it", "m", setup=setup)
        self.restored(r, 5)

    def test_run_it_again(self):
        """From the choice of the disk; the disk is erased again; the backup isn't read again, as nothing speaks against it."""
        r = self.failed("mount", [dict(exit=1, out=events(code=1, failed="format")), {}], "Enter: run it again", "", *DISK, *ERASE,
                        "Enter: start it", "m")
        self.restored(r, writes=["partition", "mount", "close", *ALL])
        self.assertEqual(len(r.calls("bko-mondo", "check")), 1)
        hashes = [c[c.index("--expect-plan") + 1] for c in r.calls("bko-holt", "--expect-plan")]
        self.assertEqual((len(hashes), len(set(hashes))), (4, 4))

    def test_something_held_the_disk_before_the_erase(self):
        """bko-holt lets go of it, and its plan is another one then: the next step goes by a new plan."""
        r = self.run_of(*GOOD, *ERASE, "Enter: start it", "m", setup=lambda r: r.set("holder", ["md127"]))
        self.restored(r)

    def test_the_plan_after_the_erase(self):
        """Nothing more is written if it isn't for the same disk, or if it has a problem."""
        busy = dict(exit=4, out={"problems": [{"code": "in_use", "text": "it is mounted", "disks": ["sda"]}]})
        for setup, why in ((lambda r: r.says("plan", {}, {}, busy), "bko-holt can't go on after the erase: it is mounted"),
                           (lambda r: r.says("partition", dict(then={"disks": r.disks[:1] + [dict(r.disks[1], model="other")] + r.disks[2:]})),
                            "it can't go on after the erase: /dev/nvme0n1: its model changed")):
            r = self.run_of(*GOOD, *ERASE, self.FAILED, None, "It stopped at: make partitions and file systems", None, why, "m", setup=setup)
            self.ends(r, ["partition"])

    def test_the_plan_after_the_erase_would_erase_again(self):
        """It won't erase a disk after the erase that ERASE was typed for.  A disk that has no serial number is another one by
        what is on it, and nobody was asked about that."""
        r = Run(self)
        r.disks[1].update(serial=None)
        other = dict(r.disks[1], ptuuid="another", children=[mg.part("/dev/nvme0n1p1", GB, "ext4", "PHOTOS", "new")])
        r.says("partition", dict(then={"disks": r.disks[:1] + [other] + r.disks[2:]}))
        r.start().go(*GOOD, *ERASE, self.FAILED, None, "It stopped at: make partitions and file systems", None,
                     "/dev/nvme0n1 doesn't have the partitions that were just made, so bko-holt would erase it again", "m")
        self.ends(r, ["partition"])

    def exchanged(self, r, **over):
        """The disks after the target, which has no serial number, was exchanged for one of the same model and size."""
        r.disks[1].update(serial=None)
        other = dict(r.disks[1], ptuuid="another", children=[mg.part("/dev/nvme0n1p1", GB, "ext4", "PHOTOS", "new")], **over)
        return r.disks[:1] + [other] + r.disks[2:]

    def searches(self, r):
        return len(r.calls("bko-store", "scan"))

    def test_run_it_again_after_the_disk_was_exchanged(self):
        """The disk there now was never searched, so it searches again.  A backup on it holds it back, and it isn't called erased."""
        both = mg.scan(*mg.three(), *mg.three(3, device="/dev/nvme0n1p1", folder="/old", disks=["/dev/nvme0n1"]))
        both["disks"].append({"name": "/dev/nvme0n1", "type": "disk", "model": "KINGSTON NV2", "serial": None, "size_bytes": 1000204886016,
                              "tran": "nvme"})
        for over, why in (({}, "would erase it again"), ({"model": "KINGSTON NV3"}, "its model changed")):
            r = Run(self)
            then = {"disks": self.exchanged(r, **over)}
            both["disks"][-1]["model"] = then["disks"][1]["model"]
            r.says("partition", dict(then=then))
            r.says("scan", r.scan, both)
            r.start().go(*GOOD, *ERASE, self.FAILED, None, why, None, "The disk was erased and won't start as it is.",
                         None, IN_CASE, None, "Enter: run it again", "", AGAIN, None, READ_AGAIN, None, "Not offered:", None, "it holds a Mondo backup too", None, "goes onto: 1", "q")
            r.expect("As it was named then: /dev/nvme0n1")
            self.ends(r, ["partition"])
            self.assertEqual(self.searches(r), 2)
            self.assertNotRegex(r.out, r"nvme0n1\s+(was|may\s+have\s+been)\s+erased")

    def test_the_disk_was_exchanged_later_on(self):
        """During the next steps, or while the screen of the failure was open."""
        r = Run(self)
        r.says("mount", dict(exit=1, out=events(code=1, failed="format"), then={"disks": self.exchanged(r)}))
        r.start().go(*GOOD, *ERASE, self.FAILED, None, IN_CASE, None, "Enter: run it again", "", "goes onto", "q")
        self.ends(r, ["partition", "mount", "close"])
        self.assertEqual(self.searches(r), 2)
        # What was copied isn't on that disk, so g isn't offered.
        r = Run(self)
        r.says("unpack", dict(exit=4, out=report("unpack", 4, [item("set_damaged")]), then={"disks": self.exchanged(r)}))
        r.start().go(*GOOD, *ERASE, self.FAILED, None, IN_CASE, None, "Enter: run it again", "m")
        self.ends(r, ["partition", "mount", "unpack", "close"])
        self.assertNotIn("g: go on", r.out)
        r = Run(self)
        r.disks[1].update(serial=None)
        r.says("mount", dict(exit=1, out=events(code=1, failed="format")))
        r.start().go(*GOOD, *ERASE, self.FAILED, None, "/dev/nvme0n1 was erased and won't start as it is.", None, "Enter: run it again", None)
        r.disks = self.exchanged(r)
        r.world()
        self.ends(r.send("").go("goes onto", "q"), ["partition", "mount", "close"])
        self.assertEqual(self.searches(r), 2)

    def test_the_disk_was_exchanged_at_the_erase(self):
        """Also where the erase failed, or nobody could look yet at what it made."""
        busy = dict(exit=4, out={"problems": [{"code": "in_use", "text": "it is mounted", "disks": ["sda"]}]})
        for plans, answer, word in (((), dict(exit=1, out=events(code=1, failed="partition")), "may have been erased"),
                                    (({}, {}, busy), {}, "was erased")):
            r = Run(self)
            r.says("partition", dict(answer, then={"disks": self.exchanged(r)}))
            r.said.update({"plan": list(plans)} if plans else {})
            r.start().go(*GOOD, *ERASE, self.FAILED, None, "The disk " + word, None, IN_CASE, None, "Enter: run it again", "", AGAIN, None,
                         "goes onto", "q", word, None, "As it was named then: /dev/nvme0n1", None)
            self.ends(r, ["partition"])
            self.assertEqual(self.searches(r), 2)
            self.assertNotRegex(r.out, r"nvme0n1\s+(was|may\s+have\s+been)\s+erased")

    def test_a_failed_erase_is_a_reason_for_a_search_only_if_something_is_new(self):
        """A disk that is as it was, or has less on it, was searched.  Partitions that nobody knows can be another disk's."""
        old = [mg.part("/dev/nvme0n1p1", GB, "ext4", "OLD", "old"), mg.part("/dev/nvme0n1p2", GB, "swap", None, "s")]
        blank = [mg.part("/dev/nvme0n1p1", GB), old[1]]
        for over, searches in (({}, 1), (dict(children=blank), 1), (dict(ptuuid=None, children=[]), 1), (dict(ptuuid="new"), 2),
                               (dict(children=old + [mg.part("/dev/nvme0n1p3", GB)]), 2), (dict(children=[dict(old[0], uuid="new")]), 2),
                               (dict(children=[dict(old[0], size=2 * GB)]), 2)):
            r = Run(self)
            r.disks[1].update(children=old)
            r.says("partition", dict(exit=1, out=events(code=1, failed="partition"),
                                     then={"disks": r.disks[:1] + [dict(r.disks[1], **over)] + r.disks[2:]}))
            r.start().go(*GOOD, *ERASE, self.FAILED, None, "may have been erased.", None, "Enter: run it again", "", "goes onto", "q")
            self.ends(r, ["partition"])
            self.assertEqual(self.searches(r), searches, over)
            for text in (AGAIN, " ".join(IN_CASE.split()[-6:])):
                self.assertEqual(text in " ".join(r.out.split()), searches == 2, over)

    def test_the_disk_drops_out_right_after_the_erase(self):
        """A disk that is gone, or takes no more writes, is failing.  That isn't another disk."""
        for gone, why in ((True, "/dev/nvme0n1 isn't there any more"), (False, "/dev/nvme0n1: it can't be written to")):
            r = Run(self)
            r.says("partition", dict(then={"disks": r.disks[:1] + ([] if gone else [dict(r.disks[1], ro=True)]) + r.disks[2:]}))
            r.start().go(*GOOD, *ERASE, self.FAILED, None, "Why: it can't go on after the erase: " + why, None,
                         "/dev/nvme0n1 was erased" if gone else "The disk was erased", None, "and won't start as it is.", None,
                         mg.g.ADVICE["target"][:40], None, "Enter: run it again", "", "goes onto: 1", "q")
            self.ends(r, ["partition"])
            # Of a disk that can't be written to nobody knows what is on it.
            self.assertEqual((self.searches(r), IN_CASE in " ".join(r.out.split())), (1, False) if gone else (2, True))
            self.assertNotIn("isn't the one", r.out)

    def test_the_erased_disk_is_gone(self):
        """Then it isn't another one; but the one that comes back can be."""
        r = Run(self)
        r.says("mount", dict(exit=1, out=events(code=1, failed="format"), then={"disks": r.disks[:1] + r.disks[2:]}))
        r.start().go(*GOOD, *ERASE, self.FAILED, None, "/dev/nvme0n1 was erased and won't start as it is.", None, "Enter: run it again", "",
                     "goes onto: 1", "q")
        self.ends(r, ["partition", "mount", "close"])
        self.assertEqual(self.searches(r), 1)
        # What was copied went with it, so g isn't offered.
        r = Run(self)
        r.says("unpack", dict(exit=4, out=report("unpack", 4, [item("set_damaged")]), then={"disks": r.disks[:1] + r.disks[2:]}))
        r.start().go(*GOOD, *ERASE, self.FAILED, None, "Enter: run it again", "m")
        self.ends(r, ["partition", "mount", "unpack", "close"])
        self.assertNotIn("g: go on", r.out)

    def test_the_erased_disk_comes_back(self):
        """It is searched, as it can be another one.  With the partitions that were made here it is called an earlier restore."""
        for table, words in (("id-of-nvme0n1", "an earlier restore of this backup is on it"),
                             ("another", "it looks like the old computer's own disk")):
            r = Run(self)
            made = [dict(r.disks[1], children=[mg.part("/dev/nvme0n1p1", GB)])]
            r.says("partition", dict(then={"disks": r.disks[:1] + made + r.disks[2:]}))
            r.says("mount", dict(exit=1, out=events(code=1, failed="format"), then={"disks": r.disks[:1] + r.disks[2:]}))
            r.start().go(*GOOD, *ERASE, self.FAILED, None, "/dev/nvme0n1 was erased", None, "Enter: run it again", None)
            r.disks[1].update(ptuuid=table, children=[mg.part("/dev/nvme0n1p1", GB, "ext4", None, mg.OLD_ID)])
            r.world()
            r.send("").go(AGAIN, None, "goes onto: 1-2", "1", "Choose 1-2:", "1", words, "b", "goes onto", "q")
            self.ends(r, ["partition", "mount", "close"])
            self.assertEqual(self.searches(r), 2)

    def test_the_last_screen_names_every_disk(self):
        """Each one that was erased, and each one that may have been, in whichever try."""
        bad, other = (lambda stage: dict(exit=1, out=events(code=1, failed=stage))), ("goes onto: 1-2", "1", "Choose 1-2:", "1")
        was, may = ("This %s. As it was named then: %s" % x for x in (("was erased, and won't start as it is", "%s"),
                                                                       ("may have been erased", "%s")))
        untouched = dict(exit=5, out=events(code=5))
        for said, steps, last in (
                (dict(mount=[bad("format")], partition=[{}, bad("partition")]), ("/dev/sda may have been erased.", None, "Enter: run it again", "",
                                                                                 "goes onto", "q"), (was % NVME, may % SDA)),
                (dict(partition=[bad("partition"), {}], mount=[bad("format")]), ("/dev/sda was erased", None, "Enter: run it again", "",
                                                                                 "goes onto", "q"), (was % SDA, may % NVME)),
                # The second try didn't begin: the first one's disk may have been erased all the same.
                (dict(partition=[bad("partition"), untouched]), (), (may % NVME,)),
                (dict(partition=[{}, untouched], mount=[bad("format")]), (), (was % NVME,))):
            r = Run(self)
            for stage, answers in said.items():
                r.says(stage, *answers)
            r.start().go(*GOOD, *ERASE, self.FAILED, None, "Enter: run it again", "", *other, *ERASE, *steps)
            self.assertEqual(r.wait(), 2)
            self.assertEqual(r.result()[0], "FAILED")
            end = " ".join(r.out[r.out.rindex(self.FAILED):].split())
            self.assertIn(" ".join(last) + " Your backup", end)

    def test_a_disk_that_was_connected_during_the_restore_is_searched(self):
        r = Run(self)
        more = r.disks + [mg.disk("sdg", "NEW", "N1", 600 * GB, "sata")]
        r.says("mount", dict(exit=1, out=events(code=1, failed="format"), then={"disks": more}))
        r.start()
        (r.t / "sys/sdg/device").mkdir(parents=True)
        r.go(*GOOD, *ERASE, self.FAILED, None, "/dev/nvme0n1 was erased and won't start as it is.", None, "Enter: run it again", "",
                     "goes onto: 1-3", "q")
        self.ends(r, ["partition", "mount", "close"])
        self.assertEqual(self.searches(r), 2)

    def test_what_the_restore_wrote_is_no_reason_for_a_search(self):
        """The erase and the new file systems change the target: it is the same disk all the same."""
        r = Run(self)
        r.disks[1].update(children=[mg.part("/dev/nvme0n1p1", GB, "ext4", "OLD", "old")])

        def target(**over):
            return {"disks": r.disks[:1] + [dict(r.disks[1], ptuuid="made", children=[dict(mg.part("/dev/nvme0n1p1", 2 * GB), **over)])] + r.disks[2:]}
        r.says("partition", dict(then=dict(target(), made={"/dev/nvme0n1": "made"})))
        r.says("mount", dict(exit=1, out=events("format", code=1, failed="mount"), then=target(fstype="ext4", uuid="made-1")))
        r.start().go(*GOOD, *ERASE, self.FAILED, None, "/dev/nvme0n1 was erased and won't start as it is.", None, "Enter: run it again", "",
                     *DISK, ERASE[0], "q")
        self.ends(r, ["partition", "mount", "close"])
        self.assertEqual((self.searches(r), len(r.calls("bko-mondo", "check"))), (1, 1))

    def test_run_it_again_then_stop(self):
        """A disk was erased by then, so this is no "nothing was changed"."""
        r = self.failed("mount", dict(exit=1, out=events(code=1, failed="format")), "Enter: run it again", "", "goes onto", "q")
        r.expect("This was erased, and won't start as it is. As it was named then: /dev/nvme0n1")
        self.ends(r, ["partition", "mount", "close"])

    def test_the_backup_is_read_again_after_a_read_error(self):
        log = "[  150.000000] I/O error, dev sdb, sector 5 op 0x0:(READ)\n"
        r = self.failed("mount", [dict(exit=1, out=events(code=1, failed="format"), then={"dmesg": log}), {}], "Enter: run it again", "",
                        *DISK, ERASE[0], "q", more=lambda r: None)
        self.ends(r, ["partition", "mount", "close"])
        self.assertEqual(len(r.calls("bko-mondo", "check")), 2)
        self.assertIn("Nothing more is erased until you type ERASE.", r.out)
        # Errors in the second read: the screen about the cable is one of a second try too.
        bad = dict(exit=4, out=report("check", 4, [item("data_damaged")]), then={"dmesg": log})
        r = self.failed("mount", dict(exit=1, out=events(code=1, failed="format"), then={"dmesg": log}), "Enter: run it again", "",
                        *DISK, "couldn't be read everywhere", "3", more=lambda r: r.says("check", report("check"), bad))
        self.ends(r, ["partition", "mount", "close"])
        r = self.failed("unpack", report("unpack", 4, [item("set_damaged")]), "Enter: run it again", "", *DISK, ERASE[0], "q")
        self.ends(r, ["partition", "mount", "unpack", "close"])
        self.assertEqual(len(r.calls("bko-mondo", "check")), 2)

    def test_the_same_failure_twice(self):
        """Then Enter alone doesn't run it a third time."""
        r = self.failed("mount", dict(exit=1, out=events(code=1, failed="format")), "Enter: run it again", "", *DISK, *ERASE,
                        "This has happened 2 times now", "", "You typed:", "r", "goes onto", "q")
        self.ends(r, ["partition", "mount", "close"] * 2)

    def test_another_failure_isnt_the_same_one(self):
        r = self.failed("mount", [dict(exit=1, out=events(code=1, failed="format", text=x)) for x in ("no room", "no program")],
                        "Enter: run it again", "", *DISK, *ERASE, self.FAILED, None, "Why: no program", None, "Enter: run it again", "m")
        self.ends(r, ["partition", "mount", "close"] * 2)
        self.assertNotIn("This has happened", r.out)

    def test_power_off(self):
        r = self.failed("mount", dict(exit=1, out=events(code=1, failed="format")), "p: power off", "p")
        self.assertEqual((r.wait(), r.ended()), (2, ["poweroff"]))
        # Also where the files were still mounted for `g`.
        r = self.failed("unpack", report("unpack", 4, [item("set_damaged")]), "p: power off", "p")
        self.assertEqual((r.wait(), r.ended()), (2, ["poweroff"]))
        self.assertEqual(r.writes(), ["partition", "mount", "unpack", "close"])

    def test_the_disks_errors_at_the_first_and_the_last_step(self):
        log = "[  150.000000] I/O error, dev nvme0n1, sector 5 op 0x1:(WRITE)\n"
        r = self.failed("partition", dict(exit=1, out=events(code=1, failed="partition"), then={"dmesg": log}))
        self.ends(r.expect(mg.g.ADVICE["target"][:40]).send("m"), ["partition"])
        r = self.run_of(*GOOD, *ERASE, "Choose 1-3:", "3", self.FAILED, None, mg.g.ADVICE["target"][:40], "m",
                        setup=lambda r: r.says("boot", dict(exit=1, out=events(code=1, failed="boot"), then={"dmesg": log})))
        self.ends(r, ["partition", "mount", "unpack", "boot", "close"])

    def test_all_is_on_the_disk_before_the_last_screen(self):
        r = self.run_of(*GOOD, *ERASE, "Enter: start it", None)
        close = max(i for i, c in enumerate(r.calls()) if "close" in c)
        self.assertTrue([x for x in (r.t / "syncs").read_text().split() if int(x) > close])
        self.restored(r.send("m"))

    def test_the_boot_step_again(self):
        """It is asked before anything is closed."""
        no = dict(exit=1, out=events(code=1, failed="boot", text="grub can't be installed"))
        r = self.run_of(*GOOD, *ERASE, "This step failed: make the system start", None, setup=lambda r: r.says("boot", no, no, {}))
        r.expect("grub can't be installed")
        self.assertNotIn("close", r.writes())
        r.go("Choose 1-3:", "4", "You typed: 4", "1", "Choose 1-3:", "1", "Enter: start it", "m")
        self.restored(r, writes=["partition", "mount", "unpack", "boot", "boot", "boot", "close"])

    def test_a_fault_after_the_restore(self):
        """The last screen can't be made: what was restored is still called restored."""
        r = self.run_of(*GOOD, *ERASE, "It stopped at: the end", None, "The restore itself is finished", None,
                        guide=[('def finished(a):\n', 'def finished(a):\n    raise Bad("a fault")\n')])
        self.restored(r)
        self.assertNotIn("DIDN'T FINISH", r.out)

    def test_the_boot_step_isnt_wanted_again(self):
        no = dict(exit=1, out=events(code=1, failed="boot"))
        r = self.run_of(*GOOD, *ERASE, "Choose 1-3:", "3", self.FAILED, "m", setup=lambda r: r.says("boot", no))
        self.ends(r, ["partition", "mount", "unpack", "boot", "close"])

    def test_the_disks_cant_be_closed(self):
        no = dict(exit=1, out=events(code=1, failed="close"))
        r = self.run_of(*GOOD, *ERASE, "This step failed: close the disks", "1", "Enter: start it", "m",
                        setup=lambda r: r.says("close", no, {}))
        self.restored(r, writes=[*ALL, "close"])

    def test_the_files_are_counted_once_more(self):
        err = ["bko-mondo unpack: counting: 50%, file set 4", "bko-mondo unpack: 3%, file set 1"]
        r = self.run_of(*GOOD, *ERASE, "Enter: start it", "m", setup=lambda r: r.says("unpack", dict(err=err, out=report("unpack"))))
        self.restored(r)
        self.assertRegex(r.out, r"\[done\]  count the files once more")
        self.assertRegex(r.out, r"\[done\]  copy the files")


class Progress(Base):

    def test_nothing_moves_for_a_long_time(self):
        """Told once, and the program goes on."""
        r = self.run_of(*GOOD, *ERASE, setup=lambda r: r.says("unpack", dict(sleep=60, out=report("unpack"))), numbers={"STALL": 2})
        r.expect("No progress for 2 s. You can wait.")
        time.sleep(4)
        r.set("go", "1")
        self.restored(r.go("Enter: start it", "m"))
        self.assertEqual(r.out.count("No progress for"), 1)

    def words(self, *lines):
        text = SCRIPT.read_text()
        body = "".join(function(text, f, "bko-stick-mondo") for f in ("span", "progress"))
        r = subprocess.run([BASH, "-c", "set -u\n" + body + "\n".join(lines)], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return r.stdout.splitlines()

    def test_the_time_so_far_and_the_time_left(self):
        """No time left before 2 % and 30 seconds; then a rough one."""
        self.assertEqual(self.words("for s in 0 59 60 7199 7200 9000; do span $s; done"), ["0 s", "59 s", "1 min", "119 min", "2 h 0 min", "2 h 30 min"])
        at = "p0=0 what='file set 3'"
        self.assertEqual(self.words(at, "mode=step pct= SECONDS=5; progress", "SECONDS=61; progress", "pct=1 SECONDS=600; progress",
                                    "pct=50 SECONDS=29; progress", "pct=50 SECONDS=600; progress", "pct=99 SECONDS=60; progress",
                                    "pct=100 SECONDS=600; progress", "mode=check pct=10 SECONDS=3600; progress"),
                         ["5 s", "1 min  this can take some minutes", "1%, 10 min", "50%, 29 s", "50%, 10 min, about 10 min left",
                          "99%, 1 min, about 1 min left", "100%, 10 min", "   10%, file set 3             running for 60 min, about 9 h 0 min left"])

    def test_a_serial_console_gets_whole_lines(self):
        """Where a line can't be rewritten, a new one comes each SLOW seconds at most."""
        text = SCRIPT.read_text()
        body = "".join(function(text, f, "bko-stick-mondo") for f in ("live", "fresh_line"))
        r = subprocess.run([BASH, "-c", 'term() { echo "$@"; }\n' + body + "INPLACE=no SLOW=10 LIVE_AT=-10 LINE=no SECONDS=0\n"
                            "live a; live b; SECONDS=10; live c; fresh_line; live d"], capture_output=True, text=True)
        self.assertEqual((r.stdout, r.stderr), ("a\nc\n", ""))


class SignalsAfterTheWord(Base):

    def copying(self):
        r = self.run_of(*GOOD, *ERASE, setup=lambda r: r.says("unpack", dict(sleep=60, out=report("unpack"))))
        end = time.monotonic() + 40
        while "unpack" not in r.writes() and time.monotonic() < end:
            r.read(0.1)
        return r

    def test_ctrl_c_does_nothing(self):
        r = self.copying()
        for key in "\x03\x03\x1a\x1c":
            r.type(key)
        time.sleep(2)
        self.assertIsNone(r.p.poll())
        r.set("go", "1")
        self.restored(r.go("Enter: start it", "m"))

    def test_ctrl_c_doesnt_reach_the_programs(self):
        """bko-holt would end at it, half-way, whatever this command does with it."""
        for stage in ("partition", "mount", "boot", "close"):
            r = self.run_of(*GOOD, *ERASE, setup=lambda r: r.says(stage, dict(sleep=60)))
            end = time.monotonic() + 40
            while stage not in r.writes() and time.monotonic() < end:
                r.read(0.1)
            time.sleep(0.5)
            r.type("\x03")
            r.type("\x03")
            time.sleep(1)
            r.set("go", "1")
            self.restored(r.go("Enter: start it", "m"))

    def test_ctrl_c_at_a_question_of_the_second_try(self):
        """It ends the command then, and says what was erased."""
        r = self.run_of(*GOOD, *ERASE, "Enter: run it again", "", "goes onto", None,
                        setup=lambda r: r.says("mount", dict(exit=1, out=events(code=1, failed="format"))))
        r.prompt().type("\x03")
        self.assertEqual(r.wait(), 2)
        self.assertEqual((r.writes(), r.result()[0]), (["partition", "mount", "close"], "FAILED"))
        self.assertIn("This was erased, and won't start as it is.  As it was named then:\n  /dev/nvme0n1", r.out.replace("\r", ""))
        self.assertNotIn("Enter: end", r.out)

    def test_the_terminal_goes_away(self):
        """The restore goes on to its end, the log is whole, and nothing restarts by itself."""
        r = self.copying()
        r.hang_up()
        time.sleep(1)
        r.set("go", "1")
        self.restored(r)
        self.assertEqual(r.ended(), [])
        self.assertIn("RESTORED: alder", r.log())
        self.assertIn("[done]  close the disks", r.log())

    def test_the_terminal_goes_away_and_it_fails(self):
        r = self.run_of(*GOOD, *ERASE, setup=lambda r: r.says("unpack", dict(sleep=60, exit=1, out="")))
        end = time.monotonic() + 40
        while "unpack" not in r.writes() and time.monotonic() < end:
            r.read(0.1)
        r.hang_up()
        r.set("go", "1")
        self.assertEqual(r.wait(), 2)
        self.assertEqual((r.writes(), r.result()[0]), (["partition", "mount", "unpack", "close"], "FAILED"))
        self.assertIn("THE RESTORE DIDN'T FINISH.", r.log())

    def test_the_system_ends_it(self):
        """SIGTERM: the program that runs is ended, and the disks are closed."""
        r = self.copying()
        r.p.send_signal(signal.SIGTERM)
        self.assertEqual(r.wait(), 2)
        self.assertEqual((r.writes(), r.result()[:2]), (["partition", "mount", "unpack", "close"], ["FAILED", "stopped by the system (SIGTERM)"]))
        self.assertIn("This was erased, and won't start as it is.  As it was named then:\n  /dev/nvme0n1", r.out.replace("\r", ""))


class AnEarlierRun(Base):

    def earlier(self, r, result="FAILED", begun=True):
        w = r.t / "run/stick-mondo/20260101-000000"
        w.mkdir(parents=True)
        (w / "layout.json").write_text("{}")
        (w / "options").write_text("--map\nvda=/dev/disk/by-id/old one\n--erase\n/dev/disk/by-id/old one\n")
        if begun:
            (w / "partition.events").write_text("")
        if result:
            (w / "RESULT").write_text(result + "\n\n\n\n")
        (r.t / "holt/partition.unfinished").write_text("")

    def test_what_it_left_open_is_closed(self):
        """Also after a run that was cut off, without a RESULT; with that run's own layout and options."""
        for result in ("FAILED", None):
            r = self.run_of(*START, "want back?", "q", setup=lambda r: self.earlier(r, result))
            self.assertEqual(r.wait(), 1)
            w = r.t / "run/stick-mondo/20260101-000000"
            self.assertEqual([c for c in r.calls("bko-holt") if "--commit" in c], [
                ["bko-holt", "load", str(w / "layout.json"), "--map", "vda=/dev/disk/by-id/old one", "--erase", "/dev/disk/by-id/old one",
                 "--only", "close", "--commit", "--json"]])
            self.assertIn("Closing what an earlier run left open.", r.out)
            self.assertIn("Stopped.  Nothing was erased.", r.out)

    def test_nothing_of_a_run_that_ended_well_or_never_erased(self):
        self.stopped(self.run_of(*START, "want back?", "q", setup=lambda r: self.earlier(r, "RESTORED")))
        self.stopped(self.run_of(*START, "want back?", "q", setup=lambda r: self.earlier(r, "STOPPED", begun=False)))


class SavingTheLogs(Base):

    def tar(self, r):
        (p,) = (r.t / "run/stick-mondo/save").glob("*.tar.gz")
        self.assertRegex(p.name, r"\Abko-mondo-logs-\d{8}-\d{6}\.tar\.gz\Z")
        with tarfile.open(p) as t:
            return {os.path.basename(n) for n in t.getnames()}

    def test_on_the_stick(self):
        """It is mounted for writing only then, and unmounted at once."""
        r = self.run_of(*GOOD, *ERASE, "Enter: start it", "l", "1. the BackOtter stick", "1", "You can take it out now.", "m")
        self.restored(r)
        self.assertLessEqual({"run.log", "RESULT", "layout.json", "unpack.json"}, self.tar(r))
        save = str(r.t / "run/stick-mondo/save")
        mounts = [c for c in r.calls() if c[0] in ("mount", "umount") and save in c]
        self.assertEqual(mounts, [["mount", "-t", "vfat", "-o", "rw,nodev,nosuid,noexec", "/dev/sdd3", save], ["umount", save]])
        for c in r.calls("mount"):
            if save not in c:
                self.assertIn("ro", c[c.index("-o") + 1].split(","), c)

    def test_after_a_failure_on_another_disk(self):
        r = self.run_of(*GOOD, *ERASE, "THE RESTORE DIDN'T FINISH.", "l", "Save the logs to:", "3", "You can take it out now.", "m",
                        setup=lambda r: r.says("unpack", (1, "")))
        self.assertEqual(r.wait(), 2)
        self.assertIn("/dev/sde1", r.calls("mount")[-1])
        with tarfile.open(next((r.t / "run/stick-mondo/save").iterdir())) as t:
            (result,) = [t.extractfile(m).read().decode() for m in t.getmembers() if m.name.endswith("/RESULT")]
        self.assertTrue(result.startswith("FAILED\n"))

    def test_while_the_boot_step_can_still_be_run(self):
        no = dict(exit=1, out=events(code=1, failed="boot"))
        r = self.run_of(*GOOD, *ERASE, "Choose 1-3:", "2", "Save the logs to:", "1", "You can take it out now.", "1", "Enter: start it", "m",
                        setup=lambda r: r.says("boot", no, {}))
        self.restored(r, writes=["partition", "mount", "unpack", "boot", "boot", "close"])

    def test_it_runs_from_the_stick(self):
        r = self.run_of("Leave the stick in.", "", *GOOD[2:], *ERASE, "Enter: start it", "l", "Save the logs to:", "1",
                        "BackOtter runs from this stick, so leave it in.", "m", setup=lambda r: r.set("ram", False))
        self.restored(r)

    def test_after_an_end_before_the_erase(self):
        """Where it ends for a reason of its own, and not because it was told to."""
        def ended(*steps, code=1, setup):
            r = Run(self)
            r.auto = False
            setup(r)
            r.start().go(*steps, "Enter: end l: save the logs", "x", "Press Enter to end", "l", "Save the logs to:", "1", "You can take it out now.",
                         None, "Enter: end l: save the logs", "")
            self.assertEqual(r.wait(), code)
            self.assertLessEqual({"run.log", "RESULT"}, self.tar(r))
            return r
        self.assertEqual(ended(*START, setup=lambda r: r.says("scan", (1, ""))).writes(), [])
        r = ended(*START, "want back?", "y", "Type accept", "accept", "goes onto", "2", "Choose 1-2:", "1", "because of tool_missing", None,
                  setup=lambda r: r.says("plan", dict(exit=4, out={"problems": [{"code": "tool_missing", "text": "because of tool_missing", "disks": []}]})))
        self.assertEqual((r.writes(), r.result()[0]), ([], "STOPPED"))
        # In a second try, also after q.
        r = ended(*START, "want back?", "y", "Type accept", "accept", *DISK, "Press Enter to go on, or type q to stop.", "", *ERASE,
                  "Enter: run it again", "", "goes onto", "q", code=2,
                  setup=lambda r: r.says("mount", dict(exit=1, out=events(code=1, failed="format"))))
        self.assertEqual(r.result()[0], "FAILED")
        for how in ("q\n", "\x03", "\x04"):
            r = self.run_of(*START, "want back?", None).prompt().type(how)
            self.stopped(r)
            self.assertNotIn("Enter: end", r.out)

    def test_the_disk_for_the_logs_gives_errors(self):
        """It won't say that they are saved."""
        for fault in ("no-sync", "no-umount"):
            r = self.run_of(*GOOD, *ERASE, "Enter: start it", None)
            r.set(fault, True)
            r.send("l").go("Save the logs to:", "1", "The logs weren't saved: they couldn't be written to /dev/sdd3.", "m")
            self.restored(r)
            self.assertNotIn("Saved:", r.out)
            if fault == "no-sync":
                self.assertEqual(list((r.t / "run/stick-mondo/save").iterdir()), [])

    def test_the_disk_was_changed_while_the_question_was_open(self):
        """It won't write the logs to another disk that has the chosen one's name by now, such as the backup's."""
        r = self.run_of(*GOOD, *ERASE, "Enter: start it", "l", "Save the logs to:", None)
        b, e = r.disks[2], r.disks[5]
        self.assertEqual((b["name"], e["name"]), ("/dev/sdb", "/dev/sde"))
        r.disks[2] = dict(e, name="/dev/sdb", kname="/dev/sdb", children=[dict(e["children"][0], name="/dev/sdb1", kname="/dev/sdb1")])
        r.disks[5] = dict(b, name="/dev/sde", kname="/dev/sde", children=[dict(b["children"][0], name="/dev/sde1", kname="/dev/sde1")])
        r.world()
        r.send("3").expect("/dev/sde1 isn't what it was. Nothing was written to it.")
        r.go("Save the logs to:", "1", "You can take it out now.", "m")
        self.restored(r)
        self.assertEqual([c[-2] for c in r.calls("mount") if "ro" not in c[c.index("-o") + 1].split(",")], ["/dev/sdd3"])

    def test_it_cant_be_saved(self):
        r = self.run_of(*GOOD, *ERASE, "Enter: start it", "l", "Save the logs to:", "4", "Enter: start it", None)
        r.set("no-mount", True)
        r.send("l").go("Save the logs to:", "1", "can't be mounted", "m")
        self.restored(r)


class TheStart(Base):

    def test_options(self):
        r = Run(self)
        r.start("--systems")
        self.assertEqual(r.wait(), 0)
        self.assertIn("Debian 12", r.out)
        for args, code, say in ((["--help"], 0, "This version can't restore:"), (["--nothing"], 1, "usage: bko-stick-mondo"), (["x", "y"], 1, "usage:")):
            r = Run(self)
            r.start(*args)
            self.assertEqual(r.wait(), code)
            self.assertIn(say, r.out)
            self.assertFalse((r.t / "run/stick-mondo").exists())

    def test_not_in_a_dry_run(self):
        """It won't start in a dry run's boot: it would erase a disk all the same.  Only its help and its list are there."""
        for args, code, say in ((["--help"], 0, "This version can't restore:"), (["--systems"], 0, "Debian 12"),
                                ([], 1, "A dry run (bko.dry-run): bko-stick-mondo isn't started, since it erases disks.")):
            r = Run(self)
            (r.t / "cmdline").write_text("BOOT_IMAGE=/casper/vmlinuz bko.dry-run quiet\n")
            r.start(*args)
            self.assertEqual(r.wait(), code)
            self.assertIn(say, r.out)
            self.assertFalse((r.t / "run/stick-mondo").exists())
            self.assertEqual([c for c in r.calls() if c[:2] != ["bko-mondo", "systems"]], [])

    def test_without_a_terminal(self):
        r = Run(self)
        r.start("--help").wait()
        p = subprocess.run([str(r.t / "usr/local/bin/bko-stick-mondo")], stdin=subprocess.DEVNULL, capture_output=True, text=True,
                           env={"PATH": "%s:/usr/bin:/bin" % (r.t / "bin")})
        self.assertEqual((p.returncode, p.stdout), (1, ""))
        self.assertIn("needs a terminal", p.stderr)

    def test_not_as_root(self):
        if os.geteuid() == 0:
            self.skipTest("runs as root")
        p = subprocess.run([BASH, str(SCRIPT)], stdin=subprocess.DEVNULL, capture_output=True, text=True)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (1, "", "bko-stick-mondo: run it as root\n"))

    def test_a_program_is_missing(self):
        r = Run(self)
        os.unlink(r.t / "usr/local/bin/bko-mondo")
        r.start()
        self.assertEqual(r.wait(), 1)
        self.assertRegex(r.out, "this image lacks .*/bko-mondo")

    def test_only_one_at_a_time(self):
        r = self.run_of()
        r.expect(START[0])
        # A second one, on another terminal.
        fd, slave = os.openpty()
        p = subprocess.run(["setsid", "-c", str(r.t / "usr/local/bin/bko-stick-mondo")], stdin=slave, capture_output=True, text=True,
                           env={"PATH": "%s:/usr/bin:/bin" % (r.t / "bin")}, timeout=30)
        os.close(fd)
        os.close(slave)
        self.assertEqual(p.returncode, 1)
        self.assertIn("run", p.stderr)
        self.assertEqual(len(list((r.t / "run/stick-mondo").glob("[0-9]*"))), 1)
        self.stopped(r.send("q"))

    def test_the_keyboard_line_goes_away_with_another_layout(self):
        r = self.run_of(*START[:1], "q", setup=lambda r: (r.t / "keymap").write_text("de"))
        self.stopped(r)
        self.assertNotIn("US layout", r.out)

    def test_the_users_guide_names_real_tests(self):
        """Each "will" and "won't" of docs/bko-stick-mondo.md names a test, and each one that it names is there."""
        here = Path(__file__).resolve().parent
        text = (here.parents[2] / "docs/bko-stick-mondo.md").read_text()
        tests = {n: (here / ("test_%s.py" % n)).read_text() for n in ("stick_mondo", "mondo_guide", "console_launcher", "store_scan_mondo")}
        part = text[text.index("## What it will do"):text.index("## What it can't restore")]
        rows = [x for x in part.splitlines() if x.startswith("| ") and x != "| | Tests |"]
        self.assertGreater(len(rows), 30)
        for row in rows:
            what, named = row.strip("|").rsplit("|", 1)
            self.assertRegex(named, r"^ ([MGCS]\b)", row)
            for n in re.findall(r"`(\w+)`", named):
                self.assertTrue(any(re.search(r"(def|class) %s\(" % n, x) for x in tests.values()), n)

    def test_no_variable_changes_what_runs(self):
        """The programs' places are fixed, and no variable or option names another one."""
        text = SCRIPT.read_text()
        for x in ("HOLT", "MONDO", "STORE", "GUIDE", "STACKSPY"):
            self.assertEqual(len(re.findall(r"(?m)^%s=/usr/local/bin/bko-[a-z-]+$" % x, text)), 1)
        self.assertNotIn("copy_tools", text)
        self.assertNotRegex(text, r"\$\{(HOLT|MONDO|STORE|GUIDE|STACKSPY|RUNS|TGT)[:-]")


class Guided(Base):
    """testvm/mondo/guided.py, which drives this command in the rescue image (stick.sh --guided), against the fakes: the console
    is a pty here, handed to it as img-boot.py hands it the machine's."""

    GUIDED = Path(__file__).resolve().parents[2] / "mondo/guided.py"

    def guided(self, r, *args):
        """guided.py with ARGS; (exit status, what it said).  The console is passed on as img-boot.py's relay() does."""
        # By the folder's file descriptor: a socket's path can't be longer than 107 bytes.
        folder = os.open(r.t, os.O_RDONLY | os.O_DIRECTORY)
        self.addCleanup(os.close, folder)
        path = "/proc/%d/fd/%d/console" % (os.getpid(), folder)
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
            s.bind(path)
            s.listen(1)
            p = subprocess.Popen([sys.executable, "-I", "-B", str(self.GUIDED), args[0], path, *args[1:]], stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True)
            self.addCleanup(p.stdout.close)
            client, _ = s.accept()
        os.unlink(path)
        end = time.monotonic() + 90
        with client:
            while time.monotonic() < end:
                ready = select.select([client, r.fd], [], [], 1)[0]
                if r.fd in ready:
                    n = len(r.raw)
                    r.read(0)
                    try:
                        client.sendall(r.raw[n:])
                    except OSError:
                        break
                if client in ready:
                    b = client.recv(65536)
                    if not b:
                        break
                    os.write(r.fd, b)
            else:
                p.kill()
        out = p.stdout.read()
        return p.wait(), out

    def shell(self, setup=None, rows=24, **over):
        r = Run(self, rows=rows, **over)
        if setup:
            setup(r)
        r.start(shell=True)
        r.type("export TERM=dumb PS1='# '; stty -echo\n")
        r.expect("# ")
        return r

    def drive(self, r, *more):
        return self.guided(r, "drive", "--serial", "50026B", "--command", str(r.t / "usr/local/bin/bko-stick-mondo"), *more)

    def finish(self, r, code=0):
        r.type("exit\n")
        self.assertEqual(r.wait(), code)

    def test_a_whole_run(self):
        """It answers each screen, a page at a time on a terminal of 24 lines, and stops before the word ERASE."""
        r = self.shell()
        code, out = self.drive(r, "--new-room", "ext4 on vda3")
        self.assertEqual(code, 0, out)
        self.assertEqual((r.writes(), out.splitlines()[-1]), ([], "/dev/nvme0n1 is asked for, with the word ERASE"))
        r.erased.append(len(r.calls()))
        code, out = self.guided(r, "erase")
        self.assertEqual((code, out), (0, "RESTORED: alder, onto /dev/nvme0n1.\n"))
        self.assertEqual((r.writes(), r.ended(), r.result()[0]), (ALL, [], "RESTORED"))
        self.assertIn("vda=fill", r.calls("bko-holt", "partition")[0])
        self.finish(r)
        self.its_calls(r)
        self.its_steps(r)

    PAGE = """What to do:
  bko-mondo layout --check /root/cell/layout.json --media /mnt/media/1 --media /mnt/media/2 --media /mnt/media/3
  bko-holt load /root/cell/layout.json --map vda=TARGET
  bko-holt load /root/cell/layout.json --map vda=TARGET --through mount --commit
  bko-mondo unpack --layout /root/cell/layout.json --media /mnt/media/1 --media /mnt/media/2 --media /mnt/media/3
  bko-holt load /root/cell/layout.json --map vda=TARGET --only boot --commit
  bko-holt load /root/cell/layout.json --map vda=TARGET --only close --commit
"""

    def run_calls(self, log, page):
        p = subprocess.run([sys.executable, "-I", "-B", str(self.GUIDED), "calls", str(log), str(page)], capture_output=True, text=True)
        self.assertEqual(p.stderr, "")
        return p.returncode, p.stdout

    def its_calls(self, r):
        """The calls that write are those of bko-mondo's own page, with the erase before them; and each fault is seen."""
        page, bad = r.t / "page", r.t / "bad.log"
        page.write_text(self.PAGE)
        self.assertEqual(self.run_calls(r.w / "run.log", page), (0, "5 calls that wrote, as the page has them\n"))
        lines = r.log().splitlines(True)
        at = {w: next(i for i, x in enumerate(lines) if re.match(r"\d\d:\d\d:\d\d \$ ", x) and w in x and "bko-mondo-guide" not in x)
              for w in ("'partition'", "'boot'", "'unpack'")}
        for change in (lambda x: x.pop(at["'partition'"]), lambda x: x.insert(at["'boot'"], x[at["'boot'"]]),
                       lambda x: x.pop(at["'unpack'"]),
                       lambda x: x.__setitem__(at["'boot'"], x[at["'boot'"]].replace("vda=fill", "vda3=fill")),
                       lambda x: x.__setitem__(at["'partition'"], x[at["'partition'"]].replace("'--expect-plan'", "'--erase'"))):
            changed = list(lines)
            change(changed)
            bad.write_text("".join(changed))
            code, out = self.run_calls(bad, page)
            self.assertEqual((code, out[:8]), (1, "guided: "), out)

    def its_steps(self, r):
        """What stick-judge.py reads of the steps, made from the run folder."""
        out = r.t / "out"
        out.mkdir()
        (out / "steps.tsv").write_text("accept\t0\t1\n")
        (r.t / "guided-stop").write_text("")
        p = subprocess.run([sys.executable, "-I", "-B", str(self.GUIDED), "watch", str(r.t / "run/stick-mondo"), str(out)], capture_output=True, text=True)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, "", ""))
        rows = [x.split("\t") for x in (out / "steps.tsv").read_text().splitlines()]
        self.assertEqual([x[0] for x in rows], ["accept", "search", "layout", "draft-check", "draft-check", "accept", "plan", "room", "plan",
                                                "partition", "plan", "mount", "unpack", "boot", "close"])
        self.assertTrue(all(len(x) == 3 and x[2].isdigit() for x in rows))
        self.assertEqual((out / "plan.out").read_text().strip(), "# the plan")
        self.assertIn("stage_done", (out / "boot.out").read_text())
        self.assertIn("looking at /dev/sdb1", (out / "search.err").read_text())
        self.assertRegex((out / "unpack.out").read_text(), r"\AMondo backup: \d+ medi\w+, [\s\S]*\nRestored: \d+ sets?, ")
        self.assertEqual((out / "unpack.out").stat().st_mtime_ns, (r.w / "unpack.json").stat().st_mtime_ns)

    @classmethod
    def modules(cls):
        """guided.py, and the judge.py that reads what it writes down: this test's own copies, no bytecode left."""
        out = []
        for n in "guided", "judge":
            path = cls.GUIDED.parent / (n + ".py")
            out.append(types.ModuleType("mondo_" + n))
            out[-1].__file__ = str(path)
            exec(compile(path.read_text(), str(path), "exec"), vars(out[-1]))
        return out

    def a_run(self, *steps, **files):
        """A run folder and an out/ in a folder of their own, as the image has them."""
        t = Path(tempfile.mkdtemp(prefix="bsm-guided-"))
        self.addCleanup(shutil.rmtree, t, True)
        run = t / "runs/20261229-120000"
        run.mkdir(parents=True)
        (t / "out").mkdir()
        for name, text in files.items():
            (run / name.replace("_", ".")).write_text(text)
        (run / "run.log").write_text("".join("12:00:00 $ %s\n12:00:01   exit 0 after 1 s\n" % x for x in steps))
        return t, run, t / "out"

    def test_the_report_that_the_judge_reads(self):
        """The command has bko-mondo's report as JSON; judge.py reads the page that bko-mondo prints without --json."""
        g, judge = self.modules()
        odd = b"/srv/a\xff\\b\n\xe2\x80\xae"
        points = [{"code": "x", "what": "the entry of ubuntu in the firmware", "risk": "it isn't found"}]
        for items, notes, code, end in (
                ([], [], 0, "Everything in the backup was restored."),
                ([dict(item("not_in_set", None, 3, "it is listed, and isn't in the set"), path_hex=odd.hex())],
                 [item("records", None, None, "odd: x")], 4, "Finished, but the restore is incomplete: not everything is as in the backup, see above.")):
            d = report("unpack", code, items, check_now=points)
            d["notes"] = {"items": notes, "unlisted": 0}
            t, run, out = self.a_run("/usr/local/bin/bko-mondo unpack --layout /l --media /m --json", unpack_json=json.dumps(d))
            self.assertEqual(g.told(str(run), str(out), ""), (["unpack"], []))
            text = (out / "unpack.out").read_text()
            self.assertEqual(text.rstrip("\n").rpartition("\n")[2], end)
            os.rename(out, t / "restore")
            (t / "medium/archives").mkdir(parents=True)
            for i in range(d["media"]["sets"]):
                (t / "medium/archives" / ("filelist.%d" % i)).write_text("")
            said = []
            f = types.SimpleNamespace(a={}, b={}, star=False, sockets=(), big=["x"] * d["media"]["big_files"])
            judge.unpacked(str(t), f, {"mondo": {"open": points}}, said)
            self.assertNotIn("HARNESS", [x[0] for x in said], said)
            # Only the made-up items themselves can lack a name for them.
            self.assertEqual([x for x in said if x[0] != "named" and x[2:3] != (1,) or "its " in x[3]], [], said)
            self.assertIn("Check these now: open points of the layout, judged as such", [x[3] for x in said])
            if items:
                self.assertIn("\n  /srv/a\\377\\\\b\\012\\342\\200\\256: it is listed, and isn't in the set (set 3)\n", text)
                self.assertIn("\n  odd: x\n", text)
        d = report("unpack", 4, [item("x")], 5)
        self.assertIn("Not as in the backup (6):\n  /home/ann/film.mkv: its data are damaged (set 7)\n  and 5 more, too many to list\n", g.page_of(d))
        self.assertIn("\nStopped: Input/output error.  The rest", g.page_of(dict(d, stopped="Input/output error", exit=1)))
        self.assertEqual(g.page_of(error("usage", "a \x1b reason")), "bko-mondo: a ? reason\n")

    def test_a_report_that_isnt_whole(self):
        """bko-mondo was killed.  stick.sh takes the stage from the last row of steps.tsv, so that has to be there."""
        g = self.modules()[0]
        for text in ("", json.dumps(report("unpack"))[:200]):
            t, run, out = self.a_run("/usr/local/bin/bko-mondo unpack --layout /l --media /m --json", unpack_json=text)
            log = run / "run.log"
            log.write_text(log.read_text().replace("exit 0", "exit 137"))
            self.assertEqual(g.told(str(run), str(out), "room\t0\t1\n"), (["unpack"], []))
            self.assertEqual(((out / "steps.tsv").read_text(), (out / "unpack.out").read_text()), ("room\t0\t1\nunpack\t137\t1\n", text))

    def test_the_reports_words_are_bko_mondos(self):
        """A copy of them that differs would have the judge judge something else."""
        g = self.modules()[0]
        src = re.sub(r"\\\n\s*", "", (self.GUIDED.parents[2] / "mondo/src/render.rs").read_text())
        for _, one, many in g.COUNTS + (("", "medium", "media"), ("", "file set", "file sets")):
            self.assertIn('"%s", "%s")' % (one, many), src)
        for x in ("Mondo backup: {}, {}, {}", ", made {}", "Target: {}", "Not as in the backup", '"Notes"', "\\n{title} ({n}):", " (set {n})",
                  "  and {} more, too many to list", '"Restored"', "\\n{what}: {}", "\\nCheck these now:", "Everything in the backup was restored.",
                  "Finished, but the restore is incomplete: not everything is as in the backup, see above.",
                  "Stopped: {}.  The rest wasn't tried, and the target can't be used as it is: make its file systems again."):
            self.assertIn(x, src)
        entry = (self.GUIDED.parents[2] / "mondo/src/entry.rs").read_text()
        part = entry[entry.index("fn unseen"):entry.index("fn show(name")]
        codes = [(int(a, 16), int(b or a, 16)) for a, b in re.findall(r"'\\u\{(\w+)\}'(?:\.\.='\\u\{(\w+)\}')?", part)]
        self.assertGreater(len(codes), 15)
        want = {c for a, b in codes for c in range(a, b + 1)}
        self.assertEqual({c for c in range(0x110000) if g.UNSEEN.match(chr(c))}, want)

    def test_what_is_written_down_stays(self):
        """judge.py goes by the time of unpack's report, and out/ is copied while the watcher runs: a file is written once, with
        the time of the command's own, and none is made there under another name first."""
        g = self.modules()[0]
        t, run, out = self.a_run("/usr/local/bin/bko-mondo unpack --json", "/usr/local/bin/bko-mondo check --json",
                                 unpack_json=json.dumps(report("unpack")), check_txt="good\n")
        for f in run.iterdir():
            os.utime(f, (1000000000, 1000000000))
        seen, real = [], os.replace

        def replace(a, b):
            seen.append((os.path.dirname(a), sorted(os.listdir(out))))
            real(a, b)
        # (Its own `os`: the other tests run at the same time.)
        with mock.patch.object(g, "os", types.SimpleNamespace(**dict(vars(os), replace=replace))):
            g.told(str(run), str(out), "")
            first = {f.name: f.stat() for f in out.iterdir()}
            n = len(seen)
            for _ in range(3):
                g.told(str(run), str(out), "")
        self.assertEqual({f.name: f.stat() for f in out.iterdir()}, first)
        self.assertEqual((sorted(first), len(seen)), (["room.err", "room.out", "steps.tsv", "unpack.err", "unpack.out"], n))
        self.assertEqual({first[x].st_mtime for x in ("unpack.out", "room.out")}, {1000000000})
        for where, names in seen:
            self.assertEqual(where, str(t))
            self.assertLessEqual(set(names), set(first))

    def test_the_watcher_ends_before_out_is_read(self):
        """stick-inner.sh guided: after `after` nothing writes to out/ any more; and a watcher that failed is told, not left out."""
        inner = (self.GUIDED.parent / "stick-inner.sh").read_text()
        for bad in (False, True):
            t, run, out = self.a_run("/usr/local/bin/bko-mondo check --json", check_txt="good\n")
            text = inner
            for a, b, n in (("/usr/local/bin/bko-stick-mondo", "/bin/true", 1), ("/run/backotter/stick-mondo", str(t / "runs"), 2),
                            ("media > /dev/null", "true", 1), ("umount \"$d\"", "true", 1), ("! findmnt -rn -o TARGET", "! true", 1)):
                self.assertEqual(text.count(a), n, a)
                text = text.replace(a, b)
            (t / "stick-inner.sh").write_text(text)
            (t / "guided.py").write_text("raise ValueError('a fault in it')\n" if bad else self.GUIDED.read_text())

            def inner_(word):
                return subprocess.run([BASH, str(t / "stick-inner.sh"), "guided", word], capture_output=True, text=True, timeout=90)
            self.assertEqual(inner_("before").returncode, 0)
            p = inner_("after")
            if bad:
                self.assertEqual((p.returncode, p.stdout), (1, "guided.py watch: ValueError: a fault in it\n"))
                continue
            self.assertEqual((p.returncode, p.stdout), (0, ""), p.stderr)
            self.assertEqual(((out / "steps.tsv").read_text(), (out / "room.out").read_text()), ("room\t0\t1\n", "good\n"))
            (out / "steps.tsv").write_text("the next step's\n")
            time.sleep(1.5)
            self.assertEqual((out / "steps.tsv").read_text(), "the next step's\n")

    def test_no_judging_without_the_steps(self):
        """stick.sh: a restore that worked, whose steps weren't written down whole, is a fault of the test; any other says so itself."""
        text = (self.GUIDED.parent / "stick.sh").read_text()
        part = text[text.index("    inner guided after"):text.index("    ((rc != 0)) || cp ")]
        stubs = 'O=$1 rc=$2; inner() { echo "the reason"; return "$3"; }; fetch() { echo fetched; }; fail() { echo "$*"; exit 9; }\n'
        with tempfile.TemporaryDirectory(prefix="bsm-") as t:
            for rc, after, want in ((0, 0, (0, "fetched\ngoes on\n")), (0, 1, (9, "fetched\nHARNESS the reason\n")), (1, 1, (0, "fetched\ngoes on\n"))):
                p = subprocess.run([BASH, "-c", stubs.replace('"$3"', str(after)) + part + "echo goes on\n", "x", t, str(rc)], capture_output=True, text=True)
                self.assertEqual((p.returncode, p.stdout), want, p.stderr)

    def test_the_new_room_stays_unused_and_a_failure_is_told(self):
        r = self.shell(lambda r: r.says("unpack", (1, report("unpack", 1, stopped="Input/output error"))))
        self.assertEqual(self.drive(r)[0], 0)
        r.erased.append(len(r.calls()))
        code, out = self.guided(r, "erase")
        self.assertEqual(code, 1, out)
        self.assertRegex(out, r"\Aguided: THE RESTORE DIDN'T FINISH\. It stopped at: copy the files Why: Input/output error")
        self.assertNotIn("--fit", r.calls("bko-holt", "partition")[0])
        self.assertEqual(r.writes(), ["partition", "mount", "unpack", "close"])
        self.finish(r)

    def test_the_name_of_the_tests_own_folder_can_be_long(self):
        """It depends on TMPDIR.  The command's own words still have to fit into 80 columns."""
        r = self.shell(lambda r: r.disks[1].update(serial="other"), prefix="bsm-" + "x" * 120)
        code, out = self.drive(r)
        self.assertEqual((code, r.writes()), (1, []), out)
        self.assertIn("isn't offered once", out)
        r = self.stopped(self.run_of(*START, "want back?", "q", prefix="bsm-" + "x" * 120))
        self.assertIn("\n  %s\r" % r.w, r.out)
        for line in "y" * 81, "%s/%s" % (r.w, "y" * 40):
            r.out += "\n" + line + "\n"
            self.assertRaises(self.failureException, r.audit)
            r.out = r.out[:-len(line) - 2]
        r.audit()

    def test_a_boot_step_that_fails(self):
        r = self.shell(lambda r: r.says("boot", dict(exit=1, out=events(code=1, failed="boot"))))
        self.assertEqual(self.drive(r)[0], 0)
        r.erased.append(len(r.calls()))
        self.assertEqual(self.guided(r, "erase")[0], 1)
        self.assertEqual(r.writes(), ALL)
        self.finish(r)

    def test_any_other_screen_stops_it(self):
        """Damage, a disk that isn't offered, a refusal: nothing is answered, and so nothing is erased."""
        for setup, say in ((lambda r: r.says("check", report("check", 4, [item("set_damaged")])), "isn't a usual restore's"),
                           (lambda r: r.disks[1].update(serial="other"), "isn't offered once"),
                           (lambda r: r.says("layout", mg.fix("refused-os.json")), "BackOtter can't make this computer again"),
                           (lambda r: r.says("layout", (1, "")), "it ended before the question")):
            r = self.shell(setup)
            code, out = self.drive(r)
            self.assertEqual((code, r.writes()), (1, []), out)
            self.assertIn(say, out)


class Together:
    """The tests twelve at a time: more than half of a test's time is waiting, and one after the other they take minutes.

    It is one test for whoever runs it, and no TestSuite: t2 self-test takes suites apart, and then runs the tests in them
    one after the other."""

    # The longest ones start first, so that none of them runs alone at the end.  A name that is gone costs time only.
    FIRST = ("test_the_plans_problems", "test_ctrl_c_doesnt_reach_the_programs",
             "test_a_failed_erase_is_a_reason_for_a_search_only_if_something_is_new", "test_the_last_screen_names_every_disk",
             "test_a_usual_run")

    class Notes(unittest.TestResult):
        def __init__(self):
            super().__init__()
            self.notes = []

    for _n in ("startTest", "stopTest", "addSuccess", "addError", "addFailure", "addSkip", "addSubTest", "addExpectedFailure",
               "addUnexpectedSuccess", "addDuration"):
        setattr(Notes, _n, (lambda n: lambda self, *a: self.notes.append((n, a)))(_n))
    del _n

    def __init__(self, tests):
        self.tests = list(tests)

    def id(self):
        return __name__

    def countTestCases(self):
        return len(self.tests)

    def __call__(self, result):
        def one(test):
            notes = self.Notes()
            test.run(notes)
            return notes.notes
        with ThreadPoolExecutor(12) as pool:
            jobs = {test: pool.submit(one, test) for test in sorted(self.tests, key=lambda t: t.id().split(".")[-1] not in self.FIRST)}
            for test in self.tests:
                for name, args in jobs[test].result():
                    getattr(result, name, lambda *a: None)(*args)
        return result


def load_tests(loader, tests, pattern):
    def flat(suite):
        for x in suite:
            yield from flat(x) if isinstance(x, unittest.TestSuite) else (x,)
    return Together(flat(tests))


if __name__ == "__main__":
    unittest.main()
