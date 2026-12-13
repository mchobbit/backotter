"""BackShot1 on MocaccinoOS (docs/design/mocaccino.md, 26.12 KDE): bs1-common's
luet package list (MocaccinoOS has /etc/gentoo-release but no /var/db/pkg)
and Gentoo's list without its database, bs1-adopt's luet arm of
pkg_install, and bs1-luks's lk_current_image finding mocaccino-dracut's
/boot/initramfs-TYPE-ARCH-K, so that lk_dracut_systemd sees an image without
systemd.  No root, no MocaccinoOS: each function runs from the script's own
text, its absolute paths moved under a temporary directory, with fakes for
luet, uname and lsinitrd (test_bs1_mageia.py's way)."""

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

    def luet(self, out="layers/system-x-0.20261210\napps/grub-2.16-r2+3\n", rc=0):
        # A log line luet could print too, which the list drops.
        exe(self.bin / "luet", f"#!/bin/sh\necho \"$*\" >>{shlex.quote(str(self.log))}\n"
                               f"echo 'INFO --- Search results (.): ---'\nprintf '%s' {shlex.quote(out)}\nexit {rc}\n")

    def lib(self):
        moves_m = [("/etc/os-release", str(self.osrel)), ("/etc/gentoo-release", str(self.gentoo)), ("/var/db/pkg", str(self.db))]
        moves_p = [("/etc/gentoo-release", str(self.gentoo)), ("/var/db/pkg", str(self.db))]
        return ("is_sysupdate() { return 1; }\nis_easyos() { return 1; }\nis_puppy() { return 1; }\n"
                + function(COMMON, "is_mocaccino", moves_m) + function(COMMON, "luet_packages")
                + function(COMMON, "package_list", moves_p))

    def run_list(self):
        return self.bash(f"{self.lib()}\npackage_list\n")

    def test_mocaccino_by_os_release(self):
        self.osrel.write_text('NAME="MocaccinoOS"\nID=mocaccinoos\n')
        self.luet()
        r = self.run_list()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["apps/grub-2.16-r2+3", "layers/system-x-0.20261210"])
        self.assertEqual(self.logged(), ["search --installed --quiet ."])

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
