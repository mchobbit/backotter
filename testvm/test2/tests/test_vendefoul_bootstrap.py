"""vendefoul-bootstrap.sh (testvm/realworld: Vendefoul Wolf's Bspwm image of
2026-05-31 from the rescue stick, as its installer Refracta 9.7.0 does it) and
its QEMU rehearsal: the arguments, the layout and fstab to the byte, the
installer's steps run on a small tree with GNU sed, and their order.
The choice of the disk, its refusals, the take-down, the wipe and the clean-up
run for real, with fake tools alone in PATH.
The rehearsal: its boots, its port, what it stages, how it reads the firmware's
entries and OpenRC's services, that it expects the same layout and fstab as the
script, and that its restore half and its guest mode are off by default.
No root, no disk: the script stops at its root check.  Nothing here runs a file
of the ISO's."""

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

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("vendefoul-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "vendefoul-bootstrap.sh"
QEMU = TESTVM / "realworld" / "vendefoul-bootstrap-qemu.sh"
BS1 = TESTVM / "realworld" / "backshot1"
BASH = shtools.bash() or shutil.which("bash")
shtools.gnu_first("sed", "realpath")
GNU_SED = shtools.gnu("sed")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()


def code(text):
    """TEXT without its comment lines."""
    return "".join(line for line in text.splitlines(keepends=True) if not line.lstrip().startswith("#"))


CODE, QCODE = code(TEXT), code(QTEXT)
ROOT = "6d1b0a3e-2c4f-4e5d-9a8b-7c6d5e4f3a2b"
ESP = "1A2B-3C4D"
GIB = 1 << 30


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^(?:.* )?{name}=(\S+)", TEXT, re.M)
    assert m, f"no {name}= in vendefoul-bootstrap.sh"
    return m.group(1).strip('"')


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("ESP_MIB", "SWAP_BS", "SWAP_COUNT", "RLIB"))
FUNCTIONS = ["root_mib", "sfdisk_text", "table_text", "sfdisk_table", "part_prefix", "fstab_text", "grub_first", "dev_nodes",
             "swap_file", "sshd_passwords", "host_name", "rename_user", "no_autologin", "set_password", "sshd_text", "in_runlevel"]


