"""centos-bootstrap.sh (testvm/realworld: CentOS Stream 10 on the A100,
the Lenovo A100, from the rescue system, by Anaconda itself: its installer
kexec'd with a kickstart, "Standard Partition" with "Encrypt my data" made
automatically: three LUKS2 partitions, /, /home and swap, no LVM) and its
QEMU rehearsal: the arguments, the pinned ISO, the x86-64-v3 check, the
installer's command line, the udev rule for a hybrid-ISO drive, the
kickstart as pykickstart reads it (when there is one to import) and its %pre
run against fake disks (the disk by serial and size, the refusals, the
passphrase quoted for the kickstart's shlex), the cpio appended to the
initrd, the rehearsal's shape and checks, and bs1-luks's family S on the
three crypttab lines EL10's installer writes.  No root, no disk, no kexec:
the script stops at its root check.  GUEST_OUT: HoltTest1's centos guest
folder from a virtio install, as ht1.sh reads one.  The bs1-luks part needs
bash 4 (skipped without one); the rest runs on bash 3.2.  The first QEMU rehearsal
(docs/design/centos.md) installed and booted, and failed on SSH: the NIC's
slot moved (test_nic_at_one_slot).  The second answered on SSH and failed
three checks: mcelog on copland's AMD CPU, crypttab's /home unit beside
gpt-auto's, and the RPM check's rpmdb under SELinux (Rehearsal tests)."""

import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # A run past the root check kexecs an installer that erases a disk.
    raise unittest.SkipTest("centos-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "centos-bootstrap.sh"
QEMU = TESTVM / "realworld" / "centos-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
# The scripts are bash 4.4's (mapfile -d, ...), as CentOS and the farm's hosts
# have it; the Mac's /bin/bash is 3.2, which reads only some of their lines.
BASH44 = shtools.bash(4, 4)
BASH = BASH44 or shutil.which("bash")
NEW_BASH = unittest.skipUnless(BASH44, "centos-bootstrap.sh and centos-bootstrap-qemu.sh need bash 4.4 or newer "
                                       "(on a Mac, Homebrew's bash)")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUIDS = {"/": "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0", "/home": "1a2b3c4d-5e6f-4a8b-9c0d-e1f2a3b4c5d6",
         "swap": "9e8d7c6b-5a49-4837-a261-504f3e2d1c0b"}
KEY = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK6p3o0Wq0rYb9mN5gq1o2r3s4t5u6v7w8x9y0z1a2b3"
# The task's pins for the ISO (CentOS publishes no signature for it).
ISO = ("CentOS-Stream-10-20261207.0-x86_64-dvd1.iso", "10988158976",
       "108b8940f2dd2fb307237b74da3f27e293714c3a1147f41728fad9f6a334640c")
CENTOS_KEY_FPR = "99DB70FAE1D7CE227FB6488205B555B38483C65D"
DISK_BYTES = "512110190592"
# /proc/cpuinfo's flags of an x86-64-v3 CPU (a Zen 2's, cut).
V3_FLAGS = ("fpu vme de pse tsc msr pae mce cx8 apic sep mtrr pge mca cmov pat pse36 clflush mmx fxsr sse sse2 ht "
            "syscall nx mmxext fxsr_opt pdpe1gb rdtscp lm constant_tsc rep_good nopl nonstop_tsc cpuid extd_apicid "
            "aperfmperf pni pclmulqdq monitor ssse3 fma cx16 sse4_1 sse4_2 movbe popcnt aes xsave avx f16c rdrand "
            "lahf_lm cmp_legacy svm extapic cr8_legacy abm sse4a misalignsse 3dnowprefetch osvw skinit wdt tce "
            "topoext perfctr_core perfctr_nb bpext perfctr_llc mwaitx cpb hw_pstate ssbd ibpb vmmcall fsgsbase bmi1 "
            "avx2 smep bmi2 rdseed adx smap clflushopt sha_ni xsaveopt xsavec xgetbv1 xsaves")


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name, text=TEXT):
    m = re.search(rf"^{name}=(\S+)$", text, re.M)
    assert m, f"no {name}="
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("TZONE", "LOCALE", "KEYMAP", "USERNAME", "ENVIRONMENT", "KS_FILE",
                                                   "KS_INCLUDE"))
FUNCTIONS = ["die", "check_passphrase", "cpu_v3", "ssh_key", "plain_path", "check_connectors", "screen_args", "installer_cmdline",
             "udev_rule", "screen_post", "kickstart_text", "initrd_append"]


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


@NEW_BASH
class Base(unittest.TestCase):
    def sh(self, body, env=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60, env=env)
        return r.returncode, r.stdout, r.stderr

    def out(self, body):
        rc, out, err = self.sh(body)
        self.assertEqual(rc, 0, err)
        return out

    def kickstart(self, serial="S7XMNF0Y787118", host="a100", keys="/backshot1/keys",
                  out="/backshot1/centos/install-20261211-070000", size=DISK_BYTES, sshd=0, screen=""):
        return self.out(f"kickstart_text {serial} {host} {keys} {out} '{KEY}' {size} {sshd} '{screen}'")


@NEW_BASH
class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def test_good_command_lines(self):
        iso = "/mnt/bs1-backup/backshot1/centos/" + ISO[0]
        for args in (("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "a100"),
                     ("BKOCENTEST", iso, "/mnt/bs1-backup/backshot1/keys", "centest")):
            for opts in ((), ("--dry-run",), ("--installer-sshd",), ("--dry-run", "--installer-sshd")):
                rc, out = self.run_script(*opts, *args)
                self.assertEqual(rc, 1, out)
                self.assertIn("run it as root", out)

    def test_keep_screen_on(self):
        args = ("S7XMNF0Y787118", "/x/a.iso", "/x/keys", "g3")
        for good in ("HDMI-A-1", "HDMI-A-1,HDMI-A-2", "DP-1", "eDP-1", "DVI-D-1", "VGA-1"):
            rc, out = self.run_script("--dry-run", "--keep-screen-on", good, *args)
            self.assertEqual(rc, 1, out)
            self.assertIn("run it as root", out)
        for bad in ("", "HDMI-A-1,", ",HDMI-A-1", "HDMI-A-1,,DP-1", "HDMI-A-1 DP-1", "HDMI-A-1\nDP-1", "HDMI-A-1\n", "HDMI-1",
                    "HDMI-A-0", "HDMI-A", "hdmi-a-1", "card0-HDMI-A-1", "HDMI-A-1:e", "HDMI-A-1;reboot", "$(id)", "*", "@KEYS@",
                    'HDMI-A-1"', "HDMI-A-1,HDMI-A-1", "S7XMNF0Y787118"):
            rc, out = self.run_script("--keep-screen-on", bad, *args)
            self.assertEqual(rc, 1, out)
            self.assertNotIn("run it as root", out)
            self.assertIn("--keep-screen-on", out)
        for opts in (("--keep-screen-on",), ("--keep-screen-on", "DP-1", "--keep-screen-on", "DP-2", *args)):
            rc, out = self.run_script(*opts)
            self.assertEqual(rc, 1, out)
            self.assertNotIn("run it as root", out)

    def test_dry_run_is_an_argument(self):
        # The old variable: sudo's env_reset would drop it and the real
        # kexec would follow, so it's refused outright.
        args = ("S7XMNF0Y787118", "/x/a.iso", "/x/keys", "a100")
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "CENTOS_NO_EXEC": "1"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("--dry-run, please", r.stderr)
        rc, out = self.run_script("--dry", *args)
        self.assertEqual(rc, 1)
        self.assertIn("--dry? usage:", out)

    def test_bad_command_lines(self):
        iso, keys = "/x/a.iso", "/x/keys"
        for want, args in (("usage:", ()), ("usage:", ("S7XMNF0Y787118", iso, keys)),
                           ("usage:", ("S7XMNF0Y787118", iso, keys, "a100", "extra")),
                           ("isn't a plain serial number", ("S7X MNF", iso, keys, "a100")),
                           ("isn't a plain serial number", ("S7X;rm", iso, keys, "a100")),
                           ("isn't a plain host name", ("S7XMNF0Y787118", iso, keys, "A100")),
                           ("isn't a plain host name", ("S7XMNF0Y787118", iso, keys, "think.pad")),
                           ("absolute paths", ("S7XMNF0Y787118", "a.iso", keys, "a100")),
                           ("absolute paths", ("S7XMNF0Y787118", iso, "keys", "a100"))):
            rc, out = self.run_script(*args)
            self.assertEqual(rc, 1, out)
            self.assertNotIn("run it as root", out)
            self.assertIn(want, out)


class Pins(unittest.TestCase):
    def test_iso(self):
        self.assertEqual((pinned("ISO_NAME"), pinned("ISO_BYTES"), pinned("ISO_SHA256")), ISO)
        self.assertEqual(pinned("ISO_VERSION"), "10")
        self.assertIn('== "CentOS Stream"', TEXT)
        self.assertIn(f"\nCENTOS_KEY_FPR={CENTOS_KEY_FPR}\n", QTEXT)

    def test_what_a_person_picks(self):
        self.assertEqual((pinned("TZONE"), pinned("LOCALE"), pinned("KEYMAP"), pinned("USERNAME")),
                         ("Europe/Paris", "en_US.UTF-8", "us", "tester"))
        self.assertEqual(pinned("ENVIRONMENT"), "graphical-server-environment")
        # Past the 50 GiB of free space Anaconda wants before it makes /home.
        self.assertGreaterEqual(int(pinned("MIN_DISK_GIB")), 60)

    def test_the_script_never_touches_the_disk(self):
        # Anaconda erases it; the script only reads it (lsblk, blockdev).
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("wipefs", "sfdisk", "sgdisk", "mkfs", "cryptsetup", "dd if=", "blkdiscard"):
            self.assertNotIn(word, code)
        self.assertIn('DISK_BYTES=$(blockdev --getsize64 "$DISK")', code)
        # The passphrase file: its shape checked, grepped for, never read
        # into a variable or a command line (but %pre's shlex.quote, which
        # writes it to the installer's RAM only).
        for line in TEXT.splitlines():
            if "disk-passphrase" in line and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'check_passphrase "\$KEYS/disk-passphrase"|grep -qaF -f "\$KEYS/disk-passphrase"|'
                                          r"key=\$drive'@KEYS@/disk-passphrase'|key=/run/install/isodir'@KEYS@/disk-passphrase'|"
                                          r"key=\$d'@KEYS@/disk-passphrase'|for f in authorized_keys", line), line)

    def test_kexec_is_x86_64s(self):
        self.assertIn("ctypes.c_long(320)", TEXT)
        self.assertIn("0x45584543", TEXT)
        self.assertIn('[[ $(uname -m) == x86_64 ]]', TEXT)


class Passphrase(Base):
    def check(self, data):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "p").write_bytes(data)
        return self.sh(f'check_passphrase "{d}/p"')

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 512, b"it's # a \"pass\""):
            self.assertEqual(self.check(p)[0], 0, p)

    def test_bad(self):
        for p, why in ((b"short", "8 to 512"), (b"x" * 513, "8 to 512"), (b"abcdefgh\n", "ends with a newline"),
                       (b"abc\ndefgh", "newline or CR"), ("abcdefgé".encode(), "printable ASCII"),
                       (b"abcd\x00efgh", "printable ASCII")):
            rc, _, err = self.check(p)
            self.assertEqual(rc, 1)
            self.assertIn(why, err)


