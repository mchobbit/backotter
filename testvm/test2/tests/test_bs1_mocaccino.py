"""BackShot1 on MocaccinoOS (docs/design/mocaccino.md, 26.12 KDE): bs1-common's
luet package list (MocaccinoOS has /etc/gentoo-release but no /var/db/pkg)
and Gentoo's list without its database, bs1-adopt's luet arm of
pkg_install, and bs1-luks's lk_current_image finding mocaccino-dracut's
/boot/initramfs-TYPE-ARCH-K, so that lk_dracut_systemd sees an image without
systemd.  No root, no MocaccinoOS: each function runs from the script's own
text, its absolute paths moved under a temporary directory, with fakes for
luet, uname and lsinitrd (test_bs1_mageia.py's way).  luet never opens the
system's own database: it reads a copy in /run/bs1-luet.XXXXXX, which goes
after (rehearsal run 5: luet.db changed during bs1-backup)."""

import os
import shlex
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

ADOPT, BASH, BASH4, Base, exe, function = M.ADOPT, M.BASH, M.BASH4, M.Base, M.exe, M.function
BS1, LUKS = M.BS1, M.LUKS
COMMON = BS1 / "bs1-common"
KVER = "6.18.65-mocaccino"


@unittest.skipUnless(BASH, "needs bash")
class PackageList(Base):
    """package_list: luet's installed list on MocaccinoOS, before the Gentoo
    branch; Gentoo's without /var/db/pkg says so instead of failing."""

    def setUp(self):
        super().setUp()
        self.osrel = self.t / "os-release"
        self.gentoo = self.t / "gentoo-release"
        self.db = self.t / "db-pkg"
        self.gentoo.write_text("Gentoo Base System release 2.18\n")
        self.yaml = self.t / "luet.yaml"
        self.rundir = self.t / "run"
        self.rundir.mkdir()
        # luet's database where MocaccinoOS has it (luet.yaml says so).
        self.luetdir = self.t / "var-luet-db"
        self.luetdir.mkdir()
        (self.luetdir / "luet.db").write_text("bolt\n")
        os.chmod(self.luetdir / "luet.db", 0o600)
        self.cachedir = self.t / "var-cache-luet"
        self.yaml.write_text(f'general:\n  debug: false\nsystem:\n  rootfs: /\n  database_path: "{self.luetdir}"\n')

    def luet(self, out="layers/system-x-0.20261210\napps/grub-2.16-r2+3\n", rc=0):
        # As luet would: refuses a database that isn't a copy in the run
        # directory, writes its bolt file and makes its directories there,
        # and its temporary directory, cache and log where it's told.  Its
        # arguments, environment and the copy's mode go in the log; a log
        # file named on the command line (only `--logfile ""`, which turns
        # it off, is taken) fails it.  A log
        # line luet could print too, which the list drops.
        exe(self.bin / "luet", f"""#!/bin/bash
log={shlex.quote(str(self.log))}
echo "$*" >>"$log"
lf=unset
while [ $# -gt 0 ]; do case $1 in --system-dbpath) db=$2; shift ;; --logfile) lf=$2; shift ;; esac; shift; done
[ -z "$lf" ] || {{ echo "logfile $lf" >>"$log"; exit 7; }}
case $db in {shlex.quote(str(self.rundir))}/bs1-luet.*/db) ;; *) echo "dbpath $db" >>"$log"; exit 9 ;; esac
[ -f "$db/luet.db" ] || exit 8
echo "copy $(cat "$db/luet.db") $(stat -c %a "$db/luet.db") $(stat -c %a "${{db%/db}}")" >>"$log"
echo "env TMPDIR=${{TMPDIR#${{db%/db}}}} TMPDIR_BASE=${{LUET_SYSTEM__TMPDIR_BASE#${{db%/db}}}}" \
     "CACHE=${{LUET_SYSTEM__PKGS_CACHE_PATH#${{db%/db}}}} LOGFILE=$LUET_LOGGING__ENABLE_LOGFILE" \
     "LOG=${{LUET_LOGGING__PATH#${{db%/db}}}} NOLOCK=$LUET_NOLOCK" >>"$log"
echo written >>"$db/luet.db"; mkdir -p "$db/packages" "$LUET_SYSTEM__TMPDIR_BASE" "$LUET_SYSTEM__PKGS_CACHE_PATH"
echo log >"$LUET_LOGGING__PATH"; mktemp -d >/dev/null
echo 'INFO --- Search results (.): ---'
printf '%s' {shlex.quote(out)}
exit {rc}
""")

    def lib(self):
        moves_m = [("/etc/os-release", str(self.osrel)), ("/etc/gentoo-release", str(self.gentoo)), ("/var/db/pkg", str(self.db))]
        moves_p = [("/etc/gentoo-release", str(self.gentoo)), ("/var/db/pkg", str(self.db))]
        moves_d = [("/etc/luet/luet.yaml", str(self.yaml)), ("/var/luet/db /var/cache/luet", f"{self.t}/var-luet-default {self.cachedir}")]
        return ("is_sysupdate() { return 1; }\nis_easyos() { return 1; }\nis_puppy() { return 1; }\n"
                + function(COMMON, "is_mocaccino", moves_m) + function(COMMON, "luet_db", moves_d)
                + function(COMMON, "luet_packages", [("/run/bs1-luet.", f"{self.rundir}/bs1-luet.")])
                + function(COMMON, "package_list", moves_p))

    def run_list(self):
        return self.bash(f"{self.lib()}\npackage_list\n")

    def assert_untouched(self):
        """The system's database as it was, and no copy left in /run."""
        self.assertEqual((self.luetdir / "luet.db").read_text(), "bolt\n")
        self.assertEqual(sorted(p.name for p in self.luetdir.iterdir()), ["luet.db"])
        self.assertEqual(list(self.rundir.iterdir()), [])

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_mocaccino_by_os_release(self):
        self.osrel.write_text('NAME="MocaccinoOS"\nID=mocaccinoos\n')
        self.luet()
        r = self.run_list()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["apps/grub-2.16-r2+3", "layers/system-x-0.20261210"])
        log = self.logged()
        self.assertRegex(log[0], rf"^search --installed --quiet --logfile  --system-dbpath {self.rundir}/bs1-luet\.[^/ ]+/db --system-target / \.$")
        # The copy is luet.db's, mode 600, in a directory of mode 700.
        self.assertEqual(log[1], "copy bolt 600 700")
        # Its temporary directories, cache and log file in the copy's
        # directory; no log file, no lock.
        self.assertEqual(log[2], "env TMPDIR=/tmp TMPDIR_BASE=/tmp/tmpluet CACHE=/cache LOGFILE=false LOG=/luet.log NOLOCK=true")
        self.assert_untouched()

    def test_mocaccino_by_os_release_even_with_a_portage_db(self):
        self.osrel.write_text("ID=mocaccinoos\n")
        (self.db / "sys-apps" / "portage-3.0").mkdir(parents=True)
        self.luet()
        r = self.run_list()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["apps/grub-2.16-r2+3", "layers/system-x-0.20261210"])

    def test_luet_without_os_release_id(self):
        # A Gentoo release file, luet, no Portage database.
        self.osrel.write_text("ID=something\n")
        self.luet()
        r = self.run_list()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["apps/grub-2.16-r2+3", "layers/system-x-0.20261210"])

    def test_luet_that_lists_nothing_is_no_failure(self):
        self.osrel.write_text("ID=mocaccinoos\n")
        self.luet(out="", rc=1)
        r = self.run_list()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "luet listed no installed packages\n")
        self.assert_untouched()

    def test_luet_that_fails_lists_nothing(self):
        # Even with lines printed: a failing luet's list isn't taken.
        self.osrel.write_text("ID=mocaccinoos\n")
        self.luet(rc=1)
        r = self.run_list()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "luet listed no installed packages\n")
        self.assert_untouched()

    def test_never_on_the_systems_own_database(self):
        # No database: luet isn't run (its default would be the real one).
        self.osrel.write_text("ID=mocaccinoos\n")
        (self.luetdir / "luet.db").unlink()
        self.luet()
        r = self.run_list()
        self.assertEqual((r.returncode, r.stdout), (0, "luet listed no installed packages\n"), r.stderr)
        self.assertEqual(self.logged(), [])
        self.assertEqual(list(self.rundir.iterdir()), [])

    def test_no_run_directory_no_luet(self):
        # The copy can't be made: nothing listed, luet not run, no failure.
        self.osrel.write_text("ID=mocaccinoos\n")
        self.rundir.rmdir()
        self.luet()
        r = self.run_list()
        self.assertEqual((r.returncode, r.stdout), (0, "luet listed no installed packages\n"), r.stderr)
        self.assertEqual(self.logged(), [])
        self.assertEqual((self.luetdir / "luet.db").read_text(), "bolt\n")

    def test_copy_removed_when_luet_is_killed(self):
        self.osrel.write_text("ID=mocaccinoos\n")
        exe(self.bin / "luet", f"#!/bin/sh\necho $$ >{shlex.quote(str(self.t / 'pid'))}\nexec sleep 30\n")
        r = self.bash(f"{self.lib()}\n(package_list) & p=$!\n"
                      f"while [ ! -s {shlex.quote(str(self.t / 'pid'))} ]; do sleep 0.1; done\n"
                      f"kill -TERM $(cat {shlex.quote(str(self.t / 'pid'))}); wait $p || true\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(list(self.rundir.iterdir()), [])

    def test_database_path_as_holt_reads_it(self):
        """luet_db: luet.yaml's system.database_path (quoted or not, a
        trailing slash, a comment), only under system:, absolute and
        without ..; else /var/luet/db, then /var/cache/luet."""
        lib = function(COMMON, "luet_db", [("/etc/luet/luet.yaml", str(self.yaml)),
                                           ("/var/luet/db /var/cache/luet", f"{self.t}/var-luet-default {self.cachedir}")])
        srv = self.t / "srv"
        srv.mkdir()
        (srv / "luet.db").write_text("x")
        self.cachedir.mkdir()
        (self.cachedir / "luet.db").write_text("x")

        def db(yaml):
            self.yaml.write_text(yaml)
            return self.bash(f"{lib}\nluet_db\n").stdout.strip()
        self.assertEqual(db(f"system:\n  # elsewhere\n  database_path: '{srv}/'  # here\n"), f"{srv}/luet.db")
        self.assertEqual(db(f"system:\n  rootfs: /\n  database_path: {srv}\n"), f"{srv}/luet.db")
        self.assertEqual(db(f'system:\n  database_path: "{self.luetdir}"\n'), f"{self.luetdir}/luet.db")
        # Not under system:, relative, with ..: luet's defaults.
        self.assertEqual(db(f"general:\n  database_path: {srv}\n"), f"{self.cachedir}/luet.db")
        self.assertEqual(db("system:\n  database_path: srv\n"), f"{self.cachedir}/luet.db")
        self.assertEqual(db(f"system:\n  database_path: {srv}/../srv\n"), f"{self.cachedir}/luet.db")
        # A path without luet.db: the next.
        self.assertEqual(db(f"system:\n  database_path: {self.t}/nothing\n"), f"{self.cachedir}/luet.db")
        self.yaml.unlink()
        self.assertEqual(self.bash(f"{lib}\nluet_db\n").stdout.strip(), f"{self.cachedir}/luet.db")

    def test_gentoo_with_its_database(self):
        # luet as a tool on Gentoo, its database there: Portage's list.
        self.osrel.write_text("ID=gentoo\n")
        for p in ("sys-apps/portage-3.0.70", "app-shells/bash-5.3_p3"):
            (self.db / p).mkdir(parents=True)
        self.luet()
        r = self.run_list()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["app-shells/bash-5.3_p3", "sys-apps/portage-3.0.70"])
        self.assertEqual(self.logged(), [])

    def test_gentoo_without_its_database(self):
        self.osrel.write_text("ID=gentoo\n")
        r = self.run_list()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "no Portage database (/var/db/pkg)\n".replace("/var/db/pkg", str(self.db)))


