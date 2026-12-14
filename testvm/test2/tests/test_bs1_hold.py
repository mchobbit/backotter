"""BackShot1All's hold (docs/design/bs1-all.md, "a. bs1-hold"): bs1-hold on
takes a sleep inhibitor, masks the sleep targets and stops and masks the
distro updaters this system has, each part once, all of it at runtime and
recorded in /run/bs1-hold/state; off undoes exactly what the state says; no
systemd, nothing at all.  It must never hold what bs1-backup and bs1-verify
hold and judge themselves (bs1-common's UPDATERS, SNAPSHOTTERS,
UPDATER_DAEMONS, SYSUPDATE_MASK).

No root, no systemd: fakes for id, systemctl and systemd-run, whose units
are files under T/u (loaded, active, masked), and BS1_HOLD_ROOT in front of
/run."""

import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
HOLD = BS1 / "bs1-hold"
SHELLS = [s for s in ("sh", "dash", "busybox") if shutil.which(s)]

SLEEP = ["sleep.target", "suspend.target", "hibernate.target", "hybrid-sleep.target", "suspend-then-hibernate.target"]
# The spec's list, word for word.
SPEC_UNITS = """apt-daily.timer apt-daily.service apt-daily-upgrade.timer apt-daily-upgrade.service
unattended-upgrades.service dnf-makecache.timer dnf-makecache.service dnf-automatic.timer dnf-automatic-install.timer
dnf-automatic-download.timer dnf-automatic-notifyonly.timer dnf5-automatic.timer packagekit.service
packagekit-offline-update.service fwupd-refresh.timer pamac-mirrorlist.timer pamac-cleancache.timer tuxedo-tomte.timer
tuxedo-tomte.service transactional-update.timer rebootmgr.service pve-daily-update.timer pop-system-updater.service
mintupdate-automation-upgrade.timer mintupdate-automation-autoremove.timer snapd.service snapd.socket""".split()

SYSTEMCTL = r"""#!/bin/sh
echo "systemctl $*" >>"$T/log"
U=$T/u
case $1 in
show) u=$4
    if [ -e "$U/masked/$u" ]; then echo LoadState=masked
    elif [ -e "$U/loaded/$u" ]; then echo LoadState=loaded
    else echo LoadState=not-found; fi ;;
is-active) [ "$2" = --quiet ] && u=$3 || u=$2; [ -e "$U/active/$u" ] ;;
stop) [ ! -e "$U/fail-stop/$2" ] || exit 1; rm -f "$U/active/$2" ;;
start) [ ! -e "$U/fail-start/$2" ] || exit 1; [ ! -e "$U/masked/$2" ] || exit 1; touch "$U/active/$2" ;;
mask) [ "$2" = --runtime ] || exit 9; [ ! -e "$U/fail-mask/$3" ] || exit 1; touch "$U/masked/$3" ;;
unmask) [ "$2" = --runtime ] || exit 9; [ ! -e "$U/fail-unmask/$3" ] || exit 1; rm -f "$U/masked/$3" ;;
*) exit 9 ;;
esac
"""
SYSTEMD_RUN = r"""#!/bin/sh
echo "systemd-run $*" >>"$T/log"
[ ! -e "$T/u/fail-run" ] || exit 1
case "$*" in --unit=bs1-hold-inhibit\ --collect\ systemd-inhibit\ *) touch "$T/u/active/bs1-hold-inhibit.service" ;; *) exit 9 ;; esac
"""


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


def words(text, name):
    """NAME="..." in a shell file, its words."""
    m = re.search(rf'^{name}="([^"]*)"', text, re.M)
    assert m, f"no {name}= in it"
    return m.group(1).split()


def base(unit):
    return re.sub(r"\.(service|timer|socket|target)$", "", unit)


class Units(unittest.TestCase):
    def test_the_spec_list(self):
        self.assertEqual(words(HOLD.read_text(), "HOLD_UNITS"), SPEC_UNITS)
        self.assertEqual(words(HOLD.read_text(), "SLEEP_TARGETS"), SLEEP)

    def test_never_bs1_commons_own(self):
        """What bs1-backup and bs1-verify stop and judge themselves: by name,
        whatever the suffix (UPDATERS and SNAPSHOTTERS name none)."""
        common = (BS1 / "bs1-common").read_text()
        theirs = set()
        for n in ("UPDATERS", "SNAPSHOTTERS", "UPDATER_DAEMONS", "SYSUPDATE_MASK"):
            w = words(common, n)
            self.assertTrue(w, n)
            theirs |= {base(u) for u in w}
        self.assertEqual({base(u) for u in words(HOLD.read_text(), "HOLD_UNITS")} & theirs, set())

    def test_posix(self):
        for sh in SHELLS:
            with self.subTest(sh=sh):
                argv = [sh, "-n", str(HOLD)] if sh != "busybox" else [sh, "sh", "-n", str(HOLD)]
                r = subprocess.run(argv, capture_output=True, text=True)
                self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertTrue(HOLD.read_text().startswith("#!/bin/sh\n"))
        self.assertTrue(os.access(HOLD, os.X_OK))