class Pieces(Base):
    def test_cpu_v3(self):
        self.assertEqual(self.sh(f"cpu_v3 '{V3_FLAGS}'")[0], 0)
        for flag in ("avx2", "bmi2", "fma", "movbe", "abm"):
            rc, out, _ = self.sh(f"cpu_v3 '{re.sub(rf' {flag}( |$)', ' ', V3_FLAGS)}'")
            self.assertEqual((rc, out), (1, flag + "\n"), flag)
        # avx isn't avx2's prefix match: a v2 CPU with only avx fails at avx2.
        rc, out, _ = self.sh("cpu_v3 'avx bmi1 bmi2 f16c fma abm movbe xsave'")
        self.assertEqual((rc, out), (1, "avx2\n"))

    def test_ssh_key(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "a").write_text(f'# a comment\ncommand="x" {KEY} opt\n{KEY} m@chopin\nssh-rsa AAAAB3Nza other\n')
        self.assertEqual(self.out(f'ssh_key "{d}/a"'), KEY + "\n")
        (d / "b").write_text(f'command="x" {KEY}\n')
        rc, _, err = self.sh(f'ssh_key "{d}/b"')
        self.assertEqual(rc, 1)
        self.assertIn("no plain key line", err)

    def test_installer_cmdline(self):
        out = self.out(f"installer_cmdline {UUIDS['/']} /backshot1/centos/{ISO[0]} 0")
        # No inst.sshd by default: the installer's root has an empty password.
        self.assertEqual(out, f"inst.stage2=hd:UUID={UUIDS['/']}:/backshot1/centos/{ISO[0]} "
                              "inst.ks=file:/bko-centos.ks inst.text inst.nosave=input_ks quiet\n")
        self.assertEqual(self.out(f"installer_cmdline {UUIDS['/']} /backshot1/centos/{ISO[0]}"), out)
        self.assertEqual(self.out(f"installer_cmdline {UUIDS['/']} /backshot1/centos/{ISO[0]} 1"),
                         out.replace(" inst.text ", " inst.text inst.sshd "))
        # No inst.repo (blivet can't see partitions of a disk that is ISO
        # 9660 as a whole); no console= (Anaconda copies it to the new
        # system's command line).
        self.assertNotIn("inst.repo", out)
        self.assertNotIn("console=", out)

    def test_installer_cmdline_keeps_the_screen_on(self):
        base = f"installer_cmdline {UUIDS['/']} /backshot1/centos/{ISO[0]}"
        plain = self.out(f"{base} 0").rstrip("\n")
        self.assertEqual(self.out(f"{base} 0 ''"), plain + "\n")
        self.assertEqual(self.out(f"{base} 0 HDMI-A-1"), plain + " video=HDMI-A-1:1920x1080@60e consoleblank=0\n")
        self.assertEqual(self.out(f"{base} 0 HDMI-A-1,HDMI-A-2"),
                         plain + " video=HDMI-A-1:1920x1080@60e video=HDMI-A-2:1920x1080@60e consoleblank=0\n")

    def test_plain_path(self):
        for p in ("/backshot1/keys", "/a/" + ISO[0], "/x/install-20261211-070000"):
            self.assertEqual(self.sh(f"plain_path '{p}'")[0], 0, p)
        for p in ("backshot1", "/a b", "/a:b", "/a/../b", "/a'b"):
            self.assertEqual(self.sh(f"plain_path \"{p}\"")[0], 1, p)

    def test_udev_rule(self):
        out = self.out("udev_rule 4C530001230817113292")
        rules = [line for line in out.splitlines() if not line.startswith("#")]
        self.assertEqual(rules, ['SUBSYSTEM=="block", ENV{DEVTYPE}=="disk", ENV{ID_SERIAL_SHORT}=="4C530001230817113292", '
                                 'ENV{ID_FS_TYPE}=="iso9660", ENV{ID_FS_TYPE}=""'])
        # After 60-persistent-storage.rules (blkid's probe) by name.
        self.assertRegex(pinned("UDEV_RULE"), r"^etc/udev/rules\.d/6[1-9]-")


def sections(ks):
    """The kickstart's sections: (header, body) for each %pre/%post/%onerror/%packages."""
    return re.findall(r"^(%(?:pre|post|onerror|packages)[^\n]*)\n(.*?)^%end$", ks, re.M | re.S)


def post_sections(ks):
    return [(h, b) for h, b in sections(ks) if h.startswith("%post")]


