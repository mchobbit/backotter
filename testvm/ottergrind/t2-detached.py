#!/usr/bin/env python3
"""t2-detached.py CMD [ARG...]: exec CMD in a new session with SIGINT, SIGHUP
and SIGQUIT back at SIG_DFL.

OtterGrind1 starts every t2 run with it (docs/ottergrind1.md), as
    nohup python3 testvm/ottergrind/t2-detached.py ./testvm/test2/t2 WORD ... > LOG 2>&1 &
A plain `nohup ... &` leaves those signals ignored (SIG_IGN), which broke t2's
TERM/Ctrl-C stop and its self-test (OtterGrind1 round 4).  setsid makes the run
outlive the agent (or terminal) that started it.

From a non-interactive shell (the agents' Bash calls) the process is not a
process-group leader, setsid works, and CMD runs under this very pid: the
"$!" a caller writes to its pidfile is t2's own pid, the one in t2's
.lock-<family>.json.

From an interactive shell with job control (a person typing the line), `&`
makes the process a group leader and setsid fails (EPERM).  Then it forks:
the child calls setsid and execs CMD; this process stays, ignoring SIGHUP,
passing SIGTERM and SIGINT on to the child, and exits with the child's
status, so "$!" stays live exactly as long as the run.  The child's pid (t2's,
the one in its lock file) is printed first to stderr (the LOG).  Prefer
running it as `bash -c 'nohup ... &'`, which avoids that case.
Linux and macOS, stdlib only.
"""
import os
import signal
import sys

if len(sys.argv) < 2:
    sys.exit("usage: t2-detached.py CMD [ARG...]")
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
