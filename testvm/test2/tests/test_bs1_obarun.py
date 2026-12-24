"""BackShot1 under 66 (Obarun, docs/design/obarun.md): bs1-adopt's
init_system (PID 1 66-scandir) and start_service's 66 arm, bs1-common's
system_settled, failed_units and failed_units_by under 66, bs1-verify's
boot_finished, and the controller's ON_HOST_SH (root's login shell on
Obarun is zsh).  The 66 outputs are the rehearsal's (run 2: `66 status`'s
tree and each service's Status line).  No root, no 66: each function runs
from the script's own text, its absolute paths moved under a temporary
directory, with a fake 66 (and a fake timeout, as macOS has none).  Also
start_mdns under 66 (no avahi frontend: mDNS skipped, the user's decision of
2026-12-15), the hostname check's boot@system configuration, and every 66
call bounded by timeout.  Runs on bash 3.2."""

import os
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

ADOPT, BASH, Base, exe, function = M.ADOPT, M.BASH, M.Base, M.exe, M.function
BS1 = M.BS1
COMMON, VERIFY, CONTROLLER = BS1 / "bs1-common", BS1 / "bs1-verify", BS1 / "backshot1"

# `66 status`'s tree, as run 2 printed it (in part), and each service's
# Status line.
TREE = """In tree: global
\\
|-sshd-log (pid=765, state=Enabled, type=classic, tree=global)
|-dbus (pid=768, state=Enabled, type=classic, tree=global)
|-sshd (pid=767, state=Enabled, type=classic, tree=global)
`-66-userd (pid=773, state=Enabled, type=classic, tree=global)

In tree: boot
\\
|-boot@system:mount-proc (pid=done, state=Enabled, type=oneshot, tree=boot)
|-boot@system:udevd (pid=504, state=Enabled, type=classic, tree=boot)
|-boot@system:devices-crypttab (pid=done, state=Disabled, type=oneshot, tree=boot)
`-boot@system (pid=done, state=Enabled, type=module, tree=boot)
"""
UP = {
    "sshd-log": "enabled, up (pid 765) since 2s by boot",
    "dbus": "enabled, up (pid 768) since 2s by boot",
    "sshd": "enabled, up (pid 767) since 2s by boot",
    "66-userd": "enabled, up (pid 773) since 2s by event",
    "boot@system:mount-proc": "enabled, done since 4s by boot",
    "boot@system:udevd": "enabled, up (pid 504) since 4s by boot",
    "boot@system:devices-crypttab": "disabled, done since 4s by boot",
    "boot@system": "enabled, done since 2s by boot",
}
ESC = "\033"

# A fake 66: `66 status` prints T/tree; `66 status NAME` a few fields, its
# Status from T/st/NAME (coloured, as 66 colours its words); enable and
# restart are logged, and make NAME up when T/comes-up exists; start makes it
# up when T/start-up exists.
FAKE_66 = r"""#!/bin/sh
echo "66 $*" >>"$T/log"
case $1 in
status)
    [ $# -ge 2 ] || { cat "$T/tree"; exit 0; }
    [ -e "$T/st/$2" ] || { echo "66: fatal: service $2 not available" >&2; exit 1; }
    printf 'Name        : %s\nVersion     : 0.9.2.0\nIn tree     : global\nStatus      : \033[1;32m%s\033[0m\nType        : classic\n' "$2" "$(cat "$T/st/$2")"
    ;;
enable|restart)
    shift; [ "$1" != --start ] || shift
    [ ! -e "$T/comes-up" ] || echo "enabled, up (pid 900) since 0s by self" >"$T/st/$1"
    ;;
start)
    [ ! -e "$T/start-up" ] || echo "enabled, up (pid 901) since 0s by self" >"$T/st/$2"
    ;;
esac
"""
# A fake timeout: logs its arguments to T/tlog and runs the command, or,
# when the command is T/hang's line, says it timed out (124) without it.
FAKE_TIMEOUT = r"""#!/bin/sh
echo "timeout $*" >>"$T/tlog"
while :; do case $1 in -k|-s) shift 2 ;; -*) shift ;; *) break ;; esac; done
shift
if [ -e "$T/hang" ] && [ "$*" = "$(cat "$T/hang")" ]; then exit 124; fi
exec "$@"
"""


