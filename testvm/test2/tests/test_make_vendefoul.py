"""make-vendefoul.sh, the builder of the private test guest vendefoul6: its
arguments; the setup script on the image's own lines; the check boot's checks on
a fake guest, each failing alone; and whole builds with stand-ins for the
rehearsal, the VM and ssh.  The rehearsal's guest mode itself is
test_vendefoul_bootstrap.py's.  No root, no VM, no network."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

TESTVM = Path(__file__).resolve().parents[2]
MAKE = TESTVM / "make-vendefoul.sh"
BS1_EFI = TESTVM / "realworld" / "backshot1" / "bs1-efi"
QEMU = TESTVM / "realworld" / "vendefoul-bootstrap-qemu.sh"
BASH = shtools.bash() or shutil.which("bash")
shtools.gnu_first("sed", "realpath")
GNU_SED = shtools.gnu("sed")
TEXT = MAKE.read_text()
NAME = "vendefoul6"
ISO = "VendefoulWolf-Bspwm-20260531_1352.iso"
ROOT = "6d1b0a3e-2c4f-4e5d-9a8b-7c6d5e4f3a2b"
KVER = "6.18.32-vendefoul"
WORDS = "quiet tpm_tis.interrupts=0"
KARGS = "console=tty0 console=ttyS0,115200n8"
OPTIONS = "--uefi --no-secure-boot --disk-serials BKOVWTEST --memory 4096"
ESP_FILES = ("BOOTX64.CSV", "BOOTX64.EFI", "grub.cfg", "grubx64.efi", "mmx64.efi")


def exe(path, text):
    path.write_text(text)
    path.chmod(0o755)


def heredoc_function(name):
    return re.search(rf"^{name}\(\) {{\n.*?^SH\n}}\n", TEXT, re.M | re.S).group(0)


CONSTANTS = "".join(re.search(rf"^{n}=.*\n", TEXT, re.M).group(0) for n in ("USERNAME", "WORDS", "KARGS"))


class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="vw-guest-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()

    def bash(self, script, path=None, **env):
        r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, timeout=60,
                           env={"PATH": path or f"{self.bin}:{os.environ['PATH']}", "LC_ALL": "C", "HOME": str(self.t), **env})
        return r.returncode, r.stdout, r.stderr


class Files(unittest.TestCase):
    def test_syntax(self):
        self.assertTrue(os.access(MAKE, os.X_OK))
        r = subprocess.run([BASH, "-n", str(MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        for f in ("setup_script", "check_script"):
            body = heredoc_function(f).split("<<'SH'\n", 1)[1].rsplit("SH\n", 1)[0]
            r = subprocess.run([BASH, "-n"], input=body, capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""), f)

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-S", "warning", str(MAKE)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_no_other_guest_s_cells_come_due(self):
        policy = json.loads((TESTVM / "test2" / "classes.json").read_text())["policy"]
        self.assertIn("testvm/make-vendefoul.sh", policy["unmapped_ignore"])

    def test_no_package_command(self):
        code = "".join(line for line in TEXT.splitlines(keepends=True) if not line.lstrip().startswith("#"))
        self.assertNotRegex(code, r"\b(apt|apt-get|aptitude|curl|wget|fury)\b(?!/)")

    def test_vm_run_knows_the_options(self):
        self.assertEqual(re.search(r'^RUN_OPTIONS="(.*)"$', TEXT, re.M).group(1), OPTIONS)
        vm_run = (TESTVM / "vm-run").read_text()
        for word in OPTIONS.split():
            if word.startswith("--"):
                self.assertRegex(vm_run, rf"(?m)^\s+{word}\) ", word)
        self.assertIn("SERIAL=BKOVWTEST ", QEMU.read_text())


class Setup(Base):
    GRUB = ('GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\n'
            f'GRUB_CMDLINE_LINUX_DEFAULT="{WORDS}"\nGRUB_CMDLINE_LINUX=""\nGRUB_DISABLE_OS_PROBER=false\n')
    INITTAB = "id:2:initdefault:\n1:2345:respawn:/sbin/getty 38400 tty1\n#T0:23:respawn:/sbin/getty -L ttyS0 9600 vt100\n"

    @unittest.skipUnless(GNU_SED, "no GNU sed here")
    def test_setup_script(self):
        rc, s, err = self.bash(CONSTANTS + heredoc_function("setup_script") + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(rc, 0, err)
        grub, cfg, inittab = (self.t / n for n in ("grub", "grub.cfg", "inittab"))
        passwords = [self.t / f"{u}-password" for u in ("root", "tester")]
        for f in ("id", "hostname"):
            exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        exe(self.bin / "chpasswd", f"#!/bin/sh\necho \"$*\" >{self.t}/chpasswd.args\ncat >{self.t}/chpasswd.in\n")
        # What update-grub makes of the file; "other" adds another system's entry.
        # It reads its stdin, which must not be the rest of the setup script.
        exe(self.bin / "update-grub", f"#!/bin/sh\ncat >/dev/null\n[ ! -e {self.t}/broken ] || exit 1\n"
            f"w=$(sed -n 's/^GRUB_CMDLINE_LINUX_DEFAULT=\"\\(.*\\)\"$/\\1/p' {grub})\n[ ! -e {self.t}/lost ] || w=quiet\n"
            f"printf '\\tlinux\\t/boot/vmlinuz-{KVER} root=UUID={ROOT} ro  %s\\n' \"$w\" >{cfg}\n"
            f"[ ! -e {self.t}/other ] || echo \"menuentry 'Debian (on /dev/sdb1)' {{\" >>{cfg}\n")
        body = s
        for old, new in (("f=/etc/default/grub\n", f"f={grub}\n"), ("c=/boot/grub/grub.cfg\n", f"c={cfg}\n"), ("f=/etc/inittab\n", f"f={inittab}\n"),
                         ("/root/root-password", str(passwords[0])), ("/root/tester-password", str(passwords[1]))):
            self.assertEqual(body.count(old), 1, old)
            body = body.replace(old, new)

        def setup():    # as the rehearsal runs it: bash -s, the script on stdin
            r = subprocess.run([BASH, "-s"], input=body, capture_output=True, text=True, timeout=60,
                               env={"PATH": f"{self.bin}:{os.environ['PATH']}", "LC_ALL": "C"})
            return r.returncode, r.stdout, r.stderr

        def fresh():
            grub.write_text(self.GRUB)
            inittab.write_text(self.INITTAB)
        fresh()
        for p in passwords:
            p.write_text("x\n")
        for _ in range(2):      # a second run changes nothing
            rc, out, err = setup()
            self.assertEqual(rc, 0, out + err)
            self.assertNotIn("$6$salt", out + err)
            self.assertEqual(grub.read_text(), self.GRUB.replace(WORDS, f"{WORDS} {KARGS}"))
            self.assertEqual(inittab.read_text(), self.INITTAB + "T0:2345:respawn:/sbin/getty -L ttyS0 115200 vt100\n")
        self.assertFalse(any(p.exists() for p in passwords))
        self.assertEqual((self.t / "chpasswd.in").read_text(), "root:$6$salt$h4sh/x.y\ntester:$6$salt$h4sh/x.y\n")
        self.assertEqual((self.t / "chpasswd.args").read_text(), "-e\n")

        def refused(why):
            rc, out, err = setup()
            self.assertNotEqual(rc, 0, out)
            self.assertIn(why, out)
            fresh()
        for flag, why in (("broken", ""), ("lost", "hasn't the serial console"), ("other", "names another system")):
            (self.t / flag).write_text("")
            refused(why)
            (self.t / flag).unlink()
        grub.write_text(self.GRUB.replace(WORDS, "quiet splash"))
        refused("not the image's")
        grub.write_text(self.GRUB + 'GRUB_CMDLINE_LINUX_DEFAULT="x"\n')
        refused("not one GRUB_CMDLINE_LINUX_DEFAULT line")
        inittab.write_text(self.INITTAB + "T0:2:respawn:/sbin/getty tty9\n")
        refused("not one login prompt on ttyS0")


class CheckBoot(Base):
    NOW = 1_798_480_000
    MADE = NOW - 300
    # As the image's own rc-status (0.56) writes it.
    SERVICES = ("Runlevel: default\n" + "".join(f" {s}   [  started  ]\n" for s in ("ssh", "avahi-daemon", "lightdm", "smartmontools"))
                + "Runlevel: off\n savecache   [  stopped  ]\nRunlevel: sysinit\n" + "".join(f" s{i}   [  started  ]\n" for i in range(30))
                + "Dynamic Runlevel: needed/wanted\n umountfs   [  started  ]\nDynamic Runlevel: manual\n")

    def check(self, **change):
        """The check boot's script, run here on a fake guest with CHANGE: its
        exit status and its lines."""
        g = {"cmdline": f"BOOT_IMAGE=/boot/vmlinuz-{KVER} root=UUID={ROOT} ro  {WORDS} {KARGS}\n", "comm": "init", "runlevel": "default", "busy": 1,
             "services": self.SERVICES, "crashed": "", "service": 0, "greeter": "echo 42", "hostname": NAME,
             "os-release": 'ID=vendefoul\nVERSION_ID="6"\n', "root_on": "/dev/vda2 ext4", "esp_on": "/dev/vda1 vfat", "boot": 1, "efivars": 0,
             "consoles": "ttyS0                -W- (EC p a)    4:64\ntty0                 -WU (E  p  )    4:1\n",
             "swap": "/swapfile", "files": ESP_FILES, "now": self.NOW, "adjtime": "0.0 1 0.0\n1\nUTC\n", "west": "-60", "zone": "+0100",
             "esp_time": self.NOW - 200 - 3600, "initrd": "usr/lib/modules/x/kernel/drivers/block/virtio_blk.ko.xz\nusr/lib/x/virtio_pci.ko\n",
             "modules": "MODULES=most\n", "conf": "UMASK=0077\n", "current": "BootCurrent: 0001", "root": "$6$a$b", "tester": "$6$a$b",
             "password": False, "audit": "", "list": False}
        g.update(change)
        t = self.t / "guest"
        shutil.rmtree(t, True)
        for d in ("efi/EFI/BOOT", "lists", "conf.d"):
            (t / d).mkdir(parents=True)
        for f in ("cmdline", "comm", "os-release", "consoles", "adjtime", "services", "initrd"):
            (t / f).write_text(g[f])
        (t / "fstab").write_text("")
        (t / "lists/lock").write_text("")
        (t / "initramfs.conf").write_text(g["modules"])
        (t / "conf.d/x").write_text(g["conf"])
        for f in g["files"]:
            (t / "efi/EFI/BOOT" / f).write_text("")
        if g["password"]:
            (t / "tester-password").write_text("x\n")
        if g["list"]:
            (t / "lists/apt.fury.io_x").write_text("x\n")
        for name, text in {
                "sleep": ":", "seq": "echo 1; echo 2", "hostname": f"echo {g['hostname']}", "uname": f"echo {KVER}", "runlevel": "echo N 2", "lsblk": ":", "df": ":", "ls": ":",
                "blkid": f"echo {ROOT}", "python3": f"echo {g['west']}", "lsinitramfs": f"cat {t}/initrd", "dpkg": f"printf '%s' '{g['audit']}'",
                "tune2fs": "echo 'Filesystem created:       MADE'", "efibootmgr": f"echo '{g['current']}'",
                "stat": f"shift 2; for f; do echo \"{g['esp_time']} $f\"; done",
                "date": f"case $1 in +%s) echo {g['now']} ;; +%z) echo {g['zone']} ;; -d) [ \"$2\" = MADE ] && echo {self.MADE} ;; esac",
                "pgrep": f"case \"$*\" in '-x openrc|rc') exit {g['busy']} ;; *) {g['greeter']} ;; esac",
                "rc-service": f"exit {g['service']}",
                "rc-status": f"case \"$*\" in -r) echo {g['runlevel']} ;; '-C -a') cat {t}/services ;; '-C --crashed') printf '%s' '{g['crashed']}' ;; *) exit 9 ;; esac",
                "swapon": f"[ $# = 1 ] || printf '{g['swap']}\\n'", "mountpoint": f"case $2 in /boot) exit {g['boot']} ;; *) exit {g['efivars']} ;; esac",
                "findmnt": f"case \"$3\" in /) echo '{g['root_on']}' ;; {t}/efi) echo '{g['esp_on']}' ;; esac",
                "getent": f"case \"$3$2\" in\nroot) echo 'root:{g['root']}:20000::::::' ;;\ntester) echo 'tester:{g['tester']}:20000::::::' ;;\nesac"}.items():
            exe(self.bin / name, f"#!/bin/sh\n{text}\n")
        # HOST_NOW is the host's own clock: NOW, whatever the guest's says.
        rc, s, err = self.bash(f"name={NAME}\ndate() {{ echo {self.NOW}; }}\n{CONSTANTS}{heredoc_function('check_script')}check_script")
        self.assertEqual(rc, 0, err)
        for old, new in (("/proc/cmdline", "cmdline"), ("/proc/consoles", "consoles"), ("/proc/1/comm", "comm"), ("/etc/fstab", "fstab"),
                         ("/etc/os-release", "os-release"), ("/etc/adjtime", "adjtime"), ("/boot/efi", "efi"), ("/root/tester-password", "tester-password"),
                         ("/var/lib/apt/lists", "lists"), ("/etc/initramfs-tools/initramfs.conf", "initramfs.conf"), ("/etc/initramfs-tools/conf.d", "conf.d")):
            self.assertIn(old, s)
            s = s.replace(old, str(t / new))
        r = subprocess.run([BASH, "-s"], input=s, capture_output=True, text=True, timeout=60, env={"PATH": f"{self.bin}:/usr/bin:/bin"})
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout.splitlines()

    def test_a_good_guest(self):
        count = len(re.findall(r'^    t "', TEXT, re.M))
        # The kernel's zone Paris's, in winter and in summer, or UTC.
        for change in ({}, {"west": "-120", "zone": "+0200", "esp_time": self.NOW - 200 - 7200}, {"west": "0", "esp_time": self.NOW - 200}):
            rc, lines = self.check(**change)
            self.assertEqual([x for x in lines if x.startswith("FAIL")], [])
            self.assertEqual((rc, len([x for x in lines if x.startswith("ok    ")])), (0, count))

    def test_smartd_alone_may_be_stopped(self):
        # The guest's virtio disk has no SMART: a note, and nothing fails.
        count = len(re.findall(r'^    t "', TEXT, re.M))
        note = "note  smartmontools is stopped: smartd finds no disk with SMART (a virtio disk has none)"
        rc, lines = self.check(services=self.smartd("stopped"))
        self.assertEqual((rc, len([x for x in lines if x.startswith("ok    ")])), (0, count), lines)
        self.assertEqual([x for x in lines if x.startswith("note")], [note])
        self.assertIn("not started: down smartmontools", lines)
        self.assertEqual([x for x in self.check()[1] if x.startswith("note")], [])

    def smartd(self, state):
        return self.SERVICES.replace("smartmontools   [  started  ]", f"smartmontools   [  {state}  ]")

    def test_each_check_fails_alone(self):
        svc = self.SERVICES
        for change, what in (
                ({"comm": "systemd"}, "PID 1"), ({"runlevel": "sysinit"}, "PID 1"), ({"busy": 0}, "PID 1"),
                ({"services": svc.replace("ssh   [  started  ]", "ssh   [  stopped  ]")}, "every service"),
                ({"services": svc.replace("umountfs   [  started  ]", "umountfs   [  stopped  ]")}, "every service"),
                ({"services": "Runlevel: default\n ssh   [  started  ]\n"}, "every service"), ({"crashed": "cron"}, "every service"),
                ({"services": self.smartd("crashed")}, "every service"), ({"services": self.smartd("inactive")}, "every service"),
                ({"services": self.smartd("stopped"), "crashed": "smartmontools"}, "every service"),
                ({"services": self.smartd("stopped"), "crashed": "cron"}, "every service"),
                ({"services": self.smartd("stopped").replace("ssh   [  started  ]", "ssh   [  stopped  ]")}, "every service"),
                ({"services": svc.replace("lightdm   [  started  ]", "lightdm   [  started  ]\n smartmontools-x   [  stopped  ]")}, "every service"),
                ({"services": "Runlevel: default\n smartmontools   [  stopped  ]\n"}, "every service"),
                ({"service": 3}, "ssh and avahi"), ({"greeter": "exit 1"}, "the login screen"), ({"greeter": "echo $$"}, "the login screen"),
                ({"hostname": "vwtest"}, "hostname"), ({"os-release": 'ID=devuan\nVERSION_ID="6"\n'}, "os-release"),
                ({"cmdline": f"BOOT_IMAGE=/boot/vmlinuz-{KVER} root=UUID={ROOT} ro {WORDS}\n"}, "the command line"),
                ({"consoles": "tty0                 -WU (EC p  )    4:1\nttyS0                -W- (E  p a)    4:64\n"}, "/dev/console"),
                ({"root_on": "/dev/vda1 ext4"}, "/ is ext4"), ({"boot": 0}, "/ is ext4"), ({"esp_on": "/dev/vda2 vfat"}, "/ is ext4"),
                ({"swap": "/swapfile\\n/dev/zram0"}, "the swap"),
                ({"files": ESP_FILES[:-1] + ("mm.efi",)}, "the ESP holds"),
                ({"now": self.NOW + 90}, "the clock"), ({"adjtime": "0.0 1 0.0\n1\nLOCAL\n"}, "the hardware clock"),
                ({"west": "-120", "esp_time": self.NOW - 200 - 7200}, "the kernel's time zone"),
                ({"esp_time": self.NOW - 200}, "the ESP's times"), ({"esp_time": 315532800}, "the ESP's times"),
                ({"initrd": "x/virtio_pci.ko\n"}, "virtio"), ({"initrd": "x/virtio_blk.ko\n"}, "virtio"), ({"conf": "MODULES=dep\n"}, "virtio"),
                ({"efivars": 1}, "the firmware's variables"), ({"current": "No BootOrder is set"}, "the firmware's variables"),
                ({"tester": "$6$a$c"}, "root and tester"), ({"root": "!", "tester": "!"}, "root and tester"), ({"password": True}, "no password file"),
                ({"audit": "half"}, "dpkg"), ({"list": True}, "dpkg")):
            with self.subTest(change=change):
                rc, lines = self.check(**change)
                failed = [x[6:] for x in lines if x.startswith("FAIL")]
                self.assertEqual((rc, len(failed)), (1, 1), failed)
                self.assertTrue(failed[0].startswith(what), failed)

    def test_an_unknown_kernel_zone_is_no_pass(self):
        rc, lines = self.check(west="unknown")
        self.assertEqual(rc, 1)
        self.assertEqual(len([x for x in lines if x.startswith("FAIL")]), 2)


@unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
class Build(Base):
    """A whole build, with stand-ins: the rehearsal's guest mode, vm-run (its
    serial log) and ssh."""

    REHEARSAL = r"""#!/bin/bash