@unittest.skipUnless(BASH, "needs bash")
class PkgInstall(Base):
    """pkg_install on MocaccinoOS: luet, by the GENTOO column (the 9th), whose
    names MocaccinoOS's layers provide; never emerge."""

    def run_install(self, rc=0):
        exe(self.bin / "luet", f"#!/bin/sh\necho \"luet $*\" >>{shlex.quote(str(self.log))}\nexit {rc}\n")
        exe(self.bin / "emerge", f"#!/bin/sh\necho \"emerge $*\" >>{shlex.quote(str(self.log))}\n")
        return self.bash(f"distro=mocaccinoos\nimage_system() {{ return 1; }}\n{function(ADOPT, 'luet_add')}"
                         f"{function(ADOPT, 'pkg_install')}\n"
                         "pkg_install a b c d e f g h 'net-dns/avahi sys-apps/dbus' j k l\n")

    def test_luet_by_gentoo_names(self):
        r = self.run_install()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.logged(), ["luet install -y net-dns/avahi sys-apps/dbus"])

    def test_luet_failure_says_so(self):
        r = self.run_install(rc=1)
        self.assertEqual(r.returncode, 1)
        self.assertIn("luet couldn't install net-dns/avahi sys-apps/dbus", r.stderr)
        self.assertNotIn("emerge", "\n".join(self.logged()))

    def test_mocaccino_before_gentoo(self):
        body = function(ADOPT, "pkg_install")
        self.assertLess(body.index("$distro == mocaccinoos"), body.index("$distro == gentoo"))
        self.assertIn("mocaccinoos) luet_add sys-boot/efibootmgr ;;", ADOPT.read_text())