class Base(unittest.TestCase):
    def out(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    ISO, KEYS = "/mnt/bs1-backup/backshot1/vendefoul/vw.iso", "/mnt/bs1-backup/backshot1/keys"

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def refused(self, want, *args):
        out = self.run_script(*args)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def test_good_command_line_reaches_the_root_check(self):
        for host in ("vwtest", "abc", "a" * 63):
            self.assertIn("run it as root", self.run_script("BKOVWTEST", self.ISO, self.KEYS, host))

    def test_bad_command_lines(self):
        self.refused("usage:")
        self.refused("usage:", "BKOVWTEST", self.ISO, self.KEYS)
        self.refused("usage:", "BKOVWTEST", self.ISO, self.KEYS, "vwtest", "extra")
        self.refused("isn't a plain serial number", "BKO VW", self.ISO, self.KEYS, "vwtest")
        self.refused("isn't a plain serial number", "S;rm", self.ISO, self.KEYS, "vwtest")
        # The installer takes no name of fewer than 3 characters.
        for host in ("Vwtest", "vw.test", "vwtest-", "-vwtest", "vw", "a" * 64, ""):
            self.refused("isn't a plain host name", "BKOVWTEST", self.ISO, self.KEYS, host)
        self.refused("absolute paths", "BKOVWTEST", "vw.iso", self.KEYS, "vwtest")
        self.refused("absolute paths", "BKOVWTEST", self.ISO, "keys", "vwtest")


class Layout(Base):
    def test_sizes(self):
        self.assertEqual(self.out(f"root_mib {40 * GIB}"), f"{40960 - 514}\n")
        # A disk that is no whole number of MiB (the a100's).
        self.assertEqual(self.out("root_mib 512110190592"), f"{488386 - 514}\n")

    def test_what_sfdisk_gets(self):
        self.assertEqual(self.out("sfdisk_text 40446"),
                         "label: gpt\nstart=1MiB, size=512MiB, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B\n"
                         "start=513MiB, size=40446MiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4\n")

    def test_the_table_is_what_sfdisk_gets(self):
        for sector in (512, 4096):
            rows = [r.split() for r in self.out(f"table_text 40446 {sector}").splitlines()]
            asked = re.findall(r"start=(\d+)MiB, size=(\d+)MiB, type=(\S+)", self.out("sfdisk_text 40446"))
            self.assertEqual([(int(r[1]) * sector >> 20, int(r[2]) * sector >> 20, r[3]) for r in rows],
                             [(int(a), int(b), c.lower()) for a, b, c in asked])
            # The last MiB is free.
            self.assertEqual((int(rows[1][1]) + int(rows[1][2])) * sector, 40 * GIB - (1 << 20))

    def test_sfdisk_s_dump_read_back(self):
        want = self.out("table_text 40446 512")
        for pre in ("/dev/nvme0n1p", "/dev/sda"):
            dump = "label: gpt\ndevice: /dev/x\nunit: sectors\nfirst-lba: 34\n\n" + "".join(
                "%s%s : start= %11s, size= %11s, type=%s, uuid=01234567-89AB-CDEF-0123-456789ABCDEF\n" % (
                    pre, n, start, size, guid.upper())
                for n, start, size, guid in (r.split() for r in want.splitlines()))
            self.assertEqual(self.out("sfdisk_table", dump), want, pre)

    def test_partition_names(self):
        self.assertEqual(self.out("part_prefix /dev/nvme0n1; part_prefix /dev/sda"), "p\n\n")
        self.assertIn("ESP=$DISK${PFX}1 ROOTDEV=$DISK${PFX}2 ROOTFS=$DISK${PFX}2\n", CODE)
        self.assertNotRegex(CODE, r"nvme0n1|/dev/sda|/dev/vda")

    def test_fstab(self):
        self.assertEqual(self.out(f"fstab_text {ROOT} {ESP}"),
                         f"UUID={ROOT}\t/\text4\tdefaults,noatime\t0\t1\n/swapfile\tnone\tswap\tsw\t0\t0\n"
                         f"UUID={ESP}\t/boot/efi\tvfat\tumask=0077\t0\t1\n")

    def test_grub_s_first_entry(self):
        cfg = ("set default=0\nmenuentry 'a' {\n\tinitrd /x\n\tlinux\t/boot/vmlinuz-6  root=UUID=u ro  quiet tpm_tis.interrupts=0\n}\n"
               "menuentry 'b' {\n\tlinux\t/boot/other\n}\n")
        with tempfile.NamedTemporaryFile("w") as f:
            f.write(cfg)
            f.flush()
            self.assertEqual(self.out(f"grub_first {f.name}"), "linux /boot/vmlinuz-6 root=UUID=u ro quiet tpm_tis.interrupts=0\n")

    def test_a_failed_mkfs_is_a_failure(self):
        # Called before "||", where "set -e" doesn't hold.
        for bad in ("mkfs.vfat", "mke2fs", "mkdir", "mount"):
            r = subprocess.run([BASH, "-c", "set -euo pipefail\nESP=/e ROOTFS=/r\nudevadm() { :; }\n"
                                f"live() {{ [[ $1 != {bad} ]]; }}\n" + function("make_filesystems") + "make_filesystems || echo failed"],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual((r.returncode, r.stdout), (0, "failed\n"), bad + r.stderr)


@unittest.skipUnless(GNU_SED, "needs GNU sed")
class Steps(unittest.TestCase):
    """The installer's steps on a small /target.  "live" runs a command as it
    is; a chroot, and what would need root, is only written down."""

    LIVE = """
live() {
    case $1 in
    chroot|mknod|chown|dd|mkswap) printf '%s\\n' "$*" >>"$CALLS"; [[ $1 != chroot || $3 != passwd ]] || cat >>"$CALLS" ;;
    cp) command cp "${2/#$RLIB/$FAKE_RLIB}" "$3" ;;
    *) "$@" ;;
    esac
}
"""

    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t = Path(os.path.realpath(t.name))
        self.root = self.t / "target"
        for d in ("etc/ssh", "etc/lightdm", "dev", "home/tester/.config/bspwm", "home/tester/.local"):
            (self.root / d).mkdir(parents=True)
        (self.t / "rlib").mkdir()
        self.calls = self.t / "calls"
        self.calls.write_text("")

    def write(self, name, text):
        (self.root / name).write_text(text)

    def read(self, name):
        return (self.root / name).read_text()

    def run_it(self, body):
        script = ("set -euo pipefail\n" + CONSTANTS + f"CALLS={self.calls} FAKE_RLIB={self.t}/rlib T={self.root}\n" + self.LIVE
                  + "".join(function(f) for f in FUNCTIONS) + body)
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return self.calls.read_text().replace(str(self.root), "/target").splitlines()

    def test_dev(self):
        calls = self.run_it("dev_nodes $T")
        self.assertEqual(calls, ["mknod -m 622 /target/dev/console c 5 1", "mknod -m 666 /target/dev/null c 1 3",
                                 "mknod -m 666 /target/dev/zero c 1 5", "mknod -m 666 /target/dev/ptmx c 5 2",
                                 "mknod -m 666 /target/dev/tty c 5 0", "mknod -m 444 /target/dev/random c 1 8",
                                 "mknod -m 444 /target/dev/urandom c 1 9",
                                 "chown root:tty /target/dev/console /target/dev/ptmx /target/dev/tty"])
        dev = self.root / "dev"
        self.assertEqual({p.name: os.readlink(p) for p in dev.iterdir() if p.is_symlink()},
                         {"fd": "/proc/self/fd", "stdin": "/proc/self/fd/0", "stdout": "/proc/self/fd/1", "stderr": "/proc/self/fd/2",
                          "core": "/proc/kcore", "shm": "/run/shm"})
        self.assertTrue((dev / "pts").is_dir())

    def test_the_swap_file(self):
        self.write("swapfile", "")
        self.assertEqual(self.run_it("swap_file $T"), ["dd if=/dev/zero of=/target/swapfile bs=1024 count=262144 status=none",
                                                       "mkswap /target/swapfile"])
        self.assertEqual((self.root / "swapfile").stat().st_mode & 0o777, 0o600)

    def test_sshd_takes_passwords_again(self):
        # As live-config leaves it.
        self.write("etc/ssh/sshd_config", "#PermitRootLogin prohibit-password\nPasswordAuthentication no\n")
        self.run_it("sshd_passwords $T")
        self.assertEqual(self.read("etc/ssh/sshd_config"), "#PermitRootLogin prohibit-password\nPasswordAuthentication yes\n")
        self.assertIn("PasswordAuthentication no", self.read("etc/ssh/sshd_config~"))

    def test_the_host_name(self):
        self.write("etc/hostname", "vendefoulwolf\n")
        self.write("etc/hosts", "127.0.0.1       localhost vendefoulwolf\n127.0.1.1\tvendefoulwolf\n::1 ip6-localhost\n")
        self.run_it("host_name $T vendefoulwolf vwtest")
        self.assertEqual(self.read("etc/hostname"), "vwtest\n")
        self.assertEqual(self.read("etc/hosts"), "127.0.0.1       localhost vwtest\n127.0.1.1\tvwtest\n::1 ip6-localhost\n")

    def test_the_user(self):
        self.write("home/tester/.config/bspwm/bspwmrc", "feh /home/lobo/a.png\ncd /home/lobo; cd /home/lobo\n")
        self.write("home/tester/.config/my file", "/home/lobo\n")
        self.write("home/tester/.local/x", "/home/other\n")
        calls = self.run_it("rename_user $T lobo tester lobo")
        self.assertEqual(calls, ["chroot /target usermod -l tester lobo", "chroot /target groupmod -n tester lobo",
                                 "chroot /target usermod -d /home/tester -m tester", "chroot /target chfn -f lobo tester"])
        self.assertEqual(self.read("home/tester/.config/bspwm/bspwmrc"), "feh /home/tester/a.png\ncd /home/tester; cd /home/tester\n")
        self.assertEqual(self.read("home/tester/.local/x"), "/home/other\n")
        # The installer's own fault, kept: a name with a space is passed over.
        self.assertEqual(self.read("home/tester/.config/my file"), "/home/lobo\n")

    def test_no_automatic_login(self):
        # As live-config leaves it: the image's own line, and its comment filled in.
        self.write("etc/lightdm/lightdm.conf", "[Seat:*]\nautologin-user=lobo\n#autologin-guest=false\nautologin-user=lobo\nautologin-user-timeout=0\n")
        live = "id:2:initdefault:\n1:2345:respawn:/bin/login -f lobo </dev/tty1 >/dev/tty1 2>&1\n"
        self.write("etc/inittab", live)
        (self.t / "rlib" / "inittab.debian").write_text("id:2:initdefault:\n1:2345:respawn:/sbin/getty 38400 tty1\n")
        self.run_it("no_autologin $T")
        self.assertEqual(self.read("etc/lightdm/lightdm.conf"), "[Seat:*]\n#autologin-user=lobo\n#autologin-guest=false\n#autologin-user=lobo\n#autologin-user-timeout=0\n")
        self.assertIn("getty 38400 tty1", self.read("etc/inittab"))
        old = [p for p in (self.root / "etc").glob("inittab.*")]
        self.assertEqual(len(old), 1)
        self.assertRegex(old[0].name, r"^inittab\.\d{8}_\d{4}$")
        self.assertEqual(old[0].read_text(), live)
        # An inittab without it stays.
        self.run_it("no_autologin $T")
        self.assertEqual(len(list((self.root / "etc").glob("inittab.*"))), 1)

    def test_a_password_goes_to_passwd_s_stdin(self):
        (self.t / "pw").write_text("abc123\n")
        self.assertEqual(self.run_it(f"set_password $T tester {self.t}/pw"), ["chroot /target passwd tester", "abc123", "abc123"])

    def test_the_pre_install_step(self):
        text = re.search(r"^PRE_INSTALL='\n(.*?)^'$", TEXT, re.M | re.S).group(1)
        etc = self.root / "etc"
        (etc / "default").mkdir()
        self.write("etc/default/locale", "LANG=en_US.UTF-8\n")
        self.write("etc/locale.gen", "# This file lists locales\n# de_DE.UTF-8 UTF-8\nen_GB.UTF-8 UTF-8\n# en_US.UTF-8 UTF-8\nfr_FR.UTF-8 UTF-8\n")
        body = text.replace("/etc/", f"{etc}/").replace("dpkg-reconfigure", "echo dpkg-reconfigure")
        r = subprocess.run([BASH, "-ec", body, "pre-install", "Europe/Paris"], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout), (0, "dpkg-reconfigure -fnoninteractive tzdata\ndpkg-reconfigure -fnoninteractive locales\n"), r.stderr)
        self.assertEqual([x for x in self.read("etc/locale.gen").splitlines() if not x.startswith("#")], ["en_US.UTF-8 UTF-8"])
        self.assertEqual(os.readlink(etc / "localtime"), "/usr/share/zoneinfo/Europe/Paris")
        self.assertEqual(self.read("etc/timezone"), "Europe/Paris\n")

    def test_the_runlevel_link(self):
        links = self.root / "etc/runlevels/default"
        links.mkdir(parents=True)
        (self.root / "etc/init.d").mkdir()

        def says():
            self.calls.write_text("")
            self.run_it("in_runlevel $T ssh && echo yes >>$CALLS || echo no >>$CALLS")
            return self.calls.read_text()
        self.assertEqual(says(), "no\n")
        os.symlink("/etc/init.d/ssh", links / "ssh")
        self.assertEqual(says(), "no\n")
        self.write("etc/init.d/ssh", "#!/sbin/openrc-run\n")
        (self.root / "etc/init.d/ssh").chmod(0o755)
        self.assertEqual(says(), "yes\n")

    def test_sshd_drop_in(self):
        (self.t / "x").write_text(subprocess.run([BASH, "-c", function("sshd_text") + "sshd_text"], capture_output=True, text=True).stdout)
        self.assertEqual([x for x in (self.t / "x").read_text().splitlines() if not x.startswith("#")], ["PermitRootLogin prohibit-password"])


class Passwords(unittest.TestCase):
    OLD = "root:$y$rootold:20000:0:99999:7:::\ndaemon:*:20000::::::\nlobo:$y$loboold:20000:0:99999:7:::\n"

    def own(self, new, user, old_name):
        with tempfile.TemporaryDirectory() as d:
            Path(d, "new").write_text(new)
            Path(d, "old").write_text(self.OLD)
            r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + function("own_password") + 'if own_password "$@"; then echo yes; else echo no; fi',
                                "own", f"{d}/new", f"{d}/old", user, old_name], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return r.stdout.strip()

    def test_each_is_compared_with_its_own_old_one(self):
        new = "root:$y$rootnew:20001::::::\ntester:$y$testernew:20001::::::\n"
        self.assertEqual([self.own(new, "root", "root"), self.own(new, "tester", "lobo")], ["yes", "yes"])
        # passwd that says yes and changes nothing.
        self.assertEqual(self.own(new.replace("rootnew", "rootold"), "root", "root"), "no")
        self.assertEqual(self.own(new.replace("testernew", "loboold"), "tester", "lobo"), "no")
        for none in ("", "!", "*", "!$y$rootnew"):
            self.assertEqual(self.own(new.replace("$y$rootnew", none), "root", "root"), "no", none)
        self.assertEqual(self.own("", "root", "root"), "no")
        # No old name to compare with is no proof.
        self.assertEqual(self.own(new, "tester", "nobody"), "no")

    def test_both_are_checked(self):
        self.assertIn('own_password "$T/etc/shadow" "$SQ/etc/shadow" root root\n', CODE)
        self.assertIn('own_password "$T/etc/shadow" "$SQ/etc/shadow" "$USERNAME" "$LIVE_USER"\n', CODE)


