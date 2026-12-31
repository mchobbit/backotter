"""The display tests' helper inside the FreeBSD guest, run as root by
bsd-screen.py over ssh: test_real_rescue.py's fakes and checks for a
bko-rescue that the launcher starts.

    screen_guest.py make BKO_RESCUE     one run's directory, and in it a
                                        `rescue` to give --rescue: bko-rescue
                                        with the fakes' environment.  Prints
                                        JSON: dir, rescue, args.
    screen_guest.py check DIR LOG       the checks after a whole flow (the
                                        fakes' log, the files gone, no secret
                                        in LOG, the skin's)
    screen_guest.py left DIR            what bko-rescue left of its session
    screen_guest.py unread TTY          how many bytes wait to be read there
"""

import fcntl
import json
import os
import shlex
import struct
import sys
import termios
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent)]
import test_real_rescue as real  # noqa: E402


def old_run(d):
    """The Run that `make` made, by its directory."""
    run = real.Run.__new__(real.Run)
    run.dir = Path(d)
    run.run_dir = run.dir / "run"
    run.log = run.dir / "fake.log"
    return run


def make(rescue):
    run = real.Run("screen")
    exe = run.dir / "rescue"
    exe.write_text("#!/bin/sh\nexec env -i %s %s \"$@\"\n" % (
        " ".join(shlex.quote("%s=%s" % kv) for kv in run.env.items()), shlex.quote(rescue)), encoding="utf-8")
    exe.chmod(0o700)
    print(json.dumps({"dir": str(run.dir), "rescue": str(exe), "args": run.args}))


def check(d, log):
    text = Path(log).read_text(encoding="utf-8", errors="replace")
    real.check_after(unittest.TestCase(), old_run(d), text, text)


def left(d):
    r = old_run(d).run_dir
    print(" ".join(sorted(str(p.relative_to(r)) for p in r.rglob("*") if p.relative_to(r).parts[0] != "reports")))


def unread(tty):
    """In canonical mode only whole lines count as waiting, so the
    terminal leaves it for the moment of the look."""
    fd = os.open(tty, os.O_RDWR | os.O_NONBLOCK | os.O_NOCTTY)
    was = termios.tcgetattr(fd)
    raw = termios.tcgetattr(fd)
    raw[3] &= ~termios.ICANON
    termios.tcsetattr(fd, termios.TCSANOW, raw)
    try:
        print(struct.unpack("i", fcntl.ioctl(fd, termios.FIONREAD, b"\0" * 4))[0])
    finally:
        termios.tcsetattr(fd, termios.TCSANOW, was)
        os.close(fd)


if __name__ == "__main__":
    {"make": make, "check": check, "left": left, "unread": unread}[sys.argv[1]](*sys.argv[2:])
