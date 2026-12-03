"""BackShot1 on PCLinuxOS (docs/design/pclinuxos.md, PC8): bs1-adopt's
PCLinuxOS arms (chkconfig in start_service's sysv arm, /etc/sysconfig/network's
HOSTNAME=, dnf's efibootmgr), bs1-common's wait for /etc/rc.d/rc, and
pclinuxos-bootstrap.sh's own checks (its arguments, the disk, the NVRAM
entries, the pins) and its rehearsal's.  No root, no PCLinuxOS: each function
runs from the script's own text, its absolute paths moved under a temporary
directory, with fakes for the tools it calls (test_bs1_mageia.py's way).
What needs GNU grep or /proc says so and runs on a farm host."""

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
REALWORLD, BS1 = M.REALWORLD, M.BS1
TESTVM = REALWORLD.parent
COMMON, VERIFY = BS1 / "bs1-common", BS1 / "bs1-verify"
BOOTSTRAP = REALWORLD / "pclinuxos-bootstrap.sh"
REHEARSAL = REALWORLD / "pclinuxos-bootstrap-qemu.sh"
INSTALL = TESTVM / "pclinuxos" / "install.sh"


class OwnPath(Base):
    """Base, on a PATH of its fakes and a few tools only: a farm host has
    update-rc.d, apt-get and systemctl of its own."""

    def bash(self, script, shell=None, timeout=30):
        for tool in ("awk", "cat", "grep", "rm", "seq", "sleep"):
            p = shutil.which(tool)
            if p and not (self.bin / tool).exists():
                (self.bin / tool).symlink_to(p)
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=timeout,
                              env={"PATH": str(self.bin), "LC_ALL": "C", "HOME": str(self.t), "OSTYPE": "linux-gnu"})