set -eu
[ "$VENDEFOUL_GUEST" = vendefoul6 ] && [ -s "$VENDEFOUL_GUEST_SETUP" ] && [ -f "$ADD_SSH_KEY" ] && [ $# = 4 ]
[ -z "${VENDEFOUL_BS1+set}" ] || { echo "a restore test"; exit 1; }
mkdir -p "$3/keys"
echo k >"$3/keys/id_ed25519"; echo p >"$3/keys/id_ed25519.pub"
echo vars >"$3/vars-disk.fd"
for f in bootstrap console-rescue console-alone guest-setup; do echo "$f" >"$3/$f.log"; done
echo png >"$3/screen-alone-last.png"
echo disk >"$DISK_DIR/internal.qcow2"
[ "$MODE" != install ] || { echo "FAILED: x"; exit 1; }
echo INSTALLED
"""
    VM_RUN = r"""#!/bin/bash
echo "$*" >"$T/vm-run.args"
[ "$1" = --serial-log ] && : >"$2"
[ "$MODE" != dead ] || exit 1
[ "$MODE" = noserial ] || printf 'Devuan GNU/Linux excalibur vendefoul6 ttyS0\n\nvendefoul6 login: ' >"$2"
: >"$T/up"
for _ in $(seq 600); do [ ! -e "$T/off" ] || exit 0; "$REAL_SLEEP" 0.05; done
"""
    SSH = r"""#!/bin/sh
for a; do cmd=$a; done
[ -e "$T/up" ] || exit 255
case $cmd in
true) ;;
"bash -s") cat >"$T/check-script"; echo "note  smartd"; echo "ok    all"; [ "$MODE" != check ] || { echo "FAIL  one"; exit 1; } ;;
"python3 - list") cat >"$T/bs1-efi"; echo "BootCurrent: 0001"; [ "$MODE" != entry ] || printf 'Boot0003* vendefoul\tHD(1,GPT,x)/File(y)\n' ;;
"sync; poweroff") : >"$T/off" ;;
*) exit 9 ;;
esac
"""

    def build(self, mode="good"):
        t = self.t / f"build-{mode}"
        tv, fakes, tmp = t / "testvm", t / "bin", t / "tmp"
        for d in (tv / "realworld/backshot1", fakes, tmp):
            d.mkdir(parents=True)
        shutil.copy(MAKE, tv / MAKE.name)
        shutil.copy(BS1_EFI, tv / "realworld/backshot1/bs1-efi")
        exe(tv / "realworld" / QEMU.name, self.REHEARSAL)
        exe(tv / "vm-run", self.VM_RUN)
        exe(tv / "add-ssh-key.sh", "#!/bin/sh\n")
        exe(fakes / "ssh", self.SSH)
        exe(fakes / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.05\n")
        exe(fakes / "qemu-img", f"#!/bin/sh\necho \"$@\" >>{t}/qemu-img.args\n")
        for f in ("qemu-system-x86_64", "mkfs.xfs", "sfdisk", "ssh-keygen"):
            exe(fakes / f, "#!/bin/sh\n")
        if not shutil.which("setsid"):
            exe(fakes / "setsid", '#!/bin/sh\nexec "$@"\n')
        for f in (ISO, "rescue.img"):
            (t / f).write_text("x")
        r = self.make(t, TMPDIR=str(tmp), T=str(t), MODE=mode, REAL_SLEEP=shutil.which("sleep"), VENDEFOUL_BS1="/tools")
        self.assertEqual(list(tmp.iterdir()), [], "the scratch is left")
        return r.returncode, r.stdout + r.stderr, t / NAME

    def make(self, t, **env):
        return subprocess.run([BASH, str(t / "testvm" / MAKE.name), NAME, str(t / ISO), str(t / "rescue.img"), str(t / NAME)],
                              capture_output=True, text=True, timeout=120,
                              env={**os.environ, "PATH": f"{t}/bin{os.pathsep}{os.environ['PATH']}", "ADD_SSH_KEY": str(t / "testvm/add-ssh-key.sh"), **env})

    def test_a_build(self):
        rc, out, w = self.build()
        self.assertEqual(rc, 0, out)
        self.assertRegex(out.splitlines()[-1], r'^Done: .*/vendefoul6\.qcow2 .*snapshot "fresh-install"$')
        self.assertEqual(sorted(p.name for p in w.iterdir()), [
            "bootstrap.log", "check-boot-firmware.txt", "check-boot-serial.log", "check-boot.txt", "first-boot-screen.png", "first-boot-serial.log",
            "guest-setup.log", "id_ed25519", "id_ed25519.pub", "install-serial.log", "install.log", "root-password", "vendefoul6.qcow2", "vm-run-options"])
        for f in ("id_ed25519", "root-password"):
            self.assertEqual((w / f).stat().st_mode & 0o777, 0o600, f)
        self.assertIn("\nnote  smartd\nok    all\n", out)      # the check boot's notes are printed too
        self.assertNotIn((w / "root-password").read_text().strip(), out)
        self.assertEqual((w / "vm-run-options").read_text(), OPTIONS + "\n")
        self.assertEqual((w.parent / "vm-run.args").read_text(), f"--serial-log check-boot-serial.log {OPTIONS} --snapshot vendefoul6.qcow2\n")
        self.assertEqual((w.parent / "qemu-img.args").read_text(), "snapshot -c fresh-install vendefoul6.qcow2\n")
        self.assertIn("checks </dev/null 2>&1; exit $fail\n", (w.parent / "check-script").read_text())
        self.assertEqual((w.parent / "bs1-efi").read_text(), BS1_EFI.read_text())
        # A built guest is never overwritten, nor one built beside an older
        # build's variable store, which ht1.sh would use.
        before = {p.name: p.read_bytes() for p in w.iterdir()}
        r = self.make(w.parent)
        self.assertEqual(r.returncode, 1)
        self.assertIn("already exists; move it away", r.stderr)
        self.assertEqual({p.name: p.read_bytes() for p in w.iterdir()}, before)
        (w / "vendefoul6.qcow2").unlink()
        (w / "uefi-vars.fd").write_text("old\n")
        r = self.make(w.parent)
        self.assertEqual((r.returncode, (w / "vendefoul6.qcow2").exists()), (1, False))
        self.assertIn("uefi-vars.fd is an older build's", r.stderr)

    def test_builds_that_fail(self):
        for mode, why in (("install", "the install failed (exit 1)"), ("dead", "the guest never answered on SSH"),
                          ("check", "the check boot isn't right"), ("noserial", "no login prompt on the serial port"),
                          ("entry", "a boot entry names a disk partition")):
            with self.subTest(mode=mode):
                rc, out, w = self.build(mode)
                self.assertEqual(rc, 1, out)
                self.assertIn(why, out)
                self.assertNotIn("Done:", out)
                self.assertFalse((w.parent / "qemu-img.args").exists(), "a snapshot of a guest that isn't right")
                kept = [p for p in w.iterdir() if p.name.startswith("failed-")]
                self.assertEqual(len(kept), 1)
                # The key, while the disk has no other copy of it.
                if mode == "install":
                    self.assertEqual((kept[0] / "id_ed25519").stat().st_mode & 0o777, 0o600)
                    self.assertTrue((kept[0] / "vars-disk.fd").exists())
                else:
                    self.assertEqual([p.name for p in kept[0].iterdir()], ["vm-run.log"])

    def test_refusals(self):
        old, good, out = self.t / "VendefoulWolf-Bspwm-20260201.iso", self.t / ISO, self.t / "elsewhere"
        for f in (old, good):
            f.write_text("x")
        for f in ("qemu-system-x86_64", "qemu-img", "mkfs.xfs", "sfdisk", "ssh", "ssh-keygen"):
            exe(self.bin / f, "#!/bin/sh\n")
        for args, why in (([NAME], "usage:"), (["vendefoul", "/x", "/y", "/z"], "NAME is vendefoul6"),
                          ([NAME, "/nonexistent.iso", "/y", "/z"], "no such ISO"), ([NAME, str(old), "/y", "/z"], "the ISO should be"),
                          ([NAME, str(good), "/nonexistent.img", "/z"], "no such rescue image"),
                          ([NAME, str(good), str(good), str(out)], "last part should be vendefoul6")):
            r = subprocess.run([BASH, str(MAKE), *args], capture_output=True, text=True, timeout=30,
                               env={**os.environ, "PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}", "ADD_SSH_KEY": str(good)})
            self.assertEqual(r.returncode, 1, r.stderr)
            self.assertIn(why, r.stderr)
        self.assertFalse(out.exists())


if __name__ == "__main__":
    unittest.main()
