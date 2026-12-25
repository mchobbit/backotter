"""BackShot1 on MX Linux 25.4 under its default init, Debian's sysvinit, with
systemd's systemctl installed beside it (docs/design/mx.md, "BackShot1"):
bs1-common's wait for rc to end, what failed_units and the snapshot timers
ask there, and bs1-verify's two checks of a boot.  The rehearsal of
2026-12-24 failed on them: systemctl says "offline" for as long as it is
asked.  No root, no MX: each function runs from the script's own text on a
fake PID 1, inittab, systemctl and ps; the match on rc's name also on real
processes, laid out as MX's and as Debian's."""

import contextlib
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

BASH, Base, exe, function, BS1 = M.BASH, M.Base, M.exe, M.function, M.BS1
COMMON, VERIFY = BS1 / "bs1-common", BS1 / "bs1-verify"

# MX 25.4's /etc/inittab: its runlevels, a power line and its gettys, with
# some of its comments.
INITTAB = """\
# /etc/inittab: init(8) configuration.

# The default runlevel.
id:5:initdefault:

# Boot-time system configuration/initialization script.
# This is run first except when booting in emergency (-b) mode.
si::sysinit:/etc/init.d/rcS

# What to do in single-user mode.
~~:S:wait:/sbin/sulogin

l0:0:wait:/etc/init.d/rc 0
l1:1:wait:/etc/init.d/rc 1
l2:2:wait:/etc/init.d/rc 2
l3:3:wait:/etc/init.d/rc 3
l4:4:wait:/etc/init.d/rc 4
l5:5:wait:/etc/init.d/rc 5
l6:6:wait:/etc/init.d/rc 6
z6:6:respawn:/sbin/sulogin
pf::powerwait:/etc/init.d/powerfail start

1:2345:respawn:/sbin/getty --noclear 38400 tty1
2:2345:respawn:/sbin/getty 38400 tty2
# Example how to put a getty on a serial line (for a terminal)
#T0:23:respawn:/sbin/getty -L ttyS0 9600 vt100
"""
# What init has for children once rc is through (ps's own lines): the
# services, and the gettys.
SERVICES = "/usr/sbin/sshd\n/usr/sbin/NetworkManager\n/usr/sbin/lightdm\n"
GETTYS = "/sbin/getty --noclear 38400 tty1\n/sbin/getty 38400 tty2\n"
RUNNING, UNSEEN = "sysvinit: its rc still running", "sysvinit: none of inittab's respawn entries started, which wait for rc"


@unittest.skipUnless(BASH, "needs bash")
class Mx(Base):
    FUNCTIONS = ("pid1_name", "is_systemd_booted", "is_sysv_rc", "initd_rc_running", "initd_respawned", "system_settled", "failed_units", "failed_units_by",
                 "hold_snapshotters")

    def setUp(self):
        super().setUp()
        self.pid1("init", "/usr/lib/sysvinit/init")
        (self.t / "inittab").write_text(INITTAB)
        (self.t / "slept").touch()
        self.children(SERVICES + GETTYS)
        # What it says and returns where systemd isn't PID 1.
        self.systemctl('echo "System has not been booted with systemd as init system (PID 1). Can\'t operate." >&2\n'
                       '[ "$1" != is-system-running ] || echo offline\nexit 1\n')

    def pid1(self, comm, exe_):
        p = self.t / "proc1"
        shutil.rmtree(p, True)
        p.mkdir()
        (p / "comm").write_text(comm + "\n")
        (p / "exe").symlink_to(exe_)

    def children(self, text):
        """PID 1's, as ps lists them when it is asked for those."""
        (self.t / "children").write_text(text)
        exe(self.bin / "ps", f"#!/bin/sh\n[ \"$*\" = '-ww --ppid 1 -o args=' ] || exit 2\ncat '{self.t}/children'\n")

    def systemctl(self, body):
        exe(self.bin / "systemctl", f"#!/bin/sh\necho \"systemctl $*\" >>{self.log}\n{body}")

    def lib(self):
        # (The scripts' own options: bs1-common sets -uo pipefail, not -e.)
        return ("set +e\n"
                f'PID1="{self.t}/proc1" INITTAB="{self.t}/inittab" INITD_RC="{self.t}/etc/init.d/rc {self.t}/usr/lib/init/rc"\n'
                "RC_M=/nonexistent RC_D_RC=/nonexistent PCLINUXOS_RELEASE=/nonexistent OSTYPE=linux-gnu SNAPSHOTTERS=snapper-timeline\n"
                "is_puppy() { false; }\nis_easyos() { false; }\nis_dinit() { false; }\nsay() { echo \"say $*\"; }\n"
                f'sleep() {{ echo "$1" >>"{self.t}/slept"; }}\n' + "".join(function(COMMON, n) for n in self.FUNCTIONS))

    def rc_for(self, rounds):
        """rc runs for the first ROUNDS times it is looked for."""
        return f'initd_rc_running() {{ [[ $(wc -l <"{self.t}/slept") -lt {rounds} ]]; }}\n'

    def slept(self):
        return (self.t / "slept").read_text().split()

    def settled(self, script=""):
        (self.t / "slept").write_text("")
        r = self.bash(self.lib() + script + "system_settled\n")
        return r.returncode, r.stdout.strip()