class Case(unittest.TestCase):
    sh = "sh"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-hold-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        for d in ("loaded", "active", "masked", "fail-mask", "fail-stop", "fail-start", "fail-unmask"):
            (self.t / "u" / d).mkdir(parents=True)
        self.root = self.t / "root"
        (self.root / "run/systemd/system").mkdir(parents=True)
        exe(self.t / "bin/id", '#!/bin/sh\n[ "$1" = -u ] || exit 9\ncat "$T/uid"\n')
        (self.t / "uid").write_text("0\n")
        exe(self.t / "bin/systemctl", SYSTEMCTL)
        exe(self.t / "bin/systemd-run", SYSTEMD_RUN)
        for u in SLEEP:
            self.unit(u)

    def unit(self, name, *states):
        (self.t / "u/loaded" / name).touch()
        for s in states:
            (self.t / "u" / s / name).touch()

    def go(self, *args):
        (self.t / "log").unlink(missing_ok=True)
        r = subprocess.run([self.sh, str(HOLD), *args], capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t),
                                "BS1_HOLD_ROOT": str(self.root)})
        log = self.t / "log"
        return r, log.read_text().splitlines() if log.exists() else []

    @property
    def state(self):
        p = self.root / "run/bs1-hold/state"
        return p.read_text().splitlines() if p.exists() else None

    def has(self, kind):
        return sorted(p.name for p in (self.t / "u" / kind).iterdir())

    def files(self):
        return sorted(str(p.relative_to(self.root)) for p in self.root.rglob("*") if p.is_file())


