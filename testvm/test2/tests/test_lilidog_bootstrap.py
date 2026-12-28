"""lilidog-bootstrap.sh (testvm/realworld: Lilidog 26.12.08 on a BackShot1
testbed, from the rescue system, by the image's own installer, Debian's d-i,
kexec'd with its answers and scripts in the initrd) and its QEMU rehearsal:
the arguments, the pinned ISO, the answers beside testvm/lilidog/preseed.cfg's
(what make-lilidog.sh's guests are installed with), the installer's scripts
(they parse as sh; the disk by serial, the USB disks switched off, the logs and
RESULT, a log with the passphrase left out, run against fake directories), the
cpio read from and appended to the initrd.  No root, no disk, no kexec: the
script stops at its root check.  Runs on bash 3.2."""

import gzip
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check kexecs an installer that erases a disk.
    raise unittest.SkipTest("lilidog-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "lilidog-bootstrap.sh"
QEMU = TESTVM / "realworld" / "lilidog-bootstrap-qemu.sh"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
CODE = "\n".join(line for line in TEXT.splitlines() if not line.lstrip().startswith("#"))
SCRIPTS = ("lib", "early", "disk", "late", "result", "watch")


def function(name):
    # (An installer's script has "}" lines of its own: to its heredoc's end.)
    end = "^SH\n}\n" if name.endswith("_sh") else "^}\n"
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", TEXT, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?{end}", TEXT, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)", TEXT, re.M)
    assert m, f"no {name}="
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("TZONE", "LOCALE", "KEYMAP", "USERNAME", "INSTALL_LIMIT", "STALL_LIMIT", "LINK_WAIT", "ISO_SHA256"))
FUNCTIONS = ["die", "check_passphrase", "plain_path", "installer_cmdline", "image_late", "preseed_text", "conf_text",
             "initrd_read", "initrd_append"] + [f + "_sh" for f in SCRIPTS]


def answers(text):
    """{question: (type, value)} of a preseed file, the last answer kept."""
    out = {}
    for line in text.splitlines():
        if line and not line.startswith("#"):
            _, q, kind, *value = line.split(None, 3)
            out[q] = (kind, value[0] if value else "")
    return out


class Base(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.d, True)

    def sh(self, body):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60)
        return r.returncode, r.stdout, r.stderr

    def out(self, body):
        rc, out, err = self.sh(body)
        self.assertEqual(rc, 0, err)
        return out


class Arguments(unittest.TestCase):
    """A good command line gets as far as "run it as root", a bad one stops
    with its reason first."""

    def run_script(self, *args, **env):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30, env={**os.environ, **env})
        self.assertEqual(r.returncode, 1)
        return r.stdout + r.stderr

    def test_command_lines(self):
        iso, keys = "/mnt/bs1-backup/a.iso", "/mnt/bs1-backup/backshot1/keys"
        self.assertIn("run it as root", self.run_script("S7XMNF0Y787118", iso, keys, "a100"))
        for want, args in (("usage:", ()), ("usage:", ("S7X", iso, keys)), ("usage:", ("S7X", iso, keys, "a100", "extra")),
                           ("isn't a plain serial number", ("S7X;rm", iso, keys, "a100")),
                           ("isn't a plain host name", ("S7X", iso, keys, "A100")),
                           ("absolute paths", ("S7X", "a.iso", keys, "a100")), ("absolute paths", ("S7X", iso, "keys", "a100"))):
            out = self.run_script(*args)
            self.assertIn(want, out)
            self.assertNotIn("run it as root", out)
        self.assertIn("isn't a serial port", self.run_script("S7X", iso, keys, "a100", LILIDOG_LOG_TTY="tty0; x"))


