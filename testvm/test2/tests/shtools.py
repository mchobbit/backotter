"""The shell and tools a test needs to run a script's own lines as the rescue
image and the Linux hosts run them, found on this machine: the Mac's
/bin/bash is 3.2 and its tee and paste are BSD's; Linux's are bash 5 and GNU's.

Not a test file (no test_ prefix); a test imports it with tests/ on sys.path:

    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import shtools

and skips, saying which, when one isn't there (Homebrew's bash and
coreutils give the Mac both).  gnu_first() puts GNU builds first on the test
process's own PATH, for every script it runs.  sock_dir() is a directory short
enough for a Unix socket's path under t2 self-test's long TMPDIR on a Mac.
short_sweep() keeps backshot1's ping sweeps to two addresses.
uutils_od() and SecureBootRead are the rescue's od as Secure Boot checks meet
it, and the cases every such check (secure_boot_on's form) must pass."""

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


def short_sweep(d):
    """D/seq (D a directory, for PATH): `seq 1 254`, backshot1's sweep of a /24
    (find-rescue's and host_sweep's: a ping, so a process, for each address), is
    its first and its last address, any other seq the real one.  A sweep's fake
    pings all fail and only the fake arp's answer counts, but a wait that runs out
    sweeps every time round: 254 processes each were most of the time of
    test_bs1_testbeds and test_bs1_steps (2026-12-23).  test_bs1_find_rescue's
    sweep is whole."""
    seq = Path(d, "seq")
    seq.write_text(f"""#!/bin/sh
[ "$*" = "1 254" ] || exec '{shutil.which("seq")}' "$@"
echo 1
echo 254
""")
    seq.chmod(0o755)


def attended_cycle(test, backshot1):
    """TEST fails unless backshot1's `cycle` refuses a run whose baseline is attended
    (a passphrase typed at each boot: GRUB opening /boot from LUKS) before its first
    round, when no Pi can type it, and goes on when one can.  The script's own lines
    (BACKSHOT1: its path), run: cycle's case on the baseline, and typist_ready with no
    TYPIST in the conf.  Every reason a Pi can't type, and a whole cycle: test_bs1_typist.py."""
    import re
    text = Path(backshot1).read_text()
    cycle = text.split("\ncycle)\n", 1)[1].split("\n    ;;\n", 1)[0]
    cases = re.findall(r"""^    case \$\(awk '\$1 == "unlock" .*?^    esac\n""", cycle, re.M | re.S)
    test.assertEqual(len(cases), 1, "cycle's case on baseline/unlock.txt")
    test.assertLess(cycle.index(cases[0]), cycle.index("for step in to-stick "), "the refusal comes before the first round")

    def go(typist_ready):
        return subprocess.run(
            ["bash", "-c", "set -euo pipefail\ndie() { echo \"$*\" >&2; exit 1; }\n"
             "run=RUN info='unlock attended' conf=/x/plain.conf TYPIST='' STATE=/nonexistent\nunset BS1_TYPE_KEY BS1_TYPE_LATE\n"
             + typist_ready + cases[0] + 'echo "goes on: $BS1_TYPE_KEY"\n'],
            capture_output=True, text=True, timeout=60)

    r = go(bash_function(text, "typist_ready"))
    test.assertEqual((r.returncode, r.stdout), (1, ""), r.stderr)
    test.assertRegex(r.stderr, r"^RUN is attended .*\(plain\.conf has no TYPIST\): restore it by hand")
    r = go("typist_ready() { :; }\n")
    test.assertEqual((r.returncode, r.stdout, r.stderr), (0, "goes on: drive\n", ""))


# Secure Boot's variable, in efivarfs: EFI_GLOBAL_VARIABLE's GUID (a wrong one,
# SB_BAD_GUID, was in mageia-, gentoo- and pclinuxos-bootstrap.sh: the check never
# saw the variable), four bytes of attributes (NV|BS|RT: 6 or 7), then the value.
SB_GUID = "8be4df61-93ca-11d2-aa0d-00e098032b8c"
SB_BAD_GUID = "8be4df61-93ca-11d2-aa0d-e98c2b0e0b8c"
SB_NAME = "SecureBoot-" + SB_GUID
SB_ON, SB_OFF = b"\x06\x00\x00\x00\x01", b"\x06\x00\x00\x00\x00"
UUTILS_OD_ERR = "od: cannot skip past end of combined input"


def uutils_od(d, only=SB_GUID):
    """D/od (D a directory, for PATH; returned): an od that fails on a skip or
    a count (-j, -N, --skip-bytes, --read-bytes) as the rescue stick's does on an
    efivarfs file (Ubuntu 26.10's uutils coreutils 0.12: "cannot skip past end of
    combined input", rc 1, where GNU od reads it), and is the real od otherwise.
    Only when an argument has ONLY in it (default: the EFI global variable GUID,
    as in an efivarfs file's name; "" for any): a regular file it skips in."""
    real = shutil.which("od")
    od = Path(d, "od")
    od.write_text("#!/bin/sh\n"
                  "skip=no hit=no\n"
                  'for a in "$@"; do\n'
                  "    case $a in -j*|-N*|--skip-bytes*|--read-bytes*) skip=yes ;; esac\n"
                  f"    case $a in *'{only}'*) hit=yes ;; esac\n"
                  "done\n"
                  f"if [ $skip = yes ] && [ $hit = yes ]; then echo '{UUTILS_OD_ERR}' >&2; exit 1; fi\n"
                  f"exec '{real}' \"$@\"\n")
    od.chmod(0o755)
    return Path(d)


def failing_od(d, words="od: some read error"):
    """D/od: an od that says WORDS on stderr and fails, whatever it is asked."""
    od = Path(d, "od")
    od.write_text(f"#!/bin/sh\necho '{words}' >&2\nexit 1\n")
    od.chmod(0o755)
    return Path(d)



