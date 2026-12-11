"""rhel-bootstrap.sh (testvm/realworld: Red Hat Enterprise Linux 10.3 on the
Thinkpad, the Lenovo A100, by Anaconda itself: the rescue system stages the
DVD's installer on the disk, boots it once by BootNext, and a kickstart asks
for Anaconda's automatic layout with "Encrypt my data") and its QEMU
rehearsal: the arguments, and the script's rules as its own functions run
them from its text: the staging table, the paths inside the drive's file
system, the DVD's environment from comps, the DVD's menu entry and the
installer's command line, the staging GRUB menu, efibootmgr's entries, the
kickstart's cpio, and the kickstart itself (its sections parse as bash, %pre's
storage include round-trips the passphrase through the kickstart parser's
shlex split, no secret in the file).  The rehearsal's BackShot1 phase: what
it stages (`backshot1 stage`'s scripts), and bs1-luks's family S on
Anaconda's crypttab line ("luks-UUID UUID=UUID none discard") against what
the rehearsal then checks on the guest (want_crypttab_re, want_record).  No
root, no disk: the script stops at its root check.  Only that bs1-luks run
needs bash 4 (it is skipped without one); the rest runs on bash 3.2.

Nothing here has seen the DVD (docs/design/rhel.md, "Unverified"): the
sample grub.cfg, .treeinfo and comps are shaped as RHEL 9's and the rhel-10
branch's are."""

import os
import re
import shlex
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("rhel-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "rhel-bootstrap.sh"
QEMU = TESTVM / "realworld" / "rhel-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
UUID = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
DRIVE = "6a1b2c3d-1111-4222-8333-944455556666"
SERIAL = "S7XMNF0Y787118"
SID = "00112233445566778899aabbccddeeff"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+|\"[^\"]*\")$", TEXT, re.M)
    assert m, f"no {name}= in rhel-bootstrap.sh"
    return m.group(1).strip('"')


CONSTANTS = "".join(f"{n}={shlex.quote(pinned(n))}\n" for n in
                    ("RHEL_VERSION", "STAGE_START_MIB", "STAGE_MIB", "STAGE_NAME", "GUID_ESP", "KS_INCLUDE",
                     "KS_TESTER_PW", "ENVS", "EXTRA_PKGS"))
FUNCTIONS = ["die", "check_passphrase", "layout_sfdisk", "fs_rel", "path_ok", "comps_env", "iso_entry",
             "install_args", "grub_cfg_text", "nvram_entries", "ks_cpio", "udev_rule", "treeinfo", "ks_vars",
             "ks_keys_mount", "ks_text"]

# The DVD's EFI/BOOT/grub.cfg as RHEL 9's is shaped (10.3's unseen).
ISO_GRUB = """set default="1"

function load_video {
  insmod all_video
}

load_video
set gfxpayload=keep
insmod gzio
insmod part_gpt
insmod ext2

set timeout=60
### END /etc/grub.d/00_header ###

search --no-floppy --set=root -l 'RHEL-10-3-0-BaseOS-x86_64'

### BEGIN /etc/grub.d/10_linux ###
menuentry 'Install Red Hat Enterprise Linux 10.3' --class fedora --class gnu-linux --class gnu --class os {
\tlinux /images/pxeboot/vmlinuz inst.stage2=hd:LABEL=RHEL-10-3-0-BaseOS-x86_64 quiet
\tinitrd /images/pxeboot/initrd.img
}
menuentry 'Test this media & install Red Hat Enterprise Linux 10.3' --class fedora --class gnu-linux --class gnu --class os {
\tlinux /images/pxeboot/vmlinuz inst.stage2=hd:LABEL=RHEL-10-3-0-BaseOS-x86_64 rd.live.check quiet
\tinitrd /images/pxeboot/initrd.img
}
submenu 'Troubleshooting -->' {
\tmenuentry 'Install Red Hat Enterprise Linux 10.3 in text mode' --class fedora --class gnu-linux --class gnu --class os {
\t\tlinux /images/pxeboot/vmlinuz inst.stage2=hd:LABEL=RHEL-10-3-0-BaseOS-x86_64 inst.text quiet
\t\tinitrd /images/pxeboot/initrd.img
\t}
}
"""

COMPS = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE comps PUBLIC "-//Red Hat, Inc.//DTD Comps info//EN" "comps.dtd">
<comps>
  <group>
    <id>graphical-server-environment-ish</id>
  </group>
  <environment>
    <id>server-product-environment</id>
    <name>Server</name>
  </environment>
  <environment>
    <id>workstation-product-environment</id>
    <name>Workstation</name>
  </environment>
  <environment>
    <id>graphical-server-environment</id>
    <name>Server with GUI</name>
    <name xml:lang="de">Server mit GUI</name>
    <grouplist><groupid>base-x</groupid></grouplist>
  </environment>
