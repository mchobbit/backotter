"""BackShot2's guest SSH ports on a host: a free one for each run that boots a VM
(bs2-host tier1, and source's preparing), so that runs at once on one host never
take the same port.

The range is BackShot2's, 2943-2949 on every host (BS2_PORTS=LO-HI overrides,
for tests).  A port is claimed by an exclusive flock on its file in DIR
(/mnt/bko-ram/.bs2-ports, BS2_PORT_DIR overrides), held by the claiming
process until it exits: the kernel drops the lock with the process, however it
ends, so there are no stale claims to clean up (a dead run's port is free the
moment it dies, unless its QEMU lives on, which busy() sees).  A port is
taken only when nobody holds its lock and it is not in use otherwise
(busy(): a QEMU forwarding it to a guest's port 22, as ht1.sh's own refusal
looks for, or a listener on it): a by-hand ht1.sh on the port, say.

claim(want, forced): WANT (a --port), when it is free, else the first free
port of the range, waiting (WAIT_S, BS2_PORT_WAIT_S) while every one is busy.
FORCED (--force-port) takes WANT as given, busy or not: the one way left to
make a run meet a genuine clash, which ht1.sh refuses (HARNESS)."""

import fcntl
import os
import socket
import sys
import time

RANGE = (2943, 2949)
DIR = "/mnt/bko-ram/.bs2-ports"
WAIT_S = 1800   # the longest a claim waits for a free port (a queue's six slots and a by-hand run fill the range)
POLL_S = 10


def port_range():
    """(LO, HI): BS2_PORTS's, else RANGE."""
    v = os.environ.get("BS2_PORTS", "")
    if v:
        lo, _, hi = v.partition("-")
        return int(lo), int(hi or lo)
    return RANGE


def lock_dir():
    d = os.environ.get("BS2_PORT_DIR") or DIR
    if not os.path.isdir(d):
        os.makedirs(d, exist_ok=True)
        try:   # (root's tier1 and m's leftovers and shrink share it: anyone may add a port's file)
            os.chmod(d, 0o1777)
        except OSError:
            pass
    return d


def qemu_on(port, proc="/proc"):
    """The PIDs of the QEMU that forward PORT to a guest's 22 (hostfwd=tcp::PORT-:22)."""
    out = []
    try:
        names = os.listdir(proc)
    except OSError:
        return out
    for n in names:
        if not n.isdigit():
            continue
        try:
            with open(f"{proc}/{n}/cmdline", "rb") as f:
                c = f.read().replace(b"\0", b" ").decode(errors="replace")
        except OSError:
            continue
        if c.startswith("qemu-system") and f":{port}-:22" in c:
            out.append(int(n))
    return out


def listening(port):
    """True when something listens on PORT (a bind to it fails; TIME_WAIT doesn't count).
    Both 0.0.0.0 and 127.0.0.1 are tried: on Linux the first fails for a listener on
    any address, but BSD/macOS SO_REUSEADDR lets a wildcard bind past a listener on
    127.0.0.1 alone."""
    for addr in ("0.0.0.0", "127.0.0.1"):
        s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        try:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            s.bind((addr, port))
        except OSError:
            return True
        finally:
            s.close()
    return False


def busy(port):
    """Why PORT is in use outside the locks ("" when it isn't)."""
    q = qemu_on(port)
    if q:
        return f"QEMU pid {q[0]} on it"
    if listening(port):
        return "a listener on it"
    return ""


def try_lock(port):
    """The open file holding PORT's lock, or None when another process holds it."""
    fd = os.open(os.path.join(lock_dir(), f"{port}.lock"), os.O_RDONLY | os.O_CREAT, 0o666)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        os.close(fd)
        return None
    return os.fdopen(fd, "rb")


def take(port):
    """(the lock, "") for PORT when it is free now, else (None, why not)."""
    lk = try_lock(port)
    if lk is None:
        return None, "claimed by another BackShot2 run"
    why = busy(port)
    if why:
        lk.close()
        return None, why
    return lk, ""


class Claim:
    """A claimed port: .port, and the lock held (.close() or exit gives it back)."""

    def __init__(self, port, lock):
        self.port, self.lock = port, lock

    def close(self):
        if self.lock:
            self.lock.close()
            self.lock = None


def claim(want=None, forced=False, wait_s=None, say=None):
    """A Claim: WANT when it is free (or FORCED), else the range's first free port,
    waiting up to WAIT_S for one.  SAY(msg) hears why WANT wasn't taken and the wait
    (stderr by default).  Raises RuntimeError when no port came free in time."""
    say = say or (lambda m: print(f"bs2-host: {m}", file=sys.stderr))
    if want is not None and forced:
        lk = try_lock(want)   # (held when we can: other runs then pass it by)
        if lk is None:
            say(f"port {want} forced, though another BackShot2 run holds it")
        return Claim(want, lk)
    if want is not None:
        lk, why = take(want)
        if lk:
            return Claim(want, lk)
    lo, hi = port_range()
    wait_s = float(os.environ.get("BS2_PORT_WAIT_S", WAIT_S)) if wait_s is None else wait_s
    end = time.monotonic() + wait_s
    waited = False
    while True:
        for p in range(lo, hi + 1):
            if p == want:
                continue
            lk, _ = take(p)
            if lk:
                if want is not None:
                    say(f"port {want} is busy ({why}): took {p}")
                elif waited:
                    say(f"took port {p}")
                return Claim(p, lk)
        if time.monotonic() >= end:
            raise RuntimeError(f"no free port in {lo}-{hi} after {wait_s:.0f} s (each claimed or in use)")
        if not waited:
            say(f"every port of {lo}-{hi} is busy: waiting for one (up to {wait_s:.0f} s)")
            waited = True
        time.sleep(min(POLL_S, max(0.1, end - time.monotonic())))