class Order(unittest.TestCase):
    def test_steps(self):
        """The installer's order, after everything that may refuse."""
        at = -1
        for want in ("\nfind_disk\n", "\nrefuse_disk\n", 'sha256sum -c --quiet - <<<"$PINS") || die', "/usr/bin/live-config start",
                     '"$PRE_INSTALL" pre-install "$TZONE"', "\nerase_disk\n", "\nmake_partitions\n", "\nmake_filesystems >",
                     "rsync -avX / /target/ --filter='P lost+found' --filter='H lost+found' --exclude-from=\"$RLIB/installer_exclude.list\"",
                     "\ndev_nodes /target\n", "\nswap_file /target\n", "\nfstab_text \"$ROOT_UUID\" \"$ESP_UUID\" >", "\nsshd_passwords /target\n",
                     "live mount --bind /dev/ /target/dev/", 'live mount "$ESP" /target/boot/efi/',
                     "grub-install --bootloader-id=vendefoul --removable --recheck", "in_target update-grub", "shadowconfig on",
                     "\nhost_name /target ", "\nrename_user /target ", "\nno_autologin /target\n", 'deluser "$USERNAME" sudo',
                     '    set_password /target "$u"', "\npost_install\n", '"$KEYS/authorized_keys" "$T/root/.ssh/authorized_keys"',
                     "\nteardown || bad+=", "\necho BKO-VENDEFOUL-INSTALL-OK\n"):
            i = CODE.find(want, at + 1)
            self.assertGreater(i, at, want)
            at = i

    def test_os_prober_is_off_for_update_grub_alone(self):
        i = CODE.index("GRUB_DISABLE_OS_PROBER=true")
        self.assertLess(i, CODE.index("in_target update-grub"))
        self.assertLess(CODE.index("in_target update-grub"), CODE.index('rm -f "${T:?}/$no_prober"'))
        self.assertLess(CODE.index('rm -f "${T:?}/$no_prober"'), CODE.index("\npost_install\n"))

    def test_no_download_and_no_upgrade(self):
        self.assertNotRegex(CODE, r"\b(apt|apt-get|curl|wget)\b")
        self.assertNotIn("fury", CODE)

    def test_no_delete_below_the_mounts(self):
        # The installer's own clean-up is "rm -rf /target", with /sys inside.
        self.assertNotRegex(CODE, r"rm -r")

    def test_passwords_are_no_command_s_argument(self):
        self.assertEqual(re.findall(r".*\$\{?pw.*", CODE), ["        printf '%s\\n' \"${pw:0:20}\" >\"$W/$u-password\""])
        self.assertNotRegex(CODE, r"(cat|echo|sed) [^|\n]*-password\"?\s*$")
        self.assertIn('rm -f "${W:?}"/*-password', CODE)

    def test_live_config_is_kept_from_the_rescue(self):
        self.assertIn("unshare --uts --mount --pid --fork", function("session"))
        self.assertRegex(CODE, r"\nsession /usr/bin/env \"LIVE_CONFIG_CMDLINE=")

    def test_what_the_live_session_leaves(self):
        self.assertIn("lightdm", pinned("LIVE_COMPONENTS").split(","))
        # live-boot's file, before live-config and the copy.
        net = CODE.index('>"$L/etc/network/interfaces"')
        self.assertLess(net, CODE.index("/usr/bin/live-config start"))
        self.assertLess(net, CODE.index("live rsync -avX"))

    def test_every_pin_is_a_checksum(self):
        pins = re.search(r'^PINS="(.*?)"$', TEXT, re.M | re.S).group(1).splitlines()
        self.assertEqual(len(pins), 7)
        for p in pins:
            self.assertRegex(p, r"^[0-9a-f]{64}  (usr|etc)/\S+$")
        # Every file of the installer's that the script takes from the image.
        for f in ("installer_exclude.list", "inittab.debian"):
            self.assertIn(f"$RLIB/{f}", CODE)
            self.assertTrue(any(p.endswith("/" + f) for p in pins))