class Hold(Case):
    def test_usage(self):
        for args in ((), ("up",), ("on", "off")):
            with self.subTest(args=args):
                r, log = self.go(*args)
                self.assertEqual((r.returncode, log), (2, []))
                self.assertIn("usage: bs1-hold on|off|status", r.stderr)

    def test_root_only(self):
        (self.t / "uid").write_text("1000\n")
        for w in ("on", "off", "status"):
            r, log = self.go(w)
            self.assertEqual((r.returncode, log), (3, []))

    def test_no_systemd(self):
        shutil.rmtree(self.root / "run/systemd")
        for w in ("on", "off", "status"):
            with self.subTest(w=w):
                r, log = self.go(w)
                self.assertEqual((r.returncode, r.stdout, log), (0, "HOLD=none\n", []))
        self.assertEqual(self.files(), [])

    def test_on(self):
        self.unit("apt-daily.timer", "active")
        self.unit("apt-daily.service", "active")
        self.unit("snapd.socket", "active")
        self.unit("dnf-makecache.service")          # loaded, not running: masked only
        self.unit("packagekit.service", "masked")   # someone's mask: left alone
        self.unit("uupd.service", "active")         # bs1-common's UPDATERS: never
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.state, ["inhibit", *(f"masked {u}" for u in SLEEP),
                                      "stopped apt-daily.timer", "masked apt-daily.timer",
                                      "stopped apt-daily.service", "masked apt-daily.service",
                                      "masked dnf-makecache.service",
                                      "stopped snapd.socket", "masked snapd.socket"])
        self.assertEqual(r.stdout.splitlines()[-1], "HOLD=on")
        self.assertEqual(len(r.stdout.splitlines()), 1 + len(self.state))
        run, = [ln for ln in log if ln.startswith("systemd-run")]
        self.assertEqual(run, "systemd-run --unit=bs1-hold-inhibit --collect systemd-inhibit --what=sleep:idle:handle-lid-switch "
                              "--who=BackShot1 --why=BackShot1All --mode=block sleep infinity")
        self.assertIn("uupd.service", self.has("active"))
        self.assertNotIn("uupd.service", self.has("masked"))
        self.assertFalse([ln for ln in log if "packagekit" in ln and not ln.startswith("systemctl show")])
        self.assertTrue(all(ln.split()[1] in ("show", "is-active", "stop", "mask") for ln in log if ln.startswith("systemctl")))
        self.assertTrue(all("--runtime" in ln for ln in log if " mask " in ln))
        self.assertEqual(self.files(), ["run/bs1-hold/state"])

    def test_on_again_changes_nothing(self):
        self.unit("apt-daily.timer", "active")
        self.go("on")
        state = self.state
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.state, state)
        self.assertEqual([ln for ln in log if re.match(r"systemd-run|systemctl (stop|mask|start)", ln)], [])
        self.assertEqual(r.stdout.splitlines()[-1], "HOLD=on")

    def test_a_dead_inhibitor_comes_back(self):
        self.go("on")
        (self.t / "u/active/bs1-hold-inhibit.service").unlink()
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len([ln for ln in log if ln.startswith("systemd-run")]), 1)
        self.assertEqual(self.state.count("inhibit"), 1)

    def test_off(self):
        self.unit("apt-daily.timer", "active")
        self.unit("apt-daily.service", "active")
        self.unit("snapd.service", "active")
        self.unit("packagekit.service", "active")
        self.unit("tuxedo-tomte.service", "active")
        self.unit("fwupd-refresh.timer", "masked")
        self.go("on")
        r, log = self.go("off")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines()[-1], "HOLD=off")
        self.assertIsNone(self.state)
        self.assertEqual(self.files(), [])
        # Its masks gone, another's kept; what waits for its time started
        # again, a job (apt-daily.service, tomte) left for its timer.
        self.assertEqual(self.has("masked"), ["fwupd-refresh.timer"])
        self.assertEqual(self.has("active"), ["apt-daily.timer", "packagekit.service", "snapd.service"])
        self.assertIn("systemctl stop bs1-hold-inhibit.service", log)
        self.assertTrue(all("--runtime" in ln for ln in log if " unmask " in ln))
        self.assertLess(max(i for i, ln in enumerate(log) if " unmask " in ln),
                        min(i for i, ln in enumerate(log) if " start " in ln))

    def test_off_without_state(self):
        r, log = self.go("off")
        self.assertEqual((r.returncode, r.stdout), (0, "HOLD=off\n"))
        self.assertFalse([ln for ln in log if re.match(r"systemctl (stop|unmask|start)", ln)])

    def test_status(self):
        r, _ = self.go("status")
        self.assertEqual((r.returncode, r.stdout), (1, "HOLD=off\n"))
        self.go("on")
        r, _ = self.go("status")
        self.assertEqual(r.returncode, 0)
        self.assertEqual(r.stdout.splitlines(), ["HOLD=on", *self.state])
        # The inhibitor gone: not held, whatever the state says.
        (self.t / "u/active/bs1-hold-inhibit.service").unlink()
        r, _ = self.go("status")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stdout.splitlines()[0], "HOLD=off")
        self.go("off")
        r, log = self.go("status")
        self.assertEqual((r.returncode, r.stdout), (1, "HOLD=off\n"))
        self.assertFalse([ln for ln in log if re.match(r"systemd-run|systemctl (stop|mask|unmask|start)", ln)])

    def test_a_failure_is_recorded_and_undone(self):
        self.unit("apt-daily.timer", "active")
        self.unit("snapd.socket", "active")
        (self.t / "u/fail-mask/apt-daily.timer").touch()
        r, _ = self.go("on")
        self.assertEqual(r.returncode, 1)
        self.assertIn("couldn't mask apt-daily.timer", r.stderr)
        # Stopped, not masked: recorded so, and the rest went on.
        self.assertIn("stopped apt-daily.timer", self.state)
        self.assertNotIn("masked apt-daily.timer", self.state)
        self.assertIn("masked snapd.socket", self.state)
        r, _ = self.go("off")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.has("active"), ["apt-daily.timer", "snapd.socket"])
        self.assertEqual(self.has("masked"), [])

    def test_no_inhibitor_is_a_failure(self):
        (self.t / "u/fail-run").touch()
        r, _ = self.go("on")
        self.assertEqual(r.returncode, 1)
        self.assertNotIn("inhibit", self.state)
        self.assertIn(f"masked {SLEEP[0]}", self.state)

    def test_what_off_cant_undo_stays(self):
        self.unit("snapd.socket", "active")
        self.go("on")
        (self.t / "u/fail-unmask/snapd.socket").touch()
        r, _ = self.go("off")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.state, ["masked snapd.socket", "stopped snapd.socket"])
        (self.t / "u/fail-unmask/snapd.socket").unlink()
        r, _ = self.go("off")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIsNone(self.state)
        self.assertEqual(self.has("active"), ["snapd.socket"])


@unittest.skipUnless(shutil.which("dash"), "needs dash")
class HoldDash(Hold):
    sh = "dash"


if __name__ == "__main__":
    unittest.main()