class Settled(Mx):
    def test_the_boot_is_over(self):
        self.assertEqual(self.settled(self.rc_for(0)), (0, "sysv-rc-finished"))
        self.assertEqual(self.slept(), [])
        self.assertEqual(self.logged(), [], "systemctl has nothing to say here")

    def test_waits_for_rc(self):
        self.assertEqual(self.settled(self.rc_for(3)), (0, "sysv-rc-finished"))
        self.assertEqual(self.slept(), ["5"] * 3)

    def test_rc_that_never_ends(self):
        # The gettys of the runlevel before don't hide it.
        self.assertEqual(self.settled(self.rc_for(1000)), (1, RUNNING))
        self.assertEqual(self.slept(), ["5"] * 60, "5 minutes")

    def test_rc_by_another_name(self):
        # Not seen running, yet init hasn't gone on: not a finished boot.
        self.children(SERVICES + "/sbin/getty 38400 tty3\n/sbin/getty 38400 tty2 --noclear\n")
        self.assertEqual(self.settled(self.rc_for(0)), (1, UNSEEN))
        self.assertEqual(self.slept(), ["5"] * 60)
        self.children("")
        self.assertEqual(self.settled(self.rc_for(0)), (1, UNSEEN))

    def test_one_respawn_entry_is_enough(self):
        # Someone has logged in on tty1: login took its getty's place.
        self.children(SERVICES + "/bin/login -p --\n/sbin/getty 38400 tty2\n")
        self.assertEqual(self.settled(self.rc_for(0)), (0, "sysv-rc-finished"))

    def test_spacing_and_marks_in_inittab(self):
        (self.t / "inittab").write_text("l5:5:wait:/etc/init.d/rc 5\n1:2345:respawn:+/sbin/getty  --noclear\t38400 tty1 \n")
        self.assertEqual(self.settled(self.rc_for(0)), (0, "sysv-rc-finished"))

    def test_no_respawn_entry(self):
        # Then only the processes can tell.
        (self.t / "inittab").write_text("".join(x for x in INITTAB.splitlines(True) if ":respawn:" not in x or x[0] == "#"))
        self.children(SERVICES)
        self.assertEqual(self.settled(self.rc_for(2)), (0, "sysv-rc-finished"))
        self.assertEqual(self.slept(), ["5"] * 2)
        self.assertEqual(self.settled(self.rc_for(1000)), (1, RUNNING))

    def test_awks(self):
        # MX's awk is mawk.
        for name in ("mawk", "gawk", "busybox"):
            if path := shutil.which(name):
                with self.subTest(awk=name):
                    exe(self.bin / "awk", f"#!/bin/sh\nexec {path} {'awk ' if name == 'busybox' else ''}\"$@\"\n")
                    self.assertEqual(self.settled(self.rc_for(0)), (0, "sysv-rc-finished"))
                    self.children(SERVICES)
                    self.assertEqual(self.settled(self.rc_for(0)), (1, UNSEEN))
                    self.children(SERVICES + GETTYS)


