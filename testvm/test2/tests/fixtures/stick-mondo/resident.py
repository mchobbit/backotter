"""Runs the Python programs of test_stick_mondo.py (fakes.py, and bko-mondo-guide) without a start of Python for each call.

A run of the command makes about 190 of these calls, and nearly all of the tests' time was Python's own start:
2217 s in a busy self-test.  A program's file in the test's folder is a few lines of sh (test_stick_mondo.py,
CLIENT), which writes a line to a FIFO here and waits for the exit status.  This process gives the call to one of
its workers, which are forks of it: one that has nothing to do, or a new one.  The worker takes the arguments,
environment, folder, umask, standard input, output and error over from the caller, and runs the program's own code
from its first line, as python3 would.

It answers "real" where that wouldn't do, and the caller then becomes the real program: where a test says that a
program takes its time (it is sent signals), and where one of the three files can't be opened again.

  resident.py FOLDER    FOLDER/fifo, and FOLDER/KIND.pyc for each KIND.  It ends when its standard input does, so also
                        when the tests are killed: it has a session of its own.  FOLDER is FOLDER.gone then.
"""

import calendar  # noqa: F401  (these: what the programs import)
import errno
import fcntl
import hashlib  # noqa: F401
import json
import marshal
import mmap  # noqa: F401
import os
import select
import shlex  # noqa: F401
import signal
import stat
import subprocess  # noqa: F401
import sys
import time  # noqa: F401
import traceback
import types
import unicodedata  # noqa: F401

IN, OUT, ERR, ANSWER = 7, 8, 2, 6      # the caller's: see CLIENT
SLOW = ("bko-mondo", "bko-holt", "bko-store", "bko-stick-stacks")


def takes_its_time(kind, folder, args):
    """Whether this call may sleep, by what the test wants said."""
    if kind != "fake":
        return False
    state = os.path.join(folder, "state")
    if args[1:2] == ["there"]:
        return os.path.exists(os.path.join(state, "hangs"))
    if os.path.basename(args[0]) not in SLOW:
        return False
    try:
        with open(os.path.join(state, "said")) as f:
            return any("sleep" in step for steps in json.load(f).values() for step in steps)
    except FileNotFoundError:
        return False


def again(proc, fd):
    """FD of the process PROC, opened once more here: as it was, and at the same place."""
    path = "%s/fd/%d" % (proc, fd)
    with open("%s/fdinfo/%d" % (proc, fd)) as f:
        info = dict(line.split(":", 1) for line in f if ":" in line)
    flags = int(info["flags"], 8) & (os.O_ACCMODE | os.O_APPEND)
    regular = stat.S_ISREG(os.stat(path).st_mode)
    try:
        # Without waiting for the other end of a pipe: it may have been closed by now.
        new = os.open(path, flags | os.O_NOCTTY | (0 if regular else os.O_NONBLOCK))
    except OSError as e:
        if e.errno != errno.ENXIO:
            raise
        # Nobody reads the pipe any more.
        r, new = os.pipe()
        os.close(r)
    fcntl.fcntl(new, fcntl.F_SETFL, fcntl.fcntl(new, fcntl.F_GETFL) & ~os.O_NONBLOCK)
    if regular and not flags & os.O_APPEND:
        os.lseek(new, int(info["pos"]), os.SEEK_SET)
    return new


def take_over(proc):
    """This process gets what PROC has."""
    new = []
    try:
        for fd in (IN, OUT, ERR):
            new.append(again(proc, fd))
        for fd, n in enumerate(new):
            os.dup2(n, fd)
    finally:
        for n in new:
            os.close(n)
    with open(proc + "/environ", "rb") as f:
        env = dict(x.split(b"=", 1) for x in f.read().split(b"\0") if b"=" in x)
    os.environb.clear()
    os.environb.update(env)
    with open(proc + "/status") as f:
        os.umask(int(next(x for x in f if x.startswith("Umask:")).split()[1], 8))
    os.chdir(proc + "/cwd")
    signal.signal(signal.SIGINT, signal.default_int_handler)
    for name, fd, mode in (("stdin", 0, "r"), ("stdout", 1, "w"), ("stderr", 2, "w")):
        setattr(sys, name, open(fd, mode, encoding="utf-8", errors="backslashreplace" if fd == 2 else "surrogateescape",
                                buffering=1 if fd == 2 or os.isatty(fd) else -1, closefd=False))