# One program for every tool that the disk's functions call.  $FAKE is a JSON
# file: "disks" {name: {type, serial, tran, fstype, mount, on: [names]}}, "mounts"
# {path: source}, "loops" {device: file}, "pvs" [[pv, uuid, vg]], "fail" [words: a
# call whose command line has one exits 1].  Calls that change something are
# written to $FAKE.log, one per line; closing a holder removes it.
FAKE = """#!/usr/bin/env python3
import json, os, sys
f = os.environ["FAKE"]
s = json.load(open(f))
tool, args = os.path.basename(sys.argv[0]), sys.argv[1:]
line = " ".join([tool] + args)
if any(w in line for w in s.get("fail", [])):
    sys.exit(f"{tool}: made to fail")
D = s["disks"]
def log():
    with open(f + ".log", "a") as o:
        o.write(line + "\\n")
def up(n):
    out = [n]
    for p in D[n].get("on", []):
        out += up(p)
    return out
def down(n):
    out = [n]
    for c in D:
        if n in D[c].get("on", []):
            out += down(c)
    return out
if tool == "lsblk":
    flags, cols, dev = "", ["NAME"], None
    it = iter(args)
    for a in it:
        if a.startswith("-"):
            flags += a[1:]
            if a.endswith("o"):
                cols = next(it).split(",")
        else:
            dev = a
    if dev is not None and dev not in D:
        sys.exit(f"lsblk: {dev}: not a block device")
    if "d" in flags:
        names = [dev] if dev else [n for n in D if D[n]["type"] == "disk"]
    else:
        names = up(dev) if "s" in flags else down(dev)
    key = {"NAME": None, "TYPE": "type", "SERIAL": "serial", "TRAN": "tran", "FSTYPE": "fstype", "MOUNTPOINTS": "mount"}
    for n in names:
        print(" ".join(n if c == "NAME" else D[n].get(key[c], "") for c in cols).rstrip())
elif tool == "findmnt":
    m = s.get("mounts", {})
    p = args[-1]
    if "--target" in args:
        while p not in m and p != "/":
            p = os.path.dirname(p)
    if p not in m:
        sys.exit(1)
    print(m[p])
elif tool == "losetup":
    print(s["loops"][args[-1]] + "  ")
elif tool == "pvs":
    for r in s.get("pvs", []):
        print("  " + "|".join(r))
elif tool == "blockdev":
    if args[0] == "--getsz":
        print(83886080)
elif tool in ("cryptsetup", "dmsetup", "mdadm"):
    n = args[-1]
    if len(down(n)) > 1:
        sys.exit(f"{n} is busy")
    log()
    del D[n]
    json.dump(s, open(f, "w"))
elif tool in ("wipefs", "dd"):
    log()
"""
FAKED = ("lsblk", "findmnt", "losetup", "pvs", "blockdev", "cryptsetup", "dmsetup", "mdadm", "wipefs", "dd", "udevadm")
REAL = ("awk", "sed", "grep", "sort", "tac", "paste", "cut", "wc", "uniq", "tr", "python3", "env", "cat", "date", "sleep", "sh")
# Names that no machine has: were a real tool ever called, it would find no
# such device.
T0, U0, X0 = "/dev/bkofake0", "/dev/bkofakeusb", "/dev/bkofakeother"