class Pins(unittest.TestCase):
    def test_iso_is_make_lilidogs(self):
        make = (TESTVM / "make-lilidog.sh").read_text()
        self.assertIn(f'lili="{pinned("ISO_NAME")} {pinned("ISO_BYTES")}" lili_sum={pinned("ISO_SHA256")}\n', make)

    def test_the_script_never_writes_the_disk(self):
        # The installer erases it; before the kexec it's only read (lsblk).
        for word in ("wipefs", "sfdisk", "sgdisk", "mkfs", "luksFormat", "dd if=", "blkdiscard"):
            self.assertNotIn(word, CODE)

    def test_markers(self):
        for m in ("BKO-LILIDOG-KEXEC", "BKO-LILIDOG-KEXEC-DRY", "BKO-LILIDOG-INSTALL-OK"):
            self.assertIn(m, CODE)
            self.assertIn(m, QTEXT)
        # The kexec is the last thing, after the marker.
        self.assertLess(CODE.index("echo BKO-LILIDOG-KEXEC\n"), CODE.index("kexec exec || kexec unload"))


class Passphrase(Base):
    def test_shapes(self):
        for p, why in ((b"abcdefgh", ""), (b"it's # a \"pass\\", ""), (b"short", "8 to 512"), (b"x" * 513, "8 to 512"),
                       (b"abcdefgh\n", "ends with a newline"), (b"abc\ndefgh", "newline or CR"),
                       ("abcdefg\u00e9".encode(), "printable ASCII"), (b"abcdefgh ", "a space"), (b" abcdefgh", "a space")):
            (self.d / "p").write_bytes(p)
            rc, _, err = self.sh(f'check_passphrase "{self.d}/p"')
            self.assertEqual((rc, why in err), (1 if why else 0, True), (p, err))


class Answers(Base):
    def text(self):
        return self.out("preseed_text a100 'cp sources.list /target/etc/apt' 1c:83:41:00:00:01")

    def test_beside_the_guests(self):
        guest = answers((TESTVM / "lilidog" / "preseed.cfg").read_text())
        ours = answers(self.text())
        # The disk and the passphrase come from disk.sh.
        for q in ("partman-auto/disk", "partman-crypto/passphrase", "partman-crypto/passphrase-again",
                  "debian-installer/exit/poweroff"):
            self.assertIn(q, guest)
            self.assertNotIn(q, ours)
        self.assertEqual({q for q in ours if q not in guest},
                         {"preseed/early_command", "partman/early_command", "partman-lvm/device_remove_lvm",
                          "partman-md/device_remove_md", "netcfg/link_wait_timeout"})
        # The rescue's network card by its MAC address, not "auto", which may
        # be the Wi-Fi card; and time for its link.
        self.assertEqual(ours["netcfg/choose_interface"], ("select", "1c:83:41:00:00:01"))
        self.assertEqual(ours["netcfg/link_wait_timeout"], ("string", "30"))
        self.assertEqual({q for q in ours if q in guest and ours[q] != guest[q]},
                         {"netcfg/choose_interface", "netcfg/get_hostname", "netcfg/hostname", "netcfg/get_domain", "time/zone",
                          "passwd/user-password-crypted", "preseed/late_command"})
        self.assertEqual({q for q in guest if q not in ours} - {"debian-installer/exit/poweroff"},
                         {"partman-auto/disk", "partman-crypto/passphrase", "partman-crypto/passphrase-again"})

    def test_late_command(self):
        self.assertEqual(answers(self.text())["preseed/late_command"],
                         ("string", "cp sources.list /target/etc/apt; sh /bko/late.sh"))
        (self.d / "p").write_text("d-i a/b string c\nd-i preseed/late_command string cp a b\n")
        self.assertEqual(self.out(f'image_late "{self.d}/p"'), "cp a b\n")
        for bad in ("d-i a/b string c\n", "d-i preseed/late_command string a \\\n  b\n",
                    "d-i preseed/late_command string a\nd-i preseed/late_command string b\n"):
            (self.d / "p").write_text(bad)
            self.assertEqual(self.sh(f'image_late "{self.d}/p"')[0], 1, bad)

    def test_cmdline_and_conf(self):
        self.assertEqual(self.out("installer_cmdline"), "auto=true priority=critical panic=60 --- quiet\n")
        values = ("SERIAL=S7X HOST=a100 DRIVE_UUID=ab-cd ISO_PATH=/a/b.iso KEYS_PATH=/k OUT_PATH=/a/install-1 "
                  "STICK_BOOT=001b LOG_TTY=; ")
        conf = self.out(values + "conf_text")
        self.assertIn("SERIAL=S7X\nHOST=a100\nUSERNAME=tester\n", conf)
        self.assertIn("STICK_BOOT=001b\nINSTALL_LIMIT=90\nSTALL_LIMIT=15\nLOG_TTY=\n", conf)
        self.assertEqual(self.sh(values + "ISO_PATH='/a b'; conf_text")[0], 1)


