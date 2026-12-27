"""gentoo-bootstrap.sh (testvm/realworld: Gentoo on LUKS on the
A100, from the rescue stick) and the GENTOO_METAL path it takes
through bootstrap/gentoo.sh: its arguments, the disk it takes by serial and
the others it refuses, the passphrase file's shape, its pins against
make-bootstrap.sh's and backshot1/README.md's, the guest's build unchanged
by GENTOO_METAL, and nothing mounted on /mnt itself.  No root, no stick:
the script stops at its root check, and its functions run from its own
text against a fake lsblk and findmnt.  Nothing here needs more than bash
3.2."""

import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("gentoo-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "gentoo-bootstrap.sh"
QEMU = TESTVM / "realworld" / "gentoo-bootstrap-qemu.sh"
GENTOO_SH = TESTVM / "bootstrap" / "gentoo.sh"
COMMON_SH = TESTVM / "bootstrap" / "common.sh"
README = TESTVM / "realworld" / "backshot1" / "README.md"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in gentoo-bootstrap.sh"
    return m.group(1)


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    def run_script(self, *args, env=None):
        e = {k: v for k, v in os.environ.items() if not k.startswith("BKO_")}
        e.update(env or {})
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, env=e, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def accepted(self, *args, env=None):
        rc, out = self.run_script(*args, env=env)
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)

    def refused(self, want, *args, env=None):
        rc, out = self.run_script(*args, env=env)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def test_good_command_lines(self):
        self.accepted("S7XMNF0Y787118")
        self.accepted("S7XMNF0Y787118", "a100")
        self.accepted("--detach", "S7XMNF0Y787118", "a100")
        self.accepted("--inputs", "/mnt/bs1-backup/backshot1/gentoo", "BKOGENTOOTEST", "gentootest")
        self.accepted("BKOGENTOOTEST", "gentootest", env={"BKO_GENTOO_CMDLINE": "console=ttyS0,115200n8 console=tty0"})
        # OpenRC on btrfs (--layout btrfs is --init openrc's own, and its default).
        self.accepted("--init", "openrc", "--layout", "btrfs", "S7XMNF0Y787118", "a100")
        self.accepted("--detach", "--init", "openrc", "--layout", "btrfs", "S7XMNF0Y787118", "a100")
        self.accepted("--init", "openrc", "S7XMNF0Y787118")
        self.accepted("--init", "systemd", "--layout", "luks-esp", "S7XMNF0Y787118")
        self.accepted("--layout", "luks-esp", "S7XMNF0Y787118")

    def test_usage(self):
        for args in ((), ("a", "b", "c"), ("--bogus", "S1"), ("-n", "S1"), ("--inputs",), ("S1", "--inputs"),
                     ("--init",), ("--layout",), ("S1", "--init"), ("--init", "runit", "S1"), ("--init", "OpenRC", "S1"),
                     ("--layout", "lvm", "S1"), ("--layout", "efi-btrfs", "S1"), ("--layout", "", "S1")):
            with self.subTest(args=args):
                self.refused("usage: gentoo-bootstrap.sh", *args)

    def test_init_and_layout_go_together(self):
        """systemd is LUKS2 + LVM (luks-esp), OpenRC is btrfs: no other pairs."""
        self.refused("--init openrc takes --layout btrfs", "--init", "openrc", "--layout", "luks-esp", "S1")
        self.refused("--init systemd takes --layout luks-esp", "--init", "systemd", "--layout", "btrfs", "S1")
        self.refused("--init systemd takes --layout luks-esp", "--layout", "btrfs", "S1")

    def test_detached_run_gets_init_and_layout(self):
        """The detached run is handed --init and --layout again (args), not
        left to its defaults."""
        for opt in ("--init", "--layout"):
            with self.subTest(opt=opt):
                self.assertRegex(TEXT, rf'(?m)^ +{opt}\) .*args\+=\("\$1" "\$2"\); shift 2 ;;$')

    def test_serial_is_plain(self):
        for s in ("", "a b", "../S1", "S1;reboot", "S1$(x)", "S1/2", "*"):
            with self.subTest(serial=s):
                self.refused("isn't a plain serial number", s)

    def test_hostname_is_plain(self):
        for h in ("A100", "think_pad", "a-", "a.b", "x" * 64, "a b"):
            with self.subTest(hostname=h):
                self.refused("isn't a plain host name", "S1", h)
        self.accepted("S1", "a" * 63)
        self.accepted("S1", "a1-b2")

    def test_inputs_absolute(self):
        self.refused("--inputs takes an absolute path", "--inputs", "backshot1/gentoo", "S1")

    def test_cmdline_env(self):
        for c in ("quiet; reboot", "a=$(id)", "x\ny", "a`id`"):
            with self.subTest(cmdline=c):
                self.refused("BKO_GENTOO_CMDLINE", "S1", env={"BKO_GENTOO_CMDLINE": c})


