"""openkylin-bootstrap.sh (testvm/realworld: openKylin 3.0 SP1 on the
Thinkpad, the Lenovo A100, from the rescue stick, by its own installer's
z.sh and scripts in a chroot of the ISO's live root, "Full install" with
"Full disk encryption") and its QEMU rehearsal: the arguments, the pins
(the ISO, its squashfs past ISO 9660's 4 GiB, the live command line), and
the script's own functions run from its text: autopart-efi.sh's sizes and
the LVs lvcreate makes of them, 10partition-efi's partition table as parted
-m prints it, its crypttab line, 27generate-fstab's mounts, the GUI's edits
of the preseeded config (and the installer's get_value_bytearray reading the
secrets back), the passphrase's shape, the kernel command line's mode words,
the three jobs this run adds to the installer's and their places in its
glob order.  The rehearsal: what it stages, its disk and drive sizes, and
bs1-luks's lk_tab_edit making the family D crypttab line it expects.  No
root, no disk: the script stops at its root check."""

import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("openkylin-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "openkylin-bootstrap.sh"
QEMU = TESTVM / "realworld" / "openkylin-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
ISO = "/mnt/bs1-backup/backshot1/openkylin/openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso"
KEYS = "/mnt/bs1-backup/backshot1/keys"
# The A100's Samsung PM9C1a 512 GB (1,000,215,216 sectors): fdisk -s / 1024.
A100_MIB = 512110190592 // 1048576
PARTUUID = "6a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d"


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name, text=TEXT):
    m = re.search(rf"^{name}=(\S+)$", text, re.M)
    assert m, f"no {name}= in {SCRIPT.name}"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("EFI_MIB", "BOOT_MIB", "EXTENT_MIB", "LUKS_HDR_MIB"))
FUNCTIONS = ("die", "check_passphrase", "cmdline_ok", "layout_mib", "lv_mib", "swap_lv_mib", "table_ok",
             "map_name", "crypttab_line", "fstab_ok", "gui_cfg", "cfg_keys_ok", "job_scrub_passphrase",
             "job_scrub_password", "job_backshot1")

# A preseeded ky-installer.cfg shaped as the ISO's (its sections and keys, in
# its order; its comments are left out).
SEED = """[Encrypty]
encrypty=false
encryptyPWD=@ByteArray(qwer1234)
lvm=false

[config]
autologin=0
automatic-installation=1
devpath=
enable-swapfile=false
factory-backup=0
hostname=kylin-pc
language=zh_CN
password=@ByteArray(qwer1234)
reboot=1
timezone=Asia/Shanghai
username=kylin
data-device=
oem-config=false
data-unformat=false
edition=default
security=false

[custompartition]
disk-custom=false

[setting]

[specialmodel]
"""

