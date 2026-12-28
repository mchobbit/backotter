#!/usr/bin/env python3
"""DI1's planted fault, run in the guest: a package manager at work, as
bko-backup sees one: root's fcntl write lock on dpkg's or rpm's own lock
file, held until this is killed (half an hour at most).

    setsid -f python3 -I /run/di1-lock.py

The file locked goes to /run/di1-lock.file and then its PID to
/run/di1-lock.pid, once the lock is held."""
import fcntl
import os
import time

FILES = ("/var/lib/dpkg/lock", "/usr/lib/sysimage/rpm/.rpm.lock", "/var/lib/rpm/.rpm.lock")

at = next((f for f in FILES if os.path.isfile(f)), None)
if at is None:      # rpm makes its lock file at its first transaction
    at = next(f for f in FILES if os.path.isdir(os.path.dirname(f)))
held = open(at, "a+")
fcntl.lockf(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
with open("/run/di1-lock.file", "w") as f:
    f.write(at + "\n")
with open("/run/di1-lock.pid", "w") as f:
    f.write(f"{os.getpid()}\n")
time.sleep(1800)