class InstallerScripts(Base):
    """The scripts for the installer's busybox sh."""

    CONF = ("SERIAL=S7X\nHOST=a100\nUSERNAME=tester\nDRIVE_UUID=ab-cd\nISO_PATH=/a.iso\nISO_SHA256=0\nKEYS_PATH=/k\n"
            "OUT_PATH=/row/install-1\nSTICK_BOOT=001b\nINSTALL_LIMIT=90\nSTALL_LIMIT=15\nLOG_TTY=\n")

    def text(self, name):
        return self.out(f"{name}_sh")

    def run_sh(self, *names, body="", stubs=""):
        """NAMEs' scripts (lib.sh inlined), their paths under self.d."""
        root = self.d
        for p in ("bko", "sys", "dev", "proc", "var/log", "stick"):
            (root / p).mkdir(parents=True, exist_ok=True)
        (root / "bko/conf").write_text(self.CONF)
        text = self.text("lib") + stubs + "".join(self.text(n).replace(". /bko/lib.sh\n", "") for n in names) + body
        for p in ("/bko", "/sys/", "/dev/disk", "/proc/", "/var/log"):
            text = re.sub(rf"(?<![\w$}}]){re.escape(p)}", f"{root}{p}", text)
        r = subprocess.run(["sh", "-c", text], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout, r.stderr

    STUBS = ('logger() { shift 2; echo "log: $*"; }\nudevadm() { :; }\nmount() { echo "mount $*"; }\n'
             'umount() { :; }\nsync() { :; }\n')

    def test_they_parse(self):
        for n in SCRIPTS:
            r = subprocess.run(["sh", "-n"], input=self.text(n), capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""), n)

    def test_the_passphrase_is_in_no_argument(self):
        for n in SCRIPTS:
            for line in self.text(n).splitlines():
                if "$(cat $pass)" in line:
                    self.assertTrue(line.strip().startswith("db_set $q "), line)    # a shell function's

    def test_disk_by_serial(self):
        stubs = self.STUBS + ('db_set() { echo "set $*"; }\ndb_fset() { :; }\nfail() { echo "FAIL $*"; exit 1; }\n')

        def run(disks):
            shutil.rmtree(self.d / "sys", True)
            for name, serial in disks.items():
                p = self.d / "sys/block" / name / "device"
                p.mkdir(parents=True)
                (p / "serial").write_text(serial + "   \n")
                (p.parent / "hidden").write_text("1\n" if "c" in name else "0\n")
            (self.d / "proc").mkdir(exist_ok=True)
            (self.d / "proc/mounts").write_text("tmpfs / tmpfs rw 0 0\n")
            (self.d / "bko").mkdir(exist_ok=True)
            (self.d / "bko/disk-passphrase").write_text("it's a pass")
            body = self.text("disk").replace(". /usr/share/debconf/confmodule\n", "").replace("[ -b ", "[ -n ")
            body = body.replace(". /bko/lib.sh\n", "")
            return self.run_sh(stubs=stubs, body=body)

        # nvme1c1n1: a path to nvme1n1, which the kernel hides.
        rc, out, err = run({"nvme0n1": "OTHER", "nvme1c1n1": "S7X", "nvme1n1": "S7X"})
        self.assertEqual(rc, 0, out + err)
        self.assertIn("set partman-auto/disk /dev/nvme1n1\n", out)
        self.assertIn("set partman-crypto/passphrase it's a pass\nset partman-crypto/passphrase-again it's a pass\n", out)
        for disks, n in (({"nvme0n1": "OTHER"}, 0), ({"nvme0n1": "S7X", "nvme1n1": "S7X"}, 2)):
            rc, out, _ = run(disks)
            self.assertEqual(rc, 1)
            self.assertIn(f"FAIL {n} disks have the serial S7X", out)
            self.assertNotIn("set ", out)

    def test_usb_disks_off_and_on(self):
        usb = self.d / "sys/devices/pci0/usb2/2-1"
        nvme = self.d / "sys/devices/pci1/nvme0"
        for p in (usb / "2-1:1.0/host0/target0", nvme, self.d / "sys/class/block/sda", self.d / "sys/class/block/sdb"):
            p.mkdir(parents=True)
        for p in (usb, usb.parent):
            (p / "authorized").write_text("1\n")
            (p / "idVendor").write_text("0bda\n")
        (self.d / "sys/class/block/sda/device").symlink_to(usb / "2-1:1.0/host0/target0")
        (self.d / "sys/class/block/sdb/device").symlink_to(nvme)    # an internal SATA disk
        rc, out, err = self.run_sh(stubs=self.STUBS, body="usb_off; usb_off\n")
        self.assertEqual(rc, 0, err)
        self.assertEqual((usb / "authorized").read_text(), "0\n")
        self.assertEqual((usb.parent / "authorized").read_text(), "1\n")
        self.assertEqual((self.d / "bko/usb").read_text(), str(usb.resolve()) + "\n")
        self.assertEqual(self.run_sh(stubs=self.STUBS, body="usb_on\n")[0], 0)
        self.assertEqual((usb / "authorized").read_text(), "1\n")

    def test_save(self):
        (self.d / "dev/disk/by-uuid").mkdir(parents=True)
        (self.d / "dev/disk/by-uuid/ab-cd").touch()
        (self.d / "var/log").mkdir(parents=True)
        (self.d / "proc").mkdir()
        (self.d / "proc/partitions").write_text("major minor\n")
        (self.d / "var/log/syslog").write_text("a line\n")
        (self.d / "var/log/partman").write_text("oh: s3cret-pass\n")
        (self.d / "bko").mkdir()
        (self.d / "bko/disk-passphrase").write_text("s3cret-pass")
        rc, out, err = self.run_sh(stubs=self.STUBS, body="save FAILED 'no network'\n")
        self.assertEqual(rc, 0, out + err)
        o = self.d / "bko/stick/row/install-1"
        self.assertEqual((o / "RESULT").read_text(), "FAILED\n")
        self.assertEqual((o / "reason").read_text(), "no network\n")
        self.assertEqual((o / "syslog").read_text(), "a line\n")
        self.assertFalse((o / "partman").exists())
        self.assertIn("partman had the passphrase in it", (o / "not-copied").read_text())
        # A RESULT that can't be written (here a directory is in its place).
        (o / "RESULT").unlink()
        (o / "RESULT").mkdir()
        rc, out, _ = self.run_sh(stubs=self.STUBS, body="save BKO-LILIDOG-INSTALL-OK\n")
        self.assertEqual(rc, 1)
        self.assertIn("RESULT BKO-LILIDOG-INSTALL-OK isn't on the stick", out)

    def test_boot_current(self):
        # The script's own pipe, on efivarfs' four bytes of attributes and Boot001b.
        line = re.search(r"^STICK_BOOT=\$\((od .*)\) \|\| STICK_BOOT=$", TEXT, re.M).group(1)
        (self.d / "bc").write_bytes(b"\x06\x00\x00\x00\x1b\x00")
        cmd = re.sub(r"/sys/firmware/efi/efivars/\S+", str(self.d / "bc"), line)
        self.assertEqual(self.out(cmd).strip(), "001b")

    def test_boot_next_is_little_endian(self):
        efi = self.d / "sys/firmware/efi/efivars"
        efi.mkdir(parents=True)
        (self.d / "proc").mkdir()
        (self.d / "proc/mounts").write_text(f"efivarfs {efi} efivarfs rw 0 0\n")
        rc, _, err = self.run_sh(stubs=self.STUBS + "modprobe() { :; }\n", body="next_stick\n")
        self.assertEqual(rc, 0, err)
        # (dash's printf has no \\x; busybox's and bash's do.)
        want = b"\x07\x00\x00\x00\x1b\x00"
        var = efi / "BootNext-8be4df61-93ca-11d2-aa0d-00e098032b8c"
        self.assertIn(var.read_bytes(), (want, b"\x07\x00\x00\x00\\x1b\\x00"))
        # One that is there stays; next_disk deletes it.
        var.write_bytes(b"other")
        stubs = self.STUBS + "modprobe() { :; }\n"
        self.assertEqual(self.run_sh(stubs=stubs, body="next_stick\n")[0], 0)
        self.assertEqual(var.read_bytes(), b"other")
        rc, out, _ = self.run_sh(stubs=stubs, body="next_disk\n")
        self.assertEqual((rc, var.exists()), (0, False))
        self.assertIn("BootNext is deleted", out)

    def test_boot_next_until_the_result(self):
        # The stick's from the start (a panic, a power cycle), the disk's only
        # once RESULT is on the stick.
        early, result = self.text("early"), self.text("result")
        self.assertLess(early.index("\nnext_stick\n"), early.index("stick_mount ro"))
        self.assertLess(early.index("depmod -a"), early.index("\nnext_stick\n"))
        self.assertLess(result.index("save BKO-LILIDOG-INSTALL-OK || fail"), result.index("\nnext_disk\n"))