class Kickstart(Base):
    def test_commands(self):
        ks = self.kickstart()
        self.assertNotRegex(ks, r"@[A-Z_]+@")
        main = re.sub(r"^%(pre|post|onerror|packages).*?^%end\n", "", ks, flags=re.M | re.S)
        lines = [line for line in main.splitlines() if line and not line.startswith("#")]
        self.assertEqual(lines, [
            "text",
            "xconfig --startxonboot",
            "lang en_US.UTF-8",
            "keyboard --vckeymap=us --xlayouts='us'",
            "timezone Europe/Paris --utc",
            "network --bootproto=dhcp --device=link --onboot=on --activate --hostname=a100",
            "rootpw --lock",
            'user --name=tester --gecos="tester" --groups=wheel --lock',
            "%include /tmp/bko-centos-storage.ks",
            "reboot",
        ])
        self.assertEqual([h for h, _ in sections(ks)], [
            "%packages", "%pre --interpreter=/bin/bash --erroronfail", "%post --nochroot --interpreter=/bin/bash --erroronfail",
            "%post --interpreter=/bin/bash --erroronfail", "%post --nochroot --interpreter=/bin/bash --erroronfail",
            "%post --nochroot --interpreter=/bin/bash", "%onerror --interpreter=/bin/bash"])
        pkgs = [line for line in dict(sections(ks))["%packages"].splitlines() if not line.startswith("#")]
        self.assertEqual(pkgs, ["@^graphical-server-environment", "openssh-server", "avahi"])
        # Nothing of the passphrase, nothing of a password.
        self.assertNotIn("--passphrase", main)
        self.assertNotIn("--password", ks)
        self.assertNotIn("sshpw", main)
        # --installer-sshd (the rehearsal): root's key for the installer's sshd.
        ks1 = self.kickstart(sshd=1)
        self.assertIn(f'\nsshpw --username=root --sshkey "{KEY}"\n', ks1)
        self.assertEqual(ks1.count("sshpw "), 1)
        self.assertNotRegex(ks1, r"@[A-Z_]+@")

    def test_keep_screen_on_adds_its_lines_only(self):
        plain = self.kickstart()
        for word in ("SCREEN", "bootloader", "video=", "consoleblank", "dconf"):
            self.assertNotIn(word, plain)
        ks = self.kickstart(screen="HDMI-A-1,HDMI-A-2")
        self.assertNotRegex(ks, "@[A-Z_]*@")
        self.assertEqual(ks.count('\nbootloader --append="video=HDMI-A-1:1920x1080@60e video=HDMI-A-2:1920x1080@60e '
                                  'consoleblank=0"\n'), 1)
        for head, body in sections(ks):
            r = subprocess.run([BASH, "-n"], input=body, capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""), head)
        # Without the two added pieces it's the plain kickstart.
        rest = re.sub(r"^bootloader .*\n", "", ks, flags=re.M)
        rest = re.sub(r"^# --keep-screen-on: .*?(?=^# What Anaconda made)", "", rest, flags=re.M | re.S)
        self.assertEqual(rest, plain)

    def screen_post(self, options, profile="user-db:user\nsystem-db:gdm\n"):
        """The option's %post part run on files in a directory."""
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        for p in ("bin", "etc/dconf/profile", "usr/share/dconf/profile", "boot/loader/entries"):
            (d / p).mkdir(parents=True)
        (d / "usr/share/dconf/profile/gdm").write_text(profile)
        (d / "etc/dconf/profile/user").write_text("user-db:user\nsystem-db:local\n")
        (d / "boot/loader/entries/abc-6.12.0-1.el10.x86_64.conf").write_text(f"title x\noptions {options}\n")
        (d / "boot/loader/entries/abc-0-rescue.conf").write_text("title r\noptions root=x\n")
        exe(d / "bin/rpm", "#!/bin/sh\necho 6.12.0-1.el10.x86_64\n")
        exe(d / "bin/restorecon", f'#!/bin/sh\necho "$@" >{d}/restorecon\n')
        exe(d / "bin/dconf", f'#!/bin/sh\n[ "$*" = update ] || exit 2\nfor b in gdm local; do cat {d}/etc/dconf/db/$b.d/* '
                             f">{d}/etc/dconf/db/$b; done\n")
        body = re.search(r"^# --keep-screen-on: .*?(?=^# What Anaconda made)", self.kickstart(screen="HDMI-A-1,HDMI-A-2"),
                         re.M | re.S).group(0)
        body = re.sub(r"(?<![\w.])/(etc/dconf|usr/share/dconf|boot/loader)", rf"{d}/\1", body)
        r = subprocess.run([BASH, "-c", 'set -euo pipefail\ndie() { echo "$*" >&2; exit 1; }\numask 022\n' + body],
                           capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{d}/bin:{os.environ['PATH']}"})
        return r, d

    def test_keep_screen_on_post(self):
        good = "root=x ro video=HDMI-A-1:1920x1080@60e consoleblank=0 video=HDMI-A-2:1920x1080@60e rhgb quiet"
        r, d = self.screen_post(good)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        for db in ("gdm", "local"):
            f = d / f"etc/dconf/db/{db}.d/90-backshot1-screen"
            self.assertEqual(stat.S_IMODE(f.stat().st_mode), 0o644)
            self.assertEqual([x for x in f.read_text().splitlines() if x and x[0] != "#"],
                             ["[org/gnome/desktop/session]", "idle-delay=uint32 0",
                              "[org/gnome/settings-daemon/plugins/power]", "sleep-inactive-ac-type='nothing'"])
        self.assertEqual((d / "restorecon").read_text(), f"-R {d}/etc/dconf\n")
        # Anaconda alone would carry the last video= over, and no consoleblank=.
        r, _ = self.screen_post("root=x ro video=HDMI-A-2:1920x1080@60e consoleblank=0")
        self.assertIn("hasn't video=HDMI-A-1:1920x1080@60e", r.stderr)
        r, _ = self.screen_post(good.replace("consoleblank=0 ", ""))
        self.assertIn("hasn't consoleblank=0", r.stderr)
        r, _ = self.screen_post(good, profile="user-db:user\n")
        self.assertIn("gdm database", r.stderr)

    def test_scripts_parse(self):
        for head, body in sections(self.kickstart()):
            if "--interpreter=/bin/bash" in head:
                r = subprocess.run([BASH, "-n"], input=body, capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, head + r.stderr)

    def test_backshot1_files_and_checks(self):
        posts = post_sections(self.kickstart(out="/backshot1/centos/install-20261211-070000"))
        files, checks, leak, logs = (b for _, b in posts)
        self.assertIn("keys=/run/install/isodir'/backshot1/keys'", files)
        for f in ("authorized_keys", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"):
            self.assertIn(f'"$keys/{f}"', files)
        for want in ("PermitRootLogin prohibit-password", "firewall-offline-cmd --add-service=mdns",
                     "systemctl enable sshd.service avahi-daemon.service", "/root/tester-password", "chpasswd",
                     "restorecon -R /root/.ssh /root/tester-password /etc/ssh", "SELINUX=enforcing",
                     "crypttab hasn't three lines", "for m in / /home swap", "for m in systemd crypt",
                     "grep -qx lvm", "/boot/loader/entries", "rd.luks.uuid=luks-", "/boot/efi/EFI/centos/shimx64.efi",
                     "/root/original-ks.cfg", "BKO-CENTOS-POST-OK"):
            self.assertIn(want, checks)
        for want in ('"$sys/etc" "$sys/root" "$sys/boot" "$sys/var/log" "$sys/tmp"', "rm -f /tmp/bko-centos-storage.ks",
                     "BKO-CENTOS-NOLEAK-OK"):
            self.assertIn(want, leak)
        self.assertIn("out=$d'/backshot1/centos/install-20261211-070000'", logs)
        self.assertIn("echo BKO-CENTOS-INSTALL-OK", logs)
        self.assertIn("BKO-CENTOS-NOLEAK-OK", logs)
        self.assertTrue(logs.rstrip().endswith('mount -o remount,ro "$d"'))

    def test_post_checks_on_anacondas_files(self):
        """The chroot %post's layout checks, on what Anaconda writes for
        Standard Partition with Encrypt my data (and on an LVM layout and a
        short crypttab, which they refuse)."""
        checks = post_sections(self.kickstart())[1][1]
        part = checks[checks.index("grep -qx 'SELINUX=enforcing'"):checks.index("kver=")]
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        exe(d / "bin/lsblk", "#!/bin/sh\nprintf 'disk\\npart\\npart\\npart\\ncrypt\\npart\\ncrypt\\npart\\ncrypt\\n'\n")
        exe(d / "bin/systemctl", '#!/bin/sh\n[ "$*" = get-default ] && echo "${TARGET:-graphical.target}"\n')
        tab = "".join(f"luks-{u} UUID={u} none discard\n" for u in UUIDS.values())
        fstab = (f"UUID=aaaa / xfs defaults,x-systemd.device-timeout=0 0 0\nUUID=bbbb /boot xfs defaults 0 0\n"
                 f"UUID=CCCC /boot/efi vfat umask=0077,shortname=winnt 0 2\nUUID=dddd /home xfs defaults 0 0\n"
                 f"UUID=eeee none swap defaults 0 0\n")

        def run(tab, fstab, selinux="SELINUX=enforcing\n", target="graphical.target"):
            for name, text in (("crypttab", tab), ("fstab", fstab), ("config", selinux)):
                (d / name).write_text(text)
            body = (part.replace("/etc/selinux/config", f"{d}/config").replace("/etc/crypttab", f"{d}/crypttab")
                    .replace("/etc/fstab", f"{d}/fstab"))
            r = subprocess.run([BASH, "-c", "set -euo pipefail\ndie() { echo \"$*\" >&2; exit 1; }\n" + body],
                               capture_output=True, text=True, timeout=30,
                               env={"PATH": f"{d}/bin:{os.environ['PATH']}", "TARGET": target})
            return r.returncode, r.stderr

        self.assertEqual(run(tab, fstab), (0, ""))
        self.assertIn("three lines", run("".join(tab.splitlines(True)[:2]), fstab)[1])
        self.assertIn("isn't luks-UUID", run(tab.replace(f"luks-{UUIDS['/']} UUID", "cr_root UUID"), fstab)[1])
        self.assertIn("fstab has no /home", run(tab, fstab.replace(" /home ", " /srv "))[1])
        self.assertIn("fstab has no swap", run(tab, fstab.replace(" swap ", " xfs "))[1])
        self.assertIn("LVM volume", run(tab, fstab.replace("UUID=aaaa", "/dev/mapper/cs-root"))[1])
        self.assertIn("SELinux isn't enforcing", run(tab, fstab, "SELINUX=permissive\n")[1])
        # Text mode without xconfig --startxonboot: multi-user.target.
        self.assertIn("isn't graphical.target", run(tab, fstab, target="multi-user.target")[1])

    @unittest.skipUnless(subprocess.run(["python3", "-c", "import pykickstart.version as v; v.RHEL10"],
                                        capture_output=True).returncode == 0, "no pykickstart with RHEL10")
    def test_pykickstart_reads_it(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        ks = self.kickstart().replace("%include /tmp/bko-centos-storage.ks", f"%include {d}/storage.ks")
        (d / "ks").write_text(ks)
        (d / "storage.ks").write_text("ignoredisk --only-use=nvme0n1\nzerombr\nclearpart --all --initlabel --disklabel=gpt "
                                      "--drives=nvme0n1\nautopart --type=plain --encrypted --luks-version=luks2 "
                                      "--passphrase='p a#ss'\n")
        r = subprocess.run(["python3", "-c", textwrap.dedent(f"""\
            from pykickstart.parser import KickstartParser
            from pykickstart.version import makeVersion, RHEL10
            h = makeVersion(RHEL10); KickstartParser(h).readKickstart("{d}/ks")
            print(h.autopart.type, h.autopart.encrypted, h.autopart.luks_version, h.autopart.passphrase,
                  h.rootpw.lock, h.packages.environment)
            """)], capture_output=True, text=True)
        # AUTOPART_TYPE_PLAIN is 0.
        self.assertEqual(r.stdout, "0 True luks2 p a#ss True graphical-server-environment\n", r.stderr)


class Pre(Base):
    """The kickstart's %pre in the installer, on fake disks: lsblk, findmnt
    and mountpoint answer as the installer's would."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="centos-pre-"))
        self.addCleanup(shutil.rmtree, t, True)
        self.bin = t / "bin"
        self.bin.mkdir()
        (t / "drive/backshot1/keys").mkdir(parents=True)
        exe(self.bin / "mountpoint", "#!/bin/sh\nexit 0\n")
        exe(self.bin / "findmnt", "#!/bin/sh\necho /dev/sdb4\n")
        # lsblk: by its arguments; the disks in $DISKS ("NAME SERIAL TRAN" each).
        exe(self.bin / "lsblk", textwrap.dedent("""\
            #!/bin/bash
            case "$*" in
            "-nslpo NAME,TYPE /dev/sdb4") printf '/dev/sdb4 part\\n/dev/sdb disk\\n' ;;
            # Without -l, lsblk -s draws its tree: the disk's name behind glyphs.
            "-nspo NAME,TYPE /dev/sdb4") printf '/dev/sdb4 part\\n└─/dev/sdb disk\\n' ;;
            "-dnrpo NAME,TYPE,SERIAL") while read -r n s t; do [ -n "$n" ] && echo "$n disk $s"; done <<<"$DISKS" ;;
            "-dno TRAN "*) while read -r n s t; do [ "$n" = "${3}" ] && echo " $t"; done <<<"$DISKS" ;;
            "-nro MOUNTPOINTS "*) [ "${3}" = "${MOUNTED:-}" ] && echo /mnt; true ;;
            "-bdno SIZE "*) echo " ${SIZE:-512110190592}" ;;
            "-dno SIZE,MODEL "*) echo "476.9G SAMSUNG MZVL2512HCJQ" ;;
            *) echo "lsblk: unexpected $*" >&2; exit 2 ;;
            esac
            """))

    def pre(self, passphrase="s3cret passphrase", disks="/dev/nvme0n1 S7XMNF0Y787118 nvme\n/dev/sdb 4C5300 usb", **env):
        (self.t / "drive/backshot1/keys/disk-passphrase").write_text(passphrase)
        body = dict(sections(self.kickstart()))["%pre --interpreter=/bin/bash --erroronfail"]
        self.assertIn("drive=/run/install/isodir\n", body)
        self.assertIn("out=/tmp/bko-centos-storage.ks\n", body)
        body = body.replace("drive=/run/install/isodir\n", f"drive={self.t}/drive\n").replace(
            "out=/tmp/bko-centos-storage.ks\n", f"out={self.t}/storage.ks\n")
        r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{self.bin}:{os.environ['PATH']}", "DISKS": disks, **env})
        return r.returncode, r.stdout + r.stderr

    def test_the_disk_by_serial(self):
        rc, out = self.pre("it's # a \"pass\\word\"")
        self.assertEqual(rc, 0, out)
        self.assertIn("the disk is /dev/nvme0n1 (S7XMNF0Y787118", out)
        self.assertNotIn("pass\\word", out)
        st = self.t / "storage.ks"
        self.assertEqual(stat.S_IMODE(st.stat().st_mode), 0o600)
        lines = st.read_text().splitlines()
        self.assertEqual(lines[:3], ["ignoredisk --only-use=nvme0n1", "zerombr",
                                     "clearpart --all --initlabel --disklabel=gpt --drives=nvme0n1"])
        # As pykickstart splits a line: shlex, comments on.
        self.assertEqual(shlex.split(lines[3], comments=True),
                         ["autopart", "--type=plain", "--encrypted", "--luks-version=luks2",
                          "--passphrase=it's # a \"pass\\word\""])
        self.assertEqual(len(lines), 4)

    def test_refusals(self):
        for disks, why in (("/dev/nvme0n1 OTHER nvme", "not exactly one disk has serial S7XMNF0Y787118"),
                           ("/dev/nvme0n1 S7XMNF0Y787118 nvme\n/dev/nvme1n1 S7XMNF0Y787118 nvme", "not exactly one disk"),
                           ("/dev/sdc S7XMNF0Y787118 usb", "is a USB disk"),
                           ("/dev/sdb S7XMNF0Y787118 sata", "holds the drive")):
            rc, out = self.pre(disks=disks)
            self.assertEqual(rc, 1, disks)
            self.assertIn(why, out)
            self.assertFalse((self.t / "storage.ks").exists())
        rc, out = self.pre(MOUNTED="/dev/nvme0n1")
        self.assertEqual(rc, 1)
        self.assertIn("is mounted", out)
        # Another disk took the serial's name since the script looked.
        rc, out = self.pre(SIZE="256060514304")
        self.assertEqual(rc, 1)
        self.assertIn(f"is 256060514304 bytes, not the {DISK_BYTES}", out)
        self.assertFalse((self.t / "storage.ks").exists())

    def test_no_key_on_the_drive(self):
        (self.t / "drive/backshot1/keys").rename(self.t / "drive/backshot1/k")
        ks = dict(sections(self.kickstart()))["%pre --interpreter=/bin/bash --erroronfail"].replace(
            "drive=/run/install/isodir\n", f"drive={self.t}/drive\n")
        r = subprocess.run([BASH, "-c", ks], capture_output=True, text=True, env={"PATH": f"{self.bin}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("disk-passphrase on the drive", r.stderr)


class Leak(Base):
    """The --erroronfail %post that fails the install if the passphrase is in
    a file of the new system."""

    def run_leak(self, plant=None):
        t = Path(tempfile.mkdtemp(prefix="centos-leak-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "drive/backshot1/keys").mkdir(parents=True)
        (t / "drive/backshot1/keys/disk-passphrase").write_text("s3cret passphrase")
        for d in ("etc", "root", "boot", "var/log/anaconda", "tmp"):
            (t / "sys" / d).mkdir(parents=True)
        (t / "sys/root/anaconda-ks.cfg").write_text("autopart --type=plain --encrypted --luks-version=luks2\n")
        if plant:
            (t / "sys" / plant).write_text("x --passphrase=s3cret passphrase\n")
        body = post_sections(self.kickstart())[2][1]
        body = (body.replace("/run/install/isodir", f"{t}/drive").replace("/tmp/bko-centos-storage.ks", f"{t}/storage.ks"))
        (t / "storage.ks").write_text("x")
        r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=30,
                           env={"PATH": os.environ["PATH"], "ANA_INSTALL_PATH": f"{t}/sys"})
        return r.returncode, r.stdout + r.stderr, (t / "storage.ks").exists()

    def test_clean(self):
        rc, out, include = self.run_leak()
        self.assertEqual(rc, 0, out)
        self.assertIn("BKO-CENTOS-NOLEAK-OK", out)
        self.assertFalse(include)

    def test_leaks(self):
        for plant in ("root/anaconda-ks.cfg", "etc/crypttab", "var/log/anaconda/storage.log", "boot/x", "tmp/ks-script-x.log"):
            rc, out, _ = self.run_leak(plant)
            self.assertEqual(rc, 1, plant)
            self.assertIn("the passphrase is in:", out)
            self.assertNotIn("s3cret", out)


class Logs(Base):
    """The last %post: the installer's logs to the drive, RESULT."""

    def run_logs(self, leak_in=None):
        t = Path(tempfile.mkdtemp(prefix="centos-logs-"))
        self.addCleanup(shutil.rmtree, t, True)
        out = t / "drive/backshot1/centos/install-20261211-070000"
        (t / "drive/backshot1/keys").mkdir(parents=True)
        (t / "drive/backshot1/keys/disk-passphrase").write_text("s3cret passphrase")
        (t / "tmp").mkdir()
        (t / "sys/tmp").mkdir(parents=True)
        (t / "bin").mkdir()
        for tool in ("mount", "lsblk", "sync"):
            exe(t / "bin" / tool, "#!/bin/sh\nexit 0\n")
        (t / "tmp/anaconda.log").write_text("INFO anaconda: fine\n")
        (t / "tmp/dbus.log").write_text("fine\n")
        (t / "tmp/syslog").write_text("fine\n")
        (t / "tmp/ks-script-a.log").write_text("BKO-CENTOS-NOLEAK-OK\n")
        (t / "sys/tmp/ks-script-b.log").write_text("BKO-CENTOS-POST-OK\n")
        if leak_in:
            (t / leak_in).write_text("autopart --passphrase=s3cret passphrase\n")
        body = [b for h, b in post_sections(self.kickstart()) if "--erroronfail" not in h][0]
        self.assertIn('for f in /tmp/*.log /tmp/syslog "$sys"/tmp/ks-script-*.log; do', body)
        body = body.replace("/run/install/isodir", f"{t}/drive").replace(" /tmp/", f" {t}/tmp/")
        r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=30,
                           env={"PATH": f"{t}/bin:{os.environ['PATH']}", "ANA_INSTALL_PATH": f"{t}/sys"})
        self.assertEqual(r.returncode, 0, r.stderr)
        return out

    def test_ok(self):
        out = self.run_logs()
        self.assertEqual((out / "RESULT").read_text(), "BKO-CENTOS-INSTALL-OK\n")
        self.assertFalse((out / "SKIPPED").exists())
        for f in ("anaconda.log", "dbus.log", "syslog", "ks-script-a.log", "ks-script-b.log"):
            self.assertTrue((out / f).exists(), f)

    def test_a_leaking_log_fails_it(self):
        # Anaconda copies that log to the new system's /var/log/anaconda
        # after %post: RESULT mustn't say OK.
        for leak_in in ("tmp/storage.log", "tmp/dbus.log", "tmp/syslog"):
            out = self.run_logs(leak_in)
            self.assertTrue((out / "RESULT").read_text().startswith("FAILED-LEAK"), leak_in)
            self.assertIn(leak_in.split("/")[-1] + ": the passphrase is in it", (out / "SKIPPED").read_text())
            self.assertFalse((out / leak_in.split("/")[-1]).exists())


