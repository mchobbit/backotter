"""alma-bootstrap.sh (testvm/realworld: AlmaLinux 10.3 on the Thinkpad, the
Lenovo A100, from the rescue system, by Anaconda itself: its installer
kexec'd with a kickstart, the "Encrypt my data" LVM layout made
automatically) and its QEMU rehearsal: the arguments, the pinned ISO, the
installer's command line, the udev rule for a hybrid-ISO drive, the
kickstart as AlmaLinux 10.3's own pykickstart reads it (when there is one
to import) and its %pre run against fake disks (the disk by serial, the
refusals, the passphrase quoted for the kickstart's shlex), the cpio
appended to the initrd, the rehearsal's shape, bs1-luks's family S on
the crypttab line Anaconda writes, and GUEST_OUT: HoltTest1's alma guest
folder from a virtio install, as ht1.sh reads one.  No root, no disk, no
kexec: the script stops at its root check.  The bs1-luks part needs bash 4 (skipped without
one); the rest runs on bash 3.2."""

import os
import re
import shlex
import shutil
import stat
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check kexecs an installer that erases a disk.
    raise unittest.SkipTest("alma-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "alma-bootstrap.sh"
QEMU = TESTVM / "realworld" / "alma-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
MAP = "luks-" + UUID
KEY = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK6p3o0Wq0rYb9mN5gq1o2r3s4t5u6v7w8x9y0z1a2b3"
# AlmaLinux's CHECKSUM for 10.3's ISOs, signed by AlmaLinux OS 10's key
# (EE6D B7B9 8F5B F5ED D9DA 0DE5 DEE5 C11C C2A1 E572, as almalinux.org/security
# prints it), checked with gpgv 2026-12-11.
CHECKSUM = """\
# AlmaLinux-10.3-x86_64-dvd.iso: 10824908800 bytes
SHA256 (AlmaLinux-10.3-x86_64-dvd.iso) = f74ae9c4a8e7e3e70147534856ea276f71649d16c70b7d3ec80d0905a7b93982
"""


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
                                                     "ISO_VERSION"))
FUNCTIONS = ["die", "treeinfo", "check_treeinfo", "check_passphrase", "ssh_key", "plain_path", "installer_cmdline", "udev_rule", "kickstart_text",
             "initrd_append"]


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, 0o755)


class Base(unittest.TestCase):
    def sh(self, body, env=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60, env=env)
        return r.returncode, r.stdout, r.stderr

    def out(self, body):
        rc, out, err = self.sh(body)
        self.assertEqual(rc, 0, err)
        return out

    def kickstart(self, serial="S7XMNF0Y787118", host="thinkpad", keys="/backshot1/keys",
                  out="/backshot1/alma/install-20261211-070000", key=""):
        return self.out(f"kickstart_text {serial} {host} {keys} {out} '{key}'")


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def test_good_command_lines(self):
        iso = "/mnt/bs1-backup/backshot1/alma/AlmaLinux-10.3-x86_64-dvd.iso"
        for args in (("S7XMNF0Y787118", iso, "/mnt/bs1-backup/backshot1/keys", "thinkpad"),
                     ("BKOALMATEST", iso, "/mnt/bs1-backup/backshot1/keys", "almatest")):
            rc, out = self.run_script(*args)
            self.assertEqual(rc, 1, out)
            self.assertIn("run it as root", out)

    def test_bad_command_lines(self):
        iso, keys = "/x/a.iso", "/x/keys"
        for want, args in (("usage:", ()), ("usage:", ("S7XMNF0Y787118", iso, keys)),
                           ("usage:", ("S7XMNF0Y787118", iso, keys, "thinkpad", "extra")),
                           ("isn't a plain serial number", ("S7X MNF", iso, keys, "thinkpad")),
                           ("isn't a plain serial number", ("S7X;rm", iso, keys, "thinkpad")),
                           ("isn't a plain host name", ("S7XMNF0Y787118", iso, keys, "Thinkpad")),
                           ("isn't a plain host name", ("S7XMNF0Y787118", iso, keys, "think.pad")),
                           ("absolute paths", ("S7XMNF0Y787118", "a.iso", keys, "thinkpad")),
                           ("absolute paths", ("S7XMNF0Y787118", iso, "keys", "thinkpad"))):
            rc, out = self.run_script(*args)
            self.assertEqual(rc, 1, out)
            self.assertNotIn("run it as root", out)
            self.assertIn(want, out)