@unittest.skipUnless(BASH4, "needs bash 4 or newer")
class CurrentImage(Base):
    """lk_current_image finds mocaccino-dracut's image; lk_dracut_systemd
    reads its modules, and without systemd among them says no."""

    def setUp(self):
        super().setUp()
        self.boot = self.t / "boot"
        self.boot.mkdir()
        exe(self.bin / "uname", f"#!/bin/sh\ncase $1 in -m) echo x86_64 ;; *) echo {KVER} ;; esac\n")
        self.img = self.boot / f"initramfs-vanilla-x86_64-{KVER}"

    def sh(self, expr, mods=("base", "crypt", "dracut-systemd")):
        exe(self.bin / "lsinitrd", "#!/bin/sh\n[ \"$1\" = -m ] || exit 2\necho 'dracut modules:'\n"
                                   + "".join(f"echo {m}\n" for m in mods))
        return self.bash(f'. "{LUKS}"\nset +e\nLK_CUR_ROOT="{self.t}"\nlk_sdbootutil() {{ return 1; }}\n'
                         f"lk_kaos() {{ return 1; }}\nlk_dracut_bsd() {{ return 1; }}\ninit=systemd\n{expr}\n", shell=BASH4)

    def test_finds_mocaccino_dracut_image(self):
        self.img.write_text("img\n")
        r = self.sh("lk_current_image")
        self.assertEqual((r.returncode, r.stdout), (0, f"{self.img}\n"), r.stderr)

    def test_other_arch_not_taken(self):
        (self.boot / f"initramfs-vanilla-aarch64-{KVER}").write_text("img\n")
        self.assertEqual(self.sh("lk_current_image").returncode, 1)

    def test_fixed_name_first(self):
        self.img.write_text("img\n")
        fixed = self.boot / f"initramfs-{KVER}.img"
        fixed.write_text("img\n")
        self.assertEqual(self.sh("lk_current_image").stdout, f"{fixed}\n")

    def test_dracut_systemd_by_the_image(self):
        self.img.write_text("img\n")
        # No systemd module (mocaccino-dracut's -o systemd): no, though
        # systemd is init and no conf omits it.
        r = self.sh("lk_dracut_systemd; echo rc=$?")
        self.assertEqual(r.stdout, "rc=1\n", r.stderr)
        r = self.sh("lk_dracut_systemd; echo rc=$?", mods=("base", "systemd", "crypt"))
        self.assertEqual(r.stdout, "rc=0\n", r.stderr)


if __name__ == "__main__":
    unittest.main()