@unittest.skipUnless(BASH, "needs bash")
class SysvEnable(OwnPath):
    """sysv_enable: update-rc.d where there is one; else chkconfig, and only
    when the runlevel has no start link for the service."""

    def fakes(self, rcd=False, chk=True, rl="N 5", on_fails=False):
        if rcd:
            exe(self.bin / "update-rc.d", f"#!/bin/sh\necho \"update-rc.d $*\" >>{self.log}\n")
        if chk:
            exe(self.bin / "chkconfig", f"#!/bin/sh\necho \"chkconfig $*\" >>{self.log}\n[ \"$2\" != on ] || exit {int(on_fails)}\n")
        exe(self.bin / "runlevel", f"#!/bin/sh\necho '{rl}'\n")
        for n in ("rc3.d", "rc5.d"):
            (self.t / "rc.d" / n).mkdir(parents=True, exist_ok=True)

    def enable(self, name):
        r = self.bash(f'{function(ADOPT, "sysv_enable")}\nSYSV_RC="{self.t}/rc.d"\nsysv_enable {name}\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r

    def test_debian_is_as_before(self):
        self.fakes(rcd=True)
        self.enable("ssh")
        self.assertEqual(self.logged(), ["update-rc.d ssh defaults"])

    def test_neither_tool_is_not_an_error(self):
        self.fakes(chk=False)
        self.enable("sshd")
        self.assertEqual(self.logged(), [])

    def test_chkconfig_when_there_is_no_start_link(self):
        self.fakes()
        (self.t / "rc.d/rc5.d/K25sshd").touch()
        (self.t / "rc.d/rc3.d/S55sshd").touch()
        (self.t / "rc.d/rc5.d/S55othersshd").touch()
        self.enable("sshd")
        self.assertEqual(self.logged(), ["chkconfig --add sshd", "chkconfig sshd on"])

    def test_already_on_is_left_alone(self):
        # chkconfig would move messagebus's kill links; S-1avahi-daemon it
        # can't even read (found on the guest, 2026-12-03).
        self.fakes()
        for link, name in (("S53messagebus", "messagebus"), ("S-1avahi-daemon", "avahi-daemon")):
            (self.t / "rc.d/rc5.d" / link).touch()
            self.enable(name)
        self.assertEqual(self.logged(), [])

    def test_the_running_runlevel(self):
        self.fakes(rl="N 3")
        (self.t / "rc.d/rc5.d/S55sshd").touch()
        self.enable("sshd")
        self.assertEqual(self.logged(), ["chkconfig --add sshd", "chkconfig sshd on"])

    def test_a_failure_is_named(self):
        self.fakes(on_fails=True)
        self.assertIn("chkconfig couldn't enable sshd", self.enable("sshd").stderr)

    def test_start_service_uses_it(self):
        body = function(ADOPT, "start_service")
        arm = body[body.index("        sysv)"):body.index("        runit)")]
        self.assertIn('[[ -e /etc/init.d/$s ]] || continue\n            sysv_enable "$s"\n            service "$s" restart && return 0', arm)
        self.assertIn("command -v update-rc.d >/dev/null || ! command -v chkconfig", ADOPT.read_text())


@unittest.skipUnless(BASH, "needs bash")
class Adopt(OwnPath):
    """The host name in /etc/sysconfig/network too, under sysvinit; a second
    run writes nothing; the packages go through dnf, whose names are
    Fedora's."""

    def hostname(self, distro, text):
        f = self.t / "network"
        f.write_text(text)
        before = f.stat().st_ino
        r = self.bash(f'distro={distro}\nSOURCE_HOST=thinkpad\nSYSCONFIG_NETWORK="{f}"\n{function(ADOPT, "sysconfig_hostname")}\nsysconfig_hostname\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(f.stat().st_ino, before)
        return f.read_text(), r.stdout

    def test_rewritten_then_left(self):
        new = "HOSTNAME=thinkpad\nNETWORKING=yes\nCRDA_DOMAIN=US\n"
        self.assertEqual(self.hostname("pclinuxos", "HOSTNAME=pclinuxos\nNETWORKING=yes\nCRDA_DOMAIN=US\n"),
                         (new, f"{self.t}/network: HOSTNAME=thinkpad\n"))
        self.assertEqual(self.hostname("pclinuxos", new), (new, ""))

    def test_another_distro_is_left(self):
        self.assertEqual(self.hostname("fedora", "HOSTNAME=x\n"), ("HOSTNAME=x\n", ""))

    def test_set_hostname_ends_with_it(self):
        self.assertTrue(function(ADOPT, "set_hostname").endswith("    sysconfig_hostname\n}\n"))

    def test_pkg_install_is_dnfs(self):
        exe(self.bin / "dnf", f"#!/bin/sh\necho \"dnf $*\" >>{self.log}\n")
        r = self.bash(f"distro=pclinuxos\nslk_install() {{ echo slk; }}\n{function(ADOPT, 'pkg_install')}\n"
                      "pkg_install a 'openssh-server avahi' c d e f g h i j k l\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.logged(), ["dnf install -y openssh-server avahi"])

    def test_efibootmgr_arm(self):
        self.assertIn("pclinuxos) dnf install -y efibootmgr ;;", function(ADOPT, "install_tools"))


@unittest.skipUnless(BASH, "needs bash")
class Settled(OwnPath):
    """system_settled on PCLinuxOS: while a process has /etc/rc.d/rc as an
    argument the boot isn't over; rc.sysinit's, or a longer path, isn't it."""

    def settled(self, script, rc=True, release=True):
        if rc:
            (self.t / "rc").touch()
        if release:
            (self.t / "release").touch()
        lib = function(COMMON, "system_settled")
        return self.bash(f'RC_M=/nonexistent RC_D_RC="{self.t}/rc" PCLINUXOS_RELEASE="{self.t}/release"\n{lib}\n{script}\nsystem_settled')

    def test_waits_for_rc(self):
        r = self.settled(f'sleep() {{ echo x >>"{self.t}/slept"; }}\nrc_d_running() {{ [[ ! -e "{self.t}/slept" ]]; }}')
        self.assertEqual((r.returncode, r.stdout), (0, "rc.d-finished\n"), r.stderr)
        self.assertTrue((self.t / "slept").exists())

    def test_gives_up(self):
        r = self.settled("sleep() { :; }\nrc_d_running() { true; }")
        self.assertEqual((r.returncode, r.stdout), (1, "unknown\n"), r.stderr)

    def test_not_elsewhere(self):
        r = self.settled("rc_d_running() { true; }", release=False)
        self.assertEqual((r.returncode, r.stdout), (0, "no-systemd\n"), r.stderr)

    def test_verify_takes_the_state(self):
        r = self.bash(f'{function(VERIFY, "boot_finished")}\nboot_finished rc.d-finished 0 && ! boot_finished unknown 1\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    @unittest.skipUnless(Path("/proc/self/cmdline").exists(), "needs /proc and GNU grep")
    def test_the_pattern(self):
        rc = self.t / "rc"
        for name in ("rc", "rc.sysinit"):
            exe(self.t / name, "#!/bin/bash\nsleep 3\n")
        lib = function(COMMON, "rc_d_running")
        ask = f'RC_D_RC="{rc}"\n{lib}\nsleep 1\nif rc_d_running; then echo yes; else echo no; fi\n'
        for name, want in (("rc", "yes"), ("rc.sysinit", "no"), (None, "no")):
            p = subprocess.Popen([str(self.t / name), "5"]) if name else None
            r = self.bash(ask)
            if p:
                p.wait()
            self.assertEqual(r.stdout.strip(), want, name)


@unittest.skipUnless(BASH, "needs bash")
class Bootstrap(Base):
    """pclinuxos-bootstrap.sh and its rehearsal."""

    LIB = ("BOOT_LABEL=pclinuxos\nBOOT_LOADER='\\EFI\\pclinuxos\\grubx64.efi'\n"
           'die() { echo "$*" >&2; exit 1; }\n')
    NVRAM = ("BootCurrent: 0001\nBootOrder: 0001,0003\n"
             "Boot0001* oldos\tHD(1,GPT,AAAAAAAA-1111-2222-3333-444444444444,0x800,0x20000)/\\EFI\\old\\x.efi\n"
             "Boot0002* pclinuxos\tHD(1,GPT,CCCCCCCC-1111-2222-3333-444444444444,0x800,0x20000)/\\EFI\\pclinuxos\\grubx64.efi\n"
             "Boot0003* pclinuxos\tHD(1,GPT,BBBBBBBB-1111-2222-3333-444444444444,0x800,0x20000)/File(\\EFI\\PCLINUXOS\\GRUBX64.EFI)\n"
             "Boot0004* pclinuxos\tHD(1,GPT,DDDDDDDD-1111-2222-3333-444444444444,0x800,0x20000)/\\EFI\\BOOT\\BOOTX64.EFI\n")

    def call(self, *names, then, stdin=""):
        lib = self.LIB + "".join(function(BOOTSTRAP, n) for n in names)
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + lib + then], input=stdin, capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C", "HOME": str(self.t)})

    def test_parse(self):
        for f in (BOOTSTRAP, REHEARSAL, INSTALL):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, f"{f.name}: {r.stderr}")
            self.assertTrue(f.stat().st_mode & 0o100, f.name)

    def test_usage(self):
        for args in ([], ["--detach"], ["SER", "/a.iso", "/keys"], ["--luks", "SER", "/a.iso", "/keys", "h"],
                     ["SER", "a.iso", "/keys", "h"], ["SER", "/a.iso", "keys", "h"], ["SER", "/a.iso", "/keys", "Bad_Host"],
                     ["S/R", "/a.iso", "/keys", "h"], ["SER", "/a.iso", "/keys", "h", "more"]):
            r = subprocess.run([BASH, str(BOOTSTRAP), *args], capture_output=True, text=True, timeout=30, env={"PATH": "/usr/bin:/bin"})
            self.assertEqual(r.returncode, 1, args)
            self.assertTrue(r.stderr.startswith("pclinuxos-bootstrap: "), (args, r.stderr))
            self.assertNotIn("run it as root", r.stderr, args)

    def test_root_only(self):
        r = subprocess.run([BASH, str(BOOTSTRAP), "SER", "/a.iso", "/keys", "h"], capture_output=True, text=True, timeout=30,
                           env={"PATH": "/usr/bin:/bin"})
        self.assertEqual((r.returncode, r.stderr), (1, "pclinuxos-bootstrap: run it as root\n"))

    def test_the_pins_are_make_bootstraps(self):
        mk = (TESTVM / "make-bootstrap.sh").read_text()
        text = BOOTSTRAP.read_text()
        for theirs, ours in (("PCLINUXOS_ISO_SHA256", "ISO_SHA256"), ("PCLINUXOS_SSH_RPM", "SSH_RPM"), ("PCLINUXOS_SSH_RPM_SHA256", "SSH_RPM_SHA256")):
            v = re.search(rf"^{theirs}=(\S+)$", mk, re.M).group(1)
            self.assertEqual(re.search(rf"^{ours}=(\S+)$", text, re.M).group(1), v, ours)
        for name in ("PCLINUXOS_ISO", "PCLINUXOS_SSH_RPM"):
            self.assertIn("=" + re.search(rf"^{name}=(\S+)$", mk, re.M).group(1) + "\n", REHEARSAL.read_text())

    def disks(self, rows, sources=(), trans="nvme"):
        exe(self.bin / "lsblk", f"""#!/bin/sh
case "$*" in
  "-dnrpo NAME,TYPE,SERIAL") printf '{rows}' ;;
  "-dno TRAN "*) echo {trans} ;;
  "-snlpo NAME,TYPE "*) shift 2; case "$1" in /dev/sdb1) echo "/dev/sdb1 part"; echo "/dev/sdb disk" ;; /dev/nvme0n1p1) echo "/dev/nvme0n1p1 part"; echo "/dev/nvme0n1 disk" ;; esac ;;
esac
""")
        src = "".join(f"  *\" {d}\") echo {s} ;;\n" for d, s in sources)
        exe(self.bin / "findmnt", f"#!/bin/sh\ncase \"$*\" in\n{src}  *) exit 1 ;;\nesac\n")

    ROWS = "/dev/nvme0n1 disk SER\\n/dev/sdb disk USBSER\\n/dev/nvme0n1p1 part SER\\n"

    def find(self, serial="SER"):
        return self.call("holder", "find_disk", then=f"find_disk {serial} /in /keys\n")

    def test_the_one_disk(self):
        self.disks(self.ROWS, (("/in", "/dev/sdb1"), ("/keys", "/dev/sdb1"), ("/cdrom", "/dev/sdb1")))
        r = self.find()
        self.assertEqual((r.returncode, r.stdout), (0, "/dev/nvme0n1\n"), r.stderr)

    def test_refused_disks(self):
        good = (("/in", "/dev/sdb1"), ("/keys", "/dev/sdb1"))
        for rows, sources, trans, serial, why in (
                (self.ROWS, good, "nvme", "NOPE", "not exactly one disk has serial NOPE"),
                (self.ROWS + "/dev/nvme1n1 disk SER\\n", good, "nvme", "SER", "not exactly one disk"),
                (self.ROWS, good, "usb", "SER", "is a USB disk"),
                (self.ROWS, (("/in", "/dev/nvme0n1p1"), ("/keys", "/dev/sdb1")), "nvme", "SER", "/in is on /dev/nvme0n1"),
                (self.ROWS, (("/in", "/dev/sdb1"), ("/keys", "/dev/nvme0n1p1")), "nvme", "SER", "/keys is on /dev/nvme0n1"),
                (self.ROWS, good + (("/cdrom", "/dev/nvme0n1p1"),), "nvme", "SER", "the stick is on /dev/nvme0n1")):
            self.disks(rows, sources, trans)
            r = self.find(serial)
            self.assertNotEqual(r.returncode, 0, why)
            self.assertIn(why, r.stderr)

    def test_wired_only(self):
        net = self.t / "net"
        for name, typ, dev, extra in (("enp0s2", "1", True, None), ("lo", "772", False, None), ("wlp3s0", "1", True, "wireless")):
            d = net / name
            d.mkdir(parents=True)
            (d / "type").write_text(typ + "\n")
            if dev:
                (d / "device").mkdir()
            if extra:
                (d / extra).mkdir()
        self.assertEqual(self.call("wired_ifaces", then=f'wired_ifaces "{net}"\n').stdout.split(), ["enp0s2"])

    def test_the_entry_by_label_loader_and_partition(self):
        for guid, want in (("bbbbbbbb-1111-2222-3333-444444444444", "0003"), ("cccccccc-1111-2222-3333-444444444444", "0002"),
                           ("aaaaaaaa-1111-2222-3333-444444444444", ""), ("dddddddd-1111-2222-3333-444444444444", "")):
            r = self.call("main_entry", then=f"main_entry {guid}\n", stdin=self.NVRAM)
            self.assertEqual((r.returncode, r.stdout.strip()), (0, want), r.stderr)

    def test_stale_entries_by_partition(self):
        for guids, want in (("aaaaaaaa-1111-2222-3333-444444444444 cccccccc-1111-2222-3333-444444444444", ["0001", "0002"]),
                            ("eeeeeeee-1111-2222-3333-444444444444", []), ("", [])):
            r = self.call("stale_entries", then=f'stale_entries "{guids}"\n', stdin=self.NVRAM)
            self.assertEqual((r.returncode, r.stdout.split()), (0, want), r.stderr)

    @unittest.skipUnless(shutil.which("readlink") and subprocess.run(["readlink", "-f", "/"], capture_output=True).returncode == 0, "needs readlink -f")
    def test_the_installer_beside_the_iso_first(self):
        for d in ("drive", "repo/realworld", "repo/pclinuxos"):
            (self.t / d).mkdir(parents=True)
        iso, me = self.t / "drive/x.iso", self.t / "repo/realworld/pclinuxos-bootstrap.sh"
        ask = f'find_installer "{iso}" "{me}" || echo none\n'
        self.assertEqual(self.call("find_installer", then=ask).stdout, "none\n")
        for d in ("repo/pclinuxos", "repo/realworld", "drive"):
            f = self.t / d / "install.sh"
            f.write_text("x")
            self.assertEqual(self.call("find_installer", then=ask).stdout.strip(), str(f.resolve()))

    def test_it_erases_nothing_before_its_checks(self):
        text = BOOTSTRAP.read_text()
        wipe = text.index("wipefs -aq")
        for what in ("no /cdrom/.disk/backotter.json", "Secure Boot is on", '"$ISO_SHA256" ]] || die', '"$SSH_RPM_SHA256" ]] || die',
                     'DISK=$(find_disk "$SERIAL" "$INPUTS" "$KEYS") || exit 1', "is still mounted"):
            self.assertLess(text.index(what), wipe, what)

    def test_its_own_mount_namespace(self):
        text = BOOTSTRAP.read_text()
        self.assertIn('exec unshare --mount --propagation private bash "$SELF"', text)
        self.assertLess(text.index("exec unshare"), text.index('mount -t ext4 "$ROOTP" "$T"'))
        self.assertNotRegex(text, r'mount[^\n]* /mnt(/|\s|$)')

    def test_no_password_is_shown(self):
        text = BOOTSTRAP.read_text()
        self.assertNotRegex(text, r"set -x|bash -x")
        self.assertEqual(len(re.findall(r"tester-password", "\n".join(l for l in text.splitlines() if not l.startswith("#")))), 2)

    def test_the_installers_options(self):
        self.assertIn('--firmware uefi --hostname "$HOSTNAME_" --user tester --no-os-prober \\\n'
                      '    --rpm "$INPUTS/rpms/$SSH_RPM" "$SSH_RPM_SHA256" "$DISK" auto "$ISO" </dev/null', BOOTSTRAP.read_text())

    def test_rehearsal_runs_the_thinkpad_line(self):
        text = REHEARSAL.read_text()
        self.assertIn("bash $P/pclinuxos-bootstrap.sh --detach $SERIAL $P/$ISO $KD $HOST", text)
        self.assertIn("SERIAL=BKOPCLTEST", text)
        self.assertNotIn("S7XMNF0Y787118", text)      # the A100's disk


@unittest.skipUnless(BASH, "needs bash")
class NoOsProber(Base):
    """install.sh --no-os-prober: a grub.d drop-in while it runs
    grub2-mkconfig, gone at the end; nothing without the option."""

    def blocks(self):
        text = INSTALL.read_text()
        on = re.search(r"^NO_PROBER=.*?^fi\n", text, re.M | re.S).group(0)
        off = re.search(r'^if \[\[ \$prober == no \]\]; then\n    rm -f .*?^fi\n', text, re.M | re.S).group(0)
        return text, on, off

    def run_it(self, prober, dir_there=False):
        _, on, off = self.blocks()
        d = self.t / "T/etc/default"
        (d / "grub.d" if dir_there else d).mkdir(parents=True, exist_ok=True)
        r = self.bash(f'T="{self.t}/T" prober={prober}\n{on}\nfind "$T" -type f -exec cat {{}} +\n{off}\nfind "$T" -mindepth 3\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.replace(str(self.t), "").split()

    def test_there_then_gone(self):
        self.assertEqual(self.run_it("no"), ["GRUB_DISABLE_OS_PROBER=true"])
        self.assertEqual(self.run_it("no", True), ["GRUB_DISABLE_OS_PROBER=true", "/T/etc/default/grub.d"])

    def test_default_is_unchanged(self):
        self.assertEqual(self.run_it("yes"), [])
        self.assertIn('akey="" prober=yes\n', INSTALL.read_text())

    def test_around_every_mkconfig(self):
        text, on, off = self.blocks()
        runs = [m.start() for m in re.finditer(r"grub2-mkconfig -o", text)]
        self.assertGreaterEqual(len(runs), 3)
        for at in runs:
            self.assertLess(text.index(on), at)
            self.assertGreater(text.index(off), at)


if __name__ == "__main__":
    unittest.main()