class KexecHandOver(unittest.TestCase):
    """The order of the script's last steps: once the installer's kernel is
    loaded, every exit but the hand-over unloads it."""

    def at(self, s):
        self.assertEqual(TEXT.count(s), 1, s)
        return TEXT.index(s)

    def test_order(self):
        trap, sync, ro = self.at("trap undo EXIT\n"), self.at('step "flushing the drive"\nsync\n'), self.at('mount -o remount,ro "$DRIVE_MNT"')
        loaded, load = self.at("LOADED=1\nkexec load "), self.at('kexec load "$W/vmlinuz"')
        dry_unload, dry_exit = self.at("    kexec unload || die \"couldn't unload it again\""), self.at("    echo BKO-CENTOS-KEXEC-DRY\n")
        child, handed = self.at('kexec exec || kexec unload" </dev/null'), self.at("LOADED=0 RO=0\nexit 0\n")
        self.assertEqual([trap, sync, ro, loaded, load, dry_unload, dry_exit, child, handed],
                         sorted([trap, sync, ro, loaded, load, dry_unload, dry_exit, child, handed]))
        self.assertIn("trap 'exit 130' INT TERM HUP", TEXT)
        self.assertNotIn("trap - EXIT", TEXT)
        undo = function("undo")
        self.assertLess(undo.index("kexec unload"), undo.index("remount,rw"))


def newc(data):
    """The newc archives in DATA, in order: [(name, mode, bytes)...], each
    archive's TRAILER!!! dropped; zeros between archives skipped."""
    out, i = [], 0
    while i < len(data):
        if data[i] == 0:
            i += 1
            continue
        assert data[i:i + 6] == b"070701", f"no newc header at {i}"
        f = [int(data[i + 6 + 8 * k:i + 14 + 8 * k], 16) for k in range(13)]
        mode, size, nsize = f[1], f[6], f[11]
        name = data[i + 110:i + 110 + nsize - 1].decode()
        j = i + 110 + nsize
        j += -j % 4
        body = data[j:j + size]
        i = j + size + (-(j + size) % 4)
        if name != "TRAILER!!!":
            out.append((name, mode, body))
    return out