class Fakes(unittest.TestCase):
    """find_disk and check_passphrase from the script's text, with a fake
    lsblk and findmnt whose answers come from files in the temporary
    directory."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="gentoo-bs-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        for tool in ("sh", "cat", "grep", "awk", "wc", "tr", "paste", "tail", "od", "env"):
            p = shutil.which(tool)
            assert p, tool
            os.symlink(p, self.bin / tool)
        # lsblk: -dnrpo NAME,TYPE,SERIAL -> disks; -dno TRAN DEV -> tran.DEV's
        # name; -snlpo NAME,TYPE DEV -> holders.DEV's name (its parents).
        self.exe("lsblk", textwrap.dedent(f"""\
            #!/bin/sh
            d={self.t}
            case "$1" in
            -dnrpo) cat "$d/disks" ;;
            -dno) f=$(echo "$3" | tr / _); cat "$d/tran$f" 2>/dev/null ;;
            -snlpo) f=$(echo "$3" | tr / _); cat "$d/holders$f" 2>/dev/null ;;
            *) echo "fake lsblk: $*" >&2; exit 2 ;;
            esac
            """))
        # findmnt -nro SOURCE --target DRIVE / findmnt -nro SOURCE /cdrom.
        self.exe("findmnt", textwrap.dedent(f"""\
            #!/bin/sh
            d={self.t}
            case "$*" in
            *--target*) cat "$d/drive-source" ;;
            *" /cdrom") [ -e "$d/cdrom-source" ] || exit 1; cat "$d/cdrom-source" ;;
            *) echo "fake findmnt: $*" >&2; exit 2 ;;
            esac
            """))

    def exe(self, name, text):
        p = self.bin / name
        p.write_text(text)
        p.chmod(p.stat().st_mode | stat.S_IXUSR)

    def write(self, name, text):
        (self.t / name).write_text(text)

    def holders(self, dev, text):
        self.write("holders" + dev.replace("/", "_"), text)

    def tran(self, dev, text):
        self.write("tran" + dev.replace("/", "_"), text)

    def call(self, script):
        body = function("die") + function("holder") + function("find_disk") + function("check_passphrase") + script
        r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + body], capture_output=True, text=True,
                           env={"PATH": str(self.bin), "LC_ALL": "C"}, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def a100(self, disks=None):
        """The A100 on the stick: its NVMe, the stick and mybig512 on USB."""
        self.write("disks", disks if disks is not None else textwrap.dedent("""\
            /dev/sda disk 4C530001230817116033
            /dev/sdb disk 20240528004A
            /dev/nvme0n1 disk S7XMNF0Y787118
            /dev/loop0 loop
            /dev/sr0 rom
            """))
        self.tran("/dev/nvme0n1", "nvme\n")
        self.tran("/dev/sda", "usb\n")
        self.tran("/dev/sdb", "usb\n")
        self.write("drive-source", "/dev/sdb1\n")
        self.holders("/dev/sdb1", "/dev/sdb1 part\n/dev/sdb disk\n")
        self.write("cdrom-source", "/dev/sda1\n")
        self.holders("/dev/sda1", "/dev/sda1 part\n/dev/sda disk\n")

    def test_the_a100s_disk(self):
        self.a100()
        rc, out, err = self.call('find_disk S7XMNF0Y787118 /mnt/bs1-backup\n')
        self.assertEqual((rc, out), (0, "/dev/nvme0n1\n"), err)

    def test_no_such_serial(self):
        self.a100()
        for s in ("S7XMNF0Y78711", "S7XMNF0Y7871180", "s7xmnf0y787118", "nvme0n1", "disk"):
            with self.subTest(serial=s):
                rc, out, err = self.call(f'find_disk {s} /mnt/bs1-backup\n')
                self.assertEqual(rc, 1)
                self.assertEqual(out, "")
                self.assertIn("not exactly one disk has serial", err)

    def test_two_disks_with_the_serial(self):
        self.a100("/dev/nvme0n1 disk S7XMNF0Y787118\n/dev/nvme1n1 disk S7XMNF0Y787118\n")
        rc, out, err = self.call('find_disk S7XMNF0Y787118 /mnt/bs1-backup\n')
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("found: /dev/nvme0n1 /dev/nvme1n1", err)

    def test_a_disk_with_no_serial_isnt_matched(self):
        self.a100("/dev/vda disk\n/dev/nvme0n1 disk S7XMNF0Y787118\n")
        rc, out, err = self.call('find_disk S7XMNF0Y787118 /mnt/bs1-backup\n')
        self.assertEqual((rc, out), (0, "/dev/nvme0n1\n"), err)
        rc, out, err = self.call('find_disk disk /mnt/bs1-backup\n')
        self.assertEqual(rc, 1)

    def test_refuses_usb_the_drive_and_the_stick(self):
        self.a100()
        rc, out, err = self.call('find_disk 20240528004A /mnt/bs1-backup\n')
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("is a USB disk", err)
        # Not on USB, but the backup drive's (or the stick's) disk all the same.
        self.tran("/dev/sdb", "sata\n")
        rc, out, err = self.call('find_disk 20240528004A /mnt/bs1-backup\n')
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("the backup drive is on /dev/sdb", err)
        self.tran("/dev/sda", "sata\n")
        rc, out, err = self.call('find_disk 4C530001230817116033 /mnt/bs1-backup\n')
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("the stick is on /dev/sda", err)
        # The drive on the target's own disk.
        self.write("drive-source", "/dev/nvme0n1p3\n")
        self.holders("/dev/nvme0n1p3", "/dev/nvme0n1p3 part\n/dev/nvme0n1 disk\n")
        rc, out, err = self.call('find_disk S7XMNF0Y787118 /mnt/bs1-backup\n')
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("the backup drive is on /dev/nvme0n1", err)

    def test_no_cdrom_is_fine(self):
        self.a100()
        (self.t / "cdrom-source").unlink()
        rc, out, err = self.call('find_disk S7XMNF0Y787118 /mnt/bs1-backup\n')
        self.assertEqual((rc, out), (0, "/dev/nvme0n1\n"), err)

    def passphrase(self, data):
        p = self.t / "disk-passphrase"
        p.write_bytes(data)
        return self.call(f'check_passphrase {p} && echo ok\n')

    def test_passphrase_shape(self):
        for good in (b"abcd1234", b"correct horse battery staple!", b"~" * 512, b"P@ss w0rd-#%"):
            with self.subTest(good=good):
                self.assertEqual(self.passphrase(good)[:2], (0, "ok\n"))
        for bad, why in ((b"abcd1234\n", "ends with a newline"), (b"abc\n1234", "a newline or CR"),
                         (b"abcdefg", "is 7 bytes"), (b"", "is 0 bytes"), (b"x" * 513, "is 513 bytes"),
                         ("pässwörd1".encode(), "isn't printable ASCII"), (b"tab\there1", "isn't printable ASCII"),
                         (b"nul\x00here1", "isn't printable ASCII"),
                         (b"abcd1234\r", "a newline or CR")):
            with self.subTest(bad=bad):
                rc, out, err = self.passphrase(bad)
                self.assertEqual((rc, out), (1, ""))
                self.assertIn(why, err)
                # Never its bytes in the message.
                if bad.strip():
                    self.assertNotIn(bad.decode(errors="replace").strip(), err.replace(str(self.t), ""))


class Pins(unittest.TestCase):
    def test_stage3_is_make_bootstraps(self):
        mb = (TESTVM / "make-bootstrap.sh").read_text()
        date = re.search(r"^GENTOO_STAGE3=(\S+)$", mb, re.M)[1]
        self.assertEqual(pinned("STAGE3"), f"stage3-amd64-systemd-{date}.tar.xz")

    def test_openrc_stage3_is_make_bootstraps(self):
        """--init openrc's stage3 is the gentoo guest's (make-bootstrap.sh's
        GENTOO_STAGE3, the OpenRC one), staged from rebuild-inputs/gentoo."""
        mb = (TESTVM / "make-bootstrap.sh").read_text()
        date = re.search(r"^GENTOO_STAGE3=(\S+)$", mb, re.M)[1]
        self.assertEqual(pinned("OPENRC_STAGE3"), f"stage3-amd64-openrc-{date}.tar.xz")
        for name in ("STAGE3_SHA256", "STAGE3_ASC_SHA256"):
            with self.subTest(name=name):
                self.assertRegex(pinned("OPENRC_" + name), r"^[0-9a-f]{64}$")
                self.assertNotEqual(pinned("OPENRC_" + name), pinned(name))

    def test_readme_names_the_pins(self):
        """backshot1/README.md's staging list has each pinned file with its SHA-256."""
        readme = README.read_text()
        sec = readme[readme.index("## Gentoo on the A100"):]
        sec = sec[:sec.index("\n## ", 1)]
        stage3, openrc = pinned("STAGE3"), pinned("OPENRC_STAGE3")
        for name, sha in ((stage3, pinned("STAGE3_SHA256")), (stage3 + ".asc", pinned("STAGE3_ASC_SHA256")),
                          (openrc, pinned("OPENRC_STAGE3_SHA256")), (openrc + ".asc", pinned("OPENRC_STAGE3_ASC_SHA256")),
                          (pinned("RELEASE_KEY"), pinned("RELEASE_KEY_SHA256"))):
            with self.subTest(name=name):
                self.assertRegex(sec, rf"{re.escape(sha)}\s+{re.escape(name)}")
        self.assertIn("gentoo-bootstrap.sh --detach S7XMNF0Y787118 a100", sec)
        self.assertIn("gentoo-bootstrap.sh --detach --init openrc --layout btrfs S7XMNF0Y787118 a100", sec)
        self.assertIn("/bkoscratch/rebuild-inputs/gentoo ", sec)

    def test_rehearsal_stages_what_readme_says(self):
        q = QEMU.read_text()
        self.assertIn('put "$HERE/../bootstrap/gentoo.sh" "$G/gentoo.sh"', q)
        self.assertIn('for f in "$STAGE3" "$STAGE3.asc" gentoo-release-key.gpg', q)
        self.assertIn("gentoo-bootstrap.sh --detach $SERIAL $HOST", q)
        # --openrc: the OpenRC stage3 and the command line with --init openrc --layout btrfs.
        for want in ("sed -n 's/^OPENRC_STAGE3=\\(stage3-.*\\.tar\\.xz\\)$/\\1/p'",
                     'MODE_ARGS="--init openrc --layout btrfs"', "gentoo-bootstrap.sh --detach $MODE_ARGS $SERIAL $HOST"):
            with self.subTest(want=want):
                self.assertTrue(want in q, f"{want} isn't in gentoo-bootstrap-qemu.sh")


