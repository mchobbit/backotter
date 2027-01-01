"""The two scripts in bko-backup's packages (docs/design/distribution.md, "Built (DI2)"):
stick/backup-package-install.sh (postinst, %post) and stick/backup-package-remove.sh (prerm, %preun).

Each runs in every shell found here (dash, bash as sh, busybox sh), with its paths moved under a
folder of the test's own and a stand-in systemctl that records its calls.  The service and the cron
file are what backup/src/setup/schedule.rs writes, read from its source.
"""

import fcntl
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
WT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
INSTALL = os.path.join(WT, "stick", "backup-package-install.sh")
REMOVE = os.path.join(WT, "stick", "backup-package-remove.sh")
SRC = os.path.join(WT, "backup", "src")

# (name, program, arguments): bash is called "sh", as where /bin/sh is bash (Fedora, openSUSE).
SHELLS = [(n, shutil.which(n), a) for n, a in (("dash", ["dash"]), ("bash", ["sh"]), ("busybox", ["busybox", "sh"]))
          if shutil.which(n)]

PACKAGE = "/usr/libexec/backotter/bko-backup"
TARBALL = "/usr/local/lib/backotter/bko-backup"
SERVICE = "etc/systemd/system/bko-backup.service"
TIMER = "etc/systemd/system/bko-backup.timer"
WANTS = "etc/systemd/system/timers.target.wants/bko-backup.timer"
STAMP = "var/lib/systemd/timers/stamp-bko-backup.timer"
CRON = "etc/cron.d/bko-backup"
LOCK = "run/backotter/bko-backup.lock"
STATE = "var/lib/backotter"
SOURCES = {"etc/apt/sources.list.d/backotter.sources": "backotter.sources", "etc/zypp/repos.d/backotter.repo": "backotter.repo",
           "etc/yum.repos.d/backotter.repo": "backotter.repo"}
UNITS = {SERVICE, TIMER, WANTS, STAMP}

CALLS = ["--quiet stop bko-backup.timer", "daemon-reload", "--quiet reset-failed bko-backup.service"]
STOPPED = "BackOtter: this package's daily backups are stopped.\n"
NAMES_TARBALL = "BackOtter: /%s is left as it is. It names the copy in /usr/local/lib/backotter.\n"
CHECK_IT = ("BackOtter: /%s wasn't written for this package and is left as it is.\n"
            "Check that it still works: without this package it may start nothing.\n")
SETUP = "BackOtter is installed. To set up backups of this computer, run: sudo bko-backup setup\n"
OFF = ("BackOtter: this computer's settings are here, but its daily backups are OFF.\n"
       "To start them again, run: sudo bko-backup setup\n")

# flock -n FD for a machine that has no flock program (the Mac): the same lock of the kernel's.
FLOCK = """#!%s
import fcntl, sys
try:
    fcntl.flock(int(sys.argv[2]), fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    sys.exit(1)
""" % sys.executable
# With PROBE, the stand-in systemctl also says whether the lock is held while it runs.  With CUT, it
# kills the script and itself.  A stop warns, as systemd's own does when the unit's file is gone.
SYSTEMCTL = """#!/bin/sh
echo "$*" >>"$CALLS"
[ -z "$PROBE" ] || "$PROBE" -c 'import fcntl, sys
try:
    fcntl.flock(open(sys.argv[1]), fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    print("held", file=open(sys.argv[2], "a"))' "$LOCK" "$CALLS"
[ -z "$CUT" ] || kill -KILL 0
case $* in *" stop "*) echo "Warning: The unit file changed on disk." >&2 ;; esac
[ "${RC:-0}" = 0 ] || echo "systemctl: failed: $*" >&2
exit "${RC:-0}"
"""


def rd(path):
    with open(path) as f:
        return f.read()


def schedule_texts():
    """What setup writes, from schedule.rs's format strings: the service, and the cron line with a
    user field and without one, each with {exe} still in it."""
    s = rd(os.path.join(SRC, "setup", "schedule.rs"))
    service = re.search(r'pub fn service_unit\(.*?"\\\n(.*?)"\n', s, re.S).group(1)
    cron = re.findall(r'writeln!\(s, "(\{minute\}.*?)"\)', s)
    return service, cron