class InitrdAppend(Base):
    def test_appended_cpio(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        head = b"\x28\xb5\x2f\xfd" + b"z" * 1001
        (d / "initrd").write_bytes(head)
        (d / "ks").write_text("text\n")
        (d / "rule").write_text("SUBSYSTEM==\"block\"\n")
        self.out(f'initrd_append "{d}/initrd" "{d}/ks" bko-centos.ks "{d}/rule" etc/udev/rules.d/61-bko-centos-drive.rules')
        data = (d / "initrd").read_bytes()
        self.assertEqual(data[:len(head)], head)
        self.assertEqual(data[len(head):len(head) + 3], b"\0\0\0")
        start = len(head) + (-len(head) % 4)
        got = newc(data[start:])
        self.assertEqual([(n, oct(m)) for n, m, _ in got], [
            ("bko-centos.ks", "0o100600"), ("etc", "0o40755"), ("etc/udev", "0o40755"), ("etc/udev/rules.d", "0o40755"),
            ("etc/udev/rules.d/61-bko-centos-drive.rules", "0o100644")])
        self.assertEqual(got[0][2], b"text\n")
        self.assertEqual(got[4][2], b'SUBSYSTEM=="block"\n')
        self.assertEqual(data[start:start + 6], b"070701")
        self.assertEqual((len(data) - start) % 512, 0)


def qfunction(name):
    return function(name, QTEXT)


class Rehearsal(unittest.TestCase):
    @NEW_BASH
    def test_syntax(self):
        for f in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: centos-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn('-n 4:$((BIG_GIB * 2097152)):0 -t 4:8300 -c 4:bko-backups -G', QTEXT)
        self.assertIn("\nBIG=mybig512 BIG_SERIAL=BKOMYBIG512 BIG_GIB=16\n", QTEXT)
        self.assertIn('dd if="$W/sector0" of="$BIGRAW" bs=512 count=1 conv=notrunc', QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)
        self.assertIn('usb-storage,bus=usb.0,drive=big,serial=$BIG_SERIAL,bootindex=1', QTEXT)
        self.assertIn("org.fedoraproject.anaconda.log.0", QTEXT)
        self.assertIn("-no-reboot", QTEXT)
        self.assertIn("-enable-kvm -cpu host", QTEXT)
        self.assertRegex(QTEXT, r"\nSIZE=80G +# the target disk\n")

    def test_boots_in_order(self):
        order = [QTEXT.index(s) for s in ("vm rescue rescue", "$RUN --dry-run $SERIAL $ARGS", "$RUN $SERIAL $ARGS'\" >\"$W/bootstrap.log\"",
                                          "vm centos drive", "systemd-cryptsetup@home.service)\" = /run/systemd/generator.late/", '<<<"$RPM_SIG_SH"',
                                          'rpm_check "$W/rpm-signatures.txt"', "adopt centos", "vm centos-drive drive",
                                          "vm centos-nodrive\n")]
        self.assertEqual(order, sorted(order))
        self.assertIn('ausearch --input-logs -m AVC,USER_AVC,SELINUX_ERR -ts boot', QTEXT)
        self.assertIn("UNLOCK=drive", QTEXT)
        self.assertIn("UNLOCK=attended", QTEXT)
        # ssh to the slirp guest always under timeout.
        self.assertIn('timeout --foreground "${ON_TIMEOUT:-900}" ssh', QTEXT)
        for line in QTEXT.splitlines():
            if not line.lstrip().startswith("#") and re.search(r"(^|[;&|(]\s*)(ssh|scp) ", line.strip()):
                self.assertIn("timeout", line, line)

    def test_keep_screen_on_is_opt_in(self):
        line = re.search(r'^RUN=.*$', QTEXT, re.M).group(0)
        def run(v):
            return subprocess.run([BASH, "-c", f'set -u; P=/p; {line}; echo "$RUN"'], capture_output=True, text=True,
                                  env={**os.environ, "KEEP_SCREEN_ON": v}).stdout
        self.assertEqual(run(""), "cd / && bash /p/centos-bootstrap.sh --installer-sshd\n")
        self.assertEqual(run("HDMI-A-1"), "cd / && bash /p/centos-bootstrap.sh --installer-sshd --keep-screen-on HDMI-A-1\n")
        self.assertIn('        if [[ -n $KEEP_SCREEN_ON ]]; then\n            on root "bash -s -- ${screen_want[*]}"', QTEXT)
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        for env, want in (({"KEEP_SCREEN_ON": "HDMI-A-1'; x"}, "isn't CONNECTOR[,CONNECTOR]"),
                          ({"KEEP_SCREEN_ON": "Virtual-1"}, "isn't a connector's name"),
                          ({"KEEP_SCREEN_ON": "HDMI-A-1", "GUEST_OUT": str(d / "centos")}, "KEEP_SCREEN_ON isn't for GUEST_OUT"),
                          ({"KEEP_SCREEN_ON": "HDMI-A-1"}, "no /nonexistent.img")):
            r = subprocess.run([BASH, str(QEMU), "/nonexistent.img", "/nonexistent.iso", str(d / "w")], capture_output=True,
                               text=True, timeout=30, env={**os.environ, **env})
            self.assertEqual(r.returncode, 1, env)
            self.assertIn(want, r.stderr)
            self.assertEqual((d / "w").exists(), "/nonexistent" in want)

    def screen(self, cmdline, options, gdm="0", relabel="", gdb="/etc/dconf/db/gdm", greeter=True):
        """SCREEN_SH on fakes, then screen_check on what it printed."""
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        (d / "entries").mkdir()
        for x in (71, 72):
            (d / f"proc/{x}").mkdir(parents=True)
            (d / f"proc/{x}/maps").write_text(f"7f00-7f01 r--p 00000000 fd:00 45 {' ' * 10}{gdb}\n")
            (d / f"proc/{x}/environ").write_text(f"HOME=/home/gdm\0DCONF_PROFILE=gdm\0PATH={d}/bin:{os.environ['PATH']}\0A=b c\0")
        (d / "proc/cmdline").write_text(cmdline + "\n")
        (d / "entries/abc-6.12.0.conf").write_text(f"title x\noptions {options} \n")
        (d / "entries/abc-0-rescue.conf").write_text("options root=x\n")
        exe(d / "bin/uname", "#!/bin/sh\necho 6.12.0\n")
        exe(d / "bin/sleep", "#!/bin/sh\n")
        exe(d / "bin/ps", "#!/bin/sh\n" + ("echo '   71 gnome-shell'\necho '   72 gsd-power'\n" if greeter else ""))
        exe(d / "bin/runuser", '#!/bin/sh\nshift 3\nexec "$@"\n')
        # 300 and 'suspend' are the schemas' defaults; gdm's value needs its
        # profile, which dconf can't open past root's XDG_DATA_DIRS.
        exe(d / "bin/gsettings", '#!/bin/sh\n[ "$1" = get ] || exit 1\nv=0; [ -z "${XDG_DATA_DIRS:-}" ] || v=300; [ "$HOME" != /home/gdm ] || { v=300; '
                                 f'[ "${{DCONF_PROFILE:-}}" != gdm ] || v={gdm}; }}\n'
                                 "case $3 in idle-delay) echo \"uint32 $v\" ;; sleep-inactive-ac-type) "
                                 "[ $v = 0 ] && echo \"'nothing'\" || echo \"'suspend'\" ;; esac\n")
        exe(d / "bin/restorecon", f"#!/bin/sh\n[ \"$*\" = '-nRv /etc/dconf' ] && printf '%s' '{relabel}'\n")
        guest = re.search(r"^read -r -d '' SCREEN_SH <<'SH' \|\| true\n(.*?)^SH$", QTEXT, re.M | re.S).group(1)
        guest = guest.replace("/boot/loader/entries", f"{d}/entries").replace("/proc/", f"{d}/proc/")
        want = ["video=HDMI-A-1:1920x1080@60e", "consoleblank=0"]
        r = subprocess.run([BASH, "-s", "--", *want], input=guest, capture_output=True, text=True, timeout=30,
                           env={**os.environ, "PATH": f"{d}/bin:{os.environ['PATH']}",
                                "XDG_DATA_DIRS": "/root/.local/share/flatpak/exports/share:/usr/share"})
        (d / "out").write_text(r.stdout + r.stderr)
        r = subprocess.run([BASH, "-c", "set -euo pipefail\nfails=()\n" + qfunction("check") + qfunction("screen_check")
                            + 'screen_check "$@"; echo "${#fails[@]} failed"', "x", str(d / "out"), *want],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout)
        return [x for x in r.stdout.splitlines() if x.startswith("  FAIL")], r.stdout

    @NEW_BASH
    def test_keep_screen_on_checks(self):
        good = "root=x ro consoleblank=0 video=HDMI-A-1:1920x1080@60e rhgb quiet"
        fails, out = self.screen("BOOT_IMAGE=y " + good, good)
        self.assertEqual(fails, [], out)
        self.assertEqual(out.count("  ok    "), 10)
        twice = good + " video=HDMI-A-1:1920x1080@60e"
        for args, want in (((good, twice), 2), ((twice, good), 2), ((good.replace("consoleblank=0 ", ""), good), 2),
                           ((good + " video=HDMI-A-2:1920x1080@60e", good), 1), ((good, good, "300"), 2),
                           ((good, good, "0", "Would relabel /etc/dconf/db/gdm"), 1),
                           ((good, good, "0", "", "/etc/dconf/db/local"), 2),
                           ((good, good, "0", "", "/etc/dconf/db/gdm", False), 4)):
            fails, out = self.screen(*args)
            self.assertEqual(len(fails), want, out)

    def test_bs1_stage_line(self):
        # The scripts the rehearsal stages are those `backshot1 stage` copies.
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M)
        self.assertTrue(ours)
        self.assertEqual(ours.group(1).split(), m.group(1).split(","))
        for x in ours.group(1).split():
            self.assertTrue((BS1 / f"bs1-{x}").is_file(), x)
        self.assertIn('"$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"', QTEXT)

    def test_no_farm_shortcuts(self):
        # Signal only the PIDs it started; no pkill, killall or pgrep.
        for word in ("pkill", "killall", "pgrep"):
            self.assertNotIn(word, QTEXT)

    def run_fn(self, fn, body, *args):
        r = subprocess.run([BASH, "-c", "set -euo pipefail\nBIG=mybig512\nPP=/dev/nvme0n1p\nKEYSPEC=/backshot1/keys/disk-passphrase:LABEL=mybig512\n"
                            + qfunction(fn) + body, "x", *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout

    def test_want_record_and_rec_sorted(self):
        ru, hu, su = UUIDS["/"], UUIDS["/home"], UUIDS["swap"]
        rc, want = self.run_fn("want_record", 'want_record "$@"', ru, hu, su)
        self.assertEqual(rc, 0)
        # /home's volume is home, gpt-auto's name (bs1-luks lk_ga_volume).
        vols = " ".join(sorted([f"luks-{ru}:{ru}:S", f"home:{hu}:S", f"luks-{su}:{su}:S"]))
        self.assertEqual(want, f"family=S generator=dracut volumes={vols} label=mybig512 "
                               f"path=/backshot1/keys/disk-passphrase fstype=xfs renamed=home:{hu}:luks-{hu}\n")
        line = (f"family=S generator=dracut volumes=luks-{su}:{su}:S luks-{ru}:{ru}:S home:{hu}:S label=mybig512 "
                f"path=/backshot1/keys/disk-passphrase fstype=xfs renamed=home:{hu}:luks-{hu}")
        rc, got = self.run_fn("rec_sorted", 'rec_sorted "$1"', line)
        self.assertEqual((rc, got), (0, want))

    def test_vols_plain(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        good = "".join(f"{m} luks-{u} {u} /dev/nvme0n1p{i} {fs} 2\n"
                       for i, (m, u, fs) in enumerate((("/", UUIDS["/"], "xfs"), ("/home", UUIDS["/home"], "xfs"),
                                                      ("swap", UUIDS["swap"], "swap")), start=3))

        def ok(text):
            (d / "v").write_text(text)
            return self.run_fn("vols_plain", 'vols_plain "$1"', str(d / "v"))[0] == 0

        self.assertTrue(ok(good))
        self.assertFalse(ok(good.replace(" xfs 2\n", " ext4 2\n", 1)))
        self.assertFalse(ok(good.replace("swap 2\n", "swap 1\n")))
        self.assertFalse(ok(good.replace("/dev/nvme0n1p4", "/dev/nvme0n1p3")))
        self.assertFalse(ok(good.replace(f"luks-{UUIDS['/home']}", "cs-home")))
        self.assertFalse(ok("".join(good.splitlines(True)[:2])))
        # Rehearsal 2: /home open as gpt-auto's "home" (it won the race with
        # crypttab's unit).  Only /home may be.
        self.assertTrue(ok(good.replace(f"/home luks-{UUIDS['/home']} ", f"/home home ")))
        self.assertFalse(ok(good.replace(f"/ luks-{UUIDS['/']} ", "/ root ")))
        self.assertFalse(ok(good.replace(f"swap luks-{UUIDS['swap']} ", "swap swap ")))

    def test_crypttab_lines(self):
        # What rehearsal 2's installed system had (its UUIDs swapped for the
        # tests'): Anaconda's discard on each line; on the root's, also
        # Anaconda's x-initrd.attach and the kdump addon's link-volume-key.
        ru, hu, su = UUIDS["/"], UUIDS["/home"], UUIDS["swap"]
        tab = (f"luks-{ru} UUID={ru} none discard,x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-{ru}\n"
               f"luks-{hu} UUID={hu} none discard\nluks-{su} UUID={su} none discard\n")
        self.assertEqual(EL10_TAB, tab)
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        fns = qfunction("tab_opts") + qfunction("tab_installed")

        def installed(text):
            (d / "t").write_text(text)
            r = subprocess.run([BASH, "-c", fns + 'tab_installed "$@"', "x", str(d / "t"), ru, hu, su], timeout=30)
            return r.returncode == 0

        self.assertTrue(installed(tab))
        self.assertTrue(installed("# comment\n\n" + "".join(reversed(tab.splitlines(True)))))
        self.assertFalse(installed(ANACONDA_TAB), "kdump's and x-initrd.attach's options are expected on the root's line")
        self.assertFalse(installed(tab.replace(f"vk-{ru}", f"vk-{hu}")))
        self.assertFalse(installed(tab.replace(f"luks-{hu} UUID={hu} none discard", f"luks-{hu} UUID={hu} none discard,x-initrd.attach")))
        self.assertFalse(installed(tab + f"home UUID={hu} none discard\n"))
        self.assertFalse(installed("".join(tab.splitlines(True)[:2])))
        self.assertFalse(installed(tab.replace(" none ", "\tnone ", 1)))
        # After bs1-adopt: each line the drive's key, its options kept;
        # /home's named home.
        r = subprocess.run([BASH, "-c", f"KEYSPEC={KEYSPEC}\n" + fns + qfunction("want_crypttab_line")
                            + 'for u in "$@"; do want_crypttab_line "$u" "$1" $([[ $u == "$2" ]] && echo home); echo; done',
                            "x", ru, hu, su], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, EL10_ADOPTED_HOME)

    def test_nic_at_one_slot(self):
        # The first rehearsal's boot 2: Anaconda's connection names the
        # installer's enp0s6, the NIC came up as enp0s5 (no virtio-serial
        # port), NetworkManager-config-server's no-auto-default=* left it
        # without an address.  One fixed slot for the NIC in every boot.
        self.assertRegex(QTEXT, r"\nNIC_SLOT=0x[0-9a-f]+\n")
        nets = re.findall(r"-device \"?virtio-net-pci[^ )\n]*", QTEXT)
        self.assertEqual(nets, ['-device "virtio-net-pci,netdev=n,addr=$NIC_SLOT"'])
        slot = int(re.search(r"\nNIC_SLOT=(0x[0-9a-f]+)\n", QTEXT).group(1), 16)
        # Clear of q35's own devices (00.0 host bridge, 01.0 VGA, 1f.x ICH9)
        # and of the slots QEMU hands out in order (2 to 6 here).
        self.assertTrue(8 <= slot < 0x1f, hex(slot))
        # HoltTest's guest (GUEST_OUT) has vm-run's NIC in every boot
        # instead, so that the installer's name for it is ht1.sh's too.
        self.assertIn('local nic=(-netdev "user,id=n,hostfwd=tcp:127.0.0.1:$PORT-:22" -device "virtio-net-pci,netdev=n,addr=$NIC_SLOT")', QTEXT)

    def run_wait_ssh(self, script, *args):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        body = (f"W={shlex.quote(str(d))}\nsleep() {{ :; }}\n{script}\n" + qfunction("wait_ssh")
                + 'command sleep 60 & qemu_pid=$!\nrc=0; wait_ssh root "$@" || rc=$?\nkill $qemu_pid; echo "rc=$rc"\n')
        r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + body, "x", *args], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout, d

    def test_wait_ssh_logs_the_probes_errors(self):
        # Two refusals, then an answer: each refusal's last stderr line
        # logged.  (The probe runs in a command substitution: its count in a
        # file.)
        on = ('on() { echo x >>"$W/n"; [[ $(wc -l <"$W/n") -gt 2 ]] && return 0; '
              'echo "debug noise" >&2; echo "kex_exchange_identification: read: Connection reset by peer" >&2; return 255; }')
        out, d = self.run_wait_ssh(on, "600", "centos")
        self.assertEqual(out, "rc=0\n")
        (d / "n").unlink()
        log = (d / "ssh-probe-centos.log").read_text().splitlines()
        self.assertEqual(len(log), 2, log)
        for line in log:
            self.assertRegex(line, r"^\d+ s: kex_exchange_identification: read: Connection reset by peer$")
        # No answer within the time: rc 1, the log kept.
        out, d = self.run_wait_ssh('on() { echo "ssh: connect to host 127.0.0.1 port 2994: Connection refused" >&2; return 255; }',
                                   "2", "centos")
        self.assertEqual(out, "rc=1\n")
        self.assertIn("Connection refused", (d / "ssh-probe-centos.log").read_text())
        # Without NAME (the rescue), no log.
        out, d = self.run_wait_ssh("on() { return 0; }", "10")
        self.assertEqual((out, list(d.iterdir())), ("rc=0\n", []))

    def test_hmp_through_qmp(self):
        d = shtools.sock_dir(self)     # (TMPDIR's is too long a socket path on a Mac)
        sock = d / "qmp-centos.sock"
        server = textwrap.dedent("""\
            import json, socket, sys
            s = socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(1)
            print("up", flush=True)
            c, _ = s.accept(); f = c.makefile("rw")
            f.write(json.dumps({"QMP": {}}) + "\\n"); f.flush()
            for line in f:
                r = json.loads(line)
                if r["execute"] == "human-monitor-command":
                    f.write(json.dumps({"return": "Hub -1 (n):\\n  TCP[HOST_FORWARD] " + r["arguments"]["command-line"] + "\\n"}) + "\\n")
                else:
                    f.write(json.dumps({"event": "X"}) + "\\n" + json.dumps({"return": {}}) + "\\n")
                f.flush()
            """)
        p = subprocess.Popen(["python3", "-c", server, str(sock)], stdout=subprocess.PIPE, text=True)
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        self.addCleanup(p.stdout.close)
        self.assertEqual(p.stdout.readline(), "up\n")
        r = subprocess.run([BASH, "-c", f"W={shlex.quote(str(d))}\n" + qfunction("hmp") + 'hmp centos "info usernet"'],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout), (0, "Hub -1 (n):\n  TCP[HOST_FORWARD] info usernet\n"), r.stderr)
        # No QEMU there: nothing, and no failure.
        r = subprocess.run([BASH, "-c", f"W={shlex.quote(str(d / 'none'))}\n" + qfunction("hmp") + 'hmp centos "info usernet"'],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout), (0, ""))

    def test_a_silent_boot_leaves_its_cause(self):
        # Each installed-system boot names itself to wait_ssh, and on no
        # answer leaves a last screendump and the slirp table.
        for n in ("centos", "centos-drive", "centos-nodrive"):
            self.assertRegex(QTEXT, rf"if wait_ssh root \d+ {n}; then")
            self.assertIn(f"        no_ssh {n}\n", QTEXT)
        self.assertIn('wait_ssh backotter 400 ||', QTEXT)
        body = qfunction("no_ssh")
        for x in ("typer_stop", "shots_stop", 'shot "$1" timeout', 'hmp "$1" "info usernet" >"$W/usernet-$1.txt"'):
            self.assertIn(x, body)


    def no_failed_unit(self, failed, vendor="", mce="", crypt="", args=()):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        f = d / "failed.txt"
        f.write_text(failed)
        stub = ('on() { case $2 in *cpuinfo*) printf "%s\\n" "$VENDOR" ;; *"-u mcelog.service"*) printf "%s\\n" "$MCE" ;; '
                '*"-u \'systemd-cryptsetup@"*) printf "%s\\n" "$CRYPT" ;; *) return 1 ;; esac; }\n'
                'check() { if "${@:2}"; then echo "ok $1"; else echo "FAIL $1"; fi; }\n')
        r = subprocess.run([BASH, "-c", stub + qfunction("no_failed_unit") + 'no_failed_unit "$@"', "x", str(f), *args],
                           capture_output=True, text=True, timeout=30,
                           env={**os.environ, "VENDOR": vendor, "MCE": mce, "CRYPT": crypt})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(f.read_text(), failed)
        return r.stdout.strip()

    def test_only_stock_failures_excused_on_their_evidence(self):
        # Rehearsal 2's two failed units, as systemctl --failed --plain
        # printed them on copland (Ryzen 7 255, family 25, -cpu host).
        hu = UUIDS["/home"]
        crypt_unit = "systemd-cryptsetup@luks" + "".join("\\x2d" + x for x in hu.split("-")) + ".service"
        mce = "mcelog.service                       loaded failed failed Machine Check Exception Logging Daemon\n"
        crypt = f"{crypt_unit} loaded failed failed Cryptography Setup for luks-{hu}\n"
        other = "foo.service loaded failed failed Foo\n"
        refuses = ("mcelog: ERROR: AMD Processor family 25: mcelog does not support this processor.  "
                   "Please use the edac_mce_amd module instead.\nCPU is unsupported")
        in_use = (f"Set cipher aes, mode xts-plain64, key size 512 bits for device /dev/disk/by-uuid/{hu}.\n"
                  f"Cannot use device /dev/disk/by-uuid/{hu} which is in use (already mapped or mounted).\n"
                  "Failed to activate with specified passphrase: Device or resource busy")
        race = (hu, "home")
        for failed, vendor, mj, cj, args, want, left in (
                (mce + crypt, "AuthenticAMD", refuses, in_use, race, "ok", ()),
                (mce, "AuthenticAMD", refuses, "", (), "ok", ()),
                ("", "GenuineIntel", "", "", (), "ok", ()),
                (mce, "GenuineIntel", refuses, "", (), "FAIL", ("mcelog.service",)),
                (mce, "AuthenticAMD", "exited, status=1", "", (), "FAIL", ("mcelog.service",)),
                (mce, "", refuses, "", (), "FAIL", ("mcelog.service",)),
                # The race excused only before bs1-adopt (UUID and name given),
                # only for the unit that lost (/home open as the other name),
                # and only when its journal says the device was in use.
                (crypt, "AuthenticAMD", refuses, in_use, (), "FAIL", (crypt_unit,)),
                (crypt, "AuthenticAMD", refuses, in_use, (hu, f"luks-{hu}"), "FAIL", (crypt_unit,)),
                (crypt, "AuthenticAMD", refuses, "Failed to activate: timed out", race, "FAIL", (crypt_unit,)),
                ("systemd-cryptsetup@home.service loaded failed failed Cryptography Setup for home\n", "", "", in_use,
                 (hu, f"luks-{hu}"), "ok", ()),
                (mce + crypt + other, "AuthenticAMD", refuses, in_use, race, "FAIL", ("foo.service",))):
            got = self.no_failed_unit(failed, vendor, mj, cj, args)
            case = (failed[:30], vendor, mj[:20], cj[:20], args)
            self.assertTrue(got.startswith(want + " no unit failed:"), (case, got))
            listed = got.split("no unit failed:", 1)[1].split(" (", 1)[0].split()
            self.assertEqual(tuple(u for u in listed if u.endswith(".service")), left, (case, got))

    def test_gpt_auto_and_the_rename(self):
        # Stock EL10's /home is opened twice before bs1-adopt (rehearsal 2):
        # boot 2 records which name won and checks gpt-auto's unit is in
        # effect; the user chose option A (2026-12-12): bs1-adopt names
        # crypttab's line home, and the drive boot checks crypttab's unit
        # opened it, with its key device.  The race is excused in boot 2
        # only.
        self.assertIn("systemctl show -P FragmentPath systemd-cryptsetup@home.service)\" = "
                      "/run/systemd/generator.late/systemd-cryptsetup@home.service", QTEXT)
        self.assertIn('tee "$W/home-race.txt"', QTEXT)
        self.assertIn("        if ((${#fails[@]} == 0)); then adopt centos; fi\n", QTEXT)
        self.assertIn('no_failed_unit "$W/failed.txt" "$hu" "$hmap"\n', QTEXT)
        self.assertEqual(QTEXT.count('    no_failed_unit "$W/$n-failed.txt"\n'), 1)
        self.assertNotIn('check "no unit failed', QTEXT.replace(qfunction("no_failed_unit"), ""))
        adopt = qfunction("adopt")
        self.assertIn('want_crypttab_line "$hu" "$ru" home', adopt)
        self.assertIn("is named home, systemd-gpt-auto-generator's name for it (it was luks-$hu)", adopt)
        self.assertIn("unchanged; the initramfs isn't remade", adopt)
        self.assertIn("test \"$(systemctl show -P FragmentPath systemd-cryptsetup@home.service)\" = "
                      "/run/systemd/generator/systemd-cryptsetup@home.service", QTEXT)
        self.assertIn("keydev-home", QTEXT)
        for word in ("drive", "typed"):
            self.assertIn(f"grep -qx '  home {word}'", QTEXT)
            self.assertNotIn(f"grep -qx '  luks-$hu {word}'", QTEXT)
        self.assertIn("/home is on /dev/mapper/home", qfunction("booted"))
        # --luks-off last, in the no-drive boot (no boot follows it): crypttab
        # back as installed, /home's line luks-<UUID> again.
        off = QTEXT.index("bash /run/bs1-check/bs1-adopt --luks-off")
        self.assertLess(QTEXT.index("vm centos-nodrive\n"), off)
        self.assertLess(off, QTEXT.index("check \"no /etc/backshot1, no BackShot1 dracut module after --luks-off\""))
        self.assertIn("test ! -e /usr/lib/dracut/modules.d/98backshot1-keydev", QTEXT)
        self.assertIn("cmp -s '$W/crypttab.installed' '$W/crypttab.luks-off'", QTEXT)
        self.assertIn('"$HERE/backshot1/bs1-luks" "$W/bs1.conf" root@127.0.0.1:/run/bs1-check/', QTEXT)

    def test_keydev_dir_made_in_the_initramfs(self):
        # Rehearsal 3: under SELinux the booted system's
        # systemd-cryptsetup-generator can't make /home's key drive
        # directory, so crypttab's home line got no unit and the drive boot
        # hung.  adopt checks bs1-adopt says the initramfs makes it, and the
        # remade initramfs's tmpfiles.d makes it (for /home alone); the
        # second adopt's sums cover BackShot1's dracut module.
        adopt = qfunction("adopt")
        self.assertIn('grep -qF "SELinux: the initramfs makes /run/systemd/cryptsetup/keydev-home," "$W/adopt.log"', adopt)
        self.assertIn("lsinitrd -f usr/lib/tmpfiles.d/backshot1-keydev.conf /boot/initramfs-$(uname -r).img", adopt)
        self.assertIn("grep -qxF 'd /run/systemd/cryptsetup/keydev-home 0700 root root -' '$W/initramfs-keydev.txt'", adopt)
        self.assertIn("/usr/lib/dracut/modules.d/98backshot1-keydev/* 2>&1'", QTEXT)
        # ... and that the image runs it (review of 212c3f21).
        self.assertIn("lsinitrd /boot/initramfs-$(uname -r).img' 2>&1 | grep -E 'systemd-tmpfiles' >\"$W/initramfs-tmpfiles.txt\"", adopt)
        self.assertIn("sysinit\\.target\\.wants/systemd-tmpfiles-setup\\.service( -> |\\$)", adopt)
        self.assertIn("grep -Eq '(^|/)bin/systemd-tmpfiles\\$'", adopt)
        self.assertIn("LK_KD_TMPFILES=usr/lib/tmpfiles.d/backshot1-keydev.conf\n", (BS1 / "bs1-luks").read_text())
        self.assertIn("LK_KD_MOD=98backshot1-keydev\n", (BS1 / "bs1-luks").read_text())

    def test_no_ssh_shows_plymouth_details(self):
        # A boot that never answers leaves Plymouth's details view (Esc,
        # typed only after the timeout) as screen-NAME-details.png.
        f = qfunction("no_ssh")
        self.assertLess(f.index('shot "$1" timeout'), f.index('hmp "$1" "sendkey esc"'))
        self.assertLess(f.index('hmp "$1" "sendkey esc"'), f.index('shot "$1" details'))

    def rpm_sig(self, keys, rpms, listed=None):
        """RPM_SIG_SH run with stub gpg, mount, umount and rpmkeys: KEYS
        {file name: (pub count, fingerprint)}, RPMS {path under the ISO:
        signed by the CentOS key?}, LISTED what rpmkeys --list says the
        keyring holds (default: the imported key's own line)."""
        m = re.search(r"^read -r -d '' RPM_SIG_SH <<'SH' \|\| true\n(.*?\n)SH\n", QTEXT, re.M | re.S)
        self.assertIsNotNone(m)
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        kd, iso, bin_ = d / "rpm-gpg", d / "iso", d / "bin"
        for x in (kd, iso, bin_):
            x.mkdir()
        for name, (pubs, fpr) in keys.items():
            (kd / name).write_text("key\n")
            (kd / (name + ".colons")).write_text(
                "".join(f"pub:-:4096:1:{fpr[-16:]}:1557945113:::-:::scESC::::::23::0:\nfpr:::::::::{fpr}:\n" for _ in range(pubs)))
        for path, good in rpms.items():
            (iso / path).parent.mkdir(parents=True, exist_ok=True)
            (iso / path).write_text("GOOD\n" if good else "BAD\n")
        exe(bin_ / "gpg", '#!/bin/sh\nfor f; do :; done\ncat "$f.colons" 2>/dev/null\n')
        exe(bin_ / "mount", '#!/bin/sh\nrmdir "$4" && ln -s "$3" "$4"\n')
        exe(bin_ / "umount", '#!/bin/sh\n[ -L "$1" ] && rm "$1" && mkdir "$1"\n')
        listed = "8483c65d-5ccc5b19: CentOS (CentOS Official Signing Key) <security@centos.org> public key" if listed is None else listed
        exe(bin_ / "rpmkeys", textwrap.dedent(f"""\
            #!/bin/bash
            [ "$1" = --root ] || exit 9
            r=$2; shift 2
            case $1 in
            --import) echo "$2" >>"$r/imported" ;;
            --list) [ -s "$r/imported" ] && printf '%s\\n' {shlex.quote(listed)} ;;
            --checksig)
                shift; rc=0
                for f; do
                    if [ -s "$r/imported" ] && grep -q GOOD "$f"; then echo "$f: digests signatures OK"
                    else echo "$f: digests SIGNATURES NOT OK"; rc=1; fi
                done
                exit $rc ;;
            *) exit 9 ;;
            esac
            """))
        script = m.group(1).replace("/etc/pki/rpm-gpg/", f"{kd}/")
        r = subprocess.run([BASH, "-c", script, "x", str(iso), CENTOS_KEY_FPR], capture_output=True, text=True,
                           timeout=60, env={**os.environ, "PATH": f"{bin_}:{os.environ['PATH']}"})
        # The ISO "unmounted" and its mount point gone, the ISO itself kept.
        self.assertTrue(iso.is_dir())
        self.assertEqual(sorted(x.name for x in Path(tempfile.gettempdir()).glob("tmp.*") if x.is_symlink()
                                and os.readlink(x) == str(iso)), [])
        return r.returncode, r.stdout + r.stderr

    def test_rpm_signatures_script(self):
        m = re.search(r"^read -r -d '' RPM_SIG_SH <<'SH' \|\| true\n(.*?\n)SH\n", QTEXT, re.M | re.S)
        code = [ln for ln in m.group(1).splitlines() if not ln.lstrip().startswith("#")]
        # Rehearsal 2: /usr/bin/rpmdb runs as rpmdb_t, which may not write
        # mktemp's directory under SELinux.  rpmkeys makes the database.
        self.assertEqual([ln for ln in code if re.search(r"\brpmdb\b", ln)], [])
        good = {"BaseOS/Packages/bash-5.2.26-7.el10.x86_64.rpm": True, "BaseOS/Packages/acl-2.4.0-2.el10.x86_64.rpm": True,
                "AppStream/Packages/gdm-47.0-10.el10.x86_64.rpm": True}
        ours = {"RPM-GPG-KEY-centosofficial-PQC": (1, "0" * 40), "RPM-GPG-KEY-centosofficial-SHA256": (1, CENTOS_KEY_FPR)}
        rc, out = self.rpm_sig(ours, good)
        self.assertEqual(rc, 0, out)
        self.assertIn("key: ", out)
        self.assertIn("RPM-GPG-KEY-centosofficial-SHA256\nrpms=3 ok=3\n", out)
        rc, out = self.rpm_sig(ours, {**good, "AppStream/Packages/evil-1-1.el10.x86_64.rpm": False})
        self.assertEqual(rc, 0, out)
        self.assertIn("rpms=4 ok=3\n", out)
        self.assertRegex(out, r"not OK: \S*/AppStream/Packages/evil-1-1.el10.x86_64.rpm\n")
        # No file with the one key: no count at all.
        for keys in ({"RPM-GPG-KEY-centosofficial-PQC": (1, "0" * 40)},
                     {"RPM-GPG-KEY-centosofficial": (2, CENTOS_KEY_FPR)}, {}):
            rc, out = self.rpm_sig(keys, good)
            self.assertNotEqual(rc, 0, out)
            self.assertNotIn("rpms=", out)
        # A keyring with anything but that key: no count.
        for listed in ("", "deadbeef-5ccc5b19: Someone else", "8483c65d-5ccc5b19: CentOS\ndeadbeef-1: Someone else"):
            rc, out = self.rpm_sig(ours, good, listed)
            self.assertNotEqual(rc, 0, out)
            self.assertNotIn("rpms=", out)
            self.assertIn("not 8483c65d alone", out)

    def test_rpm_check_counts_or_harness(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        self.assertRegex(QTEXT, r"\nISO_RPMS=5703\n")
        stub = ('ISO_RPMS=5703; fails=()\ncheck() { if "${@:2}"; then echo "ok $1"; else echo "FAIL $1"; fi; }\n'
                'harness() { echo "HARNESS $1"; }\n')
        for text, want in (("key: k\nrpms=5703 ok=5703\n", "ok every RPM on the ISO (5703"),
                           ("key: k\nrpms=5703 ok=5702\nnot OK: x.rpm\n", "FAIL every RPM on the ISO (5703"),
                           # Rehearsal 2's output: the script died before counting.
                           ("key: /etc/pki/rpm-gpg/RPM-GPG-KEY-centosofficial-SHA256\nerror: can't create transaction lock on "
                            "/tmp/tmp.IHVOQBW6Oy/usr/lib/sysimage/rpm/.rpm.lock (Permission denied)\n",
                            "HARNESS the RPM check counted no RPMs on the ISO, not its 5703 (error: can't create transaction lock"),
                           ("rpms=0 ok=0\n", "HARNESS the RPM check counted 0 RPMs"),
                           ("rpms=12 ok=12\n", "HARNESS the RPM check counted 12 RPMs"),
                           ("", "HARNESS the RPM check counted no RPMs")):
            (d / "rpm-signatures.txt").write_text(text)
            r = subprocess.run([BASH, "-c", stub + qfunction("rpm_check") + 'rpm_check "$1"', "x", str(d / "rpm-signatures.txt")],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertTrue(r.stdout.startswith(want), (text, r.stdout))
            self.assertEqual(r.stdout.count("\n"), 1, r.stdout)


def modern_bash():
    for b in ("bash", "/usr/local/bin/bash", "/opt/homebrew/bin/bash"):
        try:
            out = subprocess.run([b, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if out.returncode == 0 and out.stdout.strip().isdigit() and int(out.stdout.strip()) >= 4:
            return b
    return None


BASH4 = modern_bash()
KEYSPEC = "/backshot1/keys/disk-passphrase:LABEL=mybig512"
# Anaconda's CryptTab.crypttab: "%s UUID=%s %s %s\n" % (name, uuid, keyfile
# or "none", options), one line for each of the three volumes.
ANACONDA_TAB = "".join(f"luks-{u} UUID={u} none discard\n" for u in UUIDS.values())
# What the installed system's crypttab is (rehearsal 2): the root's line also
# has Anaconda's x-initrd.attach and the kdump addon's link-volume-key
# (`kdumpctl setup-crypttab`, before %post); and bs1-adopt's edit of it.
KDUMP_OPTS = "x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-"
EL10_TAB = "".join(f"luks-{u} UUID={u} none discard" + (f",{KDUMP_OPTS}{u}" if m == "/" else "") + "\n"
                   for m, u in UUIDS.items())
EL10_ADOPTED = "".join(f"luks-{u}\tUUID={u}\t/backshot1/keys/disk-passphrase:LABEL=mybig512\tdiscard"
                       + (f",{KDUMP_OPTS}{u}" if m == "/" else "") + ",keyfile-timeout=30s\n" for m, u in UUIDS.items())
# And with /home's line named home, gpt-auto's name (bs1-luks lk_ga_volume).
EL10_ADOPTED_HOME = EL10_ADOPTED.replace(f"luks-{UUIDS['/home']}\t", "home\t")
EL10_CMDLINE = (f"BOOT_IMAGE=(hd0,gpt2)/vmlinuz-6.12.0-211.el10.x86_64 root=UUID=0a1b2c3d-0000-4000-8000-000000000001 ro "
                f"crashkernel=2G-64G:256M,64G-:512M resume=UUID=0a1b2c3d-0000-4000-8000-000000000002 "
                f"rd.luks.uuid=luks-{UUIDS['/']} rd.luks.uuid=luks-{UUIDS['swap']} rhgb quiet")


class FamilyS(unittest.TestCase):
    """bs1-luks on what Anaconda writes for Standard Partition: three crypttab
    lines, and a command line with rd.luks.uuid for / and the swap, which
    doesn't override crypttab, so dracut with systemd is family S for all
    three volumes: each key field becomes the drive's key, keyfile-timeout
    added."""

    def test_command_line_leaves_crypttab_in_charge(self):
        m = re.search(r"over='([^']*)'", (BS1 / "bs1-luks").read_text())
        self.assertIsNotNone(m)
        r = subprocess.run([BASH, "-c", f"over='{m.group(1)}'; [[ $1 =~ $over ]]", "x", EL10_CMDLINE])
        self.assertEqual(r.returncode, 1, "the EL10 command line would make bs1-adopt attended")

    @unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
    def test_tab_lines_and_edit(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        tab = d / "crypttab"
        tab.write_text(ANACONDA_TAB)
        for i, u in enumerate(UUIDS.values(), start=3):
            r = subprocess.run([BASH4, "-c", f'. "{BS1}/bs1-luks"; lk_tab_line "$1" luks-{u} /dev/nvme0n1p{i} {u}', "x", str(tab)],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual((r.returncode, r.stdout), (0, "none discard\n"), r.stderr)
        edits = [f"luks-{u}|S|{u}|1|0" for u in UUIDS.values()]
        script = f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; lk_tab_edit "$@"'
        r = subprocess.run([BASH4, "-c", script, "x", str(tab), *edits], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "".join(f"luks-{u}\tUUID={u}\t{KEYSPEC}\tdiscard,keyfile-timeout=30s\n"
                                           for u in UUIDS.values()))
        # A second run over its own output reproduces it.
        tab.write_text(r.stdout)
        r2 = subprocess.run([BASH4, "-c", script, "x", str(tab), *edits], capture_output=True, text=True, timeout=30)
        self.assertEqual(r2.stdout, r.stdout)

    @unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
    def test_kdump_options_kept(self):
        # EL10's root line carries x-initrd.attach and link-volume-key:
        # family S keeps both (systemd-cryptsetup links the volume key into
        # the keyring whatever opened the volume, so kdump still finds it;
        # kdump's own initramfs empties its crypttab), and kdumpctl's
        # setup-crypttab leaves a line that has its option alone.
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        tab = d / "crypttab"
        tab.write_text(EL10_TAB)
        ru = UUIDS["/"]
        r = subprocess.run([BASH4, "-c", f'. "{BS1}/bs1-luks"; lk_tab_line "$1" luks-{ru} /dev/nvme0n1p4 {ru}', "x", str(tab)],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, f"none discard,{KDUMP_OPTS}{ru}\n"), r.stderr)
        edits = [f"luks-{u}|S|{u}|1|{int(m != '/home')}" for m, u in UUIDS.items()]
        script = f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; lk_tab_edit "$@"'
        r = subprocess.run([BASH4, "-c", script, "x", str(tab), *edits], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, EL10_ADOPTED), r.stderr)
        tab.write_text(r.stdout)
        r2 = subprocess.run([BASH4, "-c", script, "x", str(tab), *edits], capture_output=True, text=True, timeout=30)
        self.assertEqual(r2.stdout, EL10_ADOPTED)

    @unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
    def test_home_renamed_for_gpt_auto(self):
        # The edit luks_adopt makes for /home when gpt-auto opens it
        # (lk_ga_volume: |home|luks-<UUID> on the S edit), whichever name
        # /home is open as: EL10's lines become EL10_ADOPTED_HOME, the
        # kdump options kept, and a second run (either name) reproduces it.
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        tab = d / "crypttab"
        hu = UUIDS["/home"]
        script = f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; lk_tab_edit "$@"'
        for opened in (f"luks-{hu}", "home"):
            with self.subTest(opened):
                tab.write_text(EL10_TAB)
                edits = [f"luks-{u}|S|{u}|1|{int(m != '/home')}" for m, u in UUIDS.items() if m != "/home"]
                edits.append(f"{opened}|S|{hu}|1|0||home|luks-{hu}")
                r = subprocess.run([BASH4, "-c", script, "x", str(tab), *edits], capture_output=True, text=True, timeout=30)
                self.assertEqual((r.returncode, r.stdout), (0, EL10_ADOPTED_HOME), r.stderr)
                tab.write_text(r.stdout)
                for again in (f"luks-{hu}", "home"):
                    edits[-1] = f"{again}|S|{hu}|1|0||home|luks-{hu}"
                    r2 = subprocess.run([BASH4, "-c", script, "x", str(tab), *edits], capture_output=True, text=True, timeout=30)
                    self.assertEqual(r2.stdout, EL10_ADOPTED_HOME)


if __name__ == "__main__":
    unittest.main()


HT1 = TESTVM / "holttest1d" / "ht1.sh"
VMRUN = TESTVM / "vm-run"


class GuestOut(unittest.TestCase):
    """GUEST_OUT=DIR: the rehearsal's install on a virtio disk, made into
    HoltTest1's guest folder (docs/design/centos.md "HoltTest guest"), as
    AlmaLinux's is."""

    def qsh(self, body, env=None):
        script = ("set -euo pipefail\nGUEST_MEM=4096\n"
                  + "".join(function(f, QTEXT) for f in ("die", "target_dev", "guest_out_ok", "guest_dir")) + body)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30,
                           env={**os.environ, **(env or {})})
        return r.returncode, r.stdout, r.stderr

    def tmp(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        return Path(d)

    def test_target_dev(self):
        self.assertEqual(self.qsh("target_dev nvme")[1], "nvme0n1 /dev/nvme0n1p\n")
        self.assertEqual(self.qsh("target_dev virtio")[1], "vda /dev/vda\n")
        self.assertEqual(self.qsh("target_dev sata")[0], 1)
        # No NVMe name left in the checks: the partitions are PP's, the disk
        # TDEV's.
        self.assertEqual([l for l in QTEXT.splitlines() if "nvme0n1" in l], ['    nvme) echo "nvme0n1 /dev/nvme0n1p" ;;'])
        self.assertIn('on root "p=$PP d=/dev/$TDEV; "\'e=$(findmnt -nro SOURCE /boot/efi)', QTEXT)
        self.assertIn('case $e$b in "$p"*"$p"*) ;; *) exit 1 ;; esac', QTEXT)
        self.assertIn('test "$(lsblk -dno PTTYPE $d)" = gpt && test "$(lsblk -nro TYPE $d | grep -c part)" = 5', QTEXT)

    def test_vols_plain_on_virtio(self):
        d = self.tmp()
        good = "".join(f"{m} luks-{u} {u} /dev/vda{i} {fs} 2\n"
                       for i, (m, u, fs) in enumerate((("/", UUIDS["/"], "xfs"), ("/home", UUIDS["/home"], "xfs"),
                                                      ("swap", UUIDS["swap"], "swap")), start=3))
        (d / "v").write_text(good)
        fn = function("vols_plain", QTEXT)
        for pp, want in (("/dev/vda", 0), ("/dev/nvme0n1p", 1)):
            r = subprocess.run([BASH, "-c", f"PP={pp}\n" + fn + 'vols_plain "$1"', "x", str(d / "v")], timeout=30)
            self.assertEqual(r.returncode, want, pp)

    def test_guest_out_ok(self):
        d = self.tmp()
        self.assertEqual(self.qsh(f"guest_out_ok {d}/centos")[0], 0)
        for bad in ("CentOS", "-centos", "cen tos"):
            rc, _, err = self.qsh(f"guest_out_ok '{d}/{bad}'")
            self.assertEqual(rc, 1, bad)
            self.assertIn("plain guest name", err)
        (d / "centos").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/centos")
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)
        (d / "centos").rmdir()
        (d / "centos").symlink_to(d / "nowhere")
        rc, _, err = self.qsh(f"guest_out_ok {d}/centos")
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)
        (d / "centos").unlink()
        (d / "centos.part").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/centos")
        self.assertEqual(rc, 1)
        self.assertIn("centos.part is left", err)

    def test_guest_dir(self):
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        # qemu-img convert -O qcow2 SRC DST, as a copy that says it ran.
        exe(bin_ / "qemu-img", '#!/bin/sh\n[ "$1 $2 $3" = "convert -O qcow2" ] || exit 9\ncp "$4" "$5" && echo converted >>"$5"\n')
        (d / "internal.qcow2").write_text("disk\n")
        (d / "vars.fd").write_bytes(b"\0vars")
        keys = d / "keys"
        keys.mkdir()
        (keys / "id_ed25519").write_text("private\n")
        (keys / "id_ed25519.pub").write_text("ssh-ed25519 AAAA centos\n")
        (keys / "disk-passphrase").write_bytes(b"abc123def456ghi789jkl012")
        out = d / "vms" / "centos"
        body = f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} {keys}/disk-passphrase {out}"
        env = {"PATH": f"{bin_}:{os.environ['PATH']}"}
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 0, err)
        self.assertEqual(sorted(p.name for p in out.iterdir()),
                         ["centos.qcow2", "id_ed25519", "id_ed25519.pub", "luks-passphrase", "uefi-vars.fd", "vm-run-options"])
        self.assertFalse((d / "vms" / "centos.part").exists())
        self.assertEqual((out / "centos.qcow2").read_text(), "disk\nconverted\n")
        self.assertEqual((out / "uefi-vars.fd").read_bytes(), b"\0vars")
        self.assertEqual((out / "vm-run-options").read_text(), "--uefi --no-secure-boot --memory 4096\n")
        self.assertEqual((out / "luks-passphrase").read_bytes(), b"abc123def456ghi789jkl012")
        self.assertEqual((out / "id_ed25519").read_text(), "private\n")
        for f, mode in (("luks-passphrase", 0o600), ("id_ed25519", 0o600), ("id_ed25519.pub", 0o644), ("uefi-vars.fd", 0o644)):
            self.assertEqual(stat.S_IMODE((out / f).stat().st_mode), mode, f)
        self.assertEqual(stat.S_IMODE(out.stat().st_mode), 0o755)
        # Never over a guest that is there.
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)

    def test_guest_dir_failure_leaves_no_guest(self):
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        exe(bin_ / "qemu-img", "#!/bin/sh\nexit 1\n")
        rc, _, _ = self.qsh(f"guest_dir {d}/none {d}/none {d} {d}/none {d}/centos", {"PATH": f"{bin_}:{os.environ['PATH']}"})
        self.assertNotEqual(rc, 0)
        self.assertFalse((d / "centos").exists())

    def run_qemu(self, env, w):
        return subprocess.run([BASH, str(QEMU), "/nonexistent.img", "/nonexistent.iso", str(w)], capture_output=True,
                              text=True, timeout=30, env={**os.environ, **env})

    def test_script_refuses_before_making_anything(self):
        d = self.tmp()
        w = d / "w"
        for env, want in (({"GUEST_OUT": str(d / "centos"), "TARGET_BUS": "nvme"}, "GUEST_OUT needs TARGET_BUS=virtio"),
                          ({"TARGET_BUS": "sata"}, "TARGET_BUS=sata: nvme or virtio"),
                          ({"GUEST_OUT": str(d / "CentOS")}, "plain guest name")):
            r = self.run_qemu(env, w)
            self.assertEqual(r.returncode, 1, env)
            self.assertIn(want, r.stderr)
            self.assertFalse(w.exists(), "WORK_DIR made before the arguments were checked")
        (d / "centos").mkdir()
        r = self.run_qemu({"GUEST_OUT": str(d / "centos")}, w)
        self.assertEqual(r.returncode, 1)
        self.assertIn("exists already", r.stderr)
        self.assertFalse(w.exists())
        # Past those checks it stops at the missing image, WORK_DIR made.
        r = self.run_qemu({"GUEST_OUT": str(d / "centos2")}, w)
        self.assertEqual(r.returncode, 1)
        self.assertIn("no /nonexistent.img or /nonexistent.iso", r.stderr)
        self.assertFalse((d / "centos2").exists())

    def test_bus_firmware_memory_and_nic(self):
        self.assertIn('TARGET_BUS=${TARGET_BUS:-$([[ -n $GUEST_OUT ]] && echo virtio || echo nvme)}', QTEXT)
        vm = function("vm", QTEXT)
        self.assertIn('nvme) d+=(-device "nvme,drive=internal,serial=$SERIAL") ;;', vm)
        self.assertIn('virtio) d+=(-device "virtio-blk-pci,drive=internal,serial=$SERIAL") ;;', vm)
        # The guest's firmware is vm-run --uefi --no-secure-boot's, its store
        # the one the rehearsal copies: no SMM, no secure flash.
        self.assertIn('fw=(-machine q35 -drive "if=pflash,format=raw,unit=0,readonly=on,file=$OVMF/OVMF_CODE_4M.fd")', vm)
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars.fd"', QTEXT)
        vr = VMRUN.read_text()
        self.assertIn("        code=OVMF_CODE_4M.fd vars=OVMF_VARS_4M.fd\n", vr)
        self.assertIn("        args+=(-machine q35)\n", vr)
        self.assertIn("--memory) memory=", vr)
        # The guest's NIC is vm-run's -nic (the board places it), in every
        # boot, the installer's too: Anaconda binds its connection to the
        # installer's name for the NIC.
        self.assertIn('nic_args=(-nic "user,ipv6=off,model=$nic$mac,hostfwd=tcp:127.0.0.1:${SSH_PORT:-2222}-:22")', vr)
        self.assertIn('nic=(-nic "user,ipv6=off,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$PORT-:22")', vm)
        g = vm[vm.index("    if [[ -n $GUEST_OUT ]]; then\n"):]
        g = g[:g.index("    fi\n")]
        self.assertIn("nic=(-nic ", g)
        self.assertNotIn("rescue ]] || nic", g)
        self.assertIn('"${d[@]}" "${more[@]}" "${nic[@]}"', vm)
        self.assertEqual(vm.count("virtio-net-pci"), 2)
        # The rehearsal's own firmware, memory and NIC are unchanged; the
        # guest's boot has its vm-run memory, the installer still 8 GiB.
        self.assertIn("file=$OVMF/OVMF_CODE_4M.secboot.fd", vm)
        self.assertIn("-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on", vm)
        self.assertIn("local more=() mem=8192\n", vm)
        self.assertIn("[[ ${2:-} == rescue ]] || mem=$GUEST_MEM", vm)
        self.assertIn('-m "$mem"', vm)
        self.assertIn('"${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd"', vm)
        self.assertRegex(QTEXT, r"\nGUEST_MEM=4096 ")
        self.assertIn("\nSERIAL=BKOCENTEST HOST=centest\n", QTEXT)
        self.assertLessEqual(len("BKOCENTEST"), 20)   # virtio-blk's serial limit

    def test_boots(self):
        # The guest's boot has no drive, no RPM check, no bs1-adopt and no
        # later boots; the rehearsal's boots are as they were.
        self.assertIn("        vm centos\n    else\n", QTEXT)
        self.assertIn("        vm centos drive\n", QTEXT)
        b2 = QTEXT[QTEXT.index("        vm centos\n    else\n"):QTEXT.index('echo "== guest: $GUEST_OUT"')]
        g = b2[b2.index("        if [[ -n $GUEST_OUT ]]; then\n            # ht1.sh's boots"):b2.index("        else\n            on root \"$MOUNT_BIG")]
        self.assertIn("vm_off root 'systemctl poweroff'", g)
        for no in ("MOUNT_BIG", "RPM_SIG_SH", "adopt centos"):
            self.assertNotIn(no, g)
        drive = b2[b2.index("        else\n            on root \"$MOUNT_BIG"):]
        drive = drive[:drive.index("\n        fi\n")]
        for want in ("BKO-CENTOS-INSTALL-OK", '<<<"$RPM_SIG_SH"', "adopt centos", "vm_off root 'systemctl poweroff'"):
            self.assertIn(want, drive)
        self.assertIn('if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then\n    echo "== centos-drive:', QTEXT)
        self.assertIn('if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then\n    echo "== centos-nodrive:', QTEXT)
        # The folder only after every check, from the disk and the store
        # that boot powered off with.
        g = QTEXT[QTEXT.index('    echo "== guest: $GUEST_OUT"'):QTEXT.index('    echo "== centos-drive:')]
        self.assertIn('((${#fails[@]})) ||\n', g)
        self.assertIn('check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1', g)
        self.assertIn('kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }', function("vm_off", QTEXT))
        self.assertIn('guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"', g)
        self.assertIn("title=\\\"CentOS Stream\\\"", g)
        self.assertIn("devpath=Partition(.*EFI.centos.shimx64.efi", g)
        self.assertLess(QTEXT.index("vm_off root 'systemctl poweroff'"), QTEXT.index('guest_dir "$INTERNAL"'))
        # Root's login key is the kickstart's authorized_keys: K/id_ed25519.pub.
        self.assertIn('cp "$K/id_ed25519.pub" "$K/authorized_keys"', QTEXT)

    def test_nic_check(self):
        # The guest's boot: the default route's device has Anaconda's
        # connection (interface-name=), read from the facts file.
        b = QTEXT[QTEXT.index("            # ht1.sh's boots have this NIC"):]
        m = re.search(r'sh -c "(n=.*?)"\n', b)
        self.assertIsNotNone(m)
        cmd = m.group(1).replace('\\"', '"').replace("\\$", "$")
        d = self.tmp()
        for text, ok in (("enp0s2\ninterface-name=enp0s2\n", True), ("enp0s2\ninterface-name=enp0s16\n", False),
                         ("\ninterface-name=enp0s2\n", False), ("enp0s2\n", False)):
            (d / "centos-nic.txt").write_text(text)
            r = subprocess.run([BASH, "-c", cmd.replace("'$W/centos-nic.txt'", str(d / "centos-nic.txt"))], timeout=30)
            self.assertEqual(r.returncode == 0, ok, text)

    def test_entry_check_reads_virt_fw_vars(self):
        g = QTEXT[QTEXT.index('    echo "== guest: $GUEST_OUT"'):QTEXT.index('    echo "== centos-drive:')]
        m = re.search(r'sh -c "(virt-fw-vars .*?)"\n', g)
        self.assertIsNotNone(m)
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        good = ('Boot0004 : title="CentOS Stream" devpath=Partition(nr=1,uuid=0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0)'
                '/FilePath(\\EFI\\centos\\shimx64.efi)\n')
        shell = 'Boot0002 : title="EFI Internal Shell" devpath=FvName(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFileName(...)\n'
        for lines, ok in ((shell + good, True), (shell, False),
                          (good.replace("CentOS Stream", "UEFI Misc Device"), False),
                          (good.replace("shimx64", "grubx64"), False)):
            exe(bin_ / "virt-fw-vars", "#!/bin/sh\ncat <<'X'\n" + lines + "X\n")
            cmd = m.group(1).replace("\\\"", '"').replace("'$W/vars.fd'", "/dev/null")
            r = subprocess.run([BASH, "-c", cmd], capture_output=True, text=True, timeout=30,
                               env={**os.environ, "PATH": f"{bin_}:{os.environ['PATH']}"})
            self.assertEqual(r.returncode == 0, ok, lines)

    def test_ht1_reads_this_folder(self):
        # ht1.sh's guest folder, W/vms/GUEST: the files guest_dir makes.
        ht1 = HT1.read_text()
        for want in ('imgs=("$W/vms/$G/$G.qcow2")', "gkey=$W/vms/$G/id_ed25519", 'read -ra o < "$W/vms/$G/vm-run-options"',
                     "GVARS=${GVFROM:-$W/vms/$G/uefi-vars.fd}", '" ${fw[*]} " == *" --no-secure-boot "*',
                     "grep -qE '^Boot[0-9A-F]{4} .*devpath=Partition\\(' && GV_ENTRY=1"):
            self.assertIn(want, ht1)
