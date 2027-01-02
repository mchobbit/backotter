"""BackShot1All's hold (docs/design/bs1-all.md, "a. bs1-hold"): bs1-hold on
takes a sleep inhibitor, masks the sleep targets and stops and masks the
distro updaters this system has, each part once, all of it at runtime and
recorded in /run/bs1-hold/state; off undoes exactly what the state says; no
systemd, nothing at all.  It must never hold what bs1-backup and bs1-verify
hold and judge themselves (bs1-common's UPDATERS, SNAPSHOTTERS,
UPDATER_DAEMONS, SYSUPDATE_MASK).

No root, no systemd: fakes for id, systemctl, runuser, setpriv and systemd-run, whose
units are files under T/u (loaded, active, masked), and BS1_HOLD_ROOT in front
of /run, of /proc/1 (PID 1's comm and exe: systemd or not) and of the user
units' directories."""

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
mintupdate-automation-upgrade.timer mintupdate-automation-autoremove.timer snapd.service snapd.socket cachyos-rate-mirrors.timer""".split()

SYSTEMCTL = r"""#!/bin/sh
echo "systemctl $*" >>"$T/log"
U=$T/u
case "$1 $2 $3" in
"--global mask --runtime") [ ! -e "$U/fail-mask/$4" ] || exit 1
    mkdir -p "$BS1_HOLD_ROOT/run/systemd/user" && ln -s /dev/null "$BS1_HOLD_ROOT/run/systemd/user/$4"; exit ;;
"--global unmask --runtime") [ ! -e "$U/fail-unmask/$4" ] || exit 1; rm "$BS1_HOLD_ROOT/run/systemd/user/$4"; exit ;;
"--user daemon-reload "|"--user stop "*) [ ! -e "$U/fail-user" ] || { echo "Failed to connect" >&2; exit 1; }; exit ;;
esac
case $1 in
show) eval "u=\${$#}"; shift
    while [ $# -gt 1 ]; do
        [ "$1" = -p ] || exit 9
        p=$2; shift 2
        case $p in
        LoadState) if [ -e "$U/masked/$u" ]; then v=masked; elif [ -e "$U/loaded/$u" ]; then v=loaded; else v=not-found; fi ;;
        ActiveState) v=inactive
            for s in active activating deactivating reloading; do [ ! -e "$U/$s/$u" ] || v=$s; done ;;
        SubState) if [ -e "$U/autorestart/$u" ]; then v=auto-restart; else v=start; fi ;;
        Job) v=$(cat "$U/job/$u" 2>/dev/null); [ -n "$v" ] || continue ;;
        Triggers) v=$(cat "$U/triggers/$u" 2>/dev/null) ;;
        *) exit 9 ;;
        esac
        echo "$p=$v"
    done ;;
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


