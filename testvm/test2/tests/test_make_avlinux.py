"""The avlinux25luks test guest (testvm/make-avlinux.sh): the rehearsal's
AVL_GUEST mode (a virtio disk of 32 GiB that passes for one that doesn't rotate;
the first boot of the disk alone, on vm-run --no-secure-boot's firmware, with a
setup script in bs1-adopt's place), and make-avlinux.sh around it: the setup
script, the check boot's checks, a whole build with stand-ins for the rehearsal
and the VM.  Without AVL_GUEST the rehearsal is as test_avlinux_bootstrap.py
tests it, and avlinux-bootstrap.sh has no guest case."""

import os
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_avlinux_bootstrap as A  # noqa: E402  (its root guard, Tmp, bash, exe, expect and the scripts' texts)

NAME = "avlinux25luks"
MAKE = A.TESTVM / "make-avlinux.sh"
MTEXT = MAKE.read_text()
KARGS = "console=tty0 console=ttyS0,115200n8 plymouth.enable=0"
PASSPHRASE = "abcdefghij0123456789wxyz"
ISO = A.pinned("ISO_NAME")
CONSTANTS = "".join(re.search(rf"^{n}=.*\n", MTEXT, re.M).group(0) for n in ("USERNAME", "KARGS"))
OPTIONS = "--uefi --no-secure-boot --guest-vars uefi-vars.fd --disk-serials BKOAVLTEST --memory 4096"


class Mode(A.Tmp):
    """The rehearsal with AVL_GUEST."""

    def test_target(self):
        self.assertEqual(A.expect('echo "$HOST $TDEV $TP $SIZE"', NAME), f"{NAME} /dev/vda /dev/vda {32 << 30}\n")
        # No partition is named by hand.
        self.assertEqual(A.QCODE.count("nvme0n1"), 2)
        self.assertNotIn("vda1", A.QCODE)
        self.assertEqual(sorted(re.findall(r"/dev/(?:vda|nvme)\w*", A.expect('printf %s "$MOUNTED"', NAME))), ["/dev/vda1", "/dev/vda2", "/dev/vda3"])
        # / gets what the bootstrap asks for.
        self.assertGreater(int(self.out(f"root_mib {32 << 30}")), int(A.pinned("ROOT_MIN_MIB")))

    def test_its_crypttab_is_a_laptops(self):
        # On a disk that rotates, as QEMU's virtio disk says, minstall leaves two options out.
        self.assertNotIn("workqueue", self.out(f"crypttab_text {A.ROOT} 1 512"))
        flag = A.QCODE.index("queue/rotational; echo 0 >")
        self.assertLess(A.QCODE.index("vm rescue rescue"), flag)
        self.assertLess(flag, A.QCODE.index("bash $P/avlinux-bootstrap.sh $SERIAL $P/$ISO_NAME $KD $HOST"))
        line = next(x for x in A.QCODE.splitlines() if "the guest's disk passes for one" in x)
        self.assertTrue(line.startswith("[[ -z $GUEST ]] || check "), line)

    def test_hardware(self):
        disk = "virtio-blk-pci,drive=internal,serial=BKOAVLTEST"
        # The rescue boot: the rehearsal's, but for the disk, which stays the first virtio disk (vda).
        argv = self.vm("rescue rescue", NAME)
        self.assertEqual([a.replace(disk, "nvme,drive=internal,serial=BKOAVLTEST") for a in argv], self.vm("rescue rescue"))
        self.assertEqual([a for a in argv if a.startswith("virtio-blk-pci")][0], disk)
        # The first boot: the disk alone, vm-run --no-secure-boot's firmware, the same store.
        argv = self.vm("avlinux -", NAME)
        self.assertEqual([a for a in argv if re.match(r"(virtio-blk-pci|nvme|usb-storage),", a)], [disk])
        self.assertEqual([a for a in argv if a.startswith("q35")], ["q35"])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", argv)
        self.assertIn(f"if=pflash,format=raw,unit=1,file={self.t}/vars.fd", argv)
        self.assertFalse([a for a in argv if "secboot" in a or "property=secure" in a or "bootindex" in a], argv)
        self.assertEqual(A.QTEXT.count('cp "$OVMF/OVMF_VARS_4M.fd"'), 1)

    def test_needs_its_setup_script(self):
        for setup in ("", f"AVL_GUEST_SETUP={self.t}/none", f"AVL_GUEST_SETUP={self.file('empty', '')}"):
            rc, out, err = A.bash(f"set -euo pipefail\nunset AVL_GUEST_SETUP\nAVL_GUEST={NAME}\n{setup}\n{A.HEAD}echo went on")
            self.assertEqual((rc, out), (2, ""), setup)
            self.assertIn("AVL_GUEST needs AVL_GUEST_SETUP", err)

    def test_stops_before_backshot1s_half(self):
        q = A.QCODE
        setup, stop = q.index("ON_TIMEOUT=1800 on root 'bash -s' <\"$AVL_GUEST_SETUP\""), q.index("    echo INSTALLED\n    exit 0\nfi\n")
        self.assertLess(q.index("        vm avlinux -\n"), setup)
        self.assertLess(q.index("        installed\n"), setup)
        self.assertLess(setup, stop)
        self.assertLess(stop, q.index("vm avlinux-drive drive"))
        self.assertLess(stop, q.index('backshot1/bs1-qemu.py"'))
        self.assertRegex(q[setup:stop], r"            else\n                echo \"== avlinux: BackShot1's bs1-adopt, twice\"\n                adopt\n")
        self.assertEqual(len(re.findall(r"^\s*adopt$", q, re.M)), 1)
        self.assertIn('no_pass "$W/guest-setup.log"', q[setup:stop])
        # TOOLS_DIR and PORT+1 are bs1-qemu.py's.
        self.assertIn("[[ -n $GUEST || ( -x $TOOLS/bko-holt && -x $TOOLS/rustic-bko ) ]] || die", q)
        self.assertIn('[[ -n $GUEST ]] || port_free "$((PORT + 1))" || die', q)
        for word in ("GUEST", "console=ttyS0", "plymouth.enable", "vda"):
            self.assertNotIn(word, A.CODE)