</comps>
"""


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=60)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def accepted(self, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)

    def refused(self, want, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def test_good_command_lines(self):
        iso = "/mnt/bs1-backup/backshot1/rhel/rhel-10.3-x86_64-dvd.iso"
        self.accepted(SERIAL, iso, "/mnt/bs1-backup/backshot1/keys", "thinkpad")
        self.accepted("BKORHELTEST", iso, "/mnt/bs1-backup/backshot1/keys", "rheltest")

    def test_bad_command_lines(self):
        iso, keys = "/x/r.iso", "/x/keys"
        self.refused("usage:")
        self.refused("usage:", SERIAL, iso, keys)
        self.refused("usage:", SERIAL, iso, keys, "thinkpad", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", iso, keys, "thinkpad")
        self.refused("isn't a plain serial number", "S7X;rm", iso, keys, "thinkpad")
        self.refused("isn't a plain host name", SERIAL, iso, keys, "Thinkpad")
        self.refused("isn't a plain host name", SERIAL, iso, keys, "-thinkpad")
        self.refused("isn't a plain host name", SERIAL, iso, keys, "think.pad")
        self.refused("absolute paths", SERIAL, "r.iso", keys, "thinkpad")
        self.refused("absolute paths", SERIAL, iso, "keys", "thinkpad")


class Pins(unittest.TestCase):
    def test_iso_pins(self):
        self.assertEqual(pinned("ISO_SHA256"), "e75131f850de8baef88d3822c63abe1f66434992be168afed30506906a69ceff")
        self.assertEqual(pinned("ISO_NAME"), "rhel-10.3-x86_64-dvd.iso")
        self.assertEqual(pinned("RHEL_VERSION"), "10.3")
        self.assertEqual((pinned("STAGE_NAME"), pinned("STAGE_LABEL")), ("BKO-RHEL-INSTALL", "BKORHELINST"))
        self.assertLessEqual(len(pinned("STAGE_LABEL")), 11, "a FAT label is at most 11 characters")
        self.assertEqual(pinned("ENVS").split(), ["graphical-server-environment", "workstation-product-environment"])

    def test_disk_safety(self):
        # The disk checks kubuntu-bootstrap.sh had when this was written, as
        # our own text: no read of another session's script.
        for line in (
                '[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \\"$SERIAL\\" isn\'t a plain serial number"',
                'holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk \'$2 == "disk" { print $1 }\'; }',
                "disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s=\"$SERIAL\" '$2 == \"disk\" && $3 == s { print $1 }')",
                '[[ $(lsblk -dno TRAN "$DISK" | tr -d \' \') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"',
                '    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"',
                '    [[ $(holder "$src") != "$DISK" ]] || die "the stick is on $DISK"',
                'if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi'):
            self.assertIn(line, TEXT)

    def test_no_secret_on_a_command_line(self):
        # The passphrase file is read only by grep -f, check_passphrase and the
        # kickstart's own %pre (from the drive, in the installer).
        for line in TEXT.splitlines():
            if "disk-passphrase" in line and not line.lstrip().startswith("#"):
                self.assertRegex(line, r'grep -(qF|cF|rlaF) -f "\$K(EYS)?/disk-passphrase"|check_passphrase|'
                                       r'for f in authorized_keys|python3 - "\$K/disk-passphrase"|'
                                       r'\[\[ -s \$K/disk-passphrase \]\]|disk-passphrase,|disk-passphrase \(', line)

    def test_no_subscription(self):
        # No registration, account or licence answer anywhere but in comments.
        code = "\n".join(line for line in (TEXT + kickstart()).splitlines() if not line.lstrip().startswith("#"))
        for word in ("rhsm", "subscription-manager", "--username", "--org", "activationkey", "eula", "syspurpose"):
            self.assertNotIn(word, code)


class Passphrase(Base):
    def check(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        return self.sh(f"check_passphrase {f.name}")

    def test_good(self):
        for data in (b"12345678", b"correct horse battery staple", b"~ !\"#$%&'()*", b"x" * 512):
            self.assertEqual(self.check(data)[0], 0, data)

    def test_bad(self):
        for data, why in ((b"1234567", "7 bytes"), (b"x" * 513, "513 bytes"), (b"password\n", "ends with a newline"),
                          (b"pass\nword", "newline or CR"), (b"pass\rword", "newline or CR"),
                          (b"pass\x00word", "printable ASCII"), ("pässword".encode(), "printable ASCII"),
                          (b"pass\tword", "printable ASCII")):
            rc, _, err = self.check(data)
            self.assertNotEqual(rc, 0, data)
            self.assertIn(why, err, data)


class Layout(Base):
    def test_sfdisk_512(self):
        self.assertEqual(self.out("layout_sfdisk 512").splitlines(), [
            "label: gpt",
            'start=2048, size=2097152, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="BKO-RHEL-INSTALL"'])

    def test_sfdisk_4096(self):
        self.assertEqual(self.out("layout_sfdisk 4096").splitlines()[1:], [
            'start=256, size=262144, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name="BKO-RHEL-INSTALL"'])


class Paths(Base):
    def test_fs_rel(self):
        cases = [("/mnt/bs1-backup/backshot1/keys", "/mnt/bs1-backup", "/", "/backshot1/keys"),
                 ("/mnt/bs1-backup", "/mnt/bs1-backup", "/", "/"),
                 ("/mnt/b/x/r.iso", "/mnt/b", "/sub", "/sub/x/r.iso"),
                 ("/a/b", "/", "/", "/a/b"),
                 ("/mnt/b/k", "/mnt/b", "/sub/", "/sub/k")]
        for p, t, r, want in cases:
            self.assertEqual(self.out(f"fs_rel {p} {t} {r}"), want + "\n", (p, t, r))
        rc, _, _ = self.sh("fs_rel /mnt/bx/y /mnt/b /")
        self.assertEqual(rc, 1)

    def test_path_ok(self):
        good = ["/mnt/bs1-backup/backshot1/rhel/rhel-10.3-x86_64-dvd.iso", "/backshot1/keys", "/a+b/c_d"]
        bad = ["relative/x", "/a b", "/a:b", "/a/../b", "/a/./b", "/a/..", "/a'b", "/", "/a//b", "/a/"]
        out = self.out("for p in " + " ".join(shlex.quote(p) for p in good + bad) +
                       "; do if path_ok \"$p\"; then echo yes; else echo no; fi; done")
        self.assertEqual(out.split(), ["yes"] * len(good) + ["no"] * len(bad))


class Dvd(Base):
    def test_comps_env_prefers_server_with_gui(self):
        self.assertEqual(self.out("comps_env", COMPS), "graphical-server-environment\n")

    def test_comps_env_workstation_when_no_server_with_gui(self):
        self.assertEqual(self.out("comps_env", COMPS.replace("<id>graphical-server-environment</id>", "<id>x</id>")),
                         "workstation-product-environment\n")

    def test_comps_env_one_line_xml(self):
        self.assertEqual(self.out("comps_env", COMPS.replace("\n", "")), "graphical-server-environment\n")

    def test_comps_env_none(self):
        rc, out, _ = self.sh("comps_env", "<comps><environment><id>minimal-environment</id></environment>"
                                          "<group><id>graphical-server-environment</id></group></comps>")
        self.assertEqual((rc, out), (1, ""))

    def test_iso_entry_is_the_install_entry(self):
        with tempfile.NamedTemporaryFile("w", suffix=".cfg", delete=False) as f:
            f.write(ISO_GRUB)
        self.addCleanup(os.unlink, f.name)
        self.assertEqual(self.out(f"iso_entry {f.name}").splitlines(), [
            "linux /images/pxeboot/vmlinuz inst.stage2=hd:LABEL=RHEL-10-3-0-BaseOS-x86_64 quiet",
            "initrd /images/pxeboot/initrd.img"])
        Path(f.name).write_text(ISO_GRUB.replace("\tlinux ", "\tlinuxefi ").replace("\tinitrd ", "\tinitrdefi "))
        self.assertEqual(self.out(f"iso_entry {f.name}").splitlines()[1], "initrdefi /images/pxeboot/initrd.img")
        Path(f.name).write_text("set default=0\n")
        self.assertEqual(self.sh(f"iso_entry {f.name}")[0], 1)

    def test_install_args(self):
        out = self.out(f"install_args hd:UUID={DRIVE}:/backshot1/rhel/rhel-10.3-x86_64-dvd.iso /bko-rhel.ks "
                       "inst.stage2=hd:LABEL=RHEL-10-3-0-BaseOS-x86_64 rd.live.check quiet inst.ks=x inst.repo=y")
        self.assertEqual(out, f"inst.stage2=hd:UUID={DRIVE}:/backshot1/rhel/rhel-10.3-x86_64-dvd.iso "
                              "inst.ks=file:/bko-rhel.ks inst.text inst.nosave=input_ks quiet\n")

    def test_install_args_never_the_installers_sshd(self):
        # The install image's root and "install" (UID 0) have empty passwords
        # and its sshd takes them: never inst.sshd, even from the DVD's entry.
        out = self.out("install_args hd:UUID=x:/a.iso /bko-rhel.ks inst.sshd quiet inst.sshd=1 inst.sshdx")
        self.assertEqual(out, "inst.stage2=hd:UUID=x:/a.iso inst.ks=file:/bko-rhel.ks inst.text inst.nosave=input_ks "
                              "quiet inst.sshdx\n")
        code = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
        self.assertNotRegex(code.replace("|inst.sshd|inst.sshd=*)", ")"), r"inst\.sshd")
        self.assertNotRegex(code, r"(?m)^\s*sshpw\b")

    def test_treeinfo(self):
        with tempfile.NamedTemporaryFile("w", suffix=".treeinfo", delete=False) as f:
            f.write("[header]\ntype = productmd.treeinfo\nversion = 1.2\n\n[release]\nname = Red Hat Enterprise Linux\n"
                    "short = RHEL\nversion = 10.3\n\n[general]\narch = x86_64\nfamily = Red Hat Enterprise Linux\n"
                    "version = 10.3\ntimestamp = 1793000000\n")
        self.addCleanup(os.unlink, f.name)
        out = self.out(f"treeinfo {f.name} release name; treeinfo {f.name} release version; "
                       f"treeinfo {f.name} general arch; treeinfo {f.name} header version; treeinfo {f.name} release nothing")
        self.assertEqual(out.splitlines(), ["Red Hat Enterprise Linux", "10.3", "x86_64", "1.2"])

    def test_udev_rule(self):
        out = self.out("udev_rule BKOMYBIG512")
        self.assertEqual(out.splitlines()[-1], 'SUBSYSTEM=="block", ENV{DEVTYPE}=="disk", ENV{ID_SERIAL_SHORT}=="BKOMYBIG512", '
                                               'ENV{ID_FS_TYPE}=="iso9660", ENV{ID_FS_TYPE}=""')
        self.assertTrue(all(line.startswith("#") for line in out.splitlines()[:-1]))
        self.assertEqual(pinned("UDEV_RULE"), "etc/udev/rules.d/61-bko-rhel-drive.rules")

    def test_grub_cfg(self):
        out = self.out(f"grub_cfg_text ABCD-1234 {SERIAL} linux /images/pxeboot/vmlinuz initrd /images/pxeboot/initrd.img "
                       f"/bko-rhel/ks.img inst.repo=hd:UUID={DRIVE}:/r.iso inst.ks=file:/bko-rhel.ks quiet")
        self.assertIn("search --no-floppy --set=root --fs-uuid ABCD-1234\n", out)
        self.assertIn(f"menuentry 'BackOtter: install Red Hat Enterprise Linux 10.3 by kickstart (erases {SERIAL})' {{\n", out)
        self.assertIn(f"\tlinux /images/pxeboot/vmlinuz inst.repo=hd:UUID={DRIVE}:/r.iso inst.ks=file:/bko-rhel.ks quiet\n", out)
        self.assertIn("\tinitrd /images/pxeboot/initrd.img /bko-rhel/ks.img\n", out)
        self.assertEqual(out.count("menuentry"), 1)
        self.assertIn("set default=0\nset timeout=5\n", out)


EFIBOOTMGR = """BootCurrent: 0001
BootNext: 0007
Timeout: 0 seconds
BootOrder: 0001,0000,0002
Boot0000* UiApp\tFvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)
Boot0001* Red Hat Enterprise Linux\tHD(1,GPT,0a1b,0x800,0x12c000)/\\EFI\\redhat\\shimx64.efi
Boot0007* BKO-RHEL-INSTALL\tHD(1,GPT,77aa,0x800,0x200000)/\\EFI\\BOOT\\BOOTX64.EFI
Boot000A  BKO-RHEL-INSTALL
Boot000B* BKO-RHEL-INSTALL-OLD\tHD(1,GPT,77aa,0x800,0x200000)/\\EFI\\BOOT\\BOOTX64.EFI
Boot000C* BKO-RHEL-INSTALL
"""


class Firmware(Base):
    def test_nvram_entries(self):
        self.assertEqual(self.out("nvram_entries BKO-RHEL-INSTALL", EFIBOOTMGR).split(), ["0007", "000A", "000C"])
        self.assertEqual(self.out("nvram_entries 'Red Hat Enterprise Linux'", EFIBOOTMGR).split(), ["0001"])
        self.assertEqual(self.out("nvram_entries nothing", EFIBOOTMGR), "")

    def test_boot_next_only(self):
        self.assertIn("efibootmgr -q -C -d \"$DISK\" -p 1 -L \"$STAGE_NAME\" -l '\\EFI\\BOOT\\BOOTX64.EFI'", TEXT)
        self.assertNotRegex(TEXT, r"efibootmgr[^\n]* -c ")
        self.assertIn('efibootmgr -q -n "$num"', TEXT)
        self.assertIn('die "Boot$num is in BootOrder"', TEXT)
        # The DVD's EFI/BOOT, but no fallback.
        self.assertIn('rm -f "$E/EFI/BOOT/grub.cfg" "$E"/EFI/BOOT/fb*.efi "$E"/EFI/BOOT/FB*.EFI', TEXT)
        # A failure once the ESP has the installer disarms it.
        self.assertIn('[[ $ARMED == 0 ]] || disarm', TEXT)
        self.assertLess(TEXT.index("\nARMED=1\n"), TEXT.index('cp -r "$I/EFI/BOOT" "$E/EFI/BOOT"'))
        self.assertLess(TEXT.index('efibootmgr -v | grep "^Boot$num" | grep -qi "$partuuid"'), TEXT.index("\nARMED=0\ntrap - EXIT"))
        for want in ("efibootmgr -q -N", 'efibootmgr -q -b "$n" -B || ok=0', 'dd if=/dev/zero of="$ESP" bs=1M count=4'):
            self.assertIn(want, function("disarm"))

    def test_held_disk_refused(self):
        self.assertIn("""held=$(lsblk -lnpo NAME,TYPE "$DISK" | awk '$2 != "disk" && $2 != "part" && $2 != "crypt" { print $1 }')""", TEXT)
        self.assertLess(TEXT.index("[[ -z $held ]] || die"), TEXT.index('step "erasing $DISK'))


class Cpio(Base):
    def test_one_file_newc(self):
        with tempfile.TemporaryDirectory() as d:
            ks = Path(d, "ks")
            ks.write_bytes(b"text\n%end\n")
            rule = Path(d, "rule")
            rule.write_bytes(b"R\n")
            rc = subprocess.run([BASH, "-c", function("ks_cpio") +
                                 f'ks_cpio {ks} bko-rhel.ks {rule} etc/udev/rules.d/61-bko-rhel-drive.rules >{d}/ks.img'],
                                capture_output=True, text=True, timeout=30)
            self.assertEqual(rc.returncode, 0, rc.stderr)
            blob = Path(d, "ks.img").read_bytes()
        self.assertEqual(len(blob) % 512, 0)
        files, off = [], 0
        while True:
            h = blob[off:off + 110]
            self.assertEqual(h[:6], b"070701")
            f = [int(h[6 + 8 * i:14 + 8 * i], 16) for i in range(13)]
            mode, size, nsize = f[1], f[6], f[11]
            name = blob[off + 110:off + 110 + nsize - 1].decode()
            off += 110 + nsize
            off += -off % 4
            data = blob[off:off + size]
            off += size + (-size % 4)
            if name == "TRAILER!!!":
                break
            files.append((name, oct(mode), data))
        self.assertEqual(files, [("bko-rhel.ks", "0o100644", b"text\n%end\n"), ("etc", "0o40755", b""),
                                 ("etc/udev", "0o40755", b""), ("etc/udev/rules.d", "0o40755", b""),
                                 ("etc/udev/rules.d/61-bko-rhel-drive.rules", "0o100644", b"R\n")])


def kickstart(env="graphical-server-environment"):
    r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) +
                        f"ks_text {SERIAL} 512110190592 {SID} thinkpad {DRIVE} /backshot1/keys {DRIVE} {env}"],
                       capture_output=True, text=True, timeout=30)
    assert r.returncode == 0, r.stderr
    return r.stdout


def sections(ks):
    return re.findall(r"^%(pre|post|packages)([^\n]*)\n(.*?)^%end$", ks, re.M | re.S)


class Kickstart(unittest.TestCase):
    def setUp(self):
        self.ks = kickstart()

    def test_commands(self):
        main = self.ks[:self.ks.index("%packages")]
        lines = [line for line in main.splitlines() if line and not line.startswith("#")]
        self.assertEqual(lines, [
            "text", "xconfig --startxonboot", "lang en_US.UTF-8", "keyboard us", "timezone Europe/Paris --utc",
            "network --bootproto=dhcp --device=link --activate --hostname=thinkpad", "firstboot --disable",
            "selinux --enforcing", "firewall --enabled --service=ssh,mdns", "services --enabled=sshd,avahi-daemon",
            "rootpw --lock", "%include /tmp/bko-rhel-storage.ks", "reboot"])
        # No installation source of its own (the boot's inst.repo), no network one.
        for word in ("cdrom", "harddrive", "url ", "nfs ", "liveimg", "ostreesetup", "bootc"):
            self.assertNotRegex(main, rf"(?m)^{word}")

    def test_packages(self):
        pk = [s for s in sections(self.ks) if s[0] == "packages"]
        self.assertEqual(len(pk), 1)
        self.assertEqual(pk[0][2].split(), ["@^graphical-server-environment", "openssh-server", "avahi"])
        self.assertIn("@^workstation-product-environment\n", kickstart("workstation-product-environment"))

    def test_sections_are_bash_and_stop_on_error(self):
        secs = [s for s in sections(self.ks) if s[0] != "packages"]
        self.assertEqual([(k, "--nochroot" in o) for k, o, _ in secs], [("pre", False), ("post", True), ("post", True)])
        for kind, opts, body in secs:
            self.assertIn("--interpreter=/bin/bash", opts)
            self.assertIn("--erroronfail", opts)
            self.assertTrue(body.startswith("set -euo pipefail\n"), kind)
            r = subprocess.run([BASH, "-n"], input=body, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"%{kind}{opts}: {r.stderr}")
        # Every line of the file is a command, a comment, a blank or in a section.
        outside = re.sub(r"^%(pre|post|packages)[^\n]*\n.*?^%end$", "", self.ks, flags=re.M | re.S)
        for line in outside.splitlines():
            self.assertTrue(line == "" or line.startswith("#") or re.match(r"^[a-z%]", line), line)

    def test_pre_finds_the_disk_by_serial_and_stage_id(self):
        pre = sections(self.ks)[1][2]
        self.assertIn(f"SERIAL={SERIAL}\n", pre)
        self.assertIn(f"STAGE_ID={SID}\n", pre)
        self.assertIn("SIZE=512110190592\n", pre)
        for want in ('$2 == "disk" && $3 == s', "!= usb ]]", 'blockdev --getsize64 "$DISK"', "grep -qixF",
                     "mount -t vfat -o ro", 'id=disk/by-id/$n', "*-part[0-9]*) continue",
                     'mount -o ro "$dev" /run/bko-keys'):
            self.assertIn(want, pre)
        # The drive is only ever mounted read-only, never written.
        for kind, opts, body in sections(self.ks):
            for line in body.splitlines():
                if re.search(r"\bmount\b(?! -t vfat -o ro| -o ro| -o remount,ro )", line) and "mountpoint" not in line \
                        and "umount" not in line and line != 'mount -t vfat -o rw,sync "$esp" /run/bko-stage':
                    self.fail(f"a read-write mount: {line}")
        # The only one: the staged ESP, after its stage id matched, to delete it (one use).
        self.assertLess(pre.index('[[ $got == "$STAGE_ID" ]]'), pre.index('mount -t vfat -o rw,sync "$esp"'))
        self.assertIn("rm -f /run/bko-stage/bko-rhel/stage-id", pre)
        self.assertIn('[[ $parts == "$esp" ]]', pre)

    def include(self, passphrase):
        pre = sections(self.ks)[1][2]
        py = re.search(r"<<'PY'\n(.*?)^PY$", pre, re.M | re.S).group(1)
        with tempfile.TemporaryDirectory() as d:
            Path(d, "key").write_bytes(passphrase)
            r = subprocess.run(["python3", "-", f"{d}/key", "disk/by-id/nvme-SAMSUNG_X_S7XMNF0Y787118", f"{d}/pw"],
                               input=py, capture_output=True, text=True, timeout=30)
            self.pw = Path(d, "pw").read_text() if Path(d, "pw").exists() else None
        return r.returncode, r.stdout, r.stderr

    def test_include_round_trips_through_shlex(self):
        """pykickstart splits a command line with shlex: the passphrase comes
        back byte for byte, whatever printable ASCII it has."""
        for p in (b"correct horse battery staple", b"x" * 512, b"~!@#$%^&*()_+ {}", b"it's \"quoted\" \\ #not a comment",
                  b"abcdefgh"):
            rc, out, err = self.include(p)
            self.assertEqual(rc, 0, err)
            lines = out.splitlines()
            d = "disk/by-id/nvme-SAMSUNG_X_S7XMNF0Y787118"
            self.assertEqual(lines[:3], [f"ignoredisk --only-use={d}", "zerombr",
                                         f"clearpart --all --initlabel --disklabel=gpt --drives={d}"])
            words = shlex.split(lines[3], comments=True)
            self.assertEqual(words[:6], ["autopart", "--type=lvm", "--fstype=xfs", "--encrypted", "--luks-version=luks2",
                                         "--passphrase=" + p.decode()])
            self.assertEqual(len(words), 6)
            self.assertRegex(self.pw, r"^[A-Za-z0-9]{20}\n$")
            self.assertEqual(shlex.split(lines[4], comments=True),
                             ["user", "--name=tester", "--gecos=tester", "--groups=wheel", "--plaintext",
                              "--password=" + self.pw.strip()])
            self.assertEqual(len(lines), 5)

    def test_include_refuses_a_bad_passphrase(self):
        for p in (b"short", b"abcdefgh\n", "abcdéfgh".encode()):
            rc, out, err = self.include(p)
            self.assertEqual((rc, out), (1, ""), p)
            self.assertIn("8 to 512 printable ASCII", err)
            self.assertNotIn(p.decode("latin-1"), err)

    def test_no_secret_and_the_include_goes(self):
        # Only %pre's include writer names them, with what it reads at install time.
        rest = "\n".join(line for line in self.ks.splitlines() if "+ shlex.quote(" not in line)
        self.assertNotIn("--passphrase", rest)
        self.assertNotIn("--password", rest)
        self.assertEqual(len(re.findall(r"\+ shlex\.quote\(", self.ks)), 2)
        last = sections(self.ks)[-1][2]
        self.assertIn('rm -f "$INC" "$PW"\n', last)
        self.assertIn('leaks=$(grep -rlaF -f "$K/disk-passphrase" "$S/etc" "$S/root" "$S/boot" "$S/var/log" /tmp/*.log', last)
        self.assertIn('journalctl -b --no-pager 2>/dev/null | grep -cF -f "$K/disk-passphrase"', last)
        # The installer's runtime has no cmp, install or base64 (lorax's runtime-cleanup).
        for kind, opts, body in sections(self.ks):
            self.assertNotRegex(body, r"(?m)^\s*(cmp|install|base64)\b|\| *base64\b", kind)

    def test_post_checks_and_marker(self):
        last = sections(self.ks)[-1][2]
        for want in ('"lvm crypt part disk"', "isn't LUKS2", "no swap volume", "/etc/crypttab isn't one line",
                     "no BLS entry", "rd.luks.uuid=luks-$uuid", "EFI/redhat/$f", "\\EFI\\redhat\\shimx64.efi",
                     "SELINUX=enforcing", "graphical.target", "openssh-server avahi python3 util-linux efibootmgr",
                     'efibootmgr -q -b "$n" -B', "echo BKO-RHEL-INSTALL-OK", "restorecon /root/bko-rhel-install.log"):
            self.assertIn(want, last)
        # The facts can't fail the install; the checks before them can.
        self.assertLess(last.index("die \"the $STAGE_NAME NVRAM entry is still there\""), last.index("set +e +o pipefail"))
        self.assertLess(last.index("set +e +o pipefail"), last.index("echo BKO-RHEL-INSTALL-OK"))
        self.assertIn(function("nvram_entries").replace("() {", "").split("\n")[1].strip(), last)

    def test_keys_post(self):
        post = sections(self.ks)[2][2]
        for want in ('put "$K/authorized_keys" "$S/root/.ssh/authorized_keys" 600',
                     'put "$K/ssh_host_ed25519_key" "$S/etc/ssh/ssh_host_ed25519_key" 600',
                     "PermitRootLogin prohibit-password", 'put "$PW" "$S/root/tester-password" 600',
                     "umask 077\n", 'chmod 700 "$S/root/.ssh"',
                     "restorecon -R /root/.ssh /etc/ssh /root/tester-password"):
            self.assertIn(want, post)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: rhel-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_layout(self):
        self.assertIn("P=$B/backshot1/rhel", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("rhel-bootstrap.sh $SERIAL", QTEXT)
        self.assertIn("BKO-RHEL-STAGE-OK", QTEXT)
        self.assertIn("BKO-RHEL-INSTALL-OK", QTEXT)
        self.assertIn("echo BKO-RHEL-STAGE-OK", TEXT)
        self.assertIn("-no-reboot", QTEXT)
        self.assertRegex(QTEXT, r"(?m)^TDEV=nvme0n1 SIZE=128G ")


class RehearsalBs1(unittest.TestCase):
    """The rehearsal's BackShot1 phases, as text: the fake mybig512, the
    scripts `backshot1 stage` puts on the drive, the five boots."""

    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M)
        self.assertTrue(ours)
        self.assertEqual(ours.group(1).split(), m.group(1).split(","))
        for x in ours.group(1).split():
            self.assertTrue((BS1 / f"bs1-{x}").is_file(), x)
        self.assertIn('"$HERE/../ostree_paths.py" "$W/bs1.conf" "root@127.0.0.1:$BS1/"', QTEXT)

    def test_the_drive_is_a_fake_mybig512(self):
        self.assertIn("BIG=mybig512", QTEXT)
        self.assertIn('mkfs.xfs -q -L "$BIG"', QTEXT)
        # Partitions 1-3 the rescue image (a hybrid ISO, so the bootstrap's
        # udev rule is exercised), the rescue booted from it, as on the Thinkpad.
        self.assertIn('cp --sparse=always "$IMG" "$BIGRAW"', QTEXT)
        self.assertIn("sgdisk -e -a 2048 -n 4:", QTEXT)
        self.assertIn('serial=$BIG_SERIAL,bootindex=1"', QTEXT)
        self.assertIn('a udev rule for serial $BIG_SERIAL', QTEXT)
        self.assertIn("org.fedoraproject.anaconda.log.0", QTEXT)
        self.assertIn("BACKUP_LABEL=mybig512", (BS1 / "thinkpad.conf").read_text())

    def test_five_boots(self):
        order = ["vm rescue rescue", "vm anaconda anaconda", "vm rhel drive", "adopt rhel\n", "vm rhel-drive drive",
                 "vm rhel-nodrive\n"]
        idx = [QTEXT.index(w) for w in order]
        self.assertEqual(idx, sorted(idx))
        for want in ("bs1-verify --unlock", "UNLOCK=drive", "UNLOCK=attended", "no_leak /etc /root /var/log /boot",
                     "wait_exit \"$INSTALL_TIMEOUT\""):
            self.assertIn(want, QTEXT)
        anaconda = QTEXT[QTEXT.index("vm anaconda anaconda"):QTEXT.index("vm rhel drive")]
        self.assertNotIn("typer ", anaconda)
        drive = QTEXT[QTEXT.index("vm rhel-drive drive"):QTEXT.index("vm rhel-nodrive")]
        self.assertNotIn("typer ", drive)
        delays = re.search(r"^    typer rhel-nodrive ((?:\d+ ?)+)$", QTEXT, re.M)
        self.assertTrue(delays)
        self.assertGreaterEqual(min(int(d) for d in delays.group(1).split()), 60)

    def test_record_fields(self):
        r = subprocess.run([BASH, "-c", f"BIG=mybig512\n{function('want_record', QTEXT)}want_record {UUID}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout, f"family=S generator=dracut volumes=luks-{UUID}:{UUID}:S label=mybig512 "
                                   "path=/backshot1/keys/disk-passphrase fstype=xfs\n")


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


@unittest.skipUnless(BASH4, "bs1-luks needs bash 4 or newer")
class AdoptFamilyS(unittest.TestCase):
    """bs1-luks's lk_tab_edit, family S, on Anaconda's crypttab line for the
    root's LUKS2 volume (unverified on 10.3: RHEL 9's and Fedora's shape,
    "luks-UUID UUID=UUID none discard"), as bs1-adopt edits it: the drive's
    key and keyfile-timeout=30s; the rehearsal's want_crypttab_re matches
    the result."""

    def test_family_s_line(self):
        t = Path(tempfile.mkdtemp(prefix="rhel-adopt-"))
        self.addCleanup(shutil.rmtree, t, True)
        tab = t / "crypttab"
        tab.write_text(f"luks-{UUID} UUID={UUID} none discard\n")
        script = (f'. "{BS1}/bs1-luks"; LK_KEYSPEC=/backshot1/keys/disk-passphrase:LABEL=mybig512; '
                  f'lk_tab_edit "$1" "luks-{UUID}|S|{UUID}|1|1"')
        r = subprocess.run([BASH4, "-c", script, "x", str(tab)], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"luks-{UUID}\tUUID={UUID}\t/backshot1/keys/disk-passphrase:LABEL=mybig512\t"
                                   "discard,keyfile-timeout=30s\n")
        rx = subprocess.run([BASH, "-c", f"BIG=mybig512\n{function('want_crypttab_re', QTEXT)}want_crypttab_re {UUID}"],
                            capture_output=True, text=True, timeout=30).stdout
        self.assertRegex(r.stdout.rstrip("\n"), rx)
        # bs1-luks reads Anaconda's line as key none, options discard.
        r = subprocess.run([BASH4, "-c", f'. "{BS1}/bs1-luks"; lk_tab_line "$1" luks-{UUID} /dev/nvme0n1p3 {UUID}',
                            "x", str(tab)], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "none discard\n"), r.stderr)


if __name__ == "__main__":
    unittest.main()