def run(code, file, args):
    """The exit status of CODE, as python3 FILE ARGS would have it."""
    sys.argv = [file, *args]
    main = types.ModuleType("__main__")
    main.__file__ = file
    sys.modules["__main__"] = main
    status = 0
    try:
        exec(code, vars(main))
    except SystemExit as e:
        status = e.code
        if status is None:
            status = 0
        elif not isinstance(status, int):
            print(status, file=sys.stderr)
            status = 1
    except BaseException:
        traceback.print_exc()
        status = 1
    for f in (sys.stdout, sys.stderr):
        try:
            f.flush()
        except OSError:
            status = status or 120
    return status & 255


def serve(code, nothing, pid, kind, folder):
    """In a worker: one call."""
    proc, said = "/proc/" + pid, "real"
    try:
        answer = os.open("%s/fd/%d" % (proc, ANSWER), os.O_WRONLY)
        os.write(answer, b"got it\n")
    except OSError:
        return      # the caller was ended meanwhile
    try:
        with open(proc + "/cmdline", "rb") as f:
            args = [os.fsdecode(x) for x in f.read().split(b"\0")[1:-1]]     # (without the shell)
        if not takes_its_time(kind, folder, args):
            take_over(proc)
            args = [folder, *args] if kind == "fake" else args[1:]
            said = "1"
            said = str(run(code, "%s/%s.pyc" % (folder, kind.partition("-")[0]), args))
    except OSError:
        pass
    finally:
        # Only now: whoever waits for the end of this output has it before the process ends.
        for n in range(3):
            os.dup2(nothing, n)
        try:
            os.write(answer, said.encode() + b"\n")
        except BrokenPipeError:
            pass    # as above
        os.close(answer)


def work(home, calls, idle):
    """A worker: the calls that come through the pipe CALLS, one after the other.  After each its number goes to IDLE."""
    codes, nothing = {}, os.open(os.devnull, os.O_RDWR)
    with open(calls) as f:
        for line in f:
            pid, kind, folder = line.rstrip("\n").split(" ", 2)
            if kind not in codes:
                with open(os.path.join(home, kind + ".pyc"), "rb") as g:
                    codes[kind] = marshal.loads(g.read()[16:])
            serve(codes[kind], nothing, pid, kind, folder)
            os.write(idle, b"%d\n" % calls)


def main(home):
    workers, pids, busy, free, rest = {}, [], {}, [], {}
    fifo = os.open(os.path.join(home, "fifo"), os.O_RDWR)
    idle, done = os.pipe()

    def lines(fd):
        *whole, rest[fd] = (rest.get(fd, b"") + os.read(fd, 65536)).split(b"\n")
        return whole
    while True:
        ready = select.select([0, idle, fifo], [], [])[0]
        if 0 in ready and not os.read(0, 1):
            break
        if idle in ready:
            for line in lines(idle):
                free.append(int(line))
                del busy[int(line)]
        for line in lines(fifo) if fifo in ready else ():
            if free:
                n = free.pop()
            else:
                n, to = os.pipe()
                pid = os.fork()
                if pid == 0:
                    try:
                        for fd in (fifo, idle, to, *workers.values()):
                            os.close(fd)
                        work(home, n, done)
                    except BaseException:
                        traceback.print_exc()
                    finally:
                        os._exit(0)
                # N stays open here, so that no other worker gets its number.
                workers[n] = to
                pids.append(pid)
            busy[n] = line
            os.write(workers[n], line + b"\n")
    # The tests are over, or were killed.  Whoever still waits becomes the real program, and so does whoever comes now.
    for pid in pids:
        os.kill(pid, signal.SIGKILL)
    os.rename(home, home + ".gone")
    waiting = list(busy.values())
    while waiting or select.select([fifo], [], [], 0.2)[0]:
        for line in waiting or lines(fifo):
            try:
                with open("/proc/%s/fd/%d" % (line.split()[0].decode(), ANSWER), "wb") as f:
                    f.write(b"got it\nreal\n")
            except OSError:
                pass    # a worker had it
        waiting = []


if __name__ == "__main__":
    main(sys.argv[1])