class Setup(A.Tmp):
    @unittest.skipUnless(A.GNU_SED, "needs GNU sed (-i with no suffix)")
    def test_setup_script(self):
        rc, s, err = A.bash("set -euo pipefail\n" + CONSTANTS + A.function("setup_script", MTEXT) + "setup_script '$6$salt$h4sh/x.y'")
        self.assertEqual(rc, 0, err)
        # As little as that: the desktops, Plymouth, the initramfs and GRUB's own settings stay.
        for word in ("update-initramfs", "apt", "systemctl", "lightdm", "grub-install", "inittab", "ufw"):
            self.assertNotIn(word, s)
        installed = 'GRUB_DEFAULT="0"\nGRUB_CMDLINE_LINUX_DEFAULT="quiet threadirqs splash"\nGRUB_CMDLINE_LINUX=""\nGRUB_DISABLE_OS_PROBER=false\n'
        grub, cfg, password = self.file("grub", installed), self.t / "grub.cfg", self.file("tester-password", "x\n")
        for f in ("id", "hostname"):
            A.exe(self.bin / f, "#!/bin/sh\nexit 0\n")
        # It reads its input, as the real one: else printf's SIGPIPE, under pipefail, ends the script (141).
        A.exe(self.bin / "chpasswd", f"#!/bin/sh\necho \"$*\" >{self.t}/chpasswd.args\ncat >{self.t}/chpasswd.in\n")
        A.exe(self.bin / "update-grub", f"#!/bin/bash\n. {grub}\necho \"  linux /vmlinuz ro $GRUB_CMDLINE_LINUX_DEFAULT\" >{cfg}\ncat {self.t}/more >>{cfg}\n")
        self.file("more", "")
        body = s
        for old, new in (("/etc/default/grub", grub), ("/boot/grub/grub.cfg", cfg), ("/root/tester-password", password)):
            self.assertIn(old, body)
            body = body.replace(old, str(new))
        for _ in range(2):      # a second run changes nothing
            rc, out, err = A.bash(body, env=self.env())
            self.assertEqual(rc, 0, out + err)
            self.assertNotIn("$6$salt", out + err)
            self.assertEqual(grub.read_text(), installed.replace("threadirqs splash", f"threadirqs splash {KARGS}"))
        self.assertIn(f"ro quiet threadirqs splash {KARGS}\n", cfg.read_text())
        self.assertFalse(password.exists())
        self.assertEqual((self.t / "chpasswd.in").read_text(), "root:$6$salt$h4sh/x.y\ntester:$6$salt$h4sh/x.y\n")
        self.assertEqual((self.t / "chpasswd.args").read_text(), "-e\n")
        # What the installer didn't leave is refused.
        for what, text, more, why in (("two lines", installed + 'GRUB_CMDLINE_LINUX_DEFAULT="quiet"\n', "", "not one GRUB_CMDLINE_LINUX_DEFAULT line"),
                                      ("another system", installed, "menuentry 'Windows (on /dev/vdb1)' {\n", "names another system")):
            with self.subTest(what=what):
                grub.write_text(text)
                self.file("more", more)
                rc, out, err = A.bash(body, env=self.env())
                self.assertNotEqual(rc, 0)
                self.assertIn(why, out)