class GentooSh(unittest.TestCase):
    def test_nothing_on_mnt_itself(self):
        """gentoo.sh's target is ROOT_MNT (default /mnt, the guest's); the
        bootstrap's every mount is under /run/bko-gentoo, but the drive's."""
        for n, line in enumerate(GENTOO_SH.read_text().splitlines(), 1):
            code = line.split("#", 1)[0] if not line.lstrip().startswith("#") else ""
            if "/mnt" in code:
                self.assertEqual(line.split("#")[0].strip(), "ROOT_MNT=${ROOT_MNT:-/mnt}", f"gentoo.sh:{n}: {line}")
        for n, line in enumerate(TEXT.splitlines(), 1):
            if line.lstrip().startswith("#"):
                continue
            for m in re.finditer(r"(?<![\w/$])/mnt\S*", line):
                self.assertTrue(m.group(0).startswith("/mnt/bs1-backup"), f"gentoo-bootstrap.sh:{n}: {line}")
        self.assertRegex(TEXT, r"(?m)^MNT=\$STATE/mnt\b")
        self.assertRegex(TEXT, r"(?m)^STATE=/run/bko-gentoo$")
        self.assertRegex(TEXT, r"(?m)^ROOT_MNT=\$MNT/root\b")

    def test_the_bootstraps_check_of_gentoo_sh(self):
        """The two greps gentoo-bootstrap.sh makes of gentoo.sh hold of the real one."""
        m = re.search(r"^if ! grep -q '(.*?)' \"\$GENTOO_SH\" \|\| ! grep -q \"(.*?)\" \"\$GENTOO_SH\"; then$", TEXT, re.M)
        self.assertIsNotNone(m)
        for pat in m.groups():
            r = subprocess.run(["grep", "-q", pat, str(GENTOO_SH)])
            self.assertEqual(r.returncode, 0, pat)

    def test_the_bootstraps_btrfs_check_of_gentoo_sh(self):
        """--layout btrfs also wants a gentoo.sh that knows efi-btrfs."""
        m = re.search(r"^\[\[ \$layout != btrfs \]\] \|\| grep -q '(.*?)' \"\$GENTOO_SH\" \|\|$", TEXT, re.M)
        self.assertIsNotNone(m)
        r = subprocess.run(["grep", "-q", m.group(1), str(GENTOO_SH)])
        self.assertEqual(r.returncode, 0, m.group(1))

    def test_metal_fill(self):
        """The script's fill of gentoo.sh leaves no placeholder, and parses."""
        self.assertIn('sed "s/@GENTOO_INIT@/$init/" "$GENTOO_SH"', TEXT)
        for init in ("systemd", "openrc"):
            with self.subTest(init=init):
                filled = GENTOO_SH.read_text().replace("@GENTOO_INIT@", init)
                self.assertEqual(re.findall(r"@[A-Z_]+@", filled), [])
                r = subprocess.run([BASH, "-n"], input=filled, capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, r.stderr)

    def test_bootstrap_settings_per_layout(self):
        """What gentoo-bootstrap.sh gives gentoo.sh for each layout."""
        self.assertIn('gentoo_layout=luks-esp root_fs=ext4\n[[ $layout != btrfs ]] || gentoo_layout=efi-btrfs root_fs=btrfs', TEXT)
        self.assertIn("ROOT_FS=$root_fs FIRMWARE=uefi LAYOUT=$gentoo_layout", TEXT)
        self.assertIn("btrfs) mkfs.btrfs -q -f \"$1\" ;;", function("mkfs_root"))
        self.assertIn('mount -t vfat --mkdir "$ESP_PART" "$ROOT_MNT$ESP_DIR"', function("mount_boot"))

    def test_guest_fill_unchanged_where_it_matters(self):
        """make-bootstrap.sh's fill (common.sh + gentoo.sh) still parses, and
        the guest's make.conf lines are what they were: ROOT_MNT /mnt,
        GENTOO_METAL no, MAKEOPTS -j4, the key file in crypttab."""
        settings = {"DISTRO": "gentoo-systemd", "ARCH": "amd64", "SERIAL_TTY": "ttyS0", "ROOT_FS": "ext4",
                    "FIRMWARE": "uefi", "LAYOUT": "luks-esp", "LUKS_KEY": "k", "HOSTNAME": "gentoo-systemd",
                    "ROOT_PASSWORD": "p", "ROOT_PASSWORD_HASH": "h", "AUTHORIZED_KEY": "ssh-ed25519 A",
                    "SERVER": "http://10.0.2.2:1", "GENTOO_INIT": "systemd"}
        text = COMMON_SH.read_text() + GENTOO_SH.read_text()
        text = re.sub(r"@([A-Z_]+)@", lambda m: settings[m.group(1)], text)
        r = subprocess.run([BASH, "-n"], input=text, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        g = GENTOO_SH.read_text()
        self.assertIn("GENTOO_METAL=${GENTOO_METAL:-no}", g)
        self.assertIn("    make_jobs=4\n", g)
        self.assertIn("# BackShot1 Thinkpad: binary packages first, UEFI.\"", g)
        self.assertIn("printf 'cryptroot\\tUUID=%s\\t/etc/cryptsetup-keys.d/cryptroot.key\\tluks,discard\\n'", g)
        self.assertIn("printf 'cryptroot\\tUUID=%s\\tnone\\tluks,discard\\n'", g)

    def test_metal_make_conf_heredoc(self):
        """The make.conf block, run for both: the guest's text as before, and
        the metal one with its own comment and the machine's CPUs."""
        g = GENTOO_SH.read_text()
        m = re.search(r"^if \[\[ \$GENTOO_METAL == no \]\]; then\n    made_by=.*?^EOF\n", g, re.M | re.S)
        self.assertIsNotNone(m)
        for metal, want in (("no", 'MAKEOPTS="-j4 -l4"'), ("yes", 'MAKEOPTS="-j7 -l7"')):
            with tempfile.TemporaryDirectory() as d:
                os.makedirs(f"{d}/etc/portage")
                script = (f'GENTOO_METAL={metal}\nROOT_MNT={d}\nnproc() {{ echo 7; }}\n' + m.group(0))
                r = subprocess.run([BASH, "-c", script], capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, r.stderr)
                conf = Path(d, "etc/portage/make.conf").read_text()
            self.assertIn(want, conf)
            self.assertIn('FEATURES="${FEATURES} getbinpkg binpkg-request-signature"', conf)
            if metal == "no":
                self.assertEqual(conf.splitlines()[1:3], [
                    "# BackOtter's gentoo test guest (testvm/bootstrap/gentoo.sh), as the",
                    "# BackShot1 Thinkpad: binary packages first, UEFI."])


# run_gentoo_sh's stand-ins: every command of gentoo.sh's that touches a
# disk, the network or a chroot is a function that logs its arguments (the
# scratch directory as @T) and, where gentoo.sh reads what it made, makes
# that under the fake ROOT_MNT: the stage3's few files, Portage's plans and
# vdb entries, the kernel and grub.cfg (its linux line as grub-mkconfig
# writes it, from fstab and /etc/default/grub), lsinitrd's lists.
HARNESS = r'''
set -euo pipefail
T=$1
ROOT_MNT=$T/root GENTOO_TMP=$T/tmp LOG=$T/log
mkdir -p "$ROOT_MNT" "$GENTOO_TMP"
log() { local a=("$@"); a=("${a[@]//$T/@T}"); printf '%s\n' "${a[*]}" >>"$LOG"; }
mount() { log mount "$@"; [[ " $* " != *" --mkdir "* ]] || mkdir -p "${@: -1}"; }
umount() { log umount "$@"; }
btrfs() { log btrfs "$@"; }
mkfs_root() { log mkfs_root "$@"; }
mount_boot() { log mount_boot; }
check_root_module() { log check_root_module "$@"; }
install_ssh_key() { log install_ssh_key "$@"; }
finish() { log finish; }
blkid() { local d=${*: -1}; echo "uuid-${d##*/}"; }
cp() { log cp "$@"; : >"${*: -1}"; }
getcap() { echo "$1 cap_net_raw=ep"; }
nproc() { echo 7; }
sleep() { :; }
kill() { log kill "$@"; }
stage3() {
    local r=$ROOT_MNT
    mkdir -p "$r/etc/portage" "$r/etc/conf.d" "$r/etc/init.d" "$r/usr/bin" "$r/sbin" "$r/usr/lib/systemd" "$r/boot"
    echo "ID='gentoo'" >"$r/etc/os-release"
    echo 'COMMON_FLAGS="-O2 -pipe"' >"$r/etc/portage/make.conf"
    echo 'hostname="localhost"' >"$r/etc/conf.d/hostname"
    if [[ $STUB_INIT == openrc ]]; then : >"$r/sbin/openrc"; chmod 755 "$r/sbin/openrc"
    else : >"$r/usr/lib/systemd/systemd"; chmod 755 "$r/usr/lib/systemd/systemd"; fi
    : >"$r/usr/bin/ping"
}
curl() { log curl "$@"; }
# bsdtar -tf: ugrd's image listed (STUB_UGRD_FILES, else the key file,
# cryptsetup and btrfs's module); otherwise the stage3 unpacked.
bsdtar() {
    log bsdtar "$@"
    if [[ $1 == -tf ]]; then
        printf '%s\n' ${STUB_UGRD_FILES:-etc/cryptsetup-keys.d/cryptroot.key usr/bin/cryptsetup usr/lib/modules/k/kernel/fs/btrfs/btrfs.ko.xz}
    else stage3; fi
}
# cryptsetup --key-file - reads its key from stdin, as the real one does:
# a stand-in that left it unread could exit before printf wrote the key,
# and printf's SIGPIPE (141) failed the pipe under pipefail.
cryptsetup() { log cryptsetup "$@"; [[ " $* " != *" --key-file - "* ]] || command cat >/dev/null; }
mkfs.ext4() { log mkfs.ext4 "$@"; }
head() { if [[ $* == "-c 64 /dev/urandom" ]]; then printf 'r4nd0m'; else command head "$@"; fi; }
tar() { log tar "$@"; stage3; }
KV=6.18.65-gentoo-dist
# grub_line PREFIX IMAGE KV CMD: grub.cfg's menuentry for one kernel, as
# grub-mkconfig writes it (an initrd line only from grub_mkconfig).
grub_line() { printf 'menuentry gentoo {\n\tlinux\t%s/%s-%s root=UUID=uuid-root ro %s\n%s}\n' "$1" "$2" "$3" "$4" "${5:+$5$'\n'}"; }
# grub_args: PREFIX and CMD, from fstab and /etc/default/grub.
grub_args() {
    local r=$ROOT_MNT
    prefix=/boot cmd=$(sed -n 's/^GRUB_CMDLINE_LINUX="\(.*\)"$/\1/p' "$r/etc/default/grub" | tail -n 1)
    if grep -q 'subvol=@[[:space:]]' "$r/etc/fstab"; then
        prefix=/@/boot
        [[ -n ${STUB_NO_ROOTFLAGS:-} ]] || cmd="rootflags=subvol=@ $cmd"
    fi
    # A /boot of its own (the ESP, or ext4): the paths are its own.
    if grep -Eq '[[:space:]]/boot[[:space:]]+(vfat|ext4)' "$r/etc/fstab"; then prefix=""; fi
}
# kernel [VERSION]: what installkernel makes of gentoo-kernel-bin-VERSION,
# by its USE (package.use): grub writes grub.cfg, compat leaves it to
# grub-mkconfig, systemd-boot's bls puts the kernel and initrd on the ESP
# with a loader entry, uki the generic UKI alone.
kernel() {
    local r=$ROOT_MNT image=vmlinuz k=${1:-${KV%-gentoo-dist}}-gentoo-dist use mid
    use=$(sed -n 's|^sys-kernel/installkernel ||p' "$r/etc/portage/package.use/gentoo-guest")
    mkdir -p "$r/lib/modules/$k"
    mid=$(cat "$r/etc/machine-id" 2>/dev/null || true)
    case " $use " in
    *" uki "*) mkdir -p "$r/efi/EFI/Linux"; echo u >"$r/efi/EFI/Linux/$mid-$k.efi"; return ;;
    *" systemd-boot "*)
        mkdir -p "$r/efi/$mid/$k" "$r/efi/loader/entries"
        echo k >"$r/efi/$mid/$k/linux"; echo i >"$r/efi/$mid/$k/initrd"
        printf 'title Gentoo Linux\nversion %s\nmachine-id %s\noptions %s\nlinux /%s/%s/linux\ninitrd /%s/%s/initrd\n' \
            "$k" "$mid" "$(cat "$r/etc/kernel/cmdline")" "$mid" "$k" "$mid" "$k" >"$r/efi/loader/entries/$mid-$k.conf"
        return ;;
    esac
    [[ ! -e $r/etc/kernel/install.conf ]] || image=kernel
    mkdir -p "$r/boot/grub"
    echo k >"$r/boot/$image-$k"
    echo i >"$r/boot/initramfs-$k.img"
    if [[ " $use " == *" grub "* ]]; then
        grub_args
        grub_line "$prefix" "$image" "$k" "$cmd" >"$r/boot/grub/grub.cfg"
    fi
}
# grub-mkconfig: every kernel in /boot (not the .old copies), the
# microcode image first on each initrd line.
grub_mkconfig() {
    local r=$ROOT_MNT f k uc
    grub_args
    : >"$r/boot/grub/grub.cfg"
    for f in "$r"/boot/vmlinuz-*; do
        k=${f##*/vmlinuz-}; [[ $k != *.old ]] || continue
        uc=""; [[ ! -e $r/boot/intel-uc.img ]] || uc="$prefix/intel-uc.img "
        grub_line "$prefix" vmlinuz "$k" "$cmd" "$(printf '\tinitrd\t%s%s/initramfs-%s.img\n' "$uc" "$prefix" "$k")" >>"$r/boot/grub/grub.cfg"
    done
}
# emerge_plan ARGS...: emerge -p's plan, the packages the binhost has as
# binaries and the first builds' source builds (2026-12-26).  The binhost's
# index is kept as Portage keeps it.  From plan STUB_NO_BINHOST on, the
# binhost can't be reached: no index is fetched (one already there stays, but
# isn't used), and everything is built from source.  STUB_PLAN: more lines.
emerge_plan() {
    local r=$ROOT_MNT a b=binary use idx=$ROOT_MNT/var/cache/edb/binhost/distfiles.gentoo.org/releases/amd64/binpackages/23.0/x86-64
    use=$(sed -n 's/^sys-apps\/systemd //p' "$r/etc/portage/package.use/gentoo-guest")
    if [[ -n ${STUB_NO_BINHOST:-} && $(grep -c '^in_gentoo emerge -p ' "$LOG") -ge ${STUB_NO_BINHOST:-0} ]]; then
        b=ebuild
        echo "!!! [gentoobinhost] Error fetching binhost package info" >&2
    else
        mkdir -p "$idx"; printf 'ARCH: amd64\nPACKAGES: 1\n\nCPV: sys-fs/dosfstools-4.2\n' >"$idx/Packages"
    fi
    for a in "$@"; do
        case $a in
        -*) ;;
        sys-apps/systemd)
            case $use in
            boot) echo "[ebuild  N     ] dev-python/pyelftools-0.33 " ;;
            *) echo "[$b   N    ] sys-fs/cryptsetup-2.8.8 " ;;
            esac
            echo "[ebuild   R    ] sys-apps/systemd-261.2  USE=\"$use*\"" ;;
        sys-firmware/intel-microcode)
            echo "[ebuild  N     ] sys-apps/iucode_tool-2.3.1-r1 "
            echo "[ebuild  N     ] sys-firmware/intel-microcode-20261110_p20261111  USE=\"initramfs\"" ;;
        sys-kernel/ugrd) echo "[ebuild  N     ] sys-kernel/ugrd-2.2.0  USE=\"-test\"" ;;
        *) echo "[$b   N    ] $a-1.0::gentoo" ;;
        esac
    done
    [[ -z ${STUB_PLAN:-} ]] || printf '%s\n' "$STUB_PLAN"
}
chroot() {
    local r=$1 a
    shift 3          # ROOT /usr/bin/env -i
    while [[ $1 == [A-Z]*=* ]]; do shift; done
    log in_gentoo "$@"
    if [[ $1 == env ]]; then shift; while [[ $1 == [A-Z]*=* ]]; do shift; done; fi
    case $1 in
    emerge-webrsync) mkdir -p "$r/var/db/repos/gentoo/metadata"; echo "Tue, 01 Dec 2026 00:45:00 +0000" >"$r/var/db/repos/gentoo/metadata/timestamp.chk" ;;
    emerge)
        shift
        if [[ $1 == -p ]]; then
            emerge_plan "$@"
        else
            if [[ $1 == --config ]]; then
                # installkernel again: the newest's files kept as .old.
                a=${2#=sys-kernel/gentoo-kernel-bin-}-gentoo-dist
                for f in vmlinuz-$a initramfs-$a.img; do cat "$r/boot/$f" >"$r/boot/$f.old"; done
                return
            fi
            for a in "$@"; do
                [[ $a != -* ]] || continue
                mkdir -p "$r/var/db/pkg/$a-1.0"; : >"$r/var/db/pkg/$a-1.0/BINPKGMD5"
                [[ $a != sys-boot/grub ]] || { mkdir -p "$r/etc/default"; echo 'GRUB_DISTRIBUTOR="Gentoo"' >"$r/etc/default/grub"; }
                [[ $a != sys-kernel/gentoo-kernel-bin ]] || kernel
                [[ $a != =sys-kernel/gentoo-kernel-bin-* ]] || kernel "${a#=sys-kernel/gentoo-kernel-bin-}"
                [[ $a != sys-firmware/intel-microcode ]] || { mkdir -p "$r/boot"; echo u >"$r/boot/intel-uc.img"; }
            done
        fi ;;
    portageq)
        case $5 in
        "<"*) [[ -n ${STUB_ONE_SLOT:-} ]] || echo "sys-kernel/gentoo-kernel-bin-6.12.60" ;;
        *) echo "sys-kernel/gentoo-kernel-bin-6.18.65" ;;
        esac ;;
    grub-mkconfig) grub_mkconfig ;;
    bootctl)
        mkdir -p "$r/efi/EFI/systemd" "$r/efi/EFI/BOOT" "$r/efi/loader/entries"
        echo s >"$r/efi/EFI/systemd/systemd-bootx64.efi"; echo s >"$r/efi/EFI/BOOT/BOOTX64.EFI" ;;
    lsinitrd)
        if [[ $2 == -m ]]; then
            if [[ -n ${STUB_MODULES:-} ]]; then printf '%s\n' $STUB_MODULES
            else
                echo base
                if grep -q 'btrfs' "$r/etc/fstab"; then echo btrfs; else echo lvm; fi
                [[ ! -e $r/etc/crypttab ]] || echo crypt
                [[ $STUB_INIT != systemd ]] || echo systemd
            fi
        elif [[ $2 == -f ]]; then cat "$r/etc/crypttab"
        else
            echo "-rw-r--r-- 1 root root 1 Jan  1 00:00 etc/crypttab"
            if [[ $STUB_INIT == systemd ]]; then echo "-rwxr-xr-x 1 root root 1 Jan  1 00:00 usr/lib/systemd/systemd-cryptsetup"
            else echo "-rwxr-xr-x 1 root root 1 Jan  1 00:00 sbin/cryptroot-ask"; fi
            [[ ! -e $r/etc/cryptsetup-keys.d ]] || echo "-r-------- 1 root root 1 Jan  1 00:00 etc/cryptsetup-keys.d/cryptroot.key"
        fi ;;
    grub-install)
        for a in "$@"; do case $a in --efi-directory=*) mkdir -p "$r${a#*=}/EFI/gentoo" "$r${a#*=}/EFI/BOOT" ;; esac; done ;;
    systemd-machine-id-setup) echo 0123456789abcdef0123456789abcdef >"$r/etc/machine-id" ;;
    systemctl) case $2 in is-enabled) echo disabled ;; --version) echo "systemd 258" ;; esac ;;
    chpasswd) cat >/dev/null ;;
    dracut) echo "dracut 112" ;;
    esac
}
'''


def run_gentoo_sh(text, mode, **stub):
    """gentoo.sh's TEXT (@GENTOO_INIT@ unfilled) run by bash under HARNESS's
    stand-ins, as MODE sets it up (guest-openrc, guest-systemd: what
    make-bootstrap.sh's common.sh gives it, as it does to gentoo-finish.md's
    GF4, GF5 and GF8 guests, guest-btrfs, guest-sdboot and guest-uki;
    metal-systemd, metal-openrc:
    what gentoo-bootstrap.sh does).  Returns (exit status, the stand-ins'
    log, {path: text} of every file and link under ROOT_MNT, the output)."""
    init = "openrc" if mode.endswith(("openrc", "btrfs", "luks", "ugrd")) else "systemd"
    settings = {
        "guest-openrc": "ROOT_FS=ext4 FIRMWARE=uefi LAYOUT=efi-lvm LUKS_KEY='' GUEST_NAME=gentoo "
                        "ESP_PART=/dev/vda1 SWAP_PART=/dev/vda2 ROOT_PART=/dev/vg0/root HOME_PART=/dev/vg0/home LUKS_PART='' BOOT_PART=''",
        "guest-systemd": "ROOT_FS=ext4 FIRMWARE=uefi LAYOUT=luks-esp LUKS_KEY=k3y GUEST_NAME=gentoo-systemd "
                         "ESP_PART=/dev/vda1 SWAP_PART=/dev/vg0/swap ROOT_PART=/dev/vg0/root HOME_PART='' LUKS_PART=/dev/vda2 BOOT_PART=''",
        "metal-systemd": "ROOT_FS=ext4 FIRMWARE=uefi LAYOUT=luks-esp LUKS_KEY='' GUEST_NAME=a100 GENTOO_METAL=yes "
                         "ESP_PART=/dev/nvme0n1p1 SWAP_PART=/dev/vg0/swap ROOT_PART=/dev/vg0/root HOME_PART='' LUKS_PART=/dev/nvme0n1p2 BOOT_PART=''",
        "metal-openrc": "ROOT_FS=btrfs FIRMWARE=uefi LAYOUT=efi-btrfs LUKS_KEY='' GUEST_NAME=a100 GENTOO_METAL=yes "
                        "ESP_PART=/dev/nvme0n1p1 SWAP_PART=/dev/nvme0n1p2 ROOT_PART=/dev/nvme0n1p3 HOME_PART='' LUKS_PART='' BOOT_PART=''",
        "guest-btrfs": "ROOT_FS=btrfs FIRMWARE=uefi LAYOUT=efi-btrfs LUKS_KEY='' GUEST_NAME=gentoo-btrfs "
                       "ESP_PART=/dev/vda1 SWAP_PART=/dev/vda2 ROOT_PART=/dev/vda3 HOME_PART='' LUKS_PART='' BOOT_PART=''",
        "guest-sdboot": "ROOT_FS=ext4 FIRMWARE=uefi LAYOUT=efi-root LUKS_KEY='' GUEST_NAME=gentoo-sdboot "
                        "ESP_PART=/dev/vda1 SWAP_PART=/dev/vda2 ROOT_PART=/dev/vda3 HOME_PART='' LUKS_PART='' BOOT_PART=''",
        "guest-uki": "ROOT_FS=ext4 FIRMWARE=uefi LAYOUT=efi-uki LUKS_KEY='' GUEST_NAME=gentoo-uki "
                     "ESP_PART=/dev/vda1 SWAP_PART=/dev/vda2 ROOT_PART=/dev/vda3 HOME_PART='' LUKS_PART='' BOOT_PART=''",
        "guest-luks": "ROOT_FS=ext4 FIRMWARE=uefi LAYOUT=efi-luks-lvm LUKS_KEY=k3y GUEST_NAME=gentoo-luks "
                      "ESP_PART=/dev/vda1 BOOT_PART=/dev/vda2 DATA_PART=/dev/vda3 LUKS_PART=/dev/vda4 "
                      "SWAP_PART=/dev/vg0/swap ROOT_PART=/dev/vg0/root HOME_PART=/dev/vg0/home",
        "guest-ugrd": "ROOT_FS=btrfs FIRMWARE=uefi LAYOUT=efi-luks-btrfs LUKS_KEY=k3y GUEST_NAME=gentoo-ugrd "
                      "ESP_PART=/dev/vda1 BOOT_PART=/dev/vda2 SWAP_PART=/dev/vda3 LUKS_PART=/dev/vda4 "
                      "ROOT_PART=/dev/mapper/cryptroot HOME_PART='' DATA_PART=''",
    }[mode]
    if mode.startswith("guest"):
        settings += " SERVER=http://10.0.2.2:1 SERIAL_CMDLINE='console=tty0 console=ttyS0,115200n8' ROOT_PASSWORD_HASH=h"
    else:
        settings += " SERVER='' SERIAL_CMDLINE='' ROOT_PASSWORD_HASH='*' STAGE3=/inputs/stage3.tar.xz"
    stubs = "".join(f"{k}={v}\n" for k, v in stub.items())
    script = (HARNESS + f"STUB_INIT={init}\n{stubs}{settings}\n"
              + text.replace("@GENTOO_INIT@", init))
    with tempfile.TemporaryDirectory(prefix="gentoo-sh-") as t:
        r = subprocess.run([BASH, "-c", script, "harness", t], capture_output=True, text=True, timeout=60,
                           env={"PATH": os.environ["PATH"], "LC_ALL": "C"})
        log = Path(t, "log").read_text() if Path(t, "log").exists() else ""
        files = {}
        root = Path(t, "root")
        for p in sorted(root.rglob("*")):
            rel = str(p.relative_to(root))
            if p.is_symlink():
                files[rel] = "-> " + os.readlink(p)
            elif p.is_file():
                files[rel] = p.read_text(errors="replace").replace(t, "@T")
            else:
                files[rel] = "/"
    return r.returncode, log, files, (r.stdout + r.stderr).replace(t, "@T")


@unittest.skipUnless(sys.platform.startswith("linux"), "GNU sed -i and stat -c")
class GentooShRun(unittest.TestCase):
    """gentoo.sh run whole, under run_gentoo_sh's stand-ins: the A100's
    OpenRC-on-btrfs path, and the guests' and the systemd metal path."""

    def run_mode(self, mode, **stub):
        rc, log, files, out = run_gentoo_sh(GENTOO_SH.read_text(), mode, **stub)
        return rc, log, files, out

    def ok(self, mode, **stub):
        rc, log, files, out = self.run_mode(mode, **stub)
        self.assertEqual(rc, 0, out[-3000:])
        self.assertTrue(log.endswith("finish\n"), log[-500:])
        return log, files, out

    def test_every_mode_reaches_finish(self):
        for mode in self.MODES:
            with self.subTest(mode=mode):
                self.ok(mode)

    MODES = ("guest-openrc", "guest-systemd", "metal-systemd", "metal-openrc", "guest-btrfs", "guest-sdboot", "guest-uki",
             "guest-luks", "guest-ugrd")

    def test_plan_of_allowed_source_builds_alone(self):
        """systemd[boot]'s plan is pyelftools and systemd, both from source: no "[binary" line, and
        no stop (gentoo-sdboot and gentoo-uki, 2026-12-26), as the binhost's index was fetched."""
        for mode in ("guest-sdboot", "guest-uki"):
            with self.subTest(mode=mode):
                log, _, out = self.ok(mode)
                self.assertIn('[ebuild  N     ] dev-python/pyelftools-0.33 \n[ebuild   R    ] sys-apps/systemd-261.2  USE="boot*"\n', out)
                self.assertIn("in_gentoo emerge -p --oneshot --newuse sys-apps/systemd\n"
                              "in_gentoo emerge --oneshot --newuse sys-apps/systemd\n", log)

    def test_no_binhost_stops_every_build(self):
        """A plan made without the binhost's index stops the build before anything is merged; one
        that is lost after the first plan stops it at the second, whose index is not the first's."""
        for mode in self.MODES:
            for first in (1, 2) if "systemd" in mode or mode in ("guest-sdboot", "guest-uki") else (1,):
                with self.subTest(mode=mode, first=first):
                    rc, log, _, out = self.run_mode(mode, STUB_NO_BINHOST=first)
                    self.assertNotEqual(rc, 0)
                    self.assertRegex(out, r"(?m)^emerge -p --\S+ .* fetched no index of binary packages: no binhost\?$")
                    self.assertEqual(log.count("in_gentoo emerge -p "), first)
                    self.assertNotIn("in_gentoo emerge --noreplace", log)
                    self.assertEqual("in_gentoo emerge --oneshot" in log, first == 2)

    def test_source_builds_only_where_meant(self):
        """The microcode and its tool are allowed on gentoo-btrfs alone, pyelftools on gentoo-sdboot
        and gentoo-uki alone, ugrd on gentoo-ugrd alone; anything else stops every build, by name."""
        where = {"sys-firmware/intel-microcode": ("guest-btrfs",), "sys-apps/iucode_tool": ("guest-btrfs",),
                 "dev-python/pyelftools": ("guest-sdboot", "guest-uki"), "sys-kernel/ugrd": ("guest-ugrd",), "dev-lang/rust": ()}
        for mode in self.MODES:
            for pkg, modes in where.items():
                with self.subTest(mode=mode, pkg=pkg):
                    rc, log, _, out = self.run_mode(mode, STUB_PLAN=f"'[ebuild  N     ] {pkg}-1.2 '")
                    if mode in modes:
                        self.assertEqual(rc, 0, out[-3000:])
                    else:
                        self.assertNotEqual(rc, 0)
                        self.assertTrue(out.endswith(f"source builds outside SOURCE_OK: {pkg}\n"), out[-3000:])
                        self.assertNotIn("in_gentoo emerge --noreplace", log)

    def test_btrfs_subvolumes_mounted_before_the_stage3(self):
        log, _, _ = self.ok("metal-openrc")
        lines = log.splitlines()
        want = ["mkfs_root /dev/nvme0n1p3",
                "mount -t btrfs /dev/nvme0n1p3 @T/root",
                "btrfs subvolume create @T/root/@",
                "btrfs subvolume create @T/root/@home",
                "umount @T/root",
                "mount -t btrfs -o noatime,subvol=@ /dev/nvme0n1p3 @T/root",
                "mount -t btrfs --mkdir -o noatime,subvol=@home /dev/nvme0n1p3 @T/root/home",
                "mount_boot"]
        self.assertEqual(lines[:len(want)], want)
        self.assertTrue(lines[len(want)].startswith("tar -xpJf /inputs/stage3.tar.xz "), lines[len(want)])

    def test_btrfs_fstab(self):
        _, files, _ = self.ok("metal-openrc")
        self.assertEqual(files["etc/fstab"],
                         "UUID=uuid-nvme0n1p1  /efi   vfat  umask=0077          0 2\n"
                         "UUID=uuid-nvme0n1p2  none   swap  sw                  0 0\n"
                         "UUID=uuid-nvme0n1p3  /      btrfs  defaults,noatime,subvol=@      0 0\n"
                         "UUID=uuid-nvme0n1p3  /home  btrfs  defaults,noatime,subvol=@home  0 0\n")
        self.assertNotIn("etc/crypttab", files)

    def test_btrfs_packages_and_services(self):
        log, files, _ = self.ok("metal-openrc")
        merge = [ln for ln in log.splitlines() if ln.startswith("in_gentoo emerge --noreplace ") and "gentoo-kernel-bin" not in ln]
        self.assertEqual(merge, ["in_gentoo emerge --noreplace sys-fs/btrfs-progs sys-fs/dosfstools sys-boot/grub "
                                 "sys-boot/efibootmgr net-misc/dhcpcd sys-kernel/installkernel sys-kernel/linux-firmware "
                                 "sys-apps/dbus net-dns/avahi"])
        self.assertNotIn("lvm2", log)
        self.assertNotIn("xfsprogs", log)
        rc = [ln for ln in log.splitlines() if ln.startswith("in_gentoo rc-update")]
        self.assertEqual(rc, [f"in_gentoo rc-update add {s} default" for s in ("sshd", "dhcpcd", "dbus", "avahi-daemon")] +
                         ["in_gentoo rc-update show"])
        self.assertNotIn("etc/init.d/agetty.ttyS0", files)
        self.assertIn('hostname="a100"', files["etc/conf.d/hostname"])
        self.assertIn("in_gentoo grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram", log)
        self.assertIn("# BackOtter's gentoo-bootstrap.sh (testvm/realworld), as its gentoo\n# test guest on btrfs:", files["etc/portage/make.conf"])
        self.assertIn('MAKEOPTS="-j7 -l7"', files["etc/portage/make.conf"])
        self.assertNotIn("etc/kernel/install.conf", files)
        self.assertNotIn("sys-apps/systemd", files["etc/portage/package.use/gentoo-guest"])
        self.assertNotIn("etc/resolv.conf", files)

    def test_btrfs_boot_checks(self):
        """grub.cfg's linux line must be /@/boot/vmlinuz-K with
        rootflags=subvol=@, and the initramfs must have dracut's btrfs module."""
        _, files, _ = self.ok("metal-openrc")
        self.assertIn("\tlinux\t/@/boot/vmlinuz-6.18.65-gentoo-dist root=UUID=uuid-root ro rootflags=subvol=@ \n", files["boot/grub/grub.cfg"])
        rc, _, _, out = self.run_mode("metal-openrc", STUB_NO_ROOTFLAGS=1)
        self.assertNotEqual(rc, 0)
        self.assertIn("grub.cfg's linux line has no rootflags=subvol=@", out)
        rc, _, _, out = self.run_mode("metal-openrc", STUB_MODULES="'base lvm'")
        self.assertNotEqual(rc, 0)
        self.assertIn("has no btrfs module", out)

    def test_metal_pairs(self):
        """GENTOO_METAL=yes takes systemd on luks-esp and OpenRC on efi-btrfs only."""
        text = GENTOO_SH.read_text()
        for init, layout in (("openrc", "luks-esp"), ("systemd", "efi-btrfs"), ("openrc", "efi-lvm")):
            with self.subTest(init=init, layout=layout):
                # The mode's own LAYOUT, replaced as gentoo.sh starts.
                t = text.replace("GENTOO_METAL=${GENTOO_METAL:-no}", f"GENTOO_METAL=${{GENTOO_METAL:-no}}; LAYOUT={layout}")
                rc, log, _, out = run_gentoo_sh(t, "metal-openrc" if init == "openrc" else "metal-systemd")
                self.assertNotEqual(rc, 0)
                self.assertIn(f"not {init} on {layout}", out)
                self.assertEqual(log, "")

    def test_guests_as_before(self):
        """The guests' paths: the gentoo guest's LVM, /home on XFS, lvm in
        boot and the serial getty; gentoo-systemd's key file; no btrfs."""
        log, files, _ = self.ok("guest-openrc")
        self.assertIn("mount -t ext4 /dev/vg0/root @T/root\nmount_boot\n", log)
        self.assertIn("UUID=uuid-home  /home  xfs   defaults,noatime    0 2\n", files["etc/fstab"])
        self.assertIn("in_gentoo rc-update add lvm boot", log)
        self.assertIn("in_gentoo rc-update add agetty.ttyS0 default", log)
        self.assertEqual(files["etc/init.d/agetty.ttyS0"], "-> agetty")
        self.assertIn("in_gentoo emerge --noreplace sys-fs/lvm2 sys-fs/xfsprogs sys-fs/dosfstools sys-boot/grub "
                      "sys-boot/efibootmgr net-misc/dhcpcd net-dns/avahi sys-kernel/installkernel\n", log)
        self.assertNotIn("btrfs", log)
        log, files, _ = self.ok("guest-systemd")
        self.assertIn("mount -t ext4 /dev/vg0/root @T/root\nmount_boot\n", log)
        self.assertEqual(files["etc/cryptsetup-keys.d/cryptroot.key"], "k3y")
        self.assertNotIn("btrfs", log)

    def test_resolved_drop_ins(self):
        """Every systemd guest's resolved checks no DNSSEC (QEMU's DNS may
        drop the signatures, and emerge --sync then fails); a real machine
        keeps resolved's default and leaves mDNS to avahi; OpenRC has
        neither."""
        d = "etc/systemd/resolved.conf.d/"
        dnssec = {d + "10-backotter-dnssec.conf": "[Resolve]\nDNSSEC=no\n"}
        mdns = {d + "10-backotter-mdns.conf": "[Resolve]\nMulticastDNS=no\n"}
        systemd = {"guest-systemd": dnssec, "guest-sdboot": dnssec, "guest-uki": dnssec, "metal-systemd": mdns}
        for mode in self.MODES:
            with self.subTest(mode=mode):
                log, files, _ = self.ok(mode)
                self.assertEqual({k: v for k, v in files.items() if k.startswith(d)}, systemd.get(mode, {}))
                self.assertEqual("systemd-resolved.service" in log, mode in systemd)

    def test_btrfs_guest(self):
        """gentoo-btrfs (GF4, D5): the A100's btrfs install as a guest, with
        installkernel[dracut] alone (compat), two kernel slots, the newest's
        .old copies, intel-microcode's image first on grub-mkconfig's initrd
        lines, a serial getty and still no lvm service."""
        log, files, out = self.ok("guest-btrfs")
        self.assertIn("mount -t btrfs -o noatime,subvol=@ /dev/vda3 @T/root\n", log)
        use = files["etc/portage/package.use/gentoo-guest"]
        self.assertEqual(use.splitlines()[0], "sys-kernel/installkernel dracut")
        self.assertIn("sys-firmware/intel-microcode initramfs\n", use)
        self.assertIn("in_gentoo emerge --noreplace sys-fs/btrfs-progs sys-fs/dosfstools sys-boot/grub sys-boot/efibootmgr "
                      "net-misc/dhcpcd sys-kernel/installkernel net-dns/avahi sys-firmware/intel-microcode\n", log)
        self.assertNotIn("linux-firmware", log)
        lines = log.splitlines()
        order = ["in_gentoo emerge -p --noreplace sys-fs/btrfs-progs sys-fs/dosfstools sys-boot/grub sys-boot/efibootmgr "
                 "net-misc/dhcpcd sys-kernel/installkernel net-dns/avahi sys-firmware/intel-microcode sys-kernel/gentoo-kernel-bin "
                 "=sys-kernel/gentoo-kernel-bin-6.12.60",
                 "in_gentoo grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram",
                 "in_gentoo emerge --noreplace sys-kernel/gentoo-kernel-bin",
                 "in_gentoo emerge --oneshot --noreplace =sys-kernel/gentoo-kernel-bin-6.12.60",
                 "in_gentoo emerge --config =sys-kernel/gentoo-kernel-bin-6.18.65",
                 "in_gentoo grub-mkconfig -o /boot/grub/grub.cfg"]
        at = [lines.index(x) for x in order]
        self.assertEqual(at, sorted(at), log)
        self.assertIn("BACKOTTER-GENTOO-KERNELS: sys-kernel/gentoo-kernel-bin-6.18.65 sys-kernel/gentoo-kernel-bin-6.12.60", out)
        cfg = files["boot/grub/grub.cfg"]
        for k in ("6.18.65-gentoo-dist", "6.12.60-gentoo-dist"):
            self.assertIn(f"boot/vmlinuz-{k}", files)
            self.assertIn(f"\tlinux\t/@/boot/vmlinuz-{k} root=UUID=uuid-root ro rootflags=subvol=@ ", cfg)
            self.assertIn(f"\tinitrd\t/@/boot/intel-uc.img /@/boot/initramfs-{k}.img\n", cfg)
            self.assertIn(f"in_gentoo lsinitrd -m /boot/initramfs-{k}.img", log)
        for f in ("vmlinuz-6.18.65-gentoo-dist.old", "initramfs-6.18.65-gentoo-dist.img.old", "intel-uc.img"):
            self.assertIn(f"boot/{f}", files)
        self.assertNotIn("etc/kernel/install.conf", files)
        self.assertEqual(files["etc/init.d/agetty.ttyS0"], "-> agetty")
        self.assertIn("in_gentoo rc-update add agetty.ttyS0 default", log)
        self.assertNotIn("rc-update add lvm", log)
        self.assertIn("# BackShot1 Thinkpad: binary packages first, UEFI.", files["etc/portage/make.conf"])
        self.assertIn('MAKEOPTS="-j4 -l4"', files["etc/portage/make.conf"])

    def test_btrfs_guest_needs_two_slots(self):
        rc, log, _, out = self.run_mode("guest-btrfs", STUB_ONE_SLOT=1)
        self.assertNotEqual(rc, 0)
        self.assertIn("older than series 6.18: one slot only", out)
        self.assertNotIn("emerge --noreplace sys-fs", log)

    def test_btrfs_guest_microcode_on_grubs_lines(self):
        """No microcode image: the build stops."""
        text = GENTOO_SH.read_text().replace('sys-firmware/intel-microcode"; BOOT=compat', 'sys-firmware/intel-microcod"; BOOT=compat')
        self.assertNotEqual(text, GENTOO_SH.read_text())
        rc, _, _, out = run_gentoo_sh(text, "guest-btrfs")
        self.assertNotEqual(rc, 0)
        self.assertIn("no /boot/intel-uc.img", out)

    def test_sdboot_guest(self):
        """gentoo-sdboot (GF5): systemd-boot by bootctl install, no GRUB,
        installkernel's bls layout putting the kernel and dracut's initrd
        on the ESP under the machine ID, the entry's options from
        /etc/kernel/cmdline."""
        log, files, _ = self.ok("guest-sdboot")
        mid = "0123456789abcdef0123456789abcdef"
        k = "6.18.65-gentoo-dist"
        use = files["etc/portage/package.use/gentoo-guest"]
        self.assertEqual(use.splitlines()[0], "sys-kernel/installkernel dracut systemd systemd-boot")
        self.assertIn("sys-apps/systemd boot\n", use)
        self.assertNotIn("cryptsetup", use)
        self.assertNotIn("grub", log)
        self.assertNotIn("etc/default/grub", files)
        self.assertIn("in_gentoo env SYSTEMD_RELAX_ESP_CHECKS=1 bootctl install --no-variables --esp-path=/efi\n"
                      "in_gentoo env SYSTEMD_RELAX_ESP_CHECKS=1 emerge --noreplace sys-kernel/gentoo-kernel-bin\n", log)
        self.assertEqual(files["etc/kernel/cmdline"], "root=UUID=uuid-vda3 ro console=tty0 console=ttyS0,115200n8\n")
        self.assertIn("options root=UUID=uuid-vda3 ro console=tty0", files[f"efi/loader/entries/{mid}-{k}.conf"])
        for f in ("linux", "initrd"):
            self.assertIn(f"efi/{mid}/{k}/{f}", files)
        self.assertIn(f"in_gentoo lsinitrd -m /efi/{mid}/{k}/initrd", log)
        self.assertNotIn("etc/kernel/install.conf", files)
        self.assertNotIn("etc/crypttab", files)
        self.assertIn("UUID=uuid-vda3  /      ext4  defaults,noatime    0 1\n", files["etc/fstab"])
        self.assertIn("UUID=uuid-vda1  /efi   vfat  umask=0077          0 2\n", files["etc/fstab"])

    def test_uki_guest(self):
        """gentoo-uki (GF8): gentoo-sdboot's install with the prebuilt
        generic UKI: no initramfs made, no dracut."""
        log, files, _ = self.ok("guest-uki")
        mid = "0123456789abcdef0123456789abcdef"
        use = files["etc/portage/package.use/gentoo-guest"]
        self.assertEqual(use.splitlines()[0], "sys-kernel/installkernel systemd systemd-boot uki")
        self.assertIn("sys-kernel/gentoo-kernel-bin generic-uki -initramfs\n", use)
        self.assertIn(f"efi/EFI/Linux/{mid}-6.18.65-gentoo-dist.efi", files)
        self.assertNotIn("lsinitrd", log)
        self.assertNotIn("dracut", log)
        self.assertNotIn("etc/kernel/cmdline", files)
        self.assertNotIn("grub", log)

    def test_luks_guest(self):
        """gentoo-luks (GF6a): OpenRC over LUKS2 by dracut's crypt module
        without systemd (crypttab's key file in the image, cryptroot-ask,
        rd.luks.uuid), /boot ext4 outside it, and the second LUKS2 that
        OpenRC's dmcrypt opens from /etc/conf.d/dmcrypt with a key file on /."""
        log, files, out = self.ok("guest-luks")
        self.assertIn("mount -t ext4 /dev/vg0/root @T/root\nmount_boot\n", log)
        self.assertEqual(files["etc/cryptsetup-keys.d/cryptroot.key"], "k3y")
        self.assertEqual(files["etc/cryptsetup-keys.d/cryptdata.key"], "r4nd0m")
        self.assertIn("cryptsetup -q luksFormat --type luks2 --key-file - /dev/vda3\n"
                      "cryptsetup luksAddKey --key-file - /dev/vda3 @T/root/etc/cryptsetup-keys.d/cryptdata.key\n"
                      "cryptsetup open --key-file @T/root/etc/cryptsetup-keys.d/cryptdata.key /dev/vda3 cryptdata\n"
                      "mkfs.ext4 -q -F /dev/mapper/cryptdata\n"
                      "mount -t ext4 --mkdir /dev/mapper/cryptdata @T/root/srv/data\n", log)
        self.assertEqual(files["etc/crypttab"], "cryptroot\tUUID=uuid-vda4\t/etc/cryptsetup-keys.d/cryptroot.key\tluks,discard\n")
        self.assertIn("\ntarget=cryptdata\nsource='UUID=uuid-vda3'\nkey='/etc/cryptsetup-keys.d/cryptdata.key'\n",
                      files["etc/conf.d/dmcrypt"])
        fstab = files["etc/fstab"]
        self.assertIn("UUID=uuid-vda2  /boot  ext4  defaults,noatime    0 2\n", fstab)
        self.assertIn("UUID=uuid-home  /home  xfs   defaults,noatime    0 2\n", fstab)
        self.assertIn("UUID=uuid-cryptdata  /srv/data  ext4  defaults,noatime  0 2\n", fstab)
        self.assertIn("UUID=uuid-swap  none   swap  sw                  0 0\n", fstab)
        self.assertIn("in_gentoo rc-update add lvm boot\nin_gentoo rc-update add dmcrypt boot\n", log)
        self.assertEqual(files["etc/portage/package.use/gentoo-guest"].splitlines()[0], "sys-kernel/installkernel dracut grub")
        self.assertIn("in_gentoo emerge --noreplace sys-fs/lvm2 sys-fs/xfsprogs sys-fs/dosfstools sys-boot/grub "
                      "sys-boot/efibootmgr net-misc/dhcpcd net-dns/avahi sys-kernel/installkernel sys-fs/cryptsetup\n", log)
        cfg = files["boot/grub/grub.cfg"]
        self.assertRegex(cfg, r"\tlinux\t/vmlinuz-6\.18\.65-gentoo-dist .* rd\.luks\.uuid=uuid-vda4")
        self.assertIn('install_items+=" /etc/cryptsetup-keys.d/cryptroot.key "', files["etc/dracut.conf.d/10-backotter-luks.conf"])
        self.assertNotIn("ugrd", log)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram", log)

    def test_luks_guest_refuses_systemds_crypt(self):
        """Under OpenRC the image has no systemd module, and its crypt is
        cryptroot-ask's."""
        rc, _, _, out = self.run_mode("guest-luks", STUB_MODULES="'base lvm crypt systemd'")
        self.assertNotEqual(rc, 0)
        self.assertIn("has systemd's module under OpenRC", out)
        rc, _, _, out = self.run_mode("guest-luks", STUB_MODULES="'base lvm'")
        self.assertNotEqual(rc, 0)
        self.assertIn("has no crypt module", out)

    def test_ugrd_guest(self):
        """gentoo-ugrd (GF7, D6): LUKS2 holding btrfs @ and @home, /boot
        ext4 outside it, installkernel[ugrd,grub] and ugrd's config.toml
        (the container's UUID, its key file in the image), no crypttab, no
        rd.luks, no lvm service; the image read back with bsdtar."""
        log, files, out = self.ok("guest-ugrd")
        self.assertIn("mount -t btrfs -o noatime,subvol=@ /dev/mapper/cryptroot @T/root\n", log)
        self.assertEqual(files["etc/portage/package.use/gentoo-guest"].splitlines()[0], "sys-kernel/installkernel ugrd grub")
        self.assertIn("in_gentoo emerge --noreplace sys-fs/btrfs-progs sys-fs/cryptsetup sys-fs/dosfstools sys-boot/grub "
                      "sys-boot/efibootmgr net-misc/dhcpcd net-dns/avahi sys-kernel/installkernel sys-kernel/ugrd\n", log)
        self.assertEqual(files["etc/ugrd/config.toml"].splitlines()[2:], [
            "[cryptsetup.cryptroot]", 'uuid = "uuid-vda4"',
            'key_file = "/etc/cryptsetup-keys.d/cryptroot.key"', "include_key = true"])
        self.assertEqual(files["etc/cryptsetup-keys.d/cryptroot.key"], "k3y")
        self.assertNotIn("etc/crypttab", files)
        self.assertNotIn("etc/dracut.conf.d/10-backotter-luks.conf", files)
        self.assertIn("UUID=uuid-vda2  /boot  ext4  defaults,noatime    0 2\n", files["etc/fstab"])
        self.assertIn("UUID=uuid-cryptroot  /      btrfs  defaults,noatime,subvol=@      0 0\n", files["etc/fstab"])
        cfg = files["boot/grub/grub.cfg"]
        self.assertRegex(cfg, r"\tlinux\t/vmlinuz-6\.18\.65-gentoo-dist .*rootflags=subvol=@")
        self.assertNotIn("rd.luks", cfg)
        self.assertNotIn("rc-update add lvm", log)
        self.assertNotIn("lsinitrd", log)
        self.assertIn("grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram", log)
        self.assertIn("bsdtar -tf @T/root/boot/initramfs-6.18.65-gentoo-dist.img\n", log)
        rc, _, _, out = self.run_mode("guest-ugrd", STUB_UGRD_FILES="'usr/bin/cryptsetup x/btrfs.ko'")
        self.assertNotEqual(rc, 0)
        self.assertIn("ugrd's initramfs-6.18.65-gentoo-dist.img has no etc/cryptsetup-keys.d/cryptroot.key", out)

    def test_new_layouts_in_common_sh(self):
        """common.sh partitions efi-btrfs, efi-root and efi-uki (the last two
        with the x86-64 root type) and mounts their ESP at /efi."""
        c = COMMON_SH.read_text()
        self.assertIn("efi-btrfs|efi-root|efi-uki)\n", c)
        self.assertIn("[[ $LAYOUT == efi-btrfs ]] || root_type=4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709", c)
        self.assertIn('elif [[ $LAYOUT == efi-btrfs || $LAYOUT == efi-root || $LAYOUT == efi-uki ]]; then\n'
                      '        mkfs.fat -F 32 -n EFI "$ESP_PART" >/dev/null\n'
                      '        mount -t vfat --mkdir "$ESP_PART" /mnt/efi\n', c)

    def test_make_bootstrap_and_rebuild_cases(self):
        """make-bootstrap.sh's cases for the three guests; rebuild-one.sh's,
        each taking the stage3 of the rebuild-inputs folder it shares."""
        mb = (TESTVM / "make-bootstrap.sh").read_text()
        for g, layout, stage3 in (("gentoo-btrfs", "efi-btrfs", "openrc"), ("gentoo-sdboot", "efi-root", "systemd"),
                                  ("gentoo-uki", "efi-uki", "systemd"), ("gentoo-luks", "efi-luks-lvm", "openrc"),
                                  ("gentoo-ugrd", "efi-luks-btrfs", "openrc")):
            fs = "btrfs" if g in ("gentoo-btrfs", "gentoo-ugrd") else "ext4"
            self.assertIn(f"    {g}) name={g} root_fs={fs} script=gentoo firmware=uefi layout={layout} DISK_SIZE=20G stage3={stage3}\n", mb)
        ro = (TESTVM / "rebuild-one.sh").read_text()
        for g, src in (("gentoo-btrfs", "gentoo"), ("gentoo-sdboot", "gentoo-systemd"), ("gentoo-uki", "gentoo-systemd"),
                       ("gentoo-luks", "gentoo"), ("gentoo-ugrd", "gentoo")):
            self.assertIn(f'{g}) cmd=(asm $T/make-bootstrap.sh {g} "$W") ;;', ro)
            r = subprocess.run([BASH, str(TESTVM / "rebuild-one.sh"), "--inputs", g], capture_output=True, text=True)
            self.assertEqual(r.stdout.split("\n")[:2], [f"own {g}", f"own {src}"], r.stdout + r.stderr)

    def test_vm_run_options(self):
        """vm-run-options as make-bootstrap.sh writes it: 4 GiB for
        gentoo-luks alone (bko-holt's dump needs twice a key slot's Argon2
        memory to try the key file), none for a BIOS guest; and GuestTest2
        reserves for the same."""
        mb = (TESTVM / "make-bootstrap.sh").read_text()
        m = re.search(r"^if \[\[ \$firmware != bios \]\]; then\n(?:    .*\n)*?    echo .*>vm-run-options\nfi\n", mb, re.M)
        self.assertTrue(m, "no vm-run-options in make-bootstrap.sh")
        self.assertEqual(mb.count(">vm-run-options"), 1)
        plain = "--uefi --no-secure-boot\n"
        for name, firmware, want in (("gentoo", "uefi", plain), ("gentoo-systemd", "uefi", plain),
                                     ("gentoo-btrfs", "uefi", plain), ("gentoo-sdboot", "uefi", plain),
                                     ("gentoo-uki", "uefi", plain), ("gentoo-ugrd", "uefi", plain),
                                     ("chimera-uefi", "uefi", plain), ("alpine324", "bios", None),
                                     ("gentoo-luks", "uefi", "--uefi --no-secure-boot --memory 4096\n")):
            with self.subTest(name=name), tempfile.TemporaryDirectory(prefix="gentoo-opts-") as d:
                r = subprocess.run([BASH, "-euo", "pipefail", "-c", f"name={name} firmware={firmware}\n" + m.group(0)],
                                   cwd=d, capture_output=True, text=True)
                self.assertEqual(r.returncode, 0, r.stderr)
                f = Path(d, "vm-run-options")
                self.assertEqual(f.read_text() if f.exists() else None, want)
        spec = json.loads((TESTVM / "test2" / "guest" / "spec.json").read_text())["entries"]
        self.assertEqual({g: e["memory"] for g, e in spec.items() if g.startswith("gentoo") and "memory" in e},
                         {"gentoo-luks": 4096})


class Lifecycle(unittest.TestCase):
    """The run's own housekeeping, from the script's text: one run at a
    time, the exit file last, the old partitions' GUIDs kept on the drive
    across a failed run, out of the caller's directory, no fixed names in
    the stick's /tmp."""

    def before(self, a, b, text=TEXT):
        i, j = text.find(a), text.find(b)
        self.assertGreaterEqual(i, 0, a)
        self.assertGreaterEqual(j, 0, b)
        self.assertLess(i, j, f"{a!r} isn't before {b!r}")

    def test_exit_file_last(self):
        body = function("on_exit")
        self.before('cp "$STATE/install.log"', 'mv -f "$STATE/exit.tmp" "$STATE/exit"', body)
        self.before("sync", 'mv -f "$STATE/exit.tmp"', body)
        self.assertNotIn('>"$STATE/exit"', body)
        self.before("trap '' HUP PIPE INT TERM", "unmount_all", body)

    def test_tee_outlives_a_dropped_connection(self):
        self.assertIn("exec > >(trap '' HUP PIPE; exec tee --output-error=warn -a \"$STATE/install.log\") 2>&1", TEXT)

    def test_lock_before_anything_is_touched(self):
        detach = TEXT[TEXT.index('if [[ $detach == yes ]]; then'):]
        self.before("take_lock", 'rm -f "$STATE/exit" "$STATE/pid"', detach)
        self.before("take_lock", '>"$STATE/install.log" 2>&1 </dev/null &', detach)
        rest = TEXT[TEXT.index('[[ $EUID -eq 0 ]] || die "run it as root"\nmkdir -p "$STATE"'):]
        self.before("take_lock", 'echo $$ >"$STATE/pid"', rest)
        self.before("take_lock", ': >"$STATE/install.log"', rest)
        self.before("take_lock", "trap on_exit EXIT", rest)
        self.assertNotIn("kill -0", TEXT)

    def test_out_of_the_callers_directory(self):
        self.before("\ncd /\n", "if [[ $detach == yes ]]; then")
        self.before("SELF=$(readlink -f \"$0\")", "\ncd /\n")

    def test_old_partuuids_kept_across_a_failed_run(self):
        self.before('>>"$ledger"', "xargs -r wipefs -aq")
        self.before('sync "$ledger"', "xargs -r wipefs -aq")
        self.before("old_partuuids=$(grep", "xargs -r wipefs -aq")
        self.assertRegex(TEXT, r'(?m)^ledger=\$inputs/old-partuuids$')
        # Dropped only once the entries are gone and gentoo is first.
        self.before("BootOrder doesn't start with", 'rm -f "$ledger"')

    def test_no_fixed_names_in_tmp(self):
        g = GENTOO_SH.read_text()
        self.assertNotIn("/tmp/", g)
        self.assertIn("GENTOO_TMP=${GENTOO_TMP:-/tmp}", g)
        self.assertRegex(TEXT, r"(?m)^GENTOO_TMP=\$STATE/tmp\b")
        self.assertIn('[[ -z $GENTOO_TMP ]] || rm -rf "$GENTOO_TMP"', function("on_exit"))

    @unittest.skipUnless(sys.platform.startswith("linux"), "GNU tee")
    def test_cleanup_survives_a_dropped_connection(self):
        """Without --detach, SSH gone: SIGHUP to the whole group and the
        terminal's end of the pipe closed; the script's own tee line keeps
        logging, and a cleanup like on_exit's runs to its end, all of it in
        the log."""
        line = re.search(r"^    (exec > >\(.*\) 2>&1)$", TEXT, re.M).group(1)
        # The long command is a fresh bash that says "started" itself and
        # then execs sleep: SIGHUP stays at its default there, so the group's
        # SIGHUP always kills it. A plain "echo started; sleep 60" let the
        # SIGHUP land between fork and exec of sleep, where the script's own
        # handler (inherited by the fork) swallowed it: sleep lived its 60 s.
        with tempfile.TemporaryDirectory() as d:
            script = (f"STATE={d}\n{line}\n"
                      "on_exit() { trap '' HUP PIPE INT TERM; sleep 1; for i in $(seq 300); do echo cleanup-$i; done; "
                      "echo done >\"$STATE/finished\"; }\n"
                      f"trap on_exit EXIT\n{BASH} -c 'echo started; exec sleep 60'\n")
            p = subprocess.Popen([BASH, "-c", script], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                 start_new_session=True)
            try:
                self.assertEqual(p.stdout.readline().strip(), b"started")
                p.stdout.close()
                os.killpg(p.pid, signal.SIGHUP)
                p.wait(timeout=120)  # a bound for a loaded controller, not a pace
            finally:
                if p.poll() is None:
                    os.killpg(p.pid, signal.SIGKILL)
                    p.wait()
            log = Path(d, "install.log")
            deadline = time.monotonic() + 60  # tee drains the pipe after bash is gone
            while "cleanup-300\n" not in log.read_text() and time.monotonic() < deadline:
                time.sleep(0.1)
            self.assertTrue(Path(d, "finished").exists())
            self.assertIn("cleanup-300\n", log.read_text())

    @unittest.skipUnless(os.path.isdir("/proc/self/fd") and shutil.which("flock"), "Linux, with flock")
    def test_take_lock(self):
        """A second run is refused while the first holds the lock; the
        detached run, with its parent's fd 9, takes it again."""
        with tempfile.TemporaryDirectory() as d:
            body = function("die") + function("take_lock")
            env = {"PATH": os.environ["PATH"], "LC_ALL": "C"}
            first = subprocess.Popen([BASH, "-c", f'STATE={d}\n{body}take_lock\necho 1 >{d}/pid\necho held\nsleep 30'],
                                     stdout=subprocess.PIPE, text=True, env=env)
            try:
                self.assertEqual(first.stdout.readline().strip(), "held")
                r = subprocess.run([BASH, "-c", f"STATE={d}\n{body}take_lock\necho took"],
                                   capture_output=True, text=True, env=env, timeout=30)
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn("already running as pid 1", r.stderr)
            finally:
                first.kill()
                first.wait()
            # The parent's lock, inherited by its child: the child takes it.
            script = (f"export STATE={d}\n{body}take_lock\nexport -f die take_lock\n"
                      f"{BASH} -c 'take_lock && echo child-took'")
            r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=env, timeout=30)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertIn("child-took", r.stdout)
            # Free again once both are gone.
            r = subprocess.run([BASH, "-c", f"STATE={d}\n{body}take_lock\necho took"],
                               capture_output=True, text=True, env=env, timeout=30)
            self.assertEqual(r.returncode, 0, r.stderr)


class SecureBoot(shtools.SecureBootRead, unittest.TestCase):
    """The Secure Boot refusal (secure_boot_on, run on the rescue stick, whose
    od is uutils'): fails closed, as Gentoo's GRUB here is unsigned; the
    variable under EFI_GLOBAL_VARIABLE's GUID (a wrong one hid it before);
    checked once efivarfs is mounted, before the disk is erased."""
    SB_TEXT = TEXT
    SB_ASSIGN = "SECURE_BOOT_VAR="
    SB_CALL = 'if secure_boot_on "$SECURE_BOOT_VAR"; then\n    die "Secure Boot is on'
    SB_AFTER = ("findmnt -rn /sys/firmware/efi/efivars >/dev/null || mount -t efivarfs",)
    SB_BEFORE = ('say "erasing $DISK"',)

    def sb_body(self):
        return function("secure_boot_on")

    def sb_run(self, v, first):
        return shtools.sb_check(function("die") + self.sb_body(), v, first, bash=BASH)


if __name__ == "__main__":
    unittest.main()
