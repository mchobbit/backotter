"""BackShot1 on PCLinuxOS (docs/design/pclinuxos.md, PC8): bs1-adopt's
PCLinuxOS arms (chkconfig in start_service's sysv arm, /etc/sysconfig/network's
HOSTNAME=, dnf's efibootmgr), bs1-common's wait for /etc/rc.d/rc, and
pclinuxos-bootstrap.sh's own checks (its arguments, the disk, the NVRAM
entries, the pins) and its rehearsal's.  No root, no PCLinuxOS: each function
runs from the script's own text, its absolute paths moved under a temporary
directory, with fakes for the tools it calls (test_bs1_mageia.py's way).
What needs GNU grep or /proc says so and runs on a farm host."""

import os
import re
import shutil
import signal
import subprocess
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)
import shtools  # noqa: E402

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

    def fakes(self, rcd=False, chk=True, rl="N 5", on_fails=False, rl_rc=0):
        if rcd:
            exe(self.bin / "update-rc.d", f"#!/bin/sh\necho \"update-rc.d $*\" >>{self.log}\n")
        if chk:
            exe(self.bin / "chkconfig", f"#!/bin/sh\necho \"chkconfig $*\" >>{self.log}\n[ \"$2\" != on ] || exit {int(on_fails)}\n")
        exe(self.bin / "runlevel", f"#!/bin/sh\necho '{rl}'\nexit {rl_rc}\n")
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

    def test_no_runlevel_is_5(self):
        # sysvinit's runlevel, where utmp has no record of it.
        self.fakes(rl="unknown", rl_rc=1)
        (self.t / "rc.d/rc5.d/S55sshd").touch()
        self.enable("sshd")
        self.assertEqual(self.logged(), [])
        (self.t / "rc.d/rc5.d/S55sshd").unlink()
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
        r = self.bash(f'distro={distro}\nSOURCE_HOST=a100\nSYSCONFIG_NETWORK="{f}"\n{function(ADOPT, "sysconfig_hostname")}\nsysconfig_hostname\n')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(f.stat().st_ino, before)
        return f.read_text(), r.stdout

    def test_rewritten_then_left(self):
        new = "HOSTNAME=a100\nNETWORKING=yes\nCRDA_DOMAIN=US\n"
        self.assertEqual(self.hostname("pclinuxos", "HOSTNAME=pclinuxos\nNETWORKING=yes\nCRDA_DOMAIN=US\n"),
                         (new, f"{self.t}/network: HOSTNAME=a100\n"))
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
                     'RPM=$(find_rpm "$INPUTS") || die', 'DISK=$(find_disk "$SERIAL" "$INPUTS" "$KEYS") || exit 1',
                     'DISK_MODS=$(disk_modules "$TRAN") || die', "is still mounted"):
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
        self.assertIn('run_installer --firmware uefi --hostname "$HOSTNAME_" --user tester --no-os-prober \\\n'
                      '    --rpm "$RPM" "$SSH_RPM_SHA256" "$DISK" auto "$ISO"\n', BOOTSTRAP.read_text())

    def test_the_rpm_in_rpms_or_beside_the_iso(self):
        # rpms/ by hand (the rehearsal); beside the ISO, where backshot1
        # bootstrap --input puts every input (bs1-all, g3 2026-12-14).
        rpm = re.search(r"^SSH_RPM=(\S+)$", BOOTSTRAP.read_text(), re.M).group(1)
        d = self.t / "in"
        (d / "rpms").mkdir(parents=True)
        ask = f'SSH_RPM={rpm}\nfind_rpm "{d}" || echo none\n'
        self.assertEqual(self.call("find_rpm", then=ask).stdout, "none\n")
        (d / rpm).write_text("x")
        self.assertEqual(self.call("find_rpm", then=ask).stdout, f"{d}/{rpm}\n")
        (d / "rpms" / rpm).write_text("x")
        self.assertEqual(self.call("find_rpm", then=ask).stdout, f"{d}/rpms/{rpm}\n")
        (d / "rpms" / rpm).write_text("")
        self.assertEqual(self.call("find_rpm", then=ask).stdout, f"{d}/{rpm}\n")

    def test_the_row_brings_the_rpm(self):
        import json
        rpm = re.search(r"^SSH_RPM=(\S+)$", BOOTSTRAP.read_text(), re.M).group(1)
        rows = json.loads((BS1 / "bs1-all" / "rows.json").read_text())
        rows = rows["rows"] if isinstance(rows, dict) else rows
        row = next(r for r in rows if r["id"] == "bs-pclinuxos")
        b = row["bootstrap"]
        self.assertEqual(b["script"], BOOTSTRAP.name)
        names = [i["name"] for i in b["inputs"]]
        self.assertIn(rpm, names)
        iso = next(a for a in b["args"] if a.startswith("{INPUT:"))[7:-1]
        self.assertIn(iso, names)
        self.assertIn("testvm/pclinuxos/install.sh", b["with"])

    def test_the_disks_drivers(self):
        for tran, want in (("nvme", "nvme nvme-core"), ("sata", "ahci sd_mod"), ("usb", "none"), ("", "none")):
            r = self.call("disk_modules", then=f'disk_modules "{tran}" || echo none\n')
            self.assertEqual(r.stdout.strip(), want, tran)

    def test_a_module_built_in_or_a_file(self):
        k = self.t / "lib/modules/6.12.1-pclos1"
        (k / "kernel/drivers/net/ethernet/intel/igc").mkdir(parents=True)
        (k / "kernel/drivers/net/ethernet/intel/igc/igc.ko.xz").write_text("")
        (k / "kernel/drivers/scsi").mkdir(parents=True)
        (k / "kernel/drivers/scsi/virtio_scsi.ko").write_text("")
        (k / "modules.builtin").write_text("kernel/drivers/ata/ahci.ko\nkernel/drivers/scsi/sd_mod.ko\nkernel/drivers/nvme/host/nvme-core.ko\n")
        for name, want in (("igc", "yes"), ("ahci", "yes"), ("sd_mod", "yes"), ("sd-mod", "yes"), ("nvme_core", "yes"),
                           ("nvme", "no"), ("virtio-scsi", "yes"), ("e1000e", "no"), ("ig", "no")):
            r = self.call("has_module", then=f'if has_module "{k}" {name}; then echo yes; else echo no; fi\n')
            self.assertEqual(r.stdout.strip(), want, name)

    def test_the_nics_driver(self):
        net = self.t / "net"
        mods, drv = self.t / "module", self.t / "drivers"
        (mods / "igc").mkdir(parents=True)
        for n in ("igc", "builtin_nic"):
            (drv / n).mkdir(parents=True)
        (drv / "igc" / "module").symlink_to(mods / "igc")
        for name, driver in (("enp1s0", "igc"), ("eth9", "builtin_nic"), ("bare", None)):
            (net / name / "device").mkdir(parents=True)
            if driver:
                (net / name / "device" / "driver").symlink_to(drv / driver)
        for name, want in (("enp1s0", "igc"), ("eth9", "builtin_nic"), ("bare", "none"), ("gone", "none")):
            r = self.call("nic_driver", then=f'nic_driver {name} "{net}" || echo none\n')
            self.assertEqual(r.stdout.strip(), want, name)

    def test_old_partitions_are_kept_until_the_nvram_is_done(self):
        # Run 1 records the earlier system's, run 2 its own too: both are stale.
        a, b = "aaaaaaaa-1111-2222-3333-444444444444", "bbbbbbbb-1111-2222-3333-444444444444"
        exe(self.bin / "sync", "#!/bin/sh\n")
        f = self.t / "old-partuuids"
        for guid, want in ((a.upper(), a), (b, f"{a} {b}"), ("12345678-01", f"{a} {b}")):
            exe(self.bin / "lsblk", f"#!/bin/sh\nprintf '\\n{guid}\\n'\n")
            r = self.call("record_partuuids", "recorded_partuuids", then=f'record_partuuids /dev/x "{f}" || exit 9\nx=$(recorded_partuuids "{f}")\necho "$x"\n')
            self.assertEqual((r.returncode, r.stdout.strip()), (0, want), r.stderr)
        f.write_text("")
        self.assertEqual(self.call("recorded_partuuids", then=f'x=$(recorded_partuuids "{f}")\necho "[$x]"\n').stdout, "[]\n")
        r = self.call("record_partuuids", then=f'record_partuuids /dev/x "{self.t}/none/f" || echo no\n')
        self.assertEqual(r.stdout, "no\n", r.stderr)
        text = BOOTSTRAP.read_text()
        at = [text.index(x) for x in ('record_partuuids "$DISK" "$ledger" || die', "wipefs -aq", "BootOrder doesn't start with", 'rm -f "$ledger"')]
        self.assertEqual(at, sorted(at))

    # release_disk: a fake lvm whose state is a file, "NAME TYPE" in lsblk's
    # tree order; RULES: NAME, and what must be gone before lvchange takes it
    # ("-": never, it is no LV's name) and what goes with it.
    def release(self, rows, rules):
        state = self.t / "state"
        state.write_text("".join(f"/dev/{r}\n" for r in rows))
        (self.t / "rules").write_text("".join(f"{n} {' '.join(b) or 'none'} : {' '.join(w)}\n" for n, b, w in rules))
        exe(self.bin / "lsblk", f"#!/bin/sh\ncat {state}\n")
        exe(self.bin / "tac", "#!/bin/sh\nawk '{ l[NR] = $0 } END { for (i = NR; i; i--) print l[i] }'\n")
        exe(self.bin / "swapoff", "#!/bin/sh\nexit 1\n")
        close = f"""n=${{2#/dev/}} n=${{n#mapper/}}
grep -q "^/dev/$n " {state} || exit 5
line=$(grep "^$n " {self.t}/rules) || line="$n none :"
before=${{line%%:*}} with=${{line#*:}}
for b in ${{before#* }}; do
    [ "$b" != - ] || exit 5
    ! grep -q "^/dev/$b " {state} || exit 5
done
for x in $n $with; do grep -v "^/dev/$x " {state} >{state}.new; mv {state}.new {state}; done
"""
        for tool in ("lvchange", "cryptsetup", "mdadm"):
            exe(self.bin / tool, f"#!/bin/sh\necho \"{tool} $*\" >>{self.log}\n{close}")
        r = self.call("release_disk", then='DISK=/dev/x\nrelease_disk || exit 7\n')
        return r, state.read_text().split("\n")[:-1]

    THIN = ["nvme0n1p5 part", "v-root_tmeta lvm", "v-root-tpool lvm", "v-root lvm", "v-root--a lvm", "v-root--b lvm", "v-var lvm", "crypt crypt",
            "v-root_tdata lvm", "v-root-tpool lvm", "v-root lvm", "v-root--a lvm", "v-root--b lvm", "v-var lvm", "crypt crypt"]
    POOL = [("v-root", ["v-root--a", "v-root--b", "v-var"], ["v-root-tpool", "v-root_tdata", "v-root_tmeta"]), ("v-var", ["crypt"], []),
            ("v-root-tpool", ["-"], []), ("v-root_tdata", ["-"], []), ("v-root_tmeta", ["-"], [])]

    def test_a_thin_pool_is_released(self):
        # Vanilla OS's layout, on the A100: LUKS on a thin LV.
        r, left = self.release(self.THIN, self.POOL)
        self.assertEqual((r.returncode, left), (0, ["/dev/nvme0n1p5 part"]), r.stderr)

    def test_the_wrong_order_takes_more_passes(self):
        r, left = self.release(["nvme0n1p5 part", "a lvm", "b lvm", "c lvm"], [("c", ["b"], []), ("b", ["a"], [])])
        self.assertEqual((r.returncode, left), (0, ["/dev/nvme0n1p5 part"]), r.stderr)

    def test_what_stays_open_is_named(self):
        r, left = self.release(["nvme0n1p5 part", "a lvm", "busy crypt"], [("busy", ["-"], []), ("a", ["busy"], [])])
        self.assertEqual((r.returncode, left), (7, ["/dev/nvme0n1p5 part", "/dev/a lvm", "/dev/busy crypt"]), r.stderr)
        self.assertIn("still open on /dev/x: /dev/a /dev/busy", r.stderr)

    def test_a_plain_disk_needs_nothing(self):
        r, _ = self.release(["nvme0n1 disk", "nvme0n1p1 part"], [])
        self.assertEqual((r.returncode, self.logged()), (0, []), r.stderr)

    def test_rehearsal_stops_a_run_first(self):
        text = REHEARSAL.read_text()
        self.assertLess(text.index("seed-oldos.sh"), text.index('kill "\\$(cat /run/bko-pclinuxos/pid)"'))
        self.assertLess(text.index("^exit 143 after "), text.index('>"$W/detach.txt"'))

    def test_rehearsal_runs_the_a100_line(self):
        text = REHEARSAL.read_text()
        self.assertIn("bash $P/pclinuxos-bootstrap.sh --detach $SERIAL $P/$ISO $KD $HOST", text)
        self.assertIn("SERIAL=BKOPCLTEST", text)
        self.assertNotIn("S7XMNF0Y787118", text)      # the A100's disk