class S66(Base):
    def setUp(self):
        super().setUp()
        self.st = self.t / "st"
        self.st.mkdir()
        (self.t / "tree").write_text(TREE)
        exe(self.bin / "66", FAKE_66)
        exe(self.bin / "timeout", FAKE_TIMEOUT)
        for n, s in UP.items():
            (self.st / n).write_text(s + "\n")
        self.root = self.t / "root"

    def bash(self, script, shell=None, timeout=120):
        return subprocess.run([shell or BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True,
                              timeout=timeout, env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin",
                                                    "LC_ALL": "C", "HOME": str(self.t), "T": str(self.t)})

    def logged66(self):
        return [ln for ln in self.logged() if not ln.startswith("66 status")]

    def moved(self, name, path=None):
        """NAME from bs1-adopt (or PATH), its /etc and /usr under T/root."""
        return re.sub(r"(?<![\w.])/(etc|usr)/", f"{self.root}/\\1/", function(path or ADOPT, name))

    def assert_bounded(self):
        """Every 66 call went through timeout -k 5 SECONDS."""
        tl = (self.t / "tlog").read_text().splitlines() if (self.t / "tlog").exists() else []
        self.assertTrue(self.logged())
        self.assertEqual([re.sub(r"^timeout -k 5 \d+ ", "", ln) for ln in tl if ln.startswith("timeout -k 5 ")],
                         self.logged())