class World:
    """An installed system's folders, in a folder of its own."""

    def __init__(self, test, systemd=True, flock=True):
        self.test = test
        self.d = os.path.realpath(tempfile.mkdtemp(prefix="t2-di2-"))
        test.addCleanup(shutil.rmtree, self.d, True)
        self.root = os.path.join(self.d, "root")
        self.bin = os.path.join(self.d, "bin")
        self.calls = os.path.join(self.d, "calls")
        for p in ("etc/systemd/system/timers.target.wants", "etc/cron.d", "run", "var/lib/systemd/timers"):
            os.makedirs(self.at(p))
        if systemd:
            os.makedirs(self.at("run/systemd/system"))
        os.mkdir(self.bin)
        for name in ("grep", "rm"):
            os.symlink(shutil.which(name), os.path.join(self.bin, name))
        self.program("systemctl", SYSTEMCTL)
        if flock and shutil.which("flock"):
            os.symlink(shutil.which("flock"), os.path.join(self.bin, "flock"))
        elif flock:
            self.program("flock", FLOCK)

    def at(self, path):
        return os.path.join(self.root, path.lstrip("/"))

    def program(self, name, text):
        self.put(os.path.join(self.bin, name), text, 0o755)

    def put(self, path, text="", mode=0o644):
        path = self.at(path) if not path.startswith(self.d) else path
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)
        os.chmod(path, mode)

    def exe(self, exe):
        """EXE as this world's script looks for it: only the tarball's copy is looked at as a file."""
        return self.root + exe if exe == TARBALL else exe

    def service(self, exe):
        self.put(SERVICE, schedule_texts()[0].replace("{exe}", self.exe(exe)).replace("{stop_s}", "90"))
        self.put(TIMER, "[Timer]\n")
        self.put(STAMP)
        os.symlink("../bko-backup.timer", self.at(WANTS))

    def cron(self, exe, line=0):
        text = schedule_texts()[1][line]
        for k, v in (("minute", "7"), ("hour", "3"), ("exe", self.exe(exe)), ("out", ">/dev/null 2>&1")):
            text = text.replace("{" + k + "}", v)
        self.put(CRON, "# Written by bko-backup setup.\n" + text + "\n")

    def state(self):
        for name in ("config.json", "password"):
            self.put(f"{STATE}/{name}", name, 0o600)

    def files(self):
        out = {}
        for top, dirs, names in os.walk(self.root):
            for n in dirs + names:
                p = os.path.join(top, n)
                what = os.readlink(p) if os.path.islink(p) else rd(p) if os.path.isfile(p) else "folder"
                out[os.path.relpath(p, self.root)] = (os.lstat(p).st_mode, what)
        return out

    def run(self, script, shell, *args, **env):
        """(exit status, output, errors, systemctl's calls, files gone).  Nothing else may change."""
        text = re.sub(r"(?<![\w.])/(etc|run|var|usr/local/lib/backotter/bko-backup)\b", self.root + r"/\1", rd(script))
        self.put(os.path.join(self.d, "script"), text)
        self.put(self.calls)
        before = self.files()
        _, program, argv = shell
        e = dict(PATH=self.bin, CALLS=self.calls, LOCK=self.at(LOCK), LC_ALL="C", **env)
        r = subprocess.run(argv + [os.path.join(self.d, "script")] + list(args), executable=program, env=e,
                           stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30, start_new_session=True)
        after = self.files()
        gone = set(before) - set(after)
        self.test.assertEqual(after, {k: v for k, v in before.items() if k not in gone})
        return (r.returncode, r.stdout.replace(self.root, ""), r.stderr.replace(self.root, ""),
                rd(self.calls).splitlines(), gone)


class Case(unittest.TestCase):
    maxDiff = None
    now = None

    def each(self, *args):
        """Every shell, with each of ARGS (a script's arguments, in one string)."""
        self.assertTrue(SHELLS)
        for shell in SHELLS:
            for a in args:
                self.now = f"{shell[0]}, arguments '{a}'"
                yield shell, a.split(" ") if a else []

    def _formatMessage(self, msg, standard):
        return f"{super()._formatMessage(msg, standard)}\n({self.now})"