# The fake sleep: each unit of T/u/done-after (a count of sleeps) finishes
# when its count runs out: inactive, or active should T/u/then-active have it,
# or a job of the boot's (T/u/job).  An active one of T/u/runs ends by itself so.
SLEEP_BIN = r"""#!/bin/sh
echo "sleep $*" >>"$T/log"
for f in "$T"/u/runs/*; do
    [ -e "$f" ] || continue
    n=$(($(cat "$f") - 1)); u=${f##*/}
    if [ "$n" -gt 0 ]; then echo "$n" >"$f"; else rm -f "$f" "$T/u/active/$u"; fi
done
for f in "$T"/u/done-after/*; do
    [ -e "$f" ] || continue
    n=$(($(cat "$f") - 1)); u=${f##*/}
    if [ "$n" -gt 0 ]; then echo "$n" >"$f"; continue; fi
    rm -f "$f" "$T/u/activating/$u" "$T/u/deactivating/$u"
    if [ -e "$T/u/job/$u" ]; then       # its job's turn: it starts, and runs for two sleeps
        rm "$T/u/job/$u"; touch "$T/u/active/$u"; echo 2 >"$T/u/runs/$u"; continue
    fi
    [ ! -e "$T/u/then-active/$u" ] || touch "$T/u/active/$u"
done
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
        for n in ("HOLD_UNITS", "FINISH_UNITS"):
            self.assertEqual({base(u) for u in words(HOLD.read_text(), n)} & theirs, set(), n)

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
        for d in ("loaded", "active", "masked", "fail-mask", "fail-stop", "fail-start", "fail-unmask",
                  "activating", "deactivating", "reloading", "autorestart", "triggers", "done-after", "then-active",
                  "job", "runs"):
            (self.t / "u" / d).mkdir(parents=True)
        self.root = self.t / "root"
        (self.root / "run").mkdir(parents=True)
        self.pid1("systemd")
        exe(self.t / "bin/id", '#!/bin/sh\ncase $1:$2 in -u:) cat "$T/uid" ;; -nu:1000) echo m ;; -g:1000) echo 1001 ;; -nu:*|-g:*) exit 1 ;; *) exit 9 ;; esac\n')
        exe(self.t / "bin/runuser", '#!/bin/sh\n[ "$1 $3" = "-u --" ] || exit 9\necho "runuser $2 ${5#XDG_RUNTIME_DIR=$BS1_HOLD_ROOT}" >>"$T/log"\nshift 3\nexec "$@"\n')
        (self.t / "uid").write_text("0\n")
        exe(self.t / "bin/systemctl", SYSTEMCTL)
        exe(self.t / "bin/systemd-run", SYSTEMD_RUN)
        exe(self.t / "bin/sleep", SLEEP_BIN)
        for u in SLEEP:
            self.unit(u)

    def pid1(self, comm, exe=None):
        """PID 1 as bs1-hold reads it: ROOT/proc/1/comm, and its exe link."""
        d = self.root / "proc/1"
        d.mkdir(parents=True, exist_ok=True)
        (d / "comm").write_text(comm + "\n")
        (d / "exe").unlink(missing_ok=True)
        if exe:
            (d / "exe").symlink_to(exe)

    def unit(self, name, *states):
        (self.t / "u/loaded" / name).touch()
        for s in states:
            (self.t / "u" / s / name).touch()

    def go(self, *args, **env):
        (self.t / "log").unlink(missing_ok=True)
        r = subprocess.run([self.sh, str(HOLD), *args], capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t),
                                "BS1_HOLD_ROOT": str(self.root), **env})
        log = self.t / "log"
        return r, log.read_text().splitlines() if log.exists() else []

    @property
    def state(self):
        p = self.root / "run/bs1-hold/state"
        return p.read_text().splitlines() if p.exists() else None

    def has(self, kind):
        return sorted(p.name for p in (self.t / "u" / kind).iterdir())

    def files(self):
        return sorted(str(p.relative_to(self.root)) for p in (self.root / "run").rglob("*") if p.is_file())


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
        """PID 1 decides, not /run/systemd/system: KaOS's dinit makes that
        directory (its rcboot.sh) and keeps systemctl, which can't work there;
        its /sbin/init is a link to dinit."""
        (self.root / "run/systemd/system").mkdir(parents=True)
        for comm, exe in (("dinit", None), ("init", "/usr/bin/dinit"), ("init", "/usr/bin/dinit (deleted)"),
                          ("init", "/sbin/init"), ("runit", None), ("", None)):
            self.pid1(comm, exe)
            for w in ("on", "off", "status"):
                with self.subTest(comm=comm, exe=exe, w=w):
                    r, log = self.go(w)
                    self.assertEqual((r.returncode, r.stdout, log), (0, "HOLD=none\n", []))
        shutil.rmtree(self.root / "proc")
        r, log = self.go("on")
        self.assertEqual((r.returncode, r.stdout, log), (0, "HOLD=none\n", []))
        self.assertEqual(self.files(), [])

    def test_systemd_started_as_init(self):
        """PID 1 started as /sbin/init, a link to systemd: held."""
        self.pid1("init", "/usr/lib/systemd/systemd")
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("inhibit", self.state)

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

    def test_an_updater_at_work_is_waited_for(self):
        """apt-daily-upgrade.service running unattended-upgrade (a oneshot:
        activating, which is-active calls not active): never stopped, waited
        for, then masked; its timer stopped and masked before."""
        self.unit("apt-daily-upgrade.timer", "active")
        self.unit("apt-daily-upgrade.service", "activating")
        (self.t / "u/done-after/apt-daily-upgrade.service").write_text("3\n")
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("systemctl stop apt-daily-upgrade.service", log)
        self.assertEqual(len([ln for ln in log if ln.startswith("sleep ")]), 3)
        self.assertLess(max(i for i, ln in enumerate(log) if ln.startswith("sleep ")),
                        log.index("systemctl mask --runtime apt-daily-upgrade.service"))
        self.assertLess(log.index("systemctl mask --runtime apt-daily-upgrade.timer"),
                        log.index("sleep 5"))
        self.assertEqual(self.state[-3:], ["stopped apt-daily-upgrade.timer", "masked apt-daily-upgrade.timer",
                                           "masked apt-daily-upgrade.service"])
        self.assertIn("apt-daily-upgrade.service is activating: waiting", r.stdout)
        self.assertEqual(r.stdout.splitlines()[-1], "HOLD=on")

    def test_an_updater_that_doesnt_finish_is_a_failure(self):
        self.unit("dnf-makecache.service", "activating")
        r, log = self.go("on", BS1_HOLD_WAIT="12")
        self.assertEqual(r.returncode, 1)
        self.assertIn("dnf-makecache.service is still activating after 12s", r.stderr)
        self.assertNotIn("systemctl stop dnf-makecache.service", log)
        self.assertEqual(len([ln for ln in log if ln.startswith("sleep ")]), 3)
        # Masked all the same, so that off undoes it.
        self.assertIn("masked dnf-makecache.service", self.state)
        self.assertEqual(self.has("activating"), ["dnf-makecache.service"])
        for bad in ("ten", "-5", "1.5"):
            r, log = self.go("on", BS1_HOLD_WAIT=bad)
            self.assertEqual((r.returncode, log), (2, []))

    def test_running_states(self):
        """Reloading counts as running; deactivating is waited for; a
        restart loop (activating, auto-restart) is stopped at once; one
        activating that comes up is stopped once it has."""
        self.unit("packagekit.service", "reloading")
        self.unit("snapd.service", "activating")
        (self.t / "u/done-after/snapd.service").write_text("1\n")
        (self.t / "u/then-active/snapd.service").touch()
        self.unit("tuxedo-tomte.service", "activating", "autorestart")
        self.unit("rebootmgr.service", "deactivating")
        (self.t / "u/done-after/rebootmgr.service").write_text("2\n")
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        for u in ("packagekit.service", "snapd.service", "tuxedo-tomte.service"):
            self.assertIn(f"stopped {u}", self.state)
        self.assertNotIn("stopped rebootmgr.service", self.state)
        self.assertNotIn("systemctl stop rebootmgr.service", log)
        self.assertEqual(len([ln for ln in log if ln.startswith("sleep ")]), 2)
        self.assertNotIn("snapd.service", self.has("active"))

    def test_a_timers_own_job_is_waited_for(self):
        """dnf-automatic.timer's dnf-automatic.service, which the list doesn't
        name: waited for after the timer is masked, never stopped or masked."""
        self.unit("dnf-automatic.timer", "active")
        (self.t / "u/triggers/dnf-automatic.timer").write_text("dnf-automatic.service")
        self.unit("dnf-automatic.service", "activating")
        (self.t / "u/done-after/dnf-automatic.service").write_text("2\n")
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertLess(log.index("systemctl mask --runtime dnf-automatic.timer"), log.index("sleep 5"))
        self.assertFalse([ln for ln in log if re.match(r"systemctl (stop|mask).* dnf-automatic\.service", ln)])
        self.assertEqual(self.has("activating"), [])
        # Still at work after the wait: a failure.
        self.go("off")
        self.unit("dnf-automatic.service", "activating")
        r, _ = self.go("on", BS1_HOLD_WAIT="5")
        self.assertEqual(r.returncode, 1)
        self.assertIn("dnf-automatic.service is still activating after 5s", r.stderr)
        # One the list names is left to its own turn (apt-daily-upgrade).
        self.go("off")
        (self.t / "u/activating/dnf-automatic.service").unlink()
        self.unit("apt-daily-upgrade.timer", "active")
        (self.t / "u/triggers/apt-daily-upgrade.timer").write_text("apt-daily-upgrade.service")
        self.unit("apt-daily-upgrade.service", "activating")
        r, log = self.go("on", BS1_HOLD_WAIT="0")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stderr.count("apt-daily-upgrade.service is still activating"), 1)

    REALIGN = "pear-firmware-realign.service"

    def test_a_boots_one_job_runs_to_its_end(self):
        """pearOS's pear-firmware-realign.service is Type=simple, so active
        while its pacman works: never stopped, waited for, then masked."""
        self.unit(self.REALIGN, "active")
        (self.t / "u/runs" / self.REALIGN).write_text("3\n")
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn(f"systemctl stop {self.REALIGN}", log)
        self.assertEqual(len([ln for ln in log if ln.startswith("sleep ")]), 3)
        self.assertLess(max(i for i, ln in enumerate(log) if ln.startswith("sleep ")),
                        log.index(f"systemctl mask --runtime {self.REALIGN}"))
        self.assertEqual(self.state[-1], f"masked {self.REALIGN}")
        self.assertEqual(r.stdout.count("waiting for it to finish"), 1)
        self.assertEqual(r.stdout.splitlines()[-1], "HOLD=on")
        # Nothing of it is started again.
        r, log = self.go("off")
        self.assertEqual((r.returncode, self.state, self.has("masked")), (0, None, []))
        self.assertNotIn(f"systemctl start {self.REALIGN}", log)

    def test_a_boots_one_job_not_started_yet(self):
        """The hold came before the network was up (x13, 2027-01-01): inactive,
        but its start is a job of the boot's.  Not masked until it has run."""
        self.unit(self.REALIGN)
        (self.t / "u/job" / self.REALIGN).write_text("231\n")
        (self.t / "u/done-after" / self.REALIGN).write_text("2\n")
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len([ln for ln in log if ln.startswith("sleep ")]), 4)
        self.assertNotIn(f"systemctl stop {self.REALIGN}", log)
        self.assertEqual((self.has("active"), self.state[-1]), (["bs1-hold-inhibit.service"], f"masked {self.REALIGN}"))

    def test_a_boots_one_job_done_or_endless(self):
        self.unit(self.REALIGN)                     # it ran before, as on the restored system
        r, log = self.go("on")
        self.assertEqual((r.returncode, self.state[-1]), (0, f"masked {self.REALIGN}"))
        self.assertFalse([ln for ln in log if ln.startswith("sleep ")])
        self.go("off")
        self.unit(self.REALIGN, "active")
        r, log = self.go("on", BS1_HOLD_WAIT="12")
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"{self.REALIGN} hasn't finished after 12s", r.stderr)
        self.assertNotIn(f"systemctl stop {self.REALIGN}", log)
        self.assertIn(f"masked {self.REALIGN}", self.state)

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

    def user_unit(self, *uids, name="gnome-software.service", to=None):
        """A user unit, and the users UIDS' systemd running."""
        p = self.root / "usr/lib/systemd/user" / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.symlink_to(to) if to else p.touch()
        for uid in uids:
            d = self.root / f"run/user/{uid}/systemd"
            d.mkdir(parents=True)
            (d / "private").touch()

    def test_gnome_software(self):
        """A user's own updater (Vanilla OS on x13, 2026-12-31): masked for
        every user, then stopped for each whose systemd runs; a greeter's
        user without a name is passed over; off only unmasks it."""
        self.user_unit(1000, 60578)
        mask = self.root / "run/systemd/user/gnome-software.service"
        r, log = self.go("on")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.state[-1], "usermasked gnome-software.service")
        self.assertEqual(os.readlink(mask), "/dev/null")
        want = ["systemctl --global mask --runtime gnome-software.service",
                "runuser m /run/user/1000", "systemctl --user daemon-reload",
                "runuser m /run/user/1000", "systemctl --user stop gnome-software.service"]
        self.assertEqual([ln for ln in log if "--user" in ln or "--global" in ln or "runuser" in ln], want)
        # Again: no second mask or line of the state.
        state = self.state
        r, log = self.go("on")
        self.assertEqual((r.returncode, r.stderr, self.state), (0, "", state))
        self.assertFalse([ln for ln in log if "--global" in ln])
        (self.t / "u/fail-unmask/gnome-software.service").touch()
        r, _ = self.go("off")
        self.assertEqual((r.returncode, self.state), (1, ["usermasked gnome-software.service"]))
        (self.t / "u/fail-unmask/gnome-software.service").unlink()
        r, log = self.go("off")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertFalse(mask.is_symlink())
        self.assertIsNone(self.state)
        self.assertIn("systemctl --user daemon-reload", log)
        self.assertFalse([ln for ln in log if " start gnome" in ln])

    def test_gnome_software_without_runuser(self):
        """GNOME OS has no runuser (x13, 2027-01-01): setpriv, by the user's
        numbers.  Neither there: a failure, which says why."""
        (self.t / "bin/runuser").unlink()
        for c in ("sh", "env", "cat", "sed", "grep", "mkdir", "mv", "rm", "ln", "touch", "readlink"):
            (self.t / "bin" / c).symlink_to(shutil.which(c))
        path = {"PATH": str(self.t / "bin")}
        sh, self.sh = self.sh, shutil.which(self.sh)
        self.addCleanup(setattr, self, "sh", sh)
        self.user_unit(1000, 60578)
        r, _ = self.go("on", **path)
        self.assertEqual(r.returncode, 1)
        self.assertRegex(r.stderr, r"user 1000: systemctl --user daemon-reload: .*setpriv.*not found")
        exe(self.t / "bin/setpriv", '#!/bin/sh\n[ "$4" = -- ] || exit 9\n'
            'echo "setpriv $1 $2 $3 ${6#XDG_RUNTIME_DIR=$BS1_HOLD_ROOT}" >>"$T/log"\nshift 4\nexec "$@"\n')
        r, log = self.go("on", **path)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        by = "setpriv --reuid=1000 --regid=1001 --clear-groups /run/user/1000"
        self.assertEqual([ln for ln in log if "--user" in ln or "setpriv" in ln],
                         [by, "systemctl --user daemon-reload", by, "systemctl --user stop gnome-software.service"])
        r, log = self.go("off", **path)
        self.assertEqual((r.returncode, r.stderr, self.state), (0, "", None))
        self.assertIn(by, log)

    def test_gnome_software_before_the_login(self):
        self.user_unit()
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("usermasked gnome-software.service", self.state)
        self.assertFalse([ln for ln in log if "runuser" in ln])

    def test_gnome_software_masked_by_someone(self):
        self.user_unit(1000, to="/dev/null")
        r, log = self.go("on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse([ln for ln in (*log, *self.state) if "gnome" in ln])

    def test_gnome_software_not_held_is_a_failure(self):
        self.user_unit(1000)
        for f, said in (("fail-mask/gnome-software.service", "couldn't mask the users' gnome"), ("fail-user", "couldn't stop a user's gnome")):
            with self.subTest(f):
                (self.t / "u" / f).touch()
                r, _ = self.go("on")
                self.assertEqual(r.returncode, 1)
                self.assertIn(said, r.stderr)
                if f == "fail-user":
                    self.assertIn("user 1000: systemctl --user daemon-reload: Failed to connect", r.stderr)
                (self.t / "u" / f).unlink()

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