class Disk(unittest.TestCase):
    """The functions that choose, refuse, take down and wipe the disk."""

    NAMES = ("is_block", "find_disk", "on_disk", "not_in_use", "refuse_disk", "same_disk", "holders", "whole_stack",
             "take_down", "erase_disk")

    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        for n in REAL:
            os.symlink(shutil.which(n), self.bin / n)
        for n in FAKED:
            (self.bin / n).write_text(FAKE.replace("/usr/bin/env python3", shutil.which("python3")))
            (self.bin / n).chmod(0o755)
        self.state = {
            "disks": {T0: {"type": "disk", "serial": "TARGET", "tran": "nvme"},
                      T0 + "p1": {"type": "part", "on": [T0]}, T0 + "p2": {"type": "part", "on": [T0]},
                      U0: {"type": "disk", "serial": "DRIVE", "tran": "usb"}, U0 + "1": {"type": "part", "on": [U0]},
                      X0: {"type": "disk", "serial": "OTHER", "tran": "sata"}, X0 + "1": {"type": "part", "on": [X0]}},
            "mounts": {"/": "overlay", "/drive": U0 + "1"}}
        self.disks = self.state["disks"]
        self.mountinfo = "30 1 0:28 / / rw - overlay overlay rw\n"

    def run_it(self, body, serial="TARGET", disk=T0):
        f = self.t / "state.json"
        f.write_text(json.dumps(self.state))
        log = self.t / "state.json.log"
        log.unlink(missing_ok=True)
        (self.t / "mountinfo").write_text(self.mountinfo)
        script = ("set -euo pipefail\ndie() { echo \"die: $*\"; exit 1; }\n" + "".join(function(n) for n in self.NAMES)
                  # No node of a fake device exists: those of $FAKE are the block devices.
                  + "is_block() { grep -qF \"\\\"$1\\\": {\" \"$FAKE\"; }\n"
                  + f"SERIAL={serial} DISK={disk} ISO=/drive/vw.iso KEYS=/drive/keys MOUNTINFO={self.t}/mountinfo\n" + body + "\necho fine\n")
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL,
                           env={"PATH": str(self.bin), "FAKE": str(f), "LC_ALL": "C"})
        self.calls = log.read_text().splitlines() if log.exists() else []
        return r

    def ok(self, body, **kw):
        r = self.run_it(body, **kw)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(r.stdout.endswith("fine\n"), r.stdout)
        return r.stdout

    def refused(self, want, body, **kw):
        r = self.run_it(body, **kw)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertNotIn("fine", r.stdout)
        self.assertIn("die: ", r.stdout)
        self.assertIn(want, r.stdout)
        self.assertEqual(self.calls, [])

    CHOOSE = "DISK=\nfind_disk\nrefuse_disk\necho \"disk $DISK\""

    def test_the_disk_with_the_serial(self):
        self.assertIn(f"disk {T0}\n", self.ok(self.CHOOSE))
        self.assertIn(f"disk {X0}\n", self.ok(self.CHOOSE, serial="OTHER"))

    def test_serials(self):
        self.refused("not exactly one disk has serial NONE (found: none)", self.CHOOSE, serial="NONE")
        self.refused("not exactly one disk has serial TARGE ", self.CHOOSE, serial="TARGE")
        self.disks[X0]["serial"] = "TARGET"
        self.refused(f"not exactly one disk has serial TARGET (found: {T0} {X0})", self.CHOOSE)

    def test_usb(self):
        self.refused("is a USB disk", self.CHOOSE, serial="DRIVE")

    def test_the_iso_s_the_keys_and_the_stick_s_disk(self):
        for src in (T0 + "p1", T0 + "p1[/sub]"):
            self.state["mounts"]["/drive"] = src
            self.refused(f"/drive/vw.iso is on {T0}", self.CHOOSE)
        self.state["mounts"].update({"/drive": U0 + "1[/sub]", "/drive/keys": T0 + "p2"})
        self.refused(f"/drive/keys is on {T0}", self.CHOOSE)
        del self.state["mounts"]["/drive/keys"]
        self.ok(self.CHOOSE)
        self.state["mounts"]["/cdrom"] = T0 + "p1"
        self.mountinfo += "31 30 259:1 / /cdrom ro - iso9660 x ro\n"
        self.refused(f"the stick is on {T0}", self.CHOOSE)
        # Two mounts on one another: each is looked at.
        self.state["mounts"]["/cdrom"] = U0 + "1\n" + T0 + "p1"
        self.refused(f"the stick is on {T0}", self.CHOOSE)
        del self.state["mounts"]["/cdrom"]
        self.refused("findmnt can't tell what the stick", self.CHOOSE)

    def test_through_md_and_loop_devices(self):
        self.disks["/dev/md0"] = {"type": "raid1", "on": [X0 + "1", T0 + "p1"]}
        self.state["mounts"]["/drive"] = "/dev/md0"
        self.refused(f"/drive/vw.iso is on {T0}", self.CHOOSE)
        self.disks["/dev/loop7"] = {"type": "loop"}
        self.state["loops"] = {"/dev/loop7": "/inner/x.img"}
        self.state["mounts"].update({"/drive": "/dev/loop7", "/inner": T0 + "p2"})
        self.refused(f"/drive/vw.iso is on {T0}", self.CHOOSE)
        self.state["mounts"]["/inner"] = U0 + "1"
        self.ok(self.CHOOSE)

    def test_mounted(self):
        for m in ("/mnt", "[SWAP]"):
            self.disks[T0 + "p2"]["mount"] = m
            self.refused(f"something on {T0} is mounted", self.CHOOSE)
            self.refused(f"something on {T0} is mounted", "erase_disk")

    def test_a_tool_that_fails_is_a_refusal(self):
        for words, want in (("lsblk -dnrpo", "lsblk can't list the disks"), ("lsblk -dno TRAN", "how"),
                            ("lsblk -snlpo", "lsblk can't tell which disk holds"), ("findmnt", "findmnt can't tell what holds"),
                            ("MOUNTPOINTS", "lsblk can't list what is mounted")):
            self.state["fail"] = [words]
            self.refused(want, self.CHOOSE)
        self.state["fail"] = []
        self.state["mounts"]["/drive"] = "/dev/bkofakegone"
        self.refused("is no block device here", self.CHOOSE)
        self.state["mounts"]["/drive"] = ""
        self.refused("can't tell what /drive/vw.iso is mounted from", self.CHOOSE)

    def test_the_wipe(self):
        self.ok("erase_disk")
        self.assertEqual(self.calls, [f"wipefs -aq {T0}p2 {T0}p1 {T0}",
                                      f"dd if=/dev/zero of={T0} bs=1M count=4 conv=fsync status=none",
                                      f"dd if=/dev/zero of={T0} bs=512 seek=83884032 count=2048 conv=fsync status=none"])

    def test_the_name_moved_to_another_disk(self):
        self.disks[T0]["serial"], self.disks[X0]["serial"] = "OTHER", "TARGET"
        self.refused("is no longer the disk with serial TARGET (now: disk OTHER)", "erase_disk")
        self.refused("is no longer", "same_disk")
        del self.disks[T0]["serial"]
        self.refused("is no longer", "same_disk")
        self.state["fail"] = ["TYPE,SERIAL"]
        self.refused("can't read", "same_disk")

    def lvm(self, pvs, active):
        """LVM on LUKS on p2, as [pv, uuid, group] rows; with a volume if ACTIVE."""
        self.disks[T0 + "p2"]["fstype"] = "crypto_LUKS"
        self.disks["/dev/mapper/c"] = {"type": "crypt", "fstype": "LVM2_member", "on": [T0 + "p2"]}
        self.state["pvs"] = pvs
        if active:
            self.disks["/dev/mapper/vg-root"] = {"type": "lvm", "on": ["/dev/mapper/c"]}

    def test_a_volume_group_of_its_own_is_taken_down(self):
        # Another group with the same name on the other disk is let alone.
        self.lvm([["/dev/mapper/c", "u1", "vg"], [X0 + "1", "u2", "vg"]], True)
        self.ok("erase_disk")
        self.assertEqual(self.calls[:3], ["dmsetup remove /dev/mapper/vg-root", "cryptsetup close /dev/mapper/c",
                                          f"wipefs -aq {T0}p2 {T0}p1 {T0}"])

    def test_a_volume_group_on_two_disks(self):
        for other in (X0 + "1", "[unknown]"):
            for active in (False, True):
                self.setUp()
                self.lvm([["/dev/mapper/c", "u1", "vg"], [other, "u1", "vg"]], active)
                self.refused(f"the volume group vg on {T0} also has {other}", "erase_disk")

    def test_a_volume_on_two_disks(self):
        # By lsblk alone, whatever pvs says.
        self.lvm([["/dev/mapper/c", "u1", "vg"]], True)
        self.disks["/dev/mapper/vg-root"]["on"].append(X0 + "1")
        self.refused(f"also sits on {X0}", "erase_disk")

    def test_volumes_that_pvs_can_t_tell_about(self):
        self.lvm([], False)
        self.refused("is an LVM volume that pvs doesn't know", "erase_disk")
        self.lvm([["/dev/mapper/c", "u1", "vg"]], False)
        self.state["fail"] = ["pvs"]
        self.refused("pvs can't list", "erase_disk")
        self.state["fail"] = []
        (self.bin / "pvs").unlink()
        self.refused("is an LVM volume that pvs doesn't know", "erase_disk")

    def test_holders_that_stay_or_are_unknown(self):
        self.disks["/dev/mapper/c"] = {"type": "crypt", "on": [T0 + "p2"]}
        self.state["fail"] = ["cryptsetup"]
        self.refused(f"{T0} still has /dev/mapper/c on it", "erase_disk")
        self.disks["/dev/mapper/c"]["type"] = "mpath"
        self.refused("is a mpath", "erase_disk")
        self.state["fail"] = ["lsblk -lnpo NAME,TYPE"]
        self.refused("lsblk can't list what sits on", "erase_disk")

    def test_a_thin_pool_needs_more_than_one_round(self):
        p = "/dev/mapper/vg-"
        self.state["pvs"] = [[T0 + "p2", "u1", "vg"]]
        self.disks[p + "tmeta"] = {"type": "lvm", "on": [T0 + "p2"]}
        self.disks[p + "tdata"] = {"type": "lvm", "on": [T0 + "p2"]}
        self.disks[p + "tpool"] = {"type": "lvm", "on": [p + "tmeta", p + "tdata"]}
        self.disks[p + "thin"] = {"type": "lvm", "on": [p + "tpool"]}
        self.ok("erase_disk")
        self.assertEqual(sorted(self.calls[:4]), [f"dmsetup remove {p}{n}" for n in ("tdata", "thin", "tmeta", "tpool")])