def bash_function(text, name):
    """NAME's text from a bash file's TEXT: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    import re
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def sb_check(functions, var, first=None, call='secure_boot_on "$SB"', bash="bash"):
    """FUNCTIONS (bash: the check and the die it calls), then CALL with SB=VAR and
    the directory FIRST (or None) first on PATH, under set -euo pipefail, printing
    "on" or "off": SecureBootRead's sb_run for a script whose check is a function."""
    script = ("set -euo pipefail\n" + functions + f"\nSB='{var}'\n"
              + (f"PATH='{first}':$PATH\n" if first else "")
              + f"if {call}; then echo on; else echo off; fi\n")
    return subprocess.run([bash, "-c", script], capture_output=True, text=True, timeout=60)

class SecureBootRead:
    """The cases for a script's Secure Boot check in linuxlite-bootstrap.sh's
    form (secure_boot_on): no variable is off; the whole variable read, no -j or
    -N (uutils_od); four bytes of attributes and one of value, 1 on, 0 off; there
    but unreadable, another length or another value fails closed, od's own words
    in the refusal.  A mixin, before unittest.TestCase.  The test class gives

      sb_run(var, first): the check run on the variable file VAR (a Path, there
        or not), with the directory FIRST (or None) first on PATH after anything
        the script sets: a CompletedProcess whose stdout is "on" or "off" (a
        line), or empty with a nonzero exit and the refusal on stderr;
      sb_body(): the check's text, for the no-skip test;

    and, for test_sb_wired, the script's text SB_TEXT, the assignment naming the
    variable (SB_ASSIGN, e.g. "SB_VAR="), the check's call (SB_CALL), what must
    come before it (SB_AFTER: efivarfs mounted) and after it (SB_BEFORE: the
    first thing that touches the disk)."""

    SB_TEXT = None
    SB_ASSIGN = SB_CALL = ""
    SB_AFTER = SB_BEFORE = ()

    def sb_try(self, make=None, first=None):
        with tempfile.TemporaryDirectory() as t:
            v = Path(t, SB_NAME)
            if make is not None:
                make(v)
            return self.sb_run(v, first)

    def sb_state(self, data):
        r = self.sb_try(None if data is None else lambda v: v.write_bytes(data))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r.stdout.strip()

    def sb_refused(self, make, first=None):
        r = self.sb_try(make, first)
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.strip(), "", r.stderr)
        return r.stderr

    def test_sb_variable(self):
        self.assertEqual(self.sb_state(SB_ON), "on")
        self.assertEqual(self.sb_state(SB_OFF), "off")
        self.assertEqual(self.sb_state(b"\x07\x00\x00\x00\x01"), "on")
        self.assertEqual(self.sb_state(None), "off")

    def test_sb_fails_closed(self):
        # There but unreadable (a directory: od fails, or reads nothing),
        # empty, attributes only, a value that isn't 0 or 1, a value of more
        # than SecureBoot's one byte, a dangling link: never "off".
        self.assertIn("can't read", self.sb_refused(lambda v: v.mkdir()))
        self.assertIn("can't read", self.sb_refused(lambda v: v.write_bytes(b"")))
        self.assertIn("can't read", self.sb_refused(lambda v: v.write_bytes(SB_OFF[:4])))
        self.assertIn("value is 2", self.sb_refused(lambda v: v.write_bytes(SB_OFF[:4] + b"\x02")))
        self.assertIn("6 bytes", self.sb_refused(lambda v: v.write_bytes(SB_OFF + b"\x00")))
        self.assertIn("can't read", self.sb_refused(lambda v: v.symlink_to(Path(v.parent, "gone"))))
        if os.geteuid() != 0:     # (root reads a mode-000 file)
            def unreadable(v):
                v.write_bytes(SB_OFF)
                v.chmod(0)
            self.assertIn("can't read", self.sb_refused(unreadable))

    def test_sb_rescue_od(self):
        # The rescue's od can't skip in an efivarfs file: read whole, it
        # tells on from off.
        with tempfile.TemporaryDirectory() as b:
            od = uutils_od(b)
            for data, want in ((SB_OFF, "off"), (SB_ON, "on")):
                r = self.sb_try(lambda v: v.write_bytes(data), od)
                self.assertEqual((r.returncode, r.stdout.strip()), (0, want), r.stderr)

    def test_sb_od_failure_shown(self):
        # A failing od's own words go into the refusal, not to /dev/null.
        with tempfile.TemporaryDirectory() as b:
            err = self.sb_refused(lambda v: v.write_bytes(SB_OFF), failing_od(b))
        self.assertIn("can't read", err)
        self.assertIn("od: some read error", err)

    def test_sb_no_skip(self):
        body = self.sb_body()
        self.assertRegex(body, r"\bod -An -t ?u1 -v ")
        self.assertNotRegex(body, r"\bod\b[^\n]* -[jN]")

    def test_sb_wired(self):
        if self.SB_TEXT is None:
            self.skipTest("no script text given")
        t = self.SB_TEXT
        # EFI_GLOBAL_VARIABLE's GUID, the only SecureBoot variable named.
        self.assertNotIn(SB_BAD_GUID, t)
        self.assertIn(f"{self.SB_ASSIGN}/sys/firmware/efi/efivars/{SB_NAME}\n", t)
        self.assertEqual(t.count("SecureBoot-"), 1)
        self.assertEqual(t.count(self.SB_CALL), 1, self.SB_CALL)
        c = t.index(self.SB_CALL)
        for a in self.SB_AFTER:
            self.assertLess(t.index(a), c, a)
        for b in self.SB_BEFORE:
            self.assertLess(c, t.index(b), b)