@unittest.skipUnless(BASH, "needs bash")
class InitSystem(S66):
    def init(self, comm, exe_path="", with_66=True):
        if not with_66:
            (self.bin / "66").unlink()
        r = self.bash(f"distro=obarun\n{function(ADOPT, 'init_system')}\ninit_system {comm} '{exe_path}'\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def test_66_scandir_is_66(self):
        self.assertEqual(self.init("66-scandir"), "66")
        # Started as /sbin/init (an execline script there): its executable.
        self.assertEqual(self.init("init", "/usr/bin/66-scandir"), "66")
        self.assertEqual(self.init("init", "/usr/bin/66-scandir (deleted)"), "66")

    def test_without_its_66_it_isnt(self):
        self.assertEqual(self.init("66-scandir", with_66=False), "sysv")

    def test_others_are_as_before(self):
        self.assertEqual(self.init("s6-svscan"), "s6")
        self.assertEqual(self.init("dinit"), "dinit")
        self.assertEqual(self.init("init", "/usr/bin/dinit"), "dinit")
        self.assertEqual(self.init("systemd"), "systemd")


@unittest.skipUnless(BASH, "needs bash")
class StartService(S66):
    def setUp(self):
        super().setUp()
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")
        (self.root / "usr/share/66/service").mkdir(parents=True)
        (self.root / "etc/66/service").mkdir(parents=True)

    def run_fn(self, call):
        return self.bash(f"init=66\n{function(ADOPT, 's66_status')}\n{self.moved('s66_frontend')}\n"
                         f"{self.moved('start_service')}\n{call}\n")

    def frontend(self, name, local=False):
        (self.root / ("etc/66/service" if local else "usr/share/66/service") / name).write_text("[Main]\n")

    def test_status_line(self):
        r = self.bash(f"{function(ADOPT, 's66_status')}\ns66_status sshd; s66_status nothere || echo none")
        self.assertEqual(r.stdout, f"{UP['sshd']}\nnone\n", r.stderr)

    def test_down_is_enabled_and_started(self):
        self.frontend("sshd")
        (self.st / "sshd").write_text("disabled, down since 3s\n")
        (self.t / "comes-up").touch()
        r = self.run_fn("start_service ssh sshd")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.logged66(), ["66 enable --start sshd"])

    def test_up_is_restarted(self):
        # obinstall enabled sshd: adopt's host key needs a restart.
        self.frontend("sshd")
        r = self.run_fn("start_service ssh sshd")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.logged66(), ["66 enable --start sshd", "66 restart sshd"])
        self.assert_bounded()

    def test_enabled_but_down_is_started(self):
        # Enabled already, and down: `66 enable --start` leaves it so, and
        # `66 start` starts it.
        self.frontend("sshd")
        (self.st / "sshd").write_text("enabled, down (exitcode 1) since 3s\n")
        (self.t / "start-up").touch()
        r = self.run_fn("start_service ssh sshd")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.logged66(), ["66 enable --start sshd", "66 start sshd"])
        self.assert_bounded()

    def test_a_hanging_enable_is_cut_short(self):
        # Its timeout's 124 is no answer: the Status line decides.
        self.frontend("sshd")
        (self.st / "sshd").write_text("enabled, down since 3s\n")
        (self.t / "hang").write_text("66 enable --start sshd\n")
        (self.t / "start-up").touch()
        r = self.run_fn("start_service ssh sshd")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.logged66(), ["66 start sshd"])

    def test_no_status_under_set_e(self):
        # 66 knows no such service (its status fails): under set -e as in
        # bs1-adopt, start_service still says so and returns 1.
        self.frontend("sshd")
        (self.st / "sshd").unlink()
        r = self.run_fn("start_service ssh sshd")
        self.assertEqual(r.returncode, 1)
        self.assertIn("couldn't start any of: ssh sshd", r.stderr)
        self.assertEqual(self.logged66(), ["66 enable --start sshd"])

    def test_local_frontend(self):
        self.frontend("sshd", local=True)
        (self.st / "sshd").write_text("disabled, down since 3s\n")
        (self.t / "comes-up").touch()
        r = self.run_fn("start_service sshd")
        self.assertEqual((r.returncode, r.stderr), (0, ""))

    def test_never_up_fails(self):
        self.frontend("sshd")
        (self.st / "sshd").write_text("enabled, down since 3s\n")
        r = self.run_fn("rc=0; start_service ssh sshd || rc=$?; echo rc=$rc")
        self.assertEqual(r.stdout, "rc=1\n", r.stderr)
        self.assertIn("couldn't start any of: ssh sshd", r.stderr)
        self.assertEqual(self.logged66(), ["66 enable --start sshd", "66 start sshd"])

    def test_no_avahi_frontend(self):
        # Obarun has none (an open item, docs/design/obarun.md): nothing is
        # made up for it.
        r = self.run_fn("rc=0; start_service avahi-daemon avahidaemon || rc=$?; echo rc=$rc")
        self.assertEqual(r.stdout, "rc=1\n", r.stderr)
        self.assertIn("couldn't start any of: avahi-daemon avahidaemon", r.stderr)
        self.assertEqual(self.logged66(), [])