class ElsewhereAsBefore(Mx):
    """What isn't Debian's sysvinit beside systemctl: the new functions never
    look for rc there, and a systemctl counts only where systemd is PID 1
    (is_systemd_booted)."""

    NOT_ASKED = 'initd_rc_running() { echo asked; }\ninitd_respawned() { echo asked; }\n'

    def test_mx_booted_by_systemd(self):
        self.pid1("systemd", "/usr/lib/systemd/systemd")
        self.systemctl('case $1 in is-system-running) echo running ;; --failed) echo "bad.service loaded failed failed Bad" ;; *) exit 3 ;; esac\n')
        self.assertEqual(self.settled(self.NOT_ASKED), (0, "running"))
        r = self.bash(self.lib() + "failed_units; failed_units_by; hold_snapshotters\n")
        self.assertEqual((r.returncode, r.stdout), (0, "bad.service\nsystemd\n"), r.stderr)
        self.assertIn("systemctl is-active -q snapper-timeline.timer", self.logged())

    def test_a_sysvinit_without_systemctl(self):
        # Devuan's: nothing here tells, said at once.
        gone = self.NOT_ASKED + 'command() { [[ $2 != systemctl && $2 != herd ]] && builtin command "$@"; }\n'
        self.assertEqual(self.settled(gone), (0, "no-systemd"))
        self.assertEqual(self.slept(), [])
        r = self.bash(self.lib() + gone + "failed_units; failed_units_by || echo nothing\n")
        self.assertEqual((r.returncode, r.stdout), (0, "nothing\n"), r.stderr)

    def test_another_sysvinit_or_init_with_systemctl(self):
        for what, comm, path, inittab in (
                ("another rc", "init", "/usr/sbin/init", "si::sysinit:/etc/rc.d/rc.sysinit\nl5:5:wait:/etc/rc.d/rc 5\n"),
                ("the line is a comment", "init", "/usr/sbin/init", INITTAB.replace("\nl", "\n#l")),
                ("only rcS", "init", "/usr/sbin/init", "id:5:initdefault:\nsi::sysinit:/etc/init.d/rcS\n"),
                ("only at a shutdown", "init", "/usr/sbin/init", "l0:0:wait:/etc/init.d/rc 0\nl6:6:wait:/etc/init.d/rc 6\n"),
                ("another program", "init", "/usr/sbin/init", "l5:5:wait:/etc/init.d/rc.local 5\n"),
                ("no inittab", "init", "/usr/sbin/init", None),
                ("busybox", "init", "/usr/bin/busybox", INITTAB),
                ("runit, its inittab left over", "runit", "/usr/sbin/runit", INITTAB)):
            with self.subTest(what=what):
                self.pid1(comm, path)
                (self.t / "inittab").unlink(missing_ok=True)
                if inittab is not None:
                    (self.t / "inittab").write_text(inittab)
                self.assertEqual(self.settled(self.NOT_ASKED), (0, "no-systemd"))
                self.assertEqual(self.bash(self.lib() + "failed_units_by || echo nothing").stdout, "nothing\n")

    def test_debians_own_names(self):
        for rc in ("/etc/init.d/rc", "/lib/init/rc", "/usr/lib/init/rc"):
            with self.subTest(rc=rc):
                (self.t / "inittab").write_text(INITTAB.replace("/etc/init.d/rc ", rc + " "))
                self.assertEqual(self.settled(self.rc_for(1)), (0, "sysv-rc-finished"))
                self.assertEqual(self.slept(), ["5"])

    def test_a_caller_without_the_new_parts(self):
        # As the other systems' tests take the old functions by themselves.
        r = self.bash(self.lib() + "unset -v INITD_RC\nunset -f is_sysv_rc initd_rc_running initd_respawned\n"
                      "system_settled || true\nfailed_units_by || true\nhold_snapshotters\n")
        self.assertEqual((r.returncode, r.stdout), (0, "no-systemd\n"), r.stderr)
        self.assertNotIn("command not found", r.stderr)


class Services(Mx):
    def test_nothing_tells_which_failed(self):
        # Until 2026-12-24 "systemd", whose empty list then passed for one.
        r = self.bash(self.lib() + "failed_units || true\nfailed_units_by || echo nothing\n")
        self.assertEqual((r.returncode, r.stdout), (0, "nothing\n"), r.stderr)

    def test_no_timer_to_hold(self):
        r = self.bash(self.lib() + "hold_snapshotters\n")
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.assertEqual(self.logged(), [])


