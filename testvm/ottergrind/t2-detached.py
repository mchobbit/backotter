#!/usr/bin/env python3
"""t2-detached.py --run PIDFILE FAMILY LOG CMD [ARG...]
t2-detached.py CMD [ARG...]: run CMD in a new session with SIGINT, SIGHUP and
SIGQUIT back at SIG_DFL.

A plain `nohup ... &` leaves those signals ignored (SIG_IGN), which broke t2's
TERM/Ctrl-C stop and its self-test (OtterGrind1 round 4).  setsid makes the run
outlive the agent (or terminal) that started it.

--run (OtterGrind2) is one foreground call, with no `&`, nohup or `$!`:
    python3 testvm/ottergrind/t2-detached.py --run cN.pids HoltTest2 LOG \
        ./testvm/test2/t2 HoltTest2 ... --hosts H,H
CMD starts with LOG (made anew) as its output and /dev/null as its input; its
line "PID FAMILY LOG" is appended to PIDFILE, and the call returns at once.
PID is CMD's own pid, the one in t2's .lock-<family>.json or og2's
.lock-dispatch.json, whatever shell made the call; the line is there when the
call is back.  CMD that can't be started: exit 127, and no line.

Without --run (OtterGrind1, RescueGrind1) it execs CMD, started as
    nohup python3 testvm/ottergrind/t2-detached.py ./testvm/test2/t2 WORD ... > LOG 2>&1 &
From a shell without job control this process is no process-group leader,
setsid works, and CMD runs under this very pid: "$!" is the run's own pid.
From a shell with job control (a person's, and some agents' Bash calls:
OtterGrind2's smoke 0) `&` makes it a group leader and setsid fails (EPERM).
Then it forks: the child calls setsid and execs CMD; this process stays,
ignoring SIGHUP, passing SIGTERM and SIGINT on to the child, and exits with
the child's status, so "$!" stays live exactly as long as the run (t2-wait.sh
and run-after.sh work with it) but is not the pid in the run's lock file.
The child's pid is printed first to stderr (the LOG).
Linux and macOS, stdlib only.
"""
import os
import signal
import sys

USAGE = "usage: t2-detached.py [--run PIDFILE FAMILY LOG] CMD [ARG...]"


def run(pidfile, family, log, cmd):
    """--run: CMD in a session of its own, its line in PIDFILE; 0, or 127 when CMD can't be started."""
    pf = os.open(pidfile, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o644)   # (both opened first: a run is
    out = os.open(log, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o644)       # never started without its line)
    r, w = os.pipe()                                                       # closed by a successful exec
    pid = os.fork()
    if pid == 0:
        try:
            os.setsid()
            for s in (signal.SIGINT, signal.SIGHUP, signal.SIGQUIT):
                signal.signal(s, signal.SIG_DFL)
            os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
            os.dup2(out, 1)
            os.dup2(out, 2)
            os.execvp(cmd[0], cmd)
        except OSError as e:
            os.write(w, str(e).encode())
        finally:
            os._exit(127)
    os.close(w)
    err = os.read(r, 4096).decode("utf-8", "replace")
    if err:
        os.waitpid(pid, 0)
        sys.stderr.write("t2-detached: %s not started: %s\n" % (cmd[0], err))
        return 127
    os.write(pf, ("%d %s %s\n" % (pid, family, log)).encode())
    print("t2-detached: %s is pid %d, log %s" % (family, pid, log))
    return 0


if sys.argv[1:2] == ["--run"]:
    if len(sys.argv) < 6:
        sys.exit(USAGE)
    sys.exit(run(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5:]))
if len(sys.argv) < 2:
    sys.exit(USAGE)
for s in (signal.SIGINT, signal.SIGHUP, signal.SIGQUIT):
    signal.signal(s, signal.SIG_DFL)
try:
    os.setsid()
except OSError:
    if os.getpgrp() != os.getpid():
        raise   # not the group-leader case: something else is wrong
    child = os.fork()
    if child == 0:
        os.setsid()
        os.execvp(sys.argv[1], sys.argv[1:])
    sys.stderr.write("t2-detached: group leader (job control): the run is pid %d under this pid %d\n" % (child, os.getpid()))
    sys.stderr.flush()
    signal.signal(signal.SIGHUP, signal.SIG_IGN)
    for s in (signal.SIGTERM, signal.SIGINT):
        signal.signal(s, lambda sig, _f: os.kill(child, sig))
    while True:
        try:
            _, status = os.waitpid(child, 0)
            break
        except InterruptedError:
            continue
    if os.WIFSIGNALED(status):
        sys.exit(128 + os.WTERMSIG(status))
    sys.exit(os.WEXITSTATUS(status))
os.execvp(sys.argv[1], sys.argv[1:])