class Remove(Case):
    def gone(self, w, shell, args, out, calls, gone):
        """The removal succeeds, says OUT and no error, makes CALLS, and takes the files GONE."""
        self.assertEqual(w.run(REMOVE, shell, *args), (0, out, "", calls, gone))

    def test_with_systemd(self):
        for shell, args in self.each("remove", "remove in-favour other 1.0", "0"):
            w = World(self)
            w.service(PACKAGE)
            self.gone(w, shell, args, STOPPED, CALLS, UNITS)

    def test_without_systemd(self):
        """A chroot, a container: the files go, and systemctl isn't called."""
        for shell, args in self.each("remove", "0"):
            w = World(self, systemd=False)
            w.service(PACKAGE)
            self.gone(w, shell, args, STOPPED, [], UNITS)

    def test_cron(self):
        for line in (0, 1):
            for shell, args in self.each("remove", "0"):
                w = World(self, systemd=False)
                w.cron(PACKAGE, line)
                self.gone(w, shell, args, STOPPED, [], {CRON})

    def test_service_and_cron(self):
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.service(PACKAGE)
            w.cron(PACKAGE)
            self.gone(w, shell, args, STOPPED, CALLS, UNITS | {CRON})

    def test_the_tarballs(self):
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.service(TARBALL)
            w.put(TARBALL, "", 0o755)
            self.gone(w, shell, args, NAMES_TARBALL % SERVICE, [], set())

    def test_one_of_each(self):
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.put(TARBALL, "", 0o755)
            w.service(PACKAGE)
            w.cron(TARBALL)
            self.gone(w, shell, args, NAMES_TARBALL % CRON + STOPPED, CALLS, UNITS)
            w = World(self)
            w.put(TARBALL, "", 0o755)
            w.service(TARBALL)
            w.cron(PACKAGE)
            self.gone(w, shell, args, NAMES_TARBALL % SERVICE + STOPPED, [], {CRON})

    def test_starts_something_else(self):
        """The tarball's service with its program gone, and a service or cron file that starts the
        package's link: whether they still work isn't known, so nothing says that backups go on."""
        for exe in (TARBALL, "/usr/sbin/bko-backup"):
            for shell, args in self.each("remove", "0"):
                w = World(self)
                w.service(exe)
                w.cron(exe)
                self.gone(w, shell, args, CHECK_IT % SERVICE + CHECK_IT % CRON, [], set())
        self.assertNotIn("go on", re.sub(r"(?m)^\s*#.*", "", rd(REMOVE)))

    def test_never_set_up(self):
        for shell, args in self.each("remove", "0"):
            self.gone(World(self), shell, args, "", [], set())

    def test_the_source_file(self):
        """It goes without a word, and another one stays.  (None: every other test.)"""
        for path, ours in SOURCES.items():
            ours = rd(os.path.join(WT, "stick", ours))
            # As `zypper mr -d` writes it: no comment, and one slash.
            zypper = re.sub(r"(?m)^#.*\n", "", ours).replace("enabled=1", "enabled=0").replace("file:///", "file:/")
            own = ours.replace("/usr/share/backotter/backotter-packages.asc", "/etc/keys/own.asc")
            for text, gone in ((ours, {path}), (zypper, {path}), (own, set())):
                for shell, args in self.each("remove", "0", "upgrade 0.2.1", "1"):
                    w = World(self)
                    w.put(path, text)
                    w.put(os.path.join(os.path.dirname(path), "other.repo"), "[other]\n")
                    self.gone(w, shell, args, "", [], gone if args[0] in ("remove", "0") else set())

    def test_what_stays_is_said(self):
        """run() holds the state folder to be as it was; the text names all that stays."""
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.service(PACKAGE)
            w.state()
            rc, out, err, calls, gone = w.run(REMOVE, shell, *args)
            self.assertEqual((rc, err, calls, gone), (0, "", CALLS, UNITS))
            self.assertTrue(out.startswith(STOPPED + "BackOtter: your backups are untouched"), out)
            for word in ("/var/lib/backotter ", "/var/log/backotter,", "/var/cache/backotter ", "only copy"):
                self.assertIn(word, out)

    def test_no_password_there(self):
        """A setup that made a repository and stopped: nothing says that the password is kept here."""
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.put(f"{STATE}/setup-made", "x", 0o600)
            self.gone(w, shell, args, "BackOtter: these stay on this computer:\n"
                      "  /var/lib/backotter, /var/log/backotter, /var/cache/backotter\n", [], set())

    def test_cut_short(self):
        """Killed while it stops the timer: each later word of the package's is that the backups are off,
        and the next removal does the rest."""
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.service(PACKAGE)
            w.state()
            rc, out, err, calls, gone = w.run(REMOVE, shell, *args, CUT="1")
            self.assertEqual((rc, out, err, calls, gone), (-9, "", "", CALLS[:1], {TIMER, WANTS}))
            for again in (["abort-remove"], ["configure", "0.2.0"], ["2"]):
                self.assertEqual(w.run(INSTALL, shell, *again), (0, OFF, "", [], set()))
            rc, out, err, calls, gone = w.run(REMOVE, shell, *args)
            self.assertEqual((rc, err, calls, gone), (0, "", CALLS, {SERVICE, STAMP}))
            self.assertTrue(out.startswith(STOPPED), out)

    def test_not_a_removal(self):
        """An upgrade, a downgrade, a reinstall: not a word, and nothing touched, though a backup runs."""
        for shell, args in self.each("upgrade 0.2.1", "1", "2", "failed-upgrade 0.2.0 0.2.1",
                                     "deconfigure in-favour other 1.0", ""):
            w = World(self)
            w.service(PACKAGE)
            w.cron(PACKAGE)
            w.state()
            w.put(LOCK)
            with open(w.at(LOCK)) as f:
                fcntl.flock(f, fcntl.LOCK_EX)
                self.gone(w, shell, args, "", [], set())

    def test_during_a_backup(self):
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.service(PACKAGE)
            w.cron(PACKAGE)
            w.state()
            w.put(LOCK)
            with open(w.at(LOCK)) as f:
                fcntl.flock(f, fcntl.LOCK_EX)
                rc, out, err, calls, gone = w.run(REMOVE, shell, *args)
                self.assertEqual((rc, out, calls, gone), (1, "", [], set()))
                self.assertIn("isn't removed: a backup, a check or setup is running now", err)
                self.assertIn("bko-backup status", err)
                self.assertIn("systemctl stop bko-backup.service", err)
            # It ended: the same removal works.
            self.assertEqual(w.run(REMOVE, shell, *args)[::4], (0, UNITS | {CRON}))

    def test_no_backup_starts_meanwhile(self):
        """The removal holds the lock itself while it stops the timer, and lets it go."""
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.service(PACKAGE)
            w.put(LOCK)
            rc, _, err, calls, gone = w.run(REMOVE, shell, *args, PROBE=sys.executable)
            self.assertEqual((rc, err, gone), (0, "", UNITS))
            self.assertEqual(calls, [x for c in CALLS for x in (c, "held")])
            with open(w.at(LOCK)) as f:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)

    def test_no_flock_program(self):
        for shell, args in self.each("remove", "0"):
            w = World(self, flock=False)
            w.service(PACKAGE)
            w.put(LOCK)
            with open(w.at(LOCK)) as f:
                fcntl.flock(f, fcntl.LOCK_EX)
                self.gone(w, shell, args, STOPPED, CALLS, UNITS)

    def test_systemctl_fails(self):
        for shell, args in self.each("remove", "0"):
            w = World(self)
            w.service(PACKAGE)
            rc, out, err, calls, gone = w.run(REMOVE, shell, *args, RC="1")
            self.assertEqual((rc, out, calls, gone), (0, STOPPED, CALLS, UNITS))
            self.assertIn("systemctl: failed: --quiet stop", err)


