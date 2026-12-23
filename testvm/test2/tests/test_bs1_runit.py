"""bs1-adopt's start_runit on each runit layout it knows: Void's (/etc/sv,
/var/service), Artix's (/etc/runit/sv, /run/runit/service) and Debian's or
Devuan's (docs/design/peppermint.md): no /var/service; runsvdir and sv use
/etc/service -> /etc/runit/runsvdir/current -> default; openssh-server's
service in /etc/sv, runit-services' (avahi-daemon) only in
/usr/share/runit/sv.current.  No root, no runit: the function runs from the
script's text, its absolute paths moved under a temporary directory, with a
fake sv that finds a service where that system's sv looks.  Runs on bash
3.2."""

import os
import re
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

ADOPT, BASH, Base, exe, function = M.ADOPT, M.BASH, M.Base, M.exe, M.function

VOID, ARTIX, DEBIAN = "void", "artix", "debian"
# Where each system's sv looks for NAME.
SVDIR = {VOID: "var/service", ARTIX: "run/runit/service", DEBIAN: "etc/service"}


@unittest.skipUnless(BASH, "needs bash")
class StartRunit(Base):
    def setUp(self):
        super().setUp()
        self.root = self.t / "root"
        self.root.mkdir()
        exe(self.bin / "sleep", "#!/bin/sh\nexit 0\n")

    def moved(self, name):
        # One pass, so a temporary directory under /var (macOS) isn't moved twice.
        return re.sub(r"(?<![\w.])/(etc|var|run|usr)/", f"{self.root}/\\1/", function(ADOPT, name))

    def p(self, rel):
        return self.root / rel

    def mkdir(self, *rels):
        for rel in rels:
            self.p(rel).mkdir(parents=True, exist_ok=True)

    def link(self, rel, target):
        self.p(rel).parent.mkdir(parents=True, exist_ok=True)
        os.symlink(target, self.p(rel))

    def system(self, kind):
        """The live service directory and the service dirs of KIND."""
        self.kind = kind
        if kind == VOID:
            self.mkdir("etc/sv", "etc/runit/runsvdir/default", "run/runit/runsvdir")
            self.link("run/runit/runsvdir/current", "../../../etc/runit/runsvdir/default")
            self.link("var/service", "../run/runit/runsvdir/current")
        elif kind == ARTIX:
            self.mkdir("etc/runit/sv", "etc/runit/runsvdir/default", "run/runit")
            self.link("run/runit/service", "../../etc/runit/runsvdir/default")
        else:
            self.mkdir("etc/sv", "etc/runit/runsvdir/default", "usr/share/runit/sv.now")
            self.link("etc/runit/runsvdir/current", "default")
            self.link("etc/service", "runit/runsvdir/current")
            self.link("usr/share/runit/sv.current", "sv.now")

    def run_fn(self, call, sv_ok=True):
        # sv restart NAME: up when NAME is a service in that system's sv dir.
        svdir = self.p(SVDIR[self.kind])
        exe(self.bin / "sv", f"""#!/bin/sh
echo "sv $*" >>{self.log}
[ {int(sv_ok)} = 1 ] && [ -d "{svdir}/$2" ]
""")
        return self.bash(f"init=runit\n{self.moved('start_runit')}\n{self.moved('start_service')}\n{call}\n")

    def default(self, name):
        return os.readlink(self.p(f"etc/runit/runsvdir/default/{name}"))

    # Void and Artix, as before.

    def test_void_links_into_var_service(self):
        self.system(VOID)
        self.mkdir("etc/sv/sshd")
        self.mkdir("etc/service")  # changes nothing where there is a /var/service
        r = self.run_fn("start_runit sshd")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.default("sshd"), f"{self.root}/etc/sv/sshd")
        self.assertEqual(self.logged(), ["sv restart sshd"])

    def test_void_unknown_service_is_2(self):
        self.system(VOID)
        r = self.run_fn("rc=0; start_runit avahidaemon || rc=$?; echo rc=$rc")
        self.assertEqual(r.stdout, "rc=2\n", r.stderr)
        self.assertEqual(os.listdir(self.p("etc/runit/runsvdir/default")), [])

    def test_void_sv_never_up_is_1(self):
        self.system(VOID)
        self.mkdir("etc/sv/sshd")
        r = self.run_fn("rc=0; start_runit sshd || rc=$?; echo rc=$rc", sv_ok=False)
        self.assertEqual(r.stdout, "rc=1\n", r.stderr)
        self.assertEqual(len(self.logged()), 20)

    def test_artix_links_into_run_runit_service(self):
        self.system(ARTIX)
        self.mkdir("etc/runit/sv/sshd")
        r = self.run_fn("start_runit sshd")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.default("sshd"), f"{self.root}/etc/runit/sv/sshd")
        self.assertEqual(self.logged(), ["sv restart sshd"])

    # Debian, Devuan (Peppermint's Devuan edition with runit-init).

    def test_debian_ssh_already_linked(self):
        self.system(DEBIAN)
        self.mkdir("etc/sv/ssh")
        self.link("etc/runit/runsvdir/default/ssh", self.p("etc/sv/ssh"))
        r = self.run_fn("start_runit ssh")
        self.assertEqual((r.returncode, r.stderr), (0, ""))  # no ln error into a /var/service it lacks
        self.assertFalse(self.p("var").exists())
        self.assertEqual(self.default("ssh"), str(self.p("etc/sv/ssh")))
        self.assertEqual(self.logged(), ["sv restart ssh"])

    def test_debian_ssh_linked_through_etc_service(self):
        self.system(DEBIAN)
        self.mkdir("etc/sv/ssh")
        r = self.run_fn("start_runit ssh")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.default("ssh"), f"{self.root}/etc/sv/ssh")
        self.assertTrue(self.p("etc/service").is_symlink())
        self.assertEqual(self.logged(), ["sv restart ssh"])

    def test_debian_avahi_from_sv_current(self):
        self.system(DEBIAN)
        self.mkdir("usr/share/runit/sv.now/avahi-daemon")
        r = self.run_fn("start_runit avahi-daemon")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.default("avahi-daemon"), f"{self.root}/usr/share/runit/sv.current/avahi-daemon")
        self.assertEqual(self.logged(), ["sv restart avahi-daemon"])

    def test_debian_avahi_already_linked(self):
        self.system(DEBIAN)
        self.mkdir("usr/share/runit/sv.now/avahi-daemon")
        self.link("etc/runit/runsvdir/default/avahi-daemon", self.p("usr/share/runit/sv.current/avahi-daemon"))
        r = self.run_fn("start_runit avahi-daemon")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.default("avahi-daemon"), str(self.p("usr/share/runit/sv.current/avahi-daemon")))

    def test_debian_etc_sv_wins_over_sv_current(self):
        self.system(DEBIAN)
        self.mkdir("etc/sv/avahi-daemon", "usr/share/runit/sv.now/avahi-daemon")
        r = self.run_fn("start_runit avahi-daemon")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.default("avahi-daemon"), f"{self.root}/etc/sv/avahi-daemon")

    def test_debian_unknown_service_is_2(self):
        self.system(DEBIAN)
        r = self.run_fn("rc=0; start_runit avahidaemon || rc=$?; echo rc=$rc")
        self.assertEqual(r.stdout, "rc=2\n", r.stderr)
        self.assertEqual(self.logged(), [])

    def test_debian_start_service_finds_avahi(self):
        # start_mdns's call: it failed with "couldn't start any of" before.
        self.system(DEBIAN)
        self.mkdir("etc/sv/ssh", "usr/share/runit/sv.now/avahi-daemon")
        r = self.run_fn("start_service ssh sshd\nstart_service avahi-daemon avahidaemon")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(self.logged(), ["sv restart ssh", "sv restart avahi-daemon"])


if __name__ == "__main__":
    unittest.main()