class Pins(unittest.TestCase):
    def test_iso(self):
        name, sha, size = pinned("ISO_NAME"), pinned("ISO_SHA256"), pinned("ISO_BYTES")
        self.assertIn(f"# {name}: {size} bytes\nSHA256 ({name}) = {sha}\n", CHECKSUM)
        self.assertEqual(pinned("ISO_VERSION"), "10.3")
        self.assertEqual(name, "AlmaLinux-10.3-x86_64-dvd.iso")

    def test_what_a_person_picks(self):
        self.assertEqual((pinned("TZONE"), pinned("LOCALE"), pinned("KEYMAP"), pinned("USERNAME")),
                         ("Europe/Paris", "en_US.UTF-8", "us", "tester"))
        self.assertEqual(pinned("ENVIRONMENT"), "workstation-product-environment")

    def test_the_script_never_touches_the_disk(self):
        # Anaconda erases it; the script only reads it (lsblk).
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        for word in ("wipefs", "sfdisk", "sgdisk", "mkfs", "cryptsetup", "dd if=", "blkdiscard"):
            self.assertNotIn(word, code)
        # The passphrase file: its shape checked, grepped for, never read
        # into a variable or a command line.
        for line in TEXT.splitlines():
            if "disk-passphrase" in line and not line.lstrip().startswith("#"):
                self.assertTrue(re.search(r'check_passphrase "\$KEYS/disk-passphrase"|grep -qaF -f "\$KEYS/disk-passphrase"|'
                                          r"key=\$drive'@KEYS@/disk-passphrase'|for f in authorized_keys", line), line)

    def test_kexec_is_x86_64s(self):
        self.assertIn("ctypes.c_long(320)", TEXT)
        self.assertIn("0x45584543", TEXT)
        self.assertIn('[[ $(uname -m) == x86_64 ]]', TEXT)


# The real AlmaLinux-10.3-x86_64-dvd.iso's .treeinfo (its sha256 pinned),
# abridged: AlmaLinux writes only the major version ([general] and [release]
# version = 10); .discinfo and media.repo say 10.3.
TREEINFO = """\
[checksums]
images/install.img = sha256:24e6e36fd21697dcc04f9a795c9fe3f616a6879c5f91001c273f2960a92d056a

[general]
; WARNING.0 = This section provides compatibility with pre-productmd treeinfos.
arch = x86_64
family = AlmaLinux
name = AlmaLinux 10
timestamp = 1794585424
version = 10

[header]
type = productmd.treeinfo
version = 1.2

[release]
name = AlmaLinux
short = AlmaLinux
version = 10

[stage2]
mainimage = images/install.img

[tree]
arch = x86_64
"""


class Treeinfo(Base):
    def check(self, text):
        with tempfile.TemporaryDirectory() as d:
            ti = Path(d) / ".treeinfo"
            ti.write_text(text)
            return self.sh(f"check_treeinfo {ti}; treeinfo {ti} release version; treeinfo {ti} general timestamp")

    def test_the_real_dvd(self):
        rc, out, err = self.check(TREEINFO)
        self.assertEqual(rc, 0, err)
        self.assertEqual(out, "10\n1794585424\n")

    def test_refusals(self):
        for old, new, says in (("name = AlmaLinux\nshort", "name = Rocky\nshort", "Rocky 10 x86_64"),
                               ("arch = x86_64\nfamily", "arch = aarch64\nfamily", "AlmaLinux 10 aarch64"),
                               ("short = AlmaLinux\nversion = 10", "short = AlmaLinux\nversion = 9", "AlmaLinux 9 x86_64"),
                               ("short = AlmaLinux\nversion = 10", "short = AlmaLinux\nversion = 10.3", "AlmaLinux 10.3 x86_64"),
                               ("short = AlmaLinux\nversion = 10", "short = AlmaLinux\nversion = 100", "AlmaLinux 100 x86_64"),
                               ("[release]\nname = AlmaLinux\nshort = AlmaLinux\nversion = 10\n", "", "? ? x86_64")):
            text = TREEINFO.replace(old, new, 1)
            self.assertNotEqual(text, TREEINFO, old)
            rc, out, err = self.check(text)
            self.assertEqual(rc, 1, (new, out))
            self.assertIn(f"the ISO's .treeinfo says {says}, not AlmaLinux 10 x86_64", err)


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
                       (b"abc\ndefgh", "newline or CR"), ("abcdefgé".encode(), "printable ASCII")):
            rc, _, err = self.check(p)
            self.assertEqual(rc, 1)
            self.assertIn(why, err)