class Install(Case):
    def says(self, w, shell, args, out):
        self.assertEqual(w.run(INSTALL, shell, *args), (0, out, "", [], set()))

    def test_never_set_up(self):
        for shell, args in self.each("1", "configure", "configure "):
            self.says(World(self), shell, args, SETUP)
        for shell, args in self.each("2", "configure 0.2.0", "abort-remove", "abort-upgrade 0.2.1", "triggered x"):
            self.says(World(self), shell, args, "")

    def test_settings_and_no_timer(self):
        """Also after a removal that failed or was cut short, when dpkg names the earlier version."""
        for shell, args in self.each("1", "2", "configure", "configure ", "configure 0.2.0", "abort-remove"):
            w = World(self)
            w.state()
            self.says(w, shell, args, OFF)

    def test_settings_and_a_timer_or_a_cron_file(self):
        for path in (TIMER, CRON):
            for shell, args in self.each("2", "configure 0.2.0", "abort-remove"):
                w = World(self)
                w.state()
                w.put(path)
                self.says(w, shell, args, "")


class Texts(unittest.TestCase):
    def test_no_percent_sign(self):
        """rpm would expand it."""
        for p in (INSTALL, REMOVE):
            self.assertNotIn("%", rd(p))
            self.assertTrue(rd(p).startswith("#!/bin/sh\n"))

    def test_the_names_are_bko_backups(self):
        """The line that the removal looks for is what setup writes, and the paths are bko-backup's."""
        remove, install = rd(REMOVE), rd(INSTALL)
        ours = re.search(r"(?m)^ours='(.*)'$", remove).group(1)
        self.assertEqual(ours, PACKAGE + " run")
        service, cron = schedule_texts()
        starts = [x for x in service.splitlines() if x.startswith("ExecStart=")]
        self.assertEqual((len(starts), len(cron)), (1, 2))
        for line in starts + cron:
            self.assertIn(ours, line.replace("{exe}", PACKAGE))
            self.assertNotIn(ours, line.replace("{exe}", TARBALL))
        self.assertNotIn(ours, service.replace("{exe}", TARBALL))
        schedule, lock = rd(os.path.join(SRC, "setup", "schedule.rs")), rd(os.path.join(SRC, "lock.rs"))
        for text, line in ((schedule, 'UNIT_DIR: &str = "/etc/systemd/system"'), (schedule, f'CRON_FILE: &str = "/{CRON}"'),
                           (lock, 'LOCK_DIR: &str = "/run/backotter"'), (lock, 'LOCK_FILE: &str = "bko-backup.lock"')):
            self.assertIn(line, text)
        for path in ("units=/etc/systemd/system\n", f"cron=/{CRON}\n", f"lock=/{LOCK}\n", f"tarballs={TARBALL}\n"):
            self.assertIn(path, remove)
        for path in (f"/{STATE}/config.json ", f"/{TIMER} ", f"/{CRON} "):
            self.assertIn(path, install)


if __name__ == "__main__":
    unittest.main()