class CleanUp(unittest.TestCase):
    """teardown and cleanup, with fake findmnt and umount."""

    def run_it(self, body, umount, **kw):
        with tempfile.TemporaryDirectory() as t:
            b, w = Path(t, "bin"), Path(t, "w")
            b.mkdir()
            w.mkdir()
            Path(t, "mounted").touch()
            for n, text in (("findmnt", f"[ -e '{t}/mounted' ] && echo '{w}'"), ("sleep", "exit 0"),
                            ("umount", f"echo \"$*\" >>'{t}/calls'\n" + umount.replace("DONE", f"rm '{t}/mounted'"))):
                (b / n).write_text(f"#!/bin/sh\n{text}\n")
                (b / n).chmod(0o755)
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW='{w}'\nin_chroot_procs() {{ [[ -n ${{PROCS:-}} ]] && echo 999999999 || true; }}\n"
                                + function("teardown") + function("cleanup") + body],
                               text=True, timeout=30, stderr=subprocess.PIPE, env={"PATH": f"{b}:/usr/bin:/bin", **kw.pop("env", {})}, **kw)
            return r, Path(t, "calls").read_text().splitlines(), w.exists()

    def test_teardown_says_whether_it_was_clean(self):
        r, calls, _ = self.run_it("teardown && echo clean || echo lazy", "DONE", stdout=subprocess.PIPE)
        self.assertEqual((r.stdout, len(calls)), ("clean\n", 1))
        # Busy for a moment is no failure.
        r, calls, _ = self.run_it("teardown && echo clean || echo lazy",
                                  "[ $(wc -l <\"${0%/bin/*}/calls\") -gt 2 ] || exit 1; DONE", stdout=subprocess.PIPE)
        self.assertEqual((r.stdout, len(calls)), ("clean\n", 3))
        r, calls, _ = self.run_it("teardown && echo clean || echo lazy", "case $* in *-l*) DONE ;; *) exit 1 ;; esac",
                                  stdout=subprocess.PIPE)
        self.assertEqual(r.stdout, "lazy\n")
        self.assertIn("-R -l", calls[-1])

    def test_a_lazy_unmount_is_no_success(self):
        end = CODE[CODE.index("\nteardown || bad+="):]
        r, _, _ = self.run_it("die() { echo \"die: $*\"; exit 1; }\nbad=()\n" + end,
                              "case $* in *-l*) DONE ;; *) exit 1 ;; esac", stdout=subprocess.PIPE)
        self.assertEqual(r.returncode, 1)
        self.assertIn("die: 1 checks failed: unmounting", r.stdout)
        self.assertNotIn("BKO-VENDEFOUL-INSTALL-OK", r.stdout)
        r, _, _ = self.run_it("die() { exit 1; }\nbad=()\n" + end, "DONE", stdout=subprocess.PIPE)
        self.assertEqual((r.returncode, r.stdout), (0, "BKO-VENDEFOUL-INSTALL-OK\n"))

    def test_cleanup_ends_though_nobody_reads(self):
        rd, wr = os.pipe()
        os.close(rd)
        try:
            # Python ignores SIGPIPE; subprocess gives the child the default
            # back.  Teardown's echo about the processes meets the closed pipe.
            r, calls, left = self.run_it("trap cleanup EXIT\nexit 1", "DONE", stdout=wr, env={"PROCS": "1"})
        finally:
            os.close(wr)
        self.assertEqual((r.returncode, calls, left), (1, ["-R " + calls[0].split(" ", 1)[1]], False), r.stderr)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")
            self.assertTrue(os.access(s, os.X_OK), s.name)

    def test_the_commands_run_on_the_guest_parse(self):
        cmds = re.findall(r"^\s*wolf \"[^\n]*?\"\s*(?:\\\n\s*)?'(.*?)'$", QTEXT, re.M | re.S)
        self.assertGreaterEqual(len(cmds), 15)
        pre = re.search(r"^PRE=\"d=/dev/\$TP\"'(.*?)'$", QTEXT, re.M | re.S).group(1)
        for c in cmds:
            r = subprocess.run([BASH, "-n", "-c", "d=/dev/x" + pre + c], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{c}\n{r.stderr}")


class Rehearsal(Base):
    UUID = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0"

    def test_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: vendefoul-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_layout_and_fstab_match_the_script(self):
        self.assertEqual(function("sfdisk_table", QTEXT), function("sfdisk_table"))
        r = subprocess.run([BASH, "-c", "SIZE_MIB=40960\n" + function("table", QTEXT) + "table"], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.out(f"table_text $(root_mib {40 * GIB}) 512"))
        printf = re.search(r"'(printf \"UUID=.*?\"\$E\") \| cmp -s - /etc/fstab'", QTEXT).group(1)
        r = subprocess.run([BASH, "-c", f"R={ROOT} E={ESP}\n{printf}"], capture_output=True, text=True)
        self.assertEqual(r.stdout, self.out(f"fstab_text {ROOT} {ESP}"))
        self.assertIn("SIZE=40G SIZE_MIB=40960", QTEXT)

    def test_boots(self):
        boots = re.findall(r'^\s*vm (\S+) "\$W/(\S+)"(.*)$', QTEXT, re.M)
        self.assertEqual(boots, [("rescue", "vars-rescue.fd", " stick big"), ("alone", "vars-disk.fd", ""),
                                 ("adopt", "vars-disk.fd", " big"), ("rescue2", "vars-disk.fd", " stick")])
        # The disk's first boot has a store that nothing has used.
        self.assertIn('cp "$OVMF/OVMF_VARS_4M.fd" "$W/vars-disk.fd"', QTEXT)
        self.assertEqual(len(re.findall(r'bs1-adopt" >"\$W/adopt', QTEXT)), 2)

    def test_restores_nothing_unless_asked(self):
        self.assertEqual(re.findall(r"^BS1_TOOLS=\S+", QTEXT, re.M), ["BS1_TOOLS=${VENDEFOUL_BS1:-}"])
        calls = [m.start() for m in re.finditer(r"bs1-qemu\.py\" ", QCODE)]
        self.assertEqual(len(calls), 1)
        gate = QCODE.index('if [[ -z $BS1_TOOLS ]]; then\n    echo "== bs1: not run')
        self.assertLess(gate, calls[0])
        self.assertNotIn("\nfi\n", QCODE[gate:calls[0]])
        self.assertNotRegex(QCODE, r"bs1-restore|bko-holt (load|dump)")

    def head(self, **env):
        """The settings at the top, run with ENV."""
        text = QTEXT[QTEXT.index("GUEST=${VENDEFOUL_GUEST:-}"):QTEXT.index("SIZE=40G")]
        r = subprocess.run([BASH, "-c", "set -euo pipefail\nHOST=vwtest\n" + text + 'echo "$HOST $TDEV $TP"'],
                           capture_output=True, text=True, timeout=30, env={"PATH": os.environ["PATH"], **env})
        return r.returncode, r.stdout + r.stderr

    def test_the_two_switches(self):
        self.assertEqual(self.head(), (0, "vwtest nvme0n1 nvme0n1p\n"))
        with tempfile.TemporaryDirectory() as d:
            setup = Path(d, "setup")
            setup.write_text("true\n")
            self.assertEqual(self.head(VENDEFOUL_GUEST="vendefoul6", VENDEFOUL_GUEST_SETUP=str(setup)), (0, "vendefoul6 vda vda\n"))
            self.assertEqual(self.head(VENDEFOUL_GUEST="vendefoul6")[0], 2)
            self.assertEqual(self.head(VENDEFOUL_BS1=d)[0], 2)
            for t in ("bko-holt", "rustic-bko"):
                Path(d, t).write_text("#!/bin/sh\n")
                Path(d, t).chmod(0o755)
            self.assertEqual(self.head(VENDEFOUL_BS1=d)[0], 0)
            self.assertEqual(self.head(VENDEFOUL_BS1=d, VENDEFOUL_GUEST="vendefoul6", VENDEFOUL_GUEST_SETUP=str(setup))[0], 2)

    def devices(self, args, guest=""):
        with tempfile.TemporaryDirectory() as d:
            b = Path(d, "bin")
            b.mkdir()
            (b / "qemu-system-x86_64").write_text(f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{d}/argv\n")
            (b / "qemu-system-x86_64").chmod(0o755)
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\npython3() {{ :; }}\nW={d} OVMF=/o PORT=3067 INTERNAL=/i.qcow2 BIG=mybig512 "
                                f"SERIAL=BKOVWTEST GUEST={guest}\n" + function("vm", QTEXT) + f"vm x /v.fd {args}\nwait\n"],
                               capture_output=True, text=True, timeout=30, env={"PATH": f"{b}:/usr/bin:/bin"})
            self.assertEqual(r.returncode, 0, r.stderr)
            argv = Path(d, "argv").read_text().splitlines()
        self.assertIn("if=pflash,format=raw,unit=1,file=/v.fd", argv)
        return [a.split(",")[0] + ":" + re.search(r"drive=(\w+)", a).group(1) for a in argv
                if re.match(r"(virtio-blk-pci|nvme|usb-storage),", a)], argv

    def test_each_boot_s_disks_and_firmware(self):
        for args, want in (("stick big", ["nvme:internal", "usb-storage:big", "usb-storage:stick"]), ("", ["nvme:internal"]),
                           ("big", ["nvme:internal", "usb-storage:big"]), ("stick", ["nvme:internal", "usb-storage:stick"])):
            disks, argv = self.devices(args)
            self.assertEqual(disks, want)
            self.assertIn("nvme,drive=internal,serial=BKOVWTEST", argv)
            self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.secboot.fd", argv)
        disks, argv = self.devices("", "vendefoul6")
        self.assertEqual(disks, ["virtio-blk-pci:internal"])
        self.assertIn("if=pflash,format=raw,unit=0,readonly=on,file=/o/OVMF_CODE_4M.fd", argv)

    def test_boot_entries(self):
        base = ("BootCurrent: 0001\nBootOrder: 0000,0001,0002\nBoot0000* UiApp\tFvVol(x)/FvFile(y)\n"
                "Boot0001* UEFI QEMU NVMe Ctrl BKOVWTEST 1\tPciRoot(0x0)/Pci(0x3,0x0)/NVMe(0x1,00)\nBoot0002* UEFI PXEv4\tMAC(1)\n")
        new = base + f"Boot0003* vendefoul\tHD(1,GPT,{self.UUID},0x800,0x100000)/File(x)\n"
        fns = "".join(function(n, QTEXT) for n in ("boot_entries", "same_entries", "no_disk_entry", "own_disk_entry", "esp_partuuid"))
        with tempfile.TemporaryDirectory() as d:
            for tag, text in (("alone", new), ("a", base), ("b", base.replace("BootCurrent: 0001", "BootCurrent: 0002")), ("none", "")):
                Path(d, f"firmware-{tag}.txt").write_text(text)
            dump = (f"/dev/nvme0n1p1 : start= 2048, size= 1048576, type=X, uuid={self.UUID.upper()}\n"
                    f"/dev/nvme0n1p2 : start= 1050624, size= 2048, type=X, uuid={ROOT.upper()}\n")

            def says(cmd, dump=dump, guest=""):
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={d} SERIAL=BKOVWTEST GUEST={guest}\n{fns}ESP_PARTUUID=$(esp_partuuid)\n{cmd} && echo yes || echo no"],
                                   input=dump, capture_output=True, text=True, timeout=30)
                self.assertEqual(r.returncode, 0, r.stderr)
                return r.stdout.strip()
            self.assertEqual([says(c) for c in ("same_entries a b", "same_entries a alone", "same_entries none none")], ["yes", "no", "no"])
            self.assertEqual([says(c) for c in ("no_disk_entry a", "no_disk_entry alone", "no_disk_entry none")], ["yes", "no", "no"])
            self.assertEqual(says("no_disk_entry a", dump=""), "no")
            self.assertEqual([says(f"own_disk_entry {n}") for n in ("0001", "0000", "0002", "0003", "0009", "''")],
                             ["yes", "no", "no", "no", "no", "no"])

    def services(self, text, plain=""):
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nPLAIN_DOWN='{plain}'\n" + function("bad_services", QTEXT) + "bad_services"],
                           input=text, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_services_that_are_down(self):
        # The states and headings are those in the image's own rc-status (0.56).
        # What isn't of this boot's runlevels may be stopped.
        other = ("Runlevel: off\n savecache                        [  stopped  ]\nRunlevel: nonetwork\n local  [  stopped  ]\n"
                 "Dynamic Runlevel: hotplugged\nDynamic Runlevel: needed/wanted\nDynamic Runlevel: manual\n cups [  started 00:00:12 (0)  ]\n")
        good = "Runlevel: sysinit\n kmod       [  started  ]\nRunlevel: boot\nRunlevel: default\n ssh     [  started  ]\n" + other
        self.assertEqual(self.services(good), "")
        # A failed start, as rc-status shows it once OpenRC has ended.
        self.assertEqual(self.services(good.replace("kmod       [  started  ]", "kmod       [  stopped  ]")), "kmod stopped\n")
        self.assertEqual(self.services(good.replace("ssh     [  started  ]", "ssh     [  stopped  ]")), "ssh stopped\n")
        for shown, state in (("[  crashed  ]", "crashed"), ("[ failed ]", "failed"), ("[ inactive  ]", "inactive"), ("[ starting  ]", "starting"),
                             ("[ stopping  ]", "stopping"), ("[ scheduled ]", "scheduled"), ("[  unsupervised  ]", "unsupervised")):
            self.assertEqual(self.services(good.replace("ssh     [  started  ]", "ssh     " + shown)), f"ssh {state}\n", shown)
        # In another runlevel only a crash counts; a service is named once.
        bad = good + " bluetooth                    [  crashed  ]\n lm-sensors  [ failed ]\n bluetooth   [  crashed  ]\n"
        self.assertEqual(self.services(bad), "bluetooth crashed\nlm-sensors failed\n")
        self.assertEqual(self.services(bad, "lm-sensors other"), "bluetooth crashed\n")
        # A name in the list isn't a part of another's.
        self.assertEqual(self.services(bad, "blue sensors"), "bluetooth crashed\nlm-sensors failed\n")

    def test_only_a_guest_may_have_smartd_down(self):
        # A virtio disk has no SMART, the rehearsal's NVMe disk has.
        head = QTEXT[QTEXT.index("GUEST=${VENDEFOUL_GUEST:-}"):QTEXT.index("SIZE=40G")]
        self.assertEqual(len(re.findall(r"\bPLAIN_DOWN=", QTEXT)), len(re.findall(r"\bPLAIN_DOWN=", head)))
        good = "Runlevel: default\n smartmontools     [  started  ]\n ssh     [  started  ]\n"
        smartd = good.replace("smartmontools     [  started  ]", "smartmontools     [  stopped  ]")
        both = smartd.replace("ssh     [  started  ]", "ssh     [  stopped  ]")
        with tempfile.NamedTemporaryFile("w", suffix=".sh") as setup:
            setup.write("true\n")
            setup.flush()
            for env, want in (({}, ["", "smartmontools stopped\n", "smartmontools stopped\nssh stopped\n"]),
                              ({"VENDEFOUL_GUEST": "vendefoul6", "VENDEFOUL_GUEST_SETUP": setup.name}, ["", "", "ssh stopped\n"])):
                for text, down_here in zip((good, smartd, both), want):
                    r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + head + function("bad_services", QTEXT) + "bad_services"], input=text,
                                       capture_output=True, text=True, timeout=30, env={"PATH": os.environ["PATH"], **env})
                    self.assertEqual((r.returncode, r.stdout), (0, down_here), (env, text, r.stderr))
                    self.assertEqual("note: smartmontools stopped" in r.stderr, bool(env) and text != good)

    def test_refusals_expect_the_script_s_words(self):
        want = re.findall(r'^refused (\S+) \S+ "(.*)"$', QTEXT, re.M)
        self.assertEqual([w[0] for w in want], ["usb-drive", "unknown-serial", "mounted-disk"])
        said = TEXT.replace("$SERIAL", "BKONOSUCHDISK").replace("(found: $(paste -sd ' ' - <<<\"${disks:-none}\"))", "(found: none)")
        for _, words in want:
            self.assertIn(words.replace("/dev/$TDEV", "$DISK"), said)
        self.assertLess(QTEXT.index("\nrefused mounted-disk"), QTEXT.index("$BOOTSTRAP $SERIAL $REST"))
        self.assertIn("grep -qx BKO-VENDEFOUL-INSTALL-OK ", QTEXT)

    def test_ports_are_its_own(self):
        port = int(re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1))
        for other in (TESTVM / "realworld").glob("*-qemu.sh"):
            if other != QEMU:
                # bs1-qemu.py takes the next one.
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-({port}|{port + 1})\}}", other.name)

    def test_stages_what_backshot1_stage_does(self):
        stage = (BS1 / "backshot1").read_text()
        m = re.search(r'^\s*scp -q "\$\{OPTS\[@\]\}" "\$here"/bs1-\{([^}]*)\} "root@\$HOST:\$d/backshot1/"$', stage, re.M)
        self.assertTrue(m, "no stage scp line in backshot1")
        ours = re.search(r'^BS1_SCRIPTS="([^"]*)"$', QTEXT, re.M)
        self.assertEqual(ours.group(1).split(), m.group(1).split(","))

    def test_the_janitor_knows_the_work_dir(self):
        rules = (TESTVM / "janitor-rules.tsv").read_text().splitlines()
        row = next(line for line in rules if line.startswith("/mnt/bko-ram/vendefoul-wt\t"))
        self.assertEqual(row.split("\t")[1:5], ["record", "-", "report", "-"])
        self.assertTrue(any(line.startswith("/bkoscratch/*-wt\t") for line in rules))

    def test_disk_dir_and_the_key_script(self):
        self.assertIn("D=${DISK_DIR:-$W}", QTEXT)
        self.assertIn('INTERNAL=$(cd "$D" && pwd)/internal.qcow2', QTEXT)
        self.assertIn('"${ADD_SSH_KEY:-$HERE/../../stick/add-ssh-key.sh}" --host-key', QTEXT)


if __name__ == "__main__":
    unittest.main()