@unittest.skipUnless(BASH, "needs bash")
class Stopped(Base):
    """A run stopped by a signal while install.sh runs: install.sh and what it
    started are ended and gone before the cleanup and the exit file, whose
    status is 128 and the signal's number."""

    # The script from its state to its traps, then the installer's step.
    def script(self):
        text = BOOTSTRAP.read_text()
        a, b = text.index('DISK="" T=$STATE/target'), text.index("# --- Where we are, and what we were given")
        return (f'die() {{ echo "bootstrap: $*" >&2; exit 1; }}\nSTATE="{self.t}/state" INPUTS="{self.t}/inputs" ISO=/none.iso INSTALLER="{self.t}/install.sh"\n'
                f'{text[a:b]}\nrun_installer some args\necho went-on\n')

    def start(self, install):
        for d in ("state", "inputs"):
            (self.t / d).mkdir(exist_ok=True)
        (self.t / "state/install.log").write_text("log\n")
        (self.t / "install.sh").write_text(install)
        # (macOS has no setsid, findmnt or losetup.)
        exe(self.bin / "setsid", f"#!{sys.executable}\nimport os, sys\nos.setsid()\nos.execvp(sys.argv[1], sys.argv[1:])\n")
        for tool in ("findmnt", "losetup", "umount"):
            exe(self.bin / tool, "#!/bin/sh\nexit 1\n")
        # (on_exit's sync: the Mac's own took over 4 s while a full test suite ran)
        exe(self.bin / "sync", "#!/bin/sh\nexit 0\n")
        p = subprocess.Popen([BASH, "-c", "set -euo pipefail\n" + self.script()], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                             start_new_session=True, env={"PATH": f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C", "HOME": str(self.t)})
        self.addCleanup(p.stdout.close)
        self.addCleanup(lambda: p.poll() is None and p.kill())
        return p

    def wait_for(self, name, secs=10):
        for _ in range(secs * 10):
            if (self.t / name).exists():
                return
            time.sleep(0.1)
        self.fail(f"no {name}")

    # A foreground child (rsync's place) and a cleanup, as install.sh has.
    INSTALL = ("trap 'echo cleanup >>\"{t}/order\"; if [ -e \"{t}/state/exit\" ]; then echo late >>\"{t}/order\"; fi' EXIT\n"
               "echo \"$*\" >\"{t}/args\"\n"
               "{bash} -c 'echo $$ >\"{t}/child\"; touch \"{t}/up\"; sleep 300; echo finished >>\"{t}/order\"'\n")

    def test_signals(self):
        for sig, rc in ((signal.SIGTERM, 143), (signal.SIGHUP, 129), (signal.SIGINT, 130)):
            with self.subTest(sig=sig):
                for name in ("up", "order", "state/exit"):
                    (self.t / name).unlink(missing_ok=True)
                p = self.start(self.INSTALL.format(t=self.t, bash=BASH))
                self.wait_for("up")
                os.kill(p.pid, sig)
                out = p.communicate(timeout=30)[0]
                self.assertEqual(p.returncode, rc, out)
                self.assertIn(f"pclinuxos-bootstrap: FAILED (exit {rc})", out)
                self.assertNotIn("went-on", out)
                self.assertEqual((self.t / "state/exit").read_text(), f"{rc}\n")
                self.assertEqual((self.t / "order").read_text(), "cleanup\n", "install.sh's own cleanup ran, before the exit file")
                self.assertTrue(list((self.t / "inputs").glob(f"install-*-exit{rc}.log")))
                with self.assertRaises(ProcessLookupError):
                    os.kill(int((self.t / "child").read_text()), 0)
        self.assertEqual((self.t / "args").read_text(), "some args\n")

    def test_a_slow_end_is_waited_for(self):
        # ("up" from the child, once it is a program of its own: a TERM to the group between bash's
        # fork and exec of a background job runs the EXIT trap in that child too, a second "cleanup".
        # The real install.sh's can run twice so as well, which its lazy unmounts allow.)
        p = self.start(f"trap 'sleep 2; echo cleanup >>\"{self.t}/order\"' EXIT\n"
                       f"{BASH} -c 'touch \"{self.t}/up\"; exec sleep 300' & wait\n")
        self.wait_for("up")
        p.terminate()
        # (install.sh's 2 s cleanup, stop_installer's 1 s polls, then on_exit's own: a loaded
        # Mac has taken over 10 s; 30 s, as test_signals' communicate)
        self.wait_for("state/exit", 30)
        self.assertEqual((self.t / "order").read_text(), "cleanup\n")
        self.assertEqual(p.wait(timeout=30), 143)

    def test_a_failure_takes_what_it_left(self):
        p = self.start(f"sleep 300 </dev/null >/dev/null 2>&1 &\necho $! >\"{self.t}/child\"\nexit 3\n")
        out = p.communicate(timeout=30)[0]
        self.assertEqual(p.returncode, 1, out)
        self.assertIn("install.sh failed (exit 3)", out)
        for _ in range(50):
            try:
                os.kill(int((self.t / "child").read_text()), 0)
            except ProcessLookupError:
                break
            time.sleep(0.1)
        else:
            self.fail("install.sh's child runs on")

    def test_success_goes_on(self):
        p = self.start("exit 0\n")
        out = p.communicate(timeout=30)[0]
        self.assertEqual((p.returncode, out), (0, "went-on\n"))
        self.assertEqual((self.t / "state/exit").read_text(), "0\n")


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


@unittest.skipUnless(BASH, "needs bash")
class SecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """pclinuxos-bootstrap.sh's Secure Boot refusal (secure_boot_on, run on
    the rescue stick, whose od is uutils'): fails closed, as PCLinuxOS has no
    shim; the variable under EFI_GLOBAL_VARIABLE's GUID (a wrong one hid it
    before); checked after efivarfs is mounted (before the namespace), before
    the disk is erased."""
    SB_TEXT = BOOTSTRAP.read_text()
    SB_ASSIGN = "SECURE_BOOT_VAR="
    SB_CALL = 'if secure_boot_on "$SECURE_BOOT_VAR"; then\n    die "Secure Boot is on'
    SB_AFTER = ("findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs",)
    SB_BEFORE = ('say "erasing $DISK"',)

    def sb_body(self):
        return function(BOOTSTRAP, "secure_boot_on")

    def sb_run(self, v, first):
        return shtools.sb_check(function(BOOTSTRAP, "die") + self.sb_body(), v, first, bash=BASH)


if __name__ == "__main__":
    unittest.main()