class CheckBoot(A.Tmp):
    CMDLINE = f"audit=0 intel_pstate=disable BOOT_IMAGE=/vmlinuz-7.3.6-1-liquorix-amd64 root=UUID={A.ROOT} ro quiet threadirqs splash {KARGS}\n"
    TAB = f"luks-{A.ROOT} UUID={A.ROOT} none luks,no-read-workqueue,no-write-workqueue,discard\n"

    def check_boot(self, **change):
        """The check boot's script, run here on a fake guest with CHANGE: its
        exit status and its lines."""
        g = {"cmdline": self.CMDLINE, "crypttab": self.TAB, "lsb-release": "DISTRIB_ID=AVL_MXe\nDISTRIB_RELEASE=25.3.1-\n",
             "os-release": 'ID=debian\nVERSION_ID="13"\n', "hostname": NAME, "state": "running", "failed": "", "version": 2,
             "root_on": f"/dev/mapper/luks-{A.ROOT}", "home_in": "/", "boot": "/dev/vda2", "swap": "/swap/swap", "current": "0004", "inactive": "none",
             "ps": "systemd lightdm", "root": "$6$a$b", "tester": "$6$a$b", "password": False, "adopted": False}
        g.update(change)
        t = self.t / "guest"
        shutil.rmtree(t, True)
        for f in ("cmdline", "crypttab", "lsb-release", "os-release", "fstab"):
            self.file(f"guest/{f}", g.get(f, ""))
        for f in ("tester-password",) * g["password"] + ("backshot1",) * g["adopted"]:
            self.file(f"guest/{f}", "x\n")
        efi = ("BootCurrent: %s\\nBootOrder: 0004,0001\\nBoot0001* UiApp\\tFvVol(x)\\n"
               "Boot0004* AVL-MXe\\tHD(1,GPT,5,0x800,0x80000)/\\\\EFI\\\\AVL-MXe\\\\shimx64.efi\\n" % g["current"])
        for name, text in {
                "hostname": f"echo {g['hostname']}", "efibootmgr": f"printf '{efi}'", "uname": "echo 7.3.6-1-liquorix-amd64",
                "systemctl": f"case \"$1\" in\nis-system-running) echo {g['state']} ;;\n--failed) printf '{g['failed']}' ;;\n"
                             f"is-active|is-enabled) [ \"$3\" != {g['inactive']}.service ] ;;\nesac",
                "ps": f"printf '%s\\n' {g['ps']}", "swapon": f"[ $# = 1 ] || printf '{g['swap']}\\n'", "readlink": 'echo "$2"',
                "lsblk": ":", "find": ":", "df": ":",
                "findmnt": f"case \"$2 $3\" in\n'SOURCE /') echo {g['root_on']} ;;\n'SOURCE /boot') echo {g['boot']} ;;\n'SOURCE /boot/efi') echo /dev/vda1 ;;\n"
                           f"'FSTYPE /') echo ext4 ;;\n'TARGET --target') echo {g['home_in']} ;;\nesac",
                "cryptsetup": f"case \"$1 $2\" in\n'luksUUID /dev/vda3') echo {A.ROOT} ;;\n"
                              f"'luksDump /dev/vda3') printf 'LUKS header information\\nVersion:       \\t{g['version']}\\n' ;;\nesac",
                "getent": f"case \"$3$2\" in\nroot) echo 'root:{g['root']}:20000::::::' ;;\ntester) echo 'tester:{g['tester']}:20000::::::' ;;\nesac"}.items():
            A.exe(self.bin / name, f"#!/bin/sh\n{text}\n")
        # (function() would end at the first of the script's own functions.)
        fn = re.search(r"^check_script\(\) {\n.*?^SH\n}\n", MTEXT, re.M | re.S).group(0)
        rc, s, err = A.bash(f"set -euo pipefail\nname={NAME}\n{CONSTANTS}{fn}check_script")
        self.assertEqual(rc, 0, err)
        for old, new in (("/proc/cmdline", "cmdline"), ("/etc/crypttab", "crypttab"), ("/etc/fstab", "fstab"), ("/etc/lsb-release", "lsb-release"),
                         ("/etc/os-release", "os-release"), ("/root/tester-password", "tester-password"), ("/etc/backshot1", "backshot1"),
                         ("/usr/local/lib/backshot1", "none")):
            self.assertIn(old, s)
            s = re.sub(rf"(?<!\w){re.escape(old)}", str(t / new), s)
        r = subprocess.run([A.BASH, "-s"], input=s, capture_output=True, text=True, timeout=60, env=self.env())
        self.assertEqual(r.stderr, "")
        return r.returncode, r.stdout.splitlines()

    def test_check_boot(self):
        rc, lines = self.check_boot()
        self.assertEqual((rc, [x for x in lines if x.startswith("FAIL")]), (0, []))
        self.assertEqual(len([x for x in lines if x.startswith("ok    ")]), 11)
        self.assertIn("ok    the firmware booted \\EFI\\AVL-MXe\\shimx64.efi", lines)
        self.assertIn(f"root volume: luks-{A.ROOT}", lines)
        self.assertEqual([x for x in lines if x.startswith("note  ")], ["note  failed units: none", "note  swap: /swap/swap"])

    def test_what_nobody_has_seen_is_only_noted(self):
        rc, lines = self.check_boot(state="degraded", failed="a.service loaded failed failed A\\nb.service loaded failed failed B\\n",
                                    swap="/swap/swap\\n/dev/zram0", cmdline=self.CMDLINE.split(" ", 2)[2])
        self.assertEqual((rc, [x for x in lines if x.startswith("FAIL")]), (0, []))
        self.assertEqual([x for x in lines if x.startswith("note  ")], ["note  failed units: a.service b.service", "note  swap: /swap/swap /dev/zram0"])

    def test_check_boot_fails_one_by_one(self):
        for change, what in (
                ({"state": "starting"}, "the boot is over"), ({"hostname": "avltest"}, "hostname"), ({"lsb-release": "DISTRIB_ID=MX\n"}, "lsb-release"),
                ({"os-release": 'ID=debian\nVERSION_ID="14"\n'}, "lsb-release"), ({"cmdline": self.CMDLINE.replace(" plymouth.enable=0", "")}, "GRUB's words"),
                ({"cmdline": self.CMDLINE.replace(" threadirqs", "")}, "GRUB's words"), ({"version": 1}, "/ is ext4"), ({"root_on": "/dev/vda3"}, "/ is ext4"),
                ({"home_in": "/home"}, "/ is ext4"), ({"boot": "/dev/vda1"}, "/ is ext4"), ({"crypttab": self.TAB.replace("luks,", "luks,keyscript=/x,")}, "crypttab"),
                ({"crypttab": self.TAB + "swap /dev/vda5 /dev/urandom swap\n"}, "crypttab"), ({"swap": "/dev/zram0"}, "the swap file"),
                ({"inactive": "connman"}, "the display manager"), ({"ps": "systemd plymouthd"}, "the display manager"), ({"current": "0001"}, "the firmware booted"),
                ({"inactive": "ssh"}, "sshd is enabled"), ({"tester": "$6$a$c"}, "sshd is enabled"), ({"root": "!", "tester": "!"}, "sshd is enabled"),
                ({"password": True}, "no "), ({"adopted": True}, "no ")):
            with self.subTest(change=change):
                rc, lines = self.check_boot(**change)
                failed = [x[6:] for x in lines if x.startswith("FAIL")]
                self.assertEqual((rc, len(failed)), (1, 1), failed)
                self.assertTrue(failed[0].startswith(what), failed)