class Pieces(Base):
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
        out = self.out(f"installer_cmdline {UUID} /backshot1/alma/AlmaLinux-10.3-x86_64-dvd.iso")
        self.assertEqual(out, f"inst.stage2=hd:UUID={UUID}:/backshot1/alma/AlmaLinux-10.3-x86_64-dvd.iso "
                              "inst.ks=file:/bko-alma.ks inst.text inst.nosave=input_ks quiet\n")
        # The installer's sshd takes empty passwords (root and "install",
        # lorax's runtime-postinstall): only for the rehearsal's opt-in.
        self.assertNotIn("inst.sshd", out)
        sshd = self.out(f"installer_cmdline {UUID} /a.iso sshd")
        self.assertEqual(sshd, f"inst.stage2=hd:UUID={UUID}:/a.iso inst.ks=file:/bko-alma.ks inst.text inst.sshd "
                               "inst.nosave=input_ks quiet\n")
        # No inst.repo: Anaconda would resolve the drive through blivet,
        # which can't see partitions of a disk that is ISO 9660 as a whole.
        self.assertNotIn("inst.repo", out)

    def test_plain_path(self):
        for p in ("/backshot1/keys", "/a/AlmaLinux-10.3-x86_64-dvd.iso", "/x/install-20261211-070000"):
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
            "network --bootproto=dhcp --device=link --onboot=on --activate --hostname=thinkpad",
            "rootpw --lock",
            'user --name=tester --gecos="tester" --groups=wheel --lock',
            "%include /tmp/bko-alma-storage.ks",
            "reboot",
        ])
        self.assertEqual([h for h, _ in sections(ks)], [
            "%packages", "%pre --interpreter=/bin/bash --erroronfail", "%post --nochroot --interpreter=/bin/bash --erroronfail",
            "%post --interpreter=/bin/bash --erroronfail", "%post --nochroot --interpreter=/bin/bash",
            "%onerror --interpreter=/bin/bash"])
        pkgs = [line for line in dict(sections(ks))["%packages"].splitlines() if not line.startswith("#")]
        self.assertEqual(pkgs, ["@^workstation-product-environment", "openssh-server", "avahi"])
        # Nothing of the passphrase, nothing of a password.
        self.assertNotIn("--passphrase", main)
        self.assertNotIn("--password", ks)
        self.assertNotIn("sshpw", ks)

    def test_installer_sshd_opt_in(self):
        ks = self.kickstart(key=KEY)
        self.assertIn(f'\nsshpw --username=root --sshkey "{KEY}"\n%include /tmp/bko-alma-storage.ks\n', ks)
        # Off unless ALMA_INSTALLER_SSHD=1, and that refused outside a VM.
        m = re.search(r'^if \[\[ \$\{ALMA_INSTALLER_SSHD:-\} == 1 \]\]; then\n(.*?)^fi$', TEXT, re.M | re.S)
        self.assertIsNotNone(m)
        self.assertIn("systemd-detect-virt --vm", m.group(1))
        self.assertIn("SSHD=sshd", m.group(1))
        self.assertIn('installer_cmdline "$DRIVE_UUID" "$ISO_PATH" $SSHD', TEXT)
        self.assertEqual(TEXT.count("ALMA_INSTALLER_SSHD=1 bash"), 0)
        self.assertEqual(QTEXT.count("ALMA_INSTALLER_SSHD=1 bash"), 1)

    def test_scripts_parse(self):
        for head, body in sections(self.kickstart()):
            if "--interpreter=/bin/bash" in head:
                r = subprocess.run([BASH, "-n"], input=body, capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, head + r.stderr)

    def test_backshot1_files_and_checks(self):
        s = dict(sections(self.kickstart()))
        nochroot = s["%post --nochroot --interpreter=/bin/bash --erroronfail"]
        self.assertIn("keys=/run/install/isodir'/backshot1/keys'", nochroot)
        for f in ("authorized_keys", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"):
            self.assertIn(f'"$keys/{f}"', nochroot)
        post = s["%post --interpreter=/bin/bash --erroronfail"]
        for want in ("PermitRootLogin prohibit-password", "firewall-offline-cmd --add-service=mdns",
                     "systemctl enable sshd.service avahi-daemon.service", "/root/tester-password", "chpasswd",
                     "SELINUX=enforcing", "for m in systemd crypt lvm", "/boot/loader/entries", "EFI/almalinux/shimx64.efi",
                     "/root/original-ks.cfg", "default.target)\")\" = graphical.target", "BKO-ALMA-POST-OK"):
            self.assertIn(want, post)
        logs = s["%post --nochroot --interpreter=/bin/bash"]
        self.assertIn("out=$d'/backshot1/alma/install-20261211-070000'", logs)
        self.assertIn("echo BKO-ALMA-INSTALL-OK", logs)
        self.assertTrue(logs.rstrip().endswith('mount -o remount,ro "$d"'))

    @unittest.skipUnless(subprocess.run(["python3", "-c", "import pykickstart.version as v; v.RHEL10"],
                                        capture_output=True).returncode == 0, "no pykickstart with RHEL10")
    def test_pykickstart_reads_it(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        ks = self.kickstart().replace("%include /tmp/bko-alma-storage.ks", f"%include {d}/storage.ks")
        (d / "ks").write_text(ks)
        (d / "storage.ks").write_text("ignoredisk --only-use=nvme0n1\nzerombr\nclearpart --all --initlabel --drives=nvme0n1\n"
                                      "autopart --type=lvm --encrypted --luks-version=luks2 --passphrase='p a#ss'\n")
        r = subprocess.run(["python3", "-c", textwrap.dedent(f"""\
            from pykickstart.parser import KickstartParser
            from pykickstart.version import makeVersion, RHEL10
            h = makeVersion(RHEL10); KickstartParser(h).readKickstart("{d}/ks")
            print(h.autopart.type, h.autopart.encrypted, h.autopart.passphrase, h.rootpw.lock, h.packages.environment,
                  h.xconfig.startX, h.skipx.skipx, len(h.sshpw.sshUserList))
            """)], capture_output=True, text=True)
        # xconfig.startX is what Anaconda's services module turns into
        # graphical.target (process_kickstart), before text mode's default
        # (multi-user.target) can apply.
        self.assertEqual(r.stdout, "2 True p a#ss True workstation-product-environment True False 0\n", r.stderr)


class Pre(Base):
    """The kickstart's %pre in the installer, on fake disks: lsblk, findmnt
    and mountpoint answer as the installer's would."""

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="alma-pre-"))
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
            "-nspo NAME,TYPE /dev/sdb4") printf '/dev/sdb4 part\\n/dev/sdb disk\\n' ;;
            "-dnrpo NAME,TYPE,SERIAL") while read -r n s t; do [ -n "$n" ] && echo "$n disk $s"; done <<<"$DISKS" ;;
            "-dno TRAN "*) while read -r n s t; do [ "$n" = "${3}" ] && echo " $t"; done <<<"$DISKS" ;;
            "-nro MOUNTPOINTS "*) [ "${3}" = "${MOUNTED:-}" ] && echo /mnt; true ;;
            "-dno SIZE,MODEL "*) echo "476.9G SAMSUNG MZVL2512HCJQ" ;;
            *) echo "lsblk: unexpected $*" >&2; exit 2 ;;
            esac
            """))

    def pre(self, passphrase="s3cret passphrase", disks="/dev/nvme0n1 S7XMNF0Y787118 nvme\n/dev/sdb 4C5300 usb", **env):
        (self.t / "drive/backshot1/keys/disk-passphrase").write_text(passphrase)
        ks = self.kickstart()
        body = dict(sections(ks))["%pre --interpreter=/bin/bash --erroronfail"]
        self.assertIn("drive=/run/install/isodir\n", body)
        self.assertIn("out=/tmp/bko-alma-storage.ks\n", body)
        body = body.replace("drive=/run/install/isodir\n", f"drive={self.t}/drive\n").replace(
            "out=/tmp/bko-alma-storage.ks\n", f"out={self.t}/storage.ks\n")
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
        self.assertEqual(lines[:3], ["ignoredisk --only-use=nvme0n1", "zerombr", "clearpart --all --initlabel --drives=nvme0n1"])
        # As pykickstart splits a line: shlex, comments on.
        self.assertEqual(shlex.split(lines[3], comments=True),
                         ["autopart", "--type=lvm", "--encrypted", "--luks-version=luks2", "--passphrase=it's # a \"pass\\word\""])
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

    def test_no_key_on_the_drive(self):
        (self.t / "drive/backshot1/keys").rename(self.t / "drive/backshot1/k")
        ks = dict(sections(self.kickstart()))["%pre --interpreter=/bin/bash --erroronfail"].replace(
            "drive=/run/install/isodir\n", f"drive={self.t}/drive\n")
        r = subprocess.run([BASH, "-c", ks], capture_output=True, text=True, env={"PATH": f"{self.bin}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 1)
        self.assertIn("disk-passphrase on the drive", r.stderr)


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
        # The ISO's initrd stands in as bytes that aren't a cpio: only what
        # comes after it is parsed.
        head = b"\x28\xb5\x2f\xfd" + b"z" * 1001
        (d / "initrd").write_bytes(head)
        (d / "ks").write_text("text\n")
        (d / "rule").write_text("SUBSYSTEM==\"block\"\n")
        self.out(f'initrd_append "{d}/initrd" "{d}/ks" bko-alma.ks "{d}/rule" etc/udev/rules.d/61-bko-alma-drive.rules')
        data = (d / "initrd").read_bytes()
        self.assertEqual(data[:len(head)], head)
        # 1005 bytes: three zeros to the next 4-byte boundary.
        self.assertEqual(data[len(head):len(head) + 3], b"\0\0\0")
        start = len(head) + (-len(head) % 4)
        got = newc(data[start:])
        self.assertEqual([(n, oct(m)) for n, m, _ in got], [
            ("bko-alma.ks", "0o100600"), ("etc", "0o40755"), ("etc/udev", "0o40755"), ("etc/udev/rules.d", "0o40755"),
            ("etc/udev/rules.d/61-bko-alma-drive.rules", "0o100644")])
        self.assertEqual(got[0][2], b"text\n")
        self.assertEqual(got[4][2], b'SUBSYSTEM=="block"\n')
        # The archive starts on a 4-byte boundary and ends on a 512-byte one.
        self.assertEqual(data[start:start + 6], b"070701")
        self.assertEqual((len(data) - start) % 512, 0)


class Rehearsal(unittest.TestCase):
    def test_syntax(self):
        for f in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: alma-bootstrap-qemu.sh TEST_IMG ISO TOOLS_DIR WORK_DIR [PORT]", r.stderr)

    def test_the_drive_is_a_fake_mybig512(self):
        # The rescue image first, then partition 4 at 16 GiB as R4 made it,
        # the hybrid MBR put back, XFS labelled mybig512; the rescue boots
        # from it.
        self.assertIn('-n 4:$((BIG_GIB * 2097152)):0 -t 4:8300 -c 4:bko-backups -G', QTEXT)
        self.assertIn("\nBIG=mybig512 BIG_SERIAL=BKOMYBIG512 BIG_GIB=16\n", QTEXT)
        self.assertIn('dd if="$W/sector0" of="$BIGRAW" bs=512 count=1 conv=notrunc', QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)
        self.assertIn('usb-storage,bus=usb.0,drive=big,serial=$BIG_SERIAL,bootindex=1', QTEXT)
        self.assertIn("org.fedoraproject.anaconda.log.0", QTEXT)
        self.assertIn("-no-reboot", QTEXT)
        # Past the 50 GiB Anaconda wants before it makes /home.
        self.assertRegex(QTEXT, r"\nSIZE=80G +# the target disk\n")

    def test_boots_and_bs1(self):
        order = [QTEXT.index(s) for s in ("vm rescue rescue", "'$DRY_RUN $SERIAL $ARGS'", "$SSHD_RUN $SERIAL $ARGS'\" >\"$W/bootstrap.log\"",
                                          "vm alma drive", 'python3 "$HERE/backshot1/bs1-qemu.py"')]
        self.assertEqual(order, sorted(order))
        self.assertIn('--port $((PORT + 1)) --luks-typed --luks-monitor', QTEXT)
        self.assertIn('echo "--uefi --no-secure-boot" >"$G/vm-run-options"', QTEXT)
        self.assertIn('cp "$PASS" "$G/console-passphrase"', QTEXT)
        self.assertIn("grep -qx '  (LUKS: S)'", QTEXT)
        self.assertIn('ausearch -m AVC,USER_AVC,SELINUX_ERR -ts boot', QTEXT)

    def test_autoparts_vg_is_named_after_the_host(self):
        self.assertIn("\nSERIAL=BKOALMATEST HOST=almatest\nVG=almalinux_$HOST ", QTEXT)
        for want in ('"/dev/mapper/luks-$u $v"', 'lvs --noheadings -o lv_name "$v"', '"/dev/$v/root"', '"/dev/$v/home"',
                     '"/dev/$v/swap"', '"rd.lvm.lv=$v/root"', '"rd.lvm.lv=$v/swap"', '"resume=UUID=$s"'):
            self.assertIn(want, QTEXT)
        self.assertEqual(QTEXT.count('on root "v=$VG; "'), 2)
        self.assertNotRegex(QTEXT, r"almalinux[-/](root|home|swap)|lv_name almalinux |luks-\$u almalinux\b")

    def test_only_mcelog_excused_and_only_on_amd(self):
        m = re.search(r"\n( +vendor=\$\(on root .*?\n +check \"no unit failed: [^\n]*\n)", QTEXT, re.S)
        self.assertIsNotNone(m)
        if not BASH4:
            self.skipTest("needs bash 4 or newer")
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        mce = "mcelog.service loaded failed failed Machine Check Exception Logging Daemon\n"
        other = "foo.service loaded failed failed Foo\n"
        for vendor, failed, want in (("AuthenticAMD", mce, "ok excused"), ("AuthenticAMD", "", "ok"),
                                     ("GenuineIntel", mce, "FAIL"), ("AuthenticAMD", mce + other, "FAIL excused"),
                                     ("AuthenticAMD", other, "FAIL"), ("", mce, "FAIL")):
            (d / "failed.txt").write_text(failed)
            script = ('W=$1; on() { bash -c "$2"; }; check() { if "${@:2}"; then echo "ok $1"; else echo "FAIL $1"; fi; }\n'
                      + m.group(1).replace('"sed -n', '"echo $VENDOR #'))
            r = subprocess.run([BASH4, "-c", script, "x", str(d)], capture_output=True, text=True, timeout=30,
                               env={**os.environ, "VENDOR": vendor})
            self.assertEqual(r.returncode, 0, r.stderr)
            got = r.stdout.strip()
            self.assertTrue(got.startswith(want.split()[0] + " no unit failed:"), (vendor, failed, got))
            self.assertEqual("excused" in want, "(mcelog.service excused: the CPU is AuthenticAMD" in got, got)
            self.assertEqual("foo.service" in failed, "foo.service" in got, got)
            self.assertEqual(want == "FAIL" and "mcelog" in failed, "mcelog.service loaded" in got, got)

    def test_env_assignments_reach_the_bootstrap(self):
        # The rehearsal's own ssh commands, run here with a stub sudo and a
        # stub alma-bootstrap.sh that prints what it got: the dry run must
        # see ALMA_NO_EXEC=1 (`ALMA_NO_EXEC=1 $RUN` with RUN="cd / && bash
        # ..." bound it to the cd alone, and the dry run kexec'd Anaconda).
        code = [ln for ln in QTEXT.splitlines() if not ln.lstrip().startswith("#")]
        self.assertEqual([ln for ln in code if re.search(r"[A-Z_]+=\S* \$\{?[A-Z_]*RUN\b", ln)], [])
        defs = re.findall(r"^((?:[A-Z_]*RUN|ARGS)=.*)$", QTEXT, re.M)
        self.assertEqual(len(defs), 4, defs)
        calls = {}
        for line in QTEXT.splitlines():
            m = re.search(r"""\bon backotter ("sudo -n bash -c '[^'"]*\$[A-Z_]*RUN [^"]*'")""", line)
            if m:
                log = re.search(r'"\$W/(bootstrap[-a-z]*\.log)"', line)
                calls[log.group(1) if log else m.group(1)] = m.group(1)
        self.assertIn("bootstrap-dry.log", calls)
        self.assertIn("bootstrap.log", calls)
        with tempfile.TemporaryDirectory() as d:
            p, bin_ = Path(d) / "p", Path(d) / "bin"
            p.mkdir()
            bin_.mkdir()
            exe(bin_ / "sudo", '#!/bin/sh\n[ "$1" = -n ] && shift\nexec "$@"\n')
            exe(p / "alma-bootstrap.sh", '#!/bin/sh\necho "cwd=$(pwd) no_exec=${ALMA_NO_EXEC-unset}'
                                         ' sshd=${ALMA_INSTALLER_SSHD-unset} args=$*"\n')
            env = {"PATH": f"{bin_}:{os.environ['PATH']}", "HOME": d}
            seen = {}
            for name, cmd in calls.items():
                body = (f"P={shlex.quote(str(p))} KD=/k HOST=h ISO=/i/x.iso SERIAL=S1 BIG_SERIAL=B1\n"
                        + "\n".join(defs) + f"\nbash -c {cmd}\n")
                r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=30, env=env)
                self.assertEqual(r.returncode, 0, r.stderr)
                seen[name] = r.stdout.strip()
        args = f"S1 {p}/x.iso /k h"
        self.assertEqual(seen["bootstrap-dry.log"], f"cwd=/ no_exec=1 sshd=unset args={args}")
        self.assertEqual(seen["bootstrap.log"], f"cwd=/ no_exec=unset sshd=1 args={args}")
        for name, out in seen.items():
            if not name.endswith(".log"):
                self.assertRegex(out, r"^cwd=/ no_exec=unset sshd=unset args=(NOSUCHSERIAL|B1) ")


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
# or "none", options); the options as AlmaLinux 10.3's install wrote them in
# the QEMU rehearsal: discard (an SSD), x-initrd.attach and kdump's
# link-volume-key.
TAB_OPTIONS = f"discard,x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-{UUID}"
ANACONDA_TAB = f"{MAP} UUID={UUID} none {TAB_OPTIONS}\n"
# The rehearsal's /proc/cmdline: autopart's VG is almalinux_<host name>.
SWAP_UUID = "8280cae3-ebfa-491c-9ee5-161e80d4a161"
EL10_CMDLINE = (f"BOOT_IMAGE=(hd1,gpt2)/vmlinuz-6.12.0-264.16.1.el10_3.x86_64 root=/dev/mapper/almalinux_almatest-root ro "
                f"crashkernel=2G-64G:256M,64G-:512M resume=UUID={SWAP_UUID} rd.lvm.lv=almalinux_almatest/root "
                f"rd.luks.uuid={MAP} rd.lvm.lv=almalinux_almatest/swap rhgb quiet")


class FamilyS(unittest.TestCase):
    """bs1-luks on what Anaconda writes: its crypttab line, and a command line
    with rd.luks.uuid, which doesn't override crypttab (only rd.luks.options,
    rd.luks.key and rd.luks.crypttab do), so dracut with systemd is family S:
    the key field becomes the drive's key, keyfile-timeout added."""

    def test_command_line_leaves_crypttab_in_charge(self):
        m = re.search(r"over='([^']*)'", (BS1 / "bs1-luks").read_text())
        self.assertIsNotNone(m)
        r = subprocess.run([BASH, "-c", f"over='{m.group(1)}'; [[ $1 =~ $over ]]", "x", EL10_CMDLINE])
        self.assertEqual(r.returncode, 1, "the EL10 command line would make bs1-adopt attended")

    @unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
    def test_tab_line_and_edit(self):
        d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, d, True)
        tab = d / "crypttab"
        tab.write_text(ANACONDA_TAB)
        r = subprocess.run([BASH4, "-c", f'. "{BS1}/bs1-luks"; lk_tab_line "$1" {MAP} /dev/nvme0n1p3 {UUID}', "x", str(tab)],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, f"none {TAB_OPTIONS}\n"), r.stderr)
        script = f'. "{BS1}/bs1-luks"; LK_KEYSPEC={KEYSPEC}; lk_tab_edit "$1" "$2"'
        r = subprocess.run([BASH4, "-c", script, "x", str(tab), f"{MAP}|S|{UUID}|1|0"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"{MAP}\tUUID={UUID}\t{KEYSPEC}\t{TAB_OPTIONS},keyfile-timeout=30s\n")


HT1 = TESTVM / "holttest1d" / "ht1.sh"
VMRUN = TESTVM / "vm-run"


class GuestOut(unittest.TestCase):
    """GUEST_OUT=DIR: the rehearsal's install on a virtio disk, made into
    HoltTest1's guest folder (docs/design/alma.md "HoltTest guest")."""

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
        # The rehearsal's partitions are named as before: PP1 /dev/nvme0n1p1.
        self.assertIn("\nLUKSP=${PP}3 ", QTEXT)
        self.assertNotIn("/dev/nvme0n1p3", QTEXT)
        self.assertNotIn("d=/dev/nvme0n1;", QTEXT)
        self.assertEqual(QTEXT.count("cryptsetup luksUUID '\"$LUKSP\"')"), 3)
        self.assertIn('on root "p=$PP; "\'test "$(lsblk -bdno SIZE,FSTYPE ${p}1 | tr -s " ")" = "629145600 vfat"', QTEXT)

    def test_guest_out_ok(self):
        d = self.tmp()
        self.assertEqual(self.qsh(f"guest_out_ok {d}/alma")[0], 0)
        for bad in ("Alma", "-alma", "al ma"):
            rc, _, err = self.qsh(f"guest_out_ok '{d}/{bad}'")
            self.assertEqual(rc, 1, bad)
            self.assertIn("plain guest name", err)
        (d / "alma").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/alma")
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)
        (d / "alma").rmdir()
        (d / "alma").symlink_to(d / "nowhere")
        rc, _, err = self.qsh(f"guest_out_ok {d}/alma")
        self.assertEqual(rc, 1)
        self.assertIn("exists already", err)
        (d / "alma").unlink()
        (d / "alma.part").mkdir()
        rc, _, err = self.qsh(f"guest_out_ok {d}/alma")
        self.assertEqual(rc, 1)
        self.assertIn("alma.part is left", err)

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
        (keys / "id_ed25519.pub").write_text("ssh-ed25519 AAAA alma\n")
        (keys / "disk-passphrase").write_bytes(b"abc123def456ghi789jkl012")
        out = d / "vms" / "alma"
        body = f"guest_dir {d}/internal.qcow2 {d}/vars.fd {keys} {keys}/disk-passphrase {out}"
        env = {"PATH": f"{bin_}:{os.environ['PATH']}"}
        rc, _, err = self.qsh(body, env)
        self.assertEqual(rc, 0, err)
        self.assertEqual(sorted(p.name for p in out.iterdir()),
                         ["alma.qcow2", "id_ed25519", "id_ed25519.pub", "luks-passphrase", "uefi-vars.fd", "vm-run-options"])
        self.assertFalse((d / "vms" / "alma.part").exists())
        self.assertEqual((out / "alma.qcow2").read_text(), "disk\nconverted\n")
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
        rc, _, _ = self.qsh(f"guest_dir {d}/none {d}/none {d} {d}/none {d}/alma", {"PATH": f"{bin_}:{os.environ['PATH']}"})
        self.assertNotEqual(rc, 0)
        self.assertFalse((d / "alma").exists())

    def run_qemu(self, env, w, tools="-"):
        r = subprocess.run([BASH, str(QEMU), "/nonexistent.img", "/nonexistent.iso", tools, str(w)], capture_output=True,
                           text=True, timeout=30, env={**os.environ, **env})
        return r

    def test_script_refuses_before_making_anything(self):
        d = self.tmp()
        w = d / "w"
        for env, want in (({"GUEST_OUT": str(d / "alma"), "TARGET_BUS": "nvme"}, "GUEST_OUT needs TARGET_BUS=virtio"),
                          ({"TARGET_BUS": "sata"}, "TARGET_BUS=sata: nvme or virtio"),
                          ({"GUEST_OUT": str(d / "Alma")}, "plain guest name")):
            r = self.run_qemu(env, w)
            self.assertEqual(r.returncode, 1, env)
            self.assertIn(want, r.stderr)
            self.assertFalse(w.exists(), "WORK_DIR made before the arguments were checked")
        (d / "alma").mkdir()
        r = self.run_qemu({"GUEST_OUT": str(d / "alma")}, w)
        self.assertEqual(r.returncode, 1)
        self.assertIn("exists already", r.stderr)
        self.assertFalse(w.exists())
        # Past those checks it stops at the missing image, WORK_DIR made;
        # the guest's build needs no TOOLS_DIR, the rehearsal does.
        r = self.run_qemu({"GUEST_OUT": str(d / "alma2")}, w)
        self.assertEqual(r.returncode, 1)
        self.assertIn("no /nonexistent.img or /nonexistent.iso", r.stderr)
        self.assertFalse((d / "alma2").exists())
        img, iso = d / "x.img", d / "x.iso"
        img.write_text("x")
        iso.write_text("x")
        r = subprocess.run([BASH, str(QEMU), str(img), str(iso), "-", str(w)], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "GUEST_OUT": "", "TARGET_BUS": ""})
        self.assertEqual(r.returncode, 1)
        self.assertIn("no -/bko-holt or -/rustic-bko", r.stderr)
        self.assertIn('[[ -n $GUEST_OUT || ( -x $TOOLS/bko-holt && -x $TOOLS/rustic-bko ) ]]', QTEXT)

    def test_bus_firmware_and_memory(self):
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
        # The rehearsal's own firmware and memory are unchanged; the guest's
        # boot has its vm-run memory, the installer still 8 GiB.
        self.assertIn("file=$OVMF/OVMF_CODE_4M.secboot.fd", vm)
        self.assertIn("-machine q35,smm=on -global driver=cfi.pflash01,property=secure,value=on", vm)
        self.assertIn("local more=() mem=8192\n", vm)
        self.assertIn("[[ ${2:-} == rescue ]] || mem=$GUEST_MEM", vm)
        self.assertIn('-m "$mem"', vm)
        self.assertIn('"${fw[@]}" -drive "if=pflash,format=raw,unit=1,file=$W/vars.fd"', vm)
        self.assertRegex(QTEXT, r"\nGUEST_MEM=4096 ")
        self.assertIn("\nSERIAL=BKOALMATEST HOST=almatest\n", QTEXT)
        # A serial alma-bootstrap.sh takes (the virtio disk's, as lsblk shows it).
        self.assertRegex("BKOALMATEST", r"^[A-Za-z0-9._-]+$")
        self.assertLessEqual(len("BKOALMATEST"), 20)   # virtio-blk's serial limit

    def test_boots(self):
        # The guest's boot has no drive and no BackShot1; the rehearsal's
        # boots are as they were.
        self.assertIn("        vm alma\n    else\n", QTEXT)
        self.assertIn("        vm alma drive\n", QTEXT)
        drive = QTEXT[QTEXT.index('        if [[ -z $GUEST_OUT ]]; then\n            on root "mkdir -p $B && mount LABEL=$BIG $B'):
                      QTEXT.index("        vm_off root 'systemctl poweroff'")]
        self.assertIn("BKO-ALMA-INSTALL-OK", drive)
        self.assertIn('on root "umount $B"', drive)
        self.assertIn("if ((${#fails[@]} == 0)) && [[ -z $GUEST_OUT ]]; then\n    echo \"== bs1:", QTEXT)
        # The folder only after every check, from the disk and the store
        # that boot powered off with.
        g = QTEXT[QTEXT.index('    echo "== guest: $GUEST_OUT"'):QTEXT.index('    echo "== bs1:')]
        self.assertIn('((${#fails[@]})) ||\n', g)
        self.assertIn('check "the installed system powered itself off (a clean disk to copy)" test "$off_clean" = 1', g)
        self.assertIn('kill -0 "$qemu_pid" 2>/dev/null || { off_clean=1; break; }', function("vm_off", QTEXT))
        self.assertIn('guest_dir "$INTERNAL" "$W/vars.fd" "$K" "$PASS" "$GUEST_OUT"', g)
        self.assertIn("title=\\\"AlmaLinux\\\"", g)
        self.assertIn("devpath=Partition(.*EFI.almalinux.shimx64.efi", g)
        self.assertLess(QTEXT.index("vm_off root 'systemctl poweroff'"), QTEXT.index('guest_dir "$INTERNAL"'))
        # Root's login key is the kickstart's authorized_keys: K/id_ed25519.pub.
        self.assertIn('cp "$K/id_ed25519.pub" "$K/authorized_keys"', QTEXT)
        self.assertIn('install -m 600 "$keys/authorized_keys" "$sys/root/.ssh/authorized_keys"', TEXT)
        self.assertIn("PermitRootLogin prohibit-password", TEXT)

    def test_entry_check_reads_virt_fw_vars(self):
        # The store check's pipeline on virt-fw-vars' --print lines.
        g = QTEXT[QTEXT.index('    echo "== guest: $GUEST_OUT"'):QTEXT.index('    echo "== bs1:')]
        m = re.search(r'sh -c "(virt-fw-vars .*?)"\n', g)
        self.assertIsNotNone(m)
        d = self.tmp()
        bin_ = d / "bin"
        bin_.mkdir()
        good = ('Boot0004 : title="AlmaLinux" devpath=Partition(nr=1,uuid=0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0)'
                '/FilePath(\\EFI\\almalinux\\shimx64.efi)\n')
        shell = 'Boot0002 : title="EFI Internal Shell" devpath=FvName(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFileName(...)\n'
        for lines, ok in ((shell + good, True), (shell, False),
                          (good.replace("AlmaLinux", "UEFI Misc Device"), False),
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
        gpass = re.search(r"^gpass=\"\"; for f in ([^;]*); do", ht1, re.M)
        self.assertTrue(gpass)
        self.assertIn("luks-passphrase", gpass.group(1).split())
        # Plymouth asks on the screen: a luks-passphrase is typed on the
        # guest's keyboard.
        self.assertIn("elif [[ ${CONSOLE_KEY:-} == */luks-passphrase ]]; then", ht1)


if __name__ == "__main__":
    unittest.main()
