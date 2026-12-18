"""The shell and tools a test needs to run a script's own lines as the rescue
image and the Linux hosts run them, found on this machine: the Mac's
/bin/bash is 3.2 and its tee and paste are BSD's; Linux's are bash 5 and GNU's.

Not a test file (no test_ prefix); a test imports it with tests/ on sys.path:

    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import shtools

and skips, saying which, when one isn't there (Homebrew's bash and
coreutils give the Mac both).  gnu_first() puts GNU builds first on the test
process's own PATH, for every script it runs.  sock_dir() is a directory short
enough for a Unix socket's path under t2 self-test's long TMPDIR on a Mac."""

import atexit
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

# Where a newer bash lives besides PATH's: Homebrew's (Apple silicon, Intel).
BASH_PLACES = ("/opt/homebrew/bin/bash", "/usr/local/bin/bash", "/usr/bin/bash", "/bin/bash")


def _version(bash):
    try:
        r = subprocess.run([bash, "-c", 'echo "${BASH_VERSINFO[0]} ${BASH_VERSINFO[1]}"'],
                           capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.SubprocessError):
        return None
    v = r.stdout.split()
    if r.returncode != 0 or len(v) != 2 or not all(x.isdigit() for x in v):
        return None
    return int(v[0]), int(v[1])


def bash(major=4, minor=4):
    """The newest bash here of at least MAJOR.MINOR (its path), else None.
    4.4 by default: the rescue image's scripts use associative arrays (4.0)
    and expand empty arrays under set -u (an unbound variable before 4.4)."""
    best = None
    seen = set()
    for b in (shutil.which("bash"),) + BASH_PLACES:
        if not b or b in seen:
            continue
        seen.add(b)
        v = _version(b)
        if v and v >= (major, minor) and (best is None or v > best[0]):
            best = (v, b)
    return best and best[1]


def gnu(name):
    """NAME's GNU build here (its path): NAME on PATH when it is GNU's (Linux),
    else gNAME (Homebrew's coreutils on a Mac), else None.  For the tools whose
    BSD build differs where a script relies on GNU's: tee -p, paste with no
    file (stdin)."""
    for t in (shutil.which(name), shutil.which("g" + name)):
        if not t:
            continue
        try:
            r = subprocess.run([t, "--version"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if r.returncode == 0 and "GNU" in r.stdout:
            return t
    return None


def gnu_bin(d, *names):
    """Links each of NAMES' GNU build (gnu()) into the directory D by its plain
    name, for a PATH that has D first; False when one isn't here (then the
    caller skips).  On Linux, the tools already on PATH."""
    found = {n: gnu(n) for n in names}
    if not all(found.values()):
        return False
    for n, t in found.items():
        p = Path(d) / n
        if not p.exists():
            p.symlink_to(t)
    return True


def gnu_first(*names):
    """Puts NAMES' GNU builds (gnu()) first on this process's PATH (os.environ),
    so every script a test runs, and shutil.which, finds GNU's by the plain
    name: links to them (Homebrew's gNAME or NAME on a Mac, PATH's own on
    Linux) in a directory made for them, removed at exit.  For the scripts
    that rely on GNU's readlink -f (a missing last component still resolves:
    the fakes' /dev/nvme0n1p5 isn't there), realpath -e (BSD's has no -e),
    find -xtype, tac.  A test module calls it once at import (t2 self-test
    runs each in its own process).  Returns that directory, for a script that
    sets its own PATH (PATH="DIR:$PATH" after it; /opt/homebrew/bin isn't on
    it); None when no NAME has a GNU build here.  A NAME with none stays as
    PATH has it (the tests that need it fail or skip)."""
    link = {n: t for n in names if (t := gnu(n))}
    if not link:
        return None
    d = tempfile.mkdtemp(prefix="t2-gnu-")
    atexit.register(shutil.rmtree, d, True)
    for n, t in link.items():
        (Path(d) / n).symlink_to(t)
    os.environ["PATH"] = d + os.pathsep + os.environ.get("PATH", "")
    return d


def sock_dir(test, prefix="t2s-"):
    """A new directory in /tmp for Unix sockets, removed after TEST (its Path).  A socket's path
    may be 104 bytes on macOS (108 on Linux), and t2 self-test's TMPDIR on a Mac
    (/var/folders/../T/t2-selftest-NAME-XXXXXXXX/, then tempfile's tmpXXXXXXXX/) leaves too
    little of that; /tmp does, whatever TMPDIR says."""
    d = tempfile.mkdtemp(prefix=prefix, dir="/tmp")
    test.addCleanup(shutil.rmtree, d, True)
    return Path(d)