@unittest.skipUnless(BASH, "needs bash")
class Mdns(S66):
    """start_mdns under 66 with no avahi frontend: skipped (the user,
    2026-12-15), before anything is installed or started; with one, as
    before.  The controller reaches such a testbed by its address."""

    STUBS = ('SOURCE_HOST=a100 distro=obarun\n'
             'image_system() { return 1; }\npkg_install() { echo "pkg_install $*"; }\n'
             'start_service() { echo "start_service $*"; }\nrunning() { return 0; }\n'
             'with_script() { echo "$1"; }\n')

    def setUp(self):
        super().setUp()
        (self.root / "usr/share/66/service").mkdir(parents=True)
        (self.root / "etc/66/service").mkdir(parents=True)
        exe(self.bin / "avahi-daemon", "#!/bin/sh\nexit 0\n")     # the JWM theme's
        exe(self.bin / "dbus-send", "#!/bin/sh\nexit 0\n")

    def mdns(self, init="66"):
        r = self.bash(f"init={init}\n{self.STUBS}{self.moved('s66_frontend')}{self.moved('start_mdns')}start_mdns\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_no_frontend_skips(self):
        out = self.mdns().replace(str(self.root), "")
        self.assertEqual(out, "== no avahi frontend for 66 (/etc/66/service, /usr/share/66/service): "
                              "mDNS skipped, reach a100 by its address\n")
        self.assertEqual(self.logged(), [])
        # Without avahi installed too: nothing installed for it.
        (self.bin / "avahi-daemon").unlink()
        self.assertNotIn("pkg_install", self.mdns())

    def test_a_frontend_is_started(self):
        for local in (False, True):
            for d in ("etc/66/service", "usr/share/66/service"):
                for f in (self.root / d).iterdir():
                    f.unlink()
            (self.root / ("etc/66/service" if local else "usr/share/66/service") / "avahi-daemon").write_text("[Main]\n")
            with self.subTest(local=local):
                self.assertEqual(self.mdns().splitlines()[-1], "start_service avahi-daemon avahidaemon")

    def test_other_inits_as_before(self):
        self.assertEqual(self.mdns("runit").splitlines()[-1], "start_service avahi-daemon avahidaemon")

    def test_the_controller_finds_it_by_its_mac(self):
        # find_host sweeps the ARP table for a testbed's MACs when no .local
        # name answers (test_bs1_steps' FindHost); every testbed's conf has
        # its onboard MACs, and BS1_HOST names an address outright.
        for conf in ("a100", "x13", "g3"):
            with self.subTest(conf=conf):
                self.assertRegex((BS1 / f"{conf}.conf").read_text(), r"(?m)^ONBOARD_MACS=\S")
        fh = function(CONTROLLER, "find_host")
        self.assertIn("host_sweep", fh)
        self.assertIn("Obarun", CONTROLLER.read_text()[:CONTROLLER.read_text().index("\nfind_host() {")][-600:])


@unittest.skipUnless(BASH, "needs bash")
class Hostname66(S66):
    """set_hostname's check of boot@system's HOSTNAME: the configuration 66
    uses (its version link, else the installed 66's version, else the
    newest), the line matched exactly."""

    def conf(self, version, host):
        d = self.root / "etc/66/conf/boot@system" / version
        d.mkdir(parents=True)
        (d / "boot@system").write_text(f"HOSTNAME=!{host}\nKEYMAP=!us\nCRYPTTAB=!yes\n")

    def link(self, version):
        (self.root / "etc/66/conf/boot@system/version").symlink_to(self.root / "etc/66/conf/boot@system" / version)

    def check(self, host="a100"):
        r = self.bash(f"SOURCE_HOST='{host}'\n{self.moved('s66_boot_conf')}{self.moved('s66_hostname_check')}"
                      "s66_hostname_check\n")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        return r.stderr

    def setUp(self):
        super().setUp()
        exe(self.bin / "pacman", "#!/bin/sh\nexit 1\n")

    def test_the_version_links(self):
        self.conf("0.9.1.0", "a100")
        self.conf("0.9.2.0", "other")
        self.link("0.9.2.0")
        self.assertIn("/boot@system/version/boot@system) names another host at boot", self.check())
        self.assertIn("66 configure -r 'HOSTNAME=!a100' boot@system", self.check())
        (self.root / "etc/66/conf/boot@system/version").unlink()
        self.link("0.9.1.0")
        self.assertEqual(self.check(), "")

    def test_the_installed_66s_then_the_newest(self):
        self.conf("0.9.2.0", "a100")
        self.conf("0.10.0.0", "other")
        self.assertIn("/0.10.0.0/boot@system) names another host", self.check())
        exe(self.bin / "pacman", '#!/bin/sh\n[ "$*" = "-Q 66" ] && echo "66 0.9.2.0-1"\n')
        self.assertEqual(self.check(), "")

    def test_exactly(self):
        self.conf("0.9.2.0", "ax100")
        self.link("0.9.2.0")
        self.assertIn("names another host", self.check("a.100"))
        self.assertIn("names another host", self.check("a100"))
        self.assertEqual(self.check("ax100"), "")

    def test_none(self):
        self.assertIn("(none found) names another host", self.check())

    def test_set_hostname_calls_it(self):
        self.assertIn("[[ $init != 66 ]] || s66_hostname_check", function(ADOPT, "set_hostname"))


@unittest.skipUnless(BASH, "needs bash")
class Boot66(S66):
    """system_settled, failed_units and failed_units_by under 66, and
    bs1-verify's boot_finished."""

    def setUp(self):
        super().setUp()
        (self.t / "proc1").mkdir()
        (self.t / "proc1/comm").write_text("66-scandir\n")
        (self.t / "proc1/exe").symlink_to("/usr/bin/66-scandir")

    def lib(self):
        c = COMMON.read_text()
        return (f'PID1="{self.t}/proc1" RC_M=/nonexistent RC_D_RC=/nonexistent PCLINUXOS_RELEASE=/nonexistent\n'
                "sleep() { :; }\nis_puppy() { false; }\nis_easyos() { false; }\n"
                + "".join(function(COMMON, n) for n in ("pid1_name", "dinit_services", "s66_services", "system_settled",
                                                        "failed_units", "failed_units_by"))
                + re.search(r"^is_dinit\(\) .*\n", c, re.M).group(0)
                + re.search(r"^is_66\(\) .*\n", c, re.M).group(0))

    def test_settled(self):
        r = self.bash(self.lib() + "system_settled; failed_units; failed_units_by\n")
        self.assertEqual((r.returncode, r.stdout), (0, "66-finished\n66\n"), r.stderr)

    def test_changing_then_settled(self):
        # The fake answers starting until its third `66 status sshd`.
        (self.st / "sshd").write_text(f"enabled, {ESC}[33mstarting{ESC}[0m\n")
        exe(self.bin / "66", FAKE_66.replace(
            'case $1 in\n',
            'n=$(grep -c "^66 status sshd$" "$T/log")\n'
            '[ "$n" -lt 3 ] || echo "enabled, up (pid 1) since 1s" >"$T/st/sshd"\ncase $1 in\n', 1))
        r = self.bash(self.lib() + "system_settled\n")
        self.assertEqual((r.returncode, r.stdout), (0, "66-finished\n"), r.stderr)

    def test_still_changing(self):
        # Three services in the tree: all 60 passes ask about each (the whole tree's took 12 s of
        # CPU, and on a busy Mac more than bash()'s 30 s, 2026-12-23).
        (self.t / "tree").write_text("".join(ln + "\n" for ln in TREE.splitlines() if re.search(r"-(dbus|sshd|boot@system:udevd) ", ln)))
        (self.st / "dbus").write_text("enabled, stopping\n")
        (self.st / "boot@system:udevd").write_text("enabled, restarting\n")
        r = self.bash(self.lib() + "system_settled\n")
        self.assertEqual((r.returncode, r.stdout), (1, "66: dbus boot@system:udevd changing\n"), r.stderr)
        self.assertEqual(self.logged().count("66 status sshd"), 60)

    def test_nothing_listed(self):
        (self.t / "tree").write_text("")
        r = self.bash(self.lib() + "system_settled\n")
        self.assertEqual((r.returncode, r.stdout), (1, "unknown\n"), r.stderr)

    def test_failed_units(self):
        # Neither up nor done: down, failed, or no Status at all; a disabled
        # one (devices-crypttab) isn't listed by 66 status's tree as enabled.
        (self.st / "sshd").write_text("enabled, down (exitcode 1) since 1s\n")
        (self.st / "boot@system:mount-proc").write_text("enabled, failed since 4s by boot\n")
        (self.st / "boot@system:devices-crypttab").write_text("disabled, failed\n")
        (self.st / "66-userd").unlink()
        r = self.bash(self.lib() + "failed_units\n")
        self.assertEqual(r.stdout, "66-userd\nboot@system:mount-proc\nsshd\n", r.stderr)

    def test_another_pid_1_with_66(self):
        (self.t / "proc1/comm").write_text("systemd\n")
        r = self.bash(self.lib() + 'command() { [ "$2" = 66 ]; }\nsystem_settled; failed_units_by || echo nothing\n')
        self.assertEqual(r.stdout, "no-systemd\nnothing\n", r.stderr)

    def test_bounded(self):
        r = self.bash(self.lib() + "system_settled; failed_units\n")
        self.assertEqual(r.stdout, "66-finished\n", r.stderr)
        self.assert_bounded()

    def test_a_hanging_status_ends_the_pass(self):
        # dbus's `66 status` doesn't answer: changing (and failed), and the
        # services after it aren't asked.
        (self.t / "hang").write_text("66 status dbus\n")
        r = self.bash(self.lib() + "s66_services changing; echo ==; s66_services failed\n")
        self.assertEqual(r.stdout, "dbus\n==\ndbus\n", r.stderr)
        self.assertEqual(self.logged(), ["66 status", "66 status sshd-log"] * 2)
        r = self.bash(self.lib() + "system_settled\n")
        self.assertEqual((r.returncode, r.stdout), (1, "66: dbus changing\n"), r.stderr)

    def test_a_hanging_tree_is_unknown(self):
        (self.t / "hang").write_text("66 status\n")
        r = self.bash(self.lib() + "system_settled\n")
        self.assertEqual((r.returncode, r.stdout), (1, "unknown\n"), r.stderr)

    def test_five_minutes_all_told(self):
        # Each pass's sleep takes 100 s here: four passes (0, 100, 200, 300 s).
        (self.st / "dbus").write_text("enabled, stopping\n")
        r = self.bash(self.lib() + "sleep() { SECONDS=$((SECONDS + 100)); }\nsystem_settled\n")
        self.assertEqual((r.returncode, r.stdout), (1, "66: dbus changing\n"), r.stderr)
        self.assertIn(self.logged().count("66 status"), (3, 4))

    def test_boot_finished(self):
        bf = function(VERIFY, "boot_finished")
        r = self.bash(f"{bf}\nboot_finished 66-finished 0 && echo yes\nboot_finished '66: sshd changing' 1 || echo no\n")
        self.assertEqual(r.stdout.splitlines()[0], "yes", r.stderr)
        self.assertEqual(r.stdout.splitlines()[-1], "no")


@unittest.skipUnless(BASH, "needs bash")
class OnHostSh(S66):
    """The controller's ON_HOST_SH: its own word ahead of on_host's command,
    zsh into sh emulation, and nothing in any other shell."""

    def prefix(self):
        m = re.search(r"^ON_HOST_SH='(.*)'$", CONTROLLER.read_text(), re.M)
        self.assertIsNotNone(m)
        return m.group(1)

    CMD = 'm="a b"; for k in $m; do echo "k=$k"; done; for f in /nonexistent/* /; do echo "f=$f"; done'

    def test_on_host_passes_it_as_a_word(self):
        on_host = function(CONTROLLER, "on_host")
        self.assertIn('"root@$HOST" "$ON_HOST_SH" "$@"', on_host)

    def test_in_posix_shells(self):
        for sh in ("sh", "bash", "dash", "busybox"):
            p = shutil.which(sh)
            if not p:
                continue
            argv = [p, "sh", "-c"] if sh == "busybox" else [p, "-c"]
            with self.subTest(sh=sh):
                r = subprocess.run([*argv, f"{self.prefix()} {self.CMD}"], capture_output=True, text=True, timeout=10)
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "k=a\nk=b\nf=/nonexistent/*\nf=/\n", ""))

    @unittest.skipUnless(shutil.which("zsh"), "needs zsh")
    def test_in_zsh(self):
        z = shutil.which("zsh")
        r = subprocess.run([z, "-c", self.CMD], capture_output=True, text=True, timeout=10)
        self.assertNotEqual(r.returncode, 0)    # zsh's own: no matches found
        r = subprocess.run([z, "-c", f"{self.prefix()} {self.CMD}"], capture_output=True, text=True, timeout=10)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "k=a\nk=b\nf=/nonexistent/*\nf=/\n", ""))


if __name__ == "__main__":
    unittest.main()