class Verify(Mx):
    """bs1-verify's two checks of the boot, as written."""

    BOOT, UNIT = "the boot finished", "no unit fails that didn't before the backup"

    def verify(self, script):
        base = self.t / "run/baseline"
        base.mkdir(parents=True, exist_ok=True)
        (base / "failed-units.txt").write_text("")
        (base / "failed-units-by.txt").write_text("")
        v = VERIFY.read_text()
        a = v.index("if [[ $state == no-systemd ]]")
        r = self.bash(self.lib() + script + function(VERIFY, "boot_finished") + f'RUN="{self.t}/run" ATTEMPT="{self.t}/run" cron_at_boot=\n'
                      'not_applicable() { echo "n/a $1"; }\n'
                      'check() { local w=$1 why; shift; if why=$("$@"); then echo "ok $w"; else echo "FAIL $w: $why"; fi; }\n'
                      "settled=0\nstate=$(system_settled) || settled=$?\n" + v[a:v.index('check "the same swap is in use"', a)])
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def test_a_finished_boot(self):
        self.assertEqual(self.verify(self.rc_for(2)),
                         [f"ok {self.BOOT} (system state: sysv-rc-finished)",
                          f"n/a {self.UNIT}: nothing here tells which failed under this init (init)"])

    def test_rc_still_running(self):
        self.assertEqual(self.verify(self.rc_for(1000))[0],
                         f'FAIL {self.BOOT} (system state: {RUNNING}): the boot hadn\'t finished after 5 min: it was still "{RUNNING}"')
        self.children(SERVICES)
        self.assertEqual(self.verify(self.rc_for(0))[0],
                         f'FAIL {self.BOOT} (system state: {UNSEEN}): the boot hadn\'t finished after 5 min: it was still "{UNSEEN}"')

    def test_offline_is_still_no_finished_boot(self):
        r = self.bash(function(VERIFY, "boot_finished")
                      + "for s in offline unknown no-systemd 'sysv-rc-finished '; do ! boot_finished \"$s\" 0; ! boot_finished \"$s\" 1; done >/dev/null\n"
                      "! boot_finished sysv-rc-finished 1 >/dev/null\nboot_finished sysv-rc-finished 0\n")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)


@unittest.skipUnless(BASH and Path("/proc/self/cmdline").exists(), "needs /proc and GNU grep")
class RcsName(Mx):
    """The match on real processes, each started as init starts it."""

    def setUp(self):
        super().setUp()
        for d in ("etc/init.d", "lib/init", "usr/lib/init", "usr/lib/init-diversity"):
            (self.t / d).mkdir(parents=True)

    def script(self, rel, body="echo up\nread -r _\n"):
        exe(self.t / rel, "#!/bin/sh\n" + body)

    def link(self, rel, to):
        (self.t / rel).symlink_to(self.t / to)

    @contextlib.contextmanager
    def up(self, rel, *args):
        p = subprocess.Popen([str(self.t / rel), *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(p.stdout.readline(), "up\n")
            yield
        finally:
            p.stdin.close()
            p.wait(30)
            p.stdout.close()

    def seen(self, names=("etc/init.d/rc", "lib/init/rc", "usr/lib/init/rc")):
        r = self.bash(f'INITD_RC="{" ".join(str(self.t / n) for n in names)}"\n{function(COMMON, "initd_rc_running")}'
                      "if initd_rc_running; then echo yes; else echo no; fi\n")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return r.stdout.strip()

    def test_the_names_are_these(self):
        self.assertIn('\nINITD_RC="/etc/init.d/rc /lib/init/rc /usr/lib/init/rc"\n', COMMON.read_text())
        self.assertIn("\nINITTAB=/etc/inittab\n", COMMON.read_text())

    def test_mx(self):
        # init-diversity-tools' wrapper (rc.sh, and rcS.sh the same with S).
        self.script("usr/lib/init/rc")
        self.script("usr/lib/init-diversity/rc.sh", f'exec {self.t}/usr/lib/init/rc "$@"\n')
        self.link("etc/init.d/rc", "usr/lib/init-diversity/rc.sh")
        with self.up("etc/init.d/rc", "5"):
            self.assertEqual(self.seen(), "yes")
            # Why inittab's own name isn't enough: no process has it.
            self.assertEqual(self.seen(["etc/init.d/rc"]), "no")
        self.assertEqual(self.seen(), "no")

    def test_debian(self):
        self.script("lib/init/rc")
        self.link("etc/init.d/rc", "lib/init/rc")
        self.script("lib/init/rcS", f"exec {self.t}/etc/init.d/rc S\n")
        self.link("etc/init.d/rcS", "lib/init/rcS")
        for name, *args in (("etc/init.d/rc", "5"), ("etc/init.d/rcS",)):
            with self.subTest(name=name), self.up(name, *args):
                self.assertEqual(self.seen(), "yes")

    def test_not_a_longer_name(self):
        for name in ("etc/init.d/rc.local", "etc/init.d/rcS", "usr/lib/init/rc-sysinit"):
            self.script(name)
            with self.subTest(name=name), self.up(name, "start"):
                self.assertEqual(self.seen(), "no")

    def test_not_greps_own_arguments(self):
        body = function(COMMON, "initd_rc_running", [("/proc/[0-9]*/cmdline", "/proc/self/cmdline")])
        r = self.bash(f'INITD_RC="/etc/init.d/rc /lib/init/rc /usr/lib/init/rc"\n{body}if initd_rc_running; then echo yes; else echo no; fi\n')
        self.assertEqual((r.returncode, r.stdout), (0, "no\n"), r.stderr)


if __name__ == "__main__":
    unittest.main()