class Build(A.Tmp):
    # A stand-in for the rehearsal's guest mode, one for vm-run (the serial
    # console asks as cryptroot does, and SSH answers once the passphrase
    # came), and one for ssh.
    REHEARSAL = r"""#!/bin/bash
set -eu
[ "$AVL_GUEST" = avlinux25luks ] && [ -s "$AVL_GUEST_SETUP" ] && [ "$3" = - ]
mkdir -p "$4/keys"
printf '%s' "$KEY" >"$4/keys/disk-passphrase"; echo k >"$4/keys/id_ed25519"; echo p >"$4/keys/id_ed25519.pub"
echo vars >"$4/vars.fd"
for f in bootstrap console-rescue console-avlinux guest-setup; do echo "$f" >"$4/$f.log"; done
echo disk >"$DISK_DIR/internal.qcow2"
[ "$MODE" != install ] || { echo "FAILED: x"; exit 1; }
echo INSTALLED
"""
    VM_RUN = r"""#!/usr/bin/env python3
import os, select, sys, time
t, mode, key = os.environ["T"], os.environ["MODE"], os.environ["KEY"].encode()
open(t + "/vm-run.args", "w").write(" ".join(sys.argv[1:]))
def ask(prompt, wait=20):
    os.write(1, prompt)
    got = b""
    while not got.endswith(b"\r"):
        if not select.select([0], [], [], wait)[0]:
            sys.exit("nothing is typed")
        got += os.read(0, 1)
    assert got[:-1] == key, got
if mode == "words":
    ask(b"\nThe passphrase of luks-x, please: ", 1)
if mode == "grub":
    ask(b"Enter passphrase for hd0,gpt2 (x): ")
if mode != "silent":
    ask(b"\nPlease unlock disk luks-%s: " % os.environ["ROOT_U"].encode())
if mode == "leak":
    os.write(1, key + b"\n")
if mode != "nologin":
    os.write(1, b"\navlinux25luks login: ")
open(t + "/up", "w").close()
end = time.time() + 60
while not os.path.exists(t + "/off") and time.time() < end:
    time.sleep(0.05)
"""
    SSH = r"""#!/bin/sh
for a; do cmd=$a; done
[ -e "$T/up" ] || exit 255
case $cmd in
true) ;;
"bash -s") cat >"$T/check-script"; echo "root volume: luks-$ROOT_U"; echo "note  failed units: x.service"; echo "ok    all"
    [ "$MODE" != check ] || { echo "FAIL  one"; exit 1; } ;;
"sync; systemctl poweroff") : >"$T/off" ;;
*) exit 9 ;;
esac
"""

    def build(self, mode="good"):
        """make-avlinux.sh with MODE's stand-ins, in a new WORK_DIR: its exit
        status, its output and that directory."""
        t = self.t / f"build-{mode}"
        tv, fakes, tmp = t / "testvm", t / "bin", t / "tmp"
        for d in (tv / "realworld", fakes, tmp):
            d.mkdir(parents=True)
        shutil.copy(MAKE, tv / "make-avlinux.sh")
        # The real one, its waits scaled down (as test_console_boot.py's).
        boot = (A.TESTVM / "console-boot.py").read_text()
        for name, short in (("GUARD_S", "1"), ("SETTLE_S", "0.2")):
            boot, n = re.subn(rf"(?m)^{name} = \d+", f"{name} = {short}", boot)
            self.assertEqual(n, 1, name)
        A.exe(tv / "console-boot.py", boot)
        A.exe(tv / "realworld/avlinux-bootstrap-qemu.sh", self.REHEARSAL)
        A.exe(tv / "vm-run", self.VM_RUN)
        A.exe(tv / "add-ssh-key.sh", "#!/bin/sh\n")
        A.exe(fakes / "ssh", self.SSH)
        A.exe(fakes / "sleep", f"#!/bin/sh\nexec {shutil.which('sleep')} 0.05\n")
        A.exe(fakes / "qemu-img", f"#!/bin/sh\necho \"$@\" >>{t}/qemu-img.args\n")
        A.exe(fakes / "virt-fw-vars", "#!/bin/sh\necho 'Boot0004 : attr=1 title=\"AVL-MXe\" devpath=Partition(1,x)/FilePath(x)'\n")
        for f in ("qemu-system-x86_64", "mkfs.ext4", "sfdisk", "ssh-keygen"):
            A.exe(fakes / f, "#!/bin/sh\n")
        if not shutil.which("setsid"):
            A.exe(fakes / "setsid", '#!/bin/sh\nexec "$@"\n')
        for f in (ISO, "rescue.img"):
            (t / f).write_text("x")
        r = self.run_make(t, {"TMPDIR": str(tmp), "T": str(t), "MODE": mode, "KEY": PASSPHRASE, "ROOT_U": A.ROOT})
        self.assertEqual(list(tmp.iterdir()), [], "the scratch is left")
        self.assertNotIn(PASSPHRASE, r.stdout + r.stderr)
        return r.returncode, r.stdout + r.stderr, t / "w"

    def run_make(self, t, env):
        return subprocess.run([A.BASH, str(t / "testvm/make-avlinux.sh"), NAME, str(t / ISO), str(t / "rescue.img"), str(t / "w")],
                              capture_output=True, text=True, timeout=120,
                              env={**os.environ, "PATH": f"{t}/bin{os.pathsep}{os.environ['PATH']}", "ADD_SSH_KEY": str(t / "testvm/add-ssh-key.sh"), **env})

    @unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
    def test_a_build(self):
        rc, out, w = self.build()
        self.assertEqual(rc, 0, out)
        self.assertIn('snapshot "fresh-install"', out.splitlines()[-1])
        self.assertIn("ok    the initramfs asked for the passphrase on the serial port", out)
        self.assertIn("note  failed units: x.service", out)
        self.assertEqual(sorted(p.name for p in w.iterdir()), [
            f"{NAME}.qcow2", "bootstrap.log", "check-boot-serial.log", "check-boot.txt", "console-passphrase", "first-boot-serial.log", "guest-setup.log",
            "id_ed25519", "id_ed25519.pub", "install-serial.log", "install.log", "root-password", "uefi-vars.fd", "vm-run-options"])
        # What ht1.sh reads, as it reads it; the secrets are the owner's only.
        self.assertEqual((w / "console-passphrase").read_text(), PASSPHRASE)
        for f in ("console-passphrase", "id_ed25519", "root-password"):
            self.assertEqual((w / f).stat().st_mode & 0o777, 0o600, f)
        self.assertEqual((w / "vm-run-options").read_text(), OPTIONS + "\n")
        self.assertEqual((w.parent / "vm-run.args").read_text(), f"{OPTIONS} --snapshot {NAME}.qcow2")
        self.assertEqual((w.parent / "qemu-img.args").read_text(), f"snapshot -c fresh-install {NAME}.qcow2\n")
        self.assertIn("checks </dev/null 2>&1; exit $fail\n", (w.parent / "check-script").read_text())
        # A built guest is never overwritten.
        before = {p.name: p.read_bytes() for p in w.iterdir()}
        r = self.run_make(w.parent, {})
        self.assertEqual(r.returncode, 1)
        self.assertIn("already exists; move it away", r.stderr)
        self.assertEqual({p.name: p.read_bytes() for p in w.iterdir()}, before)

    @unittest.skipUnless(shutil.which("timeout"), "no timeout(1) here")
    def test_builds_that_fail(self):
        for mode, why in (("install", "the install failed (exit 1)"), ("check", "the check boot isn't right"),
                          ("words", "the guest never answered on SSH"), ("silent", "prompt never showed on the serial console"),
                          ("grub", "GRUB asked for a passphrase"), ("nologin", "no login prompt on ttyS0"),
                          ("leak", "the passphrase is in ./check-boot-serial.log")):
            with self.subTest(mode=mode):
                rc, out, w = self.build(mode)
                self.assertEqual(rc, 1, out)
                self.assertIn(why, out)
                self.assertFalse((w.parent / "qemu-img.args").exists(), "a snapshot of a guest that isn't right")
                # The evidence is kept, with the keys while the disk has no other copy of them.
                kept = [p for p in w.iterdir() if p.name.startswith("failed-")]
                self.assertEqual(len(kept), 1)
                names = {p.name for p in kept[0].iterdir()}
                if mode == "install":
                    self.assertLessEqual({"disk-passphrase", "id_ed25519", "vars.fd", "bootstrap.log"}, names)
                    self.assertEqual((kept[0] / "disk-passphrase").stat().st_mode & 0o777, 0o600)
                else:
                    self.assertEqual(names, {"vm-run.log"})

    def test_refusals(self):
        self.assertTrue(os.access(MAKE, os.X_OK))
        other, iso, w = self.file("other.iso", "x"), self.file(ISO, "x"), self.t / "w"
        for args, why in ((["mx254luks", "/x", "/y", "/z"], f"NAME is {NAME}"), ([NAME], "usage:"), ([NAME, "/nonexistent.iso", "/y", "/z"], "no such ISO"),
                          ([NAME, other, "/y", w], f"the ISO should be {ISO}"), ([NAME, iso, self.t / "none.img", w], "no such rescue image")):
            r = subprocess.run([A.BASH, str(MAKE), *map(str, args)], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)
            self.assertFalse(w.exists())

    def test_the_prompt_is_cryptroots(self):
        # console-boot.py's own PROMPT takes it as it is, so this guest needs no
        # block of its own there, nor in ht1.sh and vm-mount.
        lines = re.findall(r"^PROMPT = .*$", (A.TESTVM / "console-boot.py").read_text(), re.M)
        ns = {"re": re}
        exec(lines[0], ns)      # our own file's regular expression
        self.assertTrue(ns["PROMPT"].search(f"\r\nPlease unlock disk luks-{A.ROOT}: ".encode()))
        self.assertIn('grep -aoE "Please unlock disk $root_vol" check-boot-serial.log', MTEXT)
        self.assertEqual([k for k in KARGS.split() if k.startswith("console=")][-1], "console=ttyS0,115200n8")
        for f in ("console-boot.py", "vm-mount", "holttest1d/ht1.sh"):
            self.assertNotIn(NAME, (A.TESTVM / f).read_text(), f)

    def test_what_ht1_reads(self):
        ht1 = (A.TESTVM / "holttest1d" / "ht1.sh").read_text()
        for f in ("HT_GUEST_DIR", "console-passphrase", "gkey=$GD/id_ed25519", "$GD/vm-run-options", "--guest-vars) d=${o[++i]}", '" --no-secure-boot "'):
            self.assertIn(f, ht1)

    def test_syntax(self):
        r = subprocess.run([A.BASH, "-n", str(MAKE)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    @unittest.skipUnless(shutil.which("shellcheck"), "no shellcheck here")
    def test_shellcheck(self):
        r = subprocess.run(["shellcheck", "-S", "warning", str(MAKE)], capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stdout)


if __name__ == "__main__":
    unittest.main()