# kylin-os-installer's get_value_bytearray (scripts/utils), the way the
# installer reads encryptyPWD and password back.
GET_VALUE_BYTEARRAY = r'''
get_value_bytearray() {
    local key=$1 value value1
    value=$(grep "^$key=" "$CONFIGFILE")
    if ! grep -Eq "^$key=.?@ByteArray" $CONFIGFILE; then echo "${value#*=}"; return 0; fi
    value1=$(echo "${value#*\(}")
    echo "${value1%)*}"
}
'''


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out

    def ok(self, body, stdin=None):
        return self.sh(body, stdin)[0] == 0

    def tmp(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        return f.name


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
        self.accepted("S7XMNF0Y787118", ISO, KEYS, "thinkpad")
        self.accepted("BKOOKYTEST", ISO, KEYS, "okytest")

    def test_bad_command_lines(self):
        self.refused("usage:")
        self.refused("usage:", "S7XMNF0Y787118", ISO, KEYS)
        self.refused("usage:", "S7XMNF0Y787118", ISO, KEYS, "thinkpad", "extra")
        self.refused("isn't a plain serial number", "S7X MNF", ISO, KEYS, "thinkpad")
        self.refused("isn't a plain serial number", "S7X;rm", ISO, KEYS, "thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "Thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "-thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "think.pad")
        self.refused("absolute paths", "S7XMNF0Y787118", "o.iso", KEYS, "thinkpad")
        self.refused("absolute paths", "S7XMNF0Y787118", ISO, "keys", "thinkpad")
        self.refused("not openKylin-Desktop-V3.0-SP1-20261110-x86_64.iso", "S7XMNF0Y787118", "/x/other.iso", KEYS, "thinkpad")


class Pins(unittest.TestCase):
    def test_iso_and_squashfs(self):
        self.assertEqual(pinned("ISO_SHA256"), "637d7ea4755b8aaa9315ed6f0e1423e5635f3834971f1dc27c6d4e6b0e6015f0")
        self.assertEqual(int(pinned("ISO_BYTES")), 7640821760)
        size, cut = int(pinned("SQUASH_BYTES")), int(pinned("SQUASH_ISO_BYTES"))
        # genisoimage -allow-limited-size: the directory record keeps the
        # size modulo 2^32.
        self.assertEqual(cut, size % 2**32)
        self.assertGreater(size, 2**32)
        start = int(pinned("SQUASH_BLOCK")) * 2048
        self.assertLessEqual(start + size, int(pinned("ISO_BYTES")))
        self.assertEqual(pinned("SQUASH_SHA256"), "b4fef625579eb5e4334c977926f49b7e545629907fb9cef0675680e57f986b8a")
        self.assertIn('iflag=skip_bytes,count_bytes skip=$((SQUASH_BLOCK * 2048)) count="$SQUASH_BYTES"', TEXT)

    def test_installer_choices(self):
        # The ISO's "Install openKylin" GRUB entry; 10partition-efi's SM4
        # branch; the VG; the GUI's user, language and zone.
        self.assertIn('LIVE_CMDLINE="BOOT_IMAGE=/casper/vmlinuz boot=casper only-ubiquity locale=zh_CN quiet splash ignore_uuid"', TEXT)
        self.assertEqual(pinned("CIPHER"), "sm4-xts-plain64")
        self.assertEqual(int(pinned("KEY_BITS")), 256)
        self.assertEqual(pinned("VG"), "kylin-vg")
        self.assertEqual(pinned("LIVE_USER"), "openkylin")
        self.assertEqual((pinned("USERNAME"), pinned("LANGUAGE"), pinned("TZONE")), ("bko", "en_US", "Europe/Paris"))
        self.assertIn('live bash -c "cd $SCRIPTS && exec bash z.sh"', TEXT)
        self.assertNotIn("virtual-machine", function("gui_cfg"))

    def test_kubuntu_serial_checks(self):
        kub = (TESTVM / "realworld" / "kubuntu-bootstrap.sh").read_text()
        start = kub.index("holder() {")
        end = kub.index("part() {", start)
        self.assertIn(kub[start:end], TEXT)


class Layout(Base):
    def layout(self, mib, mem_kb):
        rc, out, _ = self.sh(f"layout_mib {mib} {mem_kb}")
        return rc, out.split()

    def test_a100(self):
        # 512,110,190,592 bytes, MemTotal of an 8 GiB machine (about 7.6 GiB).
        rc, got = self.layout(A100_MIB, 7950000)
        self.assertEqual(rc, 0)
        self.assertEqual(A100_MIB, 488386)
        self.assertEqual(got, ["512", "2048", "54265", "9316", "102400", "319845"])
        self.assertEqual(self.out("lv_mib 319845; lv_mib 54265; lv_mib 102400").split(), ["319848", "54268", "102400"])
        # p3: from 2561 MiB to the last usable sector, in whole MiB.
        p3 = (512110190592 - 34 * 512) // 1048576 - 2561
        self.assertEqual(self.out(f"swap_lv_mib {p3} 102400 319845 54265").strip(), "9292")

    def test_rehearsal_disk(self):
        # 96 GiB, 8 GiB of RAM in QEMU: the root LV takes the ostree repo
        # (14.2 GiB), the squashfs's copy (7 GiB) and the rest: > 26 GiB.
        rc, got = self.layout(96 * 1024, 8140000)
        self.assertEqual(rc, 0)
        efi, boot, backup, swap, root, data = map(int, got)
        self.assertEqual(backup, 16384)
        self.assertGreater(root, 26 * 1024)
        self.assertEqual(root + data + backup + swap + efi + boot, 96 * 1024)

    def test_rules(self):
        # Free under 200 GiB with 60% over 100 GiB: half.
        rc, got = self.layout(220000, 8000000)
        free = 220000 - 512 - 2048 - 24444 - 9375
        self.assertEqual(got, ["512", "2048", "24444", "9375", str(free // 2), str(free - free // 2)])
        # Backup and swap at their caps.
        rc, got = self.layout(2000000, 60000000)
        self.assertEqual(got[2:5], ["102400", "64000", "102400"])
        # Root at its 16 GiB floor; a disk too small for that.
        rc, got = self.layout(50000, 8000000)
        self.assertEqual(got[4], "16384")
        rc, _ = self.layout(60000, 8000000)
        self.assertEqual(rc, 0)
        rc, _ = self.layout(30000, 8000000)
        self.assertNotEqual(rc, 0)


def parted_m(sector, disk_sectors, rows):
    out = ["BYT;", f"/dev/nvme0n1:{disk_sectors}s:nvme:{sector}:{sector}:gpt:SAMSUNG MZ9L4512HBLU-00BMV:;"]
    out += [f"{n}:{s}s:{e}s:{e - s + 1}s:{fs}:{name}:{flags};" for n, s, e, fs, name, flags in rows]
    return "\n".join(out) + "\n"


class Table(Base):
    def rows(self, sector, disk):
        m = 1048576 // sector
        last = disk - (34 if sector == 512 else 6)
        return [(1, m, 513 * m - 1, "fat32", "EFI", "boot, esp"), (2, 513 * m, 2561 * m - 1, "ext4", "boot", ""),
                (3, 2561 * m, last, "", "SYSROOT", "")]

    def test_512(self):
        disk = 1000215216
        self.assertTrue(self.ok("table_ok 512", parted_m(512, disk, self.rows(512, disk))))

    def test_4096(self):
        disk = 125026902
        self.assertTrue(self.ok("table_ok 4096", parted_m(4096, disk, self.rows(4096, disk))))

    def test_wrong(self):
        disk = 1000215216
        rows = self.rows(512, disk)
        for i, bad in ((0, (1, 2048, 1050623, "fat32", "EFI", "")), (1, (2, 1050624, 5244927, "ext4", "BOOT", "")),
                       (2, (3, 5244928, disk - 10000, "", "SYSROOT", "")), (0, (1, 4096, 1050623, "fat32", "EFI", "esp"))):
            r = list(rows)
            r[i] = bad
            self.assertFalse(self.ok("table_ok 512", parted_m(512, disk, r)), bad)
        self.assertFalse(self.ok("table_ok 512", parted_m(512, disk, rows[:2])))


class Tabs(Base):
    def test_crypttab(self):
        self.assertEqual(self.out(f"crypttab_line /dev/nvme0n1 {PARTUUID}"), f"nvme0n1p3_crypt PARTUUID={PARTUUID} none luks\n")
        self.assertEqual(self.out(f"crypttab_line /dev/sda {PARTUUID}"), f"sda3_crypt PARTUUID={PARTUUID} none luks\n")
        self.assertEqual(self.out("map_name /dev/nvme0n1; map_name /dev/sda; map_name /dev/mmcblk0"),
                         "nvme0n1p3_crypt\nsda3_crypt\nmmcblk0p3_crypt\n")

    # genfstab -p -U /sysroot's lines, then 27generate-fstab's sed and echo -e.
    FSTAB = ("# /dev/mapper/kylin--vg-root\nUUID=1111\t/         \text4      \trw,relatime\t0 1\n\n"
             "# /dev/nvme0n1p2 LABEL=SYSBOOT\nUUID=2222\t/boot     \text4      \trw,relatime\t0 2\n\n"
             "# /dev/nvme0n1p1 LABEL=ESP\nUUID=3333\t/boot/efi \tvfat      \trw,relatime,fmask=0022\t0 2\n\n"
             "# /dev/mapper/kylin--vg-backup\nUUID=4444\t/backup     \text4     \tnoauto     \t0 0\n\n"
             "# /dev/mapper/kylin--vg-swap\nUUID=5555\tnone      \tswap      \tdefaults  \t0 0\n\n"
             "UUID=6666     \t/data     \tnone     \trw,relatime     \t0 0\n"
             "/data/home     \t/home     \tnone     \tdefaults,bind     \t0 0\n"
             "/data/root     \t/root     \tnone     \tdefaults,bind     \t0 0\n")

    def test_fstab(self):
        self.assertTrue(self.ok("fstab_ok", self.FSTAB))
        for drop in ("/home", "\tswap", "/boot/efi"):
            text = "".join(l + "\n" for l in self.FSTAB.splitlines() if drop not in l)
            self.assertFalse(self.ok("fstab_ok", text), drop)
        self.assertFalse(self.ok("fstab_ok", self.FSTAB.replace("noauto", "rw,relatime")))


class Config(Base):
    def cfg(self, key=b"abcdefgh12", pw=b"pwpwpwpwpw1234", dev="/dev/nvme0n1"):
        k, p = self.tmp(key), self.tmp(pw)
        return self.out(f"gui_cfg {p} {k} {dev} thinkpad bko en_US Europe/Paris", SEED)

    def test_gui_edits(self):
        cfg = self.cfg()
        lines = cfg.splitlines()
        self.assertEqual(lines[:5], ["[Encrypty]", "TPMEncrypt=false", "encrypty=true", "encryptyPWD=@ByteArray(abcdefgh12)", "lvm=false"])
        for kv in ("automatic-installation=1", "devpath=/dev/nvme0n1", "factory-backup=0", "hostname=thinkpad", "username=bko",
                   "password=@ByteArray(pwpwpwpwpw1234)", "autologin=0", "language=en_US", "timezone=Europe/Paris",
                   "data-customize-size=false", "enable-swapfile=false", "data-device=", "reboot=1", "disk-custom=false"):
            self.assertEqual(lines.count(kv), 1, kv)
        self.assertEqual(lines.index("data-customize-size=false"), lines.index("[config]") + 1)
        self.assertNotIn("virtual-machine", cfg)
        self.assertEqual(self.sh("cfg_keys_ok /dev/nvme0n1 thinkpad bko en_US Europe/Paris", cfg)[0], 0)

    def test_keys_check_refuses(self):
        cfg = self.cfg()
        for old, new in (("encrypty=true", "encrypty=false"), ("devpath=/dev/nvme0n1", "devpath=/dev/sda"),
                         ("lvm=false", "lvm=true"), ("hostname=thinkpad", "hostname=thinkpad\nhostname=x"),
                         ("reboot=1", "reboot=1\nvirtual-machine=true"), ("encryptyPWD=@ByteArray(abcdefgh12)", "")):
            rc, _, err = self.sh("cfg_keys_ok /dev/nvme0n1 thinkpad bko en_US Europe/Paris", cfg.replace(old, new))
            self.assertNotEqual(rc, 0, new)
            self.assertIn("wrong or missing", err)

    def test_installer_reads_the_secrets_back(self):
        # Every passphrase check_passphrase lets through comes back from the
        # config as the installer's get_value_bytearray reads it.
        for key in (b"abcdefgh", b"pa(ss)wo;rd,=#x", b"a b c d e f", b"x" * 512, b"~!@$%^&*()_+{}|:<>?`'"):
            k = self.tmp(key)
            cfgfile = self.tmp(self.cfg(key=key).encode())
            rc, _, _ = self.sh(f"check_passphrase {k}")
            self.assertEqual(rc, 0, key)
            got = self.out(f'CONFIGFILE={cfgfile}\n{GET_VALUE_BYTEARRAY}\nprintf "%s" "$(get_value_bytearray encryptyPWD)" | od -An -tx1')
            want = subprocess.run(["od", "-An", "-tx1"], input=key, capture_output=True).stdout.decode()
            self.assertEqual(got, want, key)

    def test_secrets_not_on_awks_command_line(self):
        body = function("gui_cfg")
        self.assertNotRegex(body, r"-v (pw|key|secret)=")
        self.assertIn('"$1" "$2" -', body)


class Passphrase(Base):
    def check(self, data):
        rc, out, err = self.sh(f"check_passphrase {self.tmp(data)}; echo good")
        return rc, out + err

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"x" * 512, b"~!@#$%^&*()_+ {}"):
            rc, out = self.check(p)
            self.assertEqual((rc, out), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"short", "8 to 512"), (b"x" * 513, "8 to 512"), (b"abcdefgh\n", "ends with a newline"),
                        (b"abcd\nefgh", "newline or CR"), (b"abcd\refgh", "newline or CR"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII"),
                        (b"abcd\x00efgh", "printable ASCII"), (b"abcd\\efgh", "QSettings"), (b'abcd"efgh', "QSettings"),
                        (b"-nabcdefg", "starts with -")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            self.assertNotIn(p.decode("latin-1"), out.replace("openkylin-bootstrap:", ""))


class Cmdline(Base):
    def test_rescue_lines(self):
        for line in ("BOOT_IMAGE=/casper/vmlinuz boot=casper quiet splash ---",
                     "BOOT_IMAGE=/vmlinuz root=UUID=1 ro console=ttyS0,115200",
                     "BOOT_IMAGE=/casper/vmlinuz boot=casper only-ubiquity locale=zh_CN quiet splash ignore_uuid"):
            self.assertTrue(self.ok("cmdline_ok", line + "\n"), line)

    def test_mode_words(self):
        for word in ("automatic", "ple-mode", "test-mode", "url=http://x/", "cfg=a.cfg", "factory-backup", "auti-mode",
                     "kyswapfile", "kylin-minimal", "oem-config/enable=true", "auditmode", "hooks=x"):
            self.assertFalse(self.ok("cmdline_ok", f"boot=casper {word} quiet\n"), word)


# The ISO's script directories (kylin-os-installer 0.2.2-0k1.19), names only.
PREPARE = ["00umount", "01set-dpms", "10partition", "10partition-custom", "10partition-efi", "10partition-efi-custom",
           "12mkfs-log", "13mount-target", "13mount-target-custom", "13mount-target-savedata", "15custom-parted-ui",
           "16copy-basic-filesystem", "18setup-swapfile", "20setup-chroot", "30mkfs-hw-sde", "32copy-kylin-os-installer"]
IN_CHROOT = ["00setup-timezone", "03setup-locale", "05setup-recovery-flag", "06setup-hostname", "15setup-sourceslist",
             "18setup-bootloader", "21setup-user", "27generate-fstab", "30update-initramfs", "321hw-next-boot", "32oem-test",
             "95install-extra-packages", "96-resetup-sourceslist", "97rsync-license", "99remove-packages", "99setup-edu",
             "99setup-oem-service", "genfstab"]


class Jobs(Base):
    def test_glob_order(self):
        # run_scripts_dir's ${dir}/* under the C.UTF-8 locale the script gives.
        for names, job, after, before in ((PREPARE, "11zz-bko-scrub", "10partition-efi-custom", "12mkfs-log"),
                                          (IN_CHROOT, "22zz-bko-scrub", "21setup-user", "27generate-fstab"),
                                          (IN_CHROOT, "98zz-bko-backshot1", "97rsync-license", "99remove-packages")):
            got = sorted(names + [job], key=lambda s: s.encode())
            i = got.index(job)
            self.assertEqual((got[i - 1], got[i + 1]), (after, before), job)
        for d, j in (("prepare", "11zz-bko-scrub"), ("in_chroot", "22zz-bko-scrub"), ("in_chroot", "98zz-bko-backshot1")):
            self.assertIn(f'"$L$SCRIPTS/{d}/{j}"', TEXT)

    def run_job(self, fn, root):
        text = self.out(fn).replace("/tmp/", f"{root}/tmp/").replace("/var/log/", f"{root}/var/log/")
        job = self.tmp(text.encode())
        # Sourced, as run_scripts_dir does, under the installer's set -e.
        r = subprocess.run([BASH, "-c", f"set -e\nPASSWORD=x\n. {job}\necho ${{PASSWORD-unset}}"],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_scrubs(self):
        # The jobs run on the live root's GNU sed (sed -i without a suffix).
        if subprocess.run(["sed", "--version"], capture_output=True).returncode != 0:
            self.skipTest("no GNU sed")
        cfg = Config.cfg(self)
        with tempfile.TemporaryDirectory() as root:
            for d in ("tmp", "var/log/installer"):
                os.makedirs(f"{root}/{d}")
            for f in ("tmp", "var/log/installer"):
                Path(f"{root}/{f}/ky-installer.cfg").write_text(cfg)
            self.assertEqual(self.run_job("job_scrub_passphrase", root), "unset\n")
            for f in ("tmp", "var/log/installer"):
                left = Path(f"{root}/{f}/ky-installer.cfg").read_text().splitlines()
                self.assertEqual(left, [l for l in cfg.splitlines() if not l.startswith("encryptyPWD=")])
            self.assertEqual(self.run_job("job_scrub_password", root), "unset\n")
            left = Path(f"{root}/tmp/ky-installer.cfg").read_text()
            self.assertNotIn("password=", left)
            self.assertIn("username=bko", left)

    def test_backshot1_job(self):
        job = self.out("job_backshot1")
        r = subprocess.run([BASH, "-n"], input=job, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        for want in ("install -y openssh-server", "PermitRootLogin prohibit-password", "/root/.ssh/authorized_keys",
                     "ssh_host_ed25519_key", "systemctl enable ssh.service avahi-daemon.service", "rm -f /usr/sbin/policy-rc.d",
                     "Dir::State::Lists=$bko_d/apt/lists"):
            self.assertIn(want, job)
        self.assertNotIn("passphrase", job)
        self.assertNotRegex(job, r"\(\s*\n|\|\| *true")    # no subshell, no swallowed failure: set -e stops the install
        self.assertIn('echo "deb [signed-by=$KEYRING] $ARCHIVE $s main cross pty"', TEXT)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_shellcheck(self):
        sc = shutil.which("shellcheck")
        if not sc:
            self.skipTest("no shellcheck")
        r = subprocess.run([sc, "-S", "error", str(SCRIPT), str(QEMU)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: openkylin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_staging(self):
        for want in ("backshot1/openkylin", "backshot1/keys", "openkylin-bootstrap.sh $SERIAL", "BKO-OPENKYLIN-INSTALL-OK",
                     "SERIAL=BKOOKYTEST HOST=okytest", "TDEV=nvme0n1 SIZE=96G", "-m 8192",
                     "nvme,drive=internal,serial=$SERIAL", "OVMF_CODE_4M.secboot.fd"):
            self.assertIn(want, QTEXT)
        self.assertIn("BKO-OPENKYLIN-INSTALL-OK", TEXT)

    def test_drive_holds_iso_and_squashfs(self):
        gib = int(re.search(r"^BIG_GIB=(\d+) ", QTEXT, re.M).group(1))
        self.assertGreater(gib * 2**30, (int(pinned("ISO_BYTES")) + int(pinned("SQUASH_BYTES"))) * 1.1)


class RehearsalBs1(unittest.TestCase):
    def test_stages_what_backshot1_stage_does(self):
        kub = (TESTVM / "realworld" / "kubuntu-bootstrap-qemu.sh").read_text()
        self.assertEqual(re.search(r'^BS1_SCRIPTS="[^"]*"', QTEXT, re.M).group(0),
                         re.search(r'^BS1_SCRIPTS="[^"]*"', kub, re.M).group(0))

    def bash(self, body):
        script = "MAP=nvme0n1p3_crypt BIG=mybig512\n" + function("want_record", QTEXT) + function("want_crypttab", QTEXT) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_record_fields(self):
        self.assertEqual(self.bash("want_record 0f1e D"),
                         "family=D generator=initramfs-tools volumes=nvme0n1p3_crypt:0f1e:D label=mybig512 "
                         "path=/backshot1/keys/disk-passphrase fstype=xfs\n")

    def test_family_d_crypttab_as_lk_tab_edit_writes_it(self):
        luks = (BS1 / "bs1-luks").read_text()
        with tempfile.NamedTemporaryFile("w", delete=False) as f:
            f.write(f"nvme0n1p3_crypt PARTUUID={PARTUUID} none luks\n")
        self.addCleanup(os.unlink, f.name)
        got = self.bash("LK_KEYSPEC=x LUKS_WAIT=30 UNLOCK_KEY=/usr/local/lib/backshot1/unlock-key\n"
                        + function("lk_tab_edit", luks) + f"lk_tab_edit {f.name} 'nvme0n1p3_crypt|D|u|0|0'\n")
        self.assertEqual(got, self.bash(f"want_crypttab {PARTUUID}"))

    def test_ostree_is_family_a_in_bs1_luks(self):
        # Why the rehearsal reads the family from the record: bs1-luks gives
        # an ostree-booted system family A (bko-holt load refuses LUKS there).
        self.assertRegex((BS1 / "bs1-luks").read_text(), r"-e /run/ostree-booted \]\]; then family=A")
        self.assertIn('[[ $family == D ]]', QTEXT)


if __name__ == "__main__":
    unittest.main()