class Initrd(Base):
    def test_append_and_read(self):
        (self.d / "a").write_text("from the image\n")
        (self.d / "b").write_text("ours\n")
        base = self.d / "base"
        base.write_bytes(b"")
        self.out(f'initrd_append "{base}" "{self.d}/a" preseed.cfg 644 "{self.d}/a" usr/lib/x 755')
        with gzip.open(self.d / "initrd.gz", "wb") as fh:
            fh.write(base.read_bytes())
        self.assertEqual(self.out(f'initrd_read "{self.d}/initrd.gz"'), "preseed.cfg\nusr\nusr/lib\nusr/lib/x\n")
        self.assertEqual(self.out(f'initrd_read "{self.d}/initrd.gz" preseed.cfg'), "from the image\n")
        self.assertEqual(self.sh(f'initrd_read "{self.d}/initrd.gz" nothing')[0], 1)
        # Appended to a gzipped one: after zeros to a 4-byte boundary.
        size = (self.d / "initrd.gz").stat().st_size
        self.out(f'initrd_append "{self.d}/initrd.gz" "{self.d}/b" bko/late.sh 644 "{self.d}/b" bin/y 755')
        raw = (self.d / "initrd.gz").read_bytes()
        at = (size + 3) & ~3
        self.assertEqual(raw[size:at], b"\0" * (at - size))
        self.assertEqual(raw[at:at + 6], b"070701")
        if shutil.which("cpio"):
            r = subprocess.run(["cpio", "-itv", "--quiet"], input=raw[at:], capture_output=True)
            self.assertRegex(r.stdout.decode(), r"(?s)drwxr-xr-x.* bko\n-rw-r--r--.* bko/late\.sh\n.*-rwxr-xr-x.* bin/y\n")


class Rehearsal(unittest.TestCase):
    def test_shape(self):
        r = subprocess.run([BASH, "-n", str(QEMU)], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("LILIDOG_NO_EXEC=1 bash $P/lilidog-bootstrap.sh $SERIAL", QTEXT)
        # The laptops' serials are nowhere near it.
        self.assertNotIn("S7XMNF0Y787118", QTEXT)
        self.assertRegex(QTEXT, r"\necho PASS\n\Z")


if __name__ == "__main__":
    unittest.main()
